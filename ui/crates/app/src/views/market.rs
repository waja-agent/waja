//! The marketplace: the apps that agents work with, how one is connected and what is set for its tools, and the
//! skills that agents are given.
mod agents;
mod app;
mod apps;
mod review;
mod skills;
mod write;

pub(super) use agents::asked;
pub(super) use app::page as app_page;
pub(super) use review::dialog;
pub(super) use write::{Form, page as skill_page};

use super::{
    agents as people,
    parts::{self, icons, small},
    setup::{self, bare},
    studio::{View, heading},
    sure::Sure,
    window::Screen,
};
use crate::{
    language::Language,
    look::{self, Ground},
    port::ConnectApp,
    shell::{Action, AppOrder, AppRefusal},
    words,
};
use rune::{Color, El, FocusGroupAxis, FocusGroupMove, LiveRegion, SecretInput, TextEdit, Tx, col, el, row, text};
use skills::Skills;
use waja_protocol::{AppItem, AppSet, AppState, Asks, Checked, Level, SignIn, Source};

/// The longest name that the user can give an app, as `waja` has it.
const TITLE: usize = 80;

/// What gets the keyboard when something else goes from the page.
const BACK: &str = "app-back";
const CONNECT: &str = "app-connect";
const GIVE_UP: &str = "app-give-up";
const KEY: &str = "app-key";
const NAME: &str = "app-name";
const URL: &str = "app-url";
/// The button that adds an app at an address of the user.
const ADD: &str = "add-app";

/// So far beyond its words a row is pressed. The page has this room at both of its sides.
pub(super) const ROOM: f32 = 8.;
/// How high a row of a list is.
const HIGH: f32 = 60.;

/// What the page of the marketplace shows.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Tab {
    #[default]
    Apps,
    Agents,
    Skills,
}

const TABS: [(&str, Tab); 3] = [("แอป", Tab::Apps), ("เอเจนต์", Tab::Agents), ("ทักษะ", Tab::Skills)];

/// What the user does in the marketplace.
#[derive(Default)]
pub(super) struct Market {
    pub(super) tab: Tab,
    pub(super) skills: Skills,
    /// The app whose page is shown.
    app: Option<String>,
    /// The key that is typed for that app. It goes when the page does.
    key: SecretInput,
    /// Whether the field for it is there.
    types_key: bool,
    /// Why what was typed is no key.
    odd_key: Option<&'static str>,
    /// An app at an address of the user, while it is added.
    own: Option<Own>,
    /// Whether the user began to connect with the keyboard, which needs a place when that is done.
    by_keys: bool,
}

impl Market {
    /// For a picture of the window: the page of an app.
    pub(super) fn shows(app: &str) -> Market {
        Market {
            app: Some(app.into()),
            ..Default::default()
        }
    }

    /// For a picture of the window: the same while its key is typed, after one that was none.
    pub(super) fn asks_key(app: &str) -> Market {
        Market {
            types_key: true,
            odd_key: Some(words::KEY_ODD),
            ..Market::shows(app)
        }
    }

    /// For a picture of the window: the skills, with this in the field.
    pub(super) fn looks_for(text: &str) -> Market {
        Market {
            tab: Tab::Skills,
            skills: Skills::looks_for(text),
            ..Default::default()
        }
    }

    /// For a picture of the window: the agents, with this in the field.
    pub(super) fn looks_for_agent(text: &str) -> Market {
        Market {
            tab: Tab::Agents,
            ..Market::looks_for(text)
        }
    }

    /// For a picture of the window: the agent that was found only reads.
    pub(super) fn only_reads(mut self) -> Market {
        self.skills = self.skills.only_reads();
        self
    }

    /// For a picture of the window: the package that was found goes to this agent.
    pub(super) fn gives_to(mut self, agent: &str) -> Market {
        self.skills = self.skills.gives_to(agent);
        self
    }

