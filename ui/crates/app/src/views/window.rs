//! The window: what it knows, and what of it does not belong to a chat. What can be pressed sends an
//! [`Action`]; the shell decides, and the window shows what it says then.

use std::any::Any;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use rune::{AppSpec, Cx, El, LiveRegion, TextEdit, Tx, col, row};
use waja_protocol::FromWaja;

use super::island::{IslandScreen, Shown};
use super::setup::SetUp;
use super::sure::{Menu, Naming, Sure};
use super::{broken, chat, island_scenes, needs, setup, sheet, side, sure, window_scenes as scenes};
use crate::card;
use crate::chat::{From, Slot};
use crate::island::FRESH;
use crate::link;
use crate::look::{self, Look, Looks};
use crate::port::Incoming;
use crate::shell::{Action, Event, Page, Settings, Shell};
use crate::words;

/// The size of the window when it opens, and the smallest one.
pub const SIZE: (f32, f32) = (900.0, 700.0);
const SMALLEST: (f32, f32) = (360.0, 480.0);
/// Below this width the menu stands above the page, and the list of chats has a page of its own.
const NARROW: f32 = 820.0;

/// What the window knows.
pub struct Screen {
    pub shell: Shell,
    /// `look.of(cx.system_dark())` is the one to draw with.
    pub look: Looks,
    pub picture: Picture,
    /// `None` in a picture.
    pub host: Option<Box<dyn Host>>,
    /// Whether the shortcut that opens the panel works, and why not. `None` where there is none.
    pub shortcut: Option<Result<(), String>>,
    /// Whether the files of the app do not belong together. Then the window says so and nothing else.
    pub broken: bool,
    /// The folder that is written as `~`.
    pub home: String,
    pub(super) field: Field,
    /// Whether the end of the conversation is seen.
    pub(super) at_end: bool,
    /// The steps that are unfolded: each group by its chat and the number of its first step.
    pub(super) unfolded: BTreeSet<(Slot, u64)>,
    /// Whether a narrow window shows the list of chats in place of the chat.
    pub(super) lists: bool,
    pub(super) menu: Option<Menu>,
    pub(super) naming: Option<Naming>,
    pub(super) sure: Option<Sure>,
    pub(super) set_up: SetUp,
    /// The buttons that must not be pressed by accident: when each came, and when it last moved.
    careful: BTreeMap<String, (f64, f64)>,
    /// When a button of the mouse last went down.
    down: f64,
    /// The link whose address a screen reader has told last.
    told: Option<String>,
    /// Why something that the window did itself did not work.
    pub(super) note: Option<String>,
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

/// For who makes the app. It holds what was said and typed, so it belongs in no log; the key is not in it,
/// also while it is typed.
impl fmt::Debug for Screen {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let screen = &mut f.debug_struct("Screen");
        screen.field("shell", &self.shell).field("set_up", &self.set_up);
        screen.finish_non_exhaustive()
    }
}

