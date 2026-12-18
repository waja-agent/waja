//! The command `stop`.

use std::time::Duration;

use serde_json::{Value, json};
use tokio::time::timeout;
use waja_core::kernel::{self, Outcome};
use waja_core::testing::run;
use waja_core::{Setup, ui};
use waja_ext::{input, session};
use waja_util::{Error, Result};

use crate::support::start;

const LIMIT: Duration = Duration::from_secs(5);

fn message(line: &str) -> serde_json::Map<String, Value> {
    json!({"command": line}).as_object().unwrap().clone()
}

/// A turn that writes, then waits until it is interrupted.
fn slow_turn(setup: &mut Setup) -> Result<()> {
    setup.before_async(&kernel::MESSAGE, 0, |app, call| {
        Box::pin(async move {
            ui::write(app, &format!("turn {}", call.args))?;
            kernel::cancel(app).cancelled().await;
            Err(Error::Interrupted { partial: None })
        })
    });
    crate::agent::without_model(setup)
}

#[test]
fn stop_interrupts_the_answer() {
    let t = start(Vec::new(), json!({}), Some(slow_turn));
    run(async {
        let app = t.app.clone();
        tokio::task::spawn_local(async move { kernel::answer(&app, "long", true).await });
        timeout(LIMIT, async {
            while !kernel::busy(&t.app) {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        let answer = session::receive(&t.app, message("/stop")).await.unwrap();
        assert_eq!(answer, json!({"output": "", "code": 0}));
        let ended = kernel::turn(&t.app).unwrap();
        assert_eq!(timeout(LIMIT, ended.wait()).await.unwrap(), Outcome::Interrupted);

        let answer = session::receive(&t.app, message("stop")).await.unwrap();
        assert_eq!(
            answer,
            json!({"output": "Error: No message is being answered\n", "code": 1})
        );
    });
}

#[test]
fn stop_is_described() {
    let t = start(Vec::new(), json!({}), None);
    let stop = waja_core::commands::find(&t.app, "stop").unwrap().unwrap();
    assert_eq!(stop.description, "Interrupt the answer that is being made");
}

#[test]
fn a_command_typed_during_a_turn_runs_at_once() {
    let t = start(Vec::new(), json!({}), Some(slow_turn));
    t.world.input.set_tty(true);
    t.world.out.set_tty(true);
    t.world.input.push("long");
    t.world.input.push("/stop");
    t.world.input.close();
    let code = run(async {
        let session = {
            let app = t.app.clone();
            tokio::task::spawn_local(async move { kernel::run(&app, Vec::new()).await })
        };
        timeout(LIMIT, async {
            while kernel::turn(&t.app).is_none() {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        let turn = kernel::turn(&t.app).unwrap();
        assert_eq!(timeout(LIMIT, turn.wait()).await.unwrap(), Outcome::Interrupted);
        timeout(LIMIT, session).await.unwrap().unwrap().unwrap()
    });
    assert_eq!(code, 0);
    let out = t.world.out.text();
    assert_eq!(
        out.matches(input::PROMPT_TEXT).count(),
        3,
        "the next prompt came: {out:?}"
    );
    assert!(out.contains("turn long"), "{out:?}");
}
