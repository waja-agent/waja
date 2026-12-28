//! One chat, made from what its program says and what the user does with it. What is sent to the
//! program is followed in `program.rs`, and the rules between the chats are in [`crate::shell`].
//!
//! The numbers of steps and questions are the program's and begin anew with every program. So
//! neither a step that runs nor a question outlives its program here, and none can be taken for one
//! of the next.

mod joins;

use std::collections::BTreeMap;

use joins::Joins;
use waja_protocol::keeper::{Ceiling, KeeperSettings};
use waja_protocol::{self as protocol, Allow, FolderItem, FromWaja, StepState, ToWaja, Transcript, Why};

use crate::event::Way;
pub use crate::items::{Item, Items, Sent};
use crate::past::Past;
use crate::port::Open;
use crate::program::{Program, Refused, Renewal, Replied, Then, TurnPolicy};
use crate::swarm::{Run, Worker};

/// The number of a chat in the app, which it has before `waja` gives it an id.
pub type Slot = u64;

/// For how long a chat counts as in use: the island goes on with it, and its program stays.
pub const IN_USE: f64 = 600.0;

/// For how long a question to the user waits for the word of a program whether something runs in its
/// terminals.
const LOOKS: f64 = 1.0;

/// What `waja` answers when nothing runs in the terminals of a chat.
const NOTHING_RUNS: &str = "No running terminals";
/// What it says of a chat that another program holds.
const ELSEWHERE: &str = "open in another session";
/// What it says of a chat that somebody took away. It keeps one before it tells its id.
const NO_CHAT: &str = "No chat with the id";
/// How many characters of a message `waja` takes for the name of a chat that has none.
const FIRST_LINE: usize = 200;
/// How it tells of a turn that was stopped.
const INTERRUPTED: &str = "Interrupted";

/// Where the last order to a chat came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum From {
    Island,
    Window,
}

#[derive(Debug)]
pub(crate) struct PendingChoice {
    pub id: u64,
    pub wire: u64,
    /// What is asked at once, in this order. There is one at least.
    pub prompts: Vec<waja_protocol::Choice>,
    pub sent: bool,
}

/// Remember what was selected at submission even if the user changes mode again.
#[derive(Debug)]
struct Pending {
    message: ToWaja,
    permission: TurnPolicy,
}

fn permission(way: &Way) -> TurnPolicy {
    TurnPolicy::new(&way.permissions, way.every)
}

/// A cancellation can be sent before the original grant has been acknowledged.
#[derive(Debug)]
struct TurnAccess {
    generation: u64,
    grant: Option<u64>,
    revoke: Option<u64>,
    full: bool,
    /// Whether no rule of the settings holds it back, so that it covers everything.
    all: bool,
}

/// A ceiling that stopped a turn while no app was there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limit {
    pub why: Ceiling,
    /// How much that was: minutes or tokens. It is what is set when the app hears of it, as the keeper tells
    /// only what it was.
    pub most: Option<u64>,
}

impl Limit {
    pub(crate) fn of(why: Ceiling, set: &KeeperSettings) -> Limit {
        let most = match why {
            Ceiling::Time => set.minutes,
            Ceiling::Tokens => set.tokens,
        };
        Limit { why, most }
    }
}

#[derive(Debug)]
pub struct Chat {
    pub slot: Slot,
    /// What `waja` calls it; `None` until its first program says so.
    pub id: Option<String>,
    /// Empty while nothing was said in it.
    pub title: String,
    pub cwd: String,
    /// The lasting agent that it is a chat of; `None` is Waja itself.
    pub agent: Option<String>,
    /// The room that it belongs to, also as a thread.
    pub room: Option<String>,
    pub thread: bool,
    /// The chat that it began from as a thread, when it did not begin in a room.
    pub parent: Option<String>,
    pub from: From,
    pub items: Items,
    /// The team of the last turn that sent one out, and those before it, the earliest first.
    pub(crate) swarm: Run,
    pub(crate) earlier: Vec<Run>,
    pub work: Work,
    /// The last turn that the user began, with a message, the queue or going on. One that `waja`
    /// begins by itself takes nothing away from it. When the user ended it themselves there is
    /// nothing to tell of it, and it is forgotten.
    pub turn: Option<Turn>,
    /// The questions that are open, in the order they came.
    pub asks: Vec<Ask>,
    browser: Option<u64>,
    pub(crate) choice: Option<PendingChoice>,
    pub(crate) compacting: bool,
    manual_compaction: bool,
    pub draft: String,
    pub(crate) compose: waja_protocol::Compose,
    /// When the user last did something with it, or a turn ended.
    pub used: f64,
    /// Why the chat does not go on.
    pub trouble: Option<Trouble>,
    /// Why something that was asked for here was not done. It takes nothing away from the chat.
    pub note: Option<String>,
    /// Whether the command that goes on with it in a terminal has just been put on the clipboard.
    pub copied: bool,
    /// Whether the last turn broke off, so that there is something to go on with.
    pub broken: bool,
    /// What stopped its last turn, when it came to a ceiling while no app was there.
    pub limit: Option<Limit>,
    /// The project folders at and above `cwd`, as far as they were asked for.
    pub folders: Vec<FolderItem>,
    spoken: Vec<u64>,
    reading: bool,
    pub(crate) read_back: Option<String>,
    program: Program,
    /// As long as the app learns from the keeper what its program has said.
    joins: Option<Joins>,
    access: Option<TurnAccess>,
    /// Whether something was left running in the terminals of its program, as far as that is known.
    left: bool,
    /// The number of the command that asks what runs there, and since when, while a question to the user
    /// waits for it.
    look: Option<(u64, f64)>,
    /// The number of the command that takes back what a turn of `waja` did to files, or does it again, and
    /// that turn.
    undoes: Option<(u64, String)>,
    /// The messages of the user that the program was not given yet, and `continue`, in their order.
    waiting: Vec<Pending>,
    /// Whether its program is wanted for its own clock: there is something to send, and no keeper does it.
    pub(crate) wakes: bool,
    past: Past,
    /// The pieces of the last request, once they were asked for.
    pub request: Request,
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

/// When a turn ran. One whose program did not live to begin it began and ended at once.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Turn {
    /// A number of the app. A later turn has a higher one.
    pub id: u64,
    pub began: f64,
    /// `None` while it runs, also when it was told to stop.
    pub ended: Option<f64>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Trouble {
    /// The turn failed, or the program ended or did not start, for this reason.
    Said(String),
    /// The program ended in the middle of a turn, and not because the user wanted it.
    Died,
    /// Another program has the chat, such as a terminal. Nothing can be sent.
    OpenElsewhere,
}

/// A question of `waja`, until it says itself that it is over.
#[derive(Clone, Debug, PartialEq)]
pub struct Ask {
    /// A number of the app, for [`Action::Answer`](crate::shell::Action::Answer). That of `waja`
    /// may come again with its next program.
    pub id: u64,
    pub what: protocol::Ask,
    pub came: f64,
    /// What the user answered.
    pub answered: Option<Allow>,
}

/// What the app has to do when the program of a chat has ended.
pub(crate) struct Gone {
    pub then: Then,
    /// The name that the chat is to get now.
    pub name: Option<String>,
    /// Whether what `waja` has kept has to be asked for.
    pub past: bool,
}

/// The last request of a chat, piece by piece, as far as `waja` was asked for it.
#[derive(Debug, Default)]
pub struct Request {
    /// The pieces in the order in which they were sent, or why there are none.
    pub pieces: Option<Result<Vec<protocol::Piece>, String>>,
    /// The texts of some of them by their places.
    pub texts: BTreeMap<u64, Result<protocol::PieceText, String>>,
    /// Another request went out since then.
    pub old: bool,
}

impl Request {
    /// How many texts are kept. One may be as long as a file.
    const KEPT: usize = 8;

