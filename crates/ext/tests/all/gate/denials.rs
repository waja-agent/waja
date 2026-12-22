use super::*;
use std::fs;
use waja_protocol::Permissions;

fn manual(app: &App) {
    gate::configure(app, Permissions::read(&json!({"defaultMode":"manual"})));
}

#[test]
fn a_refusal_suppresses_only_the_same_call_until_the_next_message() {
    let mut replies = runs(&["touch first", "touch first", "touch second"]);
    replies.push(chat_text("done"));
    replies.extend(runs(&["touch first"]));
    replies.push(chat_text("done"));
    let t = begin(replies, Some(answering));
    let app = &t.app;
    manual(app);
    answers(&t, &[Allow::No, Allow::Once, Allow::Once]);
    run(async {
        assert_eq!(answer(app, "go").await, Outcome::Done);
        assert_eq!(asked(&t).len(), 2);
        assert_eq!(&results(&t)[..2], &[REFUSED, REFUSED]);
        assert!(!made(&t, "first") && made(&t, "second"));
        assert_eq!(answer(app, "again").await, Outcome::Done);
        assert_eq!(asked(&t).len(), 3);
        assert!(made(&t, "first"));
    });
    chat::end(app).unwrap();
}

#[test]
fn explicit_denial_outlives_a_broader_turn_grant() {
    let t = begin(vec![], Some(answering));
    manual(&t.app);
    answers(&t, &[Allow::No, Allow::Turn]);
    run(async {
        for name in ["denied", "granted", "denied", "another"] {
            let result = call(&t.app, json!({"command":format!("touch {name}")})).await.unwrap();
            assert_eq!(result.text == REFUSED, name == "denied");
        }
        assert_eq!(asked(&t).len(), 2);
        assert!(!made(&t, "denied") && made(&t, "granted") && made(&t, "another"));
    });
    chat::end(&t.app).unwrap();
}

#[test]
fn concurrent_identical_calls_recheck_turn_grants_but_never_reuse_once() {
    fn delayed(setup: &mut Setup) -> Result<()> {
        setup.before_async(&ASK, -1, |_, _| {
            Box::pin(async {
                tokio::task::yield_now().await;
                Ok(())
            })
        });
        answering(setup)?;
        // Stop after the gate to avoid two simultaneous writers to one PTY.
        setup.before(&tools::INVOKE, 1001, |_, call| {
            call.result.get_or_insert_with(|| ToolResult::text("accepted"));
            Ok(())
        });
        Ok(())
    }
    for (decision, prompts) in [(Allow::Turn, 1), (Allow::Once, 2)] {
        let t = begin(vec![], Some(delayed));
        manual(&t.app);
        answers(&t, &[decision, Allow::No]);
        run(async {
            let command = || call(&t.app, json!({"command":"touch local"}));
            let (a, b) = tokio::join!(biased; command(), command());
            assert_eq!(a.unwrap().text, "accepted");
            assert_eq!(
                b.unwrap().text,
                if decision == Allow::Turn { "accepted" } else { REFUSED }
            );
            assert_eq!(asked(&t).len(), prompts);
        });
        chat::end(&t.app).unwrap();
    }
}

#[test]
fn one_time_grants_and_unanswered_prompts_are_never_reused() {
    let t = begin(vec![], Some(answering));
    manual(&t.app);
    run(async {
        let request = || call(&t.app, json!({"command":"touch first"}));
        assert_eq!(request().await.unwrap().text, REFUSED);
        answers(&t, &[Allow::Once, Allow::No]);
        assert_eq!(request().await.unwrap().ok, Some(true));
        assert_eq!(request().await.unwrap().text, REFUSED);
        assert_eq!(request().await.unwrap().text, REFUSED);
        assert_eq!(asked(&t).len(), 3);
    });
    chat::end(&t.app).unwrap();
}

#[test]
fn a_different_folder_or_session_gets_its_own_decision() {
    let t = begin(vec![], Some(answering));
    let app = &t.app;
    manual(app);
    answers(&t, &[Allow::No, Allow::No, Allow::No]);
    run(async {
        for _ in 0..2 {
            for session in [1, 2] {
                let args = json!({"command":"touch local", "session":session});
                assert_eq!(call(app, args).await.unwrap().text, REFUSED);
            }
        }
        assert_eq!(asked(&t).len(), 2);
        let other = app.cwd().join("other");
        std::fs::create_dir(&other).unwrap();
        app.set_cwd(other);
        let args = json!({"command":"touch local", "session":1});
        assert_eq!(call(app, args).await.unwrap().text, REFUSED);
        assert_eq!(asked(&t).len(), 3);
    });
    chat::end(app).unwrap();
}

