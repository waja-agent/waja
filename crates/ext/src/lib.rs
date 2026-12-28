//! The bundled extensions of Waja, one module per file of a0lite's `extensions/`.

pub mod agent;
pub mod agents;
pub mod apps;
pub mod background;
pub mod chat;
pub mod commands;
pub mod context;
pub mod cwd;
pub mod gate;
pub mod ground;
pub mod header;
pub mod input;
pub mod library;
pub mod llm;
pub mod model;
pub mod notebook;
pub mod progress;
pub mod schedule;
mod secrets;
pub mod session;
pub mod signin;
pub mod skills;
pub mod statusline;
pub mod steer;
pub mod terminal;
pub mod today;
pub mod tools;
pub mod tooltext;
pub mod trust;

use waja_core::hooks::Plugin;

/// The modules in registration order.
pub static MODULES: &[Plugin] = &[
    context::PLUGIN,
    agents::PLUGIN,
    skills::PLUGIN,
    header::PLUGIN,
    input::PLUGIN,
    commands::PLUGIN,
    chat::PLUGIN,
    tooltext::PLUGIN,
    llm::PLUGIN,
    session::PLUGIN,
    tools::PLUGIN,
    gate::PLUGIN,
    agent::PLUGIN,
    progress::PLUGIN,
    terminal::PLUGIN,
    statusline::PLUGIN,
    background::PLUGIN,
    schedule::PLUGIN,
    cwd::PLUGIN,
    model::PLUGIN,
    steer::PLUGIN,
    today::PLUGIN,
    trust::PLUGIN,
];
