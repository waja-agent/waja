//! The agent: what the user says goes to the model together with the conversation so far.
//!
//! The conversation is kept in the chat's folder as `messages.jsonl`, one message per line, so a
//! resumed chat goes on where it stopped. The conversation, what waits to join it and how deep
//! the work on it is nested are state of the `App`.

mod catalog;
pub mod compaction;
pub mod goal;
mod inspect;
pub mod jobs;
mod media;
pub(crate) mod profile;
mod repeats;
pub mod roles;
pub mod sent;
mod steps;
mod structured;
mod unfinished;
pub mod warming;

use std::cell::{Cell, RefCell};
use std::fs;
use std::path::Path;
use std::rc::Rc;
use std::sync::LazyLock;

use futures_util::future::{LocalBoxFuture, join_all};
use regex_lite::Regex;
use serde_json::{Map, Value, json};
use tokio::sync::Notify;
use waja_ai::Message;
use waja_core::commands::{self as core_commands, Command};
use waja_core::config::{self, Settings};
use waja_core::hooks::{AsyncPoint, Plugin, Point, Setup};
use waja_core::{App, kernel, ui};
use waja_protocol::{Call, StepState};
use waja_util::fs::{append_line, write_atomic};
use waja_util::hash::sha256_hex;
use waja_util::{Error, Result};

use crate::llm::{self, Messages, TextSink};
use crate::{chat, commands, input, session, tools};

/// Replies in a row that may break off and are asked for again.
pub const CUTS: u32 = 3;
/// Appended as a separate content part by the composer, scoped to one request.
pub const PLAN_INSTRUCTION: &str = "Plan mode for this request only. For implementation tasks provide a concrete plan, constraints, risks and verification steps. Answer direct questions in the requested format. Inspect files only when needed and allowed. Do not execute changes or delegate.";
/// What the conversation is told of a reload.
pub const RELOADED: &str = "Waja was reloaded: extensions, skills, context files and settings are read again";
/// A section that changed, with `{name}` for its name; the section follows it.
pub const CHANGED: &str = "The <{name}> section of your system prompt changed. This replaces the earlier one:";
/// A section that is gone, with `{name}` for its name.
pub const GONE: &str = "The <{name}> section of your system prompt no longer applies.";
/// The result of a call the process did not see to its end, given when the chat is resumed.
pub const ENDED: &str = "[The session ended before this tool finished.]";

/// The parts of the system prompt that depend on where and how Waja runs, as (name, text) in the
/// order they were added; a name that is there already is replaced where it stands ([`put`]).
pub const SECTIONS: Point<(), Vec<(String, String)>> = Point::new("extensions.agent.sections");
pub const CONTENT: Point<String, Value> = Point::new("extensions.agent.content");
pub const KEEP: Point<Message, ()> = Point::new("extensions.agent.keep");
pub const RESTART: Point<Vec<Message>, ()> = Point::new("extensions.agent.restart");
pub const STATE: Point<String, ()> = Point::new("extensions.agent.state");
pub const STREAM: Point<String, ()> = Point::new("extensions.agent.stream");
pub const THINK: Point<String, ()> = Point::new("extensions.agent.think");
pub const SAY: Point<String, ()> = Point::new("extensions.agent.say");
pub const COUNT: Point<Settings, ()> = Point::new("extensions.agent.count");
pub const MORE: AsyncPoint<bool, Vec<String>> = AsyncPoint::new("extensions.agent.more");
pub const TURN: AsyncPoint<String, ()> = AsyncPoint::new("extensions.agent.turn");
/// The model works on the conversation: the work is the main function of the call.
pub const WORK: AsyncPoint<(), ()> = AsyncPoint::new("extensions.agent.work");
pub const GO_ON: AsyncPoint<String, ()> = AsyncPoint::new("extensions.agent.go_on");

pub const PLUGIN: Plugin = Plugin { id: "agent", setup };

/// A color or style code, which the model is not shown.
static CODE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\x1b\[[0-9;]*m").expect("the code pattern is valid"));

tokio::task_local! {
    /// Set around the job of [`work`]: this task works on the conversation.
    static WORKING: ();
}

#[derive(Default)]
struct State {
    /// The conversation of the current chat, as chat-completions messages.
    messages: Messages,
    /// Content parts that wait to join the conversation.
    attachments: RefCell<Vec<Value>>,
    /// How deep [`work`] is nested.
    depth: Cell<u32>,
    /// Woken when the outermost work ends.
    finished: Notify,
}

fn setup(setup: &mut Setup) -> Result<()> {
    inspect::setup(setup);
    goal::setup(setup);
    jobs::setup(setup);
    roles::setup(setup);
    warming::setup(setup);
    core_commands::register(
        setup,
        Command {
            name: "continue",
            description: "Go on with the conversation where it stopped",
            run: continue_command,
            aliases: &[],
            options: &[],
        },
    );
    setup.after_async(&kernel::MESSAGE, 0, |app, call| {
        Box::pin(async move {
            let text = call.args.clone();
            turn(app, &text).await
        })
    });
    setup.before_async(&kernel::ANSWER, 0, |app, _| Box::pin(ready(app)));
    setup.before(&chat::CHANGE, -1, |app, _| idle(app));
    setup.before(&kernel::MESSAGE, -1, |app, _| idle(app));
    setup.before(&commands::RELOAD, -2, |app, call| {
        // ahead of all that takes the session down
        if reloading(app)? {
            call.args = "continue reloaded".into(); // what the new session runs first
        }
        Ok(())
    });
    setup.after(&chat::LOAD, 0, |app, call| {
        if call.error.is_some() {
            return Ok(());
        }
        let load = call.args.clone();
        read(app, &load)
    });
    Ok(())
}

fn continue_command(app: &App, args: String) -> LocalBoxFuture<'_, Result<()>> {
    Box::pin(async move { go_on(app, &args).await })
}

