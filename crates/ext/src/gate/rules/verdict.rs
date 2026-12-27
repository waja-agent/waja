//! What the rules say to one call, before anything else has a word in it.

use std::path::{Path, PathBuf};
use std::rc::Rc;

use serde_json::{Value, json};
use waja_core::App;
use waja_core::config::Settings;
use waja_protocol::PermissionEffect as Effect;
use waja_util::Result;

use super::super::{foreign, status, string};
use super::files::{Source, found};
use super::paths::Places;
use super::{Deed, What};
use crate::agents::files as agents;
use crate::terminal;
use crate::tools;

/// What only a denial is about: each asks the user itself, only shows something, or holds calls that are asked
/// for one by one.
const HARMLESS: [&str; 6] = [status::NAME, "ask_user", "execute", "room", "todo", "wait"];

/// Which rule decides on a call, and how.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Verdict {
    pub effect: Effect,
    /// As it was written; for a file that cannot be read, why that is.
    pub rule: String,
    /// The file it stands in, as the user knows it.
    pub from: String,
    broken: bool,
}

impl Verdict {
    /// What the model is told of a call that does not run.
    pub fn refusal(&self) -> String {
        let Verdict { rule, from, .. } = self;
        let why = match self.effect {
            _ if self.broken => format!(
                "{from} cannot be read ({rule}), so nobody knows what it forbids. Every call has to be allowed by the user, and nobody can be asked here."
            ),
            Effect::Deny => format!("Refused by the rule {rule} in {from}."),
            _ => format!("By the rule {rule} in {from} the user has to be asked first, and nobody can be asked here."),
        };
        let user = if self.effect == Effect::Deny {
            "tell the user"
        } else {
            "leave this step to the user"
        };
        format!(
            "{why} Nothing ran. Do not try another way to the same end. Finish what is independent of it and {user}."
        )
    }

    /// What the question tells of it.
    pub fn told(&self) -> Value {
        match self.broken {
            true => json!({"from": self.from, "broken": self.rule}),
            false => json!({"from": self.from, "text": self.rule}),
        }
    }
}

/// The rule that keeps a call from running or has the user asked for it. A denial weighs more than any question,
/// wherever it stands. `foreign` tells that another program does it.
pub(in crate::gate) fn verdict(app: &App, tool: &str, args: &Settings, foreign: bool) -> Result<Option<Verdict>> {
    let found = found(app);
    let sources = &found.sources;
    let strict =
        |source: &Source| source.broken.is_some() || source.parsed.iter().any(|rule| rule.effect != Effect::Allow);
    if !sources.iter().any(strict) {
        return Ok(None);
    }
    with_deeds(app, tool, args, foreign, |deeds| {
        let by = |effect: Effect| {
            let rules = sources
                .iter()
                .flat_map(|source| source.parsed.iter().map(move |rule| (source, rule)));
            let mut rules = rules.filter(|(_, rule)| rule.effect == effect);
            let (source, rule) = rules.find(|(_, rule)| deeds.iter().any(|deed| rule.covers(deed)))?;
            Some(Verdict {
                effect,
                rule: rule.text.clone(),
                from: source.name(app),
                broken: false,
            })
        };
        if let Some(denied) = by(Effect::Deny) {
            return Some(denied);
        }
        // to wait for a command is no other one
        if deeds.is_empty() || HARMLESS.contains(&tool) {
            return None;
        }
        let broken = sources.iter().find_map(|source| Some((source, source.broken.clone()?)));
        let broken = broken.map(|(source, why)| Verdict {
            effect: Effect::Ask,
            rule: why,
            from: source.name(app),
            broken: true,
        });
        // who is bound by the rules does not change them alone
        let own = || {
            let changes = deeds.iter().any(|deed| found.watch.covers(deed));
            changes.then(|| Verdict {
                effect: Effect::Ask,
                rule: found.watch.text.clone(),
                from: "Waja".into(),
                broken: false,
            })
        };
        broken.or_else(|| by(Effect::Ask)).or_else(own)
    })
}

