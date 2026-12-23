//! The first use and the settings: who serves the models, the key, the model and the folder to work
//! in. Each step says what is done or what is missing, and one at a time is unfolded.
//!
//! The key is in the field while it is typed, and nowhere else in the app. The button takes it out,
//! and so does whatever else happens to the field.

mod preferences;
pub(super) use preferences::{appearance, escape, overlay};

use std::borrow::Cow;
use std::rc::Rc;

use rune::{
    ClipboardContent, El, GrowthSpec, LiveRegion, ScrollSpec, SecretInput, TextEdit, Tx, col, el, memo, row, text,
};
use rune_kit::{ScrollBar, TextInput};
use waja_protocol::{KeyState, ProviderItem, Setup};

use super::chat::{self, folder_dialog};
use super::parts::{self, Kind, icons, lines, small, strong};
use super::side_room;
use super::window::Screen;
use crate::address;
use crate::card;
use crate::look::{self, Ground, radius};
use crate::port::Secret;
use crate::shell::{Action, Page, Step};
use crate::words;

/// The fields, and the button that confirms the folder.
const ADDRESS: &str = "address";
const KEY: &str = "key";
const SEARCH: &str = "search";
const CONFIRM: &str = "use-folder";
/// The button that lets a key go to another place, and what is asked about that.
const KEEP: &str = "old-key";
const MOVES: &str = "key-moves";

/// How wide the page gets, and how high a list in it.
const WIDE: f32 = 680.0;
const LIST: f32 = 264.0;

/// What the user does on this page and the shell does not know. Nothing of it counts before a button is
/// pressed.
#[derive(Debug, Default)]
pub struct SetUp {
    nav: preferences::Navigation,
    /// The step that the user has unfolded. Without it, it is the one that is missing.
    pub(super) open: Option<Step>,
    /// The provider that is marked in the list, by its name.
    pub(super) marked: Option<String>,
    address: Address,
    key: SecretInput,
    /// The provider and the place that the key in the field is for.
    key_for: Option<(String, String)>,
    /// What is asked before an address is used, as the key would go to another place by it.
    pub(super) moves: Option<Moves>,
    pub(super) search: TextEdit,
    /// The folder that was chosen in place of the one of the settings.
    folder: Option<String>,
    /// Why what was typed cannot be used.
    pub(super) wrong: Option<&'static str>,
    /// Whether the last button was pressed with a key.
    by_keys: bool,
}

/// A provider that is to get another address while it has a key.
#[derive(Debug)]
pub struct Moves {
    pub(super) name: String,
    pub(super) url: String,
    /// The place that the key was given for, and the new one.
    pub(super) from: String,
    pub(super) to: String,
    /// Whether the user gives a new key for it.
    pub(super) new: bool,
}

/// The address in its field, and the provider it is for.
#[derive(Debug, Default)]
struct Address {
    of: String,
    edit: TextEdit,
}

impl SetUp {
    pub(super) fn edit(&mut self, step: Option<Step>) {
        self.open = step;
        if let Some(step) = step {
            self.nav.follow(step);
        }
    }

    /// Another step is unfolded. A key that was not sent does not stay.
    fn turn(&mut self, open: Option<Step>) {
        self.open = open;
        self.key.clear();
        self.moves = None;
        self.search = TextEdit::default();
        self.wrong = None;
    }

    /// What was typed has arrived.
    fn done(&mut self) {
        self.turn(None);
        (self.marked, self.address, self.folder) = (None, Address::default(), None);
    }
}

/// How the page stands, to tell afterwards what an event has changed.
pub struct Stage {
    page: Page,
    step: Option<Step>,
    changing: Option<Step>,
    wrong: Option<String>,
}

// ---- what happens ----

impl Screen {
    /// The step that is unfolded.
    fn step(&self) -> Option<Step> {
        let shell = &self.shell;
        if shell.changing().is_some() {
            return shell.changing();
        }
        // without a setup there is still the folder, which may be why nothing is told
        let folder = shell.unknown().filter(|_| !shell.settings().made).map(|_| Step::Folder);
        let step = self.set_up.open.or_else(|| shell.missing()).or(folder);
        // nobody gives a key before it is known for whom
        step.filter(|step| *step != Step::Key || shell.setup().is_some())
    }

    /// The provider and the place that a key goes to that is typed now.
    fn key_goes(&self) -> Option<(String, String)> {
        match (&self.set_up.moves, self.shell.setup()) {
            (Some(moves), _) => Some((moves.name.clone(), moves.to.clone())),
            (None, Some(setup)) if self.shell.knows_setup() => {
                Some((setup.provider.clone(), address::origin(&setup.url)))
            }
            _ => None,
        }
    }

    pub(super) fn stage(&self) -> Stage {
        let shell = &self.shell;
        let steps = [Step::Provider, Step::Key, Step::Model, Step::Folder];
        let wrong = steps.into_iter().find_map(|step| shell.wrong(step));
        Stage {
            page: shell.page(),
            step: self.step(),
            changing: shell.changing(),
            wrong: wrong.or(shell.no_models()).or(shell.unknown()).map(str::to_string),
        }
    }

    /// Goes with the shell after something has happened.
    pub(super) fn goes_on(&mut self, before: &Stage, by_user: bool, tx: &mut Tx) {
        self.leaves_setup();
        if self.shell.page() != Page::Setup {
            // the last step leads to the chat, and they can begin at once
            if before.page == Page::Setup && self.shell.page() == Page::Chat && !by_user {
                tx.focus_when_shown(chat::FIELD, false);
            }
            return;
        }
        if let Some(step) = before.changing
            && self.shell.changing().is_none()
        {
            if self.shell.wrong(step).is_none() {
                self.set_up.done();
            } else {
                self.set_up.open = Some(step); // why not is seen there
            }
        }
        let goes = self.key_goes();
        if goes.is_some() && self.set_up.key_for.is_some() && self.set_up.key_for != goes {
            self.set_up.key.clear();
            self.set_up.key_for = None;
        }
        let now = self.stage();
        if before.page == Page::Setup && now.step != before.step {
            self.set_up.turn(self.set_up.open);
            if let Some(step) = now.step {
                self.set_up.nav.follow(step);
            }
            self.lead(now.step, tx);
        }
        if let Some(wrong) = now.wrong.filter(|wrong| before.wrong.as_ref() != Some(wrong)) {
            tx.announce(wrong, LiveRegion::Assertive);
        }
    }

