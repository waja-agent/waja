//! A front end: one chat served for many turns, in the messages of `waja-protocol`.
//!
//! [`serve`] turns what happens in the kernel into messages, and messages into turns and commands.
//! It does not know what carries them: that is a [`Channel`]. While it serves, what the program
//! writes goes into the scrollback of the chat as in a terminal session, and nothing but messages
//! goes out through the channel. Every hook here does nothing when no front end is served. The
//! turns, and what is told of them, are in `turns`; what the user is asked for is in `questions`.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use futures_util::future::LocalBoxFuture;
use serde_json::Value;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use waja_core::config::Settings;
use waja_core::hooks::{Call, Plugin, Setup};
use waja_core::{App, Sink, commands, kernel, plugins, ui};
use waja_ext::schedule::{self, Due};
use waja_ext::{agent, agents, chat, commands as life, gate, input, session, tools};
use waja_protocol::{Compose, FromWaja, Hint, ToWaja, VERSION, Why, decode_to, encode_from, number_of};
use waja_util::{Error, Result};

use crate::questions;
use crate::rooms;
use crate::turns::{self, Message, START, Start};

pub const PLUGIN: Plugin = Plugin {
    id: "waja/front",
    setup,
};

/// What this version can do beyond the messages every front end gets.
pub const FEATURES: &[&str] = &["approve", "queue", "turn_access"];

/// The commands that start a new program, which would not go on with the messages.
const STARTS: &[&str] = &["clear", "cwd", "reload", "resume"];
const REFUSED: &str = "This needs a new program, which a front end starts itself";
const BUSY: &str = "A message is being answered";

/// Ahead of the hooks of everybody else, and behind them.
pub(crate) const FIRST: i32 = -1000;
pub(crate) const LAST: i32 = 1000;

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
    pub permissions: Option<waja_protocol::Permissions>,
    /// Whether the front end is the keeper, which others are told, see [`session::holder`].
    pub keeper: bool,
}

#[derive(Default)]
struct State {
    /// The way to the front end that is served.
    channel: RefCell<Option<Rc<dyn Channel>>>,
    /// Whether that is the keeper.
    keeper: Cell<bool>,
}

