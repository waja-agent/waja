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
fn reports_never_cover_the_protected_stages_beside_them() {
    let t = begin(vec![], Some(answering));
    let app = &t.app;
    let other = TempDir::new("waja-outside").unwrap();
    std::fs::write(other.path().join("note"), "outside").unwrap();
    std::os::unix::fs::symlink(other.path(), app.cwd().join("link")).unwrap();
    std::fs::write(app.cwd().join(".env"), "test").unwrap();
    gate::configure(app, Permissions::default());
    run(async {
        for command in [
            "git branch -D old",
            "git remote set-url origin elsewhere",
            "test -d . && rm link",
            "git --no-pager status --short; chmod 600 link",
            "ls -n | sh",
            "cksum .env",
        ] {
            let r = call(app, json!({"command":command})).await.unwrap();
            assert_eq!(r.text, REFUSED, "{command}");
        }
        assert_eq!(asked(&t).len(), 6);
        // what lies outside is part of the ordinary work
        let r = call(app, json!({"command":"cat link/note"})).await.unwrap();
        assert_eq!(r.text, "outside");
    });
    assert!(app.cwd().join("link").exists());
    assert_eq!(asked(&t).len(), 6);
    chat::end(app).unwrap();
}
