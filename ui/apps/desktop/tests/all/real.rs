//! The built `waja`, with a home of its own and a model on this machine.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use rune::{Env, Key, KeyEvent, Mods, Runtime, Tx};
use serde_json::{Value, json};
use waja_app::chat::{Chat, From, Item, Sent, Slot, Work};
use waja_app::port::{
    AgentOrder, Call, Incoming, Link, Open, Port, RoomEdit, RoomNews, RoomsIn, ScheduleOrder, Secret, Tie, Tied,
};
use waja_app::shell::{Action, Effect, Event, Page, Settings, Shell, Step};
use waja_app::views::window::{self, Host};
use waja_app::{Screen, words};
use waja_desktop::desk::Desk;
use waja_desktop::keeper::Keeper;
use waja_desktop::path::children;
use waja_desktop::process::{Processes, check};
use waja_protocol::keeper::{Rights, ToKeeper};
use waja_protocol::{
    AgentSave, AgentSettings, Allow, FromWaja, KeyState, LineEnd, Query, Reason, RoomSave, StepState, ToWaja,
    decode_query,
};

use crate::keeper::System;
use crate::{Folder, Heard, LIMIT, ear, until, waja};

/// A user's machine: `HOME` is the folder, where `work` is a project.
struct Machine {
    folder: Folder,
    waja: Processes,
    env: Vec<(String, String)>,
}

impl Machine {
    fn new() -> Machine {
        Machine::with(|_| None)
    }

    /// With more of the environment, as the app hands it on.
    fn with(more: impl Fn(&str) -> Option<String>) -> Machine {
        let folder = Folder::new();
        let path = |name: &str| folder.file(name).display().to_string();
        std::fs::create_dir(folder.file("work")).unwrap();
        std::fs::write(folder.file("work/AGENTS.md"), "Be brief.\n").unwrap();
        let env = [
            ("HOME", folder.0.display().to_string()),
            ("WAJA_HOME", path("home")),
            ("SHELL", "/bin/sh".to_string()),
        ];
        let of = |name: &str| {
            let known = env.iter().find(|(known, _)| *known == name);
            known.map(|(_, value)| value.clone()).or_else(|| more(name))
        };
        let mut all = children(of);
        all.push(("PATH".into(), "/usr/bin:/bin".into()));
        let waja = Processes::new(waja(), all.clone());
        Machine { folder, waja, env: all }
    }

    fn work(&self) -> String {
        self.folder.file("work").display().to_string()
    }

    fn run(&self, call: Call) -> Result<String, String> {
        self.waja.run(&call, &self.work(), LIMIT)
    }

    fn query(&self, what: &str) -> Query {
        let line = self.run(Call::Query { what: what.into() });
        let line = line.unwrap_or_else(|e| panic!("query {what}: {e}"));
        decode_query(&line).unwrap_or_else(|e| panic!("query {what}: {e}"))
    }

    /// Chooses `ollama`, which needs no key, at this address.
    fn choose(&self, url: &str) {
        let provider = Call::Provider {
            name: "ollama".into(),
            url: url.into(),
        };
        self.run(provider).expect("choose the provider");
        self.run(Call::Model { id: "m1".into() }).expect("choose the model");
    }

    fn open(&self, chat: Option<&str>, every: bool) -> (Box<dyn Link>, Heard) {
        self.open_with(Open {
            agent: None,
            rooms: false,
            chat: chat.map(str::to_string),
            cwd: self.work(),
            every,
            permissions: waja_protocol::Permissions {
                mode: waja_protocol::PermissionMode::Manual,
                ..Default::default()
            },
        })
    }

    /// With Full access, so that nothing but the agent keeps a call from running.
    fn open_freely(&self, chat: Option<&str>, agent: Option<&str>) -> (Box<dyn Link>, Heard) {
        self.open_with(Open {
            agent: agent.map(str::to_string),
            rooms: false,
            chat: chat.map(str::to_string),
            cwd: self.work(),
            every: false,
            permissions: waja_protocol::Permissions {
                mode: waja_protocol::PermissionMode::Bypass,
                allow_all_commands: true,
                ..Default::default()
            },
        })
    }

    fn open_with(&self, open: Open) -> (Box<dyn Link>, Heard) {
        let (sink, heard) = ear();
        (self.waja.open(open, sink).expect("waja starts"), heard)
    }
}

/// A stream of a chat model: one delta and the end.
fn stream(delta: Value, reason: &str) -> String {
    let event = |delta: Value, reason: Value| {
        let event = json!({"choices": [{"index": 0, "delta": delta, "finish_reason": reason}]});
        format!("data: {event}\n\n")
    };
    event(delta, Value::Null) + &event(json!({}), reason.into()) + "data: [DONE]\n\n"
}

/// A model on this machine that gives these replies, one for each request, and then is gone. Gives
/// its address.
fn model(replies: Vec<String>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("listen on this machine");
    let url = format!("http://{}/v1", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for reply in replies {
            let Ok((mut stream, _)) = listener.accept() else { return };
            let mut head = Vec::new();
            let mut byte = [0; 1];
            while !head.ends_with(b"\r\n\r\n") && stream.read(&mut byte).is_ok_and(|n| n == 1) {
                head.push(byte[0]);
            }
            let head = String::from_utf8_lossy(&head).to_lowercase();
            let length = head.lines().find_map(|line| line.strip_prefix("content-length:"));
            let length = length.and_then(|n| n.trim().parse().ok()).unwrap_or(0);
            let _ = stream.read_exact(&mut vec![0; length]);
            let answer = format!(
                "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{reply}",
                reply.len()
            );
            let _ = stream.write_all(answer.as_bytes());
        }
    });
    url
}

fn session(heard: &Heard) -> String {
    match heard.message() {
        FromWaja::Session { id, protocol: 2, .. } => id,
        other => panic!("the first line is the session, not {other:?}"),
    }
}

