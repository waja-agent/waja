//! Lasting agents: who they are and what each may do.
//!
//! A chat belongs to an agent from its first message to its end: `agent` in its meta, and `within`
//! names those who called it if it is a worker. This is the one place that says what such a chat
//! may use. A chat without an agent is Waja itself, and nothing here touches it.
//!
//! An agent that is gone or broken is an error wherever it is asked for. It never falls back to
//! what Waja may do, which can be more than the user allowed this agent.

pub mod files;
pub mod notes;

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use serde_json::{Value, json};
use waja_core::config::Settings;
use waja_core::hooks::{Plugin, Point, Setup};
use waja_core::{App, kernel, ui};
use waja_protocol::{Files, Level, PermissionMode};
use waja_util::{Error, Result};

use crate::llm::Provider;
use crate::skills::{self, Skill};
use crate::tools::{self, Tool};
use crate::{agent, apps, chat, gate, llm};
use files::Agent;

/// The fields of the meta of a chat.
pub const AGENT: &str = "agent";
pub(crate) const WITHIN: &str = "within";
/// What the chat was told that its agent lacks, so that it is told once.
pub(crate) const TOLD_OF: &str = "agent_told";

/// How what a chat is told of a model, a skill or an app of its agent that is not there goes on.
pub const NOT_THERE: &str = "of this agent is not there any more.";

const EFFORT: &str = "reasoning_effort";
/// In the extras of the provider: the effort that the one of the agent took the place of, or null.
const BEFORE: &str = "agents.effort_before";

/// Says something of the agent of the chat; the body writes it.
pub const TOLD: Point<String, ()> = Point::new("extensions.agents.told");

pub const PLUGIN: Plugin = Plugin { id: "agents", setup };

/// What the meta of the open chat says, before any file is read.
#[derive(Clone, PartialEq)]
struct Names {
    chat: String,
    own: Option<String>,
    within: Vec<String>,
}

/// The agents that decide for a chat, all of them usable.
struct Bound {
    names: Names,
    own: Option<Rc<Agent>>,
    within: Vec<Rc<Agent>>,
}

#[derive(Default)]
struct State {
    /// What the turns that run began with, the last one innermost.
    turns: RefCell<Vec<Rc<Bound>>>,
}

/// Holds what a turn began with; it counts no longer when this is dropped, however the turn ends.
struct Turn(Rc<State>, Rc<Bound>);

impl Turn {
    fn begin(app: &App) -> Result<Turn> {
        let bound = Rc::new(read(app, names(app)?)?);
        let state = app.state::<State>();
        state.turns.borrow_mut().push(bound.clone());
        // a command may begin a turn while another runs, which loosens nothing for that one
        let modes: Vec<_> = state.turns.borrow().iter().flat_map(|turn| turn.modes()).collect();
        gate::narrow(app, &modes);
        Ok(Turn(state, bound))
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        self.0.turns.borrow_mut().retain(|bound| !Rc::ptr_eq(bound, &self.1));
    }
}