    /// The window is not seen any more.
    pub fn closed(&mut self) {
        self.asks_quit_no_more();
        self.set_up.turn(None);
    }

    /// Takes in what has changed, for who has told the shell something past [`Screen::on`]. Gives whether
    /// there is something to be asked now, which has to be drawn.
    pub fn catches_up(&mut self) -> bool {
        let waits = self.soon.is_some();
        self.comes_to_ask();
        self.leaves_setup();
        waits && self.soon.is_none()
    }

    /// Looks whether another page is shown.
    fn leaves_setup(&mut self) {
        if self.shell.page() != Page::Setup {
            self.set_up.nav = Default::default();
            self.set_up.turn(None);
        }
    }

    /// Puts the keyboard where the step begins. A button gets it only from who uses the keyboard, so
    /// that no key presses it by accident.
    fn lead(&self, step: Option<Step>, tx: &mut Tx) {
        match step {
            Some(Step::Key) => tx.focus_when_shown(KEY, false),
            Some(Step::Model) => tx.focus_when_shown(SEARCH, false),
            Some(Step::Folder) if self.set_up.by_keys => tx.focus_when_shown(CONFIRM, true),
            _ => {}
        }
    }

    /// Unfolds a step, or folds it again without it.
    pub(super) fn unfold(&mut self, step: Option<Step>, tx: &mut Tx) {
        self.set_up.by_keys = tx.by_keys();
        self.set_up.done();
        self.set_up.edit(step);
        if !self.shell.leads() {
            tx.scroll_to_y("setup", 0.);
        }
        self.lead(self.step(), tx);
    }

    /// Changes something, unless something is being changed.
    fn change(&mut self, action: Action, tx: &mut Tx) {
        if self.shell.changing().is_none() {
            self.set_up.wrong = None;
            self.set_up.by_keys = tx.by_keys();
            self.act(action, tx);
        }
    }

    /// Tells why what was typed is not sent.
    fn refuse(&mut self, wrong: &'static str, tx: &mut Tx) {
        self.set_up.wrong = Some(wrong);
        tx.announce(wrong, LiveRegion::Assertive);
    }

    // ---- the provider ----

    /// The provider that is marked, or the one that is set.
    fn provider(&self) -> Option<&ProviderItem> {
        let set = self.shell.setup().map(|setup| &setup.provider);
        let name = self.set_up.marked.as_ref().or(set)?;
        self.shell.providers().iter().find(|item| item.name == *name)
    }

    /// The address of another provider, when that is the marked one by now.
    fn other_address(&self) -> Option<Address> {
        let item = self.provider().filter(|item| item.name != self.set_up.address.of)?;
        Some(Address {
            of: item.name.clone(),
            edit: TextEdit::new(&item.url),
        })
    }

    pub(super) fn address(&mut self) -> &mut TextEdit {
        if let Some(other) = self.other_address() {
            self.set_up.address = other;
        }
        &mut self.set_up.address.edit
    }

    fn use_provider(&mut self, tx: &mut Tx) {
        let lang = self.shell.settings().language;
        let typed = self.address().text.trim().to_string();
        let Some(item) = self.provider() else { return };
        // What `waja` shows may be less than it has. So it gets an address back only when the user has
        // changed it, and without one it keeps its own.
        let keeps = !item.ask_url || (typed == item.url && !typed.is_empty());
        let name = item.name.clone();
        let url = if keeps {
            Ok(String::new())
        } else {
            address::checked(&typed)
        };
        let url = match url {
            Ok(url) => url,
            Err(wrong) => return self.refuse(wrong, tx),
        };
        match self.shell.key_moves(&name, &url) {
            None => self.change(Action::SetProvider { name, url }, tx),
            Some((from, to)) => {
                let title = self.provider().map_or("", |item| &item.title);
                tx.announce(lang.key_moves(title, &from, &to), LiveRegion::Assertive);
                self.stays(); // a key that was typed was for the last one
                self.set_up.moves = Some(Moves {
                    name,
                    url,
                    from,
                    to,
                    new: false,
                });
                tx.focus_when_shown(ADDRESS, false); // beside the answers, and no key presses one
            }
        }
    }

    /// Takes back what is asked about the key, as when another address is typed.
    fn stays(&mut self) {
        if self.set_up.moves.take().is_some() {
            self.set_up.key.clear();
        }
        self.set_up.wrong = None;
    }

    /// The key that is set may go to the new place, whether `waja` has that address already or not.
    fn keep_key(&mut self, tx: &mut Tx) {
        match self.set_up.moves.take() {
            Some(Moves { name, url, .. }) => {
                let key = None;
                self.change(Action::MoveProvider { name, url, key }, tx);
            }
            None => self.change(Action::KeepKey, tx),
        }
    }

    // ---- the key ----

    /// The field of the key. What stands in it was typed for one provider and one place.
    fn key_field(&mut self) -> &mut SecretInput {
        let goes = self.key_goes();
        if self.set_up.key_for != goes {
            self.set_up.key.clear();
            self.set_up.key_for = goes;
        }
        &mut self.set_up.key
    }

    /// A field of one line drops line feeds without a word, and what is left of two lines is another key.
    /// Gives whether that is so, and then takes nothing.
    fn is_odd_key(&mut self, text: &str, tx: &mut Tx) -> bool {
        let lang = self.shell.settings().language;
        let breaks = ['\n', '\r', '\u{2028}', '\u{2029}'];
        let odd = bare(text).contains(breaks);
        if odd {
            self.set_up.key.clear();
            self.refuse(lang.text(words::KEY_ODD), tx);
        }
        odd
    }

