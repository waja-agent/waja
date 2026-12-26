//! Whether a package can be taken, and what is in it. This looks only at names and bytes: nothing here reads a disk
//! or runs anything.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use serde_json::Value;
use waja_protocol::{AgentSettings, Kind, unseen};
use waja_util::Error;
use waja_util::hash::sha256_hex;

use crate::{agents::files, gate, skills, tools};

pub const FILES: usize = 200;
pub const BYTES: u64 = 5 * 1024 * 1024;
/// The longest path, in bytes.
const LONGEST: usize = 200;
/// What the tool for skills reads of one.
const SKILL_KB: usize = 64;
/// The longest title and the longest version, in characters.
const TITLE: usize = 80;
const VERSION: usize = 40;

const SKILL: &str = "SKILL.md";
const AGENT: &str = "agent.json";
const INSTRUCTIONS: &str = "AGENT.md";
/// The folder of an agent with the skills that only it has.
pub(super) const SKILLS: &str = "skills";
const LFS: &[u8] = b"version https://git-lfs.github.com/spec/";
/// The endings of files that a program on this computer runs.
const ENDINGS: [&str; 16] = [
    "py",
    "sh",
    "bash",
    "zsh",
    "js",
    "mjs",
    "cjs",
    "ts",
    "rb",
    "pl",
    "php",
    "command",
    "applescript",
    "scpt",
    "swift",
    "fish",
];
/// How a program begins that needs no other to run it: those of macOS, and those of Linux.
const PROGRAMS: [[u8; 4]; 7] = [
    [0xfe, 0xed, 0xfa, 0xce],
    [0xfe, 0xed, 0xfa, 0xcf],
    [0xce, 0xfa, 0xed, 0xfe],
    [0xcf, 0xfa, 0xed, 0xfe],
    [0xca, 0xfe, 0xba, 0xbe],
    [0xca, 0xfe, 0xba, 0xbf],
    *b"\x7fELF",
];

#[derive(Clone, Debug)]
pub struct File {
    /// From the top of the package on.
    pub path: String,
    /// Whether it is marked as one that may be run.
    pub runs: bool,
    pub bytes: Vec<u8>,
}

/// Why a package is not taken.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refused {
    TooMany,
    TooLarge,
    Link(String),
    Name(String),
    Twice(String, String),
    Secret(String),
    Lfs(String),
    NoManifest,
    Broken(String),
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // a name is told so that nothing in it is hidden
        let safe = |name: &str| -> String {
            let one = |c: char| {
                if unseen(c) {
                    c.escape_default().to_string()
                } else {
                    c.to_string()
                }
            };
            name.chars().map(one).collect()
        };
        match self {
            Refused::TooMany => write!(f, "The package has more than {FILES} files"),
            Refused::TooLarge => write!(f, "The package is larger than {} MB", BYTES / (1024 * 1024)),
            Refused::Link(name) => {
                write!(f, "The package has a link, which could lead out of it: {}", safe(name))
            }
            Refused::Name(name) => {
                write!(f, "The package has a name that Waja does not write: {}", safe(name))
            }
            Refused::Twice(one, other) => {
                let (one, other) = (safe(one), safe(other));
                write!(
                    f,
                    "The package has two names that a disk can take for one: {one} and {other}"
                )
            }
            Refused::Secret(name) => {
                write!(f, "The package seems to hold a key or a password: {}", safe(name))
            }
            Refused::Lfs(name) => {
                write!(
                    f,
                    "The package has a file that is kept elsewhere (Git LFS): {}",
                    safe(name)
                )
            }
            Refused::NoManifest => write!(f, "The folder has no {SKILL} and no {AGENT}"),
            Refused::Broken(why) => write!(f, "The package cannot be used: {why}"),
        }
    }
}

impl From<Refused> for Error {
    fn from(why: Refused) -> Error {
        Error::Runtime(why.to_string())
    }
}

