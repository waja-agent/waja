//! Draft controls shared by the centered and conversation composers.
//!
//! The controls and their menus are adapted from the composer of opencode's desktop app (MIT, Copyright
//! (c) 2026 Anomaly).
use super::{
    parts::{self, icons, line, strong},
    studio::{TASKS, View, task_text},
    window::Screen,
};
use crate::{
    look::{self, Ground},
    shell::Action,
};
use rune::{El, FileDialogOptions, Tx, col, el, row};
use rune_kit::{MenuItem, Placement};
use std::path::PathBuf;
use waja_protocol::{Compose, Mode};

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Menu {
    Models(Option<super::picker::Sub>),
    Efforts,
    Permissions,
    Add,
    Mode,
    /// The other ways to say yes to the request with this number.
    Allow(u64),
    /// Who is to answer in a room.
    To,
    /// What can be done with a room.
    Room,
}

pub(super) const PICTURES: [&str; 5] = ["png", "jpg", "jpeg", "webp", "gif"];

fn append(s: &mut Screen, paths: &[PathBuf], tx: &mut Tx) {
    let lang = s.shell.settings().language;
    s.studio.composer = None;
    s.studio.dropping = false;
    let slot = s.shell.shown();
    if slot.is_some_and(|slot| !s.shell.writable(slot)) {
        s.note = Some(lang.text("แชทนี้ไม่พร้อมรับไฟล์").into());
        return;
    }
    let mut options = s.shell.composer().clone();
    for path in paths {
        let Some(name) = path
            .to_str()
            .filter(|p| path.is_absolute() && !p.contains(char::is_control))
        else {
            s.note = Some(lang.text("ไม่สามารถอ่านชื่อไฟล์นี้ได้").into());
            return;
        };
        if !options.files.iter().any(|old| old == name) {
            if options.files.len() >= Compose::MAX_FILES {
                s.note = Some(if lang.english() {
                    format!("Attach up to {} files per message", Compose::MAX_FILES)
                } else {
                    format!("แนบได้สูงสุด {} ไฟล์ต่อข้อความ", Compose::MAX_FILES)
                });
                return;
            }
            options.files.push(name.into());
        }
    }
    s.act(Action::Compose { slot, options }, tx);
    s.back_to_field(tx);
}

pub(super) fn drop_zone(page: El) -> El {
    page.on_drop_files(append)
        .on_drop_hover(|s: &mut Screen, over, _| s.studio.dropping = over)
}

fn pick(s: &mut Screen, images: bool, tx: &mut Tx) {
    let lang = s.shell.settings().language;
    s.studio.composer = None;
    let slot = s.shell.shown();
    let mut dialog = FileDialogOptions {
        title: if images {
            lang.text("แนบรูปภาพ")
        } else {
            lang.text("แนบไฟล์")
        }
        .into(),
        ..Default::default()
    };
    if images {
        dialog
            .filters
            .push((lang.text("รูปภาพ").into(), PICTURES.map(String::from).into()));
    }
    tx.open_files(dialog, move |s: &mut Screen, result, tx| match result {
        Ok(Some(paths)) if s.shell.shown() == slot => append(s, &paths, tx),
        Ok(Some(_)) => s.note = Some(lang.text("เปลี่ยนแชทแล้ว กรุณาเลือกไฟล์อีกครั้ง").into()),
        Ok(None) => s.back_to_field(tx),
        Err(e) => s.note = Some(e.to_string()),
    });
}

pub(super) fn toggle(s: &mut Screen, menu: Menu) {
    s.studio.composer = (s.studio.composer != Some(menu)).then_some(menu);
}

const ADD: &str = "composer-add";
const MODES: &str = "composer-modes";

/// How a control looks while its list is open, and under the pointer while it is not.
fn felt(on: &Ground, open: bool, control: El) -> El {
    let control = control
        .role("button")
        .expanded(open)
        .focusable(true)
        .tab_always(true)
        .h(28.)
        .radius(look::radius::CONTROL)
        .focus_ring(2.0, -2.0, on.focus());
    if open {
        control.fill(on.press())
    } else {
        control.hover(on.hover()).press(on.press())
    }
}

