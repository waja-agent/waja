//! The messages between the app and the keeper.

use crate::examples::lines;
use serde_json::{Value, json};
use waja_protocol::keeper::*;
use waja_protocol::*;

#[test]
fn every_message_is_read_back_as_it_was_written() {
    for (line, value) in lines("to_keeper.jsonl") {
        let message = decode_to_keeper(&line).unwrap_or_else(|e| panic!("{line}: {e}"));
        assert!(!matches!(message, ToKeeper::Unknown(_)), "{line} is unknown");
        let written = encode_to_keeper(&message);
        assert!(!written.contains('\n'));
        assert_eq!(serde_json::from_str::<Value>(&written).unwrap(), value, "{line}");
    }
    for (line, value) in lines("from_keeper.jsonl") {
        let message = decode_from_keeper(&line).unwrap_or_else(|e| panic!("{line}: {e}"));
        assert!(!matches!(message, FromKeeper::Unknown(_)), "{line} is unknown");
        let written = encode_from_keeper(&message);
        assert!(!written.contains('\n'));
        assert_eq!(serde_json::from_str::<Value>(&written).unwrap(), value, "{line}");
    }
}

#[test]
fn a_turn_of_an_older_waja_has_no_place() {
    let line = r#"{"turn":{"why":"message"}}"#;
    let turn = FromWaja::Turn {
        why: Why::Message,
        at: None,
        text: None,
        from: None,
    };
    assert_eq!(decode_from(line), Ok(turn.clone()));
    assert_eq!(encode_from(&turn), line, "nor does it get one");
    let line = r#"{"turn":{"why":"schedule","at":12,"text":"สรุปข่าวเช้า"}}"#;
    let turn = FromWaja::Turn {
        why: Why::Schedule,
        at: Some(12),
        text: Some("สรุปข่าวเช้า".into()),
        from: None,
    };
    assert_eq!(decode_from(line), Ok(turn.clone()));
    assert_eq!(encode_from(&turn), line);
}

#[test]
fn an_unknown_kind_is_kept_by_its_name() {
    let line = r#"{"hologram":{"a":1}}"#;
    assert_eq!(decode_to_keeper(line), Ok(ToKeeper::Unknown("hologram".into())));
    assert_eq!(decode_from_keeper(line), Ok(FromKeeper::Unknown("hologram".into())));
    assert_eq!(
        encode_from_keeper(&FromKeeper::Unknown("hologram".into())),
        r#"{"hologram":{}}"#
    );
    // a kind of the chat inside is told by its name too, and one to waja is refused as waja does
    let inside = r#"{"chat":{"number":1,"line":{"hologram":{}}}}"#;
    assert_eq!(
        decode_from_keeper(inside),
        Ok(FromKeeper::Chat {
            number: 1,
            line: FromWaja::Unknown("hologram".into())
        })
    );
    assert!(decode_to_keeper(inside).is_err());
    for line in ["", "not json", "[]", "3", "{}", r#"{"status":3}"#] {
        assert!(decode_to_keeper(line).is_err(), "to {line:?}");
        assert!(decode_from_keeper(line).is_err(), "from {line:?}");
    }
}

fn open(permissions: Value) -> String {
    json!({"open": {"number": 1, "cwd": "/work", "every": false, "permissions": permissions}}).to_string()
}

#[test]
fn an_open_without_permissions_is_refused() {
    let whole = json!({"defaultMode": "default", "permissions": {"allow": ["Bash(make check)"]}});
    let Ok(ToKeeper::Open(chat)) = decode_to_keeper(&open(whole.clone())) else {
        panic!("a whole one is read")
    };
    assert_eq!(chat.permissions.mode, PermissionMode::Manual);
    assert_eq!(chat.permissions.allow, ["Bash(make check)"]);

    // `Permissions::read` takes the freest mode for what is missing; here that is no answer
    let mut without = serde_json::from_str::<Value>(&open(whole.clone())).unwrap();
    without["open"].as_object_mut().unwrap().remove("permissions");
    let refused = [
        without.to_string(),
        open(Value::Null),
        open(json!("auto")),
        open(json!({})),
        open(json!({"permissions": {}})),
        open(json!({"defaultMode": "auto"})),
        open(json!({"defaultMode": "sometimes", "permissions": {}})),
        open(json!({"defaultMode": "auto", "permissions": {"alwaysAsk": "yes"}})),
        open(json!({"defaultMode": "auto", "permissions": {"rules": [{"action": "shell", "resource": "rm *"}]}})),
        open(json!({"defaultMode": "auto", "permissions": {"directories": ["/"]}})),
    ];
    for line in refused {
        let error = decode_to_keeper(&line).expect_err(&line);
        assert!(
            error.contains("open") && error.contains("permissions"),
            "{line}: {error}"
        );
    }
    let mut chat = serde_json::from_str::<Value>(&open(whole)).unwrap();
    chat["open"]["every"] = json!("no");
    let error = decode_to_keeper(&chat.to_string()).unwrap_err();
    assert!(error.contains("every"), "{error}");
}

