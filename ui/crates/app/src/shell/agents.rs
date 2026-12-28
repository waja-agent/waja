//! The lasting agents as the app knows them, and what the user does with them.

use std::collections::BTreeMap;

use waja_protocol::{AgentDetail, AgentItem, AgentSave, Query, SkillItem};

use super::commands::{Asked, Question, done, read};
use super::{Closed, Shell};
use crate::chat::{Chat, Slot};
use crate::event::Way;
use crate::port::{AgentOrder, Call};
use crate::program::Then;
use crate::swarm::Worker;
use crate::words;

/// Why something was not done to an agent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refusal {
    /// `None` for one that was to be made.
    pub agent: Option<String>,
    /// `None` when a form was to be saved.
    pub what: Option<AgentOrder>,
    pub why: String,
}

/// What `waja` has told of the agents, and what waits to be done with them.
#[derive(Debug, Default)]
pub(super) struct Lasting {
    /// `None` until it was told once. A later question that fails leaves it.
    list: Option<Vec<AgentItem>>,
    details: BTreeMap<String, AgentDetail>,
    /// The agent that was loaded last.
    loaded: String,
    skills: Vec<SkillItem>,
    /// The agents of chats that the list does not have, and whether they are gone. Until then `waja` is
    /// asked once more: one may have been made in a terminal meanwhile.
    missed: BTreeMap<String, bool>,
    /// The agent that was saved last.
    saved: Option<String>,
    /// What was done to the agent that is loaded, and is not in what is known of it yet.
    unseen: Vec<AgentOrder>,
    /// The last command that did not do.
    refusal: Option<Refusal>,
    /// The agent that is deleted once the programs of its chats are gone.
    deleting: Option<String>,
    /// The chat that is released once its program is gone.
    releasing: Option<String>,
}

impl Shell {
    /// `None` until `waja` has answered for the first time.
    pub fn agents(&self) -> Option<&[AgentItem]> {
        self.lasting.list.as_deref()
    }

    pub fn agent(&self, id: &str) -> Option<&AgentItem> {
        self.agents()?.iter().find(|agent| agent.id == id)
    }

    pub fn agent_detail(&self, id: &str) -> Option<&AgentDetail> {
        self.lasting.details.get(id)
    }

    /// Whether `waja` is asked for the list now.
    pub fn asks_agents(&self) -> bool {
        self.calls.asks(Question::Agents)
    }

    pub fn saving_agent(&self) -> bool {
        self.calls.saves_agent()
    }

    /// The agent that was saved last. A new one has got its id by that.
    pub fn saved_agent(&self) -> Option<&str> {
        self.lasting.saved.as_deref()
    }

    /// Whether this is being done to an agent, or is done and `waja` has not told yet what came of it.
    pub fn orders_agent(&self, id: &str, what: &AgentOrder) -> bool {
        let waits = matches!(what, AgentOrder::Delete) && self.lasting.deleting.as_deref() == Some(id);
        let unseen = self.lasting.loaded == id && self.lasting.unseen.contains(what);
        waits || unseen || self.calls.orders_agent(id, what)
    }

    /// Whether deleting this agent closes chats that are open: those whose program is there and idle. While
    /// one of them works it is not deleted.
    pub fn deleting_closes(&self, id: &str) -> bool {
        let own = |chat: &&Chat| chat.agent.as_deref() == Some(id);
        self.chats
            .iter()
            .filter(own)
            .any(|chat| chat.has_program() && !chat.works())
    }

    /// Whether something goes on that this agent does: in a chat of its own, or in the team of any chat.
    pub fn agent_works(&self, id: &str) -> bool {
        let works = |chat: &Chat| {
            let own = chat.agent.as_deref() == Some(id) && chat.works();
            own || chat.workers_of(id).any(Worker::active)
        };
        self.chats.iter().any(works) || self.all_now().any(|now| now.agent == id)
    }

    /// Why the agents are not told.
    pub fn no_agents(&self) -> Option<&str> {
        self.failed.why(Question::Agents)
    }

    /// The last command for an agent that did not do.
    pub fn agent_refusal(&self) -> Option<&Refusal> {
        self.lasting.refusal.as_ref()
    }