/// The conversation, shared: a hook may change it in place. Hold no borrow of it across an
/// `.await` or a call through a point.
pub fn messages(app: &App) -> Messages {
    app.state::<State>().messages.clone()
}

/// A named part of the system prompt.
pub fn section(name: &str, text: &str) -> String {
    format!("\n\n<{name}>\n{text}\n</{name}>")
}

/// Puts a section into a list of [`SECTIONS`]: in place of the one with its name, else behind the
/// others.
pub fn put(sections: &mut Vec<(String, String)>, name: &str, text: &str) {
    match sections.iter_mut().find(|(have, _)| have == name) {
        Some(found) => found.1 = text.to_string(),
        None => sections.push((name.to_string(), text.to_string())),
    }
}

/// The parts of the system prompt that depend on where and how Waja runs. Extensions add theirs
/// to the result. One that changes during a chat is told to the model again, see `renew`.
pub fn sections(app: &App) -> Result<Vec<(String, String)>> {
    SECTIONS.call(app, (), |_, ()| Ok(Vec::new()))
}

/// What the model is told ahead of the conversation: `prompts/system.md` of the closest config
/// root, then the sections.
fn system_prompt(app: &App, parts: &[(String, String)]) -> Result<String> {
    let mut prompt = config::prompt(app, "system")?;
    for (name, text) in parts {
        prompt.push_str(&section(name, text));
    }
    Ok(prompt)
}

/// A checksum of each section: the first 16 hex characters of its SHA-256.
fn sums(parts: &[(String, String)]) -> Map<String, Value> {
    parts
        .iter()
        .map(|(name, text)| {
            (
                name.clone(),
                Value::String(sha256_hex(text.as_bytes())[..16].to_string()),
            )
        })
        .collect()
}

/// Notes in the chat what the model knows of the sections: a checksum of each.
fn told(app: &App, sums: &Map<String, Value>) -> Result<()> {
    if chat::open_id(app).is_none() {
        return Ok(());
    }
    let known = chat::meta(app).get("sections").cloned();
    let sums = Value::Object(sums.clone());
    if known.as_ref() != Some(&sums) {
        chat::update(app, "sections", Some(sums))?;
    }
    Ok(())
}

/// The system message that starts a conversation, as things are now.
fn opening(app: &App) -> Result<Message> {
    let parts = sections(app)?;
    let prompt = system_prompt(app, &parts)?;
    told(app, &sums(&parts))?;
    Ok(message("system", Value::String(prompt)))
}

/// Attaches the sections that are not as the model was told them: after a reload, a resume
/// elsewhere, a changed file. The system prompt stays as it was sent, so what the provider has
/// cached of the conversation stays valid.
pub(crate) fn renew(app: &App) -> Result<()> {
    if chat::open_id(app).is_none() {
        return Ok(()); // without a chat nothing is noted, and nothing outlives the process
    }
    let parts = sections(app)?;
    let known = match chat::meta(app).get("sections") {
        Some(Value::Object(known)) => known.clone(),
        _ => Map::new(),
    };
    let now = sums(&parts);
    told(app, &now)?;
    let gone = known.keys().filter(|name| !now.contains_key(*name));
    let names: Vec<String> = parts.iter().map(|(name, _)| name).chain(gone).cloned().collect();
    for name in names {
        if now.get(&name) == known.get(&name) {
            continue;
        }
        let text = match parts.iter().find(|(have, _)| *have == name) {
            Some((_, text)) => CHANGED.replace("{name}", &name) + &section(&name, text),
            None => GONE.replace("{name}", &name),
        };
        attach(app, json!({"type": "text", "text": text}));
    }
    Ok(())
}

/// The message with the result of a call.
fn result(call: &Value, content: String) -> Message {
    let mut message = Message::new();
    message.insert("role".into(), "tool".into());
    message.insert("tool_call_id".into(), call["id"].clone());
    message.insert("content".into(), content.into());
    message
}

fn role(message: &Message) -> &str {
    message.get("role").and_then(Value::as_str).unwrap_or_default()
}

fn message(role: &str, content: Value) -> Message {
    let mut message = Message::new();
    message.insert("role".into(), role.into());
    message.insert("content".into(), content);
    message
}

