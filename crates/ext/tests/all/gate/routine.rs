use super::*;
use waja_protocol::{PermissionMode as Mode, Permissions};

#[test]
fn ordinary_local_reports_run_without_model_review_or_a_prompt() {
    let t = begin(vec![], Some(answering));
    let app = &t.app;
    let root = app.cwd();
    std::fs::write(root.join("ข้อมูล résumé.txt"), "ok\n").unwrap();
    gate::configure(app, Permissions::default());
    run(async {
        for command in [
            "test -s 'ข้อมูล résumé.txt' && cksum 'ข้อมูล résumé.txt' | head -1",
            "pwd -P && arch && getconf ARG_MAX",
            "git --version",
            "grep --line-number --fixed-strings ok 'ข้อมูล résumé.txt'",
        ] {
            let r = call(app, json!({"command":command})).await.unwrap();
            assert_eq!(r.ok, Some(true), "{command}: {}", r.text);
        }
    });
    assert!(asked(&t).is_empty());
    chat::end(app).unwrap();
}

#[test]
fn literal_multilingual_paths_are_usable_in_local_edits() {
    let t = begin(vec![], Some(answering));
    let app = &t.app;
    gate::configure(
        app,
        Permissions {
            mode: Mode::AcceptEdits,
            deny_prompts: true,
            ..Default::default()
        },
    );
    run(async {
        for file in [
            "พื้นที่จัดเก็บ.txt",
            "English ไทย.txt",
            "résumé.txt",
            "cafe\u{301}.txt",
            "日本語.txt",
            "مَلَف.txt",
            "हिन्दी.txt",
            "한국어.txt",
        ] {
            let r = call(app, json!({"command":format!("touch '{file}'")})).await.unwrap();
            assert_eq!(r.ok, Some(true), "{file}: {}", r.text);
            assert!(app.cwd().join(file).is_file());
        }
        for command in [
            "touch 'a\u{202e}txt'",
            "touch 'x\u{200b}y'",
            "touch 'a\u{00a0}b'",
            "touch .env",
            "touch '../พื้นที่'",
            "touch 'ข้อความ; echo bad'",
        ] {
            assert!(
                call(app, json!({"command":command})).await.unwrap().prevented.is_some(),
                "{command}"
            );
        }
    });
    assert!(asked(&t).is_empty());
    chat::end(app).unwrap();
}

#[test]
fn reports_never_bypass_the_other_stages_or_scope_checks() {
    let t = begin(vec![], Some(answering));
    let app = &t.app;
    let other = TempDir::new("waja-outside").unwrap();
    std::fs::write(other.path().join("note"), "outside").unwrap();
    std::os::unix::fs::symlink(other.path(), app.cwd().join("link")).unwrap();
    std::fs::write(app.cwd().join(".env"), "test").unwrap();
    gate::configure(app, Permissions::default());
    run(async {
        for command in [
            "git branch new",
            "git tag unsafe",
            "git remote -v",
            "git diff --name-only --output=changed",
            "test -d . && touch changed",
            "git --no-pager status --short; touch changed",
            "ls -n | sh",
            "cksum .env",
            "shasum -a 256 ../outside",
            "test -f link/note",
            "rg --no-heading --pre cat example",
        ] {
            let r = call(app, json!({"command":command})).await.unwrap();
            assert!(r.prevented.is_some(), "{command}: {}", r.text);
        }
    });
    assert!(!app.cwd().join("changed").exists());
    assert!(asked(&t).is_empty());
    chat::end(app).unwrap();
}
