pub mod chat;
pub mod island;
pub mod island_scenes;
mod needs;
pub mod parts;
pub mod question;
pub mod setup;
mod sheet;
mod side;
pub mod still;
mod sure;
mod talk;
pub mod unfit;
pub mod voice;
pub mod window;
mod window_scenes;

/// The room at both sides of a page that is so wide.
fn side_room(width: f32) -> f32 {
    (width * 0.04).clamp(16.0, 48.0)
}
