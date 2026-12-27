//! The program of one chat, as far as the app knows it: whether there is one, and what was sent to
//! it that it has not dealt with yet. It knows messages by their numbers alone.

use waja_protocol::{Compose, Mode, PermissionMode, Permissions, ToWaja, Why};

use crate::chat::{IN_USE, Slot};
use crate::event::{Effect, Way};
use crate::port::Open;

/// How long to wait before a chat is asked again whether something runs in its terminals.
const ASK_AGAIN: f64 = 60.0;
/// How long messages wait for the answer whether the program can go. It does nothing else then, so
/// it answers at once.
const ANSWERS: f64 = 10.0;

#[derive(Debug, Default)]
pub(crate) enum Program {
    #[default]
    None,
    Open(Run),
    /// It was told to end, and [`Incoming::Gone`](crate::port::Incoming::Gone) has not come.
    Closing(Run, After),
}

/// The policy at submission must also match the process that receives the message.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct TurnPolicy {
    pub mode: PermissionMode,
    pub every: bool,
    pub deny_prompts: bool,
    pub unrestricted: bool,
    /// What the user has written in the settings. A chat that the keeper held may have begun before that.
    pub rules: Permissions,
}

impl TurnPolicy {
    pub fn new(permissions: &waja_protocol::Permissions, every: bool) -> Self {
        Self {
            mode: permissions.mode,
            every: every || permissions.always_ask,
            deny_prompts: permissions.deny_prompts,
            unrestricted: !every && permissions.unrestricted(),
            rules: Permissions {
                directories: permissions.directories.clone(),
                allow: permissions.allow.clone(),
                ask: permissions.ask.clone(),
                deny: permissions.deny.clone(),
                rules: permissions.rules.clone(),
                ..Permissions::default()
            },
        }
    }
}

/// What is known of a program as long as there is one.
#[derive(Debug, Default)]
pub(crate) struct Run {
    permission: TurnPolicy,
    /// A live grant needs both host permission and support from this particular process.
    bypass_allowed: bool,
    turn_access: bool,
    generation: u64,
    plan: bool,
    /// Only this reason for renewal can be withdrawn by reselecting the running mode.
    permission_only: bool,
    /// What was sent and no turn has taken yet, in that order.
    mail: Vec<Mail>,
    /// The names it was told to give the chat, with the numbers of the commands.
    names: Vec<(u64, String)>,
    /// The last command that asked for its terminals, and when, since the chat was used.
    asked: Option<(u64, f64)>,
    settings: Settings,
}

/// The settings a program was started with: its provider, key and model, and what the folders that
/// are trusted give it.
#[derive(Debug, Default, PartialEq)]
enum Settings {
    /// They are those that count.
    #[default]
    Current,
    /// They were changed since. Once nothing is done there, it is asked whether it can go.
    Old,
    /// It was asked what runs in its terminals, under this number and at this time.
    Asked(u64, f64),
    /// Something runs there, so it goes on with what it has.
    Kept,
    /// Some come from a folder that is not trusted any more: it gets nothing new, and goes as soon as
    /// no turn runs, whatever else does.
    Distrusted,
}

#[derive(Debug)]
struct Mail {
    /// The number of a message; `None` for `continue`.
    message: Option<u64>,
    /// What it asks for, and whether it is a goal.
    compose: Compose,
    goal: bool,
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
    then: Then,
    /// The name that the chat is to get then.
    name: Option<String>,
}

/// What is left of a program that has ended.
pub(crate) struct Ended {
    /// The messages that no turn has taken.
    pub unread: Vec<u64>,
    /// The name that it did not give the chat.
    pub name: Option<String>,
    /// What the app closed it for; `None` when it ended by itself.
    pub then: Option<Then>,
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
    /// What runs in the terminals of a chat that nobody used for long.
    Terminals,
    /// What runs there, for a program with old settings.
    MayGo,
    /// To nothing that matters now.
    Nothing,
}

