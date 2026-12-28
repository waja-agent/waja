//! The commands a front end runs as short processes, beside the long ones that each hold a chat.
//! Each prints one line of JSON, a [`waja_protocol::Query`], and asks nothing. `query` prints what
//! the front end shows. It only reads: it makes no chat, writes no file and holds no chat. `chat`,
//! `agent`, `app`, `library`, `skill`, `room`, `key` and `account` change one thing and answer `ok` (`agent save` the agent, `app` the
//! app, `library add` the package, `skill save` the skill, `room save` the room) once it is on disk; `app connect` and
//! `account connect` print the page to visit before that when the user has to sign in. An
//! error changed nothing, but for the one that says that a chat is deleted and that something of its
//! folder could not be removed, the same of a room, and one of `agent delete` once the schedules are gone.

use std::path::Path;

use futures_util::future::LocalBoxFuture;
use serde_json::Value;
use waja_core::commands::{self, Command};
use waja_core::config::{self, Settings};
use waja_core::hooks::{Plugin, Setup};
use waja_core::{App, paths, ui};
use waja_ext::agent::sent::{self, Stored};
use waja_ext::{agent, background, chat, gate, llm, model, session, tools};
use waja_protocol::{
    ChatItem, FolderItem, Item, KeyState, Permissions, ProviderItem, Query, RuleFile, RuleKind, SkippedRule, StepState,
    ThreadItem, Transcript, encode_query,
};
use waja_util::{Error, Result};

use crate::front;
use crate::keeper::kept::Kept;
use crate::quota;
use crate::swarm::{self, kept::Teams};
use crate::turns::thoughts;

mod account;
mod agents;
mod apps;
mod draft;
mod follow_up;
mod library;
mod rooms;
mod schedules;
mod steer;
mod title;

pub const PLUGIN: Plugin = Plugin { id: "waja/app", setup };

const USAGE: &str = "It is query chats | chat <id> | context <id> [<place>] | models | providers | quota | permissions [<settings>] | setup | folder | agents | agent <id> | skills | skill <name> | schedules | rooms | room <id> [before=<line>] | apps | app <id> | library | draft-agent";
const CHAT_USAGE: &str =
    "It is chat rename <id> [name], chat move <id>, chat release <id>, chat schedule <id>, or chat delete <id>";
const KEY_USAGE: &str = "It is key set <provider>, with the key on piped input";
/// The most characters of the title that a chat takes from its last input.
const TITLE: usize = 200;
/// The most characters of a name the user gives a chat.
const NAME: usize = 80;
/// The most bytes of a key: more than any provider hands out, and as much as a header may have.
const KEY: usize = 8 * 1024;

