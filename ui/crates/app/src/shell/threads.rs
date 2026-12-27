//! Threads: each is a task that an agent does in a chat of its own, beside the room or the chat that it
//! began from.
//!
//! One of a room is known from the board: a line begins it, and each result is another line. One of a chat
//! has no board, so what it came to is taken from its own chat as soon as that is there.

use std::collections::BTreeSet;

use waja_protocol::keeper::{NewThread, ToKeeper};
use waja_protocol::{BoardLine, Doing, LineEnd, LineKind, RoomItem, ThreadItem, ThreadState};

use super::commands::Question;
use super::{Page, Shell};
use crate::card;
use crate::chat::{Chat, Item, Slot, Trouble};
use crate::event::{Effect, ThreadFrom, Way};
use crate::port::RoomsIn;
use crate::program::Then;
use crate::words;

/// The most characters that a card shows of what a thread came to, as `waja` tells it.
const SAYS: usize = 400;

#[derive(Debug, Default)]
pub(super) struct Threads {
    /// The chat of the one that is beside its room or its chat.
    open: Option<String>,
    /// What the user has begun, until whoever does it says that it is there.
    begins: Option<Begins>,
    /// Why the last one did not begin.
    unbegun: Option<String>,
    /// Those that are there, and of which nobody has told yet what goes on in them.
    fresh: BTreeSet<String>,
    /// The chats that are deleted once their threads are let go.
    above: BTreeSet<String>,
}

#[derive(Debug)]
struct Begins {
    room: Option<String>,
    chat: Option<String>,
    quote: String,
    agent: String,
    title: String,
}

/// How a thread stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stands<'a> {
    Works,
    /// For the user.
    Waits,
    /// For its turn. The agent that has the files of the room, when it waits for those.
    Queued(Option<&'a str>),
    Done,
    Failed,
    Stopped,
}

impl Stands<'_> {
    pub fn goes_on(self) -> bool {
        matches!(self, Stands::Works | Stands::Waits | Stands::Queued(_))
    }
}

/// A thread, for the screens.
pub struct ThreadView<'a> {
    pub item: &'a ThreadItem,
    pub stands: Stands<'a>,
    /// The line of the board that began it, if it is one of a room and that was read.
    pub begins: Option<&'a BoardLine>,
}