    /// For a picture of the window: this file of what was found is read.
    pub(super) fn reads(mut self, found: &Checked, path: &str) -> Market {
        if let Some(file) = skills::opened(found, path) {
            self.skills = self.skills.reads(file);
        }
        self
    }

    /// For a picture of the window: the form of a skill.
    pub(super) fn writes(form: Form) -> Market {
        Market {
            tab: Tab::Skills,
            skills: Skills::writes(form),
            ..Default::default()
        }
    }

    /// For a picture of the window: an app at an address of the user.
    pub(super) fn adds(name: &str, url: &str) -> Market {
        let own = Own {
            name: TextEdit::new(name),
            url: TextEdit::new(url),
            wrong: None,
        };
        Market {
            own: Some(own),
            ..Default::default()
        }
    }
}

/// What the user types to add an app.
#[derive(Default)]
struct Own {
    name: TextEdit,
    url: TextEdit,
    /// The field that is wrong, and why.
    wrong: Option<(Part, String)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Part {
    Name,
    Url,
}

/// What stood there before something happened.
pub(super) struct Before {
    refusal: Option<AppRefusal>,
    disconnects: bool,
    skills: skills::Before,
}

/// What an app is called, in the language of the user if Waja has it so.
pub(super) fn title(lang: Language, app: &AppItem) -> &str {
    match &app.english {
        Some(english) if lang.english() => &english.title,
        _ => &app.title,
    }
}

fn says(lang: Language, app: &AppItem) -> &str {
    match &app.english {
        Some(english) if lang.english() => &english.says,
        _ => &app.says,
    }
}

/// What is asked for before the tools of an app are used.
pub(super) fn asks(asks: Asks) -> &'static str {
    match asks {
        Asks::All => "ถามก่อนทุกอย่าง",
        Asks::Writes => "ถามก่อนเขียน",
        Asks::Part => "ถามก่อนบางอย่าง",
        Asks::Reads => "อ่านอย่างเดียว",
        Asks::Nothing => "ไม่ถาม",
        Asks::Off => "ปิดทุกเครื่องมือ",
    }
}

/// Why something was not done with an app. What `waja` often says is told in the language of the user.
fn reason(lang: Language, why: &str) -> String {
    let known = if why.contains("The app does not take this key") {
        "แอปไม่รับ key นี้ ตรวจว่า key ยังใช้ได้และมีสิทธิ์พอ"
    } else if why.starts_with("This app needs a key, or a sign-in") {
        "แอปนี้ต้องใช้ key หรือวิธีเข้าสู่ระบบที่ Waja ไม่รู้จัก ตั้งใน config.json ตามคู่มือข้อ 3"
    } else if why.starts_with("This app needs a key") {
        "แอปนี้ต้องใช้ key"
    } else if why.contains("OAuth callback timed out") {
        "รอเข้าสู่ระบบนานเกินไป ลองเชื่อมต่ออีกครั้ง"
    } else if why.starts_with("The address of an app begins with") {
        ODD_URL
    } else if why.starts_with("The name of an app is one line") {
        LONG_NAME
    } else {
        why
    };
    parts::honest(lang.text(known))
}

const NO_URL: &str = "ต้องมีที่อยู่";
const ODD_URL: &str = "ที่อยู่ต้องขึ้นต้นด้วย https://";
const LONG_NAME: &str = "ชื่อยาวได้ไม่เกิน 80 ตัวอักษร";

/// Whether `waja` takes this address: one of the web that nobody can listen to, or one of this computer.
fn is_address(url: &str) -> bool {
    let Some((scheme, rest)) = url.split_once("://") else {
        return false;
    };
    let host = rest.split('/').next().unwrap_or_default();
    let here = matches!(host.split(':').next(), Some("localhost" | "127.0.0.1"));
    let odd = |c: char| c.is_whitespace() || "@#\\".contains(c);
    !host.is_empty() && !url.contains(odd) && (scheme == "https" || scheme == "http" && here)
}