fn setup(setup: &mut Setup) -> Result<()> {
    commands::register(
        setup,
        Command {
            name: "query",
            description: "Print what a front end shows as one line of JSON: query chats | chat <id> | context <id> [<place>] | models | providers | quota | permissions [<settings>] | setup | folder | agents | agent <id> | skills | skill <name> | schedules | rooms | room <id> [before=<line>] | apps | app <id> | library | draft-agent",
            run: query_command,
            aliases: &[],
            options: &[
                ("chats", "The saved chats"),
                ("chat", "What one chat said: chat <id>"),
                ("models", "The models the provider offers"),
                ("providers", "The providers to choose from"),
                (
                    "quota",
                    "What is left of the plans of the user, asked of who gives them",
                ),
                (
                    "permissions",
                    "The permission rules that hold here, and those that cannot be read",
                ),
                ("setup", "Whether a message can be sent"),
                ("folder", "The project folders and their trust"),
                ("agents", "The agents"),
                ("agent", "Everything about one agent: agent <id>"),
                ("skills", "The skills an agent can be given"),
                ("skill", "Everything about one skill: skill <name>"),
                ("schedules", "What the chats send by themselves"),
                ("rooms", "The rooms where several agents answer"),
                ("room", "What was said last in one room: room <id>"),
                ("apps", "The apps that can be used, and those that can be connected"),
                ("app", "Everything about one app: app <id>"),
                (
                    "library",
                    "The packages that come with Waja, and those that are installed",
                ),
                (
                    "draft-agent",
                    "Draft the instructions of an agent from its name and job, on piped input",
                ),
            ],
        },
    );
    commands::register(
        setup,
        Command {
            name: "chat",
            description: "Change a saved chat: chat rename <id> [name], which is read from piped input when left out, chat move <id> to this folder, chat release <id> from an agent that is gone, chat schedule <id>, which reads {\"add\":{\"when\":…,\"text\":…}} or remove on piped input, or chat delete <id>",
            run: chat_command,
            aliases: &[],
            options: &[
                ("rename", "Give a chat a name"),
                ("move", "Move a saved chat to the current folder"),
                ("release", "Go on with Waja in a chat whose agent is gone"),
                ("schedule", "Add a message that a chat sends by itself, or remove one"),
                ("delete", "Delete a chat with all its folder holds"),
            ],
        },
    );
    commands::register(
        setup,
        Command {
            name: "agent",
            description: "Change an agent: agent save [<id>], agent remember <id> and agent schedule <id> read piped input, agent delete | reset | hide | show <id>, agent keep | forget <id> <key>, which take the note that was read on piped input",
            run: agents::command,
            aliases: &[],
            options: &[
                ("save", "Save a form as a new agent, or as the agent <id>"),
                ("delete", "Delete an agent, its memory and the schedules of its chats"),
                ("reset", "Give an agent of Waja its own files back"),
                ("hide", "Leave an agent out of the lists"),
                ("show", "Show a hidden agent again"),
                (
                    "keep",
                    "Keep a note that waits: keep <id> <key>. With {\"value\":…,\"waiting\":…} on piped input only the one that was read; a script that sends none adds </dev/null",
                ),
                ("forget", "Drop a note: forget <id> <key>, with the same input as keep"),
                ("remember", "Write a note of the memory of an agent"),
                (
                    "schedule",
                    "Make a chat of an agent that sends a message by itself: {\"cwd\":…,\"when\":…,\"text\":…} on piped input",
                ),
            ],
        },
    );
    commands::register(
        setup,
        Command {
            name: "room",
            description: "Change a room: room save [<id>], which reads {\"name\":…,\"folder\":…,\"agents\":[…],\"lead\":…} on piped input, room keep | forget <id> <key>, room note <id>, room schedule <id>, or room delete <id>",
            run: rooms::command,
            aliases: &[],
            options: &[
                ("save", "Save a form as a new room, or as the room <id>"),
                (
                    "keep",
                    "Keep a note of an agent of the room that waits: keep <id> <key>, with the same input as agent keep",
                ),
                ("forget", "Drop a note: forget <id> <key>, with the same input as keep"),
                (
                    "note",
                    "Write a note of the memory of a room: {\"key\":…,\"value\":…} on piped input",
                ),
                (
                    "schedule",
                    "Set a message that comes to the board by itself: {\"add\":{\"when\":…,\"text\":…,\"to\":[…]}} on piped input, or remove with the same",
                ),
                (
                    "delete",
                    "Delete a room with the chats of its agents; the files in its folder stay",
                ),
            ],
        },
    );
    commands::register(
        setup,
        Command {
            name: "app",
            description: "Change the apps: app connect [<id>] reads {}, {\"key\":…} or {\"url\":…,\"title\":…} on piped input, app refresh | disconnect <id>, app set <id> reads what holds for its tools",
            run: apps::command,
            aliases: &[],
            options: &[
                ("connect", "Connect an app, or sign in to it again"),
                ("refresh", "Ask an app for its tools again"),
                ("disconnect", "Take an app out, with its sign-in"),
                (
                    "set",
                    "Set what holds for the tools of an app, and the agents that have it",
                ),
            ],
        },
    );
    commands::register(
        setup,
        Command {
            name: "library",
            description: "Add and remove packages: library check reads {\"source\":…}, a link to a folder on GitHub or a folder here, or {\"id\":…} on piped input, library news, library add <number> reads {\"hash\":…}, library remove <id>",
            run: library::command,
            aliases: &[],
            options: &[
                ("check", "Read a package and hold it for an hour, without installing it"),
                ("news", "Ask where the installed packages came from for newer ones"),
                ("add", "Install a package that is held, as it was shown"),
                (
                    "remove",
                    "Remove an installed package; what was changed in it is kept beside",
                ),
            ],
        },
    );
    commands::register(
        setup,
        Command {
            name: "skill",
            description: "Change a skill of your own: skill save [<name>], which reads {\"title\":…,\"says\":…,\"text\":…} on piped input, or skill delete <name>",
            run: library::skill,
            aliases: &[],
            options: &[
                ("save", "Save a form as a new skill, or as the skill <name>"),
                ("delete", "Delete a skill; a copy is kept beside"),
            ],
        },
    );
    commands::register(
        setup,
        Command {
            name: "key",
            description: "Keep the key of a provider, read from piped input: key set <provider>",
            run: key_command,
            aliases: &[],
            options: &[("set", "Keep a key")],
        },
    );
    commands::register(
        setup,
        Command {
            name: "account",
            description: "Sign in to a provider that takes no key, or out of it: account connect | disconnect <provider>",
            run: account::command,
            aliases: &[],
            options: &[
                ("connect", "Print the page to sign in at, and wait until that is done"),
                ("disconnect", "Forget the sign-in"),
            ],
        },
    );
    Ok(())
}