/// Where a thread belongs.
#[derive(Clone, Copy)]
enum Of<'a> {
    Room(&'a RoomItem),
    /// The chat with this id.
    Chat(&'a str),
}

/// As much of a text as a card shows, `None` when it is empty.
fn brief(text: &str) -> Option<String> {
    let text: String = text.trim().chars().take(SAYS).collect();
    (!text.is_empty()).then_some(text)
}

impl Shell {
    fn find_thread(&self, id: &str) -> Option<(Of<'_>, &ThreadItem)> {
        let own = |thread: &&ThreadItem| thread.chat == id;
        let rooms = self.rooms().iter();
        let mut rooms = rooms.filter_map(|room| Some((Of::Room(room), room.threads.iter().find(own)?)));
        let list = self.list.iter();
        let mut list = list.filter_map(|item| Some((Of::Chat(&item.id), item.threads.iter().find(own)?)));
        // a chat may not be in the list yet
        let chats = self.chats.iter();
        let mut chats =
            chats.filter_map(|chat| Some((Of::Chat(chat.id.as_deref()?), chat.items.all_threads().find(own)?)));
        rooms.next().or_else(|| list.next()).or_else(|| chats.next())
    }

    pub fn thread(&self, id: &str) -> Option<ThreadView<'_>> {
        let (of, item) = self.find_thread(id)?;
        let begins = match of {
            Of::Room(room) => self
                .line_of(&room.id, item.seq)
                .filter(|line| line.thread.as_deref() == Some(id)),
            Of::Chat(_) => None,
        };
        Some(ThreadView {
            item,
            stands: self.thread_stands(item),
            begins,
        })
    }

    fn thread_stands(&self, item: &ThreadItem) -> Stands<'_> {
        let id = Some(item.chat.as_str());
        let chat = self.chats.iter().find(|chat| chat.id.as_deref() == id);
        let now = self.all_now().find(|now| now.chat.as_deref() == id);
        match now.map(|now| (now.doing, now.behind.as_deref())) {
            _ if chat.is_some_and(card::waits) => Stands::Waits,
            Some((Doing::Waits, _)) => Stands::Waits,
            Some((Doing::Queued, behind)) => Stands::Queued(behind),
            Some((Doing::Works, _)) => Stands::Works,
            None if chat.is_some_and(Chat::works) || self.threads.fresh.contains(&item.chat) => Stands::Works,
            None => match item.state {
                ThreadState::Done => Stands::Done,
                ThreadState::Failed => Stands::Failed,
                // it came to nothing, and nobody works on it any more
                ThreadState::Stopped | ThreadState::Open => Stands::Stopped,
            },
        }
    }

    /// The threads that began from a chat, in the order in which they did.
    pub fn threads_of_chat(&self, id: &str) -> impl Iterator<Item = &ThreadItem> {
        let listed = self.list.iter().find(|item| item.id == id).map(|item| &item.threads);
        let own = self.chats.iter().find(move |chat| chat.id.as_deref() == Some(id));
        let own = own.into_iter().flat_map(|chat| chat.items.all_threads());
        let more = own.filter(move |one| !listed.is_some_and(|all| all.iter().any(|two| two.chat == one.chat)));
        listed.into_iter().flatten().chain(more)
    }

    /// Whether something goes on in a thread of this chat, or one is about to begin.
    pub fn a_thread_works(&self, id: &str) -> bool {
        let works = |one: &ThreadItem| {
            let stands = self.thread_stands(one);
            matches!(stands, Stands::Works | Stands::Waits | Stands::Queued(_))
        };
        let begins = self.threads.begins.as_ref().and_then(|new| new.chat.as_deref());
        begins == Some(id) || self.threads_of_chat(id).any(works) || self.threads_there(id).any(Chat::works)
    }

    /// The threads of this chat that the app has.
    pub(crate) fn threads_there<'a>(&'a self, id: &'a str) -> impl Iterator<Item = &'a Chat> {
        self.chats.iter().filter(move |chat| chat.parent.as_deref() == Some(id))
    }

    /// One that is done is still held for a while.
    pub(super) fn holds_threads(&self, id: &str) -> bool {
        self.threads_there(id).any(Chat::has_program)
    }

    pub(super) fn let_threads_go(&mut self, id: &str, way: &mut Way) {
        let own = |chat: &&mut Chat| chat.parent.as_deref() == Some(id);
        for thread in self.chats.iter_mut().filter(own) {
            thread.close(Then::Nothing, way);
        }
    }

    pub(super) fn deletes_later(&mut self, id: String) {
        self.threads.above.insert(id);
    }

    pub(super) fn waits_for_threads(&self, id: &str) -> bool {
        self.threads.above.contains(id)
    }

    /// Those that wait for that, to look at them again.
    pub(super) fn wait_for_threads(&mut self) -> BTreeSet<String> {
        std::mem::take(&mut self.threads.above)
    }

    /// The thread beside the room or the chat in the window.
    pub fn open_thread(&self) -> Option<Slot> {
        let id = self.threads.open.as_deref();
        let chat = self
            .chats
            .iter()
            .find(|chat| id.is_some() && chat.id.as_deref() == id)?;
        let here = match self.page {
            Page::Room => chat.room.as_deref() == self.open_room(),
            Page::Chat => {
                let shown = self.shown.and_then(|slot| self.chat(slot));
                chat.parent.is_some() && shown.is_some_and(|shown| shown.id == chat.parent)
            }
            Page::Needs | Page::Setup => false,
        };
        here.then_some(chat.slot)
    }

    /// Whether a thread can begin from what is said in this chat: it is one of an agent, and no part of
    /// anything else.
    pub fn may_begin_thread(&self, slot: Slot) -> bool {
        let chat = self.chat(slot).filter(|chat| chat.id.is_some() && chat.agent.is_some());
        chat.is_some_and(|chat| !chat.is_apart() && !chat.thread) && self.closed(slot).is_none()
    }

    /// Whether one is about to begin.
    pub fn begins_thread(&self) -> bool {
        self.threads.begins.is_some()
    }

    /// Why the last one did not begin. It is told once.
    pub fn take_unbegun_thread(&mut self) -> Option<String> {
        self.threads.unbegun.take()
    }

    // ---- what the user does ----

    pub(super) fn begin_thread(&mut self, from: ThreadFrom, agent: String, title: String, text: String, way: &mut Way) {
        if self.begins_thread() {
            return; // it would be made twice
        }
        let (room, chat, seq, quote) = match from {
            ThreadFrom::Room { room, seq } => (Some(room), None, seq, None),
            ThreadFrom::Chat { slot, quote } => {
                let chat = self.chat(slot).filter(|_| self.may_begin_thread(slot));
                let Some(id) = chat.and_then(|chat| chat.id.clone()) else {
                    return;
                };
                (None, Some(id), 0, Some(quote))
            }
        };
        self.threads.unbegun = match &self.rooms_in() {
            _ if self.missing().is_some() || self.is_unsure() => Some(words::THREAD_NEEDS_SETUP.into()),
            RoomsIn::Nowhere(why) => Some(why.clone()),
            _ => None,
        };
        if self.threads.unbegun.is_some() {
            return;
        }
        self.threads.begins = Some(Begins {
            room: room.clone(),
            chat: chat.clone(),
            quote: quote.clone().unwrap_or_default(),
            agent: agent.clone(),
            title: title.trim().into(),
        });
        way.effects.push(Effect::Room(ToKeeper::RoomThread(NewThread {
            room,
            chat,
            seq,
            quote,
            agent,
            title: title.trim().into(),
            text,
            rights: self.settings.rights(),
        })));
    }

    pub(super) fn open_the_thread(&mut self, id: String, way: &mut Way) {
        let Some((of, item)) = self.find_thread(&id) else {
            return;
        };
        let (title, agent) = (item.title.clone(), item.agent.clone());
        let (room, parent, folder) = match of {
            Of::Room(room) => (Some(room.id.clone()), None, room.folder.clone()),
            Of::Chat(parent) => {
                let cwd = self.chats.iter().find(|chat| chat.id.as_deref() == Some(parent));
                let cwd = cwd.map(|chat| &chat.cwd);
                let cwd = cwd.or_else(|| Some(&self.list.iter().find(|item| item.id == parent)?.cwd));
                (None, Some(parent.to_string()), cwd.cloned().unwrap_or_default())
            }
        };
        if let Some(room) = room.clone().filter(|room| self.open_room() != Some(room)) {
            self.open_the_room(room, way);
        } else if let Some(parent) = parent.clone().filter(|parent| !self.shows(parent)) {
            self.pick(parent, way.now, way);
        } else {
            way.effects.push(Effect::ShowWindow);
        }
        let slot = self.slot_of(&id).unwrap_or_else(|| {
            let slot = way.number();
            let mut chat = Chat::saved(slot, id.clone(), title, folder, way.now);
            (chat.agent, chat.thread) = (Some(agent), true);
            (chat.room, chat.parent) = (room, parent);
            self.chats.push(chat);
            slot
        });
        self.threads.open = Some(id);
        let Some(chat) = self.chat_mut(slot) else { return };
        chat.turns_to(way.now);
        if chat.asks_for_its_past() {
            self.ask(Question::Past(slot), way);
        }
    }

    /// Whether the window shows the chat with this id.
    fn shows(&self, id: &str) -> bool {
        let shown = self.shown.and_then(|slot| self.chat(slot));
        self.page == Page::Chat && shown.is_some_and(|chat| chat.id.as_deref() == Some(id))
    }

    pub(super) fn close_the_thread(&mut self) {
        self.threads.open = None;
    }

    /// Whether the user has something before them in this chat, though nothing runs there.
    pub(super) fn keeps_thread(&self, chat: &Chat) -> bool {
        chat.thread && (self.threads.open == chat.id || !chat.draft.trim().is_empty())
    }

    // ---- what is told ----

    /// Each place that knows this thread.
    fn all_of_thread<'a>(&'a mut self, id: &'a str) -> impl Iterator<Item = &'a mut ThreadItem> {
        let rooms = self.rooms.items_mut().flat_map(|room| &mut room.threads);
        let list = self.list.iter_mut().flat_map(|item| &mut item.threads);
        let chats = self.chats.iter_mut().flat_map(|chat| chat.items.all_threads_mut());
        rooms.chain(list).chain(chats).filter(move |one| one.chat == id)
    }

    /// The one that the user has begun is there, or one of somebody else.
    pub(super) fn thread_began(&mut self, room: Option<String>, chat: Option<String>, id: String, way: &mut Way) {
        let own = self.threads.begins.take_if(|new| new.room == room && new.chat == chat);
        self.threads.fresh.insert(id.clone());
        if chat.is_some() {
            self.ask(Question::Chats, way);
        }
        let Some(own) = own else { return };
        if self.find_thread(&id).is_none() {
            let item = ThreadItem {
                chat: id.clone(),
                title: own.title,
                agent: own.agent,
                seq: 0,
                state: ThreadState::Open,
                says: None,
            };
            if let Some(chat) = self.chats.iter_mut().find(|one| chat.is_some() && one.id == chat) {
                chat.items.thread_begins(&own.quote, item);
            } else if let Some(room) = self.rooms.items_mut().find(|one| Some(&one.id) == room.as_ref()) {
                room.threads.push(item); // its line is still to come
            }
        }
        self.open_the_thread(id, way);
    }

    /// Whoever was to begin one has refused something about this room, or about no room.
    pub(super) fn thread_refused(&mut self, room: Option<&str>, why: &str) -> bool {
        let refused = self.threads.begins.take_if(|new| new.room.as_deref() == room).is_some();
        if refused {
            self.threads.unbegun = Some(why.into());
        }
        refused
    }

    /// Somebody else runs the rooms by now, and does not tell what became of an order to the one before.
    pub(super) fn threads_change_hands(&mut self) {
        self.threads.fresh.clear();
        if self.threads.begins.take().is_some() {
            self.threads.unbegun = Some(words::THREAD_UNSURE.into());
        }
    }

    /// It is told what goes on in some of them.
    pub(super) fn threads_do(&mut self) {
        let told: Vec<String> = self.all_now().filter_map(|now| now.chat.clone()).collect();
        self.threads.fresh.retain(|id| !told.contains(id));
    }

    pub(super) fn thread_is_held(&mut self, id: &str) {
        self.threads.fresh.remove(id);
    }

    /// A line of the board begins a thread, or tells what one came to.
    pub(super) fn thread_line(&mut self, room: &str, line: &BoardLine) {
        let (Some(chat), Some(item)) = (&line.thread, self.rooms.items_mut().find(|item| item.id == room)) else {
            return;
        };
        let known = item.threads.iter_mut().find(|thread| thread.chat == *chat);
        match (line.kind, &line.title, known) {
            (LineKind::Message, Some(title), None) => {
                item.threads.push(ThreadItem {
                    chat: chat.clone(),
                    title: title.clone(),
                    agent: line.to.first().cloned().unwrap_or_default(),
                    seq: line.seq,
                    state: ThreadState::Open,
                    says: None,
                });
                self.threads.fresh.insert(chat.clone());
                self.name_members();
            }
            (LineKind::Result, _, Some(thread)) => {
                thread.state = match line.end {
                    None => ThreadState::Done,
                    Some(LineEnd::Failed) => ThreadState::Failed,
                    Some(LineEnd::Stopped) => ThreadState::Stopped,
                };
                thread.says = brief(&line.text);
                self.threads.fresh.remove(chat);
            }
            _ => {}
        }
    }

    /// A turn in the chat of a thread is over. One of a room says it on the board.
    pub(super) fn thread_turn_ends(&mut self, slot: Slot) {
        let Some(chat) = self.chat(slot).filter(|chat| chat.parent.is_some()) else {
            return;
        };
        let Some(id) = chat.id.clone() else { return };
        let turn = &chat.items[chat.items.last_turn()..];
        let said = turn.iter().rev().find_map(|item| match item {
            Item::Assistant { text, whole: true } => brief(text),
            _ => None,
        });
        let (state, says) = match &chat.trouble {
            Some(Trouble::Said(why)) => (ThreadState::Failed, brief(why)),
            Some(_) => (ThreadState::Failed, None),
            None if chat.broken => (ThreadState::Stopped, said),
            None => (ThreadState::Done, said),
        };
        for item in self.all_of_thread(&id) {
            (item.state, item.says) = (state, says.clone());
        }
    }

    /// The list of the chats was told, with their threads.
    pub(super) fn threads_told(&mut self) {
        let told = self.list.iter().flat_map(|item| &item.threads);
        for chat in &mut self.chats {
            for item in chat.items.all_threads_mut() {
                if let Some(told) = told.clone().find(|one| one.chat == item.chat) {
                    item.clone_from(told);
                }
            }
        }
        let list = &self.list;
        let ended = |id: &String| {
            let mut told = list.iter().flat_map(|item| &item.threads);
            told.any(|one| one.chat == *id && one.state != ThreadState::Open)
        };
        self.threads.fresh.retain(|id| !ended(id));
    }
}
