//! How long a turn has worked while no app was there, and what it took of the model. Nothing here touches
//! the system: the time is what the keeper gives.

use std::collections::BTreeSet;
use std::time::Duration;

use waja_protocol::keeper::{Ceiling, KeeperSettings};
use waja_protocol::{FromWaja, Sample, Why};

#[derive(Default)]
pub struct Meter {
    working: bool,
    /// When the last turn began and when it ended.
    turn: Option<(Duration, Option<Duration>)>,
    alone: bool,
    /// The questions that wait for the user. The time stands still for them.
    open: BTreeSet<u64>,
    /// The time that counts, without the stretch that began at `since`.
    spent: Duration,
    since: Option<Duration>,
    /// What the turn took of the model, and how much of that counts.
    tokens: u64,
    counted: u64,
}

impl Meter {
    /// No app is there from now on.
    pub fn alone(&mut self, now: Duration) {
        self.alone = true;
        self.begin(now);
    }

    pub fn attended(&mut self, now: Duration) {
        self.alone = false;
        self.settle(now);
    }

    /// A line that the chat said.
    pub fn heard(&mut self, line: &FromWaja, now: Duration) {
        match line {
            FromWaja::Turn { why, .. } => {
                self.working = true;
                self.turn = Some((now, None));
                self.open.clear();
                self.tokens = 0;
                // nobody has asked for one that the end of a command begins: it goes on with the count, or
                // a chat that leaves a command behind in each turn would work for ever
                if *why != Why::Background {
                    return self.begin(now);
                }
            }
            FromWaja::Done {} | FromWaja::Error { .. } => {
                self.working = false;
                if let Some((_, ended)) = &mut self.turn {
                    ended.get_or_insert(now);
                }
            }
            FromWaja::Ask(ask) => _ = self.open.insert(ask.id),
            FromWaja::Choice { id, .. } => _ = self.open.insert(*id),
            FromWaja::Asked { id, .. } | FromWaja::Chosen { id } => _ = self.open.remove(id),
            FromWaja::Usage(usage) => {
                let took = usage
                    .get("waja")
                    .and_then(Sample::read)
                    .map_or(0, |sample| took(&sample));
                self.tokens = self.tokens.saturating_add(took);
                self.counted = self.counted.saturating_add(took);
                return;
            }
            _ => return,
        }
        self.settle(now);
    }

    /// The ceiling that the turn has come to.
    pub fn reached(&self, settings: &KeeperSettings, now: Duration) -> Option<Ceiling> {
        if !self.alone || !self.working {
            None
        } else if limit(settings).is_some_and(|limit| self.time(now) >= limit) {
            Some(Ceiling::Time)
        } else if settings.tokens.is_some_and(|most| self.counted >= most) {
            Some(Ceiling::Tokens)
        } else {
            None
        }
    }

    /// The time until it comes to the ceiling of time when it goes on working.
    pub fn left(&self, settings: &KeeperSettings, now: Duration) -> Option<Duration> {
        self.since?;
        Some(limit(settings)?.saturating_sub(self.time(now)))
    }

    /// What the whole turn took of the model, its helpers included.
    pub fn tokens(&self) -> u64 {
        self.tokens
    }

    /// How long the last turn has worked by now, or took, with the time that it waited.
    pub fn worked(&self, now: Duration) -> Option<Duration> {
        let (began, ended) = self.turn?;
        Some(ended.unwrap_or(now).saturating_sub(began))
    }

    fn time(&self, now: Duration) -> Duration {
        self.spent + self.since.map_or(Duration::ZERO, |since| now.saturating_sub(since))
    }

    /// The count begins anew.
    fn begin(&mut self, now: Duration) {
        (self.spent, self.since, self.counted) = (Duration::ZERO, None, 0);
        self.settle(now);
    }

    /// Adds up what has passed. The time goes on when it still counts.
    fn settle(&mut self, now: Duration) {
        self.spent = self.time(now);
        self.since = (self.working && self.alone && self.open.is_empty()).then_some(now);
    }
}

fn limit(settings: &KeeperSettings) -> Option<Duration> {
    Some(Duration::from_secs(settings.minutes?.saturating_mul(60)))
}

/// What the provider had not cached, and what it wrote.
fn took(sample: &Sample) -> u64 {
    let read = sample
        .input
        .unwrap_or_default()
        .saturating_sub(sample.cached.unwrap_or_default());
    read.saturating_add(sample.output.unwrap_or_default())
}
