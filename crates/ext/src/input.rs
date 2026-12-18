//! Input. In this phase a line at a time on a terminal, without drawing: the prompt, the history,
//! the trace of a command, Ctrl+C, and whether a session runs. Dialogs are refused.

use std::cell::{Cell, RefCell};

use futures_util::StreamExt;
use waja_core::hooks::{AsyncPoint, Plugin, Point, Setup};
use waja_core::{App, commands, kernel, ui};
use waja_util::{Error, Result};

/// A question for the user: a label, and the choices as text and description.
#[derive(Clone, Default)]
pub struct Dialog {
    pub label: String,
    pub choices: Vec<(String, String)>,
}

pub const ASKING: Point<(), bool> = Point::new("extensions.input.asking");
pub const RUN: AsyncPoint<Dialog, Option<String>> = AsyncPoint::new("extensions.input.run");
pub const PROMPT: AsyncPoint<(), Option<String>> = AsyncPoint::new("extensions.input.prompt");
pub const ECHO: Point<String, ()> = Point::new("extensions.input.echo");
pub const TRACE: Point<String, ()> = Point::new("extensions.input.trace");
pub const REFRESH: Point<(), ()> = Point::new("extensions.input.refresh");

pub const NO_DIALOG: &str = "This asks a question, which this version cannot do yet. Give the command its arguments.";
pub const PROMPT_TEXT: &str = "> ";

pub const PLUGIN: Plugin = Plugin { id: "input", setup };

#[derive(Default)]
struct State {
    /// Whether the session reads from a terminal.
    session: Cell<bool>,
    /// The command just entered, until it shows something.
    typed: RefCell<String>,
    /// The inputs of this chat.
    history: RefCell<Vec<String>>,
}

fn setup(setup: &mut Setup) -> Result<()> {
    setup.before(&kernel::RUN, -1, |app, _| {
        if let Some(mut interrupts) = app.take_interrupts() {
            let app = app.rc();
            tokio::task::spawn_local(async move {
                while interrupts.next().await.is_some() {
                    if !kernel::interrupt(&app) {
                        kernel::quit(&app, 130); // Ctrl+C with no turn running ends the session
                    }
                }
            });
        }
        Ok(())
    });
    setup.before(&kernel::START, -1, |app, _| {
        if on_terminal(app) {
            app.state::<State>().session.set(true);
        }
        Ok(())
    });
    setup.before_async(&ui::READ, 0, |app, call| {
        Box::pin(async move {
            if on_terminal(app) {
                call.result = Some(prompt(app).await?); // piped input stays with the core line reader
            }
            Ok(())
        })
    });
    setup.before(&kernel::ANSWERED, 0, |app, call| {
        if in_session(app) {
            call.result = Some(()); // input is read during an answer: a command entered then runs at once
        }
        Ok(())
    });
    setup.before(&ui::WRITE, 0, |app, _| {
        if kernel::in_turn() {
            return Ok(()); // what a turn writes meanwhile is not the command's output
        }
        let typed = std::mem::take(&mut *app.state::<State>().typed.borrow_mut());
        if typed.is_empty() {
            return Ok(());
        }
        TRACE.call(app, typed, |_, _| Ok(()))
    });
    setup.after(&ui::CLEAR, 0, |app, _| {
        app.state::<State>().typed.borrow_mut().clear(); // the command that cleared the screen is gone with it
        Ok(())
    });
    Ok(())
}

/// Whether input and output are a terminal.
pub fn on_terminal(app: &App) -> bool {
    app.stdin().is_tty() && app.stdout().is_tty()
}

/// Whether a session reads from a terminal.
pub fn in_session(app: &App) -> bool {
    app.state::<State>().session.get()
}

/// Whether a dialog can be opened now: in this phase never.
pub fn asking(app: &App) -> Result<bool> {
    ASKING.call(app, (), |_, ()| Ok(false))
}

/// Asks the user with a dialog: the chosen or typed text, `None` when the user left. In this phase
/// it fails.
pub async fn run(app: &App, dialog: Dialog) -> Result<Option<String>> {
    RUN.call(app, dialog, |_, _| {
        Box::pin(async { Err(Error::Runtime(NO_DIALOG.to_string())) })
    })
    .await
}

/// The next input of the session; `None` ends it.
pub async fn prompt(app: &App) -> Result<Option<String>> {
    PROMPT.call(app, (), |app, ()| Box::pin(next_input(app))).await
}

async fn next_input(app: &App) -> Result<Option<String>> {
    let line = loop {
        app.terminal().write(PROMPT_TEXT); // past `ui` and any recorder: the prompt is no output
        let Some(line) = ui::read_line(app).await? else {
            return Ok(None);
        };
        if !line.trim().is_empty() {
            break line;
        }
    };
    if !line.starts_with('/')
        && let Some(turn) = kernel::turn(app).filter(|turn| !turn.is_done())
    {
        turn.wait().await; // a message waits for the one being answered
    }
    app.state::<State>().history.borrow_mut().push(line.clone());
    let name = line
        .trim()
        .split(' ')
        .next()
        .unwrap_or_default()
        .trim_start_matches(['/', '-']);
    if !line.starts_with('/') || commands::find(app, name)?.is_none() {
        echo(app, &line)?;
    } else {
        *app.state::<State>().typed.borrow_mut() = line.clone(); // traced once it shows something
    }
    Ok(Some(line))
}

/// Leaves an input in the scrollback. In this phase the terminal shows it already: it only drops
/// the command waiting to be traced.
pub fn echo(app: &App, text: &str) -> Result<()> {
    ECHO.call(app, text.to_string(), |app, _| {
        app.state::<State>().typed.borrow_mut().clear();
        Ok(())
    })
}

/// Draws the input again. Nothing is drawn in this phase.
pub fn refresh(app: &App) -> Result<()> {
    REFRESH.call(app, (), |_, ()| Ok(()))
}

/// Writes an event of a chat again: an input (`in`) behind the prompt, anything else as it was.
pub fn replay(app: &App, kind: &str, text: &str) -> Result<()> {
    if kind == "in" {
        return ui::write(app, &format!("{PROMPT_TEXT}{text}"));
    }
    ui::write_with(
        app,
        ui::Write {
            text: text.to_string(),
            ..ui::Write::default()
        },
    )
}

/// The inputs of this chat.
pub fn history(app: &App) -> Vec<String> {
    app.state::<State>().history.borrow().clone()
}

pub fn set_history(app: &App, lines: Vec<String>) {
    *app.state::<State>().history.borrow_mut() = lines;
}