fn wrong(why: &str) -> Error {
    Error::Runtime(format!("{why}. {USAGE}"))
}

fn query_command(app: &App, args: String) -> LocalBoxFuture<'_, Result<()>> {
    Box::pin(async move {
        let words: Vec<&str> = args.split_whitespace().collect();
        let answer = match words.as_slice() {
            ["steer"] if !input_taken(app) && !app.stdin().is_tty() => return steer::propose(app).await,
            ["follow-up"] if !input_taken(app) && !app.stdin().is_tty() => return follow_up::propose(app).await,
            ["title"] if !input_taken(app) && !app.stdin().is_tty() => return title::propose(app).await,
            ["draft-agent"] => return draft::propose(app).await,
            ["agents"] => Query::Agents(agents::all(app)),
            ["agent", id] => Query::Agent(Box::new(agents::detail(app, id)?)),
            ["skills"] => Query::Skills(agents::skills(app)),
            // the name of a folder that the user made may have spaces
            ["skill", _, ..] => {
                let (_, name) = commands::word(args.trim());
                Query::Skill(Box::new(waja_ext::skills::detail(app, name.trim())?))
            }
            ["library"] => Query::Library(waja_ext::library::listed(app)?),
            ["schedules"] => Query::Schedules(schedules::all(app)),
            ["rooms"] => Query::Rooms(rooms::all(app)),
            ["room", id] => rooms::detail(app, id, u64::MAX)?,
            ["room", id, before] => match before.strip_prefix("before=").map(str::parse) {
                Some(Ok(before)) => rooms::detail(app, id, before)?,
                _ => return Err(wrong("After the id of a room comes before=<number of a line>")),
            },
            ["apps"] => Query::Apps(waja_ext::apps::all(app)?),
            ["app", id] => Query::App(Box::new(waja_ext::apps::detail(app, id)?)),
            ["chats"] => Query::Chats(chats(app)),
            ["chat", id] => Query::Chat(transcript(app, id, usize::MAX)?),
            ["chat", id, until] => match until.strip_prefix("until=").map(str::parse) {
                Some(Ok(until)) => Query::Chat(transcript(app, id, until)?),
                _ => return Err(wrong("After the id of a chat comes until=<number of messages>")),
            },
            ["context", id] => context(app, id, None)?,
            ["context", id, place] => match place.parse() {
                Ok(place) => context(app, id, Some(place))?,
                Err(_) => return Err(wrong("The place of a piece is a number")),
            },
            ["context"] => return Err(wrong("query context needs the id of a chat")),
            ["models"] => Query::Models(models(app).await?, llm::model_windows(app)),
            ["providers"] => Query::Providers(providers(app)?),
            ["quota"] => Query::Quota(quota::all(app).await?),
            ["permissions"] => Query::Permissions(permissions(app)),
            // what a front end sends with each chat has spaces in it
            ["permissions", _, ..] => {
                let (_, sent) = commands::word(args.trim());
                let sent = serde_json::from_str(sent.trim()).ok().filter(Value::is_object);
                let sent = sent.ok_or_else(|| wrong("query permissions takes the settings of a front end as JSON"))?;
                gate::configure(app, Permissions::read(&sent));
                Query::Permissions(permissions(app))
            }
            ["setup"] => Query::Setup(setup_of(app)?),
            ["folder"] => Query::Folder(folder(app)),
            ["chat"] => return Err(wrong("query chat needs the id of a chat")),
            ["agent"] => return Err(wrong("query agent needs the id of an agent")),
            ["app"] => return Err(wrong("query app needs the id of an app")),
            ["room"] => return Err(wrong("query room needs the id of a room")),
            ["skill"] => return Err(wrong("query skill needs the name of a skill")),
            [
                question @ ("chats" | "models" | "providers" | "quota" | "setup" | "folder" | "agents" | "skills"
                | "schedules" | "rooms" | "apps" | "library"),
                ..,
            ] => {
                return Err(wrong(&format!("query {question} takes nothing more")));
            }
            [] => return Err(wrong("query needs a question")),
            [question, ..] => return Err(wrong(&format!("Unknown question {question}"))),
        };
        ui::write(app, &encode_query(&answer)) // once it is whole
    })
}

