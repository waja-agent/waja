//! Connecting an app and taking it out again. A server is written into the config only once it has told its
//! tools, so a sign-in that fails, or a window that is closed, leaves no half of an app.

use serde_json::{Value, json};
use waja_core::config::{self, Settings};
use waja_core::{App, paths};
use waja_protocol::SignIn;
use waja_util::fs::write_atomic;
use waja_util::{Error, Result};

use super::{Apps, Seen, SeenTool, address, change, shipped};
use crate::agent::roles::valid_name;
use crate::tools::integrations::{RESERVED, config_file, endpoint, needs_sign_in, oauth, rpc, specs};

/// How much of what a server says of a tool is kept.
const SAYS: usize = 1000;
/// The longest title that the user can give an app.
const TITLE: usize = 80;

/// What the user gives to connect an app. It may hold a key, so it is never shown.
#[derive(Default)]
pub struct Connect {
    pub key: Option<String>,
    /// The address of an app that is not in the list.
    pub url: Option<String>,
    pub title: Option<String>,
}

fn wrong(why: impl Into<String>) -> Error {
    Error::Runtime(why.into())
}

/// The servers of the config, as they are used.
pub(super) fn configured(app: &App) -> Result<Settings> {
    Ok(specs(config::read(&config_file(app))?))
}

/// The server `id` of the config.
pub(super) fn connected(app: &App, id: &str) -> Result<Value> {
    let found = configured(app)?.shift_remove(id);
    found.ok_or_else(|| Error::Lookup(format!("The app {id} is not connected")))
}

/// The servers in the form that this config has: with `mcp.servers` the names beside it are none.
fn servers(config: &mut Settings) -> Result<&mut Settings> {
    let odd = || wrong("mcp in config.json is no object");
    let mcp = config.entry("mcp").or_insert_with(|| json!({}));
    let nested = mcp["servers"].is_object();
    let servers = if nested { &mut mcp["servers"] } else { mcp };
    servers.as_object_mut().ok_or_else(odd)
}

fn edit(app: &App, edit: impl FnOnce(&mut Settings) -> Result<()>) -> Result<()> {
    let file = config_file(app);
    let _lock = paths::locked(app)?;
    let mut config = config::read(&file)?;
    edit(servers(&mut config)?)?;
    if let Some(folder) = file.parent() {
        std::fs::create_dir_all(folder)?;
    }
    write_atomic(
        &file,
        format!("{}\n", serde_json::to_string_pretty(&config)?).as_bytes(),
    )
}

/// What is to be connected.
struct Target {
    id: String,
    /// As it is used.
    spec: Value,
    /// As it is written, when it is not in the config.
    new: Option<Value>,
}

/// A server as it is written. Which protocol it speaks is found out, in either form of the config.
fn remote(url: &str) -> Value {
    json!({"type": "remote", "url": url, "protocol": "auto"})
}

/// A name for a server at this address: that of its host, without what is before and behind it.
fn name_of(url: &str) -> String {
    let host = reqwest::Url::parse(url).ok();
    let host = host.as_ref().and_then(reqwest::Url::domain).unwrap_or_default();
    let labels: Vec<&str> = host.split('.').collect();
    // co.uk, or.th
    let short = labels.len() > 2 && labels[labels.len() - 2].len() <= 3 && labels[labels.len() - 1].len() == 2;
    let at = labels.len().saturating_sub(if short { 3 } else { 2 });
    let name = labels[at].to_ascii_lowercase();
    if valid_name(&name) { name } else { "app".into() }
}

fn target(app: &App, id: Option<&str>, input: &Connect) -> Result<Target> {
    let mut there = configured(app)?;
    let (id, new) = match (id, &input.url) {
        (Some(_), Some(_)) => return Err(wrong("An app has either an id or an address")),
        (None, None) => return Err(wrong("An app needs an address")),
        (Some(id), None) => match there.shift_remove(id) {
            Some(spec) => {
                return Ok(Target {
                    id: id.into(),
                    spec,
                    new: None,
                });
            }
            None => {
                let app = shipped().iter().find(|app| app.id == id);
                let app = app.ok_or_else(|| Error::Lookup(format!("There is no app {id}")))?;
                (id.to_string(), remote(&app.url))
            }
        },
        (None, Some(url)) => {
            let url = url.trim();
            if !endpoint(url) || reqwest::Url::parse(url).is_err() {
                return Err(wrong("The address of an app begins with https://"));
            }
            let mut spec = remote(url);
            let at = address(&spec);
            if let Some(id) = there
                .iter()
                .find(|(_, spec)| address(spec) == at)
                .map(|(id, _)| id.clone())
            {
                let spec = there.shift_remove(&id).unwrap_or_default();
                return Ok(Target { id, spec, new: None });
            }
            let free = |id: &str| !there.contains_key(id) && !RESERVED.contains(&id);
            let listed = shipped().iter().find(|app| address(&json!({"url": app.url})) == at);
            if let Some(app) = listed.filter(|app| free(&app.id)) {
                (app.id.clone(), spec)
            } else {
                let name = name_of(url);
                // the name of an app of Waja is for that app
                let free = |id: &String| free(id) && !shipped().iter().any(|app| app.id == *id);
                let mut names = std::iter::once(name.clone()).chain((2..).map(|n| format!("{name}-{n}")));
                let id = names.find(free).unwrap_or(name);
                let title = input.title.as_deref().map(str::trim).filter(|title| !title.is_empty());
                if let Some(title) = title {
                    if title.chars().count() > TITLE || title.chars().any(char::is_control) {
                        return Err(wrong(format!(
                            "The name of an app is one line of at most {TITLE} characters"
                        )));
                    }
                    spec["title"] = title.into();
                }
                (id, spec)
            }
        }
    };
    // as it will be read once it is written
    let mut config = config::read(&config_file(app))?;
    servers(&mut config)?.insert(id.clone(), new.clone());
    let spec = specs(config).shift_remove(&id).unwrap_or_default();
    Ok(Target {
        id,
        spec,
        new: Some(new),
    })
}

