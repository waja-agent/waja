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

pub(super) fn all_scope(mode: Mode) -> &'static str {
    if mode == Mode::Bypass {
        words::ASKS_FULL_ONLY
    } else {
        words::ASKS_ALL_MEANS
    }
}

fn description(mode: Mode, on: &Ground, all: bool) -> (&'static str, &'static str) {
    let en = on.lang.english();
    match mode {
        Mode::Auto if all => (
            if en {
                "Auto · All"
            } else {
                "Auto · ทุกสิทธิ์"
            },
            on.lang.text(words::ASKS_ALL_MEANS),
        ),
        Mode::Bypass if all => (
            if en {
                "Full access · All"
            } else {
                "Full access · ทุกสิทธิ์"
            },
            on.lang.text(words::ASKS_ALL_MEANS),
        ),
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
                "Check actions and skip unapproved steps. Allow read-only disk checks with df and du."
            } else {
                "ตรวจตามคำขอ ข้ามขั้นที่ไม่ผ่านแล้วทำงานต่อ ใช้ df และ du ตรวจพื้นที่ดิสก์แบบอ่านอย่างเดียวได้"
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
                "Run routine tasks without asking again. Use only in an isolated environment."
            } else {
                "ทำงานทั่วไปโดยไม่ถามซ้ำ ใช้เฉพาะในระบบแยกเท่านั้น"
            },
        ),
    }
}

struct Indicator {
    label: &'static str,
    kind: Kind,
    icon: &'static Icon,
}

fn indicator(on: &Ground, mode: Mode, every: bool, all: bool) -> Indicator {
    if every {
        Indicator {
            label: on.lang.text(words::ASKS_EVERY),
            kind: Kind::Plain,
            icon: &icons::SHIELD,
        }
    } else {
        Indicator {
            label: description(mode, on, all).0,
            kind: if all || mode == Mode::Bypass {
                Kind::Danger
            } else {
                Kind::Plain
            },
            icon: if all { &icons::WARNING } else { &icons::SHIELD },
        }
    }
}

fn selected(s: &Screen, on: &Ground) -> Indicator {
    let settings = s.shell.settings();
    let p = &settings.permissions;
    indicator(on, p.mode, settings.every || p.always_ask, settings.all_for(p.mode))
}

