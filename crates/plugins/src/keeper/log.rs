//! What a chat said since its last turn began. An app that comes back reads the past of the chat up to
//! where that turn began, and gets the rest from here, so that nothing is missing and nothing comes
//! twice. Nothing here touches the system.

use std::collections::{BTreeSet, HashMap, HashSet};

use waja_protocol::keeper::FromKeeper;
use waja_protocol::{Compose, FromWaja, Step, StepState, ToWaja, Why, encode_from, encode_to};

/// The most bytes that are kept of a chat, but for what may not be left out.
pub const LOG: usize = 8 * 1024 * 1024;
/// What stands for the output of a step that was left out.
const DROPPED: &str = "(output dropped)";
/// The bytes of a line around what the chat said.
const AROUND: usize = 64;

/// How far a message of the app has come.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mail {
    Sent,
    /// It waits in the queue of waja.
    Queued,
    /// The turn that runs has to read it, or it is dropped at its end.
    Due,
    /// A turn has it, or it was refused or dropped.
    Over,
}

enum Line {
    Heard(FromWaja),
    Sent(u64, ToWaja, Mail),
}

struct Entry {
    line: Line,
    bytes: usize,
}

impl Entry {
    fn heard(line: &FromWaja) -> Self {
        Self {
            bytes: encode_from(line).len() + AROUND,
            line: Line::Heard(line.clone()),
        }
    }
}

pub struct Log {
    /// The most bytes, see [`LOG`].
    most: usize,
    /// The first line of the chat, which stays.
    session: Option<FromWaja>,
    entries: Vec<Entry>,
    bytes: usize,
    at: Option<u64>,
    /// How many `turn` and `read` there were in all.
    requests: u64,
    last_id: u64,
    working: bool,
    /// The lines of the app that a `reply` answers.
    asked: BTreeSet<u64>,
    /// Whether it asked for something that has no number, and has heard nothing of it yet.
    expects: bool,
    /// The number of the turn of a room that it was asked for last.
    room: Option<u64>,
}

impl Default for Log {
    fn default() -> Self {
        Self::of(LOG)
    }
}

impl Log {
    pub fn of(most: usize) -> Self {
        Self {
            most,
            session: None,
            entries: Vec::new(),
            bytes: 0,
            at: None,
            requests: 0,
            last_id: 0,
            working: false,
            asked: BTreeSet::new(),
            expects: false,
            room: None,
        }
    }

    /// How far a log that is too long is cut, so that the next lines do not each cut again.
    fn less(&self) -> usize {
        self.most / 8 * 7
    }

    /// A line that the app sent to the chat.
    pub fn sent(&mut self, line: &ToWaja) {
        match line {
            ToWaja::Message { id, .. } => {
                self.last_id = self.last_id.max(*id);
                self.push(Entry {
                    bytes: encode_to(line).len() + AROUND,
                    line: Line::Sent(*id, line.clone(), Mail::Sent),
                });
            }
            ToWaja::Command { id, .. } | ToWaja::TurnAccess { id, .. } => {
                self.last_id = self.last_id.max(*id);
                self.asked.insert(*id);
            }
            ToWaja::Continue {} | ToWaja::Compact { .. } | ToWaja::Due {} => self.expects = true,
            ToWaja::Room(turn) => (self.expects, self.room) = (true, Some(turn.id)),
            // that waja has it is certain, so nobody is asked again
            ToWaja::Answer { id, .. } => self.closed(|open| matches!(open, FromWaja::Ask(ask) if ask.id == *id)),
            // this one may be refused; the chat tells when it was taken
            ToWaja::Choose { .. } | ToWaja::BrowserResult { .. } | ToWaja::RoomResult { .. } => {}
        }
    }

    /// A line that the app wants to send, and that waits outside until it may.
    pub fn waits(&mut self, line: &ToWaja) {
        if let ToWaja::Message { id, .. } = line {
            self.last_id = self.last_id.max(*id);
        }
    }

