//! A chat whose program the keeper holds, from when the app hears of it until it knows all that was said
//! there: first what `waja` has kept up to the last turn, then what the keeper tells of that one. Until
//! then nothing new is sent, and nothing that is told is news.

use waja_protocol::keeper::{Ceiling, Held};

use super::{Chat, Limit, Pending, ToWaja, Trouble, Turn, Way, Why, Work};
use crate::event::Effect;
use crate::program::Program;

#[derive(Debug)]
pub(crate) struct Joins {
    key: u64,
    /// The place of its last turn.
    at: Option<u64>,
    generation: u64,
    /// Whether it works, as far as the keeper has said before.
    works: bool,
    /// Whether the keeper was asked for it.
    asked: bool,
    /// Whether the last turn that it told of has come to its end.
    done: bool,
    /// The name that it is to get as soon as it can be told.
    name: Option<String>,
}

impl Chat {
    /// Whether the app is still learning what was said there.
    pub fn is_joined(&self) -> bool {
        self.joins.is_some()
    }

    pub(super) fn joins_work(&self) -> bool {
        self.joins.as_ref().is_some_and(|joins| joins.works)
    }

    pub(crate) fn is_held_as(&self, key: u64) -> bool {
        self.joins.as_ref().is_some_and(|joins| joins.key == key)
    }

    /// The keeper holds its program. What `waja` has kept has to be asked for when it has an id.
    pub(crate) fn join(&mut self, held: Held, way: &mut Way) {
        self.renumber(held.last_id, way);
        self.program = Program::held(&held.permissions, held.every);
        self.agent = held.agent;
        (self.room, self.thread, self.parent) = (held.room, held.thread, held.parent);
        self.limit = held.limit.map(|why| Limit::of(why, &way.keeper));
        self.trouble.take_if(|trouble| *trouble == Trouble::OpenElsewhere);
        self.used = way.now;
        self.joins = Some(Joins {
            key: held.key,
            at: held.at,
            generation: held.generation,
            works: held.working,
            asked: false,
            done: false,
            name: None,
        });
        self.past.forget();
    }

    /// Whether its past has to be asked for now, up to its last turn; then that counts as done.
    pub(crate) fn asks_for_its_beginning(&mut self) -> bool {
        self.is_joined() && self.id.is_some() && self.past.asks()
    }

    /// Up to where its past is asked for.
    pub(crate) fn beginning(&self) -> Option<u64> {
        self.joins.as_ref()?.at
    }

    /// Asks the keeper for it, as soon as its past is there or nobody can tell it.
    pub(crate) fn attach(&mut self, way: &mut Way) {
        if let Some(joins) = &mut self.joins
            && !joins.asked
            && !self.past.is_asked()
        {
            joins.asked = true;
            let (slot, key, at) = (self.slot, joins.key, joins.at);
            way.effects.push(Effect::Attach { slot, key, at });
        }
    }

    /// The next turn has begun meanwhile. True when its past has to be asked for again.
    pub(crate) fn moved(&mut self, at: Option<u64>, way: &mut Way) -> bool {
        let Some(joins) = &mut self.joins else { return false };
        (joins.at, joins.asked) = (at, false);
        if self.program.is_closing() {
            self.attach_now(way);
            way.effects.push(Effect::Close { slot: self.slot });
            return false;
        }
        self.past.forget();
        self.asks_for_its_beginning()
    }

    /// Does not wait for its past. Only one that is attached can be closed.
    pub(super) fn attach_now(&mut self, way: &mut Way) {
        if self.is_joined() {
            self.past.forget();
            self.past.not_told(false);
            self.attach(way);
        }
    }

    /// Whether the keeper stopped telling of it before all was told.
    pub(super) fn is_cut_off(&mut self) -> bool {
        let cut = self.joins.take().is_some();
        if cut {
            self.past.forget();
        }
        cut
    }

    /// The keeper has not been asked for it, so nobody has to be told that the app does not want it.
    pub(crate) fn leaves_it_there(&mut self) {
        if self.joins.take_if(|joins| !joins.asked).is_some() {
            self.program = Program::None;
        }
    }

    /// The numbers up to `last` were given by an app before this one.
    fn renumber(&mut self, last: u64, way: &mut Way) {
        let mut others: Vec<(u64, u64)> = vec![];
        let mut other = |id: u64| {
            if id > last {
                return id;
            }
            if let Some((_, new)) = others.iter().find(|(old, _)| *old == id) {
                return *new;
            }
            others.push((id, way.number()));
            way.next - 1
        };
        self.items.renumber(&mut other);
        self.past.renumber(&mut other);
        self.spoken.iter_mut().for_each(|id| *id = other(*id));
        for Pending { message, .. } in &mut self.waiting {
            if let ToWaja::Message { id, .. } = message {
                *id = other(*id);
            }
        }
    }

    // ---- what the keeper tells ----

    /// A message that an app sent there before.
    pub(crate) fn was_sent(&mut self, message: ToWaja) {
        self.program.was_sent(&message);
        if let ToWaja::Message { id, text, compose, .. } = message {
            self.items.say(id, text, compose);
        }
    }

    pub(crate) fn stopped_at(&mut self, why: Ceiling, way: &Way) {
        self.limit = Some(Limit::of(why, &way.keeper));
    }

    /// What is told of a turn when its program begins to tell.
    pub(super) fn joined_session(&mut self) {
        if let Some(joins) = &self.joins {
            self.program.counts_from(joins.generation);
        }
    }

    /// Whether the end of a turn waits for [`Chat::caught`], which tells how long it took.
    pub(super) fn joined_turn(&mut self, done: bool) -> bool {
        self.joins.as_mut().map(|joins| joins.done = done).is_some()
    }

    /// All is told: from now on it is a chat as any other. Its last turn has worked for so long, in
    /// seconds.
    pub(crate) fn caught(&mut self, worked: Option<f64>, way: &mut Way) {
        let Some(joins) = self.joins.take() else { return };
        if joins.done {
            self.items.finish_turn(worked);
        }
        if let Work::Busy { since, why, .. } = &mut self.work {
            *since = way.now - worked.unwrap_or_default();
            // one that has ended is no news
            self.turn = matches!(why, Why::Message | Why::Queue | Why::Continue).then(|| Turn {
                id: way.number(),
                began: *since,
                ended: None,
            });
        }
        if let (Some(name), Some(id)) = (joins.name, &self.id) {
            self.program.name(self.slot, id, &name, way);
        }
    }

    /// Keeps a name for later. False when it can be told now.
    pub(super) fn is_named_later(&mut self, title: &str) -> bool {
        self.joins
            .as_mut()
            .map(|joins| joins.name = Some(title.into()))
            .is_some()
    }
}
