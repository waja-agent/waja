//! The small parts that all screens are made of. Each takes the ground it stands on.

use std::collections::BTreeSet;

use rune::{Color, Direction, El, Icon, IntoPressHandler, IntoTextStr, ScrollSpec, Span, col, el, rich, text};
use rune_kit::{ButtonSkin, ControlSize, IconButton, Kit, ScrollBar, TextInput};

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
        NEXT "next" r#"<path d="M4 12H20m-7-7 7 7-7 7"/>"#;
        MINUS "minus" r#"<path d="M5 12h14"/>"#;
        DOWNLOAD "download" r#"<path d="M12 3v12m-5-5 5 5 5-5M4 15v3a3 3 0 0 0 3 3h10a3 3 0 0 0 3-3v-3"/>"#;
        BACK "back" r#"<path d="M20 12H4m7-7-7 7 7 7"/>"#;
        SEARCH "search" r#"<circle cx="10" cy="10" r="7"/><path d="m15 15 6 6"/>"#;
        INFO "info" r#"<rect x="3" y="3" width="18" height="18" rx="2"/><path d="M12 17v-6h-2m2-4v.3"/>"#;
        CHIP "chip" r#"<rect x="5" y="5" width="14" height="14" rx="1"/><path d="M9 2v3m6-3v3M9 19v3m6-3v3M2 9h3m-3 6h3m14-6h3m-3 6h3M9 9h6v6H9z"/>"#;
        SPARK "spark" r#"<path d="M12 2Q12 12 22 12Q12 12 12 22Q12 12 2 12Q12 12 12 2Z"/>"#;
        SHIFT "shift" r#"<path d="M12 3 3 13h5v7h8v-7h5Z"/>"#;
        COMPACT "compact" r#"<path d="M5 5v11a3 3 0 0 0 3 3h2M19 19V8a3 3 0 0 0-3-3h-2M9 10h6M9 14h4"/><circle cx="5" cy="4" r="1.1"/><circle cx="19" cy="20" r="1.1"/>"#;
        BOT "bot" r#"<rect x="4" y="7" width="16" height="13" rx="4"/><path d="M2 12v4M22 12v4M12 4v3M9 12v1M15 12v1M10 16h4"/><circle cx="12" cy="3" r="1.5"/>"#;
        GRID "grid" r#"<rect x="3" y="3" width="7" height="9" rx="2"/><rect x="14" y="3" width="7" height="6" rx="2"/><rect x="14" y="13" width="7" height="8" rx="2"/><rect x="3" y="16" width="7" height="5" rx="2"/>"#;
        PALETTE "palette" r#"<path d="M20 13c4-4-1-11-8-11a10 10 0 0 0 0 20c4 0-2-5 1-7 2-1 5 1 7-2Z"/><circle cx="7" cy="11" r="1"/><circle cx="11" cy="7" r="1"/><circle cx="16" cy="8" r="1"/>"#;
        SPLIT "split" r#"<rect x="2.5" y="4" width="19" height="16" rx="4"/><path d="M15 4v16"/>"#;
        MIC "mic" r#"<rect x="9" y="2" width="6" height="13" rx="3"/><path d="M5 11a7 7 0 0 0 14 0M12 18v4"/>"#;
        DEVICES "devices" r#"<path d="M13 17H2l2-4V4h15v3M4 13h8"/><rect x="15" y="10" width="7" height="11" rx="1"/><path d="M18 18h1"/>"#;
        WORLD "world" r#"<circle cx="12" cy="12" r="10"/><ellipse cx="12" cy="12" rx="4" ry="10"/><path d="M3 8h18M3 16h18"/>"#;
        PIN "pin" r#"<path d="m14 3 7 7m-6-6-6 5-4 1 9 9 1-4 5-6M9.5 14.5 3 21"/>"#;
        UNPIN "unpin" r#"<path d="m14 3 7 7m-6-6-3 2.5M20 9l-2.5 3M8 9l-3 1 9 9 1-4M9.5 14.5 3 21M3 3l18 18"/>"#;
        SORT "sort" r#"<path d="M7 4v16m-4-4 4 4 4-4M17 20V4m-4 4 4-4 4 4"/>"#;
        FILTER "filter" r#"<path d="M3 4h18v3l-7 7v7l-4-2v-5L3 7z"/>"#;
        COLLAPSE "collapse" r#"<path d="m4 20 6-6m-5 0h5v5M20 4l-6 6m5 0h-5V5"/>"#;
        CHAT "chat" r#"<path d="M4 5h16v11H9l-5 4z"/>"#;
        /// What waits for the user.
        NEEDS "needs" r#"<path d="M12 3a6 6 0 0 1 6 6c0 5 2 7 2 7H4s2-2 2-7a6 6 0 0 1 6-6zM10 20h4"/>"#;
        COPY "copy" r#"<rect x="8" y="8" width="12" height="12" rx="2"/><path d="M5 16H4V4h12v1"/>"#;
        METER "meter" r#"<circle cx="12" cy="12" r="9" opacity=".48"/><path d="M12 3a9 9 0 0 1 6 2.3"/>"#;
        PHOTO "photo" r#"<rect x="3" y="3" width="18" height="18" rx="4"/><circle cx="9" cy="9" r="2"/><path d="M4 18l5-5 3 3 4-5 5 6"/>"#;
        ATTACH "attach" r#"<path d="M20 11l-9 9a6 6 0 0 1-8-9l9-9a4 4 0 0 1 6 6l-9 9a2 2 0 0 1-3-3l9-9"/>"#;
        GOAL "goal" r#"<circle cx="12" cy="12" r="8"/><path d="M12 2v5M12 17v5M2 12h5M17 12h5"/><circle cx="12" cy="12" r="1"/>"#;
        NEW "new" r#"<path d="M12 5v14M5 12h14"/>"#;
        SEND "send" r#"<path d="M12 19V5M6 11l6-6 6 6"/>"#;
        STOP "stop" r#"<rect x="6" y="6" width="12" height="12" rx="2"/>"#;
        DONE "done" r#"<path d="M4 12.5l5 5L20 6.5"/>"#;
        PARTIAL "partial" r#"<circle cx="12" cy="12" r="9"/><path d="M12 3a9 9 0 0 0 0 18Z" fill="currentColor"/>"#;
        SKIPPED "skipped" r#"<path d="M5 5l10 7-10 7zM19 5v14"/>"#;
        BLOCKED "blocked" r#"<path d="M12 2l8 3v6q0 7-8 11Q4 18 4 11V5zM9 11h6"/>"#;
        CLOSE "close" r#"<path d="M6 6l12 12M18 6L6 18"/>"#;
        /// From the island to the window.
        RESTORE "restore" r#"<path d="M20 10h-6V4M14 10l7-7M4 14h6v6M10 14l-7 7"/>"#;
        GROW "grow" r#"<path d="M14 4h6v6M20 4l-7 7M10 20H4v-6M4 20l7-7"/>"#;
        /// What is folded.
        FOLD "fold" r#"<path d="M9 5l7 7-7 7"/>"#;
        UNFOLDED "unfolded" r#"<path d="M5 9l7 7 7-7"/>"#;
        FOLDER "folder" r#"<path d="M3 18V6h6l2 3h10v9z"/>"#;
        AGAIN "again" r#"<path d="M20 11a8 8 0 1 0-2.300 6.300M20 5v6h-6"/>"#;
        SET_UP "set-up" r#"<path d="M4 7h9M19 7h1M4 17h1M11 17h9"/><circle cx="16" cy="7" r="2.500"/><circle cx="8" cy="17" r="2.500"/>"#;
        /// The list of all chats.
        LIST "list" r#"<path d="M4 6h16M4 12h16M4 18h16"/>"#;
        /// To the end of a conversation.
        DOWN "down" r#"<path d="M12 5v14M6 13l6 6 6-6"/>"#;
        RENAME "rename" r#"<path d="M4 20l1-4L16 5l3 3L8 19zM14 7l3 3"/>"#;
        DELETE "delete" r#"<path d="M4 7h16M9 7V4h6v3M6 7l1 13h10l1-13M10 11v5M14 11v5"/>"#;
        RUN "run" r#"<rect x="3" y="3" width="18" height="18" rx="4"/><path d="m7 8 3 3-3 3m6 1h4"/>"#;
        RUNNING "running" r#"<circle cx="12" cy="12" r="9"/><path d="M12 7v5l3 2"/>"#;
        TERMINAL "terminal" r#"<path d="M4 5h16v14H4zM7.500 9.500l3 2.500-3 2.500M13 15h4"/>"#;
        WARNING "warning" r#"<path d="M10.4 4a1.85 1.85 0 0 1 3.2 0l8 14a1.85 1.85 0 0 1-1.6 2.8H4A1.85 1.85 0 0 1 2.4 18Z M12 9v5m0 3v.2"/>"#;
        /// What can be read on its way.
        SHIELD "shield" r#"<path d="M12 2l8 3v6q0 7-8 11Q4 18 4 11V5zM8 11l3 3 5-6"/>"#;
        OPEN "open" r#"<path d="M6 11h12v9H6zM8 11V8a4 4 0 0 1 7.500-2"/>"#;
        MORE "more" r#"<circle cx="5" cy="12" r="1"/><circle cx="12" cy="12" r="1"/><circle cx="19" cy="12" r="1"/>"#;
    }
}

