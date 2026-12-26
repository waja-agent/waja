use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use waja_app::demo::Demo;
use waja_app::port::{Call, Incoming, Link, Open, Port, Secret};
use waja_protocol::{Allow, FromWaja, Query, StepState, ToWaja, decode_from, decode_query};

const EXAMPLES: &str = include_str!("../../../../../protocol/examples/from_waja.jsonl");

type Heard = Arc<Mutex<Vec<Incoming>>>;

/// Opens a chat of the demo; what it says is in the list by the time a call to it returns.
fn open(chat: Option<&str>) -> (Box<dyn Link>, Heard) {
    let heard = Heard::default();
    let into = heard.clone();
    let open = Open {
        agent: None,
        chat: chat.map(str::to_string),
        cwd: "/work/app".into(),
        every: false,
        permissions: Default::default(),
        rooms: false,
    };
    let sink = Arc::new(move |incoming| into.lock().unwrap().push(incoming));
    (Demo.open(open, sink).expect("the demo opens"), heard)
}

/// The messages since the last look.
fn said(heard: &Heard) -> Vec<FromWaja> {
    let said = std::mem::take(&mut *heard.lock().unwrap());
    let message = |incoming| match incoming {
        Incoming::Message(message) => message,
        other => panic!("the demo goes on: {other:?}"),
    };
    said.into_iter().map(message).collect()
}

fn message(id: u64) -> ToWaja {
    ToWaja::Message {
        compose: Default::default(),
        id,
        text: "ลบโฟลเดอร์ build ให้หน่อย".into(),
        hints: vec![],
    }
}

/// The number of the question the list ends with.
fn question(said: &[FromWaja]) -> u64 {
    match said.last() {
        Some(FromWaja::Ask(ask)) => ask.id,
        other => panic!("a question is open, not {other:?}"),
    }
}

#[test]
fn a_saved_chat_plays_the_examples_with_both_sessions() {
    let file: Vec<FromWaja> = EXAMPLES.lines().map(|line| decode_from(line).unwrap()).collect();
    let answers = file.iter().filter_map(|line| match line {
        FromWaja::Asked { id, allow } => Some((*id, *allow)),
        _ => None,
    });
    let mut answers = answers.collect::<Vec<_>>().into_iter();
    let (link, heard) = open(Some("k3j9x0a1bc"));
    let mut all = said(&heard);
    assert_eq!(all, file[..1], "the session is told before anything is sent");
    for _ in 0..file.len() {
        if all.len() == file.len() {
            break;
        }
        match all.last() {
            Some(FromWaja::Ask(_)) => {
                let (id, allow) = answers.next().expect("every question has its answer in the file");
                link.send(&ToWaja::Answer { id, allow });
            }
            _ => link.send(&message(1_000_000)),
        }
        all.extend(said(&heard));
    }
    assert_eq!(all, file);
    let sessions = all.iter().filter(|line| matches!(line, FromWaja::Session { .. }));
    assert_eq!(sessions.count(), 2);
}

#[test]
fn a_new_chat_asks_and_goes_on_when_it_is_allowed() {
    let (link, heard) = open(None);
    assert!(matches!(said(&heard)[..], [FromWaja::Session { protocol: 2, .. }]));
    for round in 0..2 {
        link.send(&message(1_000_000 + round));
        let asked = said(&heard);
        assert!(matches!(asked[0], FromWaja::Turn { .. }), "round {round}: {asked:?}");
        let id = question(&asked);
        link.send(&ToWaja::Answer { id, allow: Allow::Once });
        let rest = said(&heard);
        assert_eq!(rest[0], FromWaja::Asked { id, allow: Allow::Once });
        assert!(matches!(&rest[1], FromWaja::Step(step) if step.state == StepState::Ok));
        assert!(matches!(&rest[rest.len() - 2], FromWaja::Assistant { .. }), "{rest:?}");
        assert_eq!(rest.last(), Some(&FromWaja::Done {}));
    }
}

#[test]
fn what_is_not_allowed_does_not_happen() {
    let stop = ToWaja::Command {
        id: 5,
        line: "stop".into(),
    };
    let interrupted = FromWaja::Error {
        text: "Interrupted".into(),
    };
    for (stopped, end) in [(false, FromWaja::Done {}), (true, interrupted)] {
        let (link, heard) = open(None);
        link.send(&message(1));
        let id = question(&said(&heard));
        if stopped {
            link.send(&stop);
        } else {
            link.send(&ToWaja::Answer { id, allow: Allow::No });
        }
        let mut rest = said(&heard);
        if stopped {
            let reply = rest.remove(0);
            assert!(matches!(reply, FromWaja::Reply { id: 5, code: 0, .. }), "{reply:?}");
        }
        assert_eq!(rest[0], FromWaja::Asked { id, allow: Allow::No });
        let state = if stopped {
            StepState::Stopped
        } else {
            StepState::Blocked
        };
        assert!(matches!(&rest[1], FromWaja::Step(step) if step.state == state));
        assert_eq!(rest[2..], [end]);
        link.send(&message(2));
        question(&said(&heard)); // and the chat goes on
    }
}

