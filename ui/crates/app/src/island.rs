//! What the island over the notch shows. [`island`] decides it, from what the shell knows and what
//! the user's hands did, and nothing else does: no view has a state of its own.

use std::collections::BTreeSet;

use crate::chat::{Ask, Chat, From, Slot, Turn};
use crate::shell::Shell;

/// For how many seconds work is shown that has just begun.
pub const ACT: f64 = 4.0;
/// For how many seconds an answer is shown.
pub const SAY: f64 = 8.0;
/// How many seconds after the pointer left the host looks where it is.
pub const LEAVE: f64 = 0.22;

/// The states, the first that applies wins. Work, questions and answers unfold the island by
/// themselves only when they belong to a turn that the user began from there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Island {
    /// A question of `waja`, with its [`Ask::id`]. It stays until `waja` says that it is over, also
    /// when it was answered.
    Ask {
        slot: Slot,
        ask: u64,
    },
    /// The field, what goes on and what waits.
    Panel,
    /// Work that has just begun, or that goes on under the pointer.
    Act {
        slot: Slot,
    },
    /// The end of a turn: its answer, or why there is none.
    Say {
        slot: Slot,
    },
    /// What there is, under the pointer.
    Peek,
    /// Something works or waits.
    Compact,
    Rest,
}

/// Something that the user does with the island.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Touch {
    /// The pointer comes onto it.
    Enter,
    /// The pointer has left it: `really` when the host has looked again after [`LEAVE`] seconds.
    Leave {
        really: bool,
    },
    /// A click on it, but on none of its buttons.
    Press,
    PressOutside,
    Escape,
    /// Whether they type in the field of the panel.
    Typing(bool),
    /// What they typed in the panel was sent.
    Sent,
    /// The big window opens.
    OpenedWindow,
}

/// What unfolds the island by itself, until the user has folded it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Fold {
    /// A question, with its [`Ask::id`].
    Ask(u64),
    /// That a turn began, with its [`Turn::id`].
    Began(u64),
    /// That a turn ended.
    Ended(u64),
}

/// The pointer, while it is on the island.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pointer {
    pub since: f64,
    /// The turn whose work or end it found there or unfolded, with its [`Turn::id`].
    pub found: Option<u64>,
}

/// What the user's hands did. What the shell knows is not here.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Hands {
    /// When the user folds the island or sends something this ends too, until the pointer comes
    /// again.
    pub over: Option<Pointer>,
    pub panel: bool,
    /// Only while the panel is open.
    pub typing: bool,
    /// When they last stopped typing in the panel that is open.
    pub typed: Option<f64>,
    pub folded: BTreeSet<Fold>,
}

/// What the island shows at `now`, on the clock of [`Shell::on`].
pub fn island(shell: &Shell, hands: &Hands, now: f64) -> Island {
    let works = || given(shell).filter(|(_, turn)| turn.ended.is_none());

    let asks = works().flat_map(|(chat, _)| chat.asks.iter().map(|ask| (chat.slot, ask)));
    let asks = asks.filter(|(_, ask)| hands.let_unfold(ask));
    // the numbers go up, so the lowest one waits longest
    if let Some((slot, ask)) = asks.min_by_key(|(_, ask)| ask.id) {
        return Island::Ask { slot, ask: ask.id };
    }
    if hands.panel {
        return Island::Panel;
    }
    // A ruling that goes before the table of the design: the user reaches for what they see, so what
    // the pointer found stays under it, whatever else begins, works or ends. Work is followed by its
    // own end.
    let found = hands.over.and_then(|over| over.found);
    if let Some((chat, turn)) = given(shell).find(|(_, turn)| Some(turn.id) == found) {
        let slot = chat.slot;
        return match turn.ended {
            None => Island::Act { slot },
            Some(_) => Island::Say { slot },
        };
    }
    let begun = |turn: &Turn| just_began(turn, now) && !hands.folded.contains(&Fold::Began(turn.id));
    let acts = works().filter(|(_, turn)| hands.over.is_some() || begun(turn));
    if let Some((chat, _)) = acts.max_by_key(|(_, turn)| turn.id) {
        return Island::Act { slot: chat.slot };
    }
    let says = given(shell)
        .filter(|(_, turn)| just_ended(turn, hands.over, now) && !hands.folded.contains(&Fold::Ended(turn.id)))
        .filter_map(|(chat, turn)| Some((chat.slot, turn.ended?)));
    if let Some((slot, _)) = says.max_by(|(_, one), (_, other)| one.total_cmp(other)) {
        return Island::Say { slot };
    }
    if hands.over.is_some() {
        Island::Peek
    } else if shell.chats().iter().any(Chat::works) {
        Island::Compact // a question waits only while a turn runs, so this counts them too
    } else {
        Island::Rest
    }
}

