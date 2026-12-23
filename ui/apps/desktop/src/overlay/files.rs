//! The files of a project by their names, for the links in an answer, and the text of one to show it.
//! A project is looked through on a thread of its own, and only so far.

use std::collections::{HashMap, VecDeque};
use std::fs;
use std::io::Read;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use waja_app::views::window::Unread;

/// How many names are looked at in one project. What is near the top comes first.
const MOST: usize = 50_000;
/// How many files of the same name are told.
const MOST_SAME: usize = 20;
/// How many projects are remembered.
const PROJECTS: usize = 8;
/// How long an answer holds. The files come and go while the model works.
const FRESH: Duration = Duration::from_secs(60);
/// The longest file that is shown.
const LONGEST: u64 = 512 * 1024;

/// The files with a name, each as it is seen from the project.
type Names = HashMap<String, Vec<String>>;

struct Known {
    names: Arc<Names>,
    at: Instant,
    looks: bool,
}

#[derive(Clone, Default)]
pub(super) struct Index(Arc<Mutex<HashMap<String, Known>>>);

impl Index {
    /// The whole paths of the files in `root` that `name` may stand for: a name, or the end of a path.
    /// What is not known yet is looked for, and `news` is called once something else is known.
    pub(super) fn named(&self, root: &str, name: &str, news: impl FnOnce() + Send + 'static) -> Vec<String> {
        let mut all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let known = all.get(root);
        let names = known.map(|known| Arc::clone(&known.names)).unwrap_or_default();
        if known.is_none_or(|known| !known.looks && known.at.elapsed() > FRESH) {
            if known.is_none() && all.len() >= PROJECTS {
                let oldest = all
                    .iter()
                    .min_by_key(|(_, known)| known.at)
                    .map(|(root, _)| root.clone());
                oldest.and_then(|root| all.remove(&root));
            }
            let looks = Known {
                names: Arc::clone(&names),
                at: Instant::now(),
                looks: true,
            };
            all.insert(root.into(), looks);
            let (index, root) = (self.clone(), root.to_owned());
            // Without a thread nothing is found, and nothing is lost but the links.
            let _ = std::thread::Builder::new().spawn(move || {
                let names = Arc::new(look(Path::new(&root)));
                let mut all = index.0.lock().unwrap_or_else(PoisonError::into_inner);
                let known = Known {
                    names: Arc::clone(&names),
                    at: Instant::now(),
                    looks: false,
                };
                let before = all.insert(root, known);
                drop(all);
                if before.is_none_or(|before| before.names != names) {
                    news();
                }
            });
        }
        drop(all);
        let name = name.trim_start_matches("./");
        let last = name.rsplit('/').next().unwrap_or(name);
        let end = format!("/{name}");
        let same = names.get(last).into_iter().flatten();
        same.filter(|path| *path == name || path.ends_with(&end))
            .take(MOST_SAME)
            .map(|path| format!("{}/{path}", root.trim_end_matches('/')))
            .collect()
    }
}

/// No link is followed, and hidden folders and those that programs fill are left out.
fn look(root: &Path) -> Names {
    let mut names = Names::new();
    let mut folders = VecDeque::from([(root.to_owned(), String::new())]);
    let mut seen = 0;
    while let Some((folder, within)) = folders.pop_front() {
        for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
            seen += 1;
            if seen > MOST {
                return names;
            }
            let (Ok(kind), Ok(name)) = (entry.file_type(), entry.file_name().into_string()) else {
                continue;
            };
            let path = format!("{within}{name}");
            if kind.is_file() {
                names.entry(name).or_default().push(path);
            } else if kind.is_dir() && !name.starts_with('.') && !matches!(name.as_str(), "node_modules" | "target") {
                folders.push_back((entry.path(), format!("{path}/")));
            }
        }
    }
    names
}

/// The text of a file, if it is one and not too long to be shown.
pub(super) fn text(path: &Path) -> Result<String, Unread> {
    // looked at first, as to open a pipe would wait for its other end
    let about = fs::metadata(path).map_err(|_| Unread::Gone)?;
    if !about.is_file() {
        return Err(Unread::NotText);
    }
    let mut bytes = vec![];
    let file = fs::File::open(path).map_err(|_| Unread::Gone)?;
    let read = file.take(LONGEST + 1).read_to_end(&mut bytes);
    read.map_err(|_| Unread::Gone)?;
    if bytes.contains(&0) {
        return Err(Unread::NotText);
    }
    if bytes.len() as u64 > LONGEST {
        return Err(Unread::TooLong);
    }
    String::from_utf8(bytes).map_err(|_| Unread::NotText)
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use super::*;

    fn folder(name: &str) -> std::path::PathBuf {
        let folder = std::env::temp_dir().join(format!("waja-files-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        folder.canonicalize().unwrap()
    }

    #[test]
    fn a_name_is_found_in_the_project_once_somebody_has_looked() {
        let root = folder("names");
        for path in [
            "src/chat.rs",
            "src/views/talk.rs",
            "tests/talk.rs",
            "target/built.rs",
            "node_modules/x/index.js",
            ".git/config.rs",
        ] {
            let path = root.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, "x").unwrap();
        }
        std::os::unix::fs::symlink(root.join("src"), root.join("again")).unwrap();
        let at = root.to_str().unwrap();
        let whole = |path: &str| format!("{at}/{path}");
        let index = Index::default();
        let (told, news) = mpsc::channel();
        assert!(index.named(at, "chat.rs", move || told.send(()).unwrap()).is_empty());
        news.recv_timeout(Duration::from_secs(10)).unwrap();
        let named = |name: &str| index.named(at, name, || panic!("nobody looks again so soon"));
        assert_eq!(named("chat.rs"), [whole("src/chat.rs")]);
        assert_eq!(named("./src/chat.rs"), [whole("src/chat.rs")]);
        assert_eq!(named("views/talk.rs"), [whole("src/views/talk.rs")]);
        assert!(named("iews/talk.rs").is_empty(), "a name counts whole");
        let mut both = named("talk.rs");
        both.sort();
        assert_eq!(both, [whole("src/views/talk.rs"), whole("tests/talk.rs")]);
        for none in ["built.rs", "index.js", "config.rs", "gone.rs", ""] {
            assert!(named(none).is_empty(), "{none}");
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn only_a_text_that_is_not_too_long_is_read() {
        let root = folder("text");
        let put = |name: &str, bytes: &[u8]| {
            fs::write(root.join(name), bytes).unwrap();
            text(&root.join(name))
        };
        assert_eq!(put("a", "ไทย\n".as_bytes()).as_deref(), Ok("ไทย\n"));
        assert_eq!(put("empty", b"").as_deref(), Ok(""));
        assert_eq!(put("program", b"\x7fELF\0"), Err(Unread::NotText));
        assert_eq!(put("latin", b"caf\xe9"), Err(Unread::NotText));
        assert_eq!(put("long", &vec![b'a'; LONGEST as usize + 1]), Err(Unread::TooLong));
        assert_eq!(text(&root), Err(Unread::NotText));
        assert_eq!(text(&root.join("gone")), Err(Unread::Gone));
        fs::remove_dir_all(root).unwrap();
    }
}