    /// A line that the chat said.
    pub fn heard(&mut self, line: &FromWaja) {
        match line {
            // nobody knows which line it was: they are read in their order
            FromWaja::Bad { id: None, .. } if !self.expects => {
                if let Some(first) = self.mail().find(|mail| **mail == Mail::Sent) {
                    *first = Mail::Over;
                }
            }
            FromWaja::Turn { .. } | FromWaja::Due { .. } | FromWaja::Bad { id: None, .. } => self.expects = false,
            FromWaja::Bad { id, .. } if *id == self.room => self.expects = false,
            FromWaja::Reply { id, .. } | FromWaja::Bad { id: Some(id), .. } => {
                self.asked.remove(id);
            }
            _ => {}
        }
        match line {
            FromWaja::Session { .. } => {
                self.session = Some(line.clone());
                return;
            }
            // Asked of the app that is there now; one that comes later must not do it after all.
            FromWaja::Browser { .. }
            | FromWaja::Room { .. }
            | FromWaja::Reply { .. }
            | FromWaja::Due { .. }
            | FromWaja::Unknown(_) => return,
            FromWaja::Turn { why, at, .. } => self.begin(*why, *at),
            FromWaja::Delta { text } | FromWaja::Thinking { text } if self.joined(line, text) => return,
            FromWaja::Asked { id, .. } => {
                return self.closed(|open| matches!(open, FromWaja::Ask(ask) if ask.id == *id));
            }
            FromWaja::Chosen { id } => {
                return self.closed(|open| matches!(open, FromWaja::Choice { id: asked, .. } if asked == id));
            }
            FromWaja::Queued { id } => self.mark(*id, Mail::Queued),
            FromWaja::Read { id } => {
                self.requests += 1;
                self.mark(*id, Mail::Over);
            }
            FromWaja::Bad { id: Some(id), .. } => self.refused(*id),
            FromWaja::Done {} | FromWaja::Error { .. } => self.end(),
            _ => {}
        }
        self.push(Entry::heard(line));
    }

    /// Where the last turn began: how many messages the chat had by then.
    pub fn at(&self) -> Option<u64> {
        self.at
    }

    /// How many `turn` and `read` came before what [`Log::replay`] gives.
    pub fn generation(&self) -> u64 {
        let here = |entry: &&Entry| matches!(entry.line, Line::Heard(FromWaja::Turn { .. } | FromWaja::Read { .. }));
        self.requests - self.entries.iter().filter(here).count() as u64
    }

    /// The highest number that an app gave to a line of this chat.
    pub fn last_id(&self) -> u64 {
        self.last_id
    }

    /// Whether a turn runs.
    pub fn working(&self) -> bool {
        self.working
    }

    /// Whether a turn runs or is to come.
    pub fn goes_on(&self) -> bool {
        self.working || self.expects || self.has_mail()
    }

    /// The same, or whether anything that the app asked for has no answer yet.
    pub fn busy(&self) -> bool {
        self.goes_on() || !self.asked.is_empty() || self.questions().next().is_some()
    }

    /// Whether a message has no turn yet.
    fn has_mail(&self) -> bool {
        self.entries
            .iter()
            .any(|entry| matches!(entry.line, Line::Sent(_, _, Mail::Sent | Mail::Queued | Mail::Due)))
    }

    /// How many questions wait for an answer.
    pub fn waiting(&self) -> u64 {
        self.questions().count() as u64
    }

    /// Whether the question with this number waits for an answer. An `ask` and a `choice` count their
    /// numbers together.
    pub fn asks(&self, wanted: u64) -> bool {
        self.questions().any(|id| id == wanted)
    }

