//! The commands a front end runs as short processes, beside the long ones that each hold a chat.
//! `query` prints what the front end shows as one line of JSON ([`waja_protocol::Query`]). It only
//! reads: it makes no chat, writes no file, holds no chat and asks nothing.

use std::collections::HashMap;
use std::fs;

use futures_util::future::LocalBoxFuture;
use serde_json::Value;
use waja_core::commands::{self, Command};
use waja_core::config::{self, Settings};
use waja_core::hooks::{Plugin, Setup};
use waja_core::{App, paths, ui};
use waja_ext::{agent, chat, llm, session, tools};
use waja_protocol::{ChatItem, FolderItem, Item, KeyState, ProviderItem, Query, Transcript, encode_query};
use waja_util::{Error, Result};

pub const PLUGIN: Plugin = Plugin { id: "waja/app", setup };

const USAGE: &str = "It is query chats | chat <id> | models | providers | setup | folder";
/// What the command of a user that Waja tells the model of begins with: see `agent::note`.
const RAN: &str = "The user ran `";
/// What a background session that ended is told as: see `background::ended`.
const BACKGROUND: &str = "[system] ";
/// A secret shorter than this is no key; hiding it would only mangle the text it stands in.
const SHORTEST_SECRET: usize = 4;

fn setup(setup: &mut Setup) -> Result<()> {
    commands::register(
        setup,
        Command {
            name: "query",
            description: "Print what a front end shows as one line of JSON: query chats | chat <id> | models | providers | setup | folder",
            run: query_command,
            aliases: &[],
            options: &[
                ("chats", "The saved chats"),
                ("chat", "What one chat said: chat <id>"),
                ("models", "The models the provider offers"),
                ("providers", "The providers to choose from"),
                ("setup", "Whether a message can be sent"),
                ("folder", "The project folders and their trust"),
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
            ["chats"] => Query::Chats(chats(app)),
            ["chat", id] => Query::Chat(transcript(app, id)?),
            ["models"] => Query::Models(models(app).await?),
            ["providers"] => Query::Providers(providers(app)?),
            ["setup"] => Query::Setup(setup_of(app)?),
            ["folder"] => Query::Folder(folder(app)),
            ["chat"] => return Err(wrong("query chat needs the id of a chat")),
            [question @ ("chats" | "models" | "providers" | "setup" | "folder"), ..] => {
                return Err(wrong(&format!("query {question} takes nothing more")));
            }
            [] => return Err(wrong("query needs a question")),
            [question, ..] => return Err(wrong(&format!("Unknown question {question}"))),
        };
        ui::write(app, &encode_query(&answer)) // once it is whole
    })
}

// ---- chats ----

/// The `meta.json` of a saved chat.
fn meta(app: &App, id: &str) -> Result<Settings> {
    let file = chat::folder(app, id)?.join("meta.json");
    if !file.is_file() {
        return Err(Error::Lookup(format!("No chat with the id '{id}'")));
    }
    match serde_json::from_str(&fs::read_to_string(file)?) {
        Ok(Value::Object(meta)) => Ok(meta),
        _ => Err(Error::Runtime(format!("Invalid chat {id}"))),
    }
}

fn text(meta: &Settings, key: &str) -> String {
    meta.get(key).and_then(Value::as_str).unwrap_or_default().to_string()
}

/// What a chat is called: its title, else its last input as one line.
fn title(meta: &Settings, last: &str) -> String {
    let title = text(meta, "title");
    if title.is_empty() {
        last.split_whitespace().collect::<Vec<_>>().join(" ")
    } else {
        title
    }
}

/// The saved chats, the latest first. One that cannot be read is left out, as `chat::chats` does.
fn chats(app: &App) -> Vec<ChatItem> {
    chat::chats(app)
        .into_iter()
        .filter_map(|listed| {
            let meta = meta(app, &listed.id).ok()?;
            Some(ChatItem {
                title: title(&meta, &listed.last),
                cwd: text(&meta, "cwd"),
                updated: listed.updated,
                open: session::held(app, &listed.id).unwrap_or(false),
                id: listed.id,
            })
        })
        .collect()
}