impl Default for Screen {
    /// Before the program that hosts it has told anything.
    fn default() -> Screen {
        let settings = Settings {
            folder: String::new(),
            every: false,
            made: false,
        };
        Screen::new(Shell::new(settings, String::new()), String::new(), None)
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
    ("island-ask-called", |s| s.island(island_scenes::ask_called())),
    ("island-say", |s| s.island(island_scenes::say())),
    ("island-say-failed", |s| s.island(island_scenes::say_failed())),
    ("island-panel", |s| s.island(island_scenes::panel())),
    ("island-panel-busy", |s| s.island(island_scenes::panel_busy())),
    ("island-panel-title", |s| s.island(island_scenes::panel_title())),
    ("island-panel-setup", |s| s.island(island_scenes::panel_setup())),
    ("window-new", scenes::new),
    ("window-answer", scenes::answer),
    ("window-steps", scenes::steps),
    ("window-works", scenes::works),
    ("window-asks", scenes::asks),
    ("window-asks-secret", scenes::asks_secret),
    ("window-died", scenes::died),
    ("window-error", scenes::error),
    ("window-lost", scenes::lost),
    ("window-terminal", scenes::terminal),
    ("window-copied", scenes::copied),
    ("window-old", scenes::old),
    ("window-trust", scenes::trust),
    ("window-menu", scenes::menu),
    ("window-delete", scenes::delete),
    ("window-to-terminal", scenes::to_terminal),
    ("window-name", scenes::name),
    ("window-list-title", scenes::list),
    ("window-needs", scenes::needs),
    ("window-needs-none", scenes::needs_none),
    ("window-setup-provider", scenes::provider),
    ("window-setup-address", scenes::provider_address),
    ("window-setup-address-failed", scenes::provider_failed),
    ("window-setup-key", scenes::key),
    ("window-setup-key-failed", scenes::key_failed),
    ("window-setup-models", scenes::models),
    ("window-setup-models-search", scenes::models_search),
    ("window-setup-models-failed", scenes::models_failed),
    ("window-setup-folder", scenes::folder),
    ("window-setup-folder-failed", scenes::folder_failed),
    ("window-settings", scenes::settings),
    ("window-settings-failed", scenes::settings_failed),
    ("window-settings-key", scenes::settings_key),
    ("window-quit", scenes::quit),
    ("window-broken", |s| s.broken = true),
    ("window-answer-760", scenes::answer),
    ("window-works-760", scenes::works),
    ("window-answer-360", scenes::answer),
    ("window-asks-360", scenes::asks),
    ("window-trust-360", scenes::trust),
    ("window-delete-360", scenes::delete),
    ("window-list-360", scenes::list_narrow),
    ("window-title-360", scenes::title_narrow),
    ("window-needs-360", scenes::needs),
    ("window-setup-address-360", scenes::provider_address),
    ("window-setup-key-360", scenes::key),
    ("window-setup-models-360", scenes::models),
    ("window-setup-folder-360", scenes::folder),
    ("window-settings-360", scenes::settings),
];

/// The size of the picture of a scene. One whose name ends in a number is as wide as that.
pub fn picture_size(scene: &str) -> (f32, f32) {
    match scene.rsplit('-').next().and_then(|last| last.parse().ok()) {
        Some(width) => (width, 780.0),
        None => (1280.0, 800.0),
    }
}

impl Screen {
    /// `home` is the folder that is written as `~`.
    pub fn new(shell: Shell, home: String, host: Option<Box<dyn Host>>) -> Screen {
        Screen {
            shell,
            look: Looks::default(),
            picture: Picture::None,
            host,
            shortcut: None,
            broken: false,
            home,
            field: Field::default(),
            at_end: true,
            unfolded: BTreeSet::new(),
            lists: false,
            menu: None,
            naming: None,
            sure: None,
            set_up: SetUp::default(),
            careful: BTreeMap::new(),
            down: f64::NEG_INFINITY,
            told: None,
            note: None,
        }
    }

    // ---- what happens ----

    /// Takes in what happened, also what the user does in the window.
    pub fn on(&mut self, event: Event, tx: &mut Tx) {
        let from = match &event {
            Event::Incoming { slot, what } => Some((*slot, News::of(what), self.failed(*slot))),
            _ => None,
        };
        let shows = matches!(
            &event,
            Event::User(Action::Show { .. } | Action::Pick { .. } | Action::NewChat { .. } | Action::Page(Page::Chat))
        );
        let (stage, by_user) = (self.stage(), matches!(event, Event::User(_)));
        if let Some(host) = &mut self.host {
            host.on(&mut self.shell, event, tx);
        }
        self.goes_on(&stage, by_user, tx);
        if let Some((slot, news, failed)) = from
            && let Some(says) = self.news(slot, news, failed)
        {
            tx.announce(says, LiveRegion::Polite);
        }
        // whoever opens a chat with the keyboard may be on the way to the next one
        let slot = self.shell.shown();
        if shows && !tx.by_keys() && slot.is_none_or(|slot| self.shell.writable(slot)) {
            tx.focus_when_shown(chat::FIELD, false);
        }
    }

    /// The user does something.
    pub(super) fn act(&mut self, action: Action, tx: &mut Tx) {
        self.note = None;
        self.on(Event::User(action), tx);
    }