/// What a package is, as it tells it itself.
#[derive(Clone, Debug)]
pub struct Found {
    pub kind: Kind,
    /// Of the folder it gets. Empty when the package does not say how it is called.
    pub name: String,
    pub title: String,
    pub says: String,
    pub version: Option<String>,
    /// The files that something can run.
    pub scripts: Vec<String>,
    /// The apps it says it needs.
    pub apps: Vec<String>,
    /// How many skills an agent brings.
    pub skills: usize,
    pub settings: Option<AgentSettings>,
    pub hash: String,
}

/// What a computer makes by itself, which is no part of a package.
pub(super) fn left_out(path: &str) -> bool {
    path.split('/').any(|part| matches!(part, "__pycache__" | ".DS_Store"))
}

/// The skill of an agent that a file is of, and its name in it.
pub(super) fn of_skill(path: &str) -> Option<(&str, &str)> {
    path.strip_prefix(SKILLS)?.strip_prefix('/')?.split_once('/')
}

/// Whether a file of a package is installed. An agent is its two files and its skills.
pub(super) fn used(kind: Kind, path: &str) -> bool {
    kind == Kind::Skill || matches!(path, AGENT | INSTRUCTIONS) || of_skill(path).is_some()
}

/// The files of a package as they are compared with others. Of the settings of an agent that is only what it is for:
/// all else in them is up to the user.
pub(super) fn compared(kind: Kind, mut files: Vec<File>) -> Vec<File> {
    if kind == Kind::Skill {
        return files;
    }
    files.retain(|file| used(kind, &file.path));
    for file in &mut files {
        if file.path == AGENT {
            let settings = serde_json::from_slice::<Value>(&file.bytes);
            if let Some(job) = settings.ok().filter(Value::is_object).map(|settings| job(&settings)) {
                file.bytes = job.into_bytes();
            }
        }
        file.runs &= of_skill(&file.path).is_some(); // the others are never written so
    }
    files
}

fn job(settings: &Value) -> String {
    settings["job"].as_str().unwrap_or_default().into()
}

/// Whether one of these paths is that of a file that tells what the package is.
pub(super) fn told<'a>(mut paths: impl Iterator<Item = &'a str>) -> Result<(), Refused> {
    let any = paths.any(|path| matches!(path, SKILL | AGENT));
    any.then_some(()).ok_or(Refused::NoManifest)
}

/// Whether files of these names can be written, each to a place of its own below the package.
pub(super) fn names<'a>(paths: impl Iterator<Item = &'a str>) -> Result<(), Refused> {
    // every name on the way to a file, as a disk may compare it; and whether it is that of a folder
    let mut taken: BTreeMap<String, (&str, bool)> = BTreeMap::new();
    for (count, path) in paths.enumerate() {
        if count == FILES {
            return Err(Refused::TooMany);
        }
        let odd = |part: &str| matches!(part, "" | "." | "..") || part.eq_ignore_ascii_case(".git");
        if path.len() > LONGEST || path.contains(unseen) || path.split('/').any(odd) {
            return Err(Refused::Name(path.into()));
        }
        if gate::secret(path) {
            return Err(Refused::Secret(path.into()));
        }
        let folders = path.match_indices('/').map(|(end, _)| (&path[..end], true));
        for (name, folder) in folders.chain([(path, false)]) {
            let before = taken.insert(name.to_lowercase(), (name, folder));
            if let Some((other, was_folder)) = before
                && (other != name || !folder || !was_folder)
            {
                return Err(Refused::Twice(other.into(), name.into()));
            }
        }
    }
    Ok(())
}

