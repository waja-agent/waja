//! What stands in the window when the app cannot be used.

use rune::{Align, Cx, El, Tx, col, text};

use super::parts::{self, Kind};
use super::window::Screen;
use crate::look::{self, Ground};
use crate::words;

/// Why that is so.
#[derive(Clone, Debug, PartialEq)]
pub enum Unfit {
    /// Its files do not belong together, or one is missing. Only a new one helps.
    Files,
    /// `waja` did not start, for this reason. It may the next time.
    Start(String),
    /// That is tried now.
    Again,
}

impl Screen {
    fn tries_again(&mut self) {
        self.unfit = Some(Unfit::Again);
        if let Some(host) = &mut self.host {
            host.tries_again();
        }
    }
}

pub(super) fn page(unfit: &Unfit, on: &Ground, cx: &mut Cx<Screen>) -> El {
    let lang = on.lang;
    cx.press_on_return();
    let says = |words: &'static str| {
        let words = text(words).font(look::HEAD).color(on.ink).wrap();
        words.align(Align::Center)
    };
    let all = col().w_full().h_full().center().gap(16.0).padding(24.0);
    let all = all.child(parts::mark(on, 48.0));
    match unfit {
        Unfit::Files => all.child(says(lang.text(words::WAJA_BROKEN))),
        Unfit::Again => all.child(says(lang.text(words::STARTS))),
        Unfit::Start(why) => {
            let again = parts::button(on, Kind::First, lang.text(words::AGAIN))
                .on_press(|s: &mut Screen, _: &mut Tx| s.tries_again())
                .build()
                .key("try-again");
            let why = parts::lines(why, on.mute).align(Align::Center).max_lines(6);
            all.child(says(lang.text(words::WAJA_DOES_NOT_START)))
                .child(why)
                .child(again)
        }
    }
}
