//! Keeps the conversation in the provider's cache while the user reads and thinks: the last
//! request goes out again every few minutes with a question that takes one word to answer.
//! Turned on with `warming` in the config, since every one of them costs a little.
use std::cell::RefCell;
use std::time::Duration;

use serde_json::Value;
use waja_core::{App, config, hooks::Setup, kernel};
use waja_util::{Cancel, Error, Result};

use super::{TURN, compaction, depth};
use crate::{chat, llm};

/// A little under the five minutes that a provider keeps its cache at least.
const EVERY: Duration = Duration::from_secs(4 * 60);
const MINUTES: u64 = 30;
const ASK: &str =
    "[system] Keep-alive request, not from the user. Do no work and call no tools. Reply with exactly: OK";

tokio::task_local! {
    /// Counts the request as one of these and not as a reply.
    pub static WARMING: ();
}

/// Ends the wait of the turn before.
#[derive(Default)]
struct Waiting(RefCell<Option<Cancel>>);

pub(super) fn setup(setup: &mut Setup) {
    setup.before(&TURN, 0, |app, _| {
        if let Some(waiting) = app.state::<Waiting>().0.take() {
            waiting.cancel();
        }
        lasting(app).map(|_| ())
    });
    setup.after(&TURN, 0, |app, call| {
        if call.error.is_none()
            && let Some(time) = lasting(app)?
        {
            wait(app, time);
        }
        Ok(())
    });
}

/// How long to go on after a turn; nothing when it is off.
fn lasting(app: &App) -> Result<Option<Duration>> {
    let minutes = match config::load(app)?.get("warming") {
        None | Some(Value::Null | Value::Bool(false)) => return Ok(None),
        Some(Value::Bool(true)) => MINUTES,
        Some(value) => value
            .as_u64()
            .filter(|n| (1..=24 * 60).contains(n))
            .ok_or_else(|| Error::Runtime("warming must be true, false or a number of minutes up to 1440".into()))?,
    };
    Ok(Some(Duration::from_secs(minutes * 60)))
}

fn wait(app: &App, time: Duration) {
    if chat::meta(app).contains_key("parent_chat") {
        return;
    }
    let stop = Cancel::new();
    app.state::<Waiting>().0.replace(Some(stop.clone()));
    let owned = app.rc();
    chat::start(
        app,
        Box::pin(async move {
            tokio::select! {
                biased;
                () = stop.cancelled() => {}
                () = keep(&owned, time) => {}
            }
        }),
    );
}

async fn keep(app: &App, time: Duration) {
    let end = tokio::time::Instant::now() + time;
    loop {
        tokio::time::sleep(EVERY).await;
        // other work on the conversation, such as a summary, changes what the next request is
        if tokio::time::Instant::now() > end || kernel::quitting(app) || depth(app) > 0 {
            return;
        }
        let asked = llm::BACKGROUND.scope(Default::default(), WARMING.scope((), compaction::again(app, ASK)));
        // no cache left, or an error: the next turn starts it again
        if !matches!(asked.await, Ok(true)) {
            return;
        }
    }
}
