//! The commands a front end runs as short processes, beside the long ones that each hold a chat.
//! Each prints one line of JSON, a [`waja_protocol::Query`], and asks nothing. `query` prints what
//! the front end shows. It only reads: it makes no chat, writes no file and holds no chat. `chat`
//! and `key` change one thing and answer `ok` once it is on disk. An error changed nothing, but for
//! the one that says that a chat is deleted and that something of its folder could not be removed.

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

use crate::front;

pub const PLUGIN: Plugin = Plugin { id: "waja/app", setup };

const USAGE: &str = "It is query chats | chat <id> | models | providers | setup | folder";
const CHAT_USAGE: &str = "It is chat rename <id> [name], or chat delete <id>";
const KEY_USAGE: &str = "It is key set <provider>, with the key on piped input";
/// A secret shorter than this is not looked for in a text: it would mangle the words it stands in.
const SHORTEST_SECRET: usize = 8;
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
    commands::register(
        setup,
        Command {
            name: "chat",
            description: "Change a saved chat: chat rename <id> [name], which is read from piped input when left out, or chat delete <id>",
            run: chat_command,
            aliases: &[],
            options: &[
                ("rename", "Give a chat a name"),
                ("delete", "Delete a chat with all its folder holds"),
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

fn chat_command(app: &App, args: String) -> LocalBoxFuture<'_, Result<()>> {
    Box::pin(async move {
        let (verb, rest) = commands::word(&args);
        let (id, name) = commands::word(rest);
        match (verb, id, name) {
            ("rename" | "delete", "", _) => return Err(Error::Runtime(CHAT_USAGE.into())),
            ("rename", id, name) => rename(app, id, name).await?,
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
    chat::chats(app)
        .into_iter()
        .filter_map(|listed| {
            let meta = chat::stored(app, &listed.id).ok()?;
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
    let meta = chat::stored(app, id)?;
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
                .any(|form| told(said, form, |_| true))
            {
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

/// What must not be told: the key, and what goes out beside it.
struct Secrets {
    key: String,
    /// The values of headers, whole and the part behind their first blank.
    others: Vec<String>,
}

impl Secrets {
    fn of(app: &App, provider: &llm::Provider) -> Result<Secrets> {
        let sent = llm::auth(app, provider)?;
        let own = provider.headers.values().map(|value| config::resolve(app, value));
        // a value with a blank is a word and a secret, as `Bearer <key>`: the part behind the first
        // blank is one too, whatever the word before it
        let others: Vec<String> = sent.into_values().chain(own).collect();
        let mut others: Vec<String> = others
            .into_iter()
            .flat_map(|value| {
                let secret = value.split_once(' ').map(|(_, secret)| secret.to_string());
                std::iter::once(value).chain(secret)
            })
            .collect();
        others.retain(|value| value.len() >= SHORTEST_SECRET);
        Ok(Secrets {
            key: config::resolve(app, &provider.key),
            others,
        })
    }

    /// The secrets that are looked for inside a text, the longest first: values that are long enough
    /// not to be a word of the text.
    fn long(&self) -> Vec<&String> {
        let mut found: Vec<&String> = std::iter::once(&self.key)
            .chain(&self.others)
            .filter(|secret| secret.len() >= SHORTEST_SECRET)
            .collect();
        found.sort_by_key(|secret| std::cmp::Reverse(secret.len()));
        found.dedup();
        found
    }

    /// Free text of a provider's error without the secrets.
    fn hide(&self, text: &str) -> String {
        self.long().into_iter().fold(text.to_string(), |text, secret| {
            text.replace(secret.as_str(), "[hidden]")
        })
    }

    /// The end of a text, which a cut may have left in the middle of a secret: when at least
    /// [`SHORTEST_SECRET`] characters of one stand there, they are replaced.
    fn cut(&self, text: &str) -> String {
        let begun = self
            .long()
            .into_iter()
            .flat_map(|secret| {
                secret
                    .char_indices()
                    .map(|(end, _)| end)
                    .filter(|end| *end >= SHORTEST_SECRET)
                    .map(|end| &secret[..end])
                    .filter(|start| text.ends_with(start))
                    .map(str::len)
            })
            .max();
        match begun {
            Some(len) => format!("{}[hidden]", &text[..text.len() - len]),
            None => text.to_string(),
        }
    }

    /// An error as the provider's address is shown, and no secret is told.
    fn error(&self, said: &str, shown_by_request: &str, address: &str) -> String {
        if shown_by_request.is_empty() {
            return self.cut(&self.hide(said));
        }
        // the address is taken out first and put in as it is, so nothing is hidden inside it
        let pieces: Vec<String> = said.split(shown_by_request).map(|piece| self.hide(piece)).collect();
        let (last, rest) = pieces.split_last().expect("a split has a piece");
        let mut told: String = rest.iter().map(|piece| format!("{piece}{address}")).collect();
        told.push_str(&self.cut(last));
        told
    }

    /// An address as it is shown: scheme, host, port and path. No user and password, query or
    /// fragment. A segment of the path that is the key or a long value of a header, as it stands or
    /// percent-decoded, is hidden.
    fn address(&self, url: &str) -> String {
        let url = url.split(['?', '#']).next().unwrap_or_default();
        let (scheme, rest) = match url.split_once("://") {
            Some((scheme, rest)) => (format!("{scheme}://"), rest),
            None => (String::new(), url),
        };
        let (authority, path) = rest.find('/').map_or((rest, ""), |at| rest.split_at(at));
        let host = authority.rsplit_once('@').map_or(authority, |(_, host)| host);
        let path: Vec<String> = path
            .split('/')
            .map(|segment| {
                let secret = !segment.is_empty()
                    && std::iter::once(&self.key)
                        .chain(&self.others)
                        .filter(|secret| !secret.is_empty())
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
            // what the provider answered may repeat the key it was sent
            let secrets = Secrets::of(app, &provider)?;
            let address = secrets.address(&provider.url);
            Err(Error::Runtime(secrets.error(
                &error.to_string(),
                &llm::shown_url(&provider.url),
                &address,
            )))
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

/// Deletes a chat with all its folder holds, and nothing that a link in it leads to. Its lock file
/// stays, as that of every chat: whoever waits for the lock then finds no chat.
fn delete(app: &App, id: &str) -> Result<()> {
    if chat::open_id(app).as_deref() == Some(id) {
        return Err(Error::Runtime(format!("The chat {id} is open here")));
    }
    chat::stored(app, id)?; // no lock file for what is no chat
    let _lock = session::lock(app, id)?;
    chat::stored(app, id)?; // it may be gone by now
    // With this move the chat is gone, at once for whoever reads it meanwhile; until then nothing
    // has changed. What an error or a crash leaves under the fresh id has no `meta.json`, or one that
    // names another chat: it is not listed and cannot be opened, and `cleanup` tries again to
    // remove it once nothing was written to it for the days it is given.
    let (folder, away) = (chat::folder(app, id)?, chat::folder(app, &chat::identifier())?);
    fs::rename(&folder, &away)?;
    chat::discard(&away).map_err(|error| {
        let left = away.display();
        Error::Runtime(format!(
            "The chat {id} is deleted, but {left} could not be removed: {error}"
        ))
    })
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
