//! The built-in plugins of Waja: each can be turned off in the config.

pub mod anthropic;
pub mod app;
mod browser;
pub mod chatgpt;
pub mod claude;
pub mod front;
pub mod gemini;
pub mod keeper;
pub mod pipe;
mod questions;
mod quota;
pub mod rooms;
mod swarm;
mod turns;

use waja_core::hooks::Plugin;

/// The plugins in registration order.
pub static PLUGINS: &[Plugin] = &[
    anthropic::PLUGIN,
    gemini::PLUGIN,
    chatgpt::PLUGIN,
    pipe::PLUGIN,
    front::PLUGIN,
    app::PLUGIN,
    keeper::PLUGIN,
    claude::PLUGIN,
];
