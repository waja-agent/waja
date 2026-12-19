//! One chat, made from what its program says and what the user does with it. What is sent to the
//! program is followed in `program.rs`, and the rules between the chats are in [`crate::shell`].
//!
//! The numbers of steps and questions are the program's and begin anew with every program. So
//! neither a step that runs nor a question outlives its program here, and none can be taken for one
//! of the next.

use waja_protocol::{self as protocol, Allow, FolderItem, FromWaja, ToWaja, Transcript, Why};

use crate::event::Way;
pub use crate::items::{Item, Items, Sent};
use crate::port::Open;
use crate::program::{self, Program, Refused, Replied, Then};
use crate::words;

/// The number of a chat in the app, which it has before `waja` gives it an id.
pub type Slot = u64;

/// For how long a chat counts as in use: the island goes on with it, and its program stays.
pub const IN_USE: f64 = 600.0;

/// What `waja` answers when nothing runs in the terminals of a chat.
const NOTHING_RUNS: &str = "No running terminals";
/// What it says of a chat that another program holds.
const ELSEWHERE: &str = "open in another session";
/// How it tells of a turn that was stopped.
const INTERRUPTED: &str = "Interrupted";

/// Where the last order to a chat came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum From {
    Island,
    Window,
}

#[derive(Debug)]
pub struct Chat {
    pub slot: Slot,
    /// What `waja` calls it; `None` until its first program says so.
    pub id: Option<String>,
    /// Empty while nothing was said in it.
    pub title: String,
    pub cwd: String,
    pub from: From,
    pub items: Items,
    pub work: Work,
    /// The questions that are open, in the order they came.
    pub asks: Vec<Ask>,
    pub draft: String,
    /// When the user last did something with it, or a turn ended.
    pub used: f64,
    /// Why the chat does not go on.
    pub trouble: Option<Trouble>,
    /// Why something that was asked for here was not done. It takes nothing away from the chat.
    pub note: Option<String>,
    /// Whether the last turn broke off, so that there is something to go on with.
    pub broken: bool,
    /// The project folders at and above `cwd`, as far as they were asked for.
    pub folders: Vec<FolderItem>,
    program: Program,
    past: Past,
    /// The number the app gave next when its last program was gone. What was asked before knows this
    /// chat with a program of ours.
    gone: u64,
}

/// What the program of a chat does.
#[derive(Clone, Debug, PartialEq)]
pub enum Work {
    Idle,
    Busy {
        since: f64,
        /// How many steps the turn began.
        steps: u32,
        /// The step that runs, the latest when there are several. Empty between two steps.
        now: String,
        why: Why,
        /// Why the provider is waited for, as long as it is.
        waiting: Option<String>,
    },
    /// The turn was told to stop, or its program to end.
    Stopping,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Trouble {
    /// The turn failed, or the program ended or did not start, for this reason.
    Said(String),
    /// The program ended in the middle of a turn.
    Died,
    /// Another program has the chat, such as a terminal. Nothing can be sent.
    OpenElsewhere,
}

/// A question of `waja`, until it says itself that it is over.
#[derive(Clone, Debug, PartialEq)]
pub struct Ask {
    pub what: protocol::Ask,
    pub came: f64,
    /// What the user answered.
    pub answered: Option<Allow>,
}

/// What was said before the app had the chat.
#[derive(Debug, PartialEq)]
enum Past {
    /// Nothing, or it is in the list.
    Known,
    Unknown,
    /// It was asked for when the list had so many items.
    Asked(usize),
}

impl Chat {
    /// A chat that begins with its first message.
    pub(crate) fn new(slot: Slot, from: From, cwd: String, now: f64) -> Chat {
        Chat {
            slot,
            id: None,
            title: String::new(),
            cwd,
            from,
            items: Items::default(),
            work: Work::Idle,
            asks: vec![],
            draft: String::new(),
            used: now,
            trouble: None,
            note: None,
            broken: false,
            folders: vec![],
            program: Program::None,
            past: Past::Known,
            gone: 0,
        }
    }

