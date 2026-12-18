//! The built-in plugins of Waja: each can be turned off in the config.

pub mod anthropic;
pub mod pipe;

use waja_core::hooks::Plugin;

/// The plugins in registration order.
pub static PLUGINS: &[Plugin] = &[anthropic::PLUGIN, pipe::PLUGIN];
