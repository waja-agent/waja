//! The paths of rules, written as in a `.gitignore`: `//x` from the root of the disk, `~/x` from the home of the
//! user, `/x` from where the rule stands and `x` from the folder of work.

use std::path::{Component, Path, PathBuf};

use regex_lite::Regex;

use super::super::shell::resolve;
use super::Anchors;

/// The places that a path in a rule stands for.
#[derive(Clone, Debug)]
pub(super) struct Places {
    /// A folder, and what a path below it has to be.
    below: Vec<(PathBuf, Regex)>,
    /// Whether it is for a rule that allows: letters count as they are, and a link has to lead to such a place too.
    allows: bool,
    /// See [`Anchors::twins`].
    twins: Vec<(PathBuf, PathBuf)>,
}

/// What in a part of a path stands for more than itself.
const SIGNS: [char; 4] = ['*', '?', '[', '\\'];

impl Places {
    pub fn new(text: &str, allows: bool, at: &Anchors) -> Result<Places, String> {
        let text = if allows { text.to_owned() } else { text.to_lowercase() };
        let (mut from, mut rest, relative) = if let Some(rest) = text.strip_prefix("//") {
            (vec![PathBuf::from("/")], rest, false)
        } else if text == "~" || text.starts_with("~/") {
            (vec![at.home.clone()], text[1..].trim_start_matches('/'), false)
        } else if let Some(rest) = text.strip_prefix('/') {
            (vec![at.source.clone()], rest, false)
        } else {
            (at.work.clone(), text.as_str(), true)
        };
        loop {
            if let Some(below) = rest.strip_prefix("./") {
                rest = below.trim_start_matches('/');
            } else if let Some(above) = rest.strip_prefix("../") {
                from.iter_mut().for_each(|from| _ = from.pop());
                rest = above.trim_start_matches('/');
            } else {
                break;
            }
        }
        let steps: Vec<&str> = rest.split('/').filter(|step| !matches!(*step, "" | ".")).collect();
        if steps.contains(&"..") {
            return Err("its path steps back".into());
        }
        if text.is_empty() {
            return Err("it names no path".into());
        }
        // a name alone is meant at any depth, and one folder with all in it too, but for what is allowed
        let deep = relative
            && !text.starts_with("..")
            && match steps[..] {
                [_] => true,
                [_, "**"] => !allows,
                _ => false,
            };
        let pattern = regex(&steps, deep)?;
        let mut below = Vec::new();
        let mut add = |from: PathBuf, pattern: &Regex| {
            if !below
                .iter()
                .any(|(known, old): &(PathBuf, Regex)| *known == from && old.as_str() == pattern.as_str())
            {
                below.push((from, pattern.clone()));
            }
        };
        for from in &from {
            add(from.clone(), &pattern);
            let real = resolve(from).unwrap_or_else(|| from.clone());
            add(real.clone(), &pattern);
            if allows || deep {
                continue;
            }
            // written by the name of a link, it is meant for where that leads too
            let named = steps.iter().take_while(|step| !step.contains(SIGNS)).count();
            let folder = real.join(steps[..named].iter().collect::<PathBuf>());
            if let Some(leads) = resolve(&folder).filter(|leads| *leads != folder) {
                add(leads, &regex(&steps[named..], false)?);
            }
        }
        Ok(Places {
            below,
            allows,
            twins: at.twins.clone(),
        })
    }

    /// These files alone, by name and by where they lie, and the folders they are in, but nothing else there.
    pub fn of(files: &[PathBuf]) -> Places {
        let alone = Regex::new("^$").expect("a valid pattern");
        let mut below: Vec<(PathBuf, Regex)> = Vec::new();
        let all = files
            .iter()
            .flat_map(|file| [Some(file.as_path()), file.parent()])
            .flatten();
        for path in all.flat_map(|path| [Some(path.to_path_buf()), resolve(path)]).flatten() {
            if !below.iter().any(|(known, _)| *known == path) {
                below.push((path, alone.clone()));
            }
        }
        Places {
            below,
            allows: false,
            twins: Vec::new(),
        }
    }

    /// Whether a path is one of them by its name, for one that no link leads away from.
    pub fn name(&self, path: &Path) -> bool {
        self.has(&straight(path))
    }

    /// Whether a path, from the root of the disk, is one of them: as it is named or by where it leads. One that is
    /// allowed has to be both.
    pub fn have(&self, path: &Path) -> bool {
        let named = self.has(&straight(path));
        let leads = || resolve(path).is_some_and(|path| self.has(&path));
        if self.allows {
            named && leads()
        } else {
            named || leads()
        }
    }