/// Connects an app, or tries one that is connected again, and gives its id. `visit` is given the page where
/// the user signs in, and only when nothing else opens the server.
pub async fn connect(
    app: &App,
    id: Option<&str>,
    input: &Connect,
    visit: &dyn Fn(&str) -> Result<()>,
) -> Result<String> {
    let Target { id, spec, new } = target(app, id, input)?;
    let apps = Apps::read(app)?;
    let at = address(&spec);
    let known = apps.known(&id, &at);
    let before = oauth::whole(app, &id, &spec)?;
    let enter = async {
        let seen = enter(app, &id, &spec, known, input, visit).await?;
        if let Some(new) = new {
            edit(app, |servers| {
                if servers.contains_key(&id) {
                    return Err(wrong(format!("The app {id} was connected meanwhile")));
                }
                servers.insert(id.clone(), new);
                Ok(())
            })?;
        }
        Ok(seen)
    };
    match enter.await {
        Ok(tools) => note(app, &id, &at, tools)?,
        Err(error) => {
            oauth::put_back(app, &id, &spec, before)?;
            return Err(error);
        }
    }
    Ok(id)
}

async fn enter(
    app: &App,
    id: &str,
    spec: &Value,
    known: Option<&super::Shipped>,
    input: &Connect,
    visit: &dyn Fn(&str) -> Result<()>,
) -> Result<Vec<SeenTool>> {
    if let Some(key) = &input.key {
        let key = key.trim();
        if key.is_empty() || key.chars().any(char::is_control) {
            return Err(wrong("A key is one line of text"));
        }
        oauth::keep_key(app, id, spec, key)?;
        return tools_of(app, id, spec).await.map_err(|error| match error {
            Error::Interrupted { .. } => error,
            error if needs_sign_in(&error) => wrong("The app does not take this key"),
            // a server may repeat what it was sent
            error => wrong(error.to_string().replace(key, "…")),
        });
    }
    let sign_in = known.map(|known| known.sign_in);
    let (pass, own_key) = oauth::kept(app, id, spec)?;
    if pass != oauth::Pass::None || sign_in != Some(SignIn::Browser) {
        match tools_of(app, id, spec).await {
            Err(error) if needs_sign_in(&error) => {}
            other => return other,
        }
        if own_key || sign_in == Some(SignIn::Key) {
            let at = known
                .map(|known| format!(". Make one at {}", known.docs))
                .unwrap_or_default();
            return Err(wrong(format!("This app needs a key{at}")));
        }
    }
    oauth::login(app, id, spec, visit).await?;
    tools_of(app, id, spec).await
}

/// What the server offers, with a token that is changed for a newer one when it is not taken any more.
async fn tools_of(app: &App, id: &str, spec: &Value) -> Result<Vec<SeenTool>> {
    let tools = match rpc::tools_of(app, id, spec).await {
        Err(error) if needs_sign_in(&error) && oauth::kept(app, id, spec)?.0 == oauth::Pass::Good => {
            oauth::renew(app, id, spec).await?;
            rpc::tools_of(app, id, spec).await?
        }
        other => other?,
    };
    Ok(tools.iter().filter_map(seen).collect())
}

fn seen(tool: &Value) -> Option<SeenTool> {
    let text = |value: &Value| value.as_str().unwrap_or_default().trim().to_string();
    let name = tool["name"]
        .as_str()
        .filter(|name| !name.is_empty() && !name.contains(char::is_control))?;
    let title = [&tool["title"], &tool["annotations"]["title"]]
        .map(text)
        .into_iter()
        .find(|title| !title.is_empty());
    Some(SeenTool {
        name: name.into(),
        title: title.unwrap_or_else(|| name.into()),
        says: text(&tool["description"]).chars().take(SAYS).collect(),
    })
}

fn note(app: &App, id: &str, at: &str, tools: Vec<SeenTool>) -> Result<()> {
    change(app, id, at, |entry| {
        entry.seen = Some(Seen { at: app.now(), tools });
        Ok(())
    })
}

/// Asks a server for its tools again. It never sends the user to a browser: when nothing opens the server
/// any more, the app is one to sign in to.
pub async fn refresh(app: &App, id: &str) -> Result<()> {
    let spec = connected(app, id)?;
    Apps::read(app)?;
    match tools_of(app, id, &spec).await {
        Ok(tools) => note(app, id, &address(&spec), tools),
        Err(error) if needs_sign_in(&error) => oauth::expire(app, id, &spec),
        Err(error) => Err(error),
    }
}

/// Takes an app out of the config, with what opens it. What the user has set for its tools stays, for when
/// it is connected again.
pub fn disconnect(app: &App, id: &str) -> Result<()> {
    let spec = connected(app, id)?;
    oauth::logout(app, id, &spec)?;
    edit(app, |servers| {
        servers.shift_remove(id);
        Ok(())
    })
}