    fn drops_key(&mut self, text: &str, tx: &mut Tx) {
        if !self.is_odd_key(text, tx) {
            self.set_up.wrong = None;
            self.key_field().paste(text);
        }
    }

    fn save_key(&mut self, tx: &mut Tx) {
        if self.set_up.key.is_empty() || self.shell.changing().is_some() {
            return;
        }
        let goes = self.key_goes();
        if goes.is_none() {
            return; // it is being looked at which provider there is
        }
        let is_for = self.set_up.key_for.take();
        // it leaves the field whatever comes of it, and is wiped at the end of this
        let typed = self.set_up.key.take_secret();
        let Some((provider, _)) = goes.filter(|goes| is_for.as_ref() == Some(goes)) else {
            return; // it was typed for another one
        };
        let key = match typed.expose_secret(key) {
            Ok(key) => key,
            Err(wrong) => return self.refuse(wrong, tx),
        };
        let action = match self.set_up.moves.take() {
            Some(Moves { name, url, .. }) => Action::MoveProvider {
                name,
                url,
                key: Some(key),
            },
            None => Action::SetKey { provider, key },
        };
        self.change(action, tx);
    }

    // ---- the folder ----

    /// Shows another folder. It is the one to work in once it is confirmed.
    pub fn choose_work_folder(&mut self, path: String) {
        self.set_up.folder = Some(path);
    }

    fn work_folder(&self) -> &str {
        let chosen = self.set_up.folder.as_ref();
        chosen.unwrap_or(&self.shell.settings().folder)
    }

    /// Confirms the folder that is shown. One that takes its time, on another computer, does not stand
    /// in the way of another one.
    fn use_folder(&mut self, tx: &mut Tx) {
        let path = self.work_folder().to_string();
        if self.shell.makes() != Some(&path) {
            self.set_up.by_keys = tx.by_keys();
            self.act(Action::SetFolder { path }, tx);
        }
    }
}

/// The key on its way to `waja`, or why it is none. Nobody is told what stood there.
fn key(typed: &str) -> Result<Secret, &'static str> {
    let typed = bare(typed);
    if typed.is_empty() || typed.contains(|c: char| c.is_whitespace() || c.is_control()) {
        Err(words::KEY_ODD)
    } else if typed.contains(|c: char| !c.is_ascii_graphic()) {
        Err(words::KEY_LETTERS)
    } else {
        Ok(Secret::new(typed.into()))
    }
}

/// A key without what comes along when it is copied: blanks, line ends and what nobody sees.
fn bare(typed: &str) -> &str {
    typed.trim_matches(|c: char| c.is_whitespace() || matches!(c, '\u{feff}' | '\u{200b}'))
}

// ---- the page ----

/// What the parts of the page are drawn with.
pub(super) struct Draw<'a> {
    pub(super) s: &'a Screen,
    pub(super) on: &'a Ground,
    pub(super) dark: bool,
    pub(super) narrow: bool,
}

pub fn page(s: &Screen, dark: bool, width: f32, narrow: bool) -> El {
    let lang = s.shell.settings().language;
    let on = &s.look.of(dark).window;
    let d = Draw { s, on, dark, narrow };
    if !s.shell.leads() {
        return preferences::page(s, on, width);
    }
    let title = lang.text(words::FIRST_USE);
    let head = col()
        .w_full()
        .pb(18.0)
        .gap(4.0)
        .child(
            row()
                .w_full()
                .items_center()
                .gap(8.)
                .flex_wrap()
                .child(
                    text(title)
                        .role("heading")
                        .font(look::TITLE)
                        .color(on.ink)
                        .wrap()
                        .grow(1.),
                )
                .child(super::updates::settings(s, on)),
        )
        .child(lines(lang.text(words::FIRST_USE_MEANS), on.mute));
    let mut all = col().w_full().max_w(WIDE).child(head).child(language_picker(on));
    if let Some(why) = s.shell.unknown() {
        all = all.child(el().w_full().pb(16.0).child(d.failed("note-setup", why, None)));
    }
    match s.shell.setup() {
        Some(setup) => {
            all = all.children(d.steps(setup));
        }
        None => {
            if s.shell.unknown().is_none() {
                all = all.child(lines(lang.text(words::SETUP_IS_READ), on.mute));
            }
            // what cannot be told may be because of the folder
            all = all.child(d.step(1, Step::Folder, &NOTHING));
        }
    }
    col()
        .key("setup")
        .w_full()
        .h_full()
        .scroll(ScrollSpec { stick_bottom: false })
        .drawn_rect_into(&s.view)
        .child(el().w_full().px(side_room(width)).pt(26.0).pb(40.0).child(all))
        .scroll_bar_styled(on.bar())
}

fn language_picker(on: &Ground) -> El {
    use crate::language::Language;
    let choice = |language, name: &'static str| {
        let selected = language == on.lang;
        parts::button(on, if selected { Kind::First } else { Kind::Plain }, name)
            .small()
            .on_press(move |s: &mut Screen, tx: &mut Tx| {
                if s.shell.settings().language != language {
                    s.act(Action::SetLanguage(language), tx);
                }
            })
            .build()
            .key(format!("language-{}", language.code()))
            .role("radio")
            .checked(selected)
    };
    row()
        .w_full()
        .items_center()
        .gap(6.)
        .pb(14.)
        .child(strong(if on.lang.english() { "Language" } else { "ภาษา" }, on.ink).grow(1.))
        .child(choice(Language::English, "English"))
        .child(choice(Language::Thai, "ไทย"))
}

/// What is set when nobody can tell.
static NOTHING: Setup = Setup {
    provider: String::new(),
    model: String::new(),
    url: String::new(),
    key: KeyState::Unknown,
    ready: false,
};

fn name(lang: crate::language::Language, step: Step) -> (&'static str, &'static str, &'static str) {
    match step {
        Step::Provider => (
            "step-provider",
            lang.text(words::PROVIDER),
            lang.text(words::CHANGE_PROVIDER),
        ),
        Step::Key => ("step-key", lang.text(words::KEY), lang.text(words::CHANGE_KEY)),
        Step::Model => ("step-model", lang.text(words::MODEL), lang.text(words::CHANGE_MODEL)),
        Step::Folder => (
            "step-folder",
            lang.text(words::WORK_FOLDER),
            lang.text(words::CHANGE_FOLDER),
        ),
    }
}