    /// The same, for who tells it to the user. It is told once.
    pub fn take_agent_refusal(&mut self) -> Option<Refusal> {
        self.lasting.refusal.take()
    }

    /// Why a form was not saved, for the form.
    pub fn take_unsaved(&mut self) -> Option<String> {
        let unsaved = self.lasting.refusal.take_if(|refusal| refusal.what.is_none());
        unsaved.map(|refusal| refusal.why)
    }

    /// Whether `waja` is asked for the agent that was loaded last.
    pub fn asks_agent(&self) -> bool {
        self.calls.asks(Question::Agent)
    }

    /// Why that one was not told.
    pub fn no_agent(&self) -> Option<&str> {
        self.failed.why(Question::Agent)
    }

    pub fn skills(&self) -> &[SkillItem] {
        &self.lasting.skills
    }

    pub fn asks_skills(&self) -> bool {
        self.calls.asks(Question::Skills)
    }

    /// One that is gone is not shown until the list is told again.
    pub(super) fn forget_skill(&mut self, name: &str) {
        self.lasting.skills.retain(|skill| skill.name != name);
    }

    /// Why the skills were not told.
    pub fn no_skills(&self) -> Option<&str> {
        self.failed.why(Question::Skills)
    }

    /// Why the agent of a chat keeps it from going on. Nothing is said before the agents are told, nor
    /// while one that the list does not have is asked for once more.
    pub(super) fn agent_closes(&self, chat: &Chat) -> Option<Closed> {
        let id = chat.agent.as_deref()?;
        if self.orders_agent(id, &AgentOrder::Delete) {
            return Some(Closed::AgentGone); // so that no program begins meanwhile
        }
        match self.agent(id) {
            None => (self.lasting.missed.get(id) == Some(&true)).then_some(Closed::AgentGone),
            Some(agent) => agent.broken.is_some().then_some(Closed::AgentBroken),
        }
    }

    /// The agent that `query agent` asks for.
    pub(super) fn loaded_agent(&self) -> &str {
        &self.lasting.loaded
    }

    pub(super) fn load_agent(&mut self, id: String, way: &mut Way) {
        if self.lasting.loaded != id {
            self.lasting.unseen.clear();
        }
        self.lasting.loaded = id;
        self.ask(Question::Agent, way);
        self.ask(Question::Skills, way);
    }

    pub(super) fn save_agent(&mut self, id: Option<String>, save: AgentSave, way: &mut Way) {
        if self.saving_agent() {
            return; // a new one would be made twice
        }
        self.lasting.refusal.take_if(|old| old.what.is_none());
        let asked = Asked::SaveAgent { id: id.clone() };
        self.call_anywhere(Call::SaveAgent { id, save }, asked, way);
    }

    pub(super) fn order_agent(&mut self, id: String, what: AgentOrder, way: &mut Way) {
        let again = |old: &mut Refusal| old.agent.as_ref() == Some(&id) && old.what.as_ref() == Some(&what);
        self.lasting.refusal.take_if(again);
        if matches!(what, AgentOrder::Delete) {
            self.delete_agent(id, way);
        } else {
            self.call_agent(id, what, way);
        }
    }

    fn call_agent(&mut self, id: String, what: AgentOrder, way: &mut Way) {
        let asked = Asked::Agent {
            id: id.clone(),
            what: what.clone(),
        };
        self.call_anywhere(Call::Agent { id, what }, asked, way);
    }

    /// `waja` does not delete an agent while one of its chats is open, so their programs end first.
    fn delete_agent(&mut self, id: String, way: &mut Way) {
        if self.lasting.deleting.is_some() || self.orders_agent(&id, &AgentOrder::Delete) {
            return;
        }
        if self.agent_works(&id) {
            self.lasting.refusal = Some(Refusal {
                agent: Some(id),
                what: Some(AgentOrder::Delete),
                why: "หยุดงานของเอเจนต์นี้ก่อนลบ".into(),
            });
            return;
        }
        // whoever runs its rooms holds its chats there, and closes a room as a whole
        if self.rooms_of_agent_work(&id) {
            self.lasting.refusal = Some(Refusal {
                agent: Some(id),
                what: Some(AgentOrder::Delete),
                why: "หยุดงานในห้องของเอเจนต์นี้ก่อนลบ".into(),
            });
            return;
        }
        let own = |chat: &Chat| chat.agent.as_deref() == Some(id.as_str());
        for chat in self.chats.iter_mut().filter(|chat| own(chat)) {
            chat.close(Then::Nothing, way);
        }
        self.close_rooms_of(&id, way);
        self.lasting.deleting = Some(id);
    }