#[test]
fn a_chat_that_is_held_is_read_whole_or_not_at_all() {
    let held = json!({"key": 7, "cwd": "/work", "every": true, "working": true, "waiting": 1, "last_id": 4,
        "generation": 2, "limit": "tokens", "permissions": {"defaultMode": "auto", "permissions": {}}});
    let line = |held: &Value| json!({"chats": {"chats": [held]}}).to_string();
    let Ok(FromKeeper::Chats(chats)) = decode_from_keeper(&line(&held)) else {
        panic!("{held}")
    };
    assert_eq!(
        (chats[0].key, chats[0].at, chats[0].limit),
        (7, None, Some(Ceiling::Tokens))
    );
    for name in [
        "key",
        "cwd",
        "every",
        "working",
        "waiting",
        "last_id",
        "generation",
        "permissions",
    ] {
        let mut less = held.clone();
        less.as_object_mut().unwrap().remove(name);
        let error = decode_from_keeper(&line(&less)).expect_err(name);
        assert!(error.contains(name), "{name}: {error}");
    }
    let mut odd = held;
    odd["limit"] = json!("weather");
    assert!(decode_from_keeper(&line(&odd)).unwrap_err().contains("limit"));
}

#[test]
fn permissions_that_contradict_themselves_are_sent_as_waja_would_read_them() {
    let chat = OpenChat {
        number: 1,
        chat: None,
        agent: None,
        cwd: "/work".into(),
        every: false,
        permissions: Permissions {
            disable_auto: true, // the mode is auto
            directories: vec![" ".into()],
            ..Default::default()
        },
    };
    let Ok(ToKeeper::Open(read)) = decode_to_keeper(&encode_to_keeper(&ToKeeper::Open(chat))) else {
        panic!("it is read")
    };
    assert_eq!(read.permissions.mode, PermissionMode::Manual);
    assert!(read.permissions.disable_auto && read.permissions.directories.is_empty());
}

#[test]
fn the_rules_of_now_hold_for_a_chat_that_was_opened_before() {
    use waja_protocol::keeper::Rights;
    let rights = |lists: Value| Rights {
        every: false,
        permissions: Permissions::read(&json!({"permissions": lists})),
    };
    let had = rights(json!({"deny": ["Bash(rm *)"]}));
    let now = rights(json!({"ask": ["Edit"], "deny": ["Read(.env)"]}));
    let narrowed = had.narrowed(&now).permissions;
    assert_eq!(
        (narrowed.ask, narrowed.deny),
        (now.permissions.ask, now.permissions.deny)
    );
}

#[test]
fn a_ceiling_that_is_missing_is_none_and_the_usual_ones_are_told() {
    let usual = KeeperSettings::default();
    assert_eq!(
        (usual.minutes, usual.tokens, usual.awake),
        (Some(60), Some(1_000_000), true)
    );
    let none = r#"{"settings":{"awake":false}}"#;
    let settings = KeeperSettings {
        minutes: None,
        tokens: None,
        awake: false,
    };
    assert_eq!(decode_to_keeper(none), Ok(ToKeeper::Settings(settings.clone())));
    assert_eq!(encode_to_keeper(&ToKeeper::Settings(settings)), none);
    for bad in [r#"{"settings":{}}"#, r#"{"settings":{"awake":true,"minutes":"60"}}"#] {
        assert!(decode_to_keeper(bad).is_err(), "{bad}");
    }
}

