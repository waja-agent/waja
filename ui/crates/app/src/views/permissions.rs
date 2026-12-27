//! The same permission picker in chat and settings. The host restarts idle
//! sessions with the new policy. A running Auto task needs its own confirmation.
use super::{
    composer::{Menu, toggle},
    parts::{self, Kind, icons, line, lines, small, strong},
    sure::Sure,
    window::Screen,
};
use crate::{
    chat::{Slot, Work},
    look::{self, Ground},
    shell::{Action, Page},
    words,
};
use rune::{Color, El, Icon, ScrollSpec, Tx, col, el, row, text};
use rune_kit::ScrollBar;
use waja_protocol::PermissionMode as Mode;

/// What can be chosen, from the most careful to the least.
const MODES: [Mode; 4] = [Mode::Manual, Mode::AcceptEdits, Mode::Auto, Mode::Bypass];

pub(super) fn mode_name(mode: Mode, on: &Ground) -> &'static str {
    description(mode, on).0
}

fn description(mode: Mode, on: &Ground) -> (&'static str, &'static str) {
    let en = on.lang.english();
    match mode {
        Mode::Manual => (
            "Manual",
            if en {
                "Ask before edits, shell changes and network access."
            } else {
                "ถามก่อนแก้ไขไฟล์ รันคำสั่งที่เปลี่ยนข้อมูล หรือใช้อินเทอร์เน็ต"
            },
        ),
        Mode::AcceptEdits => (
            "Accept edits",
            if en {
                "Allow common file edits inside working folders."
            } else {
                "อนุญาตคำสั่งแก้ไขไฟล์ทั่วไปในโฟลเดอร์งาน"
            },
        ),
        Mode::Plan => (
            "Plan",
            if en {
                "Explore with read-only commands. Block changes."
            } else {
                "สำรวจด้วยคำสั่งอ่านอย่างเดียว ห้ามแก้ไข"
            },
        ),
        Mode::Auto => (
            "Auto",
            if en {
                "Work without asking, also outside the project. Ask before deleting, publishing or reading secrets."
            } else {
                "ทำงานโดยไม่ถาม รวมถึงนอกโปรเจกต์ ถามเฉพาะก่อนลบ เผยแพร่ หรืออ่านข้อมูลลับ"
            },
        ),
        Mode::DontAsk => (
            "Don’t ask",
            if en {
                "Deny actions that need approval."
            } else {
                "ปฏิเสธคำสั่งที่ต้องขออนุญาตอัตโนมัติ"
            },
        ),
        Mode::Bypass => (
            "Full access",
            if en {
                "Run every command and read, write or delete any file without asking, unless your rules deny it or ask first."
            } else {
                "รันทุกคำสั่ง อ่าน เขียน และลบไฟล์ได้ทุกที่โดยไม่ถาม เว้นแต่กฎของคุณห้ามหรือให้ถาม"
            },
        ),
    }
}

struct Indicator {
    label: &'static str,
    kind: Kind,
    icon: &'static Icon,
}

fn indicator(on: &Ground, mode: Mode, every: bool) -> Indicator {
    if every {
        Indicator {
            label: on.lang.text(words::ASKS_EVERY),
            kind: Kind::Plain,
            icon: &icons::SHIELD,
        }
    } else {
        Indicator {
            label: description(mode, on).0,
            kind: if mode == Mode::Bypass {
                Kind::Danger
            } else {
                Kind::Plain
            },
            icon: &icons::SHIELD,
        }
    }
}

fn selected(s: &Screen, on: &Ground) -> Indicator {
    let settings = s.shell.settings();
    let p = &settings.permissions;
    indicator(on, p.mode, settings.every || p.always_ask)
}

fn active(s: &Screen, on: &Ground, slot: Slot) -> Indicator {
    if let Some(chat) = s.shell.chat(slot)
        && let Some((mode, every)) = chat.active_permission()
    {
        return indicator(on, mode, every);
    }
    selected(s, on)
}

/// In Settings and between tasks the picker represents the saved default.
/// During a task it must agree with the mode shown on an approval card.
fn task(s: &Screen, on: &Ground) -> Option<Indicator> {
    let chat = s.shell.chat(s.shell.shown()?)?;
    (s.shell.page() == Page::Chat && chat.work != Work::Idle).then(|| active(s, on, chat.slot))
}