    pub(crate) fn told(&mut self, pieces: Result<Vec<protocol::Piece>, String>) {
        *self = Self {
            pieces: Some(pieces),
            ..Self::default()
        };
    }

    pub(crate) fn told_text(&mut self, at: u64, text: Result<protocol::PieceText, String>) {
        if self.texts.len() >= Self::KEPT {
            self.texts.clear();
        }
        self.texts.insert(at, text);
    }
}

impl Chat {
    /// A chat that begins with its first message.
    pub(crate) fn new(slot: Slot, from: From, cwd: String, now: f64) -> Chat {
        Chat {
            slot,
            id: None,
            title: String::new(),
            cwd,
            agent: None,
            room: None,
            thread: false,
            parent: None,
            from,
            items: Items::default(),
            swarm: Default::default(),
            earlier: vec![],
            work: Work::Idle,
            turn: None,
            asks: vec![],
            browser: None,
            choice: None,
            compacting: false,
            manual_compaction: false,
            draft: String::new(),
            compose: Default::default(),
            used: now,
            trouble: None,
            note: None,
            copied: false,
            broken: false,
            limit: None,
            folders: vec![],
            spoken: vec![],
            reading: false,
            read_back: None,
            program: Program::None,
            joins: None,
            access: None,
            left: false,
            look: None,
            undoes: None,
            waiting: vec![],
            wakes: false,
            past: Past::new(true),
            request: Request::default(),
            gone: 0,
        }
    }

    /// A chat that `waja` has saved.
    pub(crate) fn saved(slot: Slot, id: String, title: String, cwd: String, now: f64) -> Chat {
        Chat {
            id: Some(id),
            title,
            past: Past::new(false),
            ..Chat::new(slot, From::Window, cwd, now)
        }
    }

    // ---- what it is like ----

    /// Whether it belongs to a room or to another chat, so that no list has it.
    pub fn is_apart(&self) -> bool {
        self.room.is_some() || self.parent.is_some()
    }

    /// The teams that it sent out, the earliest first.
    pub(crate) fn teams(&self) -> impl DoubleEndedIterator<Item = &Run> {
        let all = self.earlier.iter().chain([&self.swarm]);
        all.filter(|run| !run.workers.is_empty())
    }

    /// Those of its teams that are this lasting agent.
    pub(crate) fn workers_of<'a>(&'a self, agent: &'a str) -> impl Iterator<Item = &'a Worker> {
        let all = self.teams().flat_map(|run| &run.workers);
        all.filter(move |worker| worker.agent.as_deref() == Some(agent))
    }

    /// Whether a turn runs, or something was sent that a turn is to begin with.
    pub fn works(&self) -> bool {
        self.work != Work::Idle || self.program.has_mail() || !self.waiting.is_empty() || self.joins_work()
    }

    /// Whether nothing is done in its program, and nothing is expected of it.
    pub(crate) fn rests(&self) -> bool {
        let ordered = self.program.has_mail() || self.program.is_naming() || self.undoes.is_some();
        self.work == Work::Idle && !ordered && self.asks.is_empty() && !self.is_joined()
    }

    /// Whether what a turn did to files can be taken back now. While the model works its files are its own.
    pub fn can_undo(&self) -> bool {
        self.rests() && !self.works() && !self.holds() && self.trouble != Some(Trouble::OpenElsewhere)
    }

    /// Whether its program has the settings from before the last change. It keeps them while it
    /// works, and while something runs in its terminals; then
    /// [`Action::Renew`](crate::shell::Action::Renew) ends it.
    pub fn has_old_settings(&self) -> bool {
        self.program.has_old_settings()
    }

