pub mod agents;
mod art;
mod background;
pub mod chat;
mod choice;
mod composer;
mod context;
mod copied;
mod crew;
mod dashboard;
mod dock;
mod follow_up;
mod image_preview;
pub mod island;
pub mod island_scenes;
mod market;
mod needs;
mod panel;
pub mod parts;
mod permissions;
mod picker;
pub mod question;
mod room;
mod schedule;
pub mod setup;
mod sheet;
mod side;
pub mod still;
mod studio;
mod sure;
mod talk;
mod title;
pub mod unfit;
pub mod updates;
pub mod voice;
pub mod window;
mod window_scenes;

/// The room at both sides of a page that is so wide.
fn side_room(width: f32) -> f32 {
    (width * 0.04).clamp(16.0, 48.0)
}
