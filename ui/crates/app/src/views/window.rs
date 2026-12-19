//! The window: its state, and the states that have a picture.

use std::any::Any;

use rune::{AppSpec, Cx, El, Tx, col, text};

use super::island::{IslandScreen, Shown};
use super::{island_scenes, parts, sheet};
use crate::look::{self, Looks};
use crate::shell::{Event, Settings, Shell};
use crate::words;

/// The size of the window when it opens.
pub const SIZE: (f32, f32) = (900.0, 700.0);

/// What the window knows.
pub struct Screen {
    pub shell: Shell,
    /// `look.of(cx.system_dark())` is the one to draw with.
    pub look: Looks,
    pub picture: Picture,
    /// `None` in a picture.
    pub host: Option<Box<dyn Host>>,
    /// Why the shortcut that opens the panel does not work, if it does not.
    pub shortcut: Option<String>,
}

/// The program around the screens. What happens goes to it; it tells the shell, and does what the
/// shell asks for.
pub trait Host: Any {
    fn on(&mut self, shell: &mut Shell, event: Event, tx: &mut Tx);
}

/// What stands in place of the window. Only a picture has something there.
#[derive(Default)]
pub enum Picture {
    #[default]
    None,
    /// The parts that the screens are made of.
    Parts,
    /// The island, on a screen of a Mac.
    Island(Box<IslandScreen>),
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
            picture: Picture::None,
            host: None,
            shortcut: None,
        }
    }
}

/// A state with a name, which is the one of its picture too.
pub type Scene = (&'static str, fn(&mut Screen));

/// The states that `ui/scripts/shots.sh` makes pictures of. Each begins with the state of a window
/// that has just opened and sets it up without a clock and without chance, so that a picture
/// changes only when the code does.
pub const SCENES: &[Scene] = &[
    ("empty", |_| {}),
    ("parts", |s| s.picture = Picture::Parts),
    ("island-rest", |s| s.island(island_scenes::rest())),
    ("island-compact", |s| s.island(island_scenes::compact())),
    ("island-compact-waits", |s| s.island(island_scenes::compact_waits())),
    ("island-peek", |s| s.island(island_scenes::peek())),
    ("island-act", |s| s.island(island_scenes::act())),
    ("island-act-waits", |s| s.island(island_scenes::act_waits())),
    ("island-ask", |s| s.island(island_scenes::ask_short())),
    ("island-ask-long", |s| s.island(island_scenes::ask_long())),
    ("island-ask-facts", |s| s.island(island_scenes::ask_facts())),
    ("island-ask-title", |s| s.island(island_scenes::ask_title())),
    ("island-ask-secret", |s| s.island(island_scenes::ask_secret())),
    ("island-say", |s| s.island(island_scenes::say())),
    ("island-say-failed", |s| s.island(island_scenes::say_failed())),
    ("island-panel", |s| s.island(island_scenes::panel())),
    ("island-panel-busy", |s| s.island(island_scenes::panel_busy())),
    ("island-panel-title", |s| s.island(island_scenes::panel_title())),
];

impl Screen {
    /// Takes in what happened, also what the user does in the window.
    pub fn on(&mut self, event: Event, tx: &mut Tx) {
        if let Some(host) = &mut self.host {
            host.on(&mut self.shell, event, tx);
        }
    }

    fn island(&mut self, shown: Shown) {
        self.picture = Picture::Island(Box::new(island_scenes::screen(shown)));
    }
}

pub fn window(s: &Screen, cx: &mut Cx<Screen>) -> El {
    let look = s.look.of(cx.system_dark());
    look.window.begin(cx);
    let page = match &s.picture {
        Picture::None => empty(look),
        Picture::Parts => sheet::view(look),
        Picture::Island(island) => {
            let mut inner = cx.retype();
            let desk = island_scenes::desk(island, look, cx.system_dark(), &mut inner);
            cx.absorb(inner);
            desk
        }
    };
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
