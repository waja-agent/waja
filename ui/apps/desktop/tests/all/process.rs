use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use waja_app::port::{
    AgentOrder, Call, ConnectApp, Incoming, Link, NewSchedule, Open, Port, RoomEdit, ScheduleOrder, Secret,
};
use waja_app::views::unfit::Unfit;
use waja_app::words;
use waja_desktop::process::{Processes, check, threads};
use waja_protocol::{
    Add, AgentNote, AgentSave, AgentSettings, Allow, AppSet, FromWaja, Level, RoomSave, SkillSave, ToWaja, encode_to,
};

use crate::{Folder, Heard, LIMIT, alive, ear, pairs, until};

/// What starts the life of a program: it says so, so that a test need not guess.
const READY: &str = r#"echo '{"turn":{"why":"message"}}'"#;

/// How long a program that does not end by itself has once its input is closed, and the most it may
/// take in a test.
const GRACE: Duration = Duration::from_secs(3);
const ENDS: Duration = Duration::from_secs(4);

fn processes(folder: &Folder, body: &str) -> Processes {
    Processes::new(folder.script("waja", body), pairs(&[("PATH", "/usr/bin:/bin")]))
}

fn new_chat(cwd: &Path) -> Open {
    Open {
        agent: None,
        rooms: false,
        chat: None,
        cwd: cwd.display().to_string(),
        every: false,
        permissions: Default::default(),
    }
}

/// Opens a new chat with a script.
fn open(folder: &Folder, body: &str) -> (Box<dyn Link>, Heard) {
    let (sink, heard) = ear();
    let link = processes(folder, body).open(new_chat(&folder.0), sink);
    (link.unwrap_or_else(|e| panic!("the program starts: {e}")), heard)
}

fn message(id: u64, text: &str) -> ToWaja {
    ToWaja::Message {
        compose: Default::default(),
        id,
        text: text.into(),
        hints: vec![],
    }
}

fn delta(text: &str) -> FromWaja {
    FromWaja::Delta { text: text.into() }
}

/// Waits for the end and checks that it came within the time of a program that does not listen:
/// not before it had its time, and not much later.
fn ends_in_time(since: Instant, heard: &Heard) -> Vec<FromWaja> {
    let (rest, said) = heard.end();
    let took = since.elapsed();
    assert_eq!(said, None);
    assert!(took >= GRACE && took < ENDS, "it ended after {took:?}");
    rest
}

// ---- a chat ----

#[test]
fn lines_arrive_in_order_and_the_end_is_told() {
    let folder = Folder::new();
    let body = r#"
        echo '{"session":{"id":"k3j9x0a1bc","protocol":2,"features":["approve"]}}'
        echo 'this is no message'
        echo '{"delta":{"text":7}}'
        echo ''
        printf '{"delta":{"te'
        sleep 0.05
        printf 'xt":"สวัสดี"}}\n{"later":{"a":1}}\n'
        while IFS= read -r line; do
            printf '%s\n' "$line" >> "$here/got"
            echo '{"done":{}}'
        done
        printf '{"delta":{"text":"the last line"}}'"#;
    let (link, heard) = open(&folder, body);
    let session = FromWaja::Session {
        id: "k3j9x0a1bc".into(),
        protocol: 2,
        features: vec!["approve".into()],
        agent: None,
    };
    assert_eq!(heard.message(), session);
    assert_eq!(heard.message(), delta("สวัสดี"), "lines that are no message are dropped");
    assert_eq!(heard.message(), FromWaja::Unknown("later".into()));
    let sent = [
        message(1_000_000, "one\ntwo"),
        ToWaja::Answer {
            id: 7,
            allow: Allow::Once,
        },
    ];
    for line in &sent {
        link.send(line);
        assert_eq!(heard.message(), FromWaja::Done {});
    }
    link.send(&message(1_000_001, "just before the end"));
    link.close();
    let (rest, said) = heard.end();
    assert_eq!(rest, [FromWaja::Done {}, delta("the last line")]);
    assert_eq!(said, None);
    let mut lines: Vec<String> = sent.iter().map(encode_to).collect();
    lines.push(encode_to(&message(1_000_001, "just before the end")));
    assert_eq!(folder.read("got").lines().collect::<Vec<_>>(), lines);
    assert!(!alive(&folder.pids()[0]));
}

/// The saved chat, the agent, whether every step is asked, and the arguments.
type Form = (
    Option<&'static str>,
    Option<&'static str>,
    bool,
    &'static [&'static str],
);

#[test]
fn a_chat_is_opened_with_its_options_in_its_folder() {
    let folder = Folder::new();
    let work = folder.file("the work");
    std::fs::create_dir(&work).unwrap();
    let before = std::env::current_dir().unwrap();
    let body = r#"pwd > "$here/pwd"; for arg; do printf '%s\n' "$arg"; done > "$here/args""#;
    let processes = processes(&folder, body);
    let forms: [Form; 4] = [
        (None, None, false, &["--isolated", "pipe", "2", "approve=auto"]),
        (
            None,
            Some("x1y2z3"),
            false,
            &["--isolated", "pipe", "2", "agent=x1y2z3", "approve=auto"],
        ),
        (
            None,
            None,
            true,
            &[
                "--isolated",
                "pipe",
                "2",
                r#"permissions={"defaultMode":"auto","permissions":{"alwaysAsk":true}}"#,
            ],
        ),
        (
            Some("k3j9x0a1bc"),
            None,
            false,
            &["--isolated", "resume", "k3j9x0a1bc", "pipe", "2", "approve=auto"],
        ),
    ];
    for (chat, agent, every, args) in forms {
        let (sink, heard) = ear();
        let open = Open {
            agent: agent.map(str::to_string),
            rooms: false,
            chat: chat.map(str::to_string),
            cwd: work.display().to_string(),
            every,
            permissions: Default::default(),
        };
        let _link = processes.open(open, sink).unwrap();
        assert_eq!(heard.end(), (vec![], None));
        assert_eq!(folder.read("args").lines().collect::<Vec<_>>(), args);
        assert_eq!(folder.read("pwd").trim_end(), work.display().to_string());
    }
    assert_eq!(std::env::current_dir().unwrap(), before);
}

#[test]
fn a_program_that_dies_says_why() {
    let folder = Folder::new();
    let body = r#"
        echo 'Not trusted yet, so not used: /work' >&2
        echo 'Error: the first one' >&2
        echo 'The chat says Error: of itself' >&2
        echo 'Error: The chat x is open in another session' >&2
        echo 'Error:no blank' >&2
        exit 1"#;
    let (link, heard) = open(&folder, body);
    let said = "The chat x is open in another session".to_string();
    assert_eq!(heard.end(), (vec![], Some(said)));
    link.send(&message(1, "nobody hears this")); // and nothing breaks
    link.close();
}