fn setup(setup: &mut Setup) -> Result<()> {
    crate::swarm::setup(setup);
    turns::setup(setup)?;
    questions::setup(setup);
    rooms::tool::setup(setup);
    rooms::results::setup(setup);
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
    // a front end shows it as a note, and the scrollback of the chat does not get it
    setup.before(&agents::TOLD, 0, |app, call| {
        if serving(app) {
            tell(app, || FromWaja::Note {
                text: call.args.clone(),
            });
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

/// Whether the front end that is served is the keeper, which also runs the rooms.
pub(crate) fn kept(app: &App) -> bool {
    serving(app) && app.state::<State>().keeper.get()
}

/// Sends the message that `message` makes, while a front end is served.
pub(crate) fn tell(app: &App, message: impl FnOnce() -> FromWaja) {
    let channel = app.state::<State>().channel.borrow().clone();
    if let Some(channel) = channel {
        channel.send(&encode_from(&message()));
    }
}

/// Tells why something was not done as `bad`, with the number `id` gives for it. An exit goes through.
pub(crate) fn or_bad(app: &App, done: Result<()>, id: impl FnOnce() -> Option<u64>) -> Result<()> {
    match done {
        Err(error) if !matches!(error, Error::Exit(_)) => {
            tell(app, || FromWaja::Bad {
                id: id(),
                text: error.to_string(),
            });
            Ok(())
        }
        done => done,
    }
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
        questions::begin(app);
        tools::offer_todo(app, true); // it shows the plan as a card
        Serving(app.rc())
    }
}

impl Drop for Serving {
    fn drop(&mut self) {
        close(&self.0);
        kernel::interrupt(&self.0); // it still runs only when serving was cut off
        turns::leave(&self.0);
        tools::offer_todo(&self.0, false);
        let closed = self.0.state::<State>().channel.take();
        drop(closed);
    }
}

/// Serving ends: nothing is allowed any more, and messages that no turn has read are dropped. It
/// comes ahead of the interruption of the turn.
fn close(app: &App) {
    questions::end(app);
    turns::clear(app);
}

/// Serves one chat, which is open by now, until the front end is gone. Then, or on an exit or an
/// error of the channel, what waits for an answer gets a no, and the running turn is interrupted and
/// waited for. The gate and the output stay as they are here: what comes later is refused, and still
/// reaches no channel.
pub async fn serve(app: &App, channel: Rc<dyn Channel>, open: Open) -> Result<()> {
    if serving(app) {
        return Err(Error::Runtime("A front end is served already".into()));
    }
    if !plugins::on(app, PLUGIN.id)? {
        return Err(Error::Runtime(format!("The plugin {} is off", PLUGIN.id)));
    }
    let _serving = Serving::new(app, channel.clone());
    if let Some(policy) = open.permissions {
        gate::configure(app, policy);
    } else {
        gate::set(app, open.approve);
    }
    app.set_stdout(Rc::new(chat::Recorder::new(app, Rc::new(Nowhere), "out")));
    app.state::<State>().keeper.set(open.keeper);
    if open.keeper {
        schedule::kept_from_outside(app);
    }
    kernel::start(app).await?;
    if open.keeper {
        session::held_by_keeper(app)?;
    }
    let meta = chat::meta(app);
    let field = |name: &str| meta.get(name).and_then(Value::as_str).map(str::to_string);
    turns::begin_session(app);
    tell(app, || FromWaja::Session {
        id: field("id").unwrap_or_default(),
        protocol: VERSION,
        features: FEATURES.iter().map(|name| name.to_string()).collect(),
        agent: field(agents::AGENT), // also of one that is gone
    });
    let (queue, lines) = unbounded_channel();
    let served = tokio::select! {
        biased;
        left = obey(app, lines) => left,
        left = listen(app, channel.as_ref(), queue) => left,
        // last, so a message or an end that comes as a turn ends is seen first
        left = turns::follow(app) => left,
    };
    close(app);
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
        let taken = take(app, &line, &queue).await;
        // a line that is too long is not read for its number either
        let id = || number_of(&line).filter(|_| line.len() <= session::LIMIT);
        or_bad(app, taken, id)?;
    }
    Ok(())
}

async fn take(app: &App, line: &str, queue: &UnboundedSender<Line>) -> Result<()> {
    if line.len() > session::LIMIT {
        return Err(Error::Runtime("Line too long".into()));
    }
    match decode_to(line).map_err(Error::Runtime)? {
        ToWaja::Message {
            id,
            text,
            hints,
            compose,
        } => {
            if text.starts_with('/') && (compose.mode != waja_protocol::Mode::Build || !compose.files.is_empty()) {
                return Err(Error::Runtime("ใช้คำสั่ง / ใน Build mode โดยไม่แนบไฟล์".into()));
            }
            if text.trim().is_empty() {
                return Err(Error::Runtime("The message is empty".into()));
            }
            if compose.is_goal(&text) && chat::in_room(&chat::meta(app)).is_some() {
                return Err(Error::Runtime("There is no goal in a room".into()));
            }
            if (text.starts_with("@ทีม ") || text.starts_with("@team ")) && (kernel::busy(app) || turns::waiting(app))
            {
                if text.starts_with("@team ") {
                    return Err(Error::Runtime(
                        "Wait for the current task to finish before starting a team.".into(),
                    ));
                }
                return Err(Error::Runtime("รอให้งานปัจจุบันจบก่อนส่งงานให้ทีม".into()));
            }
            if !kernel::busy(app) {
                idle(app)?; // only a turn reads messages that wait
            }
            let inputs = input::history(app);
            let taken = enter(app, id, text, &hints, compose).await;
            if taken.is_err() {
                // a message that was not taken is no input, nor in the file, which may be written by now
                input::set_history(app, inputs);
                if chat::saved(app) {
                    let _ = chat::save(app); // the error to tell is the first one
                }
            }
            taken
        }
        ToWaja::Compact {
            inference,
            context_window,
        } => {
            idle(app)?;
            if turns::waiting(app) {
                return Err(Error::Runtime(BUSY.into()));
            }
            let options = Compose {
                inference,
                context_window,
                ..Default::default()
            };
            let request = Message::new(String::new(), &[], options).await?;
            turns::start(app, Why::Compact, Some(request)).await
        }
        ToWaja::Continue {} => {
            idle(app)?;
            if agent::messages(app).borrow().is_empty() {
                return Err(Error::Runtime("There is no conversation to go on with".into()));
            }
            turns::start(app, Why::Continue, None).await
        }
        ToWaja::Due {} => {
            let sent = due(app).await;
            tell(app, || FromWaja::Due {
                sent: matches!(sent, Ok(true)),
            });
            sent.map(|_| ())
        }
        ToWaja::BrowserResult { id, ok, text } => {
            crate::browser::reply(app, id, ok, text);
            Ok(())
        }
        ToWaja::Choose { id, reply, more } => questions::choose(app, id, [reply].into_iter().chain(more).collect()),
        ToWaja::Answer { id, allow } => questions::answer(app, id, allow),
        ToWaja::TurnAccess {
            id,
            generation,
            enabled,
        } => {
            let accepted = turns::turn_access(app, generation, enabled);
            tell(app, || FromWaja::Reply {
                id,
                code: i32::from(!accepted),
                output: String::new(),
            });
            Ok(())
        }
        ToWaja::Room(turn) => {
            idle(app)?;
            if turns::waiting(app) {
                return Err(Error::Runtime(BUSY.into()));
            }
            let begun = match rooms::told::told(app, &turn) {
                Ok(told) => turns::called(app, told, turn.request).await,
                Err(error) => Err(error),
            };
            if let Err(error) = &begun {
                turns::unbegun(app, error);
            }
            begun
        }
        ToWaja::RoomResult { id, ok, text } => {
            rooms::tool::reply(app, id, ok, text);
            Ok(())
        }
        // at once, also while another command is answered
        ToWaja::Command { id, line } if name(app, &line) == "stop" => reply(app, id, line).await,
        ToWaja::Command { id, line } => {
            let _ = queue.send((id, line)); // nobody takes it only once serving ends
            Ok(())
        }
    }
}

/// Sends the message of the chat's schedule that is due, when no turn runs or is about to. Those that are
/// too late are passed over and told.
async fn due(app: &App) -> Result<bool> {
    if chat::in_room(&chat::meta(app)).is_some() {
        return Err(Error::Runtime("There is no schedule in a room".into()));
    }
    if idle(app).is_err() || turns::waiting(app) {
        return Ok(false); // it stays due
    }
    loop {
        match schedule::take(app)? {
            Due::Nothing => return Ok(false),
            Due::Late(entry) => tell(app, || FromWaja::Note {
                text: schedule::missed(&entry),
            }),
            Due::Now(entry) => {
                schedule::announce(app, &entry)?;
                turns::scheduled(app, entry).await?;
                return Ok(true);
            }
        }
    }
}

/// Whether a turn may start now, so that starting it does not wait. The end of the one before is
/// told by then, and in the chat.
fn idle(app: &App) -> Result<()> {
    if kernel::busy(app) {
        return Err(Error::Runtime(BUSY.into()));
    }
    agent::idle(app)?;
    turns::ended(app);
    Ok(())
}

/// Leaves a message in the chat as a terminal session does, and starts its turn, with its hints
/// beside it. While another turn runs, or is about to with messages that were sent before this one,
/// it waits in the queue.
async fn enter(app: &App, id: u64, text: String, hints: &[Hint], compose: Compose) -> Result<()> {
    let message = Message::new(text.clone(), hints, compose).await?;
    if text.starts_with('/') {
        chat::record(app, "in", &text)?; // `entered` takes it for a command
    }
    let mut inputs = input::history(app);
    inputs.push(text.clone());
    input::set_history(app, inputs); // `entered` saves it
    chat::entered(app, Some(text.clone()))?;

    if kernel::busy(app) || turns::waiting(app) {
        turns::queue(app, id, message);
        return Ok(());
    }
    turns::start(app, Why::Message, Some(message)).await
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
        let start = Start {
            why: Why::Continue,
            message: None,
            entry: None,
            room: None,
        };
        START.scope(start, session::receive(app, request)).await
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
