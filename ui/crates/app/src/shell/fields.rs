//! What the user types, and where it goes. The island has one field of its own; the window has one
//! for each chat, and one for the chat that is not there yet.

use super::Shell;
use super::commands::Question;
use crate::chat::{Chat, From, Slot};
use crate::event::Way;

/// A field that the user types in.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Field {
    Island,
    Chat(Slot),
    /// The one of a chat that is not there yet, in the window.
    New,
}

impl Shell {
    pub fn composer(&self) -> &waja_protocol::Compose {
        self.shown
            .and_then(|id| self.chat(id))
            .map_or(&self.compose, |c| &c.compose)
    }

    fn empty_field(&self, field: Field) -> bool {
        self.text(field).trim().is_empty()
            && match field {
                Field::Island => true,
                Field::Chat(slot) => self.chat(slot).is_none_or(|c| c.compose.files.is_empty()),
                Field::New => self.compose.files.is_empty(),
            }
    }

    pub fn can_send_voice(&self, slot: Option<Slot>) -> bool {
        self.ready_for_request(slot)
    }

    pub(super) fn ready_for_request(&self, slot: Option<Slot>) -> bool {
        !self.ends()
            && self.setup.is_some()
            && self.missing().is_none()
            && slot.is_none_or(|id| self.writable(id) && self.chat(id).is_some_and(|chat| chat.asks.is_empty()))
    }

    /// The model that answers when none is picked: the one of the chat's agent, or else of the setup.
    pub(crate) fn usual_model(&self, slot: Option<Slot>) -> Option<&str> {
        let agent = slot.and_then(|slot| self.agent(self.chat(slot)?.agent.as_deref()?));
        let own = agent.map(|agent| agent.settings.model.id.as_str());
        let usual = own.filter(|id| !id.is_empty()).or_else(|| Some(&self.setup()?.model))?;
        Some(usual).filter(|id| !id.is_empty())
    }

    /// The model of a draft as `provider/model`, for what is kept of it. An agent has settings of its own.
    fn kept_model(&self, slot: Option<Slot>) -> Option<String> {
        let chat = slot.and_then(|slot| self.chat(slot));
        if chat.is_some_and(|chat| chat.agent.is_some()) {
            return None;
        }
        let compose = chat.map_or(&self.compose, |chat| &chat.compose);
        let model = compose.inference.model.as_deref().or_else(|| self.usual_model(slot))?;
        Some(format!("{}/{model}", self.setup()?.provider))
    }

    /// How hard the model of a draft thinks when nothing is chosen there: as it was last chosen for the model.
    pub(crate) fn kept_effort(&self, slot: Option<Slot>) -> Option<&str> {
        self.settings.efforts.get(&self.kept_model(slot)?).map(String::as_str)
    }

    pub(super) fn set_effort(&mut self, slot: Option<Slot>, effort: Option<String>) {
        if let Some(model) = self.kept_model(slot) {
            match &effort {
                Some(effort) => self.settings.efforts.insert(model, effort.clone()),
                None => self.settings.efforts.remove(&model),
            };
        }
        match slot {
            Some(slot) => {
                if let Some(chat) = self.chat_mut(slot) {
                    chat.compose.inference.effort = effort;
                }
            }
            None => self.compose.inference.effort = effort,
        }
    }

    pub(super) fn context_window(&self, slot: Slot, from: From) -> Option<u64> {
        let setup = self.setup()?;
        let model = match from {
            From::Window => {
                let picked = self.chat(slot)?.compose.inference.model.as_deref();
                picked.or_else(|| self.usual_model(Some(slot)))?
            }
            From::Island => &setup.model,
        };
        self.windows.get(model).copied()
    }

    pub(super) fn reviewed(
        &mut self,
        slot: Option<Slot>,
        text: String,
        hints: Vec<waja_protocol::Hint>,
        way: &mut Way,
    ) {
        let slot = match slot {
            Some(id) => {
                self.show(id, way);
                id
            }
            None => {
                self.new_chat(From::Window, None, None, way);
                let Some(id) = self.shown else { return };
                id
            }
        };
        let limit = self.context_window(slot, From::Window);
        let effort = self.kept_effort(Some(slot)).map(String::from);
        if let Some(chat) = self.chat_mut(slot) {
            chat.from = From::Window;
            chat.say_with(text, Some(hints), limit, effort, way);
        }
    }

    fn text(&self, field: Field) -> &str {
        match field {
            Field::Island => &self.island_draft,
            Field::Chat(slot) => self.draft(Some(slot)),
            Field::New => &self.draft,
        }
    }

    fn text_mut(&mut self, field: Field) -> Option<&mut String> {
        match field {
            Field::Island => Some(&mut self.island_draft),
            Field::Chat(slot) => self.chat_mut(slot).map(|chat| &mut chat.draft),
            Field::New => Some(&mut self.draft),
        }
    }