/// The rules that hold in this folder. The file for those of the user is always among them, so that a front end can
/// tell where they are written.
fn permissions(app: &App) -> Vec<RuleFile> {
    let sources = gate::sources(app);
    let own = paths::global(app).join("config.json");
    let own = gate::Source::empty(gate::Kind::Own, own);
    let is_known = sources.iter().any(|source| source.file == own.file);
    let at = sources
        .iter()
        .rposition(|source| matches!(source.kind, gate::Kind::App | gate::Kind::Own | gate::Kind::Parent))
        .map_or(0, |last| last + 1);
    let (first, others) = sources.split_at(at);
    let files = first.iter().chain((!is_known).then_some(&own)).chain(others);
    let files = files.filter(|source| source.file.is_some() || source.says_something());
    let files = files.map(|source| RuleFile {
        file: source.file.is_some().then(|| source.name(app)),
        kind: match source.kind {
            gate::Kind::App => RuleKind::App,
            gate::Kind::Own => RuleKind::Own,
            gate::Kind::Project => RuleKind::Project,
            gate::Kind::Claude => RuleKind::Claude,
            gate::Kind::Managed => RuleKind::Managed,
            gate::Kind::Parent => RuleKind::Parent,
        },
        grants: source.grants,
        rules: source.rules.clone(),
        skipped: source
            .skipped
            .iter()
            .map(|(rule, why)| SkippedRule {
                rule: rule.clone(),
                why: why.clone(),
            })
            .collect(),
        broken: source.broken.clone(),
    });
    files.collect()
}

fn chat_command(app: &App, args: String) -> LocalBoxFuture<'_, Result<()>> {
    Box::pin(async move {
        let (verb, rest) = commands::word(&args);
        let (id, name) = commands::word(rest);
        match (verb, id, name) {
            ("rename" | "move" | "release" | "schedule" | "delete", "", _) => {
                return Err(Error::Runtime(CHAT_USAGE.into()));
            }
            ("rename", id, name) => rename(app, id, name).await?,
            ("move", id, "") => move_chat(app, id)?,
            ("release", id, "") => agents::release(app, id)?,
            ("schedule", id, "") => schedules::change(app, id, &agents::given(app).await?)?,
            ("delete", id, "") => delete(app, id)?,
            _ => return Err(Error::Runtime(CHAT_USAGE.into())),
        }
        ui::write(app, &encode_query(&Query::Ok {}))
    })
}

fn key_command(app: &App, args: String) -> LocalBoxFuture<'_, Result<()>> {
    Box::pin(async move {
        // no word is repeated in an error: one of them may be the key
        let ["set", provider] = args.split_whitespace().collect::<Vec<_>>()[..] else {
            return Err(Error::Runtime(KEY_USAGE.into()));
        };
        set_key(app, provider).await?;
        ui::write(app, &encode_query(&Query::Ok {}))
    })
}

/// Whether the input carries something else than a line for one command: the messages of a front
/// end, or what the user says in a session.
fn input_taken(app: &App) -> bool {
    front::serving(app) || chat::running(app)
}

// ---- chats ----

fn text(meta: &Settings, key: &str) -> String {
    meta.get(key).and_then(Value::as_str).unwrap_or_default().to_string()
}

/// What a chat is called: its title, else the first line of its last input, as the list of chats
/// of the terminal shows it: white space collapsed.
fn title(meta: &Settings, last: &str) -> String {
    let title = text(meta, "title");
    if title.is_empty() {
        let line = last.lines().find(|line| !line.trim().is_empty()).unwrap_or_default();
        let line = line.split_whitespace().collect::<Vec<_>>().join(" ");
        line.chars().take(TITLE).collect()
    } else {
        title
    }
}

