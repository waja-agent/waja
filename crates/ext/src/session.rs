//! Sessions, the part of this phase: the launch options, a command run with its output captured,
//! and one process per chat. A running session holds the lock `<home>/locks/<id>.lock` of its
//! chat, and tells the programs it starts its id in `WAJA_SESSION`. There is no socket: a `waja`
//! started from a session's shell is a process of its own.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::LazyLock;

use regex_lite::Regex;
use serde_json::{Value, json};
use waja_core::boot::CONFIGURE;
use waja_core::config::{self, Settings};
use waja_core::hooks::{AsyncPoint, Plugin, Setup};
use waja_core::{App, kernel, paths, ui};
use waja_util::fs::create_private_dir;
use waja_util::{Error, FileLock, Result};

use crate::{chat, input};

/// A message from outside: `{"command": line}` runs the command, and the answer is what it wrote
/// with its exit code.
pub const RECEIVE: AsyncPoint<Settings, Value> = AsyncPoint::new("extensions.session.receive");
/// How often, and how long apart, [`lock`] tries again for a chat that looks held: about 100 ms.
const CLAIM_TRIES: u32 = 10;
const CLAIM_PAUSE: std::time::Duration = std::time::Duration::from_millis(10);
/// What the lock file of a chat holds while the keeper has it.
const KEEPER: &str = "keeper";
/// Bytes one message may have.
pub const LIMIT: usize = 16 * 1024 * 1024;

pub const PLUGIN: Plugin = Plugin { id: "session", setup };

/// The SGR codes of a color, which nobody shows where output is captured.
static COLOR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\x1b\[[0-9;]*m").expect("the color pattern is valid"));

tokio::task_local! {
    /// The output of a command from outside, while it runs.
    static CAPTURED: Rc<RefCell<String>>;
}

/// Who holds a chat that is open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Holder {
    Terminal,
    /// The waja that owns the chats of the app, see `waja keeper`.
    Keeper,
}

#[derive(Default)]
struct State {
    /// The chat this app holds, with its lock.
    held: RefCell<Option<(String, FileLock)>>,
    /// Whether the session is served: its id is in the environment.
    served: Cell<bool>,
}

fn setup(setup: &mut Setup) -> Result<()> {
    setup.before(&CONFIGURE, 0, |app, call| {
        call.args = launch(app, &call.args)?;
        Ok(())
    });
    setup.before(&ui::WRITE, -1000, |_, call| {
        // ahead of all that reacts to output on the screen
        let write = &call.args;
        let captured = CAPTURED.try_with(|output| {
            let text = COLOR.replace_all(&ui::unmarked(&write.text), "").into_owned();
            let mut output = output.borrow_mut();
            output.push_str(&text);
            output.push_str(&write.end);
        });
        if captured.is_ok() {
            call.result = Some(());
        }
        Ok(())
    });
    setup.before(&chat::LOAD, 0, |app, call| {
        // only a chat that exists: for any other `load` gives its own error, and no lock is made
        let id = call.args.id.as_str();
        if chat::is_id(id)
            && chat::open_id(app).as_deref() != Some(id)
            && chat::folder(app, id)?.join("meta.json").is_file()
        {
            claim(app, id, call.args.check)?;
        }
        Ok(())
    });
    setup.after(&kernel::START, 0, |app, _| serve(app));
    // behind all others: whoever opens the chat next finds nothing of it still running, as its shells
    setup.after(&chat::END, 1000, |app, _| {
        leave(app);
        Ok(())
    });
    setup.after(&chat::OLD, 0, |app, call| {
        // a chat that is open in a running session is not old, however long nothing was written to it
        if let Some(found) = call.result.take() {
            let mut kept = Vec::new();
            for id in found {
                if !held(app, &id)? {
                    kept.push(id);
                }
            }
            call.result = Some(kept);
        }
        Ok(())
    });
    Ok(())
}

/// Reads the launch options in front of the first command word and returns the command.
fn launch(app: &App, argv: &[String]) -> Result<Vec<String>> {
    if argv.iter().any(|arg| arg.starts_with("--session=")) {
        return Err(Error::Runtime(
            "--session needs a running session to connect to, which this version does not have".into(),
        ));
    }
    let mut command: Vec<String> = Vec::new();
    let mut values = Settings::new();
    let mut isolated = false;
    for arg in argv {
        if !command.is_empty() {
            command.push(arg.clone());
        } else if arg == "--isolated" {
            isolated = true;
        } else if let Some(text) = arg.strip_prefix("--config=") {
            let given = config::parse(text, "--config")?;
            if given.contains_key("permissions") {
                let file = paths::global(app).join("config.json");
                return Err(Error::Runtime(format!(
                    "Permission rules cannot be given with --config. Write them in {}",
                    file.display()
                )));
            }
            config::merge(&mut values, given);
        } else if arg == "--config" || arg.starts_with("--isolated=") {
            return Err(Error::Runtime("Use --isolated or --config='{...}'".into()));
        } else {
            command.push(arg.clone());
        }
    }
    app.set_env("WAJA_SESSION", None); // a waja started in a session is a process of its own
    chat::launch(app, &command, isolated, values)?;
    Ok(command)
}

/// Whether the code that calls it runs inside [`receive`], whose output is captured.
pub fn captured() -> bool {
    CAPTURED.try_with(|_| ()).is_ok()
}

