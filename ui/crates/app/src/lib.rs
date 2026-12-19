//! The screens of Waja, for the desktop app and the web page. This crate draws; it never touches
//! the system: files, processes, threads, time and the environment belong to the programs that
//! host it.

pub mod chat;
pub mod demo;
mod event;
pub mod island;
mod items;
mod past;
pub mod port;
mod program;
pub mod shell;
pub mod views;
pub mod words;

/// What the screens know. Empty until a screen needs something.
#[derive(Default)]
pub struct State;
