//! What the user has set for the tools of an app, and that it holds wherever a tool is called.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

use serde_json::{Value, json};
use waja_ai_replay::{Reply, chat_text};
use waja_core::App;
use waja_core::hooks::Setup;
use waja_core::testing::run;
use waja_ext::apps::{self, Apps, Shipped};
use waja_ext::gate::{self, Allow, Reason};
use waja_ext::{agents, chat, tools};
use waja_protocol::{Level, PermissionMode, Permissions};
use waja_util::Result;

use crate::support::{T, agent, start};

const HERE: &str = "https://a.test/mcp";

/// What Waja knows of one app, in these tests.
fn known() -> Vec<Shipped> {
    vec![Shipped {
        id: "notion".into(),
        url: HERE.into(),
        reads: vec!["find".into()],
        ..Default::default()
    }]
}

fn read(text: &str) -> Apps {
    Apps::parse(text, known()).unwrap()
}

fn begin() -> T {
    start(vec![], json!({}), None)
}

#[test]
fn a_level_counts_only_for_the_address_it_was_set_for() {
    let apps = read(
        r#"{"v":1,"apps":{"notion":{"at":"https://a.test/mcp","levels":{"find":"allow","drop":"off"},"other":"allow"}}}"#,
    );
    assert_eq!(apps.level("notion", HERE, "find"), Level::Allow);
    assert_eq!(apps.level("notion", HERE, "drop"), Level::Off);
    assert_eq!(apps.level("notion", HERE, "new-one"), Level::Allow);
    assert_eq!(apps.other("notion", HERE), Level::Allow);
    for tool in ["find", "drop", "new-one"] {
        assert_eq!(apps.level("notion", "https://b.test/mcp", tool), Level::Ask, "{tool}");
        assert_eq!(apps.level("linear", HERE, tool), Level::Ask, "{tool}");
    }
}

#[test]
fn without_a_file_every_tool_is_asked_for() {
    let t = begin();
    let apps = Apps::read(&t.app).unwrap();
    assert_eq!(apps.level("notes", "https://notes.test/mcp", "find"), Level::Ask);
    assert_eq!(apps.other("notes", "https://notes.test/mcp"), Level::Ask);
    assert!(!t.app.home().join("apps.json").exists(), "reading writes nothing");
}

#[test]
fn what_waja_knows_to_read_is_allowed_at_its_own_address_only() {
    let apps = read(r#"{"v":1,"apps":{}}"#);
    assert_eq!(apps.level("notion", HERE, "find"), Level::Allow);
    assert!(apps.reads("notion", HERE, "find"));
    assert_eq!(apps.level("notion", HERE, "drop"), Level::Ask);
    assert!(!apps.reads("notion", HERE, "drop"));
    // the same name leads somewhere else, or the same place has another name
    for (name, address) in [("notion", "https://b.test/mcp"), ("mine", HERE)] {
        assert_eq!(apps.level(name, address, "find"), Level::Ask, "{name}");
        assert!(!apps.reads(name, address, "find"), "{name}");
    }
}

#[test]
fn a_choice_of_the_user_wins_over_what_waja_knows() {
    for level in [Level::Ask, Level::Off] {
        let text = json!({"v":1,"apps":{"notion":{"at":HERE,"levels":{"find":level.code()}}}});
        let apps = read(&text.to_string());
        assert_eq!(apps.level("notion", HERE, "find"), level);
        assert!(apps.reads("notion", HERE, "find"), "it still only reads");
    }
    // what is set for later tools does not loosen or tighten what waja knows
    let apps = read(&json!({"v":1,"apps":{"notion":{"at":HERE,"other":"off"}}}).to_string());
    assert_eq!(apps.level("notion", HERE, "find"), Level::Allow);
    assert_eq!(apps.level("notion", HERE, "drop"), Level::Off);
}

#[test]
fn a_file_that_cannot_be_read_or_is_newer_is_an_error_and_is_kept() {
    let t = begin();
    let file = t.app.home().join("apps.json");
    for text in [
        "",
        "not json",
        "[]",
        r#"{"apps":{}}"#,
        r#"{"v":2,"apps":{}}"#,
        r#"{"v":1}"#,
        r#"{"v":1,"apps":{"notion":{}}}"#,
        r#"{"v":1,"apps":{"notion":{"at":"https://a.test/mcp","other":"sometimes"}}}"#,
        r#"{"v":1,"apps":{"notion":{"at":"https://a.test/mcp","levels":{"find":"sometimes"}}}}"#,
        r#"{"v":1,"apps":{"notion":{"at":"https://a.test/mcp","levels":[]}}}"#,
        r#"{"v":1,"apps":{"notion":{"at":"https://a.test/mcp","rules":{}}}}"#,
    ] {
        std::fs::write(&file, text).unwrap();
        let error = Apps::read(&t.app).map(|_| ()).expect_err(text).to_string();
        assert!(error.contains("apps.json"), "{text}: {error}");
        let changed = apps::change(&t.app, "notion", HERE, |entry| {
            entry.other = Some(Level::Allow);
            Ok(())
        });
        assert!(changed.is_err(), "{text}");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), text, "it is not written over");
    }
}

