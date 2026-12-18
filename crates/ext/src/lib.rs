//! The bundled extensions of Waja, one module per file of a0lite's `extensions/`.

pub mod llm;
pub mod tools;
pub mod tooltext;

use waja_core::hooks::Plugin;

/// The modules in registration order.
pub static MODULES: &[Plugin] = &[tooltext::PLUGIN, llm::PLUGIN, tools::PLUGIN];
