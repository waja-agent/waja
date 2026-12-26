//! What chats send by themselves, as far as the app knows it, and what the user changes there. A chat whose
//! program is here is changed by that, as it holds the chat; the others by a short command.
//!
//! With a keeper that one is the clock. Without one the chats have their own, which goes while they are open:
//! then the app keeps those open that have something to send.

use std::collections::BTreeMap;

use waja_protocol::{FromWaja, PermissionMode, ScheduleItem, Why};

use super::commands::{Asked, Question};
use super::{Quit, Shell};
use crate::chat::{Chat, Slot};
use crate::event::{Effect, Way};
use crate::port::{Call, NewSchedule, ScheduleOrder, Tie};
use crate::words;

/// After so many seconds a program that was opened only for its clock and has ended is opened again.
const AGAIN: f64 = 60.0;

/// Whose message it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Whose {
    /// That of a chat, by its id.
    Chat(String),
    /// One of an agent, for which a chat is made that works in the folder `cwd`.
    Agent { id: String, cwd: String },
}

/// What is known of the schedules, and the change that goes on.
#[derive(Debug, Default)]
pub(super) struct Scheduled {
    all: Vec<ScheduleItem>,
    change: Option<Change>,
    /// Why the last change was not made.
    refusal: Option<String>,
    /// Whether no keeper will come.
    pub no_keeper: bool,
    /// When a program was last opened for the clock of a chat, by its id.
    woken: BTreeMap<String, f64>,
}

#[derive(Debug)]
struct Change {
    whose: Whose,
    order: ScheduleOrder,
    by: By,
}

#[derive(Debug, PartialEq)]
enum By {
    /// The program of the chat has to end first, or to come.
    Nobody,
    Command {
        slot: Slot,
        number: u64,
    },
    Call,
}

impl ScheduleOrder {
    /// The same as a command in the chat.
    fn line(&self) -> String {
        match self {
            ScheduleOrder::Add { when, text } => format!("schedule {when} {text}"),
            ScheduleOrder::Remove { when, text } => format!("schedule remove {when} {text}"),
        }
    }
}

impl Shell {
    /// What is sent by itself, the next one first.
    pub fn schedules(&self) -> &[ScheduleItem] {
        &self.scheduled.all
    }

    pub fn schedules_of<'a>(&'a self, chat: &'a str) -> impl Iterator<Item = &'a ScheduleItem> {
        self.schedules().iter().filter(move |plan| plan.chat == chat)
    }

    /// Whether a change is on its way. There is one at a time.
    pub fn is_scheduling(&self) -> bool {
        self.scheduled.change.is_some()
    }

    /// Why the last change was not made. It is told once.
    pub fn take_unscheduled(&mut self) -> Option<String> {
        self.scheduled.refusal.take()
    }

    /// Whether the app sees to it that messages go out, as nobody else does.
    pub fn sends_alone(&self) -> bool {
        self.tie == Tie::Alone && (self.was_tied || self.scheduled.no_keeper)
    }

    /// The mode that a round of this chat has: the one that the app had it in last, and no more than the user
    /// allows by now, as the keeper sees to it. `None` when nobody had the chat in the app: it asks before it
    /// changes anything then.
    pub fn round_mode(&self, chat: &str) -> Option<PermissionMode> {
        if self.sends_alone() {
            return Some(self.next_mode());
        }
        let used = |(mode, every): (PermissionMode, bool)| if every { PermissionMode::Manual } else { mode };
        let here = self.slot_of(chat).and_then(|slot| self.chat(slot));
        let last = here.and_then(Chat::active_permission).map(used).or_else(|| {
            let item = self.list.iter().find(|item| item.id == chat)?;
            PermissionMode::parse(item.mode.as_deref()?)
        });
        match last {
            Some(last) => Some(last.stricter(self.next_mode())),
            None => self.new_round_mode(),
        }
    }

