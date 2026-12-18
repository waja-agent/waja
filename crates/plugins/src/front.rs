//! A front end: one chat served for many turns, in the messages of `waja-protocol`.
//!
//! [`serve`] turns what happens in the kernel into messages, and messages into turns and commands.
//! It does not know what carries them: that is a [`Channel`]. While it serves, what the program
//! writes goes into the scrollback of the chat as in a terminal session, and nothing but messages
//! goes out through the channel. Every hook here does nothing when no front end is served.

use std::cell::RefCell;
use std::rc::Rc;

use futures_util::FutureExt;
use futures_util::future::LocalBoxFuture;
use serde_json::{Value, json};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use waja_core::config::Settings;
use waja_core::hooks::{Call, Plugin, Setup};
use waja_core::kernel::{self, Outcome, Turn};
use waja_core::{App, Sink, commands, plugins, ui};
use waja_ext::{agent, chat, commands as life, gate, input, session, tools};
use waja_protocol::{FromWaja, Hint, Step, StepState, ToWaja, VERSION, Why, decode_to, encode_from};
use waja_util::text::shorten;
use waja_util::{Error, Result};

pub const PLUGIN: Plugin = Plugin {
    id: "waja/front",
    setup,
};

/// What this version can do beyond the messages every front end gets.
pub const FEATURES: &[&str] = &[];

/// The commands that start a new program, which would not go on with the messages.
const STARTS: &[&str] = &["clear", "cwd", "reload", "resume"];
const REFUSED: &str = "This needs a new program, which a front end starts itself";
const BUSY: &str = "A message is being answered";

/// Ahead of the hooks of everybody else.
const FIRST: i32 = -1000;

/// Carries messages between a front end and this program. It knows nothing of turns.
pub trait Channel {
    /// Sends one message, given without a line feed.
    fn send(&self, line: &str);
    /// The next line; `None` once the front end is gone.
    fn recv(&self) -> LocalBoxFuture<'_, Result<Option<String>>>;
}

/// How a chat is served. None of it is kept in the chat.
#[derive(Default)]
pub struct Open {
    /// What the user is asked for before it runs; with `None` nothing is.
    pub approve: Option<gate::Approve>,
}

#[derive(Default)]
struct State {
    /// The way to the front end that is served.
    channel: RefCell<Option<Rc<dyn Channel>>>,
    /// The turn the front end was told of last, until it is told how that one ended.
    told: RefCell<Option<Turn>>,
}

tokio::task_local! {
    /// Why the code that runs starts a turn. Without it, it is Waja that does.
    static WHY: Why;
}

fn setup(setup: &mut Setup) -> Result<()> {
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
    // the input is the channel's, and there is no screen
    setup.before(&ui::READ, 0, |app, call| {
        if serving(app) {
            call.result = Some(None);
        }
        Ok(())
    });
    setup.before(&ui::CLEAR, 0, |app, call| {
        if serving(app) {
            call.result = Some(());
        }
        Ok(())
    });
    // for whoever comes here past `STARTS`: ahead of all that takes the chat down or makes another
    setup.before(&chat::CHANGE, FIRST, stay);
    setup.before(&life::RELOAD, FIRST, stay);
    setup.before(&life::RESTART, FIRST, stay);
    Ok(())
}

/// A hook that keeps the program as it is while a front end is served.
fn stay<A, R>(app: &App, _: &mut Call<'_, A, R>) -> Result<()> {
    if serving(app) {
        return Err(Error::Runtime(REFUSED.into()));
    }
    Ok(())
}

/// Whether a front end is served on this app.
pub fn serving(app: &App) -> bool {
    app.state::<State>().channel.borrow().is_some()
}

/// Sends the message that `message` makes, while a front end is served.
fn tell(app: &App, message: impl FnOnce() -> FromWaja) {
    let channel = app.state::<State>().channel.borrow().clone();
    if let Some(channel) = channel {
        channel.send(&encode_from(&message()));
    }
}