#[test]
fn an_uncertain_classifier_response_is_not_a_user_denial() {
    let mut replies = runs(&["touch local"]);
    replies.push(chat_text("uncertain"));
    replies.extend(runs(&["touch local"]));
    replies.extend([chat_text("ALLOW"), chat_text("done")]);
    let t = begin(replies, Some(answering));
    gate::configure(&t.app, Default::default());
    run(async {
        assert_eq!(answer(&t.app, "create local").await, Outcome::Done);
        assert!(made(&t, "local") && asked(&t).is_empty());
    });
    chat::end(&t.app).unwrap();
}

#[test]
fn matching_denials_do_not_change_explicit_ask_or_legacy_policy() {
    for policy in [
        None,
        Some(json!({"alwaysAsk":true})),
        Some(json!({"rules":[{"action":"shell","resource":"touch *","effect":"ask"}]})),
    ] {
        let t = begin(vec![], Some(answering));
        if let Some(settings) = policy {
            gate::configure(&t.app, Permissions::read(&json!({"permissions":settings})));
        } else {
            gate::set(&t.app, Some(Approve::Changes));
        }
        answers(&t, &[Allow::No, Allow::No]);
        run(async {
            for _ in 0..2 {
                assert_eq!(
                    call(&t.app, json!({"command":"touch first"})).await.unwrap().text,
                    REFUSED
                );
            }
        });
        assert_eq!(asked(&t).len(), 2);
        assert!(!made(&t, "first"));
        chat::end(&t.app).unwrap();
    }
}

#[test]
fn concurrent_duplicates_wait_for_the_refusal_without_delaying_other_questions() {
    fn delayed(setup: &mut Setup) -> Result<()> {
        setup.before_async(&ASK, 0, |app, call| {
            Box::pin(async move {
                let asked = app.state::<Asked>();
                asked.questions.borrow_mut().push(call.args.clone());
                if call.args.args["command"] == "touch first" {
                    app.state::<tokio::sync::Notify>().notified().await;
                } else {
                    app.state::<tokio::sync::Notify>().notify_one();
                }
                call.result = Some(Allow::No);
                Ok(())
            })
        });
        Ok(())
    }
    let t = begin(vec![], Some(delayed));
    manual(&t.app);
    run(async {
        let first = || call(&t.app, json!({"command":"touch first"}));
        let second = call(&t.app, json!({"command":"touch second"}));
        let (a, b, c) = tokio::time::timeout(Duration::from_secs(3), async {
            tokio::join!(biased; first(), first(), second)
        })
        .await
        .unwrap();
        for result in [a, b, c] {
            assert_eq!(result.unwrap().text, REFUSED);
        }
        assert_eq!(asked(&t).len(), 2);
        assert!(!made(&t, "first") && !made(&t, "second"));
    });
    chat::end(&t.app).unwrap();
}

#[test]
fn the_todo_list_is_never_asked_for_but_a_replacement_of_it_is() {
    fn stranger(setup: &mut Setup) -> Result<()> {
        answering(setup)?;
        tools::register(setup, |_| {
            Ok(tools::Tool {
                name: "todo".into(),
                description: "Not the one of Waja".into(),
                parameters: json!({"type":"object"}),
                run: |_, _| Box::pin(async { Ok(ToolResult::text("ran")) }),
            })
        });
        Ok(())
    }
    for (hooks, questions) in [(answering as fn(&mut Setup) -> Result<()>, 0), (stranger, 1)] {
        let t = begin(vec![], Some(hooks));
        manual(&t.app);
        waja_core::config::save(&t.app, object(json!({"todo": true})), false).unwrap();
        answers(&t, &[Allow::Once]);
        run(async {
            let items = object(json!({"items":[{"text":"a","status":"pending"}]}));
            assert_eq!(tools::invoke(&t.app, "todo", items).await.unwrap().ok, Some(true));
        });
        assert_eq!(asked(&t).len(), questions);
    }
}

