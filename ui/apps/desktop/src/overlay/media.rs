// Only explicit composer paths may be outside the project. Recheck at click
// time and never pass model text to a shell or execute a generated file.
use std::path::{Path, PathBuf};

pub(super) fn file(raw: &str, root: Option<&str>, picture: bool) -> Option<PathBuf> {
    let mut path = PathBuf::from(raw);
    if let Some(root) = root {
        let root = Path::new(root);
        if !root.is_absolute() || path.components().any(|c| matches!(c, std::path::Component::ParentDir)) {
            return None;
        }
        let root = root.canonicalize().ok()?;
        path = root.join(path);
        if !path.starts_with(&root) || !path.canonicalize().ok()?.starts_with(root) {
            return None;
        }
    }
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    if !matches!(ext.as_str(), "jpg" | "jpeg" | "png" | "webp" | "gif")
        && (picture || !matches!(ext.as_str(), "pdf" | "pptx" | "xlsx" | "docx" | "csv" | "txt" | "md"))
    {
        return None;
    }
    let meta = path.symlink_metadata().ok()?;
    (path.is_absolute() && meta.is_file() && (!picture || meta.len() <= 24 * 1024 * 1024)).then_some(path)
}
pub(super) fn preview(path: PathBuf) {
    std::thread::spawn(move || {
        #[cfg(target_os = "macos")]
        let _ = std::process::Command::new("/usr/bin/qlmanage")
            .arg("-p")
            .arg(path)
            .output();
        #[cfg(not(target_os = "macos"))]
        let _ = std::process::Command::new("xdg-open").arg(path).output();
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn generated_media_stays_in_the_project() {
        let home = std::env::temp_dir().join(format!("waja-media-{}", std::process::id()));
        let project = home.join("project");
        std::fs::create_dir_all(&project).unwrap();
        let root = project.to_str();
        let other = home.join("other.png");
        for p in [
            &other,
            &project.join("photo.JPG"),
            &project.join("report.pdf"),
            &project.join("other.command"),
        ] {
            std::fs::write(p, b"test").unwrap();
        }
        std::os::unix::fs::symlink(&other, project.join("link.png")).unwrap();
        assert!(file("photo.JPG", root, true).is_some());
        assert!(file("report.pdf", root, false).is_some());
        assert!(file("report.pdf", root, true).is_none());
        assert!(file("link.png", root, true).is_none());
        assert!(file("other.command", root, false).is_none());
        assert!(file("../other.png", root, true).is_none());
        assert!(file(other.to_str().unwrap(), root, true).is_none());
        assert!(file(other.to_str().unwrap(), None, true).is_some());
        std::fs::remove_dir_all(home).unwrap();
    }
}