    /// A chat that `waja` has saved.
    pub(crate) fn saved(slot: Slot, id: String, title: String, cwd: String, now: f64) -> Chat {
        Chat {
            id: Some(id),
            title,
            past: Past::Unknown,
            ..Chat::new(slot, From::Window, cwd, now)
        }
    }

    // ---- what it is like ----

    /// Whether a turn runs, or something was sent that a turn is to begin with.
    pub fn works(&self) -> bool {
        self.work != Work::Idle || self.program.has_mail()
    }

    /// Whether nothing is done here and nothing is waited for.
    fn rests(&self) -> bool {
        !self.works() && self.asks.is_empty() && !self.program.renames()
    }

    pub fn in_use(&self, now: f64) -> bool {
        self.works() || now - self.used <= IN_USE
    }

    /// Whether nothing has happened in it yet, so that it can still become another one.
    pub(crate) fn is_blank(&self) -> bool {
        self.id.is_none() && self.items.is_empty() && !self.has_program()
    }

    pub(crate) fn has_program(&self) -> bool {
        self.program.is_there()
    }

    pub(crate) fn closes_for(&self, what: Then) -> bool {
        self.program.closes_for(what)
    }

    /// Whether it works in the folder or below it. Its own path may go there by a link: then `waja`
    /// has named the folder among those above it.
    pub(crate) fn is_within(&self, folder: &str) -> bool {
        let rest = self.cwd.strip_prefix(folder.trim_end_matches('/'));
        rest.is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
            || self.folders.iter().any(|item| item.path == folder)
    }

    /// Whether what was asked under the number `call` may have seen a program of ours.
    pub(crate) fn held(&self, call: u64) -> bool {
        self.has_program() || call < self.gone
    }

    // ---- what the user does with it ----

    /// The user is at it, so its program is not let go.
    pub(crate) fn touch(&mut self, now: f64) {
        self.used = now;
        self.program.used();
    }

    /// The user does something else now than what the note is about.
    pub(crate) fn turns_to(&mut self, now: f64) {
        self.touch(now);
        self.note = None;
    }

    pub(crate) fn say(&mut self, text: String, way: &mut Way) {
        self.turns_to(way.now);
        self.trouble = None;
        let id = way.number();
        self.items.say(id, text.clone());
        let hints = vec![];
        self.send(ToWaja::Message { id, text, hints }, way);
    }

    /// Sends a lost message as a new one, at the end of the list.
    pub(crate) fn say_again(&mut self, number: u64, way: &mut Way) {
        if let Some(text) = self.items.take_lost(number) {
            self.say(text, way);
        }
    }

    pub(crate) fn go_on(&mut self, way: &mut Way) {
        if self.id.is_some() && !self.works() {
            self.turns_to(way.now);
            self.trouble = None;
            self.send(ToWaja::Continue {}, way);
        }
    }

    pub(crate) fn answer(&mut self, number: u64, allow: Allow, way: &mut Way) {
        if self.program.is_closing() || self.work == Work::Stopping {
            return; // no is the answer already
        }
        let open = |ask: &&mut Ask| ask.what.id == number && ask.answered.is_none();
        if let Some(ask) = self.asks.iter_mut().find(open) {
            ask.answered = Some(allow);
            self.turns_to(way.now);
            self.send(ToWaja::Answer { id: number, allow }, way);
        }
    }

    pub(crate) fn stop(&mut self, way: &mut Way) {
        if matches!(self.work, Work::Busy { .. }) {
            self.work = Work::Stopping;
            self.turns_to(way.now);
            self.command("stop".into(), way);
        }
    }

    /// Names it through its program. False when it has none.
    pub(crate) fn rename(&mut self, title: &str, way: &mut Way) -> bool {
        let line = match &self.id {
            Some(id) if self.has_program() => program::rename(id, title),
            _ => return false,
        };
        self.command(line, way);
        true
    }

    fn command(&mut self, line: String, way: &mut Way) -> u64 {
        let id = way.number();
        self.send(ToWaja::Command { id, line }, way);
        id
    }

    // ---- its program ----

