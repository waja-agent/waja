//! The turns of [`front`](crate::front), and what the front end is told of them: that one begins
//! and why, what the model says, the steps it takes, and how the turn ended.
//!
//! A message sent while a turn runs waits in a queue. It joins that turn behind a step
//! ([`agent::MORE`]), and what no turn has read makes a turn of its own ([`follow`]).

mod files;

use std::cell::{Cell, RefCell};

use futures_util::FutureExt;
use serde_json::{Value, json};
use tokio::sync::Notify;
use waja_core::App;
use waja_core::hooks::Setup;
use waja_core::kernel::{self, Outcome, Turn};
use waja_ext::{agent, chat, gate, llm, tools};
use waja_protocol::{Compose, FromWaja, Hint, Mode, Step, StepState, Why};
use waja_util::text::shorten;
use waja_util::{Error, Result};

use crate::front::{FIRST, LAST, PLUGIN, or_bad, serving, tell};

#[derive(Default)]
struct State {
    /// The turn the front end was told of last, until it is told how that one ended.
    told: RefCell<Option<Told>>,
    /// The messages that no turn has read yet, in the order they were sent.
    queue: RefCell<Vec<Message>>,
    /// Woken when one more waits there.
    queued: Notify,
    /// How many turns were told of so far.
    began: Cell<u64>,
}

/// A turn the front end was told of.
struct Told {
    options: Compose,
    turn: Turn,
    /// The message it was started with, until it enters the conversation. If it never does, it goes
    /// with the turn.
    message: Option<Message>,
    /// How many messages at the front of the queue were handed to it and have not entered yet.
    joining: usize,
}

/// A message on its way to the model. It is known again by its text, as a hook may have the content
/// of another text made in the same turn.
#[derive(Clone)]
pub(crate) struct Message {
    options: Compose,
    text: String,
    /// The parts that the model gets beside the text.
    beside: Vec<Value>,
    /// The numbers of the messages that waited in the queue, to be told as read.
    ids: Vec<u64>,
}

impl Message {
    pub(crate) async fn new(text: String, hints: &[Hint], mut compose: Compose) -> Result<Message> {
        let words: Vec<String> = hints
            .iter()
            .map(|hint| format!("{} = {}", hint.said, hint.means))
            .collect();
        let mut beside = if words.is_empty() {
            Vec::new()
        } else {
            let said = format!("Words in this message, as the user defines them: {}", words.join("; "));
            vec![json!({"type": "text", "text": said})]
        };
        let ids = Vec::new();
        let mode = compose.mode;
        let files = std::mem::take(&mut compose.files);
        if !files.is_empty() {
            beside.extend(
                tokio::task::spawn_blocking(move || files::parts(files))
                    .await
                    .map_err(|e| Error::Runtime(e.to_string()))??,
            );
        }
        let instruction = match mode {
            Mode::Build => None,
            Mode::Plan => Some(
                "Plan mode for this request. Provide a concrete plan, constraints, risks and verification steps. Do not execute changes. Ask for missing information if needed.",
            ),
            Mode::Goal => Some(
                "Goal mode for this request. Define measurable success criteria, work towards them, verify results, and correct gaps before finishing. Report evidence or concrete blockers. Respect scope and approvals.",
            ),
        };
        if let Some(text) = instruction {
            beside.push(json!({"type":"text","text":text}));
        }
        Ok(Message {
            options: compose,
            text,
            beside,
            ids,
        })
    }

    /// One message of them all, a blank line between the texts.
    fn joined(messages: Vec<Message>) -> Message {
        let texts: Vec<&str> = messages.iter().map(|message| message.text.as_str()).collect();
        Message {
            options: messages[0].options.clone(),
            text: texts.join("\n\n"),
            ids: messages.iter().flat_map(|message| message.ids.clone()).collect(),
            beside: messages.into_iter().flat_map(|message| message.beside).collect(),
        }
    }
}

/// What a turn is started with.
#[derive(Clone)]
pub(crate) struct Start {
    pub(crate) why: Why,
    pub(crate) message: Option<Message>,
}

tokio::task_local! {
    /// Set around the code that starts a turn for the front end. Without it, it is Waja that does.
    pub(crate) static START: Start;
}

pub(crate) fn options(app: &App) -> Compose {
    app.state::<State>()
        .told
        .borrow()
        .as_ref()
        .map(|t| t.options.clone())
        .unwrap_or_default()
}

