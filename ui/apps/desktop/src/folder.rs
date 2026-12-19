//! The folder in which Waja works for the user.

use std::fs;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use waja_app::words;

/// Makes a folder that the user has confirmed, with those above it. One that is there already is fine, if
/// Waja can work in it: that is tried with a file that goes again at once.
pub fn make(path: &str) -> Result<(), String> {
    fs::create_dir_all(path).map_err(|error| format!("{}: {error}", words::FOLDER_NOT_MADE))?;
    tried(Path::new(path)).map_err(|error| format!("{}: {error}", words::FOLDER_NOT_WRITTEN))
}

fn tried(folder: &Path) -> std::io::Result<()> {
    fs::read_dir(folder)?;
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    let file = folder.join(format!(".waja-try-{}-{}", std::process::id(), now.as_nanos()));
    fs::File::create_new(&file)?; // never one that is there
    fs::remove_file(&file)
}
