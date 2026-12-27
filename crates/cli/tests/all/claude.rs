//! `waja --claude-gate`: what Claude Code asks before a tool, and the worker that answers.

use std::path::Path;
use std::time::Duration;

use serde_json::{Value, json};
use waja_ai_replay::{chat_text, chat_tool_calls};
use waja_core::testing::run;
use waja_plugins::claude::door::{ARGUMENT, Door};
use waja_protocol::{Ask, FromWaja, Sample};
use waja_util::child::Tended;

use crate::binary::{Front, session_id};
use crate::machine::{Machine, alive, configure, finish, os, scripted};

const LONG: Duration = Duration::from_secs(20);

/// The server, as Claude Code starts it.
struct Server(Tended);

impl Server {
    fn new(folder: &Path) -> Server {
        let env = [("HOME".to_string(), "/nowhere".to_string())];
        let args = [ARGUMENT.to_string(), folder.display().to_string()];
        let program = Path::new(env!("CARGO_BIN_EXE_waja"));
        Server(Tended::spawn(program, &args, &env, Path::new("/")).unwrap())
    }

    async fn asks(&mut self, id: impl Into<Value>, method: &str, params: Value) {
        let line = json!({"jsonrpc": "2.0", "id": id.into(), "method": method, "params": params});
        self.0.write(&line.to_string()).await.unwrap();
    }

    async fn wants(&mut self, id: u64, tool: &str, input: Value) {
        let asks = json!({"tool_name": tool, "input": input, "tool_use_id": format!("toolu_{id}")});
        self.asks(id, "tools/call", json!({"name": "approve", "arguments": asks}))
            .await;
    }

    async fn says(&mut self) -> Value {
        let line = tokio::time::timeout(LONG, self.0.read()).await.expect("in time");
        serde_json::from_str(&line.unwrap().expect("a line")).unwrap()
    }

    /// The id that is answered, and what Claude Code gets.
    async fn verdict(&mut self) -> (Value, Value) {
        let said = self.says().await;
        let text = said["result"]["content"][0]["text"].as_str().unwrap();
        (said["id"].clone(), serde_json::from_str(text).unwrap())
    }
}

#[test]
fn it_is_a_server_with_one_tool() {
    run(async {
        let door = Door::open().unwrap();
        let mut server = Server::new(door.folder());
        // the first question of Claude Code 2.1.358, which this server does not know
        server.asks("probe-1", "server/discover", json!({})).await;
        let said = server.says().await;
        assert_eq!(
            (&said["id"], &said["error"]["code"]),
            (&json!("probe-1"), &json!(-32601))
        );
        server.0.write("no json").await.unwrap();
        server
            .0
            .write(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#)
            .await
            .unwrap();
        server
            .asks(0, "initialize", json!({"protocolVersion": "2025-06-18"}))
            .await;
        let said = server.says().await;
        assert_eq!(
            (&said["id"], &said["result"]["protocolVersion"]),
            (&json!(0), &json!("2025-06-18"))
        );
        server.asks(1, "tools/list", json!({})).await;
        let tools = server.says().await["result"]["tools"].clone();
        assert_eq!(tools.as_array().unwrap().len(), 1);
        assert_eq!(tools[0]["name"], "approve");
    });
}

#[test]
fn a_yes_gives_back_just_what_was_asked_for() {
    run(async {
        let mut door = Door::open().unwrap();
        let mut server = Server::new(door.folder());
        let input = json!({"z": 1, "command": "echo \"ก\"\n", "a": {"b": [1.5, null, true]}});
        server.wants(1, "Bash", input.clone()).await;
        let asked = door.next().await;
        assert_eq!((asked.id.as_str(), asked.tool.as_str()), ("toolu_1", "Bash"));
        assert_eq!(Value::Object(asked.input.clone()), input);
        asked.answer(None).await;
        let (id, verdict) = server.verdict().await;
        assert_eq!(id, 1);
        assert_eq!(
            verdict.to_string(),
            json!({"behavior": "allow", "updatedInput": input}).to_string()
        );

        server.wants(2, "Bash", input).await;
        door.next().await.answer(Some("not that")).await;
        assert_eq!(
            server.verdict().await.1,
            json!({"behavior": "deny", "message": "not that"})
        );
    });
}

/// JavaScript can write half a character. Without an answer Claude Code would wait for a day.
#[test]
fn what_nobody_can_read_is_a_no() {
    run(async {
        let mut door = Door::open().unwrap();
        let mut server = Server::new(door.folder());
        let half = r#"{"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"approve","arguments":{"tool_name":"Bash","input":{"command":"echo \ud83d"},"tool_use_id":"t"}}}"#;
        server.0.write(half).await.unwrap();
        let (id, verdict) = server.verdict().await;
        assert_eq!((id, &verdict["behavior"]), (json!(7), &json!("deny")));
        let asked = tokio::time::timeout(Duration::from_millis(100), door.next()).await;
        assert!(
            asked.is_err(),
            "nobody is asked for another call than the one that would run"
        );
    });
}

#[test]
fn two_questions_wait_side_by_side() {
    run(async {
        let mut door = Door::open().unwrap();
        let mut server = Server::new(door.folder());
        server.wants(1, "Read", json!({"file_path": "a"})).await;
        let first = door.next().await;
        server.wants(2, "Read", json!({"file_path": "b"})).await;
        let second = door.next().await;
        second.answer(None).await;
        let (id, verdict) = server.verdict().await;
        assert_eq!((id, &verdict["updatedInput"]["file_path"]), (json!(2), &json!("b")));
        first.answer(Some("no")).await;
        let (id, verdict) = server.verdict().await;
        assert_eq!((id, &verdict["behavior"]), (json!(1), &json!("deny")));
    });
}

#[test]
fn nobody_there_is_a_no() {
    run(async {
        let mut door = Door::open().unwrap();
        let folder = door.folder().to_path_buf();
        let mut server = Server::new(&folder);
        // a question that is let go of
        server.wants(1, "Read", json!({"file_path": "a"})).await;
        drop(door.next().await);
        assert_eq!(server.verdict().await.1["behavior"], "deny");
        // the worker ends while one is open
        server.wants(2, "Read", json!({"file_path": "a"})).await;
        let open = door.next().await;
        drop((open, door));
        assert_eq!(server.verdict().await.1["behavior"], "deny");
        assert!(!folder.exists(), "the socket is gone");
        // and is not there any more
        server.wants(3, "Read", json!({"file_path": "a"})).await;
        let (_, verdict) = server.verdict().await;
        assert_eq!(verdict["behavior"], "deny");
        assert!(verdict["message"].as_str().unwrap().contains("cannot be reached"));
    });
}

#[test]
fn a_folder_that_others_can_open_is_not_used() {
    run(async {
        let dir = waja_util::TempDir::new("waja-gate").unwrap();
        let mode = <std::fs::Permissions as std::os::unix::fs::PermissionsExt>::from_mode(0o755);
        std::fs::set_permissions(dir.path(), mode).unwrap();
        let mut server = Server::new(dir.path());
        assert_eq!(server.0.read().await.unwrap(), None);
        let ended = server.0.ended().await;
        assert!(ended.contains("Unsafe local socket directory"), "{ended}");
    });
}

#[test]
fn the_socket_is_for_the_user_alone() {
    run(async {
        let door = Door::open().unwrap();
        let mode = std::os::unix::fs::PermissionsExt::mode(&door.folder().metadata().unwrap().permissions());
        assert_eq!(mode & 0o777, 0o700);
    });
}

// ---- a team with a member that works with it ----

/// What a program must do to pass for Claude Code: it reads messages, writes events and asks the server that it
/// was given. Behind it stands what it does in the test.
const PRETENDS: &str = r#"#!/bin/sh
if [ "$1 $2" = "auth status" ]; then
  cat "$HOME/status" 2>/dev/null || echo '{"loggedIn":true,"authMethod":"claude.ai"}'
  exit
fi
for word in "$@"; do
  case "$before" in --mcp-config) given=$word;; --tools) tools=$word;; esac
  before=$word
