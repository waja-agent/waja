//! The tools that another program runs, such as Claude Code: the gate judges each before the program does it.
//! They take the arguments of Waja's own tools here, but none of the care that those take by themselves: they
//! read what is hidden, follow a link and write over keys. So it is the way of the file that is judged, not
//! only its name, and nothing is ever put in the place of what the program asked for.

use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};

use waja_core::App;
use waja_core::config::Settings;
use waja_protocol::Permissions;
use waja_util::{Error, Result};

use super::{Case, Reason, State, check, hidden, open, own, rules::Hidden, shell, string};
use crate::tools::{self, Step, ToolResult};
use crate::{agents, ground};

/// How many names a search may have ahead of it until nobody looks at them all.
const MOST: usize = 20_000;

/// The endings of code and prose, which hold no keys as far as their names tell.
const PLAIN: [&str; 34] = [
    "rs", "ts", "tsx", "mts", "cts", "js", "jsx", "mjs", "cjs", "vue", "svelte", "py", "pyi", "go", "swift", "kt",
    "java", "scala", "c", "h", "cc", "cpp", "hpp", "m", "cs", "rb", "php", "ex", "exs", "css", "scss", "html", "md",
    "sql",
];

/// The kinds of files that a search knows by a name, and the endings of all that belong to them.
const KINDS: [(&str, &[&str]); 6] = [
    ("rust", &["rs"]),
    ("ts", &["ts", "tsx", "mts", "cts"]),
    ("js", &["js", "jsx", "mjs", "cjs", "vue"]),
    ("py", &["py", "pyi"]),
    ("go", &["go"]),
    ("swift", &["swift"]),
];

/// For a search that may show keys though nobody looks for them. It costs the user no question.
const NARROWER: &str = "This search may meet files with keys, or too many to tell. Give glob with the extension of the files you look for, such as *.rs, or a folder without such files";

/// The same for files that a rule keeps from being read.
const KEPT: &str = "A rule of the user keeps files from being read that this search may meet. Nothing ran. Give glob with the extension of the files you look for, such as *.rs, or a folder without such files";

/// What begins a pattern in a path.
const WILD: [char; 6] = ['*', '?', '[', '{', '!', '('];

const READS: [&str; 3] = ["read", "glob", "grep"];
const WRITES: [&str; 2] = ["edit", "write"];

pub(super) fn is_file_tool(tool: &str) -> bool {
    READS.contains(&tool) || WRITES.contains(&tool)
}

/// Whether another program may do this, as part of `step`: `None` when it may do just that, else why not, for
/// the model. `tool` is `terminal`, `read`, `edit`, `write`, `grep` or `glob`, with the arguments of that tool of
/// Waja. The folder of the program is that of the app.
pub async fn foreign(app: &App, step: Option<Step>, tool: &str, args: Settings) -> Result<Option<String>> {
    if tool != "terminal" && !is_file_tool(tool) {
        return Ok(Some(format!("Waja does not know the tool {tool}, so it may not run")));
    }
    if !READS.contains(&tool) && agents::reads_only(app)? {
        return Ok(Some("This agent may only read files. Nothing ran.".into()));
    }
    if is_file_tool(tool)
        && !judges(app)
        && let Some(why) = unasked(app, tool, &args)?
    {
        return Ok(Some(why));
    }
    let mut case = Case {
        args: (tool.to_string(), args.clone()),
        result: None,
        foreign: true,
    };
    let checked = match step {
        Some(step) => tools::within(step, check(app, &mut case)).await,
        None => check(app, &mut case).await,
    };
    match checked {
        Err(Error::Interrupted { partial }) => return Err(Error::Interrupted { partial }),
        // what cannot be judged does not run
        Err(why) => return Ok(Some(format!("{why}. Nothing ran."))),
        Ok(()) => {}
    }
    Ok(match case.result {
        Some(ToolResult { text, .. }) => Some(text),
        None if case.args.0 != tool || case.args.1 != args => {
            Some("Waja would run this only in another form. Nothing ran.".into())
        }
        None => None,
    })
}

/// Whether the gate has a word in what happens.
fn judges(app: &App) -> bool {
    let state = app.state::<State>();
    let permissions = state.permissions.borrow();
    state.approve.get().is_some() && !permissions.as_ref().is_some_and(|p| open(app, &state, p))
}

