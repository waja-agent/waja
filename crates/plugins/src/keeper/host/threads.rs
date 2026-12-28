//! Threads: a task in a chat of its own, which began from a line of a room or from a chat. What a turn there
//! comes to goes to the board of the room, or waits in that chat; it wakes nobody. In a room a thread waits
//! for the files as everybody does, also with what the user writes in it.

use waja_core::config::Settings;
use waja_ext::agents::{AGENT, files as agents};
use waja_ext::chat;
use waja_protocol::keeper::{FromKeeper, NewThread, Rights};
use waja_protocol::{
    BoardLine, Files, FromWaja, LineEnd, LineKind, RoomCause, RoomTurn, ThreadState, ToWaja, encode_to,
};
use waja_util::Result;

use super::rooms::{LEFT, NO_ANSWER, STOPPED, Send, line, name, written, wrong};
use super::{Chat, Host};
use crate::rooms::files::{self, Of};
use crate::rooms::places::Wish;
use crate::rooms::results::{self, Outcome};
use crate::rooms::talk::End;

const UNBEGUN: &str = "Stopped before it had begun";
const UNREAD: &str = "Stopped before the thread had this";
const EITHER: &str = "A thread begins from one of a room and a chat";

/// Which thread a chat is.
#[derive(Clone)]
pub(super) struct Thread {
    pub chat: String,
    pub agent: String,
    title: String,
    pub room: Option<String>,
    /// The chat that it began from.
    pub parent: Option<String>,
    /// The line of the board with which it began.
    seq: u64,
}

impl Thread {
    /// `None` for a chat that is none.
    pub fn of(id: &str, meta: &Settings) -> Option<Thread> {
        let began = meta.get(chat::THREAD)?;
        let text = |name: &str| began[name].as_str().map(str::to_string);
        Some(Thread {
            chat: id.into(),
            agent: meta.get(AGENT).and_then(|id| id.as_str()).unwrap_or_default().into(),
            title: text("title").unwrap_or_default(),
            room: text("room"),
            parent: text("chat"),
            seq: began["seq"].as_u64().unwrap_or_default(),
        })
    }
}

/// The first turn of a thread, until it has begun.
pub(super) struct Begin {
    pub thread: Thread,
    turn: RoomTurn,
    rights: Rights,
    by_user: bool,
}

/// What a thread in a room is to begin with.
pub(super) struct New {
    /// `None` is the user.
    pub from: Option<String>,
    pub agent: String,
    pub title: String,
    pub text: String,
    /// The line that it is about.
    pub about: Option<u64>,
    pub quote: Option<String>,
    /// The words of the user that it all began with, and what they allow.
    pub request: String,
    pub rights: Rights,
}

impl New {
    fn turn(&self) -> RoomTurn {
        RoomTurn {
            id: 0, // it gets one when it is sent
            cause: RoomCause::Thread,
            text: self.text.clone(),
            from: self.from.clone(),
            request: self.request.clone(),
            quote: self.quote.clone(),
            about: self.about.into_iter().collect(),
            upto: 0,
        }
    }
}

impl Begin {
    pub fn by_user(&self) -> bool {
        self.by_user
    }
}

impl Host {
    // ---- how one begins ----

    pub(super) fn thread_order(&mut self, new: NewThread) {
        let (room, chat) = (new.room.clone(), new.chat.clone());
        match self.user_begins(new) {
            Ok(Some(thread)) => self.say(&FromKeeper::ThreadBegan { room, chat, thread }),
            Ok(None) => {} // the user was told why
            Err(error) => self.refuse(room, error.to_string()),
        }
    }

    fn user_begins(&mut self, new: NewThread) -> Result<Option<String>> {
        if self.ends {
            return Err(wrong("The keeper is about to end"));
        }
        written(&new.text)?;
        let app = self.app.clone();
        match (new.room, new.chat) {
            (Some(room), None) => {
                self.runs_room(&room)?;
                let quote = self.rooms.runs(&room)?.begin_from(&app, new.seq)?.text;
                let new = New {
                    from: None,
                    agent: new.agent,
                    title: new.title,
                    request: new.text.clone(),
                    text: new.text,
                    about: Some(new.seq),
                    quote: Some(quote),
                    rights: new.rights,
                };
                self.begins_in(&room, new)
            }
            (None, Some(chat)) => {
                agents::load(&app, &new.agent)?;
                chat::stored(&app, &chat)?;
                let seq = match (new.seq, &new.quote) {
                    (0, quote) => files::place(&app, &chat, quote.as_deref().unwrap_or_default())?,
                    (seq, _) => seq,
                };
                let thread = files::NewThread {
                    of: Of::Chat(&chat, seq),
                    agent: &new.agent,
                    title: &new.title,
                };
                let id = files::new_thread(&app, &thread)?;
                let turn = New {
                    from: None,
                    agent: new.agent,
                    title: new.title,
                    request: new.text.clone(),
                    text: new.text,
                    about: None,
                    quote: new.quote,
                    rights: new.rights,
                };
                self.waits_for_begin(&id, turn)?;
                Ok(Some(id))
            }
            _ => Err(wrong(EITHER)),
        }
    }

