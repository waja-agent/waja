use std::collections::BTreeMap;
use std::sync::mpsc;

use waja_app::chat::{From, Item, Sent, Slot, Trouble, Work};
use waja_app::demo::Demo;
use waja_app::port::{Call, Incoming, Link, Port, Secret};
use waja_app::shell::{Action, Effect, Event, Page, Settings, Shell};
use waja_app::words;
use waja_protocol::{self as protocol, Allow, Query, Transcript, encode_query};

use crate::drive::{
    DONE, Drive, FOLDER, NO_KEY, NO_MODEL, NOTHING, OK, SERVER, SETUP, TURN, WAJA, brief, call, chats, command, item,
    opened, reply, session, transcript,
};

// ---- the beginning, and where a message goes ----

#[test]
fn the_app_asks_what_there_is() {
    let mut d = Drive::new();
    let effects = d.on(Event::Started);
    assert_eq!(
        brief(&effects),
        ["query setup", "query chats", "query agents", "query schedules"]
    );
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
    // it is tried once more, and then the message goes out all the same
    let effects = d.send(From::Window, "y");
    assert_eq!(brief(&effects), ["query chat a1"]);
    let effects = d.answer(call(&effects, "query chat a1"), Err("messages.jsonl: broken"));
    assert_eq!(brief(&effects), ["open a1 in /work", "message y"]);
    d.says(slot, &session("a1"));
    d.says(slot, r#"{"turn":{"why":"message"}}"#);
    assert_eq!(
        brief(&d.pick("a1").1),
        ["show", "query folder"],
        "not while it works: it would be there twice"
    );
    let effects = d.says(slot, DONE);
    assert_eq!(brief(&effects), ["query chats", "query chat a1"]);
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
fn every_new_setting_is_for_the_next_program() {
    for (action, word) in settings() {
        let mut d = Drive::new();
        let slot = d.rested("a1");
        let effects = d.act(action);
        let answer = if word.starts_with("key") { OK } else { "Changed\n" };
        let effects = d.answer(call(&effects, word), Ok(answer));
        assert_eq!(brief(&effects), ["query setup", "command terminals"], "{word}");
        assert_eq!(brief(&d.says(slot, &reply(&effects, "terminals", NOTHING))), ["close"]);
        d.gone(slot, None);
        d.send(From::Window, "go on");
        d.says(slot, TURN);
        assert_eq!(brief(&d.says(slot, DONE)), ["query chats"], "it is renewed once");
    }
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
    assert!(
        brief(&effects).contains(&"command terminals".to_string()),
        "{effects:?}"
    );
}

/// The field for a message shows it, so it does not wait for the page of the setup.
#[test]
fn the_name_of_the_provider_is_asked_for_once() {
    let mut d = Drive::new();
    let effects = d.on(Event::Started);
    let effects = d.answer(call(&effects, "query setup"), Ok(SETUP));
    assert_eq!(brief(&effects), ["query providers"]);
    let providers = r#"{"providers":[{"name":"litellm","title":"LiteLLM","description":"","url":"","key":"missing","ask_url":true}]}"#;
    d.answer(call(&effects, "query providers"), Ok(providers));
    let effects = d.act(Action::Page(Page::Setup));
    let effects = d.answer(call(&effects, "query setup"), Ok(SETUP));
    assert!(!brief(&effects).contains(&"query providers".to_string()));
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
    let effects = d.send(From::Island, "hello");
    d.answer(call(&effects, "query setup"), Ok(NO_KEY));
    assert_eq!((d.shell.page(), d.shell.island_draft()), (Page::Setup, "hello"));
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
    let first = d.answer(call(&effects, "query setup"), Ok(SETUP));
    d.answer(call(&first, "query models"), Err("local cannot be reached"));
    assert_eq!(d.shell.setup_note(), Some("local cannot be reached"));
    let effects = d.act(Action::SetProvider {
        name: "ollama".into(),
        url: String::new(),
    });
    let effects = d.answer(call(&effects, "provider ollama "), Ok("Provider changed to ollama"));
    assert_eq!(d.shell.setup_note(), None, "that was about another provider");
    let effects = d.answer(call(&effects, "query setup"), Ok(SETUP));
    d.answer(call(&effects, "query models"), Ok(r#"{"models":["of this one"]}"#));
    assert_eq!(d.shell.models(), ["of this one"]);
}

#[test]
fn a_new_folder_is_for_new_chats() {
    let mut d = Drive::new();
    let slot = d.rested("a1");
    d.moves("/other");
    assert_eq!(d.shell.settings().folder, "/other");
    assert_eq!(d.chat(slot).cwd, FOLDER);
    assert_eq!(brief(&d.send(From::Island, "x")), ["open new in /other", "message x"]);
}

#[test]
fn asking_before_every_step_is_told_to_the_program() {
    let settings = Settings {
        language: waja_app::language::Language::Thai,
        folder: FOLDER.into(),
        compact_at: None,
        efforts: Default::default(),
        background: Default::default(),
        every: true,
        allow_all_full_access: false,
        knows_apps: false,
        permissions: Default::default(),
        made: true,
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
    assert_eq!(brief(&d.says(slot, &reply)), ["query chats", "command terminals"]);
}

#[test]
fn a_name_that_waja_refuses_is_told_in_the_chat() {
    let mut d = Drive::new();
    let slot = d.rested("a1");
    let effects = d.act(Action::Rename {
        chat: "a1".into(),
        title: "a\tb".into(),
    });
    let Effect::Send { message, .. } = &effects[0] else {
        panic!("a command: {effects:?}");
    };
    let waja_protocol::ToWaja::Command { id, .. } = message else {
        panic!("a command: {message:?}");
    };
    let reply = format!(r#"{{"reply":{{"id":{id},"output":"Error: No control characters\n","code":1}}}}"#);
    assert!(d.says(slot, &reply).is_empty());
    assert_eq!(d.chat(slot).note.as_deref(), Some("No control characters"));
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
    d.says(slot, r#"{"delta":{"text":"I will"}}"#);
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
        language: waja_app::language::Language::Thai,
        folder: "/w".into(),
        compact_at: None,
        efforts: Default::default(),
        background: Default::default(),
        every: false,
        allow_all_full_access: false,
        knows_apps: false,
        permissions: Default::default(),
        made: true,
    };
    let mut d = Drive {
        last_call: 0,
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
    let asked = d.act(Action::AskQuit);
    assert_eq!(
        brief(&asked),
        ["command terminals"],
        "the one that rests may have left something"
    );
    assert_eq!(brief(&d.says(c, &reply(&asked, "terminals", NOTHING))), ["ask quit 2"]);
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
    let asked = d.act(Action::AskQuit);
    let effects = d.says(slot, &reply(&asked, "terminals", NOTHING));
    assert_eq!(brief(&effects), ["close"], "nothing works");
    assert_eq!(brief(&d.gone(slot, None)), ["quit"]);
}

/// A chat whose turn is over, and in which a server runs on.
fn leaves_open(d: &mut Drive, id: &str) -> Slot {
    let slot = d.working(id);
    d.says(
        slot,
        r#"{"step":{"id":1,"state":"running","tool":"terminal","text":"npm start"}}
           {"step":{"id":1,"state":"open","took":5.0,"output":"listening"}}"#,
    );
    d.says(slot, DONE);
    slot
}

#[test]
fn quitting_asks_when_something_was_left_running() {
    for (output, told) in [(SERVER, "ask quit 0 and what is open"), (NOTHING, "close")] {
        let mut d = Drive::new();
        let slot = leaves_open(&mut d, "a1");
        let asked = d.act(Action::AskQuit);
        assert_eq!(brief(&asked), ["command terminals"]);
        assert!(d.act(Action::AskQuit).is_empty(), "it is asked once");
        let effects = d.says(slot, &reply(&asked, "terminals", output));
        assert_eq!(brief(&effects), [told]);
        assert!(d.wait(5.0).is_empty(), "and so are they");
    }
    // a program that does not answer is not waited for longer than a second
    let mut d = Drive::new();
    let slot = leaves_open(&mut d, "a1");
    d.act(Action::AskQuit);
    assert_eq!(d.shell.until(), Some(d.now + 1.0));
    assert!(d.wait(0.9).is_empty());
    assert_eq!(brief(&d.wait(0.2)), ["ask quit 0 and what is open"]);
    assert_eq!(brief(&d.act(Action::Quit)), ["close"]);
    assert_eq!(brief(&d.gone(slot, None)), ["quit"]);
    // nor is one of which nothing is known
    let mut d = Drive::new();
    d.rested("a1");
    d.act(Action::AskQuit);
    assert_eq!(brief(&d.wait(1.1)), ["close"]);
    // what is left there is not known of one that has ended
    let mut d = Drive::new();
    let slot = leaves_open(&mut d, "a1");
    d.act(Action::AskQuit);
    assert_eq!(brief(&d.gone(slot, None)), ["quit"]);
    // work and something that runs on, each in its chat
    let mut d = Drive::new();
    let slot = leaves_open(&mut d, "a1");
    d.working("b2");
    let asked = d.act(Action::AskQuit);
    let effects = d.says(slot, &reply(&asked, "terminals", SERVER));
    assert_eq!(brief(&effects), ["ask quit 1 and what is open"]);
}

/// It stays with old settings because something runs there.
#[test]
fn a_program_that_was_kept_is_not_ended_without_a_word() {
    let mut d = Drive::new();
    let slot = d.rested("a1");
    d.act(Action::SetModel { id: "other".into() });
    let effects = d.answer(d.last_call, Ok("Model changed to other"));
    d.says(slot, &reply(&effects, "terminals", SERVER));
    assert!(d.chat(slot).has_old_settings() && d.chat(slot).leaves_open());
    assert_eq!(brief(&d.act(Action::ToTerminal { slot })), ["ask to terminal"]);
    let asked = d.act(Action::AskQuit);
    let effects = d.says(slot, &reply(&asked, "terminals", SERVER));
    assert_eq!(brief(&effects), ["ask quit 0 and what is open"]);
    assert_eq!(brief(&d.act(Action::ToTerminalNow { slot })), ["close"]);
}

// ---- after a start ----

/// What `waja` has kept ends with what no answer followed: the app was ended in the middle of it.
#[test]
fn work_that_was_broken_off_can_be_gone_on_with_after_a_start() {
    let user = |text: &str| protocol::Item::User { text: text.into() };
    let said = |text: &str| protocol::Item::Assistant {
        text: text.into(),
        samples: vec![],
        worked_ms: None,
    };
    let step = || protocol::Item::Step {
        tool: "terminal".into(),
        text: "sleep 60".into(),
        state: protocol::StepState::Unknown,
        output: String::new(),
        calls: vec![],
        diff: String::new(),
        turn: String::new(),
        about: None,
        plan: None,
    };
    for (items, broken) in [
        (vec![user("go")], true),
        (vec![user("go"), step()], true),
        (vec![user("go"), said("I look"), step()], true),
        (vec![user("go"), step(), said("done")], false),
        (vec![], false),
    ] {
        let mut d = Drive::new();
        d.started(vec![item("a1", "One", FOLDER, false)]);
        let (slot, asked) = d.pick("a1");
        let told = encode_query(&Query::Chat(Transcript {
            limit: None,
            id: "a1".into(),
            title: "One".into(),
            cwd: FOLDER.into(),
            items: items.clone(),
            undone: Default::default(),
            context: vec![],
        }));
        d.answer(call(&asked, "query chat a1"), Ok(&told));
        assert_eq!(d.chat(slot).broken, broken, "{items:?}");
        let goes = d.act(Action::GoOn { slot });
        assert_eq!(brief(&goes), [format!("open a1 in {FOLDER}"), "continue".to_string()]);
        d.says(slot, &session("a1"));
        d.says(slot, r#"{"turn":{"why":"continue"}}"#);
        assert!(!d.chat(slot).broken, "it goes on");
    }
}

/// Nothing works and nobody has asked for anything: the window comes by itself and says why, once.
#[test]
fn a_first_start_that_fails_is_told() {
    let mut d = Drive::new();
    let asked = d.on(Event::Started);
    let effects = d.answer(call(&asked, "query setup"), Err("config.json: expected value"));
    assert!(brief(&effects).contains(&"show".to_string()), "{:?}", brief(&effects));
    assert_eq!(d.shell.page(), Page::Setup);
    assert_eq!(d.shell.unknown(), Some("config.json: expected value"));
    d.act(Action::Page(Page::Chat));
    let asked = d.wait(6.0);
    let effects = d.answer(call(&asked, "query setup"), Err("config.json: expected value"));
    assert_eq!(d.shell.page(), Page::Chat, "they have seen it");
    assert!(!brief(&effects).contains(&"show".to_string()));

    // it was a passing thing, and they did nothing: the chat comes
    let mut d = Drive::new();
    let asked = d.on(Event::Started);
    d.answer(call(&asked, "query setup"), Err("waja did not answer"));
    let asked = d.wait(6.0);
    d.answer(call(&asked, "query setup"), Ok(SETUP));
    assert_eq!(d.shell.page(), Page::Chat);
    // one that was told before is told in its place
    d.act(Action::Page(Page::Setup));
    d.act(Action::Page(Page::Chat));
    d.answer(d.last_call, Err("waja did not answer"));
    assert_eq!(d.shell.page(), Page::Chat);
}

#[test]
fn quitting_drops_what_waits_for_a_program_to_end() {
    let mut d = Drive::new();
    let slot = d.rested("a1");
    let asked = d.wait(600.0);
    d.says(slot, &reply(&asked, "terminals", NOTHING));
    d.send(From::Window, "more");
    assert_eq!(brief(&d.act(Action::AskQuit)), ["ask quit 1"], "it is about to begin");
    assert!(d.act(Action::Quit).is_empty(), "it is closing already");
    assert_eq!(d.sent(slot)[1], ("more", Sent::Lost));
    assert_eq!(brief(&d.gone(slot, None)), ["quit"]);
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
            let ask = ask.id;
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
    let states = chat
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Step { state, .. } => Some(*state),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(
        states.len(),
        12,
        "one saved step, ten in the first session and one in the second"
    );
    assert_eq!(states[10], protocol::StepState::Stopped, "the interrupted sleep");
    for state in [
        protocol::StepState::Blocked,
        protocol::StepState::Skipped,
        protocol::StepState::Partial,
        protocol::StepState::Failed,
    ] {
        assert!(states.contains(&state));
    }
    assert_eq!(chat.trouble, None);
    let what = Incoming::Gone { said: None };
    h.on(Event::Incoming { slot, what });
    assert!(!h.d.chat(slot).works());
}

// ---- when to wake up ----

/// Checks that a tick does nothing before the time that is told, and something at that time.
fn ticks(d: &mut Drive) -> Option<(f64, Vec<String>)> {
    let state = |d: &Drive| format!("{:?}", d.shell);
    let (now, before) = (d.now, state(d));
    let until = d.shell.until();
    let last = until.unwrap_or(now + 100_000.0);
    for time in [now, now + (last - now) / 2.0, last.next_down()] {
        d.now = time;
        assert!(d.on(Event::Tick).is_empty(), "at {time} of {until:?}");
        assert_eq!(state(d), before, "at {time} of {until:?}");
    }
    d.now = until.unwrap_or(now);
    let effects = d.on(Event::Tick);
    assert_eq!(state(d) != before, until.is_some(), "at {until:?}");
    until.map(|until| (until - now, brief(&effects)))
}

#[test]
fn a_tick_is_needed_only_when_it_does_something() {
    for tenths in 0..50 {
        let mut d = Drive::new();
        d.now = 1000.0 + f64::from(tenths) / 10.0; // sums of such numbers are rounded
        let near = |found: Option<(f64, Vec<String>)>, seconds: f64, wanted: &[&str]| {
            let (after, effects) = found.expect("there is something to do");
            assert!((after - seconds).abs() < 0.001, "{after}");
            assert_eq!(effects, wanted);
        };
        assert_eq!(ticks(&mut d), None, "nothing has begun");
        let effects = d.on(Event::Started);
        d.answer(call(&effects, "query setup"), Ok(SETUP));
        d.answer(call(&effects, "query chats"), Err("no such luck"));
        near(ticks(&mut d), 5.0, &["query chats"]);
        assert_eq!(ticks(&mut d), None, "its answer is waited for");
        d.answer(d.last_call, Ok(&chats(vec![])));
        assert_eq!(ticks(&mut d), None);

        let slot = d.working("a1");
        assert_eq!(ticks(&mut d), None, "work goes on without a tick");
        d.says(slot, DONE);
        near(ticks(&mut d), 600.0, &["command terminals"]);
        near(ticks(&mut d), 60.0, &["command terminals"]);
        // it is asked whether it can go, for another model, and does not answer
        d.act(Action::SetModel { id: "other".into() });
        d.answer(d.last_call, Ok("Model changed to other"));
        near(ticks(&mut d), 10.0, &[]);
        d.act(Action::AskQuit);
        d.gone(slot, None);
        assert_eq!(ticks(&mut d), None);
    }
}

#[test]
fn a_pick_that_waits_for_another_chat_is_a_reason_to_wake_up() {
    let mut d = Drive::new();
    d.started(vec![item("b1", "Saved", "/work", true)]);
    d.send(From::Window, "hello");
    d.act(Action::Pick { chat: "b1".into() });
    let found = ticks(&mut d).expect("somebody waits");
    assert!((found.0 - 3.0).abs() < 0.001, "{found:?}");
    assert_eq!(d.shell.until(), None);
}

#[test]
fn sidebar_move_releases_only_an_idle_program_then_resumes_in_the_new_folder() {
    for answer in [NOTHING, SERVER] {
        let mut d = Drive::new();
        let slot = d.working("a1");
        let action = || Action::Move {
            chat: "a1".into(),
            folder: "/work/Other".into(),
        };
        let list = chats(vec![item("a1", "Today", FOLDER, false)]);
        d.answer(d.last_call, Ok(&list));
        assert!(d.act(action()).is_empty());
        assert!(d.chat(slot).works());
        let refresh = call(&d.says(slot, DONE), "query chats");
        d.answer(refresh, Ok(&list));
        let check = d.act(action());
        let result = d.says(slot, &reply(&check, "terminals", answer));
        if answer == SERVER {
            assert!(result.is_empty());
            assert_eq!(d.chat(slot).cwd, FOLDER);
            assert!(d.shell.writable(slot));
            continue;
        }
        assert!(result.iter().any(|e| matches!(e, Effect::Close { .. })));
        let number = call(&d.gone(slot, None), "move a1");
        assert!(!d.shell.writable(slot));
        d.answer(number, Ok(OK));
        assert_eq!(d.chat(slot).cwd, "/work/Other");
        let effects = d.send(From::Window, "continue");
        assert!(
            effects.iter().any(
                |e| matches!(e,Effect::Open {open,..} if open.cwd == "/work/Other" && open.chat.as_deref()==Some("a1"))
            ),
            "{:?}",
            brief(&effects)
        );
    }
}
