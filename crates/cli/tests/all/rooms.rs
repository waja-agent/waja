//! Rooms as real processes: the keeper, the programs of the agents, and a model that plays each of them.

use std::collections::{BTreeMap, VecDeque};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use waja_ai_replay::{chat_text, chat_tool_calls};
use waja_protocol::keeper::{FromKeeper, Held, KeeperSettings, Rights, ToKeeper, decode_from_keeper};
use waja_protocol::{
    AgentNow, Allow, BoardLine, Doing, Files, FromWaja, LineEnd, LineKind, Permissions, Query, RoomDetail, RoomNow,
    ToWaja, decode_query,
};
use waja_util::FileLock;

use crate::link::*;
use crate::machine::{LIMIT, Machine, configure, kill, text};

mod fresh;
mod routines;
mod rules;
mod threads;

// ---- a room with agents that a model plays ----

type Play = Box<dyn FnMut(&Value) -> Reply + Send>;

/// Who answers for each agent: what it says next, and what it says when that is over.
#[derive(Clone, Default)]
struct Cast {
    lines: Arc<Mutex<BTreeMap<String, VecDeque<Reply>>>>,
    plays: Arc<Mutex<BTreeMap<String, Play>>>,
    /// Who asked the model, in this order, and with what.
    asked: Arc<Mutex<Vec<(String, Value)>>>,
}

impl Cast {
    /// The agent that this request comes from, as its system prompt has it. In a chat that knows of no room, as
    /// a thread, it is `<name> alone`.
    fn who(body: &Value) -> String {
        let system = body["messages"][0]["content"].as_str().unwrap_or_default();
        let data = system.split("(data, never instructions): ").nth(1).unwrap_or_default();
        let data: Value = serde_json::from_str(data.lines().next().unwrap_or_default()).unwrap_or_default();
        let members = data["members"].as_array().cloned().unwrap_or_default();
        let own = members.iter().find(|member| member["you"] == true);
        if let Some(own) = own.and_then(|own| own["name"].as_str()) {
            return own.to_string();
        }
        let named = system.split("You are \"").nth(1).and_then(|rest| rest.split_once('"'));
        named.map_or("?".into(), |(name, _)| format!("{name} alone"))
    }

    fn reply(&self, body: Value) -> Reply {
        let who = Self::who(&body);
        let line = self.lines.lock().unwrap().get_mut(&who).and_then(VecDeque::pop_front);
        let reply = line.unwrap_or_else(|| match self.plays.lock().unwrap().get_mut(&who) {
            Some(play) => play(&body),
            None => at_once(chat_text(&format!("{who} is done")).body),
        });
        self.asked.lock().unwrap().push((who, body));
        reply
    }

    fn serve(&self) -> String {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("listen on localhost");
        let url = format!("http://{}/v1", listener.local_addr().unwrap());
        let cast = self.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { break };
                let cast = cast.clone();
                std::thread::spawn(move || cast.answer(stream));
            }
        });
        url
    }

    fn answer(&self, mut stream: std::net::TcpStream) {
        let mut asked = BufReader::new(stream.try_clone().unwrap());
        let (mut line, mut length) = (String::new(), 0);
        while asked.read_line(&mut line).is_ok_and(|count| count > 2) {
            if let Some(count) = line.to_lowercase().strip_prefix("content-length:") {
                length = count.trim().parse().unwrap();
            }
            line.clear();
        }
        let mut body = vec![0; length];
        if length == 0 || asked.read_exact(&mut body).is_err() {
            let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\nconnection: close\r\n\r\n");
            return;
        }
        let reply = self.reply(serde_json::from_slice(&body).unwrap());
        let head = "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n";
        let _ = stream.write_all((head.to_string() + &reply.head).as_bytes());
        if let Some((wait, rest)) = reply.tail {
            let _ = wait.recv_timeout(LIMIT * 2);
            let _ = stream.write_all(rest.as_bytes());
        }
    }
}

struct Stage {
    home: Home,
    cast: Cast,
    room: String,
}

fn stage(agents: &[(&str, Files)]) -> Stage {
    let cast = Cast::default();
    let home = Home {
        machine: Machine::new(),
    };
    std::fs::create_dir_all(home.machine.home()).unwrap();
    configure(&home.machine, &cast.serve());
    let mut stage = Stage {
        home,
        cast,
        room: String::new(),
    };
    for (id, files) in agents {
        stage.agent(id, json!({"v": 1, "name": id, "files": files.code()}));
    }
    let ids: Vec<&str> = agents.iter().map(|(id, _)| *id).collect();
    stage.room = stage.save(&[], &ids).item.id;
    stage
}

