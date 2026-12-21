//! Suggestions are optional drafts, scoped to the final assistant message that inspired them.
use std::collections::BTreeMap;

use rune::{El, Key, KeyEvent, Mods, Tx, el, row};

use super::{
    parts::{self, Kind, icons, lines, small},
    window::Screen,
};
use crate::{
    chat::Slot,
    items::Item,
    look::Ground,
    shell::{Action, Page},
};

type Turn = (Slot, u64);

#[derive(Default)]
pub(super) struct FollowUps {
    pending: Option<Turn>,
    entries: BTreeMap<Slot, (u64, Option<String>)>,
}

impl Screen {
    /// Only a complete, idle conversation with an empty composer is eligible.
    fn follow_up_turn(&self) -> Option<Turn> {
        let slot = self.shell.shown()?;
        if self.shell.page() != Page::Chat
            || self.studio.page.is_some()
            || self.studio.composer.is_some()
            || self.studio.panes.full
            || self.lists
            || self.voice.open
            || self.voice.active()
            || self.image_preview.is_some()
            || !self.shell.draft(Some(slot)).is_empty()
            || !self.shell.composer().files.is_empty()
            || !self.shell.can_compact(slot)
        {
            return None;
        }
        let chat = self.shell.chat(slot)?;
        if chat.choice.is_some() || super::chat::asks_for_trust(chat) {
            return None;
        }
        Some((slot, chat.items.number(chat.items.len().checked_sub(1)?)))
    }

    pub(super) fn request_follow_up(&mut self) {
        let shell = &self.shell;
        self.follow_ups.entries.retain(|slot, _| shell.chat(*slot).is_some());
        let Some((slot, number)) = self.follow_up_turn() else {
            return;
        };
        if self.follow_ups.pending.is_some() || self.follow_ups.entries.get(&slot).is_some_and(|(n, _)| *n == number) {
            return;
        }
        let Some(chat) = self.shell.chat(slot) else { return };
        let Some(Item::Assistant {
            text: answer,
            whole: true,
        }) = chat.items.last()
        else {
            return;
        };
        let Some(user) = chat.items.iter().rev().find_map(|item| match item {
            Item::User { text, .. } => Some(text.split("\n📎 ").next().unwrap_or(text)),
            _ => None,
        }) else {
            return;
        };
        let user: String = user.chars().take(2000).collect();
        let answer: String = answer
            .chars()
            .rev()
            .take(6000)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        self.follow_ups.entries.insert(slot, (number, None));
        if !user.trim().is_empty()
            && !answer.trim().is_empty()
            && self
                .host
                .as_mut()
                .is_some_and(|host| host.follow_up(slot, number, &chat.cwd, &user, &answer))
        {
            self.follow_ups.pending = Some((slot, number));
        }
    }

    pub fn follow_up_received(&mut self, slot: Slot, number: u64, suggestion: Option<String>) {
        if self.follow_ups.pending != Some((slot, number)) {
            return;
        }
        self.follow_ups.pending = None;
        if let Some((turn, value)) = self.follow_ups.entries.get_mut(&slot)
            && *turn == number
        {
            *value = suggestion.filter(|text| {
                !text.trim().is_empty() && text.chars().count() <= 240 && !text.contains(char::is_control)
            });
        }
    }

    fn follow_up_text(&self) -> Option<&str> {
        let (slot, number) = self.follow_up_turn()?;
        let (turn, suggestion) = self.follow_ups.entries.get(&slot)?;
        (*turn == number).then_some(suggestion.as_deref()).flatten()
    }

    fn dismiss_follow_up(&mut self) {
        if let Some((slot, number)) = self.follow_up_turn()
            && let Some((turn, text)) = self.follow_ups.entries.get_mut(&slot)
            && *turn == number
        {
            *text = None;
        }
    }

    fn accept_follow_up(&mut self, tx: &mut Tx) {
        if let Some(text) = self.follow_up_text().map(str::to_owned) {
            self.dismiss_follow_up();
            self.act(
                Action::Type {
                    slot: self.shell.shown(),
                    text,
                },
                tx,
            );
            self.back_to_field(tx);
        }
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

pub(super) fn view(s: &Screen, on: &Ground) -> Option<El> {
    let suggestion = s.follow_up_text()?;
    let label = if on.lang.english() {
        "Use suggested follow-up"
    } else {
        "ใช้คำถามต่อเนื่องที่แนะนำ"
    };
    Some(
        row()
            .key("follow-up-suggestion")
            .w_full()
            .gap(5.)
            .items_center()
            .radius(8.)
            .child(
                row()
                    .grow(1.)
                    .w(0.)
                    .gap(6.)
                    .items_center()
                    .padding(6.)
                    .role("button")
                    .label(label)
                    .description(suggestion.to_owned())
                    .focusable(true)
                    .tab_always(true)
                    .radius(8.)
                    .hover_fill(on.field)
                    .on_press(Screen::accept_follow_up)
                    .child(lines(suggestion, on.mute).grow(1.).w(0.).wrap_anywhere())
                    .child(
                        el().radius(4.)
                            .border(1., on.line)
                            .px(5.)
                            .py(2.)
                            .child(small("Tab", on.mute)),
                    ),
            )
            .child(
                parts::button(
                    on,
                    Kind::Plain,
                    if on.lang.english() {
                        "Dismiss suggestion"
                    } else {
                        "ซ่อนคำแนะนำ"
                    },
                )
                .small()
                .round(&icons::CLOSE)
                .on_press(Screen::dismiss_follow_up)
                .build(),
            ),
    )
}