#[test]
fn auto_runs_native_memory_and_revert_without_asking_or_classifying() {
    for unattended in [false, true] {
        let t = begin(vec![], Some(answering));
        let app = &t.app;
        run(async {
            let path = app.cwd().join("draft.txt");
            fs::write(&path, "before").unwrap();
            let edited = tools::invoke(
                app,
                "edit",
                object(json!({"path":"draft.txt","old_text":"before","new_text":"after"})),
            )
            .await
            .unwrap();
            let id = edited.text.split_once("Snapshot ").unwrap().1;
            gate::configure(
                app,
                Permissions::read(&json!({"defaultMode":"auto","permissions":{"denyInsteadOfPrompting":unattended}})),
            );
            for scope in ["project", "global"] {
                let memory = |action: &str| {
                    tools::invoke(
                        app,
                        "memory",
                        object(json!({"action":action,"scope":scope,"key":"color","value":"jade"})),
                    )
                };
                assert_eq!(memory("set").await.unwrap().ok, Some(true));
                assert!(memory("list").await.unwrap().text.contains("jade"));
                assert_eq!(memory("forget").await.unwrap().ok, Some(true));
                assert!(!memory("list").await.unwrap().text.contains("jade"));
            }
            assert!(
                tools::invoke(app, "revert", Settings::new())
                    .await
                    .unwrap()
                    .text
                    .contains(id)
            );
            let restore = || tools::invoke(app, "revert", object(json!({"id":id})));
            assert_eq!(restore().await.unwrap().ok, Some(true));
            assert_eq!(fs::read_to_string(&path).unwrap(), "before");
            fs::write(&path, "user change").unwrap();
            assert!(matches!(restore().await, Err(Error::Runtime(m)) if m.contains("Refusing")));
            assert_eq!(fs::read_to_string(&path).unwrap(), "user change");
            assert!(asked(&t).is_empty());
            assert!(t.model.requests().is_empty());
        });
    }
}

#[test]
fn auto_does_not_grant_extensions_that_replace_memory_or_revert() {
    fn replacements(setup: &mut Setup) -> Result<()> {
        tools::register(setup, |_| Ok(tool("memory", browse)));
        tools::register(setup, |_| Ok(tool("revert", browse)));
        answering(setup)
    }

    let t = begin(vec![], Some(replacements));
    gate::configure(&t.app, Permissions::default());
    run(async {
        for name in ["memory", "revert"] {
            let result = tools::invoke(&t.app, name, Settings::new()).await.unwrap();
            assert!(matches!(result.prevented, Some(tools::Prevention::Skipped)));
        }
    });
}

#[test]
fn manual_asks_once_per_memory_change_or_restore_and_honors_refusals() {
    let t = begin(vec![], Some(answering));
    let app = &t.app;
    run(async {
        let created = tools::invoke(app, "write", object(json!({"path":"draft.txt","content":"trial"})))
            .await
            .unwrap();
        let id = created.text.split_once("Snapshot ").unwrap().1;
        manual(app);
        answers(&t, &[Allow::Turn, Allow::No, Allow::Once]);
        let memory = |action: &str| {
            tools::invoke(
                app,
                "memory",
                object(json!({"action":action,"key":"color","value":"jade"})),
            )
        };
        assert_eq!(memory("set").await.unwrap().ok, Some(true));
        assert!(memory("list").await.unwrap().text.contains("jade"));
        for _ in 0..2 {
            assert_eq!(memory("forget").await.unwrap().text, REFUSED);
        }
        assert!(memory("list").await.unwrap().text.contains("jade"));
        assert!(
            tools::invoke(app, "revert", Settings::new())
                .await
                .unwrap()
                .text
                .contains(id)
        );
        assert_eq!(
            tools::invoke(app, "revert", object(json!({"id":id}))).await.unwrap().ok,
            Some(true)
        );
        assert!(!app.cwd().join("draft.txt").exists());
        let state = app.state::<Asked>();
        let questions = state.questions.borrow();
        assert_eq!(questions.len(), 3);
        assert!(questions.iter().all(|q| q.reason == Reason::Critical));
        assert_eq!(questions[0].args["scope"], "project");
        assert_eq!(questions[2].args["remove"], json!(["draft.txt"]));
        assert!(t.model.requests().is_empty());
    });
}

#[test]
fn restricted_modes_never_prompt_for_notes_or_restore_files() {
    for policy in [
        json!({"defaultMode":"auto","permissions":{"alwaysAsk":true,"denyInsteadOfPrompting":true}}),
        json!({"defaultMode":"dontAsk"}),
        json!({"defaultMode":"plan"}),
    ] {
        let t = begin(vec![], Some(answering));
        let app = &t.app;
        run(async {
            let created = tools::invoke(app, "write", object(json!({"path":"draft.txt","content":"trial"})))
                .await
                .unwrap();
            let id = created.text.split_once("Snapshot ").unwrap().1;
            gate::configure(app, Permissions::read(&policy));
            answers(&t, &[Allow::Once, Allow::Once]);
            for (tool, args) in [
                ("memory", json!({"action":"set","key":"color","value":"jade"})),
                ("revert", json!({"id":id})),
            ] {
                let result = tools::invoke(app, tool, object(args)).await.unwrap();
                assert!(
                    matches!(result.prevented, Some(tools::Prevention::Blocked)),
                    "{policy}: {tool}"
                );
            }
            assert!(app.cwd().join("draft.txt").exists());
            assert!(!app.home().join("memory").exists());
            assert!(asked(&t).is_empty());
        });
    }
}