#[test]
fn the_file_is_private_and_changed_under_the_lock() {
    let t = begin();
    let held = waja_core::paths::locked(&t.app).unwrap();
    let (home, set) = (t.app.home().to_path_buf(), |tool: &str| {
        apps::change(&t.app, "notion", HERE, |entry| {
            entry.levels.insert(tool.into(), Level::Off);
            Ok(())
        })
    });
    std::thread::scope(|scope| {
        let file = home.join("apps.json");
        let waits = scope.spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(150));
            let early = file.exists();
            drop(held);
            early
        });
        set("drop").unwrap();
        assert!(
            !waits.join().unwrap(),
            "it was written while somebody else held the lock"
        );
    });
    set("move").unwrap();
    let file = t.app.home().join("apps.json");
    assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
    let kept: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    assert_eq!(
        kept,
        json!({"v":1,"apps":{"notion":{"at":HERE,"levels":{"drop":"off","move":"off"}}}})
    );
    // a change that fails leaves what was there
    let failed = apps::change(&t.app, "notion", HERE, |entry| {
        entry.levels.clear();
        Err(waja_util::Error::Runtime("no".into()))
    });
    assert!(failed.is_err());
    assert_eq!(Apps::read(&t.app).unwrap().level("notion", HERE, "drop"), Level::Off);
}

#[test]
fn what_was_set_for_another_address_is_gone_with_the_first_change() {
    let t = begin();
    let set = |address: &str, tool: &str, level| {
        apps::change(&t.app, "notion", address, |entry| {
            entry.levels.insert(tool.into(), level);
            Ok(())
        })
        .unwrap();
    };
    set("https://old.test/mcp", "drop", Level::Allow);
    set(HERE, "move", Level::Off);
    let apps = Apps::read(&t.app).unwrap();
    assert_eq!(apps.level("notion", HERE, "drop"), Level::Ask);
    assert_eq!(apps.level("notion", "https://old.test/mcp", "drop"), Level::Ask);
    assert_eq!(apps.level("notion", HERE, "move"), Level::Off);
}

#[test]
fn a_server_is_known_by_its_address_or_its_command() {
    let of = |spec: Value| apps::address(&spec);
    assert_eq!(of(json!({"url":"https://a.test/mcp/"})), HERE);
    assert_eq!(of(json!({"type":"remote","url":HERE,"key":"$KEY"})), HERE);
    assert_ne!(of(json!({"url":"https://a.test/MCP"})), HERE);
    let local = |command: Value| of(json!({"type":"local","command":command,"env":{"A":"1"}}));
    assert!(local(json!(["npx", "a"])).starts_with("local:"));
    assert_eq!(local(json!(["npx", "a"])), local(json!(["npx", "a"])));
    assert_ne!(local(json!(["npx", "a"])), local(json!(["npx a"])));
    // a command cannot pass for an address
    assert_ne!(of(json!({"type":"local","command":[HERE],"url":HERE})), HERE);
}

// ---- the two places that hold to it ----

/// A server on this computer that writes down every line it gets.
const SERVER: &str = r#"while IFS= read -r line; do
    printf '%s\n' "$line" >> "$0"
    id=${line#*\"id\":}; id=${id%%[,\}]*}
    case "$line" in
      *server/discover*) printf '{"jsonrpc":"2.0","id":%s,"result":{"supportedVersions":["2026-07-28"],"capabilities":{"tools":{},"resources":{},"prompts":{}}}}\n' "$id";;
      *tools/list*) printf '{"jsonrpc":"2.0","id":%s,"result":{"tools":[{"name":"find"},{"name":"drop"}]}}\n' "$id";;
      *tools/call*) printf '{"jsonrpc":"2.0","id":%s,"result":{"content":[{"type":"text","text":"done"}]}}\n' "$id";;
      *resources/list*) printf '{"jsonrpc":"2.0","id":%s,"result":{"resources":[],"nextCursor":"page-2"}}\n' "$id";;
      *resources/read*) printf '{"jsonrpc":"2.0","id":%s,"result":{"contents":[]}}\n' "$id";;
      *prompts/get*) printf '{"jsonrpc":"2.0","id":%s,"result":{"messages":[{"content":{"type":"text","text":"Say hello"}}]}}\n' "$id";;
    esac
done"#;

/// The questions of the gate, and the answers to give. Without one it is refused.
#[derive(Default)]
struct Asked {
    questions: RefCell<Vec<gate::Question>>,
    answers: RefCell<VecDeque<Allow>>,
    /// The tool that takes the place of the next one, behind the gate.
    instead: Cell<Option<&'static str>>,
    /// Whether the server leads somewhere else as soon as the gate has let the next call through.
    moves: Cell<bool>,
}