/// When the state becomes another one though nothing happens, so that the host wakes up only then.
pub fn until(shell: &Shell, hands: &Hands, now: f64) -> Option<f64> {
    let state = island(shell, hands, now);
    let ends = given(shell).map(|(_, turn)| turn.ended.map_or(turn.began + ACT, |ended| ended + SAY));
    let mut ends: Vec<f64> = ends.filter(|end| *end > now).collect();
    ends.sort_by(f64::total_cmp);
    ends.into_iter().find(|end| island(shell, hands, *end) != state)
}

/// The last turns that were given from the island.
fn given(shell: &Shell) -> impl Iterator<Item = (&Chat, &Turn)> {
    let chats = shell.chats().iter().filter(|chat| chat.from == From::Island);
    chats.filter_map(|chat| Some((chat, chat.turn.as_ref()?)))
}

fn last_turn(shell: &Shell, slot: Slot) -> Option<Turn> {
    shell.chat(slot)?.turn
}

fn just_began(turn: &Turn, now: f64) -> bool {
    turn.ended.is_none() && now < turn.began + ACT
}

/// Whether its end is still told. A pointer that came in time keeps it; one that comes later does
/// not bring it back.
fn just_ended(turn: &Turn, over: Option<Pointer>, now: f64) -> bool {
    let told = |time: f64| turn.ended.is_some_and(|ended| time < ended + SAY);
    told(now) || over.is_some_and(|over| told(over.since))
}

impl Hands {
    /// Takes in a touch. `current` is what was on the screen then: nobody folds what they did not
    /// see. The shell is only read, so no touch stops work, answers a question or loses a text.
    pub fn on(&mut self, touch: Touch, current: &Island, shell: &Shell, now: f64) {
        match touch {
            Touch::Enter => {
                if self.over.is_none() {
                    self.enter(current, shell, now);
                }
            }
            Touch::Leave { really: true } => self.over = None,
            Touch::Leave { really: false } => {} // the host looks again
            Touch::Press if matches!(current, Island::Ask { .. }) => {} // it only gets the keyboard
            Touch::Press => self.panel = true,
            Touch::PressOutside => {
                // work and answers go by their time: this may be a click into another program
                if matches!(current, Island::Ask { .. }) {
                    self.fold(current, shell);
                }
                self.close();
            }
            Touch::Escape => match current {
                Island::Compact | Island::Rest => {}
                Island::Panel => self.close(),
                _ => self.fold(current, shell),
            },
            Touch::Typing(typing) => {
                if self.typing && !typing {
                    self.typed = Some(now);
                }
                self.typing = typing && self.panel;
            }
            Touch::Sent | Touch::OpenedWindow => self.close(),
        }
        self.forget(shell, now);
    }

    /// Whether the question may unfold. One that came while they typed in the panel does not cover it.
    fn let_unfold(&self, ask: &Ask) -> bool {
        let later = self.typed.is_none_or(|typed| ask.came > typed);
        !self.typing && later && !self.folded.contains(&Fold::Ask(ask.id))
    }

    fn enter(&mut self, current: &Island, shell: &Shell, now: f64) {
        let since = now;
        self.over = Some(Pointer { since, found: None });
        let shown = match current {
            Island::Act { .. } | Island::Say { .. } => *current,
            _ => island(shell, self, now), // it unfolds under the pointer
        };
        let found = match shown {
            Island::Act { slot } | Island::Say { slot } => last_turn(shell, slot).map(|turn| turn.id),
            _ => None,
        };
        self.over = Some(Pointer { since, found });
    }

    fn close(&mut self) {
        self.over = None;
        self.panel = false;
        self.typing = false;
        self.typed = None;
    }

    fn fold(&mut self, current: &Island, shell: &Shell) {
        self.over = None;
        self.folded.extend(match *current {
            Island::Ask { ask, .. } => Some(Fold::Ask(ask)),
            Island::Act { slot } => last_turn(shell, slot).map(|turn| Fold::Began(turn.id)),
            Island::Say { slot } => last_turn(shell, slot).map(|turn| Fold::Ended(turn.id)),
            Island::Panel | Island::Peek | Island::Compact | Island::Rest => None,
        });
    }

    /// Forgets what was folded and would not unfold any more.
    fn forget(&mut self, shell: &Shell, now: f64) {
        let over = self.over;
        let counts = |fold: &Fold, chat: &Chat| match *fold {
            Fold::Ask(id) => chat.asks.iter().any(|ask| ask.id == id),
            Fold::Began(id) => chat.turn.is_some_and(|turn| turn.id == id && just_began(&turn, now)),
            Fold::Ended(id) => chat
                .turn
                .is_some_and(|turn| turn.id == id && just_ended(&turn, over, now)),
        };
        self.folded
            .retain(|fold| shell.chats().iter().any(|chat| counts(fold, chat)));
    }
}
