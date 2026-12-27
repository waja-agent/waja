//! One isolated turn for a program, over JSON lines. Session commands and their replies are the
//! same as a session receives them.
//!
//! Out: `{"session": id}` first; `{"code": 0}` once the message is taken; `{"delta": text}`,
//! `{"assistant": text}` and `{"tool": text}` while the turn runs; what a received command gives;
//! and at the end `{"done": true}` or `{"error": text}`. Only these lines reach the output.
//!
//! `pipe 2` is another protocol: a front end with many turns of one chat, see [`front`].

use std::cell::Cell;
use std::rc::Rc;

use futures_util::future::LocalBoxFuture;
use serde_json::{Value, json};
use waja_core::commands::{self, Command};
use waja_core::config::Settings;
use waja_core::hooks::{Plugin, Setup};
use waja_core::kernel::{self, Outcome, Turn};
use waja_core::{App, Sink, Source, ui};
use waja_ext::{agent, agents, chat, gate, input, progress, schedule, session, tools};
use waja_util::{Error, Result};

use crate::front;

pub const PLUGIN: Plugin = Plugin { id: "waja/pipe", setup };

const REFUSED: &str = "Use --isolated [resume <id>] pipe with piped input";

#[derive(Default)]
struct State {
    /// Whether a pipe is open: its lines are the only output.
    open: Cell<bool>,
}

/// Holds the pipe open; it closes when this is dropped, on any path out of the command.
struct Open(Rc<State>);

impl Open {
    fn new(app: &App) -> Open {
        let state = app.state::<State>();
        state.open.set(true);
        Open(state)
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        self.0.open.set(false);
    }
}

/// Whether the keeper has started the program with these arguments.
fn is_kept(argv: &[String]) -> bool {
    let mut words = argv.iter().skip_while(|word| *word != "pipe").skip(1);
    words.next().is_some_and(|word| word == "2") && words.any(|word| word == "keeper")
}

fn setup(setup: &mut Setup) -> Result<()> {
    commands::register(
        setup,
        Command {
            name: "pipe",
            description: "One steerable turn over JSON lines: --isolated [resume <id>] pipe",
            run: pipe_command,
            aliases: &[],
            options: &[(
                "2",
                "Many turns, for a front end: pipe 2 [agent=<id>] [keeper] [approve=auto|default|acceptEdits|plan|dontAsk|bypassPermissions|changes|all]",
            )],
        },
    );
    // `resume <id>` starts the session ahead of the command behind it
    setup.before(&kernel::START, front::FIRST, |app, _| {
        if is_kept(&app.argv()) {
            schedule::kept_from_outside(app);
        }
        Ok(())
    });
    // nothing is shown or read the usual way while a pipe is open
    setup.before(&progress::BEGIN, 0, |app, call| {
        if is_open(app) {
            call.result = Some(());
        }
        Ok(())
    });
    setup.before(&input::ECHO, 0, |app, call| {
        if is_open(app) {
            call.result = Some(());
        }
        Ok(())
    });
    setup.before(&kernel::ANSWERED, 0, |app, call| {
        if is_open(app) {
            call.result = Some(()); // lines are read while the turn runs
        }
        Ok(())
    });
    setup.before(&ui::READ, 0, |app, call| {
        if is_open(app) {
            call.result = Some(None);
        }
        Ok(())
    });
    setup.after(&agent::STREAM, 0, |app, call| {
        if call.error.is_none() {
            write(app, &json!({"delta": call.args}));
        }
        Ok(())
    });
    setup.after(&agent::SAY, 0, |app, call| {
        if call.error.is_none() {
            write(app, &json!({"assistant": call.args}));
        }
        Ok(())
    });
    setup.after(&tools::START, 0, |app, call| {
        if call.error.is_none()
            && let Some(Some(step)) = &call.result
        {
            write(app, &json!({"tool": step.text}));
        }
        Ok(())
    });
    Ok(())
}

fn is_open(app: &App) -> bool {
    app.state::<State>().open.get()
}

/// One line of the protocol, while a pipe is open. It goes to the process's own output, past
/// whatever stands in front of `stdout`.
fn write(app: &App, event: &Value) {
    if is_open(app) {
        app.terminal().write(&chat::line(event));
    }
}