    pub(super) fn types(&mut self, field: Field, text: String, way: &mut Way) {
        let goes = matches!(field, Field::Chat(slot) if self.is_being_deleted(slot));
        if goes || self.text(field) == text {
            return;
        }
        self.held.retain(|held| *held != field); // this is not what the user sent
        let chat = match field {
            Field::Island => {
                if self.island_draft.trim().is_empty() {
                    self.island = self.island_chat(way.now); // the text stays with this one
                }
                self.island
            }
            Field::Chat(slot) => Some(slot),
            Field::New => None,
        };
        if let Some(chat) = chat.and_then(|slot| self.chat_mut(slot)) {
            chat.touch(way.now);
        }
        if let Some(old) = self.text_mut(field) {
            *old = text;
        }
    }

    pub(super) fn send(&mut self, from: From, way: &mut Way) {
        let field = match (from, self.shown) {
            (From::Island, _) => Field::Island,
            (From::Window, Some(slot)) => Field::Chat(slot),
            (From::Window, None) => Field::New,
        };
        self.send_from(field, way);
    }

    pub(super) fn send_from(&mut self, field: Field, way: &mut Way) {
        if self.empty_field(field) || self.held.contains(&field) {
            return;
        }
        // as long as nobody has confirmed the folder, a chat could not even start
        let unknown = self.setup.is_none() && (self.told || !self.settings.made);
        if self.missing().is_some() || unknown {
            self.held.push(field); // it may have changed since
            self.ask(Question::Setup, way);
        } else {
            self.send_text(field, way);
        }
    }

    /// Sends what stands in a field, unless the chat it belongs to takes nothing now.
    pub(super) fn send_text(&mut self, field: Field, way: &mut Way) {
        let (from, to) = match field {
            Field::Island => (From::Island, self.island_chat(way.now)),
            Field::Chat(slot) => (From::Window, Some(slot)),
            Field::New => (From::Window, None),
        };
        if self.empty_field(field) || to.is_some_and(|slot| !self.writable(slot)) {
            return;
        }
        let text = self.text_mut(field).map(std::mem::take).unwrap_or_default();
        let slot = to.unwrap_or_else(|| self.begin(from, None, None, true, way));
        if field == Field::New {
            let options = std::mem::take(&mut self.compose);
            if let Some(chat) = self.chat_mut(slot) {
                chat.compose = options;
            }
        }
        let limit = self.context_window(slot, from);
        let effort = self.kept_effort(Some(slot)).map(String::from);
        if let Some(chat) = self.chat_mut(slot) {
            chat.from = from;
            chat.say_with(text, None, limit, effort, way);
        }
    }

    /// Makes a chat for a place. An empty one that was begun there for the same agent is taken again.
    fn begin(
        &mut self,
        from: From,
        cwd: Option<String>,
        agent: Option<String>,
        reuse_draft: bool,
        way: &mut Way,
    ) -> Slot {
        let cwd = cwd.unwrap_or_else(|| self.settings.folder.clone());
        let shown = self.shown;
        let empty = |chat: &&mut Chat| {
            chat.is_blank()
                && chat.from == from
                && chat.agent == agent
                && chat.compose.files.is_empty()
                && (chat.draft.trim().is_empty() || (reuse_draft && Some(chat.slot) == shown))
        };
        let slot = if let Some(chat) = self.chats.iter_mut().find(empty) {
            chat.touch(way.now);
            chat.move_to(cwd);
            chat.slot
        } else {
            let slot = way.number();
            let mut chat = Chat::new(slot, from, cwd, way.now);
            chat.agent = agent;
            self.chats.push(chat);
            slot
        };
        match from {
            From::Island => self.island = Some(slot),
            From::Window => self.show(slot, way),
        }
        slot
    }

    pub(super) fn new_project_chat(&mut self, cwd: String, way: &mut Way) {
        // The initial composer has no slot yet. Keep its draft reachable in
        // the default project when the user starts a separate conversation.
        if !self.empty_field(Field::New) {
            let mut draft = Chat::new(way.number(), From::Window, self.settings.folder.clone(), way.now);
            draft.draft = std::mem::take(&mut self.draft);
            draft.compose = std::mem::take(&mut self.compose);
            self.chats.push(draft);
        }
        self.begin(From::Window, Some(cwd), None, false, way);
    }

    /// Begins a chat for the user to type in. What was typed for a chat that is not there yet goes
    /// with it; what stands in the island goes there by itself.
    pub(super) fn new_chat(&mut self, from: From, cwd: Option<String>, agent: Option<String>, way: &mut Way) {
        let slot = self.begin(from, cwd, agent, true, way);
        if from == From::Window && self.draft(Some(slot)).trim().is_empty() {
            let typed = std::mem::take(&mut self.draft);
            let options = std::mem::take(&mut self.compose);
            if let Some(chat) = self.chat_mut(slot) {
                chat.draft = typed;
                if options != Default::default() {
                    chat.compose = options;
                }
            }
        }
    }
}
