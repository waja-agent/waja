//! The apps as the user sees them. All of it comes from files: no server is asked for a list.

use serde_json::Value;
use waja_core::App;
use waja_protocol::{AgentSave, AppDetail, AppItem, AppSet, AppState, AppTool, Asks, Level, SignIn, Words};
use waja_util::{Error, Result};

use super::connect::{configured, connected};
use super::{Apps, Shipped, address, change, shipped};
use crate::agent::roles::valid_name;
use crate::agents::files;
use crate::tools::integrations::{endpoint, key, oauth};

/// The group of an app that is not in the list of Waja.
const YOURS: &str = "yours";
/// The longest name of a tool that a level is kept for.
const NAME: usize = 256;

/// The apps of Waja first, then the servers that the user added.
pub fn all(app: &App) -> Result<Vec<AppItem>> {
    let mut there = configured(app)?;
    let rules = Apps::read(app);
    let agents = files::all(app);
    let mut all: Vec<AppItem> = shipped()
        .iter()
        .map(|known| match there.shift_remove(&known.id) {
            Some(spec) => item(app, &known.id, &spec, &rules, &agents),
            None => not_connected(known, &agents),
        })
        .collect();
    all.extend(there.iter().map(|(id, spec)| item(app, id, spec, &rules, &agents)));
    Ok(all)
}

/// Whether a server is switched off in the config.
pub(super) fn is_off(spec: &Value) -> bool {
    spec["enabled"] == false || spec["disabled"] == true
}

type Agents = [(String, Result<files::Agent>)];

/// The agents that have the app.
fn having(id: &str, agents: &Agents) -> Vec<String> {
    let has = |agent: &Result<files::Agent>| agent.as_ref().is_ok_and(|agent| agent.settings.apps.contains_key(id));
    let having = agents.iter().filter(|(_, agent)| has(agent));
    having.map(|(agent, _)| agent.clone()).collect()
}

fn host(url: &Value) -> String {
    let url = url.as_str().and_then(|url| reqwest::Url::parse(url).ok());
    url.as_ref()
        .and_then(reqwest::Url::host_str)
        .unwrap_or_default()
        .to_string()
}

fn not_connected(known: &Shipped, agents: &Agents) -> AppItem {
    let [says, english] = known.says.clone();
    AppItem {
        id: known.id.clone(),
        title: known.title.clone(),
        says,
        english: Some(Words {
            title: known.title.clone(),
            says: english,
        }),
        host: host(&known.url.as_str().into()),
        group: known.group.clone(),
        builtin: true,
        sign_in: known.sign_in,
        state: AppState::Off,
        why: None,
        asks: None,
        agents: having(&known.id, agents),
    }
}

fn item(app: &App, id: &str, spec: &Value, rules: &Result<Apps>, agents: &Agents) -> AppItem {
    let at = address(spec);
    let known = shipped()
        .iter()
        .find(|known| known.id == id && known.url.trim_end_matches('/') == at);
    let mut item = match known {
        Some(known) => not_connected(known, agents),
        None => {
            let text = |name: &str| spec[name].as_str().filter(|text| !text.is_empty()).map(str::to_string);
            AppItem {
                id: id.into(),
                title: text("title").unwrap_or_else(|| id.into()),
                says: text("description").unwrap_or_default(),
                english: None,
                host: if spec["type"] == "local" {
                    String::new()
                } else {
                    host(&spec["url"])
                },
                group: YOURS.into(),
                builtin: false,
                sign_in: SignIn::None,
                state: AppState::Off,
                why: None,
                asks: None,
                agents: having(id, agents),
            }
        }
    };
    if is_off(spec) {
        return item;
    }
    let state = match rules {
        Err(why) => Err(why.to_string()),
        Ok(rules) => {
            let tools = tools(rules, id, &at);
            let tools: Vec<_> = tools.iter().map(|tool| (tool.reads, tool.level)).collect();
            item.asks = Some(asks(&tools, rules.other(id, &at)));
            state(app, id, spec, known)
        }
    };
    match state {
        Ok((state, sign_in)) => (item.state, item.sign_in) = (state, sign_in),
        Err(why) => (item.state, item.why) = (AppState::Broken, Some(why)),
    }
    item
}

/// The tools that the server had when it was asked last, as they are set.
fn tools(rules: &Apps, id: &str, at: &str) -> Vec<AppTool> {
    let seen = rules.entry(id, at).and_then(|entry| entry.seen.as_ref());
    let tools = seen.into_iter().flat_map(|seen| &seen.tools);
    tools
        .map(|tool| AppTool {
            name: tool.name.clone(),
            title: tool.title.clone(),
            says: tool.says.clone(),
            reads: rules.reads(id, at, &tool.name),
            level: rules.level(id, at, &tool.name),
        })
        .collect()
}

/// What is asked for with these tools, each with whether it only reads, and with those that come later.
fn asks(tools: &[(bool, Level)], other: Level) -> Asks {
    let all = tools.iter().copied().chain([(false, other)]);
    let used: Vec<_> = all.filter(|(_, level)| *level != Level::Off).collect();
    let asked = used.iter().any(|(_, level)| *level == Level::Ask);
    let free = |reads: bool| used.contains(&(reads, Level::Allow));
    match (asked, free(false), free(true)) {
        _ if used.is_empty() => Asks::Off,
        (false, true, _) => Asks::Nothing,
        (false, false, _) => Asks::Reads,
        (true, true, _) => Asks::Part,
        (true, false, true) => Asks::Writes,
        (true, false, false) => Asks::All,
    }
}