impl Draw<'_> {
    fn steps(&self, setup: &Setup) -> Vec<El> {
        let no_key = setup.key == KeyState::NotNeeded && !setup.provider.is_empty();
        let steps = [Step::Provider, Step::Key, Step::Model, Step::Folder];
        let steps = steps.into_iter().filter(|step| *step != Step::Key || !no_key);
        let steps = steps.enumerate().map(|(n, step)| self.step(n + 1, step, setup));
        steps.collect()
    }

    /// One step: its name, how it stands, and what there is to do when it is unfolded.
    fn step(&self, n: usize, step: Step, setup: &Setup) -> El {
        let (s, on) = (self.s, self.on);
        let is_open = s.step() == Some(step);
        let is_done = match step {
            Step::Provider => s.shell.missing() != Some(Step::Provider),
            Step::Key => !setup.provider.is_empty() && setup.key != KeyState::Missing,
            Step::Model => !setup.model.is_empty(),
            Step::Folder => s.shell.settings().made,
        };
        let (key, name, change) = name(self.on.lang, step);
        let mut says = col()
            .grow(1.0)
            .w(0.0)
            .child(text(name).font(look::strong(look::TEXT)).color(on.ink));
        if !is_open {
            says = if is_done {
                says.children(self.value(step, setup))
            } else {
                says.child(lines(on.lang.text(card::lacks(step)), on.mute))
            };
        }
        let change = (is_done && !is_open).then(|| {
            let button = parts::button(on, Kind::Plain, change).small();
            let button = if self.narrow {
                button.round(&icons::RENAME)
            } else {
                button
            };
            let action = button
                .off(s.shell.changing().is_some())
                .on_press(move |s: &mut Screen, tx: &mut Tx| s.unfold(Some(step), tx))
                .build()
                .key(format!("{key}-change"));
            if !self.narrow && !s.shell.leads() {
                action.radius(6.).fill(on.paper).border(1., on.line)
            } else {
                action
            }
        });
        let head = row()
            .key("head")
            .w_full()
            .min_h(36.0)
            .gap(12.0)
            .items_center()
            .children(
                s.shell
                    .leads()
                    .then(|| self.mark(n, is_open, is_done && !self.is_refused(step))),
            )
            .child(says)
            .children(change);
        // below the name, where there is room for that
        let left = if s.shell.leads() { 40.0 } else { 0.0 };
        let body = is_open.then(|| {
            let body = match step {
                Step::Provider => self.provider(is_done),
                Step::Key => self.key(is_done, setup),
                Step::Model => self.model(is_done),
                Step::Folder => self.folder(is_done),
            };
            let left = if self.narrow { 0.0 } else { left };
            body.key("body").w_full().pl(left).gap(12.0)
        });
        let reached = (step == Step::Model && !is_open).then(|| self.reached()).flatten();
        let reached = reached.map(|reached| el().key("answers").w_full().pl(left).child(reached));
        self.part(key, name).child(head).children(reached).children(body)
    }

    /// Whether the provider has said that the key is not good.
    fn is_refused(&self, step: Step) -> bool {
        step == Step::Key && self.s.shell.refuses_key()
    }

    fn part(&self, key: &'static str, name: &str) -> El {
        let part = col().key(key).role("group").label(name).w_full().py(14.0).gap(12.0);
        if self.s.shell.leads() {
            part.border_sides([1.0, 0.0, 0.0, 0.0], self.on.line)
        } else {
            part.min_h(76.).justify_center()
        }
    }

    fn mark(&self, n: usize, is_open: bool, is_done: bool) -> El {
        let on = self.on;
        let round = el().size(28.0, 28.0).radius(14.0).center().a11y_hidden();
        if is_open {
            round.fill(on.ink).child(strong(n.to_string(), on.paper))
        } else if is_done {
            round.child(parts::icon(&icons::DONE, on.good))
        } else {
            round.border(1.0, on.edge).child(small(n.to_string(), on.mute))
        }
    }

    /// What a step that is done is set to.
    fn value(&self, step: Step, setup: &Setup) -> Vec<El> {
        let lang = self.on.lang;
        let (s, on) = (self.s, self.on);
        let honest = |key: &'static str, says: &str| {
            memo(key, (says, on.ink), || {
                let says = parts::honest(says);
                small(&says, on.ink)
                    .truncate_middle()
                    .help_when_truncated(parts::loose(&says))
                    .w_full()
            })
        };
        match step {
            Step::Provider => vec![
                lines(self.title(&setup.provider), on.ink),
                honest("value-address", &setup.url),
            ],
            Step::Key if self.is_refused(step) => vec![lines(lang.text(words::KEY_REFUSED), on.bad)],
            Step::Key if setup.key == KeyState::Set => vec![lines(lang.text(words::KEY_IS_SET), on.ink)],
            Step::Key => vec![],
            Step::Model => vec![honest("value-model", &setup.model)],
            Step::Folder => vec![honest(
                "value-folder",
                &card::tilde(&s.shell.settings().folder, &s.home),
            )],
        }
    }

    /// What a provider is called.
    fn title<'a>(&'a self, name: &'a str) -> &'a str {
        let found = self.s.shell.providers().iter().find(|item| item.name == name);
        found.map_or(name, |item| &item.title)
    }

    /// What the provider that is set is called.
    fn set_title(&self) -> &str {
        self.s.shell.setup().map_or("", |setup| self.title(&setup.provider))
    }

    // ---- parts of a step ----

    /// Why something failed, in the words of `waja`, what to look at, and a button to try it again.
    fn failed(&self, key: &'static str, why: &str, hint: Option<&'static str>) -> El {
        let lang = self.on.lang;
        let again = parts::button(self.on, Kind::Plain, lang.text(words::AGAIN))
            .small()
            .icon(&icons::AGAIN)
            .on_press(|s: &mut Screen, tx: &mut Tx| s.act(Action::Page(Page::Setup), tx)) // asks for it all
            .build();
        col()
            .key("reached")
            .w_full()
            .items_start()
            .gap(8.0)
            .child(parts::why(self.on, key, lang.text(why), 0.0))
            .children(hint.map(|hint| lines(hint, self.on.ink)))
            .child(again)
    }

    /// Why what was typed cannot be used, or why `waja` did not take it.
    fn wrong(&self, step: Step) -> Option<El> {
        let why = self.s.set_up.wrong.or_else(|| self.s.shell.wrong(step))?;
        Some(
            el().key("wrong")
                .w_full()
                .child(parts::why(self.on, "note-step", self.on.lang.text(why), 0.0)),
        )
    }

    /// What does the step, and a button to leave it as it was when it is done already.
    fn buttons(&self, step: Step, is_done: bool, does: Option<El>) -> Option<El> {
        let lang = self.on.lang;
        let changing = self.s.shell.changing().is_some();
        let cancel = (is_done && self.s.set_up.open == Some(step) && !changing).then(|| {
            parts::button(self.on, Kind::Plain, lang.text(words::CANCEL))
                .on_press(|s: &mut Screen, tx: &mut Tx| s.unfold(None, tx))
                .build()
                .key("cancel")
        });
        let saves = changing.then(|| small(lang.text(words::SAVES), self.on.mute).key("saves"));
        let all: Vec<El> = [does, cancel, saves].into_iter().flatten().collect();
        (!all.is_empty()).then(|| {
            row()
                .key("buttons")
                .w_full()
                .gap(10.0)
                .flex_wrap()
                .items_center()
                .children(all)
        })
    }

    /// The word that the key travels unprotected, when it does.
    fn open_way(&self, url: &str) -> Option<El> {
        let lang = self.on.lang;
        address::is_open(url).then(|| {
            row()
                .key("open-way")
                .w_full()
                .gap(8.0)
                .child(parts::icon(&icons::OPEN, self.on.bad))
                .child(lines(lang.text(words::ADDRESS_OPEN), self.on.ink).grow(1.0).w(0.0))
        })
    }

    // ---- the provider ----

    fn provider(&self, is_done: bool) -> El {
        let lang = self.on.lang;
        let (s, on) = (self.s, self.on);
        // what is asked about the key stands alone, so that nobody has to look for it
        if let (Some(item), Some(moves)) = (s.provider(), &s.set_up.moves) {
            return col().child(self.address(item)).child(self.moves(item, moves));
        }
        let body = col().child(lines(lang.text(words::PROVIDER_MEANS), on.mute)).child(
            col()
                .w_full()
                .child(lines(lang.text(words::PROVIDER_HELP), on.ink))
                .child(lines(lang.text(words::PROVIDER_KEY), on.ink)),
        );
        let all = s.shell.providers();
        if all.is_empty() {
            return body.child(match s.shell.wrong(Step::Provider) {
                Some(why) => self.failed("note-step", why, None),
                None => lines(lang.text(words::SETUP_IS_READ), on.mute),
            });
        }
        let mut all: Vec<Choice> = all
            .iter()
            .map(|item| Choice {
                id: item.name.clone(),
                name: item.title.clone(),
                about: if lang.english() {
                    item.description.clone()
                } else {
                    words::about_provider(&item.name).map_or_else(|| item.description.clone(), str::to_string)
                },
                note: match item.key {
                    KeyState::Set => lang.text(words::HAS_KEY),
                    KeyState::NotNeeded => lang.text(words::NEEDS_NO_KEY),
                    _ => "",
                },
            })
            .collect();
        all.sort_by_key(|choice| choice.id != "litellm"); // the rest stays as `waja` has it
        let marked = s.provider();
        let press = |s: &mut Screen, name: &str, _: &mut Tx| {
            s.stays();
            s.set_up.marked = Some(name.into());
        };
        let name = marked.map(|item| item.name.as_str());
        let list = self.picker(
            lang.text(words::PROVIDER),
            lang.text(words::SEARCH_PROVIDER),
            all,
            name,
            press,
        );
        let body = body.child(list);
        let Some(item) = marked else { return body };
        let does = parts::button(on, Kind::First, lang.use_provider(&item.title))
            .off(s.shell.changing().is_some())
            .on_press(Screen::use_provider)
            .build()
            .key("use-provider");
        body.children(item.ask_url.then(|| self.address(item)))
            .children(self.wrong(Step::Provider))
            .children(self.buttons(Step::Provider, is_done, Some(does)))
    }

    fn address(&self, item: &ProviderItem) -> El {
        let lang = self.on.lang;
        let (s, on) = (self.s, self.on);
        let other = s.other_address();
        let edit = &other.as_ref().unwrap_or(&s.set_up.address).edit;
        let label = lang.address_of(&item.title);
        let input = TextInput::new(edit)
            .label(&label)
            .placeholder(lang.text(words::ADDRESS_HINT))
            .width(None)
            .on_edit(Screen::address)
            .on_change(|s: &mut Screen, _: &mut Tx| s.stays())
            .on_submit(Screen::use_provider);
        col()
            .key("address-field")
            .w_full()
            .gap(6.0)
            .child(strong(label, on.ink).a11y_hidden())
            .child(parts::field(on, input).key(ADDRESS))
            .children(self.open_way(&edit.text))
    }

    /// Asks where the key goes. No answer stands out, so that the look does not lead the hand.
    fn moves(&self, item: &ProviderItem, moves: &Moves) -> El {
        let lang = self.on.lang;
        let on = self.on;
        let asks = lang.key_moves(&item.title, &moves.from, &moves.to);
        let cancel = parts::button(on, Kind::Plain, lang.text(words::CANCEL))
            .on_press(|s: &mut Screen, _: &mut Tx| s.stays())
            .build()
            .key("cancel");
        let card = col().key(MOVES).role("group").label(&asks).w_full().gap(12.0).child(
            text(&asks)
                .font(look::TEXT)
                .color(on.ink)
                .wrap()
                .wrap_anywhere()
                .w_full(),
        );
        let answers = row().key("buttons").w_full().gap(10.0).flex_wrap().items_center();
        if moves.new {
            let save = self.save_key();
            return card
                .child(self.key_input(&lang.key_of(&moves.to)))
                .children(self.wrong(Step::Provider))
                .child(answers.child(save).child(cancel));
        }
        let new = parts::button(on, Kind::Plain, lang.text(words::NEW_KEY))
            .on_press(|s: &mut Screen, tx: &mut Tx| {
                if let Some(moves) = &mut s.set_up.moves {
                    moves.new = true;
                    tx.focus_when_shown(KEY, false);
                }
            })
            .build()
            .key("new-key");
        card.child(answers.child(self.old_key()).child(new).child(cancel))
    }

    /// The button that lets the key that is set go to the new place. It is an answer like those of a
    /// question, so it takes no press that was meant for something else.
    fn old_key(&self) -> El {
        let lang = self.on.lang;
        let button = parts::button(self.on, Kind::Plain, lang.text(words::OLD_KEY))
            .off(self.s.shell.changing().is_some())
            .on_press(|s: &mut Screen, tx: &mut Tx| {
                if s.is_meant(KEEP, tx) {
                    s.keep_key(tx);
                }
            })
            .build();
        self.s.careful(button, KEEP, Some(&self.s.view))
    }

    // ---- the key ----

    fn save_key(&self) -> El {
        let lang = self.on.lang;
        let s = self.s;
        parts::button(self.on, Kind::First, lang.text(words::SAVE_KEY))
            .off(s.set_up.key.is_empty() || s.shell.changing().is_some() || s.key_goes().is_none())
            .on_press(Screen::save_key)
            .build()
            .key("save-key")
    }

    /// The field with its name, and who else sees what is put into it.
    fn key_input(&self, label: &str) -> El {
        let lang = self.on.lang;
        let (s, on) = (self.s, self.on);
        let key = &s.set_up.key;
        let (line, edge) = if key.is_focused() {
            (2.0, on.ink)
        } else {
            (1.0, on.edge)
        };
        let field = rune::secret_input(key, look::TEXT)
            .label(label)
            .placeholder(lang.text(words::KEY_HINT), on.mute)
            .color(on.ink)
            .on_secret_edit(Screen::key_field)
            .on_input_paste(|s: &mut Screen, pasted: &ClipboardContent, tx: &mut Tx| s.is_odd_key(pasted.text(), tx))
            .on_input_change(|s: &mut Screen, _: &mut Tx| s.set_up.wrong = None)
            .on_drop_text(|s: &mut Screen, text: &str, tx: &mut Tx| s.drops_key(text, tx))
            .on_submit(Screen::save_key);
        let field = row()
            .w_full()
            .radius(radius::FIELD)
            .fill(on.field)
            .border(line, edge)
            .child(field.key(KEY).grow(1.0).w(0.0).px(14.0).py(10.0));
        let seen = row()
            .w_full()
            .gap(8.0)
            .child(parts::icon(&icons::TERMINAL, on.mute))
            .child(lines(lang.text(words::KEY_SEEN), on.ink).grow(1.0).w(0.0));
        col()
            .w_full()
            .gap(12.0)
            .child(
                col()
                    .w_full()
                    .gap(6.0)
                    .child(strong(label, on.ink).a11y_hidden())
                    .child(field),
            )
            .child(seen)
    }

    fn key(&self, is_done: bool, setup: &Setup) -> El {
        let lang = self.on.lang;
        let (s, on) = (self.s, self.on);
        let is_own = s.provider().is_some_and(|item| item.ask_url);
        // `waja` has the new address already, and nobody has said yet whether its key may go there
        let waits = s.shell.key_waits();
        let asks = waits.as_ref().map(|(from, to)| {
            let asks = lang.key_moves(self.set_title(), from, to);
            lines(asks, on.ink).wrap_anywhere().key("asks")
        });
        let does = match waits {
            Some(_) => row().gap(10.0).flex_wrap().child(self.save_key()).child(self.old_key()),
            None => self.save_key(),
        };
        col()
            .child(lines(lang.text(words::KEY_MEANS), on.mute))
            .children(asks)
            .child(self.key_input(&lang.key_of(self.set_title())))
            .children(is_own.then(|| lines(lang.text(words::KEY_ANY), on.mute).key("any")))
            .children(self.open_way(&setup.url))
            .children(self.wrong(Step::Key))
            .children(self.buttons(Step::Key, is_done, Some(does)))
    }

    // ---- the model ----

    /// Whether the provider answers: that is how it shows whether its address and the key are good.
    fn reached(&self) -> Option<El> {
        let lang = self.on.lang;
        let (shell, on) = (&self.s.shell, self.on);
        if shell.asks_models() {
            return Some(lines(lang.asks_models(self.set_title()), on.mute).key("reached"));
        }
        if let Some(why) = shell.no_models() {
            // the words of `waja` for a computer or a program that does not answer
            let silent = why.contains(" cannot be reached at ");
            let hint = if silent {
                lang.text(words::NOT_REACHED)
            } else {
                lang.text(words::MODELS_FAILED)
            };
            return Some(self.failed("note-models", why, Some(hint)));
        }
        let count = shell.models().len();
        (count > 0).then(|| {
            row()
                .key("reached")
                .w_full()
                .gap(8.0)
                .items_center()
                .child(parts::icon(&icons::DONE, on.good))
                .child(lines(lang.models_told(count), on.ink).grow(1.0).w(0.0))
        })
    }

    fn model(&self, is_done: bool) -> El {
        let lang = self.on.lang;
        let (s, on) = (self.s, self.on);
        let reached = self.reached();
        let body = col().child(lines(lang.text(words::MODEL_MEANS), on.mute));
        let told = !s.shell.asks_models();
        let set = s.shell.setup().map(|setup| setup.model.as_str());
        let list = told.then(|| {
            let choice = |id: &String| Choice {
                id: id.clone(),
                name: id.clone(),
                ..Choice::default()
            };
            let all = s.shell.models().iter().map(choice).collect();
            let press = |s: &mut Screen, id: &str, tx: &mut Tx| s.change(Action::SetModel { id: id.into() }, tx);
            self.picker(lang.text(words::MODEL), lang.text(words::SEARCH_MODEL), all, set, press)
        });
        let none = (told && s.shell.models().is_empty()).then(|| match s.shell.no_models() {
            Some(_) => lang.text(words::TYPE_MODEL),
            None => lang.text(words::MODELS_NONE),
        });
        // one that is not in the list, as the user has typed it
        let typed = s.set_up.search.text.trim().to_string();
        let own = (told && !typed.is_empty() && !s.shell.models().iter().any(|id| self.finds(id))).then(|| {
            let id = typed.clone();
            parts::button(on, Kind::First, lang.use_model(&parts::honest(&typed)))
                .off(s.shell.changing().is_some())
                .on_press(move |s: &mut Screen, tx: &mut Tx| s.change(Action::SetModel { id: id.clone() }, tx))
                .build()
                .key("use-model")
        });
        body.children(reached)
            .children(none.map(|none| lines(none, on.ink).key("none")))
            .children(list)
            .children(self.wrong(Step::Model))
            .children(self.buttons(Step::Model, is_done, own))
    }

    // ---- the folder ----

    fn folder(&self, is_done: bool) -> El {
        let lang = self.on.lang;
        let (s, on) = (self.s, self.on);
        let does = parts::button(on, Kind::First, lang.text(words::USE_FOLDER))
            .off(s.shell.makes() == Some(s.work_folder()))
            .on_press(Screen::use_folder)
            .build()
            .key(CONFIRM);
        let other = parts::button(on, Kind::Plain, lang.text(words::OTHER_FOLDER))
            .icon(&icons::FOLDER)
            .on_press(move |_: &mut Screen, tx: &mut Tx| {
                folder_dialog(lang, tx, |s: &mut Screen, path, _| s.choose_work_folder(path));
            })
            .build();
        let path = el()
            .w_full()
            .px(14.0)
            .py(10.0)
            .radius(radius::FIELD)
            .fill(on.field)
            .child(parts::folder_text(
                on,
                "work-folder",
                &card::tilde(s.work_folder(), &s.home),
            ));
        col()
            .child(lines(lang.text(words::FOLDER_MEANS), on.mute))
            .child(path)
            .children(self.wrong(Step::Folder))
            .children(s.note.as_ref().map(|note| {
                el().key("note")
                    .w_full()
                    .child(parts::why(on, "note-window", note, 0.0))
            }))
            .children(self.buttons(
                Step::Folder,
                is_done,
                Some(row().key("folders").gap(10.0).flex_wrap().child(does).child(other)),
            ))
    }

    // ---- what is no step ----

    /// When Waja asks before it does something.
    fn asks(&self) -> El {
        let lang = self.on.lang;
        let on = self.on;
        let settings = self.s.shell.settings();
        let every = settings.every;
        let locked = self.s.shell.every_locked();
        let all = settings.all_for(settings.permissions.mode);
        let choice = |name: &'static str, means: &'static str, is_on: bool, press: fn(&mut Screen, &mut Tx)| {
            let dot = is_on.then(|| el().size(10.0, 10.0).radius(5.0).fill(on.ink));
            let (line, edge) = if is_on { (2.0, on.ink) } else { (1.0, on.edge) };
            row()
                .key(name)
                .role("radio")
                .label(name)
                .description(means)
                .checked(is_on)
                .focus_selected(is_on)
                .w_full()
                .min_h(44.0)
                .px(10.0)
                .py(6.0)
                .gap(12.0)
                .items_center()
                .radius(radius::ROW)
                .fill(on.paper)
                .hover_fill(on.touched(on.paper))
                .press_fill(on.pressed(on.paper))
                .focusable(true)
                .tab_always(true)
                .on_press(press)
                .child(
                    el().size(20.0, 20.0)
                        .radius(10.0)
                        .center()
                        .border(line, edge)
                        .children(dot),
                )
                .child(
                    col()
                        .grow(1.0)
                        .w(0.0)
                        .child(text(name).font(look::TEXT).color(on.ink).wrap().w_full())
                        .child(lines(means, on.mute).a11y_hidden()),
                )
        };
        let choices = col()
            .role("radiogroup")
            .label(lang.text(words::ASKS))
            .w_full()
            .focus_group()
            .child(choice(
                lang.text(words::ASKS_CHANGES),
                lang.text(words::ASKS_CHANGES_MEANS),
                !every && !settings.without_prompts && !all,
                |s, tx| s.act(Action::SetEvery { every: false }, tx),
            ))
            .children((!locked).then(|| {
                choice(
                    lang.text(words::ASKS_EVERY),
                    lang.text(words::ASKS_EVERY_MEANS),
                    every,
                    |s, tx| s.act(Action::SetEvery { every: true }, tx),
                )
            }))
            .child(choice(
                lang.text(words::ASKS_QUIET),
                lang.text(words::ASKS_QUIET_MEANS),
                !every && settings.without_prompts && !all,
                |s, tx| s.act(Action::RunWithoutPrompts, tx),
            ))
            .children(settings.permissions.can_allow_all_commands().then(|| {
                choice(
                    lang.text(words::ASKS_ALL),
                    lang.text(super::permissions::all_scope(settings.permissions.mode)),
                    all,
                    |s, _| {
                        let mode = s.shell.settings().permissions.mode;
                        if !s.shell.settings().all_for(mode) {
                            s.studio.composer = None;
                            s.sure = Some(super::sure::Sure::AllowAllCommands(mode));
                        }
                    },
                )
            }));
        self.part("asks", lang.text(words::ASKS))
            .child(
                text(lang.text(words::ASKS))
                    .font(look::strong(look::TEXT))
                    .color(on.ink),
            )
            .children((!self.s.shell.permissions_locked()).then(|| super::permissions::button(self.s, on, false)))
            .children(
                if let Some(super::composer::Menu::Permissions) = self.s.studio.composer {
                    Some(super::permissions::menu(self.s, on, 880.))
                } else {
                    None
                },
            )
            .children(if settings.permissions.always_ask {
                Some(lines(lang.text(words::ASKS_REQUIRED), on.mute))
            } else if settings.permissions.deny_prompts {
                Some(lines(lang.text(words::ASKS_QUIET_REQUIRED), on.mute))
            } else {
                (!self.s.shell.permissions_locked() && !(every && locked)).then_some(choices)
            })
            .child(lines(lang.text(words::ASKS_FROM_NOW), on.mute))
    }

    /// Whether the key that opens the island could be had. A web page has none.
    fn shortcut(&self) -> Option<El> {
        let lang = self.on.lang;
        let on = self.on;
        if self.s.voice.available {
            return Some(super::voice::settings_button(on));
        }
        let works = self.s.shortcut.as_ref()?;
        let says = match works {
            Ok(()) => vec![lines(lang.text(words::SHORTCUT_WORKS), on.ink)],
            Err(why) => vec![
                lines(lang.text(words::SHORTCUT_FAILED), on.ink),
                lines(why, on.mute).wrap_anywhere(),
            ],
        };
        let part = self.part("shortcut", lang.text(words::SHORTCUT));
        Some(
            part.child(
                text(lang.text(words::SHORTCUT))
                    .font(look::strong(look::TEXT))
                    .color(on.ink),
            )
            .child(col().w_full().gap(2.0).children(says))
            .gap(4.0),
        )
    }

    // ---- a list to choose from ----

    /// Whether a text holds every word of what is searched for.
    fn finds(&self, text: &str) -> bool {
        let text = text.to_lowercase();
        let wanted = self.s.set_up.search.text.to_lowercase();
        wanted.split_whitespace().all(|word| text.contains(word))
    }

    /// A list with a field that makes it shorter. Only the rows that are seen are drawn.
    fn picker(
        &self,
        label: &'static str,
        search: &'static str,
        all: Vec<Choice>,
        marked: Option<&str>,
        press: fn(&mut Screen, &str, &mut Tx),
    ) -> El {
        let lang = self.on.lang;
        let (s, on, dark) = (self.s, self.on, self.dark);
        let none = all.is_empty();
        let found = |choice: &Choice| self.finds(&format!("{} {}", choice.name, choice.about));
        let shown: Rc<[Choice]> = all.into_iter().filter(found).collect();
        let field = TextInput::new(&s.set_up.search)
            .label(search)
            .placeholder(search)
            .leading_icon(&icons::SEARCH)
            .width(None)
            .on_edit(|s: &mut Screen| &mut s.set_up.search);
        let field = parts::field(on, field).key(SEARCH);
        if shown.is_empty() {
            let nothing = (!none).then(|| lines(lang.text(words::NO_MATCH), on.mute));
            return col().key("picker").w_full().gap(10.0).child(field).children(nothing);
        }
        let marked = marked.map(str::to_string);
        let keys = Rc::clone(&shown);
        let selected = marked.clone();
        let rows = col()
            .key("choices")
            .role("listbox")
            .label(label)
            .w_full()
            .focus_group()
            .growth(GrowthSpec::default())
            .virtual_rows(
                shown.len(),
                44.0,
                move |_: &Screen, n| Cow::Owned(keys[n].id.clone()),
                move |s: &Screen, n| {
                    let choice = &shown[n];
                    let is_marked = marked.as_ref() == Some(&choice.id);
                    let on = &s.look.of(dark).window;
                    choice.draw(on, is_marked, press).position_in_set(n + 1, shown.len())
                },
            )
            .reveal_selected(true)
            .virtual_selected_row(selected.as_deref());
        let list = col()
            .key("choices-view")
            .w_full()
            .max_h(if s.shell.leads() || self.narrow { LIST } else { 396. })
            .py(4.0)
            .pl(4.0)
            .pr(14.0) // where the bar is
            .scroll(ScrollSpec { stick_bottom: false })
            .child(rows);
        let list = el()
            .w_full()
            .radius(radius::CARD)
            .border(1.0, on.line)
            .clip_rounded(radius::CARD)
            .child(list.scroll_bar_styled(on.firm_bar().track_inset(radius::CARD).always_visible()));
        col().key("picker").w_full().gap(10.0).child(field).child(list)
    }
}