pub(super) fn mode_notice(s: &Screen, on: &Ground) -> Option<String> {
    let active = task(s, on)?.label;
    let future = selected(s, on).label;
    (active != future).then(|| on.lang.permission_modes(active, future))
}

/// Pin the confirmation to both the UI turn and the request inside its
/// process. A restarted process can reuse a generation, never a UI turn.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Target {
    pub slot: Slot,
    turn: u64,
    pub generation: u64,
}

pub(super) fn target(s: &Screen) -> Option<Target> {
    let p = &s.shell.settings().permissions;
    if s.shell.page() != Page::Chat || p.always_ask {
        return None;
    }
    let slot = s.shell.shown()?;
    let chat = s.shell.chat(slot)?;
    if chat.unrestricted() {
        return None;
    }
    Some(Target {
        slot,
        turn: chat.turn?.id,
        generation: chat.turn_access_target()?,
    })
}

fn live_grant(s: &Screen) -> bool {
    s.shell.page() == Page::Chat
        && s.shell
            .shown()
            .and_then(|slot| s.shell.chat(slot))
            .is_some_and(|c| c.has_turn_access())
}

pub(super) fn button(s: &Screen, on: &Ground, compact: bool) -> El {
    let Indicator { label, kind, icon } = task(s, on).unwrap_or_else(|| selected(s, on));
    let pending = s.shell.page() == Page::Chat
        && s.shell
            .shown()
            .and_then(|slot| s.shell.chat(slot))
            .is_some_and(|c| c.turn_access_pending());
    let off = s.shell.permissions_locked() || pending;
    let open = matches!(s.studio.composer, Some(Menu::Permissions));
    let ink = if kind == Kind::Danger { on.bad } else { on.mute };
    let button = if compact {
        super::composer::round(on, open, icon).help(label).help_above()
    } else {
        let mark = rune::icon(icon, 16.)
            .color(if kind == Kind::Danger { on.bad } else { on.icon_mute() })
            .a11y_hidden();
        let words = row().items_center().gap(6.).child(mark).child(line(label, ink));
        super::composer::trigger(on, open, words).pl(8.)
    };
    let button = button.label(label);
    let button = if off {
        button.disabled(true).opacity(0.4)
    } else {
        button.on_press(|s: &mut Screen| toggle(s, Menu::Permissions))
    };
    let button = rune_kit::Menu::new(KEY).trigger(button).build_trigger(&on.kit);
    match mode_notice(s, on) {
        Some(notice) => button.description(notice),
        None => button,
    }
}

/// The mode of the chat's agent, if that lets less happen than the one of the chat.
fn stricter(s: &Screen) -> Option<Mode> {
    let chat = s.shell.chat(s.shell.shown().filter(|_| s.shell.page() == Page::Chat)?);
    let own = super::agents::of(s, chat)?.settings.approve?;
    let settings = s.shell.settings();
    let saved = (
        settings.permissions.mode,
        settings.every || settings.permissions.always_ask,
    );
    let (mode, every) = chat?.active_permission().unwrap_or(saved);
    // who is asked before each command is asked at least as often as by Manual
    let mode = if every { mode.stricter(Mode::Manual) } else { mode };
    (mode.stricter(own) != mode).then_some(own)
}