/// Why a file tool does not run where nobody is asked: the files of Waja are out of reach there too, and an
/// agent that only reads has no other way to what is behind a question.
fn unasked(app: &App, tool: &str, args: &Settings) -> Result<Option<String>> {
    let reads_only = app.state::<State>().approve.get().is_none() && agents::reads_only(app)?;
    let root = app.cwd().canonicalize()?;
    let (named, _) = target(app, &root, tool, args);
    if own::Own::new(app).reached(&root, &named) {
        return Ok(Some(format!("{OWN}. Nothing ran.")));
    }
    Ok(match way(app, None, tool, args) {
        _ if !reads_only => None,
        Err(why) => Some(format!("{why}. Nothing ran.")),
        Ok(Way { reason: Some(_), .. }) => Some(
            "This agent may only read what lies in its folder, is not hidden and holds no keys. Nothing ran.".into(),
        ),
        Ok(_) => None,
    })
}

const OWN: &str = "This is a file of Waja itself";

/// Where a file tool of another program goes to.
pub(super) struct Way {
    /// Why that has to be asked for, whatever the tool does there.
    pub reason: Option<Reason>,
    /// The place itself, when the arguments do not show it.
    pub leads: Vec<PathBuf>,
}

/// Judges the path of a call by where it leads. What is Waja's own is an error, as for its own tools.
pub(super) fn way(app: &App, policy: Option<&Permissions>, tool: &str, args: &Settings) -> Result<Way> {
    let root = app.cwd().canonicalize()?;
    let (named, open) = target(app, &root, tool, args);
    let own = own::Own::new(app);
    if own.reached(&root, &named) {
        return Err(Error::Runtime(OWN.into()));
    }
    // a program may take the `..` out of the text ahead of any link, and the system does it behind
    if named.components().any(|part| part == Component::ParentDir) && own::leads(&named) != own::leads(&plain(&named)) {
        return Err(Error::Runtime(
            "Nobody can tell where a path leads that goes back behind a link. Write it without ..".into(),
        ));
    }
    let Some(real) = own::leads(&named) else {
        return Ok(Way {
            reason: Some(Reason::Review),
            leads: vec![],
        });
    };
    let further = policy.into_iter().flat_map(|policy| &policy.directories);
    let further = further
        .map(Path::new)
        .filter(|dir| dir.is_absolute())
        .filter_map(|dir| dir.canonicalize().ok());
    let base = std::iter::once(root.clone())
        .chain(further)
        .find(|base| real.starts_with(base));
    // the way from the folder of the work, or all of it
    let below = base.as_deref().and_then(|base| real.strip_prefix(base).ok());
    let below = below.unwrap_or(&real).to_string_lossy().into_owned();
    let writes = WRITES.contains(&tool);
    if writes && linked(&real) {
        return Err(Error::Runtime(
            "This file has another name somewhere, by a hard link".into(),
        ));
    }
    let named = shell::protected(&below);
    let meets = match tool {
        // its own folder, where the keys of the apps lie
        "grep" | "glob" if own.lies_in(&real) => Some(Reason::Secret),
        "grep" if named != Some(Reason::Secret) => {
            let filter = Filter::of(args);
            let met = sweep(&real, &below, &filter);
            let asked_for = matches!(filter, Filter::Endings(_));
            if met.unsure && !filter.is_plain() || met.reason == Some(Reason::Secret) && !asked_for {
                return Err(Error::Runtime(NARROWER.into()));
            }
            met.reason
        }
        _ => None,
    };
    let reason = named
        .or(meets.filter(|reason| *reason == Reason::Secret))
        .or(base.is_none().then_some(Reason::External))
        .or(meets)
        .or(open.then_some(Reason::Review))
        .or(hidden(&below).then_some(if writes { Reason::Review } else { Reason::Change }));
    let leads = unless_shown(&root, args, real);
    Ok(Way { reason, leads })
}

fn unless_shown(root: &Path, args: &Settings, real: PathBuf) -> Vec<PathBuf> {
    let shown = string(args, "path");
    if real == Path::new(&shown) || real == root.join(&shown) {
        vec![]
    } else {
        vec![real]
    }
}

