//! What a room is, beside it: its name, its folder and who is in it. All of it can be changed there, and each
//! change is kept at once, one after the other.

use std::collections::VecDeque;

use rune::{El, LiveRegion, ScrollSpec, TextEdit, Tx, col, el, row, text};
use rune_kit::{ScrollBar, TextInput};
use waja_protocol::{AgentNow, Doing, RoomItem, RoomSave};

use super::form::{LENGTH, MOST, offered};
use crate::card::tilde;
use crate::look::{self, Ground, Look};
use crate::shell::{Action, RoomView};
use crate::views::agents;
use crate::views::panel::Tab;
use crate::views::parts::{self, Kind, icons, line, lines, small, strong};
use crate::views::sure::Sure;
use crate::views::window::Screen;
use crate::words;

/// All of it.
pub(in crate::views) const PANE: &str = "room-settings";
const NAME: &str = "room-settings-name";
const ADDS: &str = "room-settings-adds";
const HEAD: f32 = 48.;
const SIDE: f32 = 20.;
/// What a row has around it that can be pressed, so that its words begin where the others do.
const AROUND: f32 = 8.;

/// What the window knows of the settings beside what the shell does.
#[derive(Default)]
pub(super) struct Settings {
    name: Typed,
    /// Whether those that can be added are seen.
    adds: bool,
    /// What the user has changed and is not on its way yet, with the room that it is about.
    waits: VecDeque<(String, Change)>,
    sent: Option<(String, Change)>,
    /// What was not kept, with the room, and why.
    wrong: Option<(String, Place, String)>,
}

/// A text of the room while it is changed.
#[derive(Default)]
struct Typed {
    of: String,
    /// What the room had when the field was filled.
    kept: String,
    edit: TextEdit,
}

impl Typed {
    /// Another text for the field, when another room is seen by now or this one has got another. What the
    /// user has typed stays.
    fn anew(&self, room: &str, kept: &str) -> Option<TextEdit> {
        let typed = self.edit.text.trim();
        let goes = self.of != room || (self.kept != kept && (typed == self.kept || typed == kept));
        goes.then(|| {
            let mut edit = TextEdit::new(kept);
            edit.focused = self.edit.focused && self.of == room;
            edit.set_caret(edit.text.len());
            edit
        })
    }
}

/// Something that the user has changed.
#[derive(Clone, Debug, PartialEq)]
enum Change {
    Name(String),
    /// An agent comes into the room.
    In(String),
    Out(String),
    /// Who answers when nobody is called.
    Lead(String),
}

/// Where in the settings something stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Place {
    Name,
    Members,
}

impl Change {
    fn place(&self) -> Place {
        match self {
            Change::Name(_) => Place::Name,
            Change::In(_) | Change::Out(_) | Change::Lead(_) => Place::Members,
        }
    }

    fn makes(&self, room: &mut RoomSave) {
        match self {
            Change::Name(name) => room.name.clone_from(name),
            Change::In(id) if room.agents.len() < MOST && !room.agents.contains(id) => room.agents.push(id.clone()),
            Change::Out(id) if room.agents.len() > 1 => room.agents.retain(|one| one != id),
            Change::Lead(id) => room.lead.clone_from(id),
            Change::In(_) | Change::Out(_) => {}
        }
        // somebody has to answer
        if !room.agents.contains(&room.lead) {
            room.lead = room.agents.first().cloned().unwrap_or_default();
        }
    }
}

fn kept(item: &RoomItem) -> RoomSave {
    RoomSave {
        name: item.name.clone(),
        folder: item.folder.clone(),
        agents: item.agents.clone(),
        lead: item.lead.clone().unwrap_or_default(),
    }
}

impl Settings {
    /// The room as it is when everything is kept that the user has changed.
    fn will_be(&self, item: &RoomItem) -> RoomSave {
        let mut room = kept(item);
        let own = self.sent.iter().chain(&self.waits).filter(|(of, _)| *of == item.id);
        for (_, change) in own {
            change.makes(&mut room);
        }
        room
    }

    fn wrong(&self, room: &str, place: Place) -> Option<&str> {
        let own = self.wrong.as_ref().filter(|(of, at, _)| of == room && *at == place);
        own.map(|(.., why)| why.as_str())
    }
}

// ---- what the user does ----

impl Screen {
    pub(super) fn sees_settings(&self) -> bool {
        self.panel_here() == Some(Tab::Room)
    }