    fn send(&mut self, message: ToWaja, way: &mut Way) {
        if let ToWaja::Message { id, .. } = &message {
            let state = if self.works() { Sent::Queued } else { Sent::Read };
            self.items.mark([*id], state);
        }
        let every = way.every;
        self.program.send(self.slot, message, way, || Open {
            chat: self.id.clone(),
            cwd: self.cwd.clone(),
            every,
        });
    }

    /// Tells the program to end, whatever it does, for `then`. False when there is none.
    pub(crate) fn close(&mut self, then: Then, way: &mut Way) -> bool {
        let dropped = self.program.close(self.slot, then, way);
        self.items.mark(dropped, Sent::Lost);
        if self.work != Work::Idle {
            self.work = Work::Stopping;
        }
        self.has_program()
    }

    /// The settings its program was started with do not count any more.
    pub(crate) fn outdate(&mut self) {
        self.program.outdate();
    }

    /// Closes a program with old settings once nothing is done there.
    pub(crate) fn renew(&mut self, way: &mut Way) {
        if self.program.is_old() && self.rests() {
            self.close(Then::Nothing, way);
        }
    }

    /// Time went by: an idle chat is asked whether something runs in its terminals. Nothing is told
    /// of what goes on behind a step that is `open`.
    pub(crate) fn tick(&mut self, way: &mut Way) {
        if self.rests() && way.now - self.used >= IN_USE && self.program.is_due(way.now) {
            let id = self.command("terminals".into(), way);
            self.program.asked(id, way.now);
        }
    }

    /// The program has ended, and says why if it knows. Gives what the app closed it for.
    pub(crate) fn gone(&mut self, said: Option<String>, way: &mut Way) -> Then {
        if !self.has_program() {
            return Then::Nothing;
        }
        self.gone = way.next;
        let (sent, renames) = (self.program.has_mail(), self.program.renames());
        let (unread, after) = self.program.gone();
        self.items.mark(unread, Sent::Lost);
        let worked = self.work != Work::Idle;
        if worked {
            self.used = way.now;
            self.broken = true;
        }
        self.rest();
        if let Some(after) = after {
            for message in after.send {
                self.send(message, way);
            }
            return after.then;
        }
        if renames {
            self.note = Some(said.clone().unwrap_or_else(|| words::WAJA_SAID_NOTHING.into()));
        }
        match said {
            _ if worked => self.trouble = Some(Trouble::Died),
            Some(said) if said.contains(ELSEWHERE) => self.trouble = Some(Trouble::OpenElsewhere),
            Some(said) => self.trouble = Some(Trouble::Said(said)),
            // it did not live to go on, so the turn is where it was
            None if sent && self.broken => self.trouble = Some(Trouble::Died),
            None => {}
        }
        Then::Nothing
    }

    // ---- what its program says ----

    /// Takes in a message of the program. True when the list of chats is another one now.
    pub(crate) fn hear(&mut self, message: FromWaja, way: &mut Way) -> bool {
        if !self.has_program() {
            return false;
        }
        match message {
            FromWaja::Session { id, .. } => {
                let new = self.id.as_ref() != Some(&id);
                self.id = Some(id);
                return new;
            }
            FromWaja::Turn { why } => self.begin(why, way.now),
            FromWaja::Delta { text } => {
                self.waits(None);
                self.items.piece(&text);
            }
            FromWaja::Assistant { text } => {
                self.waits(None);
                self.items.whole(text);
            }
            FromWaja::Usage(_) => {
                self.waits(None);
                self.items.count();
            }
            FromWaja::Step(step) => {
                self.waits(None);
                let begins = self.items.step(step);
                let running = self.items.running().unwrap_or_default();
                if let Work::Busy { steps, now, .. } = &mut self.work {
                    *steps += u32::from(begins);
                    *now = running.to_string();
                }
            }
            FromWaja::Ask(what) => {
                self.waits(None);
                self.asks.push(Ask {
                    what,
                    came: way.now,
                    answered: None,
                });
            }
            FromWaja::Asked { id, .. } => self.asks.retain(|ask| ask.what.id != id),
            FromWaja::Waiting { text } => {
                self.items.take_back();
                self.waits(Some(text));
            }
            FromWaja::Queued { id } => {
                if self.program.queued(id) {
                    self.items.mark([id], Sent::Queued);
                }
            }
            FromWaja::Read { id } => {
                if self.program.read(id) {
                    self.items.mark([id], Sent::Read);
                }
            }
            FromWaja::Done {} => {
                self.end(way.now);
                return true;
            }
            FromWaja::Error { text } => {
                self.end(way.now);
                self.broken = true;
                if text != INTERRUPTED {
                    self.trouble = Some(Trouble::Said(text));
                }
                return true;
            }
            FromWaja::Reply { id, output, code } => return self.replied(id, output.trim(), code, way),
            FromWaja::Bad { id, text } => self.refused(id, text),
            FromWaja::Unknown(_) => {}
        }
        false
    }