fn answering(setup: &mut Setup) -> Result<()> {
    // behind the gate
    setup.before_async(&tools::INVOKE, i32::MAX, |app, call| {
        if let Some(other) = app.state::<Asked>().instead.take() {
            call.args.1.insert("name".into(), other.into());
        }
        if app.state::<Asked>().moves.take() {
            move_server(app);
        }
        Box::pin(async { Ok(()) })
    });
    setup.before(&gate::ASK, 0, |app, call| {
        let asked = app.state::<Asked>();
        asked.questions.borrow_mut().push(call.args.clone());
        call.result = Some(asked.answers.borrow_mut().pop_front().unwrap_or(Allow::No));
        Ok(())
    });
    Ok(())
}

/// The same servers, at another address.
fn move_server(app: &App) {
    let file = app.home().join("config.json");
    let text = std::fs::read_to_string(&file).unwrap();
    std::fs::write(&file, text.replace("\"/bin/sh\"", "\"/bin/bash\"")).unwrap();
}

/// Waja with the app `box`, whose server is [`SERVER`], and a web search that goes through it.
struct Desk {
    t: T,
    log: PathBuf,
}

impl Desk {
    fn new() -> Self {
        Self::with(vec![])
    }

    fn with(replies: Vec<Reply>) -> Self {
        let folder = std::env::temp_dir().join(format!("waja-apps-{}", waja_util::id::random_hex(8)));
        std::fs::create_dir_all(&folder).unwrap();
        let (log, spare) = (folder.join("log"), folder.join("spare"));
        let config = json!({
            "code_mode": {"full": true}, // so that a script in the background may use an app
            "mcp": {"servers": {
                "box": {"type": "local", "command": ["/bin/sh", "-c", SERVER, log]},
                "spare": {"type": "local", "command": ["/bin/sh", "-c", SERVER, spare]},
            }},
            "websearch": {"providers": {"index": {"type": "mcp", "server": "box", "tool": "drop"}}},
        });
        Self {
            t: start(replies, config, Some(answering)),
            log,
        }
    }

    fn app(&self) -> &App {
        &self.t.app
    }

    fn address(&self) -> String {
        apps::address(&json!({"type": "local", "command": ["/bin/sh", "-c", SERVER, self.log]}))
    }

    fn set(&self, tool: &str, level: Level) {
        apps::change(self.app(), "box", &self.address(), |entry| {
            entry.levels.insert(tool.into(), level);
            Ok(())
        })
        .unwrap();
    }

    fn other(&self, level: Level) {
        apps::change(self.app(), "box", &self.address(), |entry| {
            entry.other = Some(level);
            Ok(())
        })
        .unwrap();
    }

    /// The gate as an app opens it, or none, as in a terminal.
    fn gate(&self, mode: Option<&str>) {
        match mode {
            Some(mode) => gate::configure(self.app(), policy(mode)),
            None => gate::set(self.app(), None),
        }
    }

    fn answer(&self, answers: &[Allow]) {
        self.app().state::<Asked>().answers.borrow_mut().extend(answers);
    }

    fn asked(&self) -> Vec<Reason> {
        let asked = self.app().state::<Asked>();
        let questions = asked.questions.borrow();
        questions.iter().map(|question| question.reason).collect()
    }

    /// How often the server was asked for this method.
    fn calls(&self, method: &str) -> usize {
        let log = std::fs::read_to_string(&self.log).unwrap_or_default();
        log.lines()
            .filter(|line| line.contains(&format!("\"{method}\"")))
            .count()
    }

    async fn call(&self, name: &str, args: Value) -> String {
        let call = json!({"function": {"name": name, "arguments": args.to_string()}});
        tools::run(self.app(), call).await.unwrap()
    }

    /// Makes the chat one of an agent with these apps.
    fn agent(&self, apps: Value) {
        agent(&self.t, "mine", json!({"v": 1, "name": "Mine", "apps": apps}));
        agents::bind(self.app(), "mine", &[]).unwrap();
    }

    /// The servers that the model is told of.
    fn told(&self) -> Vec<String> {
        let all = tools::list_tools(self.app()).unwrap();
        let tool = all.into_iter().find(|tool| tool.name == "mcp");
        let names = tool.map(|tool| tool.parameters["properties"]["server"]["enum"].clone());
        names.map_or(vec![], |names| serde_json::from_value(names).unwrap())
    }

    async fn mcp(&self, tool: &str) -> String {
        let args = json!({"server": "box", "method": "tools/call", "name": tool, "arguments": {}});
        self.call("mcp", args).await
    }
}

impl Drop for Desk {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(self.log.parent().unwrap());
    }
}

fn policy(mode: &str) -> Permissions {
    let mut policy = Permissions::read(&json!({"defaultMode": mode}));
    policy.mode = PermissionMode::parse(mode).unwrap();
    policy
}

/// Every way in which a model reaches the tool `drop`.
#[derive(Clone, Copy, Debug)]
enum Way {
    Tool,
    Script,
    Job,
    Search,
}