/// In a chat each mode is one line of a menu, which tells what the mode means once the pointer rests on
/// it. In the settings, where there is room, that stands below its name.
pub(super) fn menu(s: &Screen, on: &Ground, high: f32) -> El {
    let short = matches!(s.shell.page(), Page::Chat | Page::Room);
    let en = on.lang.english();
    let settings = s.shell.settings();
    let current = target(s);
    let active = task(s, on).map(|t| t.label);
    let future = selected(s, on).label;
    let warning = on.risk();
    let title = if let Some(active) = active {
        on.lang.permission_modes(active, future)
    } else if en {
        "How should Waja approve actions?".into()
    } else {
        "ให้ Waja ขออนุญาตอย่างไร".into()
    };
    let (beside, title) = if short {
        (12., small(title, on.faint))
    } else {
        (8., strong(title, on.ink))
    };
    let mut list = col()
        .key("permissions-menu")
        .w_full()
        .max_h((high - 300.).clamp(128., 424.))
        .scroll(ScrollSpec::default());
    if !short {
        list = list.gap(3.).padding(8.);
    }
    let mut list = list.child(title.wrap().w_full().px(beside).pt(5.)).child(
        lines(
            on.lang.text(if current.is_some() {
                words::ASKS_LIVE
            } else if live_grant(s) {
                words::ASKS_REVOKE
            } else {
                words::ASKS_FROM_NOW
            }),
            if short { on.faint } else { on.mute },
        )
        .px(beside)
        .pb(5.),
    );
    if let Some(mode) = stricter(s) {
        let says = format!("{}: {}", on.lang.text("เอเจนต์นี้ตั้งไว้เข้มกว่า"), description(mode, on).0);
        list = list.child(lines(says, on.ink).px(beside).py(5.));
    }
    if settings.permissions.always_ask {
        list = list.child(
            lines(on.lang.text(crate::words::ASKS_REQUIRED), on.ink)
                .px(beside)
                .py(5.),
        );
    }
    // Once the user has agreed to Full access it is not asked for again.
    let agreed = settings.all_for(Mode::Bypass);
    for mode in MODES {
        if !settings.permissions.enabled(mode) {
            continue;
        }
        let (name, detail) = description(mode, on);
        let selected = settings.permissions.mode == mode && !settings.every;
        let scope = match active {
            Some(task) if task != future && name == task => Some(on.lang.text(words::THIS_TASK)),
            Some(task) if task != future && name == future => Some(on.lang.text(words::NEW_MESSAGES)),
            _ => None,
        };
        let heading = scope.map_or_else(|| name.to_owned(), |scope| format!("{name} · {scope}"));
        let help = scope.map_or_else(|| detail.to_owned(), |scope| format!("{scope}. {detail}"));
        let ink = if mode == Mode::Bypass { warning } else { on.ink };
        let words = if short {
            parts::line(heading, ink).grow(1.).w(0.).truncate_fade()
        } else {
            col()
                .grow(1.)
                .w(0.)
                .gap(2.)
                .child(strong(heading, ink).wrap().w_full())
                .child(small(detail, on.mute).wrap().w_full())
        };
        let item = choice(on, short)
            .key(name)
            .role("button")
            .label(name)
            .description(help.clone())
            .child(words)
            .children(selected.then(|| rune::icon(&icons::DONE, 16.).color(on.icon()).a11y_hidden()));
        let item = if short { item.help(help) } else { item };
        list = list.child(item.on_press(move |s: &mut Screen, tx: &mut Tx| {
            s.studio.composer = None;
            match current {
                Some(job) if mode == Mode::Bypass && agreed => s.act(
                    Action::ConfirmFullAccess {
                        slot: job.slot,
                        generation: job.generation,
                    },
                    tx,
                ),
                _ if mode == Mode::Bypass && !agreed && (!selected || current.is_some()) => {
                    s.sure = Some(Sure::FullAccess(current));
                }
                _ => s.act(Action::SetPermission(mode), tx),
            }
        }));
    }
    list.scroll_bar_styled(on.bar())
}

/// One line of the list. In a chat it is as high as in the other menus.
pub(super) fn choice(on: &Ground, short: bool) -> El {
    let line = row()
        .w_full()
        .focusable(true)
        .tab_always(true)
        .items_center()
        .gap(8.)
        .hover_fill(on.touched(on.paper));
    if short {
        line.h(28.).px(12.).radius(look::radius::SMALL)
    } else {
        line.px(8.).py(5.).radius(look::radius::CONTROL)
    }
}

/// The same list right above its button, in a chat and in a room.
pub(super) fn overlay(s: &Screen, on: &Ground, over: &mut Vec<El>) {
    if !matches!(s.shell.page(), Page::Chat | Page::Room) {
        return;
    }
    super::composer::list(KEY)
        .label(on.lang.text(words::ASKS))
        .min_width(240.)
        .max_width(320.)
        .custom(menu(s, on, 880.))
        .build_overlay(&on.kit, over);
}