#[test]
fn who_holds_a_chat_and_what_is_scheduled_are_told() {
    let chat =
        |more: &str| format!(r#"{{"chats":[{{"id":"a","title":"t","cwd":"/","updated":1,"open":true{more}}}]}}"#);
    let keeper = r#","holder":"keeper","mode":"auto""#;
    for (more, holder, mode) in [("", None, None), (keeper, Some("keeper"), Some("auto"))] {
        let Ok(Query::Chats(chats)) = decode_query(&chat(more)) else {
            panic!("{more}")
        };
        assert_eq!((chats[0].holder.as_deref(), chats[0].mode.as_deref()), (holder, mode));
        assert_eq!(encode_query(&Query::Chats(chats)), chat(more));
    }
    let line = r#"{"schedules":[{"chat":"a","title":"t","cwd":"/","when":"every 30m","text":"look","next":1800}]}"#;
    let Ok(Query::Schedules(items)) = decode_query(line) else {
        panic!("{line}")
    };
    assert_eq!((items[0].next, &items[0].missed, &items[0].last), (1800, &None, &None));
    assert_eq!(items[0].on, None);
    assert_eq!(encode_query(&Query::Schedules(items)), line);
    let line = r#"{"schedules":[{"chat":"a","title":"t","cwd":"/","when":"daily 09:00","text":"look","next":1800,"on":"2026-12-27 09:00","missed":{"at":90,"why":"late","on":"2026-12-26 09:00"}}]}"#;
    let Ok(Query::Schedules(items)) = decode_query(line) else {
        panic!("{line}")
    };
    let missed = items[0].missed.as_ref().and_then(|missed| missed.on.as_deref());
    assert_eq!(
        (items[0].on.as_deref(), missed),
        (Some("2026-12-27 09:00"), Some("2026-12-26 09:00"))
    );
    assert_eq!(encode_query(&Query::Schedules(items)), line);
}

#[test]
fn due_has_no_number() {
    assert_eq!(decode_to(r#"{"due":{}}"#), Ok(ToWaja::Due {}));
    assert_eq!(number_of(r#"{"due":{"id":7}}"#), None);
    assert_eq!(encode_from(&FromWaja::Due { sent: false }), r#"{"due":{"sent":false}}"#);
}

fn rights(mode: PermissionMode) -> Rights {
    Rights {
        every: false,
        permissions: Permissions {
            mode,
            ..Permissions::default()
        },
    }
}

/// What a round may do is the least of what its chat had and what the user allows by now.
#[test]
fn rights_are_narrowed_and_never_widened() {
    use PermissionMode::{AcceptEdits, Auto, Bypass, DontAsk, Manual, Plan};
    let all = |mode| {
        let mut rights = rights(mode);
        rights.permissions.allow_all_commands = true;
        rights
    };
    for (had, now, gets) in [
        (all(Bypass), rights(Manual), rights(Manual)),
        (all(Bypass), rights(Auto), rights(Auto)),
        (rights(Manual), all(Bypass), rights(Manual)),
        (rights(Auto), all(Auto), rights(Auto)),
        (rights(AcceptEdits), rights(Auto), rights(AcceptEdits)),
        (rights(Auto), rights(Plan), rights(Plan)),
        (rights(DontAsk), rights(Manual), rights(DontAsk)),
        (all(Bypass), all(Bypass), all(Bypass)),
    ] {
        assert_eq!(had.narrowed(&now), gets, "{had:?} and {now:?}");
        assert_eq!(had.exceeds(&now), had != gets, "{had:?} and {now:?}");
    }
    // whoever is asked for everything by one of the two is asked for everything
    for (had, now) in [(true, false), (false, true), (true, true)] {
        let every = |every| Rights { every, ..rights(Auto) };
        assert!(every(had).narrowed(&every(now)).every);
        assert_eq!(every(had).exceeds(&every(now)), !had);
    }
    // the rules hold for all chats, so they are those of now, and so is a mode that may not be used any more
    let mut now = rights(Bypass);
    now.permissions.disable_auto = true;
    now.permissions.allow = vec!["cargo test".into()];
    let gets = rights(Auto).narrowed(&now);
    assert_eq!(
        (gets.permissions.mode, &gets.permissions.allow),
        (Manual, &now.permissions.allow)
    );
}

/// Who began before a denial was written does not know of it.
#[test]
fn rights_without_a_new_denial_exceed_those_with_it() {
    let of = |lists: serde_json::Value| Rights {
        every: false,
        permissions: Permissions::read(&json!({"permissions": lists})),
    };
    let none = of(json!({}));
    for lists in [
        json!({"deny": ["Bash(rm *)"]}),
        json!({"ask": ["Bash(git push *)"]}),
        json!({"rules": [{"action": "shell", "resource": "rm *", "effect": "deny"}]}),
    ] {
        let some = of(lists.clone());
        assert!(none.exceeds(&some), "{lists}");
        assert!(!some.exceeds(&some), "{lists}");
        assert_eq!(none.narrowed(&some), some);
    }
    // what was allowed and is not any more is as much
    for lists in [
        json!({"allow": ["Bash(make)"]}),
        json!({"additionalDirectories": ["/b"]}),
    ] {
        let some = of(lists.clone());
        assert!(some.exceeds(&none) && !none.exceeds(&some), "{lists}");
    }
    // one that is held to more than now does no harm
    assert!(!of(json!({"deny": ["Bash(rm *)"], "ask": ["Edit"]})).exceeds(&none));
}