/// The triangle of what opens and folds. It is filled, so it has a drawing of its own. Both are those
/// of opencode's desktop app (MIT, Copyright (c) 2026 Anomaly).
static OPENED: Icon = Icon {
    name: "waja-opened",
    view: 16.0,
    body: r#"<path d="M5.37624 6.75194C5.18184 6.41861 5.42224 6 5.80814 6H10.1921C10.578 6 10.8184 6.41861 10.624 6.75194L8.43203 10.5096C8.23909 10.8404 7.76119 10.8404 7.56825 10.5096L5.37624 6.75194Z" fill="currentColor"/>"#,
};
static FOLDED: Icon = Icon {
    name: "waja-folded",
    view: 16.0,
    body: r#"<path d="M6.75194 10.62376C6.41861 10.81816 6 10.57776 6 10.19186V5.8079C6 5.422 6.41861 5.1816 6.75194 5.376L10.5096 7.56797C10.8404 7.76091 10.8404 8.23881 10.5096 8.43175L6.75194 10.62376Z" fill="currentColor"/>"#,
};

/// The button that sends a message, or stops the work on one: a little plate with light on its upper
/// edge, and pale while it is not `live`, as in opencode's desktop app.
pub fn plate(on: &Ground, live: bool, name: &'static str, glyph: El) -> El {
    let dark = on.kit.dark;
    let fill = if dark {
        on.ink
    } else {
        look::toward(on.ink, on.paper, 0.06)
    };
    let part = if live { 1.0 } else { 0.4 };
    let shade = if dark { 0.4 } else { 0.2 };
    let plate = el()
        .role("button")
        .label(name)
        .size(28.0, 28.0)
        .center()
        .radius(radius::CONTROL)
        .fill(look::toward(on.paper, fill, part))
        .gradient(Color::WHITE.alpha(0.2 * part), Color::WHITE.alpha(0.0))
        .shadow(1.0, 1.5, Color::BLACK.alpha(shade * part))
        .child(glyph.color(on.paper).a11y_hidden());
    if !live {
        return plate.disabled(true);
    }
    plate
        .help(name)
        .focusable(true)
        .tab_always(true)
        .hover_fill(look::toward(fill, on.paper, 0.14))
        .press_fill(look::toward(fill, on.paper, 0.24))
}