pub(crate) fn setup(setup: &mut Setup) -> Result<()> {
    // Scope overrides to the active turn. Keep the provider, credentials and saved default intact.
    setup.after(&llm::CURRENT, LAST, |app, call| {
        if let Some(Some((provider, model))) = call.result.as_mut() {
            let inference = options(app).inference;
            if let Some(id) = inference.model {
                *model = id;
            }
            if provider.api == "chat" {
                if let Some(effort) = inference.effort {
                    provider.body.insert("reasoning_effort".into(), json!(effort));
                }
                if inference.fast {
                    provider.body.insert("service_tier".into(), json!("priority"));
                }
            } else if inference.fast || inference.effort.is_some() {
                return Err(Error::Runtime(
                    "API นี้ไม่รองรับการตั้งค่า Effort หรือ Fast mode ใน Waja".into(),
                ));
            }
        }
        Ok(())
    });
    setup.after(&tools::LIST_TOOLS, LAST, |app, call| {
        if options(app).mode == Mode::Plan
            && let Some(tools) = call.result.as_mut()
        {
            tools.retain(|t| matches!(t.name.as_str(), "delegate" | "delegate_many"));
        }
        Ok(())
    });
    setup.before(&kernel::ANSWER, 0, |app, call| {
        if serving(app) && !call.args.text.starts_with('/') {
            call.args.strict = true; // how the turn failed is told at its end, not written
        }
        Ok(())
    });
    setup.before(&kernel::ANSWERED, FIRST, |app, call| {
        if serving(app) {
            began(app);
            call.result = Some(()); // messages are read while the turn runs
        }
        Ok(())
    });
    // the text a message is known by, ahead of the hooks that change it
    setup.before(&agent::CONTENT, FIRST, |app, call| {
        if serving(app) {
            let text = || call.args.clone().into();
            call.extras.entry(PLUGIN.id).or_insert_with(text);
        }
        Ok(())
    });
    // behind the hooks that make something else of the text
    setup.after(&agent::CONTENT, LAST, |app, call| {
        if call.error.is_none()
            && let Some(text) = call.extras.get(PLUGIN.id).and_then(Value::as_str)
            && let Some(message) = entering(app, text)
        {
            if !message.beside.is_empty() {
                let mut parts = match call.result.take().unwrap_or_default() {
                    Value::Array(parts) => parts,
                    text => vec![json!({"type": "text", "text": text})],
                };
                parts.extend(message.beside);
                call.result = Some(Value::Array(parts));
            }
            read(app, &message.ids);
        }
        Ok(())
    });
    // behind the other hooks, so that an error of theirs leaves the queue as it is; so does a stop
    setup.after(&agent::MORE, LAST, |app, call| {
        if call.error.is_none()
            && !kernel::cancel(app).is_cancelled()
            && let Some(texts) = &mut call.result
        {
            texts.extend(joining(app));
        }
        Ok(())
    });
    setup.after(&agent::STREAM, 0, |app, call| {
        if call.error.is_none() {
            tell(app, || FromWaja::Delta {
                text: call.args.clone(),
            });
        }
        Ok(())
    });
    setup.after(&agent::SAY, 0, |app, call| {
        if call.error.is_none() {
            tell(app, || FromWaja::Assistant {
                text: call.args.clone(),
            });
        }
        Ok(())
    });
    setup.after(&agent::COUNT, 0, |app, call| {
        if call.error.is_none() {
            tell(app, || FromWaja::Usage(call.args.clone()));
        }
        Ok(())
    });
    setup.after(&llm::WAITING, 0, |app, call| {
        if call.error.is_none() {
            tell(app, || FromWaja::Waiting {
                text: call.args.clone(),
            });
        }
        Ok(())
    });
    setup.after(&tools::START, 0, |app, call| {
        if call.error.is_none()
            && let Some(Some(step)) = &call.result
        {
            tell(app, || begun(step));
        }
        Ok(())
    });
    setup.after(&tools::FINISH, 0, |app, call| {
        if call.error.is_none() {
            let (step, ok) = &call.args;
            tell(app, || finished(step, *ok));
        }
        Ok(())
    });
    Ok(())
}

/// Starts a turn and does not wait for its end.
pub(crate) async fn start(app: &App, why: Why, message: Option<Message>) -> Result<()> {
    let text = message.as_ref().map_or(String::new(), |message| message.text.clone());
    let turn = kernel::answer(app, &text, true);
    START.scope(Start { why, message }, turn).await.map(|_| ())
}

/// Leaves a message for the turn that runs, or for the one behind it.
pub(crate) fn queue(app: &App, id: u64, mut message: Message) {
    message.ids = vec![id];
    let state = app.state::<State>();
    state.queue.borrow_mut().push(message);
    state.queued.notify_one();
    tell(app, || FromWaja::Queued { id });
}

/// Whether messages wait that no turn has read.
pub(crate) fn waiting(app: &App) -> bool {
    !app.state::<State>().queue.borrow().is_empty()
}

/// Drops the messages that wait.
pub(crate) fn clear(app: &App) {
    app.state::<State>().queue.take();
}