fn transcript(app: &App, id: &str) -> Result<Transcript> {
    let meta = meta(app, id)?;
    let last = chat::chats(app)
        .into_iter()
        .find(|listed| listed.id == id)
        .map(|listed| listed.last)
        .unwrap_or_default();
    Ok(Transcript {
        id: id.to_string(),
        title: title(&meta, &last),
        cwd: text(&meta, "cwd"),
        items: items(app, id)?,
    })
}

/// The messages of a chat, read without its lock. A last line that is not whole, as the process
/// that writes it is not done, is left out.
fn messages(app: &App, id: &str) -> Result<Vec<Settings>> {
    let file = chat::folder(app, id)?.join("messages.jsonl");
    let bytes = match fs::read(&file) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()), // none yet
        Err(error) => return Err(error.into()),
    };
    let text = String::from_utf8_lossy(&bytes);
    let whole = text.is_empty() || text.ends_with('\n');
    let pieces: Vec<&str> = text.split('\n').filter(|piece| !piece.is_empty()).collect();
    let mut found = Vec::with_capacity(pieces.len());
    for (at, piece) in pieces.iter().enumerate() {
        match serde_json::from_str::<Value>(piece) {
            Ok(Value::Object(message)) if message.get("role").is_some_and(Value::is_string) => found.push(message),
            Err(_) if !whole && at + 1 == pieces.len() => {}
            _ => return Err(Error::Runtime(format!("Invalid messages for chat {id}"))),
        }
    }
    Ok(found)
}

fn role(message: &Settings) -> &str {
    message.get("role").and_then(Value::as_str).unwrap_or_default()
}

fn items(app: &App, id: &str) -> Result<Vec<Item>> {
    let all = messages(app, id)?;
    let mut results: HashMap<&str, &str> = HashMap::new();
    for message in all.iter().filter(|message| role(message) == "tool") {
        if let Some(call) = message.get("tool_call_id").and_then(Value::as_str) {
            let output = message.get("content").and_then(Value::as_str).unwrap_or_default();
            results.entry(call).or_insert(output);
        }
    }
    let mut found = Vec::new();
    for message in &all {
        match role(message) {
            "user" => {
                if let Some(text) = typed(message.get("content").unwrap_or(&Value::Null)) {
                    found.push(Item::User { text });
                }
            }
            "assistant" => {
                let said = message.get("content").and_then(Value::as_str).unwrap_or_default();
                if !said.is_empty() {
                    found.push(Item::Assistant { text: said.to_string() });
                }
                let calls = message.get("tool_calls").and_then(Value::as_array);
                for call in calls.into_iter().flatten() {
                    let output = call["id"].as_str().and_then(|call| results.get(call)).copied();
                    found.push(step(app, call, output.unwrap_or_default()));
                }
            }
            _ => {} // the system prompt is not shown; a result stands with its call
        }
    }
    Ok(found)
}

/// A call as a step, as it was shown when it ran.
fn step(app: &App, call: &Value, output: &str) -> Item {
    let name = call["function"]["name"].as_str().unwrap_or_default();
    // a call whose arguments are no object ran as a step called by the name of the tool
    let shown = match call["function"]["arguments"]
        .as_str()
        .map(serde_json::from_str::<Value>)
    {
        Some(Ok(Value::Object(args))) => tools::title(app, name, &args).unwrap_or_else(|_| name.to_string()),
        _ => name.to_string(),
    };
    let mut text = tools::flat(&shown);
    if text.is_empty() {
        text = if name.is_empty() { "?" } else { name }.to_string();
    }
    Item::Step {
        tool: name.to_string(),
        text,
        output: output.to_string(),
    }
}

