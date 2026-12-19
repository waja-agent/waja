//! The program of one chat, as far as the app knows it: whether there is one, and what was sent to
//! it that it has not dealt with yet. It knows messages by their numbers alone.

use waja_protocol::{ToWaja, Why};

use crate::chat::Slot;
use crate::event::{Effect, Way};
use crate::port::Open;

/// How long to wait before a chat is asked again whether something runs in its terminals.
const ASK_AGAIN: f64 = 60.0;
const RENAME: &str = "chat rename ";

#[derive(Debug, Default)]
pub(crate) enum Program {
    #[default]
    None,
    Open(Run),
    /// It was told to end, and [`Incoming::Gone`](crate::port::Incoming::Gone) has not come.
    Closing(Run, After),
}

/// What is known of a program as long as there is one.
#[derive(Debug, Default)]
pub(crate) struct Run {
    /// What was sent and no turn has taken yet, in that order.
    mail: Vec<Mail>,
    /// The numbers of the commands that give the chat a name.
    renames: Vec<u64>,
    /// The last command that asked for its terminals, and when, since the chat was used.
    asked: Option<(u64, f64)>,
    /// Whether it was started with settings that do not count any more.
    old: bool,
}

#[derive(Debug)]
struct Mail {
    /// The number of a message; `None` for `continue`.
    message: Option<u64>,
    stage: Stage,
}

#[derive(Debug, PartialEq)]
enum Stage {
    /// The program has not said anything of it.
    Sent,
    Queued,
    /// The turn that runs is the one of the queue it was in: this one reads it, or none does.
    Due,
}

/// What comes once a closing program is gone.
#[derive(Debug)]
pub(crate) struct After {
    pub then: Then,
    /// What was sent meanwhile. The chat is opened again for it.
    pub send: Vec<ToWaja>,
}

/// What the app closes a chat for. A later one counts more.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Then {
    Nothing,
    /// The user goes on with it in a terminal.
    Copy,
    Delete,
}

/// What a reply is the reply to.
pub(crate) enum Replied {
    Rename,
    Terminals,
    /// To nothing that matters now.
    Nothing,
}

/// What a refusal is the refusal of.
pub(crate) enum Refused {
    Message(u64),
    /// Something else that the user asked for.
    Order,
    /// Of nothing that was sent as a message or a command, or that matters now.
    Nothing,
}

impl Run {
    fn note(&mut self, message: &ToWaja) {
        let message = match message {
            ToWaja::Message { id, .. } => Some(*id),
            ToWaja::Continue {} => None,
            ToWaja::Command { id, line } => {
                if line.starts_with(RENAME) {
                    self.renames.push(*id);
                }
                return;
            }
            ToWaja::Answer { .. } => return,
        };
        let stage = Stage::Sent;
        self.mail.push(Mail { message, stage });
    }

    /// Takes the first out of the mail for which `is` holds.
    fn take(&mut self, is: impl Fn(&Mail) -> bool) -> Option<Mail> {
        let at = self.mail.iter().position(is)?;
        Some(self.mail.remove(at))
    }

    fn take_rename(&mut self, number: u64) -> bool {
        let at = self.renames.iter().position(|id| *id == number);
        at.map(|at| self.renames.remove(at)).is_some()
    }
}

/// The command that names a chat.
pub(crate) fn rename(id: &str, title: &str) -> String {
    format!("{RENAME}{id} {title}")
}

fn numbers(mail: impl IntoIterator<Item = Mail>) -> Vec<u64> {
    mail.into_iter().filter_map(|mail| mail.message).collect()
}

impl Program {
    fn run(&mut self) -> Option<&mut Run> {
        match self {
            Program::None => None,
            Program::Open(run) | Program::Closing(run, _) => Some(run),
        }
    }

    pub fn is_there(&self) -> bool {
        !matches!(self, Program::None)
    }

    pub fn is_closing(&self) -> bool {
        matches!(self, Program::Closing(..))
    }

    pub fn closes_for(&self, what: Then) -> bool {
        matches!(self, Program::Closing(_, after) if after.then == what)
    }

    /// Whether something was sent that a turn has to take.
    pub fn has_mail(&self) -> bool {
        match self {
            Program::None => false,
            Program::Open(run) => !run.mail.is_empty(),
            Program::Closing(run, after) => {
                let for_a_turn = |message: &ToWaja| !matches!(message, ToWaja::Command { .. });
                !run.mail.is_empty() || after.send.iter().any(for_a_turn)
            }
        }
    }

    /// Whether the chat is about to get a name from it.
    pub fn renames(&self) -> bool {
        matches!(self, Program::Open(run) | Program::Closing(run, _) if !run.renames.is_empty())
    }

    // ---- its beginning and its end ----

    /// The one way to the program: it is opened as `open` says when there is none, and waited for
    /// when it closes.
    pub fn send(&mut self, slot: Slot, message: ToWaja, way: &mut Way, open: impl FnOnce() -> Open) {
        if let Program::Closing(_, after) = self {
            after.send.push(message);
            return;
        }
        if !self.is_there() {
            let open = open();
            way.effects.push(Effect::Open { slot, open });
            *self = Program::Open(Run::default());
        }
        if let Some(run) = self.run() {
            run.note(&message);
        }
        way.effects.push(Effect::Send { slot, message });
    }