    /// One of the rooms that had to be closed for that is not.
    pub(super) fn keeps_agent(&mut self, why: String) {
        if let Some(id) = self.lasting.deleting.take() {
            self.lasting.refusal = Some(Refusal {
                agent: Some(id),
                what: Some(AgentOrder::Delete),
                why,
            });
        }
    }

    /// Makes a chat whose agent is gone or broken one of Waja. A broken one may still have a program,
    /// which holds the chat.
    pub(super) fn release(&mut self, id: String, way: &mut Way) {
        if self.lasting.releasing.is_some() || self.calls.releases(&id) || self.deletes(&id) || self.moving(&id) {
            return;
        }
        self.list_note = None;
        let slot = self.slot_of(&id);
        if let Some(chat) = slot.and_then(|slot| self.chat_mut(slot)) {
            chat.turns_to(way.now);
            if chat.works() {
                let why = "รอให้งานในแชทจบก่อนเลิกใช้เอเจนต์";
                chat.note = Some(why.into());
                return;
            }
            chat.close(Then::Nothing, way);
        }
        self.lasting.releasing = Some(id);
    }

    /// Makes a chat that `waja` knows nothing of one of Waja, when its agent is gone or broken. All that was
    /// typed for it stays.
    pub(super) fn leave_agent(&mut self, slot: Slot, way: &Way) {
        let shut = |chat: &Chat| chat.id.is_none() && self.agent_closes(chat).is_some();
        if !self.chat(slot).is_some_and(shut) {
            return;
        }
        let Some(chat) = self.chat_mut(slot) else { return };
        chat.turns_to(way.now);
        if chat.has_program() {
            chat.note = Some("รอให้งานในแชทจบก่อนเลิกใช้เอเจนต์".into()); // it was begun with the agent
        } else {
            chat.agent = None;
        }
    }

    /// Asks for the list once more when it does not have the agent of a chat. Whatever comes of that, one
    /// that is not in it then is gone.
    fn seek_agents(&mut self, way: &mut Way) {
        let Some(list) = &self.lasting.list else { return };
        let there = |id: &String| list.iter().any(|agent| agent.id == *id);
        let missed = &mut self.lasting.missed;
        missed.retain(|id, _| !there(id));
        if !self.calls.asks(Question::Agents) {
            missed.values_mut().for_each(|gone| *gone = true);
        }
        let own = self.chats.iter().filter_map(|chat| chat.agent.as_ref());
        let new: Vec<String> = own
            .filter(|id| !there(id) && !missed.contains_key(*id))
            .cloned()
            .collect();
        if !new.is_empty() {
            missed.extend(new.into_iter().map(|id| (id, false)));
            self.ask(Question::Agents, way);
        }
    }

    /// Asks for the agents that were missed, and calls what waited for programs to end.
    pub(super) fn advance_agents(&mut self, way: &mut Way) {
        self.seek_agents(way);
        if let Some(id) = self.lasting.deleting.take() {
            let held = |chat: &Chat| chat.agent.as_deref() == Some(id.as_str()) && chat.has_program();
            if self.chats.iter().any(held) || self.closes_rooms() {
                self.lasting.deleting = Some(id);
            } else {
                self.call_agent(id, AgentOrder::Delete, way);
            }
        }
        if let Some(id) = self.lasting.releasing.take() {
            let held = |chat: &Chat| chat.id.as_deref() == Some(id.as_str()) && chat.has_program();
            if self.chats.iter().any(held) {
                self.lasting.releasing = Some(id);
            } else {
                let what = Call::Release { chat: id.clone() };
                self.call_anywhere(what, Asked::Release { chat: id }, way);
            }
        }
    }