/// What is to be done with a program that has old settings.
pub(crate) enum Renewal {
    Nothing,
    /// Once it has nothing to do, it is asked what runs in its terminals.
    Ask,
    /// It ends with the turn that runs.
    Go,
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
    /// One that was started with these rights.
    fn new(permissions: &waja_protocol::Permissions, every: bool) -> Run {
        let permission = TurnPolicy::new(permissions, every);
        let bypass_allowed = permission.mode == PermissionMode::Auto
            && !permission.every
            && !permission.unrestricted
            && !permission.deny_prompts
            && permissions.enabled(PermissionMode::Auto)
            && permissions.enabled(PermissionMode::Bypass);
        Run {
            permission,
            bypass_allowed,
            ..Run::default()
        }
    }

    fn note(&mut self, message: &ToWaja) {
        let (message, compose, goal) = match message {
            ToWaja::Message { id, text, compose, .. } => (Some(*id), compose.clone(), compose.is_goal(text)),
            ToWaja::Continue {} | ToWaja::Compact { .. } => (None, Compose::default(), false),
            ToWaja::Due {}
            | ToWaja::BrowserResult { .. }
            | ToWaja::Choose { .. }
            | ToWaja::Command { .. }
            | ToWaja::Answer { .. }
            | ToWaja::Room(_)
            | ToWaja::RoomResult { .. }
            | ToWaja::TurnAccess { .. } => {
                return;
            }
        };
        let stage = Stage::Sent;
        self.mail.push(Mail {
            message,
            compose,
            goal,
            stage,
        });
    }

    /// Takes the first out of the mail for which `is` holds.
    fn take(&mut self, is: impl Fn(&Mail) -> bool) -> Option<Mail> {
        let at = self.mail.iter().position(is)?;
        Some(self.mail.remove(at))
    }

    fn take_name(&mut self, number: u64) -> bool {
        let at = self.names.iter().position(|(id, _)| *id == number);
        at.map(|at| self.names.remove(at)).is_some()
    }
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

    pub fn active_permission(&self) -> Option<TurnPolicy> {
        match self {
            Program::Open(run) | Program::Closing(run, _) => Some(run.permission.clone()),
            Program::None => None,
        }
    }

    pub fn session(&mut self, features: &[String]) {
        if let Self::Open(run) = self {
            run.turn_access = run.bypass_allowed && features.iter().any(|f| f == "turn_access");
            run.generation = 0;
        }
    }

    pub fn turn_access_target(&self) -> Option<u64> {
        let Self::Open(run) = self else { return None };
        (run.turn_access && run.generation != 0 && !run.plan && run.mail.is_empty() && !self.is_distrusted())
            .then_some(run.generation)
    }

    pub fn is_closing(&self) -> bool {
        matches!(self, Program::Closing(..))
    }

    pub fn closes_for(&self, what: Then) -> bool {
        matches!(self, Program::Closing(_, after) if after.then == what)
    }

    /// Whether something was sent that no turn has taken.
    pub fn has_mail(&self) -> bool {
        matches!(self, Program::Open(run) | Program::Closing(run, _) if !run.mail.is_empty())
    }

    /// Whether the chat is about to get a name from it.
    pub fn is_naming(&self) -> bool {
        matches!(self, Program::Open(run) | Program::Closing(run, _) if !run.names.is_empty())
    }

    /// Whether somebody gave the chat a name that is not confirmed yet, also one that waits for the end.
    pub fn gets_name(&self) -> bool {
        self.is_naming() || matches!(self, Program::Closing(_, after) if after.name.is_some())
    }

    // ---- its beginning and its end ----

    /// The one that the keeper holds, which was started with these rights.
    pub fn held(permissions: &waja_protocol::Permissions, every: bool) -> Program {
        Program::Open(Run::new(permissions, every))
    }

    /// Takes in a message that was sent before the app came.
    pub fn was_sent(&mut self, message: &ToWaja) {
        if let Some(run) = self.run() {
            run.note(message);
        }
    }

    /// So many turns and messages came before those that it tells of.
    pub fn counts_from(&mut self, generation: u64) {
        if let Some(run) = self.run() {
            run.generation = generation;
        }
    }