/// What stands behind the words of a line that can be opened.
pub fn arrow(on: &Ground, open: bool) -> El {
    rune::icon(if open { &OPENED } else { &FOLDED }, 16.0)
        .color(on.mute)
        .a11y_hidden()
}

pub fn small(words: impl IntoTextStr, colour: Color) -> El {
    text(words).font(look::SMALL).color(colour)
}

/// The same, as wide as there is room, in as many lines as it needs.
pub fn lines(words: impl IntoTextStr, colour: Color) -> El {
    small(words, colour).wrap().w_full()
}

pub fn strong(words: impl IntoTextStr, colour: Color) -> El {
    text(words).font(look::strong(look::SMALL)).color(colour)
}

pub fn icon(icon: &'static Icon, colour: Color) -> El {
    rune::icon(icon, look::ICON).color(colour).a11y_hidden()
}

/// What a button is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// What most people will want here. At most one in a place.
    First,
    /// The yes to something that waits for the user: yellow, the same on every ground.
    Answer,
    /// Its ground can hardly be told from the one below it. It needs no edge of its own, since its
    /// words say what it is.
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
        ghost: false,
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
    ghost: bool,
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

    /// 32 points high, the least that can be pressed, for a row of controls.
    pub fn low(mut self) -> Self {
        self.size = ControlSize::Small;
        self
    }

    /// One of a row of controls: 32 points high, hardly round, and without a ground until it is
    /// touched.
    pub fn ghost(mut self) -> Self {
        (self.ghost, self.size) = (true, ControlSize::Small);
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
        if self.ghost {
            return self.on_paper();
        }
        let skin = self.kind.skin(self.on, self.state == State::Disabled);
        let kit = &self.on.kit;
        self.with(kit, skin)
    }

    fn on_paper(self) -> El {
        let on = self.on;
        let mut skin = self.kind.skin(on, self.state == State::Disabled);
        skin.ring = None;
        if self.kind == Kind::Plain && self.state != State::Disabled {
            (skin.ink, skin.icon) = (on.mute, on.mute);
        }
        (skin.fill, skin.hover, skin.pressed) = (on.paper, on.touched(on.paper), on.pressed(on.paper));
        let icon_alone = self.round;
        let button = self.with(&on.controls(), skin).radius(radius::CONTROL);
        if icon_alone { button } else { button.px(8.0).gap(5.0) }
    }

    fn with(self, kit: &Kit, skin: ButtonSkin) -> El {
        if let (true, Some(icon)) = (self.round, self.icon) {
            let mut button = IconButton::new(icon)
                .help(self.name)
                .skin(skin)
                .control_size(self.size)
                .state(self.state);
            if let Some(press) = self.press {
                button = button.on_press(press);
            }
            return button.build(kit);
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
        button.build(kit)
    }
}

