//! Where the rules of the user stand: what the app sent, the config of Waja, that of a project, and the settings
//! of Claude Code, of which only what asks or denies counts. Of a file nothing is kept but its `permissions`, and
//! what is told of a file that cannot be read never holds a piece of it: keys may stand beside the rules.

use std::cell::RefCell;
use std::fs::{self, File};
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use serde_json::Value;
use waja_core::{App, config, paths};
use waja_protocol::{ActionRule, PermissionEffect as Effect, Permissions};

use super::super::State;
use super::limits::Parent;
use super::order::Ordered;
use super::paths::Places;
use super::{Anchors, Rule, What};

/// The most bytes of a file with rules.
const MOST: u64 = 1024 * 1024;

/// Where an organization puts the settings of Claude Code.
const SYSTEM: &str = if cfg!(target_os = "macos") {
    "/Library/Application Support/ClaudeCode"
} else {
    "/etc/claude-code"
};

/// The folder beside `managed-settings.json` with more of them.
const PARTS: &str = "managed-settings.d";

/// Whose rules they are.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    /// What the app sent with the session.
    App,
    /// The config of the user in the home of Waja.
    Own,
    Project,
    /// The settings of Claude Code, of the user or of the project.
    Claude,
    /// Those of an organization for Claude Code.
    Managed,
    /// The session that this one works for.
    Parent,
}

/// The rules of one file.
#[derive(Clone, Debug)]
pub struct Source {
    pub kind: Kind,
    /// `None` when they stand in no file.
    pub file: Option<PathBuf>,
    /// Whether what it allows counts.
    pub grants: bool,
    /// Those that are used, as they were written.
    pub rules: Vec<(Effect, String)>,
    /// A rule that is not used, and why.
    pub skipped: Vec<(String, String)>,
    /// Why the file could not be read, or not all of it. Then every call is asked for.
    pub broken: Option<String>,
    pub(crate) parsed: Vec<Rule>,
    /// Where its paths begin.
    pub(crate) at: Anchors,
    /// Those of which the last match wins.
    pub(crate) ordered: Option<Ordered>,
}

impl Source {
    pub(crate) fn new(kind: Kind, file: Option<PathBuf>, grants: bool, at: &Anchors) -> Source {
        Source {
            kind,
            file,
            grants,
            rules: Vec::new(),
            skipped: Vec::new(),
            broken: None,
            parsed: Vec::new(),
            at: at.clone(),
            ordered: None,
        }
    }

    /// A file of the user that says nothing yet.
    pub fn empty(kind: Kind, file: PathBuf) -> Source {
        Source::new(kind, Some(file), true, &Anchors::default())
    }

    /// Whether there is anything to tell of it.
    pub fn says_something(&self) -> bool {
        !self.rules.is_empty() || !self.skipped.is_empty() || self.broken.is_some()
    }

    /// How the user knows it.
    pub fn name(&self, app: &App) -> String {
        match &self.file {
            Some(file) => match file.strip_prefix(app.user_home()) {
                Ok(below) => format!("~/{}", below.display()),
                Err(_) => file.display().to_string(),
            },
            None => "the settings of the app".into(),
        }
    }

    pub(crate) fn take(&mut self, effect: Effect, text: &str) {
        match Rule::parse(text, effect, &self.at) {
            Ok(rule) => {
                self.rules.push((effect, rule.text.clone()));
                self.parsed.push(rule);
            }
            Err(why) => self.skipped.push((text.to_owned(), why)),
        }
    }

    /// Takes rules of which the last match wins.
    pub(crate) fn take_ordered(&mut self, rules: Vec<ActionRule>, without_shell: bool) {
        if rules.is_empty() {
            return;
        }
        let told = rules
            .iter()
            .map(|rule| (rule.effect, format!("{} {}", rule.action, rule.resource)));
        self.rules.extend(told);
        self.ordered = Some(Ordered::new(rules, &self.at, without_shell));
    }

    /// Whether it asks or denies.
    pub(crate) fn is_strict(&self) -> bool {
        self.broken.is_some()
            || self.parsed.iter().any(|rule| rule.effect != Effect::Allow)
            || self.ordered.as_ref().is_some_and(Ordered::is_strict)
    }

