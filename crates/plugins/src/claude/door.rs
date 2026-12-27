//! The way from Claude Code to the gate. Claude Code starts `waja --claude-gate <folder>` and asks it before every
//! tool. That process decides nothing: it passes the question on over a socket to the worker that started Claude
//! Code. Without a clear yes from there the answer is no.

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use serde_json::{Value, json};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
use tokio::task::{AbortHandle, spawn_local};
use waja_core::config::Settings;
use waja_core::{App, ui};
use waja_ext::tools::ipc;
use waja_util::fs::create_private_dir;
use waja_util::id::random_hex;
use waja_util::text::whole;
use waja_util::{Error, Result};

/// The argument that makes `waja` this server.
pub const ARGUMENT: &str = "--claude-gate";
/// The one tool of the server.
pub const TOOL: &str = "approve";
const SOCKET: &str = "gate";
/// How long whoever knocks has to say what it wants.
const SOON: Duration = Duration::from_secs(5);
const SILENT: &str = "Waja did not allow this: its gate cannot be reached";
const BROKEN: &str =
    "Waja cannot read this call: half a character is in it, such as one part of an emoji. Write it whole. Nothing ran.";

// ---- the side of the worker ----

/// The socket that is asked, in a folder for the user alone. Both are gone once it is dropped, and every
/// question that is still open is answered with a no.
pub struct Door {
    folder: PathBuf,
    asked: UnboundedReceiver<Asked>,
    listens: AbortHandle,
}

/// One question of Claude Code. When it is dropped the answer is no.
pub struct Asked {
    /// The id of the call, as the stream of Claude Code has it.
    pub id: String,
    pub tool: String,
    pub input: Settings,
    from: UnixStream,
}

impl Door {
    /// Must be called inside a `LocalSet`.
    pub fn open() -> Result<Door> {
        // not in the home: the path of a socket may have about a hundred bytes only
        let folder = Path::new("/tmp").join(format!("waja-claude-{}", random_hex(16)));
        create_private_dir(&folder)?;
        let listener = UnixListener::bind(folder.join(SOCKET)).inspect_err(|_| _ = std::fs::remove_dir_all(&folder))?;
        let (tell, asked) = unbounded_channel();
        let listens = spawn_local(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let tell = tell.clone();
                spawn_local(async move {
                    if let Ok(Ok(asked)) = tokio::time::timeout(SOON, hear(stream)).await {
                        let _ = tell.send(asked);
                    }
                });
            }
        });
        Ok(Door {
            folder,
            asked,
            listens: listens.abort_handle(),
        })
    }

    pub fn folder(&self) -> &Path {
        &self.folder
    }

    /// The next question. Nothing is lost when the caller stops waiting.
    pub async fn next(&mut self) -> Asked {
        match self.asked.recv().await {
            Some(asked) => asked,
            None => std::future::pending().await, // nobody can knock any more
        }
    }
}

impl Drop for Door {
    fn drop(&mut self) {
        self.listens.abort();
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

async fn hear(mut stream: UnixStream) -> Result<Asked> {
    ipc::peer(&stream)?;
    let question: Value = ipc::receive(&mut stream).await?;
    let text = |name: &str| question[name].as_str().map(str::to_owned);
    match (text("tool"), &question["input"]) {
        (Some(tool), Value::Object(input)) => Ok(Asked {
            id: text("id").unwrap_or_default(),
            tool,
            input: input.clone(),
            from: stream,
        }),
        _ => Err(Error::Runtime("Not a question".into())),
    }
}

impl Asked {
    /// `None` allows just what was asked; else it is not allowed, and this is why, for the model.
    pub async fn answer(mut self, refused: Option<&str>) {
        let answer = match refused {
            None => json!({"allow": true}),
            Some(why) => json!({"allow": false, "why": why}),
        };
        let _ = ipc::send_frame(&mut self.from, &answer).await; // it may not wait any more
    }
}

// ---- the side of Claude Code ----

/// Serves the tool over the input and the output of this process, until the input ends.
pub async fn serve(app: &App, folder: &Path) -> Result<()> {
    ipc::check(folder)?;
    let socket: Rc<Path> = folder.join(SOCKET).into();
    while let Some(line) = ui::read_line(app).await? {
        let read = serde_json::from_str::<Value>(&line);
        let is_broken = read.is_err();
        let Ok(message) = read.or_else(|_| serde_json::from_str(&whole(&line))) else {
            continue;
        };
        let Some(id) = message.get("id").filter(|id| !id.is_null()).cloned() else {
            continue; // it is told something and does not answer
        };
        let params = &message["params"];
        let result = match message["method"].as_str() {
            Some("initialize") => json!({
                "protocolVersion": params["protocolVersion"],
                "capabilities": {"tools": {}},
                "serverInfo": {"name": "waja", "version": app.version()},
            }),
            Some("ping") => json!({}),
            Some("tools/list") => json!({"tools": [{
                "name": TOOL,
                "description": "Asks Waja whether a tool may run",
                "inputSchema": {"type": "object"},
            }]}),
            Some("tools/call") if params["name"] == TOOL && is_broken => {
                let verdict = json!({"behavior": "deny", "message": BROKEN});
                json!({"content": [{"type": "text", "text": verdict.to_string()}]})
            }
            Some("tools/call") if params["name"] == TOOL => {
                let (app, socket) = (app.rc(), socket.clone());
                let asks = params["arguments"].clone();
                // the user may take their time, and there may be more to ask meanwhile
                spawn_local(async move {
                    let verdict = verdict(&socket, &asks).await;
                    let result = json!({"content": [{"type": "text", "text": verdict.to_string()}]});
                    let _ = say(&app, &json!({"jsonrpc": "2.0", "id": id, "result": result}));
                });
                continue;
            }
            Some(_) => {
                let error = json!({"code": -32601, "message": "Method not found"});
                say(app, &json!({"jsonrpc": "2.0", "id": id, "error": error}))?;
                continue;
            }
            None => continue,
        };
        say(app, &json!({"jsonrpc": "2.0", "id": id, "result": result}))?;
    }
    Ok(())
}

fn say(app: &App, message: &Value) -> Result<()> {
    ui::write(app, &message.to_string())
}

/// What Claude Code gets. What it may do is what it has asked for, never what comes back over the socket.
async fn verdict(socket: &Path, asks: &Value) -> Value {
    let answer = ask(socket, asks).await.unwrap_or_default();
    if answer["allow"] == true {
        return json!({"behavior": "allow", "updatedInput": asks["input"]});
    }
    let why = answer["why"].as_str().unwrap_or(SILENT);
    json!({"behavior": "deny", "message": why})
}

async fn ask(socket: &Path, asks: &Value) -> Result<Value> {
    let mut stream = UnixStream::connect(socket).await?;
    ipc::peer(&stream)?;
    let question = json!({"id": asks["tool_use_id"], "tool": asks["tool_name"], "input": asks["input"]});
    ipc::send_frame(&mut stream, &question).await?;
    ipc::receive(&mut stream).await
}