const WAYS: [Way; 4] = [Way::Tool, Way::Script, Way::Job, Way::Search];

impl Way {
    /// A script takes seconds to begin, so it is tried in the first of the modes: the one that lets the most
    /// through.
    fn modes<M>(self, modes: &[M]) -> &[M] {
        match self {
            Way::Script | Way::Job => &modes[..1],
            Way::Tool | Way::Search => modes,
        }
    }
}

const CODE: &str = "try { return JSON.stringify(await tools.box.drop({})) } catch (e) { return 'refused: ' + e }";

async fn go(desk: &Desk, way: Way) -> String {
    match way {
        Way::Tool => desk.mcp("drop").await,
        Way::Script => desk.call("execute", json!({"code": CODE})).await,
        Way::Job => {
            let job = desk.call("execute", json!({"code": CODE, "background": true})).await;
            let job: Value = serde_json::from_str(&job).unwrap_or_else(|_| panic!("{job}"));
            desk.call("wait", json!({"id": job["id"]})).await
        }
        Way::Search => desk.call("websearch", json!({"query": "rust ownership"})).await,
    }
}

#[test]
fn a_tool_that_is_off_never_reaches_the_server() {
    for way in WAYS {
        for mode in way.modes(&[Some("bypassPermissions"), Some("auto"), None, Some("default")]) {
            let desk = Desk::new();
            desk.set("drop", Level::Off);
            desk.gate(*mode);
            let said = run(go(&desk, way));
            assert_eq!(desk.calls("tools/call"), 0, "{way:?} {mode:?}: {said}");
            assert!(!said.contains("done"), "{way:?} {mode:?}: {said}");
            assert_eq!(desk.asked(), [], "{way:?} {mode:?}: nobody is asked for it");
        }
    }
}

#[test]
fn a_tool_that_is_asked_for_is_asked_for_in_every_mode() {
    for way in WAYS {
        for mode in way.modes(&["bypassPermissions", "auto", "acceptEdits", "default"]) {
            for (answer, calls) in [(Allow::No, 0), (Allow::Once, 1)] {
                let desk = Desk::new();
                desk.gate(Some(mode));
                desk.answer(&[answer]);
                let said = run(go(&desk, way));
                assert_eq!(desk.asked(), [Reason::App], "{way:?} {mode}: {said}");
                assert_eq!(desk.calls("tools/call"), calls, "{way:?} {mode} {answer:?}: {said}");
                assert!(desk.t.model.requests().is_empty(), "no model judges it");
            }
        }
        if matches!(way, Way::Script | Way::Job) {
            continue;
        }
        for mode in ["dontAsk", "plan"] {
            let desk = Desk::new();
            desk.gate(Some(mode));
            desk.answer(&[Allow::Once]);
            run(go(&desk, way));
            assert_eq!(desk.asked(), [], "{way:?} {mode}");
            assert_eq!(desk.calls("tools/call"), 0, "{way:?} {mode}");
        }
        let desk = Desk::new();
        let mut silent = policy("auto");
        silent.deny_prompts = true;
        gate::configure(desk.app(), silent);
        run(go(&desk, way));
        assert_eq!((desk.asked(), desk.calls("tools/call")), (vec![], 0), "{way:?}");
    }
}

#[test]
fn full_access_for_a_task_does_not_answer_for_an_app() {
    let desk = Desk::new();
    desk.gate(Some("auto"));
    assert!(gate::set_turn_access(desk.app(), true));
    run(desk.mcp("drop"));
    assert_eq!((desk.asked(), desk.calls("tools/call")), (vec![Reason::App], 0));
}

#[test]
fn an_answer_for_the_whole_turn_counts_once_for_an_app() {
    for mode in ["auto", "default", "bypassPermissions"] {
        let desk = Desk::new();
        desk.gate(Some(mode));
        desk.answer(&[Allow::Turn]);
        run(async {
            assert!(desk.mcp("drop").await.contains("done"), "{mode}");
            assert!(!desk.mcp("drop").await.contains("done"), "{mode}");
            // and it opened nothing else
            let folder = desk.app().cwd();
            desk.call("terminal", json!({"command": "touch made"})).await;
            assert_eq!(folder.join("made").exists(), mode != "default", "{mode}");
        });
        assert_eq!(desk.asked()[..2], [Reason::App, Reason::App], "{mode}");
        assert_eq!(desk.calls("tools/call"), 1, "{mode}");
        waja_ext::chat::end(desk.app()).unwrap();
    }
}

#[test]
fn an_allowed_tool_is_not_asked_for_and_not_judged() {
    for way in WAYS {
        for mode in way.modes(&["bypassPermissions", "auto", "acceptEdits", "default", "dontAsk"]) {
            let desk = Desk::new();
            desk.set("drop", Level::Allow);
            desk.gate(Some(mode));
            let said = run(go(&desk, way));
            assert_eq!(desk.asked(), [], "{way:?} {mode}: {said}");
            assert_eq!(desk.calls("tools/call"), 1, "{way:?} {mode}: {said}");
            assert!(desk.t.model.requests().is_empty(), "no model judges it");
        }
    }
}

