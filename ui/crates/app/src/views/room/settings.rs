//! What is set for a room, beside it: what it is called and what it is for, how its agents work together,
//! its folders and who is in it. All of it can be changed there, and each change is kept at once, one after
//! the other.

use std::collections::{BTreeMap, VecDeque};

use rune::{El, LiveRegion, ScrollSpec, TextEdit, Tx, col, el, row, text};
use rune_kit::ScrollBar;
use waja_protocol::{NoReply, RoomBrowser, RoomItem, RoomRules, RoomSave};

use super::form::{LENGTH, MOST};
use crate::look::{self, Ground, Look};
use crate::shell::Action;
use crate::views::panel::Tab;
use crate::views::parts::{self, Kind, icons, lines};
use crate::views::sure::Sure;
use crate::views::window::Screen;

mod fields;
mod folders;
mod history;
mod members;
mod notes;
mod routines;

pub(super) use fields::overlay;

/// What scrolls of all the settings.
const BODY: &str = "room-settings-body";
const NAME: &str = "room-settings-name";
const ADDS: &str = "room-settings-adds";
const HEAD: f32 = 48.;
const SIDE: f32 = 20.;
/// What a row has around it that can be pressed, so that its words begin where the others do.
const AROUND: f32 = 8.;

/// What the window knows of the settings beside what the shell does.
#[derive(Default)]
pub(super) struct Settings {
    /// What was typed for each room. It stays until it is kept, also while the settings are closed.
    texts: BTreeMap<(String, Text), Typed>,
    /// The room that something was typed for last.
    types_for: String,
    page: Sub,
    /// Whether those that can be added are seen, and the faces and colours of the room.
    adds: bool,
    looks: bool,
    /// For a picture: begins at the end.
    ends: bool,
    /// What the user is writing for each room to remember.
    memos: BTreeMap<String, notes::Memo>,
    /// The list that is open.
    list: Option<List>,
    /// What the user has changed and is not on its way yet, with the room that it is about.
    waits: VecDeque<(String, Change)>,
    sent: Option<(String, Change)>,
    /// What was not kept, with the room, and why.
    wrong: Option<(String, Place, String)>,
}

/// What the settings are opened for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::views) enum For {
    All,
    /// Those that are in the room.
    Members,
    /// Somebody is to come into it.
    Adds,
    Folders,
}

/// What is seen of the settings.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Sub {
    #[default]
    All,
    Folders,
    Notes,
    Routines,
}

/// The rules that are chosen in a list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum List {
    NoReply,
    AtOnce,
    Handoffs,
    Browser,
}

/// The texts of a room.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Text {
    Name,
    Title,
    Instructions,
}

impl Text {
    const ALL: [Text; 3] = [Text::Name, Text::Title, Text::Instructions];

    fn of(self, item: &RoomItem) -> &str {
        match self {
            Text::Name => &item.name,
            Text::Title => &item.rules.title,
            Text::Instructions => &item.rules.instructions,
        }
    }

    /// Why it cannot be this.
    fn wrong(self, text: &str) -> Option<&'static str> {
        match self {
            Text::Name if text.is_empty() => Some("ห้องต้องมีชื่อ"),
            Text::Name if text.chars().count() > LENGTH => Some("ชื่อห้องยาวเกิน 80 ตัวอักษร"),
            Text::Title if text.chars().count() > RoomRules::TITLE => Some("คำอธิบายยาวเกิน 80 ตัวอักษร"),
            Text::Instructions if text.len() > RoomRules::INSTRUCTIONS => Some("คำสั่งของห้องยาวเกิน 8 KB"),
            _ => None,
        }
    }
}

/// A text of a room while it is changed.
struct Typed {
    /// What the room had when the field was filled.
    kept: String,
    edit: TextEdit,
}

impl Typed {
    fn new(kept: &str, focused: bool) -> Typed {
        let mut edit = TextEdit::new(kept);
        edit.focused = focused;
        edit.set_caret(edit.text.len());
        let kept = kept.to_owned();
        Typed { kept, edit }
    }

    /// Another text for the field, when the room has got another one. What the user has typed stays.
    fn anew(&self, kept: &str) -> Option<Typed> {
        let typed = self.edit.text.trim();
        let goes = self.kept != kept && (typed == self.kept || typed == kept);
        goes.then(|| Typed::new(kept, self.edit.focused))
    }
}

/// Something that the user has changed.
#[derive(Clone, Debug, PartialEq)]
enum Change {
    Text(Text, String),
    /// An agent comes into the room.
    In(String),
    Out(String),
    /// Who answers when nobody is called.
    Lead(String),
    Look(Option<waja_protocol::Look>),
    NoReply(NoReply),
    AtOnce(u64),
    Handoffs(u64),
    Browser(RoomBrowser),
    Memory(bool),
    FolderIn(String),
    FolderOut(String),
}