fn setup(setup: &mut Setup) -> Result<()> {
    // The outermost layer of a turn, so that nothing of one comes ahead of it: not the role a request
    // of another chat gets, and not a summary on demand, which runs none of the hooks before a turn.
    // An error here begins no turn, and its message is in no conversation.
    setup.wrap_async(&agent::TURN, i32::MIN, |app, call, next| {
        Box::pin(async move {
            let turn = Turn::begin(app)?;
            if let Some(agent) = &turn.1.own {
                tell_lacking(app, agent).await?;
            }
            next.run(app, call).await
        })
    });
    // What is asked for ahead of the first turn is judged by the agent too: the terminals and the scripts of
    // a chat are found by its policy. One that cannot be used is told of when a turn begins.
    setup.after(&kernel::START, 0, |app, _| {
        if let Ok(bound) = bound(app) {
            gate::narrow(app, &bound.modes());
        }
        Ok(())
    });
    setup.after(&agent::SECTIONS, 0, |app, call| {
        if let Some(agent) = current(app)?
            && let Some(sections) = call.result.as_mut()
        {
            agent::put(sections, "agent", &introduction(&agent));
            // a file that cannot be read stops no chat; the tool and the screens tell of it
            if agent.settings.memory
                && let Ok(kept) = notes::kept(app, &agent.id)
                && !kept.is_empty()
            {
                agent::put(sections, "agent_memory", &tools::memory::section(&kept)?);
            }
        }
        Ok(())
    });
    // ahead of what the user picked for the chat, which wins
    setup.after(&llm::CURRENT, 0, |app, call| {
        if let Some(Some((provider, model))) = call.result.as_mut()
            && let Some(agent) = current(app)?
        {
            let wanted = &agent.settings.model;
            let gone = !wanted.id.is_empty() && llm::discovery::unlisted(app, provider, &wanted.id);
            if !wanted.id.is_empty() && !gone {
                model.clone_from(&wanted.id);
            }
            // the effort was picked for the model of the agent, and goes with it
            if !gone && !wanted.effort.is_empty() && llm::takes_effort(provider) {
                let before = provider.body.insert(EFFORT.into(), json!(wanted.effort));
                provider.extras.insert(BEFORE.into(), before.unwrap_or_default());
            }
        }
        Ok(())
    });
    // behind all that adds a tool
    setup.after(&tools::LIST_TOOLS, i32::MAX, |app, call| {
        let bound = bound(app)?;
        if let Some(list) = call.result.as_mut() {
            list.retain(|tool| bound.offers(tool));
        }
        Ok(())
    });
    // Behind all that refuses a change, so that a refusal leaves no chat. A new chat after one of an
    // agent is again one of that agent: with none it would be Waja, which may do more.
    setup.before(&chat::CHANGE, i32::MAX, |app, call| {
        if !call.args.id.is_empty() {
            return Ok(());
        }
        let names = names(app)?;
        let Some(own) = names.own else { return Ok(()) };
        let mut more = Settings::new();
        more.insert(AGENT.into(), own.into());
        if !names.within.is_empty() {
            more.insert(WITHIN.into(), names.within.into());
        }
        call.args.id = chat::make(app, more)?;
        ui::clear(app) // as for a new chat of Waja
    });
    Ok(())
}

/// Leaves the effort of the agent out of [`llm::CURRENT`], for a model that it was not picked for.
pub fn without_effort(provider: &mut Provider) {
    match provider.extras.shift_remove(BEFORE) {
        None => {}
        Some(Value::Null) => drop(provider.body.shift_remove(EFFORT)),
        Some(before) => drop(provider.body.insert(EFFORT.into(), before)),
    }
}

/// Tells the chat of the model, the skills and the apps that the agent asks for and that are not there.
async fn tell_lacking(app: &App, agent: &Agent) -> Result<()> {
    let wanted = &agent.settings.model.id;
    // With no model set the turn fails by itself. A model that the user picked stands, and nothing is
    // said of the agent's.
    if !wanted.is_empty()
        && let Ok((provider, _)) = llm::current(app)
        && !provider.extras.contains_key(llm::PICKED)
        && llm::discovery::lacks(app, &provider, wanted).await
    {
        let said = format!("The model {wanted} {NOT_THERE} The main model answers.");
        tell_once(app, &format!("model:{wanted}"), &said)?;
    }
    for name in agent.settings.skills.iter().flatten() {
        if !skills::exists(app, name) {
            let said = format!("The skill {name} {NOT_THERE}");
            tell_once(app, &format!("skill:{name}"), &said)?;
        }
    }
    for name in agent.settings.apps.keys() {
        if !tools::integrations::connected(app, name)? {
            let said = format!("The app {name} {NOT_THERE}");
            tell_once(app, &format!("app:{name}"), &said)?;
        }
    }
    Ok(())
}

