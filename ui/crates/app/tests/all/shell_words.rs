//! No words of the user get lost: they are in a draft, in the list of a chat that can be reached, or
//! on their way. And what failed is asked again.

use waja_app::chat::{From, Sent, Slot, Trouble};
use waja_app::shell::{Action, Closed, Effect, Event, Page};
use waja_app::words;
use waja_protocol::{Compose, Mode};

use crate::drive::{DONE, Drive, FOLDER, NO_MODEL, OK, SETUP, TURN, brief, call, chats, item, kept, opened, session};

/// The chats that the screens have to show beside the list.
fn unlisted(d: &Drive) -> Vec<Slot> {
    d.shell.unlisted().iter().map(|chat| chat.slot).collect()
}

// ---- a chat that waja does not know ----

#[test]
fn a_chat_whose_program_did_not_start_can_be_reached() {
    let mut d = Drive::new();
    d.started(vec![item("b2", "Two", "/work", false)]);
    let slot = opened(&d.send(From::Window, "hello"));
    d.gone(slot, Some("cannot open the folder"));
    d.pick("b2");
    assert_ne!(d.shell.shown(), Some(slot));
    assert_eq!(unlisted(&d), [slot], "it is in no list, so the screens are told of it");
    let effects = d.act(Action::Show { slot });
    assert_eq!(brief(&effects), ["show", "query folder"]);
    assert_eq!((d.shell.shown(), d.shell.page()), (Some(slot), Page::Chat));
    assert_eq!(d.sent(slot), [("hello", Sent::Lost)]);
    // it may have been the folder
    let path = "/work/app".to_string();
    let effects = d.act(Action::SetChatFolder { slot, path });
    assert_eq!(brief(&effects), ["query folder"]);
    let id = d.number(slot, "hello");
    assert_eq!(
        brief(&d.act(Action::SendAgain { slot, id })),
        ["open new in /work/app", "message hello"]
    );
    // a chat that waja has stays where it is
    d.says(slot, &session("a1"));
    let path = "/else".to_string();
    assert!(d.act(Action::SetChatFolder { slot, path }).is_empty());
    assert_eq!(d.chat(slot).cwd, "/work/app");
    d.says(slot, TURN);
    let effects = d.says(slot, DONE);
    assert_eq!(unlisted(&d), [slot], "until the list has it");
    let both = vec![
        item("a1", "hello", "/work/app", true),
        item("b2", "Two", "/work", false),
    ];
    d.answer(call(&effects, "query chats"), Ok(&chats(both)));
    assert!(unlisted(&d).is_empty());
}

#[test]
fn a_chat_that_was_only_typed_in_can_be_reached() {
    let mut d = Drive::new();
    d.started(vec![item("b2", "Two", "/work", false)]);
    d.act(Action::NewChat {
        from: From::Window,
        cwd: None,
    });
    let slot = d.shell.shown().unwrap();
    assert!(unlisted(&d).is_empty(), "there is nothing in it");
    d.types(From::Window, "half a tho");
    d.pick("b2");
    assert_eq!(unlisted(&d), [slot]);
    // another new chat is another one
    d.act(Action::NewChat {
        from: From::Window,
        cwd: None,
    });
    let new = d.shell.shown();
    assert_ne!(new, Some(slot));
    assert_eq!(d.shell.draft(new), "");
    d.act(Action::Show { slot });
    assert_eq!(d.shell.draft(d.shell.shown()), "half a tho");
    assert!(d.act(Action::Show { slot: 7 }).is_empty(), "there is no such chat");
    assert_eq!(d.shell.shown(), Some(slot));
}

#[test]
fn a_chat_that_somebody_took_away_begins_anew() {
    let mut d = Drive::new();
    let slot = d.rested("a1");
    d.gone(slot, None);
    d.send(From::Window, "more");
    d.gone(slot, Some("No chat with the id 'a1'"));
    assert_eq!(d.sent(slot)[1], ("more", Sent::Lost));
    assert_eq!(
        d.chat(slot).trouble,
        Some(Trouble::Said("No chat with the id 'a1'".into()))
    );
    assert!(
        d.act(Action::GoOn { slot }).is_empty(),
        "there is nothing to go on with"
    );
    let id = d.number(slot, "more");
    assert_eq!(
        brief(&d.act(Action::SendAgain { slot, id })),
        [format!("open new in {FOLDER}"), "message more".into()]
    );
}