    /// Shows the settings of the room in the window. `adds` tells that somebody is to come into it.
    pub(in crate::views) fn opens_room_settings(&mut self, adds: bool, tx: &mut Tx) {
        self.studio.composer = None;
        self.room.settings.adds = adds;
        self.room.settings.wrong = None;
        self.shows_room_panel();
        self.act(Action::LoadAgents, tx); // there may be new ones
        if tx.by_keys() {
            tx.focus_when_shown(if adds { ADDS } else { NAME }, true);
        }
    }

    pub(super) fn toggles_room_settings(&mut self, tx: &mut Tx) {
        if self.sees_settings() {
            self.closes_room_settings(tx);
        } else {
            self.opens_room_settings(false, tx);
        }
    }

    pub(in crate::views) fn closes_room_settings(&mut self, tx: &mut Tx) {
        self.names_the_room(tx);
        self.room.settings.name = Typed::default(); // a name that cannot be is not there the next time
        self.close_panel();
        self.back_to_field(tx);
    }

    fn settings_name<R>(&self, room: &RoomItem, show: impl FnOnce(&TextEdit) -> R) -> R {
        let typed = &self.room.settings.name;
        show(typed.anew(&room.id, &room.name).as_ref().unwrap_or(&typed.edit))
    }

    fn settings_name_edit(&mut self) -> Option<&mut TextEdit> {
        let room = self.shell.room(self.shell.open_room()?)?;
        let typed = &mut self.room.settings.name;
        if let Some(edit) = typed.anew(&room.item.id, &room.item.name) {
            *typed = Typed {
                of: room.item.id.clone(),
                kept: room.item.name.clone(),
                edit,
            };
        }
        Some(&mut typed.edit)
    }

    /// The keyboard has left the name, or Enter was pressed there.
    fn names_the_room(&mut self, tx: &mut Tx) {
        let typed = &mut self.room.settings.name;
        typed.edit.finish_composition();
        let (id, name) = (typed.of.clone(), typed.edit.text.trim().to_owned());
        let Some(room) = self.shell.room(&id) else { return };
        if name == self.room.settings.will_be(room.item).name {
            return;
        }
        let wrong = match name.chars().count() {
            0 => Some("ห้องต้องมีชื่อ"),
            many if many > LENGTH => Some("ชื่อห้องยาวเกิน 80 ตัวอักษร"),
            _ => None,
        };
        match wrong {
            Some(why) => self.not_kept(id, Place::Name, why, tx),
            None => self.changes_room(id, Change::Name(name), tx),
        }
    }

    fn not_kept(&mut self, room: String, place: Place, why: &str, tx: &mut Tx) {
        let why = parts::honest(self.shell.settings().language.text(why)).to_string();
        tx.announce(why.clone(), LiveRegion::Assertive);
        if self.sees_settings() && self.shell.open_room() == Some(&room) {
            self.room.settings.wrong = Some((room, place, why));
        } else {
            self.note = Some(why);
        }
    }

    fn changes_room(&mut self, room: String, change: Change, tx: &mut Tx) {
        let settings = &mut self.room.settings;
        settings.wrong.take_if(|(_, place, _)| *place == change.place());
        settings.waits.push_back((room, change));
        self.saves_next_change(tx);
    }

    /// Each change is made to the room as it is after the one before, so that none undoes another.
    fn saves_next_change(&mut self, tx: &mut Tx) {
        while self.room.settings.sent.is_none() && !self.shell.saving_room() {
            let Some((id, change)) = self.room.settings.waits.pop_front() else {
                return;
            };
            let Some(before) = self.shell.room(&id).map(|room| kept(room.item)) else {
                continue; // it is gone
            };
            let mut save = before.clone();
            change.makes(&mut save);
            if save != before {
                self.room.settings.sent = Some((id.clone(), change));
                self.act(Action::SaveRoom { id: Some(id), save }, tx);
            }
        }
    }

    /// Something has happened: a change may be kept by now, or refused.
    pub(in crate::views) fn room_settings_go_on(&mut self, tx: &mut Tx) {
        if self.shell.saving_room() {
            return;
        }
        if let Some((room, change)) = self.room.settings.sent.take()
            && let Some(why) = self.shell.take_unsaved_room()
        {
            self.not_kept(room, change.place(), &why, tx);
        }
        self.saves_next_change(tx);
    }

    /// Asks first when the agent has something to do in the room, as that ends then.
    fn takes_out(&mut self, room: String, agent: String, tx: &mut Tx) {
        let now = self.shell.room(&room).and_then(|room| room.now);
        if now.is_some_and(|now| now.agents.iter().any(|one| one.agent == agent)) {
            self.sure = Some(Sure::TakeOut { room, agent });
        } else {
            self.takes_out_now(room, agent, tx);
        }
    }