/// The saved chats, the latest first. One that cannot be read is left out, as `chat::chats` does.
fn chats(app: &App) -> Vec<ChatItem> {
    let kept = Kept::read(app.home());
    let saved = chat::chats(app).into_iter();
    let saved: Vec<_> = saved
        .filter_map(|listed| Some((chat::stored(app, &listed.id).ok()?, listed)))
        .collect();
    let mut threads = crate::rooms::files::by_chat(saved.iter().map(|(meta, _)| meta));
    saved
        .into_iter()
        .filter(|(meta, _)| agents::listed(meta))
        .map(|(meta, listed)| {
            // a lock that cannot be looked at is not free
            let holder = session::holder(app, &listed.id).unwrap_or(Some(session::Holder::Terminal));
            ChatItem {
                title: title(&meta, &listed.last),
                cwd: text(&meta, "cwd"),
                updated: listed.updated,
                open: holder.is_some(),
                agent: meta.get("agent").and_then(Value::as_str).map(str::to_string),
                mode: kept.mode(&listed.id).map(|mode| mode.code().to_string()),
                holder: holder.map(|holder| {
                    let name = match holder {
                        session::Holder::Terminal => "terminal",
                        session::Holder::Keeper => "keeper",
                    };
                    name.to_string()
                }),
                threads: threads.remove(&listed.id).unwrap_or_default(),
                id: listed.id,
            }
        })
        .collect()
}

/// What a chat said in its first `until` messages.
fn transcript(app: &App, id: &str, until: usize) -> Result<Transcript> {
    let meta = chat::stored(app, id)?;
    let last = chat::chats(app)
        .into_iter()
        .find(|listed| listed.id == id)
        .map(|listed| listed.last)
        .unwrap_or_default();
    let file = chat::folder(app, id)?.join("messages.jsonl");
    let (all, _) = agent::stored(&file, id)?;
    let request = Stored::read(&file, &all);
    Ok(Transcript {
        id: id.to_string(),
        title: title(&meta, &last),
        cwd: text(&meta, "cwd"),
        limit: Kept::read(app.home()).limit(id),
        items: items(app, &file, &all, meta.get("work_times"), until, threads_of(app, id))?,
        undone: tools::undone(app, id),
        context: request.map_or_else(Vec::new, |request| sent::shares(&request.sent(app.home()).parts())),
    })
}

/// The threads that began from a chat, in the order in which they did.
fn threads_of(app: &App, id: &str) -> Vec<ThreadItem> {
    let metas: Vec<Settings> = chat::folders(app)
        .iter()
        .filter_map(|id| chat::stored(app, id).ok())
        .collect();
    let mut threads = crate::rooms::files::by_chat(metas.iter());
    threads.remove(id).unwrap_or_default()
}

/// What the last request of a chat held: its pieces, or the text of the one at a place.
fn context(app: &App, id: &str, place: Option<usize>) -> Result<Query> {
    chat::stored(app, id)?;
    let file = chat::folder(app, id)?.join("messages.jsonl");
    let (all, _) = agent::stored(&file, id)?;
    let request = Stored::read(&file, &all);
    let request = request.as_ref().map(|request| request.sent(app.home()));
    let parts = request.map_or_else(Vec::new, |request| request.parts());
    match place {
        None => Ok(Query::Context(
            id.to_string(),
            parts.into_iter().map(|part| part.piece).collect(),
        )),
        Some(place) => sent::text(&parts, place)
            .map(Query::Piece)
            .ok_or_else(|| Error::Runtime(format!("The last request of chat {id} has no piece {place}"))),
    }
}

fn role(message: &Settings) -> &str {
    message.get("role").and_then(Value::as_str).unwrap_or_default()
}