/// Adds a finished message to the conversation, and to its file when the chat is on disk.
pub fn keep(app: &App, message: Message) -> Result<()> {
    KEEP.call(app, message, |app, message| {
        let line = chat::line(&Value::Object(message.clone()));
        messages(app).borrow_mut().push(message);
        if chat::saved(app) {
            let file = chat::folder(app, "")?.join("messages.jsonl");
            append_line(&file, line.trim_end_matches('\n'))?;
        }
        Ok(())
    })
}

/// Begins the conversation again from these messages; the file of the old one stays as
/// `messages.<n>.jsonl`.
pub fn restart(app: &App, start: Vec<Message>) -> Result<()> {
    RESTART.call(app, start, |app, start| {
        if chat::saved(app) {
            let file = chat::folder(app, "")?.join("messages.jsonl");
            if file.is_file() {
                let archive = (1..)
                    .map(|number| file.with_file_name(format!("messages.{number}.jsonl")))
                    .find(|archive| !archive.exists())
                    .expect("a free number");
                fs::copy(&file, archive)?;
            }
            let text: String = start
                .iter()
                .map(|message| chat::line(&Value::Object(message.clone())))
                .collect();
            write_atomic(&file, text.as_bytes())?;
            sent::forget(app)?;
        }
        compaction::reset(app);
        *messages(app).borrow_mut() = start;
        Ok(())
    })
}

/// What the model gets for an input: the text itself. Extensions put in what the text only
/// stands for.
pub fn content(app: &App, text: &str) -> Result<Value> {
    CONTENT.call(app, text.to_string(), |_, text| Ok(Value::String(text)))
}

/// Hands the model a content part, such as an image. It joins the conversation with the user's
/// next message, or during a turn as a message of its own behind the results of the tools.
pub fn attach(app: &App, part: Value) {
    app.state::<State>().attachments.borrow_mut().push(part);
}

/// The content with what is attached behind it; nothing stays attached.
fn take(app: &App, content: Value) -> Value {
    let waiting = std::mem::take(&mut *app.state::<State>().attachments.borrow_mut());
    if waiting.is_empty() {
        return content;
    }
    let mut parts = match content {
        Value::Array(parts) => parts,
        text => vec![json!({"type": "text", "text": text})],
    };
    parts.extend(waiting);
    Value::Array(parts)
}

fn waiting(app: &App) -> bool {
    !app.state::<State>().attachments.borrow().is_empty()
}

/// What the conversation is told of a command of the user's, ahead of its result.
pub const RAN: &str = "The user ran `{command}`:";

/// The text for the conversation about `command` and what came of it: the form, and the result
/// behind a line feed when there is one.
pub fn ran(command: &str, result: &str) -> String {
    format!(
        "{}\n{}",
        RAN.replace("{command}", command),
        CODE.replace_all(result, "")
    )
    .trim()
    .to_string()
}

/// A command of the user that the conversation should know of, as `/name arguments`, and what
/// came of it. It is shown as an input with the result under it, and the model gets both with the
/// next message. Asked from outside the session it is only answered: whoever asked reads the
/// result.
pub fn note(app: &App, command: &str, result: &str) -> Result<()> {
    if session::local(app) {
        input::echo(app, command)?;
        chat::record(app, "in", command)?;
        attach(app, json!({"type": "text", "text": ran(command, result)}));
    }
    if !result.is_empty() {
        ui::write(app, result)?;
    }
    Ok(())
}

/// Messages that join the turn behind a step, upon which the model is asked again; `calls` says
/// whether the step called tools. None here.
pub async fn more(app: &App, calls: bool) -> Result<Vec<String>> {
    MORE.call(app, calls, |_, _| Box::pin(async { Ok(Vec::new()) })).await
}

/// The model does this now, such as "Thinking"; "" while it waits for its tools. Nothing here:
/// whoever shows a turn hooks it.
pub fn state(app: &App, text: &str) -> Result<()> {
    STATE.call(app, text.to_string(), |_, _| Ok(()))
}

/// A piece of a reply arrived.
pub fn stream(app: &App, text: &str) -> Result<()> {
    STREAM.call(app, text.to_string(), |_, _| Ok(()))
}

/// A piece of what the model thinks arrived.
pub fn think(app: &App, text: &str) -> Result<()> {
    THINK.call(app, text.to_string(), |_, _| Ok(()))
}

/// A reply of the model is over: its text, or of one that broke off what came of it.
pub fn say(app: &App, text: &str) -> Result<()> {
    SAY.call(app, text.to_string(), |_, _| Ok(()))
}

/// A request to the model was answered, with the tokens the provider counted for it.
pub fn count(app: &App, usage: Settings) -> Result<()> {
    COUNT.call(app, usage, |_, _| Ok(()))
}

