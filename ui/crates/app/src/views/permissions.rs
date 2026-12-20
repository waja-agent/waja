//! The same permission picker in chat and settings. The host restarts idle
//! sessions with the new policy. An ongoing task never gains more access.
use super::{
    composer::{Menu, toggle},
    parts::{self, Kind, icons, lines, small, strong},
    window::Screen,
};
use crate::{look::Ground, shell::Action};
use rune::{Color, El, ScrollSpec, Tx, col, row};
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
                "Check actions against your request. Ask when unsure."
            } else {
                "ตรวจว่างานตรงกับคำสั่งของคุณ ถามเมื่อไม่แน่ใจ"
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
                "Skip most checks. Use only in an isolated environment."
            } else {
                "ข้ามการตรวจส่วนใหญ่ ใช้เฉพาะในระบบแยกเท่านั้น"
            },
        ),
    }
}

pub(super) fn button(s: &Screen, on: &Ground, compact: bool) -> El {
    let p = s.shell.settings();
    let label = if p.every {
        on.lang.text(crate::words::ASKS_EVERY)
    } else {
        description(p.permissions.mode, on.lang.english()).0
    };
    let b = parts::button(on, Kind::Plain, label).small();
    let b = if compact {
        b.round(&icons::SHIELD)
    } else {
        b.icon(&icons::SHIELD)
    };
    b.on_press(|s: &mut Screen| toggle(s, Menu::Permissions(false)))
        .build()
        .key("permissions")
        .expanded(matches!(s.studio.composer, Some(Menu::Permissions(_))))
}

pub(super) fn menu(s: &Screen, on: &Ground, high: f32, confirm: bool) -> El {
    let en = on.lang.english();
    let settings = s.shell.settings();

    let warning = Color::srgb(0xe36c21);
    let title = match (confirm, en) {
        (true, true) => "Allow file and network access across this Mac?",
        (true, false) => "ให้เข้าถึงไฟล์และเครือข่ายทั้งเครื่องหรือไม่",
        (_, true) => "How should Waja approve actions?",
        (_, false) => "ให้ Waja ขออนุญาตอย่างไร",
    };
    let mut list = col()
        .key("permissions-menu")
        .w_full()
        .gap(3.)
        .padding(8.)
        .max_h((high - 300.).clamp(128., 424.))
        .scroll(ScrollSpec::default())
        .child(
            row()
                .w_full()
                .items_center()
                .child(lines(title, on.mute).grow(1.).w(0.))
                .child(
                    parts::button(
                        on,
                        Kind::Plain,
                        if en {
                            "Learn more"
                        } else {
                            "อ่านเพิ่มเติม"
                        },
                    )
                    .small()
                    .on_press(|s: &mut Screen, tx: &mut Tx| {
                        s.open_link("https://code.claude.com/docs/en/permission-modes", tx)
                    })
                    .build(),
                ),
        );
    for mode in Mode::ALL {
        if !settings.permissions.enabled(mode) || (confirm && mode != Mode::Bypass) {
            continue;
        }
        let (mut name, detail) = description(mode, en);
        if confirm {
            name = if en {
                "Enable full access"
            } else {
                "ยืนยันการเข้าถึงเต็มรูปแบบ"
            };
        }
        let selected = settings.permissions.mode == mode && !settings.every;
        let ink = if mode == Mode::Bypass { warning } else { on.ink };
        let item = row()
            .w_full()
            .role("button")
            .label(name)
            .description(detail)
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
                    .child(strong(name, ink))
                    .child(small(detail, on.mute).wrap().w_full()),
            )
            .children(selected.then(|| parts::icon(&icons::DONE, warning)));
        list = list.child(item.on_press(move |s: &mut Screen, tx: &mut Tx| {
            if mode == Mode::Bypass && !confirm && !selected {
                s.studio.composer = Some(Menu::Permissions(true));
            } else {
                s.studio.composer = None;
                s.act(Action::SetPermission(mode), tx);
            }
        }));
    }
    if confirm {
        list = list.child(
            parts::button(on, Kind::Plain, on.lang.text("ยกเลิก"))
                .small()
                .on_press(|s: &mut Screen| s.studio.composer = None)
                .build(),
        );
    }
    list.scroll_bar_styled(on.bar())
        .radius(12.)
        .fill(on.paper)
        .border(1., on.edge)
}
