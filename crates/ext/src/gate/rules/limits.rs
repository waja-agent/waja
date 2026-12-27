//! The rules that a session hands to those that work for it, and by which it knows what it was begun under.

use std::cell::RefCell;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use waja_core::App;
use waja_protocol::{ActionRule, PermissionEffect as Effect};
use waja_util::{Error, Result};

use super::files::{Known, found, sources};
use super::paths::twins;
use super::{Anchors, Kind, Source};

/// The most bytes of one argument: Linux takes no more than 128 KB.
const MOST: usize = 120 * 1024;

/// What a session is held to by the one that it works for.
#[derive(Default)]
pub(super) struct Parent(pub RefCell<Held>);

#[derive(Default, Clone)]
pub(super) struct Held {
    pub sources: Vec<Source>,
    /// The files that the rules were read from.
    pub files: Vec<PathBuf>,
}

/// The same on its way from one process to the other. A field that is not known is an error, as it may be a rule.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Limits {
    v: u8,
    files: Vec<PathBuf>,
    from: Vec<Handed>,
}

#[derive(PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Handed {
    #[serde(deserialize_with = "Option::deserialize")] // it has to be there
    file: Option<PathBuf>,
    at: Anchors,
    rules: Vec<(String, String)>,
    ordered: Vec<Value>,
    /// Whether commands are left to the policy that the worker gets beside this.
    without_shell: bool,
    #[serde(deserialize_with = "Option::deserialize")] // it has to be there
    broken: Option<String>,
}

/// The `ask` and `deny` of this process for a worker in `copy` of the folder `from`: rules as they were written,
/// and where their paths begin. It is one word.
pub fn limits(app: &App, copy: Option<(&Path, &Path)>) -> Result<String> {
    let found = found(app);
    let strict = found.sources.iter().filter(|source| source.is_strict());
    let mut from: Vec<Handed> = Vec::new();
    for source in strict {
        let rules = source.parsed.iter().filter(|rule| rule.effect != Effect::Allow);
        let ordered = source.ordered.as_ref();
        let mut at = source.at.clone();
        if let Some((copy, made_of)) = copy {
            // a copy of a copy stands for the first folder as well
            let mut folders = vec![made_of.to_path_buf()];
            folders.extend(twins(&source.at.twins, made_of));
            for name in [Some(copy.to_path_buf()), copy.canonicalize().ok()]
                .into_iter()
                .flatten()
            {
                at.twins
                    .extend(folders.iter().map(|folder| (name.clone(), folder.clone())));
            }
        }
        let one = Handed {
            file: source.file.clone(),
            at,
            rules: rules
                .map(|rule| (rule.effect.name().into(), rule.text.clone()))
                .collect(),
            ordered: ordered
                .map(|rules| rules.rules.iter().map(ActionRule::json).collect())
                .unwrap_or_default(),
            without_shell: ordered.is_some_and(|rules| rules.without_shell),
            broken: source.broken.clone(),
        };
        // a worker of a worker has them from its own files and from those above it
        if !from.contains(&one) {
            from.push(one);
        }
    }
    let limits = Limits {
        v: 1,
        files: found.files.clone(),
        from,
    };
    // the words of a command are parted at blanks, and JSON has another way to write them in a text
    let text = serde_json::to_string(&limits)?;
    let mut word = String::with_capacity(text.len());
    for c in text.chars() {
        match c.is_whitespace() {
            true => word.push_str(&format!("\\u{:04x}", u32::from(c))),
            false => word.push(c),
        }
    }
    if word.len() > MOST {
        return Err(Error::Runtime(
            "There are too many permission rules to hand them to a worker".into(),
        ));
    }
    Ok(word)
}

/// Holds this process to them, beside the rules that it finds itself. What cannot be read is an error that tells
/// nothing of it.
pub fn inherit(app: &App, limits: &str) -> Result<()> {
    let wrong = || Error::Runtime("The limits of a worker cannot be read".into());
    let limits: Limits = serde_json::from_str(limits).map_err(|_| wrong())?;
    if limits.v != 1 {
        return Err(wrong());
    }
    let mut held = Held {
        sources: Vec::new(),
        files: limits.files,
    };
    for from in limits.from {
        let mut source = Source::new(Kind::Parent, from.file, false, &from.at);
        for (effect, rule) in from.rules {
            let effect = Effect::parse(&effect).filter(|effect| *effect != Effect::Allow);
            source.take(effect.ok_or_else(wrong)?, &rule);
        }
        let ordered: Option<Vec<ActionRule>> = from.ordered.iter().map(ActionRule::read).collect();
        source.take_ordered(ordered.ok_or_else(wrong)?, from.without_shell);
        if !source.skipped.is_empty() {
            return Err(wrong());
        }
        source.broken = from.broken;
        held.sources.push(source);
    }
    app.state::<Parent>().0.replace(held);
    app.state::<Known>().0.take();
    Ok(())
}

/// The policy and the rules in force, for what outlives a turn: with others it does not go on. Without rules it is
/// the policy alone, which holds those of the app, so what was begun before there were any goes on.
pub(crate) fn standing(app: &App) -> String {
    let policy = super::super::argument(app);
    let sources = sources(app);
    let mut sources = sources.iter().filter(|source| source.kind != Kind::App).peekable();
    if sources.peek().is_none() {
        return policy;
    }
    let rules = sources.map(|source| {
        let rules = source.rules.iter().map(|(effect, rule)| json!([effect.name(), rule]));
        json!([source.file, source.grants, rules.collect::<Vec<_>>(), source.broken])
    });
    format!("{policy} {}", rules.collect::<Value>())
}