impl Screen {
    /// The app whose page is open.
    fn page_app(&self) -> Option<&AppItem> {
        self.shell.app(self.studio.market.app.as_deref()?)
    }

    /// Whether the form for an app at an address of the user is what the window shows.
    fn adds_app(&self) -> bool {
        self.studio.page == Some(View::Market) && self.studio.market.own.is_some()
    }

    /// The app that what is shown is about: `None` is the one that is added.
    fn app_in_view(&self) -> Option<Option<String>> {
        match self.studio.page {
            Some(View::App) => Some(Some(self.studio.market.app.clone()?)),
            _ => self.adds_app().then_some(None),
        }
    }

    /// Another page is opened.
    pub(super) fn leaves_market(&mut self) {
        let adds = self.shell.connecting(None).is_some();
        let market = &mut self.studio.market;
        market.app = None;
        market.key.clear();
        (market.types_key, market.odd_key) = (false, None);
        market.own.take_if(|_| !adds);
    }

    pub(super) fn open_app(&mut self, id: &str, by_keys: bool, tx: &mut Tx) {
        self.visit(View::App, tx);
        if self.studio.page != Some(View::App) {
            return; // a form asks first
        }
        self.studio.market.app = Some(id.to_owned());
        self.act(
            Action::LoadApp {
                id: id.to_owned(),
                fresh: true,
            },
            tx,
        );
        if by_keys {
            tx.focus_when_shown(BACK, true);
        }
    }

    fn back_to_market(&mut self, tx: &mut Tx) {
        let was = self.studio.market.app.take();
        self.studio.market.own = None;
        self.visit(View::Market, tx);
        if tx.by_keys() {
            let row = was.map_or_else(|| ADD.to_owned(), |id| format!("open-app-{id}"));
            tx.focus_when_shown(&row, true);
        }
    }

    /// Escape goes back, unless it ends what is being composed.
    fn escapes_app(&mut self, tx: &mut Tx) -> bool {
        let composes = |own: &Own| own.name.is_composing() || own.url.is_composing();
        let leaves = !self.studio.market.own.as_ref().is_some_and(composes) && !self.voice.active();
        if leaves {
            if self.adds_app() {
                self.gives_up(None, tx);
            }
            self.back_to_market(tx);
        }
        leaves
    }

    // ---- connecting ----

    /// The user wants to connect this app. Its page is where that is seen, and where a key is typed.
    fn connects(&mut self, id: &str, tx: &mut Tx) {
        let by_keys = tx.by_keys();
        if self.studio.page != Some(View::App) {
            self.open_app(id, false, tx);
        }
        let Some(app) = self.page_app().filter(|app| app.id == id) else {
            return;
        };
        if app.sign_in == SignIn::Key {
            self.studio.market.types_key = true;
            tx.focus_when_shown(KEY, by_keys);
            return;
        }
        self.connects_now(
            ConnectApp {
                id: Some(id.to_owned()),
                ..Default::default()
            },
            tx,
        );
    }

    fn connects_now(&mut self, order: ConnectApp, tx: &mut Tx) {
        self.studio.market.by_keys = tx.by_keys();
        self.act(Action::ConnectApp(order), tx);
        if tx.by_keys() {
            tx.focus_when_shown(GIVE_UP, true);
        }
    }

    fn app_key(&mut self) -> &mut SecretInput {
        &mut self.studio.market.key
    }

    fn connects_with_key(&mut self, tx: &mut Tx) {
        let market = &mut self.studio.market;
        let Some(id) = market.app.clone().filter(|_| !market.key.is_empty()) else {
            return;
        };
        if self.shell.connecting(Some(&id)).is_some() {
            return;
        }
        // it leaves the field whatever comes of it, and is wiped at the end of this
        let typed = market.key.take_secret();
        match typed.expose_secret(setup::key) {
            Ok(key) => {
                market.odd_key = None;
                let (id, key) = (Some(id), Some(key));
                self.connects_now(
                    ConnectApp {
                        id,
                        key,
                        ..Default::default()
                    },
                    tx,
                );
            }
            Err(why) => self.is_no_key(why, tx),
        }
    }