/// A control in the row below the field that opens a list: quiet words, and an arrow after them.
pub(super) fn trigger(on: &Ground, open: bool, words: El) -> El {
    let ink = if open { on.icon() } else { on.icon_mute() };
    let control = row()
        .pl(11.)
        .pr(7.)
        .gap(4.)
        .items_center()
        .child(words)
        .child(rune::icon(&icons::UNFOLDED, 16.).color(ink).a11y_hidden());
    felt(on, open, control)
}

/// One that is an icon alone.
pub(super) fn round(on: &Ground, open: bool, icon: &'static rune::Icon) -> El {
    let ink = if open { on.icon() } else { on.icon_mute() };
    let control = el()
        .w(28.)
        .center()
        .child(rune::icon(icon, 16.).color(ink).a11y_hidden());
    felt(on, open, control)
}

/// The slash between two names, with this much before its ink and after it.
pub(super) fn slash(on: &Ground, before: f32, after: f32) -> El {
    rune::text("/")
        .font(look::SLASH)
        .color(on.icon_faint())
        .ml(before)
        .mr(after)
        .a11y_hidden()
}

/// The list of a control, right above it.
pub(super) fn list(key: &'static str) -> rune_kit::Menu {
    rune_kit::Menu::new(key)
        .open(true)
        .placement(Placement::TopStart)
        .gutter(4.)
        .min_width(160.)
        .on_close(|s: &mut Screen| s.studio.composer = None)
}

pub(super) fn add(s: &Screen, on: &Ground) -> El {
    let open = s.studio.composer == Some(Menu::Add);
    let name = on.lang.text("เพิ่มเครื่องมือ");
    let button = round(on, open, &icons::NEW)
        .label(name)
        .mr(2.)
        .on_press(|s: &mut Screen| toggle(s, Menu::Add));
    let button = if open { button } else { button.help(name).help_above() };
    rune_kit::Menu::new(ADD).trigger(button).build_trigger(&on.kit)
}

fn short(mode: Mode) -> &'static str {
    match mode {
        Mode::Build => "Build",
        Mode::Plan => "Plan",
        Mode::Goal => "Goal",
    }
}

pub(super) fn mode(s: &Screen, on: &Ground, compact: bool) -> El {
    let lang = on.lang;
    let team = super::studio::team_header(s.shell.draft(s.shell.shown())).is_some();
    let name = short(s.shell.composer().mode);
    let label = if team {
        if lang.english() {
            format!("Team · {name}")
        } else {
            format!("ทีม · {name}")
        }
    } else {
        name.into()
    };
    let open = s.studio.composer == Some(Menu::Mode);
    let button = trigger(on, open, line(if compact { name.to_owned() } else { label }, on.mute))
        .label(if lang.english() {
            format!("{name} mode · Agents")
        } else {
            format!("{name} mode · ทีมเอเจนต์")
        })
        .on_press(|s: &mut Screen| toggle(s, Menu::Mode));
    rune_kit::Menu::new(MODES).trigger(button).build_trigger(&on.kit)
}

fn compact_action(s: &Screen, on: &Ground) -> MenuItem {
    let slot = s.shell.shown();
    let enabled = slot.is_some_and(|id| s.shell.can_compact(id));
    let detail = if enabled {
        "สรุปแชทนี้โดยเก็บข้อความเดิมไว้"
    } else if slot.and_then(|id| s.shell.chat(id)).is_some_and(|c| c.works()) {
        "รอให้จบงานก่อนย่อบริบท"
    } else {
        "ใช้เมื่อแชทมีคำตอบแล้ว"
    };
    MenuItem::new(on.lang.text("ย่อบริบท"))
        .key("compact-context")
        .icon(&icons::COMPACT)
        .help(on.lang.text(detail))
        .aria_disabled(!enabled)
        .on_select_tx(move |s: &mut Screen, tx: &mut Tx| {
            if let Some(slot) = slot.filter(|&id| s.shell.shown() == Some(id) && s.shell.can_compact(id)) {
                s.studio.composer = None;
                s.act(Action::Compact { slot }, tx);
                s.back_to_field(tx);
            }
        })
}

/// The list of what can be added to a message, or of how Waja works on it.
pub(super) fn overlay(s: &Screen, on: &Ground, over: &mut Vec<El>) {
    match s.studio.composer {
        Some(Menu::Add) => additions(s, on).build_overlay(&on.kit, over),
        Some(Menu::Mode) => modes(s, on).build_overlay(&on.kit, over),
        Some(Menu::Models(_) | Menu::Efforts) => super::picker::overlay(s, on, over),
        Some(Menu::Permissions) => super::permissions::overlay(s, on, over),
        Some(Menu::Allow(ask)) => super::dock::overlay(s, on, ask, over),
        Some(Menu::To | Menu::Room) | None => {} // the page of the room draws them
    }
}