    /// Makes the chat of a thread in a room, and says on the board that it begins. `None` when the board cannot
    /// be written, which the user is told.
    pub(super) fn begins_in(&mut self, room: &str, new: New) -> Result<Option<String>> {
        let app = self.app.clone();
        let live = self.rooms.runs(room)?;
        if !live.room.agents.contains(&new.agent) {
            return Err(wrong(format!("{} is not in the room any more", new.agent)));
        }
        let title = files::named("thread", &new.title)?;
        let id = files::new_thread(
            &app,
            &files::NewThread {
                of: Of::Room(&live.room, live.board.last() + 1),
                agent: &new.agent,
                title: &title,
            },
        )?;
        let begins = BoardLine {
            about: new.about,
            thread: Some(id.clone()),
            title: Some(title),
            ..line(
                new.from.as_deref(),
                vec![new.agent.clone()],
                LineKind::Message,
                new.text.clone(),
            )
        };
        if self.put(room, begins).is_none() {
            let _ = chat::discard(&app, &id); // nobody knows of it
            return Ok(None);
        }
        self.waits_for_begin(&id, new)?;
        Ok(Some(id))
    }

    fn waits_for_begin(&mut self, id: &str, new: New) -> Result<()> {
        let thread = Thread::of(id, &chat::stored(&self.app, id)?);
        self.rooms.begins.push(Begin {
            thread: thread.ok_or_else(|| wrong("The chat of the thread is gone"))?,
            turn: new.turn(),
            by_user: new.from.is_none(),
            rights: new.rights,
        });
        self.rooms.look = true;
        Ok(())
    }

    // ---- who comes next ----

    /// What it takes for this agent to begin in a thread of a room.
    pub(super) fn thread_wish(&self, thread: &Thread, by_user: bool) -> Result<Wish> {
        Ok(Wish {
            room: thread.room.clone().unwrap_or_default(),
            chat: thread.chat.clone(),
            agent: thread.agent.clone(),
            writes: agents::load(&self.app, &thread.agent)?.settings.files == Files::Edit,
            by_user,
        })
    }

    /// Whether the first turn of a thread has begun, or has failed.
    pub(super) fn begin_thread(&mut self, chat: &str, writes: bool) -> bool {
        let begins = &mut self.rooms.begins;
        let Some(at) = begins.iter().position(|begin| begin.thread.chat == chat) else {
            return false; // the room has stopped
        };
        let begin = begins.remove(at);
        let sent = chat::stored(&self.app, chat).and_then(|meta| {
            let cwd = meta
                .get("cwd")
                .and_then(|cwd| cwd.as_str())
                .unwrap_or_default()
                .to_string();
            self.send(Send {
                chat: chat.into(),
                cwd,
                rights: begin.rights.clone(),
                task: None,
                writes,
                by_user: begin.by_user,
                turn: begin.turn.clone(),
            })
        });
        match sent {
            Ok(true) => true,
            Ok(false) => {
                self.rooms.begins.insert(at, begin);
                false
            }
            Err(error) => {
                self.thread_lost(&begin.thread, End::Failed, error.to_string());
                true
            }
        }
    }

    /// A thread that has not begun does not begin any more, for this reason.
    pub(super) fn thread_ends(&mut self, chat: &str, end: End, why: &str) {
        let begins = &mut self.rooms.begins;
        if let Some(at) = begins.iter().position(|begin| begin.thread.chat == chat) {
            let begin = begins.remove(at);
            self.thread_lost(&begin.thread, end, why.into());
        }
    }

    // ---- what the user writes in one ----

    /// Whether what the app says to a chat waits here until the thread has the files of its room, or why it is
    /// not taken. What comes while a turn of its own goes on is for that one.
    pub(super) fn thread_takes(&mut self, number: u64, line: &ToWaja) -> Result<bool> {
        let mut chats = self.chats.iter();
        let own = chats.find(|(_, chat)| chat.number == Some(number) && chat.there());
        let own = own.and_then(|(key, chat)| Some((*key, chat.part.as_ref()?.thread.clone()?)));
        let Some((key, thread)) = own else { return Ok(false) };
        match line {
            ToWaja::Message { .. } | ToWaja::Continue {} | ToWaja::Compact { .. } => {}
            ToWaja::Command { line, .. } if name(line) == "stop" => {
                self.drop_said(key, UNREAD);
                self.thread_ends(&thread.chat, End::Stopped, UNBEGUN);
                return Ok(false); // and what goes on there
            }
            _ => return Ok(false),
        }
        let Some(room) = &thread.room else { return Ok(false) };
        // what comes of it goes to the board
        self.runs_room(room)?;
        let live = self.rooms.runs(room)?;
        if !live.room.agents.contains(&thread.agent) {
            return Err(wrong(LEFT));
        }
        let Some(chat) = self.chats.get_mut(&key) else {
            return Ok(false);
        };
        let Some(part) = &mut chat.part else { return Ok(false) };
        part.halts = false; // the user wants something again
        if chat.log.goes_on() && part.said.is_empty() {
            return Ok(false);
        }
        chat.log.waits(line);
        part.said.push(line.clone());
        self.rooms.look = true;
        Ok(true)
    }