    /// The mode and effective ask-before-every-call flag for work already in this program.
    pub fn active_permission(&self) -> Option<(protocol::PermissionMode, bool)> {
        self.active_policy().map(|policy| (policy.mode, policy.every))
    }

    pub fn unrestricted(&self) -> bool {
        self.active_policy().is_some_and(|p| p.unrestricted)
    }

    fn active_policy(&self) -> Option<TurnPolicy> {
        let mut policy = self.program.active_permission()?;
        if self.has_turn_access() {
            policy.mode = protocol::PermissionMode::Bypass;
            policy.unrestricted = self.access.as_ref().is_some_and(|a| a.all);
        }
        Some(policy)
    }

    pub fn has_turn_access(&self) -> bool {
        self.access.as_ref().is_some_and(|a| a.full)
    }

    pub fn turn_access_pending(&self) -> bool {
        self.access
            .as_ref()
            .is_some_and(|a| a.grant.is_some() || a.revoke.is_some())
    }

    /// The generation is local to the current program. Neither a later turn nor a
    /// new message read into this one may inherit confirmation for the old request.
    pub fn turn_access_target(&self) -> Option<u64> {
        if !matches!(
            self.work,
            Work::Busy {
                why: Why::Message | Why::Queue | Why::Continue,
                ..
            }
        ) || self.access.is_some()
            || self.compacting
            || self.choice.is_some()
            || !self.asks.is_empty()
            || !self.waiting.is_empty()
        {
            return None;
        }
        self.program.turn_access_target()
    }

    pub(crate) fn confirm_access(&mut self, generation: u64, way: &mut Way) -> Option<u64> {
        if self.turn_access_target() != Some(generation) {
            return None;
        }
        let id = way.number();
        self.access = Some(TurnAccess {
            generation,
            grant: Some(id),
            revoke: None,
            full: false,
            all: !way.every && way.permissions.can_allow_all_commands(),
        });
        self.send(
            ToWaja::TurnAccess {
                id,
                generation,
                enabled: true,
            },
            permission(way),
            way,
        );
        Some(id)
    }

    pub(crate) fn revoke_access(&mut self, way: &mut Way) {
        let Some(access) = &mut self.access else { return };
        if access.revoke.is_some() {
            return;
        }
        let generation = access.generation;
        let id = way.number();
        access.revoke = Some(id);
        self.send(
            ToWaja::TurnAccess {
                id,
                generation,
                enabled: false,
            },
            permission(way),
            way,
        );
    }

    /// Consume only a matching access reply. True asks the shell to persist a
    /// confirmed grant if no later selection has superseded it.
    pub(crate) fn access_reply(&mut self, message: &FromWaja) -> Option<(u64, bool)> {
        let access = self.access.as_mut()?;
        let (id, ok) = match message {
            FromWaja::Reply { id, code, .. } => (*id, *code == 0),
            FromWaja::Bad { id: Some(id), .. } => (*id, false),
            _ => return None,
        };
        if access.grant == Some(id) {
            access.grant = None;
            access.full = ok;
            if !ok && access.revoke.is_none() {
                self.access = None;
                self.note = Some("เปิดสิทธิ์เต็มสำหรับงานนี้ไม่ได้ สิทธิ์เดิมยังคงอยู่".into());
            }
            return Some((id, ok && matches!(self.work, Work::Busy { .. })));
        }
        if access.revoke == Some(id) {
            access.revoke = None;
            if ok || (!access.full && access.grant.is_none()) {
                self.access = None;
            } else {
                self.note = Some("ยังยกเลิกสิทธิ์เต็มสำหรับงานนี้ไม่ได้ โปรดหยุดงานหากต้องการระงับสิทธิ์ทันที".into());
            }
            return Some((id, false));
        }
        None
    }

    /// Whether something runs in its terminals that ends with its program, as far as that is known. The
    /// turn that began it is over.
    pub fn leaves_open(&self) -> bool {
        self.left && self.has_program()
    }

    /// Whether its program was asked for that, and has not answered yet.
    pub fn is_looked_at(&self) -> bool {
        self.look.is_some()
    }

    pub fn in_use(&self, now: f64) -> bool {
        self.works() || now - self.used <= IN_USE
    }

    /// Whether nothing is shown of it only because `waja` was asked for what it has kept.
    pub fn is_being_read(&self) -> bool {
        self.items.is_empty() && (self.past.is_asked() || self.is_joined())
    }

    /// Whether nothing has happened in it yet, so that it can still become another one.
    pub fn is_blank(&self) -> bool {
        self.id.is_none() && self.items.is_empty() && !self.has_program()
    }

    /// Whether `waja` knows nothing of it, and nothing tells it of it now.
    pub(crate) fn is_unknown(&self) -> bool {
        self.id.is_none() && !self.has_program()
    }

    /// Whether its program has still to say which chat it is.
    pub(crate) fn is_nameless(&self) -> bool {
        self.id.is_none() && self.has_program()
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
        self.copied = false;
    }

    /// `effort` is how hard the model thinks if nothing was chosen here.
    pub(crate) fn say_with(
        &mut self,
        mut text: String,
        voice: Option<Vec<waja_protocol::Hint>>,
        context_window: Option<u64>,
        effort: Option<String>,
        way: &mut Way,
    ) {
        let compose = if self.from == From::Window {
            waja_protocol::Compose {
                questions: true,
                compact_at: way.compact_at,
                context_window,
                mode: self.compose.mode,
                inference: self.asks_of(effort),
                // Voice is a separate message. Leave the typed draft and its files together.
                files: if voice.is_some() {
                    Vec::new()
                } else {
                    std::mem::take(&mut self.compose.files)
                },
                request: None,
            }
        } else {
            waja_protocol::Compose {
                context_window,
                compact_at: way.compact_at,
                ..Default::default()
            }
        };
        for path in &compose.files {
            if !text.is_empty() && !text.ends_with('\n') {
                text.push('\n');
            }
            text.push_str("📎 ");
            text.push_str(path.rsplit('/').next().unwrap_or(path));
        }
        self.submit(text, compose, voice, way);
    }

