//! The chats that went on without the app: how it takes them over, and how it leaves them.

use waja_app::chat::{Chat, From, Item, Limit, Sent, Slot, Trouble, Work};
use waja_app::port::{Incoming, Tie, Tied};
use waja_app::shell::{Action, Background, Effect, Event, Leave};
use waja_protocol::keeper::{Ceiling, Held};
use waja_protocol::{Allow, PermissionMode, Permissions, ToWaja};

use crate::drive::{
    DONE, Drive, FOLDER, NOTHING, OK, TURN, brief, call, chats, held, item, kept, opened, reply, schedules, session,
};

const ASK: &str =
    r#"{"ask":{"id":1,"step":2,"tool":"terminal","args":{"command":"rm -rf build"},"cwd":"/w","reason":"change"}}"#;
/// What the second turn of a chat says, until it waits for the user.
const REPLY: &str = r#"{"thinking":{"text":"let me see"}}
{"delta":{"text":"I look "}}
{"delta":{"text":"first"}}
{"usage":{}}
{"assistant":{"text":"I look first"}}
{"step":{"id":1,"state":"running","tool":"terminal","text":"ls"}}
{"step":{"id":1,"state":"ok","took":0.11,"output":"build"}}
{"step":{"id":2,"state":"running","tool":"terminal","text":"rm -rf build"}}"#;

impl Drive {
    /// The app knows what was kept of the chat that it takes over, and has asked the keeper for the rest.
    fn attached(&mut self, chat: Held, past: &[&str]) -> Slot {
        let id = chat.chat.clone().unwrap();
        let at = chat.at.map(|at| format!(" until={at}")).unwrap_or_default();
        let effects = self.tied(vec![chat]);
        let effects = self.answer(call(&effects, &format!("query chat {id}{at}")), Ok(&kept(&id, past)));
        match effects.iter().find(|effect| matches!(effect, Effect::Attach { .. })) {
            Some(Effect::Attach { slot, .. }) => *slot,
            _ => panic!("nothing is attached: {:?}", brief(&effects)),
        }
    }

    /// The same, and the keeper has told all: the turn began with this message.
    fn taken_over(&mut self, id: &str, text: &str) -> Slot {
        let slot = self.attached(held(7, id, Some(0)), &[]);
        self.says(slot, &session(id));
        self.was_sent(slot, 1_000_002, text);
        self.says(slot, TURN);
        self.caught(slot, Some(60.0));
        slot
    }

    fn incoming(&mut self, slot: Slot, what: Incoming) -> Vec<Effect> {
        self.on(Event::Incoming { slot, what })
    }
}

/// What the screens show of a chat, without the times that only an app knows that was there.
fn shown(chat: &Chat) -> (Vec<String>, String, bool, bool, Option<Trouble>) {
    let items = chat.items.iter().map(|item| match item {
        Item::User { text, state, .. } => format!("user {text} {state:?}"),
        Item::Assistant { text, whole } => format!("said {text} {whole}"),
        Item::Thought { text, live, .. } => format!("thought {text} {live}"),
        Item::Step {
            text, state, output, ..
        } => format!("step {text} {state:?} {output}"),
        other => format!("{other:?}"),
    });
    let work = match &chat.work {
        Work::Busy { steps, now, why, .. } => format!(
            "{steps} {now} {why:?} {:?}",
            chat.asks.iter().map(|a| &a.what).collect::<Vec<_>>()
        ),
        other => format!("{other:?}"),
    };
    (items.collect(), work, chat.works(), chat.broken, chat.trouble.clone())
}