/// Where in the settings something stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Place {
    Look,
    Text(Text),
    Rules,
    Memory,
    Notes,
    Routines,
    Folders,
    Members,
}

impl Change {
    fn place(&self) -> Place {
        match self {
            Change::Text(which, _) => Place::Text(*which),
            Change::In(_) | Change::Out(_) | Change::Lead(_) => Place::Members,
            Change::Look(_) => Place::Look,
            Change::NoReply(_) | Change::AtOnce(_) | Change::Handoffs(_) | Change::Browser(_) => Place::Rules,
            Change::Memory(_) => Place::Memory,
            Change::FolderIn(_) | Change::FolderOut(_) => Place::Folders,
        }
    }

    fn makes(&self, room: &mut RoomItem) {
        let rules = &mut room.rules;
        match self {
            Change::Text(Text::Name, name) => room.name.clone_from(name),
            Change::Text(Text::Title, title) => rules.title.clone_from(title),
            Change::Text(Text::Instructions, text) => rules.instructions.clone_from(text),
            Change::In(id) if room.agents.len() < MOST && !room.agents.contains(id) => room.agents.push(id.clone()),
            Change::Out(id) if room.agents.len() > 1 => room.agents.retain(|one| one != id),
            Change::Lead(id) => room.lead = Some(id.clone()),
            Change::Look(look) => rules.look.clone_from(look),
            Change::NoReply(way) => rules.no_reply = *way,
            Change::AtOnce(many) => rules.at_once = *many,
            Change::Handoffs(many) => rules.handoffs = *many,
            Change::Browser(who) => rules.browser = *who,
            Change::Memory(is) => rules.memory = *is,
            Change::FolderIn(folder) if rules.folders.len() < RoomRules::FOLDERS && !rules.folders.contains(folder) => {
                rules.folders.push(folder.clone());
            }
            Change::FolderOut(folder) => rules.folders.retain(|one| one != folder),
            Change::In(_) | Change::Out(_) | Change::FolderIn(_) => {}
        }
        // somebody has to answer
        if !room.lead.as_ref().is_some_and(|lead| room.agents.contains(lead)) {
            room.lead = room.agents.first().cloned();
        }
    }
}

/// What makes the room `after` of the one `before`: only what differs, as somebody else may have changed the
/// rest.
fn save(before: &RoomItem, after: &RoomItem) -> RoomSave {
    RoomSave {
        name: after.name.clone(),
        folder: after.folder.clone(),
        agents: after.agents.clone(),
        lead: after.lead.clone().unwrap_or_default(),
        rules: before.rules.change_to(&after.rules),
    }
}

impl Settings {
    /// The room as it is when everything is kept that the user has changed.
    fn will_be(&self, item: &RoomItem) -> RoomItem {
        let mut room = item.clone();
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

    /// The user tries once more: what was wrong there is not told any more.
    fn right_again(&mut self, place: Place) {
        self.wrong.take_if(|(_, at, _)| *at == place);
    }

    /// What is seen when they are opened.
    fn begins(&mut self, adds: bool) {
        (self.page, self.adds, self.looks) = (Sub::All, adds, false);
        (self.list, self.wrong) = (None, None);
    }
}

// ---- what the user does ----

impl Screen {
    pub(super) fn sees_settings(&self) -> bool {
        self.panel_here() == Some(Tab::Room)
    }

    /// Shows the settings of the room in the window.
    pub(in crate::views) fn opens_room_settings(&mut self, what: For, tx: &mut Tx) {
        self.studio.composer = None;
        self.room.settings.begins(what == For::Adds);
        self.shows_room_panel();
        self.act(Action::LoadAgents, tx); // there may be new ones
        if let Some(room) = self.shell.open_room().map(str::to_owned) {
            let settings = &mut self.room.settings;
            let typed = settings.texts.iter().filter(|((of, _), _)| *of == room);
            let mut wrong =
                typed.filter_map(|((_, which), typed)| Some((*which, which.wrong(typed.edit.text.trim())?)));
            if let Some((which, why)) = wrong.next() {
                let why = self.shell.settings().language.text(why).to_owned();
                settings.wrong = Some((room.clone(), Place::Text(which), why)); // it was closed with that
            }
            self.act(Action::LoadRoom { room }, tx); // an agent may have written a note
        }
        let (seen, first) = match what {
            For::All => (None, NAME),
            For::Members => (Some(members::ALL), ADDS),
            For::Adds => (Some(members::OTHERS), ADDS),
            For::Folders => {
                self.room.settings.page = Sub::Folders;
                (None, "room-settings-back")
            }
        };
        if let Some(seen) = seen {
            tx.scroll_into_view_in(BODY, seen);
        }
        if tx.by_keys() {
            tx.focus_when_shown(first, true);
        }
    }

