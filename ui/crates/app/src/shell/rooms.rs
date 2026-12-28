//! The rooms: their boards as far as they were read, what goes on in them, and what the user writes there.
//!
//! What was said is read with `waja query`, and what is being said comes from whoever runs the rooms. Each
//! line has its number, so that both fit together however they come.

use std::collections::{BTreeMap, BTreeSet};

use waja_protocol::keeper::{Held, ToKeeper};
use waja_protocol::{
    AgentNote, AgentNow, BoardLine, LineKind, Query, RoomDetail, RoomItem, RoomNow, RoomRoutine, RoomSave, addressed,
};

use super::commands::{Asked, Question, done, read};
use super::{Page, Shell};
use crate::chat::Chat;
use crate::event::{Effect, Way};
use crate::language::Language;
use crate::port::{Call, RoomEdit, RoomNews, RoomsIn};
use crate::words;

/// What was written and is not on the board yet.
#[derive(Debug)]
struct Sent {
    text: String,
    /// The last line that was there then.
    after: u64,
    /// Whoever was to write it there is gone. The board tells whether they had.
    lost: bool,
}

/// A room as the user has it before them.
#[derive(Debug, Default)]
struct Board {
    /// In the order of their numbers, each once.
    lines: Vec<BoardLine>,
    /// Whether there are lines before these.
    earlier: bool,
    /// Whether it was read since the last time that something may have been missed.
    read: bool,
    /// Lines up to this one may be deleted since: they stay only when they are told again.
    over: Option<u64>,
    /// Its memory, and what comes there by itself, as they were read last.
    notes: Vec<AgentNote>,
    routines: Vec<RoomRoutine>,
    draft: String,
    sent: Option<Sent>,
    note: Option<String>,
}

impl Board {
    fn last(&self) -> u64 {
        self.lines.last().map_or(0, |line| line.seq)
    }

    fn add(&mut self, line: BoardLine) {
        match self.lines.binary_search_by_key(&line.seq, |line| line.seq) {
            Ok(_) => {}
            Err(at) => {
                self.arrives(&line);
                self.lines.insert(at, line);
            }
        }
    }

    /// The last lines are told again. Of those before them only the ones stay that nothing is missing behind.
    /// What is not told any more is deleted, except for a line that has come since `waja` looked.
    fn makes_room(&mut self, detail: &RoomDetail) {
        let first = detail.lines.first().map(|line| line.seq);
        let first = first.unwrap_or(detail.item.last + 1);
        if !detail.earlier {
            self.lines.retain(|line| line.seq >= first);
            self.earlier = false;
            return;
        }
        let from = self
            .lines
            .iter()
            .rev()
            .fold(first, |from, line| match line.seq + 1 == from {
                true => line.seq,
                false => from,
            });
        let cut = self.lines.partition_point(|line| line.seq < from);
        self.lines.drain(..cut);
        if cut > 0 {
            self.earlier = true;
        } else if from == first {
            self.earlier = detail.earlier;
        }
    }

    /// What the user wrote leaves the field when it is seen on the board. What they typed behind it stays.
    fn arrives(&mut self, line: &BoardLine) {
        let is = |sent: &mut Sent| {
            let own = line.from.is_none() && line.kind == LineKind::Message && line.thread.is_none();
            own && line.seq > sent.after && line.text.trim() == sent.text.trim()
        };
        if let Some(sent) = self.sent.take_if(is)
            && let Some(rest) = self.draft.strip_prefix(&sent.text)
        {
            self.draft = rest.trim_start().into();
        }
    }
}

/// What `waja` and whoever runs the rooms have told of them.
#[derive(Debug)]
pub(super) struct Rooms {
    /// `None` until it was told once. A later question that fails leaves it.
    list: Option<Vec<RoomItem>>,
    boards: BTreeMap<String, Board>,
    /// The rooms in which something goes on, or somebody still owes an answer.
    now: Vec<RoomNow>,
    place: RoomsIn,
    /// The one that the user opened last.
    open: String,
    /// The one that was saved last.
    saved: Option<String>,
    /// Why a form was not saved.
    unsaved: Option<String>,
    /// What was not changed beside the form.
    refusal: Option<RoomRefusal>,
    /// The app runs the rooms itself since a moment ago, and its program for that has not begun.
    wakes: bool,
    /// Those that are deleted once nobody runs them.
    deleting: BTreeSet<String>,
    /// Those that are closed so that one of their agents can go.
    closing: BTreeSet<String>,
    /// Those in which a new conversation is to begin, or a summary or nothing is to take the place of the old
    /// one, until the answer to that is here.
    turning: BTreeSet<String>,
}

