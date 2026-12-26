//! Who gets a round when. The keeper is the clock of every chat it may open: a round goes out when its
//! time has come, its chat is free, and there is room for it. Nothing here touches the system.

use std::collections::{HashMap, HashSet};

/// How long before its time a chat is opened, in seconds.
pub const AHEAD: i64 = 30;
/// How many turns that the keeper began may work at the same time. Those of the user do not count, and
/// neither does one that waits for an answer.
pub const AT_ONCE: usize = 4;

/// A message that a chat has to send. A chat may have several.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Round {
    pub chat: String,
    /// Unix seconds.
    pub next: i64,
}

/// A chat that the keeper has open, or that something else has.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct State {
    pub chat: String,
    pub working: bool,
    /// Whether it asks the user something.
    pub waiting: bool,
    pub begun_by_keeper: bool,
    /// Whether a terminal has it, which sends the message itself.
    pub elsewhere: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Do {
    Open(String),
    /// It may send its message now.
    Due(String),
    /// The round did not go out, and is not made up for.
    Missed {
        round: Round,
        why: &'static str,
    },
}

#[derive(Default)]
pub struct Clock {
    /// The rounds that did not go out, with when they are tried again; `None` is never. They are forgotten
    /// once the time of the message is another one.
    passed: HashMap<Round, Option<i64>>,
    /// Those that came due while a terminal had their chat.
    elsewhere: HashSet<Round>,
}

impl Clock {
    /// What is to be done now, the round that waits longest first.
    pub fn plan(&mut self, rounds: &[Round], chats: &[State], now: i64) -> Vec<Do> {
        self.passed.retain(|round, _| rounds.contains(round));
        self.elsewhere.retain(|round| rounds.contains(round));
        let takes = |chat: &&State| chat.begun_by_keeper && chat.working && !chat.waiting;
        let mut room = AT_ONCE.saturating_sub(chats.iter().filter(takes).count());
        let mut rounds: Vec<&Round> = rounds.iter().collect();
        rounds.sort_by_key(|round| self.at(round));
        // a chat that is open for its round has a place too, until it waits for the user
        let has_place = |chat: &&State| match chat.working {
            true => takes(chat),
            false => !chat.elsewhere && rounds.iter().any(|round| round.chat == chat.chat),
        };
        let mut places = AT_ONCE.saturating_sub(chats.iter().filter(has_place).count());
        let (mut plan, mut seen) = (Vec::new(), HashSet::new());
        for round in rounds {
            let Some(at) = self.at(round).filter(|at| at - AHEAD <= now) else {
                continue;
            };
            let state = chats.iter().find(|state| state.chat == round.chat);
            if state.is_some_and(|state| state.elsewhere) {
                if at <= now {
                    self.elsewhere.insert(round.clone());
                }
                continue;
            }
            if self.elsewhere.remove(round) {
                plan.push(Do::Missed {
                    round: round.clone(),
                    why: "terminal",
                });
                continue;
            }
            if !seen.insert(&round.chat) {
                continue; // one after another
            }
            match state {
                None if places > 0 => {
                    places -= 1;
                    plan.push(Do::Open(round.chat.clone()));
                }
                Some(state) if at <= now && !state.working && !state.waiting && room > 0 => {
                    room -= 1;
                    plan.push(Do::Due(round.chat.clone()));
                }
                _ => {}
            }
        }
        plan
    }

    /// The round did not go out, and is not tried before `again`.
    pub fn failed(&mut self, round: Round, again: Option<i64>) {
        self.passed.insert(round, again);
    }

    /// Whether anything is still to come.
    pub fn goes_on(&self, rounds: &[Round]) -> bool {
        rounds.iter().any(|round| self.at(round).is_some())
    }

    /// When there is something to do next, as far as time alone decides it.
    pub fn next(&self, rounds: &[Round], now: i64) -> Option<i64> {
        let times = rounds.iter().filter_map(|round| self.at(round));
        times.flat_map(|at| [at - AHEAD, at]).filter(|at| *at > now).min()
    }

    /// When a round is to begin; `None` is never.
    fn at(&self, round: &Round) -> Option<i64> {
        *self.passed.get(round).unwrap_or(&Some(round.next))
    }
}