#[test]
fn a_turn_with_the_real_waja() {
    assert_eq!(check(&waja(), LIMIT), Ok(()));
    let machine = Machine::new();
    let call = json!({"tool_calls": [{"index": 0, "id": "c1", "type": "function",
        "function": {"name": "terminal", "arguments": json!({"command": "touch made"}).to_string()}}]});
    machine.choose(&model(vec![
        stream(call, "tool_calls"),
        stream(json!({"role": "assistant", "content": "เรียบร้อยครับ"}), "stop"),
    ]));
    let made = Path::new(&machine.work()).join("made");

    let (link, heard) = machine.open(None, false);
    let id = session(&heard);
    link.send(&ToWaja::Message {
        compose: Default::default(),
        id: 1_000_000,
        text: "สร้างไฟล์ made".into(),
        hints: vec![],
    });
    let ask = loop {
        match heard.message() {
            FromWaja::Ask(ask) => break ask,
            FromWaja::Error { text } => panic!("the turn failed: {text}"),
            _ => {}
        }
    };
    assert_eq!((ask.tool.as_str(), ask.reason), ("terminal", Reason::Change));
    assert_eq!(ask.args["command"], "touch made");
    assert_eq!(ask.cwd, machine.work());
    assert!(!made.exists(), "nothing ran before the answer");
    link.send(&ToWaja::Answer {
        id: ask.id,
        allow: Allow::Once,
    });
    let mut rest = vec![heard.message()];
    while !matches!(rest.last(), Some(FromWaja::Done {} | FromWaja::Error { .. })) {
        rest.push(heard.message());
    }
    let asked = FromWaja::Asked {
        id: ask.id,
        allow: Allow::Once,
    };
    assert_eq!(rest[0], asked);
    assert!(made.exists(), "{rest:?}");
    let ok = |line: &FromWaja| matches!(line, FromWaja::Step(step) if step.state == StepState::Ok);
    assert!(rest.iter().any(ok), "{rest:?}");
    let text = "เรียบร้อยครับ".to_string();
    assert!(rest.contains(&FromWaja::Assistant { text }), "{rest:?}");
    assert_eq!(rest.last(), Some(&FromWaja::Done {}));

    // the chat is held: a second program for it ends, and says why
    let (_second, refused) = machine.open(Some(&id), true);
    let (said, why) = refused.end();
    assert_eq!(said, []);
    let why = why.expect("a reason");
    assert!(why.contains(&id) && why.contains("open in another session"), "{why}");

    link.close();
    assert_eq!(heard.end(), (vec![], None));
    let (again, heard) = machine.open(Some(&id), true);
    assert_eq!(session(&heard), id, "and then it opens");
    again.close();
    assert_eq!(heard.end(), (vec![], None));
}

#[test]
fn the_real_waja_takes_every_call() {
    const KEY: &str = "sk-test-0123456789";
    let machine = Machine::new();
    assert!(matches!(machine.query("setup"), Query::Setup(setup) if !setup.ready));
    machine.choose("http://127.0.0.1:1/v1");
    let Query::Setup(setup) = machine.query("setup") else {
        panic!("the setup")
    };
    assert_eq!((setup.provider.as_str(), setup.model.as_str()), ("ollama", "m1"));
    assert_eq!((setup.url.as_str(), setup.ready), ("http://127.0.0.1:1/v1", true));
    assert!(matches!(machine.query("providers"), Query::Providers(all) if !all.is_empty()));

    let key = Call::Key {
        provider: "anthropic".into(),
        key: Secret::new(KEY.into()),
    };
    assert_eq!(machine.run(key).as_deref().map(decode_query), Ok(Ok(Query::Ok {})));
    let Query::Providers(all) = machine.query("providers") else {
        panic!("the providers")
    };
    let anthropic = all.iter().find(|provider| provider.name == "anthropic").unwrap();
    assert_eq!(anthropic.key, KeyState::Set);

    let trusted = |trust: Option<bool>| matches!(machine.query("folder"), Query::Folder(all) if all[0].trust == trust);
    assert!(trusted(None));
    for on in [true, false] {
        let folder = machine.work();
        machine.run(Call::Trust { folder, on }).expect("decide on the folder");
        assert!(trusted(Some(on)));
    }

    let (link, heard) = machine.open(None, false);
    let id = session(&heard);
    link.close();
    heard.end();
    let rename = Call::Rename {
        chat: id.clone(),
        title: "งานของวันนี้".into(),
    };
    machine.run(rename).expect("rename the chat");
    assert!(matches!(machine.query("chats"), Query::Chats(all) if all.len() == 1 && all[0].title == "งานของวันนี้"));
    assert!(matches!(machine.query(&format!("chat {id}")), Query::Chat(chat) if chat.id == id));
    let change = Call::Move { chat: id.clone() };
    let dest = machine.folder.file("โปรเจกต์ ใหม่");
    let path = dest.to_str().unwrap();
    assert!(
        machine.waja.run(&change, path, LIMIT).is_err(),
        "never fall back to HOME"
    );
    std::fs::create_dir(&dest).unwrap();
    let canonical = dest.canonicalize().unwrap();
    let (running, heard) = machine.open(Some(&id), false);
    assert_eq!(session(&heard), id);
    assert!(machine.waja.run(&change, path, LIMIT).is_err(), "locked by its process");
    running.close();
    heard.end();
    machine.waja.run(&change, path, LIMIT).expect("move saved chat");
    let expected = canonical.to_str().unwrap();
    assert!(matches!(machine.query("chats"), Query::Chats(all) if all[0].cwd == expected));
    assert!(
        matches!(machine.query(&format!("chat {id}")), Query::Chat(chat) if chat.cwd == expected && chat.title == "งานของวันนี้")
    );
    machine.run(Call::Delete { chat: id.clone() }).expect("delete the chat");
    assert_eq!(machine.query("chats"), Query::Chats(vec![]));
    let error = machine.run(Call::Delete { chat: id.clone() }).expect_err("it is gone");
    assert_eq!(error, format!("No chat with the id '{id}'"));
}

/// Says this in the chat, and gives all that comes until the turn has ended.
fn says(link: &dyn Link, heard: &Heard, text: &str) -> Vec<FromWaja> {
    link.send(&ToWaja::Message {
        compose: Default::default(),
        id: 1_000_000,
        text: text.into(),
        hints: vec![],
    });
    let mut all = vec![];
    while !matches!(all.last(), Some(FromWaja::Done {} | FromWaja::Error { .. })) {
        all.push(heard.message());
    }
    all
}