fn pipe_command(app: &App, args: String) -> LocalBoxFuture<'_, Result<()>> {
    Box::pin(async move {
        if args == "--check" {
            return ui::write(app, "waja pipe 2"); // the latest protocol it speaks
        }
        if app.stdin().is_tty() || session::captured() || is_open(app) || front::serving(app) {
            return Err(Error::Runtime(REFUSED.into()));
        }
        let mut words = args.split_whitespace();
        if words.next() == Some("2") {
            // The CLI joins argv with spaces before dispatch. The optional final
            // JSON argument may contain spaces in directory names and rules.
            let mut options = Vec::new();
            for word in words {
                if word.starts_with("permissions=") {
                    // where this word stands, and not where one like it stands in another option
                    let (_, suffix) = args.split_at(word.as_ptr() as usize - args.as_ptr() as usize);
                    options.push(suffix);
                    break;
                }
                options.push(word);
            }
            return pipe_two(app, options).await;
        }
        if args.split_whitespace().any(|word| word == "keeper") {
            return Err(Error::Runtime("keeper needs pipe 2".into())); // one turn is not kept
        }
        if !chat::isolated(app) {
            return Err(Error::Runtime(REFUSED.into()));
        }
        let _open = Open::new(app);
        ui::redirect_out(app, true); // only protocol on the output, also when a tool writes
        kernel::start(app).await?;
        let id = chat::meta(app).get("id").cloned().unwrap_or(Value::Null);
        write(app, &json!({"session": id}));
        let turn = match exchange(app).await {
            Ok(turn) => turn,
            Err(error @ Error::Exit(_)) => return Err(error),
            Err(error) => {
                write(app, &json!({"error": said(&error)}));
                return Ok(());
            }
        };
        let Some(turn) = turn else {
            return Ok(()); // the input ended before any message
        };
        let last = match turn.wait().await {
            Outcome::Done => json!({"done": true}),
            Outcome::Interrupted => json!({"error": "Interrupted"}),
            Outcome::Failed(why) => json!({"error": why}),
        };
        write(app, &last);
        Ok(())
    })
}

/// Serves a front end on the process's own input and output. What keeps it from that ends the
/// program: the lines behind the command are messages of the protocol, and the session of a resumed
/// chat would read them as the user's own, with no gate.
async fn pipe_two(app: &App, options: Vec<&str>) -> Result<()> {
    let served = match front_options(app, &options) {
        Ok(open) => {
            let channel = Stdio {
                relay: app.state::<crate::swarm::relay::Relay>(),
                input: app.stdin(),
                output: app.terminal(),
            };
            front::serve(app, Rc::new(channel), open).await
        }
        Err(error) => {
            // no front end came for the chat of this launch; why is what the error says
            let _ = chat::discard_launched(app);
            Err(error)
        }
    };
    match served {
        Ok(()) => Ok(()),
        Err(error @ Error::Exit(_)) => Err(error),
        Err(error) => {
            ui::fail(app, &error)?;
            Err(Error::Exit(1))
        }
    }
}