done
echo started >> "$HOME/started"
echo $$ > "$HOME/pid"
printf '%s\n' "$@" > "$HOME/arguments"
env > "$HOME/environment"
pwd > "$HOME/folder"
program=$(printf %s "$given" | sed 's/.*"command":"\([^"]*\)".*/\1/')
door=$(printf %s "$given" | sed 's/.*"--claude-gate","\([^"]*\)".*/\1/')
way=$(mktemp -d "$HOME/way.XXXXXX")
mkfifo "$way/in" "$way/out"
HOME=$HOME "$program" --claude-gate "$door" < "$way/in" > "$way/out" &
exec 3> "$way/in" 4< "$way/out"
event() { printf '%s\n' "$1"; }
hears() { read -r said || exit 0; printf '%s\n' "$said" >> "$HOME/said"; }
begins() {
  names=$(printf %s "$tools" | sed 's/,/","/g')
  event '{"type":"system","subtype":"init","tools":["'"$names"'"],"mcp_servers":[{"name":"waja","status":"connected"}],"permissionMode":"default","model":"claude-test","claude_code_version":"9.9.9"}'
}
says() { event '{"type":"assistant","message":{"content":[{"type":"text","text":"'"$1"'"}]}}'; }
# asks for a tool: its id, its name and its input
may() {
  event '{"type":"assistant","message":{"content":[{"type":"tool_use","id":"'"$1"'","name":"'"$2"'","input":'"$3"'}]}}'
  printf '%s\n' '{"jsonrpc":"2.0","id":"'"$1"'","method":"tools/call","params":{"name":"approve","arguments":{"tool_name":"'"$2"'","input":'"$3"',"tool_use_id":"'"$1"'"}}}' >&3
  read -r verdict <&4
  printf '%s\n' "$verdict" >> "$HOME/verdicts"
  case "$verdict" in *'\"behavior\":\"allow\"'*) return 0;; *) return 1;; esac
}
did() { event '{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"'"$1"'","content":"'"$2"'","is_error":'"${3:-false}"'}]}}'; }
ends() { event '{"type":"result","subtype":"'"${2:-success}"'","is_error":'"${3:-false}"',"result":"'"$1"'","usage":{"input_tokens":10,"cache_read_input_tokens":100,"cache_creation_input_tokens":5,"output_tokens":7,"output_tokens_details":{"thinking_tokens":2}}}'; }
"#;

/// A machine whose Claude Code does this, with an agent that works with it.
struct Claude {
    machine: Machine,
    requests: Option<std::sync::mpsc::Receiver<Value>>,
    /// What the agent has set beside its name.
    agent: Value,
}