/// The place that a call is about, when the arguments do not show it.
pub(super) fn leads(app: &App, tool: &str, args: &Settings) -> Result<Vec<PathBuf>> {
    let root = app.cwd().canonicalize()?;
    let real = own::leads(&target(app, &root, tool, args).0);
    Ok(real.map_or_else(Vec::new, |real| unless_shown(&root, args, real)))
}

/// The place that a call names.
pub(super) fn names(app: &App, tool: &str, args: &Settings) -> Result<PathBuf> {
    Ok(target(app, &app.cwd().canonicalize()?, tool, args).0)
}

/// Why a search does not run that may meet what a rule keeps from being read: the program would not pass over it.
pub(super) fn meets_kept(app: &App, tool: &str, args: &Settings) -> Result<Option<&'static str>> {
    if !matches!(tool, "grep" | "glob") {
        return Ok(None);
    }
    let Some(real) = own::leads(&names(app, tool, args)?) else {
        return Ok(None);
    };
    let kept = Hidden::of(app, &real);
    if kept.is_empty() {
        return Ok(None);
    }
    let filter = match tool {
        "grep" => Filter::of(args),
        _ => ends(&string(args, "pattern")).map_or(Filter::Unknown, Filter::Endings),
    };
    let (mut folders, mut left) = (vec![real], MOST);
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(&folder).into_iter().flatten().flatten() {
            left -= 1;
            if left == 0 {
                // only names come of a pattern, and what stands in a file of a search
                return Ok((tool == "grep").then_some(KEPT));
            }
            let path = entry.path();
            let is_folder = entry.file_type().is_ok_and(|kind| kind.is_dir());
            if (is_folder || filter.leaves(&entry.file_name().to_string_lossy())) && kept.has(&path) {
                // with a filter it is what lies in the folder that counts
                if !is_folder || matches!(filter, Filter::All | Filter::Unknown) {
                    return Ok(Some(KEPT));
                }
            }
            if is_folder && entry.file_name() != ".git" {
                folders.push(path);
            }
        }
    }
    Ok(None)
}

/// What a call names: the path, or the folder that its pattern looks in, and whether the pattern may leave that
/// again.
fn target(app: &App, root: &Path, tool: &str, args: &Settings) -> (PathBuf, bool) {
    let named = place(app, root, &string(args, "path"));
    match tool {
        "glob" => behind(app, &named, &string(args, "pattern")),
        _ => (named, false),
    }
}

/// A path without its `..`, by its text alone.
fn plain(path: &Path) -> PathBuf {
    let mut plain = PathBuf::new();
    for part in path.components() {
        match part {
            Component::ParentDir => {
                plain.pop();
            }
            part => plain.push(part),
        }
    }
    plain
}

/// A path as the program takes it: `~` is the home of the user, and without one it is the folder of the work.
fn place(app: &App, folder: &Path, name: &str) -> PathBuf {
    match name.strip_prefix('~') {
        Some(rest) if rest.is_empty() || rest.starts_with('/') => {
            let home = app.env("HOME").map(PathBuf::from);
            let home = home.unwrap_or_else(|| app.user_home().to_path_buf());
            home.join(rest.trim_start_matches('/'))
        }
        _ => folder.join(name),
    }
}

/// The folder that a pattern looks in, below `folder` or anywhere else that it names, and whether it may leave
/// that again.
fn behind(app: &App, folder: &Path, pattern: &str) -> (PathBuf, bool) {
    let wild = pattern.find(WILD).unwrap_or(pattern.len());
    let (plain, rest) = pattern.split_at(wild);
    let ahead = plain.rfind('/').map_or("", |at| &plain[..=at]);
    let open = rest.contains("..") || rest.contains('~') || rest.contains("{/") || rest.contains(",/");
    (place(app, folder, ahead), open)
}

/// What a filter leaves of the files that a search comes upon.
enum Filter {
    /// All of them, but for those that Git ignores and for what is in `.git`.
    All,
    /// Nobody can tell. It may bring back what the search would leave out.
    Unknown,
    /// Files with these endings, in small letters. Those that Git ignores are among them.
    Endings(Vec<String>),
}