fn additions(s: &Screen, on: &Ground) -> rune_kit::Menu {
    let lang = on.lang;
    let mut menu = list(ADD)
        .label(lang.text("เพิ่มเครื่องมือ"))
        .item(
            MenuItem::new(lang.text("แนบไฟล์"))
                .icon(&icons::ATTACH)
                .help(lang.text("ส่งข้อความในไฟล์ หรืออ้างอิงไฟล์ไบนารีด้วยพาธ"))
                .on_select_tx(|s: &mut Screen, tx: &mut Tx| pick(s, false, tx)),
        )
        .item(
            MenuItem::new(lang.text("แนบรูปภาพ"))
                .icon(&icons::PHOTO)
                .help("PNG, JPEG, WebP, GIF")
                .on_select_tx(|s: &mut Screen, tx: &mut Tx| pick(s, true, tx)),
        )
        .item(
            MenuItem::new("Marketplace")
                .icon(&icons::MARKET)
                .help(lang.text("เชื่อมบริการที่เอเจนต์ใช้ทำงาน"))
                .on_select_tx(|s: &mut Screen, tx: &mut Tx| s.visit(View::Market, tx)),
        )
        .separator()
        .item(compact_action(s, on))
        .separator();
    for (name, about, icon) in TASKS {
        let says = task_text(on, about).trim_end().to_owned();
        let task = move |s: &mut Screen, tx: &mut Tx| {
            s.studio.composer = None;
            s.insert(&says, tx);
        };
        let item = MenuItem::new(lang.text(name)).icon(icon).help(lang.text(about));
        menu = menu.item(item.on_select_tx(task));
    }
    menu
}

fn modes(s: &Screen, on: &Ground) -> rune_kit::Menu {
    let lang = on.lang;
    let mut menu = list(MODES).label(lang.text("ทีมเอเจนต์"));
    for (mode, desc) in [
        (Mode::Build, lang.text("ลงมือทำตามคำขอและสิทธิ์ที่อนุมัติ")),
        (Mode::Plan, lang.text("วางแผนอย่างเดียว ไม่รันคำสั่งหรือแก้ไฟล์")),
        (Mode::Goal, lang.text("ลงมือทำและเรียกโมเดลเพิ่มเพื่อตรวจผล")),
    ] {
        let choose = move |s: &mut Screen, tx: &mut Tx| {
            let slot = s.shell.shown();
            let mut options = s.shell.composer().clone();
            options.mode = mode;
            s.studio.composer = None;
            s.act(Action::Compose { slot, options }, tx);
            s.back_to_field(tx);
        };
        menu = menu.item(
            MenuItem::new(short(mode))
                .a11y_label(format!("{} mode", short(mode)))
                .help(desc)
                .checked(s.shell.composer().mode == mode)
                .on_select_tx(choose),
        );
    }
    menu = menu
        .separator()
        .item(
            MenuItem::new(lang.text("เอเจนต์"))
                .help(lang.text("เลือก สร้าง หรือแก้ไขเอเจนต์"))
                .on_select_tx(|s: &mut Screen, tx: &mut Tx| s.visit(View::Agents, tx)),
        )
        .item(
            MenuItem::new(lang.text("ตั้งค่า Swarm"))
                .help(lang.text("เลือกสมาชิก จำนวนและความลึก"))
                .on_select_tx(|s: &mut Screen, tx: &mut Tx| s.visit(View::Team, tx)),
        );
    if super::studio::team_header(s.shell.draft(s.shell.shown())).is_some() {
        let alone = |s: &mut Screen, tx: &mut Tx| {
            let slot = s.shell.shown();
            let text = s.shell.draft(slot).split_once('\n').map_or("", |(_, t)| t).to_owned();
            s.studio.composer = None;
            s.act(Action::Type { slot, text }, tx);
            s.back_to_field(tx);
        };
        menu = menu.item(
            MenuItem::new(lang.text("ใช้ Waja คนเดียว"))
                .help(lang.text("ยกเลิกทีมและเก็บข้อความไว้"))
                .on_select_tx(alone),
        );
    }
    menu
}

