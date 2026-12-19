use std::path::Path;
use std::process::Command;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use waja_app::port::{Call, Link, Open, Port, Secret};
use waja_app::words;
use waja_desktop::process::{Processes, check};
use waja_protocol::{Allow, FromWaja, ToWaja, encode_to};

use crate::{Folder, Heard, LIMIT, alive, ear, pairs, until};

/// What starts the life of a program: it says so, so that a test need not guess.
const READY: &str = r#"echo '{"turn":{"why":"message"}}'"#;

/// How long a program that does not end by itself has once its input is closed, and the most it may
/// take in a test.
const GRACE: Duration = Duration::from_secs(3);
const ENDS: Duration = Duration::from_secs(4);

fn processes(folder: &Folder, body: &str) -> Processes {
    Processes {
        program: folder.script("waja", body),
        env: pairs(&[("PATH", "/usr/bin:/bin")]),
    }
}

fn new_chat(cwd: &Path) -> Open {
    Open {
        chat: None,
        cwd: cwd.display().to_string(),
        every: false,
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

#[test]
fn a_chat_is_opened_with_its_options_in_its_folder() {
    let folder = Folder::new();
    let work = folder.file("the work");
    std::fs::create_dir(&work).unwrap();
    let before = std::env::current_dir().unwrap();
    let body = r#"pwd > "$here/pwd"; for arg; do printf '%s\n' "$arg"; done > "$here/args""#;
    let processes = processes(&folder, body);
    let forms: [(Option<&str>, bool, &[&str]); 3] = [
        (None, false, &["--isolated", "pipe", "2", "approve=changes"]),
        (None, true, &["--isolated", "pipe", "2", "approve=all"]),
        (
            Some("k3j9x0a1bc"),
            false,
            &["--isolated", "resume", "k3j9x0a1bc", "pipe", "2", "approve=changes"],
        ),
    ];
    for (chat, every, args) in forms {
        let (sink, heard) = ear();
        let open = Open {
            chat: chat.map(str::to_string),
            cwd: work.display().to_string(),
            every,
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
    assert!(start.elapsed() < Duration::from_secs(2), "{:?}", start.elapsed());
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

/// How many threads this process has.
fn threads() -> usize {
    if let Ok(tasks) = std::fs::read_dir("/proc/self/task") {
        return tasks.count();
    }
    let ps = Command::new("/bin/ps")
        .args(["-M", "-p", &std::process::id().to_string()])
        .env_clear()
        .output();
    let threads = String::from_utf8(ps.expect("run ps").stdout).unwrap();
    threads.lines().count() - 1 // the heading
}

/// It starts itself again as a process in which nothing else runs, and counts the threads there.
#[test]
fn nothing_stays_when_the_app_has_let_go() {
    const ALONE: &str = "WAJA_TEST_ALONE";
    if std::env::var_os(ALONE).is_none() {
        let alone = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "process::nothing_stays_when_the_app_has_let_go",
                "--nocapture",
            ])
            .env_clear()
            .env(ALONE, "1")
            .env("TMPDIR", std::env::temp_dir())
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&alone.stdout) + String::from_utf8_lossy(&alone.stderr);
        assert!(alone.status.success() && said.contains("1 passed"), "{said}");
        return;
    }
    let before = threads();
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
    assert!(threads() > before, "they are counted");
    drop(links);
    for (folder, heard) in folders.iter().zip(ears) {
        heard.end();
        assert!(!alive(&folder.pids()[0]));
    }
    until("every thread has ended", || threads() == before);
}

#[test]
fn a_program_that_cannot_be_started_is_told() {
    let folder = Folder::new();
    let missing = Processes {
        program: folder.file("nothing"),
        env: vec![],
    };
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
    let processes = Processes {
        program: folder.script("waja", body),
        env: pairs(&named),
    };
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
    let forms: [(Call, &[&str], &str); 9] = [
        (Call::Query { what: text("chats") }, &["query", "chats"], ""),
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
    let missing = Processes {
        program: folder.file("nothing"),
        env: vec![],
    };
    let error = called(&missing, query(), &folder.0).expect_err("it is not there");
    assert!(error.starts_with(words::WAJA_NOT_STARTED), "{error}");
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
        assert!(took >= limit && took < limit * 3, "{body}: {took:?}");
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
    let answers = |answer: &str| check(&folder.script("waja", &body(answer)));
    assert_eq!(answers("echo 'a note' >&2; echo hello; echo 'waja pipe 2'"), Ok(()));
    let other = Err(words::WAJA_OTHER_VERSION.to_string());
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
        Err("broken".into())
    );
    assert!(check(&folder.file("nothing")).is_err());
}

#[test]
fn a_check_that_hangs_is_given_up() {
    let folder = Folder::new();
    let program = folder.script("waja", "exec sleep 60");
    let start = Instant::now();
    assert_eq!(check(&program), Err(words::WAJA_TOO_SLOW.into()));
    let took = start.elapsed();
    assert!(
        took >= Duration::from_secs(5) && took < Duration::from_millis(6500),
        "{took:?}"
    );
    assert!(!alive(&folder.pids()[0]));
}

#[test]
fn a_check_leaves_no_folder() {
    let folder = Folder::new();
    let body = r#"echo "$WAJA_HOME" > "$here/home"; pwd > "$here/pwd"; ls -A "$WAJA_HOME" >> "$here/home"; echo 'waja pipe 2'"#;
    assert_eq!(check(&folder.script("waja", body)), Ok(()));
    let home = folder.read("home");
    assert_eq!(home.lines().count(), 1, "an empty home: {home:?}");
    assert!(!Path::new(home.trim_end()).exists(), "{home}");
    until("the program has ended", || !alive(&folder.pids()[0]));
}