    /// Takes the rules of the object `permissions` of a file.
    fn permissions(&mut self, permissions: &Value) {
        let own = matches!(self.kind, Kind::Own | Kind::Project);
        for (name, effect) in [("deny", Effect::Deny), ("ask", Effect::Ask), ("allow", Effect::Allow)] {
            let allows = effect == Effect::Allow;
            let Some(list) = permissions.get(name).filter(|_| own || !allows) else {
                continue;
            };
            for item in list.as_array().into_iter().flatten() {
                match item.as_str() {
                    Some(text) => self.take(effect, text),
                    None if allows => self
                        .skipped
                        .push((name.into(), "it holds something that is no text".into())),
                    None => self.broken = Some(format!("{name} holds something that is no text")),
                }
            }
            match list.is_array() {
                true => {}
                false if allows => self.skipped.push((name.into(), "it is no list".into())),
                false => self.broken = Some(format!("{name} is no list")),
            }
        }
        let Some(rules) = permissions.get("rules").filter(|_| own) else {
            return;
        };
        let Some(rules) = rules.as_array() else {
            self.broken = Some("rules is no list".into());
            return;
        };
        let mut whole = true;
        let mut known = Vec::new();
        for rule in rules {
            match ActionRule::read(rule) {
                Some(rule) => known.push(rule),
                None => {
                    whole = false;
                    let word = |name: &str| rule[name].as_str().unwrap_or("?").to_owned();
                    let text = format!("{} {} {}", word("effect"), word("action"), word("resource"));
                    self.skipped.push((text, "Waja does not know such a rule".into()));
                }
            }
        }
        if !whole {
            // it may have been the one that takes something out of what another allows
            known.retain(|rule| rule.effect != Effect::Allow);
        }
        self.take_ordered(known, false);
    }
}

/// What was found last, and when: at another message, in another folder or with another policy of the app it is
/// looked for anew.
#[derive(Default)]
pub(super) struct Known(pub RefCell<Option<(Moment, Rc<Found>)>>);

pub(super) struct Found {
    pub sources: Rc<Vec<Source>>,
    /// The files that rules are read from. They need not be there yet.
    pub files: Vec<PathBuf>,
    /// What asks for a change of these files.
    pub watch: Rule,
}

type Moment = (u64, PathBuf, Option<Permissions>);

/// Those that hold now, read anew when a message or another folder of work has come since.
pub fn sources(app: &App) -> Rc<Vec<Source>> {
    found(app).sources.clone()
}

pub(super) fn found(app: &App) -> Rc<Found> {
    let state = app.state::<State>();
    let moment = (state.turn.get(), app.cwd(), state.host.borrow().clone());
    let known = app.state::<Known>();
    if let Some((then, found)) = &*known.0.borrow()
        && *then == moment
    {
        return found.clone();
    }
    let Finder { sources, mut files, .. } = look(app, Path::new(SYSTEM));
    files.push(app.home().join("trust.json"));
    let found = Rc::new(Found {
        sources: Rc::new(sources),
        watch: Rule {
            effect: Effect::Ask,
            text: "Edit(the files with permission rules)".into(),
            what: What::Files {
                writes: true,
                places: Places::of(&files),
            },
        },
        files,
    });
    known.0.replace(Some((moment, found.clone())));
    found
}

/// All there are, those that count most ahead: `system` is where an organization puts its files.
pub fn find(app: &App, system: &Path) -> Vec<Source> {
    look(app, system).sources
}

fn look(app: &App, system: &Path) -> Finder {
    let cwd = app.cwd();
    let home = app.user_home().to_path_buf();
    let anchors = |source: &Path| Anchors {
        work: vec![cwd.clone()],
        source: source.to_path_buf(),
        home: home.clone(),
        twins: Vec::new(),
    };
    let here = anchors(&cwd);
    let held = app.state::<Parent>().0.borrow().clone();
    let mut finder = Finder {
        sources: held.sources,
        files: held.files,
        seen: Vec::new(),
        claude: true,
    };
    if let Some(policy) = &*app.state::<State>().host.borrow() {
        let mut sent = Source::new(Kind::App, None, true, &here);
        for (effect, texts) in [
            (Effect::Deny, &policy.deny),
            (Effect::Ask, &policy.ask),
            (Effect::Allow, &policy.allow),
        ] {
            texts.iter().for_each(|text| sent.take(effect, text));
        }
        // those for commands are held to in `gate::shell`
        sent.take_ordered(policy.rules.clone(), true);
        finder.sources.push(sent);
    }

    let global = paths::global(app).join("config.json");
    let own = config::local(app).into_iter();
    let own = own.chain(cwd.ancestors().map(|folder| paths::personal(app, Some(folder))));
    for root in own {
        let file = root.join("config.json");
        let decides = file == global;
        finder.look(Source::new(Kind::Own, Some(file), true, &here), decides);
    }
    for project in paths::projects(app, None) {
        if !paths::is_a_home(app, &project.join(paths::DIR)) {
            let file = project.join(paths::DIR).join("config.json");
            let trusted = paths::trust(app, &project) == Some(true);
            finder.look(Source::new(Kind::Project, Some(file), trusted, &here), false);
        }
    }

    if finder.claude {
        // by the environment that the user started it with: that of a project may not lead away from it
        let set = app
            .started_env()
            .into_iter()
            .find(|(name, _)| name == "CLAUDE_CONFIG_DIR");
        let folder = set.map(|(_, folder)| folder).filter(|folder| !folder.is_empty());
        let folder = folder.map_or_else(|| home.join(".claude"), |folder| cwd.join(folder));
        let file = |file: PathBuf, at: &Anchors| Source::new(Kind::Claude, Some(file), false, at);
        finder.look(file(folder.join("settings.json"), &anchors(&folder)), false);
        finder.look(file(cwd.join(".claude/settings.json"), &here), false);
        for folder in repositories(&cwd).iter().chain([&cwd]) {
            finder.look(file(folder.join(".claude/settings.local.json"), &here), false);
        }
        for file in managed(system) {
            finder.look(Source::new(Kind::Managed, Some(file), false, &anchors(system)), false);
        }
        let parts = system.join(PARTS);
        if fs::read_dir(&parts).is_err_and(|error| !is_missing(error.kind())) {
            let mut hidden = Source::new(Kind::Managed, Some(parts), false, &here);
            hidden.broken = Some("it cannot be opened".into());
            finder.sources.push(hidden);
        }
    }
    finder
}