    /// The shell wants to know whether a chat is to be stopped for the terminal.
    pub fn ask_to_terminal(&mut self, slot: Slot) {
        self.ask(Sure::ToTerminal { slot, stops: true });
    }

    /// The system did not open an address.
    pub fn link_not_opened(&mut self) {
        self.note = Some(words::LINK_NOT_OPENED.into());
    }

    fn failed(&self, slot: Slot) -> Option<String> {
        let failed = card::failed(self.shell.chat(slot)?)?;
        Some(format!("{} {}", failed.head, failed.text))
    }

    /// What a screen reader is told when something new has come: whole answers, questions and ends that
    /// were not good, each once. The island tells what belongs to it.
    fn news(&self, slot: Slot, news: News, failed: Option<String>) -> Option<String> {
        let chat = self.shell.chat(slot).filter(|chat| chat.from == From::Window)?;
        let seen = self.shell.page() == Page::Chat && self.shell.shown() == Some(slot);
        match news {
            News::Answer(text) if seen => Some(card::plain(&text)).filter(|text| !text.is_empty()),
            News::Question => {
                let question = card::question(chat, chat.asks.last()?.id, &self.home, true)?;
                let title = question.title.unwrap_or_default();
                Some(format!("{}: {title} {}", words::NEEDS_YOU, question.reason))
            }
            News::Other if seen => self.failed(slot).filter(|now| failed.as_ref() != Some(now)),
            _ => None,
        }
    }

    // ---- what must not be pressed by accident ----

    /// A button that came a moment ago takes no press yet, nor one of the pointer when it has moved
    /// under it. So each of these tells where it lies.
    pub(super) fn careful(button: El, key: String) -> El {
        let name = key.clone();
        button
            .key(key)
            .on_drawn_layout_tx(move |s: &mut Screen, _, tx: &mut Tx| {
                let now = tx.clock();
                s.careful.entry(name.clone()).or_insert((now, now)).1 = now;
                tx.live_only();
            })
            .on_any_press(|s: &mut Screen, _, _, tx: &mut Tx| {
                s.down = tx.clock();
                tx.live_only();
            })
    }

    /// Whether a press on such a button is meant for it. One of the pointer counts when it began.
    pub(super) fn is_meant(&self, key: &str, tx: &Tx) -> bool {
        let Some((came, moved)) = self.careful.get(key) else {
            return false;
        };
        if tx.press_point().is_some() {
            self.down >= moved + FRESH
        } else {
            tx.clock() >= came + FRESH
        }
    }

    /// The button comes again, so it counts as new.
    pub(super) fn is_new(&mut self, key: &str) {
        self.careful.remove(key);
    }

    /// Opens an address. Whoever sees it has been shown where it leads. A screen reader says only the
    /// words of a link, so its first press tells the address, and the second one opens it.
    pub(super) fn open_link(&mut self, url: &str, tx: &mut Tx) {
        let heard = tx.press_point().is_none() && !tx.by_keys();
        if heard && self.told.as_deref() != Some(url) {
            self.told = Some(url.into());
            tx.announce(words::link_goes(&link::shown(url)), LiveRegion::Assertive);
            return;
        }
        self.told = None;
        self.act(Action::OpenLink { url: url.into() }, tx);
    }

    /// The button that had the keyboard goes away, so the next key is for the field.
    pub(super) fn back_to_field(tx: &mut Tx) {
        if tx.by_keys() {
            tx.focus_when_shown(chat::FIELD, true);
        }
    }

    /// The same on any page, for a button that is seen on several.
    pub(super) fn leaves_button(&self, tx: &mut Tx) {
        match self.shell.page() {
            Page::Chat => Screen::back_to_field(tx),
            Page::Needs if tx.by_keys() => tx.focus_when_shown(needs::PAGE, false),
            Page::Needs | Page::Setup => {}
        }
    }

