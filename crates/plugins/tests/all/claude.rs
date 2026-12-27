//! Agents that work with the Claude Code of the user.

use serde_json::{Value, json};
use waja_core::boot::{self, Table};
use waja_core::kernel;
use waja_core::paths;
use waja_core::testing::{World, run};
use waja_plugins::claude::{self, ask::translate};

const TABLE: Table = Table {
    modules: waja_ext::MODULES,
    plugins: waja_plugins::PLUGINS,
};

/// Runs `waja <words>`: its exit code and what it wrote.
fn waja(world: &World, words: &[&str]) -> (i32, String, String) {
    let mut boot = world.boot();
    boot.argv = words.iter().map(|word| word.to_string()).collect();
    let app = boot::boot(boot, &TABLE, None).unwrap();
    let code = run(async { kernel::run(&app, app.argv()).await.unwrap() });
    (code, world.out.take(), world.err.take())
}

fn allowed(world: &World) -> bool {
    claude::allowed(&boot::boot(world.boot(), &TABLE, None).unwrap())
}

#[test]
fn it_is_off_until_the_user_switches_it_on() {
    let world = World::new();
    assert!(!allowed(&world));
    let ok = || (0, "{\"ok\":{}}\n".to_string(), String::new());
    assert_eq!(waja(&world, &["claude", "on"]), ok());
    assert!(allowed(&world));
    assert_eq!(waja(&world, &["claude", "off"]), ok());
    assert!(!allowed(&world));

    let (code, out, err) = waja(&world, &["claude", "yes"]);
    assert_eq!((code, out.as_str()), (1, ""));
    assert!(err.contains("It is claude on | off"), "{err}");
}

#[test]
fn what_is_no_yes_is_a_no() {
    let world = World::new();
    waja(&world, &["claude", "on"]);
    let app = boot::boot(world.boot(), &TABLE, None).unwrap();
    let switch = app.home().join("claude-code.json");
    for text in ["", "{", "[]", "true", r#"{"on":"true"}"#, r#"{"on":1}"#, "{}"] {
        std::fs::write(&switch, text).unwrap();
        assert!(!claude::allowed(&app), "{text}");
    }
    std::fs::write(&switch, r#"{"on":true}"#).unwrap();
    assert!(claude::allowed(&app));
}

/// The config of a project that the user trusts can set much, but not whose plan is used.
#[test]
fn a_project_cannot_switch_it_on() {
    let world = World::new();
    let app = boot::boot(world.boot(), &TABLE, None).unwrap();
    let own = app.cwd().join(".waja");
    std::fs::create_dir_all(&own).unwrap();
    std::fs::write(own.join("claude-code.json"), r#"{"on":true}"#).unwrap();
    let config = json!({"claude": {"on": true}, "claude-code": {"on": true}, "on": true});
    std::fs::write(own.join("config.json"), config.to_string()).unwrap();
    paths::set_trust(&app, &app.cwd(), true).unwrap();
    assert!(!allowed(&world));
}

// ---- what it asks for ----

fn asks(tool: &str, input: Value) -> Result<(&'static str, Value), String> {
    let (tool, args) = translate(tool, input.as_object().unwrap())?;
    Ok((tool, Value::Object(args)))
}

#[test]
fn its_tools_are_judged_as_those_of_waja() {
    for (tool, input, own, args) in [
        (
            "Bash",
            json!({"command": "ls", "description": "List", "timeout": 5}),
            "terminal",
            json!({"command": "ls"}),
        ),
        (
            "Bash",
            json!({"command": "ls", "run_in_background": false}),
            "terminal",
            json!({"command": "ls"}),
        ),
        (
            "Read",
            json!({"file_path": "/p/a", "offset": 3, "limit": null}),
            "read",
            json!({"path": "/p/a"}),
        ),
        (
            "Edit",
            json!({"file_path": "/p/a", "old_string": "", "new_string": "b", "replace_all": false}),
            "edit",
            json!({"path": "/p/a", "old_text": "", "new_text": "b"}),
        ),
        (
            "Edit",
            json!({"file_path": "/p/a", "old_string": "a", "new_string": "", "replace_all": true}),
            "edit",
            json!({"path": "/p/a", "old_text": "a", "new_text": "", "replace_all": true}),
        ),
        (
            "Write",
            json!({"file_path": "/p/a", "content": ""}),
            "write",
            json!({"path": "/p/a", "content": ""}),
        ),
        (
            "Grep",
            json!({"pattern": "x", "glob": "*.rs", "type": "rust", "-n": true, "output_mode": "content"}),
            "grep",
            json!({"pattern": "x", "include": "*.rs", "type": "rust"}),
        ),
        (
            "Glob",
            json!({"pattern": "**/*", "path": "/p"}),
            "glob",
            json!({"pattern": "**/*", "path": "/p"}),
        ),
    ] {
        assert_eq!(asks(tool, input.clone()), Ok((own, args)), "{tool} {input}");
    }
}

/// A field may change what a tool does, so none is passed over.
#[test]
fn what_is_not_known_is_refused_by_name() {
    for (tool, input, says) in [
        ("WebFetch", json!({"url": "https://x.test"}), "the tool WebFetch"),
        ("bash", json!({"command": "ls"}), "the tool bash"),
        ("", json!({}), "the tool "),
        (
            "Bash",
            json!({"command": "ls", "dangerouslyDisableSandbox": true}),
            "dangerouslyDisableSandbox",
        ),
        (
            "Bash",
            json!({"command": "ls", "run_in_background": true}),
            "in the background",
        ),
        (
            "Bash",
            json!({"command": "ls", "run_in_background": "yes"}),
            "in the background",
        ),
        ("Bash", json!({}), "command of Bash is missing"),
        ("Bash", json!({"command": ["ls"]}), "command of Bash is missing"),
        ("Read", json!({"path": "/p/a"}), "the field path of Read"),
        ("Read", json!({"file_path": ""}), "file_path is empty"),
        ("Write", json!({"file_path": "/p/a"}), "content of Write is missing"),
        ("Grep", json!({"pattern": "x", "path": 1}), "path of Grep is no text"),
        (
            "Grep",
            json!({"pattern": "x", "glob": ["*.rs"]}),
            "glob of Grep is no text",
        ),
        (
            "Glob",
            json!({"pattern": "x", "follow": true}),
            "the field follow of Glob",
        ),
    ] {
        let why = asks(tool, input.clone()).unwrap_err();
        assert!(why.contains(says), "{tool} {input}: {why}");
    }
}

/// Claude Code takes them off, so it would open another file than the one that was judged.
#[test]
fn a_path_with_blanks_at_its_ends_is_refused() {
    for name in [" conf", "conf ", "\u{a0}conf", "conf\u{feff}", "\tconf", "co\nnf", " "] {
        for (tool, input) in [
            ("Read", json!({"file_path": name})),
            ("Write", json!({"file_path": name, "content": "x"})),
            ("Grep", json!({"pattern": "x", "path": name})),
            ("Glob", json!({"pattern": "*", "path": name})),
            ("Glob", json!({"pattern": name})),
        ] {
            assert!(
                asks(tool, input).unwrap_err().contains("has a blank"),
                "{tool} {name:?}"
            );
        }
    }
    assert!(asks("Grep", json!({"pattern": " x ", "path": "a b"})).is_ok());
}