#[test]
fn a_kept_chat_is_shown_as_if_the_app_had_never_left() {
    let mut stayed = Drive::new();
    let there = opened(&stayed.send(From::Window, "one"));
    stayed.says(there, &session("a1"));
    stayed.says(there, TURN);
    stayed.says(there, "{\"assistant\":{\"text\":\"re one\"}}\n{\"done\":{}}");
    stayed.send(From::Window, "two");
    stayed.says(there, TURN);
    stayed.says(there, REPLY);
    stayed.says(there, ASK);

    let mut left = Drive::new();
    let slot = left.attached(held(7, "a1", Some(2)), &["user one", "said re one"]);
    left.says(slot, &session("a1"));
    left.was_sent(slot, 1_000_002, "two");
    left.says(slot, TURN);
    left.says(slot, REPLY);
    left.says(slot, ASK);
    left.caught(slot, Some(60.0));
    assert_eq!(shown(left.chat(slot)), shown(stayed.chat(there)));

    // and it goes on in the same way
    for (d, slot) in [(&mut stayed, there), (&mut left, slot)] {
        let ask = d.chat(slot).asks[0].id;
        d.act(Action::Answer {
            slot,
            ask,
            allow: Allow::Once,
        });
        d.says(slot, r#"{"asked":{"id":1,"allow":"once"}}"#);
        d.says(slot, r#"{"step":{"id":2,"state":"ok","took":0.1,"output":""}}"#);
        d.says(slot, "{\"assistant\":{\"text\":\"done\"}}\n{\"done\":{}}");
    }
    assert_eq!(shown(left.chat(slot)), shown(stayed.chat(there)));
    assert!(!left.chat(slot).works());
}

#[test]
fn attaching_sends_nothing_to_the_chat() {
    let mut d = Drive::new();
    let effects = d.tied(vec![held(7, "a1", Some(2))]);
    assert_eq!(brief(&effects), ["query chats", "query chat a1 until=2"]);
    let slot = d.shell.chats()[0].slot;
    assert!(
        d.chat(slot).works() && d.chat(slot).is_being_read(),
        "it is known to work"
    );
    let effects = d.answer(
        call(&effects, "query chat a1 until=2"),
        Ok(&kept("a1", &["user one", "said re"])),
    );
    assert_eq!(brief(&effects), ["attach 7 at 2"]);
    let mut effects = d.says(slot, &session("a1"));
    d.was_sent(slot, 1_000_002, "two");
    for line in [TURN, REPLY, DONE] {
        effects.extend(d.says(slot, line));
    }
    effects.extend(d.caught(slot, Some(3.0)));
    effects.extend(d.tied(vec![held(7, "a1", Some(2))])); // told before the keeper heard of it
    effects.extend(d.wait(1.0));
    assert!(
        effects.iter().all(|effect| matches!(effect, Effect::Call { .. })),
        "{:?}",
        brief(&effects)
    );
    assert_eq!(d.shell.chats().len(), 1);
    assert!(!d.chat(slot).works());
}

#[test]
fn a_new_chat_is_attached_at_once() {
    let mut d = Drive::new();
    let chat = Held {
        chat: None,
        last_id: 5,
        ..held(3, "", None)
    };
    assert_eq!(brief(&d.tied(vec![chat])), ["query chats", "attach 3"]);
    let slot = d.shell.chats()[0].slot;
    d.was_sent(slot, 5, "hello");
    d.says(slot, &session("n1"));
    d.caught(slot, None);
    assert_eq!((d.chat(slot).id.as_deref(), d.chat(slot).works()), (Some("n1"), true));
    d.says(slot, TURN);
    assert_eq!(d.sent(slot), [("hello", Sent::Read)]);
}

#[test]
fn a_chat_that_moved_is_read_again() {
    let mut d = Drive::new();
    let slot = d.attached(held(7, "a1", Some(2)), &["user one", "said re one"]);
    let effects = d.incoming(slot, Incoming::Moved { at: Some(4) });
    assert_eq!(brief(&effects), ["query chat a1 until=4"]);
    let past = kept("a1", &["user one", "said re one", "user two", "said re two"]);
    assert_eq!(brief(&d.answer(d.last_call, Ok(&past))), ["attach 7 at 4"]);
    assert_eq!(d.chat(slot).items.len(), 4);
}

#[test]
fn new_numbers_stand_above_those_of_kept_chats() {
    let mut d = Drive::new();
    let chat = Held {
        last_id: 5_000_000,
        ..held(7, "a1", Some(0))
    };
    let slot = d.attached(chat, &[]);
    d.says(slot, &session("a1"));
    d.caught(slot, None);
    d.act(Action::Show { slot });
    let effects = d.send(From::Window, "more");
    let numbers: Vec<u64> = effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Send {
                message: ToWaja::Message { id, .. },
                ..
            } => Some(*id),
            _ => None,
        })
        .collect();
    assert!(numbers.len() == 1 && numbers[0] > 5_000_000, "{numbers:?}");
}