/// The agent is made with the form of the app, and the model tries every way to change something.
#[test]
fn an_agent_made_in_the_app_is_held_to_its_rights() {
    let machine = Machine::new();
    let patch = "*** Begin Patch\n*** Add File: patched\n+x\n*** End Patch";
    let ways = [
        ("write", json!({"path": "written", "content": "x"})),
        ("patch", json!({"patch": patch})),
        ("terminal", json!({"command": "touch touched"})),
        (
            "execute",
            json!({"steps": [{"as": "a", "tool": "write", "args": {"path": "executed", "content": "x"}}]}),
        ),
    ];
    let files = ["written", "patched", "touched", "executed"].map(|name| Path::new(&machine.work()).join(name));
    let calls = ways.iter().enumerate().map(|(index, (name, args))| {
        json!({"index": index, "id": format!("c{index}"), "type": "function",
            "function": {"name": name, "arguments": args.to_string()}})
    });
    let calls = stream(json!({"tool_calls": calls.collect::<Vec<_>>()}), "tool_calls");
    let finished = stream(json!({"role": "assistant", "content": "finished"}), "stop");
    machine.choose(&model(vec![calls.clone(), finished.clone(), calls, finished]));
    let steps = |said: &[FromWaja]| -> Vec<(StepState, String)> {
        let ended = said.iter().filter_map(|line| match line {
            FromWaja::Step(step) if step.state != StepState::Running => Some(step),
            _ => None,
        });
        ended
            .map(|step| (step.state, step.output.clone().unwrap_or_default()))
            .collect()
    };

    // Waja itself does all of it, so it is the agent that keeps it from being done
    let (link, heard) = machine.open_freely(None, None);
    session(&heard);
    let said = says(&*link, &heard, "ทำไฟล์");
    for file in &files {
        std::fs::remove_file(file).unwrap_or_else(|e| panic!("{}: {e}: {said:?}", file.display()));
    }
    link.close();
    heard.end();

    let settings = json!({"v": 1, "name": "เลขายอดขาย", "job": "สรุปยอด", "files": "read"});
    let form = AgentSave {
        settings: AgentSettings::checked(&settings).unwrap(),
        instructions: "ตอบสั้น ๆ".into(),
        hash: None,
    };
    let saved = machine.run(Call::SaveAgent { id: None, save: form });
    let Ok(Query::Agent(agent)) = decode_query(&saved.expect("save the agent")) else {
        panic!("the answer is the agent")
    };
    let agent = agent.item.id;
    let (link, heard) = machine.open_freely(None, Some(&agent));
    let chat = session(&heard);
    let said = says(&*link, &heard, "ทำไฟล์");
    let steps = steps(&said);
    assert_eq!(steps.len(), ways.len(), "{said:?}");
    for (state, output) in steps {
        assert_eq!(state, StepState::Failed, "{output}");
        assert!(output.contains("Unknown tool"), "{output}");
    }
    assert!(!files.iter().any(|file| file.exists()), "{said:?}");
    assert_eq!(said.last(), Some(&FromWaja::Done {}));
    link.close();
    heard.end();

    // without its agent the chat goes on with nobody: Waja may do more
    let delete = Call::Agent {
        id: agent.clone(),
        what: AgentOrder::Delete,
    };
    machine.run(delete).expect("delete the agent");
    let (link, heard) = machine.open_freely(Some(&chat), None);
    assert_eq!(session(&heard), chat, "it can still be read");
    let said = says(&*link, &heard, "ไปต่อ");
    let gone = format!("The agent {agent} of this chat is gone");
    assert!(
        matches!(said.last(), Some(FromWaja::Error { text }) if text.contains(&gone)),
        "{said:?}"
    );
    link.close();
    heard.end();
}

/// The model wants this command to run.
fn runs(command: &str) -> String {
    let call = json!({"tool_calls": [{"index": 0, "id": "c1", "type": "function",
        "function": {"name": "terminal", "arguments": json!({"command": command}).to_string()}}]});
    stream(call, "tool_calls")
}

/// The app was started from Finder, so it has no `LANG`.
#[test]
fn a_thai_name_of_a_file_is_not_lost() {
    let machine = Machine::new();
    let says = stream(json!({"role": "assistant", "content": "ok"}), "stop");
    machine.choose(&model(vec![runs("ls"), says]));
    std::fs::write(Path::new(&machine.work()).join("ยอดขาย.csv"), "1").unwrap();
    let (link, heard) = machine.open(None, false);
    session(&heard);
    link.send(&ToWaja::Message {
        compose: Default::default(),
        id: 1_000_000,
        text: "มีไฟล์อะไรบ้าง".into(),
        hints: vec![],
    });
    let mut printed = String::new();
    loop {
        match heard.message() {
            FromWaja::Step(step) => printed += &step.output.unwrap_or_default(),
            FromWaja::Done {} => break,
            other @ (FromWaja::Ask(_) | FromWaja::Error { .. }) => panic!("{other:?}"),
            _ => {}
        }
    }
    assert!(printed.contains("ยอดขาย.csv"), "{printed}");
    link.close();
    heard.end();
}

#[test]
fn auto_asks_about_a_secret_and_goes_on_when_the_user_refuses() {
    let machine = Machine::new();
    std::fs::write(machine.folder.file("work/.env"), "TEST=private_marker").unwrap();
    std::fs::write(machine.folder.file("work/report.txt"), "public_marker").unwrap();
    machine.choose(&model(vec![
        runs("cat .env"),
        runs("cat report.txt"),
        stream(json!({"role":"assistant","content":"finished"}), "stop"),
    ]));
    let mut app = App::new(&machine);
    app.on(Event::Started);
    app.until("the setup is told", |app| app.shell.setup().is_some());
    assert_eq!(
        app.shell.settings().permissions.mode,
        waja_protocol::PermissionMode::Auto
    );
    app.send("Check the report.");
    app.until("the question about the secret", |app| !app.chat().asks.is_empty());
    let (slot, ask) = (app.chat().slot, app.chat().asks[0].id);
    app.act(Action::Answer {
        slot,
        ask,
        allow: Allow::No,
    });
    app.until("a final answer without another question", |app| {
        let chat = app.chat();
        assert!(chat.asks.iter().all(|asked| asked.id == ask));
        !chat.works() && matches!(chat.items.last(), Some(Item::Assistant { text, whole: true }) if text == "finished")
    });
    let steps: Vec<_> = app
        .chat()
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Step { state, output, .. } => Some((state, output)),
            _ => None,
        })
        .collect();
    assert_eq!(steps.len(), 2);
    assert_eq!(steps[0].0, &StepState::Blocked);
    assert!(!steps[0].1.contains("private_marker"));
    assert_eq!(steps[1].0, &StepState::Ok);
    assert!(steps[1].1.contains("public_marker"));
}

/// The user quits while a command runs, starts the app again and goes on.
#[test]
fn work_that_was_broken_off_goes_on_after_a_start() {
    let machine = Machine::new();
    let says = stream(json!({"role": "assistant", "content": "finished"}), "stop");
    machine.choose(&model(vec![runs("touch began; sleep 60"), says]));
    let began = Path::new(&machine.work()).join("began");
    let mut app = App::new(&machine);
    app.on(Event::Started);
    app.until("the setup is told", |app| app.shell.setup().is_some());
    app.act(Action::SetPermission(waja_protocol::PermissionMode::Manual));
    app.send("take your time");
    app.until("the question", |app| !app.chat().asks.is_empty());
    let (slot, ask) = (app.chat().slot, app.chat().asks[0].id);
    app.act(Action::Answer {
        slot,
        ask,
        allow: Allow::Once,
    });
    app.until("the command runs", |_| began.exists());
    let id = app.chat().id.clone().expect("it has an id");
    app.act(Action::AskQuit);
    app.act(Action::Quit);
    app.until("the app ends", |app| app.quits);
    drop(app);

    let mut app = App::new(&machine);
    app.on(Event::Started);
    app.until("the chat is listed", |app| {
        app.shell.list().iter().any(|item| item.id == id)
    });
    app.act(Action::Pick { chat: id });
    app.until("what was said is there", |app| !app.chat().items.is_empty());
    assert!(app.chat().broken, "{:#?}", app.chat().items);
    let slot = app.chat().slot;
    app.act(Action::GoOn { slot });
    let said = |item: &Item| matches!(item, Item::Assistant { text, whole: true } if text == "finished");
    app.until("it has gone on", |app| {
        app.chat().items.iter().any(said) && !app.chat().works()
    });
    assert!(!app.chat().broken);
}