#[test]
fn a_flood_of_warnings_stops_nothing_and_hides_nothing() {
    let folder = Folder::new();
    // more than any pipe or socket holds: whole lines, and one line with no end in sight
    let body = r#"
        flood() { head -c 3000000 /dev/zero | tr '\0' "$1"; }
        flood w | fold -w 100 >&2
        echo >&2
        echo 'Error: the reason' >&2
        flood x >&2
        echo 'Error: not at the start of a line' >&2
        flood w | fold -w 100 >&2
        echo '{"done":{}}'"#;
    let (_link, heard) = open(&folder, body);
    assert_eq!(heard.end(), (vec![FromWaja::Done {}], Some("the reason".into())));
}

#[test]
fn close_ends_a_program_that_does_not_listen() {
    let folder = Folder::new();
    let (link, heard) = open(&folder, &format!("trap '' HUP INT TERM\n{READY}\nexec sleep 60"));
    heard.message();
    let start = Instant::now();
    link.close();
    link.close();
    assert!(start.elapsed() < Duration::from_secs(1), "close returns at once");
    assert_eq!(ends_in_time(start, &heard), []);
    assert!(!alive(&folder.pids()[0]));
}

#[test]
fn a_program_that_listens_has_its_time_to_end() {
    let folder = Folder::new();
    let body = format!("{READY}\ncat > /dev/null\nsleep 1\necho '{{\"done\":{{}}}}'");
    let (link, heard) = open(&folder, &body);
    heard.message();
    let start = Instant::now();
    link.close();
    assert_eq!(heard.end(), (vec![FromWaja::Done {}], None));
    assert!(start.elapsed() < GRACE, "and no longer than it needs");
}

#[test]
fn a_link_that_is_dropped_is_closed() {
    let folder = Folder::new();
    let (link, heard) = open(&folder, &format!("{READY}\ncat > \"$here/got\""));
    heard.message();
    link.send(&message(1, "still sent"));
    drop(link);
    assert_eq!(heard.end(), (vec![], None));
    assert_eq!(folder.read("got").trim_end(), encode_to(&message(1, "still sent")));
    assert!(!alive(&folder.pids()[0]));
}

#[test]
fn closing_one_program_leaves_the_others() {
    let (folder, other) = (Folder::new(), Folder::new());
    let (stuck, heard) = open(&folder, &format!("{READY}\nexec sleep 60"));
    let (link, answers) = open(&other, r#"while read -r line; do echo '{"done":{}}'; done"#);
    heard.message();
    let start = Instant::now();
    stuck.close();
    ends_in_time(start, &heard);
    link.send(&message(1, "are you there"));
    assert_eq!(answers.message(), FromWaja::Done {});
    link.close();
    assert_eq!(answers.end(), (vec![], None));
}

#[test]
fn sending_does_not_wait_for_a_program_that_does_not_read() {
    let folder = Folder::new();
    let (link, heard) = open(&folder, &format!("{READY}\nexec sleep 60"));
    heard.message();
    let long = message(1, &"ยาว".repeat(100_000));
    let start = Instant::now();
    for _ in 0..10 {
        link.send(&long);
    }
    let closed = Instant::now();
    link.close();
    // it would be a minute, and a busy machine takes its time to write so much down
    assert!(start.elapsed() < Duration::from_secs(20), "{:?}", start.elapsed());
    ends_in_time(closed, &heard);
    assert!(!alive(&folder.pids()[0]));
}

#[test]
fn a_program_that_never_stops_talking_is_ended_too() {
    let say = r#"yes '{"delta":{"text":"again"}}'"#;
    for body in [format!("exec {say}"), "exec cat /dev/zero".to_string()] {
        let folder = Folder::new();
        let (link, heard) = open(&folder, &body);
        folder.started(1);
        let start = Instant::now();
        link.close();
        let rest = ends_in_time(start, &heard);
        assert!(rest.iter().all(|line| *line == delta("again")));
        assert!(!alive(&folder.pids()[0]));
    }
}

#[test]
fn a_program_that_shuts_its_ears_or_its_mouth_is_let_go() {
    // its input: known once something is sent
    let folder = Folder::new();
    let (link, heard) = open(&folder, &format!("exec 0<&-\n{READY}\nexec sleep 60"));
    heard.message();
    let start = Instant::now();
    link.send(&message(1, "are you there"));
    ends_in_time(start, &heard);
    assert!(!alive(&folder.pids()[0]));
    // its output: nothing could come any more
    let folder = Folder::new();
    let start = Instant::now();
    let (_link, heard) = open(&folder, "exec 1>&-\nexec sleep 60");
    let (rest, said) = heard.end();
    assert_eq!((rest, said), (vec![], None));
    assert!(start.elapsed() >= GRACE, "{:?}", start.elapsed());
    assert!(!alive(&folder.pids()[0]));
}

#[test]
fn what_a_program_leaves_behind_holds_nothing_up() {
    let folder = Folder::new();
    // the sleeper has the input, the output and the errors of the program, which is gone
    let body = r#"
        sleep 60 <&0 &
        echo $! >> "$here/pids"
        echo '{"done":{}}'
        echo 'Error: the reason' >&2
        exit 1"#;
    let (link, heard) = open(&folder, body);
    for _ in 0..10 {
        link.send(&message(1, &"x".repeat(100_000)));
    }
    let start = Instant::now();
    assert_eq!(heard.end(), (vec![FromWaja::Done {}], Some("the reason".into())));
    assert!(start.elapsed() < Duration::from_secs(10), "{:?}", start.elapsed());
    assert!(alive(&folder.pids()[1]), "only its own program is ended by the app");
}

/// Whether this is the process in which the test `name` runs alone: there the threads and the open
/// files of the module can be counted. Else it starts that process and waits for the test in it.
fn alone(name: &str, env: &[(&str, &str)]) -> bool {
    const ALONE: &str = "WAJA_TEST_ALONE";
    if std::env::var_os(ALONE).is_some() {
        return true;
    }
    let alone = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", &format!("process::{name}"), "--nocapture"])
        .env_clear()
        .env(ALONE, "1")
        .env("TMPDIR", std::env::temp_dir())
        .envs(env.iter().copied())
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&alone.stdout) + String::from_utf8_lossy(&alone.stderr);
    assert!(alone.status.success() && said.contains("1 passed"), "{said}");
    false
}

/// How many files and sockets this process has open.
fn descriptors() -> usize {
    std::fs::read_dir("/dev/fd").expect("look at the open files").count()
}

#[test]
fn nothing_stays_when_the_app_has_let_go() {
    if !alone("nothing_stays_when_the_app_has_let_go", &[]) {
        return;
    }
    let before = descriptors();
    let holds = "sleep 60 <&0 & echo $! >> \"$here/pids\"";
    let bodies = [
        "cat > /dev/null".to_string(),
        "exit 1".to_string(),
        "exec sleep 60".to_string(),
        format!("{holds}\nexit 1"),
        format!("{holds}\nexec sleep 60"),
    ];
    let folders = bodies.each_ref().map(|_| Folder::new());
    let (mut links, mut ears) = (Vec::new(), Vec::new());
    for (folder, body) in folders.iter().zip(&bodies) {
        let (link, heard) = open(folder, body);
        link.send(&message(1, &"x".repeat(1_000_000))); // the thread that writes waits
        links.push(link);
        ears.push(heard);
        let processes = processes(folder, body);
        let query = Call::Query { what: "chats".into() };
        let _ = processes.run(&query, "/", Duration::from_millis(300));
    }
    assert!(threads() > 0, "they are counted");
    drop(links);
    for (folder, heard) in folders.iter().zip(ears) {
        heard.end();
        assert!(!alive(&folder.pids()[0]));
    }
    until("every thread has ended", || threads() == 0);
    assert_eq!(descriptors(), before);
}