/// Keeps what the user said, and what is attached, behind the opening of the conversation. Gives how many
/// messages there were before it. Without a text only what is attached is kept: `/continue` says nothing.
pub fn hear(app: &App, text: &str) -> Result<usize> {
    if messages(app).borrow().is_empty() {
        let opening = opening(app)?; // built once per conversation, and stays as it was sent
        keep(app, opening)?;
    } else {
        renew(app)?;
    }
    let from = messages(app).borrow().len();
    if !text.is_empty() || waiting(app) {
        let said = if text.is_empty() {
            json!([])
        } else {
            content(app, text)?
        };
        keep(app, message("user", take(app, said)))?;
    }
    Ok(from)
}

/// Answers a message: the model is asked, its tools run, and it is asked again until it answers
/// without calling one. Behind it `call.error` says how the turn ended.
pub async fn turn(app: &App, text: &str) -> Result<()> {
    TURN.call(app, text.to_string(), |app, text| {
        Box::pin(async move {
            let from = hear(app, &text)?;
            work(app, move |app| {
                let goal = goal::Goal::begin(app, &text, from);
                Box::pin(async move {
                    let response = tools::receipt::REJECTED.scope(Default::default(), respond(app, goal?));
                    tools::FILE_TURN.scope(waja_util::id::random_hex(12), response).await
                })
            })
            .await
        })
    })
    .await
}

/// Counts the work that runs, and wakes whoever waits in [`ready`] when the outermost ends, also
/// when it fails or is dropped.
struct Depth(Rc<State>);

impl Depth {
    fn enter(state: Rc<State>) -> Depth {
        state.depth.set(state.depth.get() + 1);
        Depth(state)
    }
}

impl Drop for Depth {
    fn drop(&mut self) {
        let depth = self.0.depth.get() - 1;
        self.0.depth.set(depth);
        if depth == 0 {
            self.0.finished.notify_waiters();
        }
    }
}

/// The model works until `job` is done: the steps of a turn. Whoever shows that hooks it; behind
/// it `call.error` says how the work ended, as behind `turn`.
pub async fn work<'a>(app: &'a App, job: impl Fn(&'a App) -> LocalBoxFuture<'a, Result<()>> + 'a) -> Result<()> {
    WORK.call(app, (), move |app, ()| {
        let pending = job(app);
        Box::pin(async move {
            let _depth = Depth::enter(app.state::<State>());
            WORKING.scope((), pending).await
        })
    })
    .await
}

/// The first error of a callback that cannot return one, raised when the work is done.
#[derive(Clone, Default)]
struct Failure(Rc<RefCell<Option<Error>>>);

impl Failure {
    fn keep(&self, result: Result<()>) {
        if let Err(error) = result {
            self.0.borrow_mut().get_or_insert(error);
        }
    }

    fn take(&self) -> Option<Error> {
        self.0.borrow_mut().take()
    }
}

/// Utility calls have their own system message, no tools, no stream to the
/// user and no writes to messages.jsonl. Count every attempt separately.
pub(crate) async fn private_call(app: &App, instructions: &str, input: &str) -> Result<Option<String>> {
    let request = vec![message("system", json!(instructions)), message("user", json!(input))];
    private_ask(app, request, vec![]).await
}

/// As [`private_call`], with a whole request. Its tools are there to be the same as in another
/// request; a reply that calls one is no answer.
async fn private_ask(app: &App, request: Vec<Message>, tools: Vec<Value>) -> Result<Option<String>> {
    if kernel::cancel(app).is_cancelled() {
        return Err(Error::Interrupted { partial: None });
    }
    let response = llm::complete(app, Rc::new(RefCell::new(request)), Some(Rc::new(|_| {})), tools).await?;
    count(app, llm::usage(app))?;
    if kernel::cancel(app).is_cancelled() {
        return Err(Error::Interrupted { partial: None });
    }
    if response
        .get("tool_calls")
        .is_some_and(|v| !v.is_null() && !v.as_array().is_some_and(Vec::is_empty))
    {
        return Ok(None);
    }
    Ok(response
        .get("content")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned))
}

async fn join_inputs(app: &App, calls: bool) -> Result<bool> {
    let joined = more(app, calls).await?;
    for text in &joined {
        let said = content(app, text)?;
        keep(app, message("user", said))?;
    }
    Ok(!joined.is_empty())
}

