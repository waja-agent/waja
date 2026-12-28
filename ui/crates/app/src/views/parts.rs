//! The small parts that all screens are made of. Each takes the ground it stands on.

use std::collections::BTreeSet;

use rune::{
    Color, Direction, El, Icon, IntoPressHandler, IntoTextStr, ScrollSpec, Shadow, Span, col, el, rich, row, text,
};
use rune_kit::syntax::Highlighter;
use rune_kit::{ButtonSkin, ControlSize, IconButton, Kit, Menu, ScrollBar, TextInput};

pub use rune_kit::State;

use crate::look::{self, Ground, radius};
use crate::words;

pub mod file_icons;
pub mod icons;

/// The button that sends a message, or stops the work on one: a little plate with light on its upper
/// edge, and pale while it is not `live`, as in opencode's desktop app.
pub fn plate(on: &Ground, live: bool, name: &'static str, glyph: &'static Icon) -> El {
    let dark = on.kit.dark;
    let part = if live { 1.0 } else { 0.4 };
    let black = |a: f32| Color::BLACK.alpha(a * part);
    let white = |a: f32| Color::WHITE.alpha(a * part);
    let (fill, ink) = on.plate();
    let fill = fill.alpha(part);
    let shade = |y: f32, blur: f32, spread: f32, color: Color, inset: bool| Shadow {
        y,
        blur,
        spread,
        color,
        inset,
        ..Shadow::default()
    };
    let shades = if dark {
        vec![
            shade(1.0, 2.0, 0.0, black(0.4), false),
            shade(0.0, 0.0, 0.5, fill, false),
            shade(-0.5, 0.0, 0.0, white(0.3), false),
        ]
    } else {
        vec![
            shade(1.0, 1.5, 0.0, black(0.2), false),
            shade(0.0, 0.0, 0.5, fill, false),
            shade(1.0, 2.0, 0.0, white(0.14), true),
            shade(-1.0, 2.0, 0.0, black(0.06), true),
        ]
    };
    // the glyph is mixed with the field behind the button, so that it stays darker than a pale one
    let ink = look::over(on.paper, ink, part);
    let glyph = rune::icon(glyph, 16.0).color(ink).a11y_hidden();
    let plate = el()
        .role("button")
        .label(name)
        .size(28.0, 28.0)
        .center()
        .radius(radius::CONTROL)
        .fill(fill)
        .gradient(white(if dark { 0.6 } else { 0.2 }), Color::WHITE.alpha(0.0));
    let plate = shades.into_iter().fold(plate, El::box_shadow).child(glyph);
    if !live {
        return plate.disabled(true);
    }
    let (hover, press) = if dark {
        (Color::BLACK.alpha(0.08), Color::BLACK.alpha(0.4))
    } else {
        (Color::WHITE.alpha(0.12), Color::WHITE.alpha(0.24))
    };
    plate
        .help(name)
        .help_above()
        .focusable(true)
        .tab_always(true)
        .hover(hover)
        .press(press)
}

/// The letter of a project on a little key, lit from above.
pub fn badge(on: &Ground, name: &str) -> El {
    const SIZE: f32 = 16.0;
    const ROUND: f32 = 4.0;
    let (white, black) = (|a| Color::WHITE.alpha(a), |a| Color::BLACK.alpha(a));
    let dark = on.kit.dark;
    let first = name.chars().find(|c| c.is_alphanumeric());
    let letter: String = first.map_or_else(|| "·".into(), |c| c.to_uppercase().collect());
    let light = white(if dark { 0.30 } else { 0.90 });
    let dome = el().absolute(0.0, 0.0).size(SIZE, SIZE).radius(ROUND).radial_gradient(
        [0.5, -0.15],
        [SIZE * 0.95, SIZE * 0.62],
        [
            (0.0, light),
            (0.55, light.alpha(light.a * 0.35)),
            (1.0, light.alpha(0.0)),
        ],
    );
    let (high, low) = if dark {
        (white(0.18), white(0.04))
    } else {
        (black(0.09), black(0.16))
    };
    let rim = el()
        .absolute(0.0, 0.0)
        .size(SIZE, SIZE)
        .radius(ROUND)
        .border_gradient(0.5, high, low);
    let tile = el()
        .size(SIZE, SIZE)
        .radius(ROUND)
        .center()
        .fill(if dark { white(0.07) } else { black(0.045) })
        .child(
            text(letter)
                .font(look::LETTER)
                .color(if dark { white(0.80) } else { black(0.66) }),
        )
        .child(dome)
        .child(rim)
        .a11y_hidden();
    if dark {
        return tile;
    }
    tile.box_shadow(Shadow {
        y: 0.5,
        blur: 1.0,
        color: black(0.08),
        ..Shadow::default()
    })
}

/// What stands behind the words of a line that can be opened.
pub fn arrow(on: &Ground, open: bool) -> El {
    rune::icon(if open { &icons::OPENED } else { &icons::CLOSED }, 16.0)
        .color(on.weak())
        .a11y_hidden()
}

pub fn small(words: impl IntoTextStr, colour: Color) -> El {
    text(words).font(look::SMALL).color(colour)
}

/// The same, as wide as there is room, in as many lines as it needs.
pub fn lines(words: impl IntoTextStr, colour: Color) -> El {
    small(words, colour).wrap().w_full()
}

