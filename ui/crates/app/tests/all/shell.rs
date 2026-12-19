use std::collections::BTreeMap;
use std::sync::mpsc;

use waja_app::chat::{From, Item, Sent, Slot, Trouble, Work};
use waja_app::demo::Demo;
use waja_app::port::{Call, Incoming, Link, Port, Secret};
use waja_app::shell::{Action, Effect, Event, Page, Settings, Shell};
use waja_app::words;
use waja_protocol::{Allow, ChatItem, Query, encode_query};

use crate::drive::{Drive, FOLDER, WAJA, brief, call, command, opened, session};

const DONE: &str = r#"{"done":{}}"#;
const OK: &str = r#"{"ok":{}}"#;

fn item(id: &str, title: &str, cwd: &str, open: bool) -> ChatItem {
    ChatItem {
        id: id.into(),
        title: title.into(),
        cwd: cwd.into(),
        updated: 1_800_000_000,
        open,
    }
}

fn chats(items: Vec<ChatItem>) -> String {
    encode_query(&Query::Chats(items))
}

const SETUP: &str = r#"{"setup":{"provider":"litellm","model":"gpt-5","url":"","key":"set","ready":true}}"#;
const NO_KEY: &str = r#"{"setup":{"provider":"anthropic","model":"","url":"","key":"missing","ready":false}}"#;
const NO_MODEL: &str = r#"{"setup":{"provider":"litellm","model":"","url":"","key":"set","ready":false}}"#;

impl Drive {
    /// The app has begun, and `waja` has told these chats.
    fn started(&mut self, items: Vec<ChatItem>) {
        let effects = self.on(Event::Started);
        self.answer(call(&effects, "query setup"), Ok(SETUP));
        self.answer(call(&effects, "query chats"), Ok(&chats(items)));
    }

    fn pick(&mut self, id: &str) -> (Slot, Vec<Effect>) {
        let effects = self.act(Action::Pick { chat: id.into() });
        (self.shell.shown().expect("a chat is shown"), effects)
    }
}