    fn is_no_key(&mut self, why: &'static str, tx: &mut Tx) {
        let lang = self.shell.settings().language;
        self.studio.market.odd_key = Some(why);
        tx.announce(lang.text(why), LiveRegion::Assertive);
    }

    /// A field of one line drops line feeds without a word, and what is left of two lines is another key.
    /// Gives whether that is so, and then takes nothing.
    fn is_odd_app_key(&mut self, pasted: &str, tx: &mut Tx) -> bool {
        let odd = bare(pasted).contains(['\n', '\r', '\u{2028}', '\u{2029}']);
        if odd {
            self.studio.market.key.clear();
            self.is_no_key(words::KEY_ODD, tx);
        }
        odd
    }

    fn begins_own_app(&mut self, tx: &mut Tx) {
        self.studio.market.own = Some(Own::default());
        tx.focus_when_shown(NAME, tx.by_keys());
    }

    fn typed_own_app(&mut self, part: Part) {
        if let Some(own) = &mut self.studio.market.own {
            own.wrong.take_if(|(wrong, _)| *wrong == part);
        }
    }

    fn connects_own_app(&mut self, tx: &mut Tx) {
        let lang = self.shell.settings().language;
        if self.shell.connecting(None).is_some() {
            return;
        }
        let Some(own) = &mut self.studio.market.own else { return };
        own.name.finish_composition();
        own.url.finish_composition();
        let (name, url) = (own.name.text.trim().to_owned(), own.url.text.trim().to_owned());
        let wrong = if name.chars().count() > TITLE {
            Some((Part::Name, LONG_NAME))
        } else if url.is_empty() {
            Some((Part::Url, NO_URL))
        } else if !is_address(&url) {
            Some((Part::Url, ODD_URL))
        } else {
            None
        };
        if let Some((part, why)) = wrong {
            own.wrong = Some((part, lang.text(why).into()));
            tx.announce(lang.text(why), LiveRegion::Assertive);
            tx.focus_when_shown(if part == Part::Name { NAME } else { URL }, tx.by_keys());
            return;
        }
        own.wrong = None;
        let order = ConnectApp {
            url: Some(url),
            title: (!name.is_empty()).then_some(name),
            ..Default::default()
        };
        self.connects_now(order, tx);
    }

    fn gives_up(&mut self, app: Option<String>, tx: &mut Tx) {
        self.act(Action::StopConnect { app }, tx);
        if tx.by_keys() {
            tx.focus_when_shown(CONNECT, true);
        }
    }

    // ---- what is set ----

    /// Sets this for the app whose page is open.
    fn sets_app(&mut self, set: AppSet, tx: &mut Tx) {
        if let Some(id) = self.page_app().map(|app| app.id.clone()) {
            self.act(Action::SetApp { id, set }, tx);
        }
    }

    /// Without a tool it is the level of those that the app gets later.
    fn sets_level(&mut self, tool: Option<&str>, level: Level, tx: &mut Tx) {
        let Some(id) = self.studio.market.app.as_deref() else {
            return;
        };
        if self.shell.app_level(id, tool) == Some(level) {
            return;
        }
        let mut set = AppSet::default();
        match tool {
            Some(tool) => drop(set.tools.insert(tool.to_owned(), level)),
            None => set.other = Some(level),
        }
        self.sets_app(set, tx);
    }

    /// The user is sure.
    pub(super) fn disconnects(&mut self, id: String, tx: &mut Tx) {
        self.act(Action::DisconnectApp { id }, tx);
    }