    fn submit(
        &mut self,
        text: String,
        compose: waja_protocol::Compose,
        voice: Option<Vec<waja_protocol::Hint>>,
        way: &mut Way,
    ) {
        self.turns_to(way.now);
        self.trouble = None;
        let id = way.number();
        self.items.say(id, text.clone(), compose.clone());
        if voice.is_some() {
            self.spoken.push(id);
        }
        let hints = voice.unwrap_or_default();
        self.queue(
            ToWaja::Message {
                id,
                text,
                hints,
                compose,
            },
            way,
        );
    }

    /// Sends a lost message as a new one, at the end of the list.
    pub(crate) fn say_again(&mut self, number: u64, way: &mut Way) {
        if let Some((text, compose)) = self.items.take_lost(number) {
            self.submit(text, compose, None, way);
        }
    }

    /// What was picked here for the model, and `effort` where that says nothing of it.
    fn asks_of(&self, effort: Option<String>) -> waja_protocol::Inference {
        let mut inference = self.compose.inference.clone();
        inference.effort = inference.effort.or(effort);
        inference
    }

    pub(crate) fn compact(&mut self, context_window: Option<u64>, effort: Option<String>, way: &mut Way) {
        self.turns_to(way.now);
        self.trouble = None;
        self.queue(
            ToWaja::Compact {
                context_window,
                inference: self.asks_of(effort),
            },
            way,
        );
    }

    /// Takes back all that a turn of `waja` did to files, or does it again if it was taken back.
    pub(crate) fn undo(&mut self, turn: String, way: &mut Way) {
        let line = match self.items.undone.get(&turn) {
            Some(snapshot) => format!("revert {snapshot}"),
            None => format!("revert turn {turn}"),
        };
        let id = way.number();
        self.undoes = Some((id, turn));
        (self.used, self.note) = (way.now, None);
        self.send(ToWaja::Command { id, line }, permission(way), way);
    }

    /// Changes what it sends by itself, in the program that is there. `None` while that cannot be told.
    pub(crate) fn schedule(&mut self, line: String, way: &mut Way) -> Option<u64> {
        let told = !self.is_joined() && !self.program.is_closing();
        told.then(|| self.program.command(self.slot, line, way)).flatten()
    }

    /// What became of it. A failure changed nothing.
    fn undid(&mut self, turn: String, output: &str, code: i32) {
        let snapshot = output.rsplit_once("Snapshot ").map(|(_, id)| id.trim());
        match snapshot.filter(|_| code == 0) {
            Some(_) if self.items.undone.remove(&turn).is_some() => {}
            Some(id) => {
                self.items.undone.insert(turn, id.to_string());
            }
            None => self.note = Some(output.strip_prefix("Error: ").unwrap_or(output).to_string()),
        }
    }

    pub(crate) fn go_on(&mut self, way: &mut Way) {
        if self.id.is_some() && !self.works() {
            self.turns_to(way.now);
            self.trouble = None;
            self.queue(ToWaja::Continue {}, way);
        }
    }

    pub(crate) fn browser_result(&mut self, id: u64, ok: bool, text: String, way: &mut Way) {
        if self.browser == Some(id) {
            self.browser = None;
            self.send(ToWaja::BrowserResult { id, ok, text }, permission(way), way);
        }
    }

    /// Sends the answers to what is asked, in the same order. One that is skipped alone skips all of it.
    pub(crate) fn choose(&mut self, number: u64, replies: Vec<waja_protocol::Selection>, way: &mut Way) {
        if matches!(self.work, Work::Busy { .. })
            && !self.program.is_closing()
            && let Some(q) = &mut self.choice
            && q.id == number
            && !q.sent
            && waja_protocol::Choice::answered(&q.prompts, &replies)
        {
            q.sent = true;
            let id = q.wire;
            self.turns_to(way.now);
            let mut replies = replies.into_iter();
            if let Some(reply) = replies.next() {
                let more = replies.collect();
                self.send(ToWaja::Choose { id, reply, more }, permission(way), way);
            }
        }
    }

    pub(crate) fn answer(&mut self, number: u64, allow: Allow, way: &mut Way) {
        if self.program.is_closing() || self.work == Work::Stopping {
            return; // no is the answer already
        }
        let open = |ask: &&mut Ask| ask.id == number && ask.answered.is_none();
        if let Some(ask) = self.asks.iter_mut().find(open) {
            ask.answered = Some(allow);
            let id = ask.what.id;
            self.turns_to(way.now);
            self.send(ToWaja::Answer { id, allow }, permission(way), way);
        }
    }

    pub(crate) fn stop(&mut self, way: &mut Way) {
        if matches!(self.work, Work::Busy { .. }) {
            self.work = Work::Stopping;
            self.turns_to(way.now);
            self.program.command(self.slot, "stop".into(), way);
        }
    }

    /// Whether it is still called by what the user wrote: `waja` calls a chat that nobody named by the
    /// first line of its last message.
    pub(crate) fn is_unnamed(&self) -> bool {
        if self.program.gets_name() {
            return false;
        }
        let title = self.title.trim();
        let begins = |text: &str| {
            let line = text.lines().find(|line| !line.trim().is_empty()).unwrap_or_default();
            let line = line.split_whitespace().collect::<Vec<_>>().join(" ");
            line.chars().take(FIRST_LINE).collect::<String>().trim() == title
        };
        title.is_empty()
            || self
                .items
                .iter()
                .any(|item| matches!(item, Item::User { text, .. } if begins(text)))
    }

