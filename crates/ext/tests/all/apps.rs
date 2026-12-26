//! What the user has set for the tools of an app, and that it holds wherever a tool is called.

use std::os::unix::fs::PermissionsExt;

use serde_json::{Value, json};
use waja_ext::apps::{self, Apps, Shipped};
use waja_protocol::Level;

use crate::support::{T, start};

const HERE: &str = "https://a.test/mcp";

/// What Waja knows of one app, in these tests.
fn known() -> Vec<Shipped> {
    vec![Shipped {
        id: "notion".into(),
        url: HERE.into(),
        reads: vec!["find".into()],
        ..Default::default()
    }]
}

fn read(text: &str) -> Apps {
    Apps::parse(text, known()).unwrap()
}

fn begin() -> T {
    start(vec![], json!({}), None)
}

#[test]
fn a_level_counts_only_for_the_address_it_was_set_for() {
    let apps = read(
        r#"{"v":1,"apps":{"notion":{"at":"https://a.test/mcp","levels":{"find":"allow","drop":"off"},"other":"allow"}}}"#,
    );
    assert_eq!(apps.level("notion", HERE, "find"), Level::Allow);
    assert_eq!(apps.level("notion", HERE, "drop"), Level::Off);
    assert_eq!(apps.level("notion", HERE, "new-one"), Level::Allow);
    assert_eq!(apps.other("notion", HERE), Level::Allow);
    for tool in ["find", "drop", "new-one"] {
        assert_eq!(apps.level("notion", "https://b.test/mcp", tool), Level::Ask, "{tool}");
        assert_eq!(apps.level("linear", HERE, tool), Level::Ask, "{tool}");
    }
}

#[test]
fn without_a_file_every_tool_is_asked_for() {
    let t = begin();
    let apps = Apps::read(&t.app).unwrap();
    assert_eq!(apps.level("notes", "https://notes.test/mcp", "find"), Level::Ask);
    assert_eq!(apps.other("notes", "https://notes.test/mcp"), Level::Ask);
    assert!(!t.app.home().join("apps.json").exists(), "reading writes nothing");
}

#[test]
fn what_waja_knows_to_read_is_allowed_at_its_own_address_only() {
    let apps = read(r#"{"v":1,"apps":{}}"#);
    assert_eq!(apps.level("notion", HERE, "find"), Level::Allow);
    assert!(apps.reads("notion", HERE, "find"));
    assert_eq!(apps.level("notion", HERE, "drop"), Level::Ask);
    assert!(!apps.reads("notion", HERE, "drop"));
    // the same name leads somewhere else, or the same place has another name
    for (name, address) in [("notion", "https://b.test/mcp"), ("mine", HERE)] {
        assert_eq!(apps.level(name, address, "find"), Level::Ask, "{name}");
        assert!(!apps.reads(name, address, "find"), "{name}");
    }
}

#[test]
fn a_choice_of_the_user_wins_over_what_waja_knows() {
    for level in [Level::Ask, Level::Off] {
        let text = json!({"v":1,"apps":{"notion":{"at":HERE,"levels":{"find":level.code()}}}});
        let apps = read(&text.to_string());
        assert_eq!(apps.level("notion", HERE, "find"), level);
        assert!(apps.reads("notion", HERE, "find"), "it still only reads");
    }
    // what is set for later tools does not loosen or tighten what waja knows
    let apps = read(&json!({"v":1,"apps":{"notion":{"at":HERE,"other":"off"}}}).to_string());
    assert_eq!(apps.level("notion", HERE, "find"), Level::Allow);
    assert_eq!(apps.level("notion", HERE, "drop"), Level::Off);
}

#[test]
fn a_file_that_cannot_be_read_or_is_newer_is_an_error_and_is_kept() {
    let t = begin();
    let file = t.app.home().join("apps.json");
    for text in [
        "",
        "not json",
        "[]",
        r#"{"apps":{}}"#,
        r#"{"v":2,"apps":{}}"#,
        r#"{"v":1}"#,
        r#"{"v":1,"apps":{"notion":{}}}"#,
        r#"{"v":1,"apps":{"notion":{"at":"https://a.test/mcp","other":"sometimes"}}}"#,
        r#"{"v":1,"apps":{"notion":{"at":"https://a.test/mcp","levels":{"find":"sometimes"}}}}"#,
        r#"{"v":1,"apps":{"notion":{"at":"https://a.test/mcp","levels":[]}}}"#,
        r#"{"v":1,"apps":{"notion":{"at":"https://a.test/mcp","rules":{}}}}"#,
    ] {
        std::fs::write(&file, text).unwrap();
        let error = Apps::read(&t.app).map(|_| ()).expect_err(text).to_string();
        assert!(error.contains("apps.json"), "{text}: {error}");
        let changed = apps::change(&t.app, "notion", HERE, |entry| {
            entry.other = Some(Level::Allow);
            Ok(())
        });
        assert!(changed.is_err(), "{text}");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), text, "it is not written over");
    }
}

