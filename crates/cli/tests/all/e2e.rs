//! The whole program on one turn: the full table, the pipe, real shells through `terminal`.

use std::time::Duration;

use serde_json::{Value, json};
use tokio::time::timeout;
use waja_ai_replay::{chat_text, chat_tool_calls};
use waja_core::boot::{self, Table};
use waja_core::kernel;
use waja_core::testing::{World, run};
use waja_ext::{commands, terminal};
use waja_pty::{RUN, Timers, WAIT};

use crate::support::{T, again, start_with};

const TABLE: Table = Table {
    modules: waja_ext::MODULES,
    plugins: waja_plugins::PLUGINS,
};

const LIMIT: Duration = Duration::from_secs(60);

/// Bounds a shell that hangs to seconds, not minutes.
const SHORT: Timers = Timers {
    first: 10.0,
    between: 10.0,
    total: 20.0,
    dialog: RUN.dialog,
};

/// What a shell needs: the test world's environment is empty.
fn shell_ready(t: &T) {
    t.app.set_env("PATH", Some("/usr/bin:/bin:/usr/sbin:/sbin"));
    t.app.set_env("BASH_SILENCE_DEPRECATION_WARNING", Some("1"));
    terminal::set_times(&t.app, SHORT, SHORT);
}

fn lines(t: &T) -> Vec<Value> {
    t.world
        .out
        .text()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap_or_else(|_| panic!("not a JSON line: {line:?}")))
        .collect()
}

fn run_closed(t: &T, input: &str) -> i32 {
    t.world.input.push(input);
    t.world.input.close();
    run(async {
        timeout(LIMIT, kernel::run(&t.app, t.app.argv()))
            .await
            .expect("the program ends in time")
            .expect("run gives a code")
    })
}

/// The messages of the request `at`.
fn sent(t: &T, at: usize) -> Vec<Value> {
    let body = t.model.requests()[at].body.clone().expect("a request body");
    body["messages"].as_array().expect("messages").clone()
}

/// The tool message for the call `id`, and that its text holds `text`.
fn assert_result(message: &Value, id: &str, text: &str) {
    assert_eq!(message["role"], "tool", "{message}");
    assert_eq!(message["tool_call_id"], id, "{message}");
    let content = message["content"].as_str().expect("text content");
    assert!(content.contains(text), "{id}: {content:?}");
}

#[test]
fn a_turn_with_several_tool_calls_runs_end_to_end_and_resumes() {
    let replies = vec![
        chat_tool_calls(&[
            ("c1", "terminal", r#"{"command":"echo one"}"#),
            ("c2", "terminal", r#"{"command":"echo two","session":1}"#),
        ]),
        chat_tool_calls(&[("c3", "terminal", r#"{"command":"echo three"}"#)]),
        chat_text("done"),
    ];
    let t = start_with(&TABLE, &["--isolated", "pipe"], replies, json!({}), None);
    shell_ready(&t);
    let code = run_closed(&t, r#"{"message":"go"}"#);
    assert_eq!(code, 0);

    let out = lines(&t);
    let id = out[0]["session"]
        .as_str()
        .expect("the session line comes first")
        .to_string();
    for line in [
        json!({"tool": "echo one"}),
        json!({"tool": "echo two"}),
        json!({"tool": "echo three"}),
        json!({"assistant": "done"}),
    ] {
        assert!(out.contains(&line), "{line} in {out:?}");
    }
    assert_eq!(out.last(), Some(&json!({"done": true})));
    let err = t.world.err.text();
    assert!(!err.contains("Error"), "{err:?}");

    let second = sent(&t, 1);
    assert_result(&second[second.len() - 2], "c1", "one");
    assert_result(&second[second.len() - 1], "c2", "two");
    let third = sent(&t, 2);
    assert_result(third.last().unwrap(), "c3", "three");
    t.model.assert_exhausted();

    let file = t.app.home().join("chats").join(&id).join("messages.jsonl");
    let saved: Vec<Value> = std::fs::read_to_string(&file)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let roles: Vec<&str> = saved.iter().map(|message| message["role"].as_str().unwrap()).collect();
    assert_eq!(
        roles,
        [
            "system",
            "user",
            "assistant",
            "tool",
            "tool",
            "assistant",
            "tool",
            "assistant"
        ]
    );

    t.world.input.reopen();
    let argv = ["--isolated", "resume", id.as_str(), "pipe"];
    let t = again(t, &TABLE, &argv, vec![chat_text("ok")]);
    shell_ready(&t);
    t.world.out.take();
    assert_eq!(run_closed(&t, r#"{"message":"again"}"#), 0);
    let out = lines(&t);
    assert_eq!(out[0], json!({"session": id}));
    assert_eq!(out.last(), Some(&json!({"done": true})));
    let messages = sent(&t, 0);
    assert_eq!(messages[0], third[0]);
    assert!(
        messages[0]["content"]
            .as_str()
            .unwrap()
            .starts_with(saved[0]["content"].as_str().unwrap())
    );
    assert!(!saved[0]["content"].as_str().unwrap().contains("<tool_guidance>"));
    assert_eq!(messages[1..8], saved[1..]);
    assert_eq!(messages[8]["role"], "user");
    assert!(messages[8]["content"].to_string().contains("again"), "{}", messages[8]);
    assert_eq!(messages.len(), 9);
    t.model.assert_exhausted();

    terminal::set_times(&t.app, RUN, WAIT);
    commands::shutdown(&t.app, false).unwrap(); // every shell ends with the chat
}

#[test]
fn a_broken_config_ends_the_program_with_its_path() {
    let world = World::new();
    let folder = world.boot().home.join("config/.waja");
    std::fs::create_dir_all(&folder).unwrap();
    let file = folder.join("config.json");
    std::fs::write(&file, "{\"model\": ").unwrap();
    let Err(error) = boot::boot(world.boot(), &TABLE, None) else {
        panic!("a broken config fails the boot");
    };
    let message = error.to_string();
    assert!(message.starts_with(&file.display().to_string()), "{message}");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "{\"model\": ");
}