fn active(s: &Screen, on: &Ground, slot: Slot) -> Indicator {
    if let Some(chat) = s.shell.chat(slot)
        && let Some((mode, every)) = chat.active_permission()
    {
        return indicator(on, mode, every, chat.unrestricted());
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
    if s.shell.page() != Page::Chat || p.always_ask || s.shell.settings().all_for(Mode::Bypass) {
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

/// In a chat each mode is one line of a menu, which tells what the mode means once the pointer rests on
/// it. In the settings, where there is room, that stands below its name.
pub(super) fn menu(s: &Screen, on: &Ground, high: f32) -> El {
    let short = s.shell.page() == Page::Chat;
    let en = on.lang.english();
    let settings = s.shell.settings();
    let selected_mode = settings.permissions.mode;
    let all = settings.all_for(selected_mode);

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
    if settings.permissions.always_ask {
        list = list.child(
            lines(on.lang.text(crate::words::ASKS_REQUIRED), on.ink)
                .px(beside)
                .py(5.),
        );
    }
    for mode in Mode::ALL {
        if !settings.permissions.enabled(mode) {
            continue;
        }
        let all = settings.all_for(mode);
        let (name, detail) = description(mode, on, all);
        let detail = if all && settings.allow_all_full_access {
            if en {
                "All commands and files in Full access only."
            } else {
                "ทุกคำสั่งและทุกไฟล์เฉพาะ Full access"
            }
        } else {
            detail
        };
        let selected = settings.permissions.mode == mode && !settings.every;
        let scope = match active {
            Some(task) if task != future && name == task => Some(on.lang.text(words::THIS_TASK)),
            Some(task) if task != future && name == future => Some(on.lang.text(words::NEW_MESSAGES)),
            _ => None,
        };
        let heading = scope.map_or_else(|| name.to_owned(), |scope| format!("{name} · {scope}"));
        let help = scope.map_or_else(|| detail.to_owned(), |scope| format!("{scope}. {detail}"));
        let ink = if mode == Mode::Bypass || (mode == Mode::Auto && all) {
            warning
        } else {
            on.ink
        };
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
            if mode == Mode::Bypass && !all && (!selected || current.is_some()) {
                s.sure = Some(Sure::FullAccess(current));
            } else {
                s.act(Action::SetPermission(mode), tx);
            }
        }));
    }
    if s.shell.page() == Page::Chat
        && !settings.every
        && settings.permissions.can_allow_all_commands()
        && matches!(settings.permissions.mode, Mode::Auto | Mode::Bypass)
    {
        let label = on.lang.text(words::ASKS_ALL);
        list = list.child(el().w_full().h(1.).my(4.).fill(on.line)).child(
            choice(on, short)
                .key("all-commands")
                .role("menuitemcheckbox")
                .label(label)
                .description(on.lang.text(all_scope(selected_mode)))
                .checked(all)
                .child(rune::icon(&icons::WARNING, 16.).color(warning).a11y_hidden())
                .child(parts::line(label, warning).wrap().w(0.).grow(1.))
                .children(all.then(|| rune::icon(&icons::DONE, 16.).color(on.icon()).a11y_hidden()))
                .on_press(move |s: &mut Screen, tx: &mut Tx| {
                    s.studio.composer = None;
                    if all {
                        s.act(Action::SetEvery { every: false }, tx);
                    } else {
                        s.sure = Some(Sure::AllowAllCommands(selected_mode));
                    }
                }),
        );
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

/// The same list right above its button, in a chat.
pub(super) fn overlay(s: &Screen, on: &Ground, over: &mut Vec<El>) {
    if s.shell.page() != Page::Chat {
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

/// The warning describes the existing policy. The modal host handles focus,
/// cancellation and guarded confirmation in the same way as other decisions.
pub(super) fn warning(on: &Ground, title: &str, actions: El, sure: &Sure) -> El {
    let en = on.lang.english();
    let all = matches!(sure, Sure::AllowAllCommands(_));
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
    let intro = if let Sure::AllowAllCommands(mode) = sure {
        on.lang.text(all_scope(*mode))
    } else if en {
        "Once you confirm, Waja can run routine commands, use the internet and edit files without asking again."
    } else {
        "เมื่อยืนยันแล้ว Waja จะรันคำสั่งทั่วไป ใช้อินเทอร์เน็ต และแก้ไฟล์ได้โดยไม่ถามซ้ำ"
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
            if all && en {
                "Agents can change or delete data outside the project, including private files."
            } else if all {
                "เอเจนต์แก้ไขหรือลบข้อมูลนอกโปรเจกต์ได้ รวมถึงไฟล์ส่วนตัว"
            } else if en {
                "Use df and du for read-only disk checks. Access to secrets or writes outside the project may need approval or be blocked."
            } else {
                "ใช้ df และ du ตรวจพื้นที่ดิสก์แบบอ่านอย่างเดียว การเข้าถึงข้อมูลลับหรือเขียนไฟล์นอกโปรเจกต์อาจต้องขออนุญาตหรือถูกบล็อก"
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
            if all && en {
                "Agents can run scripts and change settings without waiting for approval or answers."
            } else if all {
                "เอเจนต์รันสคริปต์และเปลี่ยนการตั้งค่าได้โดยไม่รออนุมัติหรือคำตอบ"
            } else if en {
                "Destructive commands or commands Waja can’t inspect may need approval or be blocked."
            } else {
                "คำสั่งที่อาจทำลายข้อมูลหรือที่ Waja ตรวจสอบไม่ได้อาจต้องขออนุญาตหรือถูกบล็อก"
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
                Sure::AllowAllCommands(_) => words::ASKS_ALL_SCOPE,
                Sure::FullAccess(Some(_)) => words::ASKS_LIVE,
                _ => words::ASKS_FROM_NOW,
            }),
            on.mute,
        ))
        .child(actions)
}
