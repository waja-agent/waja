//! The lasting agents as the app knows them, and what the user does with them.

use std::collections::BTreeMap;

use waja_protocol::{AgentDetail, AgentItem, AgentSave, Query, SkillItem};

use super::commands::{Asked, Question, done, read};
use super::{Closed, Shell};
use crate::chat::Chat;
use crate::event::Way;
use crate::port::{AgentOrder, Call};
use crate::program::Then;
use crate::words;

/// What `waja` has told of the agents, and what waits to be done with them.
#[derive(Debug, Default)]
pub(super) struct Lasting {
    /// `None` until it was told once. A later question that fails leaves it.
    list: Option<Vec<AgentItem>>,
    details: BTreeMap<String, AgentDetail>,
    /// The agent that was loaded last.
    loaded: String,
    skills: Vec<SkillItem>,
    /// Why the last command did not do.
    note: Option<String>,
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

    pub fn saving_agent(&self) -> bool {
        self.calls.saves_agent()
    }

    /// Why the last command for the agents did not do, or why they are not told.
    pub fn agent_note(&self) -> Option<&str> {
        let questions = [Question::Agents, Question::Agent, Question::Skills];
        let note = self.lasting.note.as_deref();
        note.or_else(|| questions.iter().find_map(|question| self.failed.why(*question)))
    }

    pub fn skills(&self) -> &[SkillItem] {
        &self.lasting.skills
    }

    /// Why the agent of a chat keeps it from going on. Nothing is said before the agents are told.
    pub(super) fn agent_closes(&self, chat: &Chat) -> Option<Closed> {
        let id = chat.agent.as_deref()?;
        if self.lasting.deleting.as_deref() == Some(id) || self.calls.deletes_agent(id) {
            return Some(Closed::AgentGone); // so that no program begins meanwhile
        }
        self.lasting.list.as_ref()?;
        match self.agent(id) {
            None => Some(Closed::AgentGone),
            Some(agent) => agent.broken.is_some().then_some(Closed::AgentBroken),
        }
    }

    /// The agent that `query agent` asks for.
    pub(super) fn loaded_agent(&self) -> &str {
        &self.lasting.loaded
    }

    pub(super) fn load_agent(&mut self, id: String, way: &mut Way) {
        self.lasting.loaded = id;
        self.ask(Question::Agent, way);
        self.ask(Question::Skills, way);
    }

    pub(super) fn save_agent(&mut self, id: Option<String>, save: AgentSave, way: &mut Way) {
        if self.saving_agent() {
            return; // a new one would be made twice
        }
        self.lasting.note = None;
        self.call_anywhere(Call::SaveAgent { id, save }, Asked::SaveAgent, way);
    }

    pub(super) fn order_agent(&mut self, id: String, what: AgentOrder, way: &mut Way) {
        self.lasting.note = None;
        if matches!(what, AgentOrder::Delete) {
            self.delete_agent(id, way);
        } else {
            self.call_agent(id, what, way);
        }
    }

    fn call_agent(&mut self, id: String, what: AgentOrder, way: &mut Way) {
        let asked = Asked::Agent {
            id: id.clone(),
            delete: matches!(what, AgentOrder::Delete),
        };
        self.call_anywhere(Call::Agent { id, what }, asked, way);
    }

    /// `waja` does not delete an agent while one of its chats is open, so their programs end first.
    fn delete_agent(&mut self, id: String, way: &mut Way) {
        if self.lasting.deleting.is_some() || self.calls.deletes_agent(&id) {
            return;
        }
        let own = |chat: &Chat| chat.agent.as_deref() == Some(id.as_str());
        if self.chats.iter().any(|chat| own(chat) && chat.works()) {
            let why = self.settings.language.text("หยุดงานของเอเจนต์นี้ก่อนลบ");
            self.lasting.note = Some(why.into());
            return;
        }
        for chat in self.chats.iter_mut().filter(|chat| own(chat)) {
            chat.close(Then::Nothing, way);
        }
        self.lasting.deleting = Some(id);
    }

    /// Makes a chat whose agent is gone or broken one of Waja. A broken one may still have a program,
    /// which holds the chat.
    pub(super) fn release(&mut self, id: String, way: &mut Way) {
        if self.lasting.releasing.is_some() || self.calls.releases(&id) || self.calls.deletes(&id) || self.moving(&id) {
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

    /// Calls what waited for programs to end.
    pub(super) fn advance_agents(&mut self, way: &mut Way) {
        if let Some(id) = self.lasting.deleting.take() {
            let held = |chat: &Chat| chat.agent.as_deref() == Some(id.as_str()) && chat.has_program();
            if self.chats.iter().any(held) {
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
    pub(super) fn agent_saved(&mut self, result: Result<String, String>, way: &mut Way) {
        match result.and_then(|text| read(&text)) {
            Ok(Query::Agent(detail)) => {
                let id = detail.item.id.clone();
                if self.lasting.loaded == id {
                    self.calls.forget(Question::Agent); // an answer still to come is older
                }
                self.lasting.details.insert(id, *detail);
            }
            Ok(_) => self.lasting.note = Some(words::WAJA_NOT_UNDERSTOOD.into()),
            Err(why) => self.lasting.note = Some(why),
        }
        self.ask(Question::Agents, way);
    }

    pub(super) fn agent_ordered(&mut self, id: String, delete: bool, result: Result<String, String>, way: &mut Way) {
        let result = result.and_then(|text| done(&text));
        let deleted = delete && result.is_ok();
        if let Err(why) = result {
            self.lasting.note = Some(why);
        }
        if deleted {
            self.lasting.details.remove(&id);
            if let Some(list) = &mut self.lasting.list {
                list.retain(|agent| agent.id != id);
            }
        }
        self.ask(Question::Agents, way);
        if deleted {
            self.ask(Question::Chats, way);
        } else if self.lasting.loaded == id {
            self.ask(Question::Agent, way); // what was read of it may be old now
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
            (Question::Agents, Query::Agents(list)) => self.lasting.list = Some(list),
            (Question::Agent, Query::Agent(detail)) => {
                self.lasting.details.insert(detail.item.id.clone(), *detail);
            }
            (Question::Skills, Query::Skills(skills)) => self.lasting.skills = skills,
            _ => return Err(words::WAJA_NOT_UNDERSTOOD.into()),
        }
        Ok(())
    }
}
