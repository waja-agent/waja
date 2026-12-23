//! The colours, the type and the measures of all screens, and the theme of Rune's own parts made
//! from them. No view names a colour by its value.

use rune::tok::TextStyle;
use rune::{Color, Cx, El, HelpLook, Shadow};
use rune_kit::{
    ButtonMetrics, BySize, DialogMetrics, FieldMetrics, IconButtonMetrics, Kit, MarkdownStyle, MenuMetrics,
    PaletteFocus, PaletteSeed, PopupRowMetrics, Radius, ScrollBarStyle, StateColors, TextAreaMetrics,
};

/// The fonts of all words, in the program itself, so that the desktop and the web look alike. Inter and
/// OpenMono are those of opencode's desktop app. Each has its license beside it in `assets/`.
pub const FONTS: &[&[u8]] = &[
    include_bytes!("../assets/InterVariable.ttf"),
    include_bytes!("../assets/OpenMono-Regular.ttf"),
    include_bytes!("../assets/OpenMono-Bold.ttf"),
    include_bytes!("../assets/OpenMono-Italic.ttf"),
    include_bytes!("../assets/Anuphan.ttf"),
];
/// The families for words and for code. Neither has Thai, so Anuphan stands behind both.
pub const FAMILIES: (&str, &str) = ("Inter, Anuphan", "OpenMono, Anuphan");

// The sizes of type. A line is about one and a half times as high as its letters, which leaves room
// for the vowels and tone marks of Thai above and below.

/// A little more than regular, as opencode sets them.
const PLAIN: f32 = 440.0;

/// Times, numbers, what explains something else.
pub const SMALL: TextStyle = TextStyle::new(13.0, PLAIN).lh(21.0).tracking(-0.04);
/// Everything that is read.
pub const TEXT: TextStyle = TextStyle::new(14.0, PLAIN).lh(22.0);
/// The question or the answer on the island, the name of a card.
pub const HEAD: TextStyle = TextStyle::new(17.0, 600.0).lh(26.0);
/// The name of a page.
pub const TITLE: TextStyle = TextStyle::new(23.0, 600.0).lh(36.0);
/// Commands, paths and what programs say.
pub const CODE: TextStyle = TextStyle::new(13.0, PLAIN).mono().lh(20.0);

pub const SIZES: &[(&str, TextStyle)] = &[
    ("title", TITLE),
    ("head", HEAD),
    ("text", TEXT),
    ("small", SMALL),
    ("code", CODE),
];

/// The same size, for what matters more than its neighbours.
pub const fn strong(style: TextStyle) -> TextStyle {
    TextStyle { weight: 600.0, ..style }
}

/// How round the corners are.
pub mod radius {
    /// What can be pressed in a row of controls.
    pub const CONTROL: f32 = 6.0;
    /// A row that can be chosen, a menu.
    pub const ROW: f32 = 10.0;
    /// A field, a command.
    pub const FIELD: f32 = 12.0;
    pub const CARD: f32 = 16.0;
}

/// `t` of the way from one colour to another, in even steps for the eye.
pub(crate) fn toward(from: Color, to: Color, t: f32) -> Color {
    let (a, b) = (from.to_oklab(), to.to_oklab());
    Color::from_oklab(std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t))
}

/// A ground and everything that is drawn on it. A part takes the ground it stands on, so the same
/// button can be read in the window, in a question and on the island.
#[derive(Clone, Debug)]
pub struct Ground {
    pub lang: crate::language::Language,
    pub paper: Color,
    pub ink: Color,
    /// Words that matter less.
    pub mute: Color,
    /// What lies on the ground and holds something: a field, a command, a message.
    pub field: Color,
    /// Between two things. It never says anything by itself.
    pub line: Color,
    /// Around a text field, which has to be seen before anything is in it.
    pub edge: Color,
    /// Only for what is heard and spoken.
    pub voice: Color,
    /// Only for what waits for the user, with `on_wait` for the words on it. It can be read as a
    /// word itself on the island only.
    pub wait: Color,
    pub on_wait: Color,
    /// Only for what has been done.
    pub good: Color,
    /// Only for what failed or cannot be undone.
    pub bad: Color,
    /// A button that is not the first choice, and the line around it where it lies on its own colour.
    pub button: Color,
    pub button_line: Option<Color>,
    /// For the parts of `rune-kit`: `Markdown`, fields, menus, scroll bars.
    pub kit: Kit,
    pub markdown: MarkdownStyle,
}

impl Ground {
    pub(crate) fn selection(&self) -> Color {
        Color::srgb(if self.kit.dark { 0x6176ff } else { 0x405aff })
    }

    /// A command returned usable results with gaps.
    pub(crate) fn partial(&self) -> Color {
        Color::srgb(if self.kit.dark { 0x91caff } else { 0x155a91 })
    }