    fn island(&mut self, shown: Shown) {
        self.picture = Picture::Island(Box::new(island_scenes::screen(shown)));
    }
}

/// What came from `waja`, for a screen reader.
enum News {
    Answer(String),
    Question,
    Other,
}

impl News {
    fn of(what: &Incoming) -> News {
        match what {
            Incoming::Message(FromWaja::Assistant { text }) => News::Answer(text.clone()),
            Incoming::Message(FromWaja::Ask(_)) => News::Question,
            _ => News::Other,
        }
    }
}

// ---- the field ----

/// What is typed for the chat in the window. The shell has the text of every chat; here is what it does
/// not know, the caret and what is being composed.
#[derive(Default)]
pub(super) struct Field {
    slot: Option<Slot>,
    edit: TextEdit,
    /// The text as the shell had it last.
    text: String,
}

impl Screen {
    /// Another one, when the window shows another chat by now or its text was sent.
    fn other_field(&self) -> Option<Field> {
        let slot = self.shell.shown();
        let text = self.shell.draft(slot);
        (slot != self.field.slot || text != self.field.text).then(|| {
            let mut edit = TextEdit::new(text);
            edit.focused = self.field.edit.focused;
            Field {
                slot,
                edit,
                text: text.into(),
            }
        })
    }

    /// What the field shows.
    pub(super) fn typed<R>(&self, show: impl FnOnce(&TextEdit) -> R) -> R {
        let other = self.other_field();
        show(&other.as_ref().unwrap_or(&self.field).edit)
    }

    pub(super) fn edit(&mut self) -> &mut TextEdit {
        if let Some(other) = self.other_field() {
            self.field = other;
        }
        &mut self.field.edit
    }

    pub(super) fn has_typed(&mut self, tx: &mut Tx) {
        let text = self.field.edit.text.clone();
        self.field.text.clone_from(&text);
        let slot = self.field.slot;
        self.on(Event::User(Action::Type { slot, text }), tx);
    }

    pub(super) fn send(&mut self, tx: &mut Tx) {
        if self.shell.draft(self.shell.shown()).trim().is_empty() {
            return;
        }
        self.act(Action::Send { from: From::Window }, tx);
        if let Some(slot) = self.shell.shown() {
            tx.scroll_to_bottom(chat::log(slot));
        }
    }
}

// ---- what is drawn ----

pub fn window(s: &Screen, cx: &mut Cx<Screen>) -> El {
    let look = s.look.of(cx.system_dark());
    look.window.begin(cx);
    let page = match &s.picture {
        Picture::None if s.broken => broken::page(&look.window),
        Picture::None => app(s, look, cx),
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

fn app(s: &Screen, look: &Look, cx: &mut Cx<Screen>) -> El {
    cx.keyboard_focus_only(); // a click leaves no button behind that a key would press
    cx.no_focus_rescue(); // nor does one that goes away hand the keyboard to its neighbour
    cx.press_on_return();
    cx.help_look(look.window.help());
    let narrow = cx.window_size().0 < NARROW;
    let on = &look.window;
    let page = match s.shell.page() {
        Page::Chat if narrow && s.lists => side::lists(s, look, cx.system_dark()),
        Page::Chat => chat::page(s, look, cx.system_dark(), cx.window_size(), narrow),
        Page::Needs => needs::page(s, look, cx.window_size().0),
        Page::Setup => setup::page(s, cx.system_dark(), cx.window_size().0, narrow),
    };
    let page = col().key("page").grow(1.0).child(page);
    let all = if narrow {
        col().child(side::top(s, look)).child(page.w_full().min_h(0.0))
    } else {
        let side = side::side(s, look, cx.system_dark());
        row().child(side).child(page.w(0.0).h_full())
    };
    let all = all.w_full().h_full();
    let mut over = vec![];
    sure::menu(s, on, &mut over);
    sure::dialog(s, on, &mut over);
    col().w_full().h_full().child(all).children(over)
}

/// The program of the window, for the desktop and the web to run.
pub fn spec() -> AppSpec<Screen> {
    rune::set_labels(words::of_rune);
    AppSpec {
        min_size: Some(SMALLEST),
        scenes: SCENES,
        fonts: look::FONTS,
        families: look::FAMILIES,
        ..AppSpec::new(words::TITLE, SIZE, Screen::default, window)
    }
}