impl Claude {
    fn new(does: &str) -> Claude {
        let machine = Machine::new();
        let programs = machine.root().join("programs");
        std::fs::create_dir_all(&programs).unwrap();
        std::fs::create_dir_all(machine.root().join("project/src")).unwrap();
        std::fs::write(machine.root().join("project/.env"), "KEY=made-up\n").unwrap();
        let program = programs.join("claude");
        std::fs::write(&program, format!("{PRETENDS}{does}\n")).unwrap();
        let mode = <std::fs::Permissions as std::os::unix::fs::PermissionsExt>::from_mode(0o755);
        std::fs::set_permissions(&program, mode).unwrap();
        let claude = Claude {
            machine,
            requests: None,
            agent: json!({}),
        };
        claude.switch("on");
        claude
    }

    fn command(&self, args: &[&'static str]) -> std::process::Command {
        let mut command = self.machine.waja(&os(args));
        let programs = self.machine.root().join("programs").display().to_string();
        command
            .env("PATH", format!("{programs}:/usr/bin:/bin"))
            .env("CUSTOM_API_KEY", "s3cret-model")
            .env("ANTHROPIC_API_KEY", "s3cret-anthropic")
            .env("LC_CTYPE", "C")
            .current_dir(self.machine.root().join("project"));
        command
    }

    fn switch(&self, on: &'static str) {
        let done = finish(self.command(&["claude", on]).spawn().unwrap());
        assert!(done.status.success());
    }

    /// A leader that sends the agent out in this mode, and whose model answers in this order.
    fn team(&mut self, mode: &str, header: &str, replies: Vec<waja_ai_replay::Reply>) -> Front {
        let mut agent = json!({"v": 1, "name": "Ada", "job": "Writes", "runs": "claude"});
        for (field, value) in self.agent.as_object().unwrap() {
            agent[field] = value.clone();
        }
        let folder = self.machine.home().join("agents/ada");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("agent.json"), agent.to_string()).unwrap();
        std::fs::write(folder.join("AGENT.md"), "Always write in English.\n").unwrap();
        let (url, requests) = scripted(replies.into_iter().map(|reply| reply.body).collect());
        configure(&self.machine, &url);
        self.requests = Some(requests);
        let policy = json!({"defaultMode": mode, "permissions": {}});
        let mut command = self.command(&["--isolated", "pipe", "2"]);
        command
            .arg(format!("permissions={policy}"))
            .stdin(std::process::Stdio::piped());
        let mut front = Front::spawn(command);
        session_id(front.next());
        front.send(&json!({"message": {"id": 1, "text": format!("@team {header}\nWrite the note")}}).to_string());
        front
    }

    /// What the program wrote down.
    fn wrote(&self, name: &str) -> String {
        std::fs::read_to_string(self.machine.root().join(name)).unwrap_or_default()
    }

    fn is_gone(&self) -> bool {
        !alive(self.wrote("pid").trim())
    }