    /// Tells the program to end, whatever it does, for `then`. What waits for that end already is
    /// not wanted any more: its numbers come back.
    pub fn close(&mut self, slot: Slot, then: Then, way: &mut Way) -> Vec<u64> {
        match std::mem::take(self) {
            Program::None => vec![],
            Program::Open(run) => {
                way.effects.push(Effect::Close { slot });
                let send = vec![];
                *self = Program::Closing(run, After { then, send });
                vec![]
            }
            Program::Closing(run, after) => {
                let dropped = after.send.iter().filter_map(|message| match message {
                    ToWaja::Message { id, .. } => Some(*id),
                    _ => None,
                });
                let dropped = dropped.collect();
                let then = after.then.max(then);
                let send = vec![];
                *self = Program::Closing(run, After { then, send });
                dropped
            }
        }
    }

    /// The program has ended. Gives the messages that no turn has read, and what comes now when the
    /// app closed it.
    pub fn gone(&mut self) -> (Vec<u64>, Option<After>) {
        match std::mem::take(self) {
            Program::None => (vec![], None),
            Program::Open(run) => (numbers(run.mail), None),
            Program::Closing(run, after) => (numbers(run.mail), Some(after)),
        }
    }

    /// The settings it was started with do not count any more.
    pub fn outdate(&mut self) {
        if let Some(run) = self.run() {
            run.old = true;
        }
    }

    pub fn is_old(&self) -> bool {
        matches!(self, Program::Open(run) if run.old)
    }

    // ---- what it says of what was sent ----

    /// A message is in the queue. False for one that does not wait for a turn.
    pub fn queued(&mut self, number: u64) -> bool {
        let mut mail = self.run().into_iter().flat_map(|run| &mut run.mail);
        let mail = mail.find(|mail| mail.message == Some(number));
        mail.map(|mail| mail.stage = Stage::Queued).is_some()
    }

    pub fn read(&mut self, number: u64) -> bool {
        let mail = self.run().and_then(|run| run.take(|mail| mail.message == Some(number)));
        mail.is_some()
    }

    /// A turn begins. Gives the message it begins with when nothing else tells of it: one that was
    /// sent to an idle program is not told as queued, nor as read.
    pub fn begins(&mut self, why: Why) -> Option<u64> {
        let run = self.run()?;
        run.asked = None;
        match why {
            Why::Message => {
                run.take(|mail| mail.stage == Stage::Sent && mail.message.is_some())?
                    .message
            }
            Why::Continue => run.take(|mail| mail.message.is_none())?.message,
            Why::Queue => {
                for mail in run.mail.iter_mut().filter(|mail| mail.stage == Stage::Queued) {
                    mail.stage = Stage::Due;
                }
                None
            }
            Why::Background | Why::Unknown => None,
        }
    }

    /// The turn is over. Gives the messages that it had to read and did not.
    pub fn ends(&mut self) -> Vec<u64> {
        let Some(run) = self.run() else { return vec![] };
        let mail = std::mem::take(&mut run.mail).into_iter();
        let (due, rest): (Vec<Mail>, Vec<Mail>) = mail.partition(|mail| mail.stage == Stage::Due);
        run.mail = rest;
        numbers(due)
    }

    pub fn replied(&mut self, number: u64) -> Replied {
        let Some(run) = self.run() else { return Replied::Nothing };
        if run.take_rename(number) {
            Replied::Rename
        } else if run.asked.is_some_and(|(id, _)| id == number) {
            Replied::Terminals
        } else {
            Replied::Nothing
        }
    }

    /// The program could not use a line. Without its number it is the first that nothing was said
    /// of: the lines are read in their order.
    pub fn refused(&mut self, number: Option<u64>) -> Refused {
        let Some(run) = self.run() else { return Refused::Nothing };
        let mail = match number {
            Some(number) => run.take(|mail| mail.message == Some(number)),
            None => run.take(|mail| mail.stage == Stage::Sent),
        };
        match (mail, number) {
            (Some(Mail { message: Some(id), .. }), _) => Refused::Message(id),
            (None, Some(number)) if !run.take_rename(number) => Refused::Nothing,
            _ => Refused::Order,
        }
    }

    // ---- its terminals ----

    /// Whether it is time to ask what runs in its terminals, when nobody uses the chat.
    pub fn is_due(&self, now: f64) -> bool {
        matches!(self, Program::Open(run) if run.asked.is_none_or(|(_, at)| now - at >= ASK_AGAIN))
    }

    /// Its terminals were asked for under this number.
    pub fn asked(&mut self, number: u64, now: f64) {
        if let Some(run) = self.run() {
            run.asked = Some((number, now));
        }
    }

    /// The chat is used: what its terminals say does not matter any more.
    pub fn used(&mut self) {
        if let Some(run) = self.run() {
            run.asked = None;
        }
    }
}
