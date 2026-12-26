//! The chats that the keeper holds, which the app takes over: all that work when it comes, and those that
//! begin by themselves while it is there.

use waja_protocol::ChatItem;
use waja_protocol::keeper::Held;

use super::commands::Question;
use super::rooms::is_apart;
use super::{Quit, Shell};
use crate::chat::{Chat, From};
use crate::event::{Effect, Way};
use crate::port::{Tie, Tied};
use crate::program::Then;

/// Who holds a chat, as `waja` calls the keeper.
const KEEPER: &str = "keeper";

impl Shell {
    /// Whether the work goes on when the app is gone.
    pub fn tie(&self) -> Tie {
        self.tie
    }

    /// Whether this build has a keeper at all, also when there is none now.
    pub fn was_tied(&self) -> bool {
        self.was_tied
    }

    pub(super) fn tied(&mut self, tied: Tied, way: &mut Way) {
        // without a keeper it is told only of the chats of the rooms
        self.was_tied |= !self.scheduled.no_keeper;
        let changed = std::mem::replace(&mut self.tie, tied.tie) != tied.tie;
        let mut held = tied.held;
        held.retain(|held| held.number.is_none() && !self.chats.iter().any(|chat| chat.is_held_as(held.key)));
        let unknown = |held: &Held| {
            let listed = |id: &String| self.list.iter().any(|item| item.id == *id);
            !is_apart(held) && held.chat.as_ref().is_some_and(|id| !listed(id))
        };
        if changed || held.iter().any(unknown) {
            self.ask(Question::Chats, way);
        }
        self.others = held;
    }

    /// Takes over what the keeper holds, as soon as the app has no program of its own for it.
    pub(super) fn join(&mut self, way: &mut Way) {
        if self.quit != Quit::No {
            return;
        }
        let distrusted = self.distrusted.clone();
        for held in std::mem::take(&mut self.others) {
            let slot = held.chat.as_deref().and_then(|id| self.slot_of(id));
            let known = slot.and_then(|slot| self.chat(slot));
            let changes = |id: &str| self.moving(id) || self.calls.deletes(id) || self.calls.renames(id);
            if known.is_some_and(Chat::has_program) || held.chat.as_deref().is_some_and(changes) {
                self.others.push(held);
                continue;
            }
            way.next = way.next.max(held.last_id.saturating_add(1));
            let slot = slot.unwrap_or_else(|| {
                let (slot, cwd) = (way.number(), held.cwd.clone());
                self.chats.push(match &held.chat {
                    Some(id) => {
                        let item = self.list.iter().find(|item| item.id == *id);
                        let title = item.map(|item| item.title.clone()).unwrap_or_default();
                        Chat::saved(slot, id.clone(), title, cwd, way.now)
                    }
                    None => Chat::new(slot, From::Window, cwd, way.now),
                });
                slot
            });
            if let Some(item) = self.list.iter_mut().find(|item| Some(&item.id) == held.chat.as_ref()) {
                item.open = false; // it is one of the app from now on
            }
            if let Some(id) = &held.chat {
                self.thread_is_held(id);
            }
            let Some(chat) = self.chat_mut(slot) else { continue };
            chat.join(held, way);
            if distrusted.iter().any(|folder| chat.is_within(folder)) {
                chat.outdate(true);
            }
            if chat.asks_for_its_beginning() {
                self.ask(Question::Past(slot), way);
            }
        }
        self.name_members();
        self.chats.iter_mut().for_each(|chat| chat.attach(way));
    }

    /// A chat that the keeper holds is not open somewhere else. The app hears of it, or may have it.
    pub(super) fn is_free(&self, item: &ChatItem) -> bool {
        self.tie == Tie::Kept && item.holder.as_deref() == Some(KEEPER)
    }

    /// Quits and leaves the chats to the keeper, once all that the user has sent is there.
    pub(super) fn leave(&mut self, way: &mut Way) {
        if self.tie != Tie::Kept {
            return self.close_all(way);
        }
        self.quit = Quit::Leaving;
        self.stop_connects(way);
        self.wanted = None;
    }

    /// Quits, and nothing goes on. The keeper ends the chats, as it also knows those that are not here and
    /// what runs in the terminals.
    pub(super) fn close_all(&mut self, way: &mut Way) {
        self.quit = Quit::Closing;
        self.stop_connects(way);
        self.wanted = None;
        let kept = self.tie == Tie::Kept;
        if !kept {
            self.chats.retain(|chat| !chat.is_apart()); // they end with whoever runs the rooms
        }
        for chat in &mut self.chats {
            if kept {
                chat.leaves_it_there();
            }
            chat.close(Then::Nothing, way);
        }
        if kept {
            way.effects.retain(|effect| !matches!(effect, Effect::Close { .. }));
            way.effects.push(Effect::StopAll);
        }
    }
}