/// Says `text` unless this chat was told of `key` before.
pub fn tell_once(app: &App, key: &str, text: &str) -> Result<()> {
    let mut told: Vec<Value> = match chat::meta(app).get(TOLD_OF) {
        Some(Value::Array(told)) => told.clone(),
        _ => Vec::new(),
    };
    if told.iter().any(|told| told == key) {
        return Ok(());
    }
    TOLD.call(app, text.to_string(), |app, text| ui::write(app, &text))?;
    told.push(key.into());
    chat::update(app, TOLD_OF, Some(told.into()))
}

/// What the system prompt says of the agent.
fn introduction(agent: &Agent) -> String {
    let mut text = format!("You are \"{}\", an agent of Waja.", agent.settings.name);
    if !agent.settings.job.trim().is_empty() {
        text.push_str(&format!(" Your job: {}", agent.settings.job));
    }
    if !agent.instructions.trim().is_empty() {
        text.push_str(&format!("\n\n{}", agent.instructions));
    }
    text
}

fn names(app: &App) -> Result<Names> {
    let meta = chat::meta(app);
    let chat = chat::open_id(app).unwrap_or_default();
    let invalid = || Error::Runtime(format!("Invalid agent for chat {chat}"));
    let own = match meta.get(AGENT) {
        None => None,
        Some(Value::String(id)) => Some(id.clone()),
        Some(_) => return Err(invalid()),
    };
    let within: Vec<String> = match meta.get(WITHIN) {
        None => Vec::new(),
        Some(list) => serde_json::from_value(list.clone()).map_err(|_| invalid())?,
    };
    if own.is_none() && !within.is_empty() {
        return Err(invalid());
    }
    Ok(Names { chat, own, within })
}

/// `Error::Lookup` when there is none with this id.
fn usable(app: &App, id: &str) -> Result<Rc<Agent>> {
    files::load(app, id).map(Rc::new).map_err(|error| match error {
        Error::Lookup(_) => error,
        why => Error::Runtime(format!("The agent {id} cannot be used: {why}")),
    })
}

fn read(app: &App, names: Names) -> Result<Bound> {
    let one = |id: &String| {
        usable(app, id).map_err(|error| match error {
            Error::Lookup(_) => Error::Runtime(format!(
                "The agent {id} of this chat is gone. Run waja chat release {} to go on with Waja",
                names.chat
            )),
            other => other,
        })
    };
    let own = names.own.as_ref().map(one).transpose()?;
    let within = names.within.iter().map(one).collect::<Result<_>>()?;
    Ok(Bound { names, own, within })
}

/// Who decides now: what the turn that runs began with, else as the files are. The names are read
/// each time, as another chat may be open by now.
fn bound(app: &App) -> Result<Rc<Bound>> {
    let names = names(app)?;
    let state = app.state::<State>();
    let kept = state.turns.borrow().iter().rfind(|bound| bound.names == names).cloned();
    match kept {
        Some(bound) => Ok(bound),
        None => read(app, names).map(Rc::new),
    }
}

/// Binds the open chat, or a new one when none is open, to the agent `id`, for good. `within` are
/// those who called it as a worker, from the leader down.
pub fn bind(app: &App, id: &str, within: &[String]) -> Result<()> {
    let meta = chat::meta(app);
    if !agent::messages(app).borrow().is_empty() || meta.contains_key(AGENT) || meta.contains_key(WITHIN) {
        return Err(Error::Runtime("An agent requires a fresh chat".into()));
    }
    for id in within.iter().map(String::as_str).chain([id]) {
        usable(app, id)?;
    }
    if chat::open_id(app).is_none() {
        chat::new(app, "")?;
    }
    // in one write: a chat with only its callers could be neither used nor released
    let mut fields = Settings::new();
    if !within.is_empty() {
        fields.insert(WITHIN.into(), json!(within));
    }
    fields.insert(AGENT.into(), json!(id));
    chat::update_all(app, fields)?;
    if chat::saved(app) {
        return Ok(());
    }
    chat::save(app) // a reload goes on only with a chat that is on disk, and else opens one of Waja
}