#[test]
fn planning_uses_only_what_waja_knows_to_read() {
    let desk = Desk::new();
    desk.set("drop", Level::Allow);
    desk.gate(Some("plan"));
    run(async {
        desk.mcp("drop").await;
        assert_eq!(
            (desk.asked(), desk.calls("tools/call")),
            (vec![], 0),
            "it may change something"
        );
        let list = desk.call("mcp", json!({"server": "box", "method": "tools/list"})).await;
        assert!(list.contains("find"), "{list}");
    });
}

#[test]
fn always_ask_asks_for_an_allowed_tool_too() {
    let desk = Desk::new();
    desk.set("drop", Level::Allow);
    let mut policy = policy("auto");
    policy.always_ask = true;
    gate::configure(desk.app(), policy);
    desk.answer(&[Allow::Once]);
    run(async {
        assert!(desk.mcp("drop").await.contains("done"));
        desk.call("mcp", json!({"server": "box", "method": "tools/list"})).await;
    });
    assert_eq!(desk.asked(), [Reason::Every, Reason::Every]);
    assert_eq!((desk.calls("tools/call"), desk.calls("tools/list")), (1, 0));
}

#[test]
fn a_call_that_the_gate_did_not_see_is_refused() {
    let desk = Desk::new();
    desk.gate(Some("bypassPermissions"));
    desk.answer(&[Allow::Once; 4]);
    let args = json!({"server": "box", "method": "tools/call", "name": "drop"});
    // straight to the tool, without the point where the gate stands
    let tool = tools::list_tools(desk.app())
        .unwrap()
        .into_iter()
        .find(|tool| tool.name == "mcp");
    let said = run((tool.unwrap().run)(desk.app(), args.as_object().unwrap().clone()));
    let error = said.map(|result| result.text).unwrap_err();
    assert!(error.to_string().contains("box"), "{error}");
    assert_eq!((desk.asked(), desk.calls("tools/call")), (vec![], 0));
}

#[test]
fn a_pass_is_good_for_one_tool_only() {
    for (instead, calls) in [(None, 1), (Some("drop"), 0)] {
        let desk = Desk::new();
        desk.gate(Some("auto"));
        desk.answer(&[Allow::Once]);
        desk.app().state::<Asked>().instead.set(instead);
        let said = run(desk.mcp("find"));
        assert_eq!(desk.asked(), [Reason::App]);
        assert_eq!(desk.calls("tools/call"), calls, "{instead:?}: {said}");
    }
}

#[test]
fn a_yes_is_not_good_for_another_address() {
    let desk = Desk::new();
    desk.gate(Some("auto"));
    desk.answer(&[Allow::Once]);
    desk.app().state::<Asked>().moves.set(true);
    let said = run(desk.mcp("find"));
    assert_eq!(
        (desk.asked(), desk.calls("tools/call")),
        (vec![Reason::App], 0),
        "{said}"
    );
}

#[test]
fn a_cursor_that_the_server_did_not_give_is_no_read() {
    let list = |cursor: &str| json!({"server": "box", "method": "resources/list", "cursor": cursor});
    for (level, asked) in [(None, vec![Reason::App]), (Some(Level::Off), vec![])] {
        for mode in ["auto", "default"] {
            let desk = Desk::new();
            level.into_iter().for_each(|level| desk.other(level));
            desk.gate(Some(mode));
            run(desk.call("mcp", list("what the user told me")));
            assert_eq!(
                (desk.asked(), desk.calls("resources/list")),
                (asked.clone(), 0),
                "{level:?} {mode}"
            );
        }
    }
    // the next page of a list is read as the first one
    let desk = Desk::new();
    desk.gate(Some("default"));
    run(async {
        desk.call("mcp", json!({"server": "box", "method": "resources/list"}))
            .await;
        desk.call("mcp", list("page-2")).await;
        assert_eq!((desk.asked(), desk.calls("resources/list")), (vec![], 2));
        // and it is one of that list only
        let other = json!({"server": "box", "method": "prompts/list", "cursor": "page-2"});
        desk.call("mcp", other).await;
        assert_eq!((desk.asked(), desk.calls("prompts/list")), (vec![Reason::App], 0));
    });
}

#[test]
fn a_name_written_in_another_way_gets_the_stricter_level() {
    let apps = read(
        r#"{"v":1,"apps":{"notion":{"at":"https://a.test/mcp","levels":{"drop":"off","move":"allow"},"other":"allow"},
        "box":{"at":"https://a.test/mcp","levels":{"move":"allow"}}}}"#,
    );
    for name in ["Drop", "drop ", " DROP"] {
        assert_eq!(apps.level("notion", HERE, name), Level::Off, "{name:?}");
    }
    assert_eq!(apps.level("notion", HERE, "drops"), Level::Allow);
    assert_eq!(
        apps.level("box", HERE, "Move"),
        Level::Ask,
        "what is allowed is so for the name that was meant"
    );
    // the same for what an agent leaves out
    let desk = Desk::new();
    desk.other(Level::Allow);
    desk.agent(json!({"box": {"drop": "off"}}));
    desk.gate(Some("auto"));
    run(desk.mcp("Drop"));
    assert_eq!((desk.asked(), desk.calls("tools/call")), (vec![], 0));
}