/// A turn begins: the front end is told why, and told how it ended as soon as it did.
fn began(app: &App) {
    let Some(turn) = kernel::turn(app) else { return };
    ended(app); // the one before is over, though its watcher may not have run yet
    *app.state::<State>().told.borrow_mut() = Some(turn.clone());
    let why = WHY.try_with(|why| *why).unwrap_or(Why::Background);
    tell(app, || FromWaja::Turn { why });
    let app = app.rc();
    tokio::task::spawn_local(async move {
        turn.wait().await;
        ended(&app);
    });
}

/// Tells how the turn told of last ended, if it has; only once, whoever comes first.
fn ended(app: &App) {
    let state = app.state::<State>();
    let turn = state.told.borrow().clone();
    let Some(outcome) = turn.and_then(|turn| turn.wait().now_or_never()) else {
        return;
    };
    *state.told.borrow_mut() = None;
    tell(app, || match outcome {
        Outcome::Done => FromWaja::Done {},
        Outcome::Interrupted => FromWaja::Error {
            text: "Interrupted".into(),
        },
        Outcome::Failed(text) => FromWaja::Error { text },
    });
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

/// Takes what is written; the recorder in front of it keeps it in the chat.
struct Nowhere;

impl Sink for Nowhere {
    fn write(&self, _: &str) {}

    fn is_tty(&self) -> bool {
        false
    }
}

/// Holds the channel open; it closes when this is dropped, on any path out of [`serve`].
struct Serving(Rc<App>);

impl Serving {
    fn new(app: &App, channel: Rc<dyn Channel>) -> Serving {
        *app.state::<State>().channel.borrow_mut() = Some(channel);
        Serving(app.rc())
    }
}

impl Drop for Serving {
    fn drop(&mut self) {
        ended(&self.0); // a turn that is over is told of, also when nobody is left to watch it
        let state = self.0.state::<State>();
        let closed = (state.channel.take(), state.told.take());
        drop(closed);
    }
}

/// Serves one chat, which is open by now, until the front end is gone. Then, or on an exit or an
/// error of the channel, the running turn is interrupted and waited for. The gate and the output
/// stay as they are here: what comes later is asked for too, and still reaches no channel.
pub async fn serve(app: &App, channel: Rc<dyn Channel>, open: Open) -> Result<()> {
    if serving(app) {
        return Err(Error::Runtime("A front end is served already".into()));
    }
    if !plugins::on(app, PLUGIN.id)? {
        return Err(Error::Runtime(format!("The plugin {} is off", PLUGIN.id)));
    }
    let _serving = Serving::new(app, channel.clone());
    gate::set(app, open.approve);
    app.set_stdout(Rc::new(chat::Recorder::new(app, Rc::new(Nowhere), "out")));
    kernel::start(app).await?;
    let id = chat::meta(app).get("id").and_then(Value::as_str).map(str::to_string);
    tell(app, || FromWaja::Session {
        id: id.unwrap_or_default(),
        protocol: VERSION,
        features: FEATURES.iter().map(|name| name.to_string()).collect(),
    });
    let (queue, lines) = unbounded_channel();
    let served = tokio::select! {
        biased;
        left = obey(app, lines) => left,
        left = listen(app, channel.as_ref(), queue) => left,
    };
    while kernel::interrupt(app) {
        if let Some(turn) = kernel::turn(app) {
            turn.wait().await; // whoever waited for this as well may have started another
        }
    }
    served
}

/// A command line and the number its reply gets.
type Line = (u64, String);

/// Takes messages until the front end is gone. One that cannot be taken is told as `bad`.
async fn listen(app: &App, channel: &dyn Channel, queue: UnboundedSender<Line>) -> Result<()> {
    while let Some(line) = channel.recv().await? {
        match take(app, &line, &queue).await {
            Err(error @ Error::Exit(_)) => return Err(error),
            Err(error) => tell(app, || FromWaja::Bad {
                text: error.to_string(),
            }),
            Ok(()) => {}
        }
    }
    Ok(())
}

async fn take(app: &App, line: &str, queue: &UnboundedSender<Line>) -> Result<()> {
    if line.len() > session::LIMIT {
        return Err(Error::Runtime("Line too long".into()));
    }
    match decode_to(line).map_err(Error::Runtime)? {
        ToWaja::Message { text, hints, .. } => {
            idle(app)?;
            enter(app, &text, &hints)?;
            start(app, Why::Message, &text).await
        }
        ToWaja::Continue {} => {
            idle(app)?;
            if agent::messages(app).borrow().is_empty() {
                return Err(Error::Runtime("There is no conversation to go on with".into()));
            }
            start(app, Why::Continue, "").await
        }
        ToWaja::Answer { id, .. } => Err(Error::Runtime(format!("No question {id} is open"))),
        // at once, also while another command is answered
        ToWaja::Command { id, line } if name(app, &line) == "stop" => reply(app, id, line).await,
        ToWaja::Command { id, line } => {
            let _ = queue.send((id, line)); // nobody takes it only once serving ends
            Ok(())
        }
    }
}

/// Whether a turn may start now, so that starting it does not wait.
fn idle(app: &App) -> Result<()> {
    agent::idle(app).map_err(|_| Error::Runtime(BUSY.into()))
}

/// Leaves a message in the chat as a terminal session does, and hands its hints to the model beside it.
fn enter(app: &App, text: &str, hints: &[Hint]) -> Result<()> {
    let mut inputs = input::history(app);
    inputs.push(text.to_string());
    input::set_history(app, inputs);
    if text.starts_with('/') {
        chat::record(app, "in", text)?; // `entered` takes it for a command
    }
    chat::entered(app, Some(text.to_string()))?;
    if !hints.is_empty() {
        let words: Vec<String> = hints
            .iter()
            .map(|hint| format!("{} = {}", hint.said, hint.means))
            .collect();
        let text = format!("Words in this message, as the user defines them: {}", words.join("; "));
        agent::attach(app, json!({"type": "text", "text": text}));
    }
    Ok(())
}

/// Starts a turn and does not wait for its end.
async fn start(app: &App, why: Why, text: &str) -> Result<()> {
    WHY.scope(why, kernel::answer(app, text, true)).await.map(|_| ())
}

/// Answers the commands one after another, until one is an exit.
async fn obey(app: &App, mut lines: UnboundedReceiver<Line>) -> Result<()> {
    while let Some((id, line)) = lines.recv().await {
        reply(app, id, line).await?;
    }
    Ok(())
}

/// Runs a command and sends what it wrote. An exit is not answered: it is the error.
async fn reply(app: &App, id: u64, line: String) -> Result<()> {
    let done = if STARTS.contains(&name(app, &line)) {
        Err(Error::Runtime(REFUSED.into()))
    } else {
        let request = Settings::from_iter([("command".to_string(), Value::String(line))]);
        // a turn that a command starts is one the user asked for, as with `/continue`
        WHY.scope(Why::Continue, session::receive(app, request)).await
    };
    let (output, code) = match done {
        Ok(answer) => (
            answer["output"].as_str().unwrap_or_default().to_string(),
            i32::from(answer["code"] != 0),
        ),
        Err(error @ Error::Exit(_)) => return Err(error),
        Err(error) => (format!("Error: {error}\n"), 1),
    };
    tell(app, || FromWaja::Reply { id, output, code });
    Ok(())
}

/// The name of the command that a line runs, also when it was called by an alias; empty for none.
fn name(app: &App, line: &str) -> &'static str {
    let line = line.trim(); // read as `commands::run` reads it
    let word = line.split_once(' ').map_or(line, |(word, _)| word);
    match commands::find(app, word.trim_start_matches(['/', '-'])) {
        Ok(Some(command)) => command.name,
        _ => "", // running it gives the error
    }
}