    /// The names of the agents that have an app.
    pub(super) fn with_app(&self, id: &str) -> Vec<String> {
        let all = self.shell.agents().unwrap_or_default().iter();
        let has = all.filter(|agent| self.shell.app_used_by(id, &agent.id));
        has.map(|agent| self.agent_called(&agent.id)).collect()
    }

    // ---- what waja answers ----

    pub(super) fn before_market(&self) -> Before {
        let app = self.app_in_view();
        Before {
            refusal: app
                .as_ref()
                .and_then(|app| self.shell.app_refusal(app.as_deref()))
                .cloned(),
            disconnects: app.flatten().is_some_and(|id| self.shell.disconnects_app(&id)),
            skills: self.before_skills(),
        }
    }

    /// Something has happened: an app may be connected, or gone, or something was not done.
    pub(super) fn market_goes_on(&mut self, before: &Before, tx: &mut Tx) {
        let lang = self.shell.settings().language;
        if self.studio.page != Some(View::App) {
            self.studio.market.key.clear();
        }
        if let Some(id) = self.shell.take_connected_app() {
            self.app_is_connected(&id, tx);
        }
        self.skills_go_on(&before.skills, tx);
        let Some(app) = self.app_in_view() else { return };
        let app = app.as_deref();
        let now = self.shell.app_refusal(app).cloned();
        if let Some(refusal) = now.filter(|now| before.refusal.as_ref() != Some(now)) {
            let why = reason(lang, &refusal.why);
            if app.is_none()
                && let Some(own) = &mut self.studio.market.own
            {
                let of_name = refusal.why.starts_with("The name of an app");
                let part = if of_name { Part::Name } else { Part::Url };
                own.wrong = Some((part, why.clone()));
            }
            // nobody waits for what its server says now
            if refusal.what != AppOrder::Refresh {
                tx.announce(why, LiveRegion::Assertive);
            }
            if refusal.what == AppOrder::Connect && self.studio.market.by_keys {
                tx.focus_when_shown(CONNECT, true);
            }
            return;
        }
        let Some(id) = app else { return };
        let gone = self.shell.apps().is_some() && self.shell.app(id).is_none();
        if gone || (before.disconnects && !self.shell.disconnects_app(id)) {
            let by_keys = tx.focused().is_some() && tx.by_keys();
            self.studio.page = Some(View::Market);
            self.leaves_market();
            if by_keys {
                tx.focus_when_shown(ADD, true);
            }
        }
    }

    fn app_is_connected(&mut self, id: &str, tx: &mut Tx) {
        let lang = self.shell.settings().language;
        let name = self
            .shell
            .app_detail(id)
            .map(|detail| title(lang, &detail.item).to_owned());
        tx.announce(lang.app_is_connected(&name.unwrap_or_default()), LiveRegion::Polite);
        let here = match self.app_in_view() {
            Some(Some(shown)) => shown == id,
            Some(None) => self.shell.connecting(None).is_none(),
            None => false,
        };
        if !here {
            return; // the user does something else by now
        }
        self.leaves_market();
        self.studio.page = Some(View::App);
        self.studio.market.app = Some(id.to_owned());
        if std::mem::take(&mut self.studio.market.by_keys) {
            tx.focus_when_shown(BACK, true);
        }
    }
}

// ---- what is drawn in more than one place ----

/// The page of the marketplace. `wide` is the room between its two sides.
pub(super) fn page(s: &Screen, on: &Ground, wide: f32) -> El {
    match s.studio.market.tab {
        Tab::Apps => apps::page(s, on, wide),
        Tab::Agents => agents::page(s, on, wide.min(900.)),
        Tab::Skills => skills::page(s, on, wide.min(900.)),
    }
}

