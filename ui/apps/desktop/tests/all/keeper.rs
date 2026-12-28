//! The way through the keeper, with scripts in its place and with a Keychain that a test plays.

use std::collections::BTreeSet;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use serde_json::{Value, json};
use waja_app::language::Language;
use waja_app::port::{Call, Incoming, Open, Port, RoomNews, RoomsIn, Tie, Tied};
use waja_app::words;
use waja_desktop::keeper::{Keeper, note};
use waja_desktop::native::{Denied, Native};
use waja_desktop::process::Processes;
use waja_protocol::keeper::{
    FromKeeper, Held, KeeperSettings, Rights, ToKeeper, decode_to_keeper, encode_from_keeper, encode_to_keeper,
};
use waja_protocol::{BoardLine, LineKind, PermissionMode, RoomNow, ToWaja};

use crate::{Folder, LIMIT, ear, pairs, until};

/// What the system keeps for the app, and what it was asked.
#[derive(Clone, Default)]
pub struct System(Arc<Mutex<Kept>>);

#[derive(Default)]
struct Kept {
    key: Option<String>,
    /// Nobody gets what the item holds, as when another program has made it.
    foreign: bool,
    /// The Keychain is locked.
    locked: bool,
    made: usize,
    /// Whether the user has answered whether Waja may notify.
    answered: bool,
    /// Whether the keeper begins when the user logs in.
    begins: bool,
    asked: Vec<Value>,
}

impl System {
    pub fn with_key(key: &str) -> System {
        let system = System::default();
        system.0.lock().unwrap().key = Some(key.into());
        system
    }

    pub fn foreign(self) -> System {
        self.0.lock().unwrap().foreign = true;
        self
    }

    fn locked(self) -> System {
        self.0.lock().unwrap().locked = true;
        self
    }

    fn unlock(&self) {
        self.0.lock().unwrap().locked = false;
    }

    /// The user answers the system.
    fn answers(&self) {
        self.0.lock().unwrap().answered = true;
    }

    /// How often it was asked for this.
    fn asked(&self, what: &str) -> usize {
        let kept = self.0.lock().unwrap();
        kept.asked.iter().filter(|request| request.get(what).is_some()).count()
    }

    pub fn made(&self) -> usize {
        self.0.lock().unwrap().made
    }

    /// Answers as Keeper.m does, which has looked at this `waja`.
    pub fn native(&self, waja: &Path) -> Native {
        let waja = waja.display().to_string();
        let (to, requests) = UnixStream::pair().unwrap();
        let (mut answers, from) = UnixStream::pair().unwrap();
        let kept = self.0.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(requests).lines().map_while(Result::ok) {
                let request: Value = serde_json::from_str(&line).unwrap();
                let mut kept = kept.lock().unwrap();
                let mut answer = kept.answer(&request);
                kept.asked.push(request.clone());
                if answer.get("key").is_some() {
                    answer["program"] = json!(waja);
                }
                answer["n"] = request["n"].clone();
                let _ = writeln!(answers, "{answer}");
            }
        });
        Native::over(to, from)
    }
}

impl Kept {
    fn answer(&mut self, request: &Value) -> Value {
        if request.get("notify_answered").is_some() {
            return json!({"ok": self.answered});
        }
        if let Some(login) = request.get("login") {
            self.begins = login["on"].as_bool().unwrap_or(self.begins);
            return json!({"on": self.begins});
        }
        let Some(key) = request.get("key") else {
            return json!({"ok": true});
        };
        if self.locked {
            return json!({"denied": -25308});
        }
        if key["new"] == true {
            (self.key, self.foreign) = (None, false);
        }
        if self.foreign {
            return json!({"denied": -25293});
        }
        let next = format!("{:064x}", self.made + 1);
        let key = self.key.get_or_insert_with(|| {
            self.made += 1;
            next
        });
        json!({"key": key})
    }
}

const KEY: &str = "3333333333333333333333333333333333333333333333333333333333333333";
/// What a keeper says that holds nothing.
const WELCOME: &str = r#"{"welcome":{"version":"1","chats":[]}}"#;

fn new_chat(cwd: &str) -> Open {
    Open {
        agent: None,
        rooms: false,
        chat: None,
        cwd: cwd.into(),
        every: false,
        permissions: Default::default(),
    }
}

fn says(id: u64, text: &str) -> ToWaja {
    ToWaja::Message {
        compose: Default::default(),
        id,
        text: text.into(),
        hints: vec![],
    }
}

struct Stage {
    folder: Folder,
    keeper: Option<Keeper>,
    tied: mpsc::Receiver<Tied>,
    news: mpsc::Receiver<RoomNews>,
}

impl Stage {
    /// A `waja` that does this as the link, and tells `status` of the keeper. As a chat it writes down what it
    /// is told.
    fn new(system: &System, link: &str, status: &str) -> Stage {
        Stage::with(Some(system), link, status, LISTENS_INSIDE)
    }