/// What a chat said, read without its lock. A result stands with the call of the reply directly
/// before it: ids repeat in a chat, and in a reply. Only what the first `until` messages said is told,
/// though what is kept beside the messages is looked up with all of them. A thread stands behind the message
/// that it began from.
fn items(
    app: &App,
    file: &Path,
    all: &[Settings],
    times: Option<&Value>,
    until: usize,
    threads: Vec<ThreadItem>,
) -> Result<Vec<Item>> {
    let mut threads = threads.into_iter().peekable();
    let mut recorded = agent::recorded(file, all);
    let mut marks = agent::compaction::markers(file, all).into_iter().peekable();
    let mut teams = Teams::read(app, file, all);
    let mut found = Vec::new();
    let all = &all[..until.min(all.len())];
    let mut at = 0;
    while at < all.len() {
        let message = &all[at];
        at += 1;
        match role(message) {
            "user" => {
                let content = message.get("content").unwrap_or(&Value::Null);
                if let Some(heard) = crate::rooms::told::heard(content) {
                    found.push(heard);
                } else if let Some(text) = typed(content) {
                    found.push(Item::User { text });
                    teams.message(at - 1, message, &mut found);
                }
            }
            "assistant" => {
                teams.reply(at - 1);
                if let Some(text) = thoughts::text(message) {
                    found.push(Item::Thought {
                        text: text.to_string(),
                        took: thoughts::took(times, at, text),
                    });
                }
                let said = message.get("content").and_then(Value::as_str).unwrap_or_default();
                if !said.is_empty() {
                    let stats = times
                        .and_then(|t| t.get(at.to_string()))
                        .filter(|t| t["answer"] == waja_util::hash::sha256_hex(said.as_bytes()));
                    let worked_ms = stats.and_then(|t| t["ms"].as_u64());
                    let samples = stats
                        .map(|t| waja_protocol::Sample::history(&t["samples"]))
                        .unwrap_or_default();
                    found.push(Item::Assistant {
                        text: said.to_string(),
                        worked_ms,
                        samples,
                    });
                }
                if let Some(text) = crate::turns::progress(message) {
                    found.push(Item::Assistant {
                        text,
                        worked_ms: None,
                        samples: vec![],
                    });
                }
                // the results behind it, each given to one call
                let mut results = Vec::new();
                while let Some(result) = all.get(at).filter(|next| role(next) == "tool") {
                    let call = result.get("tool_call_id").and_then(Value::as_str).unwrap_or_default();
                    let output = result.get("content").and_then(Value::as_str).unwrap_or_default();
                    let ended = std::mem::replace(&mut recorded[at], StepState::Unknown.into());
                    results.push((call, (output, ended)));
                    at += 1;
                }
                let calls = message.get("tool_calls").and_then(Value::as_array);
                for call in calls.into_iter().flatten() {
                    let wanted = call["id"].as_str().unwrap_or_default();
                    let (output, ended) = match results.iter().position(|(have, _)| *have == wanted) {
                        Some(found) => results.remove(found).1,
                        None => ("", StepState::Unknown.into()),
                    };
                    found.push(step(app, call, output, ended));
                    teams.call(&call["function"], output, &mut found);
                }
                teams.calls_end(&mut found);
            }
            _ => {} // the system prompt is not shown
        }
        while let Some((_, manual)) = marks.next_if(|&(n, _)| n == at) {
            found.push(if manual {
                let samples = times
                    .and_then(|t| t.get(at.to_string()))
                    .map(|t| waja_protocol::Sample::history(&t["manual_summary"]))
                    .unwrap_or_default();
                Item::ManualCompacted { samples }
            } else {
                Item::Compacted
            });
        }
        while let Some(thread) = threads.next_if(|thread| thread.seq <= at as u64) {
            found.push(Item::Thread(thread));
        }
    }
    found.extend(threads.map(Item::Thread)); // none is lost with a message that is not told
    Ok(found)
}

/// A call as a step, as it was shown when it ran.
fn step(app: &App, call: &Value, output: &str, ended: agent::Recorded) -> Item {
    let name = call["function"]["name"].as_str().unwrap_or_default();
    // a call whose arguments are no object ran as a step called by the name of the tool
    let args = match call["function"]["arguments"]
        .as_str()
        .map(serde_json::from_str::<Value>)
    {
        Some(Ok(Value::Object(args))) => Some(args),
        _ => None,
    };
    let shown = args.as_ref().and_then(|args| tools::title(app, name, args).ok());
    let shown = shown.unwrap_or_else(|| name.to_string());
    let mut text = tools::flat(&shown);
    if text.is_empty() {
        text = if name.is_empty() { "?" } else { name }.to_string();
    }
    Item::Step {
        state: ended.state,
        tool: name.to_string(),
        text,
        output: output.to_string(),
        calls: ended.calls,
        diff: ended.diff,
        turn: ended.turn,
        about: args.as_ref().and_then(|args| tools::about(name, args)),
        plan: args.as_ref().and_then(|args| tools::plan(name, args)),
    }
}

/// What the user typed in a message of the user, or `None` for what Waja put in as the user: the
/// result of a background session, and what was attached (a command of the user's, a section of
/// the system prompt that changed, what the leader of a team is told when a turn goes on). What an
/// extension put beside the text is not shown.
fn typed(content: &Value) -> Option<String> {
    let said = match content {
        Value::String(said) => said.as_str(),
        Value::Array(parts) => {
            let first = parts.first().filter(|part| part["type"] == "text")?;
            let said = first["text"].as_str()?;
            let forms = [agent::RAN, agent::CHANGED, agent::GONE];
            if said.starts_with(swarm::LEADS) || forms.iter().any(|form| told(said, form, |_| true)) {
                return None;
            }
            said
        }
        _ => return None,
    };
    (!said.is_empty()
        && !told(said, background::FINISHED, |number| {
            let digits = number.strip_prefix('-').unwrap_or(number);
            !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit())
        }))
    .then(|| said.to_string())
}