/// Asks the model, runs the tools it calls, and asks it again until it answers without calling
/// one.
async fn respond(app: &App, mut goal: Option<goal::Goal>) -> Result<()> {
    let mut cuts = 0;
    let mut retry_overflow = false;
    let mut unfinished = unfinished::Row::default();
    let mut repeats = repeats::Repeats::default();
    let mut format = structured::Format::current(app)?;
    let mut steps = steps::Steps::current(app)?;
    loop {
        if let Some(error) = steps.spent() {
            return Err(error);
        }
        if goal.is_some() {
            goal::Goal::check(app)?;
        }
        let mut schemas = tools::schemas(app)?;
        if schemas.iter().any(|t| t["function"]["name"] == "memory")
            && let Err(error @ Error::Interrupted { .. }) = tools::memory::maintain(app, false).await
        {
            return Err(error);
        }
        let mut budget = compaction::Budget::new(app, &mut schemas).await;
        let mut guidance = budget.guidance(app, &schemas)?;
        if let Some(format) = &format {
            format.prepare(&mut schemas, &mut guidance);
        }
        let reminder = goal.as_ref().map(|g| g.reminder(app)).transpose()?;
        let nudges = [unfinished.nudge(), repeats.nudge(), steps.nudge(format.is_some())];
        let nudges = nudges.into_iter().flatten().map(str::to_owned);
        let reminder = reminder
            .into_iter()
            .chain(nudges)
            .reduce(|all, next| format!("{all}\n\n{next}"));
        budget.reserve(guidance.len() + reminder.as_ref().map_or(0, String::len));
        let reduced = budget.prepare(app, &schemas, &guidance, retry_overflow).await?;
        if goal.is_some() {
            goal::Goal::check(app)?;
        }
        state(app, "Thinking")?;
        let said = Rc::new(RefCell::new(String::new()));
        let failure = Failure::default();
        // A goal may reject a draft or need another round. Never stream a
        // candidate as though it were the verified final answer.
        let sink: TextSink = if goal.is_some() || format.is_some() {
            Rc::new(|_| {})
        } else {
            let (app, said, failure) = (app.rc(), said.clone(), failure.clone());
            Rc::new(move |text: &str| {
                said.borrow_mut().push_str(text);
                failure.keep(stream(&app, text));
            })
        };
        // A thought is told as one, also that of a goal: nobody takes it for the answer.
        let thoughts: TextSink = {
            let (app, failure) = (app.rc(), failure.clone());
            Rc::new(move |text: &str| failure.keep(think(&app, text)))
        };
        let (prompt, omitted) = budget.project(app, &schemas, &guidance, reminder.as_deref(), false);
        inspect::remember(app, &budget, &prompt, &schemas, omitted);
        let shape = compaction::shape(&schemas, &guidance);
        let asked = llm::Complete {
            messages: prompt,
            tools: schemas,
            on_text: Some(sink),
            on_thought: Some(thoughts),
        };
        let asked = llm::complete_with(app, asked).await;
        let asked = match failure.take() {
            Some(error) => Err(error),
            None => asked,
        };
        let arrived = std::mem::take(&mut *said.borrow_mut());
        let mut answer = match asked {
            Ok(answer) => answer,
            Err(error)
                if !reduced
                    && !retry_overflow
                    && arrived.is_empty()
                    && compaction::overflow(&error)
                    && budget.can_reduce(app, true) =>
            {
                retry_overflow = true;
                continue;
            }
            Err(error @ (Error::Unavailable(_) | Error::Io(_))) if !arrived.is_empty() && cuts < CUTS => {
                cuts += 1;
                say(app, &arrived)?; // the piece stays on screen, and the whole reply is asked for again
                llm::waiting(app, &error)?;
                continue;
            }
            Err(error) => {
                if !arrived.is_empty() {
                    keep(app, message("assistant", Value::String(arrived)))?; // what arrived stays on screen, so it is kept
                }
                return Err(error);
            }
        };
        cuts = 0;
        retry_overflow = false;
        steps.take();
        let usage = llm::usage(app);
        let truncated = llm::truncated(app);
        budget.observe(app, shape, &usage);
        count(app, usage)?;
        let mut calls = match answer.get("tool_calls") {
            Some(Value::Array(calls)) => calls.clone(),
            _ => Vec::new(),
        };
        if let Some(format) = &mut format
            && !format.accept(&mut answer, &mut calls)?
        {
            continue;
        }
        // a result that was found valid is whole, whatever the provider says of its end
        let truncated = truncated && !(format.is_some() && calls.is_empty());
        unfinished.observe(&answer, &calls, truncated, goal.is_some());
        if unfinished.dropped() {
            if goal.is_some() {
                goal::Goal::check(app)?;
            }
            if join_inputs(app, false).await? {
                unfinished = unfinished::Row::default();
                steps.restart();
            } else if let Some(error) = unfinished.failure() {
                return Err(error);
            }
            continue;
        }
        if let Some(goal) = &mut goal {
            goal::Goal::check(app)?;
            if calls.is_empty() {
                if join_inputs(app, false).await? {
                    steps.restart();
                    continue;
                }
                let draft = answer.get("content").and_then(Value::as_str).unwrap_or_default();
                let action = goal.review(app, draft, budget.limit()).await?;
                goal::Goal::check(app)?;
                // A result received during review supersedes its verdict.
                if join_inputs(app, false).await? {
                    steps.restart();
                    continue;
                }
                let (final_answer, complete) = match action {
                    goal::Action::Continue => continue,
                    goal::Action::Done => (draft.to_owned(), true),
                    goal::Action::Pause(reason) => (reason, false),
                };
                keep(app, message("assistant", json!(final_answer)))?;
                if complete {
                    goal.finish(app)?;
                }
                state(app, "")?;
                return say(app, &final_answer);
            }
        }
        let refusal = steps.refusal();
        // from the moment the answer is in the conversation, every one of its calls gets a result
        let begun = keep(app, answer.clone()).and_then(|()| {
            if let Some(text) = answer
                .get("content")
                .and_then(Value::as_str)
                .filter(|text| !text.is_empty())
            {
                say(app, text)?;
            }
            state(app, "")?;
            tools::group(app, if refusal.is_some() { 0 } else { calls.len() })
        });
        if let Err(error) = begun {
            if holds(app, &calls) {
                let ended = format!("Error: {error}");
                for call in &calls {
                    let _ = keep_result(app, result(call, ended.clone())); // the error that ended the step is the one told
                }
            }
            return Err(error);
        }
        // all at the same time in this task, each to its end: every call keeps a result, in the order asked
        let results = match refusal {
            Some(text) => calls
                .iter()
                .map(|_| (Ok(text.clone()), Recorded::from(StepState::Skipped)))
                .collect(),
            None => {
                let runnable = unfinished.runnable(&calls);
                join_all(runnable.into_iter().map(|call| async move {
                    let (ran, step) = tools::run_step(app, call).await;
                    let recorded = step.map_or(Recorded::from(StepState::Unknown), |step| Recorded {
                        state: step.outcome(),
                        calls: step.kept_calls(),
                        diff: step.diff.take(),
                        turn: step.turn.take(),
                    });
                    (ran, recorded)
                }))
                .await
            }
        };
        let mut exit = None;
        let mut unkept = None;
        let mut steps_ended = Vec::with_capacity(calls.len());
        let mut brought = Vec::with_capacity(calls.len());
        for (call, (ran, recorded)) in calls.iter().zip(results) {
            steps_ended.push(recorded);
            let kept = match ran {
                Ok(text) => text,
                Err(Error::Interrupted { .. }) => tools::INTERRUPTED.to_string(),
                Err(error) => {
                    let text = format!("Error: {error}");
                    if let Error::Exit(code) = error {
                        exit = Some(code);
                    }
                    text
                }
            };
            brought.push(kept.clone());
            if let Err(error) = keep_result(app, result(call, kept)) {
                unkept.get_or_insert(error);
            }
        }
        repeats.observe(&answer, &calls, &brought);
        if let Some(code) = exit {
            return Err(Error::Exit(code));
        }
        if let Some(error) = unkept {
            return Err(error);
        }
        if !steps_ended.is_empty() && chat::saved(app) {
            // Display metadata must never interrupt an otherwise successful turn.
            let _ = record_steps(app, &steps_ended);
        }
        if kernel::cancel(app).is_cancelled() {
            return Err(Error::Interrupted { partial: None });
        }
        if waiting(app) {
            keep(app, message("user", take(app, json!([]))))?; // what the tools attached comes behind all their results
        }
        let joined = join_inputs(app, !calls.is_empty()).await?;
        if joined {
            unfinished = unfinished::Row::default();
            repeats = repeats::Repeats::default();
            steps.restart();
        } else if let Some(error) = unfinished.failure().or_else(|| repeats.failure()) {
            return Err(error);
        } else if calls.is_empty() && unfinished.nudge().is_none() {
            return Ok(());
        }
    }
}