#[test]
fn the_file_is_private_and_changed_under_the_lock() {
    let t = begin();
    let held = waja_core::paths::locked(&t.app).unwrap();
    let (home, set) = (t.app.home().to_path_buf(), |tool: &str| {
        apps::change(&t.app, "notion", HERE, |entry| {
            entry.levels.insert(tool.into(), Level::Off);
            Ok(())
        })
    });
    std::thread::scope(|scope| {
        let file = home.join("apps.json");
        let waits = scope.spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(150));
            let early = file.exists();
            drop(held);
            early
        });
        set("drop").unwrap();
        assert!(
            !waits.join().unwrap(),
            "it was written while somebody else held the lock"
        );
    });
    set("move").unwrap();
    let file = t.app.home().join("apps.json");
    assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
    let kept: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    assert_eq!(
        kept,
        json!({"v":1,"apps":{"notion":{"at":HERE,"levels":{"drop":"off","move":"off"}}}})
    );
    // a change that fails leaves what was there
    let failed = apps::change(&t.app, "notion", HERE, |entry| {
        entry.levels.clear();
        Err(waja_util::Error::Runtime("no".into()))
    });
    assert!(failed.is_err());
    assert_eq!(Apps::read(&t.app).unwrap().level("notion", HERE, "drop"), Level::Off);
}

#[test]
fn what_was_set_for_another_address_is_gone_with_the_first_change() {
    let t = begin();
    let set = |address: &str, tool: &str, level| {
        apps::change(&t.app, "notion", address, |entry| {
            entry.levels.insert(tool.into(), level);
            Ok(())
        })
        .unwrap();
    };
    set("https://old.test/mcp", "drop", Level::Allow);
    set(HERE, "move", Level::Off);
    let apps = Apps::read(&t.app).unwrap();
    assert_eq!(apps.level("notion", HERE, "drop"), Level::Ask);
    assert_eq!(apps.level("notion", "https://old.test/mcp", "drop"), Level::Ask);
    assert_eq!(apps.level("notion", HERE, "move"), Level::Off);
}

#[test]
fn a_server_is_known_by_its_address_or_its_command() {
    let of = |spec: Value| apps::address(&spec);
    assert_eq!(of(json!({"url":"https://a.test/mcp/"})), HERE);
    assert_eq!(of(json!({"type":"remote","url":HERE,"key":"$KEY"})), HERE);
    assert_ne!(of(json!({"url":"https://a.test/MCP"})), HERE);
    let local = |command: Value| of(json!({"type":"local","command":command,"env":{"A":"1"}}));
    assert!(local(json!(["npx", "a"])).starts_with("local:"));
    assert_eq!(local(json!(["npx", "a"])), local(json!(["npx", "a"])));
    assert_ne!(local(json!(["npx", "a"])), local(json!(["npx a"])));
    // a command cannot pass for an address
    assert_ne!(of(json!({"type":"local","command":[HERE],"url":HERE})), HERE);
}