/// Tells what a call does. Nothing for one that only waits.
fn with_deeds<T>(
    app: &App,
    tool: &str,
    args: &Settings,
    is_foreign: bool,
    then: impl FnOnce(&[Deed]) -> T,
) -> Result<T> {
    let text = |name: &str| string(args, name);
    let cwd = app.cwd();
    let deed = match tool {
        "terminal" => {
            let folder = if is_foreign { None } else { terminal::folder(app, args) };
            let folder = folder.unwrap_or(cwd);
            let home = home(app);
            let texts = [text("command"), text("input")];
            let texts = texts.iter().filter(|text| !text.is_empty());
            let commands = texts.map(|text| Deed::Command {
                text,
                folder: &folder,
                home: &home,
            });
            return Ok(then(&commands.collect::<Vec<_>>()));
        }
        "read" | "glob" | "grep" | "write" | "edit" | "patch" | "revert" => Deed::Files {
            tool,
            writes: !matches!(tool, "read" | "glob" | "grep"),
            named: match is_foreign {
                true => vec![foreign::names(app, tool, args)?],
                false => tools::named(app, tool, args),
            },
        },
        // it writes what a worker made
        "land" => {
            let files = args.get("files").and_then(Value::as_array).into_iter().flatten();
            Deed::Files {
                tool,
                writes: true,
                named: files.filter_map(Value::as_str).map(|file| cwd.join(file)).collect(),
            }
        }
        "fetch" => return Ok(then(&[Deed::Url(&text("url"))])),
        "browser" if text("action") == "open" => return Ok(then(&[Deed::Url(&text("text"))])),
        "websearch" => {
            // which app it asks stands in the config; where that is of no use the search fails by itself
            let asks = tools::integrations::app_call(app, tool, args).ok().flatten();
            let asks = asks.as_ref().map(|asks| Deed::App {
                server: &asks.server,
                tool: asks.tool.as_deref(),
            });
            return Ok(then(&[Deed::Search].into_iter().chain(asks).collect::<Vec<_>>()));
        }
        "mcp" => {
            let (server, name) = (text("server"), text("name"));
            let called = text("method") == "tools/call";
            return Ok(then(&[Deed::App {
                server: &server,
                tool: called.then_some(name.as_str()),
            }]));
        }
        "skill" => return Ok(then(&[Deed::Skill(&text("name"))])),
        "delegate" | "delegate_many" => {
            let tasks = args.get("tasks").and_then(Value::as_array).into_iter().flatten();
            let named = tasks.map(|task| &task["agent"]).chain(args.get("agent"));
            Deed::Agents(named.filter_map(Value::as_str).map(|name| called(app, name)).collect())
        }
        _ => Deed::Other(tool),
    };
    Ok(then(&[deed]))
}

fn home(app: &App) -> PathBuf {
    app.env("HOME")
        .map_or_else(|| app.user_home().to_path_buf(), PathBuf::from)
}

/// An agent by all that a rule may call it: its name and its id.
fn called(app: &App, name: &str) -> Vec<String> {
    let all = agents::all(app).into_iter();
    let ids = all.filter(|(_, agent)| agent.as_ref().is_ok_and(|agent| agent.settings.name == name));
    std::iter::once(name.to_owned()).chain(ids.map(|(id, _)| id)).collect()
}

/// The files that a search passes over, as a rule keeps them from being read.
pub(crate) struct Hidden(Vec<Places>);

impl Hidden {
    /// For a search in `base`. Whoever was asked for that folder is not asked for a file in it again.
    pub fn of(app: &App, base: &Path) -> Hidden {
        let sources: Rc<Vec<Source>> = super::sources(app);
        let rules = sources.iter().flat_map(|source| &source.parsed);
        let places = rules.filter_map(|rule| match &rule.what {
            What::Files { writes: false, places } => match rule.effect {
                Effect::Deny => Some(places),
                Effect::Ask => Some(places).filter(|places| !places.have(base)),
                Effect::Allow => None,
            },
            _ => None,
        });
        Hidden(places.cloned().collect())
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Whether a file is one of them. Of its folder it is known where it lies.
    pub fn has(&self, path: &Path) -> bool {
        let links = !self.0.is_empty() && path.is_symlink();
        self.0.iter().any(|places| match links {
            true => places.have(path),
            false => places.name(path),
        })
    }
}