#[test]
fn an_ended_chat_whose_link_is_kept_holds_nothing() {
    if !alone("an_ended_chat_whose_link_is_kept_holds_nothing", &[]) {
        return;
    }
    let folder = Folder::new();
    let before = descriptors();
    let chats: Vec<_> = (0..5)
        .map(|_| open(&folder, "read -r line; echo '{\"done\":{}}'"))
        .collect();
    assert!(threads() >= 5, "they are counted");
    for (link, heard) in &chats {
        link.send(&message(1, "the only one it reads"));
        assert_eq!(heard.end(), (vec![FromWaja::Done {}], None));
    }
    until("every thread has ended", || threads() == 0);
    assert_eq!(descriptors(), before);
    for (link, _) in &chats {
        link.send(&message(2, "nobody is there")); // and nothing happens
        link.close();
    }
    assert_eq!(threads(), 0);
}

#[test]
fn a_system_without_a_thread_to_give_is_told() {
    // no system has a stack of this size, so it refuses every thread
    let huge = (1_u64 << 46).to_string();
    if !alone(
        "a_system_without_a_thread_to_give_is_told",
        &[("RUST_MIN_STACK", &huge)],
    ) {
        return;
    }
    let folder = Folder::new();
    let refused = std::thread::Builder::new().spawn(|| {});
    assert!(refused.is_err(), "the system gives no thread");
    let processes = processes(&folder, "exec sleep 60");
    let (sink, heard) = ear();
    let error = processes.open(new_chat(&folder.0), sink).err().expect("an error");
    assert!(error.starts_with(words::WAJA_NOT_STARTED), "{error}");
    let ended = heard.0.try_recv();
    assert_eq!(ended, Err(mpsc::TryRecvError::Disconnected), "nothing is said");
    let answer = called(&processes, Call::Query { what: "chats".into() }, &folder.0);
    assert!(answer.is_err_and(|error| error.starts_with(words::WAJA_NOT_STARTED)));
    let children = Command::new("/usr/bin/pgrep")
        .args(["-P", &std::process::id().to_string()])
        .env_clear()
        .output()
        .expect("run pgrep");
    assert_eq!(String::from_utf8_lossy(&children.stdout), "", "the program is ended");
    assert_eq!(threads(), 0);
}

#[test]
fn a_sink_may_use_its_link() {
    let folder = Folder::new();
    let kept: Arc<Mutex<Option<Box<dyn Link>>>> = Arc::default();
    let (sent, heard) = mpsc::channel();
    let link = kept.clone();
    let sink = Arc::new(move |incoming| {
        let mut link = link.lock().unwrap();
        match &incoming {
            Incoming::Message(FromWaja::Queued { .. }) => link.as_ref().unwrap().send(&message(2, "from inside")),
            Incoming::Message(FromWaja::Read { .. }) => link.as_ref().unwrap().close(),
            Incoming::Message(FromWaja::Done {}) => drop(link.take()),
            _ => {}
        }
        sent.send(incoming).unwrap();
    });
    let body = r#"
        read -r line
        echo '{"queued":{"id":1}}'
        read -r line
        echo '{"read":{"id":1}}'
        cat > /dev/null
        echo '{"done":{}}'"#;
    let mut held = kept.lock().unwrap(); // the sink waits for its link
    let link = processes(&folder, body).open(new_chat(&folder.0), sink).unwrap();
    link.send(&message(1, "go"));
    *held = Some(link);
    drop(held);
    let said = [FromWaja::Queued { id: 1 }, FromWaja::Read { id: 1 }, FromWaja::Done {}];
    assert_eq!(Heard(heard).end(), (said.to_vec(), None));
    assert!(kept.lock().unwrap().is_none());
}

#[test]
fn what_a_program_leaves_behind_may_go_on_talking() {
    let folder = Folder::new();
    let body = r#"
        echo '{"done":{}}'
        yes '{"delta":{"text":"again"}}' &
        echo $! >> "$here/pids"
        exit 1"#;
    let start = Instant::now();
    let (_link, heard) = open(&folder, body);
    assert_eq!(heard.message(), FromWaja::Done {});
    heard.end();
    assert!(start.elapsed() < Duration::from_secs(10), "{:?}", start.elapsed());
}

#[test]
fn a_slow_sink_gets_the_last_line() {
    let folder = Folder::new();
    let body = r#"
        yes '{"delta":{"text":"again"}}' | head -n 20000
        echo '{"done":{}}'"#;
    let count = Arc::new(Mutex::new(0));
    let (sent, heard) = mpsc::channel();
    let counted = count.clone();
    let sink = Arc::new(move |incoming| {
        let mut count = counted.lock().unwrap();
        *count += 1;
        if [1, 19_700, 19_900].contains(&*count) {
            std::thread::sleep(Duration::from_millis(1200)); // longer than anything waits for the rest
        }
        if incoming != Incoming::Message(delta("again")) {
            sent.send(incoming).unwrap();
        }
    });
    let _link = processes(&folder, body).open(new_chat(&folder.0), sink).unwrap();
    assert_eq!(Heard(heard).end(), (vec![FromWaja::Done {}], None));
    assert_eq!(*count.lock().unwrap(), 20_002, "every line, and the end");
}

#[test]
fn a_program_that_cannot_be_started_is_told() {
    let folder = Folder::new();
    let missing = Processes::new(folder.file("nothing"), vec![]);
    let (sink, heard) = ear();
    let error = missing.open(new_chat(&folder.0), sink).err().expect("an error");
    assert!(error.starts_with(words::WAJA_NOT_STARTED), "{error}");
    let ended = heard.0.recv_timeout(LIMIT);
    assert_eq!(ended, Err(mpsc::RecvTimeoutError::Disconnected), "nothing is said");
    let (sink, _) = ear();
    let there = processes(&folder, "exit 0");
    let error = there.open(new_chat(&folder.file("no folder")), sink).err();
    assert_eq!(error.as_deref(), Some(words::FOLDER_NOT_THERE));
}

// ---- the environment ----

