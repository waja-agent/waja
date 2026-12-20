use super::*;
use std::fs;
use waja_protocol::{PermissionMode, Permissions};

// The full terminal call skipped in the read-only storage inspection.
const INSPECTION: &str = concat!(
    "find ~/work ~/AgentZero -type d -name node_modules -maxdepth 6 -prune 2>/dev/null | head -20; ",
    "echo ---target---; find ~/AgentZero -type d -name target -maxdepth 4 -prune 2>/dev/null | head; ",
    r"echo ---dist-build---; find ~/work -maxdepth 5 -type d \( -name dist -o -name build -o -name .next \) -prune 2>/dev/null | head -20",
);

fn fixture() -> TempDir {
    let home = TempDir::new("waja-split-find").unwrap();
    for dir in [
        "work/My files/ไทย/node_modules",
        "work/My files/ไทย/dist/build",
        "work/.next",
        "work/build",
        "work/.ssh/node_modules",
        "work/.git/dist",
        "work/a/b/c/d/e/dist",
        "AgentZero/node_modules",
        "AgentZero/target",
    ] {
        fs::create_dir_all(home.path().join(dir)).unwrap();
    }
    fs::write(home.path().join("work/a/build"), "file, not a directory").unwrap();
    home
}

#[test]
fn the_original_storage_search_keeps_boundaries_pruning_and_groups() {
    let home = fixture();
    for mode in [PermissionMode::Auto, PermissionMode::Bypass] {
        let t = begin(vec![], Some(answering));
        let app = &t.app;
        app.set_env("HOME", home.path().to_str());
        gate::configure(
            app,
            Permissions {
                mode,
                ..Default::default()
            },
        );
        run(async {
            let result = call(app, json!({"command":INSPECTION})).await.unwrap();
            assert_eq!(result.ok, Some(true), "{mode:?}: {}", result.text);
            let paths = result.text.replace(home.path().to_str().unwrap(), "~");
            let (first, rest) = paths.split_once("---target---").unwrap();
            let (second, third) = rest.split_once("---dist-build---").unwrap();
            let sorted = |text: &str| {
                let mut lines = text.trim().lines().map(str::to_owned).collect::<Vec<_>>();
                lines.sort();
                lines
            };
            assert_eq!(
                sorted(first),
                ["~/AgentZero/node_modules", "~/work/My files/ไทย/node_modules"]
            );
            assert_eq!(second.trim(), "~/AgentZero/target");
            assert_eq!(
                sorted(third),
                ["~/work/.next", "~/work/My files/ไทย/dist", "~/work/build"]
            );
            let multiline = INSPECTION.replace("; ", ";\n").replace("| head", "|\n  head");
            let lines = call(app, json!({"command":multiline})).await.unwrap();
            assert_eq!(lines.ok, Some(true), "{}", lines.text);
            assert_eq!(lines.text, result.text);

            let command =
                r"find ~/work ~/AgentZero -type d \( -name build -o -name node_modules \) -prune | sort | head -n 1";
            let capped = call(app, json!({"command":command})).await.unwrap();
            assert_eq!(capped.ok, Some(true), "{}", capped.text);
            assert_eq!(
                Path::new(capped.text.trim()),
                home.path().join("AgentZero/node_modules")
            );

            let command =
                r"find ~/work/My\ files \( -type d -a '(' -name dist -o -name node_modules ')' \) -prune | wc -l";
            let counted = call(app, json!({"command":command})).await.unwrap();
            assert_eq!(counted.ok, Some(true), "{}", counted.text);
            assert_eq!(counted.text.trim(), "2");

            let command = r"find ~/missing ~/AgentZero -type d \( -name target -o -name build \) -prune 2>/dev/null";
            let mixed = call(app, json!({"command":command})).await.unwrap();
            assert!(mixed.partial, "{}", mixed.text);
            assert!(mixed.text.contains("AgentZero/target"));
            assert!(mixed.text.contains("missing 1"));
        });
        assert!(asked(&t).is_empty());
        chat::end(app).unwrap();
    }
}

#[test]
fn an_early_head_caps_all_roots_and_keeps_an_earlier_error() {
    let home = fixture();
    let many = home.path().join("many");
    fs::create_dir(&many).unwrap();
    // Enough rows to fill the pipe even if head exits after the first read.
    for i in 0..550 {
        fs::write(many.join(format!("{i}-{}", "x".repeat(160))), "").unwrap();
    }
    let t = begin(vec![], Some(answering));
    let app = &t.app;
    app.set_env("HOME", home.path().to_str());
    gate::configure(app, Permissions::default());
    run(async {
        let command = "find ~/many ~/work -type f | head -1";
        let one = call(app, json!({"command":command})).await.unwrap();
        assert_eq!(one.ok, Some(true), "{}", one.text);
        assert_eq!(one.text.lines().count(), 1);
        assert!(one.text.contains("/many/"));

        let command = "find ~/missing ~/many -type f 2>/dev/null | head -1";
        let mixed = call(app, json!({"command":command})).await.unwrap();
        assert!(mixed.partial, "{}", mixed.text);
        assert!(mixed.text.contains("missing 1"));
        assert_eq!(mixed.text.matches("/many/").count(), 1);
    });
    assert!(asked(&t).is_empty());
    chat::end(app).unwrap();
}