#[test]
fn only_an_answer_closes_a_question() {
    let (link, heard) = open(None);
    link.send(&message(1));
    let id = question(&said(&heard));
    link.send(&message(2));
    assert_eq!(said(&heard), [FromWaja::Queued { id: 2 }]);
    link.send(&ToWaja::Continue {});
    assert!(matches!(said(&heard)[..], [FromWaja::Bad { .. }]));
    link.send(&ToWaja::Answer {
        id: id + 1,
        allow: Allow::Once,
    });
    assert!(matches!(said(&heard)[..], [FromWaja::Bad { id: Some(bad), .. }] if bad == id + 1));
    link.send(&ToWaja::Answer { id, allow: Allow::Turn });
    let rest = said(&heard);
    assert_eq!(rest[0], FromWaja::Asked { id, allow: Allow::Turn });
    assert!(
        rest.contains(&FromWaja::Read { id: 2 }),
        "the message that waited: {rest:?}"
    );
}

#[test]
fn the_end_of_the_demo_is_told_once() {
    let (link, heard) = open(None);
    said(&heard);
    link.close();
    link.close();
    link.send(&message(1));
    drop(link);
    assert_eq!(*heard.lock().unwrap(), [Incoming::Gone { said: None }]);
    let (link, heard) = open(None);
    said(&heard);
    drop(link);
    assert_eq!(*heard.lock().unwrap(), [Incoming::Gone { said: None }]);
}

thread_local! {
    /// The link of the sink below, which may hold nothing that stays on one thread.
    static LINK: RefCell<Option<Rc<dyn Link>>> = const { RefCell::new(None) };
}

#[test]
fn nothing_follows_the_end_when_the_sink_closes() {
    // the sink closes as soon as it hears the line; each time a message still waits to be read
    let ends: [fn(&FromWaja) -> bool; 3] = [
        |line| matches!(line, FromWaja::Step(step) if step.id == 2 && step.state != StepState::Running),
        |line| matches!(line, FromWaja::Asked { .. }),
        |line| matches!(line, FromWaja::Read { id: 2 }),
    ];
    for (allow, end) in [Allow::Once, Allow::No]
        .into_iter()
        .flat_map(|allow| ends.map(|end| (allow, end)))
    {
        let heard = Heard::default();
        let into = heard.clone();
        let sink = Arc::new(move |incoming| {
            let closes = matches!(&incoming, Incoming::Message(message) if end(message));
            into.lock().unwrap().push(incoming);
            if closes {
                let link = LINK.with(|link| link.borrow().clone());
                link.expect("the link is there").close();
            }
        });
        let open = Open {
            agent: None,
            chat: None,
            cwd: "/work/app".into(),
            every: false,
            permissions: Default::default(),
            rooms: false,
        };
        let link: Rc<dyn Link> = Rc::from(Demo.open(open, sink).unwrap());
        LINK.with(|kept| *kept.borrow_mut() = Some(link.clone()));
        link.send(&message(1));
        let id = question(&said(&heard));
        link.send(&message(2));
        link.send(&message(3));
        link.send(&ToWaja::Answer { id, allow });
        let heard = heard.lock().unwrap();
        let gone = heard
            .iter()
            .position(|incoming| matches!(incoming, Incoming::Gone { .. }));
        assert_eq!(gone, Some(heard.len() - 1), "{heard:?}");
    }
}

/// What the demo answers to a call, which is there when the call returns.
fn answer(call: Call) -> Result<String, String> {
    let answer = Arc::new(Mutex::new(None));
    let into = answer.clone();
    Demo.call(
        call,
        "/work/app",
        Box::new(move |result| *into.lock().unwrap() = Some(result)),
    );
    answer.lock().unwrap().take().expect("answered at once")
}

#[test]
fn the_six_questions_are_answered() {
    let ask = |what: &str| {
        let line = answer(Call::Query { what: what.into() }).unwrap_or_else(|e| panic!("{what}: {e}"));
        decode_query(&line).unwrap_or_else(|e| panic!("{what}: {e}"))
    };
    assert!(matches!(ask("chats"), Query::Chats(chats) if chats.len() == 2));
    assert!(matches!(ask("chat k3j9x0a1bc"), Query::Chat(chat) if chat.id == "k3j9x0a1bc"));
    assert!(matches!(ask("models"), Query::Models(_, _)));
    assert!(matches!(ask("providers"), Query::Providers(_)));
    assert!(matches!(ask("setup"), Query::Setup(setup) if setup.ready));
    assert!(matches!(ask("folder"), Query::Folder(_)));
    assert!(answer(Call::Query { what: "weather".into() }).is_err());
    let key = Call::Key {
        provider: "custom".into(),
        key: Secret::new("x".into()),
    };
    assert_eq!(answer(key).as_deref().map(decode_query), Ok(Ok(Query::Ok {})));
}