#[test]
fn a_chat_in_which_no_turn_began_is_the_same_chat() {
    let mut d = Drive::new();
    let slot = opened(&d.send(From::Window, "far too long"));
    d.says(slot, &session("a1"));
    d.says(slot, r#"{"bad":{"text":"Line too long"}}"#);
    d.gone(slot, None);
    let effects = brief(&d.send(From::Window, "short"));
    assert_eq!(
        effects[0],
        format!("open a1 in {FOLDER}"),
        "waja keeps it from its start"
    );
}

#[test]
fn a_chat_is_never_there_twice() {
    let mut d = Drive::new();
    d.started(vec![]);
    let slot = opened(&d.send(From::Window, "hello"));
    // the list overtakes the program, which has told its id but was not heard yet
    let list = vec![item("a1", "hello", FOLDER, true), item("b2", "Two", "/work", false)];
    let asked = d.moves(FOLDER);
    d.answer(call(&asked, "query chats"), Ok(&chats(list)));
    d.act(Action::Page(Page::Needs));
    let pick = |id: &str| Action::Pick { chat: id.into() };
    assert!(d.act(pick("a1")).is_empty(), "it may be the one that has no id yet");
    assert_eq!(d.shell.chats().len(), 1);
    let effects = d.says(slot, &session("a1"));
    assert!(brief(&effects).contains(&"show".to_string()));
    assert_eq!((d.shell.chats().len(), d.shell.shown()), (1, Some(slot)));
    assert_eq!(d.shell.page(), Page::Chat);
    d.act(pick("b2"));
    d.act(pick("a1"));
    assert_eq!(d.shell.shown(), Some(slot));
    // who has gone on to another chat by then stays there
    let new = opened(&{
        d.act(Action::NewChat {
            from: From::Window,
            cwd: None,
        });
        d.send(From::Window, "another")
    });
    let effects = d.moves(FOLDER);
    d.answer(
        call(&effects, "query chats"),
        Ok(&chats(vec![item("c3", "another", FOLDER, true)])),
    );
    d.act(pick("c3"));
    d.act(Action::Show { slot });
    d.says(new, &session("c3"));
    assert_eq!(d.shell.shown(), Some(slot));
}

#[test]
fn a_chat_is_shown_although_another_one_hangs_at_its_start() {
    let mut d = Drive::new();
    d.started(vec![item("b2", "Two", "/work", true)]);
    let slot = opened(&d.send(From::Window, "hello")); // and nothing is heard of it
    let pick = || Action::Pick { chat: "b2".into() };
    assert!(d.act(pick()).is_empty());
    assert!(d.wait(2.9).is_empty());
    let effects = brief(&d.wait(0.1));
    assert!(effects.contains(&"show".to_string()), "{effects:?}");
    let shown = d.shell.shown().unwrap();
    assert_ne!(shown, slot);
    assert_eq!(d.chat(shown).trouble, Some(Trouble::OpenElsewhere));
    // if it is that one after all, there is one of them, and what was typed is there
    d.types(From::Window, "half a tho");
    d.says(slot, &session("b2"));
    assert_eq!((d.shell.chats().len(), d.shell.shown()), (1, Some(slot)));
    assert_eq!(d.chat(slot).draft, "half a tho");
    assert_eq!(d.sent(slot), [("hello", Sent::Read)]);
}

#[test]
fn a_chat_that_is_being_deleted_takes_no_text() {
    for has_program in [false, true] {
        let mut d = Drive::new();
        let slot = d.rested("a1");
        if !has_program {
            d.gone(slot, None);
        }
        d.types(From::Window, "before");
        let mut effects = d.act(Action::Delete { chat: "a1".into() });
        let refused = |d: &mut Drive| {
            assert!(d.shell.is_being_deleted(slot));
            assert!(d.types(From::Window, "more").is_empty());
            assert!(d.act(Action::Send { from: From::Window }).is_empty());
            assert_eq!(d.chat(slot).draft, "before");
        };
        refused(&mut d);
        if has_program {
            effects = d.gone(slot, None);
            refused(&mut d);
        }
        d.answer(call(&effects, "delete a1"), Err("no"));
        assert!(!d.shell.is_being_deleted(slot));
        d.types(From::Window, "after");
        assert_eq!(d.chat(slot).draft, "after");
        assert!(!d.act(Action::Send { from: From::Window }).is_empty());
    }
}

// ---- what failed is asked again ----

#[test]
fn a_failed_list_is_asked_again() {
    let mut d = Drive::new();
    let effects = d.on(Event::Started);
    d.answer(call(&effects, "query setup"), Err("no setup"));
    d.answer(call(&effects, "query chats"), Err("no list"));
    assert_eq!(
        (d.shell.setup_note(), d.shell.list_note()),
        (Some("no setup"), Some("no list"))
    );
    assert!(d.wait(4.9).is_empty());
    let effects = d.wait(0.1);
    let (setup, list) = (call(&effects, "query setup"), call(&effects, "query chats"));
    assert_eq!(effects.len(), 2);
    assert!(d.wait(40.0).is_empty(), "one answer is waited for");
    d.answer(setup, Err("no setup"));
    d.answer(list, Ok("{"));
    assert!(d.wait(29.9).is_empty());
    let effects = d.wait(0.1);
    assert_eq!(d.shell.setup_note(), Some("no setup"), "until it works");
    d.answer(call(&effects, "query setup"), Ok(SETUP));
    d.answer(
        call(&effects, "query chats"),
        Ok(&chats(vec![item("a1", "One", "/work", false)])),
    );
    assert_eq!((d.shell.setup_note(), d.shell.list_note()), (None, None));
    assert_eq!(d.shell.list().len(), 1);
    assert!(d.wait(1000.0).is_empty(), "there is nothing to ask for");
}

#[test]
fn another_folder_asks_again_at_once() {
    let mut d = Drive::new();
    let effects = d.on(Event::Started);
    d.answer(call(&effects, "query chats"), Err("cannot open the folder"));
    let effects = d.moves("/there");
    assert_eq!(brief(&effects), ["query setup", "query chats", "keep"]);
    assert!(
        effects[..2]
            .iter()
            .all(|e| matches!(e, Effect::Call { cwd, .. } if cwd == "/there"))
    );
}

#[test]
fn why_the_models_are_not_there_is_told_until_they_are() {
    let mut d = Drive::new();
    let effects = d.act(Action::Page(Page::Setup));
    let effects = d.answer(call(&effects, "query setup"), Ok(NO_MODEL));
    d.answer(call(&effects, "query models"), Err("cannot be reached"));
    let effects = d.act(Action::Page(Page::Setup));
    assert_eq!(d.shell.setup_note(), Some("cannot be reached"));
    let effects = d.answer(call(&effects, "query setup"), Ok(NO_MODEL));
    assert_eq!(d.shell.setup_note(), Some("cannot be reached"));
    d.answer(call(&effects, "query models"), Ok(r#"{"models":["m"]}"#));
    assert_eq!(d.shell.setup_note(), None);
    // another provider has nothing to do with it
    let effects = d.act(Action::Page(Page::Setup));
    assert_eq!(brief(&effects), ["query setup", "show", "query providers"]);
}

// ---- sending when waja was not ready ----

/// The app was told that a model is missing, and the user left that page.
fn not_ready() -> Drive {
    let mut d = Drive::new();
    let effects = d.on(Event::Started);
    d.answer(call(&effects, "query chats"), Ok(&chats(vec![])));
    d.answer(call(&effects, "query setup"), Ok(NO_MODEL));
    assert_eq!(d.shell.page(), Page::Setup);
    d.act(Action::Page(Page::Chat));
    d
}

#[test]
fn a_message_goes_out_when_waja_is_ready_after_all() {
    for from in [From::Island, From::Window] {
        let mut d = not_ready();
        let effects = d.send(from, "hello");
        assert_eq!(brief(&effects), ["query setup"], "it may have changed since");
        assert!(d.act(Action::Send { from }).is_empty(), "it is on its way");
        let effects = brief(&d.answer(call(&effects, "query setup"), Ok(SETUP)));
        let sent = [format!("open new in {FOLDER}"), "message hello".to_string()];
        assert!(effects.ends_with(&sent), "{effects:?}");
        assert_eq!(d.shell.page(), Page::Chat);
        assert_eq!(d.shell.chats().len(), 1, "it is sent once");
    }
}

#[test]
fn a_message_waits_in_its_field_when_waja_is_not_ready() {
    for answer in [Ok(NO_MODEL), Err("no setup")] {
        let mut d = not_ready();
        let effects = d.send(From::Window, "hello");
        let effects = d.answer(call(&effects, "query setup"), answer);
        assert_eq!((d.shell.page(), d.shell.draft(None)), (Page::Setup, "hello"));
        // the page gets all that it shows
        let effects = brief(&effects);
        assert_eq!(effects[..2], ["show", "query providers"]);
        assert!(d.shell.chats().is_empty());
        // from then on it is the user who sends it
        let effects = d.act(Action::Page(Page::Setup));
        d.answer(call(&effects, "query setup"), Ok(SETUP));
        assert_eq!(d.shell.draft(None), "hello");
        assert!(d.shell.chats().is_empty());
    }
    // what is typed meanwhile is not what was sent
    let mut d = not_ready();
    let effects = d.send(From::Window, "hello");
    d.types(From::Window, "hello, I me");
    assert!(d.answer(call(&effects, "query setup"), Ok(SETUP)).is_empty());
    assert_eq!(d.shell.draft(None), "hello, I me");
}

#[test]
fn a_message_goes_to_the_chat_it_was_sent_in() {
    let mut d = Drive::new();
    let (a, b) = (d.rested("a1"), d.rested("b2"));
    let effects = d.on(Event::Started);
    d.answer(call(&effects, "query setup"), Ok(NO_MODEL));
    d.act(Action::Show { slot: a });
    let effects = d.send(From::Window, "for a");
    d.act(Action::Show { slot: b });
    let effects = d.answer(call(&effects, "query setup"), Ok(SETUP));
    assert_eq!(brief(&effects), ["message for a"]);
    assert_eq!(d.sent(a)[1], ("for a", Sent::Read));
}

// ---- the island ----

#[test]
fn the_island_keeps_what_is_typed_and_where_it_goes() {
    let mut d = Drive::new();
    let slot = opened(&d.send(From::Island, "one"));
    d.says(slot, &session("a1"));
    d.says(slot, TURN);
    d.says(slot, DONE);
    d.now += 599.0;
    d.types(From::Island, "two");
    d.now += 5000.0;
    assert_eq!(d.shell.island_draft(), "two");
    assert_eq!(d.shell.island_chat(d.now), Some(slot), "it was begun for this chat");
    assert_eq!(d.chat(slot).draft, "", "the chat has a field of its own");
    assert_eq!(brief(&d.act(Action::Send { from: From::Island })), ["message two"]);
    assert_eq!(d.shell.island_draft(), "");
    d.says(slot, TURN);
    d.says(slot, DONE);
    // what is begun for a new chat stays for a new chat
    d.now += 601.0;
    d.types(From::Island, "three");
    d.act(Action::Show { slot });
    d.types(From::Window, "back here");
    assert_eq!(d.shell.island_chat(d.now), None);
    assert_ne!(opened(&d.act(Action::Send { from: From::Island })), slot);
}

#[test]
fn a_text_of_the_island_goes_along_to_a_new_chat() {
    let mut d = Drive::new();
    let slot = opened(&d.send(From::Island, "one"));
    d.types(From::Island, "another matter");
    d.act(Action::NewChat {
        from: From::Island,
        cwd: None,
    });
    let new = d.shell.island_chat(d.now).unwrap();
    assert_ne!(new, slot);
    assert_eq!(d.shell.island_draft(), "another matter");
    assert_eq!(d.shell.shown(), None, "the window stays as it is");
    d.now += 5000.0;
    let effects = d.act(Action::Send { from: From::Island });
    assert_eq!(opened(&effects), new);
    assert_eq!(d.sent(new), [("another matter", Sent::Read)]);
}

// ---- a message that waja did not keep ----

#[test]
fn a_message_that_was_not_kept_is_lost() {
    for (answer, sent) in [
        (Ok(kept("a1", &["user begin a1", "said hi"])), Sent::Lost),
        (Ok(kept("a1", &["user begin a1", "said hi", "user two"])), Sent::Read),
        (Err("No chat with the id 'a1'".to_string()), Sent::Lost),
    ] {
        let mut d = Drive::new();
        let slot = d.working("a1");
        d.says(slot, r#"{"assistant":{"text":"hi"}}"#);
        d.says(slot, DONE);
        d.send(From::Window, "two");
        d.says(slot, TURN);
        assert_eq!(d.sent(slot)[1], ("two", Sent::Read));
        let effects = d.gone(slot, None);
        assert_eq!(brief(&effects), ["query chat a1", "query chats"]);
        assert_eq!(d.chat(slot).trouble, Some(Trouble::Died));
        // what is sent now waits for the answer
        assert!(d.send(From::Window, "three").is_empty());
        assert_eq!(d.sent(slot)[2], ("three", Sent::Queued));
        let gone = answer.is_err();
        let answer = answer.as_deref().map_err(String::as_str);
        let effects = d.answer(call(&effects, "query chat a1"), answer);
        assert_eq!(d.sent(slot)[1], ("two", sent), "{answer:?}");
        assert_eq!(d.sent(slot)[2], ("three", Sent::Read));
        let chat = if gone { "new" } else { "a1" };
        assert_eq!(
            brief(&effects),
            [format!("open {chat} in {FOLDER}"), "message three".into()]
        );
    }
}

#[test]
fn a_text_that_was_said_before_does_not_stand_for_the_lost_one() {
    // the turn before failed without a word of the model, and the user says the same again
    for (last, sent) in [
        (vec!["user go on"], Sent::Lost),
        (vec!["user go on", "user go on"], Sent::Read),
    ] {
        let mut d = Drive::new();
        let slot = d.working("a1");
        d.says(slot, r#"{"assistant":{"text":"hi"}}"#);
        d.says(slot, DONE);
        d.send(From::Window, "go on");
        d.says(slot, TURN);
        d.says(slot, r#"{"error":{"text":"custom answered 500"}}"#);
        d.send(From::Window, "go on");
        d.says(slot, TURN);
        let effects = d.gone(slot, None);
        let lines: Vec<&str> = ["user begin a1", "said hi"].into_iter().chain(last).collect();
        d.answer(call(&effects, "query chat a1"), Ok(&kept("a1", &lines)));
        assert_eq!(d.sent(slot)[1..], [("go on", Sent::Read), ("go on", sent)]);
    }
    // nor does one that was answered
    let mut d = Drive::new();
    let slot = d.working("a1");
    d.says(slot, r#"{"assistant":{"text":"hi"}}"#);
    d.says(slot, DONE);
    d.send(From::Window, "begin a1");
    d.says(slot, TURN);
    let effects = d.gone(slot, None);
    let past = kept("a1", &["user begin a1", "said hi"]);
    d.answer(call(&effects, "query chat a1"), Ok(&past));
    assert_eq!(d.sent(slot), [("begin a1", Sent::Read), ("begin a1", Sent::Lost)]);
}

#[test]
fn a_message_that_somebody_went_on_behind_was_kept() {
    for (first, sent) in [("user begin a1", Sent::Read), ("user else", Sent::Lost)] {
        let mut d = Drive::new();
        let slot = d.working("a1");
        let effects = d.gone(slot, None);
        let past = kept("a1", &[first, "user in the terminal", "said hi", "user again"]);
        d.answer(call(&effects, "query chat a1"), Ok(&past));
        assert_eq!(d.sent(slot), [("begin a1", sent)]);
    }
}

#[test]
fn messages_of_the_queue_are_kept_as_one() {
    for (last, sent) in [
        (vec!["user two\n\nthree"], Sent::Read),
        (vec![], Sent::Lost),
        (vec!["user two"], Sent::Lost), // three came behind it, in a step of its own
    ] {
        let mut d = Drive::new();
        let slot = d.working("a1");
        let mut numbers = vec![];
        for text in ["two", "three"] {
            d.send(From::Window, text);
            numbers.push(d.number(slot, text));
            d.says(slot, &format!(r#"{{"queued":{{"id":{}}}}}"#, d.number(slot, text)));
        }
        d.says(slot, r#"{"assistant":{"text":"hi"}}"#);
        d.says(slot, DONE);
        d.says(slot, r#"{"turn":{"why":"queue"}}"#);
        for number in numbers {
            d.says(slot, &format!(r#"{{"read":{{"id":{number}}}}}"#));
        }
        let first = if last.is_empty() { Sent::Lost } else { Sent::Read };
        let effects = d.gone(slot, None);
        let lines: Vec<&str> = ["user begin a1", "said hi"].into_iter().chain(last).collect();
        d.answer(call(&effects, "query chat a1"), Ok(&kept("a1", &lines)));
        assert_eq!(d.sent(slot)[1..], [("two", first), ("three", sent)], "{lines:?}");
    }
}

/// The next turn takes only the messages that ask for the same. The other one still waits, and is not
/// told as lost.
#[test]
fn a_message_that_does_not_join_the_next_turn_waits_for_its_own() {
    let mut d = Drive::new();
    let slot = d.working("a1");
    for (text, mode) in [("plan it", Mode::Plan), ("build it", Mode::Build)] {
        let options = Compose {
            mode,
            ..Compose::default()
        };
        d.act(Action::Compose {
            slot: Some(slot),
            options,
        });
        d.send(From::Window, text);
        d.says(slot, &format!(r#"{{"queued":{{"id":{}}}}}"#, d.number(slot, text)));
    }
    d.says(slot, DONE);
    d.says(slot, r#"{"turn":{"why":"queue"}}"#);
    d.says(slot, r#"{"error":{"text":"custom answered 500"}}"#);
    assert_eq!(d.sent(slot)[1..], [("plan it", Sent::Lost), ("build it", Sent::Queued)]);
    d.says(slot, r#"{"turn":{"why":"queue"}}"#);
    d.says(slot, &format!(r#"{{"read":{{"id":{}}}}}"#, d.number(slot, "build it")));
    d.says(slot, DONE);
    assert_eq!(d.sent(slot)[2], ("build it", Sent::Read));
}

#[test]
fn a_message_that_got_an_answer_was_kept() {
    for sign in [
        r#"{"delta":{"text":"x"}}"#,
        r#"{"usage":{}}"#,
        r#"{"waiting":{"text":"busy"}}"#,
        r#"{"step":{"id":1,"state":"running","tool":"terminal","text":"ls"}}"#,
    ] {
        let mut d = Drive::new();
        let slot = d.working("a1");
        d.says(slot, sign);
        assert_eq!(brief(&d.gone(slot, None)), ["query chats"], "{sign}");
        assert_eq!(d.sent(slot), [("begin a1", Sent::Read)]);
    }
}

#[test]
fn a_text_that_begins_like_a_command_is_a_message() {
    for text in ["/help", "/Users/me/notes.txt read this"] {
        let mut d = Drive::new();
        let slot = d.rested("a1");
        d.send(From::Window, text);
        d.says(slot, TURN);
        let effects = d.gone(slot, None);
        d.answer(call(&effects, "query chat a1"), Ok(&kept("a1", &["user begin a1"])));
        assert_eq!(d.sent(slot)[1], (text, Sent::Lost));
    }
}

#[test]
fn whether_a_message_was_kept_is_asked_again_when_that_failed() {
    let mut d = Drive::new();
    let slot = d.working("a1");
    let effects = d.gone(slot, None);
    d.answer(call(&effects, "query chat a1"), Err("too slow"));
    assert_eq!(d.sent(slot), [("begin a1", Sent::Read)], "nobody knows");
    assert_eq!(d.chat(slot).note.as_deref(), Some("too slow"));
    let effects = d.act(Action::Show { slot });
    d.answer(call(&effects, "query chat a1"), Ok(&kept("a1", &[])));
    assert_eq!(d.sent(slot), [("begin a1", Sent::Lost)]);
}

#[test]
fn a_chat_that_is_not_deleted_after_all_tells_what_was_kept() {
    let mut d = Drive::new();
    let slot = d.working("a1");
    d.act(Action::Delete { chat: "a1".into() });
    let effects = d.gone(slot, None);
    assert_eq!(brief(&effects), ["delete a1"], "nothing of it matters now");
    let effects = d.answer(call(&effects, "delete a1"), Err("no"));
    d.answer(call(&effects, "query chat a1"), Ok(&kept("a1", &[])));
    assert_eq!(d.sent(slot), [("begin a1", Sent::Lost)]);
    assert_eq!(d.chat(slot).note.as_deref(), Some("no"));
}

#[test]
fn an_answer_from_before_the_terminal_tells_what_was_kept() {
    let mut d = Drive::new();
    let slot = d.working("a1");
    let effects = d.gone(slot, None);
    d.act(Action::ToTerminal { slot });
    d.answer(call(&effects, "query chat a1"), Ok(&kept("a1", &[])));
    assert_eq!(d.sent(slot), [("begin a1", Sent::Lost)]);
    // and what is said there has still to be asked for
    let effects = brief(&d.act(Action::Show { slot }));
    assert!(effects.contains(&"query chat a1".to_string()), "{effects:?}");
}

#[test]
fn whether_a_message_was_kept_is_asked_before_the_next_is_sent() {
    let mut d = Drive::new();
    let slot = d.working("a1");
    let first = d.gone(slot, None);
    d.act(Action::ToTerminal { slot });
    d.answer(call(&first, "query chat a1"), Err("too slow"));
    assert_eq!(d.sent(slot), [("begin a1", Sent::Read)]);
    let effects = d.send(From::Window, "two");
    assert_eq!(brief(&effects), ["query chat a1"]);
    let effects = d.answer(call(&effects, "query chat a1"), Ok(&kept("a1", &["user there"])));
    assert_eq!(brief(&effects)[1], "message two");
    assert_eq!(
        d.sent(slot),
        [("there", Sent::Read), ("begin a1", Sent::Lost), ("two", Sent::Read)]
    );
}

#[test]
fn what_nobody_could_tell_is_found_out_later() {
    let mut d = Drive::new();
    let slot = d.working("a1");
    let effects = d.gone(slot, None);
    d.answer(call(&effects, "query chat a1"), Err("too slow"));
    let effects = d.send(From::Window, "two");
    let effects = d.answer(call(&effects, "query chat a1"), Err("too slow"));
    assert_eq!(brief(&effects)[1], "message two", "it has waited once");
    d.says(slot, TURN);
    d.says(slot, r#"{"delta":{"text":"x"}}"#);
    // the user looks at the chat, so it is asked as soon as it rests
    let effects = d.says(slot, DONE);
    d.answer(
        call(&effects, "query chat a1"),
        Ok(&kept("a1", &["user two", "said x"])),
    );
    assert_eq!(d.sent(slot), [("begin a1", Sent::Lost), ("two", Sent::Read)]);
}

#[test]
fn what_waja_has_made_shorter_stays_in_the_list() {
    let mut d = Drive::new();
    let slot = d.rested("a1");
    d.act(Action::ToTerminal { slot });
    d.gone(slot, None);
    // in the terminal the conversation was begun anew from a summary
    let effects = d.act(Action::Show { slot });
    d.answer(
        call(&effects, "query chat a1"),
        Ok(&kept("a1", &["said a summary", "user there"])),
    );
    assert_eq!(d.sent(slot), [("begin a1", Sent::Read), ("there", Sent::Read)]);
}

// ---- messages that wait ----

#[test]
fn what_is_sent_before_the_past_is_known_waits_for_it() {
    let mut d = Drive::new();
    d.started(vec![item("a1", "One", FOLDER, false)]);
    let (slot, effects) = d.pick("a1");
    assert!(d.send(From::Window, "new").is_empty());
    assert!(d.chat(slot).works());
    let effects = d.answer(
        call(&effects, "query chat a1"),
        Ok(&kept("a1", &["user old", "said hi"])),
    );
    assert_eq!(brief(&effects), [format!("open a1 in {FOLDER}"), "message new".into()]);
    assert_eq!(d.sent(slot), [("old", Sent::Read), ("new", Sent::Read)]);
    // a chat that is gone by now says so, and the message begins another one
    let mut d = Drive::new();
    d.started(vec![item("a1", "One", FOLDER, false)]);
    let (slot, effects) = d.pick("a1");
    d.send(From::Window, "new");
    let why = "No chat with the id 'a1'";
    let effects = d.answer(call(&effects, "query chat a1"), Err(why));
    assert_eq!(brief(&effects), [format!("open new in {FOLDER}"), "message new".into()]);
    assert_eq!(d.chat(slot).note.as_deref(), Some(why));
    // a past that cannot be read keeps nobody from writing
    let mut d = Drive::new();
    d.started(vec![item("a1", "One", FOLDER, false)]);
    let (_, effects) = d.pick("a1");
    d.send(From::Window, "new");
    let effects = d.answer(call(&effects, "query chat a1"), Err("broken"));
    assert_eq!(brief(&effects).len(), 2);
}

#[test]
fn a_chat_on_its_way_to_the_terminal_takes_nothing() {
    for from in [From::Island, From::Window] {
        let mut d = Drive::new();
        let slot = opened(&d.send(from, "one"));
        d.says(slot, &session("a1"));
        d.says(slot, TURN);
        d.says(slot, r#"{"assistant":{"text":"hi"}}"#);
        d.says(slot, DONE);
        d.act(Action::Show { slot });
        assert_eq!(brief(&d.act(Action::ToTerminal { slot })), ["close"]);
        assert!(!d.shell.writable(slot));
        assert!(d.send(from, "two").is_empty());
        let draft = match from {
            From::Island => d.shell.island_draft(),
            From::Window => d.shell.draft(Some(slot)),
        };
        assert_eq!(draft, "two", "it stays in the field");
        assert_eq!(d.sent(slot).len(), 1);
        let effects = brief(&d.gone(slot, None));
        assert_eq!(effects.len(), 1);
        assert!(effects[0].starts_with("copy "), "{effects:?}");
        assert!(d.shell.writable(slot));
    }
}

// ---- small things ----

#[test]
fn a_question_has_a_number_of_its_own() {
    let mut d = Drive::new();
    let slot = d.working("a1");
    let ask = r#"{"step":{"id":1,"state":"running","tool":"terminal","text":"rm a"}}
        {"ask":{"id":1,"step":1,"tool":"terminal","args":{"command":"rm a"},"cwd":"","reason":"change"}}"#;
    d.says(slot, ask);
    let first = d.chat(slot).asks[0].id;
    d.gone(slot, None);
    d.act(Action::GoOn { slot });
    d.says(slot, r#"{"turn":{"why":"continue"}}"#);
    d.says(slot, ask);
    let second = d.chat(slot).asks[0].id;
    assert_ne!(first, second, "the program has begun to count anew");
    let allow = waja_protocol::Allow::Once;
    let answer = |ask| Action::Answer { slot, ask, allow };
    assert!(d.act(answer(first)).is_empty(), "a late click is for nobody");
    assert_eq!(
        brief(&d.act(answer(second))),
        ["answer 1 Once"],
        "waja gets its own number"
    );
}

#[test]
fn a_chat_needs_a_name() {
    let mut d = Drive::new();
    d.started(vec![item("b2", "Two", "/work", false)]);
    let slot = d.rested("a1");
    for title in ["", " \t "] {
        let rename = |chat: &str| Action::Rename {
            chat: chat.into(),
            title: title.into(),
        };
        assert!(d.act(rename("a1")).is_empty());
        assert_eq!(d.chat(slot).note.as_deref(), Some(words::TITLE_EMPTY));
        assert!(d.act(rename("b2")).is_empty());
        assert_eq!(d.shell.list_note(), Some(words::TITLE_EMPTY));
    }
}

#[test]
fn a_chat_that_has_not_begun_moves_to_the_new_folder() {
    let mut d = Drive::new();
    let new = |cwd: Option<&str>| Action::NewChat {
        from: From::Window,
        cwd: cwd.map(str::to_string),
    };
    d.act(new(None));
    let slot = d.shell.shown().unwrap();
    let effects = d.moves("/there");
    assert_eq!(d.chat(slot).cwd, "/there");
    assert_eq!(
        brief(&effects),
        ["query setup", "query chats", "query folder", "keep"],
        "its folders are others"
    );
    // a folder that the user chose for it stays
    d.act(new(Some("/chosen")));
    d.moves("/else");
    assert_eq!(d.chat(slot).cwd, "/chosen");
}

#[test]
fn a_name_of_a_chat_does_not_hide_a_message() {
    // both need the chat for themselves, so the message waits for the name
    for in_the_list in [false, true] {
        let mut d = Drive::new();
        d.started(vec![item("a1", "One", FOLDER, false)]);
        let rename = Action::Rename {
            chat: "a1".into(),
            title: "First".into(),
        };
        let mut named = vec![];
        if in_the_list {
            named = d.act(rename);
            let (_, effects) = d.pick("a1");
            d.answer(call(&effects, "query chat a1"), Ok(&kept("a1", &[])));
        } else {
            let (_, effects) = d.pick("a1");
            d.answer(call(&effects, "query chat a1"), Ok(&kept("a1", &[])));
            named.extend(d.act(rename));
        }
        assert!(d.send(From::Window, "hello").is_empty());
        let effects = d.answer(call(&named, "rename a1 First"), Ok(OK));
        assert_eq!(
            brief(&effects),
            [
                "query chats".into(),
                format!("open a1 in {FOLDER}"),
                "message hello".to_string()
            ]
        );
    }
}

// ---- what the window tells of a chat ----

#[test]
fn a_chat_that_takes_no_text_says_why() {
    let mut d = Drive::new();
    let slot = d.rested("a1");
    assert_eq!(d.shell.closed(slot), None);
    d.act(Action::ToTerminal { slot });
    assert_eq!(d.shell.closed(slot), Some(Closed::ToTerminal));
    d.gone(slot, None);
    assert_eq!(d.shell.closed(slot), None);
    let effects = d.act(Action::Delete { chat: "a1".into() });
    assert_eq!(d.shell.closed(slot), Some(Closed::Deleted));
    d.answer(call(&effects, "delete a1"), Err("no"));
    assert_eq!(d.shell.closed(slot), None);
    let slot = d.rested("b2");
    d.gone(slot, None);
    d.send(From::Window, "more");
    d.gone(slot, Some("The chat b2 is open in another session"));
    assert_eq!(d.shell.closed(slot), Some(Closed::Elsewhere));
}

#[test]
fn the_command_for_the_terminal_is_told_until_something_else_is_done() {
    let mut d = Drive::new();
    let slot = d.rested("a1");
    d.act(Action::ToTerminal { slot });
    assert!(!d.chat(slot).copied, "its program still ends");
    d.gone(slot, None);
    assert!(d.chat(slot).copied);
    d.types(From::Window, "a text for later");
    assert!(d.chat(slot).copied, "typing takes nothing from the clipboard");
    d.pick("a1");
    assert!(!d.chat(slot).copied);
}

#[test]
fn a_saved_chat_is_read_before_it_is_shown_as_empty() {
    let mut d = Drive::new();
    d.started(vec![item("a1", "One", FOLDER, false)]);
    let (slot, effects) = d.pick("a1");
    assert!(d.chat(slot).is_being_read());
    d.answer(call(&effects, "query chat a1"), Ok(&kept("a1", &[])));
    assert!(!d.chat(slot).is_being_read(), "it is empty");
    d.act(Action::NewChat {
        from: From::Window,
        cwd: None,
    });
    let new = d.shell.shown().expect("a chat is shown");
    assert!(!d.chat(new).is_being_read());
}
