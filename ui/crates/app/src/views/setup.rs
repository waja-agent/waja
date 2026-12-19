//! The first use and the settings: who serves the models, the key, the model and the folder to work
//! in. Each step says what is done or what is missing, and one at a time is unfolded.
//!
//! The key is in the field while it is typed, and nowhere else in the app. The button takes it out,
//! and so does whatever else happens to the field.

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

/// How wide the page gets, and how high a list in it.
const WIDE: f32 = 680.0;
const LIST: f32 = 264.0;

/// What the user does on this page and the shell does not know. Nothing of it counts before a button is
/// pressed.
#[derive(Debug, Default)]
pub struct SetUp {
    /// The step that the user has unfolded. Without it, it is the one that is missing.
    pub(super) open: Option<Step>,
    /// The provider that is marked in the list, by its name.
    pub(super) marked: Option<String>,
    address: Address,
    key: SecretInput,
    pub(super) search: TextEdit,
    /// The folder that was chosen in place of the one of the settings.
    folder: Option<String>,
    /// Why what was typed cannot be used.
    pub(super) wrong: Option<&'static str>,
    /// Whether the last button was pressed with a key.
    by_keys: bool,
}

/// The address in its field, and the provider it is for.
#[derive(Debug, Default)]
struct Address {
    of: String,
    edit: TextEdit,
}

impl SetUp {
    /// Another step is unfolded. A key that was not sent does not stay.
    fn turn(&mut self, open: Option<Step>) {
        self.open = open;
        self.key.clear();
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
        shell.changing().or(self.set_up.open).or_else(|| shell.missing())
    }