struct Finder {
    sources: Vec<Source>,
    /// The files that were looked for.
    files: Vec<PathBuf>,
    /// Those that were looked at, by where they lie.
    seen: Vec<PathBuf>,
    /// Whether the files of Claude Code count.
    claude: bool,
}

impl Finder {
    /// Adds a file that is there and has something to say. `decides` tells that it may switch the files of
    /// Claude Code off.
    fn look(&mut self, mut source: Source, decides: bool) {
        let Some(file) = &source.file else { return };
        self.files.push(file.clone());
        let lies = file.canonicalize().unwrap_or_else(|_| file.clone());
        if self.seen.contains(&lies) {
            return;
        }
        self.seen.push(lies);
        match permissions(file) {
            Ok(None) => return,
            Ok(Some(permissions)) => {
                if decides && permissions["claudeFiles"] == false {
                    self.claude = false;
                }
                source.permissions(&permissions);
            }
            Err(why) => source.broken = Some(why),
        }
        if source.says_something() {
            self.sources.push(source);
        }
    }
}

fn is_missing(kind: ErrorKind) -> bool {
    matches!(kind, ErrorKind::NotFound | ErrorKind::NotADirectory)
}

/// The object `permissions` of a file, `None` without a file or without one in it.
fn permissions(file: &Path) -> Result<Option<Value>, String> {
    match file.metadata() {
        Ok(about) if !about.is_file() => return Err("it is no file".into()),
        Ok(about) if about.len() > MOST => return Err("it is larger than 1 MB".into()),
        Ok(_) => {}
        Err(error) if is_missing(error.kind()) => {
            return match file.symlink_metadata() {
                Ok(_) => Err("it is a link that leads nowhere".into()),
                Err(_) => Ok(None),
            };
        }
        Err(_) => return Err("it cannot be opened".into()),
    }
    let mut text = Vec::new();
    let read = File::open(file).and_then(|file| file.take(MOST + 1).read_to_end(&mut text));
    if read.is_err() {
        return Err("it cannot be opened".into());
    }
    if text.len() as u64 > MOST {
        return Err("it is larger than 1 MB".into());
    }
    let text = text.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&text);
    if text.trim_ascii().is_empty() {
        return Ok(None);
    }
    // the words of the parser may hold a piece of the text
    let whole: Value =
        serde_json::from_slice(text).map_err(|error| format!("line {}, column {}", error.line(), error.column()))?;
    let Value::Object(mut whole) = whole else {
        return Err("it is no JSON object".into());
    };
    match whole.remove("permissions") {
        None | Some(Value::Null) => Ok(None),
        Some(permissions) if permissions.is_object() => Ok(Some(permissions)),
        Some(_) => Err("permissions is no object".into()),
    }
}

/// The roots of the repositories that a folder lies in, and those of their main checkouts when they are others. All of
/// them: a new one below must not hide the rules of the one above.
fn repositories(folder: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for root in folder.ancestors().filter(|folder| folder.join(".git").exists()) {
        let main = main_checkout(&root.join(".git"));
        for root in std::iter::once(root.to_path_buf()).chain(main) {
            if !found.contains(&root) {
                found.push(root);
            }
        }
    }
    found
}

/// Where a file `.git` leads to: the checkout that it is a worktree of. A submodule is none of that.
fn main_checkout(git: &Path) -> Option<PathBuf> {
    let line = |file: &Path| {
        let mut text = String::new();
        let file = file.metadata().ok()?.is_file().then(|| File::open(file).ok())??;
        file.take(64 * 1024).read_to_string(&mut text).ok()?;
        Some(text.trim().to_owned())
    };
    let folder = git.parent()?.join(line(git)?.strip_prefix("gitdir:")?.trim());
    let common = folder.join(line(&folder.join("commondir"))?).canonicalize().ok()?;
    let is_checkout = common.file_name().is_some_and(|name| name == ".git");
    common.parent().filter(|_| is_checkout).map(Path::to_path_buf)
}

/// The settings of an organization, in the order in which Claude Code reads them.
fn managed(system: &Path) -> Vec<PathBuf> {
    let more = fs::read_dir(system.join(PARTS)).into_iter().flatten().flatten();
    let mut more: Vec<PathBuf> = more.map(|entry| entry.path()).collect();
    more.retain(|file| file.extension().is_some_and(|ending| ending == "json"));
    more.sort();
    more.insert(0, system.join("managed-settings.json"));
    more
}