impl Rooms {
    pub fn items_mut(&mut self) -> impl Iterator<Item = &mut RoomItem> {
        self.list.iter_mut().flatten()
    }
}

impl Default for Rooms {
    fn default() -> Self {
        Rooms {
            list: None,
            boards: BTreeMap::new(),
            now: vec![],
            place: RoomsIn::Nowhere(words::ROOMS_BEGIN.into()),
            open: String::new(),
            saved: None,
            unsaved: None,
            refusal: None,
            wakes: false,
            deleting: BTreeSet::new(),
            closing: BTreeSet::new(),
            turning: BTreeSet::new(),
        }
    }
}

/// What was not done to the memory of a room or to what comes there by itself, and why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RoomRefusal {
    pub room: String,
    pub what: RoomEdit,
    pub why: String,
}

/// A room, for the screens.
pub struct RoomView<'a> {
    pub item: &'a RoomItem,
    /// Its memory, what waits for the user first.
    pub notes: &'a [AgentNote],
    /// What comes there by itself, the next one first.
    pub routines: &'a [RoomRoutine],
    pub lines: &'a [BoardLine],
    /// Whether there are lines before these.
    pub earlier: bool,
    pub now: Option<&'a RoomNow>,
    pub draft: &'a str,
    /// Who answers what is typed now.
    pub to: Vec<String>,
    /// Whether that is on its way.
    pub sends: bool,
    /// Whether the room is about to be deleted.
    pub goes: bool,
    /// Whether what was said there is about to be over, shorter or deleted.
    pub turns: bool,
    /// Whether it was not read yet, and whether it is being read.
    pub unread: bool,
    pub reads: bool,
    /// Why something was not done here.
    pub note: Option<&'a str>,
}

impl RoomView<'_> {
    /// How many notes of its agents wait for the user, and how many are kept.
    pub fn notes_there(&self) -> (usize, usize) {
        let waits = self.notes.iter().filter(|note| note.waiting).count();
        (waits, self.notes.len() - waits)
    }

    /// Whether somebody still owes the user an answer and nobody works on it.
    pub fn rests(&self) -> bool {
        self.item.rests && self.now.is_none_or(|now| now.agents.is_empty())
    }

    /// The agents that have not answered another one, which waits for the user to say what comes of it.
    pub fn silent(&self) -> &[String] {
        self.now.map_or(&[], |now| &now.silent)
    }

    /// How many of its agents keep a summary by now, and how many are to.
    pub fn compacts(&self) -> Option<(u64, u64)> {
        self.now.and_then(|now| now.compacts)
    }

    /// Whether nothing goes on there, in a thread too, and nothing waits for the user.
    pub fn is_quiet(&self) -> bool {
        let rests = |now: &RoomNow| now.agents.is_empty() && now.silent.is_empty() && now.compacts.is_none();
        self.now.is_none_or(rests) && !self.sends && !self.goes && !self.turns
    }

    /// Whether there is nobody to write to.
    pub fn is_only_read(&self) -> bool {
        self.item.lead.is_none() || self.item.broken.is_some()
    }
}

impl Shell {
    /// The rooms, the one with the latest line first. Empty until they were told.
    pub fn rooms(&self) -> &[RoomItem] {
        self.rooms.list.as_deref().unwrap_or_default()
    }

    pub fn knows_rooms(&self) -> bool {
        self.rooms.list.is_some()
    }

    /// Why the rooms are not told.
    pub fn no_rooms(&self) -> Option<&str> {
        self.failed.why(Question::Rooms)
    }

    /// Who runs the rooms.
    pub fn rooms_in(&self) -> &RoomsIn {
        &self.rooms.place
    }

    /// Whether whoever runs the rooms follows what is set for them.
    pub fn rooms_follow(&self) -> bool {
        self.rooms.place != RoomsIn::OldKeeper
    }

    /// The room in the window.
    pub fn open_room(&self) -> Option<&str> {
        (self.page == Page::Room).then_some(self.rooms.open.as_str())
    }