    pub(in crate::views) fn takes_out_now(&mut self, room: String, agent: String, tx: &mut Tx) {
        self.changes_room(room, Change::Out(agent), tx);
    }
}

/// For a picture: the settings are open, with those that can be added.
pub(in crate::views) fn opened(s: &mut Screen) {
    s.room.settings.adds = true;
    s.shows_room_panel();
}

// ---- how it looks ----

/// `alone` tells that the room is not seen beside it. `touch` tells that no pointer can rest on anything.
pub(in crate::views) fn pane(s: &Screen, look: &Look, alone: bool, touch: bool) -> El {
    let on = &look.window;
    let Some(room) = s.room_here() else { return el() };
    let will_be = s.room.settings.will_be(room.item);
    let rule = el()
        .w_full()
        .px(AROUND)
        .child(el().w_full().h(1.).fill(on.soft_border()));
    let body = col()
        .key("room-settings-body")
        .w_full()
        .grow(1.)
        .min_h(0.)
        .px(SIDE - AROUND)
        .pt(20.)
        .pb(24.)
        .gap(24.)
        .scroll(ScrollSpec::default())
        .child(name(s, on, room.item, &will_be).px(AROUND))
        .child(folder(s, on, room.item).px(AROUND))
        .child(members(s, on, &room, &will_be, touch))
        .child(rule)
        .child(goes(on, room.item).px(AROUND))
        .scroll_bar_styled(on.bar());
    col()
        .key(PANE)
        .role("group")
        .label(on.lang.text("ตั้งค่าห้อง"))
        .w_full()
        .h_full()
        .child(head(on, alone))
        .child(el().w_full().h(1.).fill(on.soft_border()))
        .child(body)
}

fn head(on: &Ground, alone: bool) -> El {
    let lang = on.lang;
    let button = |name: &'static str, icon| {
        parts::button(on, Kind::Plain, lang.text(name))
            .ghost()
            .round(icon)
            .on_press(|s: &mut Screen, tx: &mut Tx| s.closes_room_settings(tx))
            .build()
    };
    row()
        .w_full()
        .h(HEAD)
        .pl(if alone { 12. } else { SIDE })
        .pr(12.)
        .gap(8.)
        .items_center()
        .window_drag_only()
        .children(alone.then(|| button("กลับไปที่ห้อง", &icons::BACK)))
        .child(
            text(lang.text("ตั้งค่าห้อง"))
                .role("heading")
                .font(look::medium(look::TEXT))
                .color(on.ink)
                .truncate_fade()
                .grow(1.)
                .w(0.),
        )
        .children((!alone).then(|| button("ปิดแผง", &icons::CLOSE)))
}

fn part() -> El {
    col().w_full().gap(8.)
}

fn label(on: &Ground, name: &'static str) -> El {
    strong(on.lang.text(name), on.ink).a11y_hidden()
}

/// Why something here was not kept.
fn wrong(on: &Ground, why: Option<&str>) -> Option<El> {
    why.map(|why| lines(why.to_owned(), on.bad).wrap_anywhere().selectable(true))
}

/// The faces of those that are in the room, as one picture of it.
fn faces(s: &Screen, on: &Ground, agents: &[String]) -> El {
    /// So many have room there.
    const MANY: usize = 4;
    const SIZE: f32 = 72.;
    let some = &agents[..agents.len().min(MANY)];
    let size = match some.len() {
        0 | 1 => 44.,
        2 => 32.,
        _ => 26.,
    };
    let face = |id: &String| agents::face(s, Some(id), id, size);
    let all = some.chunks(2).map(|two| row().gap(4.).children(two.iter().map(face)));
    col()
        .size(SIZE, SIZE)
        .center()
        .gap(4.)
        .radius(look::radius::CARD)
        .fill(on.said())
        .a11y_hidden()
        .children(all)
}