/// The same cutout is used by Icon Composer, the menu bar and every screen.
pub static MARK: Icon = Icon::svg("waja-mark", include_str!("../../../../icons/icon.icon/Assets/Mark.svg"));

/// ว as in วาจา. The ground shows through the letter in either theme.
pub fn mark(on: &Ground, size: f32) -> El {
    rune::icon(&MARK, size).color(on.ink).role("image").label(words::TITLE)
}

/// A card; its ground is [`look::Look::panel`], or [`look::Look::asking`] if it waits for the user.
pub fn card(on: &Ground) -> El {
    col().padding(16.0).gap(12.0).radius(radius::CARD).fill(on.paper)
}

/// A field for one line. `input` is Rune's, and knows already what it holds and what it does.
pub fn field(on: &Ground, input: TextInput) -> El {
    input.build(&on.kit).fill(on.field)
}

/// Why something was not done, in the words of somebody else: it may be long, and then it scrolls.
pub fn why(on: &Ground, key: &'static str, why: &str, room: f32) -> El {
    col()
        .key(key)
        .w_full()
        .max_h(84.0)
        .px(room)
        .scroll(ScrollSpec { stick_bottom: false })
        .child(lines(why, on.bad).wrap_anywhere().selectable(true))
        .scroll_bar_styled(on.bar())
}

/// The highest a command gets before it scrolls.
const COMMAND: f32 = 160.0;

/// The whole of a command, as it will run: a person says yes or no to it by this text. Lines break
/// where they do, long ones are wrapped, nothing is left out, and what could deceive the eye is
/// shown as its code. `key` names it among its neighbours.
///
/// What it does not tell: letters that look like others. A Cyrillic `а` in the name of a program
/// looks like the Latin one and is not marked.
pub fn command_text(on: &Ground, key: &str, command: &str) -> El {
    // To look at every character takes time, so it is done once for a command and not for each time
    // the window is drawn; and again when a font has come.
    let colours = [on.ink, on.mute, on.field, on.bad];
    rune::memo(
        // the name that Rune gives the box with its bar
        format!("{key}-scroll-area"),
        (command, colours, rune::text::font_epoch()),
        || whole_command(on, key, command),
    )
}