    /// Completed permission decisions need contrast on both light and dark chat backgrounds.
    pub(crate) fn blocked(&self) -> Color {
        Color::srgb(if self.kit.dark { 0xf3bf6b } else { 0x885408 })
    }

    /// Tells Rune how to draw what it draws by itself. A view calls it before anything else: words
    /// without a colour are in ink, and what has the keyboard has a ring.
    pub fn begin<S>(&self, cx: &mut Cx<S>) {
        cx.foreground(self.ink);
        cx.focus_ring(2.0, 2.0, self.ink);
    }

    /// The bar of everything that scrolls.
    pub fn bar(&self) -> ScrollBarStyle {
        ScrollBarStyle::from_kit(&self.kit)
            .thumb(toward(self.paper, self.ink, 0.45))
            .thumb_hover(self.mute)
    }

    /// The words that come up beside what the pointer rests on or the keyboard is at. They come at once:
    /// among them is where a link leads, which has to be seen before it is pressed.
    /// In a window that is `wide`.
    pub(crate) fn help(&self, wide: f32) -> HelpLook {
        let (margin, beside) = (8.0, 10.0);
        HelpLook::system(self.kit.dark)
            .fill(self.ink)
            .ink(self.paper)
            .ring(0.0, self.ink)
            .radius(radius::ROW)
            .padding(beside, 6.0)
            .font(SMALL)
            .max_width(Some((wide - 2.0 * (margin + beside)).min(420.0)))
            .margin(margin)
            .delay(0.0)
            .on_focus(true)
    }

    /// The ground of something under the pointer, and of something pressed.
    pub(crate) fn touched(&self, ground: Color) -> Color {
        toward(ground, self.ink, 0.05)
    }

    pub(crate) fn pressed(&self, ground: Color) -> Color {
        toward(ground, self.ink, 0.09)
    }

    /// For a row of controls: its words weigh no more than those around them, and its icons are as
    /// high as its words.
    pub(crate) fn controls(&self) -> Kit {
        let mut kit = self.kit.clone();
        (kit.ty.ui_medium, kit.ty.small_medium) = (SMALL, SMALL);
        if let Some(all) = &mut kit.metrics.button {
            all.small.icon = 16.0;
        }
        if let Some(all) = &mut kit.metrics.icon_button {
            all.small.icon = 16.0;
        }
        kit
    }

    /// What the model writes while it thinks: smaller than an answer, and muted as a whole.
    pub(crate) fn thought(&self) -> MarkdownStyle {
        let style = (1..=6).fold(self.markdown.clone(), |style, level| {
            style.heading_font(level, strong(SMALL))
        });
        style
            .body_font(SMALL)
            .text(self.mute)
            .heading_color(self.mute)
            .strong_color(self.mute)
    }

    /// Behind what the user said.
    pub(crate) fn said(&self) -> Color {
        toward(self.paper, self.ink, if self.kit.dark { 0.14 } else { 0.055 })
    }

    /// Behind a word about how something went, in the colour of that word.
    pub(crate) fn tag(&self, colour: Color) -> Color {
        toward(self.paper, colour, 0.08)
    }

    /// What lies over the conversation, or right below it, a little higher than the paper. The two
    /// shadows are those of opencode's desktop app.
    pub(crate) fn raised(&self, what: El) -> El {
        let (far, near) = if self.kit.dark { (0.3, 0.3) } else { (0.04, 0.08) };
        what.shadow(2.0, 4.0, Color::BLACK.alpha(far)).box_shadow(Shadow {
            y: 1.0,
            blur: 2.0,
            spread: if self.kit.dark { 0.0 } else { -1.0 },
            color: Color::BLACK.alpha(near),
            ..Shadow::default()
        })
    }
}

/// The colours of one ground, before Rune's theme is made from them.
#[derive(Clone, Copy)]
struct Colours {
    paper: u32,
    ink: u32,
    mute: u32,
    field: u32,
    line: u32,
    edge: u32,
    voice: u32,
    good: u32,
    bad: u32,
    button: u32,
    button_line: Option<u32>,
}

/// The same in every theme: it has to be known again at once.
const WAIT: u32 = 0xffc53d;
const ON_WAIT: u32 = 0x241a00;

const LIGHT: Colours = Colours {
    paper: 0xffffff,
    ink: 0x1b1520,
    mute: 0x665d6b,
    field: 0xf6f1f5,
    line: 0xe8e1e8,
    edge: 0x918994,
    voice: 0xc2185b,
    good: 0x2c7a30,
    bad: 0xb3261e,
    button: 0xf6f1f5,
    button_line: None,
};