/// What the user typed in a message of the user, or `None` for what Waja put in as the user: the
/// result of a background session, and what was attached (a command of the user's, a section of
/// the system prompt that changed). What an extension put beside the text is not shown.
fn typed(content: &Value) -> Option<String> {
    let said = match content {
        Value::String(said) => said.as_str(),
        Value::Array(parts) => {
            let first = parts.first().filter(|part| part["type"] == "text")?;
            let said = first["text"].as_str()?;
            if said.starts_with(RAN) || told(said, agent::CHANGED) || told(said, agent::GONE) {
                return None;
            }
            said
        }
        _ => return None,
    };
    (!said.is_empty() && !said.starts_with(BACKGROUND)).then(|| said.to_string())
}

/// Whether a text is the template of what the conversation is told of a section, with its name.
fn told(said: &str, template: &str) -> bool {
    let (head, tail) = template.split_once("{name}").unwrap_or((template, ""));
    said.strip_prefix(head).is_some_and(|rest| rest.contains(tail))
}

// ---- providers, models, setup ----

/// What must not be told: the key, and what goes out beside it.
struct Secrets(Vec<String>);

impl Secrets {
    fn of(app: &App, provider: &llm::Provider) -> Result<Secrets> {
        let mut found: Vec<String> = llm::auth(app, provider)?.into_values().collect();
        found.push(config::resolve(app, &provider.key));
        found.extend(provider.headers.values().map(|value| config::resolve(app, value)));
        found.retain(|secret| secret.len() >= SHORTEST_SECRET);
        found.sort_by_key(|secret| std::cmp::Reverse(secret.len())); // `Bearer k` before `k`
        found.dedup();
        Ok(Secrets(found))
    }

    fn hide(&self, text: &str) -> String {
        self.0
            .iter()
            .fold(text.to_string(), |text, secret| text.replace(secret, "[hidden]"))
    }

    /// An address as it is shown.
    fn url(&self, provider: &llm::Provider) -> String {
        self.hide(&llm::shown_url(&provider.url))
    }
}

/// Whether the provider has the key it needs.
fn key_state(app: &App, provider: &llm::Provider) -> Result<KeyState> {
    Ok(if provider.key.is_empty() {
        KeyState::NotNeeded
    } else if llm::auth(app, provider)?.is_empty() {
        KeyState::Missing
    } else {
        KeyState::Set
    })
}

/// The provider the config names.
fn chosen(app: &App) -> Result<(String, Option<llm::Provider>)> {
    let name = config::load(app)?
        .get("provider")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let found = llm::providers(app)?.remove(&name);
    Ok((name, found))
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
                url: Secrets::of(app, provider)?.url(provider),
                key: key_state(app, provider)?,
                ask_url: provider.ask.iter().any(|field| field == "url"),
            })
        })
        .collect()
}

fn setup_of(app: &App) -> Result<waja_protocol::Setup> {
    let (name, provider) = chosen(app)?;
    let model = config::load(app)?
        .get("model")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let (url, key) = match &provider {
        Some(provider) => (Secrets::of(app, provider)?.url(provider), key_state(app, provider)?),
        None => (String::new(), KeyState::NotNeeded),
    };
    Ok(waja_protocol::Setup {
        ready: provider.is_some() && !model.is_empty() && key != KeyState::Missing,
        provider: name,
        model,
        url,
        key,
    })
}

/// What the provider offers: the one question that goes to the network.
async fn models(app: &App) -> Result<Vec<String>> {
    let Some(provider) = chosen(app)?.1 else {
        return Err(Error::Runtime(
            "No provider is set. Choose one with: provider <name>".into(),
        ));
    };
    match llm::models(app, &provider).await {
        Ok(mut ids) => {
            ids.sort_by_key(|id| id.to_lowercase());
            Ok(ids)
        }
        Err(error @ (Error::Exit(_) | Error::Interrupted { .. })) => Err(error),
        // what the provider answered may repeat the key it was sent
        Err(error) => Err(Error::Runtime(Secrets::of(app, &provider)?.hide(&error.to_string()))),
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