#[test]
fn the_child_gets_only_the_named_variables() {
    let folder = Folder::new();
    // The names alone: no value is written anywhere.
    let body = r#"awk 'BEGIN { for (name in ENVIRON) print name }' > "$here/names""#;
    let named = [
        ("HOME", "/nowhere"),
        ("USER", "somebody"),
        ("LOGNAME", "somebody"),
        ("SHELL", "/bin/sh"),
        ("TMPDIR", "/tmp"),
        ("LANG", "th_TH.UTF-8"),
        ("PATH", "/usr/bin:/bin"),
        ("WAJA_HOME", "/nowhere/.waja"),
    ];
    let processes = Processes::new(folder.script("waja", body), pairs(&named));
    let names = || {
        let text = folder.read("names");
        // what the shell sets of itself
        let given = text
            .lines()
            .filter(|name| !["PWD", "OLDPWD", "SHLVL", "_"].contains(name));
        let mut names: Vec<String> = given.map(str::to_string).collect();
        names.sort();
        names
    };
    let mut wanted = named.map(|(name, _)| name.to_string());
    wanted.sort();
    let (sink, heard) = ear();
    let _link = processes.open(new_chat(&folder.0), sink).unwrap();
    heard.end();
    assert_eq!(names(), wanted);
    std::fs::remove_file(folder.file("names")).unwrap();
    processes
        .run(&Call::Query { what: "chats".into() }, "/", LIMIT)
        .unwrap();
    assert_eq!(names(), wanted);
}

// ---- short commands ----

/// The answer to a call, and that it came once.
fn called(processes: &Processes, call: Call, cwd: &Path) -> Result<String, String> {
    let (sent, answers) = mpsc::channel();
    let done = Box::new(move |answer| sent.send(answer).unwrap());
    processes.call(call, &cwd.display().to_string(), done);
    let answer = answers.recv_timeout(LIMIT).expect("an answer in time");
    assert!(answers.recv_timeout(LIMIT).is_err(), "one answer");
    answer
}

#[test]
fn every_call_has_its_form() {
    let folder = Folder::new();
    let body = r#"
        pwd > "$here/pwd"
        for arg; do printf '%s\n' "$arg"; done > "$here/args"
        cat > "$here/input"
        echo 'a warning' >&2
        printf 'first\nlast\n'"#;
    let processes = processes(&folder, body);
    let text = str::to_string;
    let provider = |url: &str| Call::Provider {
        name: text("litellm"),
        url: text(url),
    };
    let trust = |on: bool| Call::Trust {
        folder: text("/work/my app"),
        on,
    };
    let url = "http://localhost:4000";
    let rules = serde_json::json!({"defaultMode": "plan", "permissions": {"deny": ["Bash(rm  -rf *)"]}});
    let forms: [(Call, &[&str], &str); 10] = [
        (Call::Query { what: text("chats") }, &["query", "chats"], ""),
        (
            Call::Rules {
                sent: waja_protocol::Permissions::read(&rules),
            },
            &["query", "permissions", &rules.to_string()],
            "",
        ),
        (
            Call::Query {
                what: text("chat k3j9"),
            },
            &["query", "chat", "k3j9"],
            "",
        ),
        (provider(url), &["provider", "litellm", url], ""),
        (provider(""), &["provider", "litellm"], ""),
        (Call::Model { id: text("gpt-5") }, &["model", "gpt-5"], ""),
        (trust(true), &["trust", "only", "/work/my app"], ""),
        (trust(false), &["trust", "off", "only", "/work/my app"], ""),
        (
            Call::Rename {
                chat: text("k3j9"),
                title: text("ชื่อ ใหม่"),
            },
            &["chat", "rename", "k3j9"],
            "ชื่อ ใหม่\n",
        ),
        (Call::Delete { chat: text("k3j9") }, &["chat", "delete", "k3j9"], ""),
    ];
    for (call, args, input) in forms {
        let name = format!("{call:?}");
        let answer = called(&processes, call, &folder.0);
        assert_eq!(answer.as_deref(), Ok("first\nlast"), "{name}");
        assert_eq!(folder.read("args").lines().collect::<Vec<_>>(), args, "{name}");
        assert_eq!(folder.read("input"), input, "{name}");
        assert_eq!(folder.read("pwd").trim_end(), folder.0.display().to_string());
    }
}

#[test]
fn an_agent_is_saved_over_the_input() {
    let folder = Folder::new();
    let body = r#"
        for arg; do printf '%s\n' "$arg"; done > "$here/args"
        cat > "$here/input""#;
    let processes = processes(&folder, body);
    let settings = AgentSettings::checked(&serde_json::json!({"v": 1, "name": "Ann"})).unwrap();
    let save = AgentSave {
        settings,
        instructions: "Be brief.\nAlways.".into(),
        hash: Some("h1".into()),
    };
    let text = str::to_string;
    let order = |what| Call::Agent {
        id: text("x1y2z3"),
        what,
    };
    let note = |value: &str, waiting| AgentNote {
        key: text("n1"),
        value: text(value),
        waiting,
    };
    let json = format!("{}\n", save.value());
    let forms: [(Call, &[&str], &str); 10] = [
        (
            Call::SaveAgent {
                id: Some(text("x1y2z3")),
                save: save.clone(),
            },
            &["agent", "save", "x1y2z3"],
            &json,
        ),
        (Call::SaveAgent { id: None, save }, &["agent", "save"], &json),
        (order(AgentOrder::Delete), &["agent", "delete", "x1y2z3"], ""),
        (order(AgentOrder::Reset), &["agent", "reset", "x1y2z3"], ""),
        (order(AgentOrder::Hide), &["agent", "hide", "x1y2z3"], ""),
        (order(AgentOrder::Show), &["agent", "show", "x1y2z3"], ""),
        (
            order(AgentOrder::Keep(note("It is \"day\" 28", true))),
            &["agent", "keep", "x1y2z3", "n1"],
            "{\"value\":\"It is \\\"day\\\" 28\",\"waiting\":true}\n",
        ),
        (
            order(AgentOrder::Forget(note("Tea", false))),
            &["agent", "forget", "x1y2z3", "n1"],
            "{\"value\":\"Tea\",\"waiting\":false}\n",
        ),
        (
            order(AgentOrder::Remember(text("Tea,\nnot coffee"))),
            &["agent", "remember", "x1y2z3"],
            "{\"value\":\"Tea,\\nnot coffee\"}\n",
        ),
        (Call::Release { chat: text("k3j9") }, &["chat", "release", "k3j9"], ""),
    ];
    goes_out(&processes, &folder, forms);
}

/// Each call starts `waja` with these arguments, and this goes on its input.
fn goes_out<const N: usize>(processes: &Processes, folder: &Folder, forms: [(Call, &[&str], &str); N]) {
    for (call, args, input) in forms {
        let name = format!("{call:?}");
        assert_eq!(called(processes, call, &folder.0), Ok(String::new()), "{name}");
        assert_eq!(folder.read("args").lines().collect::<Vec<_>>(), args, "{name}");
        assert_eq!(folder.read("input"), input, "{name}");
    }
}