    /// Names it through its program, or once that is gone. False when it has none.
    pub(crate) fn rename(&mut self, title: &str, way: &mut Way) -> bool {
        if self.is_named_later(title) {
            return true;
        }
        let Some(id) = &self.id else { return false };
        self.program.name(self.slot, id, title, way)
    }

    /// Takes in what was typed for it in another place.
    pub(crate) fn types_too(&mut self, text: String) {
        if self.draft.trim().is_empty() {
            self.draft = text;
        } else if !text.trim().is_empty() {
            self.draft = format!("{}\n{text}", self.draft);
        }
    }

    /// Gives it another folder, as long as `waja` knows nothing of it.
    pub(crate) fn move_to(&mut self, folder: String) -> bool {
        if self.is_unknown() {
            self.cwd = folder;
            self.folders.clear();
        }
        self.is_unknown()
    }

    // ---- its program ----

    fn queue(&mut self, message: ToWaja, way: &Way) {
        let permission = permission(way);
        if self.waiting.is_empty() && self.program.kept() {
            self.program
                .check_permission(self.active_policy().as_ref() != Some(&permission), true);
        }
        self.waiting.push(Pending { message, permission });
    }

    fn send(&mut self, message: ToWaja, policy: TurnPolicy, way: &mut Way) {
        let open = self.open_with(policy, way);
        self.program.send(self.slot, message, way, || open);
    }

    fn open_with(&self, policy: TurnPolicy, way: &Way) -> Open {
        let mut permissions = way.permissions.clone();
        permissions.mode = policy.mode;
        permissions.deny_prompts = policy.deny_prompts;
        permissions.allow_all_commands = policy.unrestricted;
        Open {
            chat: self.id.clone(),
            cwd: self.cwd.clone(),
            every: policy.every,
            permissions,
            // a saved chat knows its own
            agent: self.agent.clone().filter(|_| self.id.is_none()),
            rooms: self.is_apart(),
        }
    }

    /// Whether what the user sends has to wait: for the end of a program, for its word whether it
    /// ends, for what was said before, or for a program that is trusted.
    fn holds(&self) -> bool {
        let goes = self.program.is_closing() || self.program.is_asked_to_go() || self.program.is_distrusted();
        goes || self.past.is_asked() || self.is_joined()
    }

    /// Whether something that the user sent is still to go out.
    pub(crate) fn is_to_send(&self) -> bool {
        !self.waiting.is_empty()
    }

    /// Does what can be done now, whatever it was that happened. `held` says that a short command has
    /// to end before anything is sent. True when what `waja` has kept has to be asked for before that.
    pub(crate) fn settle(&mut self, held: bool, way: &mut Way) -> bool {
        let next = self
            .waiting
            .first()
            .map_or_else(|| permission(way), |p| p.permission.clone());
        let switch = self.active_policy().is_some_and(|active| active != next);
        if self.rests() {
            self.program.check_permission(switch, false);
        }
        match self.program.renewal() {
            Renewal::Ask if self.rests() => {
                if let Some(number) = self.program.command(self.slot, "terminals".into(), way) {
                    self.program.asked_to_go(number, way.now);
                }
            }
            // a turn begins with what is in its queue, and that is something new
            Renewal::Go if self.work == Work::Idle && !self.is_joined() => self.let_go(way),
            _ => {}
        }
        // A message sent to the running process can join its turn. Keep it
        // local even while a change of access is awaiting acknowledgement.
        if self.waiting.is_empty() || held || self.holds() || self.access.is_some() {
            return false;
        }
        if switch {
            // Never run a new message under stale permissions or kill a background terminal.
            if self.program.kept() && self.rests() {
                self.lose_waiting();
                self.note = Some("แชทยังใช้สิทธิ์เดิม รอให้งานเบื้องหลังจบหรือเริ่มโปรแกรมใหม่ แล้วกดส่งอีกครั้ง".into());
            }
            return false;
        }
        if !self.has_program() && !self.past.gives_up() && self.asks_for_its_past() {
            return true; // with the next program it could not be told any more
        }
        let mut batch = std::mem::take(&mut self.waiting);
        let count = batch.iter().take_while(|p| p.permission == next).count();
        let later = batch.split_off(count);
        for Pending { message, permission } in batch {
            if let ToWaja::Message { id, .. } = &message
                && !self.works()
            {
                self.items.mark([*id], Sent::Read); // a turn begins with it
            }
            self.send(message, permission, way);
        }
        self.waiting = later;
        false
    }

    /// Ends the program because nobody needs it. What waits goes to the next one.
    fn let_go(&mut self, way: &mut Way) {
        self.access = None;
        self.program.close(self.slot, Then::Nothing, way);
    }

    fn lose_waiting(&mut self) {
        for Pending { message, .. } in std::mem::take(&mut self.waiting) {
            if let ToWaja::Message { id, .. } = message {
                self.spoken.retain(|&spoken| spoken != id);
                self.items.mark([id], Sent::Lost);
            }
        }
    }

    /// Ends the program, whatever it does, for `then`. What waits is not wanted any more. False when
    /// there is none.
    pub(crate) fn close(&mut self, then: Then, way: &mut Way) -> bool {
        self.access = None;
        self.lose_waiting();
        self.attach_now(way);
        self.program.close(self.slot, then, way);
        if self.work != Work::Idle {
            self.work = Work::Stopping;
        }
        self.has_program()
    }

