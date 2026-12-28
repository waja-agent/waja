//! Suggestions are optional drafts, scoped to the final answer that inspired them: the last one of a chat, or
//! what an agent has said to the user last in a room.
use std::collections::BTreeMap;

use rune::{Key, KeyEvent, Mods, Tx};
use waja_protocol::LineKind;

use super::window::Screen;
use crate::{
    chat::Slot,
    items::Item,
    shell::{Action, Page},
};

/// Where something is suggested.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Talk {
    Chat(Slot),
    /// By its id.
    Room(String),
}

/// A place, and the number of the answer there: that of the item in a chat, that of the line in a room.
type Turn = (Talk, u64);

/// What the model is told.
struct Said {
    cwd: String,
    user: String,
    answer: String,
}

#[derive(Default)]
pub(super) struct FollowUps {
    pending: Option<Turn>,
    entries: BTreeMap<Talk, (u64, Option<String>)>,
}

impl Screen {
    /// Only a complete, idle conversation with an empty composer is eligible.
    fn follow_up_turn(&self) -> Option<Turn> {
        if self.studio.page.is_some()
            || self.studio.composer.is_some()
            || self.studio.panes.full
            || self.lists
            || self.voice.open
            || self.voice.active()
            || self.image_preview.is_some()
        {
            return None;
        }
        match self.shell.page() {
            Page::Chat => self.chat_turn(),
            Page::Room => self.room_turn(),
            Page::Needs | Page::Setup => None,
        }
    }

    fn chat_turn(&self) -> Option<Turn> {
        let slot = self.shell.shown()?;
        if !self.shell.draft(Some(slot)).is_empty()
            || !self.shell.composer().files.is_empty()
            || !self.shell.can_compact(slot)
        {
            return None;
        }
        let chat = self.shell.chat(slot)?;
        if chat.choice.is_some() || super::chat::asks_for_trust(chat) {
            return None;
        }
        Some((Talk::Chat(slot), chat.items.number(chat.items.len().checked_sub(1)?)))
    }

    fn room_turn(&self) -> Option<Turn> {
        let room = self.shell.room(self.shell.open_room()?)?;
        let works = room.now.is_some_and(|now| !now.agents.is_empty());
        if works
            || !room.draft.is_empty()
            || room.sends
            || room.goes
            || room.unread
            || room.is_only_read()
            || self.room.covers()
        {
            return None;
        }
        let last = room.lines.last()?;
        let is_over = last.seq <= room.item.since || room.turns || room.compacts().is_some();
        let answers = last.from.is_some() && last.kind == LineKind::Reply && last.to.is_empty() && last.end.is_none();
        (answers && !is_over).then(|| (Talk::Room(room.item.id.clone()), last.seq))
    }

    /// What was said last there by both.
    fn said_last(&self, talk: &Talk) -> Option<Said> {
        let (cwd, user, answer) = match talk {
            Talk::Chat(slot) => {
                let chat = self.shell.chat(*slot)?;
                let Some(Item::Assistant { text, whole: true }) = chat.items.last() else {
                    return None;
                };
                let user = chat.items.iter().rev().find_map(|item| match item {
                    Item::User { text, .. } => Some(text.split("\n📎 ").next().unwrap_or(text)),
                    _ => None,
                })?;
                (&chat.cwd, user, text)
            }
            Talk::Room(id) => {
                let room = self.shell.room(id)?;
                let own = |line: &&waja_protocol::BoardLine| line.from.is_none() && line.thread.is_none();
                let user = room.lines.iter().rev().find(own)?;
                (&room.item.folder, user.text.as_str(), &room.lines.last()?.text)
            }
        };
        let from = answer.char_indices().rev().nth(6000 - 1).map_or(0, |(at, _)| at);
        let said = Said {
            cwd: cwd.clone(),
            user: user.chars().take(2000).collect(),
            answer: answer[from..].to_owned(),
        };
        (!said.user.trim().is_empty() && !said.answer.trim().is_empty()).then_some(said)
    }

    pub(super) fn request_follow_up(&mut self) {
        let shell = &self.shell;
        self.follow_ups.entries.retain(|talk, _| match talk {
            Talk::Chat(slot) => shell.chat(*slot).is_some(),
            Talk::Room(id) => shell.rooms().iter().any(|room| room.id == *id),
        });
        let Some((talk, number)) = self.follow_up_turn() else {
            return;
        };
        if self.follow_ups.pending.is_some() || self.follow_ups.entries.get(&talk).is_some_and(|(n, _)| *n == number) {
            return;
        }
        let said = self.said_last(&talk);
        if said.is_none() && matches!(talk, Talk::Chat(_)) {
            return; // the answer is not whole yet
        }
        self.follow_ups.entries.insert(talk.clone(), (number, None));
        if let (Some(said), Some(host)) = (said, &mut self.host)
            && host.follow_up(talk.clone(), number, &said.cwd, &said.user, &said.answer)
        {
            self.follow_ups.pending = Some((talk, number));
        }
    }

    pub fn follow_up_received(&mut self, talk: Talk, number: u64, suggestion: Option<String>) {
        let turn = (talk, number);
        if self.follow_ups.pending.as_ref() != Some(&turn) {
            return;
        }
        self.follow_ups.pending = None;
        if let Some((about, value)) = self.follow_ups.entries.get_mut(&turn.0)
            && *about == number
        {
            *value = suggestion.filter(|text| {
                !text.trim().is_empty() && text.chars().count() <= 240 && !text.contains(char::is_control)
            });
        }
    }

    /// For a picture: this is suggested there.
    pub(super) fn suggests(&mut self, talk: Talk, number: u64, text: String) {
        self.follow_ups.entries.insert(talk, (number, Some(text)));
    }

    pub(super) fn follow_up_text(&self) -> Option<&str> {
        let (talk, number) = self.follow_up_turn()?;
        let (turn, suggestion) = self.follow_ups.entries.get(&talk)?;
        (*turn == number).then_some(suggestion.as_deref()).flatten()
    }

    /// What a screen reader is told of a suggestion that stands in a field.
    pub(super) fn follow_up_keys(&self) -> &'static str {
        if self.shell.settings().language.english() {
            "Tab to accept the suggestion, Escape to dismiss"
        } else {
            "กด Tab เพื่อใช้คำแนะนำ หรือ Esc เพื่อซ่อน"
        }
    }

    fn dismiss_follow_up(&mut self) {
        if let Some((talk, number)) = self.follow_up_turn()
            && let Some((turn, text)) = self.follow_ups.entries.get_mut(&talk)
            && *turn == number
        {
            *text = None;
        }
    }

    fn accept_follow_up(&mut self, tx: &mut Tx) {
        let Some(text) = self.follow_up_text().map(str::to_owned) else {
            return;
        };
        self.dismiss_follow_up();
        if self.shell.page() == Page::Room {
            self.writes_in_room(&text, tx);
        } else {
            let slot = self.shell.shown();
            self.act(Action::Type { slot, text }, tx);
        }
        self.back_to_field(tx);
    }

    pub(super) fn follow_up_key(&mut self, event: &KeyEvent, tx: &mut Tx) -> bool {
        if event.mods != Mods::NONE || self.follow_up_text().is_none() {
            return false;
        }
        match event.key {
            Key::Tab => self.accept_follow_up(tx),
            Key::Escape => self.dismiss_follow_up(),
            _ => return false,
        }
        true
    }
}