    fn questions(&self) -> impl Iterator<Item = u64> + '_ {
        self.entries.iter().filter_map(|entry| match &entry.line {
            Line::Heard(FromWaja::Ask(ask)) => Some(ask.id),
            Line::Heard(FromWaja::Choice { id, .. }) => Some(*id),
            _ => None,
        })
    }

    /// What an app that takes the chat over as `number` has to be told, in the order in which it was
    /// said.
    pub fn replay(&self, number: u64) -> Vec<FromKeeper> {
        let session = self.session.iter().map(|line| FromKeeper::Chat {
            number,
            line: line.clone(),
        });
        let rest = self.entries.iter().map(|entry| match &entry.line {
            Line::Heard(line) => FromKeeper::Chat {
                number,
                line: line.clone(),
            },
            Line::Sent(_, line, _) => FromKeeper::Sent {
                number,
                line: line.clone(),
            },
        });
        session.chain(rest).collect()
    }

    /// A turn begins: what came before it is in the past of the chat, but for the messages that no
    /// turn has yet, among them the one that it begins with.
    fn begin(&mut self, why: Why, at: Option<u64>) {
        let waits = |line: &Line| matches!(line, Line::Sent(_, _, Mail::Sent | Mail::Queued | Mail::Due));
        let waiting: Vec<u64> = self
            .entries
            .iter()
            .filter(|entry| waits(&entry.line))
            .filter_map(|entry| match &entry.line {
                Line::Sent(id, ..) => Some(*id),
                Line::Heard(_) => None,
            })
            .collect();
        self.keep(|line| match line {
            Line::Sent(..) => waits(line),
            Line::Heard(FromWaja::Queued { id }) => waiting.contains(id),
            Line::Heard(line) => matches!(line, FromWaja::Ask(_) | FromWaja::Choice { .. }),
        });
        match why {
            Why::Message => {
                if let Some(first) = self.mail().find(|mail| **mail == Mail::Sent) {
                    *first = Mail::Over;
                }
            }
            Why::Queue => {
                let queue = self.entries.iter().filter_map(|entry| match &entry.line {
                    Line::Sent(_, ToWaja::Message { text, compose, .. }, Mail::Queued) => {
                        Some((compose, compose.is_goal(text)))
                    }
                    _ => None,
                });
                let count = Compose::joined(queue);
                let queue = self.mail().filter(|mail| **mail == Mail::Queued);
                queue.take(count).for_each(|mail| *mail = Mail::Due);
            }
            _ => {}
        }
        self.at = at;
        self.requests += 1;
        self.working = true;
    }

    /// A turn ends, and with it what it asked and what it should have read.
    fn end(&mut self) {
        self.working = false;
        self.closed(|open| matches!(open, FromWaja::Ask(_) | FromWaja::Choice { .. }));
        for entry in &mut self.entries {
            if let Line::Sent(_, _, mail @ Mail::Due) = &mut entry.line {
                *mail = Mail::Over;
            }
        }
    }

    /// How far the messages have come, in their order.
    fn mail(&mut self) -> impl Iterator<Item = &mut Mail> {
        self.entries.iter_mut().filter_map(|entry| match &mut entry.line {
            Line::Sent(_, _, mail) => Some(mail),
            Line::Heard(_) => None,
        })
    }

    fn mark(&mut self, wanted: u64, now: Mail) {
        for entry in &mut self.entries {
            if let Line::Sent(id, _, mail) = &mut entry.line
                && *id == wanted
                && *mail != Mail::Over
            {
                *mail = now;
            }
        }
    }

    /// The line with this number was refused. A message that waits in a queue was not: the number is one of
    /// a question then, which has numbers of its own.
    fn refused(&mut self, wanted: u64) {
        for entry in &mut self.entries {
            if let Line::Sent(id, _, mail @ Mail::Sent) = &mut entry.line
                && *id == wanted
            {
                *mail = Mail::Over;
            }
        }
    }

    /// Leaves out the questions that `these` tells.
    fn closed(&mut self, these: impl Fn(&FromWaja) -> bool) {
        self.keep(|line| !matches!(line, Line::Heard(line) if these(line)));
    }

    fn keep(&mut self, stays: impl Fn(&Line) -> bool) {
        self.entries.retain(|entry| stays(&entry.line));
        self.bytes = self.entries.iter().map(|entry| entry.bytes).sum();
    }

    /// Puts a piece of text behind the one before it, when that is of the same kind.
    fn joined(&mut self, line: &FromWaja, more: &str) -> bool {
        let Some(Entry {
            line: Line::Heard(last),
            bytes,
        }) = self.entries.last_mut()
        else {
            return false;
        };
        match (last, line) {
            (FromWaja::Delta { text }, FromWaja::Delta { .. })
            | (FromWaja::Thinking { text }, FromWaja::Thinking { .. }) => text.push_str(more),
            _ => return false,
        }
        let added = encode_from(line).len();
        *bytes += added;
        self.bytes += added;
        self.cut();
        true
    }

    fn push(&mut self, entry: Entry) {
        self.bytes += entry.bytes;
        self.entries.push(entry);
        self.cut();
    }

    /// Makes a log that is too long shorter: the output of the steps that have ended, the oldest first,
    /// then what they did to files, then the steps. What the model said and what waits for the user
    /// stays, however long it is.
    fn cut(&mut self) {
        if self.bytes <= self.most {
            return;
        }
        self.shorten(|step| {
            let long = step.output.as_ref().is_some_and(|output| output.len() > DROPPED.len());
            if long {
                step.output = Some(DROPPED.into());
            }
            long
        });
        self.shorten(|step| step.diff.take().is_some());
        let mut lines: HashMap<u64, usize> = HashMap::new(); // what each step takes, from its begin on
        for (step, bytes) in self.steps() {
            *lines.entry(step.id).or_default() += bytes;
        }
        let (mut left, mut gone) = (self.bytes, HashSet::new());
        for (step, _) in self.steps().filter(|(step, _)| step.state != StepState::Running) {
            if left <= self.less() {
                break;
            }
            if gone.insert(step.id) {
                left -= lines[&step.id];
            }
        }
        self.keep(|line| !matches!(line, Line::Heard(FromWaja::Step(step)) if gone.contains(&step.id)));
    }

    fn steps(&self) -> impl Iterator<Item = (&Step, usize)> {
        self.entries.iter().filter_map(|entry| match &entry.line {
            Line::Heard(FromWaja::Step(step)) => Some((step, entry.bytes)),
            _ => None,
        })
    }

    fn shorten(&mut self, less: impl Fn(&mut Step) -> bool) {
        let enough = self.less();
        for entry in &mut self.entries {
            if self.bytes <= enough {
                return;
            }
            let Line::Heard(line) = &mut entry.line else { continue };
            let changed = match line {
                FromWaja::Step(step) => step.state != StepState::Running && less(step),
                _ => false,
            };
            if changed {
                let bytes = encode_from(line).len() + AROUND;
                self.bytes = self.bytes - entry.bytes + bytes;
                entry.bytes = bytes;
            }
        }
    }
}