const DARK: Colours = Colours {
    paper: 0x101010,
    ink: 0xe4e4e4,
    mute: 0xababab,
    field: 0x1e1e1e,
    line: 0x343434,
    edge: 0x696969,
    voice: 0xff6aa3,
    good: 0x45dcb0,
    bad: 0xff8a80,
    button: 0x252525,
    button_line: None,
};

/// Window, mark and reflected light during the entrance.
pub(crate) fn entrance(dark: bool) -> (Color, Color, Color) {
    let palette = if dark { DARK } else { LIGHT };
    let light = if dark { 0x78d7ff } else { 0x407ee8 };
    (Color::srgb(palette.paper), Color::srgb(palette.ink), Color::srgb(light))
}

/// Black, to be one with the notch.
const ISLAND: Colours = Colours {
    paper: 0x000000,
    ink: 0xffffff,
    mute: 0xb0a9b4,
    field: 0x1c1a1f,
    line: 0x2c2930,
    edge: 0x6a656d,
    button: 0x1c1a1f,
    ..DARK
};

impl Colours {
    /// What lies on the window: the menu at its side, a card.
    const fn panel(self) -> Colours {
        Colours {
            paper: self.field,
            field: self.paper,
            button: self.paper,
            ..self
        }
    }

    /// A card that asks the user.
    const fn asking(self, paper: u32, field: u32, line: u32, edge: u32) -> Colours {
        Colours {
            paper,
            field,
            line,
            edge,
            button: paper,
            button_line: Some(self.mute),
            ..self
        }
    }

    fn ground(self, dark: bool) -> Ground {
        let c = Color::srgb;
        let mut on = Ground {
            lang: crate::language::Language::Thai,
            paper: c(self.paper),
            ink: c(self.ink),
            mute: c(self.mute),
            field: c(self.field),
            line: c(self.line),
            edge: c(self.edge),
            voice: c(self.voice),
            wait: c(WAIT),
            on_wait: c(ON_WAIT),
            good: c(self.good),
            bad: c(self.bad),
            button: c(self.button),
            button_line: self.button_line.map(c),
            kit: Kit::neutral(dark),
            markdown: MarkdownStyle::neutral(dark),
        };
        on.kit = kit(&on);
        on.markdown = markdown(&on);
        on
    }
}

/// The heights of what can be pressed. Our own buttons have two: 44, and 36 in a row.
fn by_size<T>(of: impl Fn(f32) -> T) -> BySize<T> {
    BySize {
        mini: of(32.0),
        small: of(32.0),
        regular: of(36.0),
        large: of(44.0),
        extra_large: of(44.0),
    }
}

/// Rune's parts in our colours, our type and our measures.
fn kit(on: &Ground) -> Kit {
    let seed = PaletteSeed {
        bg: on.paper,
        fg: on.ink,
        accent: on.ink,
    };
    let mut kit = Kit::from_palette_focus(seed, PaletteFocus::Ink);
    let c = &mut kit.c;
    for (theirs, ours) in [
        (&mut c.layer_01, on.field),
        (&mut c.bg_button_neutral, on.button),
        (&mut c.surface_weak, on.field),
        (&mut c.text_muted, on.mute),
        (&mut c.text_faint, on.mute),
        (&mut c.text_weak, on.mute),
        (&mut c.icon_muted, on.mute),
        (&mut c.icon_faint, on.mute),
        (&mut c.border_muted, on.line),
        (&mut c.border_base, on.line),
        (&mut c.border_weak, on.line),
        (&mut c.border_strong, on.mute),
    ] {
        *theirs = ours;
    }
    let state = |fg: Color| StateColors {
        bg: on.field,
        fg,
        border: on.line,
        icon: fg,
    };
    c.success = state(on.good);
    c.danger = state(on.bad);
    c.warning = state(on.ink);
    c.info = state(on.ink);
    // Rune would give every ring the colour of a line. A field has an edge instead, so the others
    // get theirs here.
    kit.ring = None;
    let e = &mut kit.elevation;
    for shadows in [&mut e.raised, &mut e.floating, &mut e.overlay, &mut e.button_neutral] {
        for ring in shadows.iter_mut().filter(|s| s.blur == 0.0) {
            ring.color = on.line;
        }
    }
    kit.elevation = kit.elevation.with_input(vec![Shadow {
        spread: 1.0,
        color: on.edge,
        inset: true,
        ..Shadow::default()
    }]);

    let ty = &mut kit.ty;
    (ty.ui, ty.ui_medium, ty.ui_compact) = (SMALL, strong(SMALL), SMALL);
    (ty.body, ty.body_medium) = (TEXT, strong(TEXT));
    (ty.small, ty.small_medium) = (SMALL, strong(SMALL));
    (ty.text_small, ty.text_small_medium) = (SMALL, strong(SMALL));
    (ty.text_xsmall, ty.text_xsmall_medium) = (SMALL, strong(SMALL));
    ty.mono = CODE;

    kit.radius = Radius {
        xs: 4.0,
        sm: 6.0,
        md: radius::ROW,
        lg: radius::FIELD,
        xl: radius::CARD,
    };
    // Nothing to press is lower than 32 points, whatever size one of Rune's parts asks for.
    kit.metrics.button = Some(by_size(|height| ButtonMetrics {
        height,
        padding_x: if height > 40.0 { 18.0 } else { 14.0 },
        radius: height / 2.0,
        icon: ICON,
    }));
    kit.metrics.icon_button = Some(by_size(|size| IconButtonMetrics {
        size,
        radius: size / 2.0,
        icon: ICON,
    }));
    kit.metrics.field = Some(FieldMetrics {
        height: 44.0,
        large_height: 44.0,
        padding_x: 14.0,
        radius: radius::FIELD,
        focus_width: 2.0,
        focus_offset: 0.0,
    });
    // one line of it is as high as a button
    kit.metrics.text_area = Some(TextAreaMetrics {
        style: TEXT,
        padding: 10.0,
    });
    kit.metrics.popup_row = Some(PopupRowMetrics {
        height: 36.0,
        radius: 8.0,
        selected_fill: None,
    });
    kit.metrics.menu = Some(MenuMetrics {
        padding: 6.0,
        separator_above: 6.0,
        separator_below: 6.0,
        border_width: 1.0,
        border_color: Some(on.line),
        fill: Some(on.paper),
        ..MenuMetrics::kit(&kit)
    });
    kit.metrics.dialog = Some(DialogMetrics {
        radius: radius::CARD,
        padding: 20.0,
        title: Some(HEAD),
        fill: Some(on.paper),
        border_color: Some(on.line),
        ..DialogMetrics::kit(&kit)
    });
    kit
}

