//! The commands a front end runs as short processes: `query`, which only reads, and `chat`, `key`
//! and `trust only`, which change one thing. Each answers with one line of JSON.

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, UNIX_EPOCH};

use futures_util::future::LocalBoxFuture;
use serde_json::{Value, json};
use tokio::time::timeout;
use waja_ai::Transport;
use waja_ai_replay::{CassetteTransport, Reply, chat_text, chat_tool_calls, script, status};
use waja_core::app::Source;
use waja_core::boot::{self, Table};
use waja_core::config::Settings;
use waja_core::hooks::Setup;
use waja_core::testing::{World, run};
use waja_core::{App, commands, config, kernel, paths};
use waja_ext::tools::{self, Tool, ToolResult};
use waja_ext::{chat, llm, session};
use waja_protocol::{
    Checked, Files, FolderItem, FromWaja, Item, KeyState, Level, LibraryItem, Query, SkillDetail, StepState, ToWaja,
    decode_from, decode_query, encode_query, encode_to,
};
use waja_util::time::local_time;
use waja_util::{FileLock, Result};

use crate::schema::{check, load};

const TABLE: Table = Table {
    modules: waja_ext::MODULES,
    plugins: waja_plugins::PLUGINS,
};

const SYSTEM: &str = "You are Waja on user's machine.";

/// What the program said: its exit code, stdout and stderr.
struct Said {
    code: i32,
    out: String,
    err: String,
}

impl Said {
    /// The one line of the answer, read back.
    fn answer(&self) -> Query {
        assert_eq!(self.code, 0, "stderr: {}", self.err);
        assert_eq!(self.err, "");
        assert!(
            self.out.ends_with('\n') && self.out.matches('\n').count() == 1,
            "{:?}",
            self.out
        );
        decode_query(self.out.trim_end()).unwrap_or_else(|e| panic!("{:?}: {e}", self.out))
    }

    /// The answer as JSON.
    fn value(&self) -> Value {
        self.answer();
        serde_json::from_str(&self.out).unwrap()
    }

    /// An error: code 1, a message, and nothing on stdout.
    fn error(&self) -> &str {
        assert_eq!(self.code, 1, "stdout: {}", self.out);
        assert_eq!(self.out, "");
        assert!(!self.err.is_empty());
        &self.err
    }
}

/// Waja on `world`, as a new process with these arguments, working folder and environment. No
/// request reaches a model, and every request that is made is refused.
fn launch(
    world: &World,
    argv: &[&str],
    cwd: Option<PathBuf>,
    env: &[(&str, &str)],
    extra: Option<fn(&mut Setup) -> Result<()>>,
) -> (Rc<App>, Rc<CassetteTransport>) {
    let mut boot = world.boot();
    if let Some(cwd) = cwd {
        boot.cwd = cwd;
    }
    boot.argv = argv.iter().map(|arg| arg.to_string()).collect();
    boot.env = env.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
    let app = boot::boot(boot, &TABLE, extra).expect("boot");
    let model = Rc::new(CassetteTransport::new(script("GET", "http://nothing.test/", vec![])));
    llm::set_transport(&app, model.clone() as Rc<dyn Transport>);
    (app, model)
}

fn finish(world: &World, app: &Rc<App>) -> Said {
    let code = run(async { kernel::run(app, app.argv()).await.expect("a code") });
    Said {
        code,
        out: world.out.take(),
        err: world.err.take(),
    }
}

/// `waja <argv>` with the home of `world`.
fn ask(world: &World, argv: &[&str]) -> Said {
    ask_in(world, argv, None, &[])
}

fn ask_in(world: &World, argv: &[&str], cwd: Option<PathBuf>, env: &[(&str, &str)]) -> Said {
    let (app, model) = launch(world, argv, cwd, env, None);
    let said = finish(world, &app);
    assert!(model.requests().is_empty(), "{:?}", model.requests());
    said
}

fn query(world: &World, what: &str) -> Said {
    let mut argv = vec!["query"];
    argv.extend(what.split_whitespace());
    ask(world, &argv)
}

fn home(world: &World) -> PathBuf {
    world.boot().home
}

fn configure(world: &World, settings: Value) {
    let folder = home(world);
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("config.json"), settings.to_string()).unwrap();
}

/// A chat on disk. `messages` of `None` is a chat that has none yet. `modified` is the time of the
/// last change of its scrollback, in Unix seconds.
fn save_chat(world: &World, id: &str, meta: Value, inputs: &[&str], messages: Option<&[Value]>, modified: u64) {
    let folder = home(world).join("chats").join(id);
    fs::create_dir_all(&folder).unwrap();
    let mut info = json!({"id": id, "created": "2026-12-18 10:00:00", "cwd": "/work"});
    info.as_object_mut().unwrap().extend(meta.as_object().unwrap().clone());
    fs::write(folder.join("meta.json"), info.to_string()).unwrap();
    fs::write(folder.join("inputs.json"), json!(inputs).to_string()).unwrap();
    let scrollback = folder.join("scrollback.jsonl");
    fs::write(&scrollback, "").unwrap();
    fs::File::options()
        .write(true)
        .open(&scrollback)
        .unwrap()
        .set_modified(UNIX_EPOCH + Duration::from_secs(modified))
        .unwrap();
    if let Some(messages) = messages {
        let text: String = messages.iter().map(|m| format!("{m}\n")).collect();
        fs::write(folder.join("messages.jsonl"), text).unwrap();
    }
}

fn messages_file(world: &World, id: &str) -> PathBuf {
    home(world).join("chats").join(id).join("messages.jsonl")
}

fn user(text: &str) -> Value {
    json!({"role": "user", "content": text})
}

fn assistant(text: &str) -> Value {
    json!({"role": "assistant", "content": text})
}

fn calling(text: &str, calls: &[(&str, &str, Value)]) -> Value {
    let calls: Vec<Value> = calls
        .iter()
        .map(|(id, name, args)| {
            json!({"id": id, "type": "function", "function": {"name": name, "arguments": args.to_string()}})
        })
        .collect();
    json!({"role": "assistant", "content": text, "tool_calls": calls})
}

fn result(id: &str, text: &str) -> Value {
    json!({"role": "tool", "tool_call_id": id, "content": text})
}

fn items(said: &Said) -> Vec<Item> {
    match said.answer() {
        Query::Chat(transcript) => transcript.items,
        other => panic!("not a chat: {other:?}"),
    }
}

fn said_user(text: &str) -> Item {
    Item::User { text: text.into() }
}

fn said_assistant(text: &str) -> Item {
    Item::Assistant {
        text: text.into(),
        samples: vec![],
        worked_ms: None,
    }
}

fn step(tool: &str, text: &str, output: &str) -> Item {
    ended_step(tool, text, output, StepState::Unknown)
}

fn ended_step(tool: &str, text: &str, output: &str, state: StepState) -> Item {
    Item::Step {
        state,
        tool: tool.into(),
        text: text.into(),
        output: output.into(),
        calls: vec![],
        diff: String::new(),
        turn: String::new(),
        about: None,
        plan: None,
    }
}

#[test]
fn chats_are_listed_newest_first() {
    let world = World::new();
    save_chat(
        &world,
        "older",
        json!({"cwd": "/work/a"}),
        &["first", "/model x", "  the   last\n real one "],
        None,
        1_700_000_000,
    );
    save_chat(
        &world,
        "newer",
        json!({"title": "Named by the user", "cwd": "/work/b"}),
        &["some input"],
        Some(&[user("x")]),
        1_700_000_100,
    );
    save_chat(&world, "quiet", json!({}), &[], None, 1_600_000_000);
    // a chat that is open in another process
    let (other, _) = launch(&world, &[], None, &[], None);
    session::claim(&other, "older", false).unwrap();

    let said = query(&world, "chats");
    assert_eq!(
        said.value(),
        json!({"chats": [
            {"id": "newer", "title": "Named by the user", "cwd": "/work/b", "updated": 1_700_000_100, "open": false},
            {"id": "older", "title": "the last", "cwd": "/work/a", "updated": 1_700_000_000, "open": true, "holder": "terminal"},
            {"id": "quiet", "title": "", "cwd": "/work", "updated": 1_600_000_000, "open": false},
        ]})
    );
    assert_eq!(said.out.matches('\n').count(), 1);
}

#[test]
fn a_chat_that_cannot_be_read_does_not_fail_the_list() {
    let world = World::new();
    save_chat(&world, "good", json!({}), &["hello"], None, 1_700_000_000);
    save_chat(&world, "badmeta", json!({}), &["x"], None, 1_700_000_001);
    fs::write(home(&world).join("chats/badmeta/meta.json"), "{not json").unwrap();
    save_chat(&world, "badinputs", json!({}), &["x"], None, 1_700_000_002);
    fs::write(home(&world).join("chats/badinputs/inputs.json"), "nope").unwrap();
    save_chat(&world, "noscroll", json!({}), &["x"], None, 1_700_000_003);
    fs::remove_file(home(&world).join("chats/noscroll/scrollback.jsonl")).unwrap();
    fs::create_dir_all(home(&world).join("chats/nometa")).unwrap();
    fs::create_dir_all(home(&world).join("chats/not-an-id")).unwrap();

    let Query::Chats(found) = query(&world, "chats").answer() else {
        panic!("not a list of chats")
    };
    let ids: Vec<&str> = found.iter().map(|c| c.id.as_str()).collect();
    assert_eq!(ids, ["good"]);
}

#[test]
fn no_chats_is_an_empty_list() {
    let world = World::new();
    assert_eq!(query(&world, "chats").value(), json!({"chats": []}));
}

#[test]
fn a_chat_is_told_as_it_went() {
    let world = World::new();
    let all = [
        json!({"role": "system", "content": SYSTEM}),
        user("ทำ"),
        calling("", &[("c1", "terminal", json!({"command": "echo one"}))]),
        result("c1", "one"),
        assistant("done"),
    ];
    save_chat(
        &world,
        "told",
        json!({"title": "Echo", "cwd": "/work/e"}),
        &["ทำ"],
        Some(&all),
        1_700_000_000,
    );
    let said = query(&world, "chat told");
    assert!(!said.out.contains("Waja on user's machine"), "{}", said.out);
    let mut told = said.value();
    let held = told["chat"].as_object_mut().unwrap().remove("context");
    assert!(held.is_some(), "what its last request held is told beside it");
    assert_eq!(
        told,
        json!({"chat": {"id": "told", "title": "Echo", "cwd": "/work/e", "items": [
            {"user": {"text": "ทำ"}},
            {"step": {"tool": "terminal", "text": "echo one", "output": "one"}},
            {"assistant": {"text": "done"}},
        ]}})
    );
    assert_eq!(
        items(&said),
        [
            said_user("ทำ"),
            step("terminal", "echo one", "one"),
            said_assistant("done")
        ]
    );
}

#[test]
fn a_chat_without_a_title_is_known_by_its_last_input() {
    let world = World::new();
    save_chat(
        &world,
        "c",
        json!({}),
        &["one", "/help", "two"],
        Some(&[]),
        1_700_000_000,
    );
    let Query::Chat(chat) = query(&world, "chat c").answer() else {
        panic!("not a chat")
    };
    assert_eq!((chat.title.as_str(), chat.cwd.as_str()), ("two", "/work"));
    assert_eq!(chat.items, []);
}

#[test]
fn progress_and_elapsed_time_replay_once_without_relabeling_tool_calls() {
    let world = World::new();
    let all = [
        user("check"),
        calling(
            "",
            &[(
                "a",
                "terminal",
                json!({"command":"pwd","progress":"Checking the folder"}),
            )],
        ),
        result("a", "/work"),
        calling(
            "Reading files",
            &[("b", "terminal", json!({"command":"ls","progress":"duplicate"}))],
        ),
        result("b", "one"),
        assistant("done"),
    ];
    let times =
        json!({"4":{"ms":4,"answer":"unrelated"},"6":{"ms":1574,"answer":waja_util::hash::sha256_hex(b"done")}});
    save_chat(
        &world,
        "activity",
        json!({"work_times":times}),
        &["check"],
        Some(&all),
        1_700_000_000,
    );
    assert_eq!(
        items(&query(&world, "chat activity")),
        [
            said_user("check"),
            said_assistant("Checking the folder"),
            step("terminal", "pwd", "/work"),
            said_assistant("Reading files"),
            step("terminal", "ls", "one"),
            Item::Assistant {
                text: "done".into(),
                samples: vec![],
                worked_ms: Some(1574)
            }
        ]
    );
}

#[test]
fn a_saved_chat_tells_what_a_call_was_for_and_the_plan_as_when_it_ran() {
    let world = World::new();
    let items_of_plan = json!([{"text":"count","status":"in_progress"},{"text":"report","status":"pending"}]);
    let all = [
        user("count the notes"),
        calling(
            "",
            &[
                (
                    "a",
                    "todo",
                    json!({"title":"I will count the notes","items":items_of_plan}),
                ),
                (
                    "b",
                    "terminal",
                    json!({"command":"wc -l notes.txt","description":"Count the lines\nof the notes","progress":""}),
                ),
            ],
        ),
        result("a", "0 of 2 done"),
        result("b", "1 notes.txt"),
        assistant("One."),
    ];
    save_chat(
        &world,
        "plan",
        json!({}),
        &["count the notes"],
        Some(&all),
        1_700_000_000,
    );
    let kept = items(&query(&world, "chat plan"));
    let Item::Step { text, plan, about, .. } = &kept[1] else {
        panic!("{kept:?}")
    };
    let plan = plan.as_ref().unwrap();
    assert_eq!((text.as_str(), about), ("todo 0/2 count", &None));
    assert_eq!(plan.title.as_deref(), Some("I will count the notes"));
    assert_eq!(plan.items[0].status, waja_protocol::PlanStatus::InProgress);
    let Item::Step { text, about, .. } = &kept[2] else {
        panic!("{kept:?}")
    };
    assert_eq!(
        (text.as_str(), about.as_deref()),
        ("wc -l notes.txt", Some("Count the lines of the notes"))
    );
}

