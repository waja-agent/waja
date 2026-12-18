//! The files an installation is made of, embedded in the program.

use std::path::PathBuf;

use waja_util::Result;
use waja_util::id::random_hex;

use crate::App;
use crate::paths::root;

/// Relative path (forward slashes) and content of every installed file.
pub const FILES: &[(&str, &str)] = &[
    ("config.json", include_str!("../../../assets/config.json")),
    ("prompts/system.md", include_str!("../../../assets/prompts/system.md")),
    ("prompts/context.md", include_str!("../../../assets/prompts/context.md")),
    ("prompts/cwd.md", include_str!("../../../assets/prompts/cwd.md")),
    ("prompts/date.md", include_str!("../../../assets/prompts/date.md")),
    ("prompts/skills.md", include_str!("../../../assets/prompts/skills.md")),
    ("prompts/tools.md", include_str!("../../../assets/prompts/tools.md")),
    (
        "prompts/terminal.md",
        include_str!("../../../assets/prompts/terminal.md"),
    ),
];

/// Makes the installation folder if it is missing and returns it. Nothing is written when it
/// exists. The files go to a hidden folder beside it first, so a reader never sees half of them.
pub fn materialize(app: &App) -> Result<PathBuf> {
    let target = root(app);
    if target.exists() {
        return Ok(target);
    }
    let parent = app.home().join("app");
    let temporary = parent.join(format!(".install-{}", random_hex(8)));
    let written = write_all(&temporary).and_then(|()| std::fs::rename(&temporary, &target));
    match written {
        Ok(()) => Ok(target),
        Err(_) if target.exists() => {
            let _ = std::fs::remove_dir_all(&temporary); // another process finished first
            Ok(target)
        }
        Err(error) => {
            let _ = std::fs::remove_dir_all(&temporary);
            Err(error.into())
        }
    }
}

fn write_all(folder: &std::path::Path) -> std::io::Result<()> {
    for (path, text) in FILES {
        let file = folder.join(path);
        if let Some(parent) = file.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(file, text)?;
    }
    Ok(())
}