/// The width and height of an icon. There is one size, so there is one width of line.
pub const ICON: f32 = 20.0;

/// How far the entry of a list stands from the edge of the list.
pub const ENTRY: f32 = 24.0;

/// What a model writes. Colours mean something here, so code has none.
fn markdown(on: &Ground) -> MarkdownStyle {
    let style = MarkdownStyle::from_kit(&on.kit).heading_font(1, HEAD);
    (2..=6)
        .fold(style, |style, level| style.heading_font(level, strong(TEXT)))
        .body_font(TEXT)
        .heading_color(on.ink)
        .strong_weight(600.0)
        .code_block(on.field, on.line)
        .code_block_font(CODE)
        .code_block_radius(radius::FIELD)
        .syntax_highlight(false)
        .list(ENTRY, 4.0)
}

/// All the grounds for a light or a dark system.
#[derive(Clone, Debug)]
pub struct Look {
    pub window: Ground,
    /// The menu at the side, a card.
    pub panel: Ground,
    /// A card that waits for the user.
    pub asking: Ground,
    /// The same in both.
    pub island: Ground,
}

pub fn theme(dark: bool) -> Look {
    let (window, asking) = if dark {
        (DARK, DARK.asking(0x3a2f12, 0x2a210b, 0x54461f, 0x817875))
    } else {
        (LIGHT, LIGHT.asking(0xfff3d1, 0xffffff, 0xeedfb0, 0x918994))
    };
    Look {
        window: window.ground(dark),
        panel: if dark {
            Colours {
                paper: 0x292929,
                edge: 0x737373,
                ..window.panel()
            }
        } else {
            window.panel()
        }
        .ground(dark),
        asking: asking.ground(dark),
        island: island(),
    }
}

/// The field on the island is as round as its corners, with a round button at its end.
fn island() -> Ground {
    let mut on = ISLAND.ground(true);
    on.kit.metrics.field = Some(FieldMetrics {
        height: 52.0,
        large_height: 52.0,
        padding_x: 18.0,
        radius: 26.0,
        focus_width: 2.0,
        focus_offset: 0.0,
    });
    on
}

/// Both looks, made once. Only a view knows whether the system is dark, and it can become so at any
/// time, so the view takes the one of the moment.
#[derive(Clone, Debug)]
pub struct Looks {
    light: Look,
    dark: Look,
}

impl Default for Looks {
    fn default() -> Looks {
        Looks {
            light: theme(false),
            dark: theme(true),
        }
    }
}

impl Looks {
    pub fn set_language(&mut self, language: crate::language::Language) {
        for look in [&mut self.light, &mut self.dark] {
            look.window.lang = language;
            look.panel.lang = language;
            look.asking.lang = language;
            look.island.lang = language;
        }
    }
    pub fn of(&self, dark: bool) -> &Look {
        if dark { &self.dark } else { &self.light }
    }
}