/// What the user wrote is on no command line, also when it has several lines.
#[test]
fn the_call_reaches_waja_as_one_line() {
    let folder = Folder::new();
    let body = r#"
        for arg; do printf '%s\n' "$arg"; done > "$here/args"
        cat > "$here/input""#;
    let processes = processes(&folder, body);
    let (chat, id) = ("k3j9".to_string(), "x1y2z3".to_string());
    let (when, text) = ("daily 09:00".to_string(), "Look,\n\"all\"".to_string());
    let add = ScheduleOrder::Add {
        when: when.clone(),
        text: text.clone(),
    };
    let remove = ScheduleOrder::Remove {
        when: when.clone(),
        text: text.clone(),
    };
    let new = NewSchedule {
        cwd: "/work/a b".into(),
        when,
        text,
    };
    goes_out(
        &processes,
        &folder,
        [
            (
                Call::Schedule {
                    chat: chat.clone(),
                    order: add,
                },
                &["chat", "schedule", "k3j9"],
                "{\"add\":{\"when\":\"daily 09:00\",\"text\":\"Look,\\n\\\"all\\\"\"}}\n",
            ),
            (
                Call::Schedule { chat, order: remove },
                &["chat", "schedule", "k3j9"],
                "{\"remove\":{\"when\":\"daily 09:00\",\"text\":\"Look,\\n\\\"all\\\"\"}}\n",
            ),
            (
                Call::ScheduleAgent { id, order: new },
                &["agent", "schedule", "x1y2z3"],
                "{\"cwd\":\"/work/a b\",\"when\":\"daily 09:00\",\"text\":\"Look,\\n\\\"all\\\"\"}\n",
            ),
        ],
    );
}