    pub(crate) fn kept_for_terminals(&self) -> bool {
        self.program.kept() || self.leaves_open()
    }

    pub(crate) fn reading_history(&self) -> bool {
        self.past.is_asked()
    }

    /// The settings its program was started with do not count any more. Those of a folder that is
    /// not trusted any more must not.
    pub(crate) fn outdate(&mut self, distrusted: bool) {
        self.program.outdate(distrusted);
    }

    /// Asks an idle program what runs in its terminals, before the user is asked whether it may end: what
    /// was left there may have ended long ago.
    pub(crate) fn look(&mut self, way: &mut Way) {
        if self.look.is_none() && self.rests() {
            let number = self.program.command(self.slot, "terminals".into(), way);
            self.look = number.map(|number| (number, way.now));
        }
    }

    /// Ends a program with old settings, whatever runs in its terminals.
    pub(crate) fn renew(&mut self, way: &mut Way) {
        if self.has_old_settings() && self.rests() && !self.program.is_closing() {
            self.turns_to(way.now);
            self.let_go(way);
        }
    }

    /// When it is to be asked whether something runs in its terminals: nobody uses it then.
    fn due(&self) -> Option<f64> {
        let idle = !self.works() && self.rests() && !self.wakes;
        idle.then(|| self.program.due(self.used)).flatten()
    }

    /// Whether a program is to be opened for its own clock. What could not be opened stays closed until the
    /// user does something there.
    pub(crate) fn sleeps(&self) -> bool {
        self.wakes && !self.has_program() && self.trouble.is_none()
    }

    /// Opens it. Whether what `waja` has kept is to be asked for: a turn may begin at any time from now on.
    pub(crate) fn wake(&mut self, way: &mut Way) -> bool {
        let asks = self.asks_for_its_past();
        let policy = permission(way);
        let open = self.open_with(policy, way);
        self.program.begin(self.slot, open, way);
        asks
    }

    /// When [`tick`](Chat::tick) does something next.
    pub(crate) fn until(&self) -> Option<f64> {
        let looks = self.look.map(|(_, since)| since + LOOKS);
        let times = [self.due(), self.program.answers_until(), looks];
        times.into_iter().flatten().min_by(f64::total_cmp)
    }

    /// Time went by: an idle chat is asked whether something runs in its terminals. Nothing is told
    /// of what goes on behind a step that is `open`.
    pub(crate) fn tick(&mut self, way: &mut Way) {
        self.program.tick(way.now);
        self.look.take_if(|(_, since)| way.now >= *since + LOOKS);
        if self.due().is_some_and(|due| way.now >= due)
            && let Some(number) = self.program.command(self.slot, "terminals".into(), way)
        {
            self.program.asked(number, way.now);
        }
    }

    /// The program has ended, and says why if it knows.
    pub(crate) fn gone(&mut self, said: Option<String>, way: &mut Way) -> Option<Gone> {
        let sent = self.program.has_mail();
        let ended = self.program.gone()?;
        let cut = self.is_cut_off();
        self.browser = None;
        (self.left, self.look, self.undoes) = (false, None, None);
        self.gone = way.next;
        self.items.mark(ended.unread, Sent::Lost);
        let worked = self.work != Work::Idle;
        if worked {
            self.used = way.now;
            self.broken = true;
        } else {
            self.past.settles();
        }
        if ended.then.is_some_and(|then| then != Then::Nothing) {
            self.forget_the_turn(); // the user took the chat away from it
        }
        self.rest(way.now, false);
        if sent && ended.then.is_none() {
            // no turn will begin with what was sent
            self.turn = Some(Turn {
                id: way.number(),
                began: way.now,
                ended: Some(way.now),
            });
        }
        match (ended.then, said) {
            (None | Some(Then::Nothing), _) if worked => self.trouble = Some(Trouble::Died),
            (Some(_), _) => {} // the app asked for it
            (None, Some(said)) => {
                if said.contains(NO_CHAT) {
                    self.begins_anew();
                }
                self.trouble = Some(if said.contains(ELSEWHERE) {
                    Trouble::OpenElsewhere
                } else {
                    Trouble::Said(said)
                });
            }
            // it did not live to go on, so the turn is where it was
            (None, None) if sent && self.broken => self.trouble = Some(Trouble::Died),
            (None, None) => {}
        }
        let then = ended.then.unwrap_or(Then::Nothing);
        let stays = then != Then::Delete; // else nothing of it matters, unless that fails
        Some(Gone {
            then,
            name: ended.name.filter(|_| stays),
            past: stays && (cut || self.past.is_unsure()) && self.asks_for_its_past(),
        })
    }

    /// `waja` has nothing of it: the next message begins it there.
    fn begins_anew(&mut self) {
        self.id = None;
        self.broken = false;
    }

    // ---- what its program says ----