/// The rules of the app over the built program, without a screen.
struct App<'a> {
    machine: &'a Machine,
    shell: Shell,
    links: BTreeMap<Slot, Box<dyn Link>>,
    sends: mpsc::Sender<Event>,
    events: mpsc::Receiver<Event>,
    start: Instant,
    copied: Option<String>,
    quits: bool,
    /// What the user was asked before that: how many chats work, and whether something was left open.
    asked: Option<(usize, bool)>,
}

impl App<'_> {
    fn new(machine: &Machine) -> App<'_> {
        let (sends, events) = mpsc::channel();
        let settings = Settings {
            language: waja_app::language::Language::Thai,
            folder: machine.work(),
            compact_at: None,
            efforts: Default::default(),
            background: Default::default(),
            every: false,
            allow_all_full_access: false,
            knows_apps: false,
            permissions: Default::default(),
            made: true,
        };
        App {
            machine,
            shell: Shell::new(settings, waja().display().to_string()),
            links: BTreeMap::new(),
            sends,
            events,
            start: Instant::now(),
            copied: None,
            quits: false,
            asked: None,
        }
    }

    fn on(&mut self, event: Event) {
        for effect in self.shell.on(event, self.start.elapsed().as_secs_f64()) {
            let sends = self.sends.clone();
            match effect {
                Effect::Open { slot, open } => {
                    let sends = Mutex::new(sends);
                    let sink = move |what| {
                        let _ = sends.lock().unwrap().send(Event::Incoming { slot, what });
                    };
                    match self.machine.waja.open(open, Arc::new(sink)) {
                        Ok(link) => drop(self.links.insert(slot, link)),
                        Err(error) => {
                            let what = Incoming::Gone { said: Some(error) };
                            self.sends.send(Event::Incoming { slot, what }).unwrap();
                        }
                    }
                }
                Effect::Send { slot, message } => self.links[&slot].send(&message),
                Effect::Close { slot } => self.links[&slot].close(),
                Effect::Call { call, what, cwd } => {
                    let done = move |result| {
                        let _ = sends.send(Event::Called { call, result });
                    };
                    self.machine.waja.call(what, &cwd, Box::new(done));
                }
                Effect::Copy(text) => self.copied = Some(text),
                Effect::Quit => self.quits = true,
                Effect::AskQuit { working, open, .. } => self.asked = Some((working, open)),
                _ => {}
            }
        }
    }

    fn act(&mut self, action: Action) {
        self.on(Event::User(action));
    }

    fn send(&mut self, text: &str) {
        let (slot, text) = (self.shell.shown(), text.to_string());
        self.act(Action::Type { slot, text });
        self.act(Action::Send { from: From::Window });
    }

    fn chat(&self) -> &Chat {
        let slot = self.shell.shown().expect("a chat is shown");
        self.shell.chat(slot).expect("it is there")
    }

    /// Takes in what comes until `done`.
    fn until(&mut self, what: &str, done: impl Fn(&App) -> bool) {
        let start = Instant::now();
        while !done(self) {
            assert!(start.elapsed() < LIMIT, "within {LIMIT:?}: {what}: {:#?}", self.shell);
            if let Ok(event) = self.events.recv_timeout(Duration::from_millis(50)) {
                self.on(event);
            }
        }
    }
}

#[test]
fn sidebar_move_keeps_history_and_runs_the_next_turn_in_the_new_project() {
    let machine = Machine::new();
    let destination = machine.folder.file("งาน ใหม่");
    std::fs::create_dir(&destination).unwrap();
    std::fs::write(destination.join("marker.txt"), "second-project").unwrap();
    let folder = destination.canonicalize().unwrap().display().to_string();
    let answer = |text: &str| stream(json!({"role":"assistant","content":text}), "stop");
    machine.choose(&model(vec![answer("first"), runs("cat marker.txt"), answer("second")]));
    let mut app = App::new(&machine);
    app.on(Event::Started);
    app.until("ready", |app| app.shell.setup().is_some());
    app.send("hello");
    app.until("first saved turn", |app| {
        !app.chat().works() && app.shell.list().len() == 1
    });
    let chat = app.chat().id.clone().unwrap();
    app.act(Action::Move {
        chat: chat.clone(),
        folder: folder.clone(),
    });
    app.until("new working folder", |app| {
        assert_eq!(app.shell.list_note(), None);
        app.chat().cwd == folder
    });
    app.send("Read marker.txt");
    app.until("second turn", |app| !app.chat().works());
    assert_eq!(app.chat().id.as_ref(), Some(&chat));
    assert!(
        app.chat()
            .items
            .iter()
            .any(|item| matches!(item,Item::Assistant{text,..} if text == "first"))
    );
    assert!(
        app.chat()
            .items
            .iter()
            .any(|item| matches!(item,Item::Step{output,..} if output.contains("second-project")))
    );
    assert!(
        matches!(machine.query(&format!("chat {chat}")), Query::Chat(saved) if saved.cwd == folder && saved.items.len() >= 5)
    );
}

/// The model wants a command to run on in the background.
fn leaves_running(command: &str) -> String {
    let arguments = json!({ "command": command, "background": true }).to_string();
    let call = json!({"tool_calls": [{"index": 0, "id": "c1", "type": "function",
        "function": {"name": "terminal", "arguments": arguments}}]});
    stream(call, "tool_calls")
}