/// One line in a row of controls or in a list.
pub fn line(words: impl IntoTextStr, colour: Color) -> El {
    text(words).font(look::UI).color(colour)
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

    /// 28 points high, the least that can be pressed, for a row of controls.
    pub fn low(mut self) -> Self {
        self.size = ControlSize::Small;
        self
    }

    /// One of a row of controls: 28 points high, hardly round, and without a ground until it is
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

/// A card; its ground is [`look::Look::panel`].
pub fn card(on: &Ground) -> El {
    col().padding(16.0).gap(12.0).radius(radius::CARD).fill(on.paper)
}

/// A button that opens a list, with what is chosen there on it. The list has the same key.
pub fn drops<M>(
    on: &Ground,
    key: &'static str,
    name: &str,
    value: String,
    open: bool,
    press: impl IntoPressHandler<M>,
) -> El {
    let fill = if open { on.pressed(on.button) } else { on.button };
    let button = row()
        .role("button")
        .label(format!("{value} · {name}"))
        .focusable(true)
        .tab_always(true)
        .h(32.)
        .max_w(176.)
        .shrink()
        .pl(12.)
        .pr(8.)
        .gap(6.)
        .items_center()
        .radius(radius::CONTROL)
        .fill(fill)
        .hover_fill(on.touched(fill))
        .press_fill(on.pressed(fill))
        .on_press(press)
        .child(strong(value, on.ink).truncate().shrink().min_w(0.))
        .child(rune::icon(&icons::UNFOLDED, 14.).color(on.icon_mute()).a11y_hidden());
    Menu::new(key).open(open).trigger(button).build_trigger(&on.kit)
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
                .scroll_bar_styled(on.firm_bar().always_visible());
        }
        col().key(key).w_full().child(text)
    })
}

/// The same without a box and without a bar, for a card that has both. A `command` is in the letters of
/// code.
pub fn told(on: &Ground, key: String, says: &str, command: bool) -> El {
    let colours = [on.ink, on.bad];
    rune::memo(key, (says, command, colours, rune::text::font_epoch()), || {
        coded(on, says, on.ink).font(if command { look::TOOL } else { look::SLASH })
    })
}

/// The characters of a text as they are, or as their codes.
fn coded(on: &Ground, text: &str, ink: Color) -> El {
    let (shown, codes) = plain(text);
    let spans = codes
        .into_iter()
        .map(|(start, end)| Span::new(start, end).color(on.bad).bold())
        .collect();
    honest_text(on, shown, spans, ink)
}

fn honest_text(on: &Ground, shown: String, spans: Vec<Span>, ink: Color) -> El {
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
        .focus_ring(2.0, 2.0, on.focus())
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
    let bar = on
        .firm_bar()
        .thumb(on.mute)
        .thumb_hover(on.ink)
        .track_inset(radius::FIELD);
    scroll.scroll_bar_styled(bar.always_visible())
}

/// The highest a step gets before it scrolls.
const STEP: f32 = 240.0;

/// What a step ran, below it what that printed, and a button for each to copy it. Both are as honest as
/// a command. Whoever draws it keeps it, as it takes time. It has no bar, as in opencode's desktop app,
/// from which it is adapted (MIT, Copyright (c) 2026 Anomaly). `shell` tells that it ran a command.
pub fn step_text(on: &Ground, key: &str, shell: bool, ran: &str, output: &str, copy: [El; 2]) -> El {
    let section = |what: El, copy: El| {
        col()
            .w_full()
            .px(12.0)
            .py(10.0)
            .hover_group()
            .child(what)
            .child(copy.group_opacity(0.0, 1.0).pin(None, Some(4.0), Some(4.0), None))
    };
    let [copy_ran, copy_output] = copy;
    let first = (!ran.is_empty()).then(|| {
        let what = if shell {
            shell_text(on, ran)
        } else {
            coded(on, ran, on.ink)
        };
        section(what.font(look::TOOL), copy_ran)
    });
    let rule = first.is_some();
    let second = (!output.trim().is_empty()).then(|| {
        let what = section(coded(on, output, on.mute).font(look::TOOL), copy_output).fill(on.field);
        let line = rule.then(|| el().w_full().h(0.5).fill(on.border()));
        col().w_full().children(line).child(what)
    });
    col()
        .key(key)
        .role("scrollview")
        .label(on.lang.text(words::COMMAND))
        .focusable(true)
        .w_full()
        .max_h(STEP)
        .radius(radius::CONTROL)
        .clip_rounded(radius::CONTROL)
        .fill(on.paper)
        .border(0.5, on.border())
        .scroll(ScrollSpec { stick_bottom: false })
        .children(first)
        .children(second)
}

/// A command of the shell, coloured. The codes of what nobody would see keep their own colour.
fn shell_text(on: &Ground, command: &str) -> El {
    let (shown, codes) = plain(command);
    let words = Highlighter::builtin().highlight(Some("bash"), &shown);
    let mut spans = look::syntax(on).spans(&words, 0);
    spans.extend(
        codes
            .into_iter()
            .map(|(start, end)| Span::new(start, end).color(on.bad).bold()),
    );
    honest_text(on, shown, spans, on.ink)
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
pub(super) fn is_mark(c: char) -> bool {
    has_code(c) && (c.is_alphabetic() || tone(c))
}

/// A letter, a digit, a mark or a sign. What is none of these is told by its code, also when a font
/// might have it.
pub(crate) fn known(c: char) -> bool {
    !blank(c) && (is_mark(c) || !has_code(c) && (c.is_alphanumeric() || sign(c)))
}

/// Whether nobody would see a character in code, or see something else than what is there: what has no
/// shape, turns its neighbours around, or is a space that is none. A tab is one of these.
pub(crate) fn unseen(c: char) -> bool {
    !matches!(c, ' '..='~') && (blank(c) || has_code(c) && !is_mark(c))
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
