//! New settings, and what waits for something else to end: a program keeps the settings it was
//! started with, and goes only when nothing runs in its terminals.

use waja_app::chat::{From, Sent, Slot, Trouble, Work};
use waja_app::port::Secret;
use waja_app::shell::{Action, Effect};
use waja_protocol::{Allow, Compose, Mode, PermissionMode, ToWaja};

use crate::drive::{
    DONE, Drive, FOLDER, NO_MODEL, NOTHING, OK, SERVER, TURN, brief, call, command, item, kept, opened, reply, session,
};

/// Changes the model, and gives what comes of it.
fn renewed(d: &mut Drive) -> Vec<Effect> {
    let effects = d.act(Action::SetModel { id: "m".into() });
    d.answer(call(&effects, "model m"), Ok("Model changed to m"))
}

/// A chat in the folder `cwd` that rests.
fn chat_in(d: &mut Drive, id: &str, cwd: &str) -> Slot {
    d.act(Action::NewChat {
        from: From::Window,
        cwd: Some(cwd.into()),
    });
    let slot = opened(&d.send(From::Window, "hi"));
    d.says(slot, &session(id));
    d.says(slot, TURN);
    d.says(slot, DONE);
    slot
}

#[test]
fn an_idle_chat_is_asked_before_it_goes() {
    let mut d = Drive::new();
    let slot = d.rested("a1");
    assert!(!d.chat(slot).has_old_settings());
    let effects = renewed(&mut d);
    assert_eq!(brief(&effects), ["query setup", "command terminals"]);
    let effects = d.says(slot, &reply(&effects, "terminals", NOTHING));
    assert_eq!(brief(&effects), ["close"]);
    d.gone(slot, None);
    assert!(!d.chat(slot).has_old_settings());
    assert_eq!(
        brief(&d.send(From::Window, "more")),
        [format!("open a1 in {FOLDER}"), "message more".into()]
    );
}

#[test]
fn what_runs_in_a_chat_keeps_its_program() {
    for output in [SERVER, "Error: no\n"] {
        let mut d = Drive::new();
        let slot = d.rested("a1");
        let effects = renewed(&mut d);
        assert!(d.says(slot, &reply(&effects, "terminals", output)).is_empty());
        assert!(d.chat(slot).has_old_settings(), "the screens say so");
        assert!(d.wait(5.0).is_empty(), "it is not asked over and over");
        // it goes on as before
        assert_eq!(brief(&d.send(From::Window, "more")), ["message more"]);
        d.says(slot, TURN);
        assert!(d.act(Action::Renew { slot }).is_empty(), "not while it works");
        // the turn may have ended what ran
        let effects = d.says(slot, DONE);
        assert_eq!(brief(&effects), ["query chats", "command terminals"]);
        d.says(slot, &reply(&effects, "terminals", output));
        assert!(d.chat(slot).has_old_settings());
        // until the user says so
        assert_eq!(brief(&d.act(Action::Renew { slot })), ["close"]);
        assert!(d.act(Action::Renew { slot }).is_empty());
        d.gone(slot, None);
        assert!(!d.chat(slot).has_old_settings());
        assert!(
            d.act(Action::Renew { slot }).is_empty(),
            "there is nothing to begin anew"
        );
        assert_eq!(brief(&d.send(From::Window, "again"))[0], format!("open a1 in {FOLDER}"));
    }
}

#[test]
fn what_is_sent_meanwhile_waits_for_the_answer() {
    let mut d = Drive::new();
    let slot = d.rested("a1");
    let effects = renewed(&mut d);
    assert!(d.send(From::Window, "two").is_empty());
    assert_eq!(d.sent(slot)[1], ("two", Sent::Queued));
    assert_eq!(
        brief(&d.says(slot, &reply(&effects, "terminals", SERVER))),
        ["message two"],
        "to the program that stays"
    );
    d.says(slot, TURN);
    let effects = d.says(slot, DONE);
    d.send(From::Window, "three");
    assert_eq!(brief(&d.says(slot, &reply(&effects, "terminals", NOTHING))), ["close"]);
    assert_eq!(
        brief(&d.gone(slot, None)),
        [format!("open a1 in {FOLDER}"), "message three".into()],
        "to a new one"
    );
    assert_eq!(d.sent(slot)[2], ("three", Sent::Read));
}

#[test]
fn a_program_that_does_not_answer_keeps_no_message() {
    let mut d = Drive::new();
    let slot = d.rested("a1");
    let effects = renewed(&mut d);
    d.send(From::Window, "two");
    assert!(d.wait(9.9).is_empty());
    assert_eq!(brief(&d.wait(0.1)), ["message two"]);
    assert!(d.chat(slot).has_old_settings());
    assert!(
        d.says(slot, &reply(&effects, "terminals", NOTHING)).is_empty(),
        "a late answer closes nothing"
    );
}