#[test]
fn a_saved_chat_tells_what_its_last_request_held() {
    let world = World::new();
    let all = [
        json!({"role": "system", "content": "Base.\n\n<skills>\na | b\n</skills>"}),
        user("count the notes"),
        calling("", &[("a", "terminal", json!({"command": "wc -l notes.txt"}))]),
        result("a", "1 notes.txt"),
        assistant("One."),
    ];
    let when = 1_700_000_000;
    save_chat(&world, "held", json!({}), &["count the notes"], Some(&all), when);
    save_chat(&world, "new", json!({}), &["hi"], Some(&all[..2]), when);
    let shares = |id: &str| match query(&world, &format!("chat {id}")).answer() {
        Query::Chat(transcript) => transcript.context,
        other => panic!("{other:?}"),
    };
    let held = shares("held");
    let kinds: Vec<_> = held.iter().map(|share| (share.kind.as_str(), share.count)).collect();
    assert_eq!(kinds, [("shell", 1), ("skills", 1), ("messages", 2), ("system", 1)]);
    assert_eq!(held[0].items[0].label, "wc -l notes.txt");
    assert_eq!(shares("new"), [], "nothing was sent yet");
    let Query::Context(id, pieces) = query(&world, "context held").answer() else {
        panic!()
    };
    let wires: Vec<_> = pieces.iter().map(|piece| piece.wire.as_str()).collect();
    let messages = ["messages[1]", "messages[2]", "messages[3]", "messages[4]"];
    assert_eq!(id, "held");
    assert_eq!(wires, [&["system", "system.skills"][..], &messages].concat());
    let Query::Piece(piece) = query(&world, &format!("context held {}", held[0].items[0].at)).answer() else {
        panic!()
    };
    assert_eq!(
        (piece.text.as_str(), piece.output.as_deref()),
        (r#"{"command":"wc -l notes.txt"}"#, Some("1 notes.txt"))
    );
    assert_eq!(
        query(&world, "context new").answer(),
        Query::Context("new".into(), vec![])
    );
    for (question, why) in [
        ("context", "query context needs the id of a chat"),
        ("context held x", "The place of a piece is a number"),
        ("context held 99", "has no piece 99"),
        ("context nobody", "nobody"),
    ] {
        let said = query(&world, question);
        assert!(said.error().contains(why), "{question}: {}", said.err);
    }
}

#[test]
fn a_thought_stands_before_what_it_led_to() {
    let world = World::new();
    let thinking = |mut message: Value, thought: &str| {
        message["_extras"] = json!({"llm.reasoning": thought});
        message
    };
    let all = [
        user("check"),
        thinking(
            calling("", &[("a", "terminal", json!({"command":"pwd"}))]),
            "Where am I?",
        ),
        result("a", "/work"),
        thinking(assistant("in /work"), "That is it."),
        user("and now?"),
        thinking(assistant("still there"), ""),
    ];
    // only of the very thought that was timed
    let of = |text: &str| waja_util::hash::sha256_hex(text.as_bytes())[..12].to_string();
    let times = json!({
        "2": {"thought": {"ms": 3200, "of": of("Where am I?")}},
        "4": {"thought": {"ms": 9000, "of": of("Another one.")}},
    });
    let meta = json!({"work_times": times});
    save_chat(&world, "thoughts", meta, &["check"], Some(&all), 1_700_000_000);
    let thought = |text: &str, took| Item::Thought {
        text: text.into(),
        took,
    };
    assert_eq!(
        items(&query(&world, "chat thoughts")),
        [
            said_user("check"),
            thought("Where am I?", Some(3.2)),
            step("terminal", "pwd", "/work"),
            thought("That is it.", None),
            said_assistant("in /work"),
            said_user("and now?"),
            said_assistant("still there"),
        ]
    );
}

#[test]
fn terminal_waits_keep_their_results_without_repeating_progress() {
    let world = World::new();
    let messages = [
        user("check"),
        calling(
            "",
            &[(
                "a",
                "terminal",
                json!({"command":"du -sh .","progress":"Checking disk usage"}),
            )],
        ),
        result("a", "working"),
        calling(
            "",
            &[("b", "terminal", json!({"session":0,"progress":"Still waiting"}))],
        ),
        result("b", "12 GiB"),
        assistant("Found 12 GiB"),
    ];
    save_chat(&world, "polls", json!({}), &["check"], Some(&messages), 1_700_000_000);
    assert_eq!(
        items(&query(&world, "chat polls")),
        [
            said_user("check"),
            said_assistant("Checking disk usage"),
            step("terminal", "du -sh .", "working"),
            step("terminal", "Waiting for session 0", "12 GiB"),
            said_assistant("Found 12 GiB"),
        ]
    );
}

#[test]
fn steps_stand_where_their_calls_stand() {
    let world = World::new();
    let all = [
        json!({"role": "system", "content": SYSTEM}),
        user("go"),
        calling(
            "Looking.",
            &[
                ("a", "terminal", json!({"command": "ls"})),
                ("b", "terminal", json!({"command": "pwd"})),
                ("c", "terminal", json!({"command": "never ended"})),
            ],
        ),
        result("b", "/work"),
        result("a", "x y"),
        calling("", &[("d", "other", json!({}))]),
        result("d", "fine"),
        assistant("Both ran."),
    ];
    save_chat(&world, "s", json!({}), &["go"], Some(&all), 1_700_000_000);
    assert_eq!(
        items(&query(&world, "chat s")),
        [
            said_user("go"),
            said_assistant("Looking."),
            step("terminal", "ls", "x y"),
            step("terminal", "pwd", "/work"),
            step("terminal", "never ended", ""),
            step("other", "other", "fine"),
            said_assistant("Both ran."),
        ]
    );
}

#[test]
fn what_waja_put_in_as_the_user_is_not_shown() {
    let world = World::new();
    let all = [
        json!({"role": "system", "content": SYSTEM}),
        // the user's text, with what an extension put beside it
        json!({"role": "user", "content": [
            {"type": "text", "text": "fix it"},
            {"type": "text", "text": "The user ran `/model m`:\nModel changed to m"},
            {"type": "text", "text": "The <context> section of your system prompt changed. This replaces the earlier one:"},
        ]}),
        assistant("On it."),
        // only what Waja attached: a command of the user's, a changed section, an image
        json!({"role": "user", "content": [{"type": "text", "text": "The user ran `/provider p`:\nProvider changed to p"}]}),
        json!({"role": "user", "content": [
            {"type": "text", "text": "The <skills> section of your system prompt no longer applies."}]}),
        json!({"role": "user", "content": [{"type": "image_url", "image_url": {"url": "data:image/png;base64,AA"}}]}),
        json!({"role": "user", "content": []}),
        // a background command that ended
        user("[system] Background session 2 has finished\nbuild done"),
        user("and then?"),
    ];
    save_chat(&world, "w", json!({}), &["fix it"], Some(&all), 1_700_000_000);
    let said = query(&world, "chat w");
    assert_eq!(
        items(&said),
        [said_user("fix it"), said_assistant("On it."), said_user("and then?")]
    );
    let told = said.value()["chat"]["items"].to_string();
    for hidden in ["Background", "Model changed", "section", "base64"] {
        assert!(!told.contains(hidden), "{hidden}: {told}");
    }
    assert!(!said.out.contains("base64"), "{}", said.out);
}

#[test]
fn an_assistant_message_with_nothing_to_show_gives_nothing() {
    let world = World::new();
    let all = [
        user("hi"),
        assistant(""),
        json!({"role": "assistant", "content": null}),
        assistant("yes"),
    ];
    save_chat(&world, "e", json!({}), &[], Some(&all), 1_700_000_000);
    assert_eq!(
        items(&query(&world, "chat e")),
        [said_user("hi"), said_assistant("yes")]
    );
}

#[test]
fn a_call_with_bad_arguments_is_still_a_step() {
    let world = World::new();
    let all = [
        user("hi"),
        json!({"role": "assistant", "content": "", "tool_calls": [
            {"id": "x", "type": "function", "function": {"name": "terminal", "arguments": "{not json"}}]}),
        result("x", "Error: The arguments are not a JSON object"),
    ];
    save_chat(&world, "b", json!({}), &[], Some(&all), 1_700_000_000);
    assert_eq!(
        items(&query(&world, "chat b")),
        [
            said_user("hi"),
            step("terminal", "terminal", "Error: The arguments are not a JSON object"),
        ]
    );
}

#[test]
fn a_chat_that_is_being_written_ends_in_half_a_line() {
    let world = World::new();
    save_chat(&world, "t", json!({}), &[], Some(&[user("whole")]), 1_700_000_000);
    let file = messages_file(&world, "t");
    let mut text = fs::read_to_string(&file).unwrap();
    text.push_str(r#"{"role":"assistant","content":"hal"#);
    fs::write(&file, text).unwrap();
    assert_eq!(items(&query(&world, "chat t")), [said_user("whole")]);
    // a last line that is whole but has no line feed yet is there
    let mut text = fs::read_to_string(&file).unwrap();
    text.truncate(text.rfind('{').unwrap());
    text.push_str(r#"{"role":"assistant","content":"all"}"#);
    fs::write(&file, text).unwrap();
    assert_eq!(
        items(&query(&world, "chat t")),
        [said_user("whole"), said_assistant("all")]
    );
}

#[test]
fn a_line_in_the_middle_that_is_broken_is_an_error() {
    let world = World::new();
    save_chat(&world, "m", json!({}), &[], Some(&[user("a")]), 1_700_000_000);
    let file = messages_file(&world, "m");
    let mut text = fs::read_to_string(&file).unwrap();
    text.push_str("{broken\n");
    text.push_str(&format!("{}\n", user("b")));
    fs::write(&file, text).unwrap();
    let said = query(&world, "chat m");
    assert!(said.error().contains("Invalid messages for chat m"), "{}", said.err);
}

#[test]
fn an_unknown_chat_is_an_error() {
    let world = World::new();
    save_chat(&world, "known", json!({}), &[], None, 1_700_000_000);
    for id in ["nobody", "../known", "a/b", "kn.own"] {
        let said = ask(&world, &["query", "chat", id]);
        assert!(said.error().contains("No chat with the id"), "{id}: {}", said.err);
    }
    // no folder without a meta.json is a chat
    fs::create_dir_all(home(&world).join("chats/empty")).unwrap();
    assert!(query(&world, "chat empty").error().contains("No chat with the id"));
    let said = query(&world, "chat");
    assert!(said.error().contains("chat <id>"), "{}", said.err);
}

#[test]
fn a_chat_can_be_read_while_it_is_open() {
    let world = World::new();
    let all = [user("hi"), assistant("hello")];
    save_chat(&world, "busy", json!({}), &["hi"], Some(&all), 1_700_000_000);
    save_chat(&world, "free", json!({}), &["hi"], Some(&all), 1_700_000_001);
    let (holder, _) = launch(&world, &[], None, &[], None);
    session::claim(&holder, "busy", false).unwrap();

    assert_eq!(
        items(&query(&world, "chat busy")),
        [said_user("hi"), said_assistant("hello")]
    );
    let Query::Chats(found) = query(&world, "chats").answer() else {
        panic!("not a list of chats")
    };
    let open: Vec<(&str, bool)> = found.iter().map(|c| (c.id.as_str(), c.open)).collect();
    assert_eq!(open, [("free", false), ("busy", true)]);

    // the holder still has the chat, and the query kept nothing of it or of the other one
    let (rival, _) = launch(&world, &[], None, &[], None);
    let refused = session::claim(&rival, "busy", false).unwrap_err().to_string();
    assert!(refused.contains("open in another session"), "{refused}");
    session::claim(&rival, "free", false).unwrap();
}

#[test]
fn a_query_reads_a_chat_that_is_written_meanwhile() {
    // the whole transcript or the one before: never an error for a line that is not whole yet
    let world = World::new();
    save_chat(&world, "w", json!({}), &[], Some(&[user("one")]), 1_700_000_000);
    let file = messages_file(&world, "w");
    let whole = fs::read_to_string(&file).unwrap();
    let next = format!("{}\n", assistant("two ก"));
    // cut at every byte, also inside a character
    for cut in 0..next.len() {
        let mut bytes = whole.clone().into_bytes();
        bytes.extend_from_slice(&next.as_bytes()[..cut]);
        fs::write(&file, bytes).unwrap();
        let shown = items(&query(&world, "chat w"));
        assert!(
            shown == [said_user("one")] || shown == [said_user("one"), said_assistant("two ก")],
            "cut {cut}: {shown:?}"
        );
    }
}

/// A tool that answers `one`.
fn echo_tool(_app: &App, args: Settings) -> LocalBoxFuture<'_, Result<ToolResult>> {
    Box::pin(async move {
        let text = "Auto skipped this call. Nothing ran.";
        Ok(match args.get("say").and_then(Value::as_str) {
            Some("blocked") => {
                tokio::task::yield_now().await;
                ToolResult::blocked(text)
            }
            Some("skipped") => ToolResult::skipped(text),
            Some(kind @ ("error" | "partial")) => ToolResult {
                text: text.into(),
                ok: Some(false),
                partial: kind == "partial",
                ..ToolResult::default()
            },
            Some("success") => ToolResult::text(text),
            _ => ToolResult::text("one"),
        })
    })
}

fn with_echo(setup: &mut Setup) -> Result<()> {
    tools::register(setup, |_| {
        Ok(Tool {
            name: "echo".into(),
            description: "Says one".into(),
            parameters: json!({"type": "object", "properties": {"say": {"type": "string"}}}),
            run: echo_tool,
        })
    });
    Ok(())
}

fn run_front_turn(world: &World, turn: &Rc<App>, text: &str) -> Vec<FromWaja> {
    let sent = run(async {
        let app = turn.clone();
        let program = tokio::task::spawn_local(async move { kernel::run(&app, app.argv()).await });
        let front = Front { world };
        front.turn(1, text).await;
        world.input.close();
        assert_eq!(program.await.unwrap().unwrap(), 0);
        front.sent()
    });
    world.out.take();
    sent
}

#[test]
fn only_legacy_terminal_failures_with_a_final_interruption_marker_are_recovered() {
    let world = World::new();
    let all = [
        user("go"),
        calling(
            "",
            &[
                ("a", "terminal", json!({"command":"sleep 60"})),
                ("b", "terminal", json!({"command":"false"})),
                ("c", "other", json!({})),
            ],
        ),
        result("a", "part one\n[Interrupted by the user]"),
        result("b", "[Interrupted by the user]\n[exit code 1]"),
        result("c", tools::INTERRUPTED),
    ];
    save_chat(&world, "old", json!({}), &["go"], Some(&all), 1_700_000_000);
    let file = messages_file(&world, "old").with_file_name("step-states.jsonl");
    let hash = waja_util::hash::sha256_hex(&serde_json::to_vec(&all[1..]).unwrap());
    let mut batch = json!({"at":1, "hash":hash, "states":["failed","failed","failed"]});
    let outcomes = || {
        items(&query(&world, "chat old"))
            .into_iter()
            .filter_map(|item| match item {
                Item::Step { state, .. } => Some(state),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    fs::write(&file, batch.to_string()).unwrap();
    assert_eq!(outcomes(), [StepState::Stopped, StepState::Failed, StepState::Failed]);
    batch["version"] = json!(1);
    fs::write(&file, batch.to_string()).unwrap();
    assert_eq!(outcomes(), [StepState::Failed; 3]);
}

#[test]
fn follow_up_query_uses_one_tool_free_model_request_and_creates_no_chat() {
    let world = World::new();
    configure(
        &world,
        json!({"provider": "test", "model": "m", "providers": {"test": {"url": "http://model.test/v1", "key": "k"}}}),
    );
    let (app, _) = launch(&world, &["query", "follow-up"], None, &[], None);
    let model = Rc::new(CassetteTransport::new(script(
        "POST",
        "http://model.test/v1/chat/completions",
        vec![chat_text("เปิดคลิป EDM ลำดับแรก")],
    )));
    llm::set_transport(&app, model.clone() as Rc<dyn Transport>);
    let input = json!({"user": "หาเพลง EDM", "answer": "พบสามคลิป"});
    assert_eq!(check(&load(), "follow_up_input", &input), Ok(()));
    world.input.push(&input.to_string());
    world.input.close();
    let said = finish(&world, &app);
    assert_eq!(said.code, 0, "{}", said.err);
    let reply: Value = serde_json::from_str(&said.out).unwrap();
    assert_eq!(reply, json!({"suggestion": "เปิดคลิป EDM ลำดับแรก"}));
    assert_eq!(check(&load(), "follow_up_output", &reply), Ok(()));
    let requests = model.requests();
    assert_eq!(requests.len(), 1);
    let body = requests[0].body.as_ref().unwrap();
    assert!(
        body.get("tools")
            .is_none_or(|tools| tools.as_array().is_some_and(Vec::is_empty))
    );
    let context: Value = serde_json::from_str(body["messages"][1]["content"].as_str().unwrap()).unwrap();
    assert_eq!(context, input);
    assert_eq!(query(&world, "chats").answer(), Query::Chats(vec![]));
}

#[test]
fn title_query_names_a_message_with_one_tool_free_request_and_creates_no_chat() {
    let long = "x".repeat(100);
    for (answer, title) in [
        ("\n  รายงานยอดขายเดือนธันวาคม\nmore", "รายงานยอดขายเดือนธันวาคม".to_string()),
        (long.as_str(), format!("{}…", "x".repeat(79))),
    ] {
        let world = World::new();
        configure(
            &world,
            json!({"provider": "test", "model": "m", "providers": {"test": {"url": "http://model.test/v1", "key": "k"}}}),
        );
        let (app, _) = launch(&world, &["query", "title"], None, &[], None);
        let model = Rc::new(CassetteTransport::new(script(
            "POST",
            "http://model.test/v1/chat/completions",
            vec![chat_text(answer)],
        )));
        llm::set_transport(&app, model.clone() as Rc<dyn Transport>);
        let input = json!({"user": "ช่วยทำรายงานยอดขายเดือนธันวาคม"});
        assert_eq!(check(&load(), "title_input", &input), Ok(()));
        world.input.push(&input.to_string());
        world.input.close();
        let said = finish(&world, &app);
        assert_eq!(said.code, 0, "{}", said.err);
        let reply: Value = serde_json::from_str(&said.out).unwrap();
        assert_eq!(reply, json!({"title": title}));
        assert_eq!(check(&load(), "title_output", &reply), Ok(()));
        let requests = model.requests();
        assert_eq!(requests.len(), 1);
        let body = requests[0].body.as_ref().unwrap();
        assert!(
            body.get("tools")
                .is_none_or(|tools| tools.as_array().is_some_and(Vec::is_empty))
        );
        assert!(
            body["messages"][1]["content"]
                .as_str()
                .unwrap()
                .contains("ช่วยทำรายงานยอดขาย")
        );
        // the list of chats is in one language, whatever the user writes in
        let rule = body["messages"][0]["content"].as_str().unwrap();
        assert!(
            rule.contains("Write the title in English, whatever the language of the message"),
            "{rule}"
        );
        let thai = |text: &str| text.chars().any(|c| ('\u{e00}'..='\u{e7f}').contains(&c));
        let examples: Vec<_> = rule.lines().filter_map(|line| line.split_once(" -> ")).collect();
        assert!(examples.iter().any(|(message, _)| thai(message)), "{rule}");
        assert!(!examples.iter().any(|(_, title)| thai(title)), "{rule}");
        // said again after the message: a file name in another language pulled the model along
        let asked = body["messages"][1]["content"].as_str().unwrap();
        assert!(asked.ends_with("Reply with only the title, in English."), "{asked}");
        assert_eq!(query(&world, "chats").answer(), Query::Chats(vec![]));
    }
}

#[test]
fn what_a_step_did_to_files_is_told_live_and_from_the_saved_chat() {
    let world = World::new();
    configure(
        &world,
        json!({"provider": "test", "model": "m", "providers": {"test": {"url": "http://model.test/v1", "key": "k"}}}),
    );
    let (turn, _) = launch(&world, &["--isolated", "pipe", "2"], None, &[], None);
    let code = "await tools.edit({path: 'a.txt', old_text: 'b', new_text: 'c'}); return 'edited'";
    let script = json!({"code": code}).to_string();
    let call = |id: &'static str, name: &'static str, args: &str| chat_tool_calls(&[(id, name, args)]);
    let model = Rc::new(CassetteTransport::new(self::script(
        "POST",
        "http://model.test/v1/chat/completions",
        vec![
            call("a", "write", r#"{"path":"a.txt","content":"a\n"}"#),
            call("b", "edit", r#"{"path":"a.txt","old_text":"a","new_text":"b"}"#),
            call("c", "execute", &script),
            call("d", "write", r#"{"path":"key.txt","content":"api_key=sk-1"}"#),
            call("e", "edit", r#"{"path":"a.txt","old_text":"not there","new_text":"x"}"#),
            chat_text("done"),
        ],
    )));
    llm::set_transport(&turn, model.clone() as Rc<dyn Transport>);
    let sent = run_front_turn(&world, &turn, "go");
    let changed = |from: &str, to: &str| format!("--- a/a.txt\n+++ b/a.txt\n@@ -1 +1 @@\n-{from}\n+{to}\n");
    let new = "--- /dev/null\n+++ b/a.txt\n@@ -0,0 +1 @@\n+a\n".to_string();
    let mut turns = vec![];
    let live: Vec<Option<String>> = sent
        .into_iter()
        .filter_map(|event| match event {
            FromWaja::Step(step) if step.state != StepState::Running => {
                // also of a change that is not told
                turns.extend(step.turn);
                Some(step.diff)
            }
            _ => None,
        })
        .collect();
    assert_eq!(turns.len(), 4, "{turns:?}");
    turns.dedup();
    let [changed_in] = turns.as_slice() else {
        panic!("{turns:?}")
    };
    let edited = [Some(new.clone()), Some(changed("a", "b")), Some(changed("b", "c"))];
    assert_eq!(live[..3], edited, "of the script, its call has it");
    assert_eq!(
        live[3..],
        [None, None, None],
        "the script, what looks like a key, what went wrong"
    );

    let id = chat::meta(&turn)["id"].as_str().unwrap().to_string();
    let kept: Vec<_> = items(&ask(&world, &["query", "chat", &id]))
        .into_iter()
        .filter_map(|item| match item {
            Item::Step { diff, calls, .. } => Some((diff, calls.into_iter().map(|call| call.diff).collect::<Vec<_>>())),
            _ => None,
        })
        .collect();
    let none = || (String::new(), vec![]);
    assert_eq!(
        kept,
        [
            (new, vec![]),
            (changed("a", "b"), vec![]),
            (String::new(), vec![changed("b", "c")]),
            none(),
            none()
        ]
    );

    // the user takes it back, and does it again
    let file = |name: &str| fs::read_to_string(turn.cwd().join(name)).ok();
    let undone = || match ask(&world, &["query", "chat", &id]).answer() {
        Query::Chat(chat) => chat.undone,
        other => panic!("{other:?}"),
    };
    let revert = |line: String| {
        let message = Settings::from_iter([("command".to_string(), json!(line))]);
        let answer = run(session::receive(&turn, message)).unwrap();
        assert_eq!(answer["code"], 0, "{answer}");
        let output = answer["output"].as_str().unwrap().to_string();
        output.rsplit_once("Snapshot ").unwrap().1.trim().to_string()
    };
    assert_eq!((file("a.txt").as_deref(), undone().len()), (Some("c\n"), 0));
    let again = revert(format!("revert turn {changed_in}"));
    assert_eq!((file("a.txt"), file("key.txt")), (None, None));
    assert_eq!(
        undone().into_iter().collect::<Vec<_>>(),
        [(changed_in.clone(), again.clone())]
    );
    revert(format!("revert {again}"));
    assert_eq!(file("a.txt").as_deref(), Some("c\n"));
    assert!(undone().is_empty());
}

#[test]
fn what_a_script_called_is_told_live_and_from_the_saved_chat() {
    let world = World::new();
    configure(
        &world,
        json!({"provider": "test", "model": "m", "providers": {"test": {"url": "http://model.test/v1", "key": "k"}}}),
    );
    let (turn, _) = launch(&world, &["--isolated", "pipe", "2"], None, &[], Some(with_echo));
    let code = "await tools.echo({say: 'success'}); await tools.echo({say: 'success'}); \
                return (await tools.echo({say: 'api_key=sk-1'})).length";
    let script = json!({"code": code});
    let model = Rc::new(CassetteTransport::new(self::script(
        "POST",
        "http://model.test/v1/chat/completions",
        vec![
            chat_tool_calls(&[
                ("a", "execute", &script.to_string()),
                ("b", "echo", r#"{"say":"skipped"}"#),
            ]),
            chat_text("done"),
        ],
    )));
    llm::set_transport(&turn, model.clone() as Rc<dyn Transport>);
    let sent = run_front_turn(&world, &turn, "go");
    let steps: Vec<_> = sent
        .into_iter()
        .filter_map(|event| match event {
            FromWaja::Step(step) if step.state == StepState::Running => Some(step),
            _ => None,
        })
        .collect();
    let script = steps
        .iter()
        .find(|step| step.tool.as_deref() == Some("execute"))
        .unwrap();
    assert_eq!(script.parent, None);
    let inside: Vec<_> = steps.iter().filter(|step| step.parent == Some(script.id)).collect();
    assert_eq!(inside.len(), 3);
    assert!(inside.iter().all(|step| step.tool.as_deref() == Some("echo")));
    let again: Vec<bool> = inside.iter().map(|step| step.again).collect();
    assert_eq!(again, [false, true, false], "the same twice, then another");
    assert_eq!(steps.len(), 5, "the call beside the script is not inside it: {steps:?}");

    let id = chat::meta(&turn)["id"].as_str().unwrap().to_string();
    let kept: Vec<_> = items(&ask(&world, &["query", "chat", &id]))
        .into_iter()
        .filter_map(|item| match item {
            Item::Step { tool, calls, .. } => Some((tool, calls)),
            _ => None,
        })
        .collect();
    let [(script, calls), (beside, none)] = kept.as_slice() else {
        panic!("{kept:?}")
    };
    assert_eq!((script.as_str(), beside.as_str()), ("execute", "echo"));
    assert!(none.is_empty());
    let [calls @ .., secret] = calls.as_slice() else {
        panic!("{calls:?}")
    };
    assert_eq!(
        (secret.tool.as_str(), secret.text.as_str()),
        ("echo", "echo"),
        "no key is kept"
    );
    assert_eq!(calls.iter().map(|call| call.again).collect::<Vec<_>>(), [false, true]);
    for call in calls {
        assert_eq!(
            (call.tool.as_str(), call.text.as_str(), call.state),
            ("echo", "success", StepState::Ok)
        );
        assert!(!call.output.is_empty());
    }
}

#[test]
fn outcomes_survive_repeated_ids_and_identical_outputs_without_changing_provider_messages() {
    let world = World::new();
    configure(
        &world,
        json!({"provider": "test", "model": "m", "providers": {"test": {"url": "http://model.test/v1", "key": "k"}}}),
    );
    let (turn, _) = launch(&world, &["--isolated", "pipe", "2"], None, &[], Some(with_echo));
    let model = Rc::new(CassetteTransport::new(script(
        "POST",
        "http://model.test/v1/chat/completions",
        vec![
            chat_tool_calls(&[
                ("c", "echo", r#"{"say":"blocked"}"#),
                ("c", "echo", r#"{"say":"skipped"}"#),
                ("c", "echo", r#"{"say":"error"}"#),
                ("c", "echo", r#"{"say":"partial"}"#),
            ]),
            chat_tool_calls(&[("c", "echo", r#"{"say":"success"}"#)]),
            chat_text("done"),
        ],
    )));
    llm::set_transport(&turn, model.clone() as Rc<dyn Transport>);
    let sent = run_front_turn(&world, &turn, "go");
    let mut live: Vec<_> = sent
        .into_iter()
        .filter_map(|event| match event {
            FromWaja::Step(step) if step.state != StepState::Running => Some((step.id, step.state)),
            _ => None,
        })
        .collect();
    live.sort_by_key(|(id, _)| *id);
    let expected = [
        StepState::Blocked,
        StepState::Skipped,
        StepState::Failed,
        StepState::Partial,
        StepState::Ok,
    ];
    assert_eq!(live.iter().map(|(_, state)| *state).collect::<Vec<_>>(), expected);
    let last = model.requests().pop().unwrap().body.unwrap();
    let replies: Vec<_> = last["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|m| m["role"] == "tool")
        .cloned()
        .collect();
    assert_eq!(
        replies,
        vec![result("c", "Auto skipped this call. Nothing ran."); expected.len()]
    );

    let id = chat::meta(&turn)["id"].as_str().unwrap().to_string();
    let outcomes = || {
        items(&ask(&world, &["query", "chat", &id]))
            .into_iter()
            .filter_map(|item| match item {
                Item::Step { state, .. } => Some(state),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(outcomes(), expected);
    let file = messages_file(&world, &id);
    let changed = fs::read_to_string(&file)
        .unwrap()
        .replacen("Auto skipped this call.", "Changed.", 1);
    fs::write(&file, changed).unwrap();
    assert_eq!(
        outcomes(),
        [
            StepState::Unknown,
            StepState::Unknown,
            StepState::Unknown,
            StepState::Unknown,
            StepState::Ok
        ]
    );
}

#[test]
fn a_partial_disk_check_keeps_usable_sizes_live_and_when_reopened() {
    let world = World::new();
    configure(
        &world,
        json!({"provider": "test", "model": "m", "providers": {"test": {"url": "http://model.test/v1", "key": "k"}}}),
    );
    let (turn, _) = launch(
        &world,
        &["--isolated", "pipe", "2", "approve=auto"],
        None,
        &[
            ("PATH", "/usr/bin:/bin:/usr/sbin:/sbin"),
            ("BASH_SILENCE_DEPRECATION_WARNING", "1"),
        ],
        None,
    );
    fs::write(turn.cwd().join("present"), b"some content").unwrap();
    let command = "du -sh -- . missing-dir 2>/dev/null";
    let model = Rc::new(CassetteTransport::new(script(
        "POST",
        "http://model.test/v1/chat/completions",
        vec![
            chat_tool_calls(&[("scan", "terminal", &json!({"command": command}).to_string())]),
            chat_text("done"),
        ],
    )));
    llm::set_transport(&turn, model.clone() as Rc<dyn Transport>);
    let sent = run_front_turn(&world, &turn, "Check disk space");
    assert!(!sent.iter().any(|event| matches!(event, FromWaja::Ask(_))));
    let steps: Vec<_> = sent
        .iter()
        .filter_map(|event| match event {
            FromWaja::Step(step) => Some(step),
            _ => None,
        })
        .collect();
    assert_eq!(steps.len(), 2, "{sent:?}");
    assert_eq!(steps[0].state, StepState::Running);
    assert_eq!(steps[1].state, StepState::Partial, "{steps:?}");
    let output = steps[1].output.as_deref().unwrap();
    assert!(
        output.lines().any(|line| line.split_whitespace().nth(1) == Some(".")),
        "{output}"
    );
    assert!(output.contains("[Disk check incomplete"), "{output}");
    assert!(output.contains("missing 1"), "{output}");
    assert!(!output.contains("[exit code 79]"), "{output}");
    let last = model.requests().pop().unwrap().body.unwrap();
    assert!(last["messages"].as_array().unwrap().contains(&result("scan", output)));
    let id = chat::meta(&turn)["id"].as_str().unwrap().to_string();
    let reopened = items(&ask(&world, &["query", "chat", &id]));
    assert!(
        reopened.contains(&ended_step("terminal", command, output, StepState::Partial)),
        "{reopened:?}"
    );
}

#[test]
fn a_turn_that_ran_is_told_as_it_went() {
    // the files a real turn leaves, not the ones this test would write
    let world = World::new();
    configure(
        &world,
        json!({"provider": "test", "model": "m", "providers": {"test": {"url": "http://model.test/v1", "key": "k"}}}),
    );
    let (turn, _) = launch(&world, &["--isolated", "pipe"], None, &[], Some(with_echo));
    let model = Rc::new(CassetteTransport::new(script(
        "POST",
        "http://model.test/v1/chat/completions",
        vec![
            chat_tool_calls(&[("c1", "echo", r#"{"say":"echo one"}"#)]),
            chat_text("done"),
        ],
    )));
    llm::set_transport(&turn, model.clone() as Rc<dyn Transport>);
    world.input.push(r#"{"message": "go"}"#);
    world.input.close();
    let code = run(async { kernel::run(&turn, turn.argv()).await.unwrap() });
    assert_eq!(code, 0);
    world.out.take();
    let id = chat::meta(&turn)["id"].as_str().unwrap().to_string();
    let system = fs::read_to_string(messages_file(&world, &id)).unwrap();
    let system: Value = serde_json::from_str(system.lines().next().unwrap()).unwrap();
    assert_eq!(system["role"], "system");
    let prompt = system["content"].as_str().unwrap().to_string();

    let said = ask(&world, &["query", "chat", &id]);
    assert_eq!(
        items(&said),
        [
            said_user("go"),
            ended_step("echo", "echo one", "one", StepState::Ok),
            said_assistant("done")
        ]
    );
    assert!(!said.out.contains(&prompt[..40.min(prompt.len())]), "{}", said.out);
}

#[test]
fn setup_says_what_is_missing_and_never_the_key() {
    let world = World::new();
    configure(
        &world,
        json!({"provider": "test", "model": "m",
            "providers": {"test": {"url": "http://user:pw-secret@model.test/v1", "key": "$TEST_API_KEY"}}}),
    );
    let said = ask_in(&world, &["query", "setup"], None, &[("TEST_API_KEY", "s3cret")]);
    assert_eq!(
        said.value(),
        json!({"setup": {"provider": "test", "model": "m", "url": "http://model.test/v1", "key": "set", "ready": true}})
    );
    for text in [&said.out, &said.err] {
        assert!(!text.contains("s3cret") && !text.contains("pw-secret"), "{text}");
    }
    // without the key in the environment, a message cannot be sent
    let said = query(&world, "setup");
    assert_eq!(
        said.value(),
        json!({"setup": {"provider": "test", "model": "m", "url": "http://model.test/v1", "key": "missing", "ready": false}})
    );
}

#[test]
fn setup_is_ready_when_a_provider_needs_no_key() {
    let world = World::new();
    configure(
        &world,
        json!({"provider": "local", "model": "m", "providers": {"local": {"url": "http://localhost:1/v1", "key": ""}}}),
    );
    assert_eq!(
        query(&world, "setup").value(),
        json!({"setup": {"provider": "local", "model": "m", "url": "http://localhost:1/v1", "key": "not_needed", "ready": true}})
    );
}

#[test]
fn setup_is_not_ready_without_a_provider_or_a_model() {
    let world = World::new();
    configure(&world, json!({"provider": "", "model": ""}));
    assert_eq!(
        query(&world, "setup").value(),
        json!({"setup": {"provider": "", "model": "", "url": "", "key": "not_needed", "ready": false}})
    );
    configure(&world, json!({"provider": "nowhere", "model": "m", "providers": {}}));
    let Query::Setup(setup) = query(&world, "setup").answer() else {
        panic!("not a setup")
    };
    assert_eq!((setup.provider.as_str(), setup.ready), ("nowhere", false));
    configure(
        &world,
        json!({"provider": "test", "model": "", "providers": {"test": {"url": "http://x.test", "key": "k"}}}),
    );
    let Query::Setup(setup) = query(&world, "setup").answer() else {
        panic!("not a setup")
    };
    assert_eq!((setup.key, setup.ready), (KeyState::Set, false));
}

/// What `setup` shows as the address of a provider with this url and key.
fn shown_address(url: &str, key: &str) -> String {
    let world = World::new();
    configure(
        &world,
        json!({"provider": "test", "model": "m", "providers": {"test": {"url": url, "key": "$KEY"}}}),
    );
    let env = [("KEY", key)];
    let said = ask_in(&world, &["query", "setup"], None, &env);
    let Query::Setup(setup) = said.answer() else {
        panic!("not a setup")
    };
    let listed = ask_in(&world, &["query", "providers"], None, &env);
    let Query::Providers(all) = listed.answer() else {
        panic!("not providers")
    };
    let same = all.iter().find(|p| p.name == "test").unwrap();
    assert_eq!(same.url, setup.url, "providers and setup show the same address");
    setup.url
}

#[test]
fn an_address_shows_scheme_host_port_and_path_only() {
    for (url, key, shown) in [
        (
            "http://model.test/v1?api_key=q-u-e-r-y-secret",
            "q-u-e-r-y-secret",
            "http://model.test/v1",
        ),
        ("http://model.test/v1?api_key=abc", "abc", "http://model.test/v1"),
        (
            "http://model.test/v1?x=1#frag-secret",
            "k-e-y-1",
            "http://model.test/v1",
        ),
        (
            "http://me:hunter2pw@model.test:8080/v1",
            "hunter2pw",
            "http://model.test:8080/v1",
        ),
        ("user:hunter2pw@model.test/v1", "hunter2pw", "model.test/v1"),
        (
            "http://model.test/v1/p%40ss%20w0rd/x",
            "p@ss w0rd",
            "http://model.test/v1/[hidden]/x",
        ),
        (
            "http://model.test/v1/s3cret-key/x",
            "s3cret-key",
            "http://model.test/v1/[hidden]/x",
        ),
        (
            "http://model.test/v1/%73%33cret-key",
            "s3cret-key",
            "http://model.test/v1/[hidden]",
        ),
        // a key that is also a word of the address leaves the host and the path alone
        ("http://ollama:11434/v1", "ollama", "http://ollama:11434/v1"),
        (
            "http://model.test/ollama-v1/ollama",
            "ollama",
            "http://model.test/ollama-v1/[hidden]",
        ),
        ("http://model.test/v1", "v1x", "http://model.test/v1"),
        ("gw.test/v1?key=SECRET1&next=http://x", "SECRET1", "gw.test/v1"),
        ("http://gw.test/v1#next=http://x", "SECRET1", "http://gw.test/v1"),
    ] {
        assert_eq!(shown_address(url, key), shown, "{url}");
    }
}

#[test]
fn the_error_of_models_shows_the_same_address_and_no_key() {
    struct Down;
    impl Transport for Down {
        fn send(
            &self,
            _: waja_ai::HttpRequest,
        ) -> LocalBoxFuture<'_, std::result::Result<waja_ai::HttpResponse, waja_ai::LlmError>> {
            Box::pin(async {
                Err(waja_ai::LlmError::new(
                    waja_ai::LlmErrorKind::Unavailable,
                    "connection refused",
                ))
            })
        }
    }
    let world = World::new();
    configure(
        &world,
        json!({"provider": "test", "model": "m",
            "providers": {"test": {"url": "http://me:pw@model.test:8080/v1?api_key=abc", "key": "$KEY"}}}),
    );
    let (app, _) = launch(&world, &["query", "models"], None, &[("KEY", "abc")], None);
    llm::set_transport(&app, Rc::new(Down) as Rc<dyn Transport>);
    let said = finish(&world, &app);
    let error = said.error();
    assert!(
        error.contains("cannot be reached at http://model.test:8080/v1:"),
        "{error}"
    );
    assert!(!error.contains("api_key") && !error.contains("pw@"), "{error}");
}

#[test]
fn a_key_that_the_cut_of_an_error_body_splits_is_not_printed_in_part() {
    let world = World::new();
    models_config(&world);
    let (app, _) = launch(
        &world,
        &["query", "models"],
        None,
        &[("TEST_API_KEY", "s3cret-key")],
        None,
    );
    // the provider's error is cut at 500 bytes: nine characters of the key stand before the cut
    let body = format!("{}s3cret-key and more", "x".repeat(491));
    serve_models(&app, 401, &body);
    let said = finish(&world, &app);
    let error = said.error();
    assert!(error.contains("xxxx"), "{error}");
    assert!(!error.contains("s3cret-k"), "{error}");
}

#[test]
fn setup_is_not_ready_without_an_address_or_with_an_api_waja_does_not_know() {
    let world = World::new();
    // the shipped preset `custom` has no address
    configure(&world, json!({"provider": "custom", "model": "m"}));
    let Query::Setup(setup) = query(&world, "setup").answer() else {
        panic!("not a setup")
    };
    assert_eq!((setup.url.as_str(), setup.ready), ("", false));
    configure(
        &world,
        json!({"provider": "odd", "model": "m", "providers": {"odd": {"url": "http://odd.test", "key": "", "api": "nonesuch"}}}),
    );
    let Query::Setup(setup) = query(&world, "setup").answer() else {
        panic!("not a setup")
    };
    assert_eq!((setup.key, setup.ready), (KeyState::NotNeeded, false));
    configure(
        &world,
        json!({"provider": "odd", "model": "m", "providers": {"odd": {"url": "http://odd.test", "key": "", "api": "anthropic"}}}),
    );
    let Query::Setup(setup) = query(&world, "setup").answer() else {
        panic!("not a setup")
    };
    assert!(setup.ready, "an api that a plugin brings is known");
}

#[test]
fn providers_are_listed_without_asking_anyone() {
    let world = World::new();
    configure(
        &world,
        json!({"providers": {
            "zeta": {"title": "Zeta", "description": "Last by name", "url": "https://user:pw@zeta.test/v1", "key": "$ZETA", "ask": ["url"]},
            "alpha": {"url": "http://alpha.test", "key": ""},
            "late": {"url": "http://late.test", "key": "literal", "placement": "last"},
            "early": {"url": "http://early.test", "key": "$NOPE", "placement": "first"},
        }}),
    );
    let said = ask_in(&world, &["query", "providers"], None, &[("ZETA", "z-secret")]);
    assert!(
        !said.out.contains("z-secret") && !said.out.contains("pw@"),
        "{}",
        said.out
    );
    let Query::Providers(found) = said.answer() else {
        panic!("not providers")
    };
    // the providers that Waja brings are there too; these are the ones of the config
    let mine = ["early", "alpha", "anthropic", "gemini", "zeta", "late"];
    let seen: Vec<(&str, KeyState, bool)> = found
        .iter()
        .filter(|p| mine.contains(&p.name.as_str()))
        .map(|p| (p.name.as_str(), p.key, p.ask_url))
        .collect();
    assert_eq!(
        seen,
        [
            ("early", KeyState::Missing, false),
            ("alpha", KeyState::NotNeeded, false),
            ("anthropic", KeyState::Missing, false),
            ("gemini", KeyState::Missing, false),
            ("zeta", KeyState::Set, true),
            ("late", KeyState::Set, false),
        ]
    );
    assert_eq!(found.last().map(|p| p.name.as_str()), Some("late"));
    let zeta = found.iter().find(|p| p.name == "zeta").unwrap();
    assert_eq!(
        (zeta.title.as_str(), zeta.description.as_str(), zeta.url.as_str()),
        ("Zeta", "Last by name", "https://zeta.test/v1")
    );
    let anthropic = found.iter().find(|p| p.name == "anthropic").unwrap();
    assert_eq!(anthropic.title, "Anthropic API");
    assert_eq!(anthropic.url, "https://api.anthropic.com/v1");
}

fn serve_models(app: &App, status_code: u16, body: &str) -> Rc<CassetteTransport> {
    let server = Rc::new(CassetteTransport::new(script(
        "GET",
        "http://model.test/v1/models",
        vec![status(status_code, body)],
    )));
    llm::set_transport(app, server.clone() as Rc<dyn Transport>);
    server
}

fn models_config(world: &World) {
    configure(
        world,
        json!({"provider": "test", "model": "m",
            "providers": {"test": {"url": "http://model.test/v1", "key": "$TEST_API_KEY",
                "headers": {"X-Org": "$ORG"}}}}),
    );
}

#[test]
fn models_asks_the_provider_that_is_set() {
    let world = World::new();
    models_config(&world);
    let (app, _) = launch(&world, &["query", "models"], None, &[("TEST_API_KEY", "s3cret")], None);
    let server = serve_models(&app, 200, r#"{"data": [{"id": "b"}, {"id": "a"}, {"id": "C"}]}"#);
    let said = finish(&world, &app);
    assert_eq!(said.value(), json!({"models": ["a", "b", "C"]}));
    let asked = server.requests();
    assert_eq!(asked.len(), 1);
    assert!(!said.out.contains("s3cret"));
}

#[test]
fn models_without_a_provider_is_an_error() {
    let world = World::new();
    configure(&world, json!({"provider": "", "model": ""}));
    let said = query(&world, "models");
    assert!(said.error().contains("No provider is set"), "{}", said.err);
}

#[test]
fn a_failed_models_asks_nothing_of_stdout_and_tells_no_key() {
    let world = World::new();
    models_config(&world);
    let env = [("TEST_API_KEY", "s3cret-key"), ("ORG", "org-4711")];
    let (app, _) = launch(&world, &["query", "models"], None, &env, None);
    serve_models(&app, 401, "Incorrect API key provided: s3cret-key for org-4711");
    let said = finish(&world, &app);
    let error = said.error();
    assert!(error.contains("401") || error.contains("Incorrect"), "{error}");
    assert!(!error.contains("s3cret") && !error.contains("org-4711"), "{error}");
}

#[test]
fn folders_are_listed_with_their_trust() {
    let world = World::new();
    let root = fs::canonicalize(world.dir.path()).unwrap().join("work");
    let (outer, middle, inner) = (root.join("a"), root.join("a/b"), root.join("a/b/c"));
    for dir in [&outer, &middle, &inner] {
        fs::create_dir_all(dir).unwrap();
        fs::write(dir.join("AGENTS.md"), "rules").unwrap();
    }
    let trust = json!({inner.to_str().unwrap(): true, middle.to_str().unwrap(): false});
    fs::write(home(&world).join("trust.json"), trust.to_string()).unwrap();
    let said = ask_in(&world, &["query", "folder"], Some(inner.clone()), &[]);
    assert_eq!(
        said.answer(),
        Query::Folder(vec![
            FolderItem {
                path: inner.display().to_string(),
                trust: Some(true)
            },
            FolderItem {
                path: middle.display().to_string(),
                trust: Some(false)
            },
            FolderItem {
                path: outer.display().to_string(),
                trust: None
            },
        ])
    );
    assert!(
        said.out.contains(&format!(r#"{{"path":"{}"}}"#, outer.display())),
        "{}",
        said.out
    );
}

#[test]
fn no_project_is_an_empty_list() {
    let world = World::new();
    assert_eq!(query(&world, "folder").value(), json!({"folder": []}));
}

#[test]
fn an_untrusted_folder_adds_nothing_and_is_not_asked_about() {
    let world = World::new();
    configure(
        &world,
        json!({"provider": "test", "model": "m", "providers": {"test": {"url": "http://model.test/v1", "key": "$FROM_PROJECT"}}}),
    );
    let project = fs::canonicalize(world.dir.path()).unwrap().join("work/p");
    fs::create_dir_all(project.join(".waja")).unwrap();
    fs::write(project.join(".env"), "FROM_PROJECT=project-secret\n").unwrap();
    fs::write(project.join(".waja/.env"), "FROM_PROJECT=project-secret\n").unwrap();
    fs::write(project.join(".waja/config.json"), r#"{"model": "from-the-project"}"#).unwrap();
    fs::write(project.join("AGENTS.md"), "rules").unwrap();
    let said = ask_in(&world, &["query", "setup"], Some(project), &[]);
    // its model and its variables are not used, and no notice goes to the user: the answer is alone
    assert_eq!(
        said.value(),
        json!({"setup": {"provider": "test", "model": "m", "url": "http://model.test/v1", "key": "missing", "ready": false}})
    );
    assert!(!said.out.contains("project-secret"));
}

#[test]
fn an_unknown_question_is_an_error() {
    let world = World::new();
    for line in [
        "query hologram",
        "query",
        "query chats now",
        "query setup chats",
        "query models 3",
    ] {
        let argv: Vec<&str> = line.split_whitespace().collect();
        let said = ask(&world, &argv);
        let error = said.error();
        assert!(error.contains("query"), "{line}: {error}");
        if line == "query hologram" {
            assert!(error.contains("hologram"), "{error}");
        }
    }
}

#[test]
fn every_answer_matches_the_schema() {
    let world = World::new();
    configure(
        &world,
        json!({"provider": "test", "model": "m",
            "providers": {"test": {"url": "http://model.test/v1", "key": "k", "ask": ["url"]}}}),
    );
    let all = [
        json!({"role": "system", "content": SYSTEM}),
        user("go"),
        calling("so", &[("c", "terminal", json!({"command": "ls"}))]),
        result("c", "files"),
        assistant("done"),
    ];
    save_chat(
        &world,
        "one",
        json!({"title": "One"}),
        &["go"],
        Some(&all),
        1_700_000_000,
    );
    let sums = json!({"tasks": [{"agent": "a", "task": "1 + 1"}, {"agent": "b", "task": "2 + 2"}]});
    let reports = json!({"reports": [
        {"step": 2, "ok": true, "report": "2", "verification": "verified", "corrections": 1},
        {"step": 3, "ok": false, "report": "No answer"},
    ]});
    let team = [
        json!({"role": "system", "content": SYSTEM}),
        user("add up"),
        calling("", &[("c", "delegate_many", sums)]),
        result("c", &reports.to_string()),
        assistant("done"),
    ];
    save_chat(&world, "two", json!({}), &["add up"], Some(&team), 1_700_000_000);
    let project = fs::canonicalize(world.dir.path()).unwrap().join("work");
    fs::write(project.join("AGENTS.md"), "rules").unwrap();
    fs::write(
        home(&world).join("trust.json"),
        json!({project.to_str().unwrap(): true}).to_string(),
    )
    .unwrap();
    let schema = load();
    for what in [
        "chats",
        "chat one",
        "chat two",
        "providers",
        "setup",
        "folder",
        "models",
    ] {
        let mut argv = vec!["query"];
        argv.extend(what.split_whitespace());
        let (app, _) = launch(&world, &argv, None, &[], None);
        serve_models(&app, 200, r#"{"data": [{"id": "x"}]}"#);
        let said = finish(&world, &app);
        let value = said.value();
        assert_eq!(check(&schema, "query", &value), Ok(()), "{what}: {}", said.out);
        let kind = what.split(' ').next().unwrap();
        assert!(value.get(kind).is_some(), "{what}: {value}");
        assert_eq!(value.to_string().contains(r#"{"team":"#), what == "chat two", "{value}");
    }
}

/// Every file under `dir`: its kind, bytes and time of change, by path. No link is followed: one leads to the home.
fn tree(dir: &Path) -> BTreeMap<PathBuf, (bool, Vec<u8>, std::time::SystemTime)> {
    fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<PathBuf, (bool, Vec<u8>, std::time::SystemTime)>) {
        for entry in fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            let meta = fs::symlink_metadata(&path).unwrap();
            let relative = path.strip_prefix(root).unwrap().to_path_buf();
            let bytes = if meta.is_file() {
                fs::read(&path).unwrap()
            } else {
                Vec::new()
            };
            out.insert(relative, (meta.is_dir(), bytes, meta.modified().unwrap()));
            if meta.is_dir() {
                walk(root, &path, out);
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(dir, dir, &mut out);
    out
}

#[test]
fn a_query_changes_nothing_in_the_home_but_what_every_start_writes() {
    let world = World::new();
    configure(
        &world,
        json!({"provider": "test", "model": "m", "providers": {"test": {"url": "http://model.test/v1", "key": "k"}}}),
    );
    let all = [user("hi"), assistant("hello")];
    save_chat(&world, "one", json!({}), &["hi"], Some(&all), 1_700_000_000);
    save_chat(&world, "two", json!({}), &["hi"], None, 1_700_000_001);
    // a lock that was held once: it is looked at, and stays as it is
    let lock = home(&world).join("locks/one.lock");
    drop(FileLock::try_exclusive(&lock).unwrap().unwrap());
    let project = fs::canonicalize(world.dir.path()).unwrap().join("work");
    fs::write(project.join("AGENTS.md"), "rules").unwrap(); // not decided: a start may only say so
    let before = tree(&home(&world));
    assert!(!before.contains_key(Path::new("app")));

    let mut said = Vec::new();
    for what in [
        "chats",
        "chat one",
        "chat two",
        "providers",
        "setup",
        "folder",
        "models",
    ] {
        let mut argv = vec!["query"];
        argv.extend(what.split_whitespace());
        let (app, _) = launch(&world, &argv, None, &[], None);
        serve_models(&app, 200, r#"{"data": []}"#);
        said.push(finish(&world, &app));
    }
    assert!(
        said.iter().all(|s| s.code == 0 && s.err.is_empty()),
        "{:?}",
        said.iter().map(|s| &s.err).collect::<Vec<_>>()
    );
    let after = tree(&home(&world));
    assert!(
        after.contains_key(Path::new("app")),
        "the program installs itself on a start"
    );
    for (path, was) in &before {
        assert_eq!(after.get(path), Some(was), "{} changed", path.display());
    }
    for path in after.keys().filter(|path| !before.contains_key(*path)) {
        let link = Path::new("config/.waja"); // for earlier versions
        assert!(
            path.starts_with("app") || link.starts_with(path),
            "{} is new",
            path.display()
        );
    }
    assert!(!home(&world).join("locks/two.lock").exists());
}

#[test]
fn the_command_is_in_the_help() {
    let world = World::new();
    let said = ask(&world, &["help"]);
    let line = said
        .out
        .lines()
        .find(|line| line.contains("query"))
        .unwrap_or_else(|| panic!("{}", said.out));
    assert!(line.contains("chats") || line.contains("JSON"), "{line}");
}

#[test]
fn a_result_belongs_to_the_reply_it_stands_behind() {
    // a provider that sends no ids gets them numbered per reply: they repeat in a chat
    let world = World::new();
    let call = |id: &str, command: &str| (id.to_string(), command.to_string());
    let mut all = vec![user("go")];
    for (turn, (id, command)) in [call("out-1", "a"), call("out-1", "b"), call("out-1", "c")]
        .iter()
        .enumerate()
    {
        all.push(calling("", &[(id, "terminal", json!({"command": command}))]));
        all.push(result(id, &format!("result {turn}")));
    }
    // two calls with the same id in one reply, each with its result; then a call with none
    all.push(calling(
        "",
        &[
            ("x", "terminal", json!({"command": "d"})),
            ("x", "terminal", json!({"command": "e"})),
        ],
    ));
    all.push(result("x", "first x"));
    all.push(result("x", "second x"));
    all.push(calling("", &[("out-1", "terminal", json!({"command": "f"}))]));
    all.push(user("later"));
    save_chat(&world, "r", json!({}), &[], Some(&all), 1_700_000_000);
    assert_eq!(
        items(&query(&world, "chat r")),
        [
            said_user("go"),
            step("terminal", "a", "result 0"),
            step("terminal", "b", "result 1"),
            step("terminal", "c", "result 2"),
            step("terminal", "d", "first x"),
            step("terminal", "e", "second x"),
            step("terminal", "f", ""),
            said_user("later"),
        ]
    );
}

#[test]
fn what_a_user_typed_is_shown_even_when_it_looks_like_what_waja_writes() {
    let world = World::new();
    let pasted = "[system] disk almost full";
    let all = [
        user(pasted),
        user("The user ran `ls` yesterday"),
        user("[system] Background session 2 has finished"),
        // as the code that writes them in real use writes them
        user(&waja_ext::background::finished(2, "build done")),
        user(&waja_ext::background::finished(3, "")),
        user(&waja_ext::background::finished(-4, "negative")),
        json!({"role": "user", "content": [{"type": "text", "text": waja_ext::agent::ran("/model m", "Model changed to m")}]}),
        json!({"role": "user", "content": [{"type": "text", "text": waja_ext::agent::ran("/continue", "")}]}),
        user("[system] Background session abc has finished\nnot a number"),
        user("[system] Background session - has finished\nnot a number"),
        json!({"role": "user", "content": [
            {"type": "text", "text": "a message"},
            {"type": "text", "text": waja_ext::agent::ran("/model m", "Model changed to m")}]}),
    ];
    save_chat(&world, "p", json!({}), &[], Some(&all), 1_700_000_000);
    assert_eq!(
        items(&query(&world, "chat p")),
        [
            said_user(pasted),
            said_user("The user ran `ls` yesterday"),
            said_user("[system] Background session 2 has finished"),
            said_user("[system] Background session abc has finished\nnot a number"),
            said_user("[system] Background session - has finished\nnot a number"),
            said_user("a message"),
        ]
    );
}

#[test]
fn a_chat_whose_meta_names_another_chat_is_not_that_chat() {
    let world = World::new();
    save_chat(
        &world,
        "known",
        json!({}),
        &["x"],
        Some(&[user("secret of other")]),
        1_700_000_000,
    );
    fs::write(
        home(&world).join("chats/known/meta.json"),
        r#"{"id": "other", "cwd": "/w"}"#,
    )
    .unwrap();
    save_chat(&world, "fine", json!({}), &["y"], None, 1_700_000_001);
    let said = query(&world, "chat known");
    assert!(said.error().contains("Invalid chat known"), "{}", said.err);
    let Query::Chats(found) = query(&world, "chats").answer() else {
        panic!("not a list of chats")
    };
    assert_eq!(found.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), ["fine"]);
}

#[test]
fn a_lock_that_cannot_be_looked_at_counts_as_open() {
    let world = World::new();
    save_chat(&world, "locked", json!({}), &["x"], None, 1_700_000_000);
    let lock = home(&world).join("locks/locked.lock");
    drop(FileLock::try_exclusive(&lock).unwrap());
    fs::set_permissions(&lock, fs::Permissions::from_mode(0o000)).unwrap();
    if fs::File::options().read(true).write(true).open(&lock).is_ok() {
        return; // whoever runs this ignores modes: there is no lock it cannot look at
    }
    let Query::Chats(found) = query(&world, "chats").answer() else {
        panic!("not a list of chats")
    };
    fs::set_permissions(&lock, fs::Permissions::from_mode(0o600)).unwrap();
    assert_eq!(found.len(), 1);
    assert!(found[0].open, "not free");
}

#[test]
fn a_look_at_the_chats_does_not_see_another_look() {
    let world = World::new();
    save_chat(&world, "calm", json!({}), &["x"], None, 1_700_000_000);
    let lock = home(&world).join("locks/calm.lock");
    // another `query chats`, going on right now
    let other = FileLock::try_shared(&lock).unwrap().expect("free");
    let Query::Chats(found) = query(&world, "chats").answer() else {
        panic!("not a list of chats")
    };
    assert!(!found[0].open);
    drop(other);
}

#[test]
fn the_title_of_a_chat_without_one_is_the_first_line_of_its_last_input() {
    let world = World::new();
    save_chat(
        &world,
        "t",
        json!({}),
        &["one", "  fix   the\tbuild \nand then the rest\nof it"],
        None,
        1_700_000_000,
    );
    let Query::Chats(found) = query(&world, "chats").answer() else {
        panic!("not a list of chats")
    };
    assert_eq!(found[0].title, "fix the build");
    let Query::Chat(chat) = query(&world, "chat t").answer() else {
        panic!("not a chat")
    };
    assert_eq!(chat.title, "fix the build");
}

/// A provider that cannot be reached, with this reason.
struct Down(&'static str);

impl Transport for Down {
    fn send(
        &self,
        _: waja_ai::HttpRequest,
    ) -> LocalBoxFuture<'_, std::result::Result<waja_ai::HttpResponse, waja_ai::LlmError>> {
        let why = self.0;
        Box::pin(async move { Err(waja_ai::LlmError::new(waja_ai::LlmErrorKind::Unavailable, why)) })
    }
}

#[test]
fn an_error_keeps_the_address_whole_and_hides_long_secrets_only() {
    let world = World::new();
    configure(
        &world,
        json!({"provider": "test", "model": "m",
            "providers": {"test": {"url": "http://localhost:8080/v1", "key": "$KEY",
                "headers": {"X-Org": "http", "X-Api-Version": "v1", "X-Long": "long-header-value"}}}}),
    );
    let env = [("KEY", "localhost")];
    let (app, _) = launch(&world, &["query", "models"], None, &env, None);
    llm::set_transport(
        &app,
        Rc::new(Down("refused: localhost, http, v1, long-header-value")) as Rc<dyn Transport>,
    );
    let error = finish(&world, &app).error().to_string();
    // the address stays as it is; in the rest the key and the long value are hidden, the short ones are not
    assert!(
        error.contains("cannot be reached at http://localhost:8080/v1: refused: [hidden], http, v1, [hidden]"),
        "{error}"
    );
    let said = ask_in(&world, &["query", "setup"], None, &env);
    assert!(said.out.contains(r#""url":"http://localhost:8080/v1""#), "{}", said.out);
}

#[test]
fn a_path_segment_that_is_a_long_header_value_is_hidden_and_a_short_one_is_not() {
    let world = World::new();
    configure(
        &world,
        json!({"provider": "test", "model": "m",
            "providers": {"test": {"url": "http://m.test/hdr-secret-1/v1", "key": "$KEY",
                "headers": {"X-Id": "hdr-secret-1", "X-Api-Version": "v1"}}}}),
    );
    let said = ask_in(&world, &["query", "setup"], None, &[("KEY", "other-key")]);
    assert!(
        said.out.contains(r#""url":"http://m.test/[hidden]/v1""#),
        "{}",
        said.out
    );
}

#[test]
fn the_end_of_an_error_is_cut_only_where_a_long_part_of_a_secret_stands() {
    for (body, shown) in [
        ("Too many requests", "Too many requests"),
        ("No such models", "No such models"),
        ("Use the header Bearer", "Use the header Bearer"),
        ("it began s3cret-", "it began s3cret-"),
        ("it began s3cret-k", "it began [hidden]"),
        ("it began s3cret-ke", "it began [hidden]"),
    ] {
        let world = World::new();
        models_config(&world);
        let (app, _) = launch(
            &world,
            &["query", "models"],
            None,
            &[("TEST_API_KEY", "s3cret-key")],
            None,
        );
        serve_models(&app, 429, body);
        let error = finish(&world, &app).error().to_string();
        assert_eq!(error.trim_end(), format!("Error: test answered 429: {shown}"), "{body}");
    }
}

#[test]
fn an_error_that_repeats_the_address_shows_it_as_setup_does() {
    const KEY: &str = "sk-SECRET/KEY+12345";
    const CODED: &str = "sk-SECRET%2FKEY%2B12345";
    for (url, shown) in [
        (format!("http://gw.test/v1/{CODED}"), "http://gw.test/v1/[hidden]"),
        (format!("http://gw.test/v1?api_key={CODED}"), "http://gw.test/v1"),
        (format!("http://me:{CODED}@gw.test/v1/"), "http://gw.test/v1/"),
    ] {
        let world = World::new();
        configure(
            &world,
            json!({"provider": "test", "model": "m", "providers": {"test": {"url": url, "key": "$KEY"}}}),
        );
        let env = [("KEY", KEY)];
        let (app, _) = launch(&world, &["query", "models"], None, &env, None);
        let asked = format!("{}/models", url.trim_end_matches('/'));
        let body = format!("no route for {asked}, nor for {url}: {CODED} is unknown");
        let reply = vec![status(404, &body)];
        llm::set_transport(
            &app,
            Rc::new(CassetteTransport::new(script("GET", &asked, reply))) as Rc<dyn Transport>,
        );
        let error = finish(&world, &app).error().to_string();
        let first = shown.trim_end_matches('/');
        assert_eq!(
            error.trim_end(),
            format!("Error: test answered 404: no route for {first}/models, nor for {shown}: [hidden] is unknown"),
            "{url}"
        );
        let said = ask_in(&world, &["query", "setup"], None, &env);
        assert!(said.out.contains(&format!(r#""url":"{shown}""#)), "{}", said.out);
    }
}

#[test]
fn a_chat_with_broken_bytes_is_refused_and_left_as_it_is() {
    let world = World::new();
    save_chat(&world, "bad", json!({}), &["x"], Some(&[user("a")]), 1_700_000_000);
    let file = messages_file(&world, "bad");
    let mut bytes = fs::read(&file).unwrap();
    bytes.extend_from_slice(b"{\"role\":\"user\",\"content\":\"\xff\"}\n");
    bytes.extend_from_slice(format!("{}\n", user("b")).as_bytes());
    fs::write(&file, &bytes).unwrap();
    let said = query(&world, "chat bad");
    assert!(said.error().contains("Invalid messages for chat bad"), "{}", said.err);
    assert_eq!(fs::read(&file).unwrap(), bytes);
}

#[test]
fn a_fallback_title_is_shortened_and_a_title_of_the_chat_is_not() {
    let world = World::new();
    let long = "é".repeat(300);
    save_chat(&world, "a", json!({}), &[&long], None, 1_700_000_001);
    save_chat(&world, "b", json!({"title": long}), &["x"], None, 1_700_000_000);
    let Query::Chats(found) = query(&world, "chats").answer() else {
        panic!("not a list of chats")
    };
    let title = |id: &str| found.iter().find(|c| c.id == id).unwrap().title.chars().count();
    assert_eq!((title("a"), title("b")), (200, 300));
}

/// `query models` of a provider with this header of its own and no key, answering `body` with 401.
fn own_header_error(header: &str, body: &str) -> String {
    let world = World::new();
    configure(
        &world,
        json!({"provider": "test", "model": "m",
            "providers": {"test": {"url": "http://model.test/v1", "key": "", "headers": {"Authorization": header}}}}),
    );
    let (app, _) = launch(&world, &["query", "models"], None, &[], None);
    serve_models(&app, 401, body);
    finish(&world, &app).error().to_string()
}

#[test]
fn a_key_written_into_a_header_of_the_provider_stays_out_of_errors() {
    for header in [
        "Bearer sk-own-12345678",
        "Token sk-own-12345678",
        "Basic sk-own-12345678",
    ] {
        let error = own_header_error(header, "bad token sk-own-12345678 given");
        assert!(!error.contains("sk-own-12345678"), "{header}: {error}");
        assert!(error.contains("bad token [hidden] given"), "{header}: {error}");
        // cut by the 500 bytes of the error: nine characters of it stand at the end
        let body = format!("{}sk-own-12345678", "x".repeat(491));
        let error = own_header_error(header, &body);
        assert!(!error.contains("sk-own-1"), "{header}: {error}");
        assert!(error.trim_end().ends_with("[hidden]"), "{header}: {error}");
    }
}

// ---- what changes something ----

const DONE: &str = "{\"ok\":{}}\n";

impl Said {
    /// Done: the answer `ok`, and nothing else.
    fn ok(&self) {
        assert_eq!(self.answer(), Query::Ok {});
        assert_eq!(self.out, DONE);
    }
}

/// `waja <argv>` with these lines as its input, which ends behind them.
fn give(world: &World, argv: &[&str], lines: &[&str]) -> Said {
    for line in lines {
        world.input.push(line);
    }
    world.input.close();
    let said = ask(world, argv);
    world.input.reopen();
    said
}

/// The lines of the input that nobody read.
fn unread(world: &World) -> Vec<String> {
    world.input.close();
    let mut left = Vec::new();
    run(async {
        while let Some(line) = world.input.read_line().await.unwrap() {
            left.push(line);
        }
    });
    world.input.reopen();
    left
}

fn chat_file(world: &World, id: &str, file: &str) -> PathBuf {
    home(world).join("chats").join(id).join(file)
}

fn read_json(file: &Path) -> Value {
    serde_json::from_str(&fs::read_to_string(file).unwrap()).unwrap()
}

/// The id, the title and the time of every chat, in the order they are listed.
fn listed(world: &World) -> Vec<(String, String, i64)> {
    let Query::Chats(found) = query(world, "chats").answer() else {
        panic!("not a list of chats")
    };
    found.into_iter().map(|c| (c.id, c.title, c.updated)).collect()
}

/// Whether modes of files are ignored here, as for root: nothing can be made unwritable then.
fn ignores_modes(world: &World) -> bool {
    let probe = world.dir.path().join("probe");
    fs::create_dir_all(&probe).unwrap();
    fs::set_permissions(&probe, fs::Permissions::from_mode(0o500)).unwrap();
    fs::write(probe.join("x"), "").is_ok()
}

/// A front end on the input and output of a program that serves one chat, `pipe 2`.
struct Front<'a> {
    world: &'a World,
}

impl Front<'_> {
    fn sent(&self) -> Vec<FromWaja> {
        let text = self.world.out.text();
        text.lines()
            .map(|line| decode_from(line).expect("only messages are on the output"))
            .collect()
    }

    async fn until(&self, what: &str, ready: impl Fn(&[FromWaja]) -> bool) {
        let waited = timeout(Duration::from_secs(20), async {
            while !ready(&self.sent()) {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        });
        if waited.await.is_err() {
            panic!("it takes too long: {what}; sent: {:#?}", self.sent());
        }
    }

    /// Runs a command in the program and gives its output and code.
    async fn reply(&self, id: u64, line: &str) -> (String, i32) {
        self.world
            .input
            .push(&encode_to(&ToWaja::Command { id, line: line.into() }));
        let find = |sent: &[FromWaja]| {
            sent.iter().find_map(|message| match message {
                FromWaja::Reply { id: of, output, code } if *of == id => Some((output.clone(), *code)),
                _ => None,
            })
        };
        self.until(line, |sent| find(sent).is_some()).await;
        find(&self.sent()).unwrap()
    }

    async fn done(&self, id: u64, line: &str) {
        assert_eq!(self.reply(id, line).await, (DONE.to_string(), 0), "{line}");
    }

    async fn refused(&self, id: u64, line: &str, why: &str) {
        assert_eq!(self.reply(id, line).await, (format!("Error: {why}\n"), 1), "{line}");
    }

    /// Sends a message and waits until its turn is done.
    async fn turn(&self, id: u64, text: &str) {
        let done = |sent: &[FromWaja]| sent.iter().filter(|m| matches!(m, FromWaja::Done {})).count();
        let before = done(&self.sent());
        self.world.input.push(&encode_to(&ToWaja::Message {
            compose: Default::default(),
            id,
            text: text.into(),
            hints: Vec::new(),
        }));
        self.until(text, |sent| done(sent) > before).await;
    }
}

/// Serves the chat `id` with `pipe 2` while `script` runs, then the front end leaves.
fn serve(world: &World, id: &str, replies: Vec<Reply>, script_of: impl AsyncFnOnce(&Rc<App>, &Front)) {
    configure(
        world,
        json!({"provider": "test", "model": "m", "providers": {"test": {"url": "http://model.test/v1", "key": "k"}}}),
    );
    let (app, _) = launch(world, &["--isolated", "resume", id, "pipe", "2"], None, &[], None);
    let model = CassetteTransport::new(script("POST", "http://model.test/v1/chat/completions", replies));
    llm::set_transport(&app, Rc::new(model) as Rc<dyn Transport>);
    run(async {
        let program = {
            let app = app.clone();
            tokio::task::spawn_local(async move { kernel::run(&app, app.argv()).await })
        };
        let front = Front { world };
        front.until("the session", |sent| !sent.is_empty()).await;
        script_of(&app, &front).await;
        world.input.close();
        let code = timeout(Duration::from_secs(20), program)
            .await
            .expect("it ends in time");
        assert_eq!(code.unwrap().unwrap(), 0);
    });
    waja_ext::commands::shutdown(&app, false).unwrap();
    world.input.reopen();
    world.out.take();
    assert_eq!(world.err.take(), "");
}

#[test]
fn a_chat_is_renamed_also_while_it_is_open() {
    let world = World::new();
    save_chat(
        &world,
        "one",
        json!({"zeta": {"b": 1, "a": [2.5, null]}, "title": "Old", "agent": "lead"}),
        &["first input"],
        Some(&[user("hi"), assistant("hello")]),
        1_700_000_001,
    );
    save_chat(&world, "two", json!({}), &["second"], None, 1_700_000_002);
    save_chat(&world, "nil", json!({}), &["third"], None, 1_700_000_000);
    let before = tree(&home(&world).join("chats"));
    let mut meta = read_json(&chat_file(&world, "one", "meta.json"));

    // a process of its own, the name on its input: one line is read
    give(&world, &["chat", "rename", "one"], &[" \tงาน  ใหม่ \r"]).ok();
    meta["title"] = json!("งาน  ใหม่");
    let kept = fs::read_to_string(chat_file(&world, "one", "meta.json")).unwrap();
    assert_eq!(
        kept,
        serde_json::to_string_pretty(&meta).unwrap(),
        "the rest as it was, in its order"
    );
    let after = tree(&home(&world).join("chats"));
    assert_eq!(before.keys().collect::<Vec<_>>(), after.keys().collect::<Vec<_>>());
    for (path, was) in before.iter().filter(|(_, (folder, ..))| !folder) {
        assert_eq!(after[path] == *was, path != Path::new("one/meta.json"), "{path:?}");
    }
    assert_eq!(
        listed(&world),
        [
            ("two".into(), "second".into(), 1_700_000_002),
            ("one".into(), "งาน  ใหม่".into(), 1_700_000_001),
            ("nil".into(), "third".into(), 1_700_000_000),
        ],
        "a new name is no new activity"
    );
    // a chat without a title gets one, and the name may stand behind the id
    world.input.push("not read");
    ask(&world, &["chat", "rename", "nil", "Two", "words"]).ok();
    assert_eq!(unread(&world), ["not read"]);
    let named = fs::read_to_string(chat_file(&world, "nil", "meta.json")).unwrap();
    assert!(named.ends_with(",\n  \"title\": \"Two words\"\n}"), "{named}");

    // while a front end has it open
    let chat = |file: &str| fs::read(chat_file(&world, "one", file)).unwrap();
    let scrollback = chat("scrollback.jsonl");
    serve(&world, "one", vec![chat_text("fine")], async |app, front| {
        front.done(1, "chat rename one  Named  in the open ").await;
        assert_eq!(
            read_json(&chat_file(&world, "one", "meta.json"))["title"],
            "Named  in the open"
        );
        assert_eq!(chat("scrollback.jsonl"), scrollback);
        let time = chat::chats(app).into_iter().find(|c| c.id == "one").unwrap().updated;
        assert_eq!(time, 1_700_000_001, "no new activity either");
        front.turn(2, "go on").await;
    });
    meta["title"] = json!("Named  in the open");
    let mut kept = read_json(&chat_file(&world, "one", "meta.json"));
    kept.as_object_mut().unwrap().shift_remove("sections"); // the turn put it behind the rest
    let times = kept.as_object_mut().unwrap().shift_remove("work_times").unwrap();
    assert_eq!(times.as_object().unwrap().len(), 1);
    assert_eq!(kept.to_string(), meta.to_string());
    assert_eq!(listed(&world)[0].1, "Named  in the open", "also after a turn");
}

#[test]
fn a_name_is_checked_before_anything_is_written() {
    let world = World::new();
    save_chat(&world, "one", json!({"title": "Old"}), &["x"], None, 1_700_000_000);
    let file = chat_file(&world, "one", "meta.json");
    let before = fs::read(&file).unwrap();
    let long = "ก".repeat(81);
    for (name, why) in [
        ("", "needs a name"),
        (" \t ", "needs a name"),
        (long.as_str(), "at most 80 characters"),
        ("a\u{1b}[31mb", "control character"),
        ("a\nb", "control character"),
        ("a\tb", "control character"),
        ("a\u{7f}b", "control character"),
        ("a\u{9b}31mb", "control character"),
    ] {
        let piped = give(&world, &["chat", "rename", "one"], &[name]);
        assert!(piped.error().contains(why), "{name:?}: {}", piped.err);
        assert!(!piped.err.contains('\u{1b}'), "{:?}", piped.err);
        if !name.trim().is_empty() {
            let behind = ask(&world, &["chat", "rename", "one", name]);
            assert_eq!(behind.error(), piped.err, "{name:?}");
        }
        assert_eq!(fs::read(&file).unwrap(), before, "{name:?}");
    }
    // the input ends without a line
    assert!(
        give(&world, &["chat", "rename", "one"], &[])
            .error()
            .contains("needs a name")
    );
    assert_eq!(fs::read(&file).unwrap(), before);
    // characters are counted, not bytes
    let most = "ก".repeat(80);
    give(&world, &["chat", "rename", "one"], &[&format!("  {most}  ")]).ok();
    assert_eq!(read_json(&file)["title"], most);
}

#[test]
fn a_name_is_not_read_where_the_input_is_taken() {
    const WHY: &str = "Give the name behind the id";
    // a terminal: what is typed there is no answer to a program
    let world = World::new();
    save_chat(&world, "one", json!({"title": "Old"}), &["x"], None, 1_700_000_000);
    world.input.set_tty(true);
    let said = give(&world, &["chat", "rename", "one"], &["typed"]);
    assert_eq!(said.error(), format!("Error: {WHY}\n"));
    assert_eq!(unread(&world), ["typed"]);
    ask(&world, &["chat", "rename", "one", "New"]).ok();
    world.input.set_tty(false);
    // a program that serves a front end: the next line is a message of the protocol
    serve(&world, "one", Vec::new(), async |_, front| {
        front.refused(1, "chat rename one", WHY).await;
        front.refused(2, "chat rename one ", WHY).await;
        front.done(3, "chat rename one Newer").await;
    });
    // a session on piped input: the next line is the user's
    let said = give(&world, &[], &["/chat rename one", "/query setup"]);
    assert_eq!((said.code, said.err), (0, format!("Error: {WHY}\n")));
    assert!(said.out.starts_with("{\"setup\":"), "{}", said.out);
    assert_eq!(read_json(&chat_file(&world, "one", "meta.json"))["title"], "Newer");
}

#[test]
fn a_chat_open_elsewhere_cannot_be_renamed_moved_or_deleted() {
    let world = World::new();
    save_chat(
        &world,
        "busy",
        json!({"title": "Old"}),
        &["x"],
        Some(&[user("a")]),
        1_700_000_000,
    );
    let before = tree(&home(&world).join("chats"));
    let (other, _) = launch(&world, &[], None, &[], None);
    session::claim(&other, "busy", false).unwrap();
    for said in [
        give(&world, &["chat", "rename", "busy"], &["New"]),
        ask(&world, &["chat", "rename", "busy", "New"]),
        ask(&world, &["chat", "move", "busy"]),
        ask(&world, &["chat", "delete", "busy"]),
    ] {
        assert_eq!(said.error(), "Error: The chat busy is open in another session\n");
        assert_eq!(tree(&home(&world).join("chats")), before);
    }
    // once it is closed there, changes can be made
    chat::end(&other).unwrap();
    let file = chat_file(&world, "busy", "meta.json");
    let mut expected = read_json(&file);
    expected["cwd"] = json!(other.cwd());
    ask(&world, &["chat", "move", "busy"]).ok();
    assert_eq!(read_json(&file), expected);
    ask(&world, &["chat", "rename", "busy", "New"]).ok();
    ask(&world, &["chat", "delete", "busy"]).ok();
    assert!(!home(&world).join("chats/busy").exists());
}

#[test]
fn delete_removes_one_chat_only() {
    let world = World::new();
    for (id, time) in [("one", 1_700_000_000), ("two", 1_700_000_001), ("three", 1_700_000_002)] {
        save_chat(&world, id, json!({}), &[id], Some(&[user("a")]), time);
    }
    let outside = world.dir.path().join("outside");
    fs::create_dir_all(outside.join("deep")).unwrap();
    fs::write(outside.join("deep/kept"), "kept").unwrap();
    let folder = home(&world).join("chats/two");
    fs::create_dir_all(folder.join("skills/own")).unwrap();
    fs::write(folder.join("skills/own/SKILL.md"), "x").unwrap();
    fs::write(folder.join(".env"), "A=1").unwrap();
    symlink(&outside, folder.join("out")).unwrap();
    symlink(home(&world).join("chats/one"), folder.join("skills/one")).unwrap();
    symlink(outside.join("deep/kept"), folder.join("file")).unwrap();
    ask(&world, &["chat", "rename", "two", "Two"]).ok(); // leaves a lock file
    let (chats, beyond) = (tree(&home(&world).join("chats")), tree(&outside));

    ask(&world, &["chat", "delete", "two"]).ok();
    assert!(fs::symlink_metadata(&folder).is_err(), "all of it is gone");
    let kept: BTreeMap<_, _> = chats.into_iter().filter(|(path, _)| !path.starts_with("two")).collect();
    assert_eq!(tree(&home(&world).join("chats")), kept);
    assert_eq!(tree(&outside), beyond);
    assert!(home(&world).join("locks/two.lock").is_file(), "lock files stay");
    let ids: Vec<String> = listed(&world).into_iter().map(|(id, ..)| id).collect();
    assert_eq!(ids, ["three", "one"]);
    assert!(query(&world, "chat two").error().contains("No chat with the id 'two'"));
    // it is gone once
    let said = ask(&world, &["chat", "delete", "two"]);
    assert_eq!(said.error(), "Error: No chat with the id 'two'\n");
}

#[test]
fn deleting_a_chat_that_is_a_link_leaves_what_it_leads_to() {
    let world = World::new();
    save_chat(&world, "far", json!({}), &["x"], Some(&[user("a")]), 1_700_000_000);
    let outside = world.dir.path().join("outside");
    fs::rename(home(&world).join("chats/far"), &outside).unwrap();
    symlink(&outside, home(&world).join("chats/far")).unwrap();
    let before = tree(&outside);
    ask(&world, &["chat", "delete", "far"]).ok();
    assert!(fs::symlink_metadata(home(&world).join("chats/far")).is_err());
    assert_eq!(tree(&outside), before);
}

/// The folders of `chats` but for that of the chat `two`.
fn left_of_one(world: &World) -> Vec<PathBuf> {
    let found = fs::read_dir(home(world).join("chats")).unwrap();
    let found = found.map(|entry| entry.unwrap().path());
    found.filter(|path| !path.ends_with("two")).collect()
}

/// The chat `one` is gone for whoever lists or opens chats, `two` is there, and the folder `left`
/// is no chat either: opening it gives the error `why`, with its name for `{left}`.
fn only_two_is_a_chat(world: &World, left: &Path, why: &str) {
    let ids: Vec<String> = listed(world).into_iter().map(|(id, ..)| id).collect();
    assert_eq!(ids, ["two"]);
    let left = left.file_name().unwrap().to_str().unwrap();
    let why = format!("Error: {}\n", why.replace("{left}", left));
    let table = ask(world, &["resume"]).out;
    assert!(table.contains("two") && table.lines().count() == 2, "{table}");
    for argv in [
        &["query", "chat"][..],
        &["resume"],
        &["chat", "delete"],
        &["chat", "rename"],
    ] {
        let of = |id| ask(world, &[argv, &[id]].concat()).error().to_string();
        assert_eq!(of("one"), "Error: No chat with the id 'one'\n", "{argv:?}");
        assert_eq!(of(left), why, "{argv:?}");
    }
}

#[test]
fn a_chat_that_cannot_be_deleted_whole_is_no_chat_any_more() {
    let world = World::new();
    if ignores_modes(&world) {
        return;
    }
    let mode = |path: &Path, mode| fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    for (id, time) in [("one", 1_700_000_001), ("two", 1_700_000_000)] {
        save_chat(&world, id, json!({"title": id}), &[id], Some(&[user("a secret")]), time);
    }
    let folder = home(&world).join("chats/one");
    for dir in ["a", "skills/a", "skills/m", "skills/z", "z"] {
        fs::create_dir_all(folder.join(dir)).unwrap();
        fs::write(folder.join(dir).join("file"), "x").unwrap();
    }
    mode(&folder.join("skills/m"), 0o500);

    let said = ask(&world, &["chat", "delete", "one"]);
    let left = left_of_one(&world);
    let [left] = &left[..] else { panic!("{left:?}") };
    assert_eq!(
        said.error(),
        format!(
            "Error: The chat one is deleted, but {} could not be removed: Permission denied (os error 13)\n",
            left.display()
        )
    );
    let kept: Vec<PathBuf> = tree(left).into_keys().collect();
    assert_eq!(
        kept,
        ["skills", "skills/m", "skills/m/file"].map(PathBuf::from),
        "all that can go is gone"
    );
    assert_ne!(*left, folder);
    only_two_is_a_chat(&world, left, "No chat with the id '{left}'");
    mode(&left.join("skills/m"), 0o700);
}

#[test]
fn what_is_left_with_its_meta_is_no_chat_either() {
    let world = World::new();
    if ignores_modes(&world) {
        return;
    }
    let mode = |path: &Path, mode| fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    for (id, time) in [("one", 1_700_000_001), ("two", 1_700_000_000)] {
        save_chat(&world, id, json!({}), &[id], Some(&[user("a")]), time);
    }
    let folder = home(&world).join("chats/one");
    fs::create_dir(folder.join("uploads")).unwrap();
    fs::write(folder.join("uploads/file"), "x").unwrap();
    mode(&folder, 0o500); // nothing in it can go, nor its `meta.json`

    let said = ask(&world, &["chat", "delete", "one"]);
    let left = left_of_one(&world);
    let [left] = &left[..] else { panic!("{left:?}") };
    let told = format!(
        "Error: The chat one is deleted, but {} could not be removed: ",
        left.display()
    );
    assert!(said.error().starts_with(&told), "{}", said.err);
    assert!(left.join("meta.json").is_file());
    assert!(!left.join("uploads/file").exists(), "what can go is gone");
    only_two_is_a_chat(&world, left, "Invalid chat {left}");
    mode(left, 0o700);
}

#[test]
fn only_a_saved_chat_is_renamed_or_deleted() {
    let world = World::new();
    save_chat(&world, "known", json!({}), &["x"], None, 1_700_000_000);
    fs::create_dir_all(home(&world).join("chats/empty")).unwrap();
    // a folder whose meta names another chat, as one that is found by another name
    save_chat(&world, "alias", json!({}), &["x"], None, 1_700_000_000);
    fs::write(chat_file(&world, "alias", "meta.json"), r#"{"id": "known"}"#).unwrap();
    save_chat(&world, "broken", json!({}), &["x"], None, 1_700_000_000);
    fs::write(chat_file(&world, "broken", "meta.json"), "{no").unwrap();
    let before = tree(&home(&world).join("chats"));
    for (id, why) in [
        ("nobody", "No chat with the id 'nobody'"),
        ("empty", "No chat with the id 'empty'"),
        ("../known", "No chat with the id '../known'"),
        ("..", "No chat with the id '..'"),
        (".", "No chat with the id '.'"),
        ("known/", "No chat with the id 'known/'"),
        ("/", "No chat with the id '/'"),
        ("alias", "Invalid chat alias"),
        ("broken", "Invalid chat broken"),
    ] {
        world.input.push("a name");
        for argv in [
            &["chat", "rename", id][..],
            &["chat", "rename", id, "New"],
            &["chat", "delete", id],
        ] {
            assert_eq!(ask(&world, argv).error(), format!("Error: {why}\n"), "{argv:?}");
        }
        assert_eq!(unread(&world), ["a name"], "{id}: nothing is asked for it");
    }
    assert_eq!(tree(&home(&world).join("chats")), before);
    assert!(!home(&world).join("locks").exists(), "no lock for what is no chat");
}

#[test]
fn a_name_given_before_the_first_save_is_kept_with_it() {
    let world = World::new();
    world.input.set_tty(true);
    world.out.set_tty(true);
    let (app, _) = launch(&world, &[], None, &[], None);
    run(async {
        kernel::start(&app).await.unwrap();
        world.out.take();
        let id = chat::open_id(&app).unwrap();
        let command = async |line: &str| commands::run(&app, line).await.map_err(|error| error.to_string());
        let refused = command(&format!("/chat rename {id}")).await;
        assert_eq!(refused.unwrap_err(), "Give the name behind the id");
        command(&format!("/chat rename {id} Named early")).await.unwrap();
        assert_eq!(world.out.take(), DONE);
        assert!(!home(&world).join("chats").exists(), "a name alone saves no chat");
        let refused = command(&format!("/chat delete {id}")).await;
        assert_eq!(refused.unwrap_err(), format!("The chat {id} is open here"));
        // the first message saves it; that no model is set comes behind that
        kernel::message(&app, "hello").await.unwrap_err();
        let meta = read_json(&chat_file(&world, &id, "meta.json"));
        assert_eq!(meta["title"], "Named early");
    });
}

#[test]
fn a_session_changes_other_chats_and_keeps_its_own() {
    let world = World::new();
    for id in ["mine", "other", "third"] {
        save_chat(&world, id, json!({"title": id}), &["x"], Some(&[]), 1_700_000_000);
    }
    serve(&world, "mine", vec![chat_text("still here")], async |_, front| {
        front.refused(1, "chat delete mine", "The chat mine is open here").await;
        front.done(2, "chat rename other Renamed").await;
        front.done(3, "chat delete third").await;
        // its own chat is still held, the other one is free again
        let (rival, _) = launch(&world, &[], None, &[], None);
        let refused = session::claim(&rival, "mine", false).unwrap_err().to_string();
        assert_eq!(refused, "The chat mine is open in another session");
        session::claim(&rival, "other", false).unwrap();
        front
            .refused(4, "chat delete other", "The chat other is open in another session")
            .await;
        front.turn(5, "go on").await;
    });
    let title = |id: &str| read_json(&chat_file(&world, id, "meta.json"))["title"].clone();
    assert_eq!((title("mine"), title("other")), (json!("mine"), json!("Renamed")));
    assert!(!home(&world).join("chats/third").exists());
    assert!(
        fs::read_to_string(messages_file(&world, "mine"))
            .unwrap()
            .contains("still here")
    );
}

#[test]
fn a_change_that_cannot_be_written_is_not_made() {
    let world = World::new();
    if ignores_modes(&world) {
        return;
    }
    let mode = |path: &Path, mode| fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    save_chat(&world, "one", json!({"title": "Old"}), &["x"], Some(&[]), 1_700_000_000);
    let folder = home(&world).join("chats/one");
    let before = tree(&folder);
    mode(&folder, 0o500);
    let said = ask(&world, &["chat", "rename", "one", "New"]);
    mode(&folder, 0o700);
    assert!(said.error().contains("denied"), "{}", said.err);
    assert_eq!(tree(&folder), before);
    // a chat that cannot be moved away is not deleted
    let chats = home(&world).join("chats");
    mode(&chats, 0o500);
    let said = ask(&world, &["chat", "delete", "one"]);
    mode(&chats, 0o700);
    assert_eq!(said.error(), "Error: Permission denied (os error 13)\n");
    assert_eq!(tree(&folder), before, "not one of its files is gone");
    assert_eq!(fs::read_dir(&chats).unwrap().count(), 1);
    // in the program that has it open, the name does not come back with the next save either
    serve(&world, "one", Vec::new(), async |app, front| {
        mode(&folder, 0o500);
        let (said, code) = front.reply(1, "chat rename one New").await;
        mode(&folder, 0o700);
        assert!(code == 1 && said.contains("denied"), "{said}");
        assert_eq!(chat::meta(app)["title"], "Old");
        chat::save(app).unwrap();
    });
    assert_eq!(read_json(&folder.join("meta.json"))["title"], "Old");

    let root = home(&world);
    fs::write(root.join(".env"), "A=1\n").unwrap();
    mode(&root, 0o500);
    let said = give(&world, &["key", "set", "litellm"], &["sk-abc-123"]);
    mode(&root, 0o700);
    assert!(said.error().contains("denied"), "{}", said.err);
    assert!(!said.err.contains("abc"), "{}", said.err);
    assert_eq!(fs::read_to_string(root.join(".env")).unwrap(), "A=1\n");
}

fn env_file(world: &World) -> PathBuf {
    home(world).join(".env")
}

/// Every file under the home that holds `text`.
fn holding(world: &World, text: &str) -> Vec<PathBuf> {
    tree(&home(world))
        .into_iter()
        .filter(|(_, (_, bytes, _))| bytes.windows(text.len()).any(|piece| piece == text.as_bytes()))
        .map(|(path, _)| path)
        .collect()
}

/// The variable as a program that starts now has it.
fn variable(world: &World, name: &str) -> Option<String> {
    let (app, _) = launch(world, &[], None, &[], None);
    let kept = config::env(&app).unwrap().remove(name);
    config::load_env(&app).unwrap();
    assert_eq!(app.env(name), kept);
    kept
}

#[test]
fn a_key_is_kept_private() {
    let world = World::new();
    let file = env_file(&world);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    let others = "# mine\nOPENAI_API_KEY='o'\n\nB=\"2\"\n";
    fs::write(&file, format!("{others}export LITELLM_API_KEY=\"old\"\n")).unwrap();
    fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap();

    let said = give(&world, &["key", "set", "litellm"], &["abc"]);
    said.ok();
    assert!(!said.out.contains("abc") && !said.err.contains("abc"));
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        format!("{others}LITELLM_API_KEY=abc\n")
    );
    let mode = |file: &Path| fs::metadata(file).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&file), 0o600);
    assert_eq!(holding(&world, "abc"), [Path::new(".env")]);
    // a program that starts now has it
    let Query::Providers(all) = query(&world, "providers").answer() else {
        panic!("not providers")
    };
    assert_eq!(all.iter().find(|p| p.name == "litellm").unwrap().key, KeyState::Set);

    // a home with no such file yet
    let world = World::new();
    give(&world, &["key", "set", "anthropic"], &["abc"]).ok();
    assert_eq!(fs::read_to_string(env_file(&world)).unwrap(), "ANTHROPIC_API_KEY=abc\n");
    assert_eq!(mode(&env_file(&world)), 0o600);
}

#[test]
fn a_key_comes_back_as_it_was_given() {
    let world = World::new();
    let most = "k".repeat(8 * 1024);
    for key in [
        "sk-ant-api03_AZaz09./+",
        "#abc#",
        "abc==",
        "=",
        "a\"b'c",
        "export",
        "$HOME",
        "\\n",
        "กุญแจ",
        most.as_str(),
    ] {
        give(&world, &["key", "set", "litellm"], &[key]).ok();
        assert_eq!(variable(&world, "LITELLM_API_KEY").as_deref(), Some(key));
    }
    // the line end is taken off, and what is behind the line is not read
    give(&world, &["key", "set", "litellm"], &["first\r", "second"]).ok();
    assert_eq!(variable(&world, "LITELLM_API_KEY").as_deref(), Some("first"));
    assert_eq!(unread(&world), ["second"]);
}

#[test]
fn a_key_is_refused_without_being_repeated() {
    let world = World::new();
    give(&world, &["key", "set", "litellm"], &["before"]).ok();
    let kept = fs::read(env_file(&world)).unwrap();
    let long = "xq".repeat(4 * 1024 + 1);
    for key in [
        "",
        "\r",
        "a b",
        " xq1",
        "xq1 ",
        "xq1\t",
        "xq1\r\r",
        "xq1\u{a0}xq2",
        "xq1\u{1b}[0m",
        "xq1\0",
        "xq1\nB=2",
        "xq1\u{fffd}", // what is not UTF-8 arrives like this
        "\"xq1\"",
        "'xq1'",
        "xq1'",
        "\"",
        long.as_str(),
    ] {
        let said = give(&world, &["key", "set", "litellm"], &[key]);
        let error = said.error();
        assert!(!error.contains("xq") && !error.contains("a b"), "{key:?}: {error}");
        assert!(error.len() < 200, "{error}");
        assert_eq!(fs::read(env_file(&world)).unwrap(), kept, "{key:?}");
    }
    // the input ends without a line
    give(&world, &["key", "set", "litellm"], &[]).error();
    assert_eq!(fs::read(env_file(&world)).unwrap(), kept);
}

#[test]
fn a_key_is_set_for_a_provider_that_takes_one_from_a_variable() {
    let world = World::new();
    configure(
        &world,
        json!({"providers": {
            "own": {"url": "http://own.test", "key": "$My_Key2"},
            "literal": {"url": "http://l.test", "key": "literal-secret"},
            "odd": {"url": "http://o.test", "key": "$A B"},
            "line": {"url": "http://o.test", "key": "$A\nB"},
            "assigned": {"url": "http://o.test", "key": "$A=B"},
            "digit": {"url": "http://o.test", "key": "$1A"},
            "none": {"url": "http://o.test", "key": "$"},
            "ไทย": {"url": "http://o.test"},
        }}),
    );
    for (provider, why) in [
        ("nobody", "Unknown provider"),
        ("ollama", "ollama needs no key"),
        ("literal", "literal"),
        ("odd", "odd"),
        ("line", "line"),
        ("assigned", "assigned"),
        ("digit", "digit"),
        ("none", "none"),
        ("ไทย", "ไทย"),
    ] {
        world.input.push("abc");
        let said = ask(&world, &["key", "set", provider]);
        assert!(said.error().contains(why), "{provider}: {}", said.err);
        assert!(!said.err.contains("literal-secret"), "{}", said.err);
        assert_eq!(unread(&world), ["abc"], "{provider}: the key is not read");
        assert!(!env_file(&world).exists(), "{provider}");
    }
    give(&world, &["key", "set", "own"], &["abc"]).ok();
    assert_eq!(fs::read_to_string(env_file(&world)).unwrap(), "My_Key2=abc\n");
}

#[test]
fn a_key_is_not_read_where_the_input_is_taken() {
    let world = World::new();
    save_chat(&world, "one", json!({}), &["x"], Some(&[]), 1_700_000_000);
    // a terminal would show it
    world.input.set_tty(true);
    let said = give(&world, &["key", "set", "litellm"], &["abc"]);
    assert_eq!(said.error(), "Error: Give the key on piped input\n");
    assert_eq!(unread(&world), ["abc"]);
    world.input.set_tty(false);
    // a program that serves a front end, and sessions on piped input: the next line is not a key
    const WHY: &str = "A key is set by a program of its own, not in a session";
    serve(&world, "one", Vec::new(), async |_, front| {
        front.refused(1, "key set litellm", WHY).await;
        front.done(2, "chat rename one Next").await;
    });
    for argv in [&[][..], &["resume", "one"]] {
        let said = give(&world, argv, &["/key set litellm", "/query setup"]);
        assert_eq!((said.code, said.err), (0, format!("Error: {WHY}\n")), "{argv:?}");
        assert!(said.out.starts_with("{\"setup\":"), "{}", said.out);
    }
    world.input.push(r#"{"command": "key set litellm"}"#);
    let said = give(&world, &["--isolated", "pipe"], &[r#"{"command": "query setup"}"#]);
    let lines: Vec<Value> = said.out.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(
        lines[1],
        json!({"output": format!("Error: {WHY}\n"), "code": 1}),
        "{lines:?}"
    );
    assert_eq!(lines[2]["code"], 0, "{lines:?}");
    assert!(!env_file(&world).exists());
}

#[test]
fn words_that_are_no_command_name_the_forms_there_are() {
    const CHAT: &str = "Error: It is chat rename <id> [name], chat move <id>, chat release <id>, chat schedule <id>, or chat delete <id>\n";
    const KEY: &str = "Error: It is key set <provider>, with the key on piped input\n";
    let world = World::new();
    save_chat(&world, "one", json!({}), &["x"], None, 1_700_000_000);
    let before = tree(&home(&world).join("chats"));
    world.input.push("abc");
    for (line, forms) in [
        ("chat", CHAT),
        ("chat copy x", CHAT),
        ("chat rename", CHAT),
        ("chat move", CHAT),
        ("chat move one two", CHAT),
        ("chat delete", CHAT),
        ("chat delete one two", CHAT),
        ("chat deleted one", CHAT),
        ("chat one", CHAT),
        ("key", KEY),
        ("key set", KEY),
        ("key show litellm", KEY),
        ("key litellm", KEY),
        // a key on the command line is not repeated
        ("key set litellm abc", KEY),
        ("key set abc litellm", KEY),
        ("key abc", KEY),
    ] {
        let argv: Vec<&str> = line.split(' ').collect();
        assert_eq!(ask(&world, &argv).error(), forms, "{line}");
    }
    let said = ask(&world, &["key", "set", "abc"]);
    assert!(!said.error().contains("abc"), "a key in the place of the provider");
    assert_eq!(unread(&world), ["abc"]);
    assert_eq!(tree(&home(&world).join("chats")), before);
    assert!(!env_file(&world).exists());
}

#[test]
fn one_folder_is_trusted_for_a_front_end() {
    let world = World::new();
    let outer = world.boot().cwd;
    let inner = outer.join("in ner");
    fs::create_dir_all(&inner).unwrap();
    for folder in [&outer, &inner] {
        fs::write(folder.join("AGENTS.md"), "rules").unwrap();
    }
    let argv = |line: &str| -> Vec<String> {
        let mut argv: Vec<String> = line.split(' ').map(String::from).collect();
        argv.push(inner.display().to_string());
        argv
    };
    let decide = |line: &str| {
        let argv = argv(line);
        let argv: Vec<&str> = argv.iter().map(String::as_str).collect();
        let said = ask_in(&world, &argv, Some(inner.clone()), &[]);
        said.ok();
        assert_eq!(said.out.trim_end(), encode_query(&Query::Ok {}));
        let Query::Folder(found) = ask_in(&world, &["query", "folder"], Some(inner.clone()), &[]).answer() else {
            panic!("not folders")
        };
        found.into_iter().map(|folder| folder.trust).collect::<Vec<_>>()
    };
    assert_eq!(decide("trust only"), [Some(true), None]);
    assert_eq!(decide("trust off only"), [Some(false), None]);

    // while a front end is served nothing starts anew
    ask(&world, &["trust", "off", "only", "."]).ok();
    save_chat(&world, "one", json!({}), &["x"], Some(&[]), 1_700_000_000);
    serve(&world, "one", Vec::new(), async |app, front| {
        let here = outer.display();
        front.done(1, &format!("trust only {here}")).await;
        assert_eq!(paths::trust(app, &outer), Some(true));
        front.done(2, "trust off only .").await;
        assert_eq!(paths::trust(app, &outer), Some(false));
        assert_eq!(front.reply(3, "trust").await, (format!("Trusted: {here}\n"), 0));
        let why = "No project folder here or above: in ner";
        front.refused(4, "trust only in ner", why).await;
        assert_eq!(paths::trust(app, &outer), Some(true));
        assert_eq!(paths::trust(app, &inner), Some(false));
    });
}

#[test]
fn the_permission_rules_are_told_by_their_files() {
    let world = World::new();
    let cwd = world.boot().cwd;
    let home = world.boot().user_home;
    let write = |file: PathBuf, permissions: Value| {
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        let settings = json!({"env": {"TOKEN": "s3cret"}, "permissions": permissions, "model": "s3cret"});
        fs::write(file, settings.to_string()).unwrap();
    };
    // the file for the rules of the user is told before there is one
    let file = tilde(&world, &world.boot().home.join("config.json"));
    let none = json!({"file": file, "kind": "own", "grants": true, "rules": []});
    assert_eq!(query(&world, "permissions").value(), json!({"permissions": [none]}));
    let ordered = json!({"action": "shell", "resource": "git *", "effect": "ask"});
    configure(
        &world,
        json!({"permissions": {"allow": ["Bash(npm run *)", "*"], "rules": [ordered]}}),
    );
    write(
        cwd.join(".waja/config.json"),
        json!({"allow": ["Edit"], "deny": ["Bash(x"]}),
    );
    write(
        home.join(".claude/settings.json"),
        json!({"allow": ["Bash"], "deny": ["Bash(rm *)"]}),
    );
    fs::create_dir_all(cwd.join(".claude")).unwrap();
    fs::write(cwd.join(".claude/settings.json"), "{\n\"env\": s3cret").unwrap();
    let own = json!({
        "file": tilde(&world, &world.boot().home.join("config.json")), "kind": "own", "grants": true,
        "rules": [{"effect": "allow", "rule": "Bash(npm run *)"}, {"effect": "ask", "rule": "shell git *"}],
        "skipped": [{"rule": "*", "why": "a pattern for tools cannot allow"}],
    });
    let project = json!({
        "file": tilde(&world, &cwd.join(".waja/config.json")), "kind": "project", "grants": false,
        "rules": [{"effect": "allow", "rule": "Edit"}],
        "skipped": [{"rule": "Bash(x", "why": "a bracket does not end"}],
    });
    let claude = json!({
        "file": "~/.claude/settings.json", "kind": "claude", "grants": false,
        "rules": [{"effect": "deny", "rule": "Bash(rm *)"}],
    });
    let broken = json!({
        "file": tilde(&world, &cwd.join(".claude/settings.json")), "kind": "claude", "grants": false, "rules": [],
        "broken": "line 2, column 8",
    });
    let said = query(&world, "permissions");
    assert!(!said.out.contains("s3cret"), "{}", said.out);
    assert_eq!(said.value(), json!({"permissions": [own, project, claude, broken]}));
    assert!(query(&world, "permissions all").error().contains("as JSON"));
    assert!(query(&world, "permissions []").error().contains("as JSON"));
}

#[test]
fn the_rules_that_a_front_end_sends_are_told_with_those_of_the_files() {
    let world = World::new();
    let file = tilde(&world, &world.boot().home.join("config.json"));
    let own = json!({"file": file, "kind": "own", "grants": true, "rules": []});
    let ordered = json!({"action": "shell", "resource": "git *", "effect": "ask"});
    let lists = json!({"deny": ["Bash(rm  -rf *)", "Bash(x"], "rules": [ordered]});
    let sent = json!({"defaultMode": "auto", "permissions": lists});
    let app = json!({
        "kind": "app", "grants": true,
        "rules": [{"effect": "deny", "rule": "Bash(rm  -rf *)"}, {"effect": "ask", "rule": "shell git *"}],
        "skipped": [{"rule": "Bash(x", "why": "a bracket does not end"}],
    });
    let said = ask(&world, &["query", "permissions", &sent.to_string()]);
    assert_eq!(said.value(), json!({"permissions": [app, own]}));
    // one without rules is not worth a line
    let said = ask(
        &world,
        &["query", "permissions", r#"{"defaultMode":"plan","permissions":{}}"#],
    );
    assert_eq!(said.value(), json!({"permissions": [own]}));
}

/// The user keeps the settings in a place of their own, by a link that an earlier version was given.
#[test]
fn the_file_for_the_rules_of_the_user_is_told_where_it_is_read() {
    let world = World::new();
    let boot = world.boot();
    let kept = boot.user_home.join("dotfiles");
    fs::create_dir_all(&kept).unwrap();
    fs::create_dir_all(boot.home.join("config")).unwrap();
    std::os::unix::fs::symlink(&kept, boot.home.join("config/.waja")).unwrap();
    let file = tilde(&world, &boot.home.join("config/.waja/config.json"));
    assert_eq!(
        query(&world, "permissions").value()["permissions"][0]["file"],
        json!(file)
    );
}

/// A path as the user knows it.
fn tilde(world: &World, path: &Path) -> String {
    match path.strip_prefix(world.boot().user_home) {
        Ok(below) => format!("~/{}", below.display()),
        Err(_) => path.display().to_string(),
    }
}

#[test]
fn a_change_says_nothing_of_folders_that_are_not_decided() {
    let world = World::new();
    save_chat(&world, "one", json!({}), &["x"], None, 1_700_000_000);
    fs::write(world.boot().cwd.join("AGENTS.md"), "rules").unwrap();
    assert!(ask(&world, &["help"]).err.starts_with("Not trusted yet"));
    ask(&world, &["chat", "rename", "one", "New"]).ok();
    give(&world, &["key", "set", "litellm"], &["abc"]).ok();
    ask(&world, &["chat", "delete", "one"]).ok();
    assert_eq!(
        ask(&world, &["chat", "delete", "one"]).error(),
        "Error: No chat with the id 'one'\n"
    );
    assert!(ask(&world, &["key"]).error().starts_with("Error: It is key"));
}

#[test]
fn the_commands_that_change_something_are_in_the_help() {
    let world = World::new();
    let help = ask(&world, &["help"]).out;
    for (command, options) in [
        ("/chat ", "[rename | move | release | schedule | delete]"),
        (
            "/agent ",
            "[save | delete | reset | hide | show | keep | forget | remember | schedule]",
        ),
        ("/key ", "[set]"),
        ("/trust ", "[off | only]"),
    ] {
        let line = help.lines().find(|line| line.contains(command)).expect(command);
        assert!(line.ends_with(options), "{line}");
    }
}

// ---- agents ----

/// An answer that fits the schema of the protocol.
fn answered(said: &Said) -> Value {
    let value = said.value();
    assert_eq!(check(&load(), "query", &value), Ok(()), "{value}");
    value
}

fn done(said: Said) {
    assert_eq!(answered(&said), json!({"ok": {}}));
}

/// What `agent save` reads for an agent of this name.
fn form(name: &str) -> Value {
    json!({"settings": {"v": 1, "name": name, "job": "Sell"}, "instructions": "Be brief."})
}

/// Saves a new agent and gives the answer about it.
fn hire(world: &World, name: &str) -> Value {
    let said = give(world, &["agent", "save"], &[&form(name).to_string()]);
    answered(&said)["agent"].clone()
}

fn id_of(agent: &Value) -> String {
    agent["id"].as_str().unwrap().to_string()
}

fn agent_folder(world: &World, id: &str) -> PathBuf {
    home(world).join("agents").join(id)
}

fn detail(world: &World, id: &str) -> Value {
    answered(&query(world, &format!("agent {id}")))["agent"].clone()
}

fn schedules() -> Value {
    json!([{"when": "daily 09:00", "text": "report", "next": 4_000_000_000_i64}])
}

fn meta_of(world: &World, id: &str) -> Value {
    read_json(&chat_file(world, id, "meta.json"))
}

/// A chat that was said something in, of this agent, with a message for later.
fn agent_chat(world: &World, id: &str, mut meta: Value) {
    meta["schedules"] = schedules();
    let said = [user("hi"), assistant("hello")];
    save_chat(world, id, meta, &["hi"], Some(&said), 1_700_000_000);
}

#[test]
fn deleting_an_agent_leaves_its_chats_to_be_read_and_nothing_to_run() {
    let world = World::new();
    let id = id_of(&hire(&world, "Seller"));
    agent_chat(&world, "a1", json!({"agent": id}));
    agent_chat(&world, "w1", json!({"agent": id, "parent_chat": "a1"}));
    let read = detail(&world, &id);
    assert_eq!((&read["chats"], &read["schedules"]), (&json!(1), &json!(1)));

    done(ask(&world, &["agent", "delete", &id]));
    assert!(!items(&query(&world, "chat a1")).is_empty());
    let meta = meta_of(&world, "a1");
    assert!(meta.get("schedules").is_none(), "{meta}");
    assert_eq!(meta["agent"], json!(id));
    assert!(!agent_folder(&world, &id).exists());

    serve(&world, "a1", vec![], async |_, front| {
        // a turn that cannot begin ends with its error, and no `done`
        let gone = format!("The agent {id} of this chat is gone");
        world.input.push(&encode_to(&ToWaja::Message {
            compose: Default::default(),
            id: 1,
            text: "go on".into(),
            hints: Vec::new(),
        }));
        front
            .until("the refusal", |sent| format!("{sent:?}").contains(&gone))
            .await;
    });
    done(ask(&world, &["chat", "release", "a1"]));
    let meta = meta_of(&world, "a1");
    for field in ["agent", "within", "agent_told"] {
        assert!(meta.get(field).is_none(), "{meta}");
    }
    serve(&world, "a1", vec![chat_text("Waja answers")], async |_, front| {
        front.turn(1, "go on").await;
        let sent = format!("{:?}", front.sent());
        assert!(sent.contains("Waja answers"), "{sent}");
    });
}

#[test]
fn an_agent_is_saved_read_and_saved_again() {
    let world = World::new();
    let saved = hire(&world, "Seller");
    let id = id_of(&saved);
    assert_eq!(saved["instructions"], "Be brief.");
    assert_eq!(saved["folder"], json!(agent_folder(&world, &id)));
    assert_eq!(detail(&world, &id), saved);
    let listed = answered(&query(&world, "agents"))["agents"].clone();
    let own = listed.as_array().unwrap().last().unwrap().clone();
    assert_eq!((&own["id"], &own["builtin"]), (&json!(id), &json!(false)));

    let mut again = form("Buyer");
    again["hash"] = saved["hash"].clone();
    let changed = answered(&give(&world, &["agent", "save", &id], &[&again.to_string()]));
    assert_eq!(changed["agent"]["settings"]["name"], "Buyer");
    let stale = give(&world, &["agent", "save", &id], &[&again.to_string()]);
    assert!(stale.error().contains("changed since it was read"), "{}", stale.error());
    let mut odd = form("Other");
    odd["settings"]["power"] = json!(true);
    let refused = give(&world, &["agent", "save"], &[&odd.to_string()]);
    assert!(refused.error().contains("power"), "{}", refused.error());
    assert!(give(&world, &["agent", "save"], &[]).error().contains("input is empty"));

    // the built-in ones: changed, hidden and given back
    let lead = detail(&world, "lead");
    let mut mine = form("Boss");
    mine["hash"] = lead["hash"].clone();
    let edited = answered(&give(&world, &["agent", "save", "lead"], &[&mine.to_string()]));
    assert_eq!(edited["agent"]["edited"], true);
    done(ask(&world, &["agent", "reset", "lead"]));
    assert_eq!(detail(&world, "lead"), lead);
    done(ask(&world, &["agent", "hide", "lead"]));
    assert_eq!(detail(&world, "lead")["hidden"], true);
    done(ask(&world, &["agent", "show", "lead"]));
    assert_eq!(detail(&world, "lead")["hidden"], false);
}

#[test]
fn a_broken_agent_does_not_hide_the_others() {
    let world = World::new();
    let good = id_of(&hire(&world, "Seller"));
    let bad = id_of(&hire(&world, "Buyer"));
    fs::write(agent_folder(&world, &bad).join("agent.json"), "{not json").unwrap();
    fs::write(agent_folder(&world, &good).join("memory.json"), "nope").unwrap();
    let linked = agent_folder(&world, "linked");
    symlink(agent_folder(&world, &good), &linked).unwrap();

    let listed = answered(&query(&world, "agents"))["agents"].clone();
    let listed = listed.as_array().unwrap();
    let one = |id: &str| listed.iter().find(|agent| agent["id"] == id).unwrap();
    assert!(one(&good).get("broken").is_none());
    assert_eq!(one(&good)["waiting"], 0);
    assert!(one(&bad)["broken"].as_str().unwrap().contains("agent.json"));
    assert_eq!(one(&bad)["settings"]["name"], json!(bad));
    assert_eq!(one(&bad)["settings"]["job"], "");

    assert_eq!(detail(&world, &good)["notes"], json!([]));
    let read = detail(&world, &bad);
    assert_eq!(read["instructions"], "Be brief.");
    assert!(!read["hash"].as_str().unwrap().is_empty());
    let read = detail(&world, "linked");
    assert_eq!((&read["hash"], &read["instructions"]), (&json!(""), &json!("")));
    assert!(read.get("broken").is_some());
    assert!(query(&world, "agent nobody").error().contains("Unknown agent: nobody"));
}

/// Another process that has the chat open while this lives.
fn held_by_another(world: &World, id: &str) -> Rc<App> {
    let (other, _) = launch(world, &[], None, &[], None);
    session::claim(&other, id, false).unwrap();
    other
}

#[test]
fn an_open_chat_keeps_its_agent_from_being_deleted() {
    let world = World::new();
    let id = id_of(&hire(&world, "Seller"));
    agent_chat(&world, "a1", json!({"agent": id}));
    agent_chat(&world, "a2", json!({"agent": id}));
    let _other = held_by_another(&world, "a2");
    let said = ask(&world, &["agent", "delete", &id]);
    assert!(
        said.error()
            .contains("The chat a2 of this agent is open. Close it first"),
        "{}",
        said.error()
    );
    for chat in ["a1", "a2"] {
        assert_eq!(meta_of(&world, chat)["schedules"], schedules());
    }
    assert!(agent_folder(&world, &id).is_dir());
}

#[test]
fn a_running_worker_keeps_its_agent_from_being_deleted() {
    let world = World::new();
    let id = id_of(&hire(&world, "Seller"));
    agent_chat(&world, "a1", json!({"agent": id}));
    agent_chat(&world, "w1", json!({"agent": id, "parent_chat": "other"}));
    let _other = held_by_another(&world, "w1");
    let said = ask(&world, &["agent", "delete", &id]);
    assert!(
        said.error().contains("The chat w1 of this agent is open"),
        "{}",
        said.error()
    );
    assert_eq!(meta_of(&world, "a1")["schedules"], schedules());
    assert!(agent_folder(&world, &id).is_dir());
}

#[test]
fn an_agent_of_waja_is_not_deleted_and_keeps_its_schedules() {
    let world = World::new();
    agent_chat(&world, "a1", json!({"agent": "lead"}));
    let said = ask(&world, &["agent", "delete", "lead"]);
    assert!(said.error().contains("hide it instead"), "{}", said.error());
    assert_eq!(meta_of(&world, "a1")["schedules"], schedules());
    let said = ask(&world, &["agent", "delete", "nobody"]);
    assert!(said.error().contains("Unknown agent: nobody"), "{}", said.error());
}

#[test]
fn a_deleted_agent_is_no_longer_among_the_hidden() {
    let world = World::new();
    let id = id_of(&hire(&world, "Seller"));
    done(ask(&world, &["agent", "hide", &id]));
    done(ask(&world, &["agent", "hide", "lead"]));
    done(ask(&world, &["agent", "delete", &id]));
    assert_eq!(
        read_json(&home(&world).join("agents/hidden.json"))["ids"],
        json!(["lead"])
    );
}

#[test]
fn an_agent_with_hundreds_of_chats_is_deleted() {
    let world = World::new();
    let id = id_of(&hire(&world, "Seller"));
    let chats: Vec<String> = (0..300).map(|n| format!("a{n}")).collect();
    for chat in &chats {
        let meta = json!({"agent": id, "schedules": schedules()});
        save_chat(&world, chat, meta, &[], None, 1_700_000_000);
    }
    done(ask(&world, &["agent", "delete", &id]));
    assert!(!agent_folder(&world, &id).exists());
    for chat in &chats {
        assert!(meta_of(&world, chat).get("schedules").is_none(), "{chat}");
    }
}

#[test]
fn a_released_chat_keeps_no_unattended_work() {
    let world = World::new();
    agent_chat(
        &world,
        "a1",
        json!({"agent": "gone", "within": ["lead"], "agent_told": ["skill:x"]}),
    );
    done(ask(&world, &["chat", "release", "a1"]));
    let meta = meta_of(&world, "a1");
    for field in ["schedules", "agent", "within", "agent_told"] {
        assert!(meta.get(field).is_none(), "{meta}");
    }
}

#[test]
fn a_chat_whose_agent_is_there_is_not_released() {
    let world = World::new();
    let id = id_of(&hire(&world, "Seller"));
    agent_chat(&world, "a1", json!({"agent": id}));
    agent_chat(&world, "w1", json!({"agent": "gone", "parent_chat": "a1"}));
    agent_chat(&world, "plain", json!({}));
    agent_chat(&world, "a2", json!({"agent": "gone"}));
    let refused = |chat: &str, why: &str| {
        let before = meta_of(&world, chat);
        let said = ask(&world, &["chat", "release", chat]);
        assert!(said.error().contains(why), "{chat}: {}", said.error());
        assert_eq!(meta_of(&world, chat), before);
    };
    refused(
        "a1",
        &format!("The agent {id} is there. Release is for a chat whose agent is gone"),
    );
    refused("w1", "worker");
    refused("plain", "no agent");
    let other = held_by_another(&world, "a2");
    refused("a2", "open in another session");
    drop(other);
    done(ask(&world, &["chat", "release", "a2"]));
    // an agent that is there and cannot be used counts as gone
    fs::write(agent_folder(&world, &id).join("agent.json"), "{}").unwrap();
    done(ask(&world, &["chat", "release", "a1"]));
}

#[test]
fn notes_are_kept_forgotten_and_written_by_commands() {
    let world = World::new();
    let id = id_of(&hire(&world, "Seller"));
    let waiting = json!({"v": 1, "kept": {"a": "old"}, "waiting": {"a": "new", "b": "other"}});
    fs::write(agent_folder(&world, &id).join("memory.json"), waiting.to_string()).unwrap();
    assert_eq!(answered(&query(&world, "agents"))["agents"][6]["waiting"], 2);
    let notes = || detail(&world, &id)["notes"].clone();
    let note = |key: &str, value: &str, waiting: bool| json!({"key": key, "value": value, "waiting": waiting});

    // nobody says there what they have read
    let typed = |argv: &[&str]| {
        world.input.set_tty(true);
        let said = ask(&world, argv);
        world.input.set_tty(false);
        said
    };

    done(typed(&["agent", "forget", &id, "a"]));
    assert_eq!(notes(), json!([note("b", "other", true), note("a", "old", false)]));
    done(typed(&["agent", "keep", &id, "b"]));
    done(give(&world, &["agent", "forget", &id, "a"], &[]));
    assert_eq!(notes(), json!([note("b", "other", false)]));
    let line = json!({"key": "c", "value": "mine"}).to_string();
    done(give(&world, &["agent", "remember", &id], &[&line]));
    assert_eq!(notes()[1], note("c", "mine", false));
    let line = json!({"value": "no key"}).to_string();
    done(give(&world, &["agent", "remember", &id], &[&line]));
    assert_eq!(notes().as_array().unwrap().len(), 3);

    for line in [
        "{}",
        r#"{"value": 1}"#,
        r#"{"key": 1, "value": "x"}"#,
        r#"{"key": "--session=x", "value": "x"}"#,
        "hunter2",
    ] {
        let said = give(&world, &["agent", "remember", &id], &[line]);
        assert!(!said.error().contains("hunter2"));
    }
    assert!(typed(&["agent", "keep", &id, "zz"]).error().contains("zz"));
    assert!(typed(&["agent", "keep", &id]).error().contains("agent keep"));
    assert_eq!(notes().as_array().unwrap().len(), 3);
}

/// The page shows what it read a while ago, and the agent may write in the meantime.
#[test]
fn a_note_is_kept_or_dropped_only_as_it_was_read() {
    let world = World::new();
    let id = id_of(&hire(&world, "Seller"));
    let file = agent_folder(&world, &id).join("memory.json");
    let holds = |kept: Value, waiting: Value| {
        fs::write(&file, json!({"v": 1, "kept": kept, "waiting": waiting}).to_string()).unwrap();
    };
    let order = |what: &str, value: &str, waiting: bool| {
        let read = json!({"value": value, "waiting": waiting});
        assert_eq!(check(&load(), "agent_note_read", &read), Ok(()));
        give(&world, &["agent", what, &id, "day"], &[&read.to_string()])
    };
    let refused = |said: Said| {
        let why = said.error();
        assert!(why.contains("The note was changed since it was read"), "{why}");
    };

    // the agent has set it again since the page was drawn
    holds(json!({}), json!({"day": "It is day 30"}));
    let before = fs::read(&file).unwrap();
    refused(order("keep", "It is day 28", true));
    refused(order("forget", "It is day 28", true));
    assert_eq!(fs::read(&file).unwrap(), before);
    done(order("keep", "It is day 30", true));
    assert_eq!(read_json(&file)["kept"], json!({"day": "It is day 30"}));

    // a new one has begun to wait over the kept one that was read
    holds(json!({"day": "It is day 25"}), json!({"day": "It is day 28"}));
    let before = fs::read(&file).unwrap();
    refused(order("forget", "It is day 25", false));
    assert_eq!(fs::read(&file).unwrap(), before);
    done(order("forget", "It is day 28", true));
    done(order("forget", "It is day 25", false));
    assert_eq!(read_json(&file)["kept"], json!({}));

    // the same words, but the user has kept them in another window, or the agent has dropped them
    holds(json!({"day": "It is day 28"}), json!({}));
    refused(order("keep", "It is day 28", true));
    refused(order("forget", "It is day 28", true));
    holds(json!({}), json!({}));
    refused(order("keep", "It is day 28", true));
    refused(order("forget", "It is day 28", false));

    holds(json!({}), json!({"day": "It is day 28"}));
    let before = fs::read(&file).unwrap();
    for line in [
        "",
        "hunter2",
        "[]",
        r#"{"value":"It is day 28"}"#,
        r#"{"value":1,"waiting":true}"#,
    ] {
        for what in ["keep", "forget"] {
            let said = give(&world, &["agent", what, &id, "day"], &[line]);
            assert!(!said.error().contains("hunter2"), "{line}");
        }
    }
    assert_eq!(fs::read(&file).unwrap(), before);
}

#[test]
fn skills_are_listed_for_the_form() {
    let world = World::new();
    for (name, title) in [("one", "First"), ("two", "Second")] {
        let folder = home(&world).join("skills").join(name);
        fs::create_dir_all(&folder).unwrap();
        let text = format!("---\nname: {title}\ndescription: Does {name}.\n---\nBody\n");
        fs::write(folder.join("SKILL.md"), text).unwrap();
    }
    configure(&world, json!({"allowed_skills": ["two"]}));
    assert_eq!(
        answered(&query(&world, "skills")),
        json!({"skills": [{"name": "two", "title": "Second", "description": "Does two.", "yours": true}]})
    );
}

#[test]
fn a_draft_is_one_request_without_tools_and_saves_nothing() {
    let world = World::new();
    configure(
        &world,
        json!({"provider": "test", "model": "m", "providers": {"test": {"url": "http://model.test/v1", "key": "k"}}}),
    );
    let (app, _) = launch(&world, &["query", "draft-agent"], None, &[], None);
    let model = Rc::new(CassetteTransport::new(script(
        "POST",
        "http://model.test/v1/chat/completions",
        vec![chat_text(&format!("  {}\n", "ก".repeat(20_000)))],
    )));
    llm::set_transport(&app, model.clone() as Rc<dyn Transport>);
    let input = json!({"name": "ขาย", "job": "ตอบลูกค้า"});
    assert_eq!(check(&load(), "draft_agent_input", &input), Ok(()));
    world.input.push(&input.to_string());
    world.input.close();
    let said = finish(&world, &app);
    assert_eq!(said.code, 0, "{}", said.err);
    let reply: Value = serde_json::from_str(&said.out).unwrap();
    assert_eq!(check(&load(), "draft_agent_output", &reply), Ok(()));
    // 32 KB, cut between two characters
    assert_eq!(reply, json!({"instructions": "ก".repeat(32 * 1024 / 3)}));
    let requests = model.requests();
    assert_eq!(requests.len(), 1);
    let body = requests[0].body.as_ref().unwrap();
    assert!(
        body.get("tools")
            .is_none_or(|tools| tools.as_array().is_some_and(Vec::is_empty))
    );
    assert!(body["messages"][1]["content"].as_str().unwrap().contains("ตอบลูกค้า"));
    world.input.reopen();
    assert_eq!(query(&world, "chats").answer(), Query::Chats(vec![]));
    assert!(!home(&world).join("agents").exists());
    let said = give(&world, &["query", "draft-agent"], &[r#"{"job": "x"}"#]);
    assert!(said.error().contains("name"), "{}", said.error());
}

#[test]
fn chats_say_whose_they_are() {
    let world = World::new();
    save_chat(&world, "mine", json!({"agent": "lead"}), &["a"], None, 1_700_000_001);
    save_chat(&world, "waja", json!({}), &["b"], None, 1_700_000_000);
    let listed = answered(&query(&world, "chats"))["chats"].clone();
    assert_eq!(listed[0]["agent"], "lead");
    assert!(listed[1].get("agent").is_none());
}

#[test]
fn a_broken_agent_that_could_only_read_is_not_shown_as_one_that_may_write() {
    let world = World::new();
    let id = id_of(&hire(&world, "Seller"));
    let file = agent_folder(&world, &id).join("agent.json");
    let settings = |text: &str| {
        fs::write(&file, text).unwrap();
        let read = detail(&world, &id);
        assert!(read.get("broken").is_some(), "{read}");
        let listed = answered(&query(&world, "agents"))["agents"][6].clone();
        assert_eq!(listed["settings"], read["settings"]);
        read["settings"].clone()
    };
    // what can still be read of it is shown
    let read = settings(r#"{"v":1,"name":"Ann","job":"Look","files":"read","power":true}"#);
    assert_eq!(
        (&read["name"], &read["job"], &read["files"]),
        (&json!("Ann"), &json!("Look"), &json!("read"))
    );
    let own = id.as_str();
    for (text, name) in [
        ("{not json", own),
        (r#"{"v":1,"name":"Ann","files":"raed"}"#, "Ann"),
        (r#"{"v":2}"#, own),
        ("[]", own),
    ] {
        let read = settings(text);
        assert_eq!(
            (&read["name"], &read["job"], &read["files"]),
            (&json!(name), &json!(""), &json!("read")),
            "{text}"
        );
    }
}

/// The form of a broken agent is filled from this, and saving it must loosen nothing without a word.
#[test]
fn one_bad_field_takes_no_other_with_it_and_loosens_nothing() {
    let world = World::new();
    let id = id_of(&hire(&world, "Seller"));
    let shown = |text: &str| {
        fs::write(agent_folder(&world, &id).join("agent.json"), text).unwrap();
        let read = detail(&world, &id);
        assert!(read.get("broken").is_some(), "{text}: {read}");
        read["settings"].clone()
    };
    let rights = |of: &Value| json!([of["files"], of["approve"], of["skills"], of["memory"]]);

    // every field but the one that the reason names
    let text = r#"{"v":1,"name":"Ann","job":"sums","files":"edit","approve":"plan","skills":[],"memory":false,
        "look":{"face":"cat","color":"leaf"},"model":{"id":"m","effort":"low"},"apps":{"a":{"b":"off"}},"steps":0}"#;
    let read = shown(text);
    let mut wanted: Value = serde_json::from_str(text).unwrap();
    wanted["steps"] = Value::Null;
    assert_eq!(read, wanted);

    let strict = json!(["read", "plan", [], false]);
    for (text, wanted) in [
        // a misspelled one may be any of those that are missing
        (
            r#"{"v":1,"name":"Ann","files":"edit","aprove":"plan"}"#,
            json!(["edit", "plan", [], false]),
        ),
        (
            r#"{"v":1,"name":"Ann","skils":[],"memory":true}"#,
            json!(["read", "plan", [], true]),
        ),
        (
            r#"{"v":1,"name":"Ann","model":{"id":"m","files":"read"}}"#,
            strict.clone(),
        ),
        // also within a field that cannot be read itself
        (
            r#"{"v":1,"name":"Ann","model":{"id":3,"files":"read"}}"#,
            strict.clone(),
        ),
        (
            r#"{"v":1,"name":"Ann","look":{"face":"No face","skills":[]}}"#,
            strict.clone(),
        ),
        (
            r#"{"v":1,"name":"Ann","model":{"id":3}}"#,
            json!(["edit", "", null, true]),
        ),
        // one whose value cannot be read is not taken for one that is missing
        (
            r#"{"v":1,"name":"Ann","approve":"paln"}"#,
            json!(["edit", "plan", null, true]),
        ),
        (r#"{"v":1,"name":"Ann","skills":"pdf"}"#, json!(["edit", "", [], true])),
        (
            r#"{"v":1,"name":"Ann","memory":"no"}"#,
            json!(["edit", "", null, false]),
        ),
        (
            r#"{"v":1,"name":"Ann","files":"raed"}"#,
            json!(["read", "", null, true]),
        ),
        // nothing here says that something was restricted
        (r#"{"name":"Ann","steps":0}"#, json!(["edit", "", null, true])),
        ("{}", json!(["edit", "", null, true])),
        // what another version means by its fields is not known
        (r#"{"v":2,"name":"Ann"}"#, strict.clone()),
        ("{not json", strict.clone()),
        ("[]", strict),
    ] {
        assert_eq!(rights(&shown(text)), wanted, "{text}");
    }
    assert_eq!(shown(r#"{"name":"Ann","steps":0}"#)["name"], "Ann");
    assert_eq!(shown(r#"{"v":1,"name":"a@b","job":"sums"}"#)["name"], json!(id));
}

#[test]
fn a_broken_agent_that_may_write_was_not_restricted_by_its_file() {
    let world = World::new();
    let id = id_of(&hire(&world, "Seller"));
    let folder = agent_folder(&world, &id);
    let shown = || {
        let read = detail(&world, &id);
        (read.get("broken").is_some(), read["settings"]["files"].clone())
    };
    let cases = [
        (r#"{"v":1,"name":"Ann","fiels":"read"}"#, true, "read"),
        (r#"{"v":1,"name":"Ann","files":3}"#, true, "read"),
        (r#"{"v":1,"name":"Ann","files":null}"#, true, "read"),
        (r#"{"v":1,"name":"Ann","power":true}"#, true, "read"),
        (r#"{"v":1,"name":"Ann","files":"edit","power":true}"#, true, "edit"),
        (r#"{"name":"Ann","steps":0}"#, true, "edit"),
        // one that can be used means what it always meant
        (r#"{"v":1,"name":"Ann"}"#, false, "edit"),
    ];
    for (text, broken, files) in cases {
        fs::write(folder.join("agent.json"), text).unwrap();
        assert_eq!(shown(), (broken, json!(files)), "{text}");
    }
    // one of Waja, whose settings are those of the program
    let lead = agent_folder(&world, "lead");
    fs::create_dir_all(&lead).unwrap();
    fs::write(lead.join("AGENT.md"), [0xff]).unwrap();
    let read = detail(&world, "lead");
    assert!(read.get("broken").is_some(), "{read}");
    assert_eq!(read["settings"]["files"], "edit");
}

#[test]
fn a_chat_is_released_when_only_one_who_called_its_agent_is_gone() {
    let world = World::new();
    let id = id_of(&hire(&world, "Seller"));
    agent_chat(&world, "a1", json!({"agent": id, "within": ["gone"]}));
    done(ask(&world, &["chat", "release", "a1"]));
    assert!(meta_of(&world, "a1").get("agent").is_none());
}

#[test]
fn a_chat_that_goes_while_its_agent_is_deleted_does_not_stop_it() {
    let world = World::new();
    let id = id_of(&hire(&world, "Seller"));
    let chats: Vec<String> = (100..400).map(|n| format!("a{n}")).collect();
    for chat in &chats {
        let meta = json!({"agent": id, "schedules": schedules()});
        save_chat(&world, chat, meta, &[], None, 1_700_000_000);
    }
    let first = chat_file(&world, "a100", "meta.json");
    let last = chat_file(&world, "a399", "meta.json");
    // another program, which deletes the last chat once the deletion has begun
    let other = std::thread::spawn(move || {
        while fs::read_to_string(&first).unwrap().contains("schedules") {
            std::thread::yield_now();
        }
        fs::remove_file(&last).unwrap();
    });
    done(ask(&world, &["agent", "delete", &id]));
    other.join().unwrap();
    assert!(!agent_folder(&world, &id).exists());
}

#[test]
fn a_chat_tells_who_holds_it() {
    let world = World::new();
    for id in ["mine", "kept", "stale", "nobody"] {
        save_chat(&world, id, json!({}), &["hi"], Some(&[user("hi")]), 1_800_000_000);
    }
    let (terminal, _) = launch(&world, &[], None, &[], None);
    session::claim(&terminal, "mine", false).unwrap();
    let (keeper, _) = launch(&world, &[], None, &[], None);
    session::claim(&keeper, "kept", false).unwrap();
    session::held_by_keeper(&keeper).unwrap();
    // a keeper that crashed leaves its word behind, and nobody holds the chat
    fs::write(home(&world).join("locks/stale.lock"), "keeper").unwrap();
    let holders = || -> BTreeMap<String, (bool, Option<String>)> {
        let Ok(Query::Chats(chats)) = decode_query(query(&world, "chats").out.trim()) else {
            panic!("the chats")
        };
        chats.into_iter().map(|c| (c.id, (c.open, c.holder))).collect()
    };
    let told = holders();
    assert_eq!(told["mine"], (true, Some("terminal".into())));
    assert_eq!(told["kept"], (true, Some("keeper".into())));
    assert_eq!(told["stale"], (false, None));
    assert_eq!(told["nobody"], (false, None));
    // the next one that takes the chat is not taken for the one that left the word
    let (next, _) = launch(&world, &[], None, &[], None);
    session::claim(&next, "stale", false).unwrap();
    assert_eq!(holders()["stale"], (true, Some("terminal".into())));
}

#[test]
fn until_is_a_number_of_messages() {
    let world = World::new();
    let messages = [user("one"), assistant("1"), user("two"), assistant("2")];
    save_chat(&world, "c", json!({}), &["one"], Some(&messages), 1_800_000_000);
    let items = |what: &str| match decode_query(query(&world, what).out.trim()) {
        Ok(Query::Chat(told)) => told.items.len(),
        other => panic!("{what}: {other:?}"),
    };
    let counts = [0, 1, 2, 3, 4, 5].map(|n| items(&format!("chat c until={n}")));
    assert_eq!(counts, [0, 1, 2, 3, 4, 4]);
    for bad in ["until=", "until=-1", "until=x", "until", "2", "until=1 until=2"] {
        let said = query(&world, &format!("chat c {bad}"));
        assert_ne!(said.code, 0, "{bad}");
        assert!(said.out.is_empty() && !said.err.is_empty(), "{bad}");
    }
}

// ---- schedules ----

/// The answer of `query schedules`, each item as its chat, time, and text.
fn planned(world: &World) -> Vec<(String, String, String)> {
    let value = answered(&query(world, "schedules"));
    let items = value["schedules"].as_array().unwrap().iter();
    let part = |item: &Value, name: &str| item[name].as_str().unwrap().to_string();
    items
        .map(|item| (part(item, "chat"), part(item, "when"), part(item, "text")))
        .collect()
}

fn plan(chat: &str, when: &str, text: &str) -> (String, String, String) {
    (chat.into(), when.into(), text.into())
}

#[test]
fn the_schedules_of_all_chats_are_told_the_next_one_first() {
    let world = World::new();
    assert_eq!(planned(&world), []);
    let entry = |when: &str, text: &str, next: i64| json!({"when": when, "text": text, "next": next});
    let chat = |id: &str, meta: Value| save_chat(&world, id, meta, &["the last\nwords"], Some(&[user("hi")]), 1);
    chat(
        "a",
        json!({"schedules": [entry("daily 09:00", "late", 300), entry("at 08:00", "soon", 100)]}),
    );
    chat(
        "b",
        json!({"agent": "lead", "title": "Named", "schedules": [entry("every 5m", "middle", 200)]}),
    );
    chat("none", json!({}));
    chat(
        "worker",
        json!({"parent_chat": "a", "schedules": [entry("every 5m", "never", 1)]}),
    );
    let keeper = json!({"v": 1, "chats": {"a": {
        "missed": {"at": 90, "why": "terminal"}, "last": {"at": 80, "tokens": 7}}}});
    fs::write(home(&world).join("keeper.json"), keeper.to_string()).unwrap();
    let before = tree(&home(&world));
    let value = answered(&query(&world, "schedules"));
    let seen = |chat: &str, more: Value| {
        let mut item = json!({"chat": chat, "title": "the last words", "cwd": "/work"});
        item.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        item
    };
    let on = |at: i64| {
        let t = local_time(at);
        format!(
            "{:04}-{:02}-{:02} {:02}:{:02}",
            t.year, t.month, t.day, t.hour, t.minute
        )
    };
    let missed = json!({"at": 90, "why": "terminal", "on": on(90)});
    let last = json!({"at": 80, "tokens": 7});
    let a = |when: &str, text: &str, next: i64| {
        let more = json!({"title": "the last", "when": when, "text": text, "next": next, "on": on(next),
            "missed": missed, "last": last});
        seen("a", more)
    };
    assert_eq!(
        value["schedules"],
        json!([
            a("at 08:00", "soon", 100),
            seen(
                "b",
                json!({"title": "Named", "agent": "lead", "when": "every 5m", "text": "middle", "next": 200,
                    "on": on(200)})
            ),
            a("daily 09:00", "late", 300),
        ])
    );
    assert_eq!(tree(&home(&world)), before, "it only reads");
}

#[test]
fn the_list_tells_how_the_app_had_a_chat_last() {
    let world = World::new();
    for id in ["asks", "auto", "never", "odd"] {
        save_chat(&world, id, json!({}), &["x"], Some(&[user("a")]), 1);
    }
    let used = |every: bool| json!({"every": every, "permissions": waja_protocol::Permissions::default().json()});
    let keeper = json!({"v": 1, "chats": {
        "asks": used(true), "auto": used(false), "odd": {"every": false, "permissions": {"mode": "later"}}}});
    fs::write(home(&world).join("keeper.json"), keeper.to_string()).unwrap();
    let told = answered(&query(&world, "chats"));
    let mode = |id: &str| {
        let chats = told["chats"].as_array().unwrap();
        chats.iter().find(|chat| chat["id"] == id).unwrap()["mode"].clone()
    };
    assert_eq!((mode("asks"), mode("auto")), (json!("default"), json!("auto")));
    // a round of these would ask before it changes anything
    assert_eq!((mode("never"), mode("odd")), (Value::Null, Value::Null));
}

#[test]
fn a_schedule_is_added_to_a_chat_and_taken_away() {
    let world = World::new();
    save_chat(
        &world,
        "one",
        json!({"title": "T"}),
        &["x"],
        Some(&[user("a")]),
        1_700_000_000,
    );
    let change = |what: Value| give(&world, &["chat", "schedule", "one"], &[&what.to_string()]);
    done(change(json!({"add": {"when": "every 30m", "text": " check "}})));
    done(change(json!({"add": {"when": "daily 09:00", "text": "report"}})));
    let next = meta_of(&world, "one")["schedules"][0]["next"].as_i64().unwrap();
    assert_eq!(next, world.clock.get() + 1800);
    let mut all = planned(&world);
    all.sort();
    assert_eq!(
        all,
        [plan("one", "daily 09:00", "report"), plan("one", "every 30m", "check")]
    );
    let before = tree(&home(&world).join("chats"));
    for (what, why) in [
        (json!({"add": {"when": "every 0m", "text": "x"}}), "every 30m"),
        (json!({"add": {"when": "every 5m", "text": "/clear"}}), "every 30m"),
        (json!({"add": {"when": "every 5m"}}), "It is"),
        (json!({"remove": {"when": "every 5m", "text": "check"}}), "no such"),
        (json!({}), "It is"),
        (json!([]), "It is"),
    ] {
        let said = change(what.clone());
        assert!(said.error().contains(why), "{what}: {}", said.error());
    }
    assert!(
        give(&world, &["chat", "schedule", "one"], &["no"])
            .error()
            .contains("not JSON")
    );
    assert!(
        give(&world, &["chat", "schedule", "two"], &["{}"])
            .error()
            .contains("No chat")
    );
    assert!(
        ask(&world, &["chat", "schedule", "one", "more"])
            .error()
            .contains("chat schedule")
    );
    assert_eq!(tree(&home(&world).join("chats")), before);
    done(change(json!({"remove": {"when": "every 30m", "text": "check"}})));
    assert_eq!(planned(&world), [plan("one", "daily 09:00", "report")]);
    done(change(json!({"remove": {"when": "daily 09:00", "text": "report"}})));
    assert_eq!(meta_of(&world, "one").get("schedules"), None);
}

#[test]
fn a_schedule_is_not_set_in_a_chat_that_is_open() {
    let world = World::new();
    save_chat(&world, "busy", json!({}), &["x"], Some(&[user("a")]), 1);
    save_chat(
        &world,
        "worker",
        json!({"parent_chat": "busy"}),
        &["x"],
        Some(&[user("a")]),
        1,
    );
    let add = json!({"add": {"when": "every 30m", "text": "check"}}).to_string();
    let (other, _) = launch(&world, &[], None, &[], None);
    session::claim(&other, "busy", false).unwrap();
    let said = give(&world, &["chat", "schedule", "busy"], &[&add]);
    assert_eq!(said.error(), "Error: The chat busy is open in another session\n");
    let said = give(&world, &["chat", "schedule", "worker"], &[&add]);
    assert!(said.error().contains("one of a worker"), "{}", said.error());
    assert_eq!(planned(&world), []);
}

#[test]
fn a_schedule_of_an_agent_has_a_chat_of_its_own() {
    let world = World::new();
    let work = home(&world).parent().unwrap().join("work");
    fs::create_dir_all(&work).unwrap();
    let cwd = work.to_str().unwrap();
    let form = json!({"cwd": cwd, "when": "daily 09:00", "text": "Write the report\nof today"});
    let value = answered(&give(&world, &["agent", "schedule", "lead"], &[&form.to_string()]));
    let made = value["schedules"].as_array().unwrap();
    assert_eq!(made.len(), 1);
    let id = made[0]["chat"].as_str().unwrap();
    assert_eq!((&made[0]["agent"], &made[0]["cwd"]), (&json!("lead"), &json!(cwd)));
    assert_eq!(made[0]["title"], "Write the report");
    let meta = meta_of(&world, id);
    assert_eq!((&meta["agent"], &meta["cwd"]), (&json!("lead"), &json!(cwd)));
    assert_eq!(planned(&world), [plan(id, "daily 09:00", "Write the report\nof today")]);
    // it can be opened
    let (app, _) = launch(&world, &[], None, &[], None);
    chat::load(&app, id, false).unwrap();
    assert_eq!(waja_ext::agents::current(&app).unwrap().unwrap().id, "lead");
    drop(app);

    let chats = tree(&home(&world).join("chats"));
    let bad = |name: &str, value: Value| {
        let mut form = form.clone();
        form[name] = value;
        form.to_string()
    };
    for (agent, input, why) in [
        ("nobody", form.to_string(), "Unknown agent"),
        ("lead", bad("when", json!("now")), "every 30m"),
        ("lead", bad("text", json!("")), "every 30m"),
        ("lead", bad("cwd", json!("/not/there")), "is not there"),
        ("lead", bad("cwd", json!("work")), "is not there"),
        ("lead", bad("cwd", json!(1)), "It is"),
    ] {
        let said = give(&world, &["agent", "schedule", agent], &[&input]);
        assert!(said.error().contains(why), "{input}: {}", said.error());
    }
    assert_eq!(
        tree(&home(&world).join("chats")),
        chats,
        "nothing is left of what was refused"
    );
}

// ---- the apps ----

#[test]
fn apps_are_listed_set_and_taken_out_with_commands() {
    let world = World::new();
    configure(
        &world,
        json!({"mcp": {"servers": {"box": {"url": "https://box.test/mcp", "title": "Box"}}}}),
    );
    let Query::Apps(all) = query(&world, "apps").answer() else {
        panic!("no apps")
    };
    assert!(all.iter().any(|app| app.id == "notion" && app.builtin));
    assert_eq!(
        all.last().map(|app| (app.id.as_str(), app.title.as_str())),
        Some(("box", "Box"))
    );
    let detail = |said: &Said| match said.answer() {
        Query::App(detail) => *detail,
        other => panic!("{other:?}"),
    };
    assert_eq!(detail(&query(&world, "app box")).other, Level::Ask);

    let set = json!({"tools": {"drop": "off"}, "other": "allow"}).to_string();
    let now = detail(&give(&world, &["app", "set", "box"], &[&set]));
    assert_eq!(now, detail(&query(&world, "app box")));
    assert_eq!(now.other, Level::Allow);
    assert_eq!(give(&world, &["app", "disconnect", "box"], &[]).answer(), Query::Ok {});
    assert!(query(&world, "app box").error().contains("There is no app box"));

    for (argv, input, why) in [
        (&["app"][..], "", "It is app connect"),
        (&["app", "sell", "sk-secret"], "", "It is app connect"),
        (&["app", "connect", "a", "sk-secret"], "", "It is app connect"),
        (
            &["app", "connect", "github"],
            r#"{"token":"sk-secret"}"#,
            "give an object",
        ),
        (
            &["app", "connect", "github"],
            r#"{"key":["sk-secret"]}"#,
            "give an object",
        ),
        (&["app", "connect", "github"], "sk-secret", "not JSON"),
        (&["app", "connect", "github"], r#"{"key":""}"#, "one line"),
        (&["app", "connect"], "{}", "needs an address"),
        (&["app", "set", "notion"], "{}", "not connected"),
        (&["app", "set", "box"], r#"{"other":"always"}"#, "allow, ask or off"),
        (&["app", "refresh", "box"], "", "not connected"),
        (&["query", "app"], "", "needs the id"),
        (&["query", "apps", "all"], "", "takes nothing more"),
    ] {
        let lines = [input];
        let said = give(&world, argv, if input.is_empty() { &[] } else { &lines });
        assert!(said.error().contains(why), "{argv:?}: {}", said.error());
        assert!(!said.err.contains("secret"), "{}", said.err);
    }
}

// ---- packages and skills ----

fn library(said: &Said) -> Vec<LibraryItem> {
    match said.answer() {
        Query::Library(items) => items,
        other => panic!("{other:?}"),
    }
}

fn checked(said: &Said) -> Checked {
    match said.answer() {
        Query::Checked(checked) => *checked,
        other => panic!("{other:?}"),
    }
}

fn skill(said: &Said) -> SkillDetail {
    match said.answer() {
        Query::Skill(detail) => *detail,
        other => panic!("{other:?}"),
    }
}

/// A folder with a skill that has a script.
fn package(world: &World, name: &str) -> PathBuf {
    let folder = world.boot().user_home.join(name);
    fs::create_dir_all(folder.join("scripts")).unwrap();
    fs::write(
        folder.join("SKILL.md"),
        "---\nname: Bills\ndescription: Read bills.\n---\nRead.",
    )
    .unwrap();
    fs::write(folder.join("scripts/read.py"), "print(1)\n").unwrap();
    folder
}

#[test]
fn what_the_user_wrote_comes_on_the_input() {
    let world = World::new();
    let folder = package(&world, "my skills/for bills");
    let source = json!({"source": folder}).to_string();
    let said = give(&world, &["library", "check"], &[&source]);
    answered(&said);
    let found = checked(&said);
    assert_eq!((found.name.as_str(), found.files.len()), ("bills", 2));
    assert!(found.files[1].runs);
    assert_eq!(
        library(&query(&world, "library"))
            .iter()
            .filter(|item| item.installed)
            .count(),
        0
    );

    let few = home(&world).join("agents/few");
    fs::create_dir_all(&few).unwrap();
    fs::write(few.join("agent.json"), r#"{"v":1,"name":"Few","skills":[]}"#).unwrap();
    let add = json!({"hash": found.hash, "agents": ["few"]}).to_string();
    let said = give(&world, &["library", "add", &found.number], &[&add]);
    answered(&said);
    let added = library(&said);
    assert_eq!(added.len(), 1);
    assert_eq!((added[0].id.as_str(), added[0].installed), ("skill/bills", true));
    let Query::Agent(agent) = query(&world, "agent few").answer() else {
        panic!("no agent")
    };
    assert_eq!(agent.item.settings.skills, Some(vec!["bills".to_string()]));

    let now = skill(&query(&world, "skill bills"));
    assert_eq!((now.text.as_str(), now.item.yours), ("Read.", true));
    let form = json!({"title": "Bills", "says": "Mine.", "text": "Read all.", "hash": now.hash}).to_string();
    let said = give(&world, &["skill", "save", "bills"], &[&form]);
    answered(&said);
    assert_eq!(skill(&said), skill(&query(&world, "skill bills")));
    let again = checked(&give(&world, &["library", "check"], &[r#"{"id":"skill/bills"}"#]));
    assert!(again.edited && again.replaces.as_deref() == Some("skill/bills"));
    assert_eq!(library(&give(&world, &["library", "news"], &[])), []);

    assert_eq!(
        give(&world, &["library", "remove", "skill/bills"], &[]).answer(),
        Query::Ok {}
    );
    assert!(query(&world, "skill bills").error().contains("Unknown skill: bills"));
}

#[test]
fn a_whole_agent_is_added_updated_and_deleted_with_commands() {
    let world = World::new();
    let folder = world.boot().user_home.join("bills");
    fs::create_dir_all(&folder).unwrap();
    let settings = r#"{"v":1,"name":"Bills","job":"Read bills","apps":{"notion":{}}}"#;
    fs::write(folder.join("agent.json"), settings).unwrap();
    fs::write(folder.join("AGENT.md"), "Read.\n").unwrap();
    let source = json!({"source": folder}).to_string();
    let found = checked(&give(&world, &["library", "check"], &[&source]));
    assert_eq!(
        (found.title.as_str(), &found.apps[..]),
        ("Bills", &["notion".to_string()][..])
    );
    let add = json!({"hash": found.hash, "files": "read"}).to_string();
    let added = library(&give(&world, &["library", "add", &found.number], &[&add]));
    let [item] = &added[..] else { panic!("{added:?}") };
    assert_eq!((item.title.as_str(), item.installed), ("Bills", true));
    let Query::Agent(agent) = query(&world, &format!("agent {}", item.name)).answer() else {
        panic!("no agent")
    };
    assert_eq!(
        (agent.item.settings.files, agent.item.settings.apps.len()),
        (Files::Read, 0)
    );

    fs::write(folder.join("AGENT.md"), "Read all.\n").unwrap();
    let again = json!({"id": item.id}).to_string();
    let found = checked(&give(&world, &["library", "check"], &[&again]));
    assert_eq!((found.replaces.as_deref(), found.edited), (Some(&*item.id), false));
    let add = json!({"hash": found.hash}).to_string();
    answered(&give(&world, &["library", "add", &found.number], &[&add]));
    let Query::Agent(now) = query(&world, &format!("agent {}", item.name)).answer() else {
        panic!("no agent")
    };
    assert_eq!(
        (&*now.instructions, now.item.settings),
        ("Read all.\n", agent.item.settings)
    );

    let said = give(&world, &["library", "remove", &item.id], &[]);
    assert!(said.error().contains("agent delete"), "{}", said.error());
    assert_eq!(ask(&world, &["agent", "delete", &item.name]).answer(), Query::Ok {});
    assert!(!library(&query(&world, "library")).iter().any(|item| item.installed));
}

#[test]
fn a_skill_is_written_and_deleted_with_commands() {
    let world = World::new();
    let form = json!({"title": "อ่าน บิล", "says": "เมื่อมีบิล", "text": "อ่าน\nแล้วสรุป"}).to_string();
    let made = skill(&give(&world, &["skill", "save"], &[&form]));
    assert_eq!(
        (made.item.title.as_str(), made.text.as_str()),
        ("อ่าน บิล", "อ่าน\nแล้วสรุป")
    );
    let Query::Skills(all) = query(&world, "skills").answer() else {
        panic!("no skills")
    };
    assert_eq!(all, std::slice::from_ref(&made.item));
    // a folder that the user named by hand
    let folder = home(&world).join("skills");
    fs::rename(folder.join(&made.item.name), folder.join("My Bills")).unwrap();
    assert_eq!(skill(&query(&world, "skill My Bills")).text, made.text);
    assert_eq!(
        give(&world, &["skill", "delete", "My Bills"], &[]).answer(),
        Query::Ok {}
    );
    let Query::Skills(all) = query(&world, "skills").answer() else {
        panic!("no skills")
    };
    assert!(all.is_empty());
}

#[test]
fn a_wrong_command_for_packages_and_skills_says_what_it_is() {
    let world = World::new();
    for (argv, input, why) in [
        (&["library"][..], "", "It is library check"),
        (
            &["library", "check", "https://sk-secret@github.com/a/b"],
            "",
            "It is library check",
        ),
        (&["library", "check"], "{}", "To check a package give"),
        (
            &["library", "check"],
            r#"{"source":["sk-secret"]}"#,
            "To check a package give",
        ),
        (
            &["library", "check"],
            r#"{"source":"https://sk-secret@github.com/a/b"}"#,
            "Give a link such as",
        ),
        (
            &["library", "check"],
            r#"{"source":"/not/there"}"#,
            "There is no folder /not/there",
        ),
        (
            &["library", "check"],
            r#"{"id":"skill/none"}"#,
            "Unknown package: skill/none",
        ),
        (&["library", "add", "0123456789abcdef"], r#"{"hash":"a"}"#, "too old"),
        (&["library", "add", "../../x"], r#"{"hash":"a"}"#, "too old"),
        (&["library", "add", "0123456789abcdef"], "{}", "library add"),
        (&["library", "remove", "skill/none"], "", "Unknown package"),
        (&["skill"], "", "It is skill save"),
        (&["skill", "delete"], "", "It is skill save"),
        (&["skill", "delete", "none"], "", "Unknown skill: none"),
        (
            &["skill", "save"],
            r#"{"title":"","says":"","text":""}"#,
            "A skill needs a name",
        ),
        (&["query", "skill"], "", "needs the name"),
        (&["query", "library", "all"], "", "takes nothing more"),
    ] {
        let lines = [input];
        let said = give(&world, argv, if input.is_empty() { &[] } else { &lines });
        assert!(said.error().contains(why), "{argv:?}: {}", said.error());
        assert!(!said.err.contains("secret"), "{}", said.err);
    }
}