    fn has(&self, path: &Path) -> bool {
        self.lies(path) || twins(&self.twins, path).any(|path| self.lies(&path))
    }

    fn lies(&self, path: &Path) -> bool {
        self.below.iter().any(|(from, pattern)| {
            let below = if self.allows {
                path.strip_prefix(from)
                    .ok()
                    .map(|below| below.to_string_lossy().into_owned())
            } else {
                // the disk of a Mac takes the letters for the same
                let (path, from) = [path, from].map(|path| path.to_string_lossy().to_lowercase()).into();
                Path::new(&path)
                    .strip_prefix(from)
                    .ok()
                    .map(|below| below.to_string_lossy().into_owned())
            };
            below.is_some_and(|below| pattern.is_match(&below))
        })
    }
}

/// Where a path in a copy lies in what the copy was made of.
pub(super) fn twins(twins: &[(PathBuf, PathBuf)], path: &Path) -> impl Iterator<Item = PathBuf> {
    let below = |(copy, from): &(PathBuf, PathBuf)| Some(from.join(path.strip_prefix(copy).ok()?));
    twins.iter().filter_map(below)
}

/// A path without `.` and `..`, by its words alone.
pub(super) fn straight(path: &Path) -> PathBuf {
    let mut straight = PathBuf::new();
    for step in path.components() {
        match step {
            Component::CurDir => {}
            Component::ParentDir => _ = straight.pop(),
            step => straight.push(step),
        }
    }
    straight
}

/// The pattern for a path below a folder. One that is for a folder is for all in it, and `x/**` is for `x` too:
/// who looks through a folder reads what is in it.
fn regex(steps: &[&str], deep: bool) -> Result<Regex, String> {
    let mut text = String::from(if deep { "(?s)^(?:.*/)?" } else { "(?s)^" });
    let mut open = false; // whether a slash has to follow
    for (at, step) in steps.iter().enumerate() {
        let last = at + 1 == steps.len();
        match *step {
            "**" if last => text.push_str(if open { "(?:/.*)?" } else { ".*" }),
            "**" => {
                text.push_str(if open { "/(?:.*/)?" } else { "(?:.*/)?" });
                open = false;
            }
            step => {
                if open {
                    text.push('/');
                }
                text.push_str(&name(step)?);
                open = true;
            }
        }
    }
    text.push_str(if steps.is_empty() { ".*$" } else { "(?:/.*)?$" });
    Regex::new(&text).map_err(|_| "its path is no pattern".into())
}

/// One part of a path. No sign in it stands for a slash.
fn name(step: &str) -> Result<String, String> {
    let mut text = String::new();
    let mut chars = step.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '*' => {
                while chars.next_if_eq(&'*').is_some() {}
                text.push_str("[^/]*");
            }
            '?' => text.push_str("[^/]"),
            '[' => {
                let not = chars.next_if(|c| matches!(c, '!' | '^')).is_some();
                let mut inner = String::new();
                loop {
                    match chars.next() {
                        None => return Err("a [ in its path does not end".into()),
                        Some(']') if !inner.is_empty() => break,
                        Some('[') if chars.peek() == Some(&':') => {
                            return Err("its path has a class like [:alpha:]".into());
                        }
                        Some('\\') => literal(&mut inner, chars.next().unwrap_or('\\')),
                        Some('-') => inner.push('-'),
                        Some(c) => literal(&mut inner, c),
                    }
                }
                text.push_str(if not { "[^/" } else { "[" });
                text.push_str(&inner);
                text.push(']');
            }
            '\\' => literal(&mut text, chars.next().unwrap_or('\\')),
            c => literal(&mut text, c),
        }
    }
    Ok(text)
}

fn literal(text: &mut String, c: char) {
    if c.is_ascii_punctuation() {
        text.push('\\');
    }
    text.push(c);
}

/// The files that a word with a pattern stands for in a folder now, or with too many of them the folder.
pub(super) fn meets(path: &Path) -> Vec<PathBuf> {
    /// The most of them.
    const MOST: usize = 1000;
    let mut found = vec![PathBuf::new()];
    let (mut looks, mut met) = (0, false);
    for step in path.components() {
        let text = step.as_os_str().to_string_lossy();
        let pattern = matches!(step, Component::Normal(_)) && text.contains(['*', '?', '[']);
        let Some(pattern) = pattern.then(|| name(&text).ok()).flatten() else {
            found.iter_mut().for_each(|found| found.push(step));
            continue;
        };
        let Ok(pattern) = Regex::new(&format!("(?s)^{}$", if text == "**" { ".*" } else { &pattern })) else {
            return vec![path.to_path_buf()];
        };
        met = true;
        let mut next = Vec::new();
        for folder in found {
            for entry in std::fs::read_dir(&folder).into_iter().flatten().flatten() {
                looks += 1;
                if looks > 20 * MOST || next.len() >= MOST {
                    return vec![folder];
                }
                let name = entry.file_name();
                let name = name.to_string_lossy();
                // the shell leaves out what is hidden unless the pattern begins with a dot
                if pattern.is_match(&name) && (text.starts_with('.') || !name.starts_with('.')) {
                    next.push(entry.path());
                }
            }
        }
        found = next;
    }
    if met {
        found.retain(|path| path.symlink_metadata().is_ok());
    }
    found
}

