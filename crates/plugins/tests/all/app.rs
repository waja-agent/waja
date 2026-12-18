//! The command `query`: what a front end shows, as one line of JSON. It only reads.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, UNIX_EPOCH};

use futures_util::future::LocalBoxFuture;
use serde_json::{Value, json};
use waja_ai::Transport;
use waja_ai_replay::{CassetteTransport, chat_text, chat_tool_calls, script, status};
use waja_core::boot::{self, Table};
use waja_core::config::Settings;
use waja_core::hooks::Setup;
use waja_core::testing::{World, run};
use waja_core::{App, kernel};
use waja_ext::tools::{self, Tool, ToolResult};
use waja_ext::{chat, llm, session};
use waja_protocol::{FolderItem, Item, KeyState, Query, decode_query};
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
    let folder = home(world).join("config/.waja");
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
    Item::Assistant { text: text.into() }
}

fn step(tool: &str, text: &str, output: &str) -> Item {
    Item::Step {
        tool: tool.into(),
        text: text.into(),
        output: output.into(),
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
            {"id": "older", "title": "the last", "cwd": "/work/a", "updated": 1_700_000_000, "open": true},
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
    assert_eq!(
        said.value(),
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
    for hidden in ["Background", "Model changed", "section", "base64"] {
        assert!(!said.out.contains(hidden), "{hidden}: {}", said.out);
    }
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
fn echo_tool(_app: &App, _args: Settings) -> LocalBoxFuture<'_, Result<ToolResult>> {
    Box::pin(async { Ok(ToolResult::text("one")) })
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
        [said_user("go"), step("echo", "echo one", "one"), said_assistant("done")]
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
    let project = fs::canonicalize(world.dir.path()).unwrap().join("work");
    fs::write(project.join("AGENTS.md"), "rules").unwrap();
    fs::write(
        home(&world).join("trust.json"),
        json!({project.to_str().unwrap(): true}).to_string(),
    )
    .unwrap();
    let schema = load();
    for what in ["chats", "chat one", "providers", "setup", "folder", "models"] {
        let mut argv = vec!["query"];
        argv.extend(what.split_whitespace());
        let (app, _) = launch(&world, &argv, None, &[], None);
        serve_models(&app, 200, r#"{"data": [{"id": "x"}]}"#);
        let said = finish(&world, &app);
        let value = said.value();
        assert_eq!(check(&schema, "query", &value), Ok(()), "{what}: {}", said.out);
        let kind = what.split(' ').next().unwrap();
        assert!(value.get(kind).is_some(), "{what}: {value}");
    }
}

/// Every file under `dir`: its kind, bytes and time of change, by path.
fn tree(dir: &Path) -> BTreeMap<PathBuf, (bool, Vec<u8>, std::time::SystemTime)> {
    fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<PathBuf, (bool, Vec<u8>, std::time::SystemTime)>) {
        for entry in fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            let meta = fs::metadata(&path).unwrap();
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
        assert!(path.starts_with("app"), "{} is new", path.display());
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
    use std::os::unix::fs::PermissionsExt;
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
