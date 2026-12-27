//! What the keeper keeps of the chats in `keeper.json`.

use serde_json::{Value, json};
use waja_plugins::keeper::kept::Kept;
use waja_protocol::keeper::{Ceiling, Rights};
use waja_protocol::{LastRound, Missed, PermissionMode, Permissions};
use waja_util::TempDir;

fn home() -> TempDir {
    TempDir::new("keeper-kept").unwrap()
}

fn file(home: &TempDir) -> Value {
    serde_json::from_str(&std::fs::read_to_string(home.path().join("keeper.json")).unwrap()).unwrap()
}

fn strict() -> Permissions {
    Permissions {
        mode: PermissionMode::DontAsk,
        directories: vec!["/work/b".into()],
        allow: vec!["cargo test".into()],
        ..Permissions::default()
    }
}

#[test]
fn a_chat_is_opened_again_as_the_app_had_it_last() {
    let home = home();
    let mut kept = Kept::read(home.path());
    // asks before every change, as nobody has said anything else
    let careful = Permissions {
        mode: PermissionMode::Manual,
        ..Permissions::default()
    };
    assert_eq!(kept.used("a"), (false, careful.clone()));
    kept.uses("a", false, &Permissions::default());
    kept.uses("a", true, &strict());
    kept.uses("b", false, &Permissions::default());
    for kept in [kept, Kept::read(home.path())] {
        assert_eq!(kept.used("a"), (true, strict()));
        assert_eq!(kept.used("b"), (false, Permissions::default()));
        assert_eq!(kept.used("c"), (false, careful.clone()));
    }
    assert_eq!(file(&home)["v"], 1);
}

#[test]
fn what_became_of_the_rounds_is_told_until_the_next_one() {
    let home = home();
    let mut kept = Kept::read(home.path());
    assert_eq!((kept.missed("a"), kept.last("a")), (None, None));
    let missed = Missed {
        on: None,
        at: 100,
        why: "terminal".into(),
    };
    kept.misses("a", &missed);
    assert_eq!(Kept::read(home.path()).missed("a"), Some(missed.clone()));
    let last = LastRound { at: 200, tokens: 7 };
    kept.sends("a", &last);
    let read = Kept::read(home.path());
    assert_eq!(
        (read.missed("a"), read.last("a")),
        (None, Some(last.clone())),
        "it went out since"
    );
    kept.misses("a", &missed);
    let read = Kept::read(home.path());
    assert_eq!((read.missed("a"), read.last("a")), (Some(missed), Some(last)));
}

#[test]
fn a_ceiling_is_told_until_the_next_turn() {
    let home = home();
    let mut kept = Kept::read(home.path());
    kept.limits("a", Some((100, Ceiling::Time)));
    assert_eq!(Kept::read(home.path()).limit("a"), Some(Ceiling::Time));
    kept.limits("a", Some((200, Ceiling::Tokens)));
    assert_eq!(Kept::read(home.path()).limit("a"), Some(Ceiling::Tokens));
    kept.limits("a", None);
    assert_eq!(Kept::read(home.path()).limit("a"), None);
    kept.limits("b", None);
    assert!(
        file(&home)["chats"].get("b").is_none(),
        "nothing is written of a chat that never had one"
    );
}

#[test]
fn chats_that_are_gone_are_forgotten() {
    let home = home();
    let mut kept = Kept::read(home.path());
    kept.uses("a", true, &strict());
    kept.uses("b", true, &strict());
    kept.forget(|chat| chat == "b");
    let chats = file(&home)["chats"].clone();
    assert_eq!(chats.as_object().unwrap().keys().collect::<Vec<_>>(), ["b"]);
}

#[test]
fn a_newer_keeper_file_is_left_alone() {
    let newer = json!({"v": 2, "chats": {"a": {"every": true, "permissions": strict().json()}}});
    for text in [
        newer.to_string(),
        "{\"v\": 1, \"chats\"".into(),
        "[]".into(),
        String::new(),
    ] {
        let home = home();
        let path = home.path().join("keeper.json");
        std::fs::write(&path, &text).unwrap();
        let mut kept = Kept::read(home.path());
        assert_eq!(kept.used("a").1.mode, PermissionMode::Manual, "{text}");
        kept.uses("a", true, &strict());
        kept.forget(|_| false);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), text, "it is not written over");
        // it knows it for as long as it runs
        assert_eq!(kept.used("a").1.mode, PermissionMode::Manual, "{text}");
    }
}