    /// Sends a message. Without a program one is opened as `open` says. One that closes takes
    /// nothing any more.
    pub fn send(&mut self, slot: Slot, message: ToWaja, way: &mut Way, open: impl FnOnce() -> Open) {
        if !self.is_there() {
            let open = open();
            let run = Run::new(&open.permissions, open.every);
            way.effects.push(Effect::Open { slot, open });
            *self = Program::Open(run);
        }
        if let Program::Open(run) = self {
            run.note(&message);
            way.effects.push(Effect::Send { slot, message });
        }
    }

    /// Opens a program to which nothing is said yet.
    pub fn begin(&mut self, slot: Slot, open: Open, way: &mut Way) {
        *self = Program::Open(Run::new(&open.permissions, open.every));
        way.effects.push(Effect::Open { slot, open });
    }

    /// Runs a command in a program that is open, and gives its number.
    pub fn command(&mut self, slot: Slot, line: String, way: &mut Way) -> Option<u64> {
        if !matches!(self, Program::Open(_)) {
            return None;
        }
        let id = way.number();
        let message = ToWaja::Command { id, line };
        way.effects.push(Effect::Send { slot, message });
        Some(id)
    }

    /// Gives the chat `id` a name, at once or when the program is gone. False without a program.
    pub fn name(&mut self, slot: Slot, id: &str, title: &str, way: &mut Way) -> bool {
        if let Program::Closing(_, after) = self {
            after.name = Some(title.into());
            return true;
        }
        let number = self.command(slot, format!("chat rename {id} {title}"), way);
        if let (Some(number), Some(run)) = (number, self.run()) {
            run.names.push((number, title.into()));
        }
        number.is_some()
    }

    /// Tells the program to end, whatever it does, for `then`.
    pub fn close(&mut self, slot: Slot, then: Then, way: &mut Way) {
        *self = match std::mem::take(self) {
            Program::None => Program::None,
            Program::Open(run) => {
                way.effects.push(Effect::Close { slot });
                let name = None;
                Program::Closing(run, After { then, name })
            }
            Program::Closing(run, after) => {
                let (then, name) = (after.then.max(then), after.name);
                Program::Closing(run, After { then, name })
            }
        };
    }

    /// The program has ended.
    pub fn gone(&mut self) -> Option<Ended> {
        let (mut run, after) = match std::mem::take(self) {
            Program::None => return None,
            Program::Open(run) => (run, None),
            Program::Closing(run, after) => (run, Some(after)),
        };
        let asked = run.names.pop().map(|(_, title)| title);
        let (then, name) = after.map_or((None, None), |after| (Some(after.then), after.name));
        Some(Ended {
            unread: numbers(run.mail),
            name: name.or(asked),
            then,
        })
    }

    // ---- what it says of what was sent ----

    /// A message is in the queue. False for one that does not wait for a turn.
    pub fn queued(&mut self, number: u64) -> bool {
        let mut mail = self.run().into_iter().flat_map(|run| &mut run.mail);
        let mail = mail.find(|mail| mail.message == Some(number));
        mail.map(|mail| mail.stage = Stage::Queued).is_some()
    }

    pub fn read(&mut self, number: u64) -> bool {
        let Some(run) = self.run() else { return false };
        let Some(mail) = run.take(|mail| mail.message == Some(number)) else {
            return false;
        };
        run.generation += 1;
        run.plan |= mail.compose.mode == Mode::Plan;
        true
    }