/// The app before this one began at the same number.
#[test]
fn a_lost_message_keeps_apart_from_one_of_the_app_before() {
    let mut d = Drive::new();
    d.started(vec![item("a1", "One", FOLDER, false)]);
    let (slot, effects) = d.pick("a1");
    d.answer(call(&effects, "query chat a1"), Ok(&kept("a1", &[])));
    d.send(From::Window, "mine");
    d.gone(slot, Some("The chat a1 is open in another session"));
    let number = d.number(slot, "mine");
    let chat = Held {
        last_id: number,
        ..held(7, "a1", Some(0))
    };
    assert_eq!(d.attached(chat, &[]), slot, "it is the same chat");
    d.says(slot, &session("a1"));
    d.was_sent(slot, number, "theirs");
    d.says(slot, TURN);
    d.caught(slot, Some(1.0));
    assert_eq!(d.sent(slot), [("mine", Sent::Lost), ("theirs", Sent::Read)]);
    assert_eq!(d.chat(slot).trouble, None);
    d.says(slot, DONE);
    let id = d.number(slot, "mine");
    assert_eq!(brief(&d.act(Action::SendAgain { slot, id })), ["message mine"]);
}

#[test]
fn turn_access_fits_the_kept_turn() {
    let mut d = Drive::new();
    let permissions = Permissions {
        mode: PermissionMode::Auto,
        ..Default::default()
    };
    let chat = Held {
        generation: 4,
        permissions,
        ..held(7, "a1", Some(2))
    };
    let slot = d.attached(chat, &["user one", "said re"]);
    d.says(
        slot,
        r#"{"session":{"id":"a1","protocol":2,"features":["turn_access"]}}"#,
    );
    d.was_sent(slot, 1_000_002, "two");
    d.says(slot, TURN);
    d.caught(slot, Some(1.0));
    assert_eq!(d.chat(slot).turn_access_target(), Some(5));
}

/// It goes on with the rights that it was started with, whatever is set now.
#[test]
fn a_kept_chat_has_the_rights_it_was_started_with() {
    let mut d = Drive::new();
    let permissions = Permissions {
        mode: PermissionMode::Plan,
        ..Default::default()
    };
    let chat = Held {
        every: true,
        permissions,
        ..held(7, "a1", Some(0))
    };
    let slot = d.attached(chat, &[]);
    assert_eq!(d.chat(slot).active_permission(), Some((PermissionMode::Plan, true)));
}

#[test]
fn a_question_that_waits_is_answered_once() {
    let mut d = Drive::new();
    let slot = d.attached(held(7, "a1", Some(0)), &[]);
    d.says(slot, &session("a1"));
    d.was_sent(slot, 1_000_002, "go");
    d.says(slot, TURN);
    d.says(slot, ASK);
    d.caught(slot, Some(90.0));
    let ask = d.chat(slot).asks[0].id;
    let answer = Action::Answer {
        slot,
        ask,
        allow: Allow::Once,
    };
    assert_eq!(brief(&d.act(answer)), ["answer 1 Once"]);
    let again = Action::Answer {
        slot,
        ask,
        allow: Allow::No,
    };
    assert!(d.act(again).is_empty());
}

