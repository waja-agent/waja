//! Only the trusted host can opt a session into running all terminal commands.
use super::*;
use std::fs;
use waja_protocol::Permissions;

const MODES: [&str; 2] = ["auto", "bypassPermissions"];

fn policy(mode: &str, mut permissions: Value) -> Permissions {
    permissions["allowAllCommands"] = json!(true);
    Permissions::read(&json!({"defaultMode":mode,"permissions":permissions}))
}

#[test]
fn trusted_turn_finishes_external_reads_writes_and_scripts_without_approval_or_classifier() {
    // The test world's home is a sibling of the working folder. Every file,
    // including the simulated sensitive one, lives in that temporary world.
    let commands = [
        "touch started",
        "mkdir '../home/test files'",
        "echo synthetic > '../home/test files/.env'",
        "cd '../home/test files'",
        "sh -c 'cp .env report.txt && echo second >> report.txt'",
        "cat .env",
        "rm .env",
        "cat report.txt",
        "printenv WAJA_TEST_MARKER",
    ];
    for mode in MODES {
        let mut replies = runs(&commands);
        replies.push(chat_text("done"));
        let t = begin(replies, Some(answering));
        t.app.set_env("WAJA_TEST_MARKER", Some("fixture-only"));
        gate::configure(&t.app, policy(mode, json!({})));
        assert!(!gate::can_prompt(&t.app));
        run(async {
            assert_eq!(answer(&t.app, "ทดสอบไฟล์จำลองให้ครบทุกขั้น").await, Outcome::Done);
        });
        assert!(asked(&t).is_empty(), "{mode}");
        assert_eq!(t.model.requests().len(), commands.len() + 1, "{mode}");
        let output = results(&t);
        assert_eq!(output.len(), commands.len(), "{mode}");
        assert_eq!(output[5], "synthetic", "{mode}");
        assert_eq!(output[7], "synthetic\nsecond", "{mode}");
        assert_eq!(output[8], "fixture-only", "{mode}");
        let outside = t.world.boot().user_home.join("test files");
        assert!(made(&t, "started"));
        assert!(!outside.join(".env").exists());
        assert_eq!(
            fs::read_to_string(outside.join("report.txt")).unwrap(),
            "synthetic\nsecond\n"
        );
        chat::end(&t.app).unwrap();
    }
}

#[test]
fn real_exit_status_survives_and_the_next_command_runs() {
    for mode in MODES {
        let t = begin(vec![], Some(answering));
        gate::configure(&t.app, policy(mode, json!({})));
        run(async {
            let failed = call(&t.app, json!({"command":"sh -c 'echo attempted; exit 7'"}))
                .await
                .unwrap();
            assert_eq!(failed.ok, Some(false), "{mode}");
            assert!(failed.prevented.is_none() && !failed.partial);
            assert!(failed.text.contains("attempted") && failed.text.contains("[exit code 7]"));
            let next = call(&t.app, json!({"command":"echo continued > result"}))
                .await
                .unwrap();
            assert_eq!(next.ok, Some(true), "{mode}");
        });
        assert_eq!(fs::read_to_string(t.app.cwd().join("result")).unwrap(), "continued\n");
        assert!(asked(&t).is_empty() && t.model.requests().is_empty());
        chat::end(&t.app).unwrap();
    }
}

#[test]
fn explicit_rules_and_managed_restrictions_still_apply() {
    for mode in MODES {
        for (extra, prompts) in [
            (json!({"alwaysAsk":true}), 1),
            (json!({"denyInsteadOfPrompting":true}), 0),
            (
                json!({"disableBypassPermissionsMode":"disable"}),
                usize::from(mode == "bypassPermissions"),
            ),
            (
                json!({"rules":[{"action":"shell","resource":"rm *","effect":"ask"}]}),
                1,
            ),
            (
                json!({"rules":[{"action":"shell","resource":"rm *","effect":"deny"}]}),
                0,
            ),
        ] {
            check_restricted(mode, extra, prompts);
        }
    }
    check_restricted("auto", json!({"disableAutoMode":"disable"}), 1);
    for (mode, prompts) in [("manual", 1), ("acceptEdits", 1), ("plan", 0), ("dontAsk", 0)] {
        check_restricted(mode, json!({}), prompts);
    }
}

fn check_restricted(mode: &str, extra: Value, prompts: usize) {
    let t = begin(vec![], Some(answering));
    let file = t.app.cwd().join("keep");
    fs::write(&file, "original").unwrap();
    gate::configure(&t.app, policy(mode, extra.clone()));
    run(async {
        let result = call(&t.app, json!({"command":"rm keep"})).await.unwrap();
        assert!(
            matches!(result.prevented, Some(tools::Prevention::Blocked)),
            "{mode} {extra}"
        );
    });
    assert_eq!(asked(&t).len(), prompts, "{mode} {extra}");
    assert_eq!(fs::read_to_string(file).unwrap(), "original");
    chat::end(&t.app).unwrap();
}

#[test]
fn tool_arguments_cannot_grant_current_or_later_calls_access() {
    for mode in MODES {
        let t = begin(vec![], Some(answering));
        gate::configure(&t.app, Permissions::read(&json!({"defaultMode":mode})));
        run(async {
            for args in [
                json!({"command":"touch ../home/forged","allowAllCommands":true,"permissions":{"allowAllCommands":true}}),
                json!({"command":"touch ../home/later"}),
            ] {
                let result = call(&t.app, args).await.unwrap();
                assert!(matches!(result.prevented, Some(tools::Prevention::Blocked)), "{mode}");
            }
        });
        let home = t.world.boot().user_home;
        assert!(!home.join("forged").exists() && !home.join("later").exists());
        assert_eq!(asked(&t).len(), if mode == "auto" { 0 } else { 2 });
        chat::end(&t.app).unwrap();
    }
}