    /// Takes in a message of the program. True when the list of chats is another one now.
    pub(crate) fn hear(&mut self, message: FromWaja, way: &mut Way) -> bool {
        if !self.has_program() {
            return false;
        }
        match message {
            FromWaja::Session {
                id, features, agent, ..
            } => {
                self.agent = agent;
                self.access = None;
                self.program.session(&features);
                self.joined_session();
                let new = self.id.as_ref() != Some(&id);
                self.id = Some(id);
                return new;
            }
            FromWaja::Turn { why, text, from, .. } => {
                if self.work != Work::Idle {
                    self.end(way.now, false); // no turn begins within another
                }
                match (why, text) {
                    (Why::Schedule, Some(text)) => self.items.sent_by_itself(way.number(), text),
                    (Why::Room, Some(text)) => self.items.heard(from, text),
                    _ => {}
                }
                self.begin(why, way);
            }
            FromWaja::Thinking { text } => {
                self.model_has_it();
                self.items.think(&text, (!self.is_joined()).then_some(way.now));
            }
            FromWaja::Delta { text } => {
                self.answers(way.now);
                self.items.piece(&text);
            }
            FromWaja::Assistant { text } => {
                self.answers(way.now);
                if self.reading {
                    self.read_back = Some(text.clone());
                }
                self.items.whole(text);
            }
            FromWaja::Usage(usage) => {
                if let Some(sample) = usage.get("waja").and_then(waja_protocol::Sample::read) {
                    let auxiliary = sample.worker.is_some() || sample.kind != "chat";
                    self.items.live.push(sample);
                    if auxiliary {
                        return false;
                    }
                }
                if let Some(held) = usage.get("context") {
                    self.items.context = waja_protocol::Share::list(held);
                    self.request.old = true;
                }
                self.answers(way.now);
                self.items.count();
            }
            FromWaja::Agent(event) => {
                if self.work != Work::Idle {
                    let id = event.id;
                    if event.phase == "start" && self.swarm.over {
                        self.earlier.push(std::mem::take(&mut self.swarm));
                    }
                    self.swarm.update(event, way.now);
                    if let Some(item) = self.items.number_of(id) {
                        self.swarm.placed(id, item);
                    }
                }
            }
            FromWaja::Step(step) => {
                // A spoken task reads back only the final answer.
                self.read_back = None;
                self.swarm.finish(&step, way.now);
                self.answers(way.now);
                self.left |= step.state == StepState::Open;
                let begins = self.items.step(step);
                let running = self.items.running().unwrap_or_default();
                if let Work::Busy { steps, now, .. } = &mut self.work {
                    *steps += u32::from(begins);
                    *now = running.to_string();
                }
            }
            FromWaja::Browser { id, .. } => self.browser = Some(id),
            FromWaja::Room { .. } => {} // the keeper answers it
            FromWaja::Choice { id, prompt, more } => {
                if matches!(self.work, Work::Busy { .. }) {
                    self.answers(way.now);
                    self.choice = Some(PendingChoice {
                        id: way.number(),
                        wire: id,
                        prompts: [prompt].into_iter().chain(more).collect(),
                        sent: false,
                    });
                }
            }
            FromWaja::Chosen { id } => {
                self.choice.take_if(|q| q.wire == id);
            }
            FromWaja::Ask(what) => {
                self.answers(way.now);
                self.asks.push(Ask {
                    id: way.number(),
                    what,
                    came: way.now,
                    answered: None,
                });
            }
            FromWaja::Asked { id, .. } => self.asks.retain(|ask| ask.what.id != id),
            FromWaja::Compaction(status) => {
                use protocol::Compaction;
                if matches!(self.work, Work::Busy { .. }) && status != Compaction::Unknown {
                    self.answers(way.now);
                    if status == Compaction::Completed {
                        self.items.compacted(self.manual_compaction);
                    } else if status == Compaction::Unchanged {
                        self.note = Some("บริบทยังสั้นอยู่ จึงไม่ได้ย่อ".into());
                    }
                    self.compacting = status == Compaction::Running;
                }
            }
            FromWaja::Waiting { text } => {
                self.answers(way.now);
                self.items.take_back();
                if let Work::Busy { waiting, .. } = &mut self.work {
                    *waiting = Some(text);
                }
            }
            FromWaja::Queued { id } => {
                if self.program.queued(id) {
                    self.items.mark([id], Sent::Queued);
                }
            }
            FromWaja::Read { id } => {
                if self.program.read(id) {
                    self.access = None;
                    self.takes(id);
                }
            }
            FromWaja::Done {} => {
                self.browser = None;
                if let Work::Busy { since, .. } = self.work
                    && !self.joined_turn(true)
                {
                    self.items.finish_turn(Some((way.now - since).max(0.)));
                }
                self.end(way.now, false);
                return true;
            }
            FromWaja::Error { text } => {
                let manual = self.manual_compaction;
                let interrupted = text == INTERRUPTED;
                let late = self.closes_for(Then::Nothing); // it began too late, and nobody stopped it
                if interrupted && !late && self.work == Work::Stopping {
                    self.forget_the_turn();
                }
                self.end(way.now, interrupted && !late);
                if manual {
                    if !interrupted {
                        self.note = Some(text);
                    }
                    return true;
                }
                self.broken = true;
                if !interrupted {
                    self.trouble = Some(Trouble::Said(text));
                } else if late {
                    self.trouble = Some(Trouble::Died);
                }
                return true;
            }
            FromWaja::Reply { id, output, code } => return self.replied(id, output.trim(), code, way),
            FromWaja::Bad { id, text } => self.refused(id, text),
            // below the one that is there, which may be still to be read
            FromWaja::Note { text } => match &mut self.note {
                Some(note) => *note = format!("{note}\n{text}"),
                None => self.note = Some(text),
            },
            FromWaja::Due { .. } | FromWaja::Unknown(_) => {} // the keeper asks and hears that
        }
        false
    }

