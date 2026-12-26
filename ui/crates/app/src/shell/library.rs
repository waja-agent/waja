//! The packages as the app knows them: what can be added, what is looked at before that, and the skills that the
//! user writes.

use waja_protocol::{Add, Checked, Kind, LibraryItem, Query, SkillDetail, SkillSave, Source};

use super::Shell;
use super::commands::{Asked, Question, done, read};
use crate::event::Way;
use crate::port::Call;
use crate::words;

/// How long the sources of the packages are left alone after they were asked for newer ones, in seconds.
const PAUSE: f64 = 600.;

/// What is looked at before it is added.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Wanted {
    /// A link, a folder of this computer, or `waja:<id>` for what comes with Waja.
    Source(String),
    /// What is installed under this id, where it came from.
    Update(String),
}

/// A package that is looked at, and what came of it.
#[derive(Clone, Debug)]
pub struct Check {
    pub what: Wanted,
    /// `None` until `waja` has answered.
    pub found: Option<Result<Checked, String>>,
    /// Why it was not added after all.
    pub refusal: Option<String>,
}

/// A package that was added.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Added {
    pub item: LibraryItem,
    /// The apps that a new agent asks for. `None` for a skill, and for what took the place of an older one.
    pub wants: Option<Vec<String>>,
}

/// What `waja` has told of the packages, and what goes on with them.
#[derive(Debug, Default)]
pub(super) struct Library {
    /// `None` until it was told once. A later question that fails leaves it.
    list: Option<Vec<LibraryItem>>,
    /// What the sources have said of newer ones, with the packages as they were then.
    news: Vec<LibraryItem>,
    /// When they were asked last.
    asked: Option<f64>,
    /// Whether one of them did not answer.
    silent: bool,
    check: Option<Check>,
    /// What was added last, until somebody has told of it.
    added: Option<Added>,
    /// The skill that was loaded last, and all that is known of it.
    loaded: String,
    skill: Option<SkillDetail>,
    /// What came of the last form, and of the last skill that was to go, until somebody has told of it.
    saved: Option<Result<(), String>>,
    removed: Option<Result<(), String>>,
}

impl Shell {
    /// `None` until `waja` has answered for the first time.
    pub fn library(&self) -> Option<&[LibraryItem]> {
        self.library.list.as_deref()
    }

    /// The package that this skill was installed from.
    pub fn package_of(&self, skill: &str) -> Option<&LibraryItem> {
        let is = |item: &&LibraryItem| item.installed && item.kind == Kind::Skill && item.name == skill;
        self.library()?.iter().find(is)
    }

    /// Why the packages are not told.
    pub fn no_library(&self) -> Option<&str> {
        self.failed.why(Question::Library)
    }

    pub fn asks_library(&self) -> bool {
        self.calls.asks(Question::Library)
    }

    /// Whether a source did not say if it has a newer one.
    pub fn has_no_news(&self) -> bool {
        self.library.silent
    }

    /// What is looked at, or was.
    pub fn check(&self) -> Option<&Check> {
        self.library.check.as_ref()
    }

    pub fn adds_package(&self) -> bool {
        self.calls.any_app(|asked| matches!(asked, Asked::AddPackage))
    }

    /// What was added last, for who tells of it. It is told once.
    pub fn take_added(&mut self) -> Option<Added> {
        self.library.added.take()
    }

    pub fn skill_detail(&self, name: &str) -> Option<&SkillDetail> {
        self.library.skill.as_ref().filter(|skill| skill.item.name == name)
    }

    /// Whether `waja` is asked for the skill that was loaded last.
    pub fn asks_skill(&self) -> bool {
        self.calls.asks(Question::Skill)
    }

    /// Why that one was not told.
    pub fn no_skill(&self) -> Option<&str> {
        self.failed.why(Question::Skill)
    }

    pub fn saves_skill(&self) -> bool {
        self.calls.any_app(|asked| matches!(asked, Asked::SaveSkill))
    }

    pub fn removes_skill(&self) -> bool {
        self.calls.any_app(|asked| matches!(asked, Asked::RemoveSkill { .. }))
    }

    /// What came of the form that was saved last. It is told once.
    pub fn take_saved_skill(&mut self) -> Option<Result<(), String>> {
        self.library.saved.take()
    }

    /// What came of the skill that was to go last. It is told once.
    pub fn take_removed_skill(&mut self) -> Option<Result<(), String>> {
        self.library.removed.take()
    }

    pub(super) fn load_library(&mut self, way: &mut Way) {
        self.ask(Question::Library, way);
        self.ask(Question::Skills, way);
    }

    /// The skill that `query skill` asks for.
    pub(super) fn loaded_skill(&self) -> &str {
        &self.library.loaded
    }

    pub(super) fn load_skill(&mut self, name: String, way: &mut Way) {
        self.library.skill = None; // it may have been changed since
        self.library.loaded = name;
        self.ask(Question::Skill, way);
    }

    pub(super) fn learn_skill(&mut self, skill: SkillDetail) {
        self.library.skill = Some(skill);
    }

    // ---- what there is ----

    pub(super) fn learn_library(&mut self, items: Vec<LibraryItem>, way: &mut Way) {
        self.library.list = Some(items);
        self.library.has_heard();
        let due = self.library.asked.is_none_or(|at| way.now >= at + PAUSE);
        if due {
            self.look_for_news(way);
        }
    }

    /// Asks the sources for newer ones. One that comes with Waja has none, and a folder is looked at when it is
    /// wanted.
    pub(super) fn look_for_news(&mut self, way: &mut Way) {
        let far = |item: &LibraryItem| item.installed && matches!(item.source, Source::Git { .. });
        let asks = self.calls.any_app(|asked| matches!(asked, Asked::News));
        if asks || !self.library().is_some_and(|items| items.iter().any(far)) {
            return;
        }
        (self.library.asked, self.library.silent) = (Some(way.now), false);
        self.call_anywhere(Call::News, Asked::News, way);
    }

