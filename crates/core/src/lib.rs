//! The kernel: the program state and the typed hook system every module and plugin builds on.

pub mod app;
pub mod assets;
pub mod config;
pub mod hooks;
pub mod paths;
pub mod testing;

pub use app::{App, Boot, Sink, Source};
pub use hooks::{AsyncHook, AsyncNext, AsyncPoint, AsyncWrap, Call, Extras, Next, Plugin, Point, Setup, Target};