/// The words that one with braces stands for: `.env{,.local}`.
pub(super) fn braces(word: &str) -> Vec<String> {
    const MOST: usize = 64;
    let mut found = vec![word.to_owned()];
    let mut at = 0;
    while at < found.len() && found.len() < MOST {
        let word = found[at].clone();
        let end = word.find('}').filter(|end| word[..*end].contains('{'));
        let ends = end.map(|end| (word[..end].rfind('{').unwrap_or_default(), end));
        match ends {
            Some((begin, end)) if word[begin..end].contains(',') => {
                let inner = word[begin + 1..end].split(',');
                let new = inner.map(|inner| format!("{}{inner}{}", &word[..begin], &word[end + 1..]));
                found.splice(at..=at, new);
            }
            _ => at += 1,
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::symlink;

    use waja_util::TempDir;

    use super::*;

    struct Disk(TempDir);

    impl Disk {
        /// A home with the folder of work `home/work` and the place of the rule `home/.claude`.
        fn new() -> Disk {
            let disk = Disk(TempDir::new("waja-rules").unwrap());
            for folder in ["home/work/src", "home/work/vendor/pkg/src", "home/.claude", "other"] {
                std::fs::create_dir_all(disk.at(folder)).unwrap();
            }
            disk
        }

        fn at(&self, path: &str) -> PathBuf {
            self.0.path().canonicalize().unwrap().join(path)
        }

        fn has(&self, rule: &str, allows: bool, path: &str) -> bool {
            let anchors = Anchors {
                work: vec![self.at("home/work")],
                source: self.at("home/.claude"),
                home: self.at("home"),
                twins: vec![],
            };
            Places::new(rule, allows, &anchors).unwrap().have(&self.at(path))
        }
    }

    #[test]
    fn a_pattern_is_as_deep_as_the_guide_of_claude_code_says() {
        let disk = Disk::new();
        for (rule, allows, near, deep) in [
            ("src/**", true, true, false),
            ("src/**", false, true, true),
            ("**/src/**", true, true, true),
            ("**/src/**", false, true, true),
            ("src/pkg/**", false, false, false),
            ("src", false, true, true),
            ("src/", false, true, true),
            ("*.ts", false, true, false),
            ("./src/**", true, true, false),
            ("./src/**", false, true, true),
            ("src/*", false, true, false),
            ("**", true, true, true),
            ("*", false, true, true),
            (".", false, true, true),
        ] {
            assert_eq!(disk.has(rule, allows, "home/work/src/app.ts"), near, "{rule} {allows}");
            assert_eq!(
                disk.has(rule, allows, "home/work/vendor/pkg/src/lib.js"),
                deep,
                "{rule} {allows}"
            );
            assert!(!disk.has(rule, allows, "other/src/app.ts"), "{rule} {allows}");
        }
    }

    #[test]
    fn a_path_begins_where_it_says() {
        let disk = Disk::new();
        let root = disk.at("other");
        for (rule, path, does) in [
            (format!("/{}/**", root.display()), "other/a", true),
            (format!("/{}", root.display()), "other/a/b", true),
            (format!("/{}/*.pdf", root.display()), "other/a.pdf", true),
            (format!("/{}/*.pdf", root.display()), "other/x/a.pdf", false),
            // one slash is no path from the root of the disk
            (root.display().to_string(), "other/a", false),
            ("//**/.env".into(), "other/a/.env", true),
            ("~/notes/**".into(), "home/notes/a", true),
            ("~/notes/**".into(), "home/work/notes/a", false),
            ("~/.zshrc".into(), "home/.zshrc", true),
            ("~/.zshrc".into(), "home/work/.zshrc", false),
            ("~".into(), "home/x", true),
            ("/secrets/**".into(), "home/.claude/secrets/a", true),
            ("/secrets/**".into(), "home/work/secrets/a", false),
            (".env".into(), "home/work/.env", true),
            (".env".into(), "home/work/a/b/.env", true),
            (".env".into(), "home/work/a/.env/x", true),
            (".env".into(), "home/work/.env.local", false),
            (".env".into(), "home/.env", false),
            (".env*".into(), "home/work/a/.env.local", true),
            ("./.env".into(), "home/work/.env", true),
            ("secrets/**".into(), "home/work/secrets", true),
            ("a/**/b".into(), "home/work/a/b", true),
            ("a/**/b".into(), "home/work/a/x/y/b", true),
            ("a/**/b".into(), "home/work/a/x/yb", false),
            ("../.env".into(), "home/.env", true),
            ("../.env".into(), "home/work/.env", false),
            ("Finance (2024)/**".into(), "home/work/Finance (2024)/a", true),
            ("[a-c]?.txt".into(), "home/work/bx.txt", true),
            ("[!a-c].txt".into(), "home/work/b.txt", false),
            ("[!a-c].txt".into(), "home/work/d.txt", true),
            (r"\[a\].txt".into(), "home/work/[a].txt", true),
            ("a+b.txt".into(), "home/work/aab.txt", false),
        ] {
            for allows in [true, false] {
                assert_eq!(disk.has(&rule, allows, path), does, "{rule} for {path}, {allows}");
            }
        }
    }

    #[test]
    fn links_steps_back_and_letters_lead_to_no_other_file() {
        let disk = Disk::new();
        std::fs::write(disk.at("home/work/.env"), "x").unwrap();
        std::fs::write(disk.at("other/key"), "x").unwrap();
        symlink(disk.at("home/work/.env"), disk.at("home/work/notes")).unwrap();
        symlink(disk.at("other"), disk.at("home/work/out")).unwrap();
        for path in [
            "home/work/.env",
            "home/work/.ENV",
            "home/work/notes",
            "home/work/src/../.env",
            "home/work/./.env",
        ] {
            assert!(disk.has(".env", false, path), "{path}");
        }
        // a rule by the name of a link is for the folder it leads to
        assert!(disk.has("/../work/out/**", false, "other/key"));
        assert!(disk.has("~/work/out/key", false, "other/key"));
        // what is allowed has to be in its place by both ways, and as it is written
        assert!(!disk.has("**", true, "home/work/out/key"));
        assert!(!disk.has("src/**", true, "home/work/SRC/a"));
        assert!(disk.has("**", true, "home/work/src/new.txt"));
        symlink(disk.at("nowhere"), disk.at("home/work/gone")).unwrap();
        assert!(!disk.has("**", true, "home/work/gone"));
        assert!(disk.has("gone", false, "home/work/gone"));
    }

    #[test]
    fn a_path_that_is_none_is_refused() {
        let disk = Disk::new();
        let anchors = Anchors {
            work: vec![disk.at("home/work")],
            source: disk.at("home"),
            home: disk.at("home"),
            twins: vec![],
        };
        for (path, why) in [
            ("", "it names no path"),
            ("a/../b", "its path steps back"),
            ("a[b", "a [ in its path does not end"),
            ("[[:alpha:]]", "its path has a class like [:alpha:]"),
        ] {
            assert_eq!(Places::new(path, false, &anchors).unwrap_err(), why, "{path}");
        }
    }

    #[test]
    fn a_word_with_a_pattern_stands_for_files() {
        let disk = Disk::new();
        for name in [".env", ".env.local", "a.txt", "b.txt"] {
            std::fs::write(disk.at("home/work").join(name), "").unwrap();
        }
        let met = |word: &str| {
            let mut met: Vec<String> = meets(&disk.at("home/work").join(word))
                .iter()
                .map(|path| path.file_name().unwrap().to_string_lossy().into_owned())
                .collect();
            met.sort();
            met.join(" ")
        };
        assert_eq!(met(".e*"), ".env .env.local");
        assert_eq!(met("*.txt"), "a.txt b.txt");
        assert_eq!(met("*"), "a.txt b.txt src vendor");
        assert_eq!(met("*/pkg"), "pkg");
        assert_eq!(met("[ab].txt"), "a.txt b.txt");
        assert_eq!(met("nothing*"), "");
        assert_eq!(met("plain"), "plain");
        for n in 0..1100 {
            std::fs::write(disk.at("home/work/src").join(format!("f{n}")), "").unwrap();
        }
        assert_eq!(met("src/*"), "src", "too many: the folder stands for them");
        assert_eq!(braces("a{b,c}d"), ["abd", "acd"]);
        assert_eq!(braces("{.env,x}"), [".env", "x"]);
        assert_eq!(braces("a{b,{c,d}}"), ["ab", "ac", "ab", "ad"]);
        assert_eq!(braces("{}"), ["{}"]);
        assert!(braces(&"{a,b}".repeat(40)).len() <= 65);
    }
}
