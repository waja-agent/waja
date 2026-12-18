//! Kernel: dispatches input. Everything else is a module or a plugin.
//!
//! One turn at a time: a turn is a task of its own that runs to its end; nothing aborts it.
//! Cancellation is cooperative through [`cancel`].

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use tokio::sync::Notify;
use waja_util::{Cancel, Error, Result};

use crate::app::App;
use crate::hooks::AsyncPoint;
use crate::{commands, ui};

/// A message to answer. Strict callers take the literal message and handle its errors.
#[derive(Clone)]
pub struct Answer {
    pub text: String,
    pub strict: bool,
}

/// How a turn ended.
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    Done,
    Interrupted,
    Failed(String),
}

/// A message that is being answered, or was.
#[derive(Clone)]
pub struct Turn(Rc<TurnInner>);

#[derive(Default)]
struct TurnInner {
    outcome: RefCell<Option<Outcome>>,
    ended: Notify,
}

impl Turn {
    fn new() -> Turn {
        Turn(Rc::default())
    }

    pub fn is_done(&self) -> bool {
        self.0.outcome.borrow().is_some()
    }

    /// Waits until the turn ends and tells how.
    pub async fn wait(&self) -> Outcome {
        loop {
            let ended = self.0.ended.notified();
            tokio::pin!(ended);
            ended.as_mut().enable();
            let outcome = self.0.outcome.borrow().clone();
            if let Some(outcome) = outcome {
                return outcome;
            }
            ended.await;
        }
    }

    fn end(&self, outcome: Outcome) {
        *self.0.outcome.borrow_mut() = Some(outcome);
        self.0.ended.notify_waiters();
    }
}

/// How a turn failed whose task broke off in a panic, which is told on stderr.
pub const BROKEN: &str = "Waja broke off in the middle of this turn and has to end. The chat can be opened again.";

/// `waja command args` runs one command and exits with its code; bare `waja` is interactive.
pub const RUN: AsyncPoint<Vec<String>, i32> = AsyncPoint::new("core.kernel.run");
/// The interactive session begins.
pub const START: AsyncPoint<(), ()> = AsyncPoint::new("core.kernel.start");
/// The user said something to the agent.
pub const MESSAGE: AsyncPoint<String, ()> = AsyncPoint::new("core.kernel.message");
/// Serializes turns and returns the new one.
pub const ANSWER: AsyncPoint<Answer, Option<Turn>> = AsyncPoint::new("core.kernel.answer");
/// Waits until the message is answered, so inputs are handled one after another. A reader that
/// can read during an answer skips it; commands then run while the answer is made.
pub const ANSWERED: AsyncPoint<(), ()> = AsyncPoint::new("core.kernel.answered");

#[derive(Default)]
struct State {
    /// The message that is being answered, or was last.
    turn: RefCell<Option<Turn>>,
    cancel: Cancel,
    /// The code to exit with, once asked to quit.
    quit: Cell<Option<i32>>,
    quitting: Notify,
}

tokio::task_local! {
    static IN_TURN: ();
}

/// `waja command args` runs one command and exits with its code; bare `waja` is interactive.
/// It ends early with the code of [`quit`].
pub async fn run(app: &App, argv: Vec<String>) -> Result<i32> {
    RUN.call(app, argv, |app, argv| Box::pin(run_main(app, argv))).await
}

async fn run_main(app: &App, argv: Vec<String>) -> Result<i32> {
    let work = async {
        let done = if argv.is_empty() {
            session(app).await
        } else {
            commands::run(app, &argv.join(" ")).await
        };
        let code: Result<i32> = match done {
            Ok(()) => Ok(0),
            Err(Error::Interrupted { .. }) => Ok(130),
            Err(Error::Exit(code)) => Ok(code),
            Err(error) => {
                ui::fail(app, &error)?; // reported as in a session
                Ok(1)
            }
        };
        code
    };
    let code = tokio::select! {
        biased;
        code = quitted(app) => return Ok(code),
        code = work => code?,
    };
    Ok(app.state::<State>().quit.get().unwrap_or(code))
}

/// The code of [`quit`], once it is called.
async fn quitted(app: &App) -> i32 {
    let state = app.state::<State>();
    loop {
        let quitting = state.quitting.notified();
        tokio::pin!(quitting);
        quitting.as_mut().enable();
        if let Some(code) = state.quit.get() {
            return code;
        }
        quitting.await;
    }
}

/// The interactive session: it starts, then every input is handled until there is no more.
pub async fn session(app: &App) -> Result<()> {
    start(app).await?;
    while let Some(text) = ui::read(app).await? {
        if text.starts_with('/') {
            attempt(app, &text).await?;
        } else {
            answer(app, &text, false).await?;
        }
    }
    Ok(())
}

