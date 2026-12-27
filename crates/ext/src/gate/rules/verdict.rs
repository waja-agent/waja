//! What the rules say to one call, before anything else has a word in it.

use std::path::{Path, PathBuf};
use std::rc::Rc;

use serde_json::{Value, json};
use waja_core::App;
use waja_core::config::Settings;
use waja_protocol::PermissionEffect as Effect;
use waja_util::Result;

use super::super::{PATHS, State, foreign, status, string};
use super::files::{Source, found};
use super::order::Ordered;
use super::paths::Places;
use super::{Command, Deed, What};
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
    if !sources.iter().any(Source::is_strict) {
        return Ok(None);
    }
    let before = match foreign || tool != "terminal" {
        true => String::new(),
        false => typed(app, args),
    };
    with_deeds(app, tool, args, foreign, &before, |deeds| {
        let by = |effect: Effect| {
            let said = |source: &Source| {
                let mut rules = source.parsed.iter().filter(|rule| rule.effect == effect);
                if let Some(rule) = rules.find(|rule| deeds.iter().any(|deed| rule.covers(deed))) {
                    return Some(rule.text.clone());
                }
                let ordered = source.ordered.as_ref()?;
                let mut said = deeds.iter().filter_map(|deed| ordered.says(deed));
                let (_, rule) = said.find(|(says, _)| *says == effect)?;
                Some(format!("{} {}", rule.action, rule.resource))
            };
            let (source, rule) = sources.iter().find_map(|source| Some((source, said(source)?)))?;
            Some(Verdict {
                effect,
                rule,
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

/// Whether the rules allow all that a call does, and it is no command. That answers a question about a plain
/// change alone: the caller sees to it.
pub(in crate::gate) fn allows(app: &App, tool: &str, args: &Settings, foreign: bool) -> Result<bool> {
    let found = found(app);
    let granting: Vec<&Source> = found.sources.iter().filter(|source| source.grants).collect();
    if tool == "terminal" || granting.is_empty() {
        return Ok(false);
    }
    let allowed = |deed: &Deed| {
        granting.iter().any(|source| {
            let mut rules = source.parsed.iter().filter(|rule| rule.effect == Effect::Allow);
            let ordered = source.ordered.as_ref();
            rules.any(|rule| rule.covers(deed))
                || ordered.is_some_and(|rules| matches!(rules.says(deed), Some((Effect::Allow, _))))
        })
    };
    with_deeds(app, tool, args, foreign, "", |deeds| {
        // one rule may allow the one file and another the next
        let each = |deed: &Deed| match deed {
            Deed::Files { tool, writes, named } => {
                let one = |file: &PathBuf| {
                    allowed(&Deed::Files {
                        tool,
                        writes: *writes,
                        named: vec![file.clone()],
                    })
                };
                !named.is_empty() && named.iter().all(one)
            }
            Deed::Agents(agents) => {
                !agents.is_empty() && agents.iter().all(|names| allowed(&Deed::Agents(vec![names.clone()])))
            }
            deed => allowed(deed),
        };
        !deeds.is_empty() && deeds.iter().all(each)
    })
}

/// Tells which plain commands the rules allow in `folder`: it has to be that of the work or lie in it.
pub(in crate::gate) fn allows_command(app: &App, folder: &Path) -> impl Fn(&str) -> bool + use<> {
    let found = found(app);
    let real = |folder: &Path| folder.canonicalize().ok();
    let inside = real(folder).is_some_and(|folder| real(&app.cwd()).is_some_and(|work| folder.starts_with(work)));
    move |command| {
        inside
            && found.sources.iter().filter(|source| source.grants).any(|source| {
                let mut rules = source.parsed.iter().filter(|rule| rule.effect == Effect::Allow);
                let ordered = source.ordered.as_ref();
                let deed = Deed::Command(Box::new(Command {
                    text: command,
                    ..Command::default()
                }));
                rules.any(|rule| rule.covers(&deed)) || ordered.is_some_and(|rules| rules.allows_command(command))
            })
    }
}

/// What was typed into the program or the shell that a call goes to, since that began. The call is added to it: a
/// line may end what another one begins, as with a `\` or a quote.
fn typed(app: &App, args: &Settings) -> String {
    /// The most of it that is kept.
    const MOST: usize = 64 * 1024;
    let Ok(number) = terminal::number(args) else {
        return String::new();
    };
    let state = app.state::<State>();
    let mut typed = state.typed.borrow_mut();
    let before = typed.remove(&number).unwrap_or_default();
    let runs = !terminal::flag(args, "reset") && terminal::running(app).contains(&number);
    let before = if runs { before } else { String::new() };
    let (command, input) = (string(args, "command"), string(args, "input"));
    // what runs is answered, whatever else the call names, and nothing but a command starts anew
    let new = match command.is_empty() || runs && !input.is_empty() {
        true => terminal::line(&input),
        false => command,
    };
    let mut all = match (before.is_empty(), new.is_empty()) {
        (true, _) => new,
        (_, true) => before.clone(),
        _ => format!("{before}\n{new}"),
    };
    if all.len() > MOST {
        let from = (all.len() - MOST..).find(|at| all.is_char_boundary(*at));
        all.drain(..from.unwrap_or_default());
    }
    if !all.is_empty() {
        typed.insert(number, all);
    }
    before
}

/// Tells what a call does, the terminal having got the text `before` already. Nothing for one that only waits.
fn with_deeds<T>(
    app: &App,
    tool: &str,
    args: &Settings,
    is_foreign: bool,
    before: &str,
    then: impl FnOnce(&[Deed]) -> T,
) -> Result<T> {
    let text = |name: &str| string(args, name);
    let cwd = app.cwd();
    let deed = match tool {
        "terminal" => {
            let folder = if is_foreign { None } else { terminal::folder(app, args) };
            let folder = folder.unwrap_or_else(|| cwd.clone());
            let home = home(app);
            let (command, input) = (text("command"), terminal::line(&text("input")));
            let joined = match before.is_empty() || input.is_empty() {
                true => String::new(),
                false => format!("{before}\n{input}"),
            };
            let texts = [(&command, ""), (&input, ""), (&joined, before)];
            let texts = texts.into_iter().filter(|(text, _)| !text.is_empty());
            let commands = texts.map(|(text, before)| {
                Deed::Command(Box::new(Command {
                    text,
                    before,
                    folder: folder.clone(),
                    work: cwd.clone(),
                    home: home.clone(),
                    ..Command::default()
                }))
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
        // it shows what is in a file
        "review_diff" => Deed::Files {
            tool: "read",
            writes: false,
            named: args
                .get("path")
                .and_then(Value::as_str)
                .map(|path| cwd.join(path))
                .into_iter()
                .collect(),
        },
        // it writes what a worker made
        "land" => {
            let files = args
                .get(PATHS)
                .or(args.get("files"))
                .and_then(Value::as_array)
                .into_iter()
                .flatten();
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
            let query = text("query");
            let search = [Deed::Search(&query)].into_iter();
            return Ok(then(&search.chain(asks).collect::<Vec<_>>()));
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
            Deed::Agents(
                named
                    .filter_map(Value::as_str)
                    .flat_map(|name| called(app, name))
                    .collect(),
            )
        }
        _ => Deed::Other(tool),
    };
    Ok(then(&[deed]))
}

fn home(app: &App) -> PathBuf {
    app.env("HOME")
        .map_or_else(|| app.user_home().to_path_buf(), PathBuf::from)
}

/// The agents that a name may stand for, each by its name and its id. A team calls the second of one name
/// `name (id)`.
fn called(app: &App, name: &str) -> Vec<Vec<String>> {
    let mut found = Vec::new();
    for (id, agent) in agents::all(app) {
        let Ok(agent) = agent else { continue };
        let own = agent.settings.name;
        if own == name || id == name || format!("{own} ({id})") == name {
            found.push(vec![name.to_owned(), own, id]);
        }
    }
    if found.is_empty() {
        found.push(vec![name.to_owned()]);
    }
    found
}

/// The files that a search passes over, as a rule keeps them from being read.
pub(crate) struct Hidden {
    places: Vec<Places>,
    /// The same as rules of which the last match wins, and whether what they ask for was asked for already.
    ordered: Vec<(Ordered, bool)>,
}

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
        let ordered = sources
            .iter()
            .filter_map(|source| source.ordered.as_ref())
            .filter(|rules| rules.is_strict());
        let ordered = ordered.map(|rules| {
            let asked = rules
                .of_file(base, "read", false)
                .is_some_and(|rule| rule.effect == Effect::Ask);
            (rules.clone(), asked)
        });
        Hidden {
            places: places.cloned().collect(),
            ordered: ordered.collect(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.places.is_empty() && self.ordered.is_empty()
    }

    /// Whether a file is one of them. Of its folder it is known where it lies.
    pub fn has(&self, path: &Path) -> bool {
        if self.is_empty() {
            return false;
        }
        let links = path.is_symlink();
        let keeps = |rules: &Ordered, asked: bool| match rules.of_file(path, "read", false).map(|rule| rule.effect) {
            Some(Effect::Deny) => true,
            Some(Effect::Ask) => !asked,
            _ => false,
        };
        self.places.iter().any(|places| match links {
            true => places.have(path),
            false => places.name(path),
        }) || self.ordered.iter().any(|(rules, asked)| keeps(rules, *asked))
    }
}