    fn begin(&mut self, why: Why, now: f64) {
        if self.work != Work::Idle {
            self.end(now); // no turn begins within another
        }
        let first = self.program.begins(why);
        self.items.mark(first, Sent::Read);
        self.trouble = None;
        self.broken = false;
        self.work = if self.program.is_closing() {
            Work::Stopping
        } else {
            Work::Busy {
                since: now,
                steps: 0,
                now: String::new(),
                why,
                waiting: None,
            }
        };
    }

    fn end(&mut self, now: f64) {
        let unread = self.program.ends();
        self.items.mark(unread, Sent::Lost);
        self.used = now;
        self.rest();
    }

    /// No turn runs, so nothing of one does.
    fn rest(&mut self) {
        self.work = Work::Idle;
        self.asks.clear();
        self.items.rest();
    }

    /// The turn waits for the provider for this reason, or not any more.
    fn waits(&mut self, why: Option<String>) {
        if let Work::Busy { waiting, .. } = &mut self.work {
            *waiting = why;
        }
    }

    /// What became of a command. True when the chat has another name now.
    fn replied(&mut self, number: u64, output: &str, code: i32, way: &mut Way) -> bool {
        match self.program.replied(number) {
            Replied::Rename if code == 0 => return true,
            Replied::Rename => self.note = Some(output.strip_prefix("Error: ").unwrap_or(output).to_string()),
            Replied::Terminals => {
                if code == 0 && output == NOTHING_RUNS && self.rests() {
                    self.close(Then::Nothing, way);
                }
            }
            Replied::Nothing => {}
        }
        false
    }

    fn refused(&mut self, number: Option<u64>, why: String) {
        match self.program.refused(number) {
            Refused::Message(id) => self.items.mark([id], Sent::Lost),
            Refused::Order => {}
            Refused::Nothing => {
                let Some(ask) = self.asks.iter_mut().find(|ask| Some(ask.what.id) == number) else {
                    return; // nobody waits for it, as for an answer that came too late
                };
                ask.answered = None;
            }
        }
        self.note = Some(why);
    }

    // ---- what it said before ----

    /// Whether its past has to be asked for; then that counts as done.
    pub(crate) fn asks_for_its_past(&mut self) -> bool {
        let unknown = self.past == Past::Unknown;
        if unknown {
            self.past = Past::Asked(self.items.len());
        }
        unknown
    }

    /// What it said is not known any more: it was not told, or somebody else goes on with it.
    pub(crate) fn forget_its_past(&mut self) {
        self.past = Past::Unknown;
    }

    /// Takes in what it said so far. What the app sent since it asked stays behind that. Once the
    /// list was not empty, some of it would be there twice: then the answer takes the place of all
    /// but the lost messages, and counts only when nothing has happened since.
    pub(crate) fn remember(&mut self, told: Transcript, way: &mut Way) {
        let Past::Asked(then) = self.past else { return };
        if then > 0 && (then != self.items.len() || !self.rests()) {
            self.past = Past::Unknown;
            return;
        }
        if then > 0 {
            self.items.replace(told.items, way);
        } else {
            self.items.put_before(told.items, way);
        }
        self.past = Past::Known;
        self.named(told.title, told.cwd);
    }

    /// What `waja` calls it, and where it is.
    pub(crate) fn named(&mut self, title: String, cwd: String) {
        self.title = title;
        if !cwd.is_empty() {
            self.cwd = cwd;
        }
    }
}