/// The folder a command runs in, shown as whole and as honestly as the command, but without a box.
/// A very long one scrolls.
pub fn folder_text(on: &Ground, key: &str, folder: &str) -> El {
    let lang = on.lang;
    let colours = [on.ink, on.mute, on.bad];
    let long = folder.chars().count() > 200;
    rune::memo(key.to_string(), (folder, colours, rune::text::font_epoch()), || {
        let mut text = col().w_full().child(coded(on, folder, on.ink));
        if long {
            text = text
                .key("long")
                .role("scrollview")
                .label(lang.text(words::FOLDER))
                .focusable(true)
                .tab_always(true)
                .max_h(COMMAND / 2.0)
                .scroll(ScrollSpec { stick_bottom: false })
                .scroll_bar_styled(on.bar().always_visible());
        }
        col().key(key).w_full().child(text)
    })
}

/// The characters of a text as they are, or as their codes.
fn coded(on: &Ground, text: &str, ink: Color) -> El {
    let (shown, codes) = plain(text);
    let spans = codes
        .into_iter()
        .map(|(start, end)| Span::new(start, end).color(on.bad).bold())
        .collect();
    rich(shown, spans)
        .font(look::CODE)
        .color(ink)
        .dir(Direction::Ltr)
        .wrap_anywhere()
        .w_full()
        .selectable(true)
        .selection_color(on.kit.selection())
}

fn whole_command(on: &Ground, key: &str, command: &str) -> El {
    let lang = on.lang;
    let scroll = col()
        .key(key)
        .role("scrollview")
        .label(lang.text(words::COMMAND))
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
        .child(coded(on, command, on.ink));
    // The bar stays, also on a system that hides them: it says that the command goes on.
    let bar = on.bar().thumb(on.mute).thumb_hover(on.ink).track_inset(radius::FIELD);
    scroll.scroll_bar_styled(bar.always_visible())
}

/// The highest a step gets before it scrolls, and about as many lines are seen of it then.
const STEP: f32 = 240.0;
const STEP_LINES: usize = 10;

/// What a step ran and below it what that printed, as honestly as a command. Whoever draws it keeps it,
/// as it takes time.
pub fn step_text(on: &Ground, key: &str, command: &str, output: &str) -> El {
    let lang = on.lang;
    let lines = |text: &str| text.lines().map(|line| 1 + line.len() / 80).sum::<usize>();
    let long = lines(command) + lines(output) > STEP_LINES;
    let printed = (!output.trim().is_empty()).then(|| {
        col()
            .w_full()
            .fill(look::toward(on.paper, on.ink, 0.022))
            .corners([0., 0., radius::CONTROL - 1., radius::CONTROL - 1.])
            .child(el().w_full().h(1.0).fill(on.line))
            .child(col().w_full().px(12.).py(10.).child(coded(on, output, on.mute)))
    });
    let mut text = col()
        .key(key)
        .w_full()
        .radius(radius::CONTROL)
        .fill(on.paper)
        .border(1., on.line)
        .child(col().w_full().px(12.).py(10.).child(coded(on, command, on.ink)))
        .children(printed);
    if !long {
        return text;
    }
    text = text
        .role("scrollview")
        .label(lang.text(words::COMMAND))
        .focusable(true)
        .tab_always(true)
        .max_h(STEP)
        .scroll(ScrollSpec { stick_bottom: false })
        .scroll_edge_fade(12.0);
    text.scroll_bar_styled(on.bar().track_inset(radius::FIELD).always_visible())
}

/// The command as it can be shown, and where in it a code stands for a character.
///
/// A character is shown as it is if it is one that has a shape, and if that shape is really drawn
/// here: a font may lack it, and then it would be a gap like a space. Only the first [`MEASURED`]
/// characters are looked at like that, and the others are codes.
fn plain(command: &str) -> (String, Vec<(usize, usize)>) {
    let (shown, codes, _) = looked_at(command);
    (shown, codes)
}