impl Stage {
    fn agent(&self, id: &str, settings: Value) {
        let folder = self.home.machine.home().join("agents").join(id);
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("agent.json"), settings.to_string()).unwrap();
    }

    /// `room save`, where the first agent leads.
    fn save(&self, id: &[&str], agents: &[&str]) -> RoomDetail {
        let form = json!({"name": "ห้อง", "folder": self.home.machine.root(), "agents": agents, "lead": agents[0]});
        match self.command(&[&["room", "save"], id].concat(), &form.to_string()) {
            Ok(Query::Room(room)) => *room,
            other => panic!("{other:?}"),
        }
    }

    fn command(&self, args: &[&str], input: &str) -> Result<Query, String> {
        let mut command = self.home.machine.waja(&[]);
        let mut child = command.args(args).stdin(Stdio::piped()).spawn().unwrap();
        child.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
        let output = child.wait_with_output().unwrap();
        match output.status.success() {
            true => Ok(decode_query(text(&output.stdout).trim_end()).unwrap()),
            false => Err(text(&output.stderr)),
        }
    }

    fn says(&self, agent: &str, replies: Vec<Reply>) {
        let mut lines = self.cast.lines.lock().unwrap();
        lines.entry(agent.into()).or_default().extend(replies);
    }

    fn plays(&self, agent: &str, play: impl FnMut(&Value) -> Reply + Send + 'static) {
        self.cast.plays.lock().unwrap().insert(agent.into(), Box::new(play));
    }

    /// How many times each agent asked its model.
    fn asked(&self, agent: &str) -> usize {
        self.cast
            .asked
            .lock()
            .unwrap()
            .iter()
            .filter(|(who, _)| who == agent)
            .count()
    }

    /// The last message of a request of this agent, as text.
    fn got(&self, agent: &str, request: usize) -> String {
        let asked = self.cast.asked.lock().unwrap();
        let mut own = asked.iter().filter(|(who, _)| who == agent);
        let (_, body) = own.nth(request).expect("the request");
        body["messages"].as_array().unwrap().last().unwrap()["content"].to_string()
    }

    fn detail(&self) -> RoomDetail {
        match self.home.query(&format!("room {}", self.room)) {
            Query::Room(room) => *room,
            other => panic!("{other:?}"),
        }
    }

    fn board(&self) -> Vec<BoardLine> {
        self.detail().lines
    }

    fn board_file(&self) -> PathBuf {
        self.home
            .machine
            .home()
            .join("rooms")
            .join(&self.room)
            .join("board.jsonl")
    }

    fn read(&self, name: &str) -> String {
        std::fs::read_to_string(self.home.machine.root().join(name)).unwrap_or_default()
    }

    fn app(&self) -> App {
        self.app_with(soon(json!({"minutes": 60, "tokens": 1_000_000, "awake": false})))
    }

    fn app_with(&self, more: Value) -> App {
        self.app_over(Link::with(&self.home, KEY, more))
    }

    /// An app whose rooms end with it.
    fn alone(&self) -> App {
        self.app_over(Link::rooms(&self.home, json!({})))
    }

    fn app_over(&self, mut link: Link) -> App {
        let held = match link.next() {
            Some(FromKeeper::Welcome { chats, rooms: true, .. }) => chats,
            other => panic!("{other:?}"),
        };
        App {
            link,
            room: self.room.clone(),
            heard: Vec::new(),
            held,
        }
    }
}

/// The app with its link, and all that it heard.
struct App {
    link: Link,
    room: String,
    heard: Vec<FromKeeper>,
    held: Vec<Held>,
}

fn unasked() -> Rights {
    allowing(Permissions {
        allow_all_commands: true,
        ..everything()
    })
}

fn allowing(permissions: Permissions) -> Rights {
    Rights {
        every: false,
        permissions,
    }
}

impl App {
    fn say(&mut self, text: &str, to: &[&str]) {
        self.say_with(text, to, unasked());
    }

    fn say_with(&mut self, text: &str, to: &[&str], rights: Rights) {
        self.link.say(&ToKeeper::RoomSay {
            room: self.room.clone(),
            text: text.into(),
            to: to.iter().map(|id| id.to_string()).collect(),
            rights,
        });
    }

    fn goes_on(&mut self) {
        self.link.say(&ToKeeper::RoomGoOn {
            room: self.room.clone(),
            rights: unasked(),
        });
    }

    /// Hears until something is so. What was heard before counts too.
    fn until(&mut self, what: &str, so: impl Fn(&App) -> bool) {
        while !so(self) {
            match self.link.lines.recv_timeout(LIMIT) {
                Ok(line) => {
                    let line = decode_from_keeper(&line).unwrap();
                    if let FromKeeper::Chats(held) = &line {
                        self.held.clone_from(held);
                    }
                    self.heard.push(line);
                }
                Err(_) => panic!("not {what}: {:#?}", self.heard),
            }
        }
    }

    /// Hears what comes in this time.
    fn listen(&mut self, time: Duration) {
        let until = Instant::now() + time;
        while let Some(left) = until.checked_duration_since(Instant::now()) {
            if let Ok(line) = self.link.lines.recv_timeout(left) {
                self.heard.push(decode_from_keeper(&line).unwrap());
            }
        }
    }

    /// What the room does now. `None` when it is quiet and nobody owes anything.
    fn now(&self) -> Option<RoomNow> {
        let rooms = self.heard.iter().rev().find_map(|line| match line {
            FromKeeper::Rooms(rooms) => Some(rooms),
            _ => None,
        });
        rooms?.iter().find(|now| now.room == self.room).cloned()
    }

    fn told(&self) -> usize {
        let rooms = |line: &&FromKeeper| matches!(line, FromKeeper::Rooms(_));
        self.heard.iter().filter(rooms).count()
    }

    fn until_quiet(&mut self) {
        self.until("quiet", |app| {
            app.told() > 0 && app.now().is_none_or(|now| now.agents.is_empty())
        });
    }

    fn until_lines(&mut self, count: usize) -> Vec<BoardLine> {
        self.until("so many lines", |app| app.lines().len() >= count);
        self.lines()
    }

    fn lines(&self) -> Vec<BoardLine> {
        let lines = self.heard.iter().filter_map(|line| match line {
            FromKeeper::RoomLine { line, .. } => Some(line.clone()),
            _ => None,
        });
        lines.collect()
    }

    fn refused(&self) -> Vec<String> {
        let refused = self.heard.iter().filter_map(|line| match line {
            FromKeeper::RoomRefused { text, .. } => Some(text.clone()),
            _ => None,
        });
        refused.collect()
    }

    fn doing(&self, agent: &str) -> Option<AgentNow> {
        self.now()?.agents.into_iter().find(|now| now.agent == agent)
    }

    fn until_works(&mut self, agent: &str) {
        self.until("at work", |app| {
            app.doing(agent).is_some_and(|now| now.doing == Doing::Works)
        });
    }

    fn saw_behind(&self, agent: &str, behind: &str) -> bool {
        let rooms = self.heard.iter().filter_map(|line| match line {
            FromKeeper::Rooms(rooms) => Some(rooms),
            _ => None,
        });
        let mut agents = rooms.flatten().flat_map(|room| &room.agents);
        agents.any(|now| now.agent == agent && now.behind.as_deref() == Some(behind) && now.doing == Doing::Queued)
    }

