//! Background terminals: the agent is told when one ends, and the status line counts the terminal
//! sessions that run.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use waja_core::hooks::{Plugin, Setup};
use waja_core::{App, kernel, ui};
use waja_pty::follow;
use waja_util::{Cancel, Error, Result};

use crate::statusline::{self, Item};
use crate::{agent, chat, input, terminal};

/// How often the watch between turns looks at the background sessions.
const PACE: Duration = Duration::from_millis(500);

pub const PLUGIN: Plugin = Plugin {
    id: "background",
    setup,
};

#[derive(Default)]
struct State {
    /// Set while background sessions are waited for between turns.
    watching: Cell<bool>,
}

/// Clears the flag of the watch when it ends, also when it is aborted.
struct Watching(Rc<State>);

impl Drop for Watching {
    fn drop(&mut self) {
        self.0.watching.set(false);
    }
}

fn setup(setup: &mut Setup) -> Result<()> {
    setup.after_async(&agent::MORE, 0, |app, call| {
        Box::pin(async move {
            // during a turn the messages join it behind a step, like what the user sends meanwhile
            if call.result.is_none() {
                return Ok(());
            }
            let texts = ended(app).await?;
            if let Some(list) = call.result.as_mut() {
                list.extend(texts);
            }
            Ok(())
        })
    });
    setup.after(&agent::TURN, 0, |app, call| {
        // behind every turn, however it ended, but one that ends the process
        if !matches!(call.error, Some(Error::Exit(_))) {
            waited(app);
        }
        Ok(())
    });
    setup.after(&statusline::ITEMS, -2, |app, call| {
        let running = terminal::running(app).len();
        if let Some(items) = call.result.as_mut() {
            let text = if running > 0 {
                format!("❯ {running}")
            } else {
                String::new()
            };
            let item = Item {
                text,
                title: "Running terminals".into(),
                ..Item::default()
            };
            items.push(("terminals".into(), item));
        }
        Ok(())
    });
    Ok(())
}

/// What the agent is told of a background session that ended, ahead of its output.
pub const FINISHED: &str = "[system] Background session {number} has finished\n";

/// The message for the agent about the background session `number`, which ended with `text`.
pub fn finished(number: impl std::fmt::Display, text: &str) -> String {
    format!("{}{text}", FINISHED.replace("{number}", &number.to_string()))
}

/// A message for the agent from every background session that ended: that it did, and its output
/// as a call would have returned it.
pub async fn ended(app: &App) -> Result<Vec<String>> {
    let mut texts = Vec::new();
    for (number, session) in terminal::sessions(app) {
        let shell = &session.shell;
        shell.absorb();
        if session.background.get() && (!shell.busy() || shell.exited().is_some()) {
            let _turn = session.turn.lock().await;
            if session.background.get() {
                // not handed over by a call meanwhile
                session.background.set(false);
                let timers = terminal::run_times(app);
                let text = follow(shell, timers, &Cancel::new())
                    .await
                    .map(|followed| terminal::told(&session, followed).text)
                    .unwrap_or_default();
                texts.push(finished(number, &crate::tools::store::display(app, text)));
            }
        }
    }
    for (number, text) in terminal::host::ended(app).await? {
        texts.push(finished(number, &crate::tools::store::display(app, text)));
    }
    Ok(texts)
}

/// A turn that leaves background sessions running has them watched.
fn waited(app: &App) {
    let state = app.state::<State>();
    // whoever runs a room begins each turn there; the agent is told of what ended in its next one
    let in_room = chat::in_room(&chat::meta(app)).is_some();
    if state.watching.get() || in_room || terminal::background(app).is_empty() {
        return;
    }
    state.watching.set(true);
    let watching = Watching(state);
    let owned = app.rc();
    chat::start(
        app,
        Box::pin(async move {
            let _watching = watching;
            if let Err(error) = wake(&owned).await {
                // the watch ends with its error shown; if even that fails, nobody is left to tell
                let _ = ui::fail(&owned, &error);
            }
        }),
    );
}

/// Between turns: when a background session ends, the agent is told and goes on; the screen says
/// why, the first line.
async fn wake(app: &App) -> Result<()> {
    while !terminal::background(app).is_empty() {
        tokio::time::sleep(PACE).await;
        agent::ready(app).await?;
        let texts = ended(app).await?;
        if texts.is_empty() {
            continue;
        }
        for text in &texts {
            let first = text.split('\n').next().unwrap_or_default();
            ui::write(app, &ui::paint(app, first, "muted", false))?;
        }
        input::refresh(app)?;
        kernel::answer(app, &texts.join("\n\n"), false).await?;
    }
    Ok(())
}