pub(super) fn tray(s: &Screen, on: &Ground) -> Option<El> {
    const PICTURE: (f32, f32) = (78., 52.);
    const CARD: f32 = 160.;
    let lang = on.lang;
    if s.studio.dropping {
        return Some(
            row()
                .w_full()
                .h(40.)
                .center()
                .radius(look::radius::CONTROL)
                .fill(on.field)
                .child(strong(lang.text("วางเพื่อแนบไฟล์หรือรูปภาพ"), on.good)),
        );
    }
    let files = &s.shell.composer().files;
    if files.is_empty() {
        return None;
    }
    let pictures = super::image_preview::pictures(files);
    let cards = files.iter().map(|path| {
        let name = path.rsplit('/').next().unwrap_or(path);
        let extension = name.rsplit_once('.').map(|(_, ext)| ext.to_ascii_lowercase());
        let image = extension.as_ref().is_some_and(|ext| PICTURES.contains(&ext.as_str()));
        let remove = path.clone();
        let label = if lang.english() {
            format!("Remove {}", parts::honest(name))
        } else {
            format!("เอา {} ออก", parts::honest(name))
        };
        let remove_file = move |s: &mut Screen, tx: &mut Tx| {
            let mut options = s.shell.composer().clone();
            options.files.retain(|p| p != &remove);
            s.act(
                Action::Compose {
                    slot: s.shell.shown(),
                    options,
                },
                tx,
            );
            s.back_to_field(tx);
        };
        let ring = |what: El| {
            what.box_shadow(rune::Shadow {
                spread: 0.5,
                color: on.border(),
                inset: true,
                ..rune::Shadow::default()
            })
        };
        let thumbnail = image.then(|| s.host.as_ref()?.thumbnail(path, None)).flatten();
        let (wide, body) = if let Some(img) = thumbnail {
            let preview = path.clone();
            let pictures = pictures.clone();
            let picture = el()
                .size(PICTURE.0, PICTURE.1)
                .radius(look::radius::CONTROL)
                .pixels_fit(img.pixels(), rune::SurfaceFit::Fill)
                .role("button")
                .label(if lang.english() {
                    format!("Preview {}", parts::honest(name))
                } else {
                    format!("ดูรูป {}", parts::honest(name))
                })
                .focusable(true)
                .tab_always(true)
                .on_press(move |s: &mut Screen| s.show_image(&preview, None, pictures.clone()));
            (PICTURE.0, ring(picture))
        } else {
            let kind = extension
                .as_deref()
                .filter(|ext| !ext.is_empty() && ext.len() <= 12)
                .map(str::to_ascii_uppercase)
                .unwrap_or_else(|| lang.text("ไฟล์").to_owned());
            let name = rune::text(parts::honest(name))
                .font(look::medium(look::CARD))
                .color(on.ink)
                .truncate_fade()
                .w_full();
            let glyph = if image { &icons::PHOTO } else { &icons::ATTACH };
            let kind = row()
                .w_full()
                .min_h(16.)
                .gap(4.)
                .items_center()
                .child(rune::icon(glyph, 12.).color(on.mute).a11y_hidden())
                .child(
                    rune::text(kind)
                        .font(look::CARD)
                        .color(on.mute)
                        .truncate_fade()
                        .shrink(),
                );
            let card = col()
                .w(CARD)
                .padding(8.)
                .gap(6.)
                .radius(look::radius::CONTROL)
                .fill(on.hover())
                .child(name)
                .child(kind);
            (CARD, ring(card))
        };
        // the mark on its corner is small, and what can be pressed around it is not
        let close = el()
            .absolute(wide - 18., -10.)
            .size(28., 28.)
            .role("button")
            .label(label)
            .focusable(true)
            .tab_always(true)
            .center()
            .child(
                el().size(16., 16.)
                    .radius(8.)
                    .fill(on.icon_mute())
                    .outline(1.0, 0.0, on.paper)
                    .center()
                    .child(rune::icon(&icons::CLOSE, 12.).color(on.paper).a11y_hidden()),
            )
            .on_press(remove_file);
        el().w(wide).hover_group().child(body).child(close)
    });
    // the marks stand out of their cards, so the tray has room for them within its scroller
    Some(
        row()
            .key("attachments")
            .w_full()
            .max_w_full()
            .scroll_x()
            .child(row().pt(10.).pr(10.).gap(8.).children(cards)),
    )
}