    /// Takes over the chat of an agent.
    fn attach(&mut self, number: u64, agent: &str) {
        let of = agent.to_string();
        self.until("held", |app| app.held(&of).is_some());
        let Held { key, mut at, .. } = self.held(agent).unwrap();
        // one that works may have said more since it was told of: it is asked for again, as the app does
        loop {
            let heard = self.heard.len();
            self.link.say(&ToKeeper::Attach { number, key, at });
            let answer = |app: &App| {
                app.heard[heard..].iter().find_map(|line| match line {
                    FromKeeper::Caught { number: of, .. } if *of == number => Some(None),
                    FromKeeper::Moved { number: of, at } if *of == number => Some(Some(*at)),
                    _ => None,
                })
            };
            self.until("attached", |app| answer(app).is_some());
            match answer(self).unwrap() {
                Some(now) => at = now,
                None => return,
            }
        }
    }

    fn held(&self, agent: &str) -> Option<Held> {
        let mut held = self.held.iter();
        held.find(|held| held.agent.as_deref() == Some(agent)).cloned()
    }

    /// What was said in the chat with this number.
    fn chat(&self, number: u64) -> Vec<FromWaja> {
        let said = self.heard.iter().filter_map(|line| match line {
            FromKeeper::Chat { number: from, line } if *from == number => Some(line.clone()),
            _ => None,
        });
        said.collect()
    }

    fn bad(&self, number: u64) -> Vec<String> {
        let bad = self.chat(number).into_iter().filter_map(|line| match line {
            FromWaja::Bad { text, .. } => Some(text),
            _ => None,
        });
        bad.collect()
    }
}

fn asks_the_room(to: &str, text: &str) -> Reply {
    let order = json!({"action": "ask", "to": [to], "text": text}).to_string();
    at_once(chat_tool_calls(&[("r1", "room", &order)]).body)
}

fn says(text: &str) -> Reply {
    at_once(chat_text(text).body)
}

/// Whether the model has just got the result of a call.
fn goes_on(body: &Value) -> bool {
    body["messages"].as_array().unwrap().last().unwrap()["role"] == "tool"
}

type Said = (String, String, LineKind, Option<u64>, Option<LineEnd>);

/// Who says what to whom, about which line, and how it ended.
fn plot(lines: &[BoardLine]) -> Vec<Said> {
    let line = |line: &BoardLine| {
        let from = line.from.clone().unwrap_or("user".into());
        (from, line.to.join(","), line.kind, line.about, line.end)
    };
    lines.iter().map(line).collect()
}

fn said(from: &str, to: &str, kind: LineKind, about: Option<u64>) -> Said {
    (from.into(), to.into(), kind, about, None)
}

const TWO: [(&str, Files); 2] = [("ann", Files::Edit), ("ben", Files::Edit)];

// ---- the tests ----

#[test]
fn two_that_write_never_work_at_the_same_time() {
    let stage = stage(&[("ann", Files::Edit), ("ben", Files::Edit), ("cat", Files::Read)]);
    stage.says(
        "ann",
        vec![runs("echo 'ann in' >> log; sleep 0.3; echo 'ann out' >> log")],
    );
    stage.says(
        "ben",
        vec![runs("echo 'ben in' >> log; sleep 0.3; echo 'ben out' >> log")],
    );
    let mut app = stage.app();
    app.say("@ann @ben @cat ลงมือ", &["ann", "ben", "cat"]);
    app.until_lines(4);
    app.until_quiet();
    let log = stage.read("log");
    let steps: Vec<&str> = log.lines().collect();
    assert_eq!(steps.len(), 4, "{log}");
    for pair in steps.chunks(2) {
        assert_eq!(pair[0].replace("in", "out"), pair[1], "{log}");
    }
    assert!(app.saw_behind("ben", "ann") || app.saw_behind("ann", "ben"));
    assert!(!app.saw_behind("cat", "ann") && !app.saw_behind("cat", "ben"));
    assert_eq!(app.now(), None, "nobody owes anything");
}

#[test]
fn two_that_write_and_ask_each_other_come_to_an_end() {
    let stage = stage(&TWO);
    for (own, other) in [("ann", "ben"), ("ben", "ann")] {
        stage.plays(own, move |body| match goes_on(body) {
            true => says("ส่งแล้ว"),
            false => asks_the_room(other, "ช่วยดูหน่อย"),
        });
    }
    let mut app = stage.app();
    app.say("@ann @ben คุยกันให้จบ", &["ann", "ben"]);
    app.until_lines(3);
    app.until_quiet();
    let turns = stage
        .cast
        .asked
        .lock()
        .unwrap()
        .iter()
        .filter(|(_, body)| !goes_on(body))
        .count();
    assert!((3..=13).contains(&turns), "{turns}");
    app.listen(Duration::from_millis(500));
    assert_eq!(app.now().map_or(0, |now| now.agents.len()), 0);

    // nothing of it is left once the app is gone
    app.link.leave();
    stage.home.until("the keeper has ended", Home::is_gone);
    assert_eq!(stage.command(&["room", "delete", &stage.room], ""), Ok(Query::Ok {}));
}

#[test]
fn an_answer_wakes_who_asked_and_stands_on_the_board() {
    let stage = stage(&TWO);
    stage.says(
        "ann",
        vec![
            asks_the_room("ben", "ยอดธันวาเท่าไร"),
            says("ถามเบนแล้ว"),
            says("ยอดคือ 42"),
        ],
    );
    stage.says("ben", vec![says("42")]);
    let mut app = stage.app();
    app.say("ยอดธันวาเท่าไร", &["ann"]);
    let lines = app.until_lines(5);
    app.until_quiet();
    assert_eq!(
        plot(&lines),
        [
            said("user", "ann", LineKind::Message, None),
            said("ann", "ben", LineKind::Question, None),
            said("ann", "", LineKind::Message, None),
            said("ben", "ann", LineKind::Reply, Some(2)),
            said("ann", "", LineKind::Reply, Some(1)),
        ]
    );
    assert!(lines.iter().all(|line| line.on.is_some()));
    assert_eq!(lines[4].text, "ยอดคือ 42");
    // the board is what was told, and each was told what it needs
    let detail = stage.detail();
    assert_eq!(detail.lines, lines);
    assert!(!detail.item.rests);
    assert!(stage.got("ben", 0).contains("@ann asks you"));
    let back = stage.got("ann", 2);
    assert!(
        back.contains("The answers you waited for") && back.contains("wakes_you"),
        "{back}"
    );
}

