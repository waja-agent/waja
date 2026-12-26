//! What the user can give for a package: a link to a folder on GitHub, a folder of this computer, or what comes
//! with Waja.

use std::path::PathBuf;

use waja_protocol::unseen;
use waja_util::{Error, Result};

const GITHUB: &str = "https://github.com/";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Asked {
    /// The kind and the name of what comes with Waja, such as `skill/meeting-tasks`.
    Waja(String),
    /// `rest` is what the link has behind `tree/`: a branch and a folder, which only the repository can tell apart.
    Git { url: String, rest: String },
    /// It may begin with `~/`.
    Folder(PathBuf),
}

/// Only `https` leads out of this computer, and only to GitHub: a link with a password, with a port or of another
/// kind is refused.
pub fn asked(text: &str) -> Result<Asked> {
    let text = text.trim();
    if text.starts_with('/') || text.starts_with("~/") {
        return Ok(Asked::Folder(text.into()));
    }
    let found = match text.strip_prefix("waja:") {
        Some(id) => ours(id),
        None => text.strip_prefix(GITHUB).and_then(link),
    };
    found.ok_or_else(|| {
        Error::Runtime(format!(
            "Give a link such as {GITHUB}owner/repository/tree/main/folder, or a folder of this computer"
        ))
    })
}

fn ours(id: &str) -> Option<Asked> {
    let (kind, name) = id.split_once('/')?;
    let plain = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-';
    let good = matches!(kind, "skill" | "agent") && !name.is_empty() && name.chars().all(plain);
    good.then(|| Asked::Waja(id.into()))
}

/// The part of a link behind the name of GitHub.
fn link(link: &str) -> Option<Asked> {
    // a page adds what it shows behind these
    let link = link.split(['?', '#']).next()?.trim_end_matches('/');
    let mut parts = link.splitn(4, '/');
    let (owner, repository) = (parts.next()?, parts.next()?);
    let repository = repository.strip_suffix(".git").unwrap_or(repository);
    let named = |name: &str, more: &str| {
        let fits = |c: char| c.is_ascii_alphanumeric() || more.contains(c);
        name.starts_with(|c: char| c != '-') && name.chars().all(fits) && !matches!(name, "." | "..")
    };
    if !named(owner, "-") || !named(repository, "-_.") {
        return None;
    }
    let rest = match (parts.next(), parts.next()) {
        (None, None) => String::new(),
        (Some("tree"), Some(rest)) => decoded(rest)?,
        _ => return None,
    };
    let goes_on = rest.is_empty() || rest.split('/').all(|part| !matches!(part, "" | "." | ".."));
    (goes_on && !rest.contains(unseen)).then(|| Asked::Git {
        url: format!("{GITHUB}{owner}/{repository}"),
        rest,
    })
}

/// A link has some characters as `%` and two digits.
fn decoded(text: &str) -> Option<String> {
    let mut parts = text.split('%');
    let mut bytes = parts.next()?.as_bytes().to_vec();
    for part in parts {
        let digits = part.get(..2).filter(|two| two.bytes().all(|b| b.is_ascii_hexdigit()))?;
        bytes.push(u8::from_str_radix(digits, 16).ok()?);
        bytes.extend_from_slice(&part.as_bytes()[2..]);
    }
    String::from_utf8(bytes).ok()
}

/// The longest name of a branch or a tag that `rest` begins with, and the folder behind it.
pub fn split(names: &[(String, String)], rest: &str) -> Option<(String, String)> {
    let behind = |name: &str| match rest.strip_prefix(name)? {
        "" => Some(""),
        more => more.strip_prefix('/'),
    };
    let fits = names
        .iter()
        .filter_map(|(name, _)| Some((name.as_str(), behind(name)?)));
    let (name, folder) = fits.max_by_key(|(name, _)| name.len())?;
    Some((name.into(), folder.into()))
}