    pub(super) fn stage(&self) -> Stage {
        let shell = &self.shell;
        let steps = [Step::Provider, Step::Key, Step::Model, Step::Folder];
        let wrong = steps.into_iter().find_map(|step| shell.wrong(step));
        Stage {
            page: shell.page(),
            step: self.step(),
            changing: shell.changing(),
            wrong: wrong.or_else(|| shell.unknown()).map(str::to_string),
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
            && self.shell.wrong(step).is_none()
        {
            self.set_up.done();
        }
        let now = self.stage();
        if before.page == Page::Setup && now.step != before.step {
            self.set_up.turn(self.set_up.open);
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

    /// Looks whether another page is shown, for who has told the shell something past [`Screen::on`].
    pub fn leaves_setup(&mut self) {
        if self.shell.page() != Page::Setup {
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
    fn unfold(&mut self, step: Option<Step>, tx: &mut Tx) {
        self.set_up.by_keys = tx.by_keys();
        self.set_up.done();
        self.set_up.open = step;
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
        match url {
            Ok(url) => self.change(Action::SetProvider { name, url }, tx),
            Err(wrong) => self.refuse(wrong, tx),
        }
    }

    // ---- the key ----

    /// A field of one line drops line feeds without a word, and what is left of two lines is another key.
    fn pastes_key(&mut self, pasted: &ClipboardContent, tx: &mut Tx) -> bool {
        let breaks = ['\n', '\r', '\u{2028}', '\u{2029}'];
        let odd = pasted.text().trim_end_matches(breaks).contains(breaks);
        if odd {
            self.set_up.key.clear();
            self.refuse(words::KEY_ODD, tx);
        }
        odd
    }

    fn save_key(&mut self, tx: &mut Tx) {
        if self.set_up.key.is_empty() || self.shell.changing().is_some() {
            return;
        }
        // it leaves the field whatever comes of it, and is wiped at the end of this
        let typed = self.set_up.key.take_secret();
        let provider = self.shell.setup().map(|setup| setup.provider.clone());
        match (typed.expose_secret(key), provider) {
            (Some(key), Some(provider)) => self.change(Action::SetKey { provider, key }, tx),
            (None, _) => self.refuse(words::KEY_ODD, tx),
            (_, None) => {}
        }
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

/// The key on its way to `waja`. One with a blank or a control character in it is none, and nobody is
/// told what stood there.
fn key(typed: &str) -> Option<Secret> {
    let odd = |c: char| c.is_whitespace() || c.is_control();
    (!typed.contains(odd)).then(|| Secret::new(typed.into()))
}

// ---- the page ----

/// What the parts of the page are drawn with.
struct Draw<'a> {
    s: &'a Screen,
    on: &'a Ground,
    dark: bool,
    narrow: bool,
}

pub fn page(s: &Screen, dark: bool, width: f32, narrow: bool) -> El {
    let on = &s.look.of(dark).window;
    let d = Draw { s, on, dark, narrow };
    let leads = s.shell.leads();
    let title = if leads { words::FIRST_USE } else { words::SET_UP };
    let head = col()
        .w_full()
        .pb(18.0)
        .gap(4.0)
        .child(text(title).role("heading").font(look::TITLE).color(on.ink).wrap())
        .children(leads.then(|| lines(words::FIRST_USE_MEANS, on.mute)));
    let mut all = col().w_full().max_w(WIDE).child(head);
    if let Some(why) = s.shell.unknown() {
        all = all.child(el().w_full().pb(16.0).child(d.failed("note-setup", why, None)));
    }
    match s.shell.setup() {
        Some(setup) => {
            all = all.children(d.steps(setup));
            if !leads {
                all = all.child(d.asks()).children(d.shortcut());
            }
        }
        None if s.shell.unknown().is_none() => all = all.child(lines(words::SETUP_IS_READ, on.mute)),
        None => {}
    }
    col()
        .key("setup")
        .w_full()
        .h_full()
        .scroll(ScrollSpec { stick_bottom: false })
        .child(el().w_full().px(side_room(width)).pt(26.0).pb(40.0).child(all))
        .scroll_bar_styled(on.bar())
}

fn name(step: Step) -> (&'static str, &'static str, &'static str) {
    match step {
        Step::Provider => ("step-provider", words::PROVIDER, words::CHANGE_PROVIDER),
        Step::Key => ("step-key", words::KEY, words::CHANGE_KEY),
        Step::Model => ("step-model", words::MODEL, words::CHANGE_MODEL),
        Step::Folder => ("step-folder", words::WORK_FOLDER, words::CHANGE_FOLDER),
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
        let (key, name, change) = name(step);
        let mut says = col()
            .grow(1.0)
            .w(0.0)
            .child(text(name).font(look::strong(look::TEXT)).color(on.ink));
        if !is_open {
            says = if is_done {
                says.children(self.value(step, setup))
            } else {
                says.child(lines(card::lacks(step), on.mute))
            };
        }
        let change = (is_done && !is_open).then(|| {
            let button = parts::button(on, Kind::Plain, change).small();
            let button = if self.narrow {
                button.round(&icons::RENAME)
            } else {
                button
            };
            button
                .off(s.shell.changing().is_some())
                .on_press(move |s: &mut Screen, tx: &mut Tx| s.unfold(Some(step), tx))
                .build()
                .key(format!("{key}-change"))
        });
        let head = row()
            .key("head")
            .w_full()
            .min_h(36.0)
            .gap(12.0)
            .items_center()
            .children(s.shell.leads().then(|| self.mark(n, is_open, is_done)))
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

    fn part(&self, key: &'static str, name: &str) -> El {
        col()
            .key(key)
            .role("group")
            .label(name)
            .w_full()
            .py(14.0)
            .gap(12.0)
            .border_sides([1.0, 0.0, 0.0, 0.0], self.on.line)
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
            Step::Key if setup.key == KeyState::Set => vec![lines(words::KEY_IS_SET, on.ink)],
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
        let again = parts::button(self.on, Kind::Plain, words::AGAIN)
            .small()
            .icon(&icons::AGAIN)
            .on_press(|s: &mut Screen, tx: &mut Tx| s.act(Action::Page(Page::Setup), tx)) // asks for it all
            .build();
        col()
            .key("reached")
            .w_full()
            .items_start()
            .gap(8.0)
            .child(parts::why(self.on, key, why, 0.0))
            .children(hint.map(|hint| lines(hint, self.on.ink)))
            .child(again)
    }

    /// Why what was typed cannot be used, or why `waja` did not take it.
    fn wrong(&self, step: Step) -> Option<El> {
        let why = self.s.set_up.wrong.or_else(|| self.s.shell.wrong(step))?;
        Some(
            el().key("wrong")
                .w_full()
                .child(parts::why(self.on, "note-step", why, 0.0)),
        )
    }

    /// What does the step, and a button to leave it as it was when it is done already.
    fn buttons(&self, step: Step, is_done: bool, does: Option<El>) -> Option<El> {
        let changing = self.s.shell.changing().is_some();
        let cancel = (is_done && self.s.set_up.open == Some(step) && !changing).then(|| {
            parts::button(self.on, Kind::Plain, words::CANCEL)
                .on_press(|s: &mut Screen, tx: &mut Tx| s.unfold(None, tx))
                .build()
        });
        let saves = changing.then(|| small(words::SAVES, self.on.mute));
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
        address::is_open(url).then(|| {
            row()
                .key("open-way")
                .w_full()
                .gap(8.0)
                .child(parts::icon(&icons::OPEN, self.on.bad))
                .child(lines(words::ADDRESS_OPEN, self.on.ink).grow(1.0).w(0.0))
        })
    }

    // ---- the provider ----

    fn provider(&self, is_done: bool) -> El {
        let (s, on) = (self.s, self.on);
        let body = col().child(lines(words::PROVIDER_MEANS, on.mute));
        let all = s.shell.providers();
        if all.is_empty() {
            return body.child(match s.shell.wrong(Step::Provider) {
                Some(why) => self.failed("note-step", why, None),
                None => lines(words::SETUP_IS_READ, on.mute),
            });
        }
        let mut all: Vec<Choice> = all
            .iter()
            .map(|item| Choice {
                id: item.name.clone(),
                name: item.title.clone(),
                about: words::about_provider(&item.name).map_or_else(|| item.description.clone(), str::to_string),
                note: match item.key {
                    KeyState::Set => words::HAS_KEY,
                    KeyState::NotNeeded => words::NEEDS_NO_KEY,
                    _ => "",
                },
            })
            .collect();
        all.sort_by_key(|choice| choice.id != "litellm"); // the rest stays as `waja` has it
        let marked = s.provider();
        let press = |s: &mut Screen, name: &str, _: &mut Tx| {
            s.set_up.marked = Some(name.into());
            s.set_up.wrong = None;
        };
        let name = marked.map(|item| item.name.as_str());
        let list = self.picker(words::PROVIDER, words::SEARCH_PROVIDER, all, name, press);
        let body = body.child(list);
        let Some(item) = marked else { return body };
        let does = parts::button(on, Kind::First, words::use_provider(&item.title))
            .off(s.shell.changing().is_some())
            .on_press(Screen::use_provider)
            .build();
        body.children(item.ask_url.then(|| self.address(item)))
            .children(self.wrong(Step::Provider))
            .children(self.buttons(Step::Provider, is_done, Some(does)))
    }

    fn address(&self, item: &ProviderItem) -> El {
        let (s, on) = (self.s, self.on);
        let other = s.other_address();
        let edit = &other.as_ref().unwrap_or(&s.set_up.address).edit;
        let label = words::address_of(&item.title);
        let input = TextInput::new(edit)
            .label(&label)
            .placeholder(words::ADDRESS_HINT)
            .width(None)
            .on_edit(Screen::address)
            .on_change(|s: &mut Screen, _: &mut Tx| s.set_up.wrong = None)
            .on_submit(Screen::use_provider);
        col()
            .key("address-field")
            .w_full()
            .gap(6.0)
            .child(strong(label, on.ink).a11y_hidden())
            .child(parts::field(on, input).key(ADDRESS))
            .children(self.open_way(&edit.text))
    }

    // ---- the key ----

    fn key(&self, is_done: bool, setup: &Setup) -> El {
        let (s, on) = (self.s, self.on);
        let key = &s.set_up.key;
        let label = words::key_of(self.set_title());
        let (line, edge) = if key.is_focused() {
            (2.0, on.ink)
        } else {
            (1.0, on.edge)
        };
        let field = rune::secret_input(key, look::TEXT)
            .label(&label)
            .placeholder(words::KEY_HINT, on.mute)
            .color(on.ink)
            .on_secret_edit(|s: &mut Screen| &mut s.set_up.key)
            .on_input_paste(Screen::pastes_key)
            .on_input_change(|s: &mut Screen, _: &mut Tx| s.set_up.wrong = None)
            .on_submit(Screen::save_key);
        let field = row()
            .w_full()
            .radius(radius::FIELD)
            .fill(on.field)
            .border(line, edge)
            .child(field.key(KEY).grow(1.0).w(0.0).px(14.0).py(10.0));
        let is_own = s.provider().is_some_and(|item| item.ask_url);
        let does = parts::button(on, Kind::First, words::SAVE_KEY)
            .off(key.is_empty() || s.shell.changing().is_some())
            .on_press(Screen::save_key)
            .build()
            .key("save-key");
        let seen = row()
            .w_full()
            .gap(8.0)
            .child(parts::icon(&icons::TERMINAL, on.mute))
            .child(lines(words::KEY_SEEN, on.ink).grow(1.0).w(0.0));
        col()
            .child(lines(words::KEY_MEANS, on.mute))
            .child(
                col()
                    .w_full()
                    .gap(6.0)
                    .child(strong(label, on.ink).a11y_hidden())
                    .child(field),
            )
            .child(seen)
            .children(is_own.then(|| lines(words::KEY_ANY, on.mute).key("any")))
            .children(self.open_way(&setup.url))
            .children(self.wrong(Step::Key))
            .children(self.buttons(Step::Key, is_done, Some(does)))
    }

    // ---- the model ----

    /// Whether the provider answers: that is how it shows whether its address and the key are good.
    fn reached(&self) -> Option<El> {
        let (shell, on) = (&self.s.shell, self.on);
        if shell.asks_models() {
            return Some(lines(words::asks_models(self.set_title()), on.mute).key("reached"));
        }
        if let Some(why) = shell.wrong(Step::Model) {
            return Some(self.failed("note-models", why, Some(words::MODELS_FAILED)));
        }
        let count = shell.models().len();
        (count > 0).then(|| {
            row()
                .key("reached")
                .w_full()
                .gap(8.0)
                .items_center()
                .child(parts::icon(&icons::DONE, on.good))
                .child(lines(words::models_told(count), on.ink).grow(1.0).w(0.0))
        })
    }

    fn model(&self, is_done: bool) -> El {
        let (s, on) = (self.s, self.on);
        let reached = self.reached();
        let body = col().child(lines(words::MODEL_MEANS, on.mute));
        let told = !s.shell.asks_models() && s.shell.wrong(Step::Model).is_none();
        let set = s.shell.setup().map(|setup| setup.model.as_str());
        let list = told.then(|| {
            let choice = |id: &String| Choice {
                id: id.clone(),
                name: id.clone(),
                ..Choice::default()
            };
            let all = s.shell.models().iter().map(choice).collect();
            let press = |s: &mut Screen, id: &str, tx: &mut Tx| s.change(Action::SetModel { id: id.into() }, tx);
            self.picker(words::MODEL, words::SEARCH_MODEL, all, set, press)
        });
        let none = told && s.shell.models().is_empty();
        // one that is not in the list, as the user has typed it
        let typed = s.set_up.search.text.trim().to_string();
        let own = (told && !typed.is_empty() && !s.shell.models().iter().any(|id| self.finds(id))).then(|| {
            let id = typed.clone();
            parts::button(on, Kind::First, words::use_model(&parts::honest(&typed)))
                .off(s.shell.changing().is_some())
                .on_press(move |s: &mut Screen, tx: &mut Tx| s.change(Action::SetModel { id: id.clone() }, tx))
                .build()
        });
        body.children(none.then(|| lines(words::MODELS_NONE, on.ink).key("none")))
            .children(reached)
            .children(list)
            .children(told.then(|| self.wrong(Step::Model)).flatten())
            .children(self.buttons(Step::Model, is_done, own))
    }

    // ---- the folder ----

    fn folder(&self, is_done: bool) -> El {
        let (s, on) = (self.s, self.on);
        let does = parts::button(on, Kind::First, words::USE_FOLDER)
            .off(s.shell.makes() == Some(s.work_folder()))
            .on_press(Screen::use_folder)
            .build()
            .key(CONFIRM);
        let other = parts::button(on, Kind::Plain, words::OTHER_FOLDER)
            .icon(&icons::FOLDER)
            .on_press(|_: &mut Screen, tx: &mut Tx| {
                folder_dialog(tx, |s: &mut Screen, path, _| s.choose_work_folder(path));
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
            .child(lines(words::FOLDER_MEANS, on.mute))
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
                Some(row().gap(10.0).flex_wrap().child(does).child(other)),
            ))
    }

    // ---- what is no step ----

    /// When Waja asks before it does something.
    fn asks(&self) -> El {
        let on = self.on;
        let every = self.s.shell.settings().every;
        let choice = |name: &'static str, means: &'static str, is: bool| {
            let is_on = every == is;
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
                .on_press(move |s: &mut Screen, tx: &mut Tx| s.act(Action::SetEvery { every: is }, tx))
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
            .label(words::ASKS)
            .w_full()
            .focus_group()
            .child(choice(words::ASKS_CHANGES, words::ASKS_CHANGES_MEANS, false))
            .child(choice(words::ASKS_EVERY, words::ASKS_EVERY_MEANS, true));
        self.part("asks", words::ASKS)
            .child(text(words::ASKS).font(look::strong(look::TEXT)).color(on.ink))
            .child(choices)
            .child(lines(words::ASKS_FROM_NOW, on.mute))
    }

    /// Whether the key that opens the island could be had. A web page has none.
    fn shortcut(&self) -> Option<El> {
        let on = self.on;
        let works = self.s.shortcut.as_ref()?;
        let says = match works {
            Ok(()) => vec![lines(words::SHORTCUT_WORKS, on.ink)],
            Err(why) => vec![
                lines(words::SHORTCUT_FAILED, on.ink),
                lines(why, on.mute).wrap_anywhere(),
            ],
        };
        let part = self.part("shortcut", words::SHORTCUT);
        Some(
            part.child(text(words::SHORTCUT).font(look::strong(look::TEXT)).color(on.ink))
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
        let (s, on, dark) = (self.s, self.on, self.dark);
        let none = all.is_empty();
        let found = |choice: &Choice| self.finds(&format!("{} {}", choice.name, choice.about));
        let shown: Rc<[Choice]> = all.into_iter().filter(found).collect();
        let field = TextInput::new(&s.set_up.search)
            .label(search)
            .placeholder(search)
            .width(None)
            .on_edit(|s: &mut Screen| &mut s.set_up.search);
        let field = parts::field(on, field).key(SEARCH);
        if shown.is_empty() {
            let nothing = (!none).then(|| lines(words::NO_MATCH, on.mute));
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
            .max_h(LIST)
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
            .child(list.scroll_bar_styled(on.bar().track_inset(radius::CARD).always_visible()));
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
        let ground = if is_marked { on.pressed(on.paper) } else { on.paper };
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
            .children(is_marked.then(|| parts::icon(&icons::DONE, on.ink)))
    }
}