    fn room_item(&self, id: &str) -> Option<&RoomItem> {
        self.rooms().iter().find(|item| item.id == id)
    }

    fn room_now(&self, id: &str) -> Option<&RoomNow> {
        self.rooms.now.iter().find(|now| now.room == id)
    }

    /// What each agent does in each of the rooms.
    pub(super) fn all_now(&self) -> impl Iterator<Item = &AgentNow> {
        self.rooms.now.iter().flat_map(|now| &now.agents)
    }

    /// A line of a board, if it was read.
    pub(super) fn line_of(&self, room: &str, seq: u64) -> Option<&BoardLine> {
        let lines = &self.rooms.boards.get(room)?.lines;
        let at = lines.binary_search_by_key(&seq, |line| line.seq).ok()?;
        lines.get(at)
    }

    pub fn room(&self, id: &str) -> Option<RoomView<'_>> {
        let item = self.room_item(id)?;
        let board = self.rooms.boards.get(id);
        let draft = board.map_or("", |board| board.draft.as_str());
        Some(RoomView {
            item,
            notes: board.map_or(&[], |board| &board.notes),
            routines: board.map_or(&[], |board| &board.routines),
            lines: board.map_or(&[], |board| &board.lines),
            earlier: board.is_some_and(|board| board.earlier),
            now: self.room_now(id),
            draft,
            to: self.answers(item, draft),
            sends: board.is_some_and(|board| board.sent.is_some()),
            goes: self.room_goes(id),
            turns: self.rooms.turning.contains(id),
            unread: board.is_none_or(|board| !board.read),
            reads: self.calls.reads_room(id),
            note: board.and_then(|board| board.note.as_deref()),
        })
    }

    /// The agents of a room with every name that they go by, as [`addressed`] wants them. The one that the
    /// user sees comes first.
    pub fn cast(&self, item: &RoomItem) -> Vec<(String, String)> {
        let mut all = vec![];
        for id in &item.agents {
            let Some(agent) = self.agent(id) else {
                all.push((id.clone(), id.clone()));
                continue;
            };
            let own = agent.settings.name.as_str();
            let mut names = vec![own, Language::English.text(own)];
            if self.settings.language.english() {
                names.reverse();
            }
            names.dedup();
            all.extend(names.into_iter().map(|name| (id.clone(), name.to_string())));
        }
        all
    }

    /// Who answers a text: those that it calls, or the one that answers when nobody is called.
    fn answers(&self, item: &RoomItem, text: &str) -> Vec<String> {
        let called = addressed(text, &self.cast(item));
        match called.is_empty() {
            true => item.lead.iter().cloned().collect(),
            false => called,
        }
    }

    pub fn saving_room(&self) -> bool {
        self.calls.saves_room()
    }

    /// The room that was saved last. A new one has got its id by that.
    pub fn saved_room(&self) -> Option<&str> {
        self.rooms.saved.as_deref()
    }

    /// Why a form was not saved. It is told once.
    pub fn take_unsaved_room(&mut self) -> Option<String> {
        self.rooms.unsaved.take()
    }

    /// The change of the memory of a room, or of what comes there by itself, that is on its way. There is one at
    /// a time.
    pub fn edits_room(&self) -> Option<&RoomEdit> {
        self.calls.edits_room()
    }

    /// What was not changed there, and why: of its times, or of its memory. It is told once.
    pub fn take_room_refusal(&mut self, of_times: bool) -> Option<RoomRefusal> {
        let is_meant = |refusal: &mut RoomRefusal| matches!(refusal.what, RoomEdit::Schedule { .. }) == of_times;
        self.rooms.refusal.take_if(is_meant)
    }

    fn room_goes(&self, id: &str) -> bool {
        self.rooms.deleting.contains(id) || self.calls.deletes_room(id)
    }

    /// How many turns run in the rooms or are to run. The app may not have the chat of each, and may know of
    /// one before it is told what the rooms do.
    pub(super) fn turns_of_rooms(&self) -> usize {
        let untold = self.chats.iter().filter(|chat| {
            let is_told = self.all_now().any(|now| now.chat.is_some() && now.chat == chat.id);
            chat.room.is_some() && chat.works() && !is_told
        });
        self.all_now().count() + untold.count()
    }

    // ---- what the user does ----

    pub(super) fn open_the_room(&mut self, id: String, way: &mut Way) {
        if self.room_item(&id).is_none() {
            return;
        }
        self.wanted = None;
        self.page = Page::Room;
        self.rooms.open.clone_from(&id);
        way.effects.push(Effect::ShowWindow);
        self.read_room(id, None, way);
    }

    /// Asks for the last lines of a board, or for those before a line.
    fn read_room(&mut self, id: String, before: Option<u64>, way: &mut Way) {
        let what = match before {
            Some(before) => format!("room {id} before={before}"),
            None => format!("room {id}"),
        };
        self.calls.forget_room(&id); // the lines of both might not fit together
        self.call_anywhere(Call::Query { what }, Asked::Room { id, before }, way);
    }

    pub(super) fn load_room(&mut self, id: String, way: &mut Way) {
        if self.room_item(&id).is_some() && !self.calls.reads_room(&id) {
            self.read_room(id, None, way);
        }
    }

    pub(super) fn edit_room(&mut self, id: String, what: RoomEdit, way: &mut Way) {
        if self.room_item(&id).is_none() || self.room_goes(&id) || self.edits_room().is_some() {
            return;
        }
        self.rooms.refusal = None;
        let call = Call::EditRoom {
            id: id.clone(),
            what: what.clone(),
        };
        self.call_anywhere(call, Asked::EditRoom { id, what }, way);
    }

    pub(super) fn read_earlier(&mut self, id: String, way: &mut Way) {
        let board = self.rooms.boards.get(&id).filter(|board| board.earlier);
        let first = board.and_then(|board| board.lines.first()).map(|line| line.seq);
        if let Some(first) = first.filter(|_| !self.calls.reads_room(&id)) {
            self.read_room(id, Some(first), way);
        }
    }

    pub(super) fn save_room(&mut self, id: Option<String>, save: RoomSave, way: &mut Way) {
        if self.saving_room() {
            return; // a new one would be made twice
        }
        self.rooms.unsaved = None;
        self.call_anywhere(Call::SaveRoom { id, save }, Asked::SaveRoom, way);
    }

    /// Nobody may run a room that is deleted, so whoever does closes it first.
    pub(super) fn delete_room(&mut self, id: String, way: &mut Way) {
        if self.room_item(&id).is_none() || self.room_goes(&id) {
            return;
        }
        self.board(&id).note = None;
        self.rooms.deleting.insert(id.clone());
        self.close_or_delete(id, way);
    }

    // ---- when an agent goes ----

    /// The rooms that this agent is in.
    fn rooms_of_agent(&self, id: &str) -> Vec<String> {
        let own = self
            .rooms()
            .iter()
            .filter(|room| room.agents.iter().any(|one| one == id));
        own.map(|room| room.id.clone()).collect()
    }

    /// Whether anybody does something in one of them, which would end with the room.
    pub(super) fn rooms_of_agent_work(&self, id: &str) -> bool {
        let own = self.rooms_of_agent(id);
        let works = |now: &RoomNow| own.contains(&now.room) && !now.agents.is_empty();
        self.rooms.now.iter().any(works)
    }

    /// Whether something stands in the field of a room that can still be sent.
    pub(super) fn has_room_draft(&self) -> bool {
        let mut rooms = self.rooms().iter().filter_map(|item| self.room(&item.id));
        rooms.any(|room| !room.draft.trim().is_empty() && !room.is_only_read())
    }

    /// Nobody holds the chats of its rooms then.
    pub(super) fn close_rooms_of(&mut self, agent: &str, way: &mut Way) {
        if matches!(self.rooms.place, RoomsIn::Nowhere(_)) {
            return;
        }
        for room in self.rooms_of_agent(agent) {
            self.rooms.closing.insert(room.clone());
            way.effects.push(Effect::Room(ToKeeper::RoomClose { room }));
        }
    }

    pub(super) fn closes_rooms(&self) -> bool {
        !self.rooms.closing.is_empty()
    }

    fn close_or_delete(&mut self, id: String, way: &mut Way) {
        match self.rooms.place {
            RoomsIn::Nowhere(_) => self.delete_room_now(id, way),
            _ => way.effects.push(Effect::Room(ToKeeper::RoomClose { room: id })),
        }
    }

    fn delete_room_now(&mut self, id: String, way: &mut Way) {
        if self.rooms.deleting.remove(&id) {
            self.call_anywhere(Call::DeleteRoom { id: id.clone() }, Asked::DeleteRoom { id }, way);
        }
    }

    fn board(&mut self, id: &str) -> &mut Board {
        self.rooms.boards.entry(id.into()).or_default()
    }

    pub(super) fn type_in_room(&mut self, id: &str, text: String) {
        if self.room_item(id).is_some() && !self.room_goes(id) {
            self.board(id).draft = text;
        }
    }

    pub(super) fn say_in_room(&mut self, id: String, way: &mut Way) {
        let Some(room) = self.room(&id) else { return };
        if room.draft.trim().is_empty() || room.sends || room.goes || room.is_only_read() {
            return;
        }
        let (text, to) = (room.draft.to_string(), room.to);
        if self.missing().is_some() || self.is_unsure() {
            self.open_setup(way); // the text waits here
            return;
        }
        if let RoomsIn::Nowhere(why) = &self.rooms.place {
            let why = why.clone();
            self.board(&id).note = Some(why);
            return;
        }
        let rights = self.settings.rights();
        let board = self.board(&id);
        board.note = None;
        board.sent = Some(Sent {
            text: text.clone(),
            after: board.last(),
            lost: false,
        });
        way.effects.push(Effect::Room(ToKeeper::RoomSay {
            room: id,
            text,
            to,
            rights,
        }));
    }

    pub(super) fn stop_room(&mut self, id: String, way: &mut Way) {
        self.order_room(&id.clone(), ToKeeper::RoomStop { room: id }, way);
    }

    pub(super) fn go_on_in_room(&mut self, id: String, way: &mut Way) {
        if self.missing().is_some() || self.is_unsure() {
            self.open_setup(way);
            return;
        }
        let rights = self.settings.rights();
        self.order_room(&id.clone(), ToKeeper::RoomGoOn { room: id, rights }, way);
    }

    pub(super) fn answer_room(&mut self, id: String, agent: String, again: bool, way: &mut Way) {
        let order = ToKeeper::RoomAnswer {
            room: id.clone(),
            agent,
            again,
        };
        self.order_room(&id, order, way);
    }

    pub(super) fn renew_room(&mut self, id: String, way: &mut Way) {
        self.turn_room(&id.clone(), ToKeeper::RoomNewTalk { room: id }, way);
    }

    pub(super) fn compact_room(&mut self, id: String, way: &mut Way) {
        if self.missing().is_some() || self.is_unsure() {
            self.open_setup(way);
            return;
        }
        let rights = self.settings.rights();
        self.turn_room(&id.clone(), ToKeeper::RoomCompact { room: id, rights }, way);
    }

    pub(super) fn clear_room(&mut self, id: String, way: &mut Way) {
        self.turn_room(&id.clone(), ToKeeper::RoomClear { room: id }, way);
    }

    /// Something else is to take the place of what was said. One that runs the rooms from before would not
    /// answer.
    fn turn_room(&mut self, id: &str, order: ToKeeper, way: &mut Way) {
        if !self.rooms_follow() || !self.room(id).is_some_and(|room| room.is_quiet()) {
            return;
        }
        self.order_room(id, order, way);
        if !matches!(self.rooms.place, RoomsIn::Nowhere(_)) {
            self.rooms.turning.insert(id.into());
        }
    }

    fn order_room(&mut self, id: &str, order: ToKeeper, way: &mut Way) {
        if self.room_item(id).is_none() || self.room_goes(id) {
            return;
        }
        let nobody = match &self.rooms.place {
            RoomsIn::Nowhere(why) => Some(why.clone()),
            _ => None,
        };
        if nobody.is_none() {
            way.effects.push(Effect::Room(order));
        }
        self.board(id).note = nobody;
    }

    // ---- what is told ----

    pub(super) fn room_news(&mut self, news: RoomNews, way: &mut Way) {
        match news {
            RoomNews::In(place) => self.rooms_are_in(place, way),
            RoomNews::Now(now) => self.rooms_do(now, way),
            RoomNews::Line { room, line } => self.said_in_room(&room, line, way),
            RoomNews::Closed { room } => {
                self.rooms.closing.remove(&room);
                self.delete_room_now(room, way);
            }
            RoomNews::Changed { room } => self.room_turned(room, way),
            RoomNews::Refused { room, text } => self.room_refused(room, text, way),
            RoomNews::ThreadBegan { room, chat, thread } => self.thread_began(room, chat, thread, way),
        }
    }

    fn room_turned(&mut self, id: String, way: &mut Way) {
        self.rooms.turning.remove(&id);
        let last = self.room_item(&id).map_or(0, |item| item.last);
        let board = self.board(&id);
        (board.read, board.over) = (false, Some(last.max(board.last())));
        if self.calls.asks(Question::Rooms) {
            self.ask(Question::Rooms, way); // the answer to come may be from before that
        }
        self.read_room(id, None, way);
    }

    fn room_refused(&mut self, room: Option<String>, text: String, way: &mut Way) {
        let thread = self.thread_refused(room.as_deref(), &text);
        let Some(room) = room else {
            if !thread {
                self.tell(self.shown, text);
            }
            return;
        };
        self.rooms.turning.remove(&room);
        if !thread && self.rooms.closing.remove(&room) {
            self.rooms.closing.clear();
            self.keeps_agent(text);
        } else if !thread {
            self.rooms.deleting.remove(&room);
            let board = self.board(&room);
            (board.sent, board.note) = (None, Some(text));
        } else if let Some(sent) = &mut self.board(&room).sent {
            // nobody says which of both it was, but the board tells
            sent.lost = true;
            self.read_room(room, None, way);
        }
    }

    /// Whoever ran them before may have written what nobody told the app.
    fn rooms_are_in(&mut self, place: RoomsIn, way: &mut Way) {
        // the same is told again whenever that program ends, which is no reason to begin it
        let is_new = self.rooms.place != RoomsIn::App;
        self.rooms.wakes = place == RoomsIn::App && (is_new || self.rooms.wakes);
        self.rooms.place = place;
        self.rooms.turning.clear();
        self.threads_change_hands();
        self.ask(Question::Rooms, way);
        let open = self.open_room().map(str::to_string);
        let mut again = vec![];
        for (id, board) in &mut self.rooms.boards {
            board.read = false;
            if let Some(sent) = &mut board.sent {
                sent.lost = true;
            }
            if open.as_ref() == Some(id) || board.sent.is_some() {
                again.push(id.clone());
            }
        }
        for id in again {
            self.read_room(id, None, way);
        }
        for id in self.rooms.deleting.clone() {
            self.close_or_delete(id, way);
        }
        let nobody = matches!(self.rooms.place, RoomsIn::Nowhere(_));
        for room in std::mem::take(&mut self.rooms.closing) {
            if !nobody {
                self.rooms.closing.insert(room.clone());
                way.effects.push(Effect::Room(ToKeeper::RoomClose { room }));
            }
        }
    }

    fn rooms_do(&mut self, now: Vec<RoomNow>, way: &mut Way) {
        let before = std::mem::replace(&mut self.rooms.now, now);
        let begun = self.rooms.now.iter().filter(|now| now.compacts.is_some());
        for now in begun {
            self.rooms.turning.remove(&now.room);
        }
        self.settle_rests(&before);
        self.threads_do();
        // an agent may have written a note, which waits for the user
        let open = self.open_room().and_then(|id| self.room_item(id));
        if let Some(id) = open.filter(|item| item.rules.memory).map(|item| item.id.clone())
            && before.iter().any(|now| now.room == id && !now.agents.is_empty())
            && self.room_now(&id).is_none_or(|now| now.agents.is_empty())
        {
            self.load_room(id, way);
        }
        let unknown = |now: &RoomNow| self.room_item(&now.room).is_none();
        if self.rooms.now.iter().any(unknown) && !self.calls.asks(Question::Rooms) {
            self.ask(Question::Rooms, way);
        }
    }

    /// What goes on is newer than what was read. A room that was among those `before` and is no more owes
    /// nothing.
    fn settle_rests(&mut self, before: &[RoomNow]) {
        for item in self.rooms.list.iter_mut().flatten() {
            if let Some(now) = self.rooms.now.iter().find(|now| now.room == item.id) {
                item.rests = now.rests;
            } else if before.iter().any(|now| now.room == item.id) {
                item.rests = false;
            }
        }
    }

    /// As `waja` lists them. Those with lines of the same time stay as they were.
    fn newest_room_first(&mut self) {
        if let Some(list) = &mut self.rooms.list {
            list.sort_by_key(|item| std::cmp::Reverse(item.updated));
        }
    }

    fn said_in_room(&mut self, id: &str, line: BoardLine, way: &mut Way) {
        let mut list = self.rooms.list.iter_mut().flatten();
        match list.find(|item| item.id == id) {
            Some(item) => {
                item.last = item.last.max(line.seq);
                item.updated = item.updated.max(line.at);
                self.newest_room_first();
            }
            None => self.ask(Question::Rooms, way),
        }
        self.thread_line(id, &line);
        let Some(board) = self.rooms.boards.get_mut(id) else {
            return;
        };
        let gap = board.read && line.seq > board.last() + 1;
        let anew = gap || line.routine; // which comes at another time from now on, or never
        board.add(line);
        if anew {
            self.read_room(id.into(), None, way);
        }
    }

    pub(super) fn learn_rooms(&mut self, mut list: Vec<RoomItem>, way: &mut Way) {
        // there may be a time for something in one of them, and nobody else looks at the clock
        if !list.is_empty() && std::mem::take(&mut self.rooms.wakes) {
            way.effects.push(Effect::Room(ToKeeper::RoomsChanged {}));
        }
        for item in &mut list {
            // a line may have come since `waja` looked
            if let Some(old) = self.room_item(&item.id) {
                knows_more(old, item);
            }
        }
        self.rooms.list = Some(list);
        self.newest_room_first();
        self.settle_rests(&[]);
        self.name_members();
    }

    /// The answer to [`Shell::read_room`].
    pub(super) fn room_told(&mut self, id: String, before: Option<u64>, result: Result<String, String>) {
        let told = match result.and_then(|text| read(&text)) {
            Ok(Query::Room(detail)) => Ok(*detail),
            Ok(_) => Err(words::WAJA_NOT_UNDERSTOOD.into()),
            Err(why) => Err(why),
        };
        let board = self.rooms.boards.entry(id.clone()).or_default();
        let detail = match told {
            Ok(detail) => detail,
            Err(why) => {
                board.note = Some(why);
                board.sent.take_if(|sent| sent.lost);
                if let Some(over) = board.over {
                    board.lines.retain(|line| line.seq > over);
                    board.earlier = false;
                }
                return;
            }
        };
        if before.is_some() {
            board.earlier = detail.earlier;
        } else {
            board.makes_room(&detail);
            (board.read, board.over) = (true, None);
            (board.notes, board.routines) = (detail.notes, detail.routines);
        }
        detail.lines.into_iter().for_each(|line| board.add(line));
        if before.is_none() {
            board.sent.take_if(|sent| sent.lost); // it would stand there
            self.know_room(detail.item);
            self.lets_threads_go(&id);
        }
    }

    /// The answer to a change is the room as it is then.
    pub(super) fn room_edited(&mut self, id: String, what: RoomEdit, result: Result<String, String>, way: &mut Way) {
        let sets_a_time = matches!(what, RoomEdit::Schedule { .. });
        match result {
            // the room has changed meanwhile, and nobody knows which of the two answers is older
            Ok(_) if self.calls.reads_room(&id) => self.read_room(id, None, way),
            Ok(text) => self.room_told(id, None, Ok(text)),
            Err(why) => {
                self.rooms.refusal = Some(RoomRefusal {
                    room: id.clone(),
                    what,
                    why,
                });
                self.read_room(id, None, way); // it is not what the user has read
            }
        }
        // one that failed may have changed something all the same
        if sets_a_time && !matches!(self.rooms.place, RoomsIn::Nowhere(_)) {
            way.effects.push(Effect::Room(ToKeeper::RoomsChanged {}));
        }
    }

    /// The app has no chat of a thread any more that was deleted, also of the one that is open. Whoever deleted it
    /// may be gone before the app heard of that. A new one is on the board before it has a chat.
    fn lets_threads_go(&mut self, room: &str) {
        let Some(item) = self.rooms().iter().find(|item| item.id == room) else {
            return;
        };
        let there: Vec<String> = item.threads.iter().map(|thread| thread.chat.clone()).collect();
        let is_gone = |chat: &Chat| {
            let own = chat.thread && chat.room.as_deref() == Some(room);
            own && !chat.id.as_ref().is_some_and(|id| there.contains(id))
        };
        self.chats.retain(|chat| !is_gone(chat));
    }

    /// Keeps what was told of one room, which is at least as new as what the list has of it.
    fn know_room(&mut self, mut new: RoomItem) {
        let Some(list) = &mut self.rooms.list else { return };
        match list.iter_mut().find(|item| item.id == new.id) {
            Some(item) => {
                knows_more(item, &mut new);
                *item = new;
            }
            None => list.insert(0, new),
        }
        self.settle_rests(&[]);
        self.name_members();
    }

    pub(super) fn room_saved(&mut self, result: Result<String, String>, way: &mut Way) {
        match result.and_then(|text| read(&text)) {
            Ok(Query::Room(detail)) => {
                let RoomDetail { item, .. } = *detail;
                self.rooms.saved = Some(item.id.clone());
                self.rooms.list.get_or_insert_default();
                let id = item.id.clone();
                self.know_room(item);
                if self.calls.reads_room(&id) {
                    self.read_room(id, None, way); // what was asked for may be from before that
                }
            }
            Ok(_) => self.rooms.unsaved = Some(words::WAJA_NOT_UNDERSTOOD.into()),
            Err(why) => self.rooms.unsaved = Some(why),
        }
        self.rooms_changed(way);
    }

    pub(super) fn room_deleted(&mut self, id: String, result: Result<String, String>, way: &mut Way) {
        match result.and_then(|text| done(&text)) {
            Ok(()) => {
                if self.open_room() == Some(id.as_str()) {
                    self.page = Page::Chat;
                }
                self.rooms.boards.remove(&id);
                self.rooms.now.retain(|now| now.room != id);
                if let Some(list) = &mut self.rooms.list {
                    list.retain(|item| item.id != id);
                }
            }
            Err(why) => self.board(&id).note = Some(why),
        }
        self.rooms_changed(way);
    }

    /// Whoever runs them has to look at them again, also when it is not clear what has changed.
    pub(super) fn rooms_changed(&mut self, way: &mut Way) {
        self.ask(Question::Rooms, way);
        if !matches!(self.rooms.place, RoomsIn::Nowhere(_)) {
            way.effects.push(Effect::Room(ToKeeper::RoomsChanged {}));
        }
    }

    // ---- the chats of the rooms ----

    /// What a chat that is in no list is called: after its thread, or after its room and its agent.
    pub(super) fn name_apart(&self, chat: &Chat) -> Option<String> {
        if chat.thread || chat.parent.is_some() {
            return Some(self.thread(chat.id.as_deref()?)?.item.title.clone());
        }
        let item = self.room_item(chat.room.as_deref()?)?;
        let cast = self.cast(item);
        let name = cast.iter().find(|(id, _)| Some(id) == chat.agent.as_ref());
        Some(match name {
            Some((_, name)) => format!("{} · {name}", item.name),
            None => item.name.clone(),
        })
    }

    pub(super) fn name_members(&mut self) {
        let names: Vec<_> = self.chats.iter().map(|chat| self.name_apart(chat)).collect();
        for (chat, name) in self.chats.iter_mut().zip(names) {
            if let Some(name) = name {
                chat.title = name;
            }
        }
    }
}

/// Keeps what was told of a room by whoever runs it, when it is newer than what was read.
fn knows_more(told: &RoomItem, read: &mut RoomItem) {
    if told.since > read.since {
        (read.since, read.rests) = (told.since, told.rests);
        read.threads.clone_from(&told.threads); // some may be deleted
    }
    if told.last <= read.last {
        return;
    }
    for thread in &mut read.threads {
        if let Some(newer) = told.threads.iter().find(|one| one.chat == thread.chat) {
            thread.clone_from(newer);
        }
    }
    let begun = told.threads.iter().filter(|thread| thread.seq > read.last);
    read.threads.extend(begun.cloned());
    (read.last, read.updated) = (told.last, read.updated.max(told.updated));
}

/// Whether the list of chats does not have it, because it belongs to a room or to another chat.
pub(super) fn is_apart(held: &Held) -> bool {
    held.room.is_some() || held.parent.is_some()
}
