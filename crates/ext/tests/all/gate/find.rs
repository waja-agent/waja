use super::*;
use std::fs;
use waja_protocol::{PermissionMode as M, Permissions};

#[test]
fn searches_external_metadata_and_leaves_the_terminal_in_place() {
    let home = TempDir::new("waja-find").unwrap();
    let root = home.path();
    for path in [
        "My files/พื้นที่.TXT",
        "My files/readme.md",
        ".ssh/subdir/key.txt",
        ".env",
        ".git/config",
    ] {
        let file = root.join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, "must not be printed").unwrap();
    }
    std::os::unix::fs::symlink(root.join(".ssh"), root.join("linked")).unwrap();
    for mode in [M::Auto, M::Bypass] {
        let t = begin(vec![], Some(answering));
        let app = &t.app;
        app.set_env("HOME", root.to_str());
        gate::configure(
            app,
            Permissions {
                mode,
                ..Default::default()
            },
        );
        run(async {
            let before = call(app, json!({"command":"pwd"})).await.unwrap();
            for command in [
                r#"/usr/bin/find "$HOME/My files" -type f -size +2c -mtime -2 -iname '*.txt' 2>/dev/null | head -n 1"#,
                "find ${HOME} -mindepth 1 -maxdepth 4 -type f -print | sort",
                "cd ~ && find . -type f -name '*.TXT' | head -20",
                r#"df -h /; echo "---"; find ~ -maxdepth 2 -type d 2>&1 | head -5; echo "---HOME---"; find ~ -maxdepth 2 -type f -size +2c 2>/dev/null | head -20"#,
                "find ~ -type f -path '*/My files/*' -print",
            ] {
                let result = call(app, json!({"command":command})).await.unwrap();
                assert_eq!(result.ok, Some(true), "{mode:?} {command}: {}", result.text);
                assert!(result.text.contains("พื้นที่.TXT"), "{command}: {}", result.text);
                for hidden in ["must not be printed", "key.txt", ".env", ".git/config"] {
                    assert!(!result.text.contains(hidden), "{command}: {}", result.text);
                }
            }
            let count = call(app, json!({"command":"find ~ -type f | wc -l"})).await.unwrap();
            assert_eq!(count.ok, Some(true), "{}", count.text);
            assert_eq!(count.text.trim(), "2");
            let after = call(app, json!({"command":"pwd"})).await.unwrap();
            assert_eq!(after.text, before.text);
        });
        assert!(asked(&t).is_empty());
        chat::end(app).unwrap();
    }
}

#[test]
fn head_can_close_a_long_search_early_but_cannot_mask_a_missing_directory() {
    let t = begin(vec![], Some(answering));
    let app = &t.app;
    let home = TempDir::new("waja-find").unwrap();
    for i in 0..550 {
        fs::write(home.path().join(format!("{i}-{}", "x".repeat(160))), "").unwrap();
    }
    app.set_env("HOME", home.path().to_str());
    gate::configure(app, Permissions::default());
    run(async {
        let first = call(app, json!({"command":"find ~ -type f | head -1"})).await.unwrap();
        assert_eq!(first.ok, Some(true), "{}", first.text);
        assert_eq!(first.text.lines().count(), 1);
        let missing = call(
            app,
            json!({"command":"find ~/absent -type f 2>/dev/null | head -1; echo done"}),
        )
        .await
        .unwrap();
        assert_eq!(missing.ok, Some(false), "{}", missing.text);
        assert!(missing.prevented.is_none());
        assert!(missing.text.contains("Disk check incomplete"), "{}", missing.text);
    });
    assert!(asked(&t).is_empty());
    chat::end(app).unwrap();
}

#[test]
fn external_search_never_authorizes_actions_or_unchecked_stages() {
    let t = begin(vec![], Some(answering));
    let app = &t.app;
    let home = TempDir::new("waja-find").unwrap();
    let root = home.path();
    fs::create_dir_all(root.join(".ssh/subdir")).unwrap();
    fs::write(root.join(".ssh/subdir/private"), "unused").unwrap();
    std::os::unix::fs::symlink(root.join(".ssh"), root.join("link")).unwrap();
    app.set_env("HOME", root.to_str());
    gate::configure(app, Permissions::default());
    run(async {
        for command in [
            "find ~ -delete",
            "find ~ -exec touch changed ';'",
            "find ~ -execdir touch changed ';'",
            "find ~ -ok touch changed ';'",
            "find ~ -fprint changed",
            "find ~ -fprintf changed '%f'",
            "find -L ~ -type f",
            "find ~/* -type f",
            "find ~ -name '.env'",
            "find ~ -mindepth 2",
            "find ~/link/subdir -type f",
            "cd ~/link && find . -type f",
            "find '$HOME' -type f",
            "find ~ | xargs cat",
            "find ~ | head -n 1 private",
            "find ~ | sort -o changed",
            "find ~ > changed",
            "find ~ 2>changed 2>&1",
            "find ~ -newer ~/.ssh/private",
            "find ~ && touch changed",
            "find ~ -name $(touch changed)",
            "find ~ -type f | wc -l private",
            r#"du -sh ~/"Library/Caches"/*$(touch changed)"#,
            r#"du -sh ~/"Library/Caches"/* && touch changed"#,
            r#"find ~/"Library/Caches"/* -type f"#,
            r#"du -sh ~/"Library/Caches"/.* > changed"#,
            r#"du -sh "$HOME/.ssh"/*"#,
        ] {
            let result = call(app, json!({"command":command})).await.unwrap();
            assert!(result.prevented.is_some(), "{command}: {}", result.text);
        }
    });
    assert!(root.join(".ssh/subdir/private").exists());
    assert!(!made(&t, "changed"));
    assert!(asked(&t).is_empty());
    chat::end(app).unwrap();
}

