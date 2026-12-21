//! Tools: what the model can call. An extension adds one with [`register`]; every call is a
//! step, which begins and ends.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use futures_util::future::LocalBoxFuture;
use serde_json::{Value, json};
use tokio::time::Instant;
use waja_core::App;
use waja_core::config::Settings;
use waja_core::hooks::{AsyncPoint, Extras, Plugin, Point, Setup};
use waja_protocol::StepState as Outcome;
use waja_util::text::shorten;
use waja_util::{Error, Result};

/// Characters of a result the model gets; of more, the start and the end.
pub const LIMIT: usize = 20_000;
/// Ends the result of a call that was cut off, behind what it had so far.
pub const INTERRUPTED: &str = "[Interrupted by the user]";

/// A permission decision made before execution. Tool output is untrusted and
/// cannot be used to distinguish one of these from a real failure.
#[derive(Clone, Copy)]
pub enum Prevention {
    Skipped,
    Blocked,
}

/// What a tool returns: the text for the model and how it went.
#[derive(Clone, Default)]
pub struct ToolResult {
    /// For the model.
    pub text: String,
    /// `Some(false)`: unsuccessful. `None`: it goes on, such as a command still running; this is
    /// what `Default` gives, so a result built by hand says how it went.
    pub ok: Option<bool>,
    pub prevented: Option<Prevention>,
    /// The tool ran and returned useful but incomplete data despite an unsuccessful exit.
    pub partial: bool,
    /// Free space for extensions.
    pub extras: Extras,
}

impl ToolResult {
    /// A result that went well.
    pub fn text(text: impl Into<String>) -> Self {
        ToolResult {
            text: text.into(),
            ok: Some(true),
            ..Self::default()
        }
    }

    pub fn skipped(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            ok: Some(false),
            prevented: Some(Prevention::Skipped),
            ..Self::default()
        }
    }

    pub fn blocked(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            ok: Some(false),
            prevented: Some(Prevention::Blocked),
            ..Self::default()
        }
    }
}

/// One call of a tool as it is shown and told: running, then ended.
pub struct StepState {
    /// Counts from 1 in an app; a front end shows steps by it.
    pub id: u64,
    /// The call in a few words, on one line.
    pub text: String,
    /// The name of the tool whose call it is.
    pub tool: String,
    pub ok: Cell<Option<bool>>,
    /// More precise status for a FINISH hook with Some(false).
    unsuccessful: Cell<Outcome>,
    pub began: Instant,
    /// Once it ended.
    pub took: Cell<Option<Duration>>,
    /// What the tool returned, once it ended.
    pub output: RefCell<String>,
    /// Free space for extensions.
    pub extras: RefCell<Extras>,
}

impl StepState {
    /// A supervisor can also finish a step directly, outside the tool runner.
    pub fn mark_stopped(&self) {
        self.unsuccessful.set(Outcome::Stopped);
    }

    /// Shared by the live FINISH hook and the transcript writer.
    pub fn outcome(&self) -> Outcome {
        match self.ok.get() {
            Some(true) => Outcome::Ok,
            Some(false) => self.unsuccessful.get(),
            None => Outcome::Open,
        }
    }
}

pub type Step = Rc<StepState>;

/// The steps this app began so far.
#[derive(Default)]
struct Count(Cell<u64>);

tokio::task_local! {
    /// The step of the call that runs in this task.
    static CURRENT: Step;
}

/// The step of the tool call the running code belongs to, also in a hook of [`INVOKE`];
/// `None` outside a call.
pub fn step() -> Option<Step> {
    CURRENT.try_with(Step::clone).ok()
}

/// A tool's function: receives the arguments the model gave. A long call watches
/// `kernel::cancel(app)` and returns `Err(Error::Interrupted { partial })` when it is set.
pub type ToolFn = for<'a> fn(&'a App, Settings) -> LocalBoxFuture<'a, Result<ToolResult>>;

#[derive(Clone)]
pub struct Tool {
    pub name: String,
    pub description: String,
    /// JSON schema of the arguments.
    pub parameters: Value,
    pub run: ToolFn,
}