#[test]
fn the_rules_of_the_app_hold_with_the_real_waja() {
    let machine = Machine::new();
    let says = |text: &str| stream(json!({"role": "assistant", "content": text}), "stop");
    machine.choose(&model(vec![
        says("one"),
        says("two"),
        leaves_running("sleep 60"),
        says("three"),
        says("four"),
    ]));
    let mut app = App::new(&machine);
    app.on(Event::Started);
    app.until("the setup is told", |app| {
        app.shell.setup().is_some_and(|setup| setup.ready)
    });
    app.act(Action::SetPermission(waja_protocol::PermissionMode::Manual));
    let rests = |app: &App| !app.chat().works() && app.chat().work == Work::Idle;
    let said = |app: &App, wanted: &str| {
        let is = |item: &Item| matches!(item, Item::Assistant { text, whole: true } if text == wanted);
        app.chat().items.iter().any(is)
    };
    let set_model = || Action::SetModel { id: "m1".into() };

    app.send("first");
    app.until("the first turn", |app| said(app, "one") && rests(app));
    let id = app.chat().id.clone().expect("it has an id");
    app.until("the chat is listed", |app| {
        app.shell.list().iter().any(|item| item.id == id)
    });
    assert!(app.shell.unlisted().is_empty());

    // nothing runs in its terminals, so its program goes for the new settings
    app.act(set_model());
    app.until("the model is set", |app| app.chat().has_old_settings());
    app.until("the program goes", |app| !app.chat().has_old_settings());
    app.send("second");
    app.until("the second turn", |app| said(app, "two") && rests(app));
    assert_eq!(app.chat().id.as_ref(), Some(&id), "it is the same chat");

    // something runs there, so it stays until the user says so
    app.send("third");
    app.until("the question", |app| !app.chat().asks.is_empty());
    let (slot, ask) = (app.chat().slot, app.chat().asks[0].id);
    app.act(Action::Answer {
        slot,
        ask,
        allow: Allow::Once,
    });
    app.until("the third turn", |app| said(app, "three") && rests(app));
    app.act(Action::AskQuit);
    app.until("what runs is told before it ends", |app| app.asked == Some((0, true)));
    assert!(!app.quits && app.copied.is_none());
    app.act(set_model());
    app.until("the model is set", |app| app.chat().has_old_settings());
    app.send("fourth"); // waits for the answer what runs
    app.until("the fourth turn", |app| said(app, "four") && rests(app));
    assert!(app.chat().has_old_settings());
    app.act(Action::Renew { slot });
    app.until("the program goes", |app| !app.chat().has_old_settings());

    // the list is what the program has kept
    let Query::Chat(kept) = machine.query(&format!("chat {id}")) else {
        panic!("the chat")
    };
    let read = app.chat().items.iter().filter_map(|item| match item {
        Item::User {
            text,
            state: Sent::Read,
            ..
        } => Some(text.as_str()),
        _ => None,
    });
    let kept = kept.items.iter().filter_map(|item| match item {
        waja_protocol::Item::User { text } => Some(text.as_str()),
        _ => None,
    });
    assert!(read.eq(kept));
    app.act(Action::ToTerminal { slot });
    let line = app.copied.expect("a line for the terminal");
    assert!(line.ends_with(&format!("resume {id}")), "{line}");
}

// ---- the first use ----

/// What a provider on this machine was asked: the first line, and whether the key was the right one.
type Requests = Arc<Mutex<Vec<(String, bool)>>>;

