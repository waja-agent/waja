use crate::{
    agent::answer,
    support::{T, start},
};
use serde_json::{Value, json};
use waja_ai_replay::{Reply, chat_text, chat_tool_calls};
use waja_core::{App, commands, testing::run};
use waja_ext::{agent, chat, tools};

const SUMMARY: &str = "## Objective\n- check\n## Requirements\n- none\n## Decisions\n- none\n## Work State\n### Completed\n- none\n### Active\n- none\n### Blocked\n- none\n## Next Move\n- verify\n## Relevant Files\n- none\n## Important Context\n- none";

fn opened(replies: Vec<Reply>, config: Value) -> T {
    let t = start(replies, config, None);
    chat::new(&t.app, "").unwrap();
    chat::save(&t.app).unwrap();
    t
}

async fn todo(app: &App, items: Value) -> String {
    let args = json!({ "items": items }).to_string();
    tools::run(app, json!({"function":{"name":"todo","arguments":args}}))
        .await
        .unwrap()
}

fn body(t: &T, index: usize) -> Value {
    t.model.requests()[index].body.clone().unwrap()
}

fn offered(t: &T, index: usize) -> bool {
    let body = body(t, index);
    let named = body["tools"]
        .as_array()
        .unwrap()
        .iter()
        .any(|tool| tool["function"]["name"] == "todo");
    let hinted = body["messages"][0]["content"].as_str().unwrap().contains("Use todo");
    assert_eq!(named, hinted);
    named
}

#[test]
fn the_list_is_offered_only_when_it_is_turned_on() {
    for (config, on) in [
        (json!({}), false),
        (json!({"todo": true}), true),
        (json!({"todo": true, "code_mode": {"full": true}}), true),
        (json!({"todo": false}), false),
    ] {
        let t = opened(vec![chat_text("ok"), chat_text("ok")], config);
        run(async {
            answer(&t.app, "hello").await;
            assert_eq!(offered(&t, 0), on);
            // a worker reports to its lead and keeps no plan of its own
            chat::update(&t.app, "parent_chat", Some(json!("lead"))).unwrap();
            answer(&t.app, "hello").await;
            assert!(!offered(&t, 1));
        });
    }
}

#[test]
fn a_front_end_offers_the_list_where_the_config_says_nothing() {
    for (config, on) in [(json!({}), true), (json!({"todo": false}), false)] {
        let t = opened(vec![chat_text("ok"), chat_text("ok")], config);
        tools::offer_todo(&t.app, true);
        run(async {
            answer(&t.app, "hello").await;
            assert_eq!(offered(&t, 0), on);
            tools::offer_todo(&t.app, false);
            answer(&t.app, "hello").await;
            assert!(!offered(&t, 1));
        });
    }
}

#[test]
fn a_purpose_is_one_short_line_and_only_of_the_tools_that_are_asked_for_it() {
    let about = |tool: &str, says: &str| tools::about(tool, json!({ "description": says }).as_object().unwrap());
    assert_eq!(
        about("terminal", " Count\n the  lines "),
        Some("Count the lines".into())
    );
    assert_eq!(about("terminal", &"ก".repeat(500)).unwrap().chars().count(), 160);
    assert_eq!(about("terminal", " \n"), None);
    assert_eq!(about("make_issue", "The text of the issue"), None);
    let given = |args: Value| tools::plan("todo", args.as_object().unwrap());
    assert!(
        given(json!({"items":[{"text":"a","status":"later"}]})).is_none(),
        "it is refused"
    );
    assert_eq!(given(json!({"items":[]})), Some(Default::default()), "it is cleared");
}

#[test]
fn a_call_replaces_the_list_and_shows_where_the_work_stands() {
    let t = opened(vec![], json!({"todo": true}));
    let app = &t.app;
    run(async {
        let shown = todo(
            app,
            json!([
                {"text":"read the code","status":"completed"},
                {"text":"write the test","status":"in_progress"},
                {"text":"ask for a review","status":"pending"},
                {"text":"rename it","status":"cancelled"}
            ]),
        )
        .await;
        assert_eq!(
            shown,
            "1 of 3 done\n[x] read the code\n[>] write the test\n[ ] ask for a review\n[-] rename it"
        );
        let args = json!({"items":[{"text":"a","status":"completed"},{"text":"b","status":"in_progress"}]});
        let title = tools::title(app, "todo", args.as_object().unwrap()).unwrap();
        assert_eq!(title, "todo 1/2 b");
        assert_eq!(
            todo(app, json!([{"text":"all","status":"completed"}])).await,
            "1 of 1 done\n[x] all"
        );
        assert_eq!(chat::meta(app)["todo"], json!([{"text":"all","status":"completed"}]));
        assert_eq!(todo(app, json!([])).await, "The list is empty");
        assert!(!chat::meta(app).contains_key("todo"));
    });
}

#[test]
fn a_list_that_makes_no_sense_is_refused_and_the_old_one_stays() {
    let t = opened(vec![], json!({"todo": true}));
    let app = &t.app;
    run(async {
        todo(app, json!([{"text":"keep","status":"pending"}])).await;
        let many: Vec<Value> = (0..51)
            .map(|i| json!({"text":format!("{i}"),"status":"pending"}))
            .collect();
        for wrong in [
            json!([{"text":" ","status":"pending"}]),
            json!([{"text":"x","status":"later"}]),
            json!([{"text":"x"}]),
            json!([{"text":"x".repeat(501),"status":"pending"}]),
            json!(many),
        ] {
            let refused = todo(app, wrong).await;
            assert!(refused.contains("Error"), "{refused}");
            assert_eq!(chat::meta(app)["todo"][0]["text"], "keep");
        }
    });
}

#[test]
fn the_list_outlives_a_summary_and_the_cached_beginning_stays_the_same() {
    let item = |text: &str, status: &str| json!({"text":text,"status":status});
    let call = |items: Value| json!({ "items": items }).to_string();
    let first = call(json!([
        item("port the parser", "in_progress"),
        item("measure it", "pending")
    ]));
    let next = call(json!([
        item("port the parser", "completed"),
        item("measure it", "in_progress")
    ]));
    let t = opened(
        vec![
            chat_tool_calls(&[("c1", "todo", &first)]),
            chat_text("planned"),
            chat_text(SUMMARY),
            chat_tool_calls(&[("c2", "todo", &next)]),
            chat_text("going on"),
        ],
        json!({"todo": true, "context_window": 64000}),
    );
    run(async {
        agent::turn(&t.app, &"original request ".repeat(400)).await.unwrap();
        commands::run(&t.app, "/compact").await.unwrap();
        agent::turn(&t.app, "go on").await.unwrap();
    });
    let (before, after) = (body(&t, 3), body(&t, 4));
    let (before, after) = (
        before["messages"].as_array().unwrap(),
        after["messages"].as_array().unwrap(),
    );
    let kept = before
        .iter()
        .find(|m| m["content"].to_string().contains("port the parser"));
    let kept = kept.expect("the list is told after the summary")["content"]
        .as_str()
        .unwrap();
    assert!(kept.contains("[>] port the parser\n[ ] measure it"), "{kept}");
    assert_eq!(
        after[..before.len()],
        before[..],
        "the new list does not touch what is cached"
    );
}