/// Whether a server can be used as things stand, or what is wrong with how it is set.
fn state(
    app: &App,
    id: &str,
    spec: &Value,
    known: Option<&Shipped>,
) -> std::result::Result<(AppState, SignIn), String> {
    if !spec.is_object() {
        return Err("It is no object in config.json".into());
    }
    if !valid_name(id) {
        return Err("Its name in config.json may hold only letters, digits, - and _".into());
    }
    if spec["type"] == "local" {
        let command = spec["command"].as_array();
        return match command.is_some_and(|words| !words.is_empty() && words.iter().all(Value::is_string)) {
            true => Ok((AppState::Ready, SignIn::None)),
            false => Err("Its command in config.json is not a list of texts".into()),
        };
    }
    if !spec["url"].as_str().is_some_and(endpoint) {
        return Err("Its address in config.json must begin with https://".into());
    }
    if key(app, spec).is_none() {
        let name = spec["key"]
            .as_str()
            .filter(|key| key.starts_with('$'))
            .unwrap_or_default();
        return Err(format!("Its key {name} in config.json is not set").replace("  ", " "));
    }
    let headers = spec["headers"].as_object().into_iter().flatten();
    let opens = headers
        .map(|(name, _)| name)
        .any(|name| name.eq_ignore_ascii_case("authorization"));
    if opens || spec.get("key").is_some() || spec["oauth"] == false {
        return Ok((AppState::Ready, SignIn::None));
    }
    let (pass, own_key) = oauth::kept(app, id, spec).map_err(|why| why.to_string())?;
    let sign_in = match known.map(|known| known.sign_in) {
        _ if own_key => SignIn::Key,
        Some(sign_in) if sign_in != SignIn::None => sign_in,
        _ if pass == oauth::Pass::None => SignIn::None,
        _ => SignIn::Browser,
    };
    let state = match pass {
        oauth::Pass::Good => AppState::Ready,
        // it was not needed when the app was connected
        oauth::Pass::None if sign_in == SignIn::None => AppState::Ready,
        _ => AppState::SignIn,
    };
    Ok((state, sign_in))
}

pub fn detail(app: &App, id: &str) -> Result<AppDetail> {
    let agents = files::all(app);
    let rules = Apps::read(app);
    let Ok(spec) = connected(app, id) else {
        let known = shipped().iter().find(|known| known.id == id);
        let known = known.ok_or_else(|| Error::Lookup(format!("There is no app {id}")))?;
        return Ok(AppDetail {
            item: not_connected(known, &agents),
            tools: vec![],
            other: Level::Ask,
            seen: None,
            help: Some(known.docs.clone()),
        });
    };
    let at = address(&spec);
    let item = item(app, id, &spec, &rules, &agents);
    // with rules that cannot be read no app is used
    let Ok(rules) = rules else {
        return Ok(AppDetail {
            item,
            tools: vec![],
            other: Level::Off,
            seen: None,
            help: None,
        });
    };
    let seen = rules.entry(id, &at).and_then(|entry| entry.seen.as_ref());
    Ok(AppDetail {
        item,
        tools: tools(&rules, id, &at),
        other: rules.other(id, &at),
        seen: seen.map(|seen| seen.at),
        help: rules.known(id, &at).map(|known| known.docs.clone()),
    })
}

/// Sets what holds for the tools of an app, and which agents have it. Everything is looked at first.
pub fn set(app: &App, id: &str, set: &AppSet) -> Result<()> {
    let at = address(&connected(app, id)?);
    let usable = |name: &String| !name.is_empty() && name.len() <= NAME && !name.contains(char::is_control);
    if !set.tools.keys().all(usable) {
        return Err(Error::Runtime("That is no name of a tool".into()));
    }
    let mut changed = Vec::new();
    for (agent, has) in &set.agents {
        let mut found = files::load(app, agent)?;
        if found.settings.apps.contains_key(id) == *has {
            continue;
        }
        if *has {
            found.settings.apps.insert(id.into(), serde_json::json!({}));
        } else {
            found.settings.apps.shift_remove(id);
        }
        changed.push(found);
    }
    if !set.tools.is_empty() || set.other.is_some() {
        change(app, id, &at, |entry| {
            entry
                .levels
                .extend(set.tools.iter().map(|(tool, level)| (tool.clone(), *level)));
            entry.other = set.other.or(entry.other);
            Ok(())
        })?;
    }
    for agent in changed {
        let form = AgentSave {
            settings: agent.settings,
            instructions: agent.instructions,
            hash: Some(agent.hash),
        };
        files::save(app, Some(&agent.id), &form)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_word_tells_the_least_that_is_asked_for() {
        use Level::{Allow, Ask, Off};
        for (tools, other, told) in [
            (vec![], Ask, Asks::All),
            (vec![(true, Allow), (false, Ask)], Ask, Asks::Writes),
            (vec![(true, Allow), (false, Off)], Ask, Asks::Writes),
            (vec![(true, Ask), (false, Ask)], Ask, Asks::All),
            (vec![(true, Allow), (false, Off)], Off, Asks::Reads),
            (vec![(true, Allow), (false, Allow)], Ask, Asks::Part),
            (vec![(true, Allow), (false, Allow)], Off, Asks::Nothing),
            // what comes later may do anything
            (vec![(true, Allow), (false, Off)], Allow, Asks::Nothing),
            (vec![(true, Off), (false, Off)], Off, Asks::Off),
        ] {
            assert_eq!(asks(&tools, other), told, "{tools:?} {other:?}");
        }
    }
}
