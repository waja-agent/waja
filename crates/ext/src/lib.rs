//! The bundled extensions of Waja, one module per file of a0lite's `extensions/`.

pub mod agent;
pub mod background;
pub mod chat;
pub mod commands;
pub mod header;
pub mod input;
pub mod llm;
pub mod model;
pub mod progress;
pub mod session;
pub mod statusline;
pub mod steer;
pub mod terminal;
pub mod tools;
pub mod tooltext;

use waja_core::hooks::Plugin;

/// The modules in registration order.
pub static MODULES: &[Plugin] = &[
    header::PLUGIN,
    input::PLUGIN,
    commands::PLUGIN,
    chat::PLUGIN,
    tooltext::PLUGIN,
    llm::PLUGIN,
    session::PLUGIN,
    tools::PLUGIN,
    agent::PLUGIN,
    progress::PLUGIN,
    terminal::PLUGIN,
    statusline::PLUGIN,
    background::PLUGIN,
    model::PLUGIN,
    steer::PLUGIN,
];
