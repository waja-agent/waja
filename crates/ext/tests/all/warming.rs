use std::time::Duration;

use crate::support::{T, run_paused, start};
use serde_json::{Value, json};
use waja_ai_replay::{Reply, chat_text, sse, status};
use waja_core::commands;
use waja_ext::{agent, chat};

/// A reply to a request of 3000 tokens, this many of them from the provider's cache.
fn answered(text: &str, cached: u64) -> Reply {
    sse(&[
        json!({"choices": [{"index": 0, "delta": {"content": text}, "finish_reason": "stop"}]}),
        json!({"choices": [], "usage": {"prompt_tokens": 3000, "completion_tokens": 5,
            "prompt_tokens_details": {"cached_tokens": cached}}}),
    ])
}

fn opened(replies: Vec<Reply>, warming: Value) -> T {
    let t = start(replies, json!({"context_window": 64000, "warming": warming}), None);
    chat::new(&t.app, "").unwrap();
    chat::save(&t.app).unwrap();
    t
}

async fn minutes(n: u64) {
    tokio::time::sleep(Duration::from_secs(n * 60)).await;
}

fn asked(t: &T, index: usize) -> (Vec<Value>, Value) {
    let body = t.model.requests()[index].body.clone().unwrap();
    (body["messages"].as_array().unwrap().clone(), body["tools"].clone())
}

#[test]
fn the_cache_is_kept_for_half_an_hour_while_the_user_thinks() {
    let t = opened((0..12).map(|_| answered("OK", 2900)).collect(), json!(true));
    run_paused(async {
        agent::turn(&t.app, "hello").await.unwrap();
        let held = agent::messages(&t.app).borrow().clone();
        minutes(3).await;
        assert_eq!(t.model.requests().len(), 1);
        minutes(2).await;
        assert_eq!(t.model.requests().len(), 2);
        let ((before, tools), (now, same)) = (asked(&t, 0), asked(&t, 1));
        assert_eq!(now[..before.len()], before[..]);
        assert!(tools.is_array() && tools == same);
        assert_eq!(now.len(), before.len() + 2);
        assert!(now.last().unwrap()["content"].as_str().unwrap().contains("Keep-alive"));
        minutes(120).await;
        assert_eq!(t.model.requests().len(), 8, "every 4 minutes for 30");
        assert_eq!(*agent::messages(&t.app).borrow(), held, "the chat knows nothing of it");
    });
}

#[test]
fn it_is_off_unless_set_and_needs_a_provider_that_caches() {
    for (warming, cached, worker) in [
        (Value::Null, 2900, false),
        (json!(false), 2900, false),
        (json!(true), 0, false),
        (json!(true), 2900, true),
    ] {
        let t = opened(vec![answered("ok", cached), answered("OK", 2900)], warming);
        if worker {
            chat::update(&t.app, "parent_chat", Some(json!("lead"))).unwrap();
        }
        run_paused(async {
            agent::turn(&t.app, "hello").await.unwrap();
            minutes(60).await;
        });
        assert_eq!(t.model.requests().len(), 1);
    }
}

#[test]
fn it_stops_once_it_does_not_find_the_cache() {
    for lost in [
        answered("OK", 0),
        answered("OK", 1000),
        chat_text("OK"),
        status(500, "no"),
    ] {
        let t = opened(vec![answered("ok", 2900), lost, answered("OK", 2900)], json!(true));
        run_paused(async {
            agent::turn(&t.app, "hello").await.unwrap();
            minutes(60).await;
        });
        assert_eq!(t.model.requests().len(), 2);
    }
}

#[test]
fn a_message_starts_the_time_anew() {
    let t = opened((0..6).map(|_| answered("OK", 2900)).collect(), json!(10));
    run_paused(async {
        agent::turn(&t.app, "one").await.unwrap();
        minutes(3).await;
        agent::turn(&t.app, "two").await.unwrap();
        minutes(3).await;
        assert_eq!(t.model.requests().len(), 2, "the first wait is over");
        minutes(60).await;
        assert_eq!(t.model.requests().len(), 4, "at 4 and 8 of 10 minutes");
        assert!(json!(asked(&t, 2).0).to_string().contains("two"));
    });
}

#[test]
fn a_setting_that_makes_no_sense_is_told_before_the_model_is_asked() {
    for wrong in [json!("yes"), json!(0), json!(2.5), json!({"minutes": 5})] {
        let t = opened(vec![answered("ok", 2900)], wrong);
        let error = run_paused(async { agent::turn(&t.app, "hello").await.unwrap_err() });
        assert!(error.to_string().contains("warming must be"), "{error}");
        assert!(t.model.requests().is_empty());
    }
}

#[test]
fn another_role_does_not_pass_for_the_cached_request() {
    let summary = "## Objective\n- check\n## Requirements\n- none\n## Decisions\n- none\n## Work State\n### Completed\n- none\n### Active\n- none\n### Blocked\n- none\n## Next Move\n- verify\n## Relevant Files\n- none\n## Important Context\n- none";
    let t = opened(vec![answered("ok", 2900), chat_text(summary)], json!(true));
    run_paused(async {
        commands::run(&t.app, &format!("/review {}", "look at this ".repeat(400)))
            .await
            .unwrap();
        minutes(60).await;
        assert_eq!(
            t.model.requests().len(),
            1,
            "the tools of a review are not those of the chat"
        );
        commands::run(&t.app, "/compact").await.unwrap();
    });
    assert_eq!(asked(&t, 1).1, Value::Null);
}
