//! The plugin `waja/front`: many turns of one chat, served on a channel in memory.

use std::cell::{Cell, OnceCell, RefCell};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use futures_util::future::LocalBoxFuture;
use serde_json::{Map, Value, json};
use tokio::time::{Instant, timeout};
use waja_ai::Transport;
use waja_ai_replay::{CassetteTransport, Reply, chat_text, chat_tool_calls, script, sse, status};
use waja_core::app::Source;
use waja_core::boot::Table;
use waja_core::commands::{self, Command};
use waja_core::config::Settings;
use waja_core::hooks::Setup;
use waja_core::testing::{Lines, run};
use waja_core::{App, kernel, paths, ui};
use waja_ext::gate::{self, Approve};
use waja_ext::tools::{self, Tool, ToolResult};
use waja_ext::{agent, agents, chat, commands as life, input, llm, session, terminal};
use waja_plugins::front::{self, Channel, Open};
use waja_protocol::{
    Allow, Ask, FromWaja, Hint, PermissionMode, Reason, Step, StepState, ToWaja, Why, decode_from, encode_to,
};
use waja_util::{Cancel, Error, Result};

use crate::schema;
use crate::support::{T, URL, again, beside, lock_free, run_paused, start_with};

mod rooms;
mod threads;

const TABLE: Table = Table {
    modules: waja_ext::MODULES,
    plugins: waja_plugins::PLUGINS,
};

const LIMIT: Duration = Duration::from_secs(20);

const NEW: &str = "Error: This needs a new program, which a front end starts itself\n";

/// A front end in memory. Every line it is sent has to be a message it knows.
#[derive(Default)]
struct Wire {
    sent: RefCell<Vec<FromWaja>>,
    input: Lines,
    schema: OnceCell<Value>,
    approve: Cell<Option<Approve>>,
    permissions: RefCell<Option<waja_protocol::Permissions>>,
    keeper: Cell<bool>,
    /// The id of the chat, for after its end.
    chat: RefCell<String>,
    /// Whether the command `slow` or `work` runs, and what they and the tool `hold` wait for.
    slow: Cell<bool>,
    go: Cancel,
    /// Turns the plugin of [`eager`] still starts.
    more: Cell<u32>,
    /// Sent once the turn has asked for more messages for the last time.
    late: RefCell<Vec<ToWaja>>,
    /// Whether another turn is started behind the messages that are sent late.
    another: Cell<bool>,
    /// Whether the front end leaves behind them, while the turn is about to end.
    leaves: Cell<bool>,
    /// How the next call for more messages fails.
    breaks: Cell<Option<Breaks>>,
    /// Whether the turn is stopped the next time it asks for more messages.
    halts: Cell<bool>,
    /// What the tool `late` was answered.
    allowed: Cell<Option<gate::Allow>>,
}

/// How a hook fails a call.
#[derive(Clone, Copy)]
enum Breaks {
    /// It returns the error.
    Returned,
    /// It leaves the error in the call.
    Left,
}

impl Channel for Wire {
    fn send(&self, line: &str) {
        assert!(!line.contains('\n'), "one line: {line:?}");
        let value: Value = serde_json::from_str(line).expect("a line is JSON");
        let schema = self.schema.get_or_init(schema::load);
        assert_eq!(schema::check(schema, "from_waja", &value), Ok(()), "{line}");
        let message = decode_from(line).expect("a line is a message");
        assert!(!matches!(message, FromWaja::Unknown(_)), "{line}");
        self.sent.borrow_mut().push(message);
    }

    fn recv(&self) -> LocalBoxFuture<'_, Result<Option<String>>> {
        self.input.read_line()
    }
}

impl Wire {
    fn sent(&self) -> Vec<FromWaja> {
        // Compare legacy events independently of wall-clock timing. Validate the
        // optional per-exchange extension before removing it from the comparison.
        let mut events = self.sent.borrow().clone();
        for event in &mut events {
            // where a turn begins is told by every one and compared on its own, see `places`
            if let FromWaja::Turn { at, .. } = event {
                assert!(at.take().is_some(), "a turn tells its place");
            }
            if let FromWaja::Usage(map) = event
                && let Some(value) = map.remove("waja")
            {
                let sample = waja_protocol::Sample::read(&value).unwrap();
                assert_eq!(value, sample.value());
                assert!(sample.decode_ms <= sample.ms);
                if let Some(context) = map.remove("context") {
                    let shares = waja_protocol::Share::list(&context);
                    let held = shares.iter().map(|share| (share.kind.clone(), share.tokens));
                    assert_eq!(held.collect::<std::collections::BTreeMap<_, _>>(), sample.parts);
                }
            }
        }
        events
    }

    /// The place that each turn told.
    fn places(&self) -> Vec<u64> {
        let place = |message: &FromWaja| match message {
            FromWaja::Turn { at, .. } => *at,
            _ => None,
        };
        self.sent.borrow().iter().filter_map(place).collect()
    }

    fn say(&self, message: &ToWaja) {
        self.input.push(&encode_to(message));
    }

    fn message(&self, text: &str) {
        self.hinted(text, &[]);
    }

    /// Sends a message with words as they were said and what they mean.
    fn hinted(&self, text: &str, hints: &[(&str, &str)]) {
        self.say(&message(1, text, hints));
    }

    /// Sends a message while a turn runs and waits until it is in the queue.
    async fn queue(&self, id: u64, text: &str, hints: &[(&str, &str)]) {
        self.say(&message(id, text, hints));
        self.until("the message waits", |sent| sent.contains(&FromWaja::Queued { id }))
            .await;
    }

    fn answer(&self, id: u64, allow: Allow) {
        self.say(&ToWaja::Answer { id, allow });
    }

    /// Waits for the question with this number.
    async fn question(&self, id: u64) -> Ask {
        let find = |sent: &[FromWaja]| questions(sent).into_iter().find(|ask| ask.id == id);
        self.until("the question is asked", |sent| find(sent).is_some()).await;
        find(&self.sent()).expect("the question")
    }

    /// Waits until the tool `name` runs.
    async fn running(&self, name: &str) {
        self.until(name, |sent| {
            steps(sent).iter().any(|step| step.tool.as_deref() == Some(name))
        })
        .await;
    }

    async fn ends(&self, count: usize) {
        self.until("the turns end", |sent| ends(sent) == count).await;
    }

    fn command(&self, id: u64, line: &str) {
        self.say(&ToWaja::Command { id, line: line.into() });
    }

    /// Waits until what was sent is `ready`.
    async fn until(&self, what: &str, ready: impl Fn(&[FromWaja]) -> bool) {
        let waited = timeout(LIMIT, async {
            while !ready(&self.sent()) {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        });
        if waited.await.is_err() {
            panic!("not within {LIMIT:?}: {what}; sent: {:#?}", self.sent());
        }
    }

    /// Sends a message and waits for the end of its turn.
    async fn turn(&self, text: &str) {
        self.hinted_turn(text, &[]).await;
    }

    async fn hinted_turn(&self, text: &str, hints: &[(&str, &str)]) {
        let before = ends(&self.sent());
        self.hinted(text, hints);
        self.until("the turn ends", |sent| ends(sent) > before).await;
    }

    /// Waits for the `bad` that a line gets.
    async fn refused(&self, push: impl FnOnce()) -> String {
        let told = |sent: &[FromWaja]| -> Vec<String> {
            let texts = sent.iter().filter_map(|message| match message {
                FromWaja::Bad { text, .. } => Some(text.clone()),
                _ => None,
            });
            texts.collect()
        };
        let before = told(&self.sent()).len();
        push();
        self.until("the line is refused", |sent| told(sent).len() > before)
            .await;
        told(&self.sent())[before].clone()
    }

    async fn change_access(&self, id: u64, generation: u64, enabled: bool) -> i32 {
        self.say(&ToWaja::TurnAccess {
            id,
            generation,
            enabled,
        });
        self.until("access reply", |sent| reply(sent, id).is_some()).await;
        reply(&self.sent(), id).unwrap().1
    }

    /// Runs a command and gives its output and code.
    async fn reply(&self, id: u64, line: &str) -> (String, i32) {
        self.command(id, line);
        self.until(line, |sent| reply(sent, id).is_some()).await;
        reply(&self.sent(), id).expect("the reply")
    }
}

fn message(id: u64, text: &str, hints: &[(&str, &str)]) -> ToWaja {
    let hint = |(said, means): &(&str, &str)| Hint {
        said: (*said).into(),
        means: (*means).into(),
    };
    ToWaja::Message {
        compose: Default::default(),
        id,
        text: text.into(),
        hints: hints.iter().map(hint).collect(),
    }
}

/// How many turns ended.
fn ends(sent: &[FromWaja]) -> usize {
    sent.iter().filter(|m| is_end(m)).count()
}

fn is_end(message: &FromWaja) -> bool {
    matches!(message, FromWaja::Done {} | FromWaja::Error { .. })
}

fn reply(sent: &[FromWaja], wanted: u64) -> Option<(String, i32)> {
    sent.iter().find_map(|message| match message {
        FromWaja::Reply { id, output, code } if *id == wanted => Some((output.clone(), *code)),
        _ => None,
    })
}

fn steps(sent: &[FromWaja]) -> Vec<Step> {
    let steps = sent.iter().filter_map(|message| match message {
        FromWaja::Step(step) => Some(step.clone()),
        _ => None,
    });
    steps.collect()
}

fn questions(sent: &[FromWaja]) -> Vec<Ask> {
    let questions = sent.iter().filter_map(|message| match message {
        FromWaja::Ask(ask) => Some(ask.clone()),
        _ => None,
    });
    questions.collect()
}

/// How every question ended, by its number.
fn closed(sent: &[FromWaja]) -> Vec<(u64, Allow)> {
    let closed = sent.iter().filter_map(|message| match message {
        FromWaja::Asked { id, allow } => Some((*id, *allow)),
        _ => None,
    });
    closed.collect()
}

/// The numbers of the messages the model was told, in that order.
fn reads(sent: &[FromWaja]) -> Vec<u64> {
    let reads = sent.iter().filter_map(|message| match message {
        FromWaja::Read { id } => Some(*id),
        _ => None,
    });
    reads.collect()
}

/// What was sent, but for what the model said and what it cost.
fn quiet(sent: &[FromWaja]) -> Vec<FromWaja> {
    let said = |m: &&FromWaja| {
        !matches!(
            m,
            FromWaja::Delta { .. } | FromWaja::Usage(_) | FromWaja::Assistant { .. }
        )
    };
    sent.iter().filter(said).cloned().collect()
}

/// The output of every step that ended.
fn outputs(sent: &[FromWaja]) -> Vec<String> {
    steps(sent).into_iter().filter_map(|step| step.output).collect()
}

fn at(sent: &[FromWaja], wanted: &FromWaja) -> usize {
    sent.iter()
        .position(|message| message == wanted)
        .unwrap_or_else(|| panic!("no {wanted:?} in {sent:#?}"))
}

fn turn(why: Why) -> FromWaja {
    FromWaja::Turn {
        why,
        at: None,
        text: None,
        from: None,
    }
}

fn error(text: &str) -> FromWaja {
    FromWaja::Error { text: text.into() }
}

fn bad(id: Option<u64>, text: &str) -> FromWaja {
    FromWaja::Bad { id, text: text.into() }
}

fn told(id: u64, allow: Allow) -> FromWaja {
    FromWaja::Asked { id, allow }
}

fn queued(id: u64) -> FromWaja {
    FromWaja::Queued { id }
}

fn read(id: u64) -> FromWaja {
    FromWaja::Read { id }
}

/// What a turn that only answers sends.
fn answered(why: Why, text: &str) -> Vec<FromWaja> {
    vec![
        turn(why),
        FromWaja::Delta { text: text.into() },
        FromWaja::Usage(Map::new()),
        FromWaja::Assistant { text: text.into() },
        FromWaja::Done {},
    ]
}

/// Serves the [`Wire`] of the app until its front end is gone.
fn wire_command(app: &App, _args: String) -> LocalBoxFuture<'_, Result<()>> {
    Box::pin(async move {
        let wire = app.state::<Wire>();
        let approve = wire.approve.get();
        let permissions = wire.permissions.take();
        let keeper = wire.keeper.get();
        let open = Open {
            approve,
            permissions,
            keeper,
        };
        front::serve(app, wire, open).await
    })
}

fn slow_command(app: &App, _args: String) -> LocalBoxFuture<'_, Result<()>> {
    Box::pin(async move {
        let wire = app.state::<Wire>();
        wire.slow.set(true);
        wire.go.cancelled().await;
        ui::write(app, "slow")
    })
}

/// Works on the conversation outside of any turn.
fn work_command(app: &App, _args: String) -> LocalBoxFuture<'_, Result<()>> {
    Box::pin(agent::work(app, |app| {
        Box::pin(async move {
            let wire = app.state::<Wire>();
            wire.slow.set(true);
            wire.go.cancelled().await;
            Ok(())
        })
    }))
}

fn leave_command(_app: &App, _args: String) -> LocalBoxFuture<'_, Result<()>> {
    Box::pin(async { Err(Error::Exit(3)) })
}

/// Starts the program again without being one of the commands that are known to.
fn anew_command(app: &App, args: String) -> LocalBoxFuture<'_, Result<()>> {
    Box::pin(async move {
        match args.as_str() {
            "change" => chat::change(app, "", ""),
            "restart" => life::restart(app, Vec::new(), true),
            _ => life::reload(app, ""),
        }
    })
}

fn read_command(app: &App, _args: String) -> LocalBoxFuture<'_, Result<()>> {
    Box::pin(async move {
        let line = ui::read(app).await?;
        ui::write(app, &format!("{line:?}"))
    })
}

/// Waits until the turn is interrupted.
fn wait_run(app: &App, _args: Settings) -> LocalBoxFuture<'_, Result<ToolResult>> {
    Box::pin(async move {
        kernel::cancel(app).cancelled().await;
        Err(Error::Interrupted { partial: None })
    })
}

/// As `wait`, but it ends a moment later, so whoever waited for the turn first goes on first.
fn linger_run(app: &App, args: Settings) -> LocalBoxFuture<'_, Result<ToolResult>> {
    Box::pin(async move {
        let ended = wait_run(app, args).await;
        tokio::time::sleep(Duration::from_millis(20)).await;
        ended
    })
}

/// Waits until it is let go.
fn hold_run(app: &App, _args: Settings) -> LocalBoxFuture<'_, Result<ToolResult>> {
    Box::pin(async move {
        let (wire, cancel) = (app.state::<Wire>(), kernel::cancel(app));
        tokio::select! {
            () = cancel.cancelled() => Err(Error::Interrupted { partial: None }),
            () = wire.go.cancelled() => Ok(ToolResult::text("held")),
        }
    })
}

/// Asks the user itself, and gives up when it is let go.
fn impatient_run(app: &App, _args: Settings) -> LocalBoxFuture<'_, Result<ToolResult>> {
    Box::pin(async move {
        let wire = app.state::<Wire>();
        tokio::select! {
            allow = ask(app) => Ok(ToolResult::text(format!("{allow:?}"))),
            () = wire.go.cancelled() => Ok(ToolResult::text("gave up")),
        }
    })
}

/// Waits until the turn is interrupted, and asks the user only then.
fn late_run(app: &App, args: Settings) -> LocalBoxFuture<'_, Result<ToolResult>> {
    Box::pin(async move {
        let ended = wait_run(app, args).await;
        app.state::<Wire>().allowed.set(Some(ask(app).await));
        ended
    })
}

async fn ask(app: &App) -> gate::Allow {
    let question = gate::Question {
        step: None,
        tool: "mine".into(),
        args: Settings::new(),
        cwd: app.cwd(),
        reason: gate::Reason::Change,
    };
    let answered = gate::ASK.call(app, question, |_, _| Box::pin(async { Ok(gate::Allow::No) }));
    answered.await.expect("an answer")
}

/// Ends the program once a message waits.
fn quit_run(app: &App, _args: Settings) -> LocalBoxFuture<'_, Result<ToolResult>> {
    Box::pin(async move {
        let wire = app.state::<Wire>();
        wire.until("a message waits", |sent| {
            sent.iter().any(|m| matches!(m, FromWaja::Queued { .. }))
        })
        .await;
        Err(Error::Exit(3))
    })
}

fn fine_run(_app: &App, _args: Settings) -> LocalBoxFuture<'_, Result<ToolResult>> {
    Box::pin(async { Ok(ToolResult::text("it is fine")) })
}

fn broken_run(_app: &App, _args: Settings) -> LocalBoxFuture<'_, Result<ToolResult>> {
    Box::pin(async { Err(Error::Runtime("it broke".into())) })
}

/// A bug in a tool.
fn panics_run(_app: &App, _args: Settings) -> LocalBoxFuture<'_, Result<ToolResult>> {
    Box::pin(async {
        tokio::task::yield_now().await;
        panic!("a bug in a tool")
    })
}

fn long_run(_app: &App, _args: Settings) -> LocalBoxFuture<'_, Result<ToolResult>> {
    Box::pin(async { Ok(ToolResult::text("ก".repeat(tools::LIMIT + 1))) })
}

fn going_run(_app: &App, _args: Settings) -> LocalBoxFuture<'_, Result<ToolResult>> {
    Box::pin(async {
        Ok(ToolResult {
            text: "it goes on".into(),
            ..ToolResult::default()
        })
    })
}

/// Runs a command line inside the turn, where nothing is captured, and gives what it said.
fn inside_run(app: &App, args: Settings) -> LocalBoxFuture<'_, Result<ToolResult>> {
    Box::pin(async move {
        let line = args["line"].as_str().unwrap_or_default().to_string();
        commands::run(app, &line).await?;
        Ok(ToolResult::text("ran"))
    })
}

