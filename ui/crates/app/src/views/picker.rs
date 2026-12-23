//! Model and generation settings for the current chat. The setup page owns provider defaults.
use super::{
    composer::Menu,
    parts::{icons, small},
    window::Screen,
};
use crate::{
    look::Ground,
    shell::{Action, Page, Step},
    words,
};
use rune::color::Color;
use rune::{El, Tx, el, row};
use rune_kit::{MenuCheckPlacement, MenuEntry, MenuItem, Placement};
use waja_protocol::Inference;

const KEY: &str = "model-picker";
const EFFORT: [(Option<&str>, &str); 5] = [
    (None, "Auto"),
    (Some("low"), "Low"),
    (Some("medium"), "Medium"),
    (Some("high"), "High"),
    (Some("xhigh"), "Extra"),
];

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Sub {
    Effort,
    More,
}

pub(super) fn name(id: &str) -> &str {
    match id {
        "claude-opus-5-5" => "Opus 5.5",
        "claude-sonnet-5-5" => "Sonnet 5.5",
        "agilis-1" => "Agilis 1",
        _ => id,
    }
}

fn current(s: &Screen) -> &str {
    let lang = s.shell.settings().language;
    s.shell
        .composer()
        .inference
        .model
        .as_deref()
        .or_else(|| s.shell.setup().map(|v| v.model.as_str()))
        .filter(|m| !m.is_empty())
        .unwrap_or(lang.text(words::MODEL))
}

fn effort(s: &Screen) -> &'static str {
    EFFORT
        .into_iter()
        .find(|(e, _)| *e == s.shell.composer().inference.effort.as_deref())
        .map_or("Auto", |(_, label)| label)
}

pub(super) fn button(s: &Screen, on: &Ground, width: f32) -> El {
    let lang = on.lang;
    let model = current(s);
    let options = &s.shell.composer().inference;
    let open = matches!(s.studio.composer, Some(Menu::Models(_)));
    let fill = if open { on.pressed(on.paper) } else { on.paper };
    let button = row()
        .role("button")
        .label(format!("{} · {}", name(model), lang.text(words::CHANGE_MODEL)))
        .description(format!(
            "{} · Effort {} · Fast mode {}",
            model,
            effort(s),
            if options.fast { "on" } else { "off" }
        ))
        .expanded(open)
        .focusable(true)
        .tab_always(true)
        .h(28.)
        .min_w(45.)
        .max_w((width - 365.).clamp(72., 210.))
        .px(8.)
        .gap(4.)
        .radius(crate::look::radius::CONTROL)
        .items_center()
        .fill(fill)
        .hover_fill(on.touched(on.paper))
        .press_fill(on.pressed(on.paper))
        .on_press(|s: &mut Screen, tx: &mut Tx| {
            if matches!(s.studio.composer, Some(Menu::Models(_))) {
                s.studio.composer = None;
            } else {
                s.studio.composer = Some(Menu::Models(None));
                s.act(Action::LoadModels, tx);
            }
        })
        .child(
            small(name(model).to_string(), on.mute)
                .truncate_middle()
                .help_when_truncated(model.to_string()),
        )
        .children((width >= 480. && options.effort.is_some()).then(|| small(effort(s), on.mute).a11y_hidden()))
        .child(rune::icon(&icons::UNFOLDED, 12.).color(on.mute))
        .children(options.fast.then(|| el().size(6., 6.).radius(3.).fill(on.good)));
    rune_kit::Menu::new(KEY).trigger(button).build_trigger(&on.kit)
}

fn change(s: &mut Screen, tx: &mut Tx, f: impl FnOnce(&mut Inference)) {
    let mut options = s.shell.composer().clone();
    f(&mut options.inference);
    s.studio.composer = None;
    s.act(
        Action::Compose {
            slot: s.shell.shown(),
            options,
        },
        tx,
    );
    s.back_to_field(tx);
}

fn model_item(id: &str, selected: &str) -> MenuItem {
    let model = id.to_owned();
    MenuItem::new(name(id))
        .help(id)
        .checked(selected == id)
        .on_select_tx(move |s: &mut Screen, tx: &mut Tx| {
            let default = s.shell.setup().is_some_and(|v| v.model == model);
            change(s, tx, |opts| opts.model = (!default).then(|| model.clone()));
        })
}