/// A short text that somebody else wrote, with codes for the characters that nobody would see. It is
/// measured each time, so a view keeps what it gives.
pub fn honest(text: &str) -> String {
    plain(text).0
}

/// The words of a tip. Rune breaks its lines only between words and draws a longer word out of the
/// window, so here each letter may be the last of its line. What belongs to one before it stays there.
pub fn loose(text: &str) -> String {
    let part = |c: char| c.is_ascii_graphic() || c.is_alphanumeric();
    let mut loose = String::with_capacity(text.len() * 2);
    let mut before = ' ';
    for c in text.chars() {
        if part(before) && part(c) && !is_mark(c) && c != '\u{e33}' {
            loose.push('\u{200b}');
        }
        loose.push(c);
        before = c;
    }
    loose
}

/// How many characters of a command are measured, for the tests.
#[doc(hidden)]
pub fn measured(command: &str) -> usize {
    looked_at(command).2
}

fn looked_at(command: &str) -> (String, Vec<(usize, usize)>, usize) {
    let mut measured = BTreeSet::new();
    let mut shown = String::with_capacity(command.len());
    let mut codes = Vec::new();
    // What stands right before, a letter with its marks, and how many more it can have.
    let mut before = String::new();
    let mut room = 0;
    let mut a_box = None;
    for c in command.chars() {
        if matches!(c, '\n' | ' '..='~') {
            shown.push(c);
            before.clear();
            before.push(c);
            room = if matches!(c, '\n' | ' ') { 0 } else { MARKS };
            continue;
        }
        let looks = known(c) && (measured.contains(&c) || measured.len() < MEASURED);
        if looks {
            measured.insert(c);
        }
        let with = format!("{before}{c}");
        let mark = looks && before != "\n" && wide(&with) - wide(&before) < 0.5;
        let alone = c.to_string();
        let drawn = looks
            && if mark {
                room > 0 && {
                    let drawn = shape(&with);
                    differ(shape(&before), drawn) && differ(boxed(&before), drawn)
                }
            } else {
                !is_mark(c) && {
                    let drawn = shape(&alone);
                    drawn.is_some() && differ(*a_box.get_or_insert_with(|| boxed("")), drawn)
                }
            }
            && (!mark && !leans(c) || {
                let a_box = format!("{before}{NO_MARK}");
                differ(shape(&a_box), shape(&with)) || (wide(&a_box) - wide(&with)).abs() >= 0.25
            });
        if !drawn {
            let start = shown.len();
            shown.extend(c.escape_default());
            codes.push((start, shown.len()));
            (before, room) = ("}".to_string(), 0);
            continue;
        }
        shown.push(c);
        if mark {
            (before, room) = (with, room - 1);
        } else {
            (before, room) = (alone, MARKS);
        }
    }
    (shown, codes, measured.len())
}

/// The most different characters of a command that are measured, ASCII aside. That takes time, the
/// thread that draws waits for it, and a model writes the command. Thai has less than 100.
const MEASURED: usize = 400;

/// The most marks on one letter. Thai needs two, and no language in daily use more than three; a
/// pile of them would cover the lines above and below.
const MARKS: usize = 3;

fn wide(text: &str) -> f32 {
    rune::text::measure(text, &[], look::CODE, None).0
}

/// What is drawn for a text, wherever it lies: the width and height of its ink, and the middle.
/// `None` if there is none.
fn shape(text: &str) -> Option<[f32; 4]> {
    let ink = rune::text::ink(text, look::CODE)?;
    let [x, y, w, h] = ink.bounds;
    Some([w, h, ink.mass[0] - x, ink.mass[1] - y])
}

/// No font has this one: Unicode promises that it never becomes a letter.
const NO_LETTER: &str = "\u{10ffff}";

/// A number of the Mende script, which stands on the letter before it. No font has it together with a
/// letter of another script, so there it is a box on that letter. So is every other mark or vowel that
/// the font of the letter lacks, and then nobody could tell them apart.
const NO_MARK: char = '\u{1e8d0}';