impl Filter {
    /// The program takes a filter for several where there is a blank or a comma, and for the opposite behind
    /// a `!`.
    fn of(args: &Settings) -> Filter {
        let (names, kind) = (string(args, "include"), string(args, "type"));
        if names.trim().is_empty() {
            let kind = KINDS.iter().find(|(name, _)| *name == kind);
            return kind.map_or(Filter::All, |(_, endings)| {
                Filter::Endings(endings.iter().map(|ending| ending.to_string()).collect())
            });
        }
        let mut endings = vec![];
        for part in parts(&names).filter(|part| !part.is_empty()) {
            match ends(part) {
                Some(more) => endings.extend(more),
                None => return Filter::Unknown,
            }
        }
        Filter::Endings(endings)
    }

    /// Whether a file of this name may be left.
    fn leaves(&self, name: &str) -> bool {
        match (self, name.rsplit_once('.')) {
            (Filter::Endings(endings), Some((_, ending))) => endings.contains(&ending.to_lowercase()),
            (Filter::Endings(_), None) => false,
            _ => true,
        }
    }

    /// Whether the names of all that is left tell that it is code or prose.
    fn is_plain(&self) -> bool {
        matches!(self, Filter::Endings(all) if all.iter().all(|ending| PLAIN.contains(&ending.as_str())))
    }
}

/// The parts of a filter. A comma in braces parts nothing.
fn parts(filter: &str) -> impl Iterator<Item = &str> {
    let mut depth = 0_usize;
    filter.split(move |c: char| {
        match c {
            '{' => depth += 1,
            '}' => depth = depth.saturating_sub(1),
            _ => {}
        }
        c.is_whitespace() || c == ',' && depth == 0
    })
}

/// The endings of the files that `*.rs` or `src/**/*.{ts,tsx}` stands for; `None` when it does not tell.
fn ends(part: &str) -> Option<Vec<String>> {
    let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '*' | '.' | '_' | '-' | '/');
    let (head, last) = part.rsplit_once('.')?;
    let list = last.strip_prefix('{').and_then(|list| list.strip_suffix('}'));
    let endings: Vec<&str> = list.unwrap_or(last).split(',').collect();
    let tells = |ending: &&str| !ending.is_empty() && ending.chars().all(|c| c.is_ascii_alphanumeric());
    let all = head.chars().all(plain) && endings.iter().all(tells);
    all.then(|| endings.iter().map(|ending| ending.to_lowercase()).collect())
}

/// What a search meets, by the names alone.
#[derive(Default)]
struct Met {
    reason: Option<Reason>,
    /// Whether there is too much to tell.
    unsure: bool,
}

/// Looks for what makes a search through the files at `path`, whose way is `below`, worth a question. It
/// follows no link.
fn sweep(path: &Path, below: &str, filter: &Filter) -> Met {
    let mut left = MOST;
    let mut folders = vec![(path.to_path_buf(), PathBuf::from(below))];
    let mut met = Met::default();
    while let Some((folder, way)) = folders.pop() {
        if !folder.is_dir() {
            continue; // a file that was named
        }
        let Ok(entries) = fs::read_dir(&folder) else {
            met.unsure = true;
            continue;
        };
        for entry in entries {
            left = left.saturating_sub(1);
            let Some(entry) = entry.ok().filter(|_| left > 0) else {
                met.unsure = true;
                return met;
            };
            let name = entry.file_name();
            let name = name.to_string_lossy();
            let way = way.join(name.as_ref());
            let is_folder = entry.file_type().is_ok_and(|kind| kind.is_dir());
            if name == ".git" {
                // it may hold a key to where the project comes from
                if matches!(filter, Filter::Unknown) {
                    met.reason = Some(Reason::Critical);
                }
                continue;
            }
            // of a folder it is what lies in it that counts, once there is a filter
            if if is_folder {
                matches!(filter, Filter::All | Filter::Unknown)
            } else {
                filter.leaves(&name)
            } {
                let way = way.to_string_lossy();
                if shell::protected(&way) == Some(Reason::Secret) {
                    met.reason = Some(Reason::Secret);
                    return met;
                }
                if hidden(&way) && !ground::is_harmless(&name) {
                    met.reason = met.reason.or(Some(Reason::Change));
                }
            }
            if is_folder {
                folders.push((entry.path(), way));
            }
        }
    }
    met
}

fn linked(path: &Path) -> bool {
    path.symlink_metadata()
        .is_ok_and(|file| file.is_file() && file.nlink() != 1)
}