    /// The same, where the program that runs the rooms of the app alone does `inside`. Without a system there
    /// is never a keeper.
    fn with(system: Option<&System>, link: &str, status: &str, inside: &str) -> Stage {
        let folder = Folder::new();
        let body = format!(
            r#"case "$1 $2" in
"--keeper-link ") read -r boot; printf '%s\n' "$boot" >> "$here/boot"; printf '%s\n' "$*" >> "$here/args"; /usr/bin/env >> "$here/env"
{link} ;;
"--rooms ") read -r boot; printf '%s\n' "$boot" >> "$here/inside"
{inside} ;;
"keeper status") {status} ;;
"keeper stop") echo stopped >> "$here/stops"; touch "$here/stopped"; echo 'The keeper has ended' ;;
*) echo $$ >> "$here/starts"; while read -r line; do printf '%s\n' "$line" >> "$here/own"; done ;;
esac"#
        );
        let env = pairs(&[("PATH", "/usr/bin:/bin"), ("HOME", &folder.0.display().to_string())]);
        let waja = folder.script("waja", &body);
        let native = system.map(|system| system.native(&waja));
        let processes = Processes::new(waja, env);
        let keeper = match native {
            Some(native) => Keeper::new(processes, native, "/Waja".into(), Default::default()),
            None => Keeper::without(processes, Default::default()),
        };
        let (tells, tied) = mpsc::channel();
        let tells = Mutex::new(tells);
        let (hears, news) = mpsc::channel();
        let hears = Mutex::new(hears);
        keeper.watch_rooms(Arc::new(move |new| _ = hears.lock().unwrap().send(new)));
        keeper.watch(Arc::new(move |tied| _ = tells.lock().unwrap().send(tied)));
        Stage {
            folder,
            keeper: Some(keeper),
            tied,
            news,
        }
    }

    fn keeper(&self) -> &Keeper {
        self.keeper.as_ref().unwrap()
    }

    fn tie(&self) -> Tie {
        self.tied.recv_timeout(LIMIT).expect("it tells how it stands").tie
    }

    /// What is told of the rooms next.
    fn news(&self) -> RoomNews {
        self.news.recv_timeout(LIMIT).expect("it tells of the rooms")
    }

    /// Hears of the rooms until it is this.
    fn hears(&self, what: &RoomNews) {
        while self.news() != *what {}
    }

    fn cwd(&self) -> String {
        self.folder.0.display().to_string()
    }

    fn lines(&self, name: &str) -> Vec<String> {
        let text = std::fs::read_to_string(self.folder.file(name)).unwrap_or_default();
        text.lines().map(str::to_string).collect()
    }

    /// What the keeper is told, behind how it is set.
    fn said(&self) -> Vec<String> {
        let mut said = self.lines("said");
        said.retain(|line| !line.starts_with(r#"{"settings""#));
        said
    }
}

/// The same for the one that runs the rooms of the app alone.
const LISTENS_INSIDE: &str = r#"echo '{"welcome":{"version":"1","chats":[],"rooms":true}}'
while read -r line; do printf '%s\n' "$line" >> "$here/inside-said"; done; touch "$here/inside-gone""#;
const NONE: &str = "echo 'The keeper is not running'";
/// Writes down what the app says until it hangs up.
const LISTENS: &str = r#"while read -r line; do printf '%s\n' "$line" >> "$here/said"; done; touch "$here/hung-up""#;

#[test]
fn the_key_is_in_no_argument_and_no_variable() {
    let stage = Stage::new(&System::with_key(KEY), &format!("echo '{WELCOME}'; {LISTENS}"), NONE);
    assert_eq!(stage.tie(), Tie::Kept);
    let boot: Value = serde_json::from_str(&stage.lines("boot")[0]).unwrap();
    assert_eq!(boot["key"], KEY);
    assert_eq!(boot["app"], "/Waja");
    assert_eq!(
        boot["settings"],
        json!({"minutes": 60, "tokens": 1_000_000, "awake": true})
    );
    let env = boot["env"].as_array().unwrap();
    assert!(env.contains(&json!(["PATH", "/usr/bin:/bin"])), "{env:?}");
    assert_eq!(stage.lines("args"), ["--keeper-link"]);
    let variables = stage.folder.read("env");
    assert!(variables.contains("PATH=") && !variables.contains(KEY), "{variables}");
}

/// The one that was looked at gets the key, wherever the app believes that its `waja` is: who starts the app
/// has a say in that.
#[test]
fn the_link_is_the_program_that_was_looked_at() {
    let folder = Folder::new();
    let looked_at = folder.script(
        "good",
        &format!("read -r boot; touch \"$here/good-has-it\"; echo '{WELCOME}'; {LISTENS}"),
    );
    let other = folder.script("other", r#"[ "$1" = --keeper-link ] && touch "$here/other-has-it""#);
    let env = pairs(&[("PATH", "/usr/bin:/bin"), ("HOME", &folder.0.display().to_string())]);
    let native = System::with_key(KEY).native(&looked_at);
    let keeper = Keeper::new(Processes::new(other, env), native, "/Waja".into(), Default::default());
    keeper.watch(Arc::new(|_| {}));
    until("it has begun", || folder.file("good-has-it").exists());
    assert!(!folder.file("other-has-it").exists());
}

/// A keeper that has run for long, or that was started when the user logged in, does not know them.
#[test]
fn a_keeper_that_is_there_is_told_how_it_is_set() {
    let stage = Stage::new(
        &System::with_key(KEY),
        &format!("sleep 0.3; echo '{WELCOME}'; {LISTENS}"),
        NONE,
    );
    let set = KeeperSettings {
        minutes: Some(5),
        tokens: None,
        awake: false,
    };
    until("the link has begun", || !stage.lines("boot").is_empty());
    stage.keeper().keep(&set);
    assert_eq!(stage.tie(), Tie::Kept);
    until("it is told", || !stage.lines("said").is_empty());
    let told: Value = serde_json::from_str(&stage.lines("said")[0]).unwrap();
    assert_eq!(told, json!({"settings": {"minutes": 5, "awake": false}}));
}

#[test]
fn a_keeper_that_is_there_is_told_what_a_chat_may_do() {
    let stage = Stage::new(
        &System::with_key(KEY),
        &format!("sleep 0.3; echo '{WELCOME}'; {LISTENS}"),
        NONE,
    );
    let rights = |mode| Rights {
        every: false,
        permissions: waja_protocol::Permissions {
            mode,
            ..Default::default()
        },
    };
    until("the link has begun", || !stage.lines("boot").is_empty());
    stage.keeper().allows(&rights(PermissionMode::Bypass));
    stage.keeper().allows(&rights(PermissionMode::Auto));
    assert_eq!(stage.tie(), Tie::Kept);
    until("it is told", || !stage.said().is_empty());
    stage.keeper().allows(&rights(PermissionMode::Manual));
    until("it is told again", || stage.said().len() == 2);
    let told: Vec<ToKeeper> = stage
        .said()
        .iter()
        .map(|line| decode_to_keeper(line).unwrap())
        .collect();
    let wanted = [PermissionMode::Auto, PermissionMode::Manual].map(|mode| ToKeeper::Rights(rights(mode)));
    assert_eq!(told, wanted);
}

/// What [`a_child_of_the_app_has_only_its_three_files`] looks at, in a process where nothing else goes on:
/// many programs start at once, and each writes down what is open there. Without its folder it is no test.
#[test]
fn starts_many_at_once() {
    let Ok(folder) = std::env::var("WAJA_TEST_MANY") else {
        return;
    };
    // the tests beside this one make sockets of their own while this process is started
    let files = std::fs::read_dir("/dev/fd").unwrap();
    let files: Vec<String> = files.map(|file| file.unwrap().path().display().to_string()).collect();
    std::fs::write(format!("{folder}/before"), files.join("\n")).unwrap();
    let env = pairs(&[("PATH", "/usr/bin:/bin"), ("HOME", &folder)]);
    let waja = PathBuf::from(format!("{folder}/waja"));
    let native = System::with_key(KEY).native(&waja);
    let processes = Processes::new(waja, env);
    let keeper = Keeper::new(processes, native, "/Waja".into(), Default::default());
    keeper.watch(Arc::new(|_| {}));
    let (tells, done) = mpsc::channel();
    for _ in 0..200 {
        let tells = tells.clone();
        let what = Call::Query { what: "chats".into() };
        keeper.call(what, &folder, Box::new(move |_| _ = tells.send(())));
    }
    drop(tells);
    assert_eq!(done.iter().count(), 200);
}

/// What the app has open for itself, such as the way to the link, is nothing for a program that an agent runs.
#[test]
fn a_child_of_the_app_has_only_its_three_files() {
    let folder = Folder::new();
    // a file of its own for each, as many write at once
    let body =
        r#"for file in /dev/fd/*; do echo $file; done > "$here/files-$$"; [ "$1" = --keeper-link ] && read -r _"#;
    folder.script("waja", body);
    let mut many = Command::new(std::env::current_exe().unwrap());
    let many = many.args(["--exact", "keeper::starts_many_at_once"]);
    assert!(many.env("WAJA_TEST_MANY", &folder.0).output().unwrap().status.success());
    let numbers = |name: &str| -> BTreeSet<u32> {
        let text = folder.read(name);
        text.lines()
            .map(|line| line["/dev/fd/".len()..].parse().unwrap())
            .collect()
    };
    // 3 is this folder as it is read, 255 the script of the shell, and 10 what 1 was before the loop
    let mut known = numbers("before");
    known.extend([0, 1, 2, 3, 10, 255]);
    let mut seen = 0;
    for file in std::fs::read_dir(&folder.0).unwrap() {
        let name = file.unwrap().file_name().into_string().unwrap();
        if name.starts_with("files-") {
            let more: Vec<u32> = numbers(&name).difference(&known).copied().collect();
            assert!(more.is_empty(), "{name}: {more:?}");
            seen += 1;
        }
    }
    assert!(seen >= 200, "{seen}");
}

#[test]
fn what_is_opened_before_the_keeper_is_there_waits_for_it() {
    let link = format!("until [ -e \"$here/go\" ]; do sleep 0.05; done; echo '{WELCOME}'; {LISTENS}");
    let stage = Stage::new(&System::with_key(KEY), &link, NONE);
    let (sink, _heard) = ear();
    let chat = stage.keeper().open(new_chat(&stage.cwd()), sink).unwrap();
    chat.send(&says(1, "hello"));
    std::thread::sleep(Duration::from_millis(100));
    assert!(stage.said().is_empty() && stage.lines("own").is_empty());
    std::fs::write(stage.folder.file("go"), "").unwrap();
    assert_eq!(stage.tie(), Tie::Kept);
    chat.send(&says(2, "and this"));
    chat.close();
    until("all is said", || stage.said().len() == 4);
    let said: Vec<Value> = stage
        .said()
        .iter()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(said[0]["open"]["cwd"], stage.cwd().as_str());
    assert_eq!(said[1]["chat"]["line"]["message"]["text"], "hello");
    assert_eq!(said[2]["chat"]["line"]["message"]["text"], "and this");
    assert_eq!(said[3]["close"]["number"], said[0]["open"]["number"]);
}

/// The link hears that the app is gone, and of no chat that it is to be closed.
#[test]
fn hanging_up_says_all_there_is_and_closes_nothing() {
    let mut stage = Stage::new(&System::with_key(KEY), &format!("echo '{WELCOME}'; {LISTENS}"), NONE);
    assert_eq!(stage.tie(), Tie::Kept);
    let (sink, _heard) = ear();
    let keeper = stage.keeper.take().unwrap();
    let chat = keeper.open(new_chat(&stage.cwd()), sink).unwrap();
    for number in 0..200 {
        chat.send(&says(number, "text"));
    }
    keeper.hang_up();
    drop(chat);
    until("it has hung up", || stage.folder.file("hung-up").exists());
    let said = stage.said();
    assert_eq!(said.len(), 201);
    assert!(!said.iter().any(|line| line.contains("close")));
}

/// The user has sent something and quits while the link begins again. It was told that the work goes on.
#[test]
fn hanging_up_waits_for_a_keeper_that_is_about_to_come() {
    let link = format!("sleep 0.5; echo '{WELCOME}'; {LISTENS}");
    let mut stage = Stage::new(&System::with_key(KEY), &link, NONE);
    let (sink, _heard) = ear();
    let keeper = stage.keeper.take().unwrap();
    let chat = keeper.open(new_chat(&stage.cwd()), sink).unwrap();
    chat.send(&says(1, "hello"));
    keeper.hang_up();
    drop(chat);
    until("it has hung up", || stage.folder.file("hung-up").exists());
    assert_eq!(stage.said().len(), 2, "{:?}", stage.said());
    assert!(stage.said()[1].contains("hello"));
}

/// It is not started again and again. A new chat is a program of the app then, and so is one that waited.
#[test]
fn a_link_that_fails_twice_leaves_the_app_alone() {
    let stage = Stage::new(
        &System::with_key(KEY),
        &format!("echo '{WELCOME}'; sleep 0.1; exit 1"),
        NONE,
    );
    assert_eq!(
        [stage.tie(), stage.tie(), stage.tie()],
        [Tie::Kept, Tie::Kept, Tie::Alone]
    );
    assert_eq!(stage.lines("boot").len(), 2);
    let (sink, _heard) = ear();
    let chat = stage.keeper().open(new_chat(&stage.cwd()), sink).unwrap();
    chat.send(&says(1, "hello"));
    until("a program of its own has it", || stage.lines("own").len() == 1);

    let stage = Stage::new(&System::with_key(KEY), r#"echo '{"failed":{"text":"no"}}'"#, NONE);
    let (sink, _heard) = ear();
    let chat = stage.keeper().open(new_chat(&stage.cwd()), sink).unwrap();
    chat.send(&says(1, "hello"));
    assert_eq!(stage.tie(), Tie::Alone, "one that never came is not tried again");
    until("a program of its own has it", || stage.lines("own").len() == 1);
    assert_eq!(stage.lines("boot").len(), 1);
}

/// Work goes on there, and another keeper cannot take its place before that is over.
#[test]
fn work_behind_a_lost_key_is_told_and_stops_only_when_the_user_says_so() {
    let status = r#"[ -e "$here/stopped" ] && echo 'The keeper is not running' || echo 'Waja keeper 0.2.4: 2 working, 1 waiting'"#;
    let system = System::with_key(KEY).foreign();
    let stage = Stage::new(&system, &format!("echo '{WELCOME}'; {LISTENS}"), status);
    let refused = Tie::Refused { working: 2, waiting: 1 };
    assert_eq!(stage.tie(), refused);
    std::thread::sleep(Duration::from_millis(200));
    assert!(stage.lines("stops").is_empty() && stage.lines("boot").is_empty());
    assert_eq!(system.made(), 0, "the item stays as long as it may be of use");
    stage.keeper().stop_all();
    assert_eq!(stage.tie(), Tie::Kept);
    assert_eq!((stage.lines("stops").len(), system.made()), (1, 1));
}

/// The first stop may take its time and not be enough. Nothing the user does in the app waits for that.
#[test]
fn a_second_stop_locks_nothing_up() {
    let status = r#"[ "$(wc -l < "$here/stops")" -ge 4 ] && echo 'The keeper is not running' || echo 'Waja keeper 0.2.4: 1 working, 0 waiting'"#;
    let system = System::with_key(KEY).foreign();
    let stage = Stage::new(&system, &format!("echo '{WELCOME}'; {LISTENS}"), status);
    assert_eq!(stage.tie(), Tie::Refused { working: 1, waiting: 0 });
    for round in 1..=4 {
        stage.keeper().stop_all();
        until("it is told to stop", || stage.lines("stops").len() >= round);
    }
    until("the next one has begun", || stage.tie() == Tie::Kept);
}

/// Each is one program, although the app looks at the other keeper at the same time.
#[test]
fn a_chat_beside_a_lost_key_is_started_once() {
    let status = "echo 'Waja keeper 0.2.4: 1 working, 0 waiting'";
    let stage = Stage::new(&System::with_key(KEY).foreign(), "exit 1", status);
    stage.tie();
    let mut all = vec![];
    for number in 0..60 {
        let (sink, heard) = ear();
        let chat = stage.keeper().open(new_chat(&stage.cwd()), sink).unwrap();
        chat.send(&says(number, "hello"));
        chat.close();
        all.push((chat, heard));
    }
    for (_, heard) in &all {
        assert_eq!(heard.next(), Incoming::Gone { said: None });
    }
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!((stage.lines("starts").len(), stage.lines("own").len()), (60, 60));
    assert!(all.iter().all(|(_, heard)| heard.is_silent()), "its end is told once");
}

/// The link does not come, and a keeper goes on all the same: the user would not know that, nor how to stop it.
#[test]
fn work_that_goes_on_without_a_link_is_told() {
    let status = r#"[ -e "$here/stopped" ] && echo 'The keeper is not running' || echo 'Waja keeper 0.2.4: 1 working, 0 waiting'"#;
    let link = format!(r#"[ -e "$here/stopped" ] || exit 1; echo '{WELCOME}'; {LISTENS}"#);
    let stage = Stage::new(&System::with_key(KEY), &link, status);
    assert_eq!(stage.tie(), Tie::Refused { working: 1, waiting: 0 });
    stage.keeper().stop_all();
    until("the next one has begun", || stage.tie() == Tie::Kept);
}

#[test]
fn an_item_of_someone_else_is_replaced_when_nothing_runs() {
    let system = System::with_key(KEY).foreign();
    let stage = Stage::new(&system, &format!("echo '{WELCOME}'; {LISTENS}"), NONE);
    assert_eq!(stage.tie(), Tie::Kept);
    assert_eq!(system.made(), 1);
    let boot = stage.folder.read("boot");
    assert!(!boot.contains(KEY));
}

/// A key that cannot be read just now is a good one, so it is not thrown away.
#[test]
fn a_locked_keychain_keeps_its_key() {
    let system = System::with_key(KEY).locked();
    assert!(matches!(
        system.native("/waja".as_ref()).key("/home", false),
        Err(Denied::Now)
    ));
    let stage = Stage::new(&system, "exit 1", NONE);
    assert_eq!(stage.tie(), Tie::Alone);
    assert_eq!(system.made(), 0);
    assert!(stage.lines("boot").is_empty());
}

/// It may have to do something at a time, and its key is good as soon as it can be read.
#[test]
fn a_locked_keychain_stops_no_keeper() {
    let system = System::with_key(KEY).locked();
    let status = "echo 'Waja keeper 0.2.4: 0 working, 0 waiting'";
    let stage = Stage::new(&system, &format!("echo '{WELCOME}'; {LISTENS}"), status);
    assert_eq!(stage.tie(), Tie::Refused { working: 0, waiting: 0 });
    std::thread::sleep(Duration::from_millis(200));
    assert!(stage.lines("stops").is_empty());
    system.unlock();
    // it looks again when a chat has ended, and else after some time
    let (sink, heard) = ear();
    stage.keeper().open(new_chat(&stage.cwd()), sink).unwrap().close();
    assert_eq!(heard.next(), Incoming::Gone { said: None });
    until("it is let in", || stage.tie() == Tie::Kept);
    assert!(stage.lines("stops").is_empty() && system.made() == 0);
}

#[test]
fn a_chat_hears_what_the_keeper_tells_of_it() {
    let link = format!(
        r#"echo '{WELCOME}'; read -r _; read -r line; printf '%s\n' "$line" >> "$here/said"
echo '{{"sent":{{"number":1,"line":{{"message":{{"id":5,"text":"go"}}}}}}}}'
echo '{{"chat":{{"number":1,"line":{{"turn":{{"why":"message"}}}}}}}}'
echo '{{"chat":{{"number":9,"line":{{"done":{{}}}}}}}}'
echo '{{"limit":{{"number":1,"why":"tokens"}}}}'
echo '{{"caught":{{"number":1,"worked":1500}}}}'
echo '{{"gone":{{"number":1,"said":"why"}}}}'
{LISTENS}"#
    );
    let stage = Stage::new(&System::with_key(KEY), &link, NONE);
    assert_eq!(stage.tie(), Tie::Kept);
    let (sink, heard) = ear();
    let chat = stage.keeper().attach(7, Some(2), sink).unwrap();
    let all: Vec<Incoming> = (0..5).map(|_| heard.next()).collect();
    assert_eq!(stage.said(), [r#"{"attach":{"number":1,"key":7,"at":2}}"#]);
    assert!(
        matches!(&all[0], Incoming::Sent(ToWaja::Message { id: 5, .. })),
        "{all:?}"
    );
    assert!(matches!(all[1], Incoming::Message(_)), "{all:?}");
    assert!(matches!(all[2], Incoming::Limit(_)), "{all:?}");
    assert_eq!(all[3], Incoming::Caught { worked: Some(1.5) });
    assert_eq!(
        all[4],
        Incoming::Gone {
            said: Some("why".into())
        }
    );
    chat.send(&says(1, "too late"));
    drop(chat);
    stage.keeper().schedules_changed();
    until("only that is said", || stage.said().len() == 2);
    assert_eq!(stage.said()[1], r#"{"schedules":{}}"#);
}

/// Its last turn is another one by now: the app asks again, and the link of before is nothing.
#[test]
fn a_chat_that_has_moved_is_not_closed() {
    let link =
        format!(r#"echo '{WELCOME}'; read -r _; read -r _; echo '{{"moved":{{"number":1,"at":4}}}}'; {LISTENS}"#);
    let stage = Stage::new(&System::with_key(KEY), &link, NONE);
    assert_eq!(stage.tie(), Tie::Kept);
    let (sink, heard) = ear();
    let chat = stage.keeper().attach(7, Some(2), sink.clone()).unwrap();
    assert_eq!(heard.next(), Incoming::Moved { at: Some(4) });
    drop(chat);
    let _again = stage.keeper().attach(7, Some(4), sink).unwrap();
    until("it is asked for again", || !stage.said().is_empty());
    assert_eq!(stage.said(), [r#"{"attach":{"number":2,"key":7,"at":4}}"#]);
}

#[test]
fn a_note_tells_how_much_and_nothing_else() {
    let thai = |waiting, done| note(Language::Thai, waiting, done);
    assert_eq!(thai(2, 0).as_deref(), Some("2 เรื่องรอคุณอนุมัติ"));
    assert_eq!(thai(0, 1).as_deref(), Some("1 งานเสร็จแล้ว"));
    assert_eq!(thai(1, 3).as_deref(), Some("1 เรื่องรอคุณอนุมัติ · 3 งานเสร็จแล้ว"));
    assert_eq!(thai(0, 0), None);
    let english = note(Language::English, 1, 2);
    assert_eq!(english.as_deref(), Some("1 request waits for you · 2 tasks are done"));
}

/// A way whose other end is gone or silent.
#[test]
fn a_system_that_does_not_answer_gives_no_key() {
    let (to, _) = UnixStream::pair().unwrap();
    let (_, from) = UnixStream::pair().unwrap();
    let native = Native::over(to, from);
    assert!(matches!(native.key("/home", false), Err(Denied::Now)));
}

/// The native side, in small bundles that are signed in several ways, with a Keychain that is played there.
#[cfg(target_os = "macos")]
#[test]
fn only_the_signed_app_gets_a_key() {
    let script = concat!(env!("CARGO_MANIFEST_DIR"), "/../../scripts/keeper-test.sh");
    let ended = Command::new(script).output().unwrap();
    let said = String::from_utf8_lossy(&ended.stderr).into_owned() + &String::from_utf8_lossy(&ended.stdout);
    assert!(ended.status.success(), "{said}");
}

/// This build is not signed for it: what is started without a window does nothing, and ends.
#[test]
fn what_needs_no_window_ends_by_itself() {
    let folder = Folder::new();
    for args in [&["--notify", "waiting=1", "done=2"][..], &["--start-keeper"]] {
        let mut app = Command::new(env!("CARGO_BIN_EXE_Waja"));
        let app = app
            .args(args)
            .env_clear()
            .env("HOME", &folder.0)
            .env("PATH", "/usr/bin:/bin");
        let ended = app.output().unwrap();
        assert!(ended.status.success(), "{args:?} {ended:?}");
        assert!(ended.stdout.is_empty() && ended.stderr.is_empty(), "{args:?} {ended:?}");
    }
    assert!(!folder.file(".waja").exists());
}

/// The question of the system would go with the app, so the app waits for the answer.
#[test]
fn the_system_asks_about_notifications_once() {
    let system = System::with_key(KEY);
    let begins = || {
        let stage = Stage::new(&system, &format!("echo '{WELCOME}'; {LISTENS}"), NONE);
        assert_eq!(stage.tie(), Tie::Kept);
        stage
    };
    let stage = begins();
    let (answers, answered) = mpsc::channel();
    let asks = |stage: &Stage| {
        let answers = answers.clone();
        stage.keeper().ask_to_notify(Box::new(move || _ = answers.send(())))
    };
    assert!(asks(&stage));
    until("the system asks", || system.asked("ask_to_notify") == 1);
    assert!(
        answered.recv_timeout(Duration::from_millis(500)).is_err(),
        "nobody has answered"
    );
    system.answers();
    answered.recv_timeout(LIMIT).expect("the user has answered");
    assert!(!asks(&stage), "it does not ask again");
    drop(stage);
    // nor when the app begins anew
    assert!(!asks(&begins()));
    assert_eq!(system.asked("ask_to_notify"), 1);
}

#[test]
fn whether_it_begins_at_login_is_known_by_the_system_alone() {
    let system = System::with_key(KEY);
    let stage = Stage::new(&system, &format!("echo '{WELCOME}'; {LISTENS}"), NONE);
    let (tells, told) = mpsc::channel();
    let login = |on| {
        let tells = tells.clone();
        stage.keeper().login(on, Box::new(move |how| _ = tells.send(how)));
        told.recv_timeout(LIMIT).expect("it answers")
    };
    assert_eq!(login(None), Ok(false));
    assert_eq!(login(Some(true)), Ok(true));
    assert_eq!(login(None), Ok(true));
}

// ---- the rooms ----

const WITH_ROOMS: &str = r#"{"welcome":{"version":"1","chats":[],"rooms":true,"room_settings":true}}"#;

fn in_room(text: &str) -> ToKeeper {
    ToKeeper::RoomSay {
        room: "r1".into(),
        text: text.into(),
        to: vec!["ann".into()],
        rights: Rights {
            every: false,
            permissions: Default::default(),
        },
    }
}

fn held(key: u64) -> Held {
    Held {
        key,
        number: None,
        chat: Some("20261227-100000-ab12".into()),
        agent: Some("ann".into()),
        cwd: "/".into(),
        every: false,
        permissions: Default::default(),
        working: true,
        waiting: 0,
        at: Some(2),
        last_id: 0,
        generation: 1,
        limit: None,
        room: Some("r1".into()),
        thread: false,
        parent: None,
    }
}

/// A line of shell that says these.
fn echo(lines: &[FromKeeper]) -> String {
    let echo = |line| format!("printf '%s\\n' '{}'\n", encode_from_keeper(line));
    lines.iter().map(echo).collect()
}

#[test]
fn a_keeper_that_runs_rooms_gets_what_is_said_there() {
    let line = BoardLine {
        seq: 1,
        at: 5,
        from: None,
        to: vec!["ann".into()],
        kind: LineKind::Message,
        text: "hello".into(),
        about: None,
        thread: None,
        title: None,
        end: None,
        routine: false,
        on: None,
    };
    let now = RoomNow {
        room: "r1".into(),
        turns: 1,
        rests: true,
        agents: vec![],
        silent: vec![],
        compacts: None,
    };
    let (room, text) = (Some("r1".to_string()), "no".to_string());
    let says = echo(&[
        FromKeeper::RoomLine {
            room: "r1".into(),
            line: line.clone(),
        },
        FromKeeper::Rooms(vec![now.clone()]),
        FromKeeper::RoomRefused {
            room: room.clone(),
            text: text.clone(),
        },
        FromKeeper::RoomClosed { room: "r1".into() },
        FromKeeper::RoomChanged { room: "r1".into() },
    ]);
    let link = format!("echo '{WITH_ROOMS}'; {says}{LISTENS}");
    let stage = Stage::new(&System::with_key(KEY), &link, NONE);
    assert_eq!(stage.tie(), Tie::Kept);
    stage.hears(&RoomNews::In(RoomsIn::Keeper));
    let all: Vec<RoomNews> = (0..5).map(|_| stage.news()).collect();
    let wanted = [
        RoomNews::Line {
            room: "r1".into(),
            line,
        },
        RoomNews::Now(vec![now]),
        RoomNews::Refused { room, text },
        RoomNews::Closed { room: "r1".into() },
        RoomNews::Changed { room: "r1".into() },
    ];
    assert_eq!(all, wanted);
    assert_eq!(stage.keeper().room(&in_room("hello")), Ok(()));
    until("it is told", || stage.said().len() == 1);
    assert_eq!(stage.said(), [encode_to_keeper(&in_room("hello"))]);
    assert!(stage.lines("inside").is_empty(), "no other program runs them");
}

/// It runs the rooms, and knows nothing of what can be set for one.
#[test]
fn a_keeper_from_before_the_settings_of_a_room_is_told_of() {
    let before = r#"{"welcome":{"version":"1","chats":[],"rooms":true}}"#;
    let stage = Stage::new(&System::with_key(KEY), &format!("echo '{before}'; {LISTENS}"), NONE);
    assert_eq!(stage.tie(), Tie::Kept);
    stage.hears(&RoomNews::In(RoomsIn::OldKeeper));
    assert_eq!(stage.keeper().room(&in_room("hello")), Ok(()));
    until("it is told", || !stage.said().is_empty());
    assert_eq!(stage.said(), [encode_to_keeper(&in_room("hello"))]);
}

/// What it does not know it would drop without a word, and the message would be lost.
#[test]
fn an_older_keeper_gets_no_order_of_a_room() {
    let stage = Stage::new(&System::with_key(KEY), &format!("echo '{WELCOME}'; {LISTENS}"), NONE);
    assert_eq!(stage.tie(), Tie::Kept);
    stage.hears(&RoomNews::In(RoomsIn::Nowhere(words::ROOMS_AFTER_OLDER.into())));
    let refused = stage.keeper().room(&in_room("hello"));
    assert_eq!(refused, Err(words::ROOMS_AFTER_OLDER.to_string()));
    stage.keeper().schedules_changed();
    until("only that is said", || !stage.said().is_empty());
    assert_eq!(stage.said(), [r#"{"schedules":{}}"#]);
    assert!(stage.lines("inside").is_empty());
}

#[test]
fn a_keeper_that_nobody_can_talk_with_runs_no_room_of_the_app() {
    let status = "echo 'Waja keeper 0.2.4: 1 working, 0 waiting'";
    let stage = Stage::new(&System::with_key(KEY).foreign(), "exit 1", status);
    stage.hears(&RoomNews::In(RoomsIn::Nowhere(words::LOST_WAITS.into())));
    let refused = stage.keeper().room(&in_room("hello"));
    assert_eq!(refused, Err(words::LOST_WAITS.to_string()));
    assert!(stage.lines("inside").is_empty());
}

#[test]
fn the_program_for_rooms_begins_with_the_first_order() {
    // it breaks behind the second one
    let inside = r#"n=0; while read -r line; do printf '%s\n' "$line" >> "$here/inside-said"
case "$line" in *room_say*) n=$((n + 1)) ;; esac; [ $n = 2 ] && exit 1; done"#;
    let stage = Stage::with(None, "", NONE, inside);
    assert!(!stage.keeper().may_have_keeper());
    assert_eq!(stage.news(), RoomNews::In(RoomsIn::App));
    let rights = Rights {
        every: true,
        permissions: Default::default(),
    };
    stage.keeper().allows(&rights);
    std::thread::sleep(Duration::from_millis(200));
    assert!(stage.lines("inside").is_empty() && stage.lines("boot").is_empty());

    assert_eq!(stage.keeper().room(&in_room("one")), Ok(()));
    until("it is told", || stage.lines("inside-said").len() == 2);
    let boot: Value = serde_json::from_str(&stage.lines("inside")[0]).unwrap();
    assert!(boot.get("key").is_none(), "{boot}");
    assert!(
        boot["env"]
            .as_array()
            .unwrap()
            .contains(&json!(["PATH", "/usr/bin:/bin"]))
    );
    assert_eq!(boot["settings"]["minutes"], 60);
    let said = [&ToKeeper::Rights(rights), &in_room("one")].map(encode_to_keeper);
    assert_eq!(stage.lines("inside-said"), said);

    assert_eq!(stage.keeper().room(&in_room("two")), Ok(()));
    // nothing goes on there any more, and the next order begins another one
    stage.hears(&RoomNews::Now(vec![]));
    stage.hears(&RoomNews::In(RoomsIn::App));
    assert_eq!(stage.lines("inside").len(), 1);
    assert_eq!(stage.keeper().room(&in_room("three")), Ok(()));
    until("another one is told", || stage.lines("inside-said").len() == 5);
    assert_eq!(stage.lines("inside").len(), 2);
}

#[test]
fn a_held_chat_of_a_room_is_attached_where_it_is_held() {
    let attached = r#"read -r _; read -r line; printf '%s\n' "$line" >> "$here/inside-said"
echo '{"chat":{"number":2,"line":{"turn":{"why":"room"}}}}'"#;
    let inside = format!(
        "echo '{WITH_ROOMS}'\n{}{attached}\n{LISTENS_INSIDE}",
        echo(&[FromKeeper::Chats(vec![held(7)])])
    );
    let stage = Stage::with(Some(&System::with_key(KEY)), "exit 1", NONE, &inside);
    assert_eq!(stage.tie(), Tie::Alone);
    stage.hears(&RoomNews::In(RoomsIn::App));
    let (sink, _) = ear();
    assert!(
        stage.keeper().attach(7, Some(2), sink).is_err(),
        "nobody holds a chat yet"
    );
    stage.keeper().room(&in_room("hello")).unwrap();
    let mut tied = stage.tied.recv_timeout(LIMIT).unwrap();
    while tied.held.is_empty() {
        tied = stage.tied.recv_timeout(LIMIT).unwrap();
    }
    assert_eq!((tied.tie, tied.held), (Tie::Alone, vec![held(7)]));
    let (sink, heard) = ear();
    let chat = stage.keeper().attach(7, Some(2), sink).unwrap();
    assert!(matches!(heard.next(), Incoming::Message(_)));
    chat.send(&says(4, "hello"));
    drop(chat);
    until("all is said", || stage.lines("inside-said").len() == 3);
    let said = stage.lines("inside-said");
    assert_eq!(said[0], r#"{"attach":{"number":2,"key":7,"at":2}}"#);
    assert!(
        said[1].contains("message") && said[2] == r#"{"close":{"number":2}}"#,
        "{said:?}"
    );
    assert!(stage.lines("starts").is_empty(), "no other program has the chat");
}

/// A program of its own could not tell the board what the thread came to.
#[test]
fn a_thread_that_rests_is_opened_where_the_rooms_run() {
    let thread = |stage: &Stage| Open {
        chat: Some("t-1".into()),
        rooms: true,
        ..new_chat(&stage.cwd())
    };
    // by the keeper, if there is one
    let stage = Stage::new(&System::with_key(KEY), &format!("echo '{WITH_ROOMS}'; {LISTENS}"), NONE);
    assert_eq!(stage.tie(), Tie::Kept);
    let (sink, _) = ear();
    let _chat = stage.keeper().open(thread(&stage), sink).unwrap();
    until("the keeper is told", || !stage.said().is_empty());
    assert!(stage.said()[0].contains(r#""chat":"t-1""#), "{:?}", stage.said());

    // else by the program of the app, which begins for it
    let stage = Stage::with(None, "", NONE, LISTENS_INSIDE);
    assert_eq!(stage.news(), RoomNews::In(RoomsIn::App));
    let (sink, heard) = ear();
    let chat = stage.keeper().open(thread(&stage), sink).unwrap();
    chat.send(&says(4, "hello"));
    until("it is told", || stage.lines("inside-said").len() == 2);
    let said = stage.lines("inside-said");
    assert!(
        said[0].starts_with(r#"{"open""#) && said[0].contains(r#""chat":"t-1""#),
        "{said:?}"
    );
    assert!(said[1].contains("hello"), "{said:?}");
    chat.close();
    until("it is closed", || stage.lines("inside-said").len() == 3);
    assert!(stage.lines("starts").is_empty(), "it has no program of its own");
    drop(heard);
}

/// The program that runs the rooms may not have told yet that it holds it.
#[test]
fn a_thread_that_is_open_keeps_the_rooms_where_they_are() {
    let status = r#"[ -e "$here/stopped" ] && echo 'The keeper is not running' || echo 'Waja keeper 0.2.4: 1 working, 0 waiting'"#;
    let link = format!(r#"[ -e "$here/stopped" ] || exit 1; echo '{WITH_ROOMS}'; {LISTENS}"#);
    let stage = Stage::with(Some(&System::with_key(KEY)), &link, status, LISTENS_INSIDE);
    assert_eq!(stage.tie(), Tie::Refused { working: 1, waiting: 0 });
    let (sink, heard) = ear();
    let other = stage.keeper().open(new_chat(&stage.cwd()), sink).unwrap();
    stage.keeper().stop_all();
    until("there is no keeper", || stage.tie() == Tie::Alone);
    stage.hears(&RoomNews::In(RoomsIn::App));
    let thread = Open {
        chat: Some("t-1".into()),
        rooms: true,
        ..new_chat(&stage.cwd())
    };
    let (sink, _heard) = ear();
    let _thread = stage.keeper().open(thread, sink).unwrap();
    until("it is opened there", || stage.lines("inside-said").len() == 1);
    // it looks again when a chat has ended
    other.close();
    assert_eq!(heard.next(), Incoming::Gone { said: None });
    std::thread::sleep(Duration::from_millis(300));
    assert!(!stage.folder.file("inside-gone").exists());
}

/// An older one takes it for any other chat, and so does the app while it cannot ask.
#[test]
fn a_thread_is_not_opened_where_nobody_runs_rooms() {
    let late = format!("sleep 0.3; echo '{WELCOME}'; {LISTENS}");
    let stage = Stage::new(&System::with_key(KEY), &late, NONE);
    let thread = || Open {
        chat: Some("t-1".into()),
        rooms: true,
        ..new_chat("/")
    };
    let refused = Incoming::Gone {
        said: Some(words::ROOMS_AFTER_OLDER.into()),
    };
    let (sink, heard) = ear();
    let _chat = stage.keeper().open(thread(), sink).unwrap();
    assert_eq!(heard.next(), refused, "it has waited for the keeper");
    let (sink, _) = ear();
    let why = stage.keeper().open(thread(), sink).err();
    assert_eq!(why.as_deref(), Some(words::ROOMS_AFTER_OLDER));
    assert!(stage.said().is_empty() && stage.lines("starts").is_empty());
}

#[test]
fn without_a_key_rooms_end_with_the_app_and_say_so() {
    let mut stage = Stage::with(None, "", NONE, LISTENS_INSIDE);
    assert_eq!(stage.news(), RoomNews::In(RoomsIn::App));
    let keeper = stage.keeper.take().unwrap();
    keeper.room(&in_room("hello")).unwrap();
    until("it is told", || !stage.lines("inside-said").is_empty());
    keeper.hang_up();
    until("its input has ended", || stage.folder.file("inside-gone").exists());
    assert!(keeper.room(&in_room("more")).is_err());
    assert_eq!(stage.lines("inside").len(), 1);
}

/// They would go with the app, although the user was told that the work goes on.
#[test]
fn rooms_of_the_app_alone_make_way_for_a_keeper() {
    let status = r#"[ -e "$here/stopped" ] && echo 'The keeper is not running' || echo 'Waja keeper 0.2.4: 1 working, 0 waiting'"#;
    let link = format!(r#"[ -e "$here/stopped" ] || exit 1; echo '{WITH_ROOMS}'; {LISTENS}"#);
    // it works until the test says so
    let inside = format!(
        r#"echo '{WITH_ROOMS}'; read -r line; printf '%s\n' "$line" >> "$here/inside-said"
echo '{{"rooms":{{"rooms":[{{"room":"r1","turns":1,"agents":[{{"agent":"ann","doing":"works"}}]}}]}}}}'
while [ ! -e "$here/quiet" ]; do sleep 0.05; done
echo '{{"rooms":{{"rooms":[]}}}}'; {LISTENS_INSIDE}"#
    );
    let stage = Stage::with(Some(&System::with_key(KEY)), &link, status, &inside);
    assert_eq!(stage.tie(), Tie::Refused { working: 1, waiting: 0 });
    let (sink, heard) = ear();
    let chat = stage.keeper().open(new_chat(&stage.cwd()), sink).unwrap();
    until("it is a program of the app", || stage.lines("starts").len() == 1);
    stage.keeper().stop_all();
    until("there is no keeper", || stage.tie() == Tie::Alone);
    stage.hears(&RoomNews::In(RoomsIn::App));
    stage.keeper().room(&in_room("hello")).unwrap();
    until("it is told", || !stage.lines("inside-said").is_empty());
    chat.close();
    assert_eq!(heard.next(), Incoming::Gone { said: None });
    std::thread::sleep(Duration::from_millis(300));
    assert!(
        !stage.folder.file("inside-gone").exists(),
        "it does not wait for the rooms"
    );
    std::fs::write(stage.folder.file("quiet"), "").unwrap();
    stage.hears(&RoomNews::Now(vec![]));
    // it looks again when a chat has ended, and else after some time
    let (sink, heard) = ear();
    stage.keeper().open(new_chat(&stage.cwd()), sink).unwrap().close();
    assert_eq!(heard.next(), Incoming::Gone { said: None });
    stage.hears(&RoomNews::In(RoomsIn::Keeper));
    assert!(stage.folder.file("inside-gone").exists());
    stage.keeper().room(&in_room("to the keeper")).unwrap();
    until("the keeper is told", || stage.said().len() == 1);
    assert_eq!(stage.lines("inside-said").len(), 1);
}