fn transcript(id: &str, texts: &[&str]) -> String {
    let items: Vec<String> = texts
        .iter()
        .map(|text| format!(r#"{{"user":{{"text":"{text}"}}}},{{"assistant":{{"text":"re {text}"}}}}"#))
        .collect();
    let items = items.join(",");
    format!(r#"{{"chat":{{"id":"{id}","title":"The {id}","cwd":"/work","items":[{items}]}}}}"#)
}

// ---- the beginning, and where a message goes ----

#[test]
fn the_app_asks_what_there_is() {
    let mut d = Drive::new();
    let effects = d.on(Event::Started);
    assert_eq!(brief(&effects), ["query setup", "query chats"]);
    assert!(
        effects
            .iter()
            .all(|e| matches!(e, Effect::Call { cwd, .. } if cwd == FOLDER))
    );
    d.answer(call(&effects, "query setup"), Ok(SETUP));
    assert_eq!(d.shell.setup().map(|setup| setup.model.as_str()), Some("gpt-5"));
    d.answer(
        call(&effects, "query chats"),
        Ok(&chats(vec![item("a1", "One", "/work", false)])),
    );
    assert_eq!(d.shell.list(), [item("a1", "One", "/work", false)]);
    assert_eq!(d.shell.page(), Page::Chat);
}

#[test]
fn the_island_goes_on_with_its_last_chat_for_ten_minutes() {
    let mut d = Drive::new();
    assert_eq!(d.shell.island_chat(d.now), None);
    let effects = d.send(From::Island, "one");
    let slot = opened(&effects);
    assert_eq!(brief(&effects), [format!("open new in {FOLDER}"), "message one".into()]);
    d.says(slot, &session("a1"));
    d.says(slot, r#"{"turn":{"why":"message"}}"#);
    d.says(slot, DONE);
    // a chat of the window is not counted, however new it is
    d.now += 599.0;
    let other = opened(&d.send(From::Window, "from the window"));
    assert_ne!(other, slot);
    assert_eq!(d.shell.island_chat(d.now), Some(slot));
    assert_eq!(d.chat(slot).from, From::Island);
    assert_eq!(brief(&d.send(From::Island, "two")), ["message two"]);
    d.says(slot, r#"{"turn":{"why":"message"}}"#);
    d.says(slot, DONE);
    d.now += 600.0;
    assert_eq!(d.shell.island_chat(d.now), Some(slot), "not more than ten minutes");
    d.now += 1.0;
    assert_eq!(d.shell.island_chat(d.now), None);
    let effects = d.send(From::Island, "three");
    assert_eq!(
        brief(&effects),
        [format!("open new in {FOLDER}"), "message three".into()]
    );
    assert_ne!(opened(&effects), slot);
}

#[test]
fn the_island_queues_in_a_chat_that_works() {
    let mut d = Drive::new();
    let slot = opened(&d.send(From::Island, "a long one"));
    d.says(slot, &session("a1"));
    d.says(slot, r#"{"turn":{"why":"message"}}"#);
    d.now += 3000.0;
    assert_eq!(d.shell.island_chat(d.now), Some(slot), "it is in use");
    d.send(From::Island, "and this");
    assert_eq!(d.sent(slot)[1], ("and this", Sent::Queued));
}

#[test]
fn a_new_chat_begins_with_what_was_typed() {
    let mut d = Drive::new();
    d.act(Action::Type {
        slot: None,
        text: "hel".into(),
    });
    assert_eq!(d.shell.draft(None), "hel");
    let new = |cwd: Option<&str>| Action::NewChat {
        from: From::Window,
        cwd: cwd.map(str::to_string),
    };
    assert_eq!(
        brief(&d.act(new(None))),
        ["query folder"],
        "no program before a message"
    );
    let slot = d.shell.shown().unwrap();
    assert_eq!((d.shell.draft(Some(slot)), d.shell.draft(None)), ("hel", ""));
    // the folder is chosen until the chat has begun
    let effects = d.act(new(Some("/work")));
    assert!(matches!(&effects[..], [Effect::Call { cwd, .. }] if cwd == "/work"));
    assert_eq!(d.shell.shown(), Some(slot), "an empty chat is taken again");
    assert_eq!(
        (d.chat(slot).cwd.as_str(), d.chat(slot).draft.as_str()),
        ("/work", "hel")
    );
    assert_eq!(
        brief(&d.act(Action::Send { from: From::Window })),
        ["open new in /work", "message hel"]
    );
    d.act(new(None));
    assert_ne!(d.shell.shown(), Some(slot));
}

#[test]
fn the_button_of_the_island_takes_the_text_to_a_new_chat() {
    let mut d = Drive::new();
    let slot = opened(&d.send(From::Island, "one"));
    d.act(Action::Type {
        slot: Some(slot),
        text: "another matter".into(),
    });
    d.act(Action::NewChat {
        from: From::Island,
        cwd: None,
    });
    let new = d.shell.island_chat(d.now).unwrap();
    assert_ne!(new, slot);
    assert_eq!(
        (d.shell.draft(Some(new)), d.shell.draft(Some(slot))),
        ("another matter", "")
    );
    assert_eq!(d.shell.shown(), None, "the window stays as it is");
    // nothing that was typed is written over
    d.send(From::Island, "two");
    d.act(Action::Type {
        slot: Some(new),
        text: "for the island".into(),
    });
    d.act(Action::Type {
        slot: None,
        text: "for the window".into(),
    });
    for from in [From::Island, From::Window] {
        d.act(Action::NewChat { from, cwd: None });
    }
    let island = d.shell.island_chat(d.now);
    assert_eq!(d.shell.draft(island), "for the island");
    assert_eq!(d.shell.draft(d.shell.shown()), "for the window");
}

#[test]
fn numbers_begin_at_a_million_and_come_once() {
    let mut d = Drive::new();
    let mut seen = vec![];
    for round in 0..3 {
        let slot = d.working(&format!("a{round}"));
        let mut effects = d.send(From::Window, "more");
        effects.extend(d.act(Action::Stop { slot }));
        for effect in &effects {
            if let Effect::Send { message, .. } = effect {
                use waja_protocol::ToWaja::{Command, Message};
                if let Message { id, .. } | Command { id, .. } = message {
                    seen.push(*id);
                }
            }
        }
        d.gone(slot, None);
    }
    assert_eq!(seen.len(), 6);
    assert!(seen.iter().all(|id| *id >= 1_000_000), "{seen:?}");
    assert!(seen.windows(2).all(|pair| pair[0] < pair[1]), "{seen:?}");
}

// ---- chats that are saved, and open elsewhere ----

#[test]
fn a_saved_chat_is_shown_without_a_program() {
    let mut d = Drive::new();
    d.started(vec![item("a1", "One", "/work", false)]);
    let (slot, effects) = d.pick("a1");
    assert_eq!(brief(&effects), ["show", "query chat a1", "query folder"]);
    assert_eq!(
        (d.chat(slot).title.as_str(), d.chat(slot).cwd.as_str()),
        ("One", "/work")
    );
    d.answer(call(&effects, "query chat a1"), Ok(&transcript("a1", &["x"])));
    let folder = r#"{"folder":[{"path":"/work"}]}"#;
    d.answer(call(&effects, "query folder"), Ok(folder));
    assert_eq!(d.sent(slot), [("x", Sent::Read)]);
    assert!(matches!(&d.chat(slot).items[1], Item::Assistant { text, whole: true } if text == "re x"));
    assert_eq!(d.chat(slot).folders[0].trust, None);
    assert_eq!(
        brief(&d.pick("a1").1),
        ["show", "query folder"],
        "what it said is known"
    );
    assert_eq!(brief(&d.send(From::Window, "y")), ["open a1 in /work", "message y"]);
    assert_eq!(d.sent(slot), [("x", Sent::Read), ("y", Sent::Read)]);
    assert_eq!(d.shell.chats().len(), 1);
}

#[test]
fn what_is_sent_at_once_stands_behind_what_was_said() {
    let mut d = Drive::new();
    d.started(vec![item("a1", "One", "/work", false)]);
    let (slot, effects) = d.pick("a1");
    d.send(From::Window, "y");
    d.answer(call(&effects, "query chat a1"), Ok(&transcript("a1", &["x"])));
    assert_eq!(d.sent(slot), [("x", Sent::Read), ("y", Sent::Read)]);
}

#[test]
fn a_chat_that_could_not_be_read_is_read_again() {
    let mut d = Drive::new();
    d.started(vec![item("a1", "One", "/work", false)]);
    let (slot, effects) = d.pick("a1");
    d.answer(call(&effects, "query chat a1"), Err("messages.jsonl: broken"));
    assert_eq!(d.chat(slot).note.as_deref(), Some("messages.jsonl: broken"));
    d.send(From::Window, "y");
    d.says(slot, &session("a1"));
    d.says(slot, r#"{"turn":{"why":"message"}}"#);
    let (_, effects) = d.pick("a1");
    d.answer(call(&effects, "query chat a1"), Ok(&transcript("a1", &["x", "y"])));
    assert_eq!(
        d.sent(slot),
        [("y", Sent::Read)],
        "not while it works: it may be told twice"
    );
    d.says(slot, DONE);
    let (_, effects) = d.pick("a1");
    d.answer(call(&effects, "query chat a1"), Ok(&transcript("a1", &["x", "y"])));
    assert_eq!(d.sent(slot), [("x", Sent::Read), ("y", Sent::Read)]);
}

#[test]
fn a_chat_open_in_the_terminal_is_read_only() {
    let mut d = Drive::new();
    let slot = d.rested("a1");
    d.gone(slot, None);
    d.send(From::Window, "more");
    d.gone(slot, Some("The chat a1 is open in another session"));
    assert_eq!(d.chat(slot).trouble, Some(Trouble::OpenElsewhere));
    assert_eq!(d.sent(slot)[1], ("more", Sent::Lost));
    assert!(!d.shell.writable(slot));
    assert!(d.send(From::Window, "again").is_empty());
    assert_eq!(d.chat(slot).draft, "again", "what was typed stays");
    let id = d.number(slot, "more");
    assert!(d.act(Action::SendAgain { slot, id }).is_empty());
    assert!(d.act(Action::GoOn { slot }).is_empty());
    assert_eq!(d.sent(slot).len(), 2);
    // the terminal has let go of it, which shows when the user comes back
    let (_, effects) = d.pick("a1");
    let effects = d.answer(
        call(&effects, "query chats"),
        Ok(&chats(vec![item("a1", "One", "/work", false)])),
    );
    assert_eq!(d.chat(slot).trouble, None);
    assert!(d.shell.writable(slot));
    // what was said there is here too, and what was not sent is still there
    d.answer(
        call(&effects, "query chat a1"),
        Ok(&transcript("a1", &["begin a1", "there"])),
    );
    assert_eq!(
        d.sent(slot),
        [("begin a1", Sent::Read), ("there", Sent::Read), ("more", Sent::Lost)]
    );
    assert_eq!(
        brief(&d.act(Action::Send { from: From::Window })),
        ["open a1 in /work", "message again"]
    );
}

#[test]
fn the_list_tells_what_is_open_elsewhere() {
    let mut d = Drive::new();
    d.started(vec![
        item("a1", "One", "/work", true),
        item("b2", "Two", "/work", false),
    ]);
    let (a, effects) = d.pick("a1");
    assert_eq!(
        brief(&effects),
        ["show", "query chats", "query chat a1", "query folder"]
    );
    assert_eq!(d.chat(a).trouble, Some(Trouble::OpenElsewhere));
    d.answer(call(&effects, "query chat a1"), Ok(&transcript("a1", &["x"])));
    assert_eq!(d.sent(a), [("x", Sent::Read)], "it can be read");
    let both = vec![item("a1", "One", "/work", true), item("b2", "Two", "/work", false)];
    d.answer(call(&effects, "query chats"), Ok(&chats(both)));
    assert_eq!(d.chat(a).trouble, Some(Trouble::OpenElsewhere));
    let (b, effects) = d.pick("b2");
    assert_eq!(d.chat(b).trouble, None);
    d.answer(call(&effects, "query chat b2"), Ok(&transcript("b2", &[])));
    // one that the app has open itself is not elsewhere
    d.send(From::Window, "hello");
    d.says(b, &session("b2"));
    d.says(b, r#"{"turn":{"why":"message"}}"#);
    let effects = d.says(b, DONE);
    d.answer(
        call(&effects, "query chats"),
        Ok(&chats(vec![item("b2", "Two", "/work", true)])),
    );
    assert_eq!(d.chat(b).trouble, None);
    assert!(!d.shell.list()[0].open, "open says: by somebody else");
}

#[test]
fn an_old_list_does_not_take_our_own_program_for_another() {
    let mut d = Drive::new();
    let slot = d.working("a1");
    let effects = d.says(slot, DONE);
    let asked = call(&effects, "query chats"); // while the program runs
    d.act(Action::ToTerminal { slot });
    d.gone(slot, None);
    d.answer(asked, Ok(&chats(vec![item("a1", "One", FOLDER, true)])));
    assert_eq!(d.chat(slot).trouble, None);
    assert_eq!(d.chat(slot).title, "One");
}

// ---- what is asked again, and when ----

#[test]
fn the_list_is_asked_again_when_it_is_another_one() {
    let mut d = Drive::new();
    let slot = opened(&d.send(From::Window, "one"));
    assert_eq!(brief(&d.says(slot, &session("a1"))), ["query chats"], "a new id");
    assert!(d.says(slot, r#"{"turn":{"why":"message"}}"#).is_empty());
    assert!(d.says(slot, r#"{"delta":{"text":"x"}}"#).is_empty());
    assert_eq!(brief(&d.says(slot, DONE)), ["query chats"]);
    let renamed = d.act(Action::Rename {
        chat: "a1".into(),
        title: "First".into(),
    });
    let number = command(&renamed, "chat rename a1 First");
    let reply = format!(r#"{{"reply":{{"id":{number},"output":"{{\"ok\":{{}}}}\n","code":0}}}}"#);
    assert_eq!(brief(&d.says(slot, &reply)), ["query chats"]);
    d.gone(slot, None);
    let effects = d.send(From::Window, "two");
    assert_eq!(brief(&effects).len(), 2);
    assert!(d.says(slot, &session("a1")).is_empty(), "the id is the same");
}

#[test]
fn a_late_answer_does_not_hide_a_newer_one() {
    let mut d = Drive::new();
    let slot = d.working("a1");
    let first = call(&d.says(slot, DONE), "query chats");
    d.send(From::Window, "more");
    d.says(slot, r#"{"turn":{"why":"message"}}"#);
    let second = call(&d.says(slot, DONE), "query chats");
    d.answer(second, Ok(&chats(vec![item("a1", "New", FOLDER, false)])));
    d.answer(first, Ok(&chats(vec![item("a1", "Old", FOLDER, false)])));
    assert_eq!(d.shell.list()[0].title, "New");
    d.answer(first, Err("too slow"));
    d.answer(77, Err("of no call"));
    assert_eq!(d.shell.list_note(), None, "nor does its failure");
}

#[test]
fn a_failed_call_is_told_where_it_was_made() {
    let mut d = Drive::new();
    let effects = d.on(Event::Started);
    d.answer(call(&effects, "query setup"), Err("no setup"));
    assert_eq!(d.shell.setup_note(), Some("no setup"));
    let broken = d.answer(call(&effects, "query chats"), Ok("{"));
    assert!(broken.is_empty());
    let note = d.shell.list_note().unwrap();
    assert!(note.starts_with(words::WAJA_NOT_UNDERSTOOD), "{note}");

    let mut d = Drive::new();
    d.started(vec![
        item("a1", "One", "/work", false),
        item("b2", "Two", "/work", false),
    ]);
    let (slot, effects) = d.pick("a1");
    d.answer(call(&effects, "query chat a1"), Ok(OK));
    assert!(d.chat(slot).note.is_some(), "another answer than the one asked for");
    d.answer(call(&effects, "query folder"), Err("no folder"));
    assert_eq!(d.chat(slot).note.as_deref(), Some("no folder"));
    // a chat that is here tells it itself, one of the list alone in the list
    for (id, note) in [("a1", "not a"), ("b2", "not b")] {
        let effects = d.act(Action::Rename {
            chat: id.into(),
            title: "New".into(),
        });
        d.answer(call(&effects, &format!("rename {id} New")), Err(note));
    }
    assert_eq!(d.chat(slot).note.as_deref(), Some("not a"));
    assert_eq!(d.shell.list_note(), Some("not b"));
    assert_eq!(d.shell.setup_note(), None);
    let effects = d.act(Action::Trust {
        folder: "/work".into(),
        on: true,
    });
    d.answer(call(&effects, "trust /work true"), Err("not trusted"));
    assert_eq!(d.chat(slot).note.as_deref(), Some("not trusted"));
    assert_eq!(d.chat(slot).trouble, None, "it can be written to as before");
    for (action, word) in settings() {
        let effects = d.act(action);
        assert_eq!(d.shell.setup_note(), None, "the last note is over");
        d.answer(call(&effects, word), Err(word));
        assert_eq!(d.shell.setup_note(), Some(word));
    }
}

/// What changes the settings of `waja`, and the word for its call.
fn settings() -> [(Action, &'static str); 3] {
    [
        (
            Action::SetProvider {
                name: "litellm".into(),
                url: "http://localhost:4000".into(),
            },
            "provider litellm http://localhost:4000",
        ),
        (
            Action::SetKey {
                provider: "litellm".into(),
                key: Secret::new("sk-test-1234".into()),
            },
            "key litellm",
        ),
        (Action::SetModel { id: "gpt-5".into() }, "model gpt-5"),
    ]
}

// ---- settings ----

#[test]
fn new_settings_count_from_the_next_message() {
    for (action, word) in settings() {
        let mut d = Drive::new();
        let (idle, busy) = (d.rested("a1"), d.working("b2"));
        d.send(From::Window, "next");
        let number = d.number(busy, "next");
        d.says(busy, &format!(r#"{{"queued":{{"id":{number}}}}}"#));
        let effects = d.act(action);
        let answer = if word.starts_with("key") { OK } else { "Changed\n" };
        let effects = d.answer(call(&effects, word), Ok(answer));
        assert_eq!(brief(&effects), ["query setup", "close"], "{word}");
        assert!(matches!(effects[1], Effect::Close { slot } if slot == idle));
        // the busy one ends what it has to do first, with its queue
        assert_eq!(brief(&d.says(busy, DONE)), ["query chats"]);
        d.says(busy, r#"{"turn":{"why":"queue"}}"#);
        d.says(busy, &format!(r#"{{"read":{{"id":{number}}}}}"#));
        assert_eq!(brief(&d.says(busy, DONE)), ["query chats", "close"]);
        d.gone(busy, None);
        d.gone(idle, None);
        // and the next one has the new settings
        assert_eq!(
            brief(&d.send(From::Window, "go on")),
            [format!("open b2 in {FOLDER}"), "message go on".into()]
        );
        d.says(busy, r#"{"turn":{"why":"message"}}"#);
        assert_eq!(brief(&d.says(busy, DONE)), ["query chats"], "it is closed once");
    }
}

#[test]
fn a_decided_folder_counts_for_the_chats_in_it() {
    let mut d = Drive::new();
    let mut chat = |id: &str, cwd: &str| {
        d.act(Action::NewChat {
            from: From::Window,
            cwd: Some(cwd.into()),
        });
        let slot = opened(&d.send(From::Window, "hi"));
        d.says(slot, &session(id));
        d.says(slot, r#"{"turn":{"why":"message"}}"#);
        d.says(slot, DONE);
        slot
    };
    let (_, inside, beside) = (
        chat("a1", "/work/app"),
        chat("b2", "/work/app/src"),
        chat("c3", "/work/apple"),
    );
    let effects = d.act(Action::Trust {
        folder: "/work/app".into(),
        on: false,
    });
    assert!(matches!(&effects[..], [Effect::Call { cwd, .. }] if cwd == "/work/app"));
    let effects = d.answer(call(&effects, "trust /work/app false"), Ok(OK));
    let closed: Vec<Slot> = effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Close { slot } => Some(*slot),
            _ => None,
        })
        .collect();
    assert_eq!(closed.len(), 2);
    assert!(closed.contains(&inside) && !closed.contains(&beside));
    // the chat on the screen is asked how its folders stand now
    assert!(brief(&effects).contains(&"query folder".to_string()));
}

#[test]
fn a_folder_behind_a_link_is_the_one_that_waja_names() {
    let mut d = Drive::new();
    let effects = d.act(Action::NewChat {
        from: From::Window,
        cwd: Some("/tmp/app".into()),
    });
    let folder = r#"{"folder":[{"path":"/private/tmp/app"}]}"#;
    d.answer(call(&effects, "query folder"), Ok(folder));
    let slot = opened(&d.send(From::Window, "hi"));
    d.says(slot, &session("a1"));
    d.says(slot, r#"{"turn":{"why":"message"}}"#);
    d.says(slot, DONE);
    let effects = d.act(Action::Trust {
        folder: "/private/tmp/app".into(),
        on: true,
    });
    let effects = d.answer(call(&effects, "trust /private/tmp/app true"), Ok(OK));
    assert!(brief(&effects).contains(&"close".to_string()), "{effects:?}");
}

#[test]
fn the_setup_opens_at_what_is_missing() {
    let mut d = Drive::new();
    let effects = d.on(Event::Started);
    let effects = d.answer(call(&effects, "query setup"), Ok(NO_KEY));
    assert_eq!(d.shell.page(), Page::Setup);
    assert_eq!(brief(&effects), ["show", "query providers"]);
    let providers = r#"{"providers":[{"name":"litellm","title":"LiteLLM","description":"","url":"","key":"missing","ask_url":true}]}"#;
    d.answer(call(&effects, "query providers"), Ok(providers));
    assert_eq!(d.shell.providers().len(), 1);
    // a message waits for it
    d.act(Action::Page(Page::Chat));
    assert_eq!(brief(&d.send(From::Island, "hello"))[0], "show");
    assert_eq!((d.shell.page(), d.shell.draft(None)), (Page::Setup, "hello"));
    assert!(d.shell.chats().is_empty());
    // with a key the models can be asked for
    let effects = d.act(Action::SetKey {
        provider: "litellm".into(),
        key: Secret::new("sk-test-1234".into()),
    });
    let effects = d.answer(call(&effects, "key litellm"), Ok(OK));
    assert_eq!(brief(&effects), ["query setup", "query providers"]);
    let effects = d.answer(call(&effects, "query setup"), Ok(NO_MODEL));
    assert_eq!(brief(&effects), ["query models"]);
    d.answer(call(&effects, "query models"), Err("cannot be reached"));
    assert_eq!(d.shell.setup_note(), Some("cannot be reached"));
    // opening the page tries again
    let effects = d.act(Action::Page(Page::Setup));
    let effects = d.answer(call(&effects, "query setup"), Ok(NO_MODEL));
    d.answer(
        call(&effects, "query models"),
        Ok(r#"{"models":["gpt-5","gpt-5-mini"]}"#),
    );
    assert_eq!(d.shell.models(), ["gpt-5", "gpt-5-mini"]);
    let effects = d.act(Action::SetModel { id: "gpt-5".into() });
    let effects = d.answer(call(&effects, "model gpt-5"), Ok("Model changed to gpt-5"));
    let effects = d.answer(call(&effects, "query setup"), Ok(SETUP));
    assert!(effects.is_empty(), "the models are known: {:?}", brief(&effects));
    assert_eq!(
        brief(&d.act(Action::Send { from: From::Island })),
        [format!("open new in {FOLDER}"), "message hello".into()]
    );
}

#[test]
fn the_models_of_the_last_provider_do_not_count() {
    let mut d = Drive::new();
    let effects = d.act(Action::Page(Page::Setup));
    let effects = d.answer(call(&effects, "query setup"), Ok(SETUP));
    let old = call(&effects, "query models");
    let effects = d.act(Action::SetProvider {
        name: "local".into(),
        url: String::new(),
    });
    let effects = d.answer(call(&effects, "provider local "), Ok("Provider changed to local"));
    d.answer(old, Ok(r#"{"models":["of the last one"]}"#));
    assert!(d.shell.models().is_empty());
    let effects = d.answer(call(&effects, "query setup"), Ok(SETUP));
    d.answer(call(&effects, "query models"), Ok(r#"{"models":["of this one"]}"#));
    assert_eq!(d.shell.models(), ["of this one"]);
}

#[test]
fn a_new_folder_is_for_new_chats() {
    let mut d = Drive::new();
    let slot = d.rested("a1");
    d.act(Action::SetFolder { path: "/other".into() });
    assert_eq!(d.shell.settings().folder, "/other");
    assert_eq!(d.chat(slot).cwd, FOLDER);
    assert_eq!(brief(&d.send(From::Island, "x")), ["open new in /other", "message x"]);
}

#[test]
fn asking_before_every_step_is_told_to_the_program() {
    let settings = Settings {
        folder: FOLDER.into(),
        every: true,
    };
    let mut shell = Shell::new(settings, WAJA.into());
    shell.on(
        Event::User(Action::Type {
            slot: None,
            text: "x".into(),
        }),
        0.0,
    );
    let effects = shell.on(Event::User(Action::Send { from: From::Window }), 0.0);
    assert!(brief(&effects).contains(&format!("open new in {FOLDER} every")));
}

#[test]
fn a_key_is_never_kept_nor_printed() {
    let mut d = Drive::new();
    let action = Action::SetKey {
        provider: "litellm".into(),
        key: Secret::new("sk-test-1234".into()),
    };
    let event = Event::User(action);
    let mut seen = format!("{event:?}");
    let effects = d.on(event);
    seen += &format!("{effects:?} {:?}", d.shell);
    let [
        Effect::Call {
            call,
            what: Call::Key { key, .. },
            ..
        },
    ] = &effects[..]
    else {
        panic!("one call: {effects:?}");
    };
    assert_eq!(key.reveal(), "sk-test-1234");
    let after = d.answer(*call, Err("The key is too long"));
    seen += &format!("{after:?} {:?}", d.shell);
    assert!(!seen.contains("1234"), "{seen}");
}

// ---- names, deletion and the terminal ----

#[test]
fn a_chat_that_is_not_open_is_renamed_by_a_command_of_its_own() {
    let mut d = Drive::new();
    d.started(vec![item("a1", "One", "/work", false)]);
    let rename = |title: &str| Action::Rename {
        chat: "a1".into(),
        title: title.into(),
    };
    for title in ["one\ntwo".to_string(), "x".repeat(81)] {
        assert!(d.act(rename(&title)).is_empty());
        assert!(d.shell.list_note().is_some());
    }
    let effects = d.act(rename("First"));
    assert_eq!(d.shell.list_note(), None);
    let effects = d.answer(call(&effects, "rename a1 First"), Ok(OK));
    assert_eq!(brief(&effects), ["query chats"]);
}

#[test]
fn a_program_stays_until_it_has_given_the_name() {
    let mut d = Drive::new();
    let slot = d.rested("a1");
    let renamed = d.act(Action::Rename {
        chat: "a1".into(),
        title: "First".into(),
    });
    let number = command(&renamed, "chat rename a1 First");
    let effects = d.act(Action::SetModel { id: "m".into() });
    let effects = d.answer(call(&effects, "model m"), Ok("Changed"));
    assert_eq!(brief(&effects), ["query setup"]);
    assert!(d.wait(700.0).is_empty());
    let reply = format!(r#"{{"reply":{{"id":{number},"output":"","code":0}}}}"#);
    assert_eq!(brief(&d.says(slot, &reply)), ["query chats", "close"]);
}

#[test]
fn a_name_that_waja_refuses_is_told_in_the_chat() {
    let mut d = Drive::new();
    let slot = d.rested("a1");
    let effects = d.act(Action::Rename {
        chat: "a1".into(),
        title: " ".into(),
    });
    let Effect::Send { message, .. } = &effects[0] else {
        panic!("a command: {effects:?}");
    };
    let waja_protocol::ToWaja::Command { id, .. } = message else {
        panic!("a command: {message:?}");
    };
    let reply = format!(r#"{{"reply":{{"id":{id},"output":"Error: A chat needs a name\n","code":1}}}}"#);
    assert!(d.says(slot, &reply).is_empty());
    assert_eq!(d.chat(slot).note.as_deref(), Some("A chat needs a name"));
}

#[test]
fn a_chat_is_deleted_once_its_program_is_gone() {
    let mut d = Drive::new();
    d.started(vec![item("a1", "One", FOLDER, false)]);
    let slot = d.working("a1");
    d.send(From::Window, "more");
    let delete = || Action::Delete { chat: "a1".into() };
    assert_eq!(brief(&d.act(delete())), ["close"]);
    assert_eq!(d.chat(slot).work, Work::Stopping);
    // nothing more is done with it
    assert!(d.act(delete()).is_empty());
    assert!(d.send(From::Window, "wait").is_empty());
    assert!(!d.shell.writable(slot));
    let effects = d.gone(slot, None);
    assert_eq!(brief(&effects), ["delete a1"]);
    assert!(d.act(delete()).is_empty());
    assert!(d.act(Action::GoOn { slot }).is_empty());
    assert!(d.act(Action::ToTerminal { slot }).is_empty());
    let effects = d.answer(call(&effects, "delete a1"), Ok(OK));
    assert_eq!(brief(&effects), ["query chats"]);
    assert!(d.shell.chat(slot).is_none() && d.shell.list().is_empty());
    assert_eq!(d.shell.shown(), None);
}

#[test]
fn a_deletion_that_left_files_is_told_and_one_that_failed_leaves_the_chat() {
    let mut d = Drive::new();
    d.started(vec![
        item("a1", "One", "/work", false),
        item("b2", "Two", "/work", false),
    ]);
    let (slot, _) = d.pick("b2");
    let delete = |id: &str| Action::Delete { chat: id.into() };
    let effects = d.act(delete("a1"));
    assert_eq!(brief(&effects), ["delete a1"], "no program, nothing to wait for");
    let left = "The chat a1 is deleted, but /x stays";
    let effects = d.answer(call(&effects, "delete a1"), Err(left));
    assert_eq!(d.shell.list_note(), Some(left));
    let ids: Vec<&str> = d.shell.list().iter().map(|item| item.id.as_str()).collect();
    assert_eq!(ids, ["b2"]);
    d.answer(
        call(&effects, "query chats"),
        Ok(&chats(vec![item("b2", "Two", "/work", false)])),
    );
    assert_eq!(d.shell.list_note(), Some(left), "until something else is done");
    let effects = d.act(delete("b2"));
    let why = "The chat b2 is open in another session";
    assert!(d.answer(call(&effects, "delete b2"), Err(why)).is_empty());
    assert_eq!(d.chat(slot).note.as_deref(), Some(why));
    assert_eq!(d.shell.list().len(), 1);
    assert!(d.shell.writable(slot));
}

#[test]
fn a_chat_goes_to_the_terminal_once_its_program_is_gone() {
    let mut d = Drive::new();
    d.act(Action::NewChat {
        from: From::Window,
        cwd: Some("/work/it's here".into()),
    });
    let slot = opened(&d.send(From::Window, "hi"));
    assert!(
        d.act(Action::ToTerminal { slot }).is_empty(),
        "waja has not told its id"
    );
    d.says(slot, &session("a1"));
    d.says(slot, r#"{"turn":{"why":"message"}}"#);
    assert_eq!(brief(&d.act(Action::ToTerminal { slot })), ["ask to terminal"]);
    assert!(
        matches!(d.chat(slot).work, Work::Busy { .. }),
        "it goes on until the user says so"
    );
    assert_eq!(brief(&d.act(Action::ToTerminalNow { slot })), ["close"]);
    let copy = format!(r"copy cd '/work/it'\''s here' && '{WAJA}' resume a1");
    assert_eq!(brief(&d.gone(slot, None)), ["query chats", copy.as_str()]);
    assert_eq!(d.chat(slot).trouble, None, "the app asked for it");
    assert!(d.chat(slot).broken, "the turn did not come to its end");
    assert_eq!(
        brief(&d.act(Action::ToTerminal { slot })),
        [copy],
        "no program, no wait"
    );
}

#[test]
fn quotes_in_the_place_of_waja_are_written_too() {
    let settings = Settings {
        folder: "/w".into(),
        every: false,
    };
    let mut d = Drive {
        shell: Shell::new(settings, "/My 'Apps'/waja".into()),
        now: 0.0,
    };
    let slot = d.rested("a1");
    assert_eq!(brief(&d.act(Action::ToTerminal { slot })), ["close"]);
    let copy = r"copy cd '/w' && '/My '\''Apps'\''/waja' resume a1";
    assert_eq!(brief(&d.gone(slot, None)), [copy]);
}

#[test]
fn what_was_said_in_the_terminal_is_there_when_the_user_comes_back() {
    let mut d = Drive::new();
    let slot = d.rested("a1");
    d.act(Action::ToTerminal { slot });
    d.gone(slot, None);
    let (_, effects) = d.pick("a1");
    d.answer(
        call(&effects, "query chat a1"),
        Ok(&transcript("a1", &["begin a1", "there"])),
    );
    assert_eq!(d.sent(slot), [("begin a1", Sent::Read), ("there", Sent::Read)]);
    assert!(
        !brief(&d.pick("a1").1).contains(&"query chat a1".to_string()),
        "it is known again"
    );
}

// ---- the end ----

#[test]
fn quitting_asks_when_something_works() {
    let mut d = Drive::new();
    let (a, b, c) = (d.working("a1"), d.working("b2"), d.rested("c3"));
    assert_eq!(brief(&d.act(Action::AskQuit)), ["ask quit 2"]);
    assert!(matches!(d.chat(a).work, Work::Busy { .. }));
    let effects = d.act(Action::Quit);
    assert_eq!(brief(&effects), ["close", "close", "close"]);
    assert!(d.act(Action::Quit).is_empty());
    assert!(d.send(From::Window, "more").is_empty(), "nothing begins any more");
    assert!(d.wait(1000.0).is_empty());
    assert!(d.gone(b, None).is_empty());
    assert!(d.says(a, DONE).is_empty());
    assert!(d.gone(c, None).is_empty());
    assert_eq!(brief(&d.gone(a, None)), ["quit"]);
    assert!(d.on(Event::Tick).is_empty(), "it is said once");

    let mut d = Drive::new();
    assert_eq!(brief(&d.act(Action::AskQuit)), ["quit"], "nothing is open");
    let mut d = Drive::new();
    let slot = d.rested("a1");
    assert_eq!(brief(&d.act(Action::AskQuit)), ["close"], "nothing works");
    assert_eq!(brief(&d.gone(slot, None)), ["quit"]);
}

#[test]
fn quitting_drops_what_waits_for_a_program_to_end() {
    let mut d = Drive::new();
    let slot = d.rested("a1");
    d.act(Action::ToTerminal { slot });
    d.send(From::Window, "more");
    assert_eq!(brief(&d.act(Action::AskQuit)), ["ask quit 1"], "it is about to begin");
    assert!(d.act(Action::Quit).is_empty(), "it is closing already");
    assert_eq!(d.sent(slot)[1], ("more", Sent::Lost));
    let effects = brief(&d.gone(slot, None));
    assert_eq!(effects.len(), 2);
    assert!(effects[0].starts_with("copy "), "{effects:?}");
    assert_eq!(effects[1], "quit");
}

#[test]
fn pages_are_shown() {
    let mut d = Drive::new();
    assert_eq!(brief(&d.act(Action::Page(Page::Needs))), ["show"]);
    assert_eq!(d.shell.page(), Page::Needs);
    d.started(vec![item("a1", "One", "/work", false)]);
    d.pick("a1");
    assert_eq!(d.shell.page(), Page::Chat);
    assert!(
        d.act(Action::Pick { chat: "zz".into() }).is_empty(),
        "there is no such chat"
    );
}

// ---- with a port ----

/// Does what the shell asks for with the demo, until nothing is left to do.
struct Hosted {
    d: Drive,
    links: BTreeMap<Slot, Box<dyn Link>>,
    sends: mpsc::Sender<Event>,
    events: mpsc::Receiver<Event>,
}

impl Hosted {
    fn new() -> Hosted {
        let (sends, events) = mpsc::channel();
        Hosted {
            d: Drive::new(),
            links: BTreeMap::new(),
            sends,
            events,
        }
    }

    fn on(&mut self, event: Event) {
        let mut effects = self.d.on(event);
        loop {
            for effect in effects {
                self.host(effect);
            }
            let Ok(event) = self.events.try_recv() else { return };
            effects = self.d.on(event);
        }
    }

    fn host(&mut self, effect: Effect) {
        match effect {
            Effect::Open { slot, open } => {
                let sends = std::sync::Mutex::new(self.sends.clone());
                let sink = move |what| sends.lock().unwrap().send(Event::Incoming { slot, what }).unwrap();
                let link = Demo.open(open, std::sync::Arc::new(sink)).expect("the demo opens");
                self.links.insert(slot, link);
            }
            Effect::Send { slot, message } => self.links[&slot].send(&message),
            Effect::Close { slot } => self.links[&slot].close(),
            Effect::Call { call, what, cwd } => {
                let sends = self.sends.clone();
                let done = move |result| sends.send(Event::Called { call, result }).unwrap();
                Demo.call(what, &cwd, Box::new(done));
            }
            _ => {}
        }
    }
}

#[test]
fn the_demo_goes_through_the_shell() {
    let mut h = Hosted::new();
    h.on(Event::Started);
    assert_eq!(h.d.shell.list().len(), 2);
    // a saved chat plays two sessions, with questions, a queue and a refusal
    h.on(Event::User(Action::Pick {
        chat: "p0q8w7e6rt".into(),
    }));
    let slot = h.d.shell.shown().unwrap();
    let last = |h: &Hosted| match h.d.chat(slot).items.last() {
        Some(Item::Assistant { text, whole: true }) => text.clone(),
        _ => String::new(),
    };
    let mut asked = 0;
    for round in 0..20 {
        if last(&h) == "มีไฟล์เดียวครับ" {
            break;
        }
        assert!(round < 19, "the second session comes to its end");
        if let Some(ask) = h.d.chat(slot).asks.first() {
            asked += 1;
            let allow = if ask.what.id == 2 { Allow::No } else { Allow::Once };
            let ask = ask.what.id;
            h.on(Event::User(Action::Answer { slot, ask, allow }));
        } else {
            h.on(Event::User(Action::Type {
                slot: Some(slot),
                text: "go".into(),
            }));
            h.on(Event::User(Action::Send { from: From::Window }));
        }
    }
    assert_eq!(asked, 5);
    let chat = h.d.chat(slot);
    assert_eq!(chat.id.as_deref(), Some("cbikc7qezr"), "the second session is taken in");
    assert_eq!(chat.work, Work::Idle);
    let steps = chat.items.iter().filter(|item| matches!(item, Item::Step { .. }));
    assert_eq!(
        steps.count(),
        9,
        "one of the past, seven, and one of the second session"
    );
    assert_eq!(chat.trouble, None);
    let what = Incoming::Gone { said: None };
    h.on(Event::Incoming { slot, what });
    assert!(!h.d.chat(slot).works());
}