/// Above every list: what it is about, and the way to the others.
fn head(s: &Screen, on: &Ground, says: &str, button: Option<El>, wide: f32) -> El {
    let tabs = one_of(
        on,
        "market-tab",
        "Marketplace",
        &TABS.map(|(word, tab)| (on.lang.text(word), tab)),
        s.studio.market.tab,
        Screen::chooses_tab,
    );
    let words = col()
        .child(heading(on, "Marketplace"))
        .child(parts::lines(says.to_owned(), on.mute));
    if wide >= 520. {
        let words = words.grow(1.).w(0.);
        let line = row().w_full().gap(12.).items_center().child(words).child(tabs);
        return line.children(button);
    }
    let below = row()
        .w_full()
        .gap(8.)
        .items_center()
        .child(tabs)
        .child(el().grow(1.))
        .children(button);
    col().w_full().gap(12.).child(words.w_full()).child(below)
}

/// A short word on a ground of its colour.
fn tag(on: &Ground, word: &str, ink: Color) -> El {
    row()
        .h(20.)
        .px(8.)
        .items_center()
        .radius(10.)
        .fill(look::toward(on.paper, ink, 0.14))
        .child(text(word.to_owned()).font(look::TAG).color(ink))
}

/// What is drawn of an app or a skill in a list.
struct Entry {
    key: String,
    name: String,
    /// What a screen reader tells beside the name.
    heard: String,
    lead: El,
    /// Whether it comes with Waja.
    ours: bool,
    tag: Option<El>,
    below: (String, Color),
    after: Option<El>,
    button: Option<El>,
}

/// A row of a list. All of it does the same but the button at its end.
fn entry(on: &Ground, one: Entry, press: impl Fn(&mut Screen, &mut Tx) + 'static) -> El {
    let (below, ink) = one.below;
    let words = col()
        .grow(1.)
        .w(0.)
        .a11y_hidden()
        .child(
            row()
                .w_full()
                .gap(6.)
                .items_center()
                .child(parts::strong(one.name.clone(), on.ink).truncate().shrink().min_w(0.))
                .children(one.ours.then(|| seal(on)))
                .children(one.tag),
        )
        .child(text(below).font(look::SMALL).color(ink).truncate().w_full());
    let leads = row()
        .key(one.key.clone())
        .role("button")
        .label(one.name.clone())
        .description(one.heard)
        .focusable(true)
        .tab_always(true)
        .grow(1.)
        .w(0.)
        .h(HIGH)
        .px(ROOM)
        .gap(12.)
        .items_center()
        .radius(look::radius::ROW)
        .hover_fill(on.touched(on.paper))
        .press_fill(on.pressed(on.paper))
        .on_press(press)
        .child(one.lead)
        .child(words)
        .children(one.after)
        .children(one.button.is_none().then(|| people::leads(on)));
    row()
        .key(format!("row-{}", one.key))
        .role("group")
        .label(one.name)
        .grow(1.)
        .w(0.)
        .gap(12. - ROOM)
        .items_center()
        .child(leads)
        .children(one.button)
}

/// The colours of the apps of Waja. Others get one of them by their id.
const TINTS: [(&str, u32); 11] = [
    ("notion", 0x4a4a4a),
    ("linear", 0x5560c0),
    ("atlassian", 0x3b6fc4),
    ("monday", 0xb5463c),
    ("clickup", 0x7a3f7d),
    ("intercom", 0x2c7fa3),
    ("stripe", 0x59467e),
    ("github", 0x3b4048),
    ("sentry", 0x8a4fc0),
    ("supabase", 0x2f7d4f),
    ("context7", 0x33658f),
];

/// The first letter of an app on its colour.
pub(super) fn tile(app: &AppItem, size: f32) -> El {
    let known = TINTS.iter().find(|(id, _)| *id == app.id);
    let own = || {
        app.id
            .bytes()
            .fold(7, |sum: usize, byte| sum * 31 % 9973 + usize::from(byte))
            % TINTS.len()
    };
    let tint = known.map_or_else(|| TINTS[own()].1, |(_, tint)| *tint);
    let first = app.title.chars().find(|c| c.is_alphanumeric());
    let letter: String = first.map_or_else(|| "·".into(), |c| c.to_uppercase().collect());
    el().size(size, size)
        .center()
        .radius((size * 0.26).round())
        .fill(Color::srgb(tint))
        .a11y_hidden()
        .child(
            text(letter)
                .font(rune::TextStyle::new((size * 0.42).round(), 600.).lh(size))
                .color(Color::WHITE),
        )
}