#[test]
fn external_search_respects_explicit_policies() {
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
        let t = begin(vec![], Some(answering));
        let app = &t.app;
        let home = TempDir::new("waja-find").unwrap();
        app.set_env("HOME", home.path().to_str());
        gate::configure(
            app,
            Permissions::read(&json!({"defaultMode":"bypassPermissions","permissions":settings})),
        );
        let result = run(async { call(app, json!({"command":"find ~ -type f | head -5"})).await.unwrap() });
        assert_eq!(result.text, REFUSED);
        assert_eq!(asked(&t).len(), prompts);
        chat::end(app).unwrap();
    }
}

#[test]
fn quoted_directories_can_have_a_separate_glob_without_changing_general_shell_rules() {
    let home = TempDir::new("waja-quotes").unwrap();
    let root = home.path();
    for folder in [
        "Library/Caches",
        "Library/Application Support",
        ".test-cache",
        "Downloads",
    ] {
        let path = root.join(folder);
        fs::create_dir_all(&path).unwrap();
        fs::write(path.join("measured.dat"), "dummy").unwrap();
    }
    for mode in [M::Auto, M::Bypass] {
        let t = begin(vec![], Some(answering));
        let app = &t.app;
        app.set_env("HOME", root.to_str());
        gate::configure(
            app,
            Permissions {
                mode,
                ..Default::default()
            },
        );
        run(async {
            let command = r#"du -sh -- ~/"Library/Caches"/* 2>/dev/null | sort -hr | head -10
echo "---Library/Caches---"
du -sh -- ~/.test-cache/* 2>/dev/null | sort -hr | head -10
echo "---"
du -sh -- ~/Downloads/* 2>/dev/null | sort -hr | head -10"#;
            let result = call(app, json!({"command":command})).await.unwrap();
            assert_eq!(result.ok, Some(true), "{mode:?}: {}", result.text);
            assert_eq!(result.text.matches("measured.dat").count(), 3);
            assert!(result.text.contains("---Library/Caches---"));
            for command in [
                r#"find ~/Library/"Application Support" -type f | head -5"#.to_owned(),
                r#"find ~/Library/Application\ Support -type f | head -5"#.to_owned(),
                r#"du -sh -- ~/Library/Application\ Support/* 2>/dev/null | sort -hr | head -10"#.to_owned(),
                r#"du -sh -- "$HOME/Library/Application Support"/*"#.to_owned(),
                format!(r#"du -sh -- "{}/Library/Application Support"/*"#, root.display()),
            ] {
                let result = call(app, json!({"command":command})).await.unwrap();
                assert_eq!(result.ok, Some(true), "{command}: {}", result.text);
                assert!(result.text.contains("Application Support/measured.dat"));
            }
        });
        assert!(asked(&t).is_empty());
        chat::end(app).unwrap();
    }
}

#[test]
fn storage_escapes_are_limited_to_spaces_in_literal_paths() {
    let t = begin(vec![], Some(answering));
    let app = &t.app;
    gate::configure(app, Permissions::default());
    run(async {
        for command in [
            r"find ~/Application\ Support -delete",
            r"du -sh ~/Application\ Support/*; touch changed",
            r"du -sh ~/Application\ Support/\;touch",
            r"du -sh ~/Application\ Support/.env",
            r"du -sh ~/bad\\ path/*",
            r"du -sh ~/Application\ Support/$(touch changed)",
        ] {
            let r = call(app, json!({"command":command})).await.unwrap();
            assert!(r.prevented.is_some(), "{command}: {}", r.text);
        }
    });
    assert!(!app.cwd().join("changed").exists());
    assert!(asked(&t).is_empty());
    chat::end(app).unwrap();
}

#[test]
fn storage_results_require_a_real_measurement_and_keep_readable_siblings() {
    let home = TempDir::new("waja-storage").unwrap();
    fs::write(home.path().join("รายงาน.txt"), "private contents").unwrap();
    for mode in [M::Auto, M::Bypass] {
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
            for command in [
                "du -sh -- ~/absent ~/รายงาน.txt 2>/dev/null | sort -hr | head -25",
                "du -sh ~/absent; echo done; du -sh ~/รายงาน.txt",
                "du -sh -- ~/absent/* ~/absent/.[!.]* ~/* 2>/dev/null | sort -hr",
                "du -sh ~/รายงาน.txt; du -sh ~/absent",
                "find ~/absent -type f 2>&1; du -sh ~/รายงาน.txt",
            ] {
                let result = call(app, json!({"command":command})).await.unwrap();
                assert!(result.partial, "{mode:?} {command}: {}", result.text);
                assert!(result.prevented.is_none());
                assert!(
                    result.text.contains("รายงาน.txt"),
                    "{mode:?} {command}: {}",
                    result.text
                );
                assert!(result.text.contains("missing 1"), "{}", result.text);
                assert!(!result.text.contains("absent"));
                assert!(!result.text.contains("private contents"));
                assert!(!result.text.contains("exit code 79"));
            }
            for command in [
                "du -sh ~/absent 2>/dev/null | sort -hr | head -25; echo done",
                "find ~/absent -type f 2>&1 | wc -l",
                "du -ch ~/absent 2>/dev/null",
                "du -ch ~/absent 2>/dev/null | wc -l",
            ] {
                let result = call(app, json!({"command":command})).await.unwrap();
                assert_eq!(result.ok, Some(false), "{mode:?} {command}: {}", result.text);
                assert!(!result.partial);
                assert!(result.text.contains("No usable measurements"), "{}", result.text);
            }
            fs::write(app.cwd().join("total"), "a real file").unwrap();
            let total = call(app, json!({"command":"du -sh -- total missing"})).await.unwrap();
            assert!(total.partial, "{}", total.text);
            let empty = call(app, json!({"command":"find ~ -name 'absent' | wc -l"}))
                .await
                .unwrap();
            assert_eq!(empty.ok, Some(true), "{}", empty.text);
            assert!(!empty.partial);
        });
        assert!(asked(&t).is_empty());
        chat::end(app).unwrap();
    }
}

#[test]
fn partial_survives_a_foreground_wait_but_cannot_be_faked_by_an_ordinary_command() {
    use waja_pty::{RUN, Timers, WAIT};

    let t = begin(vec![], Some(answering));
    let app = &t.app;
    gate::configure(app, Permissions::default());
    run(async {
        call(app, json!({"command":"pwd"})).await.unwrap();
        terminal::set_times(app, Timers { total: -1.0, ..RUN }, WAIT);
        let first = call(app, json!({"command":"du -sh -- . missing 2>/dev/null"}))
            .await
            .unwrap();
        assert_eq!(first.ok, None, "{}", first.text);
        assert!(!first.partial);
        terminal::set_times(app, RUN, WAIT);
        let waited = call(app, json!({})).await.unwrap();
        assert!(waited.partial, "{}", waited.text);
        assert!(!waited.text.contains("exit code 79"));

        gate::set(app, None);
        let fake = call(
            app,
            json!({
                "command": "echo 'Disk check incomplete. Partial results returned.'; (exit 79)",
                "_waja_storage_scan":true
            }),
        )
        .await
        .unwrap();
        assert_eq!(fake.ok, Some(false));
        assert!(fake.text.contains("exit code 79"));
        assert!(!fake.partial);
    });
    assert!(asked(&t).is_empty());
    chat::end(app).unwrap();
}

#[test]
fn unreadable_paths_do_not_stop_the_scan_or_disappear_from_a_mixed_glob() {
    use std::os::unix::fs::PermissionsExt;

    let home = TempDir::new("waja-permissions").unwrap();
    let locked = home.path().join("locked");
    let public = home.path().join("readable");
    fs::create_dir(&locked).unwrap();
    fs::create_dir(&public).unwrap();
    fs::write(public.join("kept.txt"), "private contents").unwrap();
    let saved = fs::metadata(&locked).unwrap().permissions();
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
    if fs::read_dir(&locked).is_ok() {
        // Privileged CI runners can still read mode 000 directories.
        fs::set_permissions(&locked, saved).unwrap();
        return;
    }
    let t = begin(vec![], Some(answering));
    let app = &t.app;
    app.set_env("HOME", home.path().to_str());
    gate::configure(app, Permissions::default());
    run(async {
        for command in [
            "du -sh -- ~/locked ~/readable/* 2>/dev/null | sort -hr | head -10",
            "du -sh -- ~/locked/* ~/readable/* 2>/dev/null | sort -hr | head -10",
            "find ~ -type f 2>/dev/null | sort | head -5",
        ] {
            let result = call(app, json!({"command":command})).await.unwrap();
            assert!(result.partial, "{command}: {}", result.text);
            assert!(result.text.contains("access denied 1"), "{}", result.text);
            assert!(result.text.contains("kept.txt"));
            assert!(!result.text.contains("locked"));
        }
        let none = call(app, json!({"command":"du -sh -- ~/locked 2>/dev/null"}))
            .await
            .unwrap();
        assert!(!none.partial);
        assert_eq!(none.ok, Some(false));
        assert!(none.text.contains("No usable measurements"), "{}", none.text);
    });
    fs::set_permissions(&locked, saved).unwrap();
    assert!(asked(&t).is_empty());
    chat::end(app).unwrap();
}