#[test]
fn a_turn_that_begins_meanwhile_comes_first() {
    let mut d = Drive::new();
    let slot = d.rested("a1");
    let effects = renewed(&mut d);
    d.send(From::Window, "two");
    let turn = d.says(slot, r#"{"turn":{"why":"background"}}"#);
    assert_eq!(brief(&turn), ["message two"], "it joins that turn");
    assert!(d.says(slot, &reply(&effects, "terminals", NOTHING)).is_empty());
    let number = d.number(slot, "two");
    d.says(slot, &format!(r#"{{"queued":{{"id":{number}}}}}"#));
    d.says(slot, &format!(r#"{{"read":{{"id":{number}}}}}"#));
    let effects = d.says(slot, DONE);
    assert_eq!(brief(&effects), ["query chats", "command terminals"]);
}

#[test]
fn a_busy_chat_is_asked_when_it_comes_to_rest() {
    let mut d = Drive::new();
    let slot = d.working("a1");
    d.send(From::Window, "next");
    let number = d.number(slot, "next");
    d.says(slot, &format!(r#"{{"queued":{{"id":{number}}}}}"#));
    assert_eq!(brief(&renewed(&mut d)), ["query setup"]);
    assert!(d.chat(slot).has_old_settings(), "this turn goes on with them");
    assert_eq!(brief(&d.says(slot, DONE)), ["query chats"], "there is a queue");
    d.says(slot, r#"{"turn":{"why":"queue"}}"#);
    d.says(slot, &format!(r#"{{"read":{{"id":{number}}}}}"#));
    let effects = d.says(slot, DONE);
    assert_eq!(brief(&effects), ["query chats", "command terminals"]);
}

#[test]
fn changing_permissions_preserves_a_pending_approval_and_applies_to_the_follow_up() {
    let mut d = Drive::new();
    d.act(Action::SetPermission(PermissionMode::Manual));
    let slot = d.working("a1");
    d.says(
        slot,
        r#"{"ask":{"id":4,"step":1,"tool":"terminal","args":{},"cwd":"/work","reason":"change"}}"#,
    );
    let ask = d.chat(slot).asks[0].id;
    let effects = d.act(Action::SetPermission(PermissionMode::Auto));
    assert!(matches!(&effects[..], [Effect::Keep(settings)] if settings.permissions.mode == PermissionMode::Auto));
    assert!(d.send(From::Window, "next").is_empty());
    assert_eq!(d.chat(slot).active_permission(), Some((PermissionMode::Manual, false)));
    assert_eq!(d.chat(slot).asks[0].answered, None);
    assert_eq!(d.sent(slot)[1], ("next", Sent::Queued));
    assert_eq!(
        brief(&d.act(Action::Answer {
            slot,
            ask,
            allow: Allow::No
        })),
        ["answer 4 No"]
    );
    d.says(slot, r#"{"asked":{"id":4,"allow":"no"}}"#);
    let effects = d.says(slot, DONE);
    assert_eq!(brief(&effects), ["query chats", "command terminals"]);
    assert_eq!(brief(&d.says(slot, &reply(&effects, "terminals", NOTHING))), ["close"]);
    let effects = d.gone(slot, None);
    assert_eq!(brief(&effects), [format!("open a1 in {FOLDER}"), "message next".into()]);
    assert!(matches!(&effects[0], Effect::Open { open, .. } if open.permissions.mode == PermissionMode::Auto));
    assert_eq!(d.sent(slot)[1], ("next", Sent::Read));
}

#[test]
fn reverting_the_permission_cancels_only_its_own_terminal_check() {
    for model_changed in [false, true] {
        let mut d = Drive::new();
        let slot = d.rested("a1");
        let mut effects = d.act(Action::SetPermission(PermissionMode::Plan));
        if model_changed {
            effects = renewed(&mut d);
        }
        d.act(Action::SetPermission(PermissionMode::Auto));
        assert_eq!(d.chat(slot).has_old_settings(), model_changed);
        let end = d.says(slot, &reply(&effects, "terminals", NOTHING));
        if model_changed {
            assert_eq!(brief(&end), ["close"]);
        } else {
            assert!(end.is_empty());
            assert_eq!(brief(&d.send(From::Window, "next")), ["message next"]);
        }
    }
}

#[test]
fn managed_permission_limits_still_apply_during_work() {
    let mut d = Drive::new();
    let mut settings = d.shell.settings().clone();
    settings.permissions.mode = PermissionMode::Manual;
    settings.permissions.always_ask = true;
    settings.permissions.disable_auto = true;
    settings.permissions.disable_bypass = true;
    d.shell = waja_app::shell::Shell::new(settings, crate::drive::WAJA.into());
    let slot = d.working("a1");
    for mode in [PermissionMode::Auto, PermissionMode::Bypass] {
        assert!(d.act(Action::SetPermission(mode)).is_empty());
        assert_eq!(d.shell.settings().permissions.mode, PermissionMode::Manual);
    }
    d.act(Action::SetPermission(PermissionMode::Plan));
    assert!(d.shell.settings().permissions.always_ask);
    assert_eq!(d.chat(slot).active_permission(), Some((PermissionMode::Manual, true)));
}

#[test]
fn each_queued_message_keeps_its_permissions_when_the_selection_changes_back() {
    let mut d = Drive::new();
    let slot = d.working("a1");
    assert_eq!(brief(&d.send(From::Window, "queued")), ["message queued"]);
    let number = d.number(slot, "queued");
    d.says(slot, &format!(r#"{{"queued":{{"id":{number}}}}}"#));
    d.act(Action::SetPermission(PermissionMode::Plan));
    assert!(d.send(From::Window, "plan").is_empty());
    d.act(Action::SetPermission(PermissionMode::Auto));
    assert!(d.send(From::Window, "auto").is_empty());
    assert_eq!(brief(&d.says(slot, DONE)), ["query chats"]);
    d.says(slot, r#"{"turn":{"why":"queue"}}"#);
    d.says(slot, &format!(r#"{{"read":{{"id":{number}}}}}"#));
    for (text, mode) in [("plan", PermissionMode::Plan), ("auto", PermissionMode::Auto)] {
        let effects = d.says(slot, DONE);
        assert_eq!(brief(&d.says(slot, &reply(&effects, "terminals", NOTHING))), ["close"]);
        let effects = d.gone(slot, None);
        assert_eq!(
            brief(&effects),
            [format!("open a1 in {FOLDER}"), format!("message {text}")]
        );
        assert_eq!(d.chat(slot).active_permission(), Some((mode, false)));
        d.says(slot, TURN);
    }
    assert_eq!(brief(&d.says(slot, DONE)), ["query chats"]);
}

#[test]
fn a_terminal_blocks_new_permissions_without_losing_the_message_or_ending_the_terminal() {
    for timeout in [false, true] {
        let mut d = Drive::new();
        let slot = d.rested("a1");
        let effects = d.act(Action::SetPermission(PermissionMode::Plan));
        assert!(d.send(From::Window, "safe").is_empty());
        let blocked = if timeout {
            d.wait(10.0)
        } else {
            d.says(slot, &reply(&effects, "terminals", SERVER))
        };
        assert!(blocked.is_empty());
        assert_eq!(d.chat(slot).active_permission(), Some((PermissionMode::Auto, false)));
        assert_eq!(d.sent(slot)[1], ("safe", Sent::Lost));
        assert!(d.chat(slot).note.is_some());
        let id = d.number(slot, "safe");
        let effects = d.act(Action::SendAgain { slot, id });
        assert_eq!(brief(&effects), ["command terminals"]);
        assert_eq!(brief(&d.says(slot, &reply(&effects, "terminals", NOTHING))), ["close"]);
        assert_eq!(
            brief(&d.gone(slot, None)),
            [format!("open a1 in {FOLDER}"), "message safe".into()]
        );
        assert_eq!(d.chat(slot).active_permission(), Some((PermissionMode::Plan, false)));
    }
}

fn with_access(d: &mut Drive, name: &str, mode: Mode) -> Slot {
    d.act(Action::NewChat {
        from: From::Window,
        cwd: None,
    });
    d.act(Action::Compose {
        slot: d.shell.shown(),
        options: Compose {
            mode,
            ..Default::default()
        },
    });
    let slot = opened(&d.send(From::Window, "start"));
    d.says(
        slot,
        &format!(r#"{{"session":{{"id":"{name}","protocol":2,"features":["turn_access"]}}}}"#),
    );
    d.says(slot, TURN);
    slot
}

fn change_id(effects: &[Effect], slot: Slot, generation: u64, enabled: bool) -> u64 {
    let Effect::Send {
        slot: sent,
        message:
            ToWaja::TurnAccess {
                id,
                generation: seen,
                enabled: grant,
            },
    } = &effects[0]
    else {
        panic!("expected a live permission request")
    };
    assert_eq!((*sent, *seen, *grant), (slot, generation, enabled));
    *id
}

fn acknowledged(id: u64) -> String {
    format!(r#"{{"reply":{{"id":{id},"code":0,"output":""}}}}"#)
}

#[test]
fn turn_access_only_changes_the_confirmed_chat_after_the_matching_reply() {
    let mut d = Drive::new();
    let other = with_access(&mut d, "a1", Mode::Build);
    let slot = with_access(&mut d, "b2", Mode::Goal);
    assert_eq!(d.chat(slot).turn_access_target(), Some(1));
    assert!(
        d.act(Action::ConfirmFullAccess {
            slot: other,
            generation: 1
        })
        .is_empty()
    );
    let effects = d.act(Action::ConfirmFullAccess { slot, generation: 1 });
    assert_eq!(effects.len(), 1);
    let id = change_id(&effects, slot, 1, true);
    assert!(d.chat(slot).turn_access_pending());
    assert!(d.act(Action::ConfirmFullAccess { slot, generation: 1 }).is_empty());
    assert!(d.act(Action::SetPermission(PermissionMode::Bypass)).is_empty());
    assert!(d.says(other, &acknowledged(id)).is_empty());
    assert!(d.says(slot, &acknowledged(id + 1)).is_empty());
    assert_eq!(d.shell.settings().permissions.mode, PermissionMode::Auto);
    assert_eq!(d.chat(slot).active_permission(), Some((PermissionMode::Auto, false)));
    // An unknown read is not a new task. Actual queued messages are
    // tested below with the id that the client sent.
    d.says(slot, r#"{"read":{"id":999999}}"#);
    assert!(d.chat(slot).turn_access_pending());
    assert_eq!(brief(&d.says(slot, &acknowledged(id))), ["keep"]);
    assert_eq!(d.shell.settings().permissions.mode, PermissionMode::Bypass);
    d.says(slot, r#"{"read":{"id":999999}}"#);
    assert_eq!(d.chat(slot).active_permission(), Some((PermissionMode::Bypass, false)));
    assert_eq!(d.chat(other).active_permission(), Some((PermissionMode::Auto, false)));
    assert!(!d.chat(slot).turn_access_pending());
    d.act(Action::Show { slot: other });
    assert_eq!(d.chat(other).turn_access_target(), Some(1));
    let grant = d.act(Action::ConfirmFullAccess {
        slot: other,
        generation: 1,
    });
    let second = change_id(&grant, other, 1, true);
    d.says(other, &acknowledged(second));
    assert_eq!(d.chat(other).active_permission(), Some((PermissionMode::Bypass, false)));
    d.act(Action::Show { slot });
    let effects = d.act(Action::SetPermission(PermissionMode::Plan));
    let revoke = change_id(&effects, slot, 1, false);
    assert!(d.chat(slot).turn_access_pending());
    assert_eq!(d.chat(slot).active_permission(), Some((PermissionMode::Bypass, false)));
    d.says(slot, &acknowledged(revoke));
    assert_eq!(d.chat(slot).active_permission(), Some((PermissionMode::Auto, false)));
    assert_eq!(d.chat(other).active_permission(), Some((PermissionMode::Bypass, false)));
    assert_eq!(d.shell.settings().permissions.mode, PermissionMode::Plan);

    d.act(Action::Show { slot: other });
    d.act(Action::Page(waja_app::shell::Page::Setup));
    let settings = d.act(Action::SetPermission(PermissionMode::Auto));
    assert!(!settings.iter().any(|e| matches!(
        e,
        Effect::Send {
            message: ToWaja::TurnAccess { .. },
            ..
        }
    )));
    assert!(d.chat(other).has_turn_access());
}

#[test]
fn turn_access_respects_host_and_process_policy() {
    for restriction in ["manual", "always", "legacy", "disable", "deny"] {
        let mut d = Drive::new();
        let mut settings = d.shell.settings().clone();
        match restriction {
            "manual" => settings.permissions.mode = PermissionMode::Manual,
            "always" => settings.permissions.always_ask = true,
            "legacy" => settings.every = true,
            "disable" => settings.permissions.disable_bypass = true,
            _ => settings.permissions.deny_prompts = true,
        }
        d.shell = waja_app::shell::Shell::new(settings, crate::drive::WAJA.into());
        let slot = with_access(&mut d, "a1", Mode::Build);
        assert_eq!(d.chat(slot).turn_access_target(), None, "{restriction}");
        assert!(d.act(Action::ConfirmFullAccess { slot, generation: 1 }).is_empty());
    }
}

#[test]
fn turn_access_holds_follow_ups_at_the_policy_selected_when_sent() {
    let mut d = Drive::new();
    let slot = with_access(&mut d, "a1", Mode::Build);
    let id = change_id(&d.act(Action::ConfirmFullAccess { slot, generation: 1 }), slot, 1, true);
    assert!(d.send(From::Window, "auto").is_empty());
    assert_eq!(brief(&d.says(slot, &acknowledged(id))), ["keep"]);
    assert!(d.send(From::Window, "full").is_empty());
    assert_eq!(brief(&d.says(slot, DONE)), ["query chats", "message auto"]);
    assert_eq!(d.chat(slot).active_permission(), Some((PermissionMode::Auto, false)));
    d.says(slot, TURN);
    let effects = d.says(slot, DONE);
    assert_eq!(brief(&d.says(slot, &reply(&effects, "terminals", NOTHING))), ["close"]);
    let effects = d.gone(slot, None);
    assert_eq!(brief(&effects), [format!("open a1 in {FOLDER}"), "message full".into()]);
    assert_eq!(d.chat(slot).active_permission(), Some((PermissionMode::Bypass, false)));
}

#[test]
fn turn_access_requires_support_and_a_user_task_without_an_open_question() {
    let mut d = Drive::new();
    let old = d.working("a1");
    assert_eq!(d.chat(old).turn_access_target(), None);
    let plan = with_access(&mut d, "b2", Mode::Plan);
    d.act(Action::Compose {
        slot: Some(plan),
        options: Compose::default(),
    });
    assert_eq!(d.chat(plan).turn_access_target(), None, "the submitted mode counts");
    let slot = with_access(&mut d, "c3", Mode::Build);
    d.says(
        slot,
        r#"{"ask":{"id":4,"step":1,"tool":"terminal","args":{},"cwd":"/work","reason":"change"}}"#,
    );
    assert!(d.act(Action::ConfirmFullAccess { slot, generation: 1 }).is_empty());
    assert_eq!(d.chat(slot).asks[0].answered, None);
    d.says(slot, r#"{"asked":{"id":4,"allow":"no"}}"#);
    d.says(
        slot,
        r#"{"choice":{"id":8,"question":"Pick","options":[{"label":"A"},{"label":"B"}]}}"#,
    );
    assert_eq!(d.chat(slot).turn_access_target(), None);
    d.says(slot, r#"{"chosen":{"id":8}}"#);
    d.send(From::Window, "follow up");
    assert_eq!(d.chat(slot).turn_access_target(), None);
    let next = d.number(slot, "follow up");
    d.says(slot, &format!(r#"{{"read":{{"id":{next}}}}}"#));
    assert_eq!(d.chat(slot).turn_access_target(), Some(2));
    assert!(d.act(Action::ConfirmFullAccess { slot, generation: 1 }).is_empty());
    d.says(slot, DONE);
    d.says(slot, r#"{"turn":{"why":"background"}}"#);
    assert_eq!(d.chat(slot).turn_access_target(), None);
}

#[test]
fn turn_access_ignores_refusals_cancellations_and_late_grants() {
    for how in ["bad", "refused", "cancel", "done", "restart", "gone", "error"] {
        let mut d = Drive::new();
        let slot = with_access(&mut d, "a1", Mode::Build);
        let id = change_id(&d.act(Action::ConfirmFullAccess { slot, generation: 1 }), slot, 1, true);
        match how {
            "bad" => {
                d.says(slot, &format!(r#"{{"bad":{{"id":{id},"text":"no"}}}}"#));
            }
            "refused" => {
                d.says(slot, &format!(r#"{{"reply":{{"id":{id},"code":1,"output":"no"}}}}"#));
            }
            "cancel" => {
                let revoke = change_id(&d.act(Action::SetPermission(PermissionMode::Auto)), slot, 1, false);
                assert!(d.says(slot, &acknowledged(id)).is_empty());
                d.says(slot, &acknowledged(revoke));
            }
            "done" => {
                d.says(slot, DONE);
                d.says(slot, TURN);
            }
            "restart" => {
                d.says(slot, &session("a1"));
            }
            "gone" => {
                d.gone(slot, None);
            }
            _ => {
                d.says(slot, r#"{"error":{"text":"Interrupted"}}"#);
            }
        }
        assert!(d.says(slot, &acknowledged(id)).is_empty());
        assert!(!d.chat(slot).turn_access_pending(), "{how}");
        assert_eq!(d.shell.settings().permissions.mode, PermissionMode::Auto, "{how}");
        assert_ne!(
            d.chat(slot).active_permission(),
            Some((PermissionMode::Bypass, false)),
            "{how}"
        );
    }
}

#[test]
fn a_folder_that_is_not_trusted_any_more_gives_nothing() {
    let mut d = Drive::new();
    let (idle, busy) = (
        chat_in(&mut d, "a1", "/work/app"),
        chat_in(&mut d, "b2", "/work/app/src"),
    );
    let beside = chat_in(&mut d, "c3", "/work/apple");
    d.act(Action::Show { slot: busy });
    d.send(From::Window, "more");
    d.says(busy, TURN);
    let trust = |d: &mut Drive, on: bool| {
        let folder = "/work/app".to_string();
        let effects = d.act(Action::Trust { folder, on });
        d.answer(call(&effects, &format!("trust /work/app {on}")), Ok(OK))
    };
    // a folder that is trusted now is like any other change
    let effects = trust(&mut d, true);
    assert_eq!(brief(&effects), ["query folder", "command terminals"]);
    d.says(idle, &reply(&effects, "terminals", SERVER));
    assert!(d.chat(idle).has_old_settings());
    assert!(!d.chat(beside).has_old_settings());
    // the trust is taken back: nothing is asked
    let effects = trust(&mut d, false);
    assert_eq!(brief(&effects), ["query folder", "close"]);
    assert!(matches!(effects[1], Effect::Close { slot } if slot == idle));
    assert!(
        matches!(d.chat(busy).work, Work::Busy { .. }),
        "a turn comes to its end"
    );
    assert!(!d.chat(beside).has_old_settings());
    renewed(&mut d); // which does not make it trusted
    assert_eq!(brief(&d.says(busy, DONE)), ["query chats", "close"]);
}

/// The trust in the folder of all chats is taken back. Gives what comes of it when that is done.
fn distrusted(d: &mut Drive) -> Vec<Effect> {
    let effects = d.act(Action::Trust {
        folder: FOLDER.into(),
        on: false,
    });
    d.answer(call(&effects, &format!("trust {FOLDER} false")), Ok(OK))
}

#[test]
fn nothing_new_goes_to_a_program_whose_folder_lost_its_trust() {
    let mut d = Drive::new();
    let slot = d.working("a1");
    d.says(slot, r#"{"delta":{"text":"I will"}}"#);
    distrusted(&mut d);
    assert!(d.send(From::Window, "two").is_empty());
    assert!(d.send(From::Window, "three").is_empty());
    assert_eq!(d.sent(slot)[1..], [("two", Sent::Queued), ("three", Sent::Queued)]);
    assert!(matches!(d.chat(slot).work, Work::Busy { .. }), "the turn may finish");
    assert_eq!(brief(&d.says(slot, DONE)), ["query chats", "close"]);
    assert!(d.send(From::Window, "four").is_empty());
    assert_eq!(
        brief(&d.gone(slot, None)),
        [
            format!("open a1 in {FOLDER}"),
            "message two".into(),
            "message three".into(),
            "message four".into()
        ],
        "all to the next one"
    );
    assert!(!d.chat(slot).has_old_settings());
}

#[test]
fn a_queue_does_not_keep_a_program_whose_folder_lost_its_trust() {
    let mut d = Drive::new();
    let slot = d.working("a1");
    for text in ["two", "three"] {
        d.send(From::Window, text);
    }
    // one is in the queue, and nothing was said of the other yet
    let number = d.number(slot, "two");
    d.says(slot, &format!(r#"{{"queued":{{"id":{number}}}}}"#));
    distrusted(&mut d);
    d.send(From::Window, "four");
    d.says(slot, r#"{"assistant":{"text":"hi"}}"#);
    assert_eq!(
        brief(&d.says(slot, DONE)),
        ["query chats", "close"],
        "it does not go on with them"
    );
    let effects = d.gone(slot, None);
    assert_eq!(
        d.sent(slot)[1..],
        [("two", Sent::Lost), ("three", Sent::Lost), ("four", Sent::Read)]
    );
    assert_eq!(brief(&effects), [format!("open a1 in {FOLDER}"), "message four".into()]);
    let id = d.number(slot, "two");
    assert_eq!(brief(&d.act(Action::SendAgain { slot, id })), ["message two"]);
}

#[test]
fn a_turn_that_begins_as_its_program_closes_can_be_gone_on_with() {
    // a turn of the queue begins behind a failed one before the program hears that it has to end
    for told in [true, false] {
        let mut d = Drive::new();
        let slot = d.working("a1");
        d.says(slot, r#"{"delta":{"text":"I will"}}"#);
        d.send(From::Window, "two");
        let number = d.number(slot, "two");
        d.says(slot, &format!(r#"{{"queued":{{"id":{number}}}}}"#));
        distrusted(&mut d);
        let failed = r#"{"error":{"text":"custom answered 401"}}"#;
        assert_eq!(brief(&d.says(slot, failed)), ["query chats", "close"]);
        d.says(slot, r#"{"turn":{"why":"queue"}}"#);
        d.says(slot, &format!(r#"{{"read":{{"id":{number}}}}}"#));
        d.says(slot, r#"{"usage":{}}"#);
        assert_eq!(d.chat(slot).work, Work::Stopping);
        if told {
            d.says(slot, r#"{"error":{"text":"Interrupted"}}"#);
        }
        d.gone(slot, None);
        assert_eq!(d.sent(slot)[1], ("two", Sent::Read));
        assert_eq!(d.chat(slot).trouble, Some(Trouble::Died), "nobody answered it");
        assert_eq!(
            brief(&d.act(Action::GoOn { slot })),
            [format!("open a1 in {FOLDER}"), "continue".into()]
        );
    }
}

#[test]
fn what_is_sent_while_the_trust_is_taken_back_waits() {
    let take_back = || Action::Trust {
        folder: FOLDER.into(),
        on: false,
    };
    let word = format!("trust {FOLDER} false");
    for (answer, goes_on) in [(Ok(OK), false), (Err("no"), true)] {
        let mut d = Drive::new();
        let slot = d.working("a1");
        let effects = d.act(take_back());
        assert!(d.send(From::Window, "two").is_empty(), "it may be done by now");
        let effects = brief(&d.answer(call(&effects, &word), answer));
        assert_eq!(effects.contains(&"message two".to_string()), goes_on, "{effects:?}");
        assert_eq!(d.sent(slot)[1], ("two", Sent::Queued));
    }
    // nor is a program started that might still find the trust
    let mut d = Drive::new();
    let slot = d.rested("a1");
    d.gone(slot, None);
    let effects = d.act(take_back());
    assert!(d.send(From::Window, "two").is_empty());
    let effects = brief(&d.answer(call(&effects, &word), Ok(OK)));
    let sent = [format!("open a1 in {FOLDER}"), "message two".to_string()];
    assert!(effects.ends_with(&sent), "{effects:?}");
    // a folder that gets trust holds nothing up
    let mut d = Drive::new();
    d.working("a1");
    d.act(Action::Trust {
        folder: FOLDER.into(),
        on: true,
    });
    assert_eq!(brief(&d.send(From::Window, "two")), ["message two"]);
}

// ---- names ----

#[test]
fn a_name_that_waits_for_the_end_is_given_behind_it() {
    let rename = || Action::Rename {
        chat: "a1".into(),
        title: "First".into(),
    };
    // the chat was closed by itself, and for the terminal
    for leaves in [false, true] {
        let mut d = Drive::new();
        let slot = d.rested("a1");
        if leaves {
            d.act(Action::ToTerminal { slot });
        } else {
            let asked = d.wait(600.0);
            assert_eq!(brief(&d.says(slot, &reply(&asked, "terminals", NOTHING))), ["close"]);
        }
        assert!(d.act(rename()).is_empty());
        let effects = d.gone(slot, None);
        assert_eq!(brief(&effects)[0], "rename a1 First");
        assert_eq!(brief(&effects).len(), if leaves { 2 } else { 1 });
        let effects = d.answer(call(&effects, "rename a1 First"), Ok(OK));
        assert_eq!(brief(&effects), ["query chats"]);
    }
    // a message has to wait for it
    let mut d = Drive::new();
    let slot = d.rested("a1");
    let asked = d.wait(600.0);
    d.says(slot, &reply(&asked, "terminals", NOTHING));
    d.act(rename());
    d.send(From::Window, "two");
    let effects = d.gone(slot, None);
    assert_eq!(brief(&effects), ["rename a1 First"]);
    let effects = d.answer(call(&effects, "rename a1 First"), Err("no"));
    assert_eq!(brief(&effects), [format!("open a1 in {FOLDER}"), "message two".into()]);
    assert_eq!(d.chat(slot).note.as_deref(), Some("no"));
}

#[test]
fn a_name_for_a_chat_that_is_gone_holds_nothing_up() {
    let mut d = Drive::new();
    d.started(vec![item("a1", "One", FOLDER, false)]);
    let (slot, effects) = d.pick("a1");
    let named = d.act(Action::Rename {
        chat: "a1".into(),
        title: "First".into(),
    });
    let why = "No chat with the id 'a1'";
    d.answer(call(&effects, "query chat a1"), Err(why));
    assert_eq!(d.chat(slot).note.as_deref(), Some(why));
    assert_eq!(
        brief(&d.send(From::Window, "hello")),
        [format!("open new in {FOLDER}"), "message hello".into()]
    );
    d.answer(call(&named, "rename a1 First"), Err(why));
    assert_eq!(d.shell.list_note(), Some(why));
}

#[test]
fn a_name_that_the_program_did_not_give_is_given_behind_it() {
    let mut d = Drive::new();
    let slot = d.rested("a1");
    let effects = d.act(Action::Rename {
        chat: "a1".into(),
        title: "First".into(),
    });
    command(&effects, "chat rename a1 First");
    assert_eq!(brief(&d.gone(slot, None)), ["rename a1 First"]);
}

// ---- the end ----

#[test]
fn quitting_waits_for_what_changes_something() {
    let deleted = Action::Delete { chat: "z9".into() };
    let key = Action::SetKey {
        provider: "litellm".into(),
        key: Secret::new("sk-test-1234".into()),
    };
    for (action, word, answer) in [
        (Action::SetModel { id: "m".into() }, "model m", "Changed"),
        (key, "key litellm", OK),
        (deleted, "delete z9", OK),
    ] {
        let mut d = Drive::new();
        d.started(vec![item("z9", "Nine", FOLDER, false)]);
        let running = d.act(action);
        assert!(d.act(Action::AskQuit).is_empty(), "{word} runs");
        assert!(d.wait(5.0).is_empty());
        assert_eq!(brief(&d.answer(call(&running, word), Ok(answer))), ["quit"]);
    }
    // a question is nothing to wait for
    let mut d = Drive::new();
    d.started(vec![item("z9", "Nine", FOLDER, false)]);
    let (_, asked) = d.pick("z9");
    assert_eq!(brief(&d.act(Action::Quit)), ["quit"]);
    assert!(d.answer(call(&asked, "query chat z9"), Ok(&kept("z9", &[]))).is_empty());
    // what is told meanwhile does not matter
    let mut d = Drive::new();
    let slot = d.rested("a1");
    let asked = d.moves(FOLDER);
    d.act(Action::Quit);
    assert!(d.answer(call(&asked, "query setup"), Ok(NO_MODEL)).is_empty());
    assert_eq!(brief(&d.gone(slot, None)), ["quit"]);
    // what waits for a program is done first
    let mut d = Drive::new();
    let slot = d.rested("a1");
    d.act(Action::Delete { chat: "a1".into() });
    assert!(d.act(Action::Quit).is_empty());
    let effects = d.gone(slot, None);
    assert_eq!(brief(&effects), ["delete a1"]);
    assert_eq!(brief(&d.answer(call(&effects, "delete a1"), Ok(OK))), ["quit"]);
}

#[test]
fn unrestricted_access_is_bound_to_the_message_not_the_latest_setting() {
    for mode in [PermissionMode::Auto, PermissionMode::Bypass] {
        let mut d = Drive::new();
        d.act(Action::SetPermission(mode));
        let slot = with_access(&mut d, "a1", Mode::Build);
        assert!(!d.chat(slot).unrestricted());
        assert_eq!(brief(&d.act(Action::AllowAllCommands)), ["keep"]);
        assert!(!d.chat(slot).unrestricted());
        assert!(d.send(From::Window, "unrestricted").is_empty());
        assert_eq!(brief(&d.act(Action::SetEvery { every: false })), ["keep"]);
        assert!(d.send(From::Window, "ordinary").is_empty());
        for (text, all) in [("unrestricted", true), ("ordinary", false)] {
            let effects = d.says(slot, DONE);
            assert_eq!(brief(&d.says(slot, &reply(&effects, "terminals", NOTHING))), ["close"]);
            let effects = d.gone(slot, None);
            assert_eq!(
                brief(&effects),
                [format!("open a1 in {FOLDER}"), format!("message {text}")]
            );
            let Effect::Open { open, .. } = &effects[0] else {
                panic!()
            };
            assert_eq!(open.permissions.mode, mode);
            assert_eq!(open.permissions.unrestricted(), all);
            assert_eq!(open.permissions.argument().contains("allowAllCommands"), all);
            d.says(slot, TURN);
            assert_eq!(d.chat(slot).unrestricted(), all);
        }
    }
}

#[test]
fn all_commands_does_not_upgrade_restricted_modes_or_override_required_policies() {
    let mut d = Drive::new();
    d.act(Action::RunWithoutPrompts);
    d.act(Action::AllowAllCommands);
    assert!(!d.shell.settings().without_prompts);
    for mode in PermissionMode::ALL {
        d.act(Action::SetPermission(mode));
        let p = &d.shell.settings().permissions;
        assert!(p.allow_all_commands);
        assert_eq!(
            p.unrestricted(),
            matches!(mode, PermissionMode::Auto | PermissionMode::Bypass)
        );
    }
    d.act(Action::RunWithoutPrompts);
    assert!(!d.shell.settings().permissions.allow_all_commands);
    d.act(Action::AllowAllCommands);
    d.act(Action::SetEvery { every: true });
    assert!(!d.shell.settings().permissions.allow_all_commands);

    for opt in [
        serde_json::json!({"alwaysAsk":true}),
        serde_json::json!({"denyInsteadOfPrompting":true}),
        serde_json::json!({"disableBypassPermissionsMode":"disable"}),
        serde_json::json!({"rules":[{"action":"shell","resource":"*","effect":"deny"}]}),
    ] {
        let mut d = Drive::new();
        let mut s = d.shell.settings().clone();
        s.permissions = waja_protocol::Permissions::read(&serde_json::json!({"permissions":opt}));
        d.shell = waja_app::shell::Shell::new(s, crate::drive::WAJA.into());
        assert!(d.act(Action::AllowAllCommands).is_empty());
        assert!(!d.shell.settings().permissions.allow_all_commands);
    }
}

#[test]
fn run_without_prompts_only_changes_future_messages_and_keeps_queued_choices() {
    let mut d = Drive::new();
    let slot = d.working("a1");
    assert_eq!(brief(&d.act(Action::RunWithoutPrompts)), ["keep"]);
    assert!(d.send(From::Window, "ทำต่อ").is_empty());
    assert_eq!(brief(&d.act(Action::SetEvery { every: false })), ["keep"]);
    assert!(d.send(From::Window, "next").is_empty());
    for (text, quiet) in [("ทำต่อ", true), ("next", false)] {
        let effects = d.says(slot, DONE);
        assert_eq!(brief(&effects), ["query chats", "command terminals"]);
        assert_eq!(brief(&d.says(slot, &reply(&effects, "terminals", NOTHING))), ["close"]);
        let effects = d.gone(slot, None);
        assert_eq!(
            brief(&effects),
            [format!("open a1 in {FOLDER}"), format!("message {text}")]
        );
        let Effect::Open { open, .. } = &effects[0] else {
            panic!()
        };
        assert_eq!(open.permissions.mode, PermissionMode::Auto);
        assert!(!open.every);
        assert_eq!(open.permissions.deny_prompts, quiet);
        assert_eq!(open.permissions.argument().contains("denyInsteadOfPrompting"), quiet);
        d.says(slot, TURN);
    }
}

#[test]
fn run_without_prompts_cannot_override_required_approvals_or_grant_access() {
    for always in [false, true] {
        let mut d = Drive::new();
        let mut s = d.shell.settings().clone();
        s.permissions.always_ask = always;
        s.permissions.deny_prompts = !always;
        d.shell = waja_app::shell::Shell::new(s, crate::drive::WAJA.into());
        assert!(d.act(Action::RunWithoutPrompts).is_empty());
        assert!(d.act(Action::SetEvery { every: !always }).is_empty());
        assert_eq!(d.shell.settings().permissions.deny_prompts, !always);
        assert_eq!(d.shell.settings().permissions.always_ask, always);
    }
    let mut d = Drive::new();
    d.act(Action::RunWithoutPrompts);
    let slot = with_access(&mut d, "a1", Mode::Build);
    assert_eq!(d.chat(slot).turn_access_target(), None);
    assert!(d.act(Action::ConfirmFullAccess { slot, generation: 1 }).is_empty());
}

#[test]
fn full_access_only_preserves_quiet_auto_and_freezes_each_queued_grant() {
    let mut d = Drive::new();
    d.act(Action::RunWithoutPrompts);
    let slot = with_access(&mut d, "a1", Mode::Build);
    d.act(Action::SetPermission(PermissionMode::Bypass));
    d.act(Action::AllowAllCommands);
    assert!(d.shell.settings().allow_all_full_access);
    assert!(d.shell.settings().without_prompts);
    assert!(!d.shell.settings().permissions.allow_all_commands);
    for mode in PermissionMode::ALL {
        assert_eq!(d.shell.settings().all_for(mode), mode == PermissionMode::Bypass);
    }
    let sequence = [
        (PermissionMode::Bypass, "full"),
        (PermissionMode::Auto, "auto"),
        (PermissionMode::Bypass, "full again"),
    ];
    for (mode, text) in sequence {
        d.act(Action::SetPermission(mode));
        assert!(d.send(From::Window, text).is_empty());
    }
    d.act(Action::RunWithoutPrompts);
    assert!(!d.shell.settings().allow_all_full_access);
    for (mode, _) in sequence {
        let effects = d.says(slot, DONE);
        assert_eq!(brief(&d.says(slot, &reply(&effects, "terminals", NOTHING))), ["close"]);
        let effects = d.gone(slot, None);
        let Effect::Open { open, .. } = &effects[0] else {
            panic!()
        };
        assert_eq!(open.permissions.mode, mode);
        assert_eq!(open.permissions.unrestricted(), mode == PermissionMode::Bypass);
        assert_eq!(open.permissions.deny_prompts, mode == PermissionMode::Auto);
        assert_eq!(
            open.permissions.argument().contains("allowAllCommands"),
            mode == PermissionMode::Bypass
        );
        d.says(slot, TURN);
    }
}