    pub(super) fn toggles_room_settings(&mut self, tx: &mut Tx) {
        if self.sees_settings() {
            self.closes_room_settings(tx);
        } else {
            self.opens_room_settings(For::All, tx);
        }
    }

    /// One page back, or out of the settings.
    pub(in crate::views) fn leaves_room_settings(&mut self, tx: &mut Tx) {
        let from = std::mem::take(&mut self.room.settings.page);
        match from {
            Sub::All => self.closes_room_settings(tx),
            _ if !tx.by_keys() => {}
            Sub::Folders => tx.focus_when_shown(folders::ROW, true),
            Sub::Notes => tx.focus_when_shown(notes::ROW, true),
            Sub::Routines => tx.focus_when_shown(routines::ROW, true),
        }
    }

    pub(in crate::views) fn closes_room_settings(&mut self, tx: &mut Tx) {
        self.room.settings.begins(false);
        self.close_panel();
        self.keeps_room_texts(tx); // what cannot be is told in the window, and is there the next time
        self.back_to_field(tx);
    }

    /// The keyboard may still be in one of them.
    pub(in crate::views) fn keeps_room_texts(&mut self, tx: &mut Tx) {
        for which in Text::ALL {
            self.keeps_text(which, tx);
        }
        let shell = &self.shell;
        let differs = |id: &str, which: Text, typed: &Typed| {
            let room = shell.room(id);
            room.is_some_and(|room| typed.edit.text.trim() != which.of(room.item))
        };
        let texts = &mut self.room.settings.texts;
        texts.retain(|(id, which), typed| differs(id, *which, typed));
    }

