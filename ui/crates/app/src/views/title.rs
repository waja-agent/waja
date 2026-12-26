//! A chat that was begun here gets a short name from the model, once, while its first turn runs.
use std::collections::BTreeSet;

use rune::Tx;

use super::window::Screen;
use crate::{chat::Slot, items::Item, shell::Action};

/// The most characters of the first message that are sent to be named.
const SEEN: usize = 2000;

#[derive(Default)]
pub(super) struct Titles {
    /// The chats that need no name any more: they were asked for, or are older than their first message.
    done: BTreeSet<Slot>,
}

impl Screen {
    pub(super) fn request_titles(&mut self) {
        let mut wanted = vec![];
        for chat in self.shell.chats() {
            // before it has an id nothing can be named, and a chat that was only read keeps its name
            if chat.id.is_none() || chat.is_apart() || chat.turn.is_none() || self.titles.done.contains(&chat.slot) {
                continue;
            }
            let mut said = chat.items.iter().filter_map(|item| match item {
                // commands and pictures without a word say nothing about the chat
                Item::User { text, .. } if !text.starts_with('/') => {
                    let text = text.split("\n📎 ").next().unwrap_or(text);
                    (!text.trim().is_empty() && !text.starts_with("📎 ")).then_some(text)
                }
                _ => None,
            });
            let Some(first) = said.next() else { continue };
            self.titles.done.insert(chat.slot);
            if said.next().is_none() && chat.is_unnamed() {
                let first: String = first.chars().take(SEEN).collect();
                wanted.push((chat.slot, chat.cwd.clone(), first));
            }
        }
        let Some(host) = &mut self.host else { return };
        for (slot, cwd, first) in wanted {
            host.title(slot, &cwd, &first);
        }
    }

    /// The model has found a name. The shell keeps one that the user gave meanwhile.
    pub fn title_received(&mut self, slot: Slot, title: String, tx: &mut Tx) {
        self.act(Action::Title { slot, title }, tx);
    }
}