/// A field that a later version adds, or that somebody broke, takes nothing from the others.
#[test]
fn a_chat_that_cannot_be_read_is_asked_for_everything() {
    let home = home();
    let chats = json!({
        "a": {"every": "yes", "permissions": 3, "more": 1},
        "b": {"every": false, "permissions": strict().json(), "more": 1},
        "c": 4,
        "d": {"every": false, "permissions": {}},
        // rights that a later version has: whoever reads less of them must not take the rest for all
        "e": {"every": false, "permissions": {"defaultMode": "auto", "permissions": {"askLater": ["Bash(rm *)"]}}},
        "f": {"every": false, "permissions": {"defaultMode": "auto", "permissions": {"ask": ["Bash(rm *)"]}}},
    });
    let path = home.path().join("keeper.json");
    std::fs::write(&path, json!({"v": 1, "chats": chats, "more": 2}).to_string()).unwrap();
    let mut kept = Kept::read(home.path());
    for chat in ["a", "c", "d", "e"] {
        assert_eq!(kept.used(chat).1.mode, PermissionMode::Manual);
    }
    assert_eq!(kept.used("b"), (false, strict()));
    let (_, known) = kept.used("f");
    assert_eq!(
        (known.mode, known.ask),
        (PermissionMode::Auto, vec!["Bash(rm *)".to_string()])
    );
    kept.uses("c", false, &strict());
    assert_eq!(
        (file(&home)["more"].clone(), file(&home)["chats"]["b"]["more"].clone()),
        (json!(2), json!(1))
    );
    assert_eq!(Kept::read(home.path()).used("c"), (false, strict()));
}

#[test]
fn a_round_has_no_more_rights_than_the_user_gives_by_now() {
    let home = home();
    let of = |mode| Permissions {
        mode,
        ..Permissions::default()
    };
    let now = |mode| Rights {
        every: false,
        permissions: of(mode),
    };
    let mut kept = Kept::read(home.path());
    kept.uses("a", false, &of(PermissionMode::Bypass));
    kept.uses("b", false, &of(PermissionMode::Manual));
    assert_eq!(kept.used("a").1.mode, PermissionMode::Bypass, "nobody has said more");
    kept.allows(&now(PermissionMode::AcceptEdits));
    for kept in [&kept, &Kept::read(home.path())] {
        assert_eq!(kept.used("a").1.mode, PermissionMode::AcceptEdits);
        assert_eq!(kept.used("b").1.mode, PermissionMode::Manual);
        assert_eq!(kept.used("c").1.mode, PermissionMode::Manual);
        // what is told of a chat is how it was used
        assert_eq!(kept.mode("a"), Some(PermissionMode::Bypass));
    }
    // back to what it was: the chat has what it had
    kept.allows(&now(PermissionMode::Bypass));
    assert_eq!(Kept::read(home.path()).used("a").1.mode, PermissionMode::Bypass);
    // what cannot be read allows the least
    let path = home.path().join("keeper.json");
    let mut broken = file(&home);
    broken["now"] = json!({"every": false, "permissions": {}});
    std::fs::write(&path, broken.to_string()).unwrap();
    assert_eq!(Kept::read(home.path()).used("a").1.mode, PermissionMode::Manual);
}

/// What the user allows by now holds also where nothing can be kept.
#[test]
fn a_file_of_a_later_version_keeps_no_rights_wide() {
    let home = home();
    let file = home.path().join("keeper.json");
    std::fs::write(&file, r#"{"v":9}"#).unwrap();
    let mut kept = Kept::read(home.path());
    let rights = |mode| Rights {
        every: false,
        permissions: Permissions {
            mode,
            ..Permissions::default()
        },
    };
    let (free, asks) = (rights(PermissionMode::Bypass), rights(PermissionMode::Manual));
    kept.allows(&asks);
    assert_eq!(kept.narrowed(&free), asks);
    assert!(kept.exceeds(false, &free.permissions));
    kept.allows(&free);
    assert_eq!(kept.narrowed(&free), free);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), r#"{"v":9}"#);
}