fn submenu(label: &str, sub: Sub, entries: Vec<MenuEntry>, open: Option<Sub>) -> MenuItem {
    MenuItem::new(label)
        .submenu(entries, open == Some(sub))
        .on_submenu(move |s: &mut Screen, show| {
            if let Some(Menu::Models(active)) = &mut s.studio.composer {
                if show {
                    *active = Some(sub);
                } else if *active == Some(sub) {
                    *active = None;
                }
            }
        })
}

fn fast_switch(on: &Ground, fast: bool, blue: Color) -> El {
    let lang = on.lang;
    let track = row()
        .size(32., 19.)
        .radius(10.)
        .items_center()
        .px(2.)
        .fill(if fast { blue } else { on.edge })
        .children(fast.then(|| el().grow(1.)))
        .child(el().size(15., 15.).radius(8.).fill(Color::WHITE));
    row()
        .role("switch")
        .checked(fast)
        .label("Enable fast mode")
        .help(lang.text("ขอ Priority จากผู้ให้บริการที่รองรับ อาจมีค่าใช้จ่ายเพิ่ม"))
        .focusable(true)
        .tab_always(true)
        .w_full()
        .h(36.)
        .items_center()
        .px(9.)
        .radius(7.)
        .hover_fill(on.field)
        .on_press(|s: &mut Screen, tx: &mut Tx| change(s, tx, |o| o.fast = !o.fast))
        .child(small("Enable fast mode", on.ink))
        .child(el().grow(1.))
        .child(track)
}

pub(super) fn overlay(s: &Screen, on: &Ground, over: &mut Vec<El>) {
    let lang = on.lang;
    let Some(Menu::Models(open)) = s.studio.composer else {
        return;
    };
    let selected = current(s);
    let blue = Color::srgb(if on.kit.dark { 0x64a9ff } else { 0x1674ed });
    let mut menu = rune_kit::Menu::new(KEY)
        .label(lang.text(words::CHANGE_MODEL))
        .open(true)
        .placement(Placement::TopStart)
        .min_width(222.)
        .max_width(300.)
        .padding(7.)
        .separator_spacing(6., 6.)
        .check_placement(MenuCheckPlacement::Trailing)
        .check_color(blue)
        .on_close(|s: &mut Screen| s.studio.composer = None);
    let mut ids = Vec::new();
    if let Some(setup) = s.shell.setup().filter(|v| !v.model.is_empty()) {
        ids.push(setup.model.as_str());
    }
    for id in s.shell.models().iter().map(String::as_str) {
        if !id.trim().is_empty() && !ids.contains(&id) {
            ids.push(id);
        }
    }
    if selected != lang.text(words::MODEL) && !ids.contains(&selected) {
        ids.push(selected);
    }
    if let Some(i) = ids.iter().position(|id| *id == selected)
        && i >= 4
    {
        ids.swap(3, i);
    }
    for (i, id) in ids.iter().take(4).enumerate() {
        let mut item = model_item(id, selected);
        if *id != selected {
            let key = (b'1' + i as u8) as char;
            item = item.shortcut(key.to_string()).access_key(key);
        }
        menu = menu.item(item);
    }
    if s.shell.asks_models() {
        menu = menu.group_label(lang.text("กำลังโหลดโมเดล…"));
    } else if s.shell.no_models().is_some() {
        menu = menu.group_label(lang.text("โหลดรายชื่อไม่ได้ · ลองใหม่เมื่อเปิด"));
    }
    let efforts =
        EFFORT
            .into_iter()
            .map(|(value, label)| {
                MenuEntry::item(MenuItem::new(label).checked(label == effort(s)).on_select_tx(
                    move |s: &mut Screen, tx: &mut Tx| change(s, tx, |o| o.effort = value.map(String::from)),
                ))
            })
            .collect();
    let mut rest: Vec<_> = ids
        .iter()
        .skip(4)
        .map(|id| MenuEntry::item(model_item(id, selected)))
        .collect();
    if !rest.is_empty() {
        rest.push(MenuEntry::Separator);
    }
    rest.push(MenuEntry::item(MenuItem::new(lang.text("ตั้งค่าโมเดล")).on_select_tx(
        |s: &mut Screen, tx: &mut Tx| {
            s.studio.composer = None;
            s.act(Action::Page(Page::Setup), tx);
            s.unfold(Some(Step::Model), tx);
        },
    )));
    menu.separator()
        .item(submenu("Effort", Sub::Effort, efforts, open).shortcut(effort(s)))
        .separator()
        .item(submenu("More models", Sub::More, rest, open))
        .separator()
        .group_label("Fast mode")
        .custom(fast_switch(on, s.shell.composer().inference.fast, blue))
        .build_overlay(&on.kit, over);
}
