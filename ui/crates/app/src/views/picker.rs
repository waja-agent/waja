//! Model and generation settings for the current chat. The setup page owns provider defaults.
use super::{
    composer::{self, Menu},
    parts::line,
    window::Screen,
};
use crate::{
    look::{self, Ground},
    shell::{Action, Page, Step},
    words,
};
use rune::color::Color;
use rune::{El, Tx, el, row};
use rune_kit::{MenuEntry, MenuItem};
use waja_protocol::Inference;

const KEY: &str = "model-picker";
const EFFORTS: &str = "effort-picker";
pub(super) const EFFORT: [(Option<&str>, &str); 5] = [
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
        .or_else(|| s.shell.usual_model(s.shell.shown()))
        .unwrap_or(lang.text(words::MODEL))
}

/// How hard the model of the chat's agent is to think. That says nothing of another model that the user picked.
fn own_effort(s: &Screen) -> Option<&str> {
    let slot = s.shell.shown();
    let agent = super::agents::of(s, s.shell.chat(slot?))?;
    let picked = s.shell.composer().inference.model.as_deref();
    if picked.is_some() && picked != s.shell.usual_model(slot) {
        return None;
    }
    Some(agent.settings.model.effort.as_str()).filter(|effort| !effort.is_empty())
}

fn chosen_effort(s: &Screen) -> Option<&str> {
    let chosen = s.shell.composer().inference.effort.as_deref();
    chosen
        .or_else(|| own_effort(s))
        .or_else(|| s.shell.kept_effort(s.shell.shown()))
}

fn effort(s: &Screen) -> &'static str {
    EFFORT
        .into_iter()
        .find(|(e, _)| *e == chosen_effort(s))
        .map_or("Auto", |(_, label)| label)
}

/// Who the model is from, by the name that the setup shows.
fn provider(s: &Screen) -> Option<&str> {
    let id = s.shell.setup()?.provider.as_str();
    let known = s.shell.providers().iter().find(|provider| provider.name == id);
    Some(known.map_or(id, |provider| provider.title.as_str())).filter(|name| !name.is_empty())
}

pub(super) fn button(s: &Screen, on: &Ground, width: f32) -> El {
    let lang = on.lang;
    let model = current(s);
    let options = &s.shell.composer().inference;
    let open = matches!(s.studio.composer, Some(Menu::Models(_)));
    let from = provider(s).filter(|_| width >= 700.);
    let from = from.map(|from| {
        [
            line(from.to_string(), on.faint).shrink().truncate_fade().a11y_hidden(),
            composer::slash(on, 5.25, 5.16),
        ]
    });
    let words = row()
        .shrink()
        .min_w(0.)
        .items_center()
        .children(from.into_iter().flatten())
        .child(line(name(model).to_string(), on.ink).shrink().truncate_fade())
        .children(options.fast.then(|| el().size(6., 6.).ml(6.).radius(3.).fill(on.good)));
    let button = composer::trigger(on, open, words)
        .label(format!("{} · {}", name(model), lang.text(words::CHANGE_MODEL)))
        .description(format!(
            "{} · Effort {} · Fast mode {}",
            model,
            effort(s),
            if options.fast { "on" } else { "off" }
        ))
        .min_w(45.)
        .max_w((width - 365.).clamp(80., 300.))
        .on_press(|s: &mut Screen, tx: &mut Tx| {
            if matches!(s.studio.composer, Some(Menu::Models(_))) {
                s.studio.composer = None;
            } else {
                s.studio.composer = Some(Menu::Models(None));
                s.act(Action::LoadModels, tx);
            }
        });
    let button = if open {
        button
    } else {
        button.help(model.to_string()).help_above()
    };
    rune_kit::Menu::new(KEY).trigger(button).build_trigger(&on.kit)
}

/// How hard the model thinks, as a control of its own once it was chosen.
pub(super) fn effort_button(s: &Screen, on: &Ground) -> Option<El> {
    chosen_effort(s)?;
    let open = s.studio.composer == Some(Menu::Efforts);
    let button = composer::trigger(on, open, line(effort(s), on.mute))
        .label(format!("Effort · {}", effort(s)))
        .on_press(|s: &mut Screen| composer::toggle(s, Menu::Efforts));
    Some(rune_kit::Menu::new(EFFORTS).trigger(button).build_trigger(&on.kit))
}

fn efforts(s: &Screen) -> impl Iterator<Item = MenuItem> {
    let now = effort(s);
    // without a choice of the user the one of the agent counts, so nothing is left to the model there
    let own = own_effort(s).is_some();
    let all = EFFORT.into_iter().filter(move |(value, _)| value.is_some() || !own);
    all.map(move |(value, label)| {
        MenuItem::new(label)
            .checked(label == now)
            .on_select_tx(move |s: &mut Screen, tx: &mut Tx| {
                s.studio.composer = None;
                let (slot, effort) = (s.shell.shown(), value.map(String::from));
                s.act(Action::SetEffort { slot, effort }, tx);
                s.back_to_field(tx);
            })
    })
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
            let usual = s.shell.usual_model(s.shell.shown()) == Some(&model);
            change(s, tx, |opts| opts.model = (!usual).then(|| model.clone()));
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
        .size(28., 16.)
        .radius(8.)
        .items_center()
        .px(2.)
        .fill(if fast { blue } else { on.edge })
        .children(fast.then(|| el().grow(1.)))
        .child(el().size(12., 12.).radius(6.).fill(Color::WHITE));
    row()
        .role("switch")
        .checked(fast)
        .label("Enable fast mode")
        .help(lang.text("ขอ Priority จากผู้ให้บริการที่รองรับ อาจมีค่าใช้จ่ายเพิ่ม"))
        .focusable(true)
        .tab_always(true)
        .w_full()
        .h(28.)
        .items_center()
        .pl(12.)
        .pr(6.)
        .radius(look::radius::SMALL)
        .hover(on.hover())
        .on_press(|s: &mut Screen, tx: &mut Tx| change(s, tx, |o| o.fast = !o.fast))
        .child(line("Enable fast mode", on.ink))
        .child(el().grow(1.))
        .child(track)
}

pub(super) fn overlay(s: &Screen, on: &Ground, over: &mut Vec<El>) {
    let lang = on.lang;
    let open = match s.studio.composer {
        Some(Menu::Models(open)) => open,
        Some(Menu::Efforts) => {
            let menu = composer::list(EFFORTS).label("Effort");
            return efforts(s).fold(menu, rune_kit::Menu::item).build_overlay(&on.kit, over);
        }
        _ => return,
    };
    let selected = current(s);
    let blue = Color::srgb(if on.kit.dark { 0x64a9ff } else { 0x1674ed });
    let mut menu = composer::list(KEY)
        .label(lang.text(words::CHANGE_MODEL))
        .min_width(222.)
        .max_width(300.);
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
    let efforts = efforts(s).map(MenuEntry::item).collect();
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
    menu = menu
        .separator()
        .item(submenu("Effort", Sub::Effort, efforts, open).shortcut(effort(s)))
        .separator()
        .item(submenu("More models", Sub::More, rest, open));
    // a plan that the user signs in to takes no other tier
    let own_tier = s
        .shell
        .setup()
        .is_some_and(|setup| s.shell.takes_sign_in(&setup.provider));
    if !own_tier {
        menu =
            menu.separator()
                .group_label("Fast mode")
                .custom(fast_switch(on, s.shell.composer().inference.fast, blue));
    }
    menu.build_overlay(&on.kit, over);
}
