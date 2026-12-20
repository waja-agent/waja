//! The same permission picker in chat and settings. The host restarts idle
//! sessions with the new policy. A running Auto task needs its own confirmation.
use super::{
    composer::{Menu, toggle},
    parts::{self, Kind, icons, lines, small, strong},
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

fn description(mode: Mode, en: bool) -> (&'static str, &'static str) {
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

fn mode_label(s: &Screen, on: &Ground) -> &'static str {
    let p = s.shell.settings();
    if p.every || p.permissions.always_ask {
        on.lang.text(crate::words::ASKS_EVERY)
    } else {
        description(p.permissions.mode, on.lang.english()).0
    }
}

pub(super) fn active_label(s: &Screen, on: &Ground, slot: Slot) -> &'static str {
    match s.shell.chat(slot).and_then(|c| c.active_permission()) {
        Some((_, true)) => on.lang.text(words::ASKS_EVERY),
        Some((mode, false)) => description(mode, on.lang.english()).0,
        None => mode_label(s, on),
    }
}

/// In Settings and between tasks the picker represents the saved default.
/// During a task it must agree with the mode shown on an approval card.
fn task_label(s: &Screen, on: &Ground) -> Option<&'static str> {
    let chat = s.shell.chat(s.shell.shown()?)?;
    (s.shell.page() == Page::Chat && chat.work != Work::Idle).then(|| active_label(s, on, chat.slot))
}

pub(super) fn mode_notice(s: &Screen, on: &Ground) -> Option<String> {
    let active = task_label(s, on)?;
    let future = mode_label(s, on);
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
    if s.shell.page() != Page::Chat || s.shell.settings().permissions.always_ask {
        return None;
    }
    let slot = s.shell.shown()?;
    let chat = s.shell.chat(slot)?;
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
    let label = task_label(s, on).unwrap_or_else(|| mode_label(s, on));
    let kind = if label == description(Mode::Bypass, on.lang.english()).0 {
        Kind::Danger
    } else {
        Kind::Plain
    };
    let pending = s.shell.page() == Page::Chat
        && s.shell
            .shown()
            .and_then(|slot| s.shell.chat(slot))
            .is_some_and(|c| c.turn_access_pending());
    let b = parts::button(on, kind, label)
        .small()
        .off(s.shell.permissions_locked() || pending);
    let b = if compact {
        b.round(&icons::SHIELD)
    } else {
        b.icon(&icons::SHIELD)
    };
    let button = b
        .on_press(|s: &mut Screen| toggle(s, Menu::Permissions))
        .build()
        .key("permissions")
        .expanded(matches!(s.studio.composer, Some(Menu::Permissions)));
    match mode_notice(s, on) {
        Some(notice) => button.description(notice),
        None => button,
    }
}

pub(super) fn menu(s: &Screen, on: &Ground, high: f32) -> El {
    let en = on.lang.english();
    let settings = s.shell.settings();

    let current = target(s);
    let active = task_label(s, on);
    let future = mode_label(s, on);
    let warning = Color::srgb(0xe36c21);
    let title = if let Some(active) = active {
        on.lang.permission_modes(active, future)
    } else if en {
        "How should Waja approve actions?".into()
    } else {
        "ให้ Waja ขออนุญาตอย่างไร".into()
    };
    let mut list = col()
        .key("permissions-menu")
        .w_full()
        .gap(3.)
        .padding(8.)
        .max_h((high - 300.).clamp(128., 424.))
        .scroll(ScrollSpec::default())
        .child(strong(title, on.ink).wrap().w_full().px(8.).pt(5.))
        .child(
            lines(
                on.lang.text(if current.is_some() {
                    words::ASKS_LIVE
                } else if live_grant(s) {
                    words::ASKS_REVOKE
                } else {
                    words::ASKS_FROM_NOW
                }),
                on.mute,
            )
            .px(8.)
            .pb(5.),
        );
    if settings.permissions.always_ask {
        list = list.child(lines(on.lang.text(crate::words::ASKS_REQUIRED), on.ink).px(8.).py(5.));
    }
    for mode in Mode::ALL {
        if !settings.permissions.enabled(mode) {
            continue;
        }
        let (name, detail) = description(mode, en);
        let selected = settings.permissions.mode == mode && !settings.every;
        let scope = match active {
            Some(task) if task != future && name == task => Some(on.lang.text(words::THIS_TASK)),
            Some(task) if task != future && name == future => Some(on.lang.text(words::NEW_MESSAGES)),
            _ => None,
        };
        let heading = scope.map_or_else(|| name.to_owned(), |scope| format!("{name} · {scope}"));
        let help = scope.map_or_else(|| detail.to_owned(), |scope| format!("{scope}. {detail}"));
        let ink = if mode == Mode::Bypass { warning } else { on.ink };
        let item = row()
            .w_full()
            .role("button")
            .label(name)
            .description(help)
            .focusable(true)
            .tab_always(true)
            .items_center()
            .px(8.)
            .py(5.)
            .radius(7.)
            .gap(8.)
            .hover_fill(on.touched(on.paper))
            .child(
                col()
                    .grow(1.)
                    .w(0.)
                    .gap(2.)
                    .child(strong(heading, ink).wrap().w_full())
                    .child(small(detail, on.mute).wrap().w_full()),
            )
            .children(selected.then(|| parts::icon(&icons::DONE, warning)));
        list = list.child(item.on_press(move |s: &mut Screen, tx: &mut Tx| {
            s.studio.composer = None;
            if mode == Mode::Bypass && (!selected || current.is_some()) {
                s.sure = Some(Sure::FullAccess(current));
            } else {
                s.act(Action::SetPermission(mode), tx);
            }
        }));
    }
    list.scroll_bar_styled(on.bar())
        .radius(12.)
        .fill(on.paper)
        .border(1., on.edge)
}

/// The warning describes the existing policy. The modal host handles focus,
/// cancellation and guarded confirmation in the same way as other decisions.
pub(super) fn warning(on: &Ground, title: &str, actions: El, live: bool) -> El {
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
        .radius(16.)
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
            if en {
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
            on.lang.text(if live { words::ASKS_LIVE } else { words::ASKS_FROM_NOW }),
            on.mute,
        ))
        .child(actions)
}