/// Starts a turn with the messages that the one before left in the queue, however it ended. They are
/// out of the queue by then: when this turn fails as well, they are not tried again. A turn that
/// cannot start at all is told as a `turn` with `why: queue` followed by an `error`, so the front end
/// knows that these messages were dropped. It returns once
/// the program was asked to end, as no turn follows then.
pub(crate) async fn follow(app: &App) -> Result<()> {
    let state = app.state::<State>();
    loop {
        state.queued.notified().await;
        agent::ready(app).await?;
        if kernel::quitting(app) {
            return Ok(());
        }
        // Do not combine a plan with a later request to implement it.
        let left: Vec<_> = {
            let mut queue = state.queue.borrow_mut();
            let count = queue.iter().take_while(|m| m.options == queue[0].options).count();
            queue.drain(..count).collect()
        };
        if waiting(app) {
            state.queued.notify_one();
        }
        if !left.is_empty() {
            let before = state.began.get();
            let started = start(app, Why::Queue, Some(Message::joined(left))).await;
            match started {
                // no turn was told of, so the front end would wait for these messages for ever
                Err(error) if state.began.get() == before && !matches!(error, Error::Exit(_)) => {
                    tell(app, || FromWaja::Turn { why: Why::Queue });
                    tell(app, || FromWaja::Error {
                        text: error.to_string(),
                    });
                }
                started => or_bad(app, started, || None)?,
            }
        }
    }
}

/// A turn begins: the front end is told why, and told how it ended as soon as it did.
fn began(app: &App) {
    let Some(turn) = kernel::turn(app) else { return };
    ended(app); // the one before is over, though its watcher may not have run yet
    let state = app.state::<State>();
    state.began.set(state.began.get() + 1);
    let start = START.try_with(Start::clone).unwrap_or(Start {
        why: Why::Background,
        message: None,
    });
    *app.state::<State>().told.borrow_mut() = Some(Told {
        options: start.message.as_ref().map(|m| m.options.clone()).unwrap_or_default(),
        turn: turn.clone(),
        message: start.message,
        joining: 0,
    });
    tell(app, || FromWaja::Turn { why: start.why });
    let app = app.rc();
    tokio::task::spawn_local(async move {
        turn.wait().await;
        ended(&app);
    });
}

/// The texts of the messages that wait, for the turn to join behind a step. They stay in the queue
/// until each of them enters the conversation, so none is lost when the turn fails before that.
fn joining(app: &App) -> Vec<String> {
    let state = app.state::<State>();
    let mut told = state.told.borrow_mut();
    let Some(told) = told.as_mut() else {
        return Vec::new(); // a turn from before the front end was served
    };
    let queue = state.queue.borrow();
    told.joining = queue.iter().take_while(|m| m.options == told.options).count();
    queue
        .iter()
        .take(told.joining)
        .map(|message| message.text.clone())
        .collect()
}

/// The message that enters the conversation with this text, once: it is handed over, and gone.
fn entering(app: &App, text: &str) -> Option<Message> {
    let state = app.state::<State>();
    let mut told = state.told.borrow_mut();
    let told = told.as_mut()?;
    let mut queue = state.queue.borrow_mut();
    let mut joining = queue.iter().take(told.joining);
    if let Some(at) = joining.position(|message| message.text == text) {
        told.joining -= 1;
        return Some(queue.remove(at));
    }
    told.message.take_if(|message| message.text == text)
}

/// The model gets these messages. The work may be another one now, so what was allowed for the rest
/// of the turn is not any more.
fn read(app: &App, ids: &[u64]) {
    for id in ids {
        tell(app, || FromWaja::Read { id: *id });
    }
    if !ids.is_empty() {
        gate::forget(app);
    }
}

/// Tells how the turn told of last ended, if it has; only once, whoever comes first.
pub(crate) fn ended(app: &App) {
    let state = app.state::<State>();
    let turn = state.told.borrow().as_ref().map(|told| told.turn.clone());
    let Some(outcome) = turn.and_then(|turn| turn.wait().now_or_never()) else {
        return;
    };
    *state.told.borrow_mut() = None;
    if let Outcome::Failed(text) = &outcome {
        // the line a terminal session writes for it; the front end is told, also when this fails
        let _ = chat::record(app, "err", &format!("Error: {text}\n"));
    }
    tell(app, || match outcome {
        Outcome::Done => FromWaja::Done {},
        Outcome::Interrupted => FromWaja::Error {
            text: "Interrupted".into(),
        },
        Outcome::Failed(text) => FromWaja::Error { text },
    });
}

/// The front end is gone: a turn that is over is told of, also when nobody is left to watch it, and
/// nothing more is told of one that runs.
pub(crate) fn leave(app: &App) {
    ended(app);
    let told = app.state::<State>().told.take();
    drop(told);
}

fn begun(step: &tools::StepState) -> FromWaja {
    FromWaja::Step(Step {
        id: step.id,
        state: StepState::Running,
        tool: Some(step.tool.clone()),
        text: Some(step.text.clone()),
        took: None,
        output: None,
    })
}

fn finished(step: &tools::StepState, ok: Option<bool>) -> FromWaja {
    FromWaja::Step(Step {
        id: step.id,
        state: match ok {
            Some(true) => StepState::Ok,
            Some(false) => StepState::Failed,
            None => StepState::Open,
        },
        tool: None,
        text: None,
        took: step.took.get().map(|took| took.as_secs_f64()),
        output: Some(shorten(&step.output.borrow(), tools::LIMIT)),
    })
}
