//! The kernel: the program state, the typed hook system every module and plugin builds on, and
//! the core modules: input and output, commands, plugins, turns and boot.

pub mod app;
pub mod assets;
pub mod boot;
pub mod commands;
pub mod config;
pub mod hooks;
pub mod kernel;
pub mod paths;
pub mod plugins;
pub mod swarm;
pub mod testing;
pub mod ui;

pub use app::{App, Boot, Sink, Source};
pub use hooks::{AsyncHook, AsyncNext, AsyncPoint, AsyncWrap, Call, Extras, Next, Plugin, Point, Setup, Target};