pub const LIST_TOOLS: Point<(), Vec<Tool>> = Point::new("extensions.tools.list_tools");
pub const TITLE: Point<(String, Settings), String> = Point::new("extensions.tools.title");
pub const START: Point<(String, String), Option<Step>> = Point::new("extensions.tools.start");
pub const FINISH: Point<(Step, Option<bool>), ()> = Point::new("extensions.tools.finish");
pub const GROUP: Point<usize, ()> = Point::new("extensions.tools.group");
/// The arguments are the name of the tool and what the model gave it.
pub const INVOKE: AsyncPoint<(String, Settings), ToolResult> = AsyncPoint::new("extensions.tools.invoke");
pub const RUN: AsyncPoint<Value, String> = AsyncPoint::new("extensions.tools.run");

pub const PLUGIN: Plugin = Plugin { id: "tools", setup };

fn setup(_setup: &mut Setup) -> Result<()> {
    Ok(())
}

/// Adds a tool to `list_tools`. One that is already there under the name is replaced in its
/// place. `make` runs on every listing; its error is the error of the call.
pub fn register(setup: &mut Setup, make: fn(&App) -> Result<Tool>) {
    setup.after(&LIST_TOOLS, 0, move |app, call| {
        if call.error.is_some() {
            return Ok(());
        }
        let tool = make(app)?;
        let list = call.result.get_or_insert_with(Vec::new);
        match list.iter_mut().find(|found| found.name == tool.name) {
            Some(slot) => *slot = tool,
            None => list.push(tool),
        }
        Ok(())
    });
}

/// All tools, in the order they were added. Extensions add theirs to the result.
pub fn list_tools(app: &App) -> Result<Vec<Tool>> {
    LIST_TOOLS.call(app, (), |_, ()| Ok(Vec::new()))
}

/// The tools the way chat completions takes them in `tools`.
pub fn schemas(app: &App) -> Result<Vec<Value>> {
    Ok(list_tools(app)?
        .into_iter()
        .map(|tool| {
            json!({"type": "function", "function": {
                "name": tool.name, "description": tool.description, "parameters": tool.parameters}})
        })
        .collect())
}

/// A call in a few words for the user: its text arguments, or the name of the tool when it has none.
pub fn title(app: &App, name: &str, args: &Settings) -> Result<String> {
    TITLE.call(app, (name.to_string(), args.clone()), |_, (name, args)| {
        let words: Vec<&str> = args
            .values()
            .filter_map(Value::as_str)
            .filter(|text| !text.is_empty())
            .collect();
        Ok(if words.is_empty() { name } else { words.join(" ") })
    })
}

/// A character that Python's `str.split()` splits on.
fn is_space(c: char) -> bool {
    c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c)
}

/// A character that is not printed: a control character or an invisible one.
fn is_hidden(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{ad}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{2064}' | '\u{feff}')
}

/// A text as one line: white space collapsed, control characters as `^C` (or `\x9b` beyond
/// ASCII), characters that do not print dropped.
pub fn flat(text: &str) -> String {
    let words: Vec<&str> = text.split(is_space).filter(|word| !word.is_empty()).collect();
    words
        .join(" ")
        .chars()
        .flat_map(|c| {
            let code = c as u32;
            let shown = match code {
                0..0x20 | 0x7f => format!("^{}", char::from_u32(code ^ 64).unwrap_or('?')),
                0x80..0xa0 => format!("\\x{code:02x}"),
                _ => c.to_string(),
            };
            shown.chars().collect::<Vec<_>>()
        })
        .filter(|c| !is_hidden(*c))
        .collect()
}

/// A step of that tool begins. Its text is one line ([`flat`]).
pub fn start(app: &App, text: &str, tool: &str) -> Result<Step> {
    let made = START.call(app, (text.to_string(), tool.to_string()), |app, (text, tool)| {
        let count = app.state::<Count>();
        count.0.set(count.0.get() + 1);
        Ok(Some(Rc::new(StepState {
            id: count.0.get(),
            text: flat(&text),
            tool,
            ok: Cell::new(None),
            unsuccessful: Cell::new(Outcome::Failed),
            began: Instant::now(),
            took: Cell::new(None),
            output: RefCell::new(String::new()),
            extras: RefCell::new(Extras::new()),
        })))
    })?;
    made.ok_or_else(|| Error::Runtime("A step was not started".into()))
}

/// A step ended, well or not; with `None` it is left going on.
pub fn finish(app: &App, step: &Step, ok: Option<bool>) -> Result<()> {
    FINISH.call(app, (step.clone(), ok), |_, (step, ok)| {
        step.ok.set(ok);
        step.took.set(Some(step.began.elapsed()));
        Ok(())
    })
}

