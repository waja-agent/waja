//! The turns of [`front`](crate::front), and what the front end is told of them: that one begins
//! and why, what the model says, the steps it takes, and how the turn ended.

use std::cell::RefCell;

use futures_util::FutureExt;
use serde_json::{Value, json};
use waja_core::App;
use waja_core::hooks::Setup;
use waja_core::kernel::{self, Outcome, Turn};
use waja_ext::{agent, chat, tools};
use waja_protocol::{FromWaja, Step, StepState, Why};
use waja_util::Result;
use waja_util::text::shorten;

use crate::front::{FIRST, LAST, serving, tell};

#[derive(Default)]
struct State {
    /// The turn the front end was told of last, until it is told how that one ended.
    told: RefCell<Option<Told>>,
}

/// A turn the front end was told of.
struct Told {
    turn: Turn,
    /// Waits for the conversation to take the message. What is left of it goes with the turn.
    beside: Option<Beside>,
}

/// What the model gets beside a message. It is tied to the text of the message, as a hook may have
/// the content of another text made in the same turn.
#[derive(Clone)]
pub(crate) struct Beside {
    pub(crate) message: String,
    pub(crate) part: Value,
}

/// What a turn is started with.
#[derive(Clone)]
pub(crate) struct Start {
    pub(crate) why: Why,
    pub(crate) beside: Option<Beside>,
}

tokio::task_local! {
    /// Set around the code that starts a turn for the front end. Without it, it is Waja that does.
    pub(crate) static START: Start;
}

pub(crate) fn setup(setup: &mut Setup) -> Result<()> {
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
    // behind the hooks that make something else of the text
    setup.after(&agent::CONTENT, LAST, |app, call| {
        if call.error.is_none()
            && let Some(part) = beside(app, &call.args)
        {
            call.result = Some(match call.result.take().unwrap_or_default() {
                Value::Array(mut parts) => {
                    parts.push(part);
                    Value::Array(parts)
                }
                text => json!([{"type": "text", "text": text}, part]),
            });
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
pub(crate) async fn start(app: &App, text: &str, why: Why, beside: Option<Beside>) -> Result<()> {
    let turn = kernel::answer(app, text, true);
    START.scope(Start { why, beside }, turn).await.map(|_| ())
}

/// A turn begins: the front end is told why, and told how it ended as soon as it did.
fn began(app: &App) {
    let Some(turn) = kernel::turn(app) else { return };
    ended(app); // the one before is over, though its watcher may not have run yet
    let start = START.try_with(Start::clone).unwrap_or(Start {
        why: Why::Background,
        beside: None,
    });
    *app.state::<State>().told.borrow_mut() = Some(Told {
        turn: turn.clone(),
        beside: start.beside,
    });
    tell(app, || FromWaja::Turn { why: start.why });
    let app = app.rc();
    tokio::task::spawn_local(async move {
        turn.wait().await;
        ended(&app);
    });
}

/// What the model gets beside this text, once: it is handed over, and gone.
fn beside(app: &App, text: &str) -> Option<Value> {
    let state = app.state::<State>();
    let mut told = state.told.borrow_mut();
    let found = told.as_mut()?.beside.take_if(|beside| beside.message == text)?;
    Some(found.part)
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