/// The front end in memory, and tools and commands that end in every way.
fn with_wire(setup: &mut Setup) -> Result<()> {
    let handlers: [(&'static str, commands::Handler); 6] = [
        ("wire", wire_command),
        ("slow", slow_command),
        ("work", work_command),
        ("leave", leave_command),
        ("anew", anew_command),
        ("read", read_command),
    ];
    for (name, run) in handlers {
        commands::register(
            setup,
            Command {
                name,
                description: "For the tests",
                run,
                aliases: &[],
                options: &[],
            },
        );
    }
    tools::register(setup, |_| Ok(tool("wait", wait_run)));
    tools::register(setup, |_| Ok(tool("linger", linger_run)));
    tools::register(setup, |_| Ok(tool("hold", hold_run)));
    tools::register(setup, |_| Ok(tool("impatient", impatient_run)));
    tools::register(setup, |_| Ok(tool("late", late_run)));
    tools::register(setup, |_| Ok(tool("quit", quit_run)));
    tools::register(setup, |_| Ok(tool("fine", fine_run)));
    tools::register(setup, |_| Ok(tool("broken", broken_run)));
    tools::register(setup, |_| Ok(tool("panics", panics_run)));
    tools::register(setup, |_| Ok(tool("long", long_run)));
    tools::register(setup, |_| Ok(tool("going", going_run)));
    tools::register(setup, |_| Ok(tool("inside", inside_run)));
    setup.before(&kernel::ANSWER, 0, |_, call| match call.args.text.as_str() {
        "not begun" => Err(Error::Runtime("No turn for this one".into())),
        _ => Ok(()),
    });
    setup.before(&kernel::MESSAGE, 0, |_, call| match call.args.as_str() {
        "refused" => Err(Error::Runtime("Not this one".into())),
        _ => Ok(()),
    });
    setup.before_async(&kernel::MESSAGE, 0, |app, call| {
        Box::pin(async move {
            let wire = app.state::<Wire>();
            match call.args.as_str() {
                "prepare access test" => {
                    wire.slow.set(true);
                    wire.go.cancelled().await;
                    return Ok(());
                }
                "hasty" => {
                    tokio::task::yield_now().await; // until everybody who waits for the turn does
                    wire.message("two"); // read before any of them hears that it ended
                }
                "hasty, with one waiting" => {
                    wire.queue(2, "two", &[]).await;
                    wire.say(&message(3, "three", &[]));
                }
                _ => return Ok(()),
            }
            Err(Error::Runtime("Not this one".into()))
        })
    });
    setup.before(&agent::TURN, 0, |app, call| {
        if call.args == "behind another" {
            agent::content(app, "another")?;
        }
        Ok(())
    });
    setup.before(&agent::CONTENT, 0, |_, call| {
        if call.args == "another word" {
            call.args = "a word of mine".into();
        }
        Ok(())
    });
    setup.after(&agent::CONTENT, 0, |_, call| match call.args.as_str() {
        "in parts" => {
            call.result = Some(json!([{"type": "text", "text": "in"}, {"type": "text", "text": "parts"}]));
            Ok(())
        }
        "unreadable" => Err(Error::Runtime("What is this?".into())),
        _ => Ok(()),
    });
    setup.after_async(&agent::MORE, 1, |app, call| {
        Box::pin(async move {
            let wire = app.state::<Wire>();
            if wire.halts.take() {
                wire.reply(90, "stop").await;
            }
            match wire.breaks.take() {
                Some(Breaks::Returned) => Err(Error::Runtime("No more".into())),
                Some(Breaks::Left) => {
                    call.error = Some(Error::Runtime("No more".into()));
                    Ok(())
                }
                None => Ok(()),
            }
        })
    });
    // behind everybody else: what is sent here comes too late for this turn
    setup.after_async(&agent::MORE, i32::MAX, |app, call| {
        Box::pin(async move {
            let wire = app.state::<Wire>();
            let late = if call.args { Vec::new() } else { wire.late.take() };
            for message in &late {
                wire.say(message);
            }
            let wait = |sent: &[FromWaja]| {
                late.iter().all(|message| match message {
                    ToWaja::Message { id, .. } => sent.contains(&queued(*id)),
                    _ => true,
                })
            };
            wire.until("the late messages wait", wait).await;
            if wire.another.take() {
                let app = app.rc();
                tokio::task::spawn_local(async move { kernel::answer(&app, "more", false).await });
                tokio::task::yield_now().await; // until it waits for this turn
            }
            if wire.leaves.take() {
                wire.input.close();
            }
            Ok(())
        })
    });
    Ok(())
}

fn tool(name: &str, run: tools::ToolFn) -> Tool {
    Tool {
        name: name.into(),
        description: format!("The tool {name}"),
        parameters: json!({"type": "object", "properties": {}}),
        run,
    }
}

/// With a plugin that starts the next turn itself the moment one ends, ahead of everybody else
/// who waits for that.
fn eager(setup: &mut Setup) -> Result<()> {
    with_wire(setup)?;
    setup.before(&kernel::ANSWERED, i32::MIN, |app, _| {
        let wire = app.state::<Wire>();
        if wire.more.get() > 0 {
            wire.more.set(wire.more.get() - 1);
            let app = app.rc();
            tokio::task::spawn_local(async move { kernel::answer(&app, "more", false).await });
        }
        Ok(())
    });
    Ok(())
}

fn wired(replies: Vec<Reply>) -> T {
    start_with(&TABLE, &["--isolated", "wire"], replies, json!({}), Some(with_wire))
}

/// What a shell needs: the test world's environment is empty.
fn shell_ready(t: &T) {
    t.app.set_env("PATH", Some("/usr/bin:/bin:/usr/sbin:/sbin"));
    t.app.set_env("BASH_SILENCE_DEPRECATION_WARNING", Some("1"));
}

/// Runs the program and `script` beside it, then the front end leaves. Gives the exit code.
fn front(t: &T, script: impl AsyncFnOnce(&Wire)) -> i32 {
    run(beside_program(t, script))
}

async fn beside_program(t: &T, script: impl AsyncFnOnce(&Wire)) -> i32 {
    let app = t.app.clone();
    let program = tokio::task::spawn_local(async move { kernel::run(&app, app.argv()).await });
    let wire = t.app.state::<Wire>();
    script(&wire).await;
    wire.input.close();
    let code = timeout(LIMIT, program).await.expect("the program ends in time");
    life::shutdown(&t.app, false).expect("what the program holds is released");
    assert_eq!(t.world.out.text(), "", "all that is said goes through the channel");
    code.expect("the program does not panic").expect("run gives a code")
}

fn chat_folder(t: &T) -> PathBuf {
    chat::folder(&t.app, "").expect("a chat is open")
}

fn read_json(file: PathBuf) -> Value {
    let text = std::fs::read_to_string(&file).unwrap_or_else(|e| panic!("{}: {e}", file.display()));
    serde_json::from_str(&text).expect("JSON")
}

/// What the chat keeps of what was typed and written.
fn scrollback(t: &T) -> Vec<Value> {
    let lines = chat::lines(&chat_folder(t).join("scrollback.jsonl")).expect("a scrollback");
    lines
        .iter()
        .map(|line| serde_json::from_str(line).expect("JSON"))
        .collect()
}

/// The content of the last message of a request to the model.
fn asked(t: &T, request: usize) -> Value {
    let body = t.model.requests()[request].body.clone().expect("a body");
    body["messages"]
        .as_array()
        .expect("messages")
        .last()
        .expect("a message")["content"]
        .clone()
}

#[test]
fn two_turns_in_one_program() {
    let t = wired(vec![chat_text("a"), chat_text("b")]);
    let code = front(&t, async |wire| {
        wire.turn("หนึ่ง").await;
        wire.turn("สอง").await;
    });
    assert_eq!(code, 0);
    let mut wanted = vec![FromWaja::Session {
        id: chat::meta(&t.app)["id"].as_str().unwrap().into(),
        protocol: 2,
        features: front::FEATURES.iter().map(|name| name.to_string()).collect(),
        agent: None,
    }];
    wanted.extend(answered(Why::Message, "a"));
    wanted.extend(answered(Why::Message, "b"));
    assert_eq!(t.app.state::<Wire>().sent(), wanted);
    assert_eq!(asked(&t, 0), "หนึ่ง");
    assert_eq!(asked(&t, 1), "สอง");
    let second = t.model.requests()[1].body.clone().unwrap();
    assert_eq!(second["messages"].as_array().unwrap().len(), 4, "one conversation");
    t.model.assert_exhausted();
}

#[test]
fn visible_browser_round_trip_ignores_an_unrelated_reply() {
    let t = wired(vec![
        chat_tool_calls(&[(
            "page",
            "browser",
            r#"{"action":"read","target":0,"text":"","description":"Read visible page"}"#,
        )]),
        chat_tool_calls(&[(
            "result",
            "browser",
            r#"{"action":"click","target":3,"text":"ดูผล","description":"คลิกดูผล"}"#,
        )]),
        chat_text("done"),
    ]);
    t.app.set_env("WAJA_APP_BROWSER", Some("1"));
    front(&t, async |wire| {
        wire.message("อ่านหน้าเว็บ");
        wire.until("read the visible browser", |messages| {
            messages
                .iter()
                .any(|m| matches!(m,FromWaja::Browser{id:1,action,..} if action=="read"))
        })
        .await;
        for (id, text) in [(99, "wrong-page"), (1, "เนื้อหาทดสอบ")] {
            wire.say(&ToWaja::BrowserResult {
                id,
                ok: true,
                text: text.into(),
            });
        }
        wire.until("click by ID and label", |sent| {
            sent.iter()
                .any(|m| matches!(m,FromWaja::Browser{id:2,action,target:3,text,..} if action=="click" && text=="ดูผล"))
        })
        .await;
        wire.say(&ToWaja::BrowserResult {
            id: 2,
            ok: true,
            text: "done".into(),
        });
        wire.ends(1).await;
    });
    let request = t.model.requests()[1].body.as_ref().unwrap().to_string();
    assert!(request.contains("เนื้อหาทดสอบ"));
    assert!(!request.contains("wrong-page"));
}

#[test]
fn an_address_in_the_wrong_place_is_opened_and_judged_as_the_address() {
    let misplaced = r#"{"action":"open","target":"https://docs.test/a","description":"เปิดคู่มือ"}"#;
    let replies = || vec![chat_tool_calls(&[("page", "browser", misplaced)]), chat_text("done")];

    let t = wired(replies());
    t.app.set_env("WAJA_APP_BROWSER", Some("1"));
    front(&t, async |wire| {
        wire.message("เปิดคู่มือ");
        wire.until("open the address", |sent| {
            sent.iter().any(|m| {
                matches!(m, FromWaja::Browser{action,target:0,text,..} if action=="open" && text=="https://docs.test/a")
            })
        })
        .await;
        wire.say(&ToWaja::BrowserResult {
            id: 1,
            ok: true,
            text: "เนื้อหาคู่มือ".into(),
        });
        wire.ends(1).await;
    });
    let request = t.model.requests()[1].body.as_ref().unwrap().to_string();
    assert!(request.contains("เนื้อหาคู่มือ"), "{request}");

    let rules = json!({"permissions": {"rules": [{"action": "webfetch", "resource": "https://docs.test/*", "effect": "deny"}]}});
    let t = start_with(&TABLE, &["--isolated", "wire"], replies(), rules, Some(with_wire));
    t.app.set_env("WAJA_APP_BROWSER", Some("1"));
    front(&t, async |wire| wire.turn("เปิดคู่มือ").await);
    let sent = t.app.state::<Wire>().sent();
    assert!(
        !sent.iter().any(|m| matches!(m, FromWaja::Browser { .. })),
        "the rule holds"
    );
    let told = asked(&t, 1).to_string();
    assert!(
        told.contains("Refused by the rule webfetch https://docs.test/*"),
        "{told}"
    );
}

#[test]
fn desktop_preview_instructions_keep_the_server_session_free_of_probes() {
    for enabled in [false, true] {
        let t = wired(vec![chat_text("done")]);
        t.app.set_env("WAJA_APP_BROWSER", enabled.then_some("1"));
        front(&t, async |wire| wire.turn("รันเว็บ localhost").await);
        let requests = t.model.requests();
        let system = requests[0].body.as_ref().unwrap()["messages"][0]["content"]
            .as_str()
            .unwrap();
        assert_eq!(system.contains("<web_preview>"), enabled);
        if enabled {
            assert!(system.contains("background=true"));
            assert!(system.contains("different session"));
            assert!(system.contains("literal loopback URL"));
            assert!(system.contains("Never construct search or destination URLs"));
        }
    }
}

#[test]
fn public_progress_precedes_the_batch_and_is_not_a_command() {
    let t = wired(vec![
        chat_tool_calls(&[
            ("a", "terminal", r#"{"command":"pwd","progress":"กำลังตรวจโฟลเดอร์"}"#),
            ("b", "terminal", r#"{"command":"ls","progress":"second update"}"#),
        ]),
        chat_tool_calls(&[("c", "terminal", r#"{"command":"pwd","progress":"Checking again"}"#)]),
        chat_text("finished"),
    ]);
    shell_ready(&t);
    front(&t, async |wire| wire.turn("check").await);
    let sent = t.app.state::<Wire>().sent();
    let visible: Vec<_> = sent
        .iter()
        .filter_map(|event| match event {
            FromWaja::Assistant { text } => Some(text.as_str()),
            FromWaja::Step(step) if step.state == StepState::Running => step.text.as_deref(),
            _ => None,
        })
        .collect();
    assert_eq!(
        visible,
        ["กำลังตรวจโฟลเดอร์", "pwd", "ls", "Checking again", "pwd", "finished"]
    );
    let count = agent::messages(&t.app).borrow().len();
    assert!(chat::meta(&t.app)["work_times"][count.to_string()]["ms"].is_u64());
    let body = t.model.requests()[0].body.clone().unwrap();
    assert!(
        body["messages"][0]["content"]
            .as_str()
            .unwrap()
            .contains("<chat_progress>")
    );
    // a model that is told to keep its reasoning to itself leaves it out
    assert!(!body.to_string().contains("private reasoning"));
    assert!(
        body["tools"]
            .as_array()
            .unwrap()
            .iter()
            .any(|tool| tool["function"]["name"] == "terminal"
                && tool["function"]["parameters"]["properties"]["progress"]["type"] == "string")
    );
}

/// What the model says of a command is for the user to read. It is never part of what runs, nor of what
/// is asked for.
#[test]
fn a_call_says_what_it_is_for_beside_its_command_and_a_plan_is_told_whole() {
    let t = wired(vec![
        chat_tool_calls(&[
            (
                "a",
                "todo",
                r#"{"title":"I will look at the folder","items":[{"text":"look","status":"in_progress"},{"text":"tell","status":"pending"}]}"#,
            ),
            (
                "b",
                "terminal",
                r#"{"command":"pwd","description":"Find out where we are","progress":""}"#,
            ),
        ]),
        chat_text("finished"),
    ]);
    shell_ready(&t);
    front(&t, async |wire| wire.turn("look at the folder").await);
    let sent = t.app.state::<Wire>().sent();
    let begun: Vec<_> = sent
        .iter()
        .filter_map(|event| match event {
            FromWaja::Step(step) if step.state == StepState::Running => Some(step),
            _ => None,
        })
        .collect();
    let [todo, shell] = begun.as_slice() else {
        panic!("{begun:?}")
    };
    let plan = todo.plan.as_ref().unwrap();
    assert_eq!(plan.title.as_deref(), Some("I will look at the folder"));
    assert_eq!(plan.items.len(), 2);
    assert_eq!(
        (shell.text.as_deref(), shell.about.as_deref(), &shell.plan),
        (Some("pwd"), Some("Find out where we are"), &None)
    );
    let ended = sent.iter().any(|event| {
        matches!(event, FromWaja::Step(step) if step.state == StepState::Ok && (step.about.is_some() || step.plan.is_some()))
    });
    assert!(!ended, "it is told once");
}

/// A model may do all its work in scripts. It tells of that as well, and a script that says nothing runs.
#[test]
fn a_script_can_say_what_it_is_for_and_tell_how_the_work_goes() {
    let t = wired(vec![
        chat_tool_calls(&[(
            "a",
            "execute",
            r#"{"code":"return 1","description":"Count to one","progress":"I count first."}"#,
        )]),
        chat_tool_calls(&[("b", "execute", r#"{"code":"return 2"}"#)]),
        chat_text("finished"),
    ]);
    front(&t, async |wire| wire.turn("count").await);
    let told: Vec<_> = t
        .app
        .state::<Wire>()
        .sent()
        .into_iter()
        .filter_map(|event| match event {
            FromWaja::Assistant { text } => Some(text),
            FromWaja::Step(step) if step.state == StepState::Running => Some(format!("{:?}", step.about)),
            FromWaja::Step(step) => Some(format!("{:?}", step.state)),
            _ => None,
        })
        .collect();
    assert_eq!(
        told,
        [
            "I count first.",
            r#"Some("Count to one")"#,
            "Ok",
            "None",
            "Ok",
            "finished"
        ]
    );
}

#[test]
fn a_plan_without_a_name_is_still_taken() {
    let t = wired(vec![
        chat_tool_calls(&[("a", "todo", r#"{"items":[{"text":"look","status":"pending"}]}"#)]),
        chat_text("finished"),
    ]);
    front(&t, async |wire| wire.turn("look").await);
    let sent = t.app.state::<Wire>().sent();
    let ended = steps(&sent).pop().unwrap();
    assert_eq!(ended.state, StepState::Ok, "{:?}", ended.output);
    assert!(ended.output.unwrap().starts_with("0 of 1 done"));
}

/// The plan is a card in the app. Whoever does not want it says so in the config.
#[test]
fn a_front_end_has_the_plan_unless_the_config_turns_it_off() {
    for (config, on) in [(None, true), (Some(true), true), (Some(false), false)] {
        let t = wired(vec![chat_text("done")]);
        if let Some(set) = config {
            let config = json!({ "todo": set }).as_object().unwrap().clone();
            waja_core::config::save(&t.app, config, false).unwrap();
        }
        front(&t, async |wire| wire.turn("hello").await);
        let body = t.model.requests()[0].body.clone().unwrap();
        let tools = body["tools"].as_array().unwrap();
        let todo = tools.iter().find(|tool| tool["function"]["name"] == "todo");
        assert_eq!(todo.is_some(), on, "{config:?}");
        if let Some(todo) = todo {
            assert_eq!(todo["function"]["parameters"]["required"], json!(["title", "items"]));
        }
    }
}

#[test]
fn public_updates_follow_the_current_request_without_copying_it_into_the_schema() {
    let prompts = [
        "Check the saffron project",
        "ตรวจโปรเจกต์ saffron อีกครั้ง",
        "Report in English after reading 'รายงาน ข้อมูล.txt'",
        "Read README.md แล้วตอบเป็นภาษาไทย",
        "Resume el archivo '日本語.txt' en español",
    ];
    let t = wired(prompts.iter().map(|_| chat_text("done")).collect());
    shell_ready(&t);
    front(&t, async |wire| {
        for prompt in prompts {
            wire.turn(prompt).await;
        }
    });
    let requests = t.model.requests();
    assert_eq!(requests.len(), prompts.len());
    let mut previous = None;
    for request in &requests {
        let tools = request.body.as_ref().unwrap()["tools"].as_array().unwrap();
        let tool = tools.iter().find(|t| t["function"]["name"] == "terminal").unwrap();
        let description = tool["function"]["parameters"]["properties"]["progress"]["description"]
            .as_str()
            .unwrap();
        assert_eq!(
            tool["function"]["parameters"]["required"],
            json!(["command", "description"]),
            "a required note is written for every call, and each one splits the group of its steps"
        );
        for tool in tools {
            let required = &tool["function"]["parameters"]["required"];
            let asks = required
                .as_array()
                .is_some_and(|names| names.contains(&json!("progress")));
            assert!(!asks, "{tool}");
        }
        assert!(description.contains("Leave it out"), "{description}");
        assert!(description.contains("requested language"), "{description}");
        assert!(description.contains("filenames"), "{description}");
        assert!(!description.contains("saffron") && !description.contains("รายงาน"));
        // Quoted filenames and language switches must never override the
        // user's instructions by changing the tool schema.
        if let Some(last) = previous.replace(description) {
            assert_eq!(description, last);
        }
    }
    t.model.assert_exhausted();
}

/// The tools stand before everything else in a request. One that changes while a command runs makes the gateway
/// read the whole chat again.
#[test]
fn the_tools_stay_the_same_while_a_command_runs() {
    let t = wired(vec![
        chat_text("hello"),
        chat_tool_calls(&[(
            "a",
            "terminal",
            r#"{"command":"sleep 30","description":"Wait","background":true}"#,
        )]),
        chat_text("it runs"),
    ]);
    shell_ready(&t);
    front(&t, async |wire| {
        wire.turn("hi").await;
        wire.turn("go").await;
    });
    let requests = t.model.requests();
    let tools = |at: usize| requests[at].body.as_ref().unwrap()["tools"].clone();
    assert_eq!(requests.len(), 3);
    assert_eq!(tools(0), tools(1));
    assert_eq!(tools(1), tools(2));
    let all = tools(2);
    let mut all = all.as_array().unwrap().iter();
    let terminal = all.find(|t| t["function"]["name"] == "terminal").unwrap();
    let command = &terminal["function"]["parameters"]["properties"]["command"];
    assert!(command["minLength"].is_null(), "a wait gives none: {command}");
    let told = command["description"].as_str().unwrap();
    assert!(told.contains("Empty only"), "{told}");
}

#[test]
fn the_shell_is_kept_between_turns() {
    let t = wired(vec![
        chat_tool_calls(&[("c1", "terminal", r#"{"command":"cd src"}"#)]),
        chat_text("there"),
        chat_tool_calls(&[("c2", "terminal", r#"{"command":"pwd"}"#)]),
        chat_text("here"),
    ]);
    shell_ready(&t);
    std::fs::create_dir(t.app.cwd().join("src")).unwrap();
    front(&t, async |wire| {
        wire.turn("go").await;
        wire.turn("where").await;
        let outputs = outputs(&wire.sent());
        assert_eq!(outputs.len(), 2, "{outputs:?}");
        assert!(outputs[1].ends_with("/src"), "{outputs:?}");
    });
    t.model.assert_exhausted();
}

#[test]
fn steps_say_how_they_ended() {
    let t = wired(vec![
        chat_tool_calls(&[
            ("c1", "fine", r#"{"what":"one\nline"}"#),
            ("c2", "broken", "{}"),
            ("c3", "going", "{}"),
            ("c4", "long", "{}"),
            ("c5", "unheard", "{}"),
        ]),
        chat_text("ok"),
    ]);
    front(&t, async |wire| wire.turn("go").await);
    let sent = t.app.state::<Wire>().sent();
    let (running, ended): (Vec<Step>, Vec<Step>) = steps(&sent)
        .into_iter()
        .partition(|step| step.state == StepState::Running);
    let begun: Vec<(u64, &str, &str)> = running
        .iter()
        .map(|step| (step.id, step.tool.as_deref().unwrap(), step.text.as_deref().unwrap()))
        .collect();
    assert_eq!(
        begun,
        [
            (1, "fine", "one line"),
            (2, "broken", "broken"),
            (3, "going", "going"),
            (4, "long", "long"),
            (5, "", "unheard"),
        ]
    );
    assert!(running.iter().all(|step| step.took.is_none() && step.output.is_none()));
    let how: Vec<(u64, StepState)> = ended.iter().map(|step| (step.id, step.state)).collect();
    assert_eq!(
        how,
        [
            (1, StepState::Ok),
            (2, StepState::Failed),
            (3, StepState::Open),
            (4, StepState::Ok),
            (5, StepState::Failed),
        ]
    );
    assert!(ended.iter().all(|step| step.tool.is_none() && step.text.is_none()));
    assert!(
        ended
            .iter()
            .all(|step| step.took.is_some_and(|took| (0.0..20.0).contains(&took)))
    );
    let output = |at: usize| ended[at].output.as_deref().unwrap();
    assert_eq!(
        (output(0), output(1), output(2)),
        ("it is fine", "Error: it broke", "it goes on")
    );
    assert!(output(3).contains("[... output shortened ...]"));
    assert!(output(3).chars().count() < tools::LIMIT + 100);
    for step in &running {
        let end = ended.iter().find(|end| end.id == step.id).unwrap().clone();
        let (from, to) = (FromWaja::Step(step.clone()), FromWaja::Step(end));
        assert!(at(&sent, &from) < at(&sent, &to));
    }
    assert!(at(&sent, &turn(Why::Message)) < at(&sent, &FromWaja::Step(running[0].clone())));
    assert_eq!(sent.last(), Some(&FromWaja::Done {}));
}

#[test]
fn a_failed_turn_ends_with_error_and_the_next_one_runs() {
    let t = wired(vec![status(400, "bad"), chat_text("b")]);
    front(&t, async |wire| {
        wire.turn("one").await;
        wire.turn("refused").await; // fails before the model is asked
        wire.turn("two").await;
    });
    let mut wanted = vec![
        turn(Why::Message),
        error("test answered 400: bad"),
        turn(Why::Message),
        error("Not this one"),
    ];
    wanted.extend(answered(Why::Message, "b"));
    assert_eq!(t.app.state::<Wire>().sent()[1..], wanted);
    t.model.assert_exhausted();
}

#[test]
fn continue_goes_on_without_a_message() {
    let t = wired(vec![chat_text("a"), chat_text("b"), status(400, "bad"), chat_text("c")]);
    front(&t, async |wire| {
        let end = async |count: usize| wire.until("the turn ends", |sent| ends(sent) == count).await;
        wire.say(&ToWaja::Continue {});
        wire.until("it is refused", |sent| sent.len() == 2).await;
        assert_eq!(wire.sent()[1], bad(None, "There is no conversation to go on with"));
        wire.turn("one").await;
        wire.say(&ToWaja::Continue {});
        end(2).await;
        wire.say(&ToWaja::Continue {});
        end(3).await;
        assert_eq!(wire.reply(5, "/continue").await, (String::new(), 0));
        end(4).await;
    });
    let sent = t.app.state::<Wire>().sent();
    let mut wanted = answered(Why::Message, "a");
    wanted.extend(answered(Why::Continue, "b"));
    wanted.extend([turn(Why::Continue), error("test answered 400: bad")]);
    wanted.extend(answered(Why::Continue, "c"));
    let turns: Vec<FromWaja> = sent[2..]
        .iter()
        .filter(|message| !matches!(message, FromWaja::Reply { .. }))
        .cloned()
        .collect();
    assert_eq!(turns, wanted);
    let inputs = read_json(chat_folder(&t).join("inputs.json"));
    assert_eq!(inputs, json!(["one"]), "going on is no input");
    t.model.assert_exhausted();
}

#[test]
fn stop_keeps_partial_terminal_output_and_records_the_cancellation() {
    let command = "echo started; touch ready; sleep 60";
    let t = wired(vec![chat_tool_calls(&[("c1", "terminal", &shell(1, command))])]);
    shell_ready(&t);
    front(&t, async |wire| {
        wire.message("go");
        wire.until("the terminal has written output", |_| made(&t, "ready"))
            .await;
        wire.command(2, "stop");
        wire.ends(1).await;
        let sent = wire.sent();
        let ended = steps(&sent).pop().unwrap();
        assert_eq!(ended.state, StepState::Stopped);
        let text = ended.output.unwrap();
        assert!(text.contains("started") && text.ends_with(tools::INTERRUPTED), "{text}");
        assert_eq!(sent.last(), Some(&error("Interrupted")));
    });
    let file = chat_folder(&t).join("messages.jsonl");
    let (all, _) = agent::stored(&file, "test").unwrap();
    assert_eq!(agent::step_states(&file, &all).last(), Some(&StepState::Stopped));
    t.model.assert_exhausted();
}

#[test]
fn stop_is_heard_while_another_command_is_answered() {
    let t = wired(vec![chat_tool_calls(&[("c1", "wait", "{}")])]);
    front(&t, async |wire| {
        wire.message("go");
        wire.until("the tool runs", |sent| !steps(sent).is_empty()).await;
        wire.command(7, "slow");
        wire.command(8, "help");
        wire.until("the command runs", |_| wire.slow.get()).await;
        wire.command(9, "/stop");
        wire.until("the turn ends", |sent| ends(sent) == 1).await;
        let sent = wire.sent();
        assert_eq!(reply(&sent, 9), Some((String::new(), 0)));
        assert_eq!(sent.last(), Some(&error("Interrupted")));
        assert_eq!(steps(&sent).last().unwrap().state, StepState::Stopped);
        assert_eq!((reply(&sent, 7), reply(&sent, 8)), (None, None), "one after another");
        wire.go.cancel();
        wire.until("the other commands are answered", |sent| reply(sent, 8).is_some())
            .await;
        let sent = wire.sent();
        assert_eq!(reply(&sent, 7), Some(("slow\n".into(), 0)));
        let numbers: Vec<u64> = sent
            .iter()
            .filter_map(|message| match message {
                FromWaja::Reply { id, .. } => Some(*id),
                _ => None,
            })
            .collect();
        assert_eq!(numbers, [9, 7, 8]);
        assert_eq!(
            wire.reply(10, "stop").await,
            ("Error: No message is being answered\n".into(), 1)
        );
    });
    t.model.assert_exhausted();
}

/// A front end plays the examples to show what Waja does, so they are what this program sends. Only
/// `member` is of a version to come.
#[test]
fn the_examples_are_what_this_program_sends() {
    let notion = json!({"mcp": {"notion": {"url": "https://mcp.notion.com/mcp"}}});
    let t = start_with(&TABLE, &[], Vec::new(), notion, None);
    tools::offer_todo(&t.app, true); // as in the chat of a front end
    let tools: Vec<String> = tools::schemas(&t.app)
        .unwrap()
        .iter()
        .map(|tool| tool["function"]["name"].as_str().unwrap().to_string())
        .collect();
    let file = schema::protocol_dir().join("examples/from_waja.jsonl");
    let lines = std::fs::read_to_string(file).expect("the examples");
    let mut going: Vec<(u64, bool)> = Vec::new(); // the steps that run, and whether a question waits
    let mut asked = BTreeMap::new();
    let mut in_turn = false;
    assert!(lines.starts_with("{\"session\""));
    for line in lines.lines() {
        match &decode_from(line).expect("a message") {
            FromWaja::Session { features, .. } => {
                assert_eq!(features, front::FEATURES, "{line}");
                assert!(going.is_empty() && asked.is_empty() && !in_turn, "{line}");
            }
            FromWaja::Turn { .. } => assert!(!std::mem::replace(&mut in_turn, true), "{line}"),
            FromWaja::Done {} | FromWaja::Error { .. } => {
                assert!(std::mem::take(&mut in_turn) && going.is_empty(), "{line}");
            }
            FromWaja::Step(step) if step.state == StepState::Running => {
                let tool = step.tool.as_ref().unwrap();
                // a script looks for tools by a function, which is no tool of the model
                let searches = step.parent.is_some() && matches!(tool.as_str(), "search_tools" | "load_tools");
                assert!(tools.contains(tool) || searches, "{line}");
                assert!(step.text.is_some() && step.took.is_none() && step.output.is_none());
                going.push((step.id, false));
            }
            FromWaja::Step(step) => {
                assert!(step.took.is_some() && step.output.is_some(), "{line}");
                assert!(step.tool.is_none() && step.text.is_none(), "{line}");
                let before = going.len();
                going.retain(|running| *running != (step.id, false));
                assert_eq!(going.len() + 1, before, "one end of a step that runs: {line}");
            }
            FromWaja::Ask(ask) => {
                assert!(tools.contains(&ask.tool) && ask.member.is_none(), "{line}");
                let step = ask.step.expect("a step");
                let running = going.iter_mut().find(|running| **running == (step, false));
                running.unwrap_or_else(|| panic!("the step runs: {line}")).1 = true;
                asked.insert(ask.id, step);
            }
            FromWaja::Asked { id, .. } => {
                let step = asked.remove(id).expect("a question that is open");
                let running = going.iter_mut().find(|running| **running == (step, true));
                running.expect("the step that waits").1 = false;
            }
            FromWaja::Unknown(kind) => assert_eq!(kind, "member"),
            _ => {}
        }
    }
    assert!(!in_turn && going.is_empty() && asked.is_empty());
}

#[test]
fn a_bad_line_is_told_and_the_chat_goes_on() {
    let t = wired(vec![chat_text("a")]);
    front(&t, async |wire| {
        let long = "x".repeat(session::LIMIT + 1);
        for line in ["{", "[]", r#"{"hologram":{}}"#, r#"{"message":{"id":1}}"#, &long] {
            wire.input.push(line);
        }
        wire.until("every line is told", |sent| sent.len() == 6).await;
        wire.turn("one").await;
    });
    let sent = t.app.state::<Wire>().sent();
    let FromWaja::Bad { id: None, text } = &sent[1] else {
        panic!("{:?}", sent[1]);
    };
    assert!(text.starts_with("not JSON"), "{text}");
    assert_eq!(
        sent[2..6],
        [
            bad(None, "a message must be a JSON object"),
            bad(None, "unknown kind hologram"),
            bad(Some(1), "message: missing field text"),
            bad(None, "Line too long"),
        ]
    );
    assert_eq!(sent[6..], answered(Why::Message, "a"));
}

#[test]
fn what_cannot_be_taken_now_is_bad() {
    let t = wired(vec![chat_tool_calls(&[("c1", "wait", "{}")])]);
    front(&t, async |wire| {
        wire.message("go");
        wire.until("the tool runs", |sent| !steps(sent).is_empty()).await;
        let before = wire.sent().len();
        wire.say(&ToWaja::Continue {});
        wire.answer(3, Allow::Once);
        wire.until("each is told", |sent| sent.len() == before + 2).await;
        assert_eq!(
            wire.sent()[before..],
            [
                bad(None, "A message is being answered"),
                bad(Some(3), "No question 3 is open")
            ]
        );
        assert!(kernel::busy(&t.app), "the turn goes on");
        wire.command(4, "stop");
        wire.until("the turn ends", |sent| ends(sent) == 1).await;
    });
    t.model.assert_exhausted();
}

#[test]
fn whether_programs_still_run_is_asked_with_a_command() {
    let none = || ("No running terminals\n".to_string(), 0);
    let t = wired(vec![
        chat_tool_calls(&[(
            "c1",
            "terminal",
            r#"{"command":"while [ ! -e go ]; do sleep 0.05; done","background":true}"#,
        )]),
        chat_text("it runs"),
        chat_text("it ended"),
    ]);
    shell_ready(&t);
    front(&t, async |wire| {
        assert_eq!(wire.reply(2, "terminals").await, none());
        wire.turn("go").await;
        let (output, code) = wire.reply(3, "terminals").await;
        assert!(
            output.starts_with(terminal::HEAD) && output.contains("while"),
            "{output}"
        );
        assert_eq!(code, 0);
        std::fs::write(t.app.cwd().join("go"), "").unwrap();
        wire.ends(2).await; // the turn that Waja starts when the program ended
        assert_eq!(wire.reply(4, "terminals").await, none());
    });
    let steps = steps(&t.app.state::<Wire>().sent());
    let states: Vec<(u64, StepState)> = steps.iter().map(|step| (step.id, step.state)).collect();
    assert_eq!(
        states,
        [(1, StepState::Running), (1, StepState::Open)],
        "nothing follows"
    );
    assert!(steps[1].took.is_some() && steps[1].output.is_some());
    t.model.assert_exhausted();
}

#[test]
fn commands_that_start_a_new_program_are_refused() {
    let t = wired(vec![
        chat_tool_calls(&[("c1", "terminal", r#"{"command":"cd src"}"#)]),
        chat_text("there"),
        chat_tool_calls(&[("c2", "terminal", r#"{"command":"pwd"}"#)]),
        chat_text("here"),
    ]);
    shell_ready(&t);
    std::fs::create_dir(t.app.cwd().join("src")).unwrap();
    let (cwd, chats) = (t.app.cwd(), t.app.home().join("chats"));
    let info = chat::fresh(&t.app, "another");
    chat::write(&t.app, &info, &[], Some(&[])).unwrap();
    front(&t, async |wire| {
        wire.turn("go").await;
        let meta = chat::meta(&t.app);
        let said = agent::messages(&t.app).borrow().clone();
        let lines = [
            "cwd src",
            "  /cwd /tmp",
            "/reload",
            "restart",
            "clear",
            "--new",
            "resume another",
            "/resume another help",
            // not known by their names
            "anew",
            "anew change",
            "anew restart",
        ];
        for (id, line) in (10..).zip(lines) {
            assert_eq!(wire.reply(id, line).await, (NEW.to_string(), 1), "{line}");
        }
        assert_eq!(t.app.cwd(), cwd);
        assert_eq!(chat::meta(&t.app), meta);
        assert_eq!(*agent::messages(&t.app).borrow(), said, "the model is told of nothing");
        assert_eq!(std::fs::read_dir(&chats).unwrap().count(), 2, "no chat was made");
        wire.turn("where").await;
        let outputs = outputs(&wire.sent());
        assert!(outputs[1].ends_with("/src"), "the shell is the same: {outputs:?}");
    });
    t.model.assert_exhausted();
}

#[test]
fn a_turn_waja_starts_itself_is_told() {
    let t = wired(vec![
        chat_tool_calls(&[(
            "c1",
            "terminal",
            r#"{"command":"sleep 2; echo after","background":true}"#,
        )]),
        chat_text("waiting"),
        chat_text("seen"),
    ]);
    shell_ready(&t);
    front(&t, async |wire| {
        wire.turn("go").await;
        assert_eq!(steps(&wire.sent()).last().unwrap().state, StepState::Open);
        wire.until("Waja starts a turn and ends it", |sent| ends(sent) == 2)
            .await;
    });
    let sent = t.app.state::<Wire>().sent();
    let first = at(&sent, &FromWaja::Done {});
    assert_eq!(sent[first + 1..], answered(Why::Background, "seen"));
    assert_eq!(asked(&t, 2), "[system] Background session 0 has finished\nafter");
    t.model.assert_exhausted();
}

#[test]
fn a_turn_is_told_ended_before_the_next_one_is_told() {
    let t = start_with(
        &TABLE,
        &["--isolated", "wire"],
        vec![chat_text("a"), chat_text("b"), status(400, "bad")],
        json!({}),
        Some(eager),
    );
    t.app.state::<Wire>().more.set(2);
    front(&t, async |wire| {
        wire.message("one");
        wire.until("all turns end", |sent| ends(sent) == 3).await;
    });
    let mut wanted = answered(Why::Message, "a");
    wanted.extend(answered(Why::Background, "b"));
    wanted.extend([turn(Why::Background), error("test answered 400: bad")]);
    assert_eq!(t.app.state::<Wire>().sent()[1..], wanted);
    t.model.assert_exhausted();
}

#[test]
fn hints_reach_the_model_beside_the_text() {
    let t = wired(vec![chat_text("a"), chat_text("b")]);
    front(&t, async |wire| {
        let hints = [("ชีต", "Google Sheets"), ("บอส", "Somchai")];
        wire.hinted_turn("เปิดชีตให้หน่อย", &hints).await;
        wire.turn("ขอบคุณ").await;
    });
    assert_eq!(
        asked(&t, 0),
        json!([
            {"type": "text", "text": "เปิดชีตให้หน่อย"},
            {"type": "text", "text":
                "Words in this message, as the user defines them: ชีต = Google Sheets; บอส = Somchai"},
        ])
    );
    assert_eq!(asked(&t, 1), "ขอบคุณ", "they belong to one message");
    let inputs = read_json(chat_folder(&t).join("inputs.json"));
    assert_eq!(inputs, json!(["เปิดชีตให้หน่อย", "ขอบคุณ"]));
}

const SHEET: &[(&str, &str)] = &[("sheet", "Google Sheets")];

/// The text that a message with `said` and `means` is given beside it.
fn words(said: &str, means: &str) -> Value {
    let text = format!("Words in this message, as the user defines them: {said} = {means}");
    json!({"type": "text", "text": text})
}

#[test]
fn hints_of_a_message_that_failed_go_to_no_other() {
    let t = wired(vec![chat_text("a"), chat_text("b")]);
    front(&t, async |wire| {
        wire.hinted_turn("refused", SHEET).await;
        wire.turn("unrelated").await;
        let said = wire.refused(|| wire.hinted("not begun", SHEET)).await;
        assert_eq!(said, "No turn for this one");
        wire.turn("unrelated too").await;
    });
    assert_eq!(asked(&t, 0), "unrelated");
    assert_eq!(asked(&t, 1), "unrelated too");
    assert_eq!(input::history(&t.app), ["refused", "unrelated", "unrelated too"]);
    t.model.assert_exhausted();
}

#[test]
fn going_on_after_a_message_that_failed_leaves_its_hints_out() {
    let t = wired(vec![chat_text("a"), chat_text("b")]);
    front(&t, async |wire| {
        wire.turn("one").await;
        wire.hinted_turn("refused", SHEET).await;
        wire.say(&ToWaja::Continue {});
        wire.until("the turn ends", |sent| ends(sent) == 3).await;
    });
    assert_eq!(asked(&t, 1), "a", "the model said the last word");
    t.model.assert_exhausted();
}

#[test]
fn hints_of_tries_that_failed_do_not_gather() {
    let t = wired(vec![chat_text("a"), chat_text("b")]);
    let folder = paths::personal(&t.app, Some(&t.app.cwd()));
    std::fs::create_dir_all(&folder).unwrap();
    let file = folder.join("AGENTS.md");
    front(&t, async |wire| {
        std::fs::write(&file, b"\xff").unwrap();
        for _ in 0..2 {
            wire.hinted_turn("open it", SHEET).await; // fails where the conversation begins
        }
        std::fs::write(&file, "Be brief.").unwrap();
        wire.hinted_turn("open it", &[("boss", "Somchai")]).await;
        std::fs::write(&file, b"\xff").unwrap();
        wire.hinted_turn("open it", SHEET).await; // and where it goes on
        std::fs::write(&file, "Be brief.").unwrap();
        wire.turn("thanks").await;
    });
    assert_eq!(
        asked(&t, 0),
        json!([{"type": "text", "text": "open it"}, words("boss", "Somchai")])
    );
    assert_eq!(asked(&t, 1), "thanks");
    let conversation = t.model.requests()[1].body.clone().unwrap().to_string();
    assert!(!conversation.contains("Google Sheets"), "{conversation}");
    t.model.assert_exhausted();
}

#[test]
fn hints_stay_with_the_text_they_came_with() {
    let t = wired(vec![chat_text("a"), chat_text("b")]);
    front(&t, async |wire| {
        wire.hinted_turn("in parts", SHEET).await;
        wire.hinted_turn("behind another", SHEET).await;
    });
    assert_eq!(
        asked(&t, 0),
        json!([
            {"type": "text", "text": "in"},
            {"type": "text", "text": "parts"},
            words("sheet", "Google Sheets"),
        ])
    );
    assert_eq!(
        asked(&t, 1),
        json!([{"type": "text", "text": "behind another"}, words("sheet", "Google Sheets")])
    );
}

#[test]
fn a_blank_message_is_refused() {
    let t = wired(vec![chat_text("a")]);
    front(&t, async |wire| {
        for text in ["", " \n\t "] {
            assert_eq!(wire.refused(|| wire.hinted(text, SHEET)).await, "The message is empty");
        }
        assert!(agent::messages(&t.app).borrow().is_empty());
        assert!(input::history(&t.app).is_empty());
        assert!(chat::events(&t.app).is_empty());
        assert_eq!(wire.sent().len(), 3, "no turn began");
        wire.turn("one").await;
    });
    assert_eq!(asked(&t, 0), "one");
    t.model.assert_exhausted();
}

#[test]
fn a_message_that_cannot_be_entered_leaves_no_input() {
    let t = wired(vec![chat_text("a"), chat_text("b"), chat_text("c")]);
    front(&t, async |wire| {
        wire.turn("one").await;
        for (file, next) in [("scrollback.jsonl", "two"), ("inputs.json", "three")] {
            let file = chat_folder(&t).join(file);
            let kept = std::fs::read(&file).unwrap();
            std::fs::remove_file(&file).unwrap();
            std::fs::create_dir(&file).unwrap(); // nothing can be written there
            for text in ["lost", "/lost"] {
                wire.refused(|| wire.hinted(text, SHEET)).await;
            }
            std::fs::remove_dir(&file).unwrap();
            std::fs::write(&file, kept).unwrap();
            wire.turn(next).await;
        }
    });
    assert_eq!(input::history(&t.app), ["one", "two", "three"]);
    assert_eq!(
        read_json(chat_folder(&t).join("inputs.json")),
        json!(["one", "two", "three"])
    );
}

#[test]
fn a_refused_message_is_not_on_disk() {
    let t = wired(vec![chat_text("a")]);
    front(&t, async |wire| {
        wire.turn("one").await;
        let inputs = chat_folder(&t).join("inputs.json");
        let said = wire.refused(|| wire.message("not begun")).await;
        assert_eq!(said, "No turn for this one");
        assert_eq!(read_json(inputs.clone()), json!(["one"]));

        let meta = chat_folder(&t).join("meta.json"); // written last, behind the inputs
        let kept = std::fs::read(&meta).unwrap();
        std::fs::remove_file(&meta).unwrap();
        std::fs::create_dir(&meta).unwrap();
        let said = wire.refused(|| wire.message("lost")).await;
        assert!(said.contains("directory"), "{said:?}");
        assert_eq!(read_json(inputs), json!(["one"]));
        std::fs::remove_dir(&meta).unwrap();
        std::fs::write(&meta, kept).unwrap();
    });
}

#[test]
fn the_scrollback_says_why_a_turn_failed() {
    let t = wired(vec![status(400, "bad"), chat_text("b")]);
    front(&t, async |wire| {
        wire.turn("one").await;
        wire.message("hasty"); // fails before the model is asked, and "two" follows at once
        wire.until("the turns end", |sent| ends(sent) == 3).await;
    });
    let events: Vec<(String, String)> = scrollback(&t)
        .iter()
        .map(|event| {
            let mut text = event["text"].as_str().unwrap().to_string();
            if text.starts_with(['▲', '✔']) {
                // how a response ended, without the time of day and the rest of its line
                text = text.split_whitespace().take(2).collect::<Vec<_>>().join(" ");
            }
            (event["kind"].as_str().unwrap().to_string(), text)
        })
        .collect();
    let events: Vec<(&str, &str)> = events
        .iter()
        .map(|(kind, text)| (kind.as_str(), text.as_str()))
        .collect();
    assert_eq!(
        events,
        [
            ("in", "one"),
            ("out", "▲ Failed"),
            ("err", "Error: test answered 400: bad\n"),
            ("in", "hasty"),
            ("err", "Error: Not this one\n"),
            ("in", "two"),
            ("out", "b\n"),
            ("out", "✔ Done"),
        ]
    );
    let mut wanted = vec![
        turn(Why::Message),
        error("test answered 400: bad"),
        turn(Why::Message),
        error("Not this one"),
    ];
    wanted.extend(answered(Why::Message, "b"));
    assert_eq!(t.app.state::<Wire>().sent()[1..], wanted);
}

#[test]
fn no_key_of_the_provider_reaches_the_front_end_or_the_chat() {
    const KEY: &str = "sk-SECRETKEY12345";
    let refused = || status(401, &format!("Incorrect API key provided: {KEY}"));
    let mut broken = chat_text("so far");
    let event = json!({"error": {"message": format!("{KEY} was taken back"), "code": 401}});
    broken.body = format!("{}\n\ndata: {event}\n\n", broken.body.split("\n\n").next().unwrap());
    let config = json!({"providers": {"test": {"key": KEY}}});
    let t = start_with(&TABLE, &["--isolated", "wire"], Vec::new(), config, Some(with_wire));
    let mut replies = script("POST", URL, vec![refused(), broken]);
    let models = URL.replace("chat/completions", "models");
    replies
        .interactions
        .extend(script("GET", &models, vec![refused()]).interactions);
    let model = Rc::new(CassetteTransport::new(replies));
    llm::set_transport(&t.app, model.clone() as Rc<dyn Transport>);
    front(&t, async |wire| {
        wire.turn("one").await;
        let why = "test answered 401: Incorrect API key provided: [hidden]";
        assert_eq!(wire.sent().last(), Some(&error(why)));
        wire.turn("two").await;
        let Some(FromWaja::Error { text }) = wire.sent().last().cloned() else {
            panic!("the stream broke: {:?}", wire.sent().last());
        };
        assert!(text.contains("[hidden] was taken back"), "{text}");
        assert_eq!(wire.reply(7, "models").await, (format!("Error: {why}\n"), 1));
    });
    model.assert_exhausted();
    let sent = format!("{:?}", t.app.state::<Wire>().sent());
    let kept = std::fs::read_to_string(chat_folder(&t).join("scrollback.jsonl")).unwrap();
    assert!(kept.contains("[hidden]"), "{kept}");
    assert!(!sent.contains(KEY) && !kept.contains(KEY), "{sent} {kept}");
}

#[test]
fn an_error_shows_the_address_of_the_provider_as_query_does() {
    const CODED: &str = "sk-SECRET%2FKEY%2B12345";
    for (url, shown) in [
        (format!("http://gw.test/v1/{CODED}"), "http://gw.test/v1/[hidden]"),
        (format!("http://gw.test/v1?api_key={CODED}"), "http://gw.test/v1"),
    ] {
        let test = json!({"url": url, "key": "sk-SECRET/KEY+12345"});
        let config = json!({"providers": {"test": test}});
        let t = start_with(&TABLE, &["--isolated", "wire"], Vec::new(), config, Some(with_wire));
        let asked = format!("{url}/chat/completions");
        let refused = vec![status(404, &format!("no route for {asked}"))];
        let model = Rc::new(CassetteTransport::new(script("POST", &asked, refused)));
        llm::set_transport(&t.app, model.clone() as Rc<dyn Transport>);
        front(&t, async |wire| {
            wire.turn("one").await;
            let why = format!("test answered 404: no route for {shown}/chat/completions");
            assert_eq!(wire.sent().last(), Some(&error(&why)));
            llm::set_transport(&t.app, Rc::new(Unreachable) as Rc<dyn Transport>);
            wire.message("two");
            let why = format!("test cannot be reached at {shown}: connection refused");
            wire.until("the front end is told", |sent| sent.contains(&waiting(&why)))
                .await;
        });
        model.assert_exhausted();
    }
}

fn waiting(text: &str) -> FromWaja {
    FromWaja::Waiting { text: text.into() }
}

#[test]
fn an_overloaded_provider_is_waited_for_until_it_answers() {
    let t = wired(vec![status(503, "busy"), status(503, "still busy"), chat_text("a")]);
    // the clock moves on by itself while everybody waits
    let code = run_paused(beside_program(&t, async |wire| {
        wire.message("go");
        wire.until("the front end is told", |sent| {
            sent.contains(&waiting("test answered 503: still busy"))
        })
        .await;
        assert_eq!(ends(&wire.sent()), 0);
        tokio::time::sleep(Duration::from_secs(70)).await; // the next try comes after a minute
        wire.ends(1).await;
    }));
    assert_eq!(code, 0);
    let mut wanted = answered(Why::Message, "a");
    wanted.insert(1, waiting("test answered 503: still busy"));
    assert_eq!(t.app.state::<Wire>().sent()[1..], wanted);
    // the chat keeps what a terminal session shows
    let said = scrollback(&t);
    let line = json!("test answered 503: still busy. Trying again until it answers; Ctrl+C stops.\n");
    assert!(said.iter().any(|event| event["text"] == line), "{said:?}");
    t.model.assert_exhausted();
}

#[test]
fn stop_ends_the_waiting_for_a_provider() {
    let t = wired(Vec::new());
    llm::set_transport(&t.app, Rc::new(Unreachable) as Rc<dyn Transport>);
    front(&t, async |wire| {
        wire.message("go");
        let why = "test cannot be reached at http://model.test/v1: connection refused";
        wire.until("the front end is told", |sent| sent.contains(&waiting(why)))
            .await;
        assert_eq!(wire.reply(2, "stop").await.1, 0);
        wire.ends(1).await;
        assert_eq!(wire.sent().last(), Some(&error("Interrupted")));
        assert_eq!(wire.sent().iter().filter(|m| **m == waiting(why)).count(), 1);
    });
}

/// A network that cannot be reached.
struct Unreachable;

impl Transport for Unreachable {
    fn send(
        &self,
        _: waja_ai::HttpRequest,
    ) -> LocalBoxFuture<'_, std::result::Result<waja_ai::HttpResponse, waja_ai::LlmError>> {
        let down = waja_ai::LlmError::new(waja_ai::LlmErrorKind::Unavailable, "connection refused");
        Box::pin(async move { Err(down) })
    }
}

#[test]
fn a_reply_that_breaks_off_comes_again_from_its_start() {
    let mut broken = chat_text("so far");
    broken.cut = Some(broken.body.find("\n\n").unwrap() + 2);
    let t = wired(vec![
        chat_text("one"),
        broken,
        chat_text("so far so good"),
        chat_text("b"),
    ]);
    front(&t, async |wire| {
        wire.turn("first").await;
        wire.turn("go").await;
        wire.turn("on").await;
    });
    let sent = t.app.state::<Wire>().sent();
    let second = &sent[1 + answered(Why::Message, "one").len()..];
    assert!(
        matches!(&second[3], FromWaja::Waiting { text } if !text.contains("Ctrl")),
        "{second:#?}"
    );
    // what no `usage` followed is void
    let text = |text: &str| text.to_string();
    let wanted = [
        turn(Why::Message),
        FromWaja::Delta { text: text("so far") },
        FromWaja::Assistant { text: text("so far") },
        second[3].clone(),
        FromWaja::Delta {
            text: text("so far so good"),
        },
        FromWaja::Usage(Map::new()),
        FromWaja::Assistant {
            text: text("so far so good"),
        },
        FromWaja::Done {},
    ];
    assert_eq!(second[..wanted.len()], wanted);
    let told: Vec<(String, Value)> = conversation(&t, 3, 3);
    assert_eq!(
        told,
        [user("go"), ("assistant".into(), json!("so far so good")), user("on")],
        "the part is not in the conversation"
    );
    t.model.assert_exhausted();
}

/// A reply that the model thought about in two pieces.
fn thoughtful(text: &str) -> Reply {
    let piece = |delta: Value, end: Value| json!({"choices": [{"index": 0, "delta": delta, "finish_reason": end}]});
    sse(&[
        piece(json!({"reasoning_content": "The user "}), Value::Null),
        piece(json!({"reasoning_content": "greets"}), Value::Null),
        piece(json!({"content": text}), json!("stop")),
    ])
}

fn thinks(text: &str) -> FromWaja {
    FromWaja::Thinking { text: text.into() }
}

#[test]
fn what_the_model_thinks_is_told_apart_from_its_answer() {
    let t = wired(vec![thoughtful("hello")]);
    front(&t, async |wire| wire.turn("hi").await);
    let sent = t.app.state::<Wire>().sent();
    let wanted = [
        turn(Why::Message),
        thinks("The user "),
        thinks("greets"),
        FromWaja::Delta { text: "hello".into() },
        FromWaja::Usage(Map::new()),
        FromWaja::Assistant { text: "hello".into() },
        FromWaja::Done {},
    ];
    assert_eq!(sent[1..], wanted);
    t.model.assert_exhausted();
}

#[test]
fn an_answer_tells_what_its_request_held_and_so_does_the_saved_chat() {
    let t = wired(vec![chat_text("hello"), chat_text("again")]);
    let kept = std::cell::RefCell::new(vec![]);
    front(&t, async |wire| {
        wire.turn("count the notes").await;
        wire.turn("and now?").await;
        let file = chat::folder(&t.app, "").unwrap().join("messages.jsonl");
        let all = agent::messages(&t.app);
        let request = agent::sent::Stored::read(&file, &all.borrow()).unwrap();
        kept.replace(agent::sent::shares(&request.sent(t.app.home()).parts()));
        agent::restart(&t.app, vec![]).unwrap();
        assert!(
            !file.with_file_name("context.json").exists(),
            "its places no longer hold"
        );
    });
    let told: Vec<_> = t.app.state::<Wire>().sent.borrow().iter().filter_map(held).collect();
    let messages = |shares: &[waja_protocol::Share]| {
        let share = shares.iter().find(|share| share.kind == "messages").unwrap();
        let mut labels: Vec<_> = share.items.iter().map(|item| item.label.clone()).collect();
        labels.sort();
        labels
    };
    assert_eq!(told.len(), 2);
    assert_eq!(messages(&told[0]), ["count the notes"]);
    assert_eq!(messages(&told[1]), ["and now?", "count the notes", "hello"]);
    assert_eq!(kept.take(), told[1], "the answer to it is not in it");
    t.model.assert_exhausted();
}

/// What the usage of an answer tells of its request.
fn held(event: &FromWaja) -> Option<Vec<waja_protocol::Share>> {
    match event {
        FromWaja::Usage(usage) => usage.get("context").map(waja_protocol::Share::list),
        _ => None,
    }
}

/// It is no part of the message, as that goes back to the model.
#[test]
fn how_long_the_model_thought_is_kept_beside_the_chat() {
    let t = wired(vec![thoughtful("hello"), chat_text("no thought"), thoughtful("again")]);
    front(&t, async |wire| {
        for text in ["one", "two", "three"] {
            wire.turn(text).await;
        }
    });
    let messages = agent::messages(&t.app);
    let messages = messages.borrow();
    let times = &chat::meta(&t.app)["work_times"];
    let kept = |back: usize| times[(messages.len() - back).to_string()]["thought"]["ms"].is_u64();
    assert_eq!([4, 2, 0].map(kept), [true, false, true], "{times}");
    assert!(!serde_json::to_string(&*messages).unwrap().contains("\"ms\""));
    t.model.assert_exhausted();
}

#[test]
fn a_thought_that_breaks_off_is_void_and_thought_again() {
    let mut broken = thoughtful("hello");
    broken.cut = Some(broken.body.find("\n\n").unwrap() + 2);
    let t = wired(vec![broken, thoughtful("hello")]);
    front(&t, async |wire| wire.turn("hi").await);
    let sent = t.app.state::<Wire>().sent();
    assert_eq!(sent[2], thinks("The user "));
    assert!(matches!(sent[3], FromWaja::Waiting { .. }), "{sent:#?}");
    assert_eq!(sent[4..6], [thinks("The user "), thinks("greets")]);
    assert_eq!(sent.last(), Some(&FromWaja::Done {}));
    t.model.assert_exhausted();
}

#[test]
fn the_end_of_the_front_end_stops_the_turn() {
    let t = wired(vec![chat_tool_calls(&[("c1", "wait", "{}")])]);
    let left = Cell::new(Instant::now());
    let code = front(&t, async |wire| {
        wire.message("go");
        wire.until("the tool runs", |sent| !steps(sent).is_empty()).await;
        wire.command(2, "slow");
        wire.until("the command runs", |_| wire.slow.get()).await;
        left.set(Instant::now());
    });
    assert!(left.get().elapsed() < Duration::from_secs(5));
    assert_eq!(code, 0);
    let sent = t.app.state::<Wire>().sent();
    assert_eq!(sent.last(), Some(&error("Interrupted")));
    assert_eq!(ends(&sent), 1);
    assert_eq!(reply(&sent, 2), None, "a command that still ran is dropped");
    assert!(!front::serving(&t.app));
    t.model.assert_exhausted();
}

#[test]
fn a_front_end_may_leave_at_once() {
    let t = wired(Vec::new());
    assert_eq!(front(&t, async |_| {}), 0);
    assert_eq!(t.app.state::<Wire>().sent().len(), 1, "only the session");

    let t = wired(vec![chat_text("never heard")]);
    assert_eq!(front(&t, async |wire| wire.message("go")), 0);
    let sent = t.app.state::<Wire>().sent();
    assert_eq!(sent[1..], [turn(Why::Message), error("Interrupted")]);
}

#[test]
fn a_turn_that_starts_while_the_front_end_leaves_is_ended_too() {
    let t = start_with(
        &TABLE,
        &["--isolated", "wire"],
        vec![chat_tool_calls(&[("c1", "linger", "{}")]), chat_text("never heard")],
        json!({}),
        Some(eager),
    );
    t.app.state::<Wire>().more.set(1);
    let code = front(&t, async |wire| {
        wire.message("go");
        wire.until("the tool runs", |sent| !steps(sent).is_empty()).await;
    });
    assert_eq!(code, 0);
    let sent = t.app.state::<Wire>().sent();
    assert_eq!(
        sent[sent.len() - 3..],
        [error("Interrupted"), turn(Why::Background), error("Interrupted")]
    );
}

#[test]
fn an_exit_ends_the_program_with_its_code() {
    let t = wired(vec![chat_tool_calls(&[("c1", "wait", "{}")])]);
    let code = front(&t, async |wire| {
        wire.message("go");
        wire.until("the tool runs", |sent| !steps(sent).is_empty()).await;
        wire.command(2, "leave");
        wire.until("the turn ends", |sent| ends(sent) == 1).await;
    });
    assert_eq!(code, 3);
    let sent = t.app.state::<Wire>().sent();
    assert_eq!(sent.last(), Some(&error("Interrupted")));
    assert_eq!(reply(&sent, 2), None, "an exit is not answered");

    for line in ["exit", "/quit"] {
        let t = wired(Vec::new());
        let code = front(&t, async |wire| {
            wire.command(1, line);
            let over = async {
                while front::serving(&t.app) || wire.sent().is_empty() {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            };
            timeout(LIMIT, over)
                .await
                .expect("the program ends while the front end is there");
        });
        assert_eq!(code, 0);
        assert_eq!(t.app.state::<Wire>().sent().len(), 1, "only the session");
    }
}

#[test]
fn an_exit_inside_a_turn_still_ends_the_turn() {
    let t = wired(vec![chat_tool_calls(&[("c1", "inside", r#"{"line":"leave"}"#)])]);
    let code = front(&t, async |wire| {
        wire.message("go");
        wire.until("the turn ends", |sent| ends(sent) == 1).await;
    });
    assert_eq!(code, 3);
    let sent = t.app.state::<Wire>().sent();
    assert_eq!(sent.last(), Some(&FromWaja::Done {}));
    assert_eq!(ends(&sent), 1);
}

#[test]
fn a_tool_that_panics_ends_the_turn_and_the_program_and_the_chat_goes_on_later() {
    let calls = || vec![chat_tool_calls(&[("c1", "fine", "{}"), ("c2", "panics", "{}")])];
    // the front end stays, so it is the program that ends
    let broken = |t: &T| {
        let code = front(t, async |wire| {
            wire.message("go");
            wire.ends(1).await;
        });
        assert_eq!(code, 1);
        let sent = t.app.state::<Wire>().sent();
        assert_eq!(sent.last(), Some(&error(kernel::BROKEN)), "{sent:#?}");
        assert_eq!(ends(&sent), 1, "told once");
        let id = chat::meta(&t.app)["id"].as_str().unwrap().to_string();
        assert!(lock_free(&t.app, &id), "the chat can be opened again");
        id
    };
    let t = wired(calls());
    let id = broken(&t);

    // a resumed chat is served by a task beside the program
    let argv = ["--isolated", "resume", &id, "wire"];
    let t = again(t, &TABLE, &argv, calls());
    t.world.out.take();
    assert_eq!(broken(&t), id);

    let t = again(t, &TABLE, &argv, vec![chat_text("there")]);
    t.world.out.take();
    let code = front(&t, async |wire| {
        wire.say(&ToWaja::Continue {});
        wire.ends(1).await;
        assert_eq!(wire.sent().last(), Some(&FromWaja::Done {}));
        wire.input.close();
        wire.until("serving ends", |_| !front::serving(&t.app)).await;
        t.world.input.close(); // the session of the chat, which goes on beside it
    });
    assert_eq!(code, 0);
    let mut results = conversation(&t, 0, 0);
    results.retain(|(role, _)| role == "tool");
    let ended = ("tool".to_string(), json!(agent::ENDED));
    assert_eq!(results, vec![ended; 4], "every call has a result");
    t.model.assert_exhausted();
}

#[test]
fn the_terminal_shows_what_the_front_end_did() {
    let t = wired(vec![chat_text("a"), chat_text("b"), chat_text("c")]);
    front(&t, async |wire| {
        wire.turn("หนึ่ง").await;
        wire.turn("สอง").await;
        wire.turn("/etc/hosts มีอะไร").await; // a message, whatever it begins with
        let (help, _) = wire.reply(4, "help").await;
        assert!(help.contains("/stop"), "{help:?}");
    });
    let events = scrollback(&t);
    let typed: Vec<&Value> = events.iter().filter(|event| event["kind"] == "in").collect();
    assert_eq!(
        typed,
        [
            &json!({"kind": "in", "text": "หนึ่ง"}),
            &json!({"kind": "in", "text": "สอง"}),
            &json!({"kind": "in", "text": "/etc/hosts มีอะไร"}),
        ]
    );
    assert_eq!(events[0], json!({"kind": "in", "text": "หนึ่ง"}));
    assert_eq!(events[1], json!({"kind": "out", "text": "a\n"}));
    assert!(events[2]["text"].as_str().unwrap().contains("Done"), "{events:?}");
    let all = serde_json::to_string(&events).unwrap();
    assert!(
        !all.contains("/stop"),
        "the reply of a command is the front end's: {all}"
    );
    assert_eq!(
        read_json(chat_folder(&t).join("inputs.json")),
        json!(["หนึ่ง", "สอง", "/etc/hosts มีอะไร"])
    );
    assert_eq!(asked(&t, 2), "/etc/hosts มีอะไร");
}

#[test]
fn nothing_else_reaches_or_reads_the_channel() {
    let t = wired(vec![
        chat_tool_calls(&[
            ("c1", "inside", r#"{"line":"redraw"}"#),
            ("c2", "inside", r#"{"line":"pipe"}"#),
            ("c3", "inside", r#"{"line":"pipe 2"}"#),
            ("c4", "inside", r#"{"line":"read"}"#),
        ]),
        chat_text("a"),
    ]);
    let refused = "Error: Use --isolated [resume <id>] pipe with piped input";
    front(&t, async |wire| {
        wire.turn("go").await;
        assert_eq!(outputs(&wire.sent()), ["ran", refused, refused, "ran"]);
        for (id, line) in [(2, "pipe"), (3, "pipe 2"), (4, "pipe 2 approve=maybe")] {
            assert_eq!(wire.reply(id, line).await, (format!("{refused}\n"), 1), "{line}");
        }
        assert_eq!(wire.reply(5, "read").await, ("None\n".into(), 0));
        let (drawn, code) = wire.reply(6, "redraw").await;
        assert!(drawn.contains("> go\n") && code == 0, "{drawn:?}");
        assert_eq!(
            wire.reply(7, "nothing").await,
            ("Error: Unknown command: nothing\n".into(), 1)
        );
        let again = front::serve(&t.app, t.app.state::<Wire>(), Open::default());
        let again = timeout(LIMIT, again).await.expect("it is refused at once");
        assert!(again.is_err(), "one front end at a time");
        assert!(front::serving(&t.app));
        wire.turn("still here").await;
    });
    // `front` sees that the output stays empty
}

#[test]
fn the_gate_is_on_from_the_first_turn() {
    let t = wired(vec![
        chat_tool_calls(&[
            ("c1", "terminal", r#"{"command":"pwd"}"#),
            ("c2", "terminal", r#"{"command":"touch made"}"#),
        ]),
        chat_text("a"),
    ]);
    shell_ready(&t);
    t.app.state::<Wire>().approve.set(Some(Approve::Changes));
    front(&t, async |wire| {
        wire.message("go");
        wire.question(1).await;
        wire.answer(1, Allow::No);
        wire.ends(1).await;
        let ended: Vec<(u64, StepState)> = steps(&wire.sent())
            .iter()
            .filter(|step| step.state != StepState::Running)
            .map(|step| (step.id, step.state))
            .collect();
        assert!(ended.contains(&(1, StepState::Ok)), "{ended:?}");
        assert!(ended.contains(&(2, StepState::Blocked)), "{ended:?}");
        assert!(outputs(&wire.sent()).contains(&gate::REFUSED.to_string()));
    });
    assert!(!t.app.cwd().join("made").exists());
}

// ---- questions ----

/// A call of the terminal that runs `command` in a shell of its own.
fn shell(number: u64, command: &str) -> String {
    json!({"command": command, "session": number}).to_string()
}

/// A chat whose gate asks, with shells that work.
fn gated(approve: Approve, replies: Vec<Reply>) -> T {
    let t = wired(replies);
    shell_ready(&t);
    t.app.state::<Wire>().approve.set(Some(approve));
    t
}

fn made(t: &T, name: &str) -> bool {
    t.app.cwd().join(name).exists()
}

/// Waits until no program holds the chat. A shell that another test starts at this moment holds every
/// lock of the process until it runs a program of its own.
async fn free(app: &App, id: &str) {
    let claimed = async {
        while session::claim(app, id, true).is_err() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    timeout(LIMIT, claimed).await.expect("the chat is free again");
}

/// Where the end of a step stands among what was sent.
fn step_end(sent: &[FromWaja], wanted: u64) -> usize {
    sent.iter()
        .position(|m| matches!(m, FromWaja::Step(step) if step.id == wanted && step.state != StepState::Running))
        .unwrap_or_else(|| panic!("step {wanted} did not end: {sent:#?}"))
}

#[test]
fn a_question_waits_for_its_answer() {
    let t = gated(
        Approve::Changes,
        vec![
            chat_tool_calls(&[("c1", "terminal", r#"{"command":"touch made"}"#)]),
            chat_text("a"),
        ],
    );
    front(&t, async |wire| {
        wire.message("go");
        let args = json!({"command": "touch made"});
        let wanted = Ask {
            id: 1,
            step: Some(1),
            tool: "terminal".into(),
            args: args.as_object().unwrap().clone(),
            cwd: t.app.cwd().to_str().unwrap().into(),
            reason: Reason::Change,
            member: None,
        };
        assert_eq!(wire.question(1).await, wanted);
        wire.reply(9, "help").await; // all the while other lines are read
        assert_eq!(closed(&wire.sent()), []);
        assert!(steps(&wire.sent()).iter().all(|step| step.state == StepState::Running));
        assert!(!made(&t, "made"));
        wire.answer(1, Allow::Once);
        wire.ends(1).await;
    });
    let sent = t.app.state::<Wire>().sent();
    assert_eq!(closed(&sent), [(1, Allow::Once)]);
    assert!(at(&sent, &told(1, Allow::Once)) < step_end(&sent, 1));
    assert_eq!(steps(&sent)[1].state, StepState::Ok);
    assert!(made(&t, "made"));
    assert_eq!(sent.last(), Some(&FromWaja::Done {}));
    t.model.assert_exhausted();
}

#[test]
fn a_question_names_the_folder_the_command_runs_in() {
    let t = gated(
        Approve::All, // a `cd` too
        vec![
            chat_tool_calls(&[("c1", "terminal", &shell(0, "cd 'my files'"))]),
            chat_tool_calls(&[("c2", "terminal", &shell(0, "rm -f *"))]),
            chat_tool_calls(&[("c3", "terminal", &shell(1, "touch made"))]),
            chat_text("a"),
        ],
    );
    let folder = t.app.cwd().join("my files");
    std::fs::create_dir(&folder).unwrap();
    std::fs::write(folder.join("mine"), "").unwrap();
    front(&t, async |wire| {
        wire.message("go");
        let chat = t.app.cwd().to_str().unwrap().to_string();
        assert_eq!(wire.question(1).await.cwd, chat);
        wire.answer(1, Allow::Once);
        assert_eq!(wire.question(2).await.cwd, folder.to_str().unwrap());
        wire.answer(2, Allow::No);
        assert_eq!(wire.question(3).await.cwd, chat, "another session");
        wire.answer(3, Allow::No);
        wire.ends(1).await;
    });
    assert!(folder.join("mine").exists());
    t.model.assert_exhausted();
}

#[test]
fn no_means_the_command_does_not_run() {
    let t = gated(
        Approve::Changes,
        vec![
            chat_tool_calls(&[("c1", "terminal", r#"{"command":"touch made"}"#)]),
            chat_text("a"),
        ],
    );
    front(&t, async |wire| {
        wire.message("go");
        wire.question(1).await;
        wire.answer(1, Allow::No);
        wire.ends(1).await;
    });
    let sent = t.app.state::<Wire>().sent();
    assert_eq!(closed(&sent), [(1, Allow::No)]);
    assert!(at(&sent, &told(1, Allow::No)) < step_end(&sent, 1));
    assert_eq!(steps(&sent)[1].state, StepState::Blocked);
    assert_eq!(outputs(&sent), [gate::REFUSED]);
    assert!(!made(&t, "made"));
    assert_eq!(asked(&t, 1), gate::REFUSED, "the model is told, and goes on");
    assert_eq!(sent.last(), Some(&FromWaja::Done {}));
    t.model.assert_exhausted();
}

#[test]
fn every_reason_is_told() {
    let t = gated(
        Approve::All,
        vec![
            chat_tool_calls(&[
                ("c1", "fine", r#"{"what":{"deep":[1,"ก"]}}"#),
                ("c2", "terminal", r#"{"command":"cat .env"}"#),
                ("c3", "terminal", r#"{"input":"y"}"#),
            ]),
            chat_text("a"),
        ],
    );
    front(&t, async |wire| {
        wire.message("go");
        wire.question(3).await;
        for id in 1..=3 {
            wire.answer(id, Allow::No);
        }
        wire.ends(1).await;
    });
    let questions = questions(&t.app.state::<Wire>().sent());
    let why: Vec<(u64, Option<u64>, &str, Reason)> = questions
        .iter()
        .map(|ask| (ask.id, ask.step, ask.tool.as_str(), ask.reason))
        .collect();
    assert_eq!(
        why,
        [
            (1, Some(1), "fine", Reason::Every),
            (2, Some(2), "terminal", Reason::Secret),
            (3, Some(3), "terminal", Reason::Input),
        ]
    );
    assert_eq!(questions[0].args["what"], json!({"deep": [1, "ก"]}), "all of it");
}

#[test]
fn two_questions_at_once_are_answered_in_any_order() {
    let t = gated(
        Approve::Changes,
        vec![
            chat_tool_calls(&[
                ("c1", "terminal", &shell(1, "echo one >> order")),
                ("c2", "terminal", &shell(2, "echo two >> order")),
            ]),
            chat_text("a"),
        ],
    );
    let order = || std::fs::read_to_string(t.app.cwd().join("order")).unwrap_or_default();
    front(&t, async |wire| {
        wire.message("go");
        assert_eq!(wire.question(1).await.args["command"], "echo one >> order");
        assert_eq!(wire.question(2).await.args["command"], "echo two >> order");
        wire.answer(2, Allow::Once);
        wire.until("the second step ends", |sent| outputs(sent).len() == 1)
            .await;
        assert_eq!(order(), "two\n");
        wire.answer(1, Allow::Once);
        wire.ends(1).await;
        assert_eq!(order(), "two\none\n");
    });
    let sent = t.app.state::<Wire>().sent();
    assert_eq!(closed(&sent), [(2, Allow::Once), (1, Allow::Once)]);
    t.model.assert_exhausted();
}

#[test]
fn a_late_or_repeated_answer_allows_nothing() {
    let t = gated(
        Approve::Changes,
        vec![
            chat_tool_calls(&[
                ("c1", "terminal", &shell(1, "touch one")),
                ("c2", "terminal", &shell(2, "touch two")),
            ]),
            chat_tool_calls(&[("c3", "terminal", &shell(1, "touch three"))]),
            chat_text("a"),
        ],
    );
    front(&t, async |wire| {
        wire.message("go");
        wire.question(2).await;
        wire.answer(1, Allow::Once);
        wire.until("the first step ends", |sent| outputs(sent).len() == 1).await;
        for (id, allow) in [(1, Allow::Turn), (1, Allow::Once), (7, Allow::Turn)] {
            let said = wire.refused(|| wire.answer(id, allow)).await;
            assert_eq!(said, format!("No question {id} is open"));
        }
        assert_eq!(closed(&wire.sent()), [(1, Allow::Once)], "the second one still waits");
        assert!(!made(&t, "two"));
        wire.answer(2, Allow::No);
        wire.question(3).await; // nothing was allowed for the rest of the turn
        wire.answer(3, Allow::No);
        wire.ends(1).await;
        let said = wire.refused(|| wire.answer(3, Allow::Once)).await;
        assert_eq!(said, "No question 3 is open");
    });
    assert!(made(&t, "one") && !made(&t, "two") && !made(&t, "three"));
    t.model.assert_exhausted();
}

#[test]
fn an_answer_for_the_turn_leaves_open_questions_open() {
    let t = gated(
        Approve::Changes,
        vec![
            chat_tool_calls(&[
                ("c1", "terminal", &shell(1, "touch one")),
                ("c2", "terminal", &shell(2, "touch two")),
            ]),
            chat_tool_calls(&[("c3", "terminal", &shell(1, "touch three"))]),
            chat_text("a"),
        ],
    );
    front(&t, async |wire| {
        wire.message("go");
        wire.question(2).await;
        wire.answer(1, Allow::Turn);
        wire.until("the first step ends", |sent| outputs(sent).len() == 1).await;
        assert_eq!(closed(&wire.sent()), [(1, Allow::Turn)]);
        wire.answer(2, Allow::No);
        wire.ends(1).await;
    });
    let sent = t.app.state::<Wire>().sent();
    assert_eq!(closed(&sent), [(1, Allow::Turn), (2, Allow::No)]);
    assert_eq!(questions(&sent).len(), 2, "what came later was allowed");
    assert!(made(&t, "one") && !made(&t, "two") && made(&t, "three"));
    t.model.assert_exhausted();
}

#[test]
fn stop_closes_the_question() {
    let touch = |name: &str| chat_tool_calls(&[("c1", "terminal", &shell(1, &format!("touch {name}")))]);
    let t = gated(
        Approve::Changes,
        vec![touch("one"), touch("two"), touch("three"), chat_text("a")],
    );
    front(&t, async |wire| {
        wire.message("go");
        wire.question(1).await;
        wire.command(9, "stop");
        wire.ends(1).await;
        let sent = wire.sent();
        assert_eq!(closed(&sent), [(1, Allow::No)]);
        assert!(at(&sent, &told(1, Allow::No)) < step_end(&sent, 1));
        assert_eq!(sent.last(), Some(&error("Interrupted")));
        assert_eq!(steps(&sent).last().unwrap().state, StepState::Stopped);
        let said = wire.refused(|| wire.answer(1, Allow::Once)).await;
        assert_eq!(said, "No question 1 is open");

        // an answer that comes along with the stop, behind it and ahead of it
        wire.message("go");
        wire.question(2).await; // no number is used twice
        let said = wire.refused(|| {
            wire.command(10, "stop");
            wire.answer(2, Allow::Once);
        });
        assert_eq!(said.await, "No question 2 is open");
        wire.ends(2).await;
        wire.message("go");
        wire.question(3).await;
        wire.answer(3, Allow::Once);
        wire.command(11, "stop");
        wire.ends(3).await;
    });
    let sent = t.app.state::<Wire>().sent();
    assert_eq!(closed(&sent), [(1, Allow::No), (2, Allow::No), (3, Allow::Once)]);
    assert_eq!(sent.last(), Some(&error("Interrupted")));
    assert!(!made(&t, "one") && !made(&t, "two") && !made(&t, "three"));
}

#[test]
fn a_question_nobody_waits_for_any_more_is_closed() {
    let t = wired(vec![chat_tool_calls(&[("c1", "impatient", "{}")]), chat_text("a")]);
    front(&t, async |wire| {
        wire.message("go");
        assert_eq!(wire.question(1).await.tool, "mine");
        wire.go.cancel();
        wire.ends(1).await;
        let sent = wire.sent();
        assert_eq!(closed(&sent), [(1, Allow::No)]);
        assert!(at(&sent, &told(1, Allow::No)) < step_end(&sent, 1));
        assert_eq!(outputs(&sent), ["gave up"]);
        let said = wire.refused(|| wire.answer(1, Allow::Once)).await;
        assert_eq!(said, "No question 1 is open");
    });
}

#[test]
fn the_front_end_leaves_while_a_question_waits() {
    let t = gated(
        Approve::Changes,
        vec![chat_tool_calls(&[
            ("c1", "terminal", &shell(1, "touch one")),
            ("c2", "terminal", &shell(2, "touch two")),
        ])],
    );
    let left = Cell::new(Instant::now());
    let code = front(&t, async |wire| {
        wire.message("go");
        wire.question(2).await;
        wire.queue(2, "and this", &[]).await;
        left.set(Instant::now());
    });
    assert_eq!(code, 0);
    assert!(left.get().elapsed() < Duration::from_secs(5));
    let sent = t.app.state::<Wire>().sent();
    assert_eq!(closed(&sent), [(1, Allow::No), (2, Allow::No)]);
    assert!(at(&sent, &told(2, Allow::No)) < step_end(&sent, 1), "all of them first");
    assert_eq!(sent.last(), Some(&error("Interrupted")));
    assert_eq!(ends(&sent), 1, "what waited is dropped");
    assert!(reads(&sent).is_empty());
    assert!(!made(&t, "one") && !made(&t, "two"));
    t.model.assert_exhausted();

    let id = chat::meta(&t.app)["id"].as_str().unwrap().to_string();
    let other = beside(&t, &TABLE, &["--isolated", "resume", &id, "wire"]);
    run(async {
        let wire = other.state::<Wire>();
        wire.input.close();
        t.world.input.close(); // the session goes on behind the command, and reads this
        free(&other, &id).await;
        let code = timeout(LIMIT, kernel::run(&other, other.argv())).await;
        assert_eq!(code.expect("it ends in time").unwrap(), 0, "{}", t.world.err.text());
        assert!(
            matches!(&wire.sent()[0], FromWaja::Session { id: same, .. } if *same == id),
            "{:?}",
            wire.sent()
        );
        life::shutdown(&other, false).unwrap();
    });
}

#[test]
fn an_answer_from_a_front_end_that_leaves_runs_nothing() {
    let t = gated(
        Approve::Changes,
        vec![chat_tool_calls(&[("c1", "terminal", &shell(1, "touch made"))])],
    );
    front(&t, async |wire| {
        wire.message("go");
        wire.question(1).await;
        wire.answer(1, Allow::Once); // the end comes right behind it
    });
    let sent = t.app.state::<Wire>().sent();
    assert_eq!(closed(&sent), [(1, Allow::Once)]);
    assert_eq!(sent.last(), Some(&error("Interrupted")));
    assert!(!made(&t, "made"));
}

#[test]
fn nobody_is_asked_once_the_front_end_left() {
    let t = wired(vec![chat_tool_calls(&[
        ("c1", "late", "{}"),
        ("c2", "impatient", "{}"),
    ])]);
    front(&t, async |wire| {
        wire.message("go");
        wire.question(1).await;
    });
    let wire = t.app.state::<Wire>();
    assert_eq!(wire.allowed.get(), Some(gate::Allow::No), "it is answered at once");
    assert_eq!(questions(&wire.sent()).len(), 1);
    assert_eq!(closed(&wire.sent()), [(1, Allow::No)]);
    assert_eq!(wire.sent().last(), Some(&error("Interrupted")));
}

#[test]
fn an_exit_closes_the_question() {
    let t = gated(
        Approve::Changes,
        vec![chat_tool_calls(&[("c1", "terminal", &shell(1, "touch made"))])],
    );
    let code = front(&t, async |wire| {
        wire.message("go");
        wire.question(1).await;
        wire.queue(2, "and this", &[]).await;
        wire.command(9, "leave");
        wire.ends(1).await;
    });
    assert_eq!(code, 3);
    let sent = t.app.state::<Wire>().sent();
    assert_eq!(closed(&sent), [(1, Allow::No)]);
    assert!(at(&sent, &told(1, Allow::No)) < step_end(&sent, 1));
    assert_eq!(sent.last(), Some(&error("Interrupted")));
    assert!(!made(&t, "made"));
}

/// Serves the [`Wire`] of an app in a task of its own, past the program.
fn served(app: &Rc<App>) -> tokio::task::JoinHandle<Result<()>> {
    let app = app.clone();
    tokio::task::spawn_local(async move { front::serve(&app, app.state::<Wire>(), Open::default()).await })
}

/// An app on which [`served`] works, as its program only prints the help.
fn unserved(replies: Vec<Reply>) -> T {
    start_with(&TABLE, &["--isolated", "help"], replies, json!({}), Some(with_wire))
}

#[test]
fn serving_that_is_cut_off_closes_the_question_and_stops_the_turn() {
    let t = unserved(vec![chat_tool_calls(&[
        ("c1", "impatient", "{}"),
        ("c2", "wait", "{}"),
    ])]);
    run(async {
        let wire = t.app.state::<Wire>();
        let task = served(&t.app);
        wire.message("go");
        wire.question(1).await;
        wire.queue(2, "and this", &[]).await;
        task.abort();
        assert!(timeout(LIMIT, task).await.expect("it is cut off").is_err());
        assert!(!front::serving(&t.app));
        assert_eq!(wire.sent().last(), Some(&told(1, Allow::No)));
        let turn = kernel::turn(&t.app).expect("the turn");
        let ended = timeout(LIMIT, turn.wait()).await.expect("the turn is stopped");
        assert_eq!(ended, kernel::Outcome::Interrupted);
        assert_eq!(closed(&wire.sent()), [(1, Allow::No)]);
        assert_eq!(outputs(&wire.sent()), Vec::<String>::new());
    });
    t.model.assert_exhausted(); // the message that waited started nothing
}

#[test]
fn a_second_front_end_starts_afresh_but_for_the_numbers() {
    let call = || chat_tool_calls(&[("c1", "impatient", "{}")]);
    let t = unserved(vec![call(), call(), chat_text("a")]);
    run(async {
        let wire = t.app.state::<Wire>();
        let nobody = timeout(LIMIT, ask(&t.app)).await;
        assert_eq!(nobody.expect("nobody is waited for"), gate::Allow::No);
        let task = served(&t.app);
        wire.message("go");
        wire.question(1).await;
        wire.queue(2, "left over", &[]).await;
        wire.input.close();
        timeout(LIMIT, task).await.expect("it ends in time").unwrap().unwrap();
        wire.input.reopen();
        let task = served(&t.app);
        wire.message("go");
        wire.question(2).await; // asked again, and no number is used twice
        wire.answer(2, Allow::Once);
        wire.ends(2).await;
        wire.input.close();
        timeout(LIMIT, task).await.expect("it ends in time").unwrap().unwrap();
        assert_eq!(closed(&wire.sent()), [(1, Allow::No), (2, Allow::Once)]);
        assert!(reads(&wire.sent()).is_empty());
    });
    assert_eq!(asked(&t, 2), "Once", "nothing is left over from the first one");
    t.model.assert_exhausted();
}

// ---- messages that wait ----

/// The messages of a request to the model, as their roles and contents, from `first` on.
fn conversation(t: &T, request: usize, first: usize) -> Vec<(String, Value)> {
    let body = t.model.requests()[request].body.clone().expect("a body");
    let all = body["messages"].as_array().expect("messages");
    all[first..]
        .iter()
        .map(|message| {
            (
                message["role"].as_str().unwrap().to_string(),
                message["content"].clone(),
            )
        })
        .collect()
}

fn user(content: impl Into<Value>) -> (String, Value) {
    ("user".into(), content.into())
}

#[test]
fn what_it_can_do_is_told_first() {
    let t = wired(Vec::new());
    front(&t, async |_| {});
    let FromWaja::Session { features, .. } = &t.app.state::<Wire>().sent()[0] else {
        panic!("the session comes first");
    };
    assert_eq!(features, &["approve", "queue", "turn_access"]);
}

#[test]
fn turn_access_is_bound_to_the_live_request_and_keeps_queued_work_separate() {
    let t = wired(vec![
        chat_tool_calls(&[("c1", "hold", "{}")]),
        chat_text("first"),
        chat_text("second"),
    ]);
    t.app.state::<Wire>().permissions.replace(Some(Default::default()));
    front(&t, async |wire| {
        assert_ne!(wire.change_access(10, 1, true).await, 0);
        wire.message("prepare access test");
        wire.until("waiting for permissions", |_| wire.slow.get()).await;
        assert_ne!(wire.change_access(11, 2, true).await, 0);
        assert_eq!(wire.change_access(12, 1, true).await, 0);
        assert_eq!(wire.change_access(13, 1, false).await, 0);
        assert_eq!(wire.change_access(14, 1, true).await, 0);
        wire.queue(2, "next", &[]).await;
        wire.go.cancel();
        wire.ends(2).await;
        let sent = wire.sent();
        assert!(at(&sent, &turn(Why::Queue)) < at(&sent, &read(2)));
        assert_ne!(wire.change_access(15, 1, true).await, 0);
        assert!(questions(&sent).is_empty());
    });
}

#[test]
fn turn_access_confirmed_as_soon_as_a_turn_starts_reaches_the_first_tool() {
    let t = wired(vec![chat_tool_calls(&[("c1", "hold", "{}")]), chat_text("done")]);
    t.app.state::<Wire>().permissions.replace(Some(Default::default()));
    front(&t, async |wire| {
        wire.message("start");
        assert_eq!(wire.change_access(10, 1, true).await, 0);
        wire.go.cancel();
        wire.ends(1).await;
        assert_eq!(steps(&wire.sent()).last().unwrap().state, StepState::Ok);
    });
}

#[test]
fn turn_access_waits_for_the_queued_turn_to_read_its_messages() {
    let t = wired(vec![chat_text("first"), chat_text("second")]);
    t.app.state::<Wire>().permissions.replace(Some(Default::default()));
    front(&t, async |wire| {
        wire.late.replace(vec![message(2, "prepare access test", &[])]);
        wire.message("start");
        wire.until("queued task has begun", |_| wire.slow.get()).await;
        assert!(reads(&wire.sent()).is_empty());
        assert_ne!(wire.change_access(11, 2, true).await, 0);
        wire.go.cancel();
        wire.ends(2).await;
        assert_eq!(reads(&wire.sent()), [2]);
    });
}

#[test]
fn turn_access_rejects_plan_mode_and_unread_messages() {
    for plan in [false, true] {
        let t = wired(vec![chat_text("answer")]);
        t.app.state::<Wire>().permissions.replace(Some(Default::default()));
        front(&t, async |wire| {
            let mut start = message(1, "prepare access test", &[]);
            if plan && let ToWaja::Message { compose, .. } = &mut start {
                compose.mode = waja_protocol::Mode::Plan;
            }
            wire.say(&start);
            wire.until("waiting for permissions", |_| wire.slow.get()).await;
            if !plan {
                wire.queue(2, "follow-up", &[]).await;
            }
            assert_ne!(wire.change_access(10, 1, true).await, 0);
            wire.go.cancel();
            wire.ends(1).await;
        });
    }
}

#[test]
fn a_message_while_it_works_joins_the_next_step() {
    let t = wired(vec![chat_tool_calls(&[("c1", "hold", "{}")]), chat_text("a")]);
    front(&t, async |wire| {
        wire.message("go");
        wire.running("hold").await;
        wire.queue(2, "and this", &[]).await;
        wire.queue(3, "/etc/hosts too", &[]).await;
        let inputs = read_json(chat_folder(&t).join("inputs.json"));
        assert_eq!(inputs, json!(["go", "and this", "/etc/hosts too"]));
        assert!(reads(&wire.sent()).is_empty(), "the model did not get them yet");
        wire.go.cancel();
        wire.ends(1).await;
    });
    let sent = t.app.state::<Wire>().sent();
    let mut wanted = vec![
        FromWaja::Step(steps(&sent)[0].clone()),
        queued(2),
        queued(3),
        FromWaja::Step(steps(&sent)[1].clone()),
        read(2),
        read(3),
    ];
    wanted.extend(answered(Why::Message, "a").split_off(1));
    assert_eq!(sent[3..], wanted); // behind the session, the turn and the usage
    assert_eq!(
        conversation(&t, 1, 3),
        [("tool".into(), json!("held")), user("and this"), user("/etc/hosts too")]
    );
    let typed: Vec<Value> = scrollback(&t)
        .iter()
        .filter(|event| event["kind"] == "in")
        .map(|event| event["text"].clone())
        .collect();
    assert_eq!(typed, ["go", "and this", "/etc/hosts too"]);
    t.model.assert_exhausted();
}

#[test]
fn queued_goal_resume_has_its_own_turn_and_later_build_does_not_cancel_it() {
    let t = wired(vec![
        chat_tool_calls(&[("c1", "hold", "{}")]),
        chat_text("resumed"),
        chat_text(r#"{"verdict":"done","reason":"confirmed"}"#),
        chat_text("later"),
    ]);
    front(&t, async |wire| {
        let mut request = message(1, "original goal", &[]);
        if let ToWaja::Message { compose, .. } = &mut request {
            compose.mode = waja_protocol::Mode::Goal;
        }
        wire.say(&request);
        wire.running("hold").await;
        wire.queue(2, "/goal resume", &[]).await;
        wire.queue(3, "ordinary build", &[]).await;
        wire.go.cancel();
        wire.ends(3).await;
    });
    let sent = t.app.state::<Wire>().sent();
    assert_eq!(reads(&sent), [2, 3]);
    assert!(sent.contains(&error("Goal paused for a new request")));
    assert!(at(&sent, &read(2)) < at(&sent, &FromWaja::Assistant { text: "resumed".into() }));
    assert!(at(&sent, &FromWaja::Assistant { text: "resumed".into() }) < at(&sent, &read(3)));
    assert!(sent.contains(&FromWaja::Assistant { text: "later".into() }));
    t.model.assert_exhausted();
}

#[test]
fn messages_left_over_make_one_turn() {
    let t = wired(vec![chat_text("a"), chat_text("b")]);
    front(&t, async |wire| {
        wire.late.replace(vec![message(2, "ก", &[]), message(3, "ข", &[])]);
        wire.message("go");
        wire.ends(2).await;
    });
    let mut wanted = answered(Why::Message, "a");
    wanted.splice(4..4, [queued(2), queued(3)]);
    wanted.extend([turn(Why::Queue), read(2), read(3)]);
    wanted.extend(answered(Why::Queue, "b").split_off(1));
    assert_eq!(t.app.state::<Wire>().sent()[1..], wanted);
    assert_eq!(
        conversation(&t, 1, 1),
        [user("go"), ("assistant".into(), json!("a")), user("ก\n\nข")]
    );
    assert_eq!(input::history(&t.app), ["go", "ก", "ข"]);
    t.model.assert_exhausted();
}

#[test]
fn a_message_that_was_read_ends_the_permission_of_the_turn() {
    let t = gated(
        Approve::Changes,
        vec![
            chat_tool_calls(&[("c1", "terminal", &shell(1, "touch one"))]),
            chat_tool_calls(&[("c2", "terminal", &shell(1, "touch two")), ("c3", "hold", "{}")]),
            chat_tool_calls(&[("c4", "terminal", &shell(1, "touch three"))]),
            chat_text("a"),
        ],
    );
    front(&t, async |wire| {
        wire.message("go");
        wire.question(1).await;
        wire.answer(1, Allow::Turn);
        wire.running("hold").await; // not asked for
        wire.queue(2, "something else", &[]).await;
        wire.go.cancel();
        assert_eq!(wire.question(2).await.args["command"], "touch three");
        assert_eq!(reads(&wire.sent()), [2]);
        wire.answer(2, Allow::No);
        wire.ends(1).await;
    });
    assert!(made(&t, "one") && made(&t, "two") && !made(&t, "three"));
    t.model.assert_exhausted();
}

#[test]
fn hints_of_messages_that_wait_stay_with_them() {
    let boss = &[("boss", "Somchai")];
    let t = wired(vec![
        chat_tool_calls(&[("c1", "hold", "{}")]),
        chat_text("a"),
        chat_text("b"),
        chat_text("c"),
    ]);
    front(&t, async |wire| {
        wire.message("go");
        wire.running("hold").await;
        wire.queue(2, "open it", SHEET).await;
        wire.queue(3, "open it", &[]).await;
        wire.queue(4, "call them", boss).await;
        wire.late.replace(vec![
            message(5, "once more", SHEET),
            message(6, "now", &[]),
            message(7, "and again", boss),
        ]);
        wire.go.cancel();
        wire.ends(2).await;
        wire.turn("thanks").await;
    });
    let sheet = words("sheet", "Google Sheets");
    let boss = words("boss", "Somchai");
    assert_eq!(
        conversation(&t, 1, 4),
        [
            user(json!([{"type": "text", "text": "open it"}, sheet])),
            user("open it"),
            user(json!([{"type": "text", "text": "call them"}, boss])),
        ]
    );
    let joined = json!({"type": "text", "text": "once more\n\nnow\n\nand again"});
    assert_eq!(asked(&t, 2), json!([joined, sheet, boss]));
    assert_eq!(asked(&t, 3), "thanks");
    assert_eq!(reads(&t.app.state::<Wire>().sent()), [2, 3, 4, 5, 6, 7]);
    t.model.assert_exhausted();
}

#[test]
fn a_message_that_cannot_wait_is_bad() {
    let t = wired(vec![chat_tool_calls(&[("c1", "hold", "{}")]), chat_text("a")]);
    front(&t, async |wire| {
        wire.message("go");
        wire.running("hold").await;
        wire.say(&message(12, " \n", SHEET));
        let empty = bad(Some(12), "The message is empty");
        wire.until("the empty one is refused", |sent| sent.contains(&empty))
            .await;
        let file = chat_folder(&t).join("inputs.json");
        std::fs::remove_file(&file).unwrap();
        std::fs::create_dir(&file).unwrap(); // nothing can be written there
        for text in ["lost", "/lost"] {
            wire.refused(|| wire.hinted(text, SHEET)).await;
        }
        assert_eq!(input::history(&t.app), ["go"]);
        std::fs::remove_dir(&file).unwrap();
        wire.queue(2, "kept", &[]).await;
        assert_eq!(read_json(file), json!(["go", "kept"]));
        wire.go.cancel();
        wire.ends(1).await;
    });
    let sent = t.app.state::<Wire>().sent();
    assert_eq!(sent.iter().filter(|m| matches!(m, FromWaja::Queued { .. })).count(), 1);
    assert_eq!(conversation(&t, 1, 4), [user("kept")]);
    t.model.assert_exhausted();
}

#[test]
fn no_message_waits_for_work_that_is_no_turn() {
    let t = wired(vec![chat_text("a"), chat_text("b")]);
    front(&t, async |wire| {
        wire.turn("one").await;
        wire.command(2, "work");
        wire.until("the work runs", |_| wire.slow.get()).await;
        let why = "The agent is working on the conversation";
        assert_eq!(wire.refused(|| wire.message("two")).await, why);
        assert_eq!(wire.refused(|| wire.say(&ToWaja::Continue {})).await, why);
        assert_eq!(input::history(&t.app), ["one"]);
        wire.go.cancel();
        wire.until("the work ends", |sent| reply(sent, 2).is_some()).await;
        wire.turn("three").await;
    });
    assert_eq!(asked(&t, 1), "three");
    t.model.assert_exhausted();
}

#[test]
fn a_call_for_more_that_fails_leaves_the_messages_where_they_are() {
    for how in [Breaks::Returned, Breaks::Left] {
        let t = wired(vec![chat_tool_calls(&[("c1", "hold", "{}")]), chat_text("a")]);
        front(&t, async |wire| {
            wire.message("go");
            wire.running("hold").await;
            wire.queue(2, "open it", SHEET).await;
            wire.breaks.set(Some(how));
            wire.go.cancel();
            wire.ends(2).await;
        });
        let sent = t.app.state::<Wire>().sent();
        let mut wanted = vec![error("No more"), turn(Why::Queue), read(2)];
        wanted.extend(answered(Why::Queue, "a").split_off(1));
        assert_eq!(sent[sent.len() - wanted.len()..], wanted);
        assert_eq!(reads(&sent), [2]);
        let opened = json!([{"type": "text", "text": "open it"}, words("sheet", "Google Sheets")]);
        assert_eq!(conversation(&t, 1, 3), [("tool".into(), json!("held")), user(opened)]);
        t.model.assert_exhausted();
    }
}

#[test]
fn messages_stand_behind_the_results_of_background_commands() {
    let background = r#"{"command":"until [ -e made ]; do :; done; echo after","background":true}"#;
    let t = wired(vec![
        chat_tool_calls(&[("c1", "terminal", background)]),
        chat_tool_calls(&[("c2", "hold", "{}")]),
        chat_text("a"),
    ]);
    shell_ready(&t);
    front(&t, async |wire| {
        wire.message("go");
        wire.running("hold").await;
        wire.queue(2, "and this", &[]).await;
        std::fs::write(t.app.cwd().join("made"), "").unwrap();
        wire.until("the command ends", |_| terminal::running(&t.app).is_empty())
            .await;
        wire.go.cancel();
        wire.ends(1).await;
    });
    let ended = "[system] Background session 0 has finished\nafter";
    assert_eq!(conversation(&t, 2, 6), [user(ended), user("and this")]);
    assert_eq!(reads(&t.app.state::<Wire>().sent()), [2]);
    t.model.assert_exhausted();
}

#[test]
fn stop_leaves_the_messages_that_wait() {
    let t = wired(vec![chat_tool_calls(&[("c1", "wait", "{}")]), chat_text("a")]);
    front(&t, async |wire| {
        wire.message("go");
        wire.running("wait").await;
        wire.queue(2, "instead", &[]).await;
        wire.command(9, "stop");
        wire.ends(2).await;
    });
    let sent = t.app.state::<Wire>().sent();
    let mut wanted = vec![error("Interrupted"), turn(Why::Queue), read(2)];
    wanted.extend(answered(Why::Queue, "a").split_off(1));
    assert_eq!(sent[sent.len() - wanted.len()..], wanted);
    assert_eq!(asked(&t, 1), "instead");
    t.model.assert_exhausted();
}

#[test]
fn a_turn_stopped_where_messages_would_join_leaves_them() {
    let t = wired(vec![
        chat_tool_calls(&[("c1", "hold", "{}")]),
        chat_text("never heard"),
        chat_text("a"),
    ]);
    front(&t, async |wire| {
        wire.message("go");
        wire.running("hold").await;
        wire.queue(2, "instead", &[]).await;
        wire.halts.set(true);
        wire.go.cancel();
        wire.ends(2).await;
    });
    let sent = quiet(&t.app.state::<Wire>().sent());
    let wanted = [error("Interrupted"), turn(Why::Queue), read(2), FromWaja::Done {}];
    assert_eq!(sent[sent.len() - wanted.len()..], wanted);
    assert_eq!(reads(&sent), [2]);
    assert_eq!(asked(&t, 1), "held");
    assert_eq!(asked(&t, 2), "instead");
    t.model.assert_exhausted();
}

#[test]
fn messages_that_fail_do_not_come_back() {
    let t = wired(vec![chat_text("a"), chat_text("b"), chat_text("c")]);
    front(&t, async |wire| {
        wire.late.replace(vec![message(2, "refused", SHEET)]); // fails before the model gets it
        wire.turn("one").await;
        wire.ends(2).await;
        wire.late.replace(vec![message(3, "not begun", SHEET)]); // no turn can be started for it
        wire.message("two");
        wire.until("the queue turn fails", |sent| {
            sent.contains(&error("No turn for this one"))
        })
        .await;
        wire.turn("three").await;
    });
    let wanted = [
        turn(Why::Message),
        queued(2),
        FromWaja::Done {},
        turn(Why::Queue),
        error("Not this one"),
        turn(Why::Message),
        queued(3),
        FromWaja::Done {},
        turn(Why::Queue),
        error("No turn for this one"),
        turn(Why::Message),
        FromWaja::Done {},
    ];
    assert_eq!(quiet(&t.app.state::<Wire>().sent())[1..], wanted);
    assert_eq!(asked(&t, 2), "three");
    let all = t.model.requests()[2].body.clone().unwrap().to_string();
    assert!(!all.contains("Google Sheets") && !all.contains("refused"), "{all}");
    t.model.assert_exhausted();
}

#[test]
fn a_queue_turn_that_cannot_start_is_told_as_a_turn() {
    let t = wired(vec![chat_text("a"), chat_text("b")]);
    front(&t, async |wire| {
        wire.late.replace(vec![message(2, "not begun", &[])]); // no turn can be started for it
        wire.turn("one").await;
        wire.until("the queue turn fails", |sent| {
            sent.contains(&error("No turn for this one"))
        })
        .await;
        wire.turn("three").await;
    });
    let sent = t.app.state::<Wire>().sent();
    let wanted = [
        turn(Why::Message),
        queued(2),
        FromWaja::Done {},
        turn(Why::Queue),
        error("No turn for this one"),
        turn(Why::Message),
        FromWaja::Done {},
    ];
    assert_eq!(quiet(&sent)[1..], wanted);
    assert!(reads(&sent).is_empty(), "the message was never read");
    assert!(!sent.iter().any(|m| matches!(m, FromWaja::Bad { .. })), "{sent:#?}");
    assert_eq!(asked(&t, 1), "three", "the next message is answered as usual");
    t.model.assert_exhausted();
}

#[test]
fn a_message_is_read_once_when_the_one_behind_it_fails() {
    let t = wired(vec![chat_tool_calls(&[("c1", "hold", "{}")]), chat_text("a")]);
    front(&t, async |wire| {
        wire.message("go");
        wire.running("hold").await;
        wire.queue(2, "fine", SHEET).await;
        wire.queue(3, "unreadable", SHEET).await;
        wire.go.cancel();
        wire.ends(2).await; // the one that has both, and one of its own for the second
        wire.turn("next").await;
    });
    let sent = quiet(&t.app.state::<Wire>().sent());
    let wanted = [
        read(2),
        error("What is this?"),
        turn(Why::Queue),
        error("What is this?"),
        turn(Why::Message),
        FromWaja::Done {},
    ];
    assert_eq!(sent[sent.len() - wanted.len()..], wanted);
    let fine = json!([{"type": "text", "text": "fine"}, words("sheet", "Google Sheets")]);
    assert_eq!(conversation(&t, 1, 4), [user(fine), user("next")]);
    t.model.assert_exhausted();
}

#[test]
fn a_message_that_comes_as_the_turn_ends_stands_behind_those_that_wait() {
    let t = wired(vec![chat_text("a")]);
    front(&t, async |wire| {
        wire.message("hasty, with one waiting");
        wire.ends(2).await;
    });
    let mut wanted = vec![
        turn(Why::Message),
        queued(2),
        error("Not this one"),
        queued(3),
        turn(Why::Queue),
        read(2),
        read(3),
    ];
    wanted.extend(answered(Why::Queue, "a").split_off(1));
    assert_eq!(t.app.state::<Wire>().sent()[1..], wanted);
    assert_eq!(asked(&t, 0), "two\n\nthree");
    t.model.assert_exhausted();
}

#[test]
fn the_front_end_leaves_as_the_turn_ends_and_messages_wait() {
    let t = wired(vec![chat_text("a")]);
    front(&t, async |wire| {
        wire.late.replace(vec![message(2, "and this", &[])]);
        wire.leaves.set(true);
        wire.turn("one").await;
    });
    let wanted = [turn(Why::Message), queued(2), FromWaja::Done {}];
    assert_eq!(quiet(&t.app.state::<Wire>().sent())[1..], wanted);
    t.model.assert_exhausted();
}

#[test]
fn a_message_that_a_hook_changes_is_read_once() {
    let t = wired(vec![
        chat_tool_calls(&[("c1", "hold", "{}")]),
        chat_text("a"),
        chat_text("b"),
    ]);
    front(&t, async |wire| {
        wire.message("go");
        wire.running("hold").await;
        wire.queue(2, "another word", SHEET).await;
        wire.go.cancel();
        wire.ends(1).await;
        wire.turn("next").await;
    });
    assert_eq!(reads(&t.app.state::<Wire>().sent()), [2]);
    let changed = json!([{"type": "text", "text": "a word of mine"}, words("sheet", "Google Sheets")]);
    assert_eq!(
        conversation(&t, 2, 4),
        [user(changed), ("assistant".into(), json!("a")), user("next")]
    );
    t.model.assert_exhausted();
}

#[test]
fn the_queue_and_a_turn_waja_starts_run_one_after_the_other() {
    for waja_first in [true, false] {
        let replies = vec![chat_text("a"), chat_text("b"), chat_text("c")];
        let t = start_with(&TABLE, &["--isolated", "wire"], replies, json!({}), Some(eager));
        front(&t, async |wire| {
            wire.more.set(u32::from(waja_first));
            wire.another.set(!waja_first);
            wire.late.replace(vec![message(2, "two", &[])]);
            wire.message("one");
            wire.until("the model is asked for all", |_| t.model.requests().len() == 3)
                .await;
            wire.until("the turns end", |sent| sent.last() == Some(&FromWaja::Done {}))
                .await;
        });
        let sent = t.app.state::<Wire>().sent();
        let edges: Vec<bool> = sent
            .iter()
            .filter(|m| is_end(m) || matches!(m, FromWaja::Turn { .. }))
            .map(is_end)
            .collect();
        assert!(edges.chunks(2).all(|pair| pair == [false, true]), "{sent:#?}");
        let turns: Vec<FromWaja> = quiet(&sent)
            .into_iter()
            .filter(|m| matches!(m, FromWaja::Turn { .. }))
            .collect();
        let (queue, waja) = (turn(Why::Queue), turn(Why::Background));
        if waja_first {
            assert_eq!(turns, [turn(Why::Message), waja], "the message joins");
        } else {
            assert_eq!(turns, [turn(Why::Message), queue, waja], "it follows");
        }
        assert_eq!(reads(&sent), [2]);
        let said: Vec<Value> = conversation(&t, 2, 1)
            .into_iter()
            .filter_map(|(role, content)| (role == "user").then_some(content))
            .collect();
        let mut sorted = said.clone();
        sorted.sort_by_key(Value::to_string);
        assert_eq!(sorted, ["more", "one", "two"], "each once");
        assert_eq!(said[0], "one");
        t.model.assert_exhausted();
    }
}

#[test]
fn no_turn_of_the_queue_follows_an_exit_inside_a_turn() {
    let replies = || vec![chat_tool_calls(&[("c1", "quit", "{}")]), chat_text("never heard")];
    let t = wired(replies());
    let script = async |wire: &Wire| {
        wire.message("go");
        wire.running("quit").await;
        wire.say(&message(2, "and this", &[]));
        wire.ends(1).await;
    };
    let check = |t: &T| {
        let sent = t.app.state::<Wire>().sent();
        assert_eq!(sent.last(), Some(&FromWaja::Done {}));
        assert_eq!((ends(&sent), reads(&sent).len()), (1, 0));
        assert_eq!(t.model.requests().len(), 1);
    };
    assert_eq!(front(&t, script), 3);
    check(&t);

    // in a resumed chat it is served by a task beside the program
    let id = chat::meta(&t.app)["id"].as_str().unwrap().to_string();
    let t = again(t, &TABLE, &["--isolated", "resume", &id, "wire"], replies());
    t.world.out.take();
    run(free(&t.app, &id));
    assert_eq!(front(&t, script), 3);
    check(&t);
}

// ---- on the input and output of the program ----

/// The lines of the program's output as messages.
fn out(t: &T) -> Vec<FromWaja> {
    let text = t.world.out.text();
    text.lines().map(|line| decode_from(line).expect("a message")).collect()
}

/// Runs the program on its own input and output: one message, then the input ends. Every question
/// is answered with no.
fn one_message(t: &T) -> Vec<FromWaja> {
    let mut answered = 0;
    run(async {
        let app = t.app.clone();
        let program = tokio::task::spawn_local(async move { kernel::run(&app, app.argv()).await });
        t.world.input.push(&encode_to(&ToWaja::Message {
            compose: Default::default(),
            id: 1,
            text: "go".into(),
            hints: Vec::new(),
        }));
        let ended = async {
            while ends(&out(t)) == 0 {
                tokio::time::sleep(Duration::from_millis(5)).await;
                for Ask { id, .. } in questions(&out(t)).split_off(answered) {
                    t.world.input.push(&encode_to(&ToWaja::Answer { id, allow: Allow::No }));
                    answered += 1;
                }
            }
        };
        timeout(LIMIT, ended).await.expect("the turn ends in time");
        t.world.input.close();
        let code = timeout(LIMIT, program).await.expect("the program ends in time");
        assert_eq!(code.unwrap().unwrap(), 0);
    });
    out(t)
}

#[test]
fn options_are_not_kept_in_the_chat() {
    let replies = || vec![chat_tool_calls(&[("c1", "fine", "{}")]), chat_text("a")];
    let argv = ["--isolated", "pipe", "2", "approve=all"];
    let t = start_with(&TABLE, &argv, replies(), json!({}), Some(with_wire));
    let sent = one_message(&t);
    let FromWaja::Session { id, .. } = sent[0].clone() else {
        panic!("the session comes first: {sent:?}");
    };
    assert_eq!(outputs(&sent), [gate::REFUSED]);
    assert_eq!(closed(&sent), [(1, Allow::No)]);
    assert_eq!(sent.last(), Some(&FromWaja::Done {}));
    for file in ["config.json", "meta.json"] {
        let kept = read_json(chat_folder(&t).join(file)).to_string();
        assert!(!kept.contains("approve"), "{file}: {kept}");
    }

    t.world.input.reopen();
    let t = again(t, &TABLE, &["--isolated", "resume", &id, "pipe", "2"], replies());
    t.world.out.take();
    let sent = one_message(&t);
    assert!(
        matches!(&sent[0], FromWaja::Session { id: same, .. } if *same == id),
        "{sent:?}"
    );
    assert_eq!(outputs(&sent), ["it is fine"]);
    assert_eq!(questions(&sent), [], "nothing is asked without the option");
    assert_eq!(sent.last(), Some(&FromWaja::Done {}));
    t.model.assert_exhausted();
}

#[test]
fn a_front_end_is_not_served_without_the_plugin() {
    let config = json!({"plugins": {"waja/front": false}});
    let t = start_with(&TABLE, &["--isolated", "wire"], Vec::new(), config, Some(with_wire));
    let code = front(&t, async |_| {});
    assert_eq!(code, 1);
    assert_eq!(t.app.state::<Wire>().sent(), []);
    let said = t.world.err.text();
    assert!(said.contains("waja/front"), "{said:?}");
}

#[test]
fn an_error_of_the_channel_ends_the_turn_and_is_passed_on() {
    struct Torn(Rc<Wire>);
    impl Channel for Torn {
        fn send(&self, line: &str) {
            self.0.send(line);
        }
        fn recv(&self) -> LocalBoxFuture<'_, Result<Option<String>>> {
            Box::pin(async {
                let line = self.0.recv().await?;
                line.map(Some).ok_or_else(|| Error::Runtime("torn".into()))
            })
        }
    }
    let t = start_with(
        &TABLE,
        &["--isolated", "help"],
        vec![chat_tool_calls(&[("c1", "wait", "{}")])],
        json!({}),
        Some(with_wire),
    );
    run(async {
        let wire = t.app.state::<Wire>();
        let served = {
            let (app, channel) = (t.app.clone(), Rc::new(Torn(wire.clone())));
            tokio::task::spawn_local(async move { front::serve(&app, channel, Open::default()).await })
        };
        wire.message("go");
        wire.until("the tool runs", |sent| !steps(sent).is_empty()).await;
        wire.input.close();
        let served = timeout(LIMIT, served).await.expect("it ends in time").unwrap();
        assert_eq!(served.unwrap_err().to_string(), "torn");
        assert_eq!(wire.sent().last(), Some(&error("Interrupted")));
    });
}

/// A front end on a LiteLLM gateway that lists `main` and `own`, with a chat of an agent that asks
/// for `model`.
fn gateway(model: &str, replies: Vec<Reply>) -> (T, Rc<CassetteTransport>) {
    gateway_with(json!({}), model, replies)
}

/// The same with what the user has set for the body of every request.
fn gateway_with(body: Value, model: &str, replies: Vec<Reply>) -> (T, Rc<CassetteTransport>) {
    let config = json!({
        "provider": "litellm", "model": "main",
        "providers": {"litellm": {"url": "http://model.test/v1", "key": "k", "body": body}},
    });
    let t = start_with(&TABLE, &["--isolated", "wire"], vec![], config, Some(with_wire));
    let info = r#"{"data":[{"model_name":"main"},{"model_name":"own"}]}"#;
    let mut cassette = script("GET", "http://model.test/v1/model/info", vec![status(200, info)]);
    cassette.interactions.extend(script("POST", URL, replies).interactions);
    let http = Rc::new(CassetteTransport::new(cassette));
    llm::set_transport(&t.app, http.clone());
    crate::support::agent(
        &t,
        "mine",
        json!({"v":1,"name":"a","model":{"id":model,"effort":"low"}}),
    );
    (t, http)
}

/// Binds the chat that is served, which is open only once the program says so.
async fn bound(wire: &Wire, app: &App) {
    wire.until("the chat is open", |sent| !sent.is_empty()).await;
    agents::bind(app, "mine", &[]).unwrap();
}

/// Sends a message for which the user picked a model and an effort, and waits for its turn.
async fn picked(wire: &Wire, model: &str) {
    picks(wire, model, Some("high")).await;
}

/// The same with this effort, or with none.
async fn picks(wire: &Wire, model: &str, effort: Option<&str>) {
    let before = ends(&wire.sent());
    let mut compose = waja_protocol::Compose::default();
    compose.inference.model = Some(model.into());
    compose.inference.effort = effort.map(String::from);
    wire.say(&ToWaja::Message {
        compose,
        id: 2,
        text: "picked".into(),
        hints: vec![],
    });
    wire.until("the turn ends", |sent| ends(sent) > before).await;
}

/// What each request to the model asked for.
fn models(http: &CassetteTransport) -> Vec<(Value, Value)> {
    let bodies = http.requests().into_iter().filter_map(|request| request.body);
    bodies
        .map(|body| (body["model"].clone(), body["reasoning_effort"].clone()))
        .collect()
}

fn notes(sent: &[FromWaja]) -> Vec<String> {
    let texts = sent.iter().filter_map(|message| match message {
        FromWaja::Note { text } => Some(text.clone()),
        _ => None,
    });
    texts.collect()
}

#[test]
fn the_model_of_an_agent_is_asked_and_the_one_picked_for_the_chat_wins() {
    let (t, http) = gateway("own", vec![chat_text("a"), chat_text("b")]);
    front(&t, async |wire| {
        bound(wire, &t.app).await;
        wire.turn("first").await;
        picked(wire, "main").await;
    });
    let wanted = [(json!("own"), json!("low")), (json!("main"), json!("high"))];
    assert_eq!(models(&http), wanted);
    assert_eq!(notes(&t.app.state::<Wire>().sent()), Vec::<String>::new());
}

#[test]
fn the_effort_of_an_agent_does_not_go_to_another_model() {
    let ask = |body: Value, model: &str| {
        let replies = vec![chat_text("a"), chat_text("b"), chat_text("c")];
        let (t, http) = gateway_with(body, model, replies);
        front(&t, async |wire| {
            bound(wire, &t.app).await;
            picks(wire, "main", None).await;
            picks(wire, "own", None).await;
            wire.turn("as it is set").await;
        });
        models(&http)
    };
    let none = (json!("main"), Value::Null);
    let own = (json!("own"), json!("low"));
    assert_eq!(ask(json!({}), "own"), [none.clone(), own.clone(), own.clone()]);
    // the one that the user set for the provider is not the agent's
    let set = (json!("main"), json!("medium"));
    assert_eq!(
        ask(json!({"reasoning_effort": "medium"}), "own"),
        [set, own.clone(), own]
    );
    // without a model of its own the effort is one for the main model
    let main = (json!("main"), json!("low"));
    assert_eq!(ask(json!({}), ""), [main.clone(), (json!("own"), Value::Null), main]);
}

#[test]
fn a_model_that_is_gone_gives_way_to_the_main_one_and_is_told_once() {
    let (t, http) = gateway("gone", vec![chat_text("a"), chat_text("b"), chat_text("c")]);
    front(&t, async |wire| {
        bound(wire, &t.app).await;
        picked(wire, "main").await;
        assert_eq!(notes(&wire.sent()), Vec::<String>::new(), "the user chose a model");
        wire.turn("first").await;
        wire.turn("second").await;
    });
    // the effort of the agent was for the model that is gone
    let main = (json!("main"), Value::Null);
    assert_eq!(models(&http), [(json!("main"), json!("high")), main.clone(), main]);
    assert_eq!(
        notes(&t.app.state::<Wire>().sent()),
        ["The model gone of this agent is not there any more. The main model answers."]
    );
    assert_eq!(chat::meta(&t.app)["agent_told"], json!(["model:gone"]));
}

/// What `query chat <id>` tells, asked by another program while this one goes on.
async fn past(t: &T, more: &str) -> waja_protocol::Transcript {
    let id = chat::meta(&t.app)["id"].as_str().unwrap().to_string();
    let argv = ["query", "chat", &id, more];
    let argv: Vec<&str> = argv.into_iter().filter(|word| !word.is_empty()).collect();
    let other = beside(t, &TABLE, &argv);
    assert_eq!(kernel::run(&other, other.argv()).await.expect("a code"), 0);
    match waja_protocol::decode_query(t.world.out.take().trim()) {
        Ok(waja_protocol::Query::Chat(told)) => told,
        other => panic!("{other:?}"),
    }
}

fn texts(past: &waja_protocol::Transcript) -> Vec<String> {
    let text = |item: &waja_protocol::Item| match item {
        waja_protocol::Item::User { text } | waja_protocol::Item::Assistant { text, .. } => text.clone(),
        waja_protocol::Item::Step { tool, .. } => format!("({tool})"),
        other => format!("{other:?}"),
    };
    past.items.iter().map(text).collect()
}

#[test]
fn the_past_until_a_turn_and_the_turn_make_the_whole() {
    let t = wired(vec![
        chat_tool_calls(&[("c1", "fine", "{}")]),
        chat_text("คำตอบแรก"),
        chat_tool_calls(&[("c2", "hold", "{}")]),
        chat_text("คำตอบที่สอง"),
    ]);
    front(&t, async |wire| {
        wire.turn("คำถามแรก").await;
        wire.message("คำถามที่สอง");
        wire.running("hold").await;
        let places = wire.places();
        assert_eq!(places.len(), 2);
        let first = past(&t, &format!("until={}", places[0])).await;
        assert_eq!(texts(&first), [""; 0], "nothing came before the first turn");
        let before = past(&t, &format!("until={}", places[1])).await;
        assert_eq!(texts(&before), ["คำถามแรก", "(fine)", "คำตอบแรก"]);
        let whole = past(&t, "").await;
        assert_eq!(texts(&whole)[..4], ["คำถามแรก", "(fine)", "คำตอบแรก", "คำถามที่สอง"]);
        assert_eq!(past(&t, "until=999").await, whole, "more than there is");
        wire.go.cancel();
        wire.ends(2).await;
        assert_eq!(
            past(&t, &format!("until={}", places[1])).await.items,
            before.items,
            "it stays"
        );
    });
}

#[test]
fn every_kind_of_turn_tells_its_place() {
    let t = wired(vec![chat_text("a"), chat_text("b"), chat_text("c")]);
    front(&t, async |wire| {
        wire.turn("หนึ่ง").await;
        wire.say(&ToWaja::Continue {});
        wire.ends(2).await;
        kernel::answer(&t.app, "จากเบื้องหลัง", false).await.unwrap();
        wire.ends(3).await;
        let places = wire.places();
        assert_eq!(places.len(), 3);
        assert!(
            places.is_sorted() && places[0] < places[1] && places[1] < places[2],
            "{places:?}"
        );
        let until = async |n: usize| texts(&past(&t, &format!("until={}", places[n])).await);
        assert_eq!(until(1).await, ["หนึ่ง", "a"]);
        assert_eq!(until(2).await.last().unwrap(), "b");
    });
}

#[test]
fn a_chat_that_the_keeper_holds_says_so_while_it_is_held() {
    let t = wired(vec![]);
    t.app.state::<Wire>().keeper.set(true);
    front(&t, async |wire| {
        wire.until("the session begins", |sent| !sent.is_empty()).await;
        let id = chat::meta(&t.app)["id"].as_str().unwrap().to_string();
        let other = beside(&t, &TABLE, &[]);
        assert_eq!(session::holder(&other, &id).unwrap(), Some(session::Holder::Keeper));
        assert_eq!(session::holder(&t.app, &id).unwrap(), Some(session::Holder::Keeper));
        t.app.state::<Wire>().chat.replace(id);
    });
    let id = t.app.state::<Wire>().chat.borrow().clone();
    let other = beside(&t, &TABLE, &[]);
    assert_eq!(session::holder(&other, &id).unwrap(), None, "it was let go");
    session::claim(&other, &id, false).unwrap();
    assert_eq!(session::holder(&t.app, &id).unwrap(), Some(session::Holder::Terminal));
}

/// A chat of the keeper with these schedules, which came due this many seconds ago.
fn scheduled(schedules: &[(&str, &str, i64)], replies: Vec<Reply>) -> T {
    let t = wired(replies);
    t.app.state::<Wire>().keeper.set(true);
    let now = t.world.clock.get();
    let entry = |&(when, text, ago): &(&str, &str, i64)| json!({"when": when, "text": text, "next": now - ago});
    let list: Vec<Value> = schedules.iter().map(entry).collect();
    chat::update(&t.app, waja_ext::schedule::KEY, Some(list.into())).unwrap();
    t
}

fn left(t: &T) -> Vec<(String, i64)> {
    let entries = waja_ext::schedule::of(&chat::meta(&t.app)).into_iter();
    entries
        .map(|entry| (entry.text, entry.next - t.world.clock.get()))
        .collect()
}

#[test]
fn a_scheduled_message_goes_out_when_the_keeper_says_so() {
    let list = [("every 30m", "ตรวจงาน", 60), ("at 09:00", "ปลุก", 5)];
    let t = scheduled(&list, vec![chat_text("a"), chat_text("b")]);
    front(&t, async |wire| {
        wire.until("the session begins", |sent| !sent.is_empty()).await;
        tokio::time::sleep(Duration::from_secs(5)).await;
        assert_eq!(wire.sent().len(), 1, "nothing goes out by itself");
        wire.say(&ToWaja::Due {});
        wire.ends(1).await;
        assert_eq!(left(&t), [("ตรวจงาน".to_string(), 1800), ("ปลุก".to_string(), -5)]);
        wire.say(&ToWaja::Due {});
        wire.ends(2).await;
        assert_eq!(left(&t), [("ตรวจงาน".to_string(), 1800)], "one that comes once is gone");
        wire.say(&ToWaja::Due {});
        wire.until("the last answer", |sent| sent.contains(&FromWaja::Due { sent: false }))
            .await;
        let whole = past(&t, "").await;
        assert_eq!(texts(&whole), ["ตรวจงาน", "a", "ปลุก", "b"]);
    });
    let sent = t.app.state::<Wire>().sent.borrow().clone();
    let begun: Vec<_> = sent
        .iter()
        .filter_map(|message| match message {
            FromWaja::Turn { why, at, text, .. } => Some((*why, at.is_some(), text.clone().unwrap())),
            _ => None,
        })
        .collect();
    let of = |text: &str| (Why::Schedule, true, text.to_string());
    assert_eq!(begun, [of("ตรวจงาน"), of("ปลุก")]);
    let answers = sent.iter().filter(|message| matches!(message, FromWaja::Due { .. }));
    let answers: Vec<_> = answers.cloned().collect();
    let due = |sent| FromWaja::Due { sent };
    assert_eq!(answers, [due(true), due(true), due(false)]);
}

#[test]
fn a_message_that_is_too_late_is_a_note() {
    let day = 24 * 60 * 60;
    let list = [
        ("at 09:00", "ปลุก", day),
        ("daily 09:00", "ข่าว", day),
        ("every 30m", "ตรวจงาน", 60),
    ];
    let t = scheduled(&list, vec![chat_text("a")]);
    front(&t, async |wire| {
        wire.say(&ToWaja::Due {});
        wire.ends(1).await;
        let told = notes(&wire.sent());
        assert_eq!(told.len(), 2, "{told:?}");
        assert!(
            told[0].starts_with("Scheduled message missed, ") && told[0].ends_with(": ปลุก"),
            "{told:?}"
        );
        assert!(told[1].ends_with(": ข่าว"));
        let texts: Vec<_> = left(&t).into_iter().map(|(text, _)| text).collect();
        assert_eq!(texts, ["ข่าว", "ตรวจงาน"]);
    });
}

#[test]
fn a_scheduled_message_does_not_come_between_a_turn() {
    let t = scheduled(
        &[("every 5m", "ตรวจงาน", 60)],
        vec![chat_tool_calls(&[("c1", "hold", "{}")]), chat_text("a"), chat_text("b")],
    );
    front(&t, async |wire| {
        wire.message("งานของผู้ใช้");
        wire.running("hold").await;
        wire.say(&ToWaja::Due {});
        wire.until("it is told", |sent| sent.contains(&FromWaja::Due { sent: false }))
            .await;
        assert_eq!(left(&t), [("ตรวจงาน".to_string(), -60)], "it is due still");
        wire.go.cancel();
        wire.ends(1).await;
        wire.say(&ToWaja::Due {});
        wire.ends(2).await;
    });
}

/// The next one is not due at once when its answer took longer than the time between two, by the time the
/// keeper hears of the end.
#[test]
fn the_next_round_is_counted_from_the_end_of_a_long_answer() {
    let t = scheduled(
        &[("every 5m", "ตรวจงาน", 0)],
        vec![chat_tool_calls(&[("c1", "hold", "{}")]), chat_text("a")],
    );
    front(&t, async |wire| {
        wire.say(&ToWaja::Due {});
        wire.running("hold").await;
        t.world.clock.set(t.world.clock.get() + 1200);
        assert_eq!(left(&t), [("ตรวจงาน".to_string(), -900)]);
        wire.go.cancel();
        wire.ends(1).await;
        assert_eq!(left(&t), [("ตรวจงาน".to_string(), 300)]);
    });
}

#[test]
fn an_effort_can_be_picked_for_a_model_of_chatgpt() {
    let config = json!({"provider": "chatgpt", "model": "m"});
    let t = start_with(&TABLE, &["--isolated", "wire"], Vec::new(), config, Some(with_wire));
    front(&t, async |wire| {
        wire.turn("without").await;
        picked(wire, "m").await;
    });
    let errors: Vec<String> = t
        .app
        .state::<Wire>()
        .sent()
        .into_iter()
        .filter_map(|m| match m {
            FromWaja::Error { text } => Some(text),
            _ => None,
        })
        .collect();
    // nobody is signed in, so each of the two should say so and nothing else
    assert_eq!(errors.len(), 2, "{errors:?}");
    assert_eq!(errors[0], errors[1]);
}
