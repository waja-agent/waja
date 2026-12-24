//! The screens of Waja, for the desktop app and the web page. This crate draws; it never touches
//! the system: files, processes, threads, time and the environment belong to the programs that
//! host it.

pub mod address;
pub mod card;
pub mod chat;
pub mod demo;
mod event;
mod floor;
pub mod island;
mod items;
pub mod language;
pub mod link;
pub mod look;
pub mod nested;
mod past;
pub mod port;
mod program;
pub mod shell;
mod swarm;
pub mod views;
pub mod words;

pub use views::window::{SCENES, Screen};