/// Whether a text is written as `form` is, whose one `{name}` is what `name` accepts, and goes on to
/// the words behind it: the form Waja writes, not a text that only starts like it.
fn told(said: &str, form: &str, name: impl Fn(&str) -> bool) -> bool {
    let (head, rest) = form.split_once('{').unwrap_or((form, ""));
    let tail = rest.split_once('}').map_or("", |(_, tail)| tail);
    let Some(rest) = said.strip_prefix(head) else {
        return false;
    };
    rest.find(tail).is_some_and(|at| name(&rest[..at]))
}

// ---- providers, models, setup ----

/// Whether the provider has the key it needs.
fn key_state(app: &App, provider: &llm::Provider) -> Result<KeyState> {
    Ok(if provider.key.is_empty() && !provider.sign_in {
        KeyState::NotNeeded
    } else if llm::auth(app, provider)?.is_empty() {
        KeyState::Missing
    } else {
        KeyState::Set
    })
}

/// The providers, those placed first ahead of the others and those placed last behind them.
fn providers(app: &App) -> Result<Vec<ProviderItem>> {
    let mut all: Vec<llm::Provider> = llm::providers(app)?.into_values().collect();
    all.sort_by_key(|provider| match provider.placement.as_deref() {
        Some("first") => 0,
        Some("last") => 2,
        _ => 1,
    });
    all.iter()
        .map(|provider| {
            Ok(ProviderItem {
                name: provider.name.clone(),
                title: provider.title.clone(),
                description: provider.description.clone(),
                url: llm::Secrets::of(app, provider)?.address(),
                key: key_state(app, provider)?,
                ask_url: provider.ask.iter().any(|field| field == "url"),
                sign_in: provider.sign_in,
            })
        })
        .collect()
}

fn setup_of(app: &App) -> Result<waja_protocol::Setup> {
    let provider = model::chosen(app)?;
    let (url, key) = match &provider {
        Some(provider) => (llm::Secrets::of(app, provider)?.address(), key_state(app, provider)?),
        None => (String::new(), KeyState::NotNeeded),
    };
    let model = model::configured(app, "model")?;
    // a message can go out: a model of a provider with an address, an API that is there, and a key
    let ready = provider
        .as_ref()
        .is_some_and(|provider| !provider.url.is_empty() && llm::api_known(app, &provider.api));
    Ok(waja_protocol::Setup {
        ready: ready && !model.is_empty() && key != KeyState::Missing,
        provider: model::configured(app, "provider")?,
        model,
        url,
        key,
    })
}

/// What the provider offers: the one question that goes to the network.
async fn models(app: &App) -> Result<Vec<String>> {
    let provider = model::provider(app)?;
    match llm::models(app, &provider).await {
        Ok(ids) => Ok(model::sorted(ids)),
        Err(error @ (Error::Exit(_) | Error::Interrupted { .. })) => Err(error),
        Err(error) => Err(Error::Runtime(error.to_string())),
    }
}

// ---- folders ----

fn folder(app: &App) -> Vec<FolderItem> {
    paths::projects(app, None)
        .into_iter()
        .map(|project| FolderItem {
            trust: paths::trust(app, &project),
            path: project.display().to_string(),
        })
        .collect()
}

// ---- what changes something ----

/// Gives a chat a name: the one behind its id, else a line of the input. The time of the chat and
/// its place in the list stay. The name of the chat that is open here counts at once, and is
/// written with its first save when it is not saved yet.
async fn rename(app: &App, id: &str, name: &str) -> Result<()> {
    let open = chat::open_id(app).as_deref() == Some(id);
    if !open {
        chat::stored(app, id)?; // an error ahead of asking for a name
    }
    let given = if !name.is_empty() {
        name.to_string()
    } else if input_taken(app) || app.stdin().is_tty() {
        return Err(Error::Runtime("Give the name behind the id".into()));
    } else {
        ui::read_line(app).await?.unwrap_or_default()
    };
    let name = checked(&given)?;
    if open {
        let before = chat::meta(app).get("title").cloned();
        return chat::update(app, "title", Some(name.into())).inspect_err(|_| {
            let _ = chat::update(app, "title", before); // the next save would write the name
        });
    }
    let _lock = session::lock(app, id)?;
    let mut meta = chat::stored(app, id)?; // as it is now that nobody else changes it
    meta.insert("title".into(), name.into());
    chat::write_meta(app, &meta)
}