/// The scripts of India and of what lies around it, Thai too: only they have vowels that are letters for
/// Unicode, take room, and still belong to the letter before them.
fn leans(c: char) -> bool {
    matches!(c, '\u{900}'..='\u{109f}' | '\u{1700}'..='\u{1cff}' | '\u{a800}'..='\u{abff}' | '\u{11000}'..='\u{16fff}')
}

/// What is drawn for a letter that no font has, behind `before`. On Linux that is a box, the same one
/// for all of them, so nobody could tell them apart. A vowel of India behind a Latin letter is one too,
/// also if a font has it. A Mac draws nothing.
fn boxed(before: &str) -> Option<[f32; 4]> {
    shape(&format!("{before}{NO_LETTER}"))
}

/// Ink is measured to an eighth of a point, so less than a quarter is none.
fn differ(a: Option<[f32; 4]>, b: Option<[f32; 4]>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => a.iter().zip(b).any(|(a, b)| (a - b).abs() >= 0.25),
        (a, b) => a.is_some() != b.is_some(),
    }
}

/// The standard library gives the code of three things: of what has no shape, of what Unicode has
/// not assigned, and of a mark.
fn has_code(c: char) -> bool {
    c.escape_debug().ne([c])
}

/// A mark stands on the letter before it. Vowels that do are letters for Unicode.
fn is_mark(c: char) -> bool {
    has_code(c) && (c.is_alphabetic() || tone(c))
}

/// A letter, a digit, a mark or a sign. What is none of these is told by its code, also when a font
/// might have it.
pub(crate) fn known(c: char) -> bool {
    !blank(c) && (is_mark(c) || !has_code(c) && (c.is_alphanumeric() || sign(c)))
}

/// The marks that are no letters: accents, the tone marks of Thai and Lao, the voice marks of
/// Japanese. Those that go over two letters or around one are left out: they cover their neighbours.
fn tone(c: char) -> bool {
    matches!(c,
        '\u{300}'..='\u{35b}' | '\u{363}'..='\u{36f}' | '\u{483}'..='\u{487}' | '\u{e47}'..='\u{e4e}'
        | '\u{ec8}'..='\u{ecd}' | '\u{3099}' | '\u{309a}')
}

/// Letters and marks for Unicode, but made to draw nothing: fillers, joiners and what chooses
/// between two shapes of a letter.
fn blank(c: char) -> bool {
    matches!(c,
        '\u{34f}' | '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}' | '\u{180b}'..='\u{180f}' | '\u{2d7f}'
        | '\u{3164}' | '\u{fe00}'..='\u{fe0f}' | '\u{ffa0}' | '\u{1107f}' | '\u{13430}'..='\u{1345f}'
        | '\u{16fe4}' | '\u{e0100}'..='\u{e01ef}')
}

/// What is neither a letter nor a digit and has a shape in the fonts of a Mac.
fn sign(c: char) -> bool {
    matches!(c,
        // Latin: « » § © ° ± · ¿ × ÷, and Thai: ฿ ๏ ๚ ๛
        '\u{a1}'..='\u{bf}' | '×' | '÷' | '฿' | '๏' | '๚' | '๛'
        // dashes, quotes, bullets, dots
        | '\u{2010}'..='\u{2027}' | '\u{2030}'..='\u{205e}'
        // raised and lowered signs, currency, ℃ № ™
        | '\u{2070}'..='\u{209c}' | '\u{20a0}'..='\u{20c0}' | '\u{2100}'..='\u{214f}'
        // arrows, mathematics, ⌘ ⌥ ⏎
        | '\u{2190}'..='\u{23ff}'
        // boxes, blocks, shapes, ★ ✓
        | '\u{2500}'..='\u{27bf}' | '\u{27f0}'..='\u{27ff}' | '\u{2900}'..='\u{297f}' | '\u{2b00}'..='\u{2bff}'
        // Chinese and Japanese: 、 。 「 」 ・ and the wide forms of ASCII
        | '\u{3001}'..='\u{303e}' | '\u{30a0}' | '\u{30fb}' | '\u{ff01}'..='\u{ff65}' | '\u{ffe0}'..='\u{ffee}'
        // emoji, but for the five that only give a colour to the one before
        | '\u{1f000}'..='\u{1f3fa}' | '\u{1f400}'..='\u{1faff}')
}
