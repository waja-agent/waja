use std::time::Duration;

use crate::support::{T, again, run_paused, start};
use serde_json::{Value, json};
use waja_ai_replay::{chat_text, chat_tool_calls};
use waja_core::{boot::Table, commands, kernel};
use waja_ext::tools::{self, Tool, ToolResult};
use waja_ext::{agent, chat};
use waja_util::time::local_time;

const TABLE: Table = Table {
    modules: waja_ext::MODULES,
    plugins: &[],
};

fn opened(replies: usize) -> T {
    let t = start((0..replies).map(|_| chat_text("ok")).collect(), json!({}), None);
    chat::new(&t.app, "").unwrap();
    chat::save(&t.app).unwrap();
    t
}

/// Time passes, and the watch has a moment to see it.
async fn pass(t: &T, seconds: i64) {
    t.world.clock.set(t.world.clock.get() + seconds);
    tokio::time::sleep(Duration::from_secs(5)).await;
}

async fn schedule(t: &T, args: &str) -> waja_util::Result<String> {
    t.world.out.take();
    commands::run(&t.app, &format!("/schedule {args}")).await?;
    Ok(t.world.out.take())
}

fn asked(t: &T) -> usize {
    t.model.requests().len()
}

fn last(t: &T) -> Value {
    let body = t.model.requests().last().unwrap().body.clone().unwrap();
    body["messages"].as_array().unwrap().last().unwrap()["content"].clone()
}

/// The next time after now that a clock on the wall shows this many minutes from now.
fn in_minutes(t: &T, minutes: i64) -> String {
    let at = local_time(t.world.clock.get() + minutes * 60);
    format!("{:02}:{:02}", at.hour, at.minute)
}

#[test]
fn a_message_goes_out_again_and_again() {
    let t = opened(3);
    run_paused(async {
        let told = schedule(&t, "every 30m check the build").await.unwrap();
        assert!(
            told.contains("every 30m") && told.contains("while this chat is open"),
            "{told}"
        );
        pass(&t, 30 * 60 - 1).await;
        assert_eq!(asked(&t), 0);
        pass(&t, 1).await;
        assert_eq!((asked(&t), last(&t)), (1, json!("check the build")));
        pass(&t, 60).await;
        assert_eq!(asked(&t), 1);
        pass(&t, 30 * 60).await;
        assert_eq!(asked(&t), 2);
        let list = schedule(&t, "").await.unwrap();
        assert!(
            list.starts_with("1. every 30m, next ") && list.contains("check the build"),
            "{list}"
        );
    });
}

#[test]
fn a_time_of_day_comes_once_or_every_day() {
    let t = opened(4);
    run_paused(async {
        let time = in_minutes(&t, 90);
        schedule(&t, &format!("at {time} say hello")).await.unwrap();
        schedule(&t, &format!("daily {time} look at the news")).await.unwrap();
        pass(&t, 60 * 60).await;
        assert_eq!(asked(&t), 0);
        pass(&t, 31 * 60).await;
        assert_eq!(asked(&t), 2);
        let list = schedule(&t, "").await.unwrap();
        assert!(
            !list.contains("say hello") && list.contains("look at the news"),
            "{list}"
        );
        assert!(list.contains(&format!(" {time}: ")), "{list}");
        pass(&t, 24 * 60 * 60).await;
        assert_eq!(asked(&t), 3);
        assert!(last(&t).to_string().contains("look at the news")); // with the new date behind it
    });
}