/// That Waja has looked at an app and knows which of its tools only read.
fn seal(on: &Ground) -> El {
    rune::icon(&icons::SHIELD, 14.)
        .color(on.mute)
        .label(on.lang.text("มากับ Waja"))
}

/// One of a few, side by side, for the thing called `name`. The arrows choose too.
pub(super) fn one_of<T: Copy + PartialEq + 'static>(
    on: &Ground,
    key: &str,
    name: &str,
    all: &[(&str, T)],
    now: T,
    choose: impl Fn(&mut Screen, T, &mut Tx) + Clone + 'static,
) -> El {
    let at = all.iter().position(|(_, one)| *one == now).unwrap_or_default();
    let (moves, values) = (choose.clone(), all.iter().map(|(_, one)| *one).collect::<Vec<T>>());
    let radios = all.iter().enumerate().map(|(n, (word, one))| {
        let (is, one, choose) = (*one == now, *one, choose.clone());
        let (fill, ink) = if is {
            (on.paper, on.ink)
        } else {
            (Color::TRANSPARENT, on.mute)
        };
        row()
            .key(format!("{key}-{n}"))
            .role("radio")
            .label(format!("{word} · {name}"))
            .checked(is)
            .focusable(true)
            .tab_always(true)
            .h(26.)
            .px(9.)
            .center()
            .radius(look::radius::CONTROL - 2.)
            .fill(fill)
            .border(1., if is { on.line } else { Color::TRANSPARENT })
            .hover_fill(if is { fill } else { on.touched(on.field) })
            .on_press(move |s: &mut Screen, tx: &mut Tx| choose(s, one, tx))
            .child(small(word.to_owned(), ink).a11y_hidden())
    });
    row()
        .role("radiogroup")
        .label(name.to_owned())
        .focus_group()
        .focus_group_axis(FocusGroupAxis::Horizontal)
        .focus_group_active(format!("{key}-{at}"))
        .on_focus_group_move(move |s: &mut Screen, to: FocusGroupMove, tx: &mut Tx| {
            if let Some(one) = values.get(to.index) {
                moves(s, *one, tx);
            }
        })
        .gap(1.)
        .padding(2.)
        .radius(look::radius::CONTROL)
        .fill(on.field)
        .children(radios)
}

/// Faces of agents over each other, on this ground.
fn faces(s: &Screen, ground: Color, ids: &[String]) -> El {
    const SIZE: f32 = 22.;
    const GAP: f32 = 1.5;
    row()
        .items_center()
        .a11y_hidden()
        .children(ids.iter().take(3).enumerate().map(|(n, id)| {
            el().size(SIZE + 2. * GAP, SIZE + 2. * GAP)
                .center()
                .radius(SIZE / 2. + GAP)
                .fill(ground)
                .ml(if n == 0 { 0. } else { -7. - GAP })
                .child(people::face(s, Some(id), id, SIZE))
        }))
}

/// Whether a package comes with Waja.
fn is_ours(source: &Source) -> bool {
    matches!(source, Source::Waja { .. })
}

/// Whether an app is in the config of the user, also when it cannot be used.
pub(super) fn is_there(app: &AppItem) -> bool {
    app.state != AppState::Off || !app.builtin
}

/// Asks before the app goes whose page is open.
fn asks_to_disconnect(s: &mut Screen) {
    let id = s.page_app().map(|app| app.id.clone());
    s.sure = id.map(|id| Sure::DisconnectApp { id });
}
