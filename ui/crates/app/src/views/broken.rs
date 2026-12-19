//! What stands in the window when the files of the app do not belong together, so that nothing of it can
//! work.

use rune::{Align, El, col, text};

use super::parts;
use crate::look::{self, Ground};
use crate::words;

pub fn page(on: &Ground) -> El {
    let says = text(words::WAJA_BROKEN).font(look::HEAD).color(on.ink).wrap();
    let all = col().w_full().h_full().center().gap(16.0).padding(24.0);
    all.child(parts::mark(on, 48.0)).child(says.align(Align::Center))
}