    /// The same for a chat that the app has not opened yet.
    pub fn new_round_mode(&self) -> Option<PermissionMode> {
        let (next, asks) = (self.next_mode(), PermissionMode::Manual);
        (self.sends_alone() || asks.stricter(next) != asks).then_some(next)
    }

    /// The mode of a chat that the app opens now.
    fn next_mode(&self) -> PermissionMode {
        let set = &self.settings;
        match set.every || set.permissions.always_ask {
            true => PermissionMode::Manual,
            false => set.permissions.mode,
        }
    }

    pub(super) fn schedule(&mut self, whose: Whose, order: ScheduleOrder) {
        if !self.is_scheduling() {
            self.scheduled.refusal = None;
            let by = By::Nobody;
            self.scheduled.change = Some(Change { whose, order, by });
        }
    }

    /// Makes the change as soon as that can be done.
    pub(super) fn advance_schedule(&mut self, way: &mut Way) {
        let Some(mut change) = self.scheduled.change.take_if(|change| change.by == By::Nobody) else {
            return;
        };
        change.by = match (&change.whose, &change.order) {
            (Whose::Agent { id, cwd }, ScheduleOrder::Add { when, text }) => {
                let order = NewSchedule {
                    cwd: cwd.clone(),
                    when: when.clone(),
                    text: text.clone(),
                };
                let what = Call::ScheduleAgent { id: id.clone(), order };
                self.call_anywhere(what, Asked::Schedule, way);
                By::Call
            }
            (Whose::Agent { .. }, ScheduleOrder::Remove { .. }) => return, // it has none but in a chat
            (Whose::Chat(id), order) => {
                let changes = self.moving(id) || self.calls.renames(id);
                match self.slot_of(id).and_then(|slot| self.chat_mut(slot)) {
                    _ if changes => By::Nobody,
                    Some(chat) if chat.has_program() => match chat.schedule(order.line(), way) {
                        Some(number) => By::Command {
                            slot: chat.slot,
                            number,
                        },
                        None => By::Nobody,
                    },
                    _ => {
                        let (chat, order) = (id.clone(), order.clone());
                        self.call_anywhere(Call::Schedule { chat, order }, Asked::Schedule, way);
                        By::Call
                    }
                }
            }
        };
        self.scheduled.change = Some(change);
    }

    /// Whether a program answers the command that makes the change.
    pub(super) fn schedule_answered(&mut self, slot: Slot, message: &FromWaja, way: &mut Way) -> bool {
        let Some(By::Command { slot: whose, number }) = self.scheduled.change.as_ref().map(|change| &change.by) else {
            return false;
        };
        let result = match message {
            FromWaja::Reply { id, output, code } if id == number => match code {
                0 => Ok(()),
                _ => Err(output.trim().trim_start_matches("Error: ").to_string()),
            },
            FromWaja::Bad { id: Some(id), text } if id == number => Err(text.clone()),
            _ => return false,
        };
        if *whose != slot {
            return false;
        }
        self.rescheduled(result, way);
        true
    }

    /// The program of a chat is gone, and with it the answer that was to come.
    pub(super) fn schedule_is_cut_off(&mut self, slot: Slot, way: &mut Way) {
        let by = self.scheduled.change.as_ref().map(|change| &change.by);
        if matches!(by, Some(By::Command { slot: whose, .. }) if *whose == slot) {
            self.rescheduled(Err(words::SCHEDULE_ENDED.into()), way);
        }
    }

    /// The change was made, or why not.
    pub(super) fn rescheduled(&mut self, result: Result<(), String>, way: &mut Way) {
        let Some(change) = self.scheduled.change.take() else {
            return;
        };
        match result {
            Ok(()) => {
                if let (Whose::Chat(id), ScheduleOrder::Remove { when, text }) = (&change.whose, &change.order) {
                    let all = &mut self.scheduled.all;
                    let same = |plan: &ScheduleItem| plan.chat == *id && plan.when == *when && plan.text == *text;
                    if let Some(at) = all.iter().position(same) {
                        all.remove(at); // so that it cannot be taken away once more
                    }
                }
                way.effects.push(Effect::SchedulesChanged);
                if matches!(change.whose, Whose::Agent { .. }) {
                    self.ask(Question::Chats, way); // there is one more
                }
            }
            Err(why) => self.scheduled.refusal = Some(why),
        }
        self.ask(Question::Schedules, way); // one that failed may have changed something all the same
    }