/// A provider on this machine that tells two models and says one thing, to who has the key.
fn provider(key: &'static str) -> (String, Requests) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("listen on this machine");
    let url = format!("http://{}/v1", listener.local_addr().unwrap());
    let requests = Requests::default();
    let heard = requests.clone();
    std::thread::spawn(move || {
        while let Ok((mut asks, _)) = listener.accept() {
            let mut head = Vec::new();
            let mut byte = [0; 1];
            while !head.ends_with(b"\r\n\r\n") && asks.read(&mut byte).is_ok_and(|n| n == 1) {
                head.push(byte[0]);
            }
            let head = String::from_utf8_lossy(&head).into_owned();
            let length = head.lines().find_map(|line| {
                let (name, value) = line.split_once(':')?;
                name.eq_ignore_ascii_case("content-length")
                    .then(|| value.trim().parse().ok())?
            });
            let _ = asks.read_exact(&mut vec![0; length.unwrap_or(0)]);
            let first = head.lines().next().unwrap_or_default().to_string();
            let is_right = head.contains(&format!("Bearer {key}\r\n"));
            let (status, kind, body) = if !is_right {
                // some repeat what they were given
                let given = head
                    .lines()
                    .find(|line| line.to_lowercase().starts_with("authorization"));
                let body = json!({"error": {"message": format!("bad key: {given:?}")}});
                ("401 Unauthorized", "application/json", body.to_string())
            } else if first.starts_with("GET /v1/models ") {
                let body = json!({"data": [{"id": "m-one"}, {"id": "m-two"}]});
                ("200 OK", "application/json", body.to_string())
            } else {
                let says = json!({"role": "assistant", "content": "พร้อมแล้ว"});
                ("200 OK", "text/event-stream", stream(says, "stop"))
            };
            heard.lock().unwrap().push((first, is_right));
            let answer = format!(
                "HTTP/1.1 {status}\r\ncontent-type: {kind}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = asks.write_all(answer.as_bytes());
        }
    });
    (url, requests)
}

/// The desk of the app behind its window, without a screen.
struct Behind(Desk, Instant);

impl Host for Behind {
    fn on(&mut self, shell: &mut Shell, event: Event, _: &mut Tx) {
        self.0.on(shell, event, self.1.elapsed().as_secs_f64());
    }
}

/// The whole app but for the screen: the window as it is drawn, the desk and the built `waja`.
struct Whole {
    rt: Runtime<Screen>,
    events: mpsc::Receiver<Event>,
}

impl Whole {
    fn new(machine: &Machine) -> Whole {
        let home = machine.folder.0.display().to_string();
        let settings = Settings {
            language: waja_app::language::Language::Thai,
            folder: format!("{home}/Waja"),
            compact_at: None,
            efforts: Default::default(),
            background: Default::default(),
            every: false,
            allow_all_full_access: false,
            knows_apps: false,
            permissions: Default::default(),
            made: false,
        };
        let (sends, events) = mpsc::channel();
        let sends = Mutex::new(sends);
        let post = Arc::new(move |event| drop(sends.lock().unwrap().send(event)));
        let mut shell = Shell::new(settings, waja().display().to_string());
        let mut desk = Desk::new(post, home.clone());
        desk.begin(Arc::new(machine.waja.clone()), &mut shell, 0.0);
        let host = Box::new(Behind(desk, Instant::now()));
        let rt = window::spec()
            .with_state(Screen::new(shell, home, Some(host)))
            .headless_runtime((1140.0, 780.0), Env::new(false, 2.0));
        Whole { rt, events }
    }

    /// Takes in what comes until `done`, and lets everything come to rest.
    fn until(&mut self, what: &str, done: impl Fn(&Screen) -> bool) {
        let start = Instant::now();
        while !done(&self.rt.state) {
            assert!(
                start.elapsed() < LIMIT,
                "within {LIMIT:?}: {what}: {:#?}",
                self.rt.state
            );
            if let Ok(event) = self.events.recv_timeout(Duration::from_millis(50)) {
                self.rt.update(|s, tx| s.on(event, tx));
            }
            self.rt.frame(1.0 / 60.0);
        }
        self.settle();
    }

    fn settle(&mut self) {
        for _ in 0..90 {
            self.rt.frame(1.0 / 60.0);
        }
    }

    fn press(&mut self, role: &str, name: &str) {
        let found = self.rt.find_by_role(role, name);
        let [x, y, w, h] = found.unwrap_or_else(|e| panic!("{e}")).visible;
        assert!(w > 0.0 && h > 0.0, "{name} is not seen");
        let (x, y) = (x + w / 2.0, y + h / 2.0);
        self.rt.pointer_move(x, y);
        self.rt.pointer_down(x, y);
        self.rt.pointer_up(x, y);
        self.settle();
    }

    fn key(&mut self, key: Key) {
        let mods = Mods::default();
        self.rt.key(KeyEvent { key, mods });
        self.settle();
    }

    fn types(&mut self, field: &str, text: &str) {
        self.rt.click(field);
        self.settle();
        self.key(Key::Text(text.into()));
    }

    fn says(&self, text: &str) -> bool {
        self.rt
            .elements()
            .iter()
            .any(|e| e.text.as_ref().is_some_and(|all| all.contains(text)))
    }

    /// All that can be read of the app from outside.
    fn seen(&self) -> String {
        format!(
            "{:?} {} {:?}",
            self.rt.elements(),
            self.rt.accessibility_json(),
            self.rt.state
        )
    }
}

/// As a new user goes through it, with a key that is wrong at first.
#[test]
fn the_first_use_with_the_real_waja() {
    const WRONG: &str = "sk-wrong-tiger-0123456789";
    const RIGHT: &str = "sk-right-lily-9876543210";
    let machine = Machine::new();
    let (url, requests) = provider(RIGHT);
    let folder = machine.folder.file("Waja");
    let kept = machine.folder.file("home/.env");
    let mut app = Whole::new(&machine);

    app.until("the providers are told", |s| !s.shell.providers().is_empty());
    assert_eq!(
        (app.rt.state.shell.page(), app.rt.state.shell.missing()),
        (Page::Setup, Some(Step::Provider))
    );
    app.types("search", "custom");
    app.press("option", "Custom provider");
    app.types("address", &url);
    app.press("button", &words::use_provider("Custom provider"));
    app.until("the provider is set", |s| s.shell.missing() == Some(Step::Key));
    assert!(app.says(&url), "the address that waja gives");
    assert!(requests.lock().unwrap().is_empty(), "nobody is asked without a key");

    app.types("key", WRONG);
    assert!(!app.seen().contains("tiger"));
    app.press("button", words::SAVE_KEY);
    app.until("the key is tried", |s| s.shell.no_models().is_some());
    let why = app.rt.state.shell.no_models().unwrap().to_string();
    assert!(why.contains("401") && !why.contains("tiger"), "{why}");
    assert!(app.says("401"), "it is told");
    assert!(std::fs::read_to_string(&kept).unwrap().contains(WRONG), "waja has it");

    app.press("button", words::CHANGE_KEY);
    app.types("key", RIGHT);
    app.key(Key::Enter);
    app.until("the models are told", |s| !s.shell.models().is_empty());
    let env = std::fs::read_to_string(&kept).unwrap();
    assert!(env.contains(RIGHT) && !env.contains(WRONG), "only the last one is kept");
    assert!(!app.seen().contains("tiger") && !app.seen().contains("lily"));
    assert!(app.says(&words::models_told(2)));
    app.press("option", "m-two");
    app.until("the model is set", |s| s.shell.missing() == Some(Step::Folder));

    assert!(app.says("~/Waja") && !folder.exists(), "nothing is made before");
    app.press("button", words::USE_FOLDER);
    app.until("they can begin", |s| s.shell.page() == Page::Chat);
    assert!(folder.is_dir());
    app.key(Key::Text("สวัสดี".into()));
    app.key(Key::Enter);
    app.until("the answer", |s| {
        let chat = s.shell.shown().and_then(|slot| s.shell.chat(slot));
        chat.is_some_and(|chat| !chat.works() && chat.items.len() == 2)
    });
    assert!(app.says("พร้อมแล้ว"), "{:#?}", app.rt.state.shell.chats());
    let chat = &app.rt.state.shell.chats()[0];
    assert_eq!(chat.cwd, folder.display().to_string());
    assert!(!app.seen().contains("tiger") && !app.seen().contains("lily"));

    let requests = requests.lock().unwrap();
    let models = "GET /v1/models HTTP/1.1".to_string();
    assert_eq!(requests[..2], [(models.clone(), false), (models, true)]);
    assert!(
        requests[2..]
            .iter()
            .all(|(first, is_right)| first.starts_with("POST") && *is_right)
    );
}

/// The same provider gets another address: the key of the first server reaches the second one only when
/// the user says so.
#[test]
fn the_key_of_one_server_goes_to_no_other_one() {
    const FIRST: &str = "sk-first-tiger-0123456789";
    const SECOND: &str = "sk-second-lily-9876543210";
    let machine = Machine::new();
    let (first, _) = provider(FIRST);
    let (second, requests) = provider(SECOND);
    let url = first.clone();
    machine
        .run(Call::Provider {
            name: "custom".into(),
            url,
        })
        .unwrap();
    let key = Secret::new(FIRST.into());
    machine
        .run(Call::Key {
            provider: "custom".into(),
            key,
        })
        .unwrap();
    machine.run(Call::Model { id: "m-one".into() }).unwrap();
    let mut app = Whole::new(&machine);
    app.until("the first one is reached", |s| {
        s.shell.providers().len() > 1 && s.shell.models().len() == 2
    });

    app.press("button", words::CHANGE_PROVIDER);
    app.rt.click("address");
    app.settle();
    let mods = Mods {
        cmd: true,
        ..Mods::default()
    };
    let key = Key::Text("a".into());
    app.rt.key(KeyEvent { key, mods });
    app.key(Key::Text(second.clone()));
    app.press("button", &words::use_provider("Custom provider"));
    assert!(
        app.says(&first["http://".len()..first.len() - 3]) && app.says(words::OLD_KEY),
        "it is asked"
    );
    let Query::Setup(setup) = machine.query("setup") else {
        panic!("the setup")
    };
    assert_eq!(setup.url, first, "and nothing is changed before");

    app.press("button", words::NEW_KEY);
    app.types("key", SECOND);
    app.press("button", words::SAVE_KEY);
    app.until("the second one is reached", |s| {
        s.shell.setup().is_some_and(|setup| setup.url == second) && s.shell.models().len() == 2
    });
    let requests = requests.lock().unwrap();
    assert!(
        !requests.is_empty() && requests.iter().all(|(_, is_right)| *is_right),
        "only the new key: {requests:?}"
    );
}

// ---- with the keeper ----

const KEY: &str = "4444444444444444444444444444444444444444444444444444444444444444";

/// The app with its keeper, on this machine.
struct Away {
    keeper: Keeper,
    tied: mpsc::Receiver<Tied>,
}

impl Away {
    fn new(processes: Processes, system: &System) -> Away {
        let keeper = Keeper::new(processes, system.native(&waja()), "/none".into(), Default::default());
        let (tells, tied) = mpsc::channel();
        let tells = Mutex::new(tells);
        keeper.watch(Arc::new(move |now| _ = tells.lock().unwrap().send(now)));
        Away { keeper, tied }
    }

    fn tied(&self) -> Tied {
        self.tied.recv_timeout(LIMIT).expect("it tells how it stands")
    }

    /// Starts a turn that goes on until there is a file `go`, and then makes a file `made`.
    fn works(&self, cwd: String) -> (Box<dyn Link>, Heard) {
        let (sink, heard) = ear();
        let open = Open {
            agent: None,
            rooms: false,
            chat: None,
            cwd,
            every: false,
            permissions: waja_protocol::Permissions {
                mode: waja_protocol::PermissionMode::Bypass,
                allow_all_commands: true,
                ..Default::default()
            },
        };
        let link = self.keeper.open(open, sink).expect("it is opened");
        link.send(&ToWaja::Message {
            compose: Default::default(),
            id: 1_000_000,
            text: "wait and make it".into(),
            hints: vec![],
        });
        while !matches!(heard.message(), FromWaja::Step(_)) {}
        (link, heard)
    }

    /// Takes over the only chat there is, and hears it to the end of its turn.
    fn takes_over(&self, held: &Tied) -> (Box<dyn Link>, Vec<Incoming>) {
        let chat = &held.held[0];
        let (sink, heard) = ear();
        let link = self.keeper.attach(chat.key, chat.at, sink).expect("it is there");
        let mut all = vec![];
        while !matches!(
            all.last(),
            Some(Incoming::Message(FromWaja::Done {} | FromWaja::Error { .. }))
        ) {
            all.push(heard.next());
        }
        (link, all)
    }
}

/// A machine whose keeper ends with the test.
struct Kept(Machine);

impl Kept {
    fn new() -> Kept {
        let machine = Machine::new();
        let command = "until [ -e go ]; do sleep 0.05; done; touch made";
        let call = json!({"tool_calls": [{"index": 0, "id": "c1", "type": "function",
            "function": {"name": "terminal", "arguments": json!({"command": command}).to_string()}}]});
        machine.choose(&model(vec![
            stream(call, "tool_calls"),
            stream(json!({"role": "assistant", "content": "made it"}), "stop"),
        ]));
        Kept(machine)
    }

    fn app(&self, system: &System) -> Away {
        Away::new(self.0.waja.clone(), system)
    }

    fn go(&self) {
        std::fs::write(self.0.folder.file("work/go"), "").unwrap();
    }

    /// The process of the keeper: it runs in its home.
    fn pid(&self) -> Option<String> {
        let output = |program: &str, args: &[&str]| {
            let output = Command::new(program).args(args).env_clear().output().unwrap();
            String::from_utf8_lossy(&output.stdout).into_owned()
        };
        let home = format!("n{}\n", self.0.folder.file("home").display());
        let all = output("/usr/bin/pgrep", &["-x", "waja"]);
        let mut all = all.lines().map(str::to_string);
        all.find(|pid| output("/usr/sbin/lsof", &["-a", "-p", pid, "-d", "cwd", "-Fn"]).contains(&home))
    }
}

impl Drop for Kept {
    fn drop(&mut self) {
        let env = self.0.env.iter().map(|(name, value)| (name, value));
        let mut stop = Command::new(waja());
        let _ = stop.args(["keeper", "stop"]).env_clear().envs(env).output();
    }
}

#[test]
fn work_goes_on_while_the_app_is_away() {
    let (machine, system) = (Kept::new(), System::with_key(KEY));
    let app = machine.app(&system);
    assert_eq!(
        app.tied(),
        Tied {
            tie: Tie::Kept,
            held: vec![]
        }
    );
    let (link, _heard) = app.works(machine.0.work());
    app.keeper.hang_up();
    drop((link, app));
    machine.go();
    let made = machine.0.folder.file("work/made");
    until("the work is done without the app", || made.exists());

    let app = machine.app(&system);
    let tied = app.tied();
    assert_eq!((tied.tie, tied.held.len()), (Tie::Kept, 1));
    let (link, all) = app.takes_over(&tied);
    assert!(
        matches!(&all[0], Incoming::Message(FromWaja::Session { .. })),
        "{all:?}"
    );
    assert!(
        all.iter()
            .any(|what| matches!(what, Incoming::Sent(ToWaja::Message { text, .. }) if text == "wait and make it"))
    );
    let text = "made it".to_string();
    assert!(
        all.contains(&Incoming::Message(FromWaja::Assistant { text })),
        "{all:?}"
    );
    // and an app that quits with all that works leaves nothing
    drop(link);
    app.keeper.stop_all();
    until("the keeper has ended", || machine.pid().is_none());
}

/// What [`an_app_that_dies_leaves_its_work`] kills. Without its folder it is no test.
#[test]
fn acts_as_an_app() {
    let Ok(folder) = std::env::var("WAJA_TEST_APP") else {
        return;
    };
    let env: Vec<(String, String)> =
        serde_json::from_str(&std::fs::read_to_string(format!("{folder}/env")).unwrap()).unwrap();
    let app = Away::new(Processes::new(waja(), env), &System::with_key(KEY));
    let _chat = app.works(format!("{folder}/work"));
    std::fs::write(format!("{folder}/ready"), "").unwrap();
    std::thread::sleep(LIMIT);
}

#[test]
fn an_app_that_dies_leaves_its_work() {
    let machine = Kept::new();
    let folder = &machine.0.folder;
    std::fs::write(folder.file("env"), json!(machine.0.env).to_string()).unwrap();
    let mut app = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "real::acts_as_an_app"])
        .env("WAJA_TEST_APP", &folder.0)
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    until("it works there", || folder.file("ready").exists());
    app.kill().unwrap();
    app.wait().unwrap();
    machine.go();
    until("the work is done without it", || folder.file("work/made").exists());
    let app = machine.app(&System::with_key(KEY));
    let tied = app.tied();
    let (_link, all) = app.takes_over(&tied);
    assert!(
        all.iter()
            .any(|what| matches!(what, Incoming::Message(FromWaja::Assistant { text }) if text == "made it"))
    );
}