fn name(s: &Screen, on: &Ground, item: &RoomItem, will_be: &RoomSave) -> El {
    let lang = on.lang;
    let why = s.room.settings.wrong(&item.id, Place::Name);
    let input = s.settings_name(item, |edit| {
        TextInput::new(edit)
            .label(lang.text("ชื่อห้อง"))
            .description(why.unwrap_or_default().to_owned())
            .invalid(why.is_some())
            .width(None)
            .on_edit_opt(Screen::settings_name_edit)
            .on_change(|s: &mut Screen, _: &mut Tx| {
                s.room.settings.wrong.take_if(|(_, place, _)| *place == Place::Name);
            })
            .on_submit(Screen::names_the_room)
            .on_focus_change(|s: &mut Screen, focused, tx: &mut Tx| {
                if !focused {
                    s.names_the_room(tx);
                }
            })
    });
    let name = part()
        .grow(1.)
        .w(0.)
        .child(label(on, "ชื่อห้อง"))
        .child(parts::field(on, input).key(NAME).w_full())
        .children(wrong(on, why));
    row()
        .w_full()
        .gap(16.)
        .items_start()
        .child(faces(s, on, &will_be.agents))
        .child(name)
}

fn folder(s: &Screen, on: &Ground, item: &RoomItem) -> El {
    part()
        .child(label(on, words::FOLDER))
        .child(parts::folder_text(
            on,
            "room-settings-folder",
            &tilde(&item.folder, &s.home),
        ))
        .child(lines(on.lang.text("เปลี่ยนโฟลเดอร์ของห้องที่สร้างแล้วไม่ได้"), on.mute))
}

fn members(s: &Screen, on: &Ground, room: &RoomView, will_be: &RoomSave, touch: bool) -> El {
    let lang = on.lang;
    let settings = &s.room.settings;
    let all = will_be.agents.iter().map(|id| member(s, on, room, will_be, id, touch));
    let adds = settings.adds;
    let add = row()
        .key(ADDS)
        .role("button")
        .label(lang.text("เพิ่มสมาชิก"))
        .expanded(adds)
        .focusable(true)
        .tab_always(true)
        .w_full()
        .h(44.)
        .px(AROUND)
        .gap(10.)
        .items_center()
        .radius(look::radius::CONTROL)
        .focus_ring(2., -2., on.focus())
        .hover(on.hover())
        .press(on.press())
        .on_press(|s: &mut Screen| s.room.settings.adds = !s.room.settings.adds)
        .child(
            el().size(28., 28.)
                .center()
                .radius(14.)
                .fill(on.said())
                .child(rune::icon(&icons::NEW, 16.).color(on.icon_mute()).a11y_hidden()),
        )
        .child(line(lang.text("เพิ่มสมาชิก"), on.ink).grow(1.).w(0.))
        .child(
            rune::icon(if adds { &icons::UNFOLDED } else { &icons::FOLD }, 14.)
                .color(on.icon_mute())
                .a11y_hidden(),
        );
    part()
        .child(
            row()
                .w_full()
                .px(AROUND)
                .items_center()
                .child(strong(lang.text("สมาชิก"), on.ink).role("heading").grow(1.))
                .child(small(format!("{}/{MOST}", will_be.agents.len()), on.mute)),
        )
        .child(
            col()
                .w_full()
                .children(all)
                .child(add)
                .children(adds.then(|| others(s, on, room.item, will_be))),
        )
        .children(wrong(on, settings.wrong(&room.item.id, Place::Members)).map(|why| why.px(AROUND)))
}

/// What an agent does in the room now, if it does anything.
fn state(on: &Ground, room: &RoomView, id: &str) -> Option<(&'static str, rune::Color)> {
    let all = room.now.iter().flat_map(|now| &now.agents);
    let own: Vec<&AgentNow> = all.filter(|now| now.agent == id).collect();
    let does = |doing| own.iter().any(|now| now.doing == doing);
    let (says, ink) = if does(Doing::Waits) {
        (words::NEEDS_YOU, on.wait)
    } else if does(Doing::Works) {
        (words::STEP_RUNS, on.selection())
    } else if does(Doing::Queued) {
        ("รอคิว", on.mute)
    } else {
        return None;
    };
    Some((on.lang.text(says), ink))
}

