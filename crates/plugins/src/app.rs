//! The commands a front end runs as short processes, beside the long ones that each hold a chat.
//! `query` prints what the front end shows as one line of JSON ([`waja_protocol::Query`]). It only
//! reads: it makes no chat, writes no file, holds no chat and asks nothing.

use std::fs;

use futures_util::future::LocalBoxFuture;
use serde_json::Value;
use waja_core::commands::{self, Command};
use waja_core::config::{self, Settings};
use waja_core::hooks::{Plugin, Setup};
use waja_core::{App, paths, ui};
use waja_ext::{agent, background, chat, llm, model, session, tools};
use waja_protocol::{ChatItem, FolderItem, Item, KeyState, ProviderItem, Query, Transcript, encode_query};
use waja_util::{Error, Result};

pub const PLUGIN: Plugin = Plugin { id: "waja/app", setup };

const USAGE: &str = "It is query chats | chat <id> | models | providers | setup | folder";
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
        Ok(Value::Object(meta)) if meta.get("id").and_then(Value::as_str) == Some(id) => Ok(meta),
        _ => Err(Error::Runtime(format!("Invalid chat {id}"))),
    }
}

fn text(meta: &Settings, key: &str) -> String {
    meta.get(key).and_then(Value::as_str).unwrap_or_default().to_string()
}

/// What a chat is called: its title, else the first line of its last input, as the list of chats
/// of the terminal shows it: white space collapsed.
fn title(meta: &Settings, last: &str) -> String {
    let title = text(meta, "title");
    if title.is_empty() {
        let line = last.lines().find(|line| !line.trim().is_empty()).unwrap_or_default();
        line.split_whitespace().collect::<Vec<_>>().join(" ")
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
                open: session::held(app, &listed.id).unwrap_or(true), // a lock that cannot be looked at is not free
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

fn role(message: &Settings) -> &str {
    message.get("role").and_then(Value::as_str).unwrap_or_default()
}

/// What a chat said, read without its lock. A result stands with the call of the reply directly
/// before it: ids repeat in a chat, and in a reply.
fn items(app: &App, id: &str) -> Result<Vec<Item>> {
    let file = chat::folder(app, id)?.join("messages.jsonl");
    let (all, _) = agent::stored(&file, id)?;
    let mut found = Vec::new();
    let mut at = 0;
    while at < all.len() {
        let message = &all[at];
        at += 1;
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
                // the results behind it, each given to one call
                let mut results: Vec<(&str, &str)> = Vec::new();
                while let Some(result) = all.get(at).filter(|next| role(next) == "tool") {
                    let call = result.get("tool_call_id").and_then(Value::as_str).unwrap_or_default();
                    let output = result.get("content").and_then(Value::as_str).unwrap_or_default();
                    results.push((call, output));
                    at += 1;
                }
                let calls = message.get("tool_calls").and_then(Value::as_array);
                for call in calls.into_iter().flatten() {
                    let wanted = call["id"].as_str().unwrap_or_default();
                    let output = match results.iter().position(|(have, _)| *have == wanted) {
                        Some(found) => results.remove(found).1,
                        None => "",
                    };
                    found.push(step(app, call, output));
                }
            }
            _ => {} // the system prompt is not shown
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
            if [agent::RAN, agent::CHANGED, agent::GONE]
                .iter()
                .any(|form| told(said, form))
            {
                return None;
            }
            said
        }
        _ => return None,
    };
    (!said.is_empty() && !told(said, background::FINISHED)).then(|| said.to_string())
}

/// Whether a text begins as `form` does, whose one `{name}` is anything, and goes on to the words
/// behind the name: the form Waja writes, not a text that only starts like it.
fn told(said: &str, form: &str) -> bool {
    let (head, rest) = form.split_once('{').unwrap_or((form, ""));
    let tail = rest.split_once('}').map_or("", |(_, tail)| tail);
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
        found.retain(|secret| !secret.is_empty());
        found.sort_by_key(|secret| std::cmp::Reverse(secret.len())); // `Bearer k` before `k`
        found.dedup();
        Ok(Secrets(found))
    }

    /// The secrets that are long enough to be looked for inside a text.
    fn long(&self) -> impl Iterator<Item = &String> {
        self.0.iter().filter(|secret| secret.len() >= SHORTEST_SECRET)
    }

    /// A text of a provider's error without the secrets. It may be cut where a key stood, so what
    /// ends in the beginning of a secret is cut off too.
    fn hide(&self, text: &str) -> String {
        let mut text = self
            .long()
            .fold(text.to_string(), |text, secret| text.replace(secret, "[hidden]"));
        let cut = self
            .long()
            .flat_map(|secret| {
                secret
                    .char_indices()
                    .skip(1)
                    .map(|(end, _)| &secret[..end])
                    .filter(|start| text.ends_with(start))
                    .map(str::len)
                    .max()
            })
            .max();
        if let Some(cut) = cut {
            text.truncate(text.len() - cut);
            text.push_str("[hidden]");
        }
        text
    }

    /// An address as it is shown: scheme, host, port and path. No user and password, query or
    /// fragment. A segment of the path that is a secret, as it stands or percent-decoded, is hidden.
    fn address(&self, url: &str) -> String {
        let (scheme, rest) = match url.split_once("://") {
            Some((scheme, rest)) => (format!("{scheme}://"), rest),
            None => (String::new(), url),
        };
        let rest = rest.split(['?', '#']).next().unwrap_or_default();
        let (authority, path) = rest.find('/').map_or((rest, ""), |at| rest.split_at(at));
        let host = authority.rsplit_once('@').map_or(authority, |(_, host)| host);
        let path: Vec<String> = path
            .split('/')
            .map(|segment| {
                let secret = !segment.is_empty()
                    && self
                        .0
                        .iter()
                        .any(|secret| secret == segment || *secret == decoded(segment));
                if secret {
                    "[hidden]".to_string()
                } else {
                    segment.to_string()
                }
            })
            .collect();
        format!("{scheme}{host}{}", path.join("/"))
    }
}

/// A text with its `%XX` escapes read.
fn decoded(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let hex = bytes
            .get(at + 1..at + 3)
            .and_then(|pair| std::str::from_utf8(pair).ok());
        match (bytes[at], hex.and_then(|pair| u8::from_str_radix(pair, 16).ok())) {
            (b'%', Some(byte)) => {
                out.push(byte);
                at += 3;
            }
            (byte, _) => {
                out.push(byte);
                at += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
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
                url: Secrets::of(app, provider)?.address(&provider.url),
                key: key_state(app, provider)?,
                ask_url: provider.ask.iter().any(|field| field == "url"),
            })
        })
        .collect()
}

fn setup_of(app: &App) -> Result<waja_protocol::Setup> {
    let provider = model::chosen(app)?;
    let (url, key) = match &provider {
        Some(provider) => (
            Secrets::of(app, provider)?.address(&provider.url),
            key_state(app, provider)?,
        ),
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
        Err(error) => {
            // what the provider answered may repeat the key it was sent; the address is told as
            // everywhere, not as the error of the request has it
            let secrets = Secrets::of(app, &provider)?;
            let said = error.to_string();
            let said = match llm::shown_url(&provider.url) {
                url if url.is_empty() => said,
                url => said.replace(&url, &secrets.address(&provider.url)),
            };
            Err(Error::Runtime(secrets.hide(&said)))
        }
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