/// Something in a list that can be chosen.
#[derive(Default)]
struct Choice {
    id: String,
    name: String,
    about: String,
    note: &'static str,
}

impl Choice {
    fn draw(&self, on: &Ground, is_marked: bool, press: fn(&mut Screen, &str, &mut Tx)) -> El {
        let name = parts::honest(&self.name);
        let says = text(&name)
            .font(look::TEXT)
            .color(on.ink)
            .truncate_middle()
            .help_when_truncated(parts::loose(&name))
            .w_full();
        let about = (!self.about.is_empty()).then(|| lines(&self.about, on.mute).a11y_hidden());
        let note = (!self.note.is_empty()).then(|| small(self.note, on.ink).a11y_hidden());
        let id = self.id.clone();
        let ground = if is_marked {
            look::toward(on.paper, on.selection(), 0.12)
        } else {
            on.paper
        };
        row()
            .role("option")
            .label(name)
            .description(format!("{} {}", self.about, self.note).trim())
            .focus_selected(is_marked)
            .w_full()
            .min_h(44.0)
            .px(10.0)
            .py(6.0)
            .gap(10.0)
            .items_center()
            .radius(radius::FIELD)
            .fill(ground)
            .hover_fill(on.touched(ground))
            .press_fill(on.pressed(ground))
            .focusable(true)
            .on_press(move |s: &mut Screen, tx: &mut Tx| press(s, &id, tx))
            .child(col().grow(1.0).w(0.0).child(says).children(about))
            .children(note)
            .children(is_marked.then(|| parts::icon(&icons::DONE, on.selection())))
    }
}