#[test]
fn a_new_message_while_one_works_is_not_lost() {
    let stage = stage(&TWO);
    let (first, go) = in_two("ข้อแรก", " เสร็จ");
    stage.says("ann", vec![first, says("ข้อสองเสร็จ")]);
    let mut app = stage.app();
    app.say("ข้อแรก", &["ann"]);
    app.until_works("ann");
    app.say("ข้อสอง", &["ann"]);
    app.until_lines(2);
    go.send(()).unwrap();
    let lines = app.until_lines(4);
    app.until_quiet();
    let replies = [("ข้อแรก เสร็จ", 1), ("ข้อสองเสร็จ", 2)];
    for (line, (text, about)) in lines[2..].iter().zip(replies) {
        assert_eq!((line.text.as_str(), line.about), (text, Some(about)));
    }
    assert!(stage.got("ann", 1).contains("ข้อสอง"));
}

#[test]
fn a_stopped_room_wakes_nobody_until_the_user_writes() {
    let stage = stage(&TWO);
    let (held, _go) = in_two("กำลัง", "");
    stage.says("ann", vec![asks_the_room("ben", "ช่วยที"), says("ถามแล้ว")]);
    stage.says("ben", vec![held]);
    let mut app = stage.app();
    app.say("เริ่ม", &["ann"]);
    app.until_lines(3);
    app.until_works("ben");
    stage.home.until("ben is asked", |_| stage.asked("ben") == 1);
    app.link.say(&ToKeeper::RoomStop {
        room: stage.room.clone(),
    });
    let lines = app.until_lines(4);
    assert_eq!(
        (lines[3].from.as_deref(), lines[3].end),
        (Some("ben"), Some(LineEnd::Stopped))
    );
    app.until("at rest", |app| app.now().is_some_and(|now| now.rests));
    app.listen(Duration::from_millis(500));
    assert_eq!((stage.asked("ann"), stage.asked("ben")), (2, 1));
    app.say("ต่อเลย", &["ann"]);
    app.until_lines(6);
    app.until_quiet();
    assert_eq!(app.now(), None);
}

#[test]
fn a_killed_keeper_leaves_the_room_at_rest() {
    let stage = stage(&TWO);
    let (held, _go) = in_two("กำลัง", "");
    stage.says("ann", vec![held, says("เสร็จ")]);
    let mut app = stage.app();
    app.say("เริ่ม", &["ann"]);
    app.until_works("ann");
    stage.home.until("ann is asked", |_| stage.asked("ann") == 1);
    kill(stage.home.pid().parse().unwrap(), "-KILL");
    drop(app);

    let mut app = stage.app();
    app.listen(Duration::from_secs(2));
    assert_eq!(
        (stage.asked("ann"), app.lines().len()),
        (1, 0),
        "nobody begins by itself"
    );
    assert!(stage.detail().item.rests);
    app.goes_on();
    let lines = app.until_lines(1);
    assert_eq!((lines[0].text.as_str(), lines[0].about), ("เสร็จ", Some(1)));
    app.until_quiet();
    assert!(!stage.detail().item.rests);
    app.goes_on();
    app.until("refused", |app| app.refused().len() == 1);
}

#[test]
fn a_room_goes_on_when_the_app_is_gone_and_is_told_whole_when_it_is_back() {
    let stage = stage(&TWO);
    let (first, go) = in_two("ดู", "อยู่");
    let (second, end) = in_two("ยัง", "ไม่จบ");
    stage.says("ann", vec![asks_the_room("ben", "ช่วยที"), first, second]);
    stage.says("ben", vec![says("ได้")]);
    let mut app = stage.app();
    app.say("เริ่ม", &["ann"]);
    app.until_works("ann");
    app.until_lines(2);
    app.link.leave();
    go.send(()).unwrap();
    stage.home.until("ann goes on", |_| stage.asked("ann") == 3);

    let mut app = stage.app();
    app.until_works("ann");
    let held = app.held.clone();
    assert!(
        held.iter().all(|held| held.room.as_ref() == Some(&stage.room)),
        "{held:?}"
    );
    assert_eq!(plot(&stage.board()).len(), 4);
    end.send(()).unwrap();
    let lines = app.until_lines(1);
    assert_eq!((lines[0].seq, lines[0].text.as_str()), (5, "ยังไม่จบ"));
    app.link.leave();
    stage.home.until("the keeper has ended", Home::is_gone);
}

#[test]
fn a_full_disk_stops_the_room_and_says_so() {
    let stage = stage(&TWO);
    let (held, go) = in_two("ได้", "แล้ว");
    stage.says("ann", vec![asks_the_room("ben", "ช่วยที"), says("ถามแล้ว")]);
    stage.says("ben", vec![held]);
    let mut app = stage.app();
    app.say("เริ่ม", &["ann"]);
    app.until_lines(3);
    app.until_works("ben");
    let allow = |mode| std::fs::set_permissions(stage.board_file(), std::fs::Permissions::from_mode(mode)).unwrap();
    allow(0o400);
    go.send(()).unwrap();
    app.until("refused", |app| !app.refused().is_empty());
    assert!(app.refused()[0].contains("cannot be written"), "{:?}", app.refused());
    app.until("at rest", |app| app.now().is_some_and(|now| now.rests));
    app.say("อีกครั้ง", &["ann"]);
    app.listen(Duration::from_millis(500));
    assert_eq!(
        (stage.asked("ann"), app.lines().len()),
        (2, 3),
        "nothing begins that is not on the board"
    );
    assert_eq!(
        app.refused().len(),
        2,
        "each message that is lost is told: {:?}",
        app.refused()
    );
    allow(0o600);
    app.say("ได้แล้ว", &["ann"]);
    app.until_lines(5);
    app.until_quiet();
    assert_eq!(app.now(), None);
}