    /// The keyboard has left the text, or Enter was pressed there.
    fn keeps_text(&mut self, which: Text, tx: &mut Tx) {
        let id = self.room.settings.types_for.clone();
        let Some(typed) = self.room.settings.texts.get_mut(&(id.clone(), which)) else {
            return;
        };
        typed.edit.finish_composition();
        let text = typed.edit.text.trim().to_owned();
        let Some(room) = self.shell.room(&id) else { return };
        if text == which.of(&self.room.settings.will_be(room.item)) {
            return;
        }
        match which.wrong(&text) {
            Some(why) => self.not_kept(id, Place::Text(which), why, tx),
            None => self.changes_room(id, Change::Text(which, text), tx),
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
        settings.right_again(change.place());
        settings.waits.push_back((room, change));
        self.saves_next_change(tx);
    }

    /// The same for the room in the window.
    fn changes_open_room(&mut self, change: Change, tx: &mut Tx) {
        if let Some(room) = self.shell.open_room().map(str::to_owned) {
            self.changes_room(room, change, tx);
        }
    }

    /// Each change is made to the room as it is after the one before, so that none undoes another.
    fn saves_next_change(&mut self, tx: &mut Tx) {
        while self.room.settings.sent.is_none() && !self.shell.saving_room() {
            let Some((id, change)) = self.room.settings.waits.pop_front() else {
                return;
            };
            let Some(before) = self.shell.room(&id).map(|room| room.item) else {
                continue; // it is gone
            };
            let mut after = before.clone();
            change.makes(&mut after);
            if after != *before {
                let save = save(before, &after);
                self.room.settings.sent = Some((id.clone(), change));
                self.act(Action::SaveRoom { id: Some(id), save }, tx);
            }
        }
    }

    /// Something has happened: a change may be kept by now, or refused.
    pub(in crate::views) fn room_settings_go_on(&mut self, tx: &mut Tx) {
        let refused = self.shell.take_room_refusal(false);
        self.notes_go_on(refused, tx);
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

    /// Asks first when the agent may have something to do in the room, as that ends then.
    fn takes_out(&mut self, room: String, agent: String, tx: &mut Tx) {
        // one that waits for the answer of another one is not told of
        let now = self.shell.room(&room).and_then(|room| room.now);
        if now.is_some_and(|now| !now.agents.is_empty() || !now.silent.is_empty()) {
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
    s.room.settings.begins(true);
    s.shows_room_panel();
}

/// What a picture is of.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::views) enum Shows {
    /// The faces and colours.
    Looks,
    Folders,
    Notes,
    Routines,
    /// What can be done with all that was said.
    History,
}

/// For a picture: they are open there.
pub(in crate::views) fn opened_at(s: &mut Screen, shows: Shows) {
    opened(s);
    let settings = &mut s.room.settings;
    settings.begins(false);
    match shows {
        Shows::Looks => settings.looks = true,
        Shows::Folders => settings.page = Sub::Folders,
        Shows::Notes => settings.page = Sub::Notes,
        Shows::Routines => settings.page = Sub::Routines,
        Shows::History => settings.ends = true,
    }
}

// ---- how it looks ----

/// `alone` tells that the room is not seen beside it. `touch` tells that no pointer can rest on anything.
pub(in crate::views) fn pane(s: &Screen, look: &Look, alone: bool, touch: bool) -> El {
    let on = &look.window;
    let Some(room) = s.room_here() else { return el() };
    let settings = &s.room.settings;
    let will_be = settings.will_be(room.item);
    let rule = || {
        el().w_full()
            .px(AROUND)
            .child(el().w_full().h(1.).fill(on.soft_border()))
    };
    let body = col()
        .w_full()
        .grow(1.)
        .min_h(0.)
        .px(SIDE - AROUND)
        .pt(20.)
        .pb(24.)
        .gap(24.)
        .scroll(ScrollSpec {
            stick_bottom: settings.ends,
        });
    let (title, body) = match settings.page {
        Sub::All => {
            let body = body
                .key(BODY)
                .child(fields::looks(s, on, &will_be).px(AROUND))
                .child(fields::name(s, on, room.item).px(AROUND))
                .child(fields::title(s, on, room.item).px(AROUND))
                .child(fields::instructions(s, on, room.item).px(AROUND))
                .child(
                    fields::rules(s, on, &will_be)
                        .child(notes::whether(s, on, &will_be))
                        .child(notes::row(on, &room))
                        .child(routines::row(on, &room))
                        .child(folders::row(on, &will_be)),
                )
                .child(rule())
                .child(members::members(s, on, &room, &will_be, touch))
                .child(rule())
                .child(history::history(s, on, &room))
                .child(rule())
                .child(goes(on, room.item).px(AROUND));
            ("ตั้งค่าห้อง", body)
        }
        Sub::Folders => {
            let body = body.key("room-settings-folders");
            ("โฟลเดอร์ของห้อง", body.child(folders::page(s, on, &will_be)))
        }
        Sub::Notes => {
            let body = body.key("room-settings-notes");
            ("ความจำของห้อง", body.child(notes::page(s, on, &room, &will_be)))
        }
        Sub::Routines => {
            let body = body.key("room-settings-routines");
            ("งานตามเวลาของห้อง", body.child(routines::page(s, on, &room)))
        }
    };
    col()
        .role("group")
        .label(on.lang.text("ตั้งค่าห้อง"))
        .w_full()
        .h_full()
        .child(head(on, title, settings.page, alone))
        .child(el().w_full().h(1.).fill(on.soft_border()))
        .child(body.scroll_bar_styled(on.bar()))
}

fn head(on: &Ground, title: &'static str, page: Sub, alone: bool) -> El {
    let lang = on.lang;
    let back = match page {
        Sub::All => alone.then_some("กลับไปที่ห้อง"),
        _ => Some("กลับไปที่ตั้งค่าห้อง"),
    };
    let back = back.map(|name| {
        parts::button(on, Kind::Plain, lang.text(name))
            .ghost()
            .round(&icons::BACK)
            .on_press(|s: &mut Screen, tx: &mut Tx| s.leaves_room_settings(tx))
            .build()
            .key("room-settings-back")
    });
    let close = (!alone).then(|| {
        parts::button(on, Kind::Plain, lang.text("ปิดแผง"))
            .ghost()
            .round(&icons::CLOSE)
            .on_press(|s: &mut Screen, tx: &mut Tx| s.closes_room_settings(tx))
            .build()
    });
    row()
        .w_full()
        .h(HEAD)
        .pl(if back.is_some() { 12. } else { SIDE })
        .pr(12.)
        .gap(8.)
        .items_center()
        .window_drag_only()
        .children(back)
        .child(
            text(lang.text(title))
                .role("heading")
                .font(look::medium(look::TEXT))
                .color(on.ink)
                .truncate_fade()
                .grow(1.)
                .w(0.),
        )
        .children(close)
}

fn part() -> El {
    col().w_full().gap(8.)
}

/// Why something here was not kept.
fn wrong(on: &Ground, why: Option<&str>) -> Option<El> {
    why.map(|why| lines(why.to_owned(), on.bad).wrap_anywhere().selectable(true))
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
