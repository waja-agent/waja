//! The window: its state, and the states that have a picture.

use rune::{AppSpec, Cx, El, col, text};

use super::{parts, sheet};
use crate::look::{self, Looks};
use crate::shell::{Settings, Shell};
use crate::words;

/// The size of the window when it opens.
pub const SIZE: (f32, f32) = (900.0, 700.0);

/// What the window knows.
pub struct Screen {
    pub shell: Shell,
    /// `look.of(cx.system_dark())` is the one to draw with.
    pub look: Looks,
    /// Shows the parts that the screens are made of in place of the window. Only a picture does.
    pub parts: bool,
}

impl Default for Screen {
    /// Before the program that hosts it has told anything.
    fn default() -> Screen {
        let settings = Settings {
            folder: String::new(),
            every: false,
        };
        Screen {
            shell: Shell::new(settings, String::new()),
            look: Looks::default(),
            parts: false,
        }
    }
}

/// A state with a name, which is the one of its picture too.
pub type Scene = (&'static str, fn(&mut Screen));

/// The states that `ui/scripts/shots.sh` makes pictures of. Each begins with the state of a window
/// that has just opened and sets it up without a clock and without chance, so that a picture
/// changes only when the code does.
pub const SCENES: &[Scene] = &[("empty", |_| {}), ("parts", |s| s.parts = true)];

pub fn window(s: &Screen, cx: &mut Cx<Screen>) -> El {
    let look = s.look.of(cx.system_dark());
    look.window.begin(cx);
    let page = if s.parts { sheet::view(look) } else { empty(look) };
    col()
        .key("window")
        .w_full()
        .h_full()
        .fill(look.window.paper)
        .child(page)
}

fn empty(look: &look::Look) -> El {
    let on = &look.window;
    col()
        .w_full()
        .h_full()
        .center()
        .gap(16.0)
        .child(parts::mark(on, 44.0))
        .child(text(words::EMPTY).key("empty").font(look::TEXT).color(on.mute))
}

/// The program of the window, for the desktop and the web to run.
pub fn spec() -> AppSpec<Screen> {
    AppSpec {
        scenes: SCENES,
        fonts: look::FONTS,
        families: look::FAMILIES,
        ..AppSpec::new(words::TITLE, SIZE, Screen::default, window)
    }
}