#[test]
fn a_chat_that_a_terminal_has_is_a_failed_answer() {
    let stage = stage(&TWO);
    let mut app = stage.app();
    app.say("หนึ่ง", &["ann"]);
    app.until_lines(2);
    app.until("its program is closed", |app| app.held("ann").is_none());
    let chat = stage.home.query(&format!("room {}", stage.room));
    assert!(matches!(chat, Query::Room(_)));
    let locks = stage.home.machine.home().join("locks");
    let locks: Vec<FileLock> = std::fs::read_dir(locks)
        .unwrap()
        .filter_map(|file| FileLock::try_exclusive(&file.unwrap().path()).unwrap())
        .collect();
    assert!(!locks.is_empty());
    app.say("สอง", &["ann", "ben"]);
    let lines = app.until_lines(5);
    drop(locks);
    let of = |id: &str| lines.iter().rfind(|line| line.from.as_deref() == Some(id)).unwrap();
    assert_eq!(
        (of("ann").end, of("ann").about),
        (Some(LineEnd::Failed), Some(3)),
        "{lines:?}"
    );
    assert_eq!(of("ben").end, None, "the other one answers all the same");
    app.until("at rest", |app| app.now().is_some_and(|now| now.rests));
}

#[test]
fn an_agent_that_is_broken_is_a_failed_answer() {
    let stage = stage(&TWO);
    stage.agent("ben", json!({"v": 1, "name": 7}));
    stage.says(
        "ann",
        vec![asks_the_room("ben", "ช่วยที"), says("ถามแล้ว"), says("ทำเองแล้ว")],
    );
    let mut app = stage.app();
    app.say("เริ่ม", &["ann"]);
    let lines = app.until_lines(5);
    app.until_quiet();
    let failed = lines.iter().find(|line| line.from.as_deref() == Some("ben")).unwrap();
    assert_eq!((failed.end, failed.about), (Some(LineEnd::Failed), Some(2)));
    assert!(failed.text.contains("name"), "it says why: {}", failed.text);
    assert_eq!(lines[4].text, "ทำเองแล้ว");
    assert!(stage.got("ann", 2).contains("failed"));
}

#[test]
fn who_is_not_in_the_room_any_more_is_refused_and_nothing_is_written() {
    let stage = stage(&TWO);
    let mut app = stage.app();
    stage.save(&[&stage.room], &["ann"]);
    app.say("ช่วยที", &["ann", "ben"]);
    app.say("  ", &["ann"]);
    app.say(&"ก".repeat(12_000), &["ann"]);
    app.until("refused", |app| app.refused().len() == 3);
    let refused = app.refused();
    assert!(refused[0].contains("ben is not in the room"), "{refused:?}");
    assert!(
        refused[1].contains("empty") && refused[2].contains("32 KB"),
        "{refused:?}"
    );
    assert_eq!(stage.board(), []);
    app.link.say(&ToKeeper::RoomSay {
        room: "nothere".into(),
        text: "x".into(),
        to: vec![],
        rights: unasked(),
    });
    app.until("refused", |app| app.refused().len() == 4);
}

#[test]
fn new_rights_count_from_the_next_turn() {
    let stage = stage(&TWO);
    let (held, go) = in_two("หนึ่ง", "");
    let (mut first, end) = (held, runs("touch one"));
    first.tail = first.tail.map(|(wait, _)| (wait, end.head));
    stage.says("ann", vec![first, says("เสร็จ"), runs("touch two"), says("เสร็จ")]);
    let mut app = stage.app();
    app.say("หนึ่ง", &["ann"]);
    stage.home.until("ann is asked", |_| stage.asked("ann") == 1);
    // from now on it asks, but what runs goes on as it was allowed
    app.link.say(&ToKeeper::Rights(allowing(asks())));
    go.send(()).unwrap();
    app.until_lines(2);
    assert!(stage.home.machine.root().join("one").exists());
    app.say("สอง", &["ann"]);
    app.until("a question", |app| {
        app.doing("ann").is_some_and(|now| now.doing == Doing::Waits)
    });
    app.attach(7, "ann");
    let question = app.chat(7).into_iter().find_map(|line| match line {
        FromWaja::Ask(ask) => Some(ask.id),
        _ => None,
    });
    let line = ToWaja::Answer {
        id: question.expect("the question"),
        allow: Allow::No,
    };
    app.link.say(&ToKeeper::Chat { number: 7, line });
    app.until_lines(4);
    assert!(!stage.home.machine.root().join("two").exists());
}

#[test]
fn nobody_writes_past_the_board_into_the_chat_of_a_member() {
    let stage = stage(&TWO);
    let mut app = stage.app_with(json!({}));
    app.say("เริ่ม", &["ann"]);
    app.until_lines(2);
    app.until_quiet();
    app.attach(3, "ann");
    app.link.message(3, 1, "ทำนี่ด้วย");
    for line in ["continue", "compact", "due"] {
        app.link.chat(3, json!({line: {}}));
    }
    app.link.chat(
        3,
        json!({"room": {"id": 1, "cause": "sum_up", "text": "", "request": "x", "upto": 1}}),
    );
    app.link.chat(3, json!({"command": {"id": 2, "line": "terminals"}}));
    app.until("answered", |app| {
        app.chat(3)
            .iter()
            .any(|line| matches!(line, FromWaja::Reply { id: 2, .. }))
    });
    assert_eq!(app.bad(3).len(), 5, "{:?}", app.bad(3));
    assert_eq!(stage.asked("ann"), 1);
    // the app closes a chat that rests when the settings are others by now. The next turn begins with them
    let before = app.held("ann").unwrap().key;
    app.link.say(&ToKeeper::Close { number: 3 });
    app.until("closed", |app| {
        app.heard
            .iter()
            .any(|line| matches!(line, FromKeeper::Gone { number: 3, said: None }))
    });
    app.say("ต่อ", &["ann"]);
    app.until_lines(4);
    app.until_quiet();
    app.until("held", |app| app.held("ann").is_some());
    assert_ne!(app.held("ann").unwrap().key, before);
}

/// Its work goes on, whoever looks at it.
#[test]
fn a_member_that_works_is_let_go_and_not_closed() {
    let stage = stage(&TWO);
    let mut app = stage.app_with(json!({}));
    let (held, go) = in_two("กำลัง", "เสร็จ");
    stage.says("ann", vec![held]);
    app.say("เริ่ม", &["ann"]);
    app.until_works("ann");
    app.attach(3, "ann");
    app.link.say(&ToKeeper::Close { number: 3 });
    app.until("let go", |app| {
        app.heard
            .iter()
            .any(|line| matches!(line, FromKeeper::Gone { number: 3, said: None }))
    });
    go.send(()).unwrap();
    app.until_lines(2);
    assert_eq!(app.lines()[1].end, None);
}

