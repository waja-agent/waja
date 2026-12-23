//! The file tools and what lies outside the project: the mode decides who allows it, never the tool.
use super::*;
use std::fs;
use waja_protocol::Permissions;

/// The names of the tool and the reasons of what was asked, first to last.
fn cards(t: &T) -> Vec<(String, Reason)> {
    let asked = t.app.state::<Asked>();
    let questions = asked.questions.borrow();
    questions.iter().map(|q| (q.tool.clone(), q.reason)).collect()
}

/// Waja in a mode, with a folder beside the project that holds a note.
fn world(mode: &str) -> (T, PathBuf) {
    let t = begin(vec![], Some(answering));
    let policy = json!({"defaultMode": mode, "permissions": {}});
    gate::configure(&t.app, Permissions::read(&policy));
    let there = t.world.boot().user_home.canonicalize().unwrap().join("notes");
    fs::create_dir_all(&there).unwrap();
    fs::write(there.join("note.txt"), "one\n").unwrap();
    (t, there)
}

async fn uses(t: &T, tool: &str, args: Value) -> Result<ToolResult> {
    tools::invoke(&t.app, tool, object(args)).await
}

#[test]
fn a_careful_mode_asks_for_each_file_outside_and_then_works_on_it() {
    for mode in ["default", "acceptEdits"] {
        let (t, there) = world(mode);
        let note = there.join("note.txt");
        answers(&t, &[Allow::Once; 5]);
        run(async {
            let read = uses(&t, "read", json!({"path": note})).await.unwrap();
            assert!(read.text.contains("1: one"), "{mode}: {}", read.text);
            let args = json!({"path": note, "old_text": "one", "new_text": "two"});
            uses(&t, "edit", args).await.unwrap();
            let args = json!({"path": there.join("new.txt"), "content": "new\n"});
            uses(&t, "write", args).await.unwrap();
            let found = uses(&t, "glob", json!({"path": there, "pattern": "*.txt"}))
                .await
                .unwrap();
            assert!(found.text.contains(note.to_str().unwrap()), "{}", found.text);
            let found = uses(&t, "grep", json!({"path": there, "pattern": "two"}))
                .await
                .unwrap();
            assert!(found.text.contains("two"), "{}", found.text);
        });
        assert_eq!(fs::read_to_string(&note).unwrap(), "two\n");
        assert_eq!(fs::read_to_string(there.join("new.txt")).unwrap(), "new\n");
        let tools = ["read", "edit", "write", "glob", "grep"];
        assert_eq!(
            cards(&t),
            tools.map(|tool| (tool.to_string(), Reason::External)),
            "{mode}"
        );
        chat::end(&t.app).unwrap();
    }
}

#[test]
fn a_refusal_leaves_the_file_alone_and_says_that_the_user_did_not_allow_it() {
    let (t, there) = world("default");
    let note = there.join("note.txt");
    answers(&t, &[Allow::No, Allow::No]);
    run(async {
        let read = uses(&t, "read", json!({"path": note})).await.unwrap();
        assert_eq!(read.text, REFUSED);
        let args = json!({"path": note, "old_text": "one", "new_text": "two"});
        assert_eq!(uses(&t, "edit", args).await.unwrap().text, REFUSED);
    });
    assert_eq!(fs::read_to_string(&note).unwrap(), "one\n");
    chat::end(&t.app).unwrap();
}

#[test]
fn auto_works_outside_at_once_and_asks_for_what_may_hold_keys_or_starts_programs() {
    let (t, there) = world("auto");
    let agents = there.join("Library/LaunchAgents");
    let own = there.join("Library/Application Support/Waja");
    for folder in [&agents, &own] {
        fs::create_dir_all(folder).unwrap();
    }
    fs::write(there.join(".env"), "KEY=made-up\n").unwrap();
    fs::write(there.join(".plain"), "plain\n").unwrap();
    answers(&t, &[Allow::Once, Allow::No, Allow::No]);
    run(async {
        for name in ["note.txt", ".plain"] {
            let read = uses(&t, "read", json!({"path": there.join(name)})).await.unwrap();
            assert_ne!(read.ok, Some(false), "{name}: {}", read.text);
        }
        assert!(cards(&t).is_empty());
        let read = uses(&t, "read", json!({"path": there.join(".env")})).await.unwrap();
        assert!(read.text.contains("made-up"), "{}", read.text);
        for file in [agents.join("x.plist"), own.join("settings.json")] {
            let args = json!({"path": file, "content": "x"});
            assert_eq!(
                uses(&t, "write", args).await.unwrap().text,
                REFUSED,
                "{}",
                file.display()
            );
            assert!(!file.exists());
        }
    });
    let reasons: Vec<Reason> = cards(&t).into_iter().map(|(_, reason)| reason).collect();
    assert_eq!(reasons, [Reason::Secret, Reason::Critical, Reason::Critical]);
    assert!(t.model.requests().is_empty());
    chat::end(&t.app).unwrap();
}