    fn begin(&mut self, why: Why, way: &mut Way) {
        let now = way.now;
        self.manual_compaction = why == Why::Compact;
        self.swarm.over = !self.swarm.workers.is_empty();
        self.reading = false;
        self.read_back = None;
        self.items.begin_turn();
        self.past.goes_on();
        if let Some(first) = self.program.begins(why) {
            self.takes(first);
        }
        self.limit = None;
        // one that began before the app came is no news
        if !self.joined_turn(false) && matches!(why, Why::Message | Why::Queue | Why::Continue) {
            self.turn = Some(Turn {
                id: way.number(),
                began: now,
                ended: None,
            });
        }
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

    fn end(&mut self, now: f64, interrupted: bool) {
        let unread = self.program.ends();
        self.spoken.retain(|id| !unread.contains(id));
        self.items.mark(unread, Sent::Lost);
        self.used = now;
        self.past.settles();
        self.rest(now, interrupted);
    }

    /// A turn takes a message.
    fn takes(&mut self, number: u64) {
        self.reading |= self.spoken.contains(&number);
        self.spoken.retain(|id| *id != number);
        self.items.mark([number], Sent::Read);
        self.past.takes(number);
    }

    /// No turn runs, so nothing of one does.
    fn rest(&mut self, now: f64, interrupted: bool) {
        self.access = None;
        self.swarm.stop(now);
        self.work = Work::Idle;
        if let Some(turn) = &mut self.turn {
            turn.ended.get_or_insert(now);
        }
        self.asks.clear();
        self.choice = None;
        self.compacting = false;
        self.manual_compaction = false;
        self.items.rest(interrupted, now);
    }

    /// The user ends the turn that runs. One that has ended before stays.
    fn forget_the_turn(&mut self) {
        self.turn.take_if(|turn| turn.ended.is_none());
    }

    /// The model said or did something, so it thinks no more.
    fn answers(&mut self, now: f64) {
        self.model_has_it();
        self.items.thought_ends(now);
    }

    /// The model was asked: it has what the turn took. And the provider is not waited for.
    fn model_has_it(&mut self) {
        self.past.settles();
        if let Work::Busy { waiting, .. } = &mut self.work {
            *waiting = None;
        }
    }

    /// What became of a command. True when the chat has another name now.
    fn replied(&mut self, number: u64, output: &str, code: i32, way: &mut Way) -> bool {
        let nothing = code == 0 && output == NOTHING_RUNS;
        if let Some((_, turn)) = self.undoes.take_if(|(id, _)| *id == number) {
            self.undid(turn, output, code);
            return false;
        }
        let looked = self.look.take_if(|(look, _)| *look == number).is_some();
        let replied = self.program.replied(number);
        if code == 0 && (looked || matches!(replied, Replied::Terminals | Replied::MayGo)) {
            self.left = !nothing;
        }
        match replied {
            Replied::Rename if code == 0 => return true,
            Replied::Rename => self.note = Some(output.strip_prefix("Error: ").unwrap_or(output).to_string()),
            Replied::Terminals => {
                if nothing && !self.works() && self.rests() {
                    self.let_go(way);
                }
            }
            Replied::MayGo if nothing => {
                if self.rests() {
                    self.let_go(way);
                } else {
                    self.outdate(false); // so it is asked again
                }
            }
            Replied::MayGo => self.program.keep(),
            Replied::Nothing => {}
        }
        false
    }

    fn refused(&mut self, number: Option<u64>, why: String) {
        if self.undoes.take_if(|(id, _)| Some(*id) == number).is_some() {
            self.note = Some(why);
            return;
        }
        if let Some(q) = &mut self.choice
            && q.sent
            && Some(q.wire) == number
        {
            q.sent = false;
            self.note = Some(why);
            return;
        }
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

    // ---- what waja has kept ----

    /// Whether what `waja` has kept has to be asked for; then that counts as done. Only while nothing
    /// is done there: the answer has to fit to the list.
    pub(crate) fn asks_for_its_past(&mut self) -> bool {
        self.id.is_some() && self.rests() && self.past.asks()
    }

    /// Somebody else goes on with it, so it is not known any more.
    pub(crate) fn forget_its_past(&mut self) {
        self.past.forget();
    }

    /// Takes in what `waja` has kept.
    pub(crate) fn remember(&mut self, told: Transcript, way: &mut Way) {
        let Some(past) = self.past.told() else { return };
        let lost = self.items.not_kept(&told.items, &past.unsure);
        self.items.mark(lost, Sent::Lost);
        let lost = self.items.not_there(&told.items, &past.open);
        self.items.mark(lost, Sent::Lost);
        if past.replaces {
            // an answer is the end of a turn: without one it was broken off, and nobody here has seen it
            let last = told.items.last();
            self.broken = matches!(
                last,
                Some(
                    protocol::Item::User { .. }
                        | protocol::Item::Thought { .. }
                        | protocol::Item::Step { .. }
                        | protocol::Item::Team { .. }
                        | protocol::Item::Compacted
                )
            );
            let waiting = self.waiting.iter().filter_map(|p| match &p.message {
                ToWaja::Message { id, .. } => Some(*id),
                _ => None,
            });
            let waiting: Vec<u64> = waiting.collect();
            self.earlier = self.items.replace(told.items, &waiting, way);
            self.swarm = self.earlier.pop().unwrap_or_default();
            self.items.undone = told.undone;
            self.items.context = told.context;
            self.limit = told.limit.map(|why| Limit::of(why, &way.keeper));
            self.request = Request::default();
        }
        self.named(told.title, told.cwd);
    }

    /// What `waja` has kept was not told. What waits for it goes out all the same.
    pub(crate) fn not_told(&mut self, why: String) {
        if !self.past.is_asked() {
            return;
        }
        if why.contains(NO_CHAT) {
            if let Some(past) = self.past.told() {
                self.items.mark(past.unsure.into_iter().chain(past.open), Sent::Lost);
                self.note = past.replaces.then_some(why); // else it is told by the lost message
            }
            self.begins_anew();
        } else {
            self.past.not_told(!self.waiting.is_empty());
            self.note = Some(why);
        }
    }

    /// What `waja` calls it, and where it is.
    pub(crate) fn named(&mut self, title: String, cwd: String) {
        self.title = title;
        if !cwd.is_empty() {
            self.cwd = cwd;
        }
    }
}