const STEPS: &str = "step-states.jsonl";

/// How the step of a call ended, and what it called if it was a script. The conversation has neither.
#[derive(Clone, Debug, PartialEq)]
pub struct Recorded {
    pub state: StepState,
    pub calls: Vec<Call>,
    /// What it did to files, as a patch.
    pub diff: String,
    /// The turn that it changed files in.
    pub turn: String,
}

impl From<StepState> for Recorded {
    fn from(state: StepState) -> Self {
        Self {
            state,
            calls: vec![],
            diff: String::new(),
            turn: String::new(),
        }
    }
}

/// Keep outcomes out of provider messages. IDs can repeat even in one response,
/// so bind a batch to the saved assistant call list and its ordered tool replies.
fn record_steps(app: &App, states: &[Recorded]) -> Result<()> {
    let all = messages(app);
    let all = all.borrow();
    let Some(at) = all.len().checked_sub(states.len() + 1) else {
        return Ok(());
    };
    let hash = sha256_hex(&serde_json::to_vec(&all[at..])?);
    let codes: Vec<&str> = states.iter().map(|step| step.state.code()).collect();
    let mut line = json!({"version":1, "at":at, "hash":hash, "states":codes});
    if states.iter().any(|step| !step.calls.is_empty()) {
        let calls = |step: &Recorded| step.calls.iter().map(Call::value).collect::<Vec<_>>();
        line["calls"] = states.iter().map(calls).collect::<Vec<_>>().into();
    }
    if states.iter().any(|step| !step.diff.is_empty()) {
        line["diffs"] = states.iter().map(|step| step.diff.as_str()).collect::<Vec<_>>().into();
    }
    if states.iter().any(|step| !step.turn.is_empty()) {
        line["turns"] = states.iter().map(|step| step.turn.as_str()).collect::<Vec<_>>().into();
    }
    append_line(&chat::folder(app, "")?.join(STEPS), &line.to_string())
}