    /// Takes in what `waja` has told.
    pub(super) fn learn_schedules(&mut self, all: Vec<ScheduleItem>) {
        self.scheduled.all = all;
    }

    /// The chats that are meant send nothing any more.
    pub(super) fn schedules_end(&mut self, whose: impl Fn(&ScheduleItem) -> bool, way: &mut Way) {
        self.scheduled.all.retain(|plan| !whose(plan));
        way.effects.push(Effect::SchedulesChanged);
    }

    /// Whether what a chat says makes what is known of its schedules old: the next time is another one, and
    /// what the round has used is known.
    pub(super) fn is_a_round(&self, slot: Slot, message: &FromWaja) -> bool {
        match message {
            FromWaja::Turn { why, .. } => *why == Why::Schedule,
            FromWaja::Done {} | FromWaja::Error { .. } => {
                let chat = self.chat(slot).and_then(|chat| chat.id.as_deref());
                chat.is_some_and(|id| self.schedules_of(id).next().is_some())
            }
            _ => false,
        }
    }

    /// Without a keeper: opens the chats that have something to send, and keeps them open. Each has its own
    /// clock.
    pub(super) fn wake(&mut self, way: &mut Way) {
        let alone = self.sends_alone() && self.quit == Quit::No;
        let ids: Vec<String> = match alone {
            true => self.schedules().iter().map(|plan| plan.chat.clone()).collect(),
            false => vec![],
        };
        for chat in &mut self.chats {
            chat.wakes = chat.id.as_ref().is_some_and(|id| ids.contains(id));
        }
        let woken = &mut self.scheduled.woken;
        woken.retain(|id, at| ids.contains(id) && way.now < *at + AGAIN);
        // a program that could not answer would not live
        let ready = self.setup.is_some() && self.missing().is_none() && !self.is_unsure();
        if ids.is_empty() || !ready {
            return;
        }
        for id in ids {
            let Some(item) = self.list.iter().find(|item| item.id == id) else {
                continue;
            };
            if self.scheduled.woken.contains_key(&id) {
                continue; // it ends at once, or is another chat
            }
            let slot = match self.slot_of(&id) {
                Some(slot) => slot,
                None if item.open => continue,
                None => {
                    let slot = way.number();
                    let mut chat = Chat::saved(slot, id.clone(), item.title.clone(), item.cwd.clone(), way.now);
                    chat.agent.clone_from(&item.agent);
                    chat.wakes = true;
                    self.chats.push(chat);
                    slot
                }
            };
            let Some(chat) = self.chat(slot) else { continue };
            let changes = self.calls.holds(chat) || self.moving(&id) || self.leaves(chat);
            if changes || self.closed(slot).is_some() {
                continue;
            }
            let sleeping = self.chat_mut(slot).filter(|chat| chat.sleeps());
            let Some(asks) = sleeping.map(|chat| chat.wake(way)) else {
                continue;
            };
            self.scheduled.woken.insert(id, way.now);
            if asks {
                self.ask(Question::Past(slot), way);
            }
        }
    }

    /// When such a program is opened again.
    pub(super) fn wakes_until(&self) -> Option<f64> {
        let woken = self.scheduled.woken.iter();
        let ended = woken.filter(|(id, _)| {
            self.slot_of(id)
                .and_then(|slot| self.chat(slot))
                .is_none_or(Chat::sleeps)
        });
        ended.map(|(_, at)| at + AGAIN).min_by(f64::total_cmp)
    }
}