#[test]
fn it_waits_for_the_turn_that_runs_and_does_not_pile_up() {
    fn slow(setup: &mut waja_core::hooks::Setup) -> waja_util::Result<()> {
        tools::register(setup, |_| {
            Ok(Tool {
                name: "slow".into(),
                description: "Takes a minute".into(),
                parameters: json!({"type":"object"}),
                run: |_, _| {
                    Box::pin(async {
                        tokio::time::sleep(Duration::from_secs(60)).await;
                        Ok(ToolResult::text("done"))
                    })
                },
            })
        });
        Ok(())
    }
    let replies = vec![
        chat_tool_calls(&[("c1", "slow", "{}")]),
        chat_text("the long answer"),
        chat_text("ok"),
        chat_text("ok"),
    ];
    let t = start(replies, json!({}), Some(slow));
    chat::new(&t.app, "").unwrap();
    run_paused(async {
        schedule(&t, "every 5m check").await.unwrap();
        let work = async {
            agent::turn(&t.app, "a long task").await.unwrap();
        };
        let time = async {
            tokio::time::sleep(Duration::from_secs(10)).await;
            pass(&t, 20 * 60).await; // four of them would have been due
            assert_eq!(asked(&t), 1, "nothing joins the turn that runs");
        };
        tokio::join!(work, time);
        tokio::time::sleep(Duration::from_secs(10)).await;
        assert_eq!(asked(&t), 3);
        let body = t.model.requests()[2].body.clone().unwrap().to_string();
        assert!(body.find("the long answer").unwrap() < body.rfind("check").unwrap());
        pass(&t, 60).await;
        assert_eq!(asked(&t), 3);
    });
}

#[test]
fn what_fell_due_while_the_chat_was_closed_does_not_run() {
    let t = opened(0);
    let time = in_minutes(&t, 60);
    run_paused(async {
        schedule(&t, "every 30m check").await.unwrap();
        schedule(&t, &format!("at {time} ring the bell")).await.unwrap();
    });
    let id = chat::open_id(&t.app).unwrap();
    t.world.clock.set(t.world.clock.get() + 3 * 60 * 60);
    let t = again(t, &TABLE, &[], vec![chat_text("ok")]);
    chat::load(&t.app, &id, false).unwrap();
    t.world.out.take();
    run_paused(async {
        kernel::start(&t.app).await.unwrap();
        pass(&t, 60).await;
        assert_eq!(asked(&t), 0);
        let told = t.world.out.take();
        assert!(told.contains("missed") && told.contains("ring the bell"), "{told}");
        let list = schedule(&t, "").await.unwrap();
        assert!(list.contains("every 30m") && !list.contains("ring the bell"), "{list}");
        pass(&t, 30 * 60).await;
        assert_eq!((asked(&t), last(&t)), (1, json!("check")));
    });
}

#[test]
fn one_can_be_taken_back() {
    let t = opened(1);
    run_paused(async {
        schedule(&t, "every 10m first").await.unwrap();
        schedule(&t, "every 10m second").await.unwrap();
        let left = schedule(&t, "remove 1").await.unwrap();
        assert!(
            !left.contains("first") && left.contains("1. every 10m") && left.contains("second"),
            "{left}"
        );
        pass(&t, 10 * 60).await;
        assert_eq!((asked(&t), last(&t)), (1, json!("second")));
        assert!(schedule(&t, "remove 1").await.unwrap().contains("Nothing is scheduled"));
        assert!(!chat::meta(&t.app).contains_key("schedules"));
        pass(&t, 60 * 60).await;
        assert_eq!(asked(&t), 1);
    });
}

#[test]
fn what_cannot_be_scheduled_is_refused() {
    let t = opened(0);
    run_paused(async {
        for wrong in [
            "every 0m x",
            "every 30 x",
            "every 40d x",
            "every -5m x",
            "every 30m",
            "every 30m /clear",
            "at 24:00 x",
            "at 9 x",
            "daily 12:60 x",
            "remove 1",
            "remove x",
            "tomorrow x",
        ] {
            let refused = schedule(&t, wrong).await;
            assert!(
                matches!(&refused, Err(waja_util::Error::Runtime(why)) if why.starts_with("Expected")),
                "{wrong}"
            );
        }
        assert!(!chat::meta(&t.app).contains_key("schedules"));
    });
}