pub fn check(files: &[File]) -> Result<Found, Refused> {
    told(files.iter().map(|file| file.path.as_str()))?;
    names(files.iter().map(|file| file.path.as_str()))?;
    if files.iter().map(|file| file.bytes.len() as u64).sum::<u64>() > BYTES {
        return Err(Refused::TooLarge);
    }
    for file in files {
        if file.bytes.starts_with(LFS) {
            return Err(Refused::Lfs(file.path.clone()));
        }
        if tools::store::holds_key(&String::from_utf8_lossy(&file.bytes)) {
            return Err(Refused::Secret(file.path.clone()));
        }
    }
    let bytes = |name: &str| {
        let found = files.iter().find(|file| file.path == name);
        found.map(|file| file.bytes.as_slice())
    };
    let mut found = match (bytes(AGENT), bytes(SKILL)) {
        (Some(settings), _) => agent(settings, bytes(INSTRUCTIONS).unwrap_or_default())?,
        (None, Some(text)) => skill(text)?,
        (None, None) => return Err(Refused::NoManifest),
    };
    if found.kind == Kind::Agent {
        let names: BTreeSet<&str> = files.iter().filter_map(|file| Some(of_skill(&file.path)?.0)).collect();
        for name in &names {
            let place = format!("{SKILLS}/{name}");
            let text = bytes(&format!("{place}/{SKILL}"));
            let text = text.ok_or_else(|| Refused::Broken(format!("{place} has no {SKILL}")))?;
            skill(text).map_err(|why| match why {
                Refused::Broken(why) => Refused::Broken(format!("{place}/{why}")),
                other => other,
            })?;
        }
        found.skills = names.len();
    }
    let scripts = files.iter().filter(|file| is_script(file));
    found.scripts = scripts.map(|file| file.path.clone()).collect();
    found.hash = hash(files);
    Ok(found)
}

fn agent(settings: &[u8], instructions: &[u8]) -> Result<Found, Refused> {
    let (settings, _) = files::understood(settings, instructions).map_err(|why| Refused::Broken(why.to_string()))?;
    Ok(Found {
        kind: Kind::Agent,
        name: slug(&settings.name),
        title: settings.name.clone(),
        says: settings.job.clone(),
        version: None,
        scripts: vec![],
        apps: settings.apps.keys().cloned().collect(),
        skills: 0,
        settings: Some(settings),
        hash: String::new(),
    })
}

fn skill(text: &[u8]) -> Result<Found, Refused> {
    let broken = |why: String| Refused::Broken(format!("{SKILL} {why}"));
    if text.len() > SKILL_KB * 1024 {
        return Err(broken(format!("is larger than {SKILL_KB} KB")));
    }
    let text = std::str::from_utf8(text).map_err(|_| broken("is not UTF-8".into()))?;
    let told = skills::frontmatter(text);
    let field = |name: &str, most: usize| -> String {
        let value = told.get(name).map_or("", String::as_str);
        value.chars().filter(|c| !unseen(*c)).take(most).collect()
    };
    let title = field("name", TITLE);
    Ok(Found {
        kind: Kind::Skill,
        name: slug(&title),
        title,
        says: field("description", skills::DESCRIPTION),
        version: Some(field("version", VERSION)).filter(|version| !version.is_empty()),
        scripts: vec![],
        apps: vec![],
        skills: 0,
        settings: None,
        hash: String::new(),
    })
}

/// A name for a folder: small letters, digits, and `-` for all that stands between them.
pub(super) fn slug(title: &str) -> String {
    let mut name = String::new();
    for c in title.chars() {
        if c.is_ascii_alphanumeric() {
            name.push(c.to_ascii_lowercase());
        } else if !name.is_empty() && !name.ends_with('-') {
            name.push('-');
        }
    }
    name.truncate(60);
    name.trim_end_matches('-').into()
}

pub(super) fn is_script(file: &File) -> bool {
    let name = file.path.rsplit('/').next().unwrap_or_default();
    let ending = name.rsplit_once('.').map(|(_, ending)| ending.to_ascii_lowercase());
    file.runs
        || file.bytes.starts_with(b"#!")
        || PROGRAMS.iter().any(|begin| file.bytes.starts_with(begin))
        || ending.is_some_and(|ending| ENDINGS.contains(&ending.as_str()))
}

/// Of every path, whether it may be run, and what it holds; in the order of the paths. Each part has its length in
/// front, so that no two packages have the same one.
pub(super) fn hash(files: &[File]) -> String {
    let mut files: Vec<&File> = files.iter().collect();
    files.sort_by(|a, b| a.path.cmp(&b.path));
    let mut all = Vec::new();
    for file in files {
        let runs = [u8::from(file.runs)];
        let holds = sha256_hex(&file.bytes);
        for part in [file.path.as_bytes(), &runs, holds.as_bytes()] {
            all.extend_from_slice(&(part.len() as u64).to_be_bytes());
            all.extend_from_slice(part);
        }
    }
    sha256_hex(&all)
}