    /// Nobody waits for this answer, so nobody is told why there is none.
    pub(super) fn news_told(&mut self, result: Result<String, String>) {
        let told = result.and_then(|text| packages(&text));
        let library = &mut self.library;
        library.silent = told
            .as_ref()
            .map_or(true, |items| items.iter().any(|item| item.failed.is_some()));
        if let Ok(news) = told {
            library.news = news;
            for item in library.list.iter_mut().flatten() {
                if matches!(item.source, Source::Git { .. }) {
                    (item.newer, item.failed) = (None, None);
                }
            }
            library.has_heard();
        }
    }

    // ---- what is looked at ----

    pub(super) fn check_package(&mut self, what: Wanted, way: &mut Way) {
        if self.adds_package() {
            return;
        }
        self.calls.forget_check();
        let call = match what.clone() {
            Wanted::Source(source) => Call::CheckPackage { source },
            Wanted::Update(id) => Call::CheckUpdate { id },
        };
        self.library.check = Some(Check {
            what,
            found: None,
            refusal: None,
        });
        self.call_anywhere(call, Asked::Check, way);
    }

    /// The user does not want it. What is being added is added all the same.
    pub(super) fn drop_check(&mut self) {
        self.calls.forget_check();
        self.library.check = None;
    }

    pub(super) fn package_checked(&mut self, result: Result<String, String>) {
        let Some(check) = &mut self.library.check else { return };
        check.found = Some(result.and_then(|text| match read(&text)? {
            Query::Checked(found) => Ok(*found),
            _ => Err(words::WAJA_NOT_UNDERSTOOD.into()),
        }));
    }

    /// Adds what was found, as it was shown.
    pub(super) fn add_package(&mut self, add: Add, way: &mut Way) {
        if self.adds_package() {
            return;
        }
        let Some(check) = &mut self.library.check else { return };
        let Some(Ok(found)) = &check.found else { return };
        check.refusal = None;
        let number = found.number.clone();
        self.call_anywhere(Call::AddPackage { number, add }, Asked::AddPackage, way);
    }

    pub(super) fn package_added(&mut self, result: Result<String, String>, way: &mut Way) {
        match result.and_then(|text| packages(&text)) {
            Ok(items) => {
                let found = self.library.check.take().and_then(|check| check.found?.ok());
                let is_new = |found: &Checked| found.kind == Kind::Agent && found.replaces.is_none();
                if let Some(item) = items.into_iter().next() {
                    self.library.news.retain(|news| news.id != item.id);
                    let wants = found.filter(is_new).map(|found| found.apps);
                    self.library.added = Some(Added { item, wants });
                }
                self.load_library(way);
                self.ask(Question::Agents, way);
            }
            Err(why) => {
                if let Some(check) = &mut self.library.check {
                    check.refusal = Some(why);
                }
                self.ask(Question::Library, way); // it may have been added all the same
            }
        }
    }

    // ---- the skills of the user ----

    pub(super) fn save_skill(&mut self, name: Option<String>, save: SkillSave, way: &mut Way) {
        if self.saves_skill() {
            return; // a new one would be made twice
        }
        self.library.saved = None;
        self.call_anywhere(Call::SaveSkill { name, save }, Asked::SaveSkill, way);
    }

    pub(super) fn skill_saved(&mut self, result: Result<String, String>, way: &mut Way) {
        let result = result.and_then(|text| match read(&text)? {
            Query::Skill(_) => Ok(()),
            _ => Err(words::WAJA_NOT_UNDERSTOOD.into()),
        });
        self.library.saved = Some(result);
        self.load_library(way);
    }

    /// Takes a skill away, as the package that it came in or as what the user wrote.
    pub(super) fn remove_skill(&mut self, name: String, way: &mut Way) {
        if self.removes_skill() {
            return;
        }
        self.library.removed = None;
        let package = self.package_of(&name).map(|item| item.id.clone());
        let call = match package {
            Some(id) => Call::RemovePackage { id },
            None => Call::DeleteSkill { name: name.clone() },
        };
        self.call_anywhere(call, Asked::RemoveSkill { name }, way);
    }

    pub(super) fn skill_removed(&mut self, name: &str, result: Result<String, String>, way: &mut Way) {
        let result = result.and_then(|text| done(&text));
        if result.is_ok() {
            self.forget_skill(name);
            if let Some(list) = &mut self.library.list {
                let ours = |item: &LibraryItem| matches!(item.source, Source::Waja { .. });
                list.retain(|item| item.name != name || ours(item));
                for item in list.iter_mut().filter(|item| item.name == name) {
                    (item.installed, item.edited, item.newer) = (false, false, None);
                }
            }
        }
        self.library.removed = Some(result);
        self.load_library(way);
        self.ask(Question::Agents, way);
    }
}

impl Library {
    /// Puts what the sources have said to the packages that are still the same.
    fn has_heard(&mut self) {
        for item in self.list.iter_mut().flatten() {
            let same = |news: &&LibraryItem| news.id == item.id && news.source == item.source;
            if let Some(news) = self.news.iter().find(same) {
                (item.newer, item.failed) = (news.newer.clone(), news.failed.clone());
            }
        }
    }
}

fn packages(text: &str) -> Result<Vec<LibraryItem>, String> {
    match read(text)? {
        Query::Library(items) => Ok(items),
        _ => Err(words::WAJA_NOT_UNDERSTOOD.into()),
    }
}