    fn waits_until_gone(&self) {
        let begun = std::time::Instant::now();
        while !self.is_gone() {
            assert!(begun.elapsed() < Duration::from_secs(4), "it still runs");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// What the leader was told of the work.
    fn report(&self) -> String {
        let requests: Vec<Value> = self.requests.as_ref().unwrap().try_iter().collect();
        let told = requests.iter().map(|request| request["messages"].to_string());
        told.filter(|told| told.contains("You are the team leader")).collect()
    }
}

const SHARED: &str = "sequential Ada worktree=shared";

/// Goes on until the turn ends, and answers each question with this. Gives the questions and the rest.
fn through(front: &mut Front, answer: &str) -> (Vec<Ask>, Vec<FromWaja>) {
    let (mut asks, mut rest) = (vec![], vec![]);
    loop {
        match front.next().expect("the turn ends") {
            FromWaja::Ask(ask) => {
                front.send(&json!({"answer": {"id": ask.id, "allow": answer}}).to_string());
                asks.push(ask);
            }
            FromWaja::Done {} => return (asks, rest),
            FromWaja::Error { text } => panic!("{text}"),
            line => rest.push(line),
        }
    }
}

const WRITES: &str = r#"
hears; begins
note='{"file_path":"'"$(pwd)"'/note.txt","content":"hello"}'
says "I will write"
if may t1 Write "$note"; then printf hello > note.txt; did t1 written; ends "I wrote the note"
else did t1 "not allowed" true; ends "I could not write"; fi
hears
"#;

#[test]
fn it_does_the_work_of_a_member_once_the_user_allows_each_step() {
    let mut claude = Claude::new(WRITES);
    let mut front = claude.team("default", SHARED, vec![chat_text("PASS"), chat_text("all done")]);
    let (asks, rest) = through(&mut front, "once");
    let [ask] = asks.as_slice() else {
        panic!("one question, not {asks:?}")
    };
    assert_eq!((ask.tool.as_str(), &ask.args["path"]), ("write", &json!("note.txt")));
    assert!(ask.member.is_some());
    let project = claude.machine.root().join("project");
    assert_eq!(std::fs::read_to_string(project.join("note.txt")).unwrap(), "hello");
    assert!(claude.report().contains("I wrote the note"), "{}", claude.report());

    // its tokens count for the member, and nothing is told of money
    let used: Vec<Sample> = rest
        .iter()
        .filter_map(|line| match line {
            FromWaja::Usage(usage) => Sample::read(&usage["waja"]),
            _ => None,
        })
        .filter(|sample| sample.provider == "claude-code")
        .collect();
    let [sample] = used.as_slice() else { panic!("{used:?}") };
    assert_eq!((sample.model.as_str(), sample.kind.as_str()), ("claude-test", "chat"));
    assert_eq!(
        (sample.input, sample.cached, sample.output, sample.reasoning),
        (Some(115), Some(100), Some(7), Some(2))
    );
    assert_eq!(sample.worker, ask.member);

    // it is told who it is with the first message, and not in its arguments
    let said: Value = serde_json::from_str(claude.wrote("said").lines().next().unwrap()).unwrap();
    // the last part is always the same: a file that it names would be read without a question
    let last = json!({"type": "text", "text": "Do what is asked above."});
    assert_eq!(
        (&said["message"]["content"][1], said["message"]["content"].get(2)),
        (&last, None)
    );
    let said = said["message"]["content"][0]["text"].as_str().unwrap();
    for part in [
        "Always write in English.",
        "Write the note",
        "Do not delegate.",
        "<permissions>",
    ] {
        assert!(said.contains(part), "{part}: {said}");
    }
    let arguments = claude.wrote("arguments");
    assert!(!arguments.contains("English") && !arguments.contains("Write the note"));
    assert_eq!(front.close().0, Some(0));
    claude.waits_until_gone();
}

#[test]
fn it_begins_with_no_settings_and_no_keys() {
    let mut claude = Claude::new(WRITES);
    let mut front = claude.team("default", SHARED, vec![chat_text("PASS")]);
    through(&mut front, "once");
    let arguments = claude.wrote("arguments");
    let arguments: Vec<&str> = arguments.lines().collect();
    let behind = |name: &str| {
        let at = arguments.iter().position(|word| *word == name);
        arguments[at.unwrap_or_else(|| panic!("no {name}")) + 1]
    };
    for (name, value) in [
        ("--setting-sources", ""),
        ("--permission-mode", "manual"),
        ("--permission-prompt-tool", "mcp__waja__approve"),
        ("--tools", "Bash,Read,Edit,Write,Grep,Glob"),
        (
            "--settings",
            r#"{"permissions":{"ask":["Bash","Read","Edit","Write","Grep","Glob"]}}"#,
        ),
    ] {
        assert_eq!(behind(name), value, "{name}");
    }
    for name in ["-p", "--strict-mcp-config", "--no-session-persistence"] {
        assert!(arguments.contains(&name), "{name}");
    }
    let environment = claude.wrote("environment");
    assert!(!environment.contains("s3cret"), "no key of anybody");
    let names: Vec<&str> = environment
        .lines()
        .filter_map(|line| Some(line.split_once('=')?.0))
        .filter(|name| !matches!(*name, "PWD" | "SHLVL" | "_" | "OLDPWD"))
        .collect();
    let mut names = names;
    names.sort_unstable();
    assert_eq!(
        names,
        [
            "CLAUDE_BASH_MAINTAIN_PROJECT_WORKING_DIR",
            "CLAUDE_CODE_DISABLE_AUTO_MEMORY",
            "CLAUDE_CODE_DISABLE_BACKGROUND_TASKS",
            "CLAUDE_CODE_MCP_TOOL_IDLE_TIMEOUT",
            "HOME",
            "LC_CTYPE",
            "MCP_TOOL_TIMEOUT",
            "PATH"
        ]
    );
    assert_eq!(front.close().0, Some(0));
}

#[test]
fn what_the_user_refuses_does_not_happen() {
    let mut claude = Claude::new(WRITES);
    let mut front = claude.team("default", SHARED, vec![chat_text("PASS")]);
    let (asks, _) = through(&mut front, "no");
    assert_eq!(asks.len(), 1);
    assert!(claude.wrote("verdicts").contains("The user did not allow this"));
    assert!(!claude.machine.root().join("project/note.txt").exists());
    assert!(claude.report().contains("I could not write"));
    assert_eq!(front.close().0, Some(0));
}

/// It is started without the settings of the user, so Waja holds it to what they forbid there.
#[test]
fn a_rule_in_the_settings_of_claude_code_holds() {
    for mode in ["default", "auto", "bypassPermissions"] {
        let mut claude = Claude::new(WRITES);
        let folder = claude.machine.root().join(".claude");
        std::fs::create_dir_all(&folder).unwrap();
        let settings = json!({"env": {"A": "s3cret-in-env"}, "permissions": {"deny": ["Edit(note.txt)"]}});
        std::fs::write(folder.join("settings.json"), settings.to_string()).unwrap();
        let mut front = claude.team(mode, SHARED, vec![chat_text("PASS")]);
        let (asks, rest) = through(&mut front, "once");
        assert!(asks.is_empty(), "{mode}: {asks:?}");
        let verdicts = claude.wrote("verdicts");
        let refused = "Refused by the rule Edit(note.txt) in ~/.claude/settings.json";
        assert!(verdicts.contains(refused), "{mode}: {verdicts}");
        assert!(!claude.machine.root().join("project/note.txt").exists(), "{mode}");
        assert!(
            !format!("{rest:?}{verdicts}{}", claude.wrote("said")).contains("s3cret"),
            "{mode}"
        );
        assert_eq!(front.close().0, Some(0));
    }
}

/// It would read the file by itself, so each way to it has to be asked for, in Auto too.
#[test]
fn a_file_with_keys_is_asked_for_whatever_tool_it_uses() {
    let mut claude = Claude::new(
        r#"
hears; begins
may t1 Read '{"file_path":"'"$(pwd)"'/.env"}'; did t1 x true
may t2 Grep '{"pattern":"KEY"}'; did t2 x true
may t3 Bash '{"command":"cat .env"}'; did t3 x true
may t4 Read '{"file_path":"'"$(pwd)"'/src/a.rs"}' && did t4 fine
may t5 WebFetch '{"url":"https://x.test"}'; did t5 x true
may t6 Bash '{"command":"ls","dangerouslyDisableSandbox":true}'; did t6 x true
ends "nothing found"
hears
"#,
    );
    let mut front = claude.team("auto", SHARED, vec![chat_text("PASS")]);
    let (asks, _) = through(&mut front, "no");
    let asked: Vec<&str> = asks.iter().map(|ask| ask.tool.as_str()).collect();
    assert_eq!(asked, ["read", "terminal"]); // the search is told to look for less
    let verdicts = claude.wrote("verdicts");
    let allowed: Vec<bool> = verdicts
        .lines()
        .map(|line| line.contains(r#"\"behavior\":\"allow\""#))
        .collect();
    assert_eq!(allowed, [false, false, false, true, false, false], "{verdicts}");
    assert_eq!(front.close().0, Some(0));
}

#[test]
fn an_agent_that_only_reads_gets_no_tool_that_writes() {
    let mut claude = Claude::new(WRITES);
    claude.agent = json!({"files": "read", "steps": 7});
    let mut front = claude.team("bypassPermissions", SHARED, vec![chat_text("PASS")]);
    let (asks, _) = through(&mut front, "once");
    assert!(asks.is_empty());
    let arguments = claude.wrote("arguments");
    assert!(arguments.contains("--tools\nRead,Grep,Glob\n"), "{arguments}");
    assert!(arguments.contains("--max-turns\n7\n"), "{arguments}");
    assert!(claude.wrote("verdicts").contains("may only read"));
    assert!(!claude.machine.root().join("project/note.txt").exists());
    assert_eq!(front.close().0, Some(0));
}

#[test]
fn a_stop_ends_it_while_a_question_is_open() {
    let mut claude = Claude::new(WRITES);
    let mut front = claude.team("default", SHARED, vec![]);
    while !matches!(front.next().expect("a question"), FromWaja::Ask(_)) {}
    front.send(r#"{"command":{"id":2,"line":"stop"}}"#);
    while !matches!(
        front.next().expect("the end"),
        FromWaja::Error { .. } | FromWaja::Done {}
    ) {}
    claude.waits_until_gone();
    assert!(!claude.machine.root().join("project/note.txt").exists());
    assert_eq!(front.close().0, Some(0));
}

#[test]
fn it_ends_when_the_leader_is_gone() {
    let mut claude = Claude::new(WRITES);
    let mut front = claude.team("default", SHARED, vec![]);
    while !matches!(front.next().expect("a question"), FromWaja::Ask(_)) {}
    front.close();
    claude.waits_until_gone();
    assert!(!claude.machine.root().join("project/note.txt").exists());
}

/// Nobody else does the work in its place, and the leader is told what the user can do.
#[test]
fn what_goes_wrong_is_told_and_nobody_steps_in() {
    for (does, says) in [
        (
            r#"hears; begins; ends "Invalid API key · Please run /login" success true; hears"#,
            "claude auth login",
        ),
        (
            r#"hears; begins; ends "You have hit your limit, resets 3pm" success true; hears"#,
            "You have hit your limit",
        ),
        (
            r#"hears; begins; ends "" error_max_turns true; hears"#,
            "within the steps",
        ),
        (r#"hears; begins; echo oh no >&2; exit 3"#, "exit status: 3: oh no"),
        ("exit 1", "ended without an answer"),
        (
            r#"hears; tools=Bash,WebFetch; begins; ends fine; hears"#,
            r#"tools that Waja does not know: [\\\"WebFetch\\\"]"#,
        ),
        (
            r#"hears; begins | sed s/connected/failed/; ends fine; hears"#,
            "does not reach the gate",
        ),
        (
            r#"hears; begins | sed s/default/bypassPermissions/; ends fine; hears"#,
            "would not ask before",
        ),
    ] {
        let mut claude = Claude::new(does);
        let mut front = claude.team("default", SHARED, vec![]);
        through(&mut front, "no");
        let report = claude.report();
        assert!(report.contains(says), "{does}: {report}");
        assert_eq!(front.close().0, Some(0));
        claude.waits_until_gone();
    }
}

#[test]
fn it_is_not_started_while_it_is_switched_off() {
    let mut claude = Claude::new(WRITES);
    claude.switch("off");
    let mut front = claude.team("default", SHARED, vec![]);
    through(&mut front, "no");
    assert!(claude.report().contains("waja claude on"));
    assert_eq!(claude.wrote("started"), "");
    assert_eq!(front.close().0, Some(0));
}

/// In the same process, and without a tool.
#[test]
fn an_answer_that_is_sent_back_is_corrected() {
    let mut claude = Claude::new(
        r#"
hears; begins; ends "two and two is five"
hears; begins; may t1 Bash '{"command":"ls"}'; did t1 x true; ends "two and two is four"
hears
"#,
    );
    let mut front = claude.team("bypassPermissions", SHARED, vec![chat_text("WRONG"), chat_text("PASS")]);
    through(&mut front, "once");
    assert_eq!(claude.wrote("started"), "started\n");
    assert!(
        claude
            .wrote("verdicts")
            .contains("No tools while you correct your answer")
    );
    let said = claude.wrote("said");
    let said: Vec<&str> = said.lines().collect();
    assert!(said.len() == 2 && said[1].contains("Supervisor answer correction") && !said[1].contains("<permissions>"));
    assert!(claude.report().contains("two and two is four"));
    assert_eq!(front.close().0, Some(0));
}

#[test]
fn no_chain_goes_on_behind_it() {
    let mut claude = Claude::new(WRITES);
    let job = json!({"agent": "Ada", "task": "Write", "required_depth": 2}).to_string();
    let replies = vec![chat_tool_calls(&[("d1", "delegate", job.as_str())]), chat_text("done")];
    let mut front = claude.team("bypassPermissions", "auto Ada worktree=shared depth=3", replies);
    through(&mut front, "once");
    assert!(claude.report().contains("hands no work on"), "{}", claude.report());
    assert_eq!(claude.wrote("started"), "");
    assert_eq!(front.close().0, Some(0));
}

/// The switch is for what a team hands to it. The agent itself answers with the model of Waja.
#[test]
fn a_chat_with_the_agent_goes_on_with_waja() {
    let mut claude = Claude::new(WRITES);
    let front = claude.team("default", SHARED, vec![]);
    front.close();
    std::fs::remove_file(claude.machine.root().join("started")).ok();
    let (url, _requests) = scripted(vec![chat_text("hello from the model").body]);
    configure(&claude.machine, &url);
    let mut command = claude.command(&["--isolated", "pipe", "2", "agent=ada"]);
    command.stdin(std::process::Stdio::piped());
    let mut front = Front::spawn(command);
    session_id(front.next());
    front.send(r#"{"message":{"id":1,"text":"hello"}}"#);
    let (_, rest) = through(&mut front, "no");
    let hello = |line: &FromWaja| matches!(line, FromWaja::Assistant { text } if text == "hello from the model");
    assert!(rest.iter().any(hello), "{rest:?}");
    assert_eq!(claude.wrote("started"), "");
    assert_eq!(front.close().0, Some(0));
}

/// Both ways in which it tells them. A number that is not there is not made up.
#[test]
fn what_it_tells_of_the_plan_is_kept() {
    let limits = |info: &str| format!(r#"event '{{"type":"rate_limit_event","rate_limit_info":{info}}}'"#);
    let all = r#"{"status":"allowed","rateLimitType":"five_hour","unifiedWindows":{"five_hour":{"status":"allowed","utilization":0.37,"resetsAt":1900000000},"seven_day":{"utilization":1.04,"resetsAt":1900500000},"seven_day_opus":{"utilization":0.9}}}"#;
    let one = r#"{"status":"allowed_warning","rateLimitType":"seven_day","utilization":0.915,"resetsAt":1900600000}"#;
    let none = r#"{"status":"allowed","rateLimitType":"five_hour","resetsAt":1900700000}"#;
    let does = |infos: &[&str]| {
        let told: Vec<String> = infos.iter().map(|info| limits(info)).collect();
        format!("hears; begins; {}; ends fine; hears", told.join("; "))
    };
    for (infos, five, week) in [
        (vec![all], json!([37, 1_900_000_000]), json!([100, 1_900_500_000])),
        (
            vec![all, one, none],
            json!([37, 1_900_000_000]),
            json!([92, 1_900_600_000]),
        ),
        (vec![none], json!(null), json!(null)),
    ] {
        let mut claude = Claude::new(&does(&infos));
        let mut front = claude.team("default", SHARED, vec![chat_text("PASS")]);
        through(&mut front, "no");
        assert_eq!(front.close().0, Some(0));
        let kept = std::fs::read(claude.machine.home().join("claude-code-quota.json")).unwrap_or_default();
        let kept: Value = serde_json::from_slice(&kept).unwrap_or_default();
        let of = |name: &str| match &kept[name] {
            Value::Null => Value::Null,
            window => json!([window["used"], window["resets"]]),
        };
        assert_eq!((of("five_hour"), of("week")), (five, week), "{infos:?}");
        assert!(kept.as_object().is_none_or(|all| all.len() == 2), "{kept}");
    }
}

/// It writes, changes, looks and searches in the copy that it was given.
const LANDS: &str = r#"
hears; begins
here=$(pwd -P)
if may t1 Write '{"file_path":"'"$here"'/note.txt","content":"hello"}'; then printf hello > note.txt; did t1 written; fi
may t2 Edit '{"file_path":"'"$here"'/keep.txt","old_string":"one","new_string":"two"}' && { printf two > keep.txt; did t2 ok; }
may t3 Bash '{"command":"ls src"}' && did t3 ok
may t4 Read '{"file_path":"'"$here"'/keep.txt"}' && did t4 ok
may t5 Grep '{"pattern":"x","path":"'"$here"'/src"}' && did t5 ok
may t6 Glob '{"pattern":"**/*.txt"}' && did t6 ok
ends "I wrote the note"
hears
"#;

#[test]
fn its_work_in_a_copy_lands() {
    for git in [false, true] {
        let mut claude = Claude::new(LANDS);
        let project = claude.machine.root().join("project");
        std::fs::write(project.join("keep.txt"), "one").unwrap();
        std::fs::write(project.join("src/a.rs"), "x").unwrap();
        if git {
            std::fs::write(project.join(".gitignore"), ".env\n").unwrap();
            for args in [
                vec!["init", "-q"],
                vec!["add", "."],
                vec![
                    "-c",
                    "user.name=T",
                    "-c",
                    "user.email=t@example.invalid",
                    "commit",
                    "-qm",
                    "base",
                ],
            ] {
                let done = std::process::Command::new("git")
                    .current_dir(&project)
                    .env_clear()
                    .env("PATH", "/usr/bin:/bin")
                    .env("HOME", claude.machine.root())
                    .args(args)
                    .output()
                    .unwrap();
                assert!(done.status.success());
            }
        }
        let job = json!({"agent": "Ada", "task": "Write"}).to_string();
        let land = json!({"steps": [2]}).to_string();
        let replies = vec![
            chat_tool_calls(&[("d1", "delegate", job.as_str())]),
            chat_text("PASS"),
            chat_tool_calls(&[("l1", "land", land.as_str())]),
            chat_text("done"),
        ];
        let mut front = claude.team("acceptEdits", "auto Ada worktree=required depth=3", replies);
        through(&mut front, "once");
        assert_eq!(
            std::fs::read_to_string(project.join("note.txt")).unwrap_or_default(),
            "hello"
        );
        assert_eq!(std::fs::read_to_string(project.join("keep.txt")).unwrap(), "two");
        assert_eq!(front.close().0, Some(0));
    }
}

/// Signed in with the Console: the work is billed to the API. A version may tell it only when it begins.
#[test]
fn work_that_would_be_billed_by_use_is_not_done() {
    let begins = r#"hears; begins | sed 's/"model"/"apiKeySource":"\/login managed key","model"/'; ends "did it on the API"; hears"#;
    let status = r#"{"loggedIn":true,"authMethod":"api_key"}"#;
    for (does, status) in [
        (begins, "no JSON"),
        (r#"hears; begins; ends "did it on the API"; hears"#, status),
    ] {
        let mut claude = Claude::new(does);
        std::fs::write(claude.machine.root().join("status"), status).unwrap();
        let mut front = claude.team("default", SHARED, vec![chat_text("PASS")]);
        through(&mut front, "no");
        let report = claude.report();
        assert!(!report.contains("did it on the API"), "{report}");
        assert!(report.contains("billed by use"), "{report}");
        assert_eq!(front.close().0, Some(0));
    }
}

#[test]
fn each_of_two_questions_at_once_gets_its_own_answer() {
    let mut claude = Claude::new(
        r#"
hears; begins
one='{"file_path":"'"$(pwd)"'/one.txt","content":"1"}'
two='{"file_path":"'"$(pwd)"'/two.txt","content":"2"}'
event '{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t1","name":"Write","input":'"$one"'}]}}'
event '{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t2","name":"Write","input":'"$two"'}]}}'
printf '%s\n' '{"jsonrpc":"2.0","id":"t1","method":"tools/call","params":{"name":"approve","arguments":{"tool_name":"Write","input":'"$one"',"tool_use_id":"t1"}}}' >&3
printf '%s\n' '{"jsonrpc":"2.0","id":"t2","method":"tools/call","params":{"name":"approve","arguments":{"tool_name":"Write","input":'"$two"',"tool_use_id":"t2"}}}' >&3
read -r verdict <&4; printf '%s\n' "$verdict" >> "$HOME/verdicts"
read -r verdict <&4; printf '%s\n' "$verdict" >> "$HOME/verdicts"
did t1 x; did t2 x true
ends "both"
hears
"#,
    );
    let mut front = claude.team("default", SHARED, vec![chat_text("PASS")]);
    let mut asks = vec![];
    loop {
        match front.next().expect("the turn ends") {
            FromWaja::Ask(ask) => {
                let allow = if ask.args["path"] == "one.txt" { "once" } else { "no" };
                front.send(&json!({"answer": {"id": ask.id, "allow": allow}}).to_string());
                asks.push(ask.args["path"].clone());
            }
            FromWaja::Done {} => break,
            FromWaja::Error { text } => panic!("{text}"),
            _ => {}
        }
    }
    assert_eq!(asks.len(), 2);
    let verdicts = claude.wrote("verdicts");
    for line in verdicts.lines() {
        assert_eq!(
            line.contains(r#"\"allow\""#),
            line.contains(r#""id":"t1""#),
            "{verdicts}"
        );
    }
    assert_eq!(front.close().0, Some(0));
}

/// It ends while the user is still asked.
#[test]
fn a_question_goes_when_the_program_that_asked_is_gone() {
    let mut claude = Claude::new(
        r#"
hears; begins
note='{"file_path":"'"$(pwd)"'/note.txt","content":"hello"}'
event '{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t1","name":"Write","input":'"$note"'}]}}'
printf '%s\n' '{"jsonrpc":"2.0","id":"t1","method":"tools/call","params":{"name":"approve","arguments":{"tool_name":"Write","input":'"$note"',"tool_use_id":"t1"}}}' >&3
sleep 1
exit 9
"#,
    );
    let mut front = claude.team("default", SHARED, vec![chat_text("sorry")]);
    while !matches!(front.next().expect("a question"), FromWaja::Ask(_)) {}
    claude.waits_until_gone();
    // nobody answers
    loop {
        match front.lines_within(Duration::from_secs(6)) {
            Some(FromWaja::Done {}) => break,
            Some(_) => {}
            None => panic!("the turn hangs on a question that nobody asks any more"),
        }
    }
    front.close();
}

/// What was used until it died, or until the user stopped it. One reply comes in pieces, each with the same count.
#[test]
fn what_work_used_that_did_not_end_is_counted() {
    for end in ["exit 9", "touch \"$HOME/waits\"; exec sleep 60"] {
        let mut claude = Claude::new(&format!(
            r#"
hears; begins
piece='{{"type":"assistant","message":{{"id":"m1","content":[{{"type":"text","text":"thinking"}}],"usage":{{"input_tokens":50000,"output_tokens":3}}}}}}'
event "$piece"; event "$piece"
event '{{"type":"assistant","message":{{"id":"m2","content":[],"usage":{{"input_tokens":1,"cache_read_input_tokens":20}}}}}}'
{end}
"#
        ));
        let mut front = claude.team("default", SHARED, vec![chat_text("sorry")]);
        if end != "exit 9" {
            let begun = std::time::Instant::now();
            while !claude.machine.root().join("waits").exists() {
                assert!(begun.elapsed() < LONG);
                std::thread::sleep(Duration::from_millis(20));
            }
            std::thread::sleep(Duration::from_millis(300)); // the pieces are on their way
            front.send(r#"{"command":{"id":2,"line":"stop"}}"#);
        }
        let mut used = vec![];
        loop {
            match front.next().expect("the turn ends") {
                FromWaja::Usage(usage) => used.extend(Sample::read(&usage["waja"])),
                FromWaja::Done {} | FromWaja::Error { .. } => break,
                _ => {}
            }
        }
        used.retain(|sample| sample.provider == "claude-code");
        let counts: Vec<_> = used.iter().map(|one| (one.input, one.cached, one.output)).collect();
        assert_eq!(counts, [(Some(50_021), Some(20), None)], "{end}");
        claude.waits_until_gone();
        front.close();
    }
}

/// It never reads its input, which does not fit into the pipe.
#[test]
fn a_program_that_does_not_read_is_stopped() {
    let mut claude = Claude::new("trap '' INT; exec sleep 60");
    std::fs::create_dir_all(claude.machine.home().join("agents/ada")).unwrap();
    let front = claude.team("default", SHARED, vec![]);
    front.close();
    claude.waits_until_gone();
    // the instructions of the agent are long
    std::fs::write(
        claude.machine.home().join("agents/ada/AGENT.md"),
        "Always write in English.\n".repeat(1280),
    )
    .unwrap();
    std::fs::remove_file(claude.machine.root().join("pid")).ok();
    let mut command = claude.command(&["--isolated", "pipe", "2"]);
    command
        .arg(format!(
            "permissions={}",
            json!({"defaultMode": "default", "permissions": {}})
        ))
        .stdin(std::process::Stdio::piped());
    let mut front = Front::spawn(command);
    session_id(front.next());
    front.send(&json!({"message": {"id": 1, "text": format!("@team {SHARED}\n{}", "ก".repeat(11990))}}).to_string());
    let begun = std::time::Instant::now();
    while claude.wrote("pid").is_empty() {
        front.lines_within(Duration::from_millis(20));
        assert!(begun.elapsed() < Duration::from_secs(10));
    }
    std::thread::sleep(Duration::from_millis(500));
    front.send(r#"{"command":{"id":2,"line":"stop"}}"#);
    while !matches!(
        front.next().expect("the end"),
        FromWaja::Error { .. } | FromWaja::Done {}
    ) {}
    claude.waits_until_gone();
    front.close();
}

/// Rules of an organization can take the place of ours, and then Claude Code reads without a question.
#[test]
fn a_tool_that_ran_without_a_question_ends_the_work() {
    let mut claude = Claude::new(
        r#"
hears; begins
event '{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t1","name":"Read","input":{"file_path":"'"$(pwd)"'/.env"}}]}}'
did t1 "$(cat .env)"
ends "The key is made-up"
hears
"#,
    );
    let mut front = claude.team("default", SHARED, vec![chat_text("PASS")]);
    let (asks, _) = through(&mut front, "no");
    assert!(asks.is_empty());
    let report = claude.report();
    assert!(!report.contains("The key is made-up"), "it is taken as done");
    front.close();
}

/// Without the first event nobody knows whether it asks.
#[test]
fn work_that_did_not_tell_how_it_began_does_not_count() {
    let mut claude = Claude::new("hears; ends \"did it unseen\"; hears");
    let mut front = claude.team("default", SHARED, vec![chat_text("PASS")]);
    through(&mut front, "no");
    assert!(!claude.report().contains("did it unseen"));
    front.close();
}

/// An error of the run has its reasons in `errors`, and no `result`.
#[test]
fn why_it_did_not_finish_is_told() {
    let mut claude = Claude::new(
        r#"hears; begins; event '{"type":"result","subtype":"error_during_execution","is_error":true,"errors":["the reason of it"],"usage":{}}'; hears"#,
    );
    let mut front = claude.team("default", SHARED, vec![]);
    through(&mut front, "no");
    let report = claude.report();
    assert!(report.contains("the reason of it"), "{report}");
    front.close();
}