/// The next `count` steps run at the same time, as the calls of one answer do. Nothing here:
/// whoever shows steps hooks it.
pub fn group(app: &App, count: usize) -> Result<()> {
    GROUP.call(app, count, |_, _| Ok(()))
}

/// Calls a tool with the arguments the model gave. An extension asks first, changes them, or
/// answers in its place. It waits for the tool to end; a tool watches the cancel flag itself.
pub async fn invoke(app: &App, name: &str, args: Settings) -> Result<ToolResult> {
    INVOKE
        .call(app, (name.to_string(), args), |app, (name, args)| {
            Box::pin(invoke_tool(app, name, args))
        })
        .await
}

async fn invoke_tool(app: &App, name: String, args: Settings) -> Result<ToolResult> {
    let tools = list_tools(app)?;
    match tools.iter().find(|tool| tool.name == name) {
        Some(tool) => (tool.run)(app, args).await,
        None => Err(unknown(&name, &tools)),
    }
}

fn unknown(name: &str, tools: &[Tool]) -> Error {
    let names: Vec<&str> = tools.iter().map(|tool| tool.name.as_str()).collect();
    Error::Lookup(format!("Unknown tool '{name}'. The tools are: {}", names.join(", ")))
}

/// Runs one tool call of the model as a step; the result as text, also when it failed. A call
/// that was cut off still has a result: what the tool had so far and [`INTERRUPTED`].
pub async fn run(app: &App, call: Value) -> Result<String> {
    run_recorded(app, call).await.0
}

/// Keep the RUN hook's string contract. Each parallel call owns its outcome,
/// even if call IDs repeat or the calls finish in a different order.
pub(crate) async fn run_recorded(app: &App, call: Value) -> (Result<String>, Outcome) {
    let outcome = Cell::new(Outcome::Unknown);
    let result = RUN
        .call(app, call, |app, call| Box::pin(run_call(app, call, &outcome)))
        .await;
    (result, outcome.get())
}

async fn attempt(app: &App, call: &Value, step: &mut Option<Step>) -> Result<ToolResult> {
    let function = &call["function"];
    let name = function["name"].as_str().unwrap_or_default();
    let tools = list_tools(app)?;
    if !tools.iter().any(|tool| tool.name == name) {
        return Err(unknown(name, &tools));
    }
    let raw = match &function["arguments"] {
        Value::Null => "",
        Value::String(text) => text,
        _ => return Err(Error::Runtime("The arguments are not a JSON string".into())),
    };
    let args = match serde_json::from_str::<Value>(if raw.is_empty() { "{}" } else { raw })? {
        Value::Object(args) => args,
        _ => return Err(Error::Runtime("The arguments are not a JSON object".into())),
    };
    let text = title(app, name, &args)?;
    let started = start(app, &text, name)?;
    *step = Some(started.clone());
    CURRENT.scope(started, invoke(app, name, args)).await
}

async fn run_call(app: &App, call: Value, outcome: &Cell<Outcome>) -> Result<String> {
    let mut step = None;
    let result = attempt(app, &call, &mut step).await;
    if let Err(error @ Error::Exit(_)) = result {
        return Err(error);
    }
    let step = match step {
        Some(step) => step,
        None => {
            let name = call["function"]["name"].as_str().unwrap_or_default();
            start(app, if name.is_empty() { "?" } else { name }, "")?
        }
    };
    let (text, ok) = match result {
        Ok(result) => {
            step.unsuccessful.set(match result.prevented {
                Some(Prevention::Skipped) => Outcome::Skipped,
                Some(Prevention::Blocked) => Outcome::Blocked,
                None if result.partial => Outcome::Partial,
                None => Outcome::Failed,
            });
            (result.text, result.ok)
        }
        Err(Error::Interrupted { partial }) => {
            step.mark_stopped();
            let text = match partial {
                Some(Value::String(so_far)) if !so_far.is_empty() => format!("{so_far}\n{INTERRUPTED}"),
                _ => INTERRUPTED.to_string(),
            };
            (text, Some(false))
        }
        Err(error) => (format!("Error: {error}"), Some(false)),
    };
    *step.output.borrow_mut() = text.clone();
    finish(app, &step, ok)?;
    outcome.set(step.outcome());
    Ok(shorten(&text, LIMIT))
}
