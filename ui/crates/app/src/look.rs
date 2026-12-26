//! The colours, the type and the measures of all screens, and the theme of Rune's own parts made
//! from them. No view names a colour by its value.
//!
//! The values are those of opencode's desktop app (MIT, Copyright (c) 2026 Anomaly), as they are in its
//! `opencode-ui` crate: the colours of its standard theme, its styles of type and its Markdown.

use rune::color::{srgb_decode, srgb_encode};
use rune::text::FaceWeights;
use rune::tok::TextStyle;
use rune::{Color, Cx, El, FontSmoothing, HelpLook, Shadow};
use rune_kit::syntax::{Syntax, SyntaxTheme};
use rune_kit::{
    ButtonMetrics, BySize, DialogMetrics, FieldMetrics, IconButtonMetrics, Kit, MarkdownStyle, MenuMetrics,
    PaletteFocus, PaletteSeed, PopupRowMetrics, Radius, ScrollBarStyle, StateColors, TableShrink, TextAreaMetrics,
    TooltipAppearance, TooltipStyle,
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
/// The families for words and for code. Neither has Thai, which comes from the system then, as in
/// opencode's desktop app. Where the system has none, Rune finds Anuphan among [`FONTS`].
pub const FAMILIES: (&str, &str) = ("Inter", "OpenMono");
/// The same for a page on the web, which has no fonts but those that it brings along.
pub const WEB_FAMILIES: (&str, &str) = ("Inter, Anuphan", "OpenMono, Anuphan");
/// Which weights each face of the code is for. Without this Rune would make its regular face a little
/// bolder to meet a weight between the two.
pub const FACES: &[FaceWeights] = &[
    FaceWeights {
        family: FAMILIES.1,
        weight: 400.0,
        range: (100.0, 599.0),
    },
    FaceWeights {
        family: FAMILIES.1,
        weight: 700.0,
        range: (600.0, 900.0),
    },
];

/// Tells Rune which face is for which weight, and that no short word stands alone in the last line of a
/// paragraph. It has to be told before the first text is laid out.
pub fn letters() {
    rune::text::set_face_weights(FACES);
    rune::text::set_pretty_wrap(true);
}

/// How the edges of letters are drawn: as everywhere, but on a Mac without what makes them heavier
/// there, as opencode's desktop app does.
pub fn smoothing() -> FontSmoothing {
    match FontSmoothing::default() {
        FontSmoothing::On => FontSmoothing::Off,
        other => other,
    }
}

// The sizes of type. What is read in many lines has lines of about one and a half times the height of
// its letters, which leaves room for the vowels and tone marks of Thai above and below.

/// A little more than regular, as opencode sets them.
const PLAIN: f32 = 440.0;
/// For a name among words that weigh less.
const MEDIUM: f32 = 530.0;

/// One line in a row of controls, a list or a menu.
pub const UI: TextStyle = TextStyle::new(13.0, PLAIN).lh(16.0).tracking(-0.04);
/// What explains something else, in as many lines as it needs.
pub const SMALL: TextStyle = TextStyle::new(13.0, PLAIN).lh(21.0).tracking(-0.04);
/// What the model writes.
pub const TEXT: TextStyle = TextStyle::new(14.0, PLAIN).lh(22.4);
/// What the user writes, in the field and in its bubble.
pub const BUBBLE: TextStyle = TextStyle::new(14.0, PLAIN).lh(21.0);
/// What the model thinks.
pub const THOUGHT: TextStyle = TextStyle::new(13.0, PLAIN).lh(20.0);
/// Times and numbers under a message.
pub const META: TextStyle = TextStyle::new(12.0, PLAIN).lh(18.0).tracking(0.05);
/// A word about how something went.
pub const TAG: TextStyle = TextStyle::new(11.0, MEDIUM).lh(16.0).tracking(0.04);
/// The question or the answer on the island, the name of a card.
pub const HEAD: TextStyle = TextStyle::new(17.0, 600.0).lh(28.0);
/// The first heading in what a model writes.
const HEADING: TextStyle = HEAD.lh(25.5);
/// The name of a page.
pub const TITLE: TextStyle = TextStyle::new(23.0, 600.0).lh(36.0);
/// The pages beside the chat.
pub const NAV: TextStyle = TextStyle::new(13.0, PLAIN).lh(16.0);
/// The letter on the badge of a project.
pub const LETTER: TextStyle = TextStyle::new(11.0, 560.0).lh(16.0);
/// The slash between two names.
pub const SLASH: TextStyle = TextStyle::new(13.0, PLAIN).lh(20.0).tracking(-0.04);
/// The name of a file that is sent with a message, and what it is.
pub const CARD: TextStyle = TextStyle::new(11.0, PLAIN).lh(14.0).tracking(0.05);
/// The name of a button below a question.
pub const PRESS: TextStyle = TextStyle::new(13.0, MEDIUM)
    .lh(20.0)
    .tracking(-0.04)
    .features("\"tnum\"");
/// A question of the model.
pub const ASK: TextStyle = TextStyle::new(13.0, MEDIUM).lh(16.0);
/// The same in the conversation once it is answered, and its answer.
pub const ANSWERED: TextStyle = UI.lh(20.0);
/// What an answer to it means.
pub const MEANS: TextStyle = TextStyle::new(12.0, PLAIN).lh(16.0).tracking(0.05);
/// How many questions wait.
pub const COUNT: TextStyle = TextStyle::new(12.0, PLAIN).lh(20.0).features("\"tnum\"");
/// The number of an answer, on a little key.
pub const KEY: TextStyle = TextStyle::new(10.0, MEDIUM)
    .lh(10.0)
    .tracking(0.05)
    .features("\"tnum\", \"lnum\"");
/// How often a call was repeated, on a tag.
pub const TIMES: TextStyle = TextStyle::new(11.0, MEDIUM)
    .mono()
    .lh(11.0)
    .features("\"tnum\", \"lnum\"");
/// Code in an answer.
pub const CODE: TextStyle = TextStyle::new(13.0, PLAIN).mono().lh(20.0);
/// Commands and what programs say.
pub const TOOL: TextStyle = TextStyle::new(13.0, PLAIN).mono().lh(20.0).tracking(-0.04);

/// The lines of a file that changed.
pub const LINES_OF_CODE: TextStyle = CODE.lh(24.0);
/// The path of a file, a word about what became of it, and how many lines came and went.
pub const PATH: TextStyle = UI.lh(19.5);
pub const CHANGE: TextStyle = TextStyle::new(13.0, MEDIUM).lh(19.5).tracking(-0.04);
pub const COUNTS: TextStyle = TextStyle::new(14.0, 400.0).mono().lh(21.0);

/// The page of what fills the context: how full it is, the head of a part, a number beside a name, one
/// below a chart, and those on a tile.
pub const FULL: TextStyle = TextStyle::new(16.0, MEDIUM).lh(20.0).tracking(-0.04).features(TABULAR);
pub const PART: TextStyle = TextStyle::new(12.0, PLAIN).lh(16.0).tracking(-0.02);
pub const TOKENS: TextStyle = UI.features(TABULAR);
pub const MICRO: TextStyle = TextStyle::new(11.0, PLAIN).lh(14.0).tracking(0.02).features(TABULAR);
pub const TILE: TextStyle = TextStyle::new(11.0, MEDIUM).lh(14.0).tracking(-0.02);
pub const TILE_SHARE: TextStyle = TextStyle::new(14.0, MEDIUM).lh(16.0).tracking(-0.03).features(TABULAR);
/// The text of a piece of a request.
pub const RAW: TextStyle = TextStyle::new(12.0, PLAIN).mono().lh(20.0);
const TABULAR: &str = "\"tnum\"";

/// Of what is read in more than one line.
pub const SIZES: &[(&str, TextStyle)] = &[
    ("title", TITLE),
    ("head", HEAD),
    ("text", TEXT),
    ("bubble", BUBBLE),
    ("small", SMALL),
    ("thought", THOUGHT),
    ("code", CODE),
    ("tool", TOOL),
];
/// Of what stands alone in its line.
pub const LINES: &[(&str, TextStyle)] = &[("ui", UI), ("meta", META), ("tag", TAG)];

/// The same size, for what matters more than its neighbours.
pub const fn strong(style: TextStyle) -> TextStyle {
    TextStyle { weight: 600.0, ..style }
}

/// The same size, for a name in a row of controls.
pub(crate) const fn medium(style: TextStyle) -> TextStyle {
    TextStyle {
        weight: MEDIUM,
        ..style
    }
}

/// How round the corners are.
pub mod radius {
    /// What is pressed inside of something else: a copy button, a line that opens.
    pub const SMALL: f32 = 4.0;
    /// What can be pressed in a row of controls.
    pub const CONTROL: f32 = 6.0;
    /// The field, a bubble, a row that can be chosen.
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

/// `top` at `part` of its strength over an opaque ground, as a screen mixes them.
pub(crate) fn over(ground: Color, top: Color, part: f32) -> Color {
    let mix = |below: f32, above: f32| {
        srgb_decode(((part * srgb_encode(above) + (1.0 - part) * srgb_encode(below)) * 255.0).round() / 255.0)
    };
    Color {
        r: mix(ground.r, top.r),
        g: mix(ground.g, top.g),
        b: mix(ground.b, top.b),
        a: 1.0,
    }
}

/// The colour of a part of a request, that of its icon, and the ground of its tile.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Tint {
    pub dot: Color,
    pub icon: Color,
    pub fill: Color,
}

/// How far two opaque colours stand out from each other, as WCAG 2 counts it.
pub(crate) fn contrast(a: Color, b: Color) -> f32 {
    let light = |c: Color| 0.2126 * c.r + 0.7152 * c.g + 0.0722 * c.b;
    let (a, b) = (light(a), light(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// `front` as far `toward` another colour as it takes to stand out from `back` by `least`.
fn readable(front: Color, back: Color, toward: Color, least: f32) -> Color {
    if contrast(front, back) >= least {
        return front;
    }
    let (mut low, mut high, mut best) = (0.0, 1.0, toward);
    for _ in 0..10 {
        let part = (low + high) / 2.0;
        let mixed = over(front, toward, part);
        if contrast(mixed, back) >= least {
            (best, high) = (mixed, part);
        } else {
            low = part;
        }
    }
    best
}

/// How a line is drawn that came to a file or went from it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Changed {
    pub ground: Color,
    /// The bar at its edge, and its number.
    pub bar: Color,
    /// Behind the words in it that differ, and their ink.
    pub words: Color,
    pub ink: Color,
    /// A word about a whole file.
    pub mark: Color,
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
    /// Words that matter least: how long something took, what an empty field says.
    pub faint: Color,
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
    /// One of two colours: that for a light ground or that for a dark one.
    fn either(&self, light: u32, dark: u32) -> Color {
        Color::srgb(if self.kit.dark { dark } else { light })
    }

    /// Black on a light ground and white on a dark one, of which lines and what lies under the pointer
    /// are made.
    fn shade(&self) -> Color {
        if self.kit.dark { Color::WHITE } else { Color::BLACK }
    }

    /// What is chosen among others, and a session with something new.
    pub(crate) fn selection(&self) -> Color {
        self.either(0x3b5cf6, 0x3b5cf6)
    }

    /// A command returned usable results with gaps.
    pub(crate) fn partial(&self) -> Color {
        self.either(0x3250df, 0x7698fd)
    }

    /// A file in an answer that a press shows.
    pub(crate) fn path(&self) -> Color {
        self.either(0x2c47c8, 0xc3d4fd)
    }

    /// Completed permission decisions need contrast on both light and dark chat backgrounds.
    pub(crate) fn blocked(&self) -> Color {
        self.either(0x885408, 0xf2cf76)
    }

    /// Icons: one that matters, one that does not, and one that is hardly there.
    pub(crate) fn icon(&self) -> Color {
        self.either(0x3a3a3a, 0xdbdbdb)
    }

    pub(crate) fn icon_mute(&self) -> Color {
        self.either(0x808080, 0x808080)
    }

    pub(crate) fn icon_faint(&self) -> Color {
        self.either(0xaeaeae, 0x5c5c5c)
    }

    /// The arrow of what opens, and code that no token colours.
    pub(crate) fn weak(&self) -> Color {
        self.either(0x6f6f6f, 0xa0a0a0)
    }

    /// Around the keyboard's place.
    pub(crate) fn focus(&self) -> Color {
        self.either(0x7698fd, 0xa2bcff)
    }

    /// Lines that let their ground through: around a card, inside of one, and where one has to be seen.
    pub(crate) fn border(&self) -> Color {
        self.shade().alpha(0.102)
    }

    pub(crate) fn soft_border(&self) -> Color {
        self.shade().alpha(0.078)
    }

    pub(crate) fn firm_border(&self) -> Color {
        self.shade().alpha(0.2)
    }

    /// Under the pointer, and pressed or chosen, over whatever lies below.
    pub(crate) fn hover(&self) -> Color {
        self.shade().alpha(if self.kit.dark { 0.059 } else { 0.039 })
    }

    pub(crate) fn press(&self) -> Color {
        self.shade().alpha(if self.kit.dark { 0.102 } else { 0.078 })
    }

    /// Under the pointer where that only hints that something opens.
    pub(crate) fn hardly(&self) -> Color {
        let whole = self.hover();
        whole.alpha(whole.a / 2.0)
    }

    /// Behind code, that under the pointer, and where some of its lines are left out.
    pub(crate) fn code(&self) -> Color {
        self.either(0xfcfcfc, 0x151515)
    }

    pub(crate) fn over_code(&self) -> Color {
        self.either(0xf3f3f3, 0x262626)
    }

    pub(crate) fn between(&self) -> Color {
        self.either(0xf6f6f6, 0x1e1e1e)
    }

    /// A line of code that `came`, or one that went.
    pub(crate) fn changed(&self, came: bool) -> Changed {
        let (line, word) = if self.kit.dark { (0.1, 0.4) } else { (0.05, 0.2) };
        let [below, bright, bar, ink, mark] = if came {
            [
                self.either(0x49c970, 0x198b43),
                self.either(0x49c970, 0x49c970),
                self.either(0x1d783c, 0x96e3a6),
                self.either(0x14361d, 0xfafafa),
                self.either(0x167517, 0xc4ffc0),
            ]
        } else {
            [
                self.either(0xf1484f, 0xf1484f),
                self.either(0xf1484f, 0xf1484f),
                self.either(0xb82d35, 0xf17471),
                self.either(0x461516, 0xfafafa),
                self.either(0xfa3012, 0xec2f14),
            ]
        };
        let ground = over(self.code(), below, line);
        Changed {
            ground,
            bar,
            words: over(ground, bright, word),
            ink,
            mark,
        }
    }

    /// The heads of the lists beside the chat.
    pub(crate) fn heading(&self) -> Color {
        self.either(0x717171, 0x808080)
    }

    /// The name of the app over the field of a new chat: its strokes, and what they enclose.
    pub(crate) fn wordmark(&self) -> (Color, Color) {
        const HARDLY: f32 = 0.16;
        let inside = self.either(0x8f8f8f, 0x343434);
        let inside = if self.kit.dark { inside } else { inside.alpha(0.3) };
        (
            self.either(0x8f8f8f, 0x7e7e7e).alpha(HARDLY),
            inside.alpha(inside.a * HARDLY),
        )
    }

    /// The button that sends a message, and the glyph on it.
    pub(crate) fn plate(&self) -> (Color, Color) {
        (self.either(0x242424, 0xdbdbdb), self.either(0xffffff, 0x161616))
    }

    /// The paper of the window, and the first layer over it, on whatever ground this is.
    pub(crate) fn base(&self) -> Color {
        self.either(LIGHT.paper, DARK.paper)
    }

    pub(crate) fn first(&self) -> Color {
        self.either(LIGHT.field, DARK.field)
    }

    /// The sign before a request for permission.
    pub(crate) fn warning(&self) -> Color {
        self.either(0xcb9f34, 0xf2cf76)
    }

    /// Words for what is allowed without asking.
    pub(crate) fn risk(&self) -> Color {
        self.either(0xb84c0c, 0xe36c21)
    }

    /// The little key with the number of an answer, and one that is `picked`.
    pub(crate) fn key(&self, picked: bool) -> Color {
        let part = match (picked, self.kit.dark) {
            (false, false) => 0.062,
            (false, true) => 0.082,
            (true, false) => 0.098,
            (true, true) => 0.135,
        };
        self.ink.alpha(part)
    }

    /// The tick on what is chosen.
    pub(crate) fn tick(&self) -> Color {
        self.either(0xfafafa, 0xfafafa)
    }

    /// The fourth layer over the paper: the part of a ring that is still free.
    pub(crate) fn fourth(&self) -> Color {
        self.either(0xdbdbdb, 0x5c5c5c)
    }

    /// The second layer over the paper: a bubble, the number on a folded group.
    pub(crate) fn second(&self) -> Color {
        self.either(0xf2f2f2, 0x2e2e2e)
    }

    /// The third layer over the paper: the part of a bar that is not full.
    pub(crate) fn third(&self) -> Color {
        self.either(0xeeeeee, 0x3a3a3a)
    }

    /// The colours of one part of a request, by the name of its category.
    ///
    /// The colours and how they are mixed are those of the context tab of opencode's desktop app (MIT,
    /// Copyright (c) 2026 Anomaly).
    pub(crate) fn share(&self, kind: &str) -> Tint {
        const ORANGE: u32 = 0xee7330;
        let dark = self.kit.dark;
        let paper = self.base();
        let (first, second) = (self.first(), self.second());
        let ink = self.either(LIGHT.ink, DARK.ink);
        let mute = self.either(LIGHT.mute, DARK.mute);
        let faint = self.either(LIGHT.faint, DARK.faint);
        let lift = if dark { ink } else { Color::srgb(LIGHT.ink) };
        let ground = if dark { over(first, second, 0.45) } else { first };
        // a colour, how far it is lifted, and how much of it the ground of a tile takes
        let tone = |seed: Color, up: f32, wash: f32| {
            let (up, wash) = if dark { (up, wash) } else { (up * 0.25, wash * 0.7) };
            let dot = over(seed, lift, up);
            (dot, over(ground, dot, wash))
        };
        let info = self.partial();
        let cyan = Color::srgb(0x0096b8);
        let (dot, fill) = match kind {
            "shell" => tone(self.either(LIGHT.good, DARK.good), 0.1, 0.13),
            "team" => tone(Color::srgb(0x623be2), 0.42, 0.14),
            "code" => tone(over(mute, info, 0.35), 0.12, 0.11),
            "files" => tone(info, 0.12, 0.13),
            "tools" => tone(cyan, 0.4, 0.14),
            "skills" => tone(Color::srgb(0xe4429e), 0.42, 0.15),
            "rules_global" => tone(Color::srgb(ORANGE), 0.38, 0.15),
            "rules" => tone(Color::srgb(0xe7af36), 0.34, 0.14),
            "catalog" => tone(Color::srgb(0x3250df), 0.4, 0.13),
            "media" => tone(Color::srgb(ORANGE), 0.28, 0.12),
            "summary" => tone(over(mute, cyan, 0.22), 0.2, 0.1),
            "notices" => tone(over(faint, mute, 0.5), 0.15, 0.08),
            "messages" => (over(ink, mute, 0.35), over(second, ink, if dark { 0.08 } else { 0.06 })),
            "thinking" => {
                let warning = self.warning();
                (
                    over(warning, lift, if dark { 0.25 } else { 0.1 }),
                    over(first, warning, if dark { 0.12 } else { 0.09 }),
                )
            }
            "system" => (faint, second),
            _ => (faint, over(paper, first, if dark { 0.85 } else { 0.65 })),
        };
        // the light on a tile lies behind its icon
        let behind = if dark { over(fill, Color::WHITE, 0.06) } else { fill };
        let least = match kind {
            "messages" => 6.8,
            "summary" => 6.0,
            "system" | "notices" => 5.8,
            _ => 6.4,
        };
        Tint {
            dot,
            icon: readable(dot, behind, lift, least),
            fill,
        }
    }

    /// Tells Rune how to draw what it draws by itself. A view calls it before anything else: words
    /// without a colour are in ink, and what has the keyboard has a ring.
    pub fn begin<S>(&self, cx: &mut Cx<S>) {
        cx.foreground(self.ink);
        cx.focus_ring(2.0, 2.0, self.focus());
    }

    /// The bar of everything that scrolls: thin, and there only while the pointer is over what scrolls or
    /// while it does, as in opencode's desktop app. It covers what lies at the edge, so it goes again also
    /// where the system shows all of its own.
    pub fn bar(&self) -> ScrollBarStyle {
        ScrollBarStyle::scroll_view(&self.kit)
            .thumb(self.soft_border())
            .thumb_hover(self.firm_border())
    }

    /// The bar of what has to say that it goes on. It has room of its own.
    pub fn firm_bar(&self) -> ScrollBarStyle {
        ScrollBarStyle::from_kit(&self.kit)
            .thumb(toward(self.paper, self.ink, 0.45))
            .thumb_hover(self.mute)
    }

    /// The words that come up beside what the pointer rests on or the keyboard is at. They come at once:
    /// among them is where a link leads, which has to be seen before it is pressed.
    /// In a window that is `wide`.
    pub(crate) fn help(&self, wide: f32) -> HelpLook {
        let (margin, beside) = (8.0, 6.0);
        TooltipStyle::from_kit(&self.kit, TooltipAppearance::Compact)
            .padding(beside, 4.0)
            .font(UI)
            .help_look()
            .max_width(Some((wide - 2.0 * (margin + beside)).min(420.0)))
            .margin(margin)
            .delay(0.0)
            .on_focus(true)
    }

    /// The ground of something under the pointer, and of something pressed or chosen.
    pub(crate) fn touched(&self, ground: Color) -> Color {
        let top = self.hover();
        over(ground, top.alpha(1.0), top.a)
    }

    pub(crate) fn pressed(&self, ground: Color) -> Color {
        let top = self.press();
        over(ground, top.alpha(1.0), top.a)
    }

    /// For a row of controls: its words weigh no more than those around them, and its icons are as
    /// high as its words.
    pub(crate) fn controls(&self) -> Kit {
        let mut kit = self.kit.clone();
        (kit.ty.ui_medium, kit.ty.small_medium) = (UI, UI);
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
            style.heading_font(level, medium(THOUGHT))
        });
        style
            .body_font(THOUGHT)
            .text(self.mute)
            .heading_color(self.mute)
            .strong_color(self.mute)
    }

    /// Behind what the user said.
    pub(crate) fn said(&self) -> Color {
        self.second()
    }

    /// What the user said, if it is Markdown: as an answer, but closer together to fit its bubble.
    pub(crate) fn bubble(&self) -> MarkdownStyle {
        let behind = if self.kit.dark { 0.11 } else { 0.085 };
        let head = |size: f32, weight: f32| TextStyle::new(size, weight).lh(21.0);
        self.markdown
            .clone()
            .body_font(BUBBLE)
            .heading_font(1, head(15.0, 670.0))
            .heading_font(2, head(14.0, 670.0))
            .heading_font(3, head(14.0, 600.0))
            .heading_font(4, head(13.0, 600.0))
            .inline_code_bg(self.ink.alpha(behind))
            .paragraph_margin(0.0, 8.0)
            .heading_margin(1, 12.0, 4.0)
            .heading_margin(2, 10.0, 4.0)
            .heading_margin(3, 8.0, 3.0)
            .heading_margin(4, 8.0, 2.0)
            .list(20.0, 3.0)
            .list_nested_indent(14.0, 22.0)
            .list_margin(4.0, 8.0)
            .quote_margin(6.0, 8.0)
            .code_margin(6.0, 8.0)
            .code_block_padding(10.0, 8.0)
            .table_margin(6.0, 8.0)
            .rule_margin(10.0, 10.0)
            .image_margin(8.0, 8.0)
    }

    /// Behind a word about how something went, if it is `bad`, and otherwise.
    pub(crate) fn tag(&self, bad: bool) -> Color {
        if bad {
            return self.either(0xfceceb, 0x461516);
        }
        over(self.paper, self.ink, if self.kit.dark { 0.058 } else { 0.065 })
    }

    /// The colour of what lies higher than its ground: the field for a message, the way to its end.
    pub(crate) fn sheet(&self) -> Color {
        if self.kit.dark { self.field } else { self.paper }
    }

    /// The colour of an agent for its name in a text.
    pub(crate) fn called(&self, tint: Color) -> Color {
        readable(tint, self.paper, self.ink, 4.5)
    }

    /// A word about how something stands, in a colour that says so: the ground behind it, and the word.
    pub(crate) fn state(&self, tint: Color) -> (Color, Color) {
        let ground = over(self.paper, tint, if self.kit.dark { 0.16 } else { 0.1 });
        (ground, readable(tint, ground, self.ink, 4.5))
    }

    /// What lies a little higher than its ground: the field, a card.
    pub(crate) fn raised(&self, what: El) -> El {
        self.lifted(what, 2.0)
    }

    /// Two shadows, a thin ring and, in the dark, light on the upper edge.
    fn lifted(&self, what: El, far: f32) -> El {
        self.shadows(far).into_iter().fold(what, El::box_shadow)
    }

    fn shadows(&self, far: f32) -> [Shadow; 4] {
        let dark = self.kit.dark;
        let near = far / 2.0;
        let (low, high) = if dark { (0.302, 0.302) } else { (0.039, 0.078) };
        let ring = if dark {
            Color::WHITE.alpha(0.161)
        } else {
            Color::BLACK.alpha(0.122)
        };
        let light = if dark { 0.059 } else { 0.0 };
        [
            Shadow {
                y: far,
                blur: 2.0 * far,
                color: Color::BLACK.alpha(low),
                ..Shadow::default()
            },
            Shadow {
                y: near,
                blur: 2.0 * near,
                spread: if far > 2.0 || dark { 0.0 } else { -1.0 },
                color: Color::BLACK.alpha(high),
                ..Shadow::default()
            },
            Shadow {
                spread: 0.5,
                color: ring,
                ..Shadow::default()
            },
            Shadow {
                y: -0.5,
                color: Color::WHITE.alpha(light),
                ..Shadow::default()
            },
        ]
    }
}

/// The colours of one ground, before Rune's theme is made from them.
#[derive(Clone, Copy)]
struct Colours {
    paper: u32,
    ink: u32,
    mute: u32,
    faint: u32,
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

// Lines are those of opencode on the paper of the window. An edge is as soft as one can be that is seen
// at once.

const LIGHT: Colours = Colours {
    paper: 0xffffff,
    ink: 0x161616,
    mute: 0x5c5c5c,
    faint: 0x808080,
    field: 0xfafafa,
    line: 0xe5e5e5,
    edge: 0x8f8f8f,
    voice: 0xc2185b,
    good: 0x198b43,
    bad: 0xb82d35,
    button: 0xf2f2f2,
    button_line: None,
};

const DARK: Colours = Colours {
    paper: 0x161616,
    ink: 0xfafafa,
    mute: 0xaeaeae,
    faint: 0x808080,
    field: 0x242424,
    line: 0x2e2e2e,
    edge: 0x6f6f6f,
    voice: 0xff6aa3,
    good: 0x6bd586,
    bad: 0xf17471,
    button: 0x2e2e2e,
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
    bad: 0xff8a80,
    button: 0x1c1a1f,
    ..DARK
};

impl Colours {
    /// A card that lies on the window.
    const fn panel(self) -> Colours {
        Colours {
            paper: self.field,
            field: self.paper,
            button: self.paper,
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
            faint: c(self.faint),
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

/// The heights of what can be pressed. Our own buttons have three: 44, 36 in a row, and 28 in a row
/// of controls, as in opencode's desktop app.
fn by_size<T>(of: impl Fn(f32) -> T) -> BySize<T> {
    BySize {
        mini: of(28.0),
        small: of(28.0),
        regular: of(36.0),
        large: of(44.0),
        extra_large: of(44.0),
    }
}

/// How round a button is that is so high.
fn corner(height: f32) -> f32 {
    if height > 40.0 { 8.0 } else { radius::CONTROL }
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
        (&mut c.text_faint, on.faint),
        (&mut c.text_weak, on.mute),
        (&mut c.icon_muted, on.icon_mute()),
        (&mut c.icon_faint, on.icon_faint()),
        (&mut c.border_focus, on.focus()),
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
    e.raised = on.shadows(2.0).into();
    e.floating = on.shadows(8.0).into();
    e.overlay = on.shadows(16.0).into();
    for ring in e.button_neutral.iter_mut().filter(|s| s.blur == 0.0) {
        ring.color = on.line;
    }
    kit.elevation = kit.elevation.with_input(vec![Shadow {
        spread: 1.0,
        color: on.edge,
        inset: true,
        ..Shadow::default()
    }]);

    let ty = &mut kit.ty;
    (ty.ui, ty.ui_medium, ty.ui_compact) = (UI, medium(UI), UI);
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
    // Nothing to press is lower than 28 points, whatever size one of Rune's parts asks for.
    kit.metrics.button = Some(by_size(|height| ButtonMetrics {
        height,
        padding_x: if height > 40.0 { 18.0 } else { 12.0 },
        radius: corner(height),
        icon: ICON,
    }));
    kit.metrics.icon_button = Some(by_size(|size| IconButtonMetrics {
        size,
        radius: corner(size),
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
        height: 28.0,
        radius: radius::SMALL,
        selected_fill: None,
    });
    kit.metrics.menu = Some(MenuMetrics {
        separator_above: 4.0,
        separator_below: 4.0,
        check_color: Some(on.icon()),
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

/// How far a list stands in from the one that it is a part of.
pub const ENTRY: f32 = 28.0;

/// What a model writes.
fn markdown(on: &Ground) -> MarkdownStyle {
    let style = MarkdownStyle::from_kit(&on.kit)
        .text(on.ink)
        .muted(on.mute)
        .link(on.either(0x3b5cf6, 0xa2bcff))
        .link_underline(Color::TRANSPARENT)
        .link_hover(on.either(0x0b34f4, 0xc3d4fd))
        .inline_code_bg(on.ink.alpha(0.08))
        .inline_code_font(1.0, MEDIUM)
        .inline_code_pad(4.0)
        .code_block(on.code(), on.border())
        .code_block_text(on.weak())
        .plain_code_text(on.mute)
        .shell_code(on.code(), on.soft_border(), on.ink)
        .quote(on.border(), 0.5, 8.0, on.mute)
        .rule(on.soft_border())
        .rule_margin(20.0, 20.0)
        .body_font(TEXT)
        .heading_font(1, HEADING)
        .heading_font(2, TextStyle::new(15.0, 600.0).lh(22.5))
        .heading_font(3, TextStyle::new(14.0, 670.0).lh(21.0))
        .heading_font(4, medium(BUBBLE))
        .list(32.0, 8.0)
        .list_markers_outside(true)
        .list_nested_indent(16.0, ENTRY)
        .task_checkbox(
            13.0,
            2.0,
            12.0,
            Some(4.0),
            on.either(0xd2d2d2, 0x757575),
            on.either(0xffffff, 0x3b3b3b),
            on.either(0xf9f9f9, 0x3b3b3b),
            on.either(0xd1d1d1, 0x626262),
        )
        .code_scroll_bar(on.bar())
        .table_scroll_bar(on.soft_border(), on.firm_border())
        .link_icons(14.0, 4.0)
        .code_block_font(CODE)
        .syntax_highlight(true)
        .syntax_theme(syntax(on));
    table(on, style)
}

/// The colours of code.
pub(crate) fn syntax(on: &Ground) -> SyntaxTheme {
    [
        (Syntax::Comment, on.mute),
        (Syntax::String, on.either(0x198b43, 0x96e3a6)),
        (Syntax::Keyword, on.either(0xc83d8b, 0xf799c6)),
        (Syntax::Function, on.either(0xc83d8b, 0xf799c6)),
        (Syntax::Heading, on.either(0xc83d8b, 0xf799c6)),
        (Syntax::Attribute, on.either(0xd16427, 0xffc1a4)),
        (Syntax::Type, on.either(0x5230c2, 0x9e99f7)),
        (Syntax::Number, on.either(0x007b80, 0x93e9f6)),
        (Syntax::Punctuation, on.either(0x6f6f6f, 0x707070)),
        (Syntax::Operator, on.either(0x6f6f6f, 0x707070)),
        (Syntax::Property, on.either(0x171717, 0xededed)),
        (Syntax::Variable, on.either(0x171717, 0xededed)),
        (Syntax::Parameter, on.weak()),
        (Syntax::Regex, on.weak()),
        (Syntax::Link, on.either(0x8c1896, 0xfacffe)),
        (Syntax::Inserted, on.good),
        (Syntax::Deleted, on.bad),
    ]
    .into_iter()
    .fold(SyntaxTheme::from_kit(&on.kit), |theme, (kind, colour)| {
        theme.with(kind, colour)
    })
    .with_weight(Syntax::Heading, 700.0)
}

/// A table is a tray that holds the heads, and in it a sheet with the rows. It is as wide as what it
/// says.
fn table(on: &Ground, style: MarkdownStyle) -> MarkdownStyle {
    let dark = on.kit.dark;
    let sheet = [
        Shadow {
            y: 1.0,
            blur: 3.0,
            color: Color::BLACK.alpha(if dark { 0.34 } else { 0.06 }),
            ..Shadow::default()
        },
        Shadow {
            spread: 0.5,
            color: on.ink.alpha(if dark { 0.13 } else { 0.11 }),
            ..Shadow::default()
        },
    ];
    let around = if dark { Color::TRANSPARENT } else { on.ink.alpha(0.04) };
    style
        .table_frame(on.field, around, 3.0)
        .table_body(on.paper, 3.0, &sheet)
        .table_rules(on.soft_border())
        .table_header_text(on.mute)
        .table_header_weight(520.0)
        .table_header_pad(12.0, 7.0)
        .table_cell_padding(12.0, 9.0)
        .table_font(UI.lh(18.0))
        .table_tabular_figures(true)
        .table_shrink(TableShrink::Proportional)
        .table_fade(16.0)
        .table_full_width(false)
        .table_column_align(true)
        .table_row_hover(None)
        .table_margin(16.0, 16.0)
}

/// All the grounds for a light or a dark system.
#[derive(Clone, Debug)]
pub struct Look {
    pub window: Ground,
    /// What the sheets of the window lie on, with the menu at its side.
    pub side: Ground,
    /// A card on the window.
    pub panel: Ground,
    /// The box in which the user writes. In the dark it is lighter than its sheet, as little is seen
    /// of a shadow there.
    pub write: Ground,
    /// The same in both.
    pub island: Ground,
}

pub fn theme(dark: bool) -> Look {
    let (window, side) = if dark {
        (
            DARK,
            Colours {
                paper: 0x080808,
                field: 0x161616,
                mute: 0x808080,
                line: 0x212121,
                edge: 0x656565,
                button: 0x161616,
                ..DARK
            },
        )
    } else {
        (
            LIGHT,
            Colours {
                mute: 0x737373,
                ..LIGHT.panel()
            },
        )
    };
    let panel = if dark {
        Colours {
            line: 0x3a3a3a,
            button: 0x2e2e2e,
            faint: 0x929292,
            ..window.panel()
        }
    } else {
        window.panel()
    };
    let write = if dark { panel } else { window };
    Look {
        window: window.ground(dark),
        side: side.ground(dark),
        panel: panel.ground(dark),
        write: write.ground(dark),
        island: island(),
    }
}

/// The field on the island is as round as its corners, with a round button at its end, and so are all
/// of its buttons.
fn island() -> Ground {
    let mut on = ISLAND.ground(true);
    if let Some(all) = &mut on.kit.metrics.button {
        for one in [
            &mut all.mini,
            &mut all.small,
            &mut all.regular,
            &mut all.large,
            &mut all.extra_large,
        ] {
            one.radius = one.height / 2.0;
        }
    }
    if let Some(all) = &mut on.kit.metrics.icon_button {
        for one in [
            &mut all.mini,
            &mut all.small,
            &mut all.regular,
            &mut all.large,
            &mut all.extra_large,
        ] {
            one.radius = one.size / 2.0;
        }
    }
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
/// time, so the view takes the one of the moment. They are large, so they are not kept in what holds
/// them, which would have to be moved with them.
#[derive(Clone, Debug)]
pub struct Looks {
    light: Box<Look>,
    dark: Box<Look>,
}

impl Default for Looks {
    fn default() -> Looks {
        Looks {
            light: Box::new(theme(false)),
            dark: Box::new(theme(true)),
        }
    }
}

impl Looks {
    pub fn set_language(&mut self, language: crate::language::Language) {
        for look in [&mut self.light, &mut self.dark] {
            look.window.lang = language;
            look.side.lang = language;
            look.panel.lang = language;
            look.write.lang = language;
            look.island.lang = language;
        }
    }
    pub fn of(&self, dark: bool) -> &Look {
        if dark { &self.dark } else { &self.light }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_part_of_a_request_has_a_colour_of_its_own_and_an_icon_that_is_seen() {
        let kinds = [
            "thinking",
            "summary",
            "shell",
            "team",
            "code",
            "files",
            "tools",
            "media",
            "messages",
            "notices",
            "skills",
            "catalog",
            "rules",
            "rules_global",
            "system",
        ];
        for dark in [false, true] {
            let look = theme(dark);
            let tints = kinds.map(|kind| (kind, look.window.share(kind)));
            for (n, (kind, tint)) in tints.iter().enumerate() {
                // the light on a tile takes a little of it away
                assert!(contrast(tint.icon, tint.fill) >= 5.7, "{kind}, dark: {dark}");
                for (other, same) in &tints[n + 1..] {
                    assert_ne!(tint.dot, same.dot, "{kind} and {other}, dark: {dark}");
                }
            }
        }
    }
}