/// One state per message, with Unknown for legacy, replaced or incomplete batches.
pub fn step_states(file: &Path, all: &[Message]) -> Vec<StepState> {
    recorded(file, all).into_iter().map(|step| step.state).collect()
}

/// What was recorded of each message.
pub fn recorded(file: &Path, all: &[Message]) -> Vec<Recorded> {
    #[derive(serde::Deserialize)]
    struct Batch {
        #[serde(default)]
        version: u8,
        at: usize,
        hash: String,
        states: Vec<String>,
        /// What the script of each step called.
        #[serde(default)]
        calls: Vec<Vec<Value>>,
        /// What each step did to files.
        #[serde(default)]
        diffs: Vec<String>,
        /// In which turn each step changed them.
        #[serde(default)]
        turns: Vec<String>,
    }

    let mut states = vec![Recorded::from(StepState::Unknown); all.len()];
    let Ok(log) = fs::read_to_string(file.with_file_name(STEPS)) else {
        return states;
    };
    for batch in log.lines().filter_map(|s| serde_json::from_str::<Batch>(s).ok()) {
        let Some(end) = batch.at.checked_add(batch.states.len()) else {
            continue;
        };
        let Some(rows) = all.get(batch.at..=end) else { continue };
        if role(&rows[0]) != "assistant"
            || rows[1..].iter().any(|m| role(m) != "tool")
            || !serde_json::to_vec(rows).is_ok_and(|bytes| sha256_hex(&bytes) == batch.hash)
        {
            continue;
        }
        for (offset, code) in batch.states.iter().enumerate() {
            // Before explicit stops, the terminal appended this exact final
            // line to interrupted output and stored "failed". Only recover it
            // for a verified legacy batch. New statuses never depend on output.
            let state = StepState::parse(code);
            let legacy_stop = batch.version == 0
                && state == StepState::Failed
                && rows[0]
                    .get("tool_calls")
                    .is_some_and(|calls| calls[offset]["function"]["name"] == "terminal")
                && rows[1 + offset]
                    .get("content")
                    .and_then(Value::as_str)
                    .is_some_and(|s| s.rsplit('\n').next() == Some(tools::INTERRUPTED));
            let calls = batch.calls.get(offset).into_iter().flatten();
            states[batch.at + 1 + offset] = Recorded {
                state: if legacy_stop { StepState::Stopped } else { state },
                calls: calls.filter_map(|call| Call::read(call).ok()).collect(),
                diff: batch.diffs.get(offset).cloned().unwrap_or_default(),
                turn: batch.turns.get(offset).cloned().unwrap_or_default(),
            };
        }
    }
    states
}

/// Keeps the result of a call; when that fails it is still in the conversation in memory, and the
/// error is returned.
fn keep_result(app: &App, result: Message) -> Result<()> {
    let kept = keep(app, result.clone());
    if kept.is_err() {
        let id = result.get("tool_call_id").cloned();
        let all = messages(app);
        let missing = !all
            .borrow()
            .iter()
            .any(|message| role(message) == "tool" && message.get("tool_call_id") == id.as_ref());
        if missing {
            all.borrow_mut().push(result);
        }
    }
    kept
}

/// Whether an answer with these calls is in the conversation in memory.
fn holds(app: &App, calls: &[Value]) -> bool {
    if calls.is_empty() {
        return false;
    }
    let all = messages(app);
    let all = all.borrow();
    all.iter()
        .rev()
        .find(|message| role(message) == "assistant")
        .and_then(|message| message.get("tool_calls"))
        .and_then(Value::as_array)
        .is_some_and(|found| found.as_slice() == calls)
}

/// How deep the work on the conversation is nested now: 0 when none runs.
pub(crate) fn depth(app: &App) -> u32 {
    app.state::<State>().depth.get()
}

/// Waits until no turn and no other work runs, before the next message is taken.
pub async fn ready(app: &App) -> Result<()> {
    let state = app.state::<State>();
    loop {
        if let Some(turn) = kernel::turn(app).filter(|turn| !turn.is_done()) {
            turn.wait().await;
            continue;
        }
        let finished = state.finished.notified();
        tokio::pin!(finished);
        finished.as_mut().enable();
        if state.depth.get() == 0 {
            return Ok(());
        }
        finished.await;
    }
}

/// Only the task that works on the conversation may change it.
pub fn idle(app: &App) -> Result<()> {
    if kernel::busy(app) && !kernel::in_turn() {
        return Err(Error::Runtime(
            "A message is being answered. Press Ctrl+C to interrupt it first.".into(),
        ));
    }
    if app.state::<State>().depth.get() > 0 && WORKING.try_with(|()| ()).is_err() {
        return Err(Error::Runtime("The agent is working on the conversation".into()));
    }
    Ok(())
}