#[test]
fn a_dead_keeper_is_started_again_once() {
    let (machine, system) = (Kept::new(), System::with_key(KEY));
    let app = machine.app(&system);
    assert_eq!(app.tied().tie, Tie::Kept);
    let (_link, heard) = app.works(machine.0.work());
    let kill = |pid: String| assert!(Command::new("/bin/kill").args(["-9", &pid]).status().unwrap().success());
    let first = machine.pid().expect("it runs");
    kill(first.clone());
    assert_eq!(heard.end().1, None, "the chat has ended with it");
    let again = app.tied();
    assert_eq!(
        again,
        Tied {
            tie: Tie::Kept,
            held: vec![]
        }
    );
    let second = machine.pid().expect("another one runs");
    assert_ne!(first, second);
    kill(second);
    assert_eq!(app.tied().tie, Tie::Alone);
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(machine.pid(), None);
    // from now on a chat is a program of the app
    let (sink, heard) = ear();
    let open = Open {
        agent: None,
        rooms: false,
        chat: None,
        cwd: machine.0.work(),
        every: false,
        permissions: Default::default(),
    };
    let link = app.keeper.open(open, sink).unwrap();
    session(&heard);
    link.close();
    assert_eq!(heard.end(), (vec![], None));
    // one that was killed leaves its socket, and the next one takes it away when it ends
    let next = Keeper::new(
        machine.0.waja.clone(),
        system.native(&waja()),
        "/none".into(),
        Default::default(),
    );
    assert!(next.start());
}