/// The agent of the open chat; `None` is Waja itself. One that is gone or broken is an error.
pub fn current(app: &App) -> Result<Option<Rc<Agent>>> {
    Ok(bound(app)?.own.clone())
}

/// Those who called this worker, from the leader down.
pub fn within(app: &App) -> Result<Vec<Rc<Agent>>> {
    Ok(bound(app)?.within.clone())
}

/// Whether the agent, or one of those who called it, may only read.
pub fn reads_only(app: &App) -> Result<bool> {
    Ok(bound(app)?.reads_only())
}

/// Leaves the skills that the agent may use, and so may each of those who called it. None is left
/// while one of them cannot be used; why is told by whoever asks for the tools or the prompt.
pub(crate) fn keep_skills(app: &App, found: &mut BTreeMap<String, Skill>) {
    match bound(app) {
        Ok(bound) => found.retain(|name, _| {
            let mut chosen = bound.all().filter_map(|agent| agent.settings.skills.as_ref());
            chosen.all(|skills| skills.contains(name))
        }),
        Err(_) => found.clear(),
    }
}

/// The folder with the skills that only the agent of this chat has. A link in its place is not followed.
pub(crate) fn own_skills(app: &App) -> Option<PathBuf> {
    let agent = current(app).ok()??;
    let folder = files::folder(app, &agent.id).ok()?.join("skills");
    let linked = [folder.parent()?, &folder].into_iter().any(Path::is_symlink);
    (!linked).then_some(folder)
}

/// Whether this chat may use an app at all: its agent names it, and so does each of those who called it.
/// Waja itself uses every app. None is used while one of them cannot be read.
pub(crate) fn has_app(app: &App, server: &str) -> bool {
    bound(app).is_ok_and(|bound| bound.all().all(|agent| agent.settings.apps.contains_key(server)))
}

/// What holds for an app once each of these agents had its say: it can only make `level` stricter.
/// `tool` is `None` for a request that calls none.
pub(crate) fn app_level(app: &App, server: &str, tool: Option<&str>, level: Level) -> Result<Level> {
    Ok(bound(app)?.all().fold(level, |level, agent| {
        let Some(tools) = agent.settings.apps.get(server) else {
            return Level::Off;
        };
        // the settings were checked: a rule is ask or off
        let meant = |name: &str| tool.is_some_and(|tool| apps::alike(name, tool));
        let rules = tools.as_object().into_iter().flatten();
        let rules = rules.filter(|(name, _)| meant(name));
        let rules = rules.filter_map(|(_, rule)| rule.as_str().and_then(Level::of));
        rules.fold(level, Level::max)
    }))
}

/// The policy of a script that outlives its turn: that of the gate with the rules in files, and what the agents were. With
/// another one it does not go on.
pub(crate) fn policy(app: &App) -> Result<String> {
    let mut policy = gate::standing(app);
    for agent in bound(app)?.all() {
        policy.push(' ');
        policy.push_str(&agent.hash);
    }
    Ok(policy)
}

impl Bound {
    fn all(&self) -> impl Iterator<Item = &Rc<Agent>> {
        self.own.iter().chain(&self.within)
    }

    /// The modes in which the gate decides beside that of the host.
    fn modes(&self) -> Vec<PermissionMode> {
        self.all().filter_map(|agent| agent.settings.approve).collect()
    }

    fn reads_only(&self) -> bool {
        self.all().any(|agent| agent.settings.files == Files::Read)
    }

    /// Whether the model may be given this tool. One that only reads gets what is known to read, and
    /// nothing that merely has the name of it. The tools that ask the user or a room and hand work to others come
    /// from outside this crate, so they are known by their names alone.
    fn offers(&self, tool: &Tool) -> bool {
        let name = tool.name.as_str();
        !self.reads_only()
            || tools::plan_reader(tool)
            || matches!(name, "ask_user" | "delegate" | "delegate_many" | "room")
            || (matches!(
                name,
                "read_output" | "todo" | "skill" | "reference" | "websearch" | "memory" | "mcp"
            ) && tools::builtin(tool))
    }
}
