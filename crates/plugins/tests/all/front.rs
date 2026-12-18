//! The plugin `waja/front`: many turns of one chat, served on a channel in memory.

use std::cell::{Cell, OnceCell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use futures_util::future::LocalBoxFuture;
use serde_json::{Map, Value, json};
use tokio::time::{Instant, timeout};
use waja_ai_replay::{Reply, chat_text, chat_tool_calls, status};
use waja_core::app::Source;
use waja_core::boot::Table;
use waja_core::commands::{self, Command};
use waja_core::config::Settings;
use waja_core::hooks::Setup;
use waja_core::testing::{Lines, run};
use waja_core::{App, kernel, paths, ui};
use waja_ext::gate::{self, Approve};
use waja_ext::tools::{self, Tool, ToolResult};
use waja_ext::{agent, chat, commands as life, input, session};
use waja_plugins::front::{self, Channel, Open};
use waja_protocol::{Allow, FromWaja, Hint, Step, StepState, ToWaja, Why, decode_from, encode_to};
use waja_util::{Cancel, Error, Result};

use crate::schema;
use crate::support::{T, again, start_with};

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
    /// Whether the command `slow` runs, and what it waits for.
    slow: Cell<bool>,
    go: Cancel,
    /// Turns the plugin of [`eager`] still starts.
    more: Cell<u32>,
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
        self.sent.borrow().clone()
    }

    fn say(&self, message: &ToWaja) {
        self.input.push(&encode_to(message));
    }

    fn message(&self, text: &str) {
        self.hinted(text, &[]);
    }

    /// Sends a message with words as they were said and what they mean.
    fn hinted(&self, text: &str, hints: &[(&str, &str)]) {
        let hint = |(said, means): &(&str, &str)| Hint {
            said: (*said).into(),
            means: (*means).into(),
        };
        self.say(&ToWaja::Message {
            id: 1,
            text: text.into(),
            hints: hints.iter().map(hint).collect(),
        });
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
                FromWaja::Bad { text } => Some(text.clone()),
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

    /// Runs a command and gives its output and code.
    async fn reply(&self, id: u64, line: &str) -> (String, i32) {
        self.command(id, line);
        self.until(line, |sent| reply(sent, id).is_some()).await;
        reply(&self.sent(), id).expect("the reply")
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
    FromWaja::Turn { why }
}

fn error(text: &str) -> FromWaja {
    FromWaja::Error { text: text.into() }
}

fn bad(text: &str) -> FromWaja {
    FromWaja::Bad { text: text.into() }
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
        front::serve(app, wire, Open { approve }).await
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

fn fine_run(_app: &App, _args: Settings) -> LocalBoxFuture<'_, Result<ToolResult>> {
    Box::pin(async { Ok(ToolResult::text("it is fine")) })
}

fn broken_run(_app: &App, _args: Settings) -> LocalBoxFuture<'_, Result<ToolResult>> {
    Box::pin(async { Err(Error::Runtime("it broke".into())) })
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
    let handlers: [(&'static str, commands::Handler); 5] = [
        ("wire", wire_command),
        ("slow", slow_command),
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
    tools::register(setup, |_| Ok(tool("fine", fine_run)));
    tools::register(setup, |_| Ok(tool("broken", broken_run)));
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
            if call.args != "hasty" {
                return Ok(());
            }
            tokio::task::yield_now().await; // until everybody who waits for the turn does
            app.state::<Wire>().message("two"); // read before any of them hears that it ended
            Err(Error::Runtime("Not this one".into()))
        })
    });
    setup.before(&agent::TURN, 0, |app, call| {
        if call.args == "behind another" {
            agent::content(app, "another")?;
        }
        Ok(())
    });
    setup.after(&agent::CONTENT, 0, |_, call| {
        if call.args == "in parts" {
            call.result = Some(json!([{"type": "text", "text": "in"}, {"type": "text", "text": "parts"}]));
        }
        Ok(())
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
    run(async {
        let app = t.app.clone();
        let program = tokio::task::spawn_local(async move { kernel::run(&app, app.argv()).await });
        let wire = t.app.state::<Wire>();
        script(&wire).await;
        wire.input.close();
        let code = timeout(LIMIT, program).await.expect("the program ends in time");
        life::shutdown(&t.app, false).expect("what the program holds is released");
        assert_eq!(t.world.out.text(), "", "all that is said goes through the channel");
        code.expect("the program does not panic").expect("run gives a code")
    })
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
        assert_eq!(wire.sent()[1], bad("There is no conversation to go on with"));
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
    let said: Vec<&str> = sent[1..6]
        .iter()
        .map(|message| match message {
            FromWaja::Bad { text } => text.as_str(),
            other => panic!("{other:?}"),
        })
        .collect();
    assert!(said[0].starts_with("not JSON"), "{said:?}");
    assert_eq!(
        said[1..],
        [
            "a message must be a JSON object",
            "unknown kind hologram",
            "message: missing field text",
            "Line too long",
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
        wire.message("more");
        wire.say(&ToWaja::Continue {});
        wire.say(&ToWaja::Answer {
            id: 3,
            allow: Allow::Once,
        });
        wire.until("each is told", |sent| sent.len() == before + 3).await;
        assert_eq!(
            wire.sent()[before..],
            [
                bad("A message is being answered"),
                bad("A message is being answered"),
                bad("No question 3 is open"),
            ]
        );
        assert!(kernel::busy(&t.app), "the turn goes on");
        wire.command(4, "stop");
        wire.until("the turn ends", |sent| ends(sent) == 1).await;
    });
    let inputs = read_json(chat_folder(&t).join("inputs.json"));
    assert_eq!(
        inputs,
        json!(["go"]),
        "a message that was not taken leaves nothing behind"
    );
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
        wire.turn("go").await;
        let ended: Vec<(u64, StepState)> = steps(&wire.sent())
            .iter()
            .filter(|step| step.state != StepState::Running)
            .map(|step| (step.id, step.state))
            .collect();
        assert!(ended.contains(&(1, StepState::Ok)), "{ended:?}");
        assert!(ended.contains(&(2, StepState::Failed)), "{ended:?}");
        assert!(outputs(&wire.sent()).contains(&gate::REFUSED.to_string()));
    });
    assert!(!t.app.cwd().join("made").exists());
}

/// The lines of the program's output as messages.
fn out(t: &T) -> Vec<FromWaja> {
    let text = t.world.out.text();
    text.lines().map(|line| decode_from(line).expect("a message")).collect()
}

/// Runs the program on its own input and output: one message, then the input ends.
fn one_message(t: &T) -> Vec<FromWaja> {
    run(async {
        let app = t.app.clone();
        let program = tokio::task::spawn_local(async move { kernel::run(&app, app.argv()).await });
        t.world.input.push(&encode_to(&ToWaja::Message {
            id: 1,
            text: "go".into(),
            hints: Vec::new(),
        }));
        let ended = async {
            while ends(&out(t)) == 0 {
                tokio::time::sleep(Duration::from_millis(5)).await;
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