const KEY: &str = "permissions";

/// The warning tells what Full access covers. The modal host handles focus,
/// cancellation and guarded confirmation in the same way as other decisions.
pub(super) fn warning(on: &Ground, title: &str, actions: El, sure: &Sure) -> El {
    let en = on.lang.english();
    let section = |icon: &'static Icon, tint, name: &str, detail: &str| {
        row()
            .w_full()
            .items_center()
            .gap(12.)
            .py(9.)
            .child(rune::icon(icon, 21.).color(tint).a11y_hidden())
            .child(
                col()
                    .w(0.)
                    .grow(1.)
                    .child(strong(name, on.ink).wrap().w_full())
                    .child(lines(detail, on.mute)),
            )
    };
    let rule = || el().w_full().h(1.).fill(on.line);
    let blue = Color::srgb(if on.kit.dark { 0x63bcff } else { 0x0065aa });
    let intro = if en {
        "Once you confirm, Waja and its subagents run every command and read, write or delete any file your system allows without asking, unless your rules deny it or ask first."
    } else {
        "เมื่อยืนยันแล้ว Waja และเอเจนต์ย่อยจะรันทุกคำสั่ง อ่าน เขียน และลบไฟล์ได้ทุกที่ที่ระบบอนุญาตโดยไม่ถาม เว้นแต่กฎของคุณห้ามหรือให้ถาม"
    };
    let risk = if en {
        "Use only in an isolated environment. Untrusted instructions can cause data loss or expose private information."
    } else {
        "ใช้เฉพาะในระบบแยกเท่านั้น คำสั่งแฝงอาจทำให้ข้อมูลสูญหายหรือรั่วไหลได้"
    };
    let sections = col()
        .w_full()
        .px(16.)
        .py(3.)
        .radius(look::radius::ROW)
        .fill(look::toward(on.paper, on.ink, if on.kit.dark { 0.17 } else { 0.064 }))
        .child(section(
            &icons::FOLDER,
            blue,
            if en {
                "Files and folders"
            } else {
                "ไฟล์และโฟลเดอร์"
            },
            if en {
                "Agents can change or delete data outside the project, including private files."
            } else {
                "เอเจนต์แก้ไขหรือลบข้อมูลนอกโปรเจกต์ได้ รวมถึงไฟล์ส่วนตัว"
            },
        ))
        .child(rule())
        .child(section(
            &icons::RUN,
            on.mute,
            if en {
                "Terminal commands"
            } else {
                "คำสั่งเทอร์มินัล"
            },
            if en {
                "Agents can run scripts, delete files, push code and change settings without waiting for approval."
            } else {
                "เอเจนต์รันสคริปต์ ลบไฟล์ push โค้ด และเปลี่ยนการตั้งค่าได้โดยไม่รออนุมัติ"
            },
        ))
        .child(rule())
        .child(section(
            &icons::WORLD,
            blue,
            if en {
                "Internet and connected apps"
            } else {
                "อินเทอร์เน็ตและแอปที่เชื่อมต่อ"
            },
            if en {
                "Access websites, send data and use connected tools."
            } else {
                "เข้าถึงเว็บไซต์ ส่งข้อมูล และใช้เครื่องมือที่เชื่อมต่อไว้"
            },
        ));
    col()
        .w_full()
        .radius(15.)
        .fill(if on.kit.dark {
            look::toward(on.paper, on.ink, 0.10)
        } else {
            on.paper
        })
        .padding(20.)
        .gap(12.)
        .child(
            row()
                .w_full()
                .items_center()
                .gap(9.)
                .child(parts::icon(&icons::WARNING, on.ink))
                .child(text(title).font(look::HEAD).color(on.ink).wrap().shrink()),
        )
        .child(text(intro).font(look::TEXT).color(on.mute).wrap().w_full())
        .child(sections)
        .child(lines(risk, on.mute))
        .child(lines(
            on.lang.text(match sure {
                Sure::FullAccess(Some(_)) => words::ASKS_LIVE,
                _ => words::ASKS_FROM_NOW,
            }),
            on.mute,
        ))
        .child(actions)
}