    /// A turn begins. Gives the message it begins with when nothing else tells of it: one that was
    /// sent to an idle program is not told as queued, nor as read.
    pub fn begins(&mut self, why: Why) -> Option<u64> {
        let run = self.run()?;
        run.generation += 1;
        run.plan = false;
        run.asked = None;
        if matches!(run.settings, Settings::Asked(..) | Settings::Kept) {
            run.settings = Settings::Old; // the turn may end what runs, so it is asked behind it
        }
        match why {
            Why::Message => {
                let mail = run.take(|mail| mail.stage == Stage::Sent && mail.message.is_some())?;
                run.plan = mail.compose.mode == Mode::Plan;
                mail.message
            }
            Why::Continue | Why::Compact => run.take(|mail| mail.message.is_none())?.message,
            Why::Queue => {
                let queue = run.mail.iter().filter(|mail| mail.stage == Stage::Queued);
                let count = Compose::joined(queue.map(|mail| (&mail.compose, mail.goal)));
                let queue = run.mail.iter_mut().filter(|mail| mail.stage == Stage::Queued);
                queue.take(count).for_each(|mail| mail.stage = Stage::Due);
                None
            }
            Why::Background | Why::Schedule | Why::Room | Why::Unknown => None,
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
        if run.take_name(number) {
            Replied::Rename
        } else if matches!(run.settings, Settings::Asked(id, _) if id == number) {
            Replied::MayGo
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
            (None, Some(number)) if !run.take_name(number) => Refused::Nothing,
            _ => Refused::Order,
        }
    }

    // ---- its terminals ----

    /// When to ask what runs in its terminals, if nobody uses the chat since `used`. `None` when it
    /// cannot be asked.
    pub fn due(&self, used: f64) -> Option<f64> {
        match self {
            Program::Open(run) => Some(run.asked.map_or(used + IN_USE, |(_, at)| at + ASK_AGAIN)),
            Program::None | Program::Closing(..) => None,
        }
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

    // ---- its settings ----

    /// The settings it was started with do not count any more.
    pub fn outdate(&mut self, distrusted: bool) {
        if let Some(run) = self.run() {
            run.permission_only = false;
            if distrusted {
                run.settings = Settings::Distrusted;
            } else if run.settings != Settings::Distrusted {
                run.settings = Settings::Old;
            }
        }
    }

    pub fn has_old_settings(&self) -> bool {
        matches!(self, Program::Open(run) | Program::Closing(run, _) if run.settings != Settings::Current)
    }

    pub fn kept(&self) -> bool {
        matches!(self, Program::Open(run) if run.settings == Settings::Kept)
    }

    /// Reverting the mode cancels an outstanding terminal check for that change alone.
    pub fn check_permission(&mut self, switch: bool, retry: bool) {
        let Program::Open(run) = self else { return };
        if switch && run.settings == Settings::Current {
            run.settings = Settings::Old;
            run.permission_only = true;
        } else if switch && retry && run.settings == Settings::Kept {
            run.settings = Settings::Old;
        } else if !switch && run.permission_only {
            run.settings = Settings::Current;
            run.permission_only = false;
        }
    }

    pub fn renewal(&self) -> Renewal {
        match self {
            Program::Open(run) if run.settings == Settings::Old => Renewal::Ask,
            Program::Open(run) if run.settings == Settings::Distrusted => Renewal::Go,
            _ => Renewal::Nothing,
        }
    }

    /// Whether nothing new may go to it.
    pub fn is_distrusted(&self) -> bool {
        matches!(self, Program::Open(run) if run.settings == Settings::Distrusted)
    }

    /// It was asked under this number whether it can go.
    pub fn asked_to_go(&mut self, number: u64, now: f64) {
        if let Some(run) = self.run() {
            run.settings = Settings::Asked(number, now);
        }
    }

    /// Whether the answer to that is still to come.
    pub fn is_asked_to_go(&self) -> bool {
        matches!(self, Program::Open(run) if matches!(run.settings, Settings::Asked(..)))
    }

    /// It goes on with what it has.
    pub fn keep(&mut self) {
        if let Some(run) = self.run() {
            run.settings = Settings::Kept;
        }
    }

    /// How long the answer whether it can go is waited for.
    pub fn answers_until(&self) -> Option<f64> {
        match self {
            Program::Open(run) => match run.settings {
                Settings::Asked(_, at) => Some(at + ANSWERS),
                _ => None,
            },
            _ => None,
        }
    }

    /// Time went by: an answer that does not come is none.
    pub fn tick(&mut self, now: f64) {
        if self.answers_until().is_some_and(|until| now >= until) {
            self.keep();
        }
    }
}
