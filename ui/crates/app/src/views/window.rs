//! The window, empty.

use rune::tok::{self, type_};
use rune::{AppSpec, Cx, El, col, text};

use crate::{State, words};

/// The size of the window when it opens.
pub const SIZE: (f32, f32) = (900.0, 700.0);

pub fn window(_: &State, cx: &mut Cx<State>) -> El {
    let t = tok::theme(cx.system_dark());
    col().key("window").w_full().h_full().center().fill(t.bg).child(
        text(words::EMPTY)
            .key("empty")
            .label(words::EMPTY)
            .font(type_::BODY)
            .color(t.text_secondary),
    )
}

/// The program of the window, for the desktop and the web to run.
pub fn spec() -> AppSpec<State> {
    AppSpec::new(words::TITLE, SIZE, State::default, window)
}