    /// The answer of `agent save` is the agent. What failed may have changed something all the same.
    pub(super) fn agent_saved(&mut self, form: Option<String>, result: Result<String, String>, way: &mut Way) {
        let refusal = |why| Refusal {
            agent: form,
            what: None,
            why,
        };
        match result.and_then(|text| read(&text)) {
            Ok(Query::Agent(detail)) => {
                let id = detail.item.id.clone();
                if self.lasting.loaded == id {
                    self.calls.forget(Question::Agent); // an answer still to come is older
                }
                if let Some(list) = &mut self.lasting.list
                    && !list.iter().any(|agent| agent.id == id)
                {
                    list.push(detail.item.clone()); // so that its page can be shown at once
                }
                self.lasting.saved = Some(id);
                self.knows_agent(*detail);
            }
            Ok(_) => self.lasting.refusal = Some(refusal(words::WAJA_NOT_UNDERSTOOD.into())),
            Err(why) => self.lasting.refusal = Some(refusal(why)),
        }
        self.ask(Question::Agents, way);
    }

    /// Keeps all that was told of an agent, which is at least as new as what the list has of it.
    fn knows_agent(&mut self, detail: AgentDetail) {
        let mut list = self.lasting.list.iter_mut().flatten();
        if let Some(agent) = list.find(|agent| agent.id == detail.item.id) {
            agent.clone_from(&detail.item);
        }
        self.lasting.details.insert(detail.item.id.clone(), detail);
    }

    /// What was done to the agent that is loaded can be seen now, or it cannot be read.
    pub(super) fn agent_is_told(&mut self) {
        self.lasting.unseen.clear();
    }

    pub(super) fn agent_ordered(
        &mut self,
        id: String,
        what: AgentOrder,
        result: Result<String, String>,
        way: &mut Way,
    ) {
        let result = result.and_then(|text| done(&text));
        let worked = result.is_ok();
        let deleted = worked && matches!(what, AgentOrder::Delete);
        if let Err(why) = result {
            self.lasting.refusal = Some(Refusal {
                agent: Some(id.clone()),
                what: Some(what.clone()),
                why,
            });
        }
        if deleted {
            self.lasting.details.remove(&id);
            if let Some(list) = &mut self.lasting.list {
                list.retain(|agent| agent.id != id);
            }
            self.lasting.missed.insert(id.clone(), true);
            self.schedules_end(|plan| plan.agent.as_ref() == Some(&id), way);
        }
        self.ask(Question::Agents, way);
        let deletes = matches!(what, AgentOrder::Delete);
        if deleted {
            self.ask(Question::Chats, way);
        } else if self.lasting.loaded == id {
            self.lasting.unseen.extend(worked.then_some(what));
            self.ask(Question::Agent, way); // what was read of it may be old now
        }
        if deletes {
            self.rooms_changed(way); // it is in none any more, or those that were closed for it stay
        }
    }

    pub(super) fn released(&mut self, id: String, result: Result<String, String>, way: &mut Way) {
        match result.and_then(|text| done(&text)) {
            Ok(()) => {
                if let Some(item) = self.list.iter_mut().find(|item| item.id == id) {
                    item.agent = None;
                }
                if let Some(chat) = self.slot_of(&id).and_then(|slot| self.chat_mut(slot)) {
                    chat.agent = None;
                }
                self.schedules_end(|plan| plan.chat == id, way);
                self.ask(Question::Agents, way);
                self.ask(Question::Chats, way);
            }
            Err(why) => {
                let slot = self.slot_of(&id);
                self.tell(slot, why);
                self.ask(Question::Agents, way); // it may be there after all
            }
        }
    }

    /// Takes in what `waja` told of the agents.
    pub(super) fn learn_agents(&mut self, question: Question, answer: Query) -> Result<(), String> {
        match (question, answer) {
            (Question::Agents, Query::Agents(list)) => {
                self.lasting.list = Some(list);
                self.name_members();
            }
            (Question::Agent, Query::Agent(detail)) => self.knows_agent(*detail),
            (Question::Skills, Query::Skills(skills)) => self.lasting.skills = skills,
            _ => return Err(words::WAJA_NOT_UNDERSTOOD.into()),
        }
        Ok(())
    }
}