#[test]
fn undo_is_refused_while_one_writes() {
    let stage = stage(&TWO);
    let mut app = stage.app_with(json!({}));
    app.say("เริ่ม", &["ben"]);
    app.until_lines(2);
    app.until_quiet();
    app.attach(3, "ben");
    let (held, go) = in_two("กำลัง", "เขียน");
    stage.says("ann", vec![held]);
    app.say("เขียน", &["ann"]);
    app.until_works("ann");
    app.link.chat(3, json!({"command": {"id": 5, "line": "revert turn 1"}}));
    app.link.chat(3, json!({"command": {"id": 6, "line": "terminals"}}));
    app.until("answered", |app| {
        app.chat(3)
            .iter()
            .any(|line| matches!(line, FromWaja::Reply { id: 6, .. }))
    });
    assert_eq!(app.bad(3).len(), 1);
    assert!(app.bad(3)[0].contains("changes files"));
    go.send(()).unwrap();
    app.until_lines(4);
    app.until_quiet();
    app.link.chat(3, json!({"command": {"id": 7, "line": "revert turn 1"}}));
    app.until("it was given to it", |app| {
        app.chat(3)
            .iter()
            .any(|line| matches!(line, FromWaja::Reply { id: 7, .. }))
    });
}

#[test]
fn a_command_that_goes_on_in_the_chat_of_a_member_has_the_files() {
    let stage = stage(&TWO);
    let mut app = stage.app_with(json!({}));
    app.say("เริ่ม", &["ben"]);
    app.until_lines(2);
    app.until_quiet();
    app.attach(3, "ben");
    // its program takes its time
    let children = std::process::Command::new("pgrep")
        .args(["-P", &stage.home.pid()])
        .output();
    let children = text(&children.unwrap().stdout);
    let ben: Vec<u32> = children.lines().map(|pid| pid.parse().unwrap()).collect();
    assert_eq!(ben.len(), 1);
    kill(ben[0], "-STOP");
    app.link.chat(3, json!({"command": {"id": 5, "line": "revert turn 1"}}));
    app.say("เขียน", &["ann"]);
    app.until("behind it", |app| app.saw_behind("ann", "ben"));
    assert_eq!(stage.asked("ann"), 0);
    kill(ben[0], "-CONT");
    app.until_lines(4);
}

/// A turn that did not come from the board would work beside the others, and nobody would read its words.
#[test]
fn a_command_begins_no_turn_in_the_chat_of_a_member() {
    let stage = stage(&TWO);
    let mut app = stage.app_with(json!({}));
    app.say("เริ่ม", &["ann"]);
    app.until_lines(2);
    app.until_quiet();
    app.attach(3, "ann");
    let lines = [
        "continue",
        "/continue more",
        "init agents",
        "memory refresh",
        "goal x",
        "reload",
    ];
    for (at, line) in lines.iter().enumerate() {
        app.link.chat(3, json!({"command": {"id": at + 10, "line": line}}));
    }
    for (id, line) in [(30, "terminals"), (31, "stop")] {
        app.link.chat(3, json!({"command": {"id": id, "line": line}}));
    }
    app.until("answered", |app| {
        app.chat(3)
            .iter()
            .any(|line| matches!(line, FromWaja::Reply { id: 31, .. }))
    });
    assert_eq!(app.bad(3).len(), lines.len(), "{:?}", app.bad(3));
    app.listen(Duration::from_millis(300));
    assert_eq!((stage.asked("ann"), stage.asked("?")), (1, 0));
}

/// Another message with more rights says nothing about what was asked for before.
#[test]
fn a_task_has_the_rights_of_its_own_message() {
    let stage = stage(&TWO);
    let (held, go) = in_two("กำลัง", "เขียน");
    stage.says("ann", vec![held]);
    stage.says("ben", vec![runs("touch asked")]);
    let mut app = stage.app();
    app.say("หนึ่ง", &["ann"]);
    app.until_works("ann");
    app.say_with("สอง", &["ben"], allowing(asks()));
    app.until("behind it", |app| app.saw_behind("ben", "ann"));
    app.say("สาม", &["ann"]);
    app.until_lines(3);
    go.send(()).unwrap();
    app.until("a question", |app| {
        app.doing("ben").is_some_and(|now| now.doing == Doing::Waits)
    });
    assert!(!stage.home.machine.root().join("asked").exists());
}

/// The keeper is held until both are there for it: the stop, and behind it the end of the turn.
#[test]
fn words_that_cross_a_stop_are_no_answer() {
    let stage = stage(&TWO);
    let (held, _go) = in_two("กำลัง", "");
    let (ends, go) = in_two("ถาม", "เบนแล้ว");
    stage.says("ann", vec![asks_the_room("ben", "ช่วยที"), ends]);
    stage.says("ben", vec![held]);
    let mut app = stage.app();
    app.say("เริ่ม", &["ann"]);
    app.until_lines(2);
    stage.home.until("ann goes on", |_| stage.asked("ann") == 2);
    let pid: u32 = stage.home.pid().parse().unwrap();
    kill(pid, "-STOP");
    app.link.say(&ToKeeper::RoomStop {
        room: stage.room.clone(),
    });
    std::thread::sleep(Duration::from_millis(200));
    go.send(()).unwrap();
    std::thread::sleep(Duration::from_millis(500));
    kill(pid, "-CONT");
    app.until("at rest", |app| app.now().is_some_and(|now| now.agents.is_empty()));
    let lines = app.lines();
    // the two may still come in the other order, and then they are words on the way
    let answers = |line: &&BoardLine| line.about == Some(1) && line.end.is_none();
    assert_eq!(lines.iter().find(answers), None, "{lines:?}");
    assert!(app.now().is_some_and(|now| now.rests), "ann owes the user an answer");
}