fn member(s: &Screen, on: &Ground, room: &RoomView, will_be: &RoomSave, id: &str, touch: bool) -> El {
    let lang = on.lang;
    let name = agents::who(s, Some(id), id).0;
    let leads = will_be.lead == id;
    let state = state(on, room, id);
    let about = match (state, leads) {
        (Some((says, _)), true) => format!("{} · {says}", lang.text("ตัวหลักของห้อง")),
        (Some((says, _)), false) => says.to_owned(),
        (None, true) => lang.text("ตัวหลักของห้อง").to_owned(),
        (None, false) => String::new(),
    };
    let own = id.to_owned();
    let page = row()
        .key(format!("member-of-room-{id}"))
        .role("button")
        .label(name.to_owned())
        .description(about)
        .focusable(true)
        .tab_always(true)
        .grow(1.)
        .w(0.)
        .h_full()
        .gap(10.)
        .items_center()
        .focus_ring(2., -2., on.focus())
        .radius(look::radius::CONTROL)
        .on_press(move |s: &mut Screen, tx: &mut Tx| s.open_agent(&own, tx.by_keys(), tx))
        .child(agents::face(s, Some(id), id, 28.))
        .child(line(name.to_owned(), on.ink).truncate_fade().shrink().min_w(0.))
        .children(leads.then(|| rune::icon(&icons::LEAD, 16.).color(on.wait).a11y_hidden()))
        .children(state.map(|(says, ink)| {
            row()
                .gap(6.)
                .items_center()
                .a11y_hidden()
                .child(el().size(6., 6.).radius(3.).fill(ink))
                .child(small(says, on.mute))
        }));
    let rest = if touch { 1. } else { 0. };
    let (of, own) = (room.item.id.clone(), id.to_owned());
    let lead = (!leads).then(|| {
        parts::button(on, Kind::Plain, lang.lets_lead(name))
            .ghost()
            .round(&icons::LEAD)
            .on_press(move |s: &mut Screen, tx: &mut Tx| s.changes_room(of.clone(), Change::Lead(own.clone()), tx))
            .build()
            .group_opacity(rest, 1.)
    });
    let (of, own) = (room.item.id.clone(), id.to_owned());
    let out = (will_be.agents.len() > 1).then(|| {
        parts::button(on, Kind::Plain, lang.takes_out(name))
            .ghost()
            .round(&icons::CLOSE)
            .on_press(move |s: &mut Screen, tx: &mut Tx| s.takes_out(of.clone(), own.clone(), tx))
            .build()
            .group_opacity(rest, 1.)
    });
    row()
        .key(format!("member-row-{id}"))
        .w_full()
        .h(44.)
        .px(AROUND)
        .gap(4.)
        .items_center()
        .hover_group()
        .radius(look::radius::CONTROL)
        .hover(on.hover())
        .child(page)
        .children(lead)
        .children(out)
}

/// Those that can come into the room.
fn others(s: &Screen, on: &Ground, item: &RoomItem, will_be: &RoomSave) -> El {
    let lang = on.lang;
    let full = will_be.agents.len() >= MOST;
    let ids = offered(s).into_iter().filter(|id| !will_be.agents.contains(id));
    let all: Vec<El> = ids.map(|id| other(s, on, item, &id, full)).collect();
    let says = if full {
        Some("ห้องมีได้ไม่เกิน 8 ตัว")
    } else if all.is_empty() {
        Some("เอเจนต์ทุกตัวอยู่ในห้องนี้แล้ว")
    } else {
        None
    };
    col()
        .key("room-others")
        .role("group")
        .label(lang.text("เอเจนต์ที่เพิ่มได้"))
        .w_full()
        .children(says.map(|says| small(lang.text(says), on.mute).wrap().w_full().px(AROUND).py(6.)))
        .children(all)
}

fn other(s: &Screen, on: &Ground, item: &RoomItem, id: &str, off: bool) -> El {
    let (of, own) = (item.id.clone(), id.to_owned());
    let name = agents::who(s, Some(id), id).0;
    let row = row()
        .key(format!("adds-{id}"))
        .role("button")
        .label(name.to_owned())
        .w_full()
        .h(40.)
        .pl(26.)
        .pr(8.)
        .gap(10.)
        .items_center()
        .radius(look::radius::CONTROL)
        .child(agents::face(s, Some(id), id, 22.))
        .child(line(name.to_owned(), on.ink).truncate_fade().grow(1.).w(0.))
        .child(rune::icon(&icons::NEW, 16.).color(on.icon_mute()).a11y_hidden());
    if off {
        return row.disabled(true).opacity(0.45);
    }
    row.focusable(true)
        .tab_always(true)
        .focus_ring(2., -2., on.focus())
        .hover(on.hover())
        .press(on.press())
        .on_press(move |s: &mut Screen, tx: &mut Tx| s.changes_room(of.clone(), Change::In(own.clone()), tx))
}

fn goes(on: &Ground, item: &RoomItem) -> El {
    let id = item.id.clone();
    let button = parts::button(on, Kind::Danger, on.lang.text("ลบห้อง"))
        .small()
        .icon(&icons::DELETE)
        .on_press(move |s: &mut Screen| s.sure = Some(Sure::DeleteRoom { id: id.clone() }))
        .build();
    row().w_full().child(button)
}