pub async fn start(app: &App) -> Result<()> {
    START.call(app, (), |_, ()| Box::pin(async { Ok(()) })).await
}

/// Starts a turn for `text` once the one before has ended, and returns it after [`answered`].
pub async fn answer(app: &App, text: &str, strict: bool) -> Result<Option<Turn>> {
    let args = Answer {
        text: text.to_string(),
        strict,
    };
    ANSWER
        .call(app, args, |app, args| {
            Box::pin(async move {
                while let Some(running) = turn(app).filter(|running| !running.is_done()) {
                    running.wait().await;
                }
                let state = app.state::<State>();
                state.cancel.reset();
                let turn = Turn::new();
                *state.turn.borrow_mut() = Some(turn.clone());
                tokio::task::spawn_local(IN_TURN.scope((), run_turn(app.rc(), args, turn.clone())));
                answered(app).await?;
                Ok(Some(turn))
            })
        })
        .await
}

/// Ends a turn whose task breaks off without an outcome, as by a panic: whoever waits for it would
/// wait for ever. The program ends with it, as the calls that were cut off get their results only
/// when the chat is loaded.
struct Ending {
    app: Rc<App>,
    turn: Turn,
}

impl Drop for Ending {
    fn drop(&mut self) {
        if !self.turn.is_done() {
            cancel(&self.app).reset();
            self.turn.end(Outcome::Failed(BROKEN.into()));
            quit(&self.app, 1);
        }
    }
}

/// The task of one turn.
async fn run_turn(app: Rc<App>, args: Answer, turn: Turn) {
    let _ending = Ending {
        app: app.clone(),
        turn: turn.clone(),
    };
    let done = if args.strict {
        message(&app, &args.text).await
    } else {
        attempt(&app, &args.text).await
    };
    cancel(&app).reset();
    let outcome = match done {
        Ok(()) => Outcome::Done,
        Err(Error::Interrupted { .. }) => Outcome::Interrupted,
        Err(Error::Exit(code)) => {
            quit(&app, code);
            Outcome::Done
        }
        Err(error) => Outcome::Failed(error.to_string()),
    };
    turn.end(outcome);
}

pub async fn answered(app: &App) -> Result<()> {
    ANSWERED
        .call(app, (), |app, ()| {
            Box::pin(async move {
                if let Some(turn) = turn(app) {
                    turn.wait().await;
                }
                Ok(())
            })
        })
        .await
}

/// Handle one input; what fails is written as an error and the session goes on. An interruption
/// and an exit go through.
pub async fn attempt(app: &App, text: &str) -> Result<()> {
    match handle(app, text).await {
        Err(error @ (Error::Interrupted { .. } | Error::Exit(_))) => Err(error),
        Err(error) => ui::fail(app, &error),
        Ok(()) => Ok(()),
    }
}

/// Dispatch one user input: a command, or a message.
pub async fn handle(app: &App, text: &str) -> Result<()> {
    if text.starts_with('/') {
        commands::run(app, text).await
    } else {
        message(app, text).await
    }
}

pub async fn message(app: &App, text: &str) -> Result<()> {
    MESSAGE
        .call(app, text.to_string(), |_, _| Box::pin(async { Ok(()) }))
        .await
}

/// Whether a message is being answered.
pub fn busy(app: &App) -> bool {
    turn(app).is_some_and(|turn| !turn.is_done())
}

/// The message that is being answered, or was last.
pub fn turn(app: &App) -> Option<Turn> {
    app.state::<State>().turn.borrow().clone()
}

/// Whether the caller runs in the task of a turn.
pub fn in_turn() -> bool {
    IN_TURN.try_with(|()| ()).is_ok()
}

/// The cancel flag of the current turn. It is reset when a turn ends and before a new one starts.
pub fn cancel(app: &App) -> Cancel {
    app.state::<State>().cancel.clone()
}

/// Cancels the turn that is running, if any, and says whether there was one.
pub fn interrupt(app: &App) -> bool {
    let busy = busy(app);
    if busy {
        cancel(app).cancel();
    }
    busy
}

/// Ends a [`run`] that is waiting, now or later, with `code`.
pub fn quit(app: &App, code: i32) {
    let state = app.state::<State>();
    state.quit.set(Some(code));
    state.quitting.notify_waiters();
}

/// Whether the program was asked to end, with [`quit`].
pub fn quitting(app: &App) -> bool {
    app.state::<State>().quit.get().is_some()
}