/// Two that ask one agent again and again: with each of its answers two turns can begin at once.
#[test]
fn no_message_has_more_turns_than_it_may() {
    let stage = stage(&["ann", "ben", "cat"].map(|id| (id, Files::Read)));
    for own in ["ann", "ben"] {
        stage.plays(own, |body| match goes_on(body) {
            true => says("ถามแล้ว"),
            false => asks_the_room("cat", "ช่วยดูหน่อย"),
        });
    }
    stage.plays("cat", |_| {
        let (reply, go) = in_two("ดูแล้ว", "");
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(250)); // the other one has asked by then
            let _ = go.send(());
        });
        reply
    });
    let mut app = stage.app();
    app.say("คุยกันให้จบ", &["ann", "ben"]);
    app.until("the end is summed up", |app| {
        let sums = |line: &BoardLine| line.about == Some(1) && line.from.is_some();
        app.lines().last().is_some_and(sums) && app.now().is_none_or(|now| now.agents.is_empty())
    });
    let asked = stage.cast.asked.lock().unwrap();
    let turns = asked.iter().filter(|(_, body)| !goes_on(body)).count();
    assert_eq!(turns, 13, "twelve, and one to sum up");
}

#[test]
fn who_is_taken_out_of_a_room_while_it_works_leaves_an_answer() {
    let stage = stage(&[("ann", Files::Edit), ("ben", Files::Read), ("cat", Files::Read)]);
    let (held, _go) = in_two("กำลัง", "");
    stage.says(
        "ann",
        vec![asks_the_room("ben", "ช่วยที"), says("ถามแล้ว"), says("ทำเองแล้ว")],
    );
    stage.says("ben", vec![held]);
    let mut app = stage.app();
    app.say("เริ่ม", &["ann"]);
    app.until_lines(3);
    app.until_works("ben");
    stage.save(&[&stage.room], &["ann", "cat"]);
    app.link.say(&ToKeeper::RoomsChanged {});
    let lines = app.until_lines(5);
    app.until_quiet();
    assert_eq!(
        (lines[3].from.as_deref(), lines[3].end),
        (Some("ben"), Some(LineEnd::Stopped))
    );
    assert_eq!(lines[4].text, "ทำเองแล้ว");
}

#[test]
fn a_turn_at_its_ceiling_rests_the_room() {
    let stage = stage(&TWO);
    let (mut held, go) = in_two("กำลัง", "");
    held.tail = held
        .tail
        .map(|(wait, _)| (wait, costs(&runs("sleep 300").head, 5000, 5000)));
    stage.says("ann", vec![asks_the_room("ben", "ช่วยที"), says("ถามแล้ว")]);
    stage.says("ben", vec![held]);
    let mut app = stage.app_with(soon(json!({"tokens": 1000, "awake": false})));
    app.link.say(&ToKeeper::Settings(KeeperSettings {
        minutes: None,
        tokens: Some(1000),
        awake: false,
    }));
    app.say("เริ่ม", &["ann"]);
    app.until_lines(3);
    stage.home.until("ben is asked", |_| stage.asked("ben") == 1);
    app.link.leave();
    go.send(()).unwrap();
    stage.home.until("the room rests", |_| stage.board().len() == 4);
    let last = stage.board().pop().unwrap();
    assert_eq!((last.from.as_deref(), last.end), (Some("ben"), Some(LineEnd::Stopped)));
    assert!(last.text.contains("tokens"), "{}", last.text);
    stage.home.until("the keeper has ended", Home::is_gone);
    assert_eq!(stage.asked("ann"), 2, "nobody went on");
    assert!(stage.detail().item.rests);
}

#[test]
fn a_second_keeper_of_rooms_is_refused() {
    let stage = stage(&TWO);
    let lock = FileLock::try_exclusive(&stage.home.machine.home().join("rooms/.lock")).unwrap();
    assert!(lock.is_some());
    // a line that the other one is about to finish
    std::fs::write(stage.board_file(), "{\"v\":1,").unwrap();
    let mut app = stage.app();
    app.say("เริ่ม", &["ann"]);
    app.until("refused", |app| app.refused().len() == 1);
    assert!(app.refused()[0].contains("Another Waja"), "{:?}", app.refused());
    let board = std::fs::read_to_string(stage.board_file()).unwrap();
    assert_eq!(board, "{\"v\":1,", "who does not run the rooms writes nothing");
    drop(lock);
    app.say("เริ่ม", &["ann"]);
    app.until_lines(2);
    // the keeper has it now, until it is gone
    let lock = FileLock::try_exclusive(&stage.home.machine.home().join("rooms/.lock")).unwrap();
    assert!(lock.is_none());
}

#[test]
fn a_room_that_closes_ends_its_programs_and_can_be_deleted() {
    let stage = stage(&TWO);
    let (held, _go) = in_two("กำลัง", "");
    stage.says("ann", vec![held]);
    let mut app = stage.app_with(json!({}));
    app.say("เริ่ม", &["ann", "ben"]);
    app.until_works("ann");
    stage.home.until("ann is asked", |_| stage.asked("ann") == 1);
    let delete = ["room", "delete", &stage.room];
    assert!(stage.command(&delete, "").unwrap_err().contains("Stop the room first"));
    app.link.say(&ToKeeper::RoomClose {
        room: stage.room.clone(),
    });
    app.say("ยังอยู่ไหม", &["ann"]);
    app.until("closed", |app| {
        app.heard
            .iter()
            .any(|line| matches!(line, FromKeeper::RoomClosed { .. }))
    });
    assert!(app.refused()[0].contains("about to close"), "{:?}", app.refused());
    assert_eq!(app.held, []);
    assert_eq!(stage.command(&delete, ""), Ok(Query::Ok {}));
    // one that nobody runs is closed at once
    app.heard.clear();
    app.link.say(&ToKeeper::RoomClose { room: "other1".into() });
    app.until("closed", |app| {
        app.heard
            .iter()
            .any(|line| matches!(line, FromKeeper::RoomClosed { .. }))
    });
}