#[test]
fn full_access_that_covers_everything_asks_for_none_of_it() {
    let (t, there) = world("default");
    let policy = json!({"defaultMode": "bypassPermissions", "permissions": {"allowAllCommands": true}});
    gate::configure(&t.app, Permissions::read(&policy));
    fs::write(there.join(".env"), "KEY=made-up\n").unwrap();
    run(async {
        for name in ["note.txt", ".env"] {
            uses(&t, "read", json!({"path": there.join(name)})).await.unwrap();
            let args = json!({"path": there.join(name), "content": "new\n"});
            uses(&t, "write", args).await.unwrap();
        }
    });
    assert_eq!(fs::read_to_string(there.join(".env")).unwrap(), "new\n");
    assert!(cards(&t).is_empty());
    chat::end(&t.app).unwrap();
}

#[test]
fn a_further_working_folder_counts_as_the_project() {
    let (t, there) = world("default");
    let permissions = json!({"additionalDirectories": [there]});
    let policy = json!({"defaultMode": "acceptEdits", "permissions": permissions});
    gate::configure(&t.app, Permissions::read(&policy));
    let note = there.join("note.txt");
    run(async {
        uses(&t, "read", json!({"path": note})).await.unwrap();
        uses(&t, "write", json!({"path": note, "content": "two\n"}))
            .await
            .unwrap();
    });
    assert_eq!(fs::read_to_string(&note).unwrap(), "two\n");
    assert!(cards(&t).is_empty());
    chat::end(&t.app).unwrap();
}

#[test]
fn a_link_out_of_the_project_is_asked_for_with_the_place_it_leads_to() {
    let (t, there) = world("default");
    std::os::unix::fs::symlink(there.join("note.txt"), t.app.cwd().join("link.txt")).unwrap();
    answers(&t, &[Allow::Once]);
    run(async {
        let read = uses(&t, "read", json!({"path": "link.txt"})).await.unwrap();
        assert!(read.text.contains("1: one"), "{}", read.text);
    });
    let asked = t.app.state::<Asked>();
    let questions = asked.questions.borrow();
    assert_eq!(questions[0].args["leads_to"], json!([there.join("note.txt")]));
    drop(questions);
    chat::end(&t.app).unwrap();
}

#[test]
fn an_edit_outside_is_taken_back_with_its_snapshot() {
    let (t, there) = world("auto");
    let note = there.join("note.txt");
    run(async {
        let args = json!({"path": note, "old_text": "one", "new_text": "two"});
        let edited = uses(&t, "edit", args).await.unwrap();
        let id = edited.text.rsplit("Snapshot ").next().unwrap().trim().to_string();
        assert_eq!(fs::read_to_string(&note).unwrap(), "two\n");
        uses(&t, "revert", json!({"id": id})).await.unwrap();
    });
    assert_eq!(fs::read_to_string(&note).unwrap(), "one\n");
    assert!(cards(&t).is_empty());
    chat::end(&t.app).unwrap();
}

#[test]
fn a_mode_that_does_not_ask_refuses_what_lies_outside() {
    for mode in ["plan", "dontAsk"] {
        let (t, there) = world(mode);
        run(async {
            let read = uses(&t, "read", json!({"path": there.join("note.txt")})).await.unwrap();
            assert_eq!(read.text, REFUSED, "{mode}");
        });
        assert!(cards(&t).is_empty(), "{mode}");
        chat::end(&t.app).unwrap();
    }
}

/// A pattern for a folder outside may come upon a link to where keys are, so it is not taken as a plain read.
#[test]
fn auto_has_a_pattern_for_folders_outside_looked_at_first() {
    let (t, there) = world("auto");
    t.app.set_env("HOME", there.to_str());
    fs::create_dir_all(there.join(".ssh")).unwrap();
    fs::write(there.join(".ssh/id"), "made-up").unwrap();
    std::os::unix::fs::symlink(there.join(".ssh"), there.join("link")).unwrap();
    run(async {
        let read = call(&t.app, json!({"command": "cat ~/l*/id"})).await.unwrap();
        assert_eq!(read.text, REFUSED);
        let read = call(&t.app, json!({"command": "cat ~/no*.txt"})).await.unwrap();
        assert_eq!(read.text, "one");
    });
    assert_eq!(asked(&t), [("cat ~/l*/id".to_string(), Reason::Review)]);
    chat::end(&t.app).unwrap();
}

/// What is typed into a program that runs is judged like a command that nobody can look into.
#[test]
fn auto_does_not_type_into_a_program_unseen() {
    let t = begin(vec![], Some(answering));
    gate::configure(&t.app, Permissions::default());
    run(async {
        let typed = call(&t.app, json!({"input": "rm -rf keep"})).await.unwrap();
        assert_eq!(typed.text, REFUSED);
    });
    let reasons: Vec<Reason> = cards(&t).into_iter().map(|(_, reason)| reason).collect();
    assert_eq!(reasons, [Reason::Input]);
    chat::end(&t.app).unwrap();
}
