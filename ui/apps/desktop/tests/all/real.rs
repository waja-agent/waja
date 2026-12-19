//! The built `waja`, with a home of its own and a model on this machine.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::Path;

use serde_json::{Value, json};
use waja_app::port::{Call, Link, Open, Port, Secret};
use waja_desktop::process::{Processes, check};
use waja_protocol::{Allow, FromWaja, KeyState, Query, Reason, StepState, ToWaja, decode_query};

use crate::{Folder, Heard, LIMIT, ear, pairs, waja};

/// A user's machine: `HOME` is the folder, where `work` is a project.
struct Machine {
    folder: Folder,
    waja: Processes,
}

impl Machine {
    fn new() -> Machine {
        let folder = Folder::new();
        let path = |name: &str| folder.file(name).display().to_string();
        std::fs::create_dir(folder.file("work")).unwrap();
        std::fs::write(folder.file("work/AGENTS.md"), "Be brief.\n").unwrap();
        let env = [
            ("HOME", folder.0.display().to_string()),
            ("WAJA_HOME", path("home")),
            ("PATH", "/usr/bin:/bin".to_string()),
            ("SHELL", "/bin/sh".to_string()),
        ];
        let waja = Processes {
            program: waja(),
            env: pairs(&env.each_ref().map(|(name, value)| (*name, value.as_str()))),
        };
        Machine { folder, waja }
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
        let (sink, heard) = ear();
        let open = Open {
            chat: chat.map(str::to_string),
            cwd: self.work(),
            every,
        };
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
    assert_eq!(check(&waja()), Ok(()));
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
    machine.run(Call::Delete { chat: id.clone() }).expect("delete the chat");
    assert_eq!(machine.query("chats"), Query::Chats(vec![]));
    let error = machine.run(Call::Delete { chat: id.clone() }).expect_err("it is gone");
    assert_eq!(error, format!("No chat with the id '{id}'"));
}