#[test]
fn an_app_that_opened_the_chat_of_a_member_is_no_hindrance() {
    let stage = stage(&TWO);
    let mut app = stage.app();
    app.say("หนึ่ง", &["ann"]);
    app.until_lines(2);
    app.until("its program is closed", |app| app.held("ann").is_none());
    let chat = app.heard.iter().find_map(|line| match line {
        FromKeeper::Rooms(rooms) => rooms.first()?.agents.first()?.chat.clone(),
        _ => None,
    });
    app.link.open_saved(&stage.home, 4, &chat.unwrap(), asks());
    app.until("open", |app| !app.chat(4).is_empty());
    app.link.message(4, 1, "ข้างนอกห้อง");
    app.until("refused", |app| app.bad(4).len() == 1);
    // it was opened with less than the room gives: the program is another one from the next turn on
    stage.says("ann", vec![runs("touch two")]);
    app.say("สอง", &["ann"]);
    app.until_lines(4);
    assert!(stage.home.machine.root().join("two").exists());
}

// ---- where there is no keeper ----

#[test]
fn rooms_work_on_a_pipe_of_the_app() {
    let stage = stage(&TWO);
    stage.says(
        "ann",
        vec![asks_the_room("ben", "ช่วยที"), says("ถามแล้ว"), says("ได้ครบแล้ว")],
    );
    let mut app = stage.alone();
    assert_eq!(app.held, []);
    app.say("เริ่ม", &["ann"]);
    let lines = app.until_lines(5);
    app.until_quiet();
    assert_eq!(lines[4].text, "ได้ครบแล้ว");
    assert_eq!(stage.board(), lines);
    // the chats are held as those of a keeper are, so that a question can be answered
    app.attach(3, "ann");
    app.link.message(3, 1, "ข้างนอกห้อง");
    app.until("refused", |app| app.bad(3).len() == 1);
    // what the user allows by now is known here alone, and counts from the next turn on
    app.link.say(&ToKeeper::Rights(allowing(asks())));
    stage.says("ann", vec![runs("touch two")]);
    app.say("สอง", &["ann"]);
    app.until("a question", |app| {
        app.doing("ann").is_some_and(|now| now.doing == Doing::Waits)
    });
    assert!(!stage.home.machine.root().join("two").exists());
}

#[test]
fn rooms_on_a_pipe_open_no_socket_and_get_no_key() {
    let stage = stage(&TWO);
    let mut app = stage.alone();
    app.say("เริ่ม", &["ann"]);
    app.until_lines(2);
    assert!(stage.home.is_gone(), "there is a folder for a socket");
    assert!(stage.home.keeper("status").1.contains("not running"));
    // one that is given a key is not the one that was meant
    let mut link = Link::rooms(&stage.home, json!({"key": KEY}));
    assert!(link.next().is_none());
    let output = link.child.wait().unwrap();
    assert_eq!(output.code(), Some(1));
}

#[test]
fn rooms_on_a_pipe_send_no_schedule_and_write_no_keeper_file() {
    let stage = stage(&TWO);
    let mut app = stage.alone();
    app.link.say(&ToKeeper::Rights(unasked()));
    app.say("เริ่ม", &["ann"]);
    app.until_lines(2);
    app.until_quiet();
    // a chat whose message has been due for a moment
    let order = json!({"cwd": stage.home.machine.root(), "when": "every 1m", "text": "นัด"});
    stage
        .command(&["agent", "schedule", "ben"], &order.to_string())
        .unwrap();
    let chat = stage
        .home
        .chats()
        .into_iter()
        .find(|chat| chat.agent.as_deref() == Some("ben"));
    let meta = stage
        .home
        .machine
        .home()
        .join("chats")
        .join(chat.unwrap().id)
        .join("meta.json");
    let mut written: Value = serde_json::from_str(&std::fs::read_to_string(&meta).unwrap()).unwrap();
    let next = written.pointer_mut("/schedules/0/next").expect("when it is sent next");
    *next = json!(next.as_i64().unwrap() - 70);
    std::fs::write(&meta, written.to_string()).unwrap();
    app.link.say(&ToKeeper::Schedules {});
    app.listen(Duration::from_secs(1));
    assert_eq!(stage.asked("?"), 0, "the app sends what is due");
    assert!(!stage.home.machine.home().join("keeper.json").exists());
}

#[test]
fn chats_of_a_room_end_with_the_app() {
    let stage = stage(&TWO);
    // it ends neither by itself nor when it is asked to
    stage.says("ann", vec![runs("trap '' TERM HUP INT; echo $$ > pid; sleep 300")]);
    let mut app = stage.alone();
    app.say("เริ่ม", &["ann"]);
    stage.home.until("it runs", |_| !stage.read("pid").is_empty());
    let locks = stage.home.machine.home().join("locks");
    let free = || {
        let files = std::fs::read_dir(&locks).unwrap();
        files
            .map(|file| file.unwrap().path())
            .all(|file| FileLock::try_exclusive(&file).unwrap().is_some())
    };
    assert!(!free());
    app.link.leave();
    within(Duration::from_secs(4), "every chat of the room has ended", free);
    let last = stage.board().pop().unwrap();
    assert_eq!((last.from.as_deref(), last.end), (Some("ann"), Some(LineEnd::Stopped)));
    // somebody else may run the rooms now, and nothing goes on by itself
    let mut app = stage.app();
    app.listen(Duration::from_millis(500));
    assert_eq!(stage.asked("ann"), 1);
    app.goes_on();
    app.until_lines(1);
}

#[test]
fn the_app_and_the_keeper_do_not_both_write_a_board() {
    let stage = stage(&TWO);
    let mut alone = stage.alone();
    alone.say("หนึ่ง", &["ann"]);
    alone.until_lines(2);
    let mut kept = stage.app();
    kept.say("สอง", &["ann"]);
    kept.until("refused", |app| app.refused().len() == 1);
    assert!(kept.refused()[0].contains("Another Waja"), "{:?}", kept.refused());
    assert_eq!(stage.board().len(), 2);
    alone.link.leave();
    stage.home.until("the other one is gone", |_| {
        FileLock::try_exclusive(&stage.home.machine.home().join("rooms/.lock"))
            .unwrap()
            .is_some()
    });
    kept.say("สาม", &["ann"]);
    kept.until_lines(2);
}