    /// Gives a thread what the user wrote in it.
    pub(super) fn pass_on(&mut self, key: u64, writes: bool) -> bool {
        let Some(chat) = self.chats.get_mut(&key) else {
            return false;
        };
        let Some(part) = &mut chat.part else { return false };
        // what goes on there has the files until it ends
        (part.writes, part.by_user) = (writes || part.writes && chat.log.goes_on(), true);
        for line in std::mem::take(&mut part.said) {
            chat.log.sent(&line);
            chat.program.send(encode_to(&line));
        }
        true
    }

    /// What waits in a thread is not done any more, for this reason.
    pub(super) fn drop_said(&mut self, key: u64, why: &str) {
        let Some(chat) = self.chats.get_mut(&key) else { return };
        let (number, said) = (
            chat.number,
            chat.part.as_mut().map(|part| std::mem::take(&mut part.said)),
        );
        for line in said.unwrap_or_default() {
            let id = match line {
                ToWaja::Message { id, .. } => Some(id),
                _ => None,
            };
            if let Some(number) = number {
                let line = FromWaja::Bad { id, text: why.into() };
                self.say(&FromKeeper::Chat { number, line });
            }
        }
    }

    // ---- how one ends ----

    /// A turn of a thread is over.
    pub(super) fn thread_over(&mut self, thread: &Thread, end: End, text: Option<String>) {
        self.rooms.look = true;
        let (end, text) = match (end, text) {
            (End::Said, None) => (End::Failed, NO_ANSWER.to_string()),
            (end, text) => (end, text.unwrap_or_else(|| STOPPED.to_string())),
        };
        if let Some(room) = &thread.room {
            let result = BoardLine {
                about: Some(thread.seq),
                thread: Some(thread.chat.clone()),
                end: match end {
                    End::Said => None,
                    End::Failed => Some(LineEnd::Failed),
                    End::Stopped => Some(LineEnd::Stopped),
                },
                ..line(Some(&thread.agent), vec![], LineKind::Result, text)
            };
            self.put(room, result);
        } else if let Some(parent) = &thread.parent {
            let outcome = Outcome {
                thread: thread.chat.clone(),
                title: thread.title.clone(),
                agent: thread.agent.clone(),
                state: state(end),
                text,
                at: self.app.now(),
            };
            // a chat that is deleted waits for nothing
            let _ = results::bring(&self.app, parent, &outcome);
        }
    }

    /// The same for one whose program cannot say it.
    pub(super) fn thread_lost(&mut self, thread: &Thread, end: End, text: String) {
        if thread.room.is_none() {
            // of one in a room the board says it
            let _ = files::stands(&self.app, &thread.chat, state(end), &text);
        }
        self.thread_over(thread, end, Some(text));
    }

    /// Nothing that waits in the threads of these agents begins any more. All of them without `agents`.
    pub(super) fn drop_threads(&mut self, room: &str, agents: Option<&[String]>) {
        let is = |thread: &Thread| {
            let own = agents.is_none_or(|agents| agents.contains(&thread.agent));
            own && thread.room.as_deref() == Some(room)
        };
        let begins = std::mem::take(&mut self.rooms.begins);
        let (gone, stay): (Vec<_>, Vec<_>) = begins.into_iter().partition(|begin| is(&begin.thread));
        self.rooms.begins = stay;
        let of = |chat: &Chat| chat.part.as_ref().and_then(|part| part.thread.as_ref()).is_some_and(is);
        let chats = self.chats.iter().filter(|(_, chat)| of(chat));
        let chats: Vec<u64> = chats.map(|(key, _)| *key).collect();
        for begin in gone {
            let why = agents.map_or(UNBEGUN, |_| LEFT);
            self.thread_lost(&begin.thread, End::Stopped, why.into());
        }
        for key in chats {
            self.drop_said(key, agents.map_or(UNREAD, |_| LEFT));
        }
    }
}

fn state(end: End) -> ThreadState {
    match end {
        End::Said => ThreadState::Done,
        End::Failed => ThreadState::Failed,
        End::Stopped => ThreadState::Stopped,
    }
}