/// The options of `pipe 2`, which count for this process alone, but for the agent of a new chat and,
/// for a worker, those `within` whom it was called: they are kept with the chat.
fn front_options(app: &App, options: &[&str]) -> Result<front::Open> {
    if !chat::isolated(app) {
        return Err(Error::Runtime(REFUSED.into()));
    }
    let twice =
        |name: &str, option: &str| Err(Error::Runtime(format!("{name} is given twice, the second is {option}")));
    let mut open = front::Open::default();
    let (mut agent, mut within, mut limits) = (None, None, None);
    for option in options {
        if let Some(given) = option.strip_prefix("member=") {
            crate::swarm::mark_worker(app, given)?;
            continue;
        }
        if let Some(id) = option.strip_prefix("agent=") {
            if agent.replace(id).is_some() {
                return twice("agent", option);
            }
            continue;
        }
        if let Some(ids) = option.strip_prefix("within=") {
            if within.replace(ids).is_some() {
                return twice("within", option);
            }
            continue;
        }
        if let Some(given) = option.strip_prefix("limits=") {
            if limits.replace(given).is_some() {
                return Err(Error::Runtime("limits is given twice".into()));
            }
            gate::inherit(app, given)?;
            continue;
        }
        if *option == "keeper" {
            if std::mem::replace(&mut open.keeper, true) {
                return twice("keeper", option);
            }
            continue;
        }
        if open.approve.is_some() || open.permissions.is_some() {
            return twice("approve", option);
        }
        if let Some(name) = option.strip_prefix("approve=")
            && let Some(mode) = waja_protocol::PermissionMode::parse(name)
        {
            open.permissions = Some(waja_protocol::Permissions {
                mode,
                ..Default::default()
            });
            continue;
        }
        if let Some(raw) = option.strip_prefix("permissions=") {
            let config: serde_json::Value =
                serde_json::from_str(raw).map_err(|_| Error::Runtime("Invalid permission settings".into()))?;
            if !config.is_object() {
                return Err(Error::Runtime("Invalid permission settings".into()));
            }
            open.permissions = Some(waja_protocol::Permissions::read(&config));
            continue;
        }
        let approve = match *option {
            "approve=changes" => gate::Approve::Changes,
            "approve=all" => gate::Approve::All,
            _ => {
                return Err(Error::Runtime(format!(
                    "Unknown option {option}. It is pipe 2 [agent=<id>] [keeper] [approve=auto|default|acceptEdits|plan|dontAsk|bypassPermissions|changes|all]"
                )));
            }
        };
        open.approve = Some(approve);
    }
    match (agent, within) {
        (Some(id), within) => {
            let within = within.map_or_else(Vec::new, |ids| ids.split(',').map(str::to_string).collect());
            agents::bind(app, id, &within)?;
        }
        (None, Some(ids)) => return Err(Error::Runtime(format!("within={ids} needs agent=<id>"))),
        (None, None) => {}
    }
    Ok(open)
}

/// The process's own input and output, past whatever stands in front of `stdout`.
struct Stdio {
    relay: Rc<crate::swarm::relay::Relay>,
    input: Rc<dyn Source>,
    output: Rc<dyn Sink>,
}

impl front::Channel for Stdio {
    fn send(&self, line: &str) {
        self.output.write(&format!("{line}\n"));
    }

    fn recv(&self) -> LocalBoxFuture<'_, Result<Option<String>>> {
        Box::pin(async move {
            while let Some(line) = self.input.read_line().await? {
                if !self.relay.receive(&line)? {
                    return Ok(Some(line));
                }
            }
            Ok(None)
        })
    }
}

/// Reads requests until the turn ends or the input does, and returns the turn, if one started.
/// The first message starts the turn; every other request is received as from a session.
async fn exchange(app: &App) -> Result<Option<Turn>> {
    let input = app.stdin(); // the one reader of the input
    let mut turn: Option<Turn> = None;
    loop {
        let line = match turn.clone() {
            Some(running) => tokio::select! {
                biased;
                _ = running.wait() => return Ok(turn),
                line = input.read_line() => line?,
            },
            None => input.read_line().await?,
        };
        let Some(line) = line else {
            return Ok(turn);
        };
        let request = request(&line)?;
        match request.get("message") {
            Some(message) if turn.is_none() => {
                let Some(text) = message.as_str() else {
                    return Err(Error::Runtime("A message is text".into()));
                };
                turn = kernel::answer(app, text, true).await?;
                write(app, &json!({"code": 0}));
            }
            _ => {
                let answer = session::receive(app, request).await?;
                write(app, &answer);
            }
        }
    }
}

/// One line of input as a request.
fn request(line: &str) -> Result<Settings> {
    if line.len() > session::LIMIT {
        return Err(Error::Runtime("Line too long".into()));
    }
    match serde_json::from_str(line)? {
        Value::Object(request) => Ok(request),
        _ => Err(Error::Runtime("A request is a JSON object".into())),
    }
}

/// An error as the `error` line says it.
fn said(error: &Error) -> String {
    match error {
        Error::Interrupted { .. } => "Interrupted".into(),
        error => error.to_string(),
    }
}