/// The name as it is kept. It is printed in terminals, so nothing in it may control one.
fn checked(name: &str) -> Result<&str> {
    let name = name.trim();
    let why = if name.is_empty() {
        "A chat needs a name".to_string()
    } else if name.contains(char::is_control) {
        "The name of a chat has no control character, such as a line feed".to_string()
    } else if name.chars().count() > NAME {
        format!("The name of a chat has at most {NAME} characters")
    } else {
        return Ok(name);
    };
    Err(Error::Runtime(why))
}

/// Only change the working folder for subsequent turns. Keep the transcript and
/// its timestamp intact, and never write behind a running session's back.
fn move_chat(app: &App, id: &str) -> Result<()> {
    if chat::open_id(app).as_deref() == Some(id) {
        return Err(Error::Runtime(format!("The chat {id} is open here")));
    }
    chat::stored(app, id)?;
    let _lock = session::lock(app, id)?;
    let mut meta = chat::stored(app, id)?;
    chat::alone(id, &meta)?;
    meta.insert("cwd".into(), app.cwd().to_string_lossy().into_owned().into());
    chat::write_meta(app, &meta)
}

/// Deletes a chat with all its folder holds, and nothing that a link in it leads to. Its lock file
/// stays, as that of every chat: whoever waits for the lock then finds no chat.
fn delete(app: &App, id: &str) -> Result<()> {
    if chat::open_id(app).as_deref() == Some(id) {
        return Err(Error::Runtime(format!("The chat {id} is open here")));
    }
    chat::stored(app, id)?; // no lock file for what is no chat
    let _lock = session::lock(app, id)?;
    chat::stored(app, id)?; // it may be gone by now
    // its threads go with it: nothing else leads to them
    let threads = threads_of(app, id);
    let locks: Result<Vec<_>> = threads.iter().map(|thread| session::lock(app, &thread.chat)).collect();
    let _locks = locks.map_err(|_| Error::Runtime(format!("A thread of the chat {id} is open")))?;
    let mut left: Vec<String> = Vec::new();
    for thread in &threads {
        left.extend(chat::discard(app, &thread.chat)?);
    }
    left.extend(chat::discard(app, id)?);
    match (!left.is_empty()).then(|| left.join(", and ")) {
        None => Ok(()),
        Some(left) => Err(Error::Runtime(format!("The chat {id} is deleted, but {left}"))),
    }
}

/// Keeps the key of a provider, a line of the input, in the variable that the config names for it.
/// The key is in no error. A program that starts later takes it from the `.env` file, unless the
/// variable is set in its environment already, or in the `.env` of a closer root: that one wins.
async fn set_key(app: &App, provider: &str) -> Result<()> {
    if input_taken(app) {
        return Err(Error::Runtime(
            "A key is set by a program of its own, not in a session".into(),
        ));
    }
    let providers = llm::providers(app)?;
    let Some(provider) = providers.get(provider) else {
        return Err(Error::Lookup("Unknown provider. `query providers` lists them".into()));
    };
    if provider.key.is_empty() {
        return Err(Error::Runtime(format!("{} needs no key", provider.name)));
    }
    let Some(variable) = provider.key.strip_prefix('$').filter(|name| is_variable(name)) else {
        return Err(Error::Runtime(format!(
            "The config of {} names no variable for its key, such as $NAME",
            provider.name
        )));
    };
    if app.stdin().is_tty() {
        return Err(Error::Runtime("Give the key on piped input".into())); // a terminal would show it
    }
    let key = ui::read_line(app).await?.unwrap_or_default(); // past the hooks of `ui::READ`
    // bytes that are not UTF-8 arrive as the replacement character
    let odd = |c: char| c.is_whitespace() || c.is_control() || c == char::REPLACEMENT_CHARACTER;
    let why = if key.is_empty() {
        "The key is empty"
    } else if key.len() > KEY {
        "The key is too long"
    } else if key.contains(odd) {
        "A key has no blanks, control characters or broken bytes"
    } else {
        return config::set_env(app, variable, &key);
    };
    Err(Error::Runtime(why.into()))
}

/// Whether a shell takes `name` for the name of a variable.
fn is_variable(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}