#[test]
fn another_key_is_told_as_refused_with_counts() {
    let machine = Kept::new();
    let app = machine.app(&System::with_key(KEY));
    app.tied();
    let (link, _heard) = app.works(machine.0.work());
    app.keeper.hang_up();
    drop((link, app));
    let other = machine.app(&System::with_key(&KEY.replace('4', "5")));
    assert_eq!(
        other.tied(),
        Tied {
            tie: Tie::Refused { working: 1, waiting: 0 },
            held: vec![]
        }
    );
    other.keeper.stop_all();
    assert_eq!(
        other.tied(),
        Tied {
            tie: Tie::Kept,
            held: vec![]
        },
        "the next one has its key"
    );
    machine.go();
    std::thread::sleep(Duration::from_millis(300));
    assert!(
        !machine.0.folder.file("work/made").exists(),
        "what ran in the terminal has ended too"
    );
}

/// For what is to be done at a time, before the user opens the app.
#[test]
fn a_keeper_starts_without_a_chat_and_without_an_app() {
    let (machine, system) = (Kept::new(), System::with_key(KEY));
    let keeper = Keeper::new(
        machine.0.waja.clone(),
        system.native(&waja()),
        "/none".into(),
        Default::default(),
    );
    assert!(keeper.start());
    let pid = machine.pid().expect("it runs");
    assert!(keeper.start(), "one that is there already is as good");
    assert_eq!(machine.pid(), Some(pid));
}

/// A room of two agents that may change files, the second of which is its lead: its id and theirs.
fn a_room(machine: &Machine) -> (String, [String; 2]) {
    let agents = ["Ann", "Ben"].map(|name| {
        let settings = json!({"v": 1, "name": name, "files": "edit"});
        let save = AgentSave {
            settings: AgentSettings::checked(&settings).unwrap(),
            instructions: String::new(),
            hash: None,
        };
        let saved = machine.run(Call::SaveAgent { id: None, save });
        match decode_query(&saved.expect("save an agent")) {
            Ok(Query::Agent(agent)) => agent.item.id,
            other => panic!("{other:?}"),
        }
    });
    let save = RoomSave {
        name: "ห้องขาย".into(),
        folder: machine.work(),
        lead: agents[1].clone(),
        agents: agents.to_vec(),
        rules: Default::default(),
    };
    let room = decode_query(&machine.run(Call::SaveRoom { id: None, save }).unwrap());
    let Ok(Query::Room(room)) = room else {
        panic!("the room: {room:?}")
    };
    (room.item.id, agents)
}

/// A build without a key: a room works as long as the app is there, and what was asked for then stands still
/// on its board.
#[test]
fn a_room_of_an_app_without_a_keeper_works_and_ends_with_it() {
    let kept = Kept::new();
    let machine = &kept.0;
    let (room, agents) = a_room(machine);
    let keeper = Keeper::without(machine.waja.clone(), Default::default());
    let (tells, news) = mpsc::channel();
    let tells = Mutex::new(tells);
    keeper.watch_rooms(Arc::new(move |new| _ = tells.lock().unwrap().send(new)));
    keeper.watch(Arc::new(|_| {}));
    let next = || news.recv_timeout(LIMIT).expect("it tells of the rooms");
    assert_eq!(next(), RoomNews::In(RoomsIn::App));
    let rights = Rights {
        every: false,
        permissions: waja_protocol::Permissions {
            mode: waja_protocol::PermissionMode::Bypass,
            allow_all_commands: true,
            ..Default::default()
        },
    };
    let (text, to) = ("ทำให้เสร็จ".to_string(), vec![agents[0].clone()]);
    let order = ToKeeper::RoomSay {
        room: room.clone(),
        text,
        to,
        rights,
    };
    keeper.room(&order).unwrap();
    let line = |new: &RoomNews| matches!(new, RoomNews::Line { line, .. } if line.from.is_none());
    while !line(&next()) {}
    while !matches!(next(), RoomNews::Now(rooms) if rooms.iter().any(|room| room.agents[0].agent == agents[0])) {}
    keeper.hang_up();
    let answered = || match machine.query(&format!("room {room}")) {
        Query::Room(room) => (room.lines.len() == 2).then_some(room),
        other => panic!("{other:?}"),
    };
    until("it has ended", || answered().is_some());
    let detail = answered().unwrap();
    assert_eq!(detail.lines[1].end, Some(LineEnd::Stopped));
    assert!(detail.item.rests && !machine.folder.file("work/made").exists());
    until("nobody runs it", || {
        let room = Call::DeleteRoom { id: room.clone() };
        machine.run(room).is_ok()
    });
}

/// What the app writes is what `waja` reads, and the answer is the room as it is then.
#[test]
fn the_user_changes_the_memory_and_the_times_of_a_room() {
    let kept = Kept::new();
    let machine = &kept.0;
    let (id, [ann, _]) = a_room(machine);
    let edit = |what| -> Result<_, String> {
        let answer = machine.run(Call::EditRoom { id: id.clone(), what })?;
        match decode_query(&answer) {
            Ok(Query::Room(room)) => Ok(room),
            other => panic!("{other:?}"),
        }
    };
    let room = edit(RoomEdit::Remember("หน่วยเป็น \"พันบาท\"".into())).unwrap();
    let [note] = &room.notes[..] else {
        panic!("{:?}", room.notes)
    };
    assert_eq!((note.value.as_str(), note.waiting), ("หน่วยเป็น \"พันบาท\"", false));
    let mut other = note.clone();
    other.value = "หน่วยเป็นบาท".into();
    let why = edit(RoomEdit::Forget(other)).unwrap_err();
    assert!(why.starts_with("The note was changed since it was read"), "{why}");
    let room = edit(RoomEdit::Forget(note.clone())).unwrap();
    assert!(room.notes.is_empty());

    let (when, text) = ("daily 09:30".to_string(), "สรุปยอด\nเมื่อวาน".to_string());
    let order = ScheduleOrder::Add {
        when: when.clone(),
        text: text.clone(),
    };
    let to = vec![ann];
    let room = edit(RoomEdit::Schedule { order, to: to.clone() }).unwrap();
    let [routine] = &room.routines[..] else {
        panic!("{:?}", room.routines)
    };
    assert_eq!((&routine.when, &routine.text, &routine.to), (&when, &text, &to));
    assert!(routine.on.as_ref().is_some_and(|on| on.ends_with("09:30")));
    let order = ScheduleOrder::Remove { when, text };
    let room = edit(RoomEdit::Schedule { order, to }).unwrap();
    assert!(room.routines.is_empty());
}
