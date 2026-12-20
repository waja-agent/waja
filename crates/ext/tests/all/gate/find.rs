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