/// Whether what runs now was asked for in the session itself: in a terminal session, and not a
/// command from outside.
pub fn local(app: &App) -> bool {
    input::in_session(app) && !captured()
}

/// Runs the command of a message from outside and answers with what it wrote and its exit code,
/// `{"output": text, "code": 0 or 1}`. An exit is not answered: it is the error.
pub async fn receive(app: &App, message: Settings) -> Result<Value> {
    RECEIVE
        .call(app, message, |app, message| Box::pin(run_received(app, message)))
        .await
}

async fn run_received(app: &App, message: Settings) -> Result<Value> {
    let output = Rc::new(RefCell::new(String::new()));
    let line = message.get("command").and_then(Value::as_str).map(str::to_string);
    let done = CAPTURED
        .scope(output.clone(), async {
            match line {
                Some(line) => waja_core::commands::run(app, &line).await,
                None => Err(Error::Runtime("The message has no command".into())),
            }
        })
        .await;
    let code = match done {
        Ok(()) => 0,
        Err(Error::Exit(code)) => return Err(Error::Exit(code)),
        Err(error) => {
            output.borrow_mut().push_str(&format!("Error: {error}\n"));
            1
        }
    };
    let text = std::mem::take(&mut *output.borrow_mut());
    input::refresh(app)?; // the command may have changed what is shown around the input
    Ok(json!({"output": text, "code": code}))
}

fn lock_file(app: &App, id: &str) -> std::path::PathBuf {
    app.home().join("locks").join(format!("{id}.lock"))
}

fn holding(app: &App) -> Option<String> {
    app.state::<State>().held.borrow().as_ref().map(|(id, _)| id.clone())
}

/// Takes the chat `id` for this app, so no other process opens it. With `check` it only tries,
/// and keeps nothing. This app keeps one chat at a time, until [`chat::end`].
pub fn claim(app: &App, id: &str, check: bool) -> Result<()> {
    if holding(app).as_deref() == Some(id) {
        return Ok(());
    }
    let lock = lock(app, id)?;
    if !check {
        let old = app.state::<State>().held.replace(Some((id.to_string(), lock)));
        drop(old); // the old lock goes once the new one is held
    }
    Ok(())
}

/// The lock of the chat `id`: no other process opens the chat while it lives. It stands beside
/// the chat this app holds, which stays held, and is refused for that one too.
pub fn lock(app: &App, id: &str) -> Result<FileLock> {
    if !chat::is_id(id) {
        return Err(Error::Lookup(format!("No chat with the id '{id}'")));
    }
    let folder = app.home().join("locks");
    match create_private_dir(&folder) {
        Err(Error::Io(error)) if error.kind() == std::io::ErrorKind::AlreadyExists => {} // kept as it is
        made => made?,
    }
    // someone who only looks at the lock (`held`) lets go in a moment: try again before refusing
    let mut lock = FileLock::try_exclusive(&lock_file(app, id))?;
    for _ in 0..CLAIM_TRIES {
        if lock.is_some() {
            break;
        }
        std::thread::sleep(CLAIM_PAUSE);
        lock = FileLock::try_exclusive(&lock_file(app, id))?;
    }
    let lock = lock.ok_or_else(|| Error::Runtime(format!("The chat {id} is open in another session")))?;
    lock.say("")?; // a keeper that crashed left its word there
    Ok(lock)
}

/// Says to others, see [`holder`], that this app holds its chat for the keeper.
pub fn held_by_keeper(app: &App) -> Result<()> {
    match &*app.state::<State>().held.borrow() {
        Some((_, lock)) => lock.say(KEEPER),
        None => Err(Error::Runtime("No chat is open".into())),
    }
}

/// Who holds the chat `id`, this app included; `None` when nobody does.
pub fn holder(app: &App, id: &str) -> Result<Option<Holder>> {
    if !held(app, id)? {
        return Ok(None);
    }
    let word = std::fs::read(lock_file(app, id)).unwrap_or_default();
    Ok(Some(match word == KEEPER.as_bytes() {
        true => Holder::Keeper,
        false => Holder::Terminal,
    }))
}

/// Whether some process holds the chat `id`, this one included. It looks with a shared lock, which
/// another look joins; a process that opens the chat meanwhile waits for it in [`lock`].
pub fn held(app: &App, id: &str) -> Result<bool> {
    if holding(app).as_deref() == Some(id) {
        return Ok(true);
    }
    let file = lock_file(app, id);
    if !file.is_file() {
        return Ok(false); // nobody ever held it
    }
    Ok(FileLock::try_shared(&file)?.is_none())
}

/// Even a chat in memory has a session: it holds its id, and its programs learn it.
fn serve(app: &App) -> Result<()> {
    let state = app.state::<State>();
    if state.served.get() {
        return Ok(());
    }
    let id = chat::open_id(app).unwrap_or_else(chat::identifier);
    if holding(app).is_none() {
        claim(app, &id, false)?;
    }
    state.served.set(true);
    app.set_env("WAJA_SESSION", Some(&id));
    app.set_env("WAJA", Some(&paths::command(app))); // how a shell reaches waja, also off its PATH
    Ok(())
}

fn leave(app: &App) {
    let state = app.state::<State>();
    if let Some((_, lock)) = state.held.take() {
        let _ = lock.say(""); // who takes it next says it again anyway
    }
    state.served.set(false);
    app.set_env("WAJA_SESSION", None);
}