#[test]
fn a_disallowed_or_malformed_part_prevents_the_entire_search() {
    let home = fixture();
    let t = begin(vec![], Some(answering));
    let app = &t.app;
    app.set_env("HOME", home.path().to_str());
    gate::configure(app, Permissions::default());
    run(async {
        for part in [
            r"find ~/work \( -type d -o -name dist",
            r"find ~/work \( -type d -o \)",
            r"find ~/work \( -type d \) \)",
            r"find ~/work \( \)",
            r"find ~/work \( -name build -o -name dist \) -exec touch changed ';'",
            r"find ~/work \( -name build -o -name dist \) -fprint changed",
            r"find ~/work \( -name build -o -name dist \) | sort -o changed",
            r"find ~/work \( -name build -o -name $(touch changed) \)",
            r"find ~/work \( -name build -o -name dist \) -delete",
            "find ~/work/.ssh -type d",
            "touch changed",
        ] {
            let command = format!("find ~/AgentZero -type d -name target; {part}");
            let result = call(app, json!({"command":command})).await.unwrap();
            assert!(result.prevented.is_some(), "{part}: {}", result.text);
            assert!(!result.text.contains("AgentZero/target"));
            assert!(!made(&t, "changed"));
        }
    });
    assert!(home.path().join("work/a/build").is_file());
    assert!(asked(&t).is_empty());
    chat::end(app).unwrap();
}

#[test]
fn explicit_shell_policies_apply_before_splitting() {
    for (settings, prompts) in [
        (json!({"alwaysAsk":true}), 1),
        (
            json!({"rules":[{"action":"shell","resource":"find *","effect":"ask"}]}),
            1,
        ),
        (
            json!({"rules":[{"action":"shell","resource":"find *","effect":"deny"}]}),
            0,
        ),
    ] {
        let home = fixture();
        let t = begin(vec![], Some(answering));
        let app = &t.app;
        app.set_env("HOME", home.path().to_str());
        gate::configure(
            app,
            Permissions::read(&json!({"defaultMode":"bypassPermissions","permissions":settings})),
        );
        let result = run(async { call(app, json!({"command":INSPECTION})).await.unwrap() });
        assert_eq!(result.text, REFUSED);
        assert_eq!(asked(&t).len(), prompts);
        chat::end(app).unwrap();
    }
}

#[test]
fn find_size_followup_handles_names_as_data_and_never_runs_a_general_wrapper() {
    let home = fixture();
    for name in [
        "work/a b/build",
        "work/$(touch changed)/build",
        "work/don't/build",
        "work/.claude/build",
    ] {
        fs::create_dir_all(home.path().join(name)).unwrap();
    }
    let t = begin(vec![], Some(answering));
    let app = &t.app;
    app.set_env("HOME", home.path().to_str());
    gate::configure(app, Permissions::default());
    run(async {
        let command = r#"find ~/work -type d -name "build" -o -name ".gradle" 2>/dev/null | xargs du -sh 2>/dev/null | sort -hr | head -10 && echo "---" && find ~/AgentZero -type d \( -name "node_modules" -o -name "target" \) 2>/dev/null | head -10"#;
        let found = call(app, json!({"command":command})).await.unwrap();
        assert_eq!(found.ok, Some(true), "{}", found.text);
        let (sizes, names) = found.text.split_once("---").unwrap();
        for name in ["work/a b/build", "work/$(touch changed)/build", "work/don't/build"] {
            assert!(sizes.contains(name), "{sizes}");
        }
        assert!(!sizes.contains(".claude"));
        assert!(names.contains("AgentZero/target"));
        assert!(!made(&t, "changed"));
        for i in 0..37 {
            fs::create_dir_all(home.path().join(format!("work/batch {i}/cache"))).unwrap();
        }
        let batch = call(
            app,
            json!({"command":"find ~/work -name cache -prune | xargs du -sh | wc -l"}),
        )
        .await
        .unwrap();
        assert_eq!(batch.text.trim(), "37");
        let empty = call(app, json!({"command":"find ~/work -name absent | xargs du -sh"}))
            .await
            .unwrap();
        assert_eq!(empty.ok, Some(true));
        assert_eq!(empty.text.trim(), "[no output]");
        let top = call(app, json!({"command":"du -sh -- ~/work/.[!.]*"})).await.unwrap();
        assert!(
            top.text.contains("protected") && !top.text.contains(".claude"),
            "{}",
            top.text
        );
        for command in [
            "find ~/work -name build | xargs du -sh /",
            "find ~/work -name build | xargs du -sh -L",
            "find ~/work -name build | xargs cat",
            "find ~/work -name build | xargs touch changed",
            "find ~/work -name build | sort | xargs du -sh",
            "find ~/work -name build -print | xargs du -sh",
        ] {
            let result = call(app, json!({"command":command})).await.unwrap();
            assert!(result.prevented.is_some(), "{command}: {}", result.text);
        }
        assert!(!made(&t, "changed"));
    });
    assert!(asked(&t).is_empty());
    chat::end(app).unwrap();
}