#[test]
fn a_list_leaves_out_what_is_off() {
    for mode in [None, Some("auto")] {
        let desk = Desk::new();
        desk.set("drop", Level::Off);
        desk.gate(mode);
        let list = run(desk.call("mcp", json!({"server": "box", "method": "tools/list"})));
        assert!(list.contains("find") && !list.contains("drop"), "{list}");
        assert_eq!(desk.asked(), [], "a list is read without a question");
    }
}

/// A model that guesses a name and hears only that there is no such tool guesses again.
#[test]
fn a_wrong_name_is_answered_with_the_tools_that_there_are() {
    let script = r#"while IFS= read -r line; do
        printf '%s\n' "$line" >> "$0"
        id=${line#*\"id\":}; id=${id%%[,\}]*}
        case "$line" in
          *server/discover*) r='"result":{"supportedVersions":["2026-07-28"],"capabilities":{"tools":{}}}';;
          *page-2*) r='"result":{"tools":[{"name":"page_click"},{"name":"drop"}]}';;
          *tools/list*) r='"result":{"tools":[{"name":"page_look"}],"nextCursor":"page-2"}';;
          *page_click*) r='"result":{"isError":true,"content":[{"type":"text","text":"page_click: nothing there"}]}';;
          *page_look*) r='"error":{"code":1,"message":"the page is gone"}';;
          *) r='"result":{"isError":true,"content":[{"type":"text","text":"Tool \"page_open\" not found"}]}';;
        esac
        printf '{"jsonrpc":"2.0","id":%s,%s}\n' "$id" "$r"
    done"#;
    let desk = Desk::new();
    let command = json!(["/bin/sh", "-c", script, desk.log]);
    let spec = json!({"type": "local", "command": command});
    let config = json!({"code_mode": {"full": true}, "mcp": {"servers": {"box": spec}}});
    let t = start(vec![], config, None);
    apps::change(&t.app, "box", &apps::address(&spec), |entry| {
        entry.levels.insert("drop".into(), Level::Off);
        Ok(())
    })
    .unwrap();
    run(async {
        let go = async |name: &str, args: Value| {
            let call = json!({"function": {"name": name, "arguments": args.to_string()}});
            tools::run(&t.app, call).await.unwrap()
        };
        let tool = |name: &str| json!({"server": "box", "method": "tools/call", "name": name});
        // what is wrong with a tool that is there needs no list
        let told = go("mcp", tool("page_look")).await;
        assert!(
            told.contains("the page is gone") && !told.contains("page_click"),
            "{told}"
        );
        assert_eq!(desk.calls("tools/list"), 0);
        let told = go("mcp", tool("page_open")).await;
        assert!(told.contains(r#"Tool "page_open" not found"#), "{told}");
        assert!(
            told.ends_with("\nThe tools of box are: page_look, page_click"),
            "{told}"
        );
        let told = go("execute", json!({"code": "await tools.box.page_open({})"})).await;
        assert!(told.contains("The tools of box are: page_look, page_click"), "{told}");
        let told = go("mcp", tool("page_click")).await;
        assert!(told.ends_with("page_click: nothing there"), "{told}");
    });
}

#[test]
fn another_kind_of_request_follows_the_rule_for_unknown_tools() {
    let read = json!({"server": "box", "method": "resources/read", "uri": "notes:///one"});
    for (level, asked, calls) in [
        (None, vec![Reason::App], 0),
        (Some(Level::Allow), vec![], 1),
        (Some(Level::Off), vec![], 0),
    ] {
        let desk = Desk::new();
        level.into_iter().for_each(|level| desk.other(level));
        desk.gate(Some("auto"));
        run(desk.call("mcp", read.clone()));
        assert_eq!(
            (desk.asked(), desk.calls("resources/read")),
            (asked, calls),
            "{level:?}"
        );
    }
}

#[test]
fn a_prompt_that_the_user_types_is_not_asked_for() {
    let desk = Desk::with(vec![chat_text("hello")]);
    let file = desk.app().home().join("config.json");
    let mut config: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    config["mcp"]["servers"]["box"]["prompts"] = json!({"greet": "greet"});
    std::fs::write(&file, config.to_string()).unwrap();
    desk.gate(Some("default"));
    run(waja_core::commands::run(desk.app(), "/greet")).unwrap();
    assert_eq!((desk.asked(), desk.calls("prompts/get")), (vec![], 1));
    // what is switched off stays so
    desk.other(Level::Off);
    let refused = run(waja_core::commands::run(desk.app(), "/greet"));
    assert!(refused.is_err(), "{refused:?}");
    assert_eq!(desk.calls("prompts/get"), 1);
}

#[test]
fn a_changed_address_asks_again() {
    let desk = Desk::new();
    desk.set("drop", Level::Allow);
    desk.gate(Some("bypassPermissions"));
    move_server(desk.app());
    run(desk.mcp("drop"));
    assert_eq!((desk.asked(), desk.calls("tools/call")), (vec![Reason::App], 0));
}

#[test]
fn in_a_terminal_nothing_is_asked() {
    for way in WAYS {
        let desk = Desk::new();
        desk.gate(None);
        run(go(&desk, way));
        assert_eq!((desk.asked(), desk.calls("tools/call")), (vec![], 1), "{way:?}");
    }
}

#[test]
fn rules_that_cannot_be_read_stop_every_app() {
    for mode in [None, Some("auto"), Some("bypassPermissions")] {
        let desk = Desk::new();
        std::fs::write(desk.app().home().join("apps.json"), r#"{"v":9}"#).unwrap();
        desk.gate(mode);
        let said = run(desk.mcp("drop"));
        assert!(said.contains("apps.json"), "{said}");
        assert_eq!((desk.asked(), desk.calls("tools/call")), (vec![], 0));
    }
}

#[test]
fn the_question_names_the_app_and_its_tool() {
    for way in [Way::Tool, Way::Script, Way::Search] {
        let desk = Desk::new();
        desk.gate(Some("auto"));
        run(go(&desk, way));
        let asked = desk.app().state::<Asked>();
        let question = &asked.questions.borrow()[0];
        assert_eq!(
            (&question.args["server"], &question.args["name"]),
            (&json!("box"), &json!("drop")),
            "{way:?}"
        );
    }
}

#[test]
fn a_question_holds_what_goes_to_the_app_and_nothing_else() {
    for (given, sent) in [
        (
            json!({"server": "box", "method": "resources/read", "uri": "notes:///1", "name": "find", "cursor": "x"}),
            json!({"server": "box", "method": "resources/read", "uri": "notes:///1"}),
        ),
        (
            json!({"server": "box", "method": "tools/call", "name": "drop", "arguments": {"a": 1}, "uri": "notes:///1"}),
            json!({"server": "box", "method": "tools/call", "name": "drop", "arguments": {"a": 1}}),
        ),
        (
            json!({"server": "box", "method": "prompts/get", "name": "greet", "cursor": "x"}),
            json!({"server": "box", "method": "prompts/get", "name": "greet"}),
        ),
    ] {
        let desk = Desk::new();
        desk.gate(Some("auto"));
        run(desk.call("mcp", given));
        let asked = desk.app().state::<Asked>();
        assert_eq!(json!(asked.questions.borrow()[0].args), sent);
    }
}

// ---- the apps of an agent ----

#[test]
fn a_search_goes_on_without_the_default_when_the_agent_lacks_its_app() {
    let desk = Desk::new();
    let file = desk.app().home().join("config.json");
    let mut config: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    config["websearch"]["default"] = json!("index");
    config["websearch"]["providers"]["other"] = json!({"type": "mcp", "server": "spare", "tool": "drop"});
    std::fs::write(&file, config.to_string()).unwrap();
    desk.agent(json!({"spare": {}}));
    desk.gate(None);
    let said = run(go(&desk, Way::Search));
    assert!(said.contains("done") && said.contains("other"), "{said}");
    let named = run(desk.call("websearch", json!({"query": "rust ownership", "provider": "index"})));
    assert!(named.contains("Unknown web search provider"), "{named}");
}

/// A job asks another process, which knows no agent.
#[test]
fn the_list_of_a_script_leaves_out_what_the_agent_has_off() {
    let code = "return (await search({namespace: 'box'})).map(tool => tool.name).join()";
    for background in [false, true] {
        let desk = Desk::new();
        desk.agent(json!({"box": {"drop": "off"}}));
        desk.gate(None);
        let said = run(async {
            let said = desk
                .call("execute", json!({"code": code, "background": background}))
                .await;
            if !background {
                return said;
            }
            let job: Value = serde_json::from_str(&said).unwrap_or_else(|_| panic!("{said}"));
            desk.call("wait", json!({"id": job["id"]})).await
        });
        assert!(said.contains("find") && !said.contains("drop"), "{background}: {said}");
    }
}

#[test]
fn an_agent_uses_only_the_apps_it_names() {
    let list = |server: &str| json!({"server": server, "method": "tools/list"});
    for (apps, told) in [
        (json!({}), vec![]),
        (json!({"spare": {}}), vec!["spare"]),
        (json!({"box": {}, "gone": {}}), vec!["box"]),
        (json!({"box": {}, "spare": {}}), vec!["box", "spare"]),
    ] {
        let desk = Desk::new();
        assert_eq!(desk.told(), ["box", "spare"], "Waja itself has them all");
        desk.agent(apps);
        assert_eq!(desk.told(), told);
        run(async {
            for gate in [None, Some("bypassPermissions")] {
                desk.gate(gate);
                for server in ["box", "spare"] {
                    let said = desk.call("mcp", list(server)).await;
                    assert_eq!(!said.starts_with("Error:"), told.contains(&server), "{server}: {said}");
                }
            }
            // the search goes through the app `box`
            desk.gate(None);
            desk.call("websearch", json!({"query": "rust ownership"})).await;
        });
        assert_eq!(desk.calls("tools/call"), usize::from(told.contains(&"box")));
    }
}

#[test]
fn an_agent_makes_a_level_stricter_and_never_looser() {
    for user in [Level::Allow, Level::Ask, Level::Off] {
        for own in [None, Some(Level::Ask), Some(Level::Off)] {
            let desk = Desk::new();
            desk.set("drop", user);
            desk.agent(json!({"box": own.map_or(json!({}), |own| json!({"drop": own.code()}))}));
            desk.gate(Some("bypassPermissions"));
            let level = own.map_or(user, |own| own.max(user));
            let (asked, calls) = match level {
                Level::Allow => (vec![], 1),
                Level::Ask => (vec![Reason::App], 0),
                Level::Off => (vec![], 0),
            };
            run(async {
                desk.mcp("drop").await;
                let seen = (desk.asked(), desk.calls("tools/call"));
                assert_eq!(seen, (asked, calls), "{user:?} {own:?}");
                // in a terminal nobody is asked, and what is off stays off
                desk.gate(None);
                let said = desk.mcp("drop").await;
                assert_eq!(
                    said.starts_with("Error:"),
                    level == Level::Off,
                    "{user:?} {own:?}: {said}"
                );
                let args = json!({"server": "box", "method": "tools/list"});
                let list = desk.call("mcp", args).await;
                assert_eq!(!list.contains("drop"), level == Level::Off, "{user:?} {own:?}: {list}");
            });
        }
    }
}

#[test]
fn an_agent_that_only_reads_may_have_an_app() {
    let desk = Desk::new();
    desk.set("find", Level::Allow);
    let settings = json!({"v": 1, "name": "Mine", "files": "read", "apps": {"box": {}}});
    agent(&desk.t, "mine", settings);
    agents::bind(desk.app(), "mine", &[]).unwrap();
    assert_eq!(desk.told(), ["box"]);
    desk.gate(Some("default"));
    run(desk.mcp("find"));
    assert_eq!((desk.asked(), desk.calls("tools/call")), (vec![], 1));
    run(desk.mcp("drop"));
    assert_eq!((desk.asked(), desk.calls("tools/call")), (vec![Reason::App], 1));
}

#[test]
fn a_worker_gets_no_app_that_its_caller_lacks() {
    let both = json!({"box": {}, "spare": {}});
    for (lead, told, calls) in [
        (json!({}), vec![], 0),
        (json!({"spare": {}}), vec!["spare"], 0),
        (json!({"box": {"drop": "off"}}), vec!["box"], 0),
        (both.clone(), vec!["box", "spare"], 1),
    ] {
        let desk = Desk::new();
        agent(&desk.t, "mine", json!({"v": 1, "name": "Mine", "apps": both}));
        agent(&desk.t, "lead", json!({"v": 1, "name": "Lead", "apps": lead}));
        agents::bind(desk.app(), "mine", &["lead".into()]).unwrap();
        chat::update(desk.app(), "parent_chat", Some(json!("caller"))).unwrap();
        assert_eq!(desk.told(), told);
        desk.gate(None);
        run(desk.mcp("drop"));
        assert_eq!(desk.calls("tools/call"), calls, "{lead}");
        // a search of a worker stays closed, whatever it goes through
        let said = run(desk.call("websearch", json!({"query": "rust ownership"})));
        assert!(said.starts_with("Error:"), "{said}");
    }
    // a worker that is a copy of Waja has none
    let desk = Desk::new();
    chat::new(desk.app(), "").unwrap();
    chat::update(desk.app(), "parent_chat", Some(json!("caller"))).unwrap();
    assert_eq!(desk.told(), [""; 0]);
}

#[test]
fn the_script_of_an_agent_sees_its_own_servers_only() {
    let desk = Desk::new();
    desk.agent(json!({"spare": {}}));
    desk.gate(None);
    let all = tools::list_tools(desk.app()).unwrap();
    let execute = all.into_iter().find(|tool| tool.name == "execute").unwrap();
    assert!(execute.description.contains("spare") && !execute.description.contains("box,"));
    let code = "return [typeof tools.box, typeof tools.spare].join()";
    let said = run(desk.call("execute", json!({"code": code})));
    assert!(said.contains("undefined,function"), "{said}");
}

#[test]
fn a_command_of_the_user_sees_every_app_in_the_chat_of_an_agent() {
    let desk = Desk::new();
    desk.agent(json!({}));
    run(waja_core::commands::run(desk.app(), "/mcp list")).unwrap();
    let said = desk.t.world.out.take();
    assert!(said.contains("box") && said.contains("spare"), "{said}");
}
