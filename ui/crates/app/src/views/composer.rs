//! Draft controls shared by the centered and conversation composers.
use super::{
    art,
    parts::{self, Kind, icons, small, strong},
    studio::{TASKS, View},
    window::Screen,
};
use crate::{look::Ground, shell::Action};
use rune::{El, FileDialogOptions, Icon, ScrollSpec, Tx, col, el, row};
use rune_kit::ScrollBar;
use std::path::PathBuf;
use waja_protocol::{Compose, Mode};

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Menu {
    Models(Option<super::picker::Sub>),
    Permissions,
    Add,
    Mode,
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

pub(super) fn add(s: &Screen, on: &Ground) -> El {
    let lang = on.lang;
    let open = s.studio.composer == Some(Menu::Add);
    parts::button(on, Kind::Plain, lang.text("เพิ่มเครื่องมือ"))
        .ghost()
        .round(if open { &icons::CLOSE } else { &icons::NEW })
        .on_press(|s: &mut Screen| toggle(s, Menu::Add))
        .build()
        .expanded(open)
        .fill(if open { on.pressed(on.paper) } else { on.paper })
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
    row()
        .role("button")
        .label(if lang.english() {
            format!("{name} mode · Agents")
        } else {
            format!("{name} mode · ทีมเอเจนต์")
        })
        .expanded(s.studio.composer == Some(Menu::Mode))
        .focusable(true)
        .tab_always(true)
        .h(28.)
        .px(8.)
        .gap(4.)
        .items_center()
        .radius(crate::look::radius::CONTROL)
        .hover_fill(on.touched(on.paper))
        .press_fill(on.pressed(on.paper))
        .on_press(|s: &mut Screen| toggle(s, Menu::Mode))
        .children((!compact && team).then(|| parts::icon(&icons::BOT, on.mute)))
        .child(small(if compact { name.to_owned() } else { label }, on.mute))
        .child(rune::icon(&icons::UNFOLDED, 12.).color(on.mute))
}

fn entry(on: &Ground, title: &str, detail: &str, glyph: &'static Icon, i: usize, selected: bool) -> El {
    let fill = if selected { on.pressed(on.paper) } else { on.paper };
    row()
        .role("button")
        .label(title.to_string())
        .description(detail.to_string())
        .focusable(true)
        .tab_always(true)
        .items_center()
        .w_full()
        .h(37.)
        .px(8.)
        .gap(10.)
        .radius(crate::look::radius::CONTROL)
        .fill(fill)
        .hover_fill(on.touched(fill))
        .press_fill(on.pressed(fill))
        .child(art::badge(i, glyph, 22.))
        .child(strong(title.to_string(), on.ink))
        .child(
            small(detail.to_string(), on.mute)
                .w(0.)
                .grow(1.)
                .truncate()
                .a11y_hidden(),
        )
        .children(selected.then(|| parts::icon(&icons::DONE, on.good)))
}

fn compact_action(s: &Screen, on: &Ground) -> El {
    let slot = s.shell.shown();
    let enabled = slot.is_some_and(|id| s.shell.can_compact(id));
    let detail = if enabled {
        "สรุปแชทนี้โดยเก็บข้อความเดิมไว้"
    } else if slot.and_then(|id| s.shell.chat(id)).is_some_and(|c| c.works()) {
        "รอให้จบงานก่อนย่อบริบท"
    } else {
        "ใช้เมื่อแชทมีคำตอบแล้ว"
    };
    let detail = on.lang.text(detail);
    row()
        .w_full()
        .items_center()
        .min_h(37.)
        .gap(9.)
        .child(
            parts::button(on, Kind::Plain, on.lang.text("ย่อบริบท"))
                .small()
                .icon(&icons::COMPACT)
                .off(!enabled)
                .on_press(move |s: &mut Screen, tx: &mut Tx| {
                    if let Some(slot) = slot.filter(|&id| s.shell.shown() == Some(id) && s.shell.can_compact(id)) {
                        s.studio.composer = None;
                        s.act(Action::Compact { slot }, tx);
                        s.back_to_field(tx);
                    }
                })
                .build()
                .key("compact-context")
                .description(detail),
        )
        .child(small(detail, on.mute).w(0.).grow(1.).truncate().a11y_hidden())
}

pub(super) fn menu(s: &Screen, on: &Ground, high: f32) -> Option<El> {
    let lang = on.lang;
    let menu = s.studio.composer?;
    let mut list = col()
        .key("composer-menu")
        .w_full()
        .gap(2.)
        .pr(4.)
        .max_h(((high - 406.) / 39.).floor().clamp(3., 7.) * 39. + 1.)
        .scroll(ScrollSpec::default());
    match menu {
        Menu::Models(_) => return None,
        Menu::Permissions => return Some(super::permissions::menu(s, on, high)),
        Menu::Add => {
            list = list
                .child(compact_action(s, on))
                .child(el().h(1.).w_full().fill(on.line))
                .child(
                    entry(
                        on,
                        lang.text("แนบรูปภาพ"),
                        "PNG, JPEG, WebP, GIF",
                        &icons::PHOTO,
                        1,
                        false,
                    )
                    .on_press(|s: &mut Screen, tx: &mut Tx| pick(s, true, tx)),
                )
                .child(
                    entry(
                        on,
                        lang.text("แนบไฟล์"),
                        lang.text("ส่งข้อความในไฟล์ หรืออ้างอิงไฟล์ไบนารีด้วยพาธ"),
                        &icons::ATTACH,
                        0,
                        false,
                    )
                    .on_press(|s: &mut Screen, tx: &mut Tx| pick(s, false, tx)),
                )
                .child(
                    entry(
                        on,
                        lang.text("เครื่องมือทั้งหมด"),
                        lang.text("เลือกเครื่องมือและรายการโปรด"),
                        &icons::GRID,
                        3,
                        false,
                    )
                    .on_press(|s: &mut Screen, tx: &mut Tx| s.visit(View::Abilities, tx)),
                )
                .child(el().h(1.).w_full().fill(on.line));
            for (i, (name, desc, icon)) in TASKS.into_iter().enumerate() {
                let (name, desc) = (lang.text(name), lang.text(desc));
                list = list.child(entry(on, name, desc, icon, i, false).on_press(
                    move |s: &mut Screen, tx: &mut Tx| {
                        s.studio.composer = None;
                        s.insert(
                            &if lang.english() {
                                desc.to_string()
                            } else {
                                format!("ช่วย{desc}")
                            },
                            tx,
                        );
                    },
                ));
            }
        }
        Menu::Mode => {
            for (i, (mode, desc, icon)) in [
                (Mode::Build, lang.text("ลงมือทำตามคำขอและสิทธิ์ที่อนุมัติ"), &icons::TERMINAL),
                (Mode::Plan, lang.text("วางแผนอย่างเดียว ไม่รันคำสั่งหรือแก้ไฟล์"), &icons::LIST),
                (Mode::Goal, lang.text("ลงมือทำและเรียกโมเดลเพิ่มเพื่อตรวจผล"), &icons::GOAL),
            ]
            .into_iter()
            .enumerate()
            {
                list = list.child(
                    entry(
                        on,
                        &format!("{} mode", short(mode)),
                        desc,
                        icon,
                        i,
                        s.shell.composer().mode == mode,
                    )
                    .on_press(move |s: &mut Screen, tx: &mut Tx| {
                        let slot = s.shell.shown();
                        let mut options = s.shell.composer().clone();
                        options.mode = mode;
                        s.studio.composer = None;
                        s.act(Action::Compose { slot, options }, tx);
                        s.back_to_field(tx);
                    }),
                );
            }
            list = list
                .child(el().h(1.).w_full().fill(on.line))
                .child(
                    entry(
                        on,
                        lang.text("ทีมเอเจนต์"),
                        lang.text("เลือกเอเจนต์หรือทีมที่บันทึกไว้"),
                        &icons::BOT,
                        4,
                        false,
                    )
                    .on_press(|s: &mut Screen, tx: &mut Tx| s.visit(View::Agents, tx)),
                )
                .child(
                    entry(
                        on,
                        lang.text("ตั้งค่า Swarm"),
                        lang.text("เลือกสมาชิก จำนวนและความลึก"),
                        &super::dashboard::ICON,
                        5,
                        false,
                    )
                    .on_press(|s: &mut Screen, tx: &mut Tx| s.visit(View::Team, tx)),
                );
            if super::studio::team_header(s.shell.draft(s.shell.shown())).is_some() {
                list = list.child(
                    entry(
                        on,
                        lang.text("ใช้ Waja คนเดียว"),
                        lang.text("ยกเลิกทีมและเก็บข้อความไว้"),
                        &icons::CHAT,
                        6,
                        false,
                    )
                    .on_press(|s: &mut Screen, tx: &mut Tx| {
                        let slot = s.shell.shown();
                        let text = s.shell.draft(slot).split_once('\n').map_or("", |(_, t)| t).to_owned();
                        s.studio.composer = None;
                        s.act(Action::Type { slot, text }, tx);
                        s.back_to_field(tx);
                    }),
                );
            }
        }
    }
    Some(
        col()
            .w_full()
            .gap(6.)
            .child(list.scroll_bar_styled(on.bar()))
            .child(el().h(1.).w_full().fill(on.line)),
    )
}

pub(super) fn tray(s: &Screen, on: &Ground) -> Option<El> {
    let lang = on.lang;
    if s.studio.dropping {
        return Some(
            row()
                .w_full()
                .h(40.)
                .center()
                .radius(8.)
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
        if let Some(img) = image.then(|| s.host.as_ref()?.thumbnail(path, None)).flatten() {
            let preview = path.clone();
            let pictures = pictures.clone();
            let picture = el()
                .size(64., 64.)
                .radius(10.)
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
            // Keep the entire hit target inside the scrolling tray, above the photo.
            let close = el()
                .absolute(46., 0.)
                .size(32., 32.)
                .role("button")
                .label(label)
                .focusable(true)
                .tab_always(true)
                .center()
                .child(
                    el().size(22., 22.)
                        .radius(11.)
                        .fill(on.paper)
                        .border(1., on.line)
                        .center()
                        .child(rune::icon(&icons::CLOSE, 14.).color(on.ink).a11y_hidden()),
                )
                .on_press(remove_file);
            return el().size(78., 78.).pt(14.).child(picture).child(close);
        }
        let kind = extension
            .as_deref()
            .filter(|ext| !ext.is_empty() && ext.len() <= 12)
            .map(str::to_ascii_uppercase)
            .unwrap_or_else(|| lang.text("ไฟล์").to_owned());
        row()
            .w(208.)
            .h(92.)
            .padding(5.)
            .gap(6.)
            .items_center()
            .radius(10.)
            .border(1., on.line)
            .fill(on.field)
            .child(
                row()
                    .grow(1.)
                    .w(0.)
                    .gap(7.)
                    .items_center()
                    .px(3.)
                    .child(
                        el().size(32., 38.)
                            .radius(crate::look::radius::CONTROL)
                            .fill(on.paper)
                            .center()
                            .child(parts::icon(if image { &icons::PHOTO } else { &icons::ATTACH }, on.mute)),
                    )
                    .child(
                        col()
                            .grow(1.)
                            .w(0.)
                            .gap(4.)
                            .child(small(parts::honest(name), on.ink).w_full().truncate_middle())
                            .child(small(kind, on.mute).w_full().truncate()),
                    ),
            )
            .child(
                parts::button(on, Kind::Plain, label)
                    .small()
                    .round(&icons::CLOSE)
                    .on_press(remove_file)
                    .build(),
            )
    });
    Some(
        row()
            .key("attachments")
            .w_full()
            .max_w_full()
            .scroll_x()
            .child(row().gap(7.).items_center().children(cards)),
    )
}