#[test]
fn a_draft_of_an_agent_is_asked_for_with_its_name_and_job() {
    let folder = Folder::new();
    let body = r#"
        for arg; do printf '%s\n' "$arg"; done > "$here/args"
        cat > "$here/input"
        pwd > "$here/pwd"
        echo '{"instructions":"Be brief."}'"#;
    let processes = processes(&folder, body);
    let (sent, answers) = mpsc::channel();
    let done = Box::new(move |answer| sent.send(answer).unwrap());
    let cwd = folder.0.display().to_string();
    assert!(processes.draft_agent(&cwd, "Ann", "Sums up \"all\"", done));
    let answer = answers.recv_timeout(LIMIT).expect("an answer in time");
    assert_eq!(answer, Ok(r#"{"instructions":"Be brief."}"#.into()));
    assert_eq!(folder.read("args"), "query\ndraft-agent\n");
    let input: serde_json::Value = serde_json::from_str(&folder.read("input")).unwrap();
    assert_eq!(input, serde_json::json!({"name": "Ann", "job": "Sums up \"all\""}));
    assert_eq!(folder.read("pwd").trim_end(), cwd);
}

#[test]
fn a_key_is_on_no_command_line() {
    const KEY: &str = "sk-test-0123456789";
    let folder = Folder::new();
    let body = r#"
        for arg; do printf '%s\n' "$arg"; done > "$here/args"
        awk 'BEGIN { for (name in ENVIRON) print ENVIRON[name] }' > "$here/values"
        cat > "$here/input"
        echo 'Error: The key is not taken' >&2
        exit 1"#;
    let call = Call::Key {
        provider: "custom".into(),
        key: Secret::new(KEY.into()),
    };
    assert!(!format!("{call:?}").contains(KEY));
    // the environment is made by the test here: two variables and nothing of the real one
    let answer = called(&processes(&folder, body), call, &folder.0);
    assert_eq!(answer, Err("The key is not taken".into()));
    assert_eq!(folder.read("args"), "key\nset\ncustom\n");
    assert!(!folder.read("values").contains(KEY));
    assert_eq!(folder.read("input"), format!("{KEY}\n"));
}

#[test]
fn a_key_and_a_name_are_one_line() {
    let folder = Folder::new();
    let processes = processes(&folder, r#"cat > "$here/input""#);
    let key = |text: &str| Call::Key {
        provider: "custom".into(),
        key: Secret::new(text.into()),
    };
    let name = |text: &str| Call::Rename {
        chat: "k3j9".into(),
        title: text.into(),
    };
    let calls: [&dyn Fn(&str) -> Call; 2] = [&key, &name];
    for call in calls {
        for text in ["first\nsecond", "\nfirst", "first\n\n", "first\r\nsecond\n"] {
            let answer = called(&processes, call(text), &folder.0);
            assert_eq!(answer, Err(words::ONE_LINE.into()), "{text:?}");
        }
        assert!(folder.pids().is_empty(), "no program is started for it");
    }
    assert!(!words::ONE_LINE.contains("first"));
    for call in calls {
        for text in ["first", "first\n", "first\r\n"] {
            assert_eq!(called(&processes, call(text), &folder.0), Ok(String::new()), "{text:?}");
            assert_eq!(folder.read("input"), "first\n", "{text:?}");
        }
    }
}

#[test]
fn a_call_that_fails_says_why() {
    let query = || Call::Query { what: "chats".into() };
    let fails = |body: &str| {
        let folder = Folder::new();
        called(&processes(&folder, body), query(), &folder.0).expect_err("it failed")
    };
    let said = "echo half; echo 'Error: one' >&2; echo 'Error: No chat x' >&2; echo bye >&2; exit 1";
    assert_eq!(fails(said), "No chat x");
    assert_eq!(fails("echo half; echo 'just so' >&2; exit 3"), words::WAJA_SAID_NOTHING);
    assert_eq!(fails("kill -KILL $$"), words::WAJA_SAID_NOTHING);
    let folder = Folder::new();
    let missing = Processes::new(folder.file("nothing"), vec![]);
    let error = called(&missing, query(), &folder.0).expect_err("it is not there");
    assert!(error.starts_with(words::WAJA_NOT_STARTED), "{error}");
}

#[test]
fn what_changes_something_runs_in_its_order() {
    let folder = Folder::new();
    // the provider takes its time, until the file `go` is there
    let body = r#"
        echo "begin $1 $2" >> "$here/log"
        if [ "$1" = provider ]; then
            while [ ! -e "$here/go" ]; do sleep 0.05; done
        fi
        echo "end $1 $2" >> "$here/log"
        echo "$1""#;
    let processes = processes(&folder, body);
    let (sent, answers) = mpsc::channel();
    let call = |call: Call| {
        let sent = sent.clone();
        let done = Box::new(move |answer| sent.send(answer).unwrap());
        processes.call(call, &folder.0.display().to_string(), done);
    };
    let text = str::to_string;
    call(Call::Provider {
        name: text("ollama"),
        url: text(""),
    });
    call(Call::Key {
        provider: text("ollama"),
        key: Secret::new(text("k")),
    });
    call(Call::Model { id: text("m1") });
    call(Call::Delete { chat: text("k3j9") });
    // a question does not wait for them
    call(Call::Query { what: text("chats") });
    let next = || answers.recv_timeout(LIMIT).expect("an answer in time").unwrap();
    assert_eq!(next(), "query");
    std::fs::write(folder.file("go"), "").unwrap();
    assert_eq!([next(), next(), next(), next()], ["provider", "key", "model", "chat"]);
    let log = folder.read("log");
    let log: Vec<&str> = log.lines().filter(|line| !line.ends_with("query chats")).collect();
    let runs = ["provider ollama", "key set", "model m1", "chat delete"];
    let wanted: Vec<String> = runs
        .iter()
        .flat_map(|run| [format!("begin {run}"), format!("end {run}")])
        .collect();
    assert_eq!(log, wanted);
    // and one more begins anew
    call(Call::Model { id: text("m2") });
    assert_eq!(next(), "model");
}

// ---- an app ----

/// What a connection tells: the page to sign in, and its end.
#[derive(Debug, PartialEq)]
enum Told {
    Visit(String),
    Done(Result<String, String>),
}

/// Connects an app with a script, and gives what holds the connection.
fn connects(processes: &Processes, folder: &Folder, order: ConnectApp) -> (Box<dyn Send>, mpsc::Receiver<Told>) {
    let (sent, told) = mpsc::channel();
    let visits = sent.clone();
    let visit = Box::new(move |url| visits.send(Told::Visit(url)).unwrap());
    let done = Box::new(move |result| sent.send(Told::Done(result)).unwrap());
    let holds = processes.connect_app(order, &folder.0.display().to_string(), visit, done);
    (holds.expect("apps can be connected here"), told)
}

/// It waits for the browser until the file `go` is there.
const SIGNS_IN: &str = r#"
    case "$1 $2" in
    "app connect")
        for arg; do printf '%s\n' "$arg"; done > "$here/args"
        cat > "$here/input"
        echo '{"visit":{"url":"https://mcp.example.com/authorize?state=1"}}'
        while [ ! -e "$here/go" ]; do sleep 0.05; done
        echo '{"app":{"id":"linear"}}';;
    *) echo "$1 $2";;
    esac"#;

#[test]
fn a_change_is_saved_while_an_app_waits_for_the_browser() {
    let folder = Folder::new();
    let processes = processes(&folder, SIGNS_IN);
    let id = || Some("linear".to_string());
    let order = ConnectApp {
        id: id(),
        ..Default::default()
    };
    let (_holds, told) = connects(&processes, &folder, order);
    let page = "https://mcp.example.com/authorize?state=1";
    assert_eq!(told.recv_timeout(LIMIT), Ok(Told::Visit(page.into())));
    let model = Call::Model { id: "gpt-5".into() };
    assert_eq!(called(&processes, model, &folder.0), Ok("model gpt-5".into()));
    assert!(told.try_recv().is_err(), "it still waits");
    std::fs::write(folder.file("go"), "").unwrap();
    let app = r#"{"app":{"id":"linear"}}"#;
    assert_eq!(told.recv_timeout(LIMIT), Ok(Told::Done(Ok(app.into()))));
    assert!(told.recv_timeout(LIMIT).is_err(), "it is told once");
    assert_eq!(folder.read("args"), "app\nconnect\nlinear\n");
    assert_eq!(folder.read("input"), "{}\n");
}

#[test]
fn a_provider_is_signed_in_to_and_out_of_by_its_name() {
    let folder = Folder::new();
    let body = r#"
        printf '%s\n' "$*" >> "$here/args"
        [ "$2" = connect ] && { cat > "$here/input"; echo '{"visit":{"url":"https://auth.openai.com/authorize?state=1"}}'; }
        echo '{"ok":{}}'"#;
    let processes = processes(&folder, body);
    let order = ConnectApp {
        provider: Some("chatgpt".into()),
        ..Default::default()
    };
    let (_holds, told) = connects(&processes, &folder, order);
    let page = "https://auth.openai.com/authorize?state=1";
    assert_eq!(told.recv_timeout(LIMIT), Ok(Told::Visit(page.into())));
    assert_eq!(told.recv_timeout(LIMIT), Ok(Told::Done(Ok(r#"{"ok":{}}"#.into()))));
    assert_eq!(folder.read("input"), "", "there is nothing to be told");
    let provider = "chatgpt".into();
    let out = called(&processes, Call::SignOut { provider }, &folder.0);
    assert_eq!(out, Ok(r#"{"ok":{}}"#.into()));
    assert_eq!(
        folder.read("args"),
        "account connect chatgpt\naccount disconnect chatgpt\n"
    );
}

#[test]
fn claude_code_is_switched_on_and_off() {
    let folder = Folder::new();
    let body = r#"printf '%s\n' "$*" >> "$here/args"; echo '{"ok":{}}'"#;
    let processes = processes(&folder, body);
    for on in [true, false] {
        let done = called(&processes, Call::LetClaude { on }, &folder.0);
        assert_eq!(done, Ok(r#"{"ok":{}}"#.into()));
    }
    assert_eq!(folder.read("args"), "claude on\nclaude off\n");
}

#[test]
fn giving_up_ends_the_program() {
    let folder = Folder::new();
    let (holds, told) = connects(&processes(&folder, SIGNS_IN), &folder, ConnectApp::default());
    assert!(matches!(told.recv_timeout(LIMIT), Ok(Told::Visit(_))));
    let pid = folder.pids()[0].clone();
    assert!(alive(&pid));
    let since = Instant::now();
    drop(holds);
    until("the program is gone", || !alive(&pid));
    assert!(since.elapsed() < ENDS, "it does not wait for the user");
    assert!(matches!(told.recv_timeout(LIMIT), Ok(Told::Done(Err(_)))));
}

#[test]
fn the_key_of_an_app_is_on_no_command_line() {
    const KEY: &str = "ghp_0123456789";
    let folder = Folder::new();
    let body = r#"
        for arg; do printf '%s\n' "$arg"; done > "$here/args"
        awk 'BEGIN { for (name in ENVIRON) print ENVIRON[name] }' > "$here/values"
        cat > "$here/input"
        echo 'Error: The app does not take this key' >&2
        exit 1"#;
    let order = ConnectApp {
        id: None,
        url: Some("https://mcp.example.com/mcp".into()),
        title: Some("งาน \"ของฉัน\"\n".into()),
        key: Some(Secret::new(KEY.into())),
        provider: None,
    };
    assert!(!format!("{order:?}").contains(KEY));
    let (_holds, told) = connects(&processes(&folder, body), &folder, order);
    let why = "The app does not take this key";
    assert_eq!(told.recv_timeout(LIMIT), Ok(Told::Done(Err(why.into()))));
    assert_eq!(folder.read("args"), "app\nconnect\n");
    assert!(!folder.read("values").contains(KEY));
    let input = folder.read("input");
    assert_eq!(input.lines().count(), 1, "{input}");
    let input: serde_json::Value = serde_json::from_str(&input).unwrap();
    let url = "https://mcp.example.com/mcp";
    let title = "งาน \"ของฉัน\"\n";
    assert_eq!(input, serde_json::json!({"key": KEY, "url": url, "title": title}));
}

#[test]
fn what_is_set_for_an_app_goes_over_the_input() {
    let folder = Folder::new();
    let processes = processes(
        &folder,
        r#"for arg; do printf '%s\n' "$arg"; done > "$here/args"; cat > "$here/input""#,
    );
    let id = || "linear".to_string();
    let set = AppSet {
        tools: [("list_issues".to_string(), Level::Allow)].into(),
        other: Some(Level::Off),
        agents: [("office".to_string(), false)].into(),
    };
    let forms: [(Call, &[&str], &str); 3] = [
        (
            Call::SetApp { id: id(), set },
            &["app", "set", "linear"],
            "{\"tools\":{\"list_issues\":\"allow\"},\"agents\":{\"office\":false},\"other\":\"off\"}\n",
        ),
        (Call::DisconnectApp { id: id() }, &["app", "disconnect", "linear"], ""),
        (Call::RefreshApp { id: id() }, &["app", "refresh", "linear"], ""),
    ];
    goes_out(&processes, &folder, forms);
}

#[test]
fn what_is_done_with_packages_goes_over_the_input() {
    let folder = Folder::new();
    let processes = processes(
        &folder,
        r#"for arg; do printf '%s\n' "$arg"; done > "$here/args"; cat > "$here/input""#,
    );
    let link = "https://github.com/ann/skills/tree/main/pdf";
    let add = Add {
        hash: "9f86d0".into(),
        agents: vec!["office".into()],
        files: None,
        keep: Some(true),
    };
    let save = SkillSave {
        title: "รายงาน".into(),
        says: "ทุก\nสัปดาห์".into(),
        text: "# Steps\n".into(),
        hash: Some("abc".into()),
    };
    let form = "{\"title\":\"รายงาน\",\"says\":\"ทุก\\nสัปดาห์\",\"text\":\"# Steps\\n\",\"hash\":\"abc\"}\n";
    let forms: [(Call, &[&str], &str); 7] = [
        (
            Call::CheckPackage { source: link.into() },
            &["library", "check"],
            &format!("{{\"source\":\"{link}\"}}\n"),
        ),
        (
            Call::CheckUpdate { id: "skill/pdf".into() },
            &["library", "check"],
            "{\"id\":\"skill/pdf\"}\n",
        ),
        (Call::News, &["library", "news"], ""),
        (
            Call::AddPackage {
                number: "0123".into(),
                add,
            },
            &["library", "add", "0123"],
            "{\"hash\":\"9f86d0\",\"agents\":[\"office\"],\"keep\":true}\n",
        ),
        (
            Call::RemovePackage { id: "skill/pdf".into() },
            &["library", "remove", "skill/pdf"],
            "",
        ),
        (
            Call::SaveSkill {
                name: Some("my report".into()),
                save,
            },
            &["skill", "save", "my report"],
            form,
        ),
        (
            Call::DeleteSkill {
                name: "my report".into(),
            },
            &["skill", "delete", "my report"],
            "",
        ),
    ];
    goes_out(&processes, &folder, forms);
}

#[test]
fn what_is_done_with_rooms_goes_over_the_input() {
    let folder = Folder::new();
    let processes = processes(
        &folder,
        r#"for arg; do printf '%s\n' "$arg"; done > "$here/args"; cat > "$here/input""#,
    );
    let save = RoomSave {
        name: "งานขาย".into(),
        folder: "/Users/ann/sales".into(),
        agents: vec!["ann".into(), "ben".into()],
        lead: "ben".into(),
        rules: Default::default(),
    };
    let form = "{\"name\":\"งานขาย\",\"folder\":\"/Users/ann/sales\",\"agents\":[\"ann\",\"ben\"],\"lead\":\"ben\"}\n";
    let new = Call::SaveRoom {
        id: None,
        save: save.clone(),
    };
    let id = Some("abc".to_string());
    let edit = |what| Call::EditRoom { id: "abc".into(), what };
    let note = |value: &str, waiting| AgentNote {
        key: "n1".into(),
        value: value.into(),
        waiting,
    };
    let (when, text) = ("daily 09:30".to_string(), "Sum up,\n\"all\"".to_string());
    let add = ScheduleOrder::Add {
        when: when.clone(),
        text: text.clone(),
    };
    let remove = ScheduleOrder::Remove { when, text };
    let time = |order, to: &[&str]| {
        let to = to.iter().map(|id| id.to_string()).collect();
        edit(RoomEdit::Schedule { order, to })
    };
    let forms: [(Call, &[&str], &str); 8] = [
        (new, &["room", "save"], form),
        (Call::SaveRoom { id, save }, &["room", "save", "abc"], form),
        (Call::DeleteRoom { id: "abc".into() }, &["room", "delete", "abc"], ""),
        (
            edit(RoomEdit::Keep(note("It is \"day\" 28", true))),
            &["room", "keep", "abc", "n1"],
            "{\"value\":\"It is \\\"day\\\" 28\",\"waiting\":true}\n",
        ),
        (
            edit(RoomEdit::Forget(note("Tea", false))),
            &["room", "forget", "abc", "n1"],
            "{\"value\":\"Tea\",\"waiting\":false}\n",
        ),
        (
            edit(RoomEdit::Remember("Tea,\nnot coffee".into())),
            &["room", "note", "abc"],
            "{\"value\":\"Tea,\\nnot coffee\"}\n",
        ),
        (
            time(add, &["ben"]),
            &["room", "schedule", "abc"],
            "{\"add\":{\"when\":\"daily 09:30\",\"text\":\"Sum up,\\n\\\"all\\\"\",\"to\":[\"ben\"]}}\n",
        ),
        (
            time(remove, &[]),
            &["room", "schedule", "abc"],
            "{\"remove\":{\"when\":\"daily 09:30\",\"text\":\"Sum up,\\n\\\"all\\\"\",\"to\":[]}}\n",
        ),
    ];
    goes_out(&processes, &folder, forms);
}

#[test]
fn a_change_does_not_wait_for_a_repository() {
    let folder = Folder::new();
    let body = r#"
        if [ "$1" = library ]; then
            while [ ! -e "$here/go" ]; do sleep 0.05; done
        fi
        echo "$1 $2""#;
    let processes = processes(&folder, body);
    let (sent, answers) = mpsc::channel();
    let source = "https://github.com/ann/skills".to_string();
    for call in [Call::CheckPackage { source }, Call::News] {
        let sent = sent.clone();
        let done = Box::new(move |answer| sent.send(answer).unwrap());
        processes.call(call, &folder.0.display().to_string(), done);
    }
    let model = Call::Model { id: "gpt-5".into() };
    assert_eq!(called(&processes, model, &folder.0), Ok("model gpt-5".into()));
    assert!(answers.try_recv().is_err());
    std::fs::write(folder.file("go"), "").unwrap();
    let mut both: Vec<_> = (0..2).map(|_| answers.recv_timeout(LIMIT).unwrap().unwrap()).collect();
    both.sort();
    assert_eq!(both, ["library check", "library news"]);
}

#[test]
fn a_change_does_not_wait_for_the_server_of_an_app() {
    let folder = Folder::new();
    let body = r#"
        if [ "$2" = refresh ]; then
            while [ ! -e "$here/go" ]; do sleep 0.05; done
        fi
        echo "$1 $2""#;
    let processes = processes(&folder, body);
    let (sent, answers) = mpsc::channel();
    let refresh = Call::RefreshApp { id: "linear".into() };
    let done = Box::new(move |answer| sent.send(answer).unwrap());
    processes.call(refresh, &folder.0.display().to_string(), done);
    let model = Call::Model { id: "gpt-5".into() };
    assert_eq!(called(&processes, model, &folder.0), Ok("model gpt-5".into()));
    assert!(answers.try_recv().is_err());
    std::fs::write(folder.file("go"), "").unwrap();
    assert_eq!(answers.recv_timeout(LIMIT), Ok(Ok("app refresh".into())));
}

#[test]
fn a_listener_that_fails_holds_no_change_up() {
    let folder = Folder::new();
    let body = r#"
        if [ "$1" = provider ]; then
            while [ ! -e "$here/go" ]; do sleep 0.05; done
        fi
        echo "$2""#;
    let processes = processes(&folder, body);
    let cwd = folder.0.display().to_string();
    let (sent, answers) = mpsc::channel();
    let model = |id: &str| {
        let sent = sent.clone();
        let done = Box::new(move |answer| sent.send(answer).unwrap());
        processes.call(Call::Model { id: id.into() }, &cwd, done);
    };
    let provider = Call::Provider {
        name: "ollama".into(),
        url: String::new(),
    };
    // it fails on purpose: the test prints that
    processes.call(provider, &cwd, Box::new(|_| panic!("a listener that fails")));
    model("one that waited");
    std::fs::write(folder.file("go"), "").unwrap();
    let next = || answers.recv_timeout(LIMIT).expect("an answer in time").unwrap();
    assert_eq!(next(), "one that waited");
    model("one more");
    assert_eq!(next(), "one more");
}

/// Before the first use is done, the folder for new chats is not there.
#[test]
fn a_call_in_a_folder_that_is_not_there_runs_in_the_home() {
    let folder = Folder::new();
    let home = folder.file("home");
    std::fs::create_dir(&home).unwrap();
    let script = folder.script("waja", "pwd");
    let env = [("PATH", "/usr/bin:/bin"), ("HOME", home.to_str().unwrap())];
    let processes = Processes::new(script.clone(), pairs(&env));
    let missing = folder.file("missing");
    let query = || Call::Query { what: "setup".into() };
    assert_eq!(called(&processes, query(), &missing), Ok(home.display().to_string()));
    assert_eq!(
        called(&processes, query(), &folder.0),
        Ok(folder.0.display().to_string()),
        "a folder that is there is taken"
    );
    // nor can one be entered that is locked
    let locked = folder.file("locked");
    std::fs::create_dir(&locked).unwrap();
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
    assert_eq!(called(&processes, query(), &locked), Ok(home.display().to_string()));
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o700)).unwrap();
    // a chat works in its folder, so it is told
    let (sink, _heard) = ear();
    let refused = processes.open(new_chat(&missing), sink).err();
    assert_eq!(refused.as_deref(), Some(words::FOLDER_NOT_THERE));
    assert!(!missing.exists(), "and nobody makes it");
    // and without a home there is no other place
    let processes = Processes::new(script, pairs(&env[..1]));
    let refused = called(&processes, query(), &missing);
    assert_eq!(refused, Err(words::FOLDER_NOT_THERE.to_string()));
}

#[test]
fn a_call_has_a_limit() {
    let limit = Duration::from_secs(1);
    let call = Call::Rename {
        chat: "k3j9".into(),
        title: "x".repeat(1_000_000), // more than fits while nobody reads
    };
    // it reads nothing; it has shut its output; it never stops talking
    for body in ["exec sleep 60", "exec 1>&-; exec sleep 60", "exec cat /dev/zero"] {
        let folder = Folder::new();
        let processes = processes(&folder, body);
        let start = Instant::now();
        let answer = processes.run(&call, "/", limit);
        let took = start.elapsed();
        assert_eq!(answer, Err(words::WAJA_TOO_SLOW.into()), "{body}");
        // far from the 60 seconds; a busy machine may take a while to start a script
        assert!(took >= limit && took < limit * 10, "{body}: {took:?}");
        assert!(!alive(&folder.pids()[0]), "{body}");
    }
}

#[test]
fn a_call_waits_for_its_own_program_alone() {
    let folder = Folder::new();
    let body = r#"sleep 60 & echo $! >> "$here/pids"; echo '{"ok":{}}'"#;
    let start = Instant::now();
    let answer = called(
        &processes(&folder, body),
        Call::Query { what: "chats".into() },
        &folder.0,
    );
    assert_eq!(answer.as_deref(), Ok(r#"{"ok":{}}"#));
    assert!(start.elapsed() < Duration::from_secs(10), "{:?}", start.elapsed());
}

// ---- the version ----

#[test]
fn only_a_waja_of_this_version_is_taken() {
    let folder = Folder::new();
    let body = |answer: &str| format!("[ \"$*\" = 'pipe --check' ] || exit 1\n{answer}");
    let one = Duration::from_secs(1); // it is tried once
    let answers = |answer: &str| check(&folder.script("waja", &body(answer)), one);
    assert_eq!(answers("echo 'a note' >&2; echo hello; echo 'waja pipe 2'"), Ok(()));
    let other = Err(Unfit::Files);
    for answer in [
        "echo 'waja pipe 1'",
        "echo 'waja pipe 20'",
        "echo 'waja pipe 2'; echo more",
        "",
    ] {
        assert_eq!(answers(answer), other, "{answer:?}");
    }
    assert_eq!(
        answers("echo 'waja pipe 2'; echo 'Error: broken' >&2; exit 1"),
        Err(Unfit::Start("broken".into())),
        "it may work the next time"
    );
    assert_eq!(check(&folder.file("nothing"), one), Err(Unfit::Files));
}

#[test]
fn a_check_that_hangs_is_given_up() {
    let folder = Folder::new();
    let program = folder.script("waja", "exec sleep 60");
    let start = Instant::now();
    let limit = Duration::from_secs(2);
    assert_eq!(check(&program, limit), Err(Unfit::Start(words::WAJA_TOO_SLOW.into())));
    let took = start.elapsed();
    assert!(took >= limit && took < Duration::from_secs(10), "{took:?}");
    assert!(!alive(&folder.pids()[0]));
}

/// A Mac that is busy does not make a broken installation of it.
#[test]
fn a_waja_that_does_not_start_at_once_is_tried_again() {
    let folder = Folder::new();
    let body = r#"if mkdir "$here/first" 2>/dev/null; then echo 'Error: too many open files' >&2; exit 1; fi
echo 'waja pipe 2'"#;
    assert_eq!(check(&folder.script("waja", body), LIMIT), Ok(()));
    assert_eq!(folder.pids().len(), 2);
    // and one that takes its time is waited for
    let slow = folder.script("slow", "sleep 1.5\necho 'waja pipe 2'");
    assert_eq!(check(&slow, LIMIT), Ok(()));
    assert_eq!(folder.pids().len(), 3, "it was started once");
}

#[test]
fn a_check_leaves_no_folder() {
    let folder = Folder::new();
    let body = r#"echo "$WAJA_HOME" > "$here/home"; pwd > "$here/pwd"; ls -A "$WAJA_HOME" >> "$here/home"; echo 'waja pipe 2'"#;
    assert_eq!(check(&folder.script("waja", body), LIMIT), Ok(()));
    let home = folder.read("home");
    assert_eq!(home.lines().count(), 1, "an empty home: {home:?}");
    assert!(!Path::new(home.trim_end()).exists(), "{home}");
    until("the program has ended", || !alive(&folder.pids()[0]));
}
