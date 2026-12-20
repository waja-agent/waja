//! A bounded, read-only inventory of the startup data volume. Only fixed category
//! names and statistics leave the walker. Never open a regular file, follow a
//! link, execute a shell, or scan into another filesystem.
use crate::{Cancel, Error, Result};
use rustix::fs::{self, AtFlags, Dev, Dir, FileType, Mode, OFlags};
use std::collections::{BTreeMap, HashSet};
use std::path::Path;
use std::time::{Duration, Instant};

#[derive(Default)]
pub struct Usage {
    pub capacity: u64,
    pub available: u64,
    pub categories: BTreeMap<&'static str, u64>,
    pub inaccessible: usize,
    pub limited: bool,
}

const FLAGS: OFlags = OFlags::RDONLY
    .union(OFlags::DIRECTORY)
    .union(OFlags::NOFOLLOW)
    .union(OFlags::CLOEXEC);
const OTHER: &str = "Other files";

/// The writable startup volume on macOS shares its free space with the
/// read-only system volume. Do not sum the two or walk their firmlinks twice.
pub fn usage(cancel: &Cancel) -> Result<Usage> {
    let data = Path::new("/System/Volumes/Data");
    let root = if cfg!(target_os = "macos") && data.is_dir() {
        data
    } else {
        Path::new("/")
    };
    scan(root, cancel, 12_000_000)
}

fn scan(root: &Path, cancel: &Cancel, remaining: usize) -> Result<Usage> {
    let directory = Dir::new(fs::open(root, FLAGS, Mode::empty())?)?;
    let stats = directory.statvfs()?;
    let unit = if stats.f_frsize == 0 {
        stats.f_bsize
    } else {
        stats.f_frsize
    };
    let mut walk = Walk {
        volume: directory.stat()?.st_dev,
        cancel,
        deadline: Instant::now() + Duration::from_secs(240),
        remaining,
        links: HashSet::new(),
        usage: Usage {
            capacity: stats.f_blocks.saturating_mul(unit),
            available: stats.f_bavail.saturating_mul(unit),
            ..Usage::default()
        },
    };
    walk.visit(directory, OTHER, 0)?;
    Ok(walk.usage)
}

struct Walk<'a> {
    volume: Dev,
    cancel: &'a Cancel,
    deadline: Instant,
    remaining: usize,
    links: HashSet<u64>,
    usage: Usage,
}

impl Walk<'_> {
    fn visit(&mut self, mut dir: Dir, group: &'static str, depth: usize) -> Result<()> {
        loop {
            if self.cancel.is_cancelled() {
                return Err(Error::Interrupted { partial: None });
            }
            if self.remaining == 0 || Instant::now() >= self.deadline {
                self.usage.limited = true;
                self.remaining = 0;
                break;
            }
            let Some(entry) = dir.next() else { break };
            let Ok(entry) = entry else {
                self.usage.inaccessible += 1;
                break;
            };
            let name = entry.file_name();
            if matches!(name.to_bytes(), b"." | b"..") {
                continue;
            }
            self.remaining -= 1;
            let fd = dir.fd()?;
            let Ok(stat) = fs::statat(fd, name, AtFlags::SYMLINK_NOFOLLOW) else {
                self.usage.inaccessible += 1;
                continue;
            };
            if stat.st_dev != self.volume {
                continue;
            }
            match FileType::from_raw_mode(stat.st_mode) {
                FileType::Directory if depth < 96 => {
                    // Recheck the newly opened descriptor in case the name was replaced.
                    let child = fs::openat(fd, name, FLAGS, Mode::empty()).and_then(Dir::new);
                    match child {
                        Ok(child)
                            if child
                                .stat()
                                .is_ok_and(|s| s.st_dev == self.volume && s.st_ino == stat.st_ino) =>
                        {
                            self.visit(child, category(group, name.to_bytes()), depth + 1)?;
                        }
                        _ => self.usage.inaccessible += 1,
                    }
                }
                FileType::Directory => self.usage.limited = true,
                FileType::RegularFile => {
                    if stat.st_nlink > 1 && !self.links.insert(stat.st_ino) {
                        continue;
                    }
                    let size = (stat.st_blocks.max(0) as u64).saturating_mul(512);
                    let total = self.usage.categories.entry(group).or_default();
                    *total = total.saturating_add(size);
                }
                _ => {}
            }
        }
        Ok(())
    }
}

// Keep each file in a single category. Names are hints, not proof of disposability.
fn category(parent: &'static str, name: &[u8]) -> &'static str {
    match parent {
        OTHER | "Developer data" | "Downloads" | "Library" => match name {
            b"node_modules" => "node_modules",
            b"target" | b".next" | b"DerivedData" | b".build" => "Build directories",
            b".Trash" | b"Trash" => "Trash",
            b"Caches" | b".cache" | b".npm" | b"__pycache__" => "Caches",
            b"Logs" => "Logs",
            b"CoreSimulator" => "Simulator data",
            b"Downloads" => "Downloads",
            b"Applications" => "Applications",
            b"Library" => "Library",
            b"Developer" => "Developer data",
            _ => parent,
        },
        _ => parent,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::TempDir;
    use std::os::unix::fs::{MetadataExt, symlink};

    #[test]
    fn no_contents_names_or_link_targets_and_no_duplicate_blocks() {
        let t = TempDir::new("waja-usage").unwrap();
        let root = t.path().join("root");
        let cache = root.join(".cache");
        std::fs::create_dir_all(&cache).unwrap();
        let file = cache.join("private-file");
        std::fs::write(&file, vec![35; 32768]).unwrap();
        std::fs::hard_link(&file, cache.join("alias")).unwrap();
        std::fs::write(t.path().join("external"), vec![42; 8192]).unwrap();
        symlink(t.path(), root.join("loop")).unwrap();
        symlink(t.path().join("external"), root.join("out")).unwrap();
        let result = scan(&root, &Cancel::new(), 100).unwrap();
        let size = std::fs::metadata(&file).unwrap().blocks() * 512;
        assert_eq!(result.categories, BTreeMap::from([("Caches", size)]));
        assert!(!result.limited && result.inaccessible == 0 && result.capacity > 0);
        assert!(scan(&root, &Cancel::new(), 1).unwrap().limited);
        let stop = Cancel::new();
        stop.cancel();
        assert!(matches!(scan(&root, &stop, 100), Err(Error::Interrupted { .. })));
    }
}
