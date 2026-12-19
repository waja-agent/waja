//! The small parts that all screens are made of. Each takes the ground it stands on.

use rune::{Color, Direction, El, Icon, IntoPressHandler, ScrollSpec, Span, col, el, rich};
use rune_kit::{ButtonSkin, ControlSize, IconButton, ScrollBar, TextInput};

pub use rune_kit::State;

use crate::look::{self, Ground, radius};
use crate::words;

/// The icons, all drawn with the same line. They come with words, or with a name for who does not
/// see them.
pub mod icons {
    use rune::Icon;

    /// An icon of 24 x 24 from the parts inside its group.
    macro_rules! icons {
        ($($(#[$doc:meta])* $id:ident $name:literal $body:literal;)*) => {
            $($(#[$doc])* pub static $id: Icon = Icon {
                name: concat!("waja-", $name),
                view: 24.0,
                body: concat!(
                    r#"<g fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">"#,
                    $body,
                    "</g>"
                ),
            };)*
            pub static ALL: &[&Icon] = &[$(&$id),*];
        };
    }

    icons! {
        CHAT "chat" r#"<path d="M4 5h16v11H9l-5 4z"/>"#;
        /// What waits for the user.
        NEEDS "needs" r#"<path d="M12 3a6 6 0 0 1 6 6c0 5 2 7 2 7H4s2-2 2-7a6 6 0 0 1 6-6zM10 20h4"/>"#;
        NEW "new" r#"<path d="M12 5v14M5 12h14"/>"#;
        SEND "send" r#"<path d="M12 19V5M6 11l6-6 6 6"/>"#;
        STOP "stop" r#"<rect x="6" y="6" width="12" height="12" rx="2"/>"#;
        DONE "done" r#"<path d="M4 12.5l5 5L20 6.5"/>"#;
        CLOSE "close" r#"<path d="M6 6l12 12M18 6L6 18"/>"#;
        /// From the island to the window.
        GROW "grow" r#"<path d="M14 4h6v6M20 4l-7 7M10 20H4v-6M4 20l7-7"/>"#;
        /// What is folded; turned by a quarter when it is open.
        FOLD "fold" r#"<path d="M9 5l7 7-7 7"/>"#;
        FOLDER "folder" r#"<path d="M3 18V6h6l2 3h10v9z"/>"#;
        AGAIN "again" r#"<path d="M20 11a8 8 0 1 0-2.300 6.300M20 5v6h-6"/>"#;
        MORE "more" r#"<circle cx="5" cy="12" r="1"/><circle cx="12" cy="12" r="1"/><circle cx="19" cy="12" r="1"/>"#;
    }
}

pub fn icon(icon: &'static Icon, colour: Color) -> El {
    rune::icon(icon, look::ICON).color(colour).a11y_hidden()
}

/// What a button is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// What most people will want here. At most one in a place.
    First,
    /// The answer that something waits for, on the island.
    Answer,
    Plain,
    /// What cannot be undone.
    Danger,
}

impl Kind {
    pub const ALL: [Kind; 4] = [Kind::First, Kind::Answer, Kind::Plain, Kind::Danger];

    /// The colour of the words and the one below them.
    pub fn colours(self, on: &Ground, state: State) -> (Color, Color) {
        let (words, ground) = match self {
            _ if state == State::Disabled => return (on.mute, on.paper),
            Kind::First => (on.paper, on.ink),
            Kind::Answer => (on.on_wait, on.wait),
            Kind::Plain => (on.ink, on.button),
            Kind::Danger => (on.bad, on.button),
        };
        let ground = match (self, state) {
            (Kind::First | Kind::Answer, State::Hover) => look::toward(ground, words, 0.08),
            (Kind::First | Kind::Answer, State::Pressed) => look::toward(ground, words, 0.18),
            (_, State::Hover) => on.touched(ground),
            (_, State::Pressed) => on.pressed(ground),
            _ => ground,
        };
        (words, ground)
    }

    fn skin(self, on: &Ground, off: bool) -> ButtonSkin {
        let state = |s| self.colours(on, if off { State::Disabled } else { s });
        let (words, fill) = state(State::Rest);
        let line = match self {
            _ if off => Some(on.line),
            Kind::Plain | Kind::Danger => on.button_line,
            Kind::First | Kind::Answer => None,
        };
        ButtonSkin {
            fill,
            sheen: None,
            shadows: vec![],
            ring: line.map(|c| (1.0, c)),
            hover: state(State::Hover).1,
            pressed: state(State::Pressed).1,
            ink: words,
            icon: words,
            disabled_opacity: 1.0,
        }
    }
}

/// `name` is what stands on it and what a screen reader says.
pub fn button(on: &Ground, kind: Kind, name: impl Into<String>) -> Button<'_> {
    Button {
        on,
        kind,
        name: name.into(),
        icon: None,
        round: false,
        size: ControlSize::Large,
        state: State::Rest,
        press: None,
    }
}

pub struct Button<'a> {
    on: &'a Ground,
    kind: Kind,
    name: String,
    icon: Option<&'static Icon>,
    round: bool,
    size: ControlSize,
    state: State,
    press: Option<rune::TxHandler>,
}

