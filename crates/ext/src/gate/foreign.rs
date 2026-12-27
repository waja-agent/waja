//! The tools that another program runs, such as Claude Code: the gate judges each before the program does it.
//! They take the arguments of Waja's own tools here, but none of the care that those take by themselves: they
//! read what is hidden, follow a link and write over keys. So it is the way of the file that is judged, not
//! only its name, and nothing is ever put in the place of what the program asked for.

use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use waja_core::App;
use waja_core::config::Settings;
use waja_protocol::Permissions;
use waja_util::{Error, Result};

use super::{Case, Reason, check, hidden, own, shell, string, told};
use crate::agents;
use crate::tools::{self, Step, ToolResult};

/// How many names a search may have ahead of it until nobody looks at them all.
const MOST: usize = 20_000;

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
    let named = place(app, &root, &string(args, "path"));
    let (named, open) = match tool {
        "glob" => behind(app, &named, &string(args, "pattern")),
        _ => (named, false),
    };
    let own = own::Own::new(app);
    if own.reached(&root, &named) {
        return Err(Error::Runtime("This is a file of Waja itself".into()));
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
    let meets = match tool {
        // its own folder, where the keys of the apps lie
        "grep" if own.lies_in(&real) => Some(Reason::Secret),
        "grep" if !narrow(&string(args, "include")) => sweep(&real, &below),
        _ => None,
    };
    let reason = shell::protected(&below)
        .or(meets.filter(|reason| *reason == Reason::Secret))
        .or(base.is_none().then_some(Reason::External))
        .or(meets)
        .or(open.then_some(Reason::Review))
        // another name of the same file may be anywhere
        .or((writes && linked(&real)).then_some(Reason::Review))
        .or(hidden(&below).then_some(if writes { Reason::Review } else { Reason::Change }));
    let shown = string(args, "path");
    let leads = if real == Path::new(&shown) || real == root.join(&shown) {
        vec![]
    } else {
        vec![real]
    };
    Ok(Way { reason, leads })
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

/// Whether a filter of a search leaves only files whose names tell that they hold no keys. The program takes it
/// for several filters where there is a blank or a comma, and for the opposite behind a `!`.
fn narrow(filter: &str) -> bool {
    let mut parts = filter
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter(|part| !part.is_empty())
        .peekable();
    let plain = |part: &str| {
        part.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '*' | '.' | '_' | '-' | '/'))
    };
    // `*.npmrc` stands for `.npmrc` too, and many a program keeps its keys in some `.json`
    let ends = |part: &str| {
        let end = part.rsplit('.').next().unwrap_or_default().to_lowercase();
        end != "json" && shell::protected(&format!(".{end}")).is_none()
    };
    parts.peek().is_some() && parts.all(|part| plain(part) && !hidden(part) && told(part) && ends(part))
}

/// Why a search through the files at `path`, whose way is `below`, has to be asked for: it meets one that may
/// hold keys, or there are too many to tell. It follows no link, and does not look into what Git keeps.
fn sweep(path: &Path, below: &str) -> Option<Reason> {
    let mut left = MOST;
    let mut folders = vec![(path.to_path_buf(), PathBuf::from(below))];
    let mut unknown = false;
    while let Some((folder, way)) = folders.pop() {
        if !folder.is_dir() {
            continue; // a file that was named
        }
        let Ok(entries) = fs::read_dir(&folder) else {
            unknown = true;
            continue;
        };
        for entry in entries {
            left = left.saturating_sub(1);
            let Some(entry) = entry.ok().filter(|_| left > 0) else {
                return Some(Reason::Review);
            };
            let name = entry.file_name();
            let way = way.join(&name);
            if shell::protected(&way.to_string_lossy()) == Some(Reason::Secret) {
                return Some(Reason::Secret);
            }
            if name != ".git" && entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                folders.push((entry.path(), way));
            }
        }
    }
    unknown.then_some(Reason::Review)
}

fn linked(path: &Path) -> bool {
    path.symlink_metadata()
        .is_ok_and(|file| file.is_file() && file.nlink() != 1)
}