/// A reload leaves the conversation whole and told of it; whether it goes on with the answer that
/// runs, afterwards.
fn reloading(app: &App) -> Result<bool> {
    if !chat::saved(app) {
        return Ok(false);
    }
    note(app, "/reload", RELOADED)?;
    let (calls, answered) = {
        let all = messages(app);
        let all = all.borrow();
        let last = all.iter().rev().find(|message| role(message) == "assistant");
        let calls = match last.and_then(|message| message.get("tool_calls")) {
            Some(Value::Array(calls)) => calls.clone(),
            _ => Vec::new(),
        };
        let answered: Vec<Value> = all
            .iter()
            .filter_map(|message| message.get("tool_call_id").cloned())
            .collect();
        (calls, answered)
    };
    for cut in calls {
        // the calls that run now end with the process
        if !answered.contains(&cut["id"]) {
            keep(
                app,
                result(&cut, format!("[{RELOADED}. What the tools had running has ended.]")),
            )?;
        }
    }
    if waiting(app) {
        keep(app, message("user", take(app, json!([]))))?;
    }
    Ok(kernel::busy(app))
}

/// The model is asked again without a message: after an interruption, or in a chat that was
/// resumed. Without arguments it is the user's own, and the conversation is told so.
pub async fn go_on(app: &App, args: &str) -> Result<()> {
    GO_ON
        .call(app, args.to_string(), |app, args| {
            Box::pin(async move {
                idle(app)?;
                if messages(app).borrow().is_empty() {
                    return Err(Error::Runtime("There is no conversation to go on with".into()));
                }
                if args.is_empty() {
                    note(app, "/continue", "")?; // after a reload the conversation says what happened
                }
                kernel::answer(app, "", false).await?;
                Ok(())
            })
        })
        .await
}

/// The messages in the file of a chat, and whether the file ends in a line feed; none when there is
/// no file. A last line that does not parse and has no line feed was torn as the process that wrote
/// it ended, or is still being written: it is left out. Any other line that is no message is an
/// error. Nothing is changed.
pub fn stored(file: &Path, id: &str) -> Result<(Vec<Message>, bool)> {
    let bytes = match fs::read(file) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok((Vec::new(), true)),
        Err(error) => return Err(error.into()),
    };
    let invalid = || Error::Runtime(format!("Invalid messages for chat {id}"));
    // up to the last line feed the file is whole and must be text; only what is behind it may be
    // cut, also inside a character
    let end = bytes.iter().rposition(|byte| *byte == b'\n').map_or(0, |at| at + 1);
    let (head, tail) = bytes.split_at(end);
    let head = std::str::from_utf8(head).map_err(|_| invalid())?;
    let mut loaded = Vec::new();
    for piece in head.split('\n').filter(|piece| !piece.is_empty()) {
        loaded.push(parsed(piece).ok_or_else(invalid)?);
    }
    // behind the last line feed: a line that is whole stays, a torn one is left out
    let last = std::str::from_utf8(tail)
        .ok()
        .filter(|text| serde_json::from_str::<Value>(text).is_ok());
    if let Some(last) = last {
        loaded.push(parsed(last).ok_or_else(invalid)?);
    }
    Ok((loaded, tail.is_empty()))
}

/// A line as a message.
fn parsed(line: &str) -> Option<Message> {
    match serde_json::from_str::<Value>(line) {
        Ok(Value::Object(message))
            if message.get("role").is_some_and(Value::is_string) && message.contains_key("content") =>
        {
            Some(message)
        }
        _ => None,
    }
}

/// After a chat is loaded: its conversation, repaired where the process that wrote it ended in
/// the middle. With `check` it is only validated.
fn read(app: &App, load: &chat::Load) -> Result<()> {
    let id = load.id.as_str();
    let file = chat::folder(app, id)?.join("messages.jsonl");
    if !file.is_file() {
        return Ok(());
    }
    let (loaded, whole) = stored(&file, id)?;
    if load.check {
        return Ok(());
    }
    let (repaired, added) = answer_every_call(loaded);
    if added || !whole {
        let text: String = repaired
            .iter()
            .map(|message| chat::line(&Value::Object(message.clone())))
            .collect();
        write_atomic(&file, text.as_bytes())?;
    }
    compaction::restore(app, &file, &repaired);
    *messages(app).borrow_mut() = repaired;
    Ok(())
}

/// The messages with a result for every call that has none among the results that follow it;
/// whether any was added.
fn answer_every_call(loaded: Vec<Message>) -> (Vec<Message>, bool) {
    let mut repaired = Vec::with_capacity(loaded.len());
    let mut added = false;
    let mut rest = loaded.into_iter().peekable();
    while let Some(next) = rest.next() {
        let calls = match (role(&next), next.get("tool_calls")) {
            ("assistant", Some(Value::Array(calls))) => calls.clone(),
            _ => Vec::new(),
        };
        repaired.push(next);
        let mut answered = Vec::new();
        while let Some(result) = rest.next_if(|message| role(message) == "tool") {
            answered.push(result.get("tool_call_id").cloned().unwrap_or(Value::Null));
            repaired.push(result);
        }
        for call in calls {
            if !answered.contains(&call["id"]) {
                repaired.push(result(&call, ENDED.into()));
                added = true;
            }
        }
    }
    (repaired, added)
}
