//! The buttons that copy something. A tick stands in place of the picture for a moment after a press, so
//! that it shows that it worked. Each button has its own.
//!
//! Adapted from the copy buttons of opencode's desktop app (MIT, Copyright (c) 2026 Anomaly).

use std::collections::BTreeMap;

use rune::{El, Spring, SpringPair, Transition, Tx, row};

use super::parts::icons;
use super::window::Screen;
use crate::look::{Ground, radius};
use crate::shell::Action;
use crate::words;

/// How long the tick stays, in seconds.
const SHOWN: f64 = 2.0;
/// How long it grows, and from how much of its size.
const GROWS: f32 = 0.15;
const FROM: f32 = 0.7;
/// How large the picture is.
const PICTURE: f32 = 14.0;

/// The buttons with a tick by their keys, and until when each has it.
#[derive(Default)]
pub(super) struct Copied(BTreeMap<String, f64>);

impl Copied {
    pub fn has(&self, key: &str) -> bool {
        self.0.contains_key(key)
    }

    fn mark(&mut self, key: &str, tx: &mut Tx) {
        let until = tx.clock() + SHOWN;
        self.0.insert(key.into(), until);
        tx.wake_at(until);
    }

    /// Takes the ticks away whose time is over. Whether there was one.
    pub fn poll(&mut self, tx: &mut Tx) -> bool {
        let (now, before) = (tx.clock(), self.0.len());
        self.0.retain(|_, until| *until > now + 1e-9);
        if let Some(next) = self.0.values().copied().reduce(f64::min) {
            tx.wake_at(next);
        }
        self.0.len() != before
    }
}

/// How a button that copies looks: how large it is, and how round.
#[derive(Clone, Copy)]
pub(super) enum Size {
    /// In a line below a message.
    Small,
    /// Over a command or its output.
    Large,
}

/// `name` tells what it copies, and `key` is its own. `done` tells that it has just been pressed.
pub(super) fn button(
    on: &Ground,
    key: &str,
    name: &'static str,
    done: bool,
    size: Size,
    what: impl Fn() -> String + 'static,
) -> El {
    let name = if done { on.lang.text(words::WAS_COPIED) } else { name };
    let (size, round) = match size {
        Size::Small => (20.0, radius::SMALL),
        Size::Large => (24.0, radius::CONTROL),
    };
    let picture = if done {
        let grows = Transition::scale(FROM)
            .combined(Transition::opacity())
            .allow_small_scale();
        let grows = Transition::asymmetric(grows, Transition::none())
            .springs(SpringPair::new(Spring::new(GROWS, 0.0), Spring::NONE));
        rune::icon(&icons::DONE, PICTURE).key("tick").transition(grows)
    } else {
        rune::icon(&icons::COPY, PICTURE).key("copy")
    };
    let own = key.to_string();
    row()
        .key(key.to_string())
        .role("button")
        .label(name)
        .help(name)
        .help_above()
        .help_open(done)
        .focusable(true)
        .size(size, size)
        .center()
        .radius(round)
        .focus_ring(2.0, -2.0, on.focus())
        .hover(on.hover())
        .press(on.press())
        .on_press(move |s: &mut Screen, tx: &mut Tx| {
            s.act(Action::CopyText(what()), tx);
            s.copied.mark(&own, tx);
        })
        .child(picture.color(on.icon_mute()).a11y_hidden())
}