impl Button<'_> {
    /// An icon before the words.
    pub fn icon(mut self, icon: &'static Icon) -> Self {
        self.icon = Some(icon);
        self
    }

    /// The icon alone, in a circle. The name is told to a screen reader and to a resting pointer.
    pub fn round(mut self, icon: &'static Icon) -> Self {
        (self.icon, self.round) = (Some(icon), true);
        self
    }

    /// 36 points high instead of 44, for a row or a place beside other words.
    pub fn small(mut self) -> Self {
        self.size = ControlSize::Regular;
        self
    }

    /// Cannot be pressed now. Say somewhere why.
    pub fn off(mut self, off: bool) -> Self {
        if off {
            self.state = State::Disabled;
        }
        self
    }

    /// As it looks while it is pressed, or has the keyboard: for a picture.
    pub fn state(mut self, state: State) -> Self {
        self.state = state;
        self
    }

    pub fn on_press<M>(mut self, handler: impl IntoPressHandler<M>) -> Self {
        self.press = Some(handler.into_tx_handler());
        self
    }

    /// Tab goes to it also on a Mac whose keyboard navigation is off, as it is when it is new.
    pub fn build(self) -> El {
        self.drawn().tab_always(true)
    }

    fn drawn(self) -> El {
        let skin = self.kind.skin(self.on, self.state == State::Disabled);
        if let (true, Some(icon)) = (self.round, self.icon) {
            let mut button = IconButton::new(icon)
                .help(self.name)
                .skin(skin)
                .control_size(self.size)
                .state(self.state);
            if let Some(press) = self.press {
                button = button.on_press(press);
            }
            return button.build(&self.on.kit);
        }
        let mut button = rune_kit::Button::new(self.name)
            .skin(skin)
            .control_size(self.size)
            .state(self.state);
        if let Some(icon) = self.icon {
            button = button.icon(icon);
        }
        if let Some(press) = self.press {
            button = button.on_press(press);
        }
        button.build(&self.on.kit)
    }
}

/// The sign of Waja, where it has to be seen who works: ว as in วาจา, in the shape of something
/// said. Agents get a letter, a shape and a colour of their own later.
pub fn mark(on: &Ground, size: f32) -> El {
    static LETTER: Icon = Icon {
        name: "waja-mark",
        view: 24.0,
        body: r#"<path d="M7.400 9C8.200 7.100 9.900 6 12 6c3.100 0 5 2.400 5 6s-1.900 6-5 6h-1" fill="none" stroke="currentColor" stroke-width="2.600" stroke-linecap="round"/>"#,
    };
    let round = size / 2.0;
    el().role("image")
        .label(words::TITLE)
        .size(size, size)
        .center()
        .corners([round, round, round, size * 0.14])
        .fill(on.ink)
        .child(rune::icon(&LETTER, size).color(on.paper).a11y_hidden())
}

/// A card; its ground is [`look::Look::panel`], or [`look::Look::asking`] if it waits for the user.
pub fn card(on: &Ground) -> El {
    col().padding(16.0).gap(12.0).radius(radius::CARD).fill(on.paper)
}

/// A field for one line. `input` is Rune's, and knows already what it holds and what it does.
pub fn field(on: &Ground, input: TextInput) -> El {
    input.build(&on.kit).fill(on.field)
}

/// The highest a command gets before it scrolls.
const COMMAND: f32 = 160.0;

/// The whole of a command, as it will run: a person says yes or no to it by this text. Lines break
/// where they do, long ones are wrapped, nothing is left out, and what could deceive the eye is
/// shown as its code. `key` names it among its neighbours.
pub fn command_text(on: &Ground, key: &str, command: &str) -> El {
    let (shown, codes) = plain(command);
    let spans = codes
        .into_iter()
        .map(|(start, end)| Span::new(start, end).color(on.bad).bold())
        .collect();
    let text = rich(shown, spans)
        .font(look::CODE)
        .color(on.ink)
        .dir(Direction::Ltr)
        .wrap_anywhere()
        .w_full()
        .selectable(true)
        .selection_color(on.kit.selection());
    let scroll = col()
        .key(key)
        .role("scrollview")
        .label(words::COMMAND)
        .focusable(true)
        .tab_always(true)
        .focus_ring(2.0, 2.0, on.ink)
        .w_full()
        .max_h(COMMAND)
        .px(14.0)
        .py(10.0)
        .radius(radius::FIELD)
        .fill(on.field)
        .scroll(ScrollSpec { stick_bottom: false })
        .scroll_edge_fade(12.0)
        .child(text);
    // The bar stays, also on a system that hides them: it says that the command goes on.
    let bar = on.bar().thumb(on.mute).thumb_hover(on.ink).track_inset(radius::FIELD);
    scroll.scroll_bar_styled(bar.always_visible())
}

/// The command as it can be shown, and where in it a code stands for a character.
fn plain(command: &str) -> (String, Vec<(usize, usize)>) {
    let mut shown = String::with_capacity(command.len());
    let mut codes = Vec::new();
    for c in command.chars() {
        if unseen(c) {
            let start = shown.len();
            shown.extend(c.escape_default());
            codes.push((start, shown.len()));
        } else {
            shown.push(c);
        }
    }
    (shown, codes)
}

/// A character that draws nothing, turns the direction of writing, or looks like a space and is
/// none: control characters, white space but for the space and the line feed, and those that Unicode
/// lets a program leave out.
fn unseen(c: char) -> bool {
    if matches!(c, ' ' | '\n') {
        return false;
    }
    c.is_control()
        || c.is_whitespace()
        || matches!(c,
            '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}'
            | '\u{180b}'..='\u{180f}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}' | '\u{2800}' | '\u{3164}' | '\u{fe00}'..='\u{fe0f}' | '\u{feff}'
            | '\u{ffa0}' | '\u{fff0}'..='\u{fffb}' | '\u{13430}'..='\u{1345f}' | '\u{1bca0}'..='\u{1bca3}'
            | '\u{1d173}'..='\u{1d17a}' | '\u{e0000}'..='\u{e0fff}')
}
