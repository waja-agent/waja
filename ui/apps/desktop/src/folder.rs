//! The folder in which Waja works for the user.

use waja_app::words;

/// Makes a folder that the user has confirmed, with those above it. One that is there already is fine.
pub fn make(path: &str) -> Result<(), String> {
    std::fs::create_dir_all(path).map_err(|error| format!("{}: {error}", words::FOLDER_NOT_MADE))
}
