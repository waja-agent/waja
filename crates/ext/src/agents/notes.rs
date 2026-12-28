//! The memory of an agent: `<home>/agents/<id>/memory.json`, a [`Notebook`].

use std::rc::Rc;

use waja_core::App;
use waja_core::config::Settings;
use waja_protocol::AgentNote;
use waja_util::{Error, Result};

use super::files::{self, Agent};
use crate::chat;
use crate::notebook::Notebook;
pub use crate::notebook::Read;
use crate::tools::ToolResult;

/// That of an agent that is there.
fn book<'a>(app: &'a App, id: &'a str) -> Result<Notebook<'a>> {
    Ok(Notebook::of_agent(app, files::memory_file(app, id)?, id))
}

/// As a prompt holds it: only what the user kept.
pub(crate) fn section(app: &App, id: &str) -> Result<Option<String>> {
    book(app, id)?.section()
}

/// The notes that wait first, each part by its keys.
pub fn all(app: &App, id: &str) -> Result<Vec<AgentNote>> {
    book(app, id)?.all()
}

/// A note of the agent itself, which waits for the user.
pub fn propose(app: &App, id: &str, key: &str, value: &str) -> Result<()> {
    book(app, id)?.propose(key, value)
}

/// See [`Notebook::write`].
pub fn write(app: &App, id: &str, key: Option<&str>, value: &str) -> Result<()> {
    book(app, id)?.write(key, value)
}

/// See [`Notebook::keep`].
pub fn keep(app: &App, id: &str, key: &str, read: Option<&Read>) -> Result<()> {
    book(app, id)?.keep(key, read)
}

/// See [`Notebook::forget`].
pub fn forget(app: &App, id: &str, key: &str, kept: bool, read: Option<&Read>) -> Result<()> {
    book(app, id)?.forget(key, kept, read)
}

/// The agent whose memory the model of this chat may write. A worker, which others called, only
/// reads its own.
pub(crate) fn writer(app: &App) -> Result<Option<Rc<Agent>>> {
    if chat::meta(app).contains_key("parent_chat") || !super::within(app)?.is_empty() {
        return Ok(None);
    }
    Ok(super::current(app)?.filter(|agent| agent.settings.memory))
}

/// The tool `memory` with the scope `agent`.
pub(crate) fn run(app: &App, action: &str, args: &Settings) -> Result<ToolResult> {
    let Some(agent) = writer(app)? else {
        return Err(Error::Runtime("This chat has no memory of an agent to write".into()));
    };
    book(app, &agent.id)?.run(action, args)
}