/// The time goes on from where it was, and a turn that is over is no news.
#[test]
fn a_turn_that_went_on_alone_counts_its_time() {
    let mut d = Drive::new();
    let slot = d.taken_over("a1", "go");
    let Work::Busy { since, .. } = d.chat(slot).work else {
        panic!("it works")
    };
    assert_eq!(since, d.now - 60.0);
    assert_eq!(
        d.chat(slot).turn.map(|turn| (turn.began, turn.ended)),
        Some((d.now - 60.0, None))
    );

    let mut d = Drive::new();
    let slot = d.attached(held(7, "a1", Some(0)), &[]);
    d.says(slot, &session("a1"));
    d.was_sent(slot, 1_000_002, "go");
    d.says(slot, TURN);
    d.says(slot, REPLY);
    d.says(slot, r#"{"assistant":{"text":"done"}}"#);
    d.says(slot, DONE);
    d.caught(slot, Some(75.0));
    assert_eq!((d.chat(slot).turn, d.chat(slot).works()), (None, false));
    let thought = d
        .chat(slot)
        .items
        .iter()
        .find(|item| matches!(item, Item::Thought { .. }));
    assert!(
        matches!(thought, Some(Item::Thought { took: None, .. })),
        "nobody knows how long: {thought:?}"
    );
}

#[test]
fn what_is_sent_meanwhile_goes_out_behind_all_that_was_said() {
    let mut d = Drive::new();
    d.started(vec![item("a1", "One", FOLDER, false)]);
    let slot = d.attached(held(7, "a1", Some(0)), &[]);
    d.act(Action::Show { slot });
    assert!(brief(&d.send(From::Window, "and this")).is_empty());
    let mut effects = d.act(Action::Rename {
        chat: "a1".into(),
        title: "New".into(),
    });
    effects.extend(d.says(slot, &session("a1")));
    d.was_sent(slot, 1_000_002, "go");
    effects.extend(d.says(slot, TURN));
    assert!(brief(&effects).is_empty(), "{:?}", brief(&effects));
    let effects = d.caught(slot, Some(1.0));
    assert_eq!(brief(&effects), ["command chat rename a1 New", "message and this"]);
    assert_eq!(d.sent(slot), [("and this", Sent::Queued), ("go", Sent::Read)]);
}

#[test]
fn a_chat_that_ends_while_it_is_taken_over_is_read_whole() {
    let mut d = Drive::new();
    let slot = d.attached(held(7, "a1", Some(2)), &["user one", "said re one"]);
    let effects = d.gone(slot, None);
    let past = kept("a1", &["user one", "said re one", "user two", "said re two"]);
    d.answer(call(&effects, "query chat a1"), Ok(&past));
    assert_eq!(d.chat(slot).items.len(), 4);
    assert!(!d.chat(slot).works() && d.chat(slot).trouble.is_none());
    // the next message begins a program as ever
    d.act(Action::Show { slot });
    assert_eq!(
        brief(&d.send(From::Window, "three")),
        [format!("open a1 in {FOLDER}"), "message three".into()]
    );
}

#[test]
fn a_past_that_nobody_tells_keeps_no_chat_away() {
    let mut d = Drive::new();
    let effects = d.tied(vec![held(7, "a1", Some(2))]);
    let effects = d.answer(call(&effects, "query chat a1 until=2"), Err("too slow"));
    assert_eq!(brief(&effects), ["attach 7 at 2"]);
    let slot = d.shell.chats()[0].slot;
    d.says(slot, &session("a1"));
    d.was_sent(slot, 1_000_002, "two");
    d.says(slot, TURN);
    d.says(slot, DONE);
    let effects = d.caught(slot, Some(1.0));
    assert_eq!(brief(&effects), ["query chat a1"], "all of it can be read now");
}

#[test]
fn a_chat_is_deleted_though_it_is_not_taken_over_yet() {
    let mut d = Drive::new();
    d.started(vec![item("a1", "One", FOLDER, false)]);
    d.tied(vec![held(7, "a1", Some(2))]);
    let slot = d.shell.chats()[0].slot;
    let effects = d.act(Action::Delete { chat: "a1".into() });
    assert_eq!(brief(&effects), ["attach 7 at 2", "close"]);
    let effects = d.incoming(slot, Incoming::Moved { at: Some(4) });
    assert_eq!(brief(&effects), ["attach 7 at 4", "close"]);
    assert_eq!(brief(&d.gone(slot, None)), ["delete a1"]);
}

#[test]
fn what_stopped_a_turn_is_told_until_the_next_one() {
    let mut d = Drive::new();
    let slot = d.attached(held(7, "a1", Some(0)), &[]);
    d.says(slot, &session("a1"));
    d.was_sent(slot, 1_000_002, "go");
    d.says(slot, TURN);
    d.says(slot, r#"{"error":{"text":"Interrupted"}}"#);
    d.incoming(slot, Incoming::Limit(Ceiling::Tokens));
    d.caught(slot, Some(9.0));
    let limit = Limit {
        why: Ceiling::Tokens,
        most: Some(1_000_000),
    };
    assert_eq!((d.chat(slot).limit, d.chat(slot).broken), (Some(limit), true));
    // what the user sets then is for the next turn
    let mut background = d.shell.settings().background.clone();
    background.keeper.tokens = None;
    d.act(Action::SetBackground(background));
    assert_eq!(d.chat(slot).limit, Some(limit));
    assert_eq!(brief(&d.act(Action::GoOn { slot })), ["continue"]);
    d.says(slot, r#"{"turn":{"why":"continue"}}"#);
    assert_eq!(d.chat(slot).limit, None);
}

/// It runs a scheduled round while the app is there, also in a chat that is on the screen.
#[test]
fn a_chat_that_the_keeper_opens_is_shown_where_it_is() {
    let mut d = Drive::new();
    d.started(vec![item("a1", "One", FOLDER, false)]);
    d.tied(vec![]);
    let (slot, effects) = d.pick("a1");
    d.answer(
        call(&effects, "query chat a1"),
        Ok(&kept("a1", &["user one", "said re one"])),
    );
    assert_eq!(d.attached(held(9, "a1", Some(2)), &["user one", "said re one"]), slot);
    assert_eq!(d.shell.chats().len(), 1);
    // one that the app has a program for waits until that is gone
    let mut d = Drive::new();
    let slot = d.rested("b1");
    let effects = d.tied(vec![held(9, "b1", Some(2))]);
    assert_eq!(brief(&effects), ["query chats"]);
    let effects = d.gone(slot, None);
    assert_eq!(brief(&effects), ["query chat b1 until=2"]);
}

/// It began while the folder was trusted, so it goes as soon as no turn runs, and gets nothing new.
#[test]
fn a_kept_chat_does_not_keep_the_trust_that_was_taken_back() {
    let mut d = Drive::new();
    let folder = FOLDER.to_string();
    let effects = d.act(Action::Trust { folder, on: false });
    d.answer(call(&effects, &format!("trust {FOLDER} false")), Ok(OK));
    let slot = d.taken_over("a1", "go");
    d.act(Action::Show { slot });
    assert!(brief(&d.send(From::Window, "more")).is_empty());
    let effects = d.says(slot, DONE);
    assert!(brief(&effects).contains(&"close".to_string()), "{:?}", brief(&effects));
}

// ---- how the app leaves ----

#[test]
fn hanging_up_closes_no_chat() {
    let mut d = Drive::new();
    let slot = d.taken_over("a1", "go");
    let effects = d.act(Action::AskQuit);
    assert_eq!(brief(&effects), ["ask quit 1"]);
    assert_eq!(brief(&d.act(Action::QuitKeeping)), ["hang up", "quit"]);
    assert!(d.shell.ends() && d.gone(slot, None).is_empty());
    // nothing works, so nobody is asked
    let mut d = Drive::new();
    d.tied(vec![]);
    let effects = d.act(Action::AskQuit);
    let effects = d.answer(call(&effects, "query schedules"), Ok(&schedules(0)));
    assert_eq!(brief(&effects), ["hang up", "quit"]);
}

/// The user chooses this once and for all.
fn chooses(d: &mut Drive, leave: Leave) {
    let mut background = d.shell.settings().background.clone();
    background.leave = leave;
    assert_eq!(brief(&d.act(Action::SetBackground(background))), ["keep"]);
}

#[test]
fn a_kept_answer_is_not_asked_again_and_can_be_changed() {
    let working = || {
        let mut d = Drive::new();
        d.tied(vec![]);
        d.working("a1");
        d
    };
    for (leave, comes) in [(Leave::Keep, vec!["hang up", "quit"]), (Leave::Stop, vec!["stop all"])] {
        let mut d = working();
        chooses(&mut d, leave);
        assert_eq!(brief(&d.act(Action::AskQuit)), comes);
        let mut d = working();
        chooses(&mut d, leave);
        chooses(&mut d, Leave::Ask);
        assert_eq!(brief(&d.act(Action::AskQuit)), ["ask quit 1"]);
        // it was an answer to another question than the one that is asked without a keeper
        let mut d = Drive::new();
        d.working("a1");
        chooses(&mut d, leave);
        assert_eq!(brief(&d.act(Action::AskQuit)), ["ask quit 1"]);
    }
}

/// The answer is about work that goes on. When there is none, what comes at its time is not to end without
/// a word.
#[test]
fn a_kept_stop_leaves_schedules_alone_when_nothing_works() {
    let mut d = Drive::new();
    d.tied(vec![]);
    chooses(&mut d, Leave::Stop);
    let effects = d.act(Action::AskQuit);
    let effects = d.answer(call(&effects, "query schedules"), Ok(&schedules(2)));
    assert_eq!(brief(&effects), ["tell of 2 schedules"]);
    let mut background = d.shell.settings().background.clone();
    background.told = true;
    d.act(Action::SetBackground(background));
    assert_eq!(brief(&d.act(Action::AskQuit)), ["hang up", "quit"]);
}

#[test]
fn quitting_with_schedules_tells_once() {
    let mut d = Drive::new();
    d.tied(vec![]);
    let effects = d.act(Action::AskQuit);
    assert_eq!(brief(&effects), ["query schedules"]);
    let effects = d.answer(call(&effects, "query schedules"), Ok(&schedules(2)));
    assert_eq!(brief(&effects), ["tell of 2 schedules"]);
    let told = Background {
        told: true,
        ..Default::default()
    };
    d.act(Action::SetBackground(told));
    assert_eq!(brief(&d.act(Action::AskQuit)), ["hang up", "quit"]);
    // nobody is kept from quitting by a question that has no answer
    for fails in [true, false] {
        let mut d = Drive::new();
        d.tied(vec![]);
        let effects = d.act(Action::AskQuit);
        assert_eq!(d.shell.until(), Some(d.now + 1.0));
        let effects = match fails {
            true => d.answer(call(&effects, "query schedules"), Err("no")),
            false => {
                assert!(d.wait(0.9).is_empty());
                d.wait(0.2)
            }
        };
        assert_eq!(brief(&effects), ["hang up", "quit"]);
    }
    // without a keeper nothing comes at its time, and there is nothing to tell
    assert_eq!(brief(&Drive::new().act(Action::AskQuit)), ["quit"]);
}

/// Another version is not put in the place of one that works, whatever the user has chosen for quitting.
#[test]
fn an_update_waits_for_work_and_not_for_schedules() {
    let mut d = Drive::new();
    d.tied(vec![]);
    let slot = d.working("a1");
    chooses(&mut d, Leave::Keep);
    assert_eq!(brief(&d.act(Action::QuitToUpdate)), ["ask quit 1"]);
    d.says(slot, DONE);
    let effects = d.act(Action::QuitToUpdate);
    let effects = d.says(slot, &reply(&effects, "terminals", NOTHING));
    assert_eq!(brief(&effects), ["hang up", "quit"]);
}

#[test]
fn what_was_sent_goes_out_before_the_app_hangs_up() {
    let mut d = Drive::new();
    d.started(vec![item("a1", "One", FOLDER, false)]);
    d.tied(vec![]);
    let (_, effects) = d.pick("a1");
    assert!(brief(&d.send(From::Window, "go")).is_empty(), "it waits for the past");
    assert!(d.act(Action::QuitKeeping).is_empty());
    let effects = d.answer(call(&effects, "query chat a1"), Ok(&kept("a1", &[])));
    assert_eq!(
        brief(&effects),
        [
            format!("open a1 in {FOLDER}"),
            "message go".into(),
            "hang up".into(),
            "quit".into()
        ]
    );
}

#[test]
fn stopping_all_leaves_it_to_the_keeper() {
    let mut d = Drive::new();
    let slot = d.taken_over("a1", "go");
    d.tied(vec![held(8, "b1", Some(0))]); // which is not taken over yet
    assert_eq!(brief(&d.act(Action::Quit)), ["stop all"]);
    assert_eq!(brief(&d.gone(slot, None)), ["quit"]);
}

#[test]
fn a_dead_keeper_offers_to_go_on_and_sends_nothing() {
    let mut d = Drive::new();
    let slot = d.taken_over("a1", "go");
    let other = d.rested("b1");
    let mut effects = d.gone(slot, None);
    effects.extend(d.gone(other, None));
    effects.extend(d.on(Event::Tied(Tied::default())));
    assert!(
        effects.iter().all(|effect| matches!(effect, Effect::Call { .. })),
        "{:?}",
        brief(&effects)
    );
    assert_eq!(
        (d.chat(slot).trouble.clone(), d.chat(slot).broken),
        (Some(Trouble::Died), true)
    );
    assert_eq!((d.chat(other).trouble.clone(), d.chat(other).broken), (None, false));
    assert_eq!(d.shell.tie(), Tie::Alone);
}

#[test]
fn a_chat_of_the_keeper_is_not_open_elsewhere() {
    let by = |id: &str, holder: &str| waja_protocol::ChatItem {
        holder: Some(holder.into()),
        mode: None,
        ..item(id, id, FOLDER, true)
    };
    let mut d = Drive::new();
    let effects = d.tied(vec![]);
    d.answer(
        call(&effects, "query chats"),
        Ok(&chats(vec![
            by("k", "keeper"),
            by("t", "terminal"),
            item("o", "o", FOLDER, true),
        ])),
    );
    let open: Vec<bool> = d.shell.list().iter().map(|item| item.open).collect();
    assert_eq!(open, [false, true, true]);
    for (id, trouble) in [
        ("k", None),
        ("t", Some(Trouble::OpenElsewhere)),
        ("o", Some(Trouble::OpenElsewhere)),
    ] {
        let (slot, _) = d.pick(id);
        assert_eq!(d.chat(slot).trouble, trouble, "{id}");
    }
}

#[test]
fn without_a_keeper_all_is_as_before() {
    let mut d = Drive::new();
    let effects = d.on(Event::Started);
    let by = waja_protocol::ChatItem {
        holder: Some("keeper".into()),
        mode: None,
        ..item("k", "k", FOLDER, true)
    };
    d.answer(call(&effects, "query chats"), Ok(&chats(vec![by])));
    let (slot, _) = d.pick("k");
    assert_eq!(
        d.chat(slot).trouble,
        Some(Trouble::OpenElsewhere),
        "it is the one of another app"
    );
    let slot = d.working("a1");
    assert_eq!(brief(&d.act(Action::QuitKeeping)), ["close"]);
    assert_eq!(brief(&d.gone(slot, None)), ["quit"]);
    // and a chat that rests is let go as ever
    let mut d = Drive::new();
    let slot = d.rested("a1");
    let effects = d.wait(601.0);
    let effects = d.says(slot, &reply(&effects, "terminals", NOTHING));
    assert_eq!(brief(&effects), ["close"]);
}

/// The user quits, adds a denial to the settings of the app as the README tells, and starts
/// it again: the chat went on in the keeper meanwhile, in a program that knows nothing of the denial.
#[test]
fn a_kept_chat_is_held_to_a_new_denial() {
    for (what, permissions) in [
        ("another mode", serde_json::json!({"defaultMode": "default"})),
        ("a denial", serde_json::json!({"permissions": {"deny": ["Bash(rm *)"]}})),
    ] {
        let mut d = Drive::new();
        let mut settings = d.shell.settings().clone();
        settings.permissions = Permissions::read(&permissions);
        d.shell = waja_app::shell::Shell::new(settings, crate::drive::WAJA.into());
        let slot = d.taken_over("a1", "one");
        d.act(Action::Show { slot });
        d.says(slot, DONE);
        let effects = brief(&d.send(From::Window, "next"));
        assert!(!effects.contains(&"message next".to_string()), "{what}: {effects:?}");
    }
}
