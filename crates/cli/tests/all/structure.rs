use std::collections::{BTreeMap, BTreeSet};
use std::process::Command;

const RANK: &[(&str, u8)] = &[
    ("waja-util", 0),
    ("waja-protocol", 0),
    ("waja-ai", 1),
    ("waja-pty", 1),
    ("waja-ai-replay", 2),
    ("waja-core", 3),
    ("waja-ext", 4),
    ("waja-plugins", 5),
    ("waja-cli", 6),
];

fn rank(name: &str) -> Option<u8> {
    RANK.iter().find(|(n, _)| *n == name).map(|(_, r)| *r)
}

/// `$CARGO metadata --format-version 1 --no-deps`, run in CARGO_MANIFEST_DIR.
fn metadata() -> serde_json::Value {
    let cargo = std::env::var("CARGO").expect("CARGO is set by cargo test");
    let dir = std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR is set by cargo test");
    let out = Command::new(cargo)
        .args(["metadata", "--format-version", "1", "--no-deps"])
        .current_dir(dir)
        .output()
        .expect("run cargo metadata");
    assert!(
        out.status.success(),
        "cargo metadata failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).expect("parse cargo metadata")
}

/// package name -> names of its non-dev, non-build (shipped) dependencies.
fn shipped_deps() -> BTreeMap<String, Vec<String>> {
    let meta = metadata();
    let mut map = BTreeMap::new();
    for p in meta["packages"].as_array().expect("packages") {
        let name = p["name"].as_str().expect("name").to_string();
        let deps = p["dependencies"]
            .as_array()
            .expect("dependencies")
            .iter()
            .filter(|d| d["kind"].is_null())
            .map(|d| d["name"].as_str().expect("dep name").to_string())
            .collect();
        map.insert(name, deps);
    }
    map
}

#[test]
fn every_crate_has_a_rank() {
    let actual: BTreeSet<String> = shipped_deps().into_keys().collect();
    let expected: BTreeSet<String> = RANK.iter().map(|(n, _)| n.to_string()).collect();
    assert_eq!(actual, expected);
}

#[test]
fn crates_only_depend_downward() {
    for (p, deps) in shipped_deps() {
        let pr = rank(&p).unwrap_or_else(|| panic!("{p} has no rank"));
        for d in deps {
            if let Some(dr) = rank(&d) {
                assert!(dr < pr, "{p} must not depend on {d}");
            }
        }
    }
}

#[test]
fn replay_transport_is_never_shipped() {
    for (p, deps) in shipped_deps() {
        assert!(!deps.iter().any(|d| d == "waja-ai-replay"), "{p} ships waja-ai-replay");
    }
}

#[test]
fn shipped_dependencies_are_allowed() {
    let path = format!(
        "{}/../../deps-allow.txt",
        std::env::var("CARGO_MANIFEST_DIR").expect("manifest dir")
    );
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {path}: {e}"));
    let allowed: BTreeSet<&str> = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .collect();
    let deps = shipped_deps();
    let used: BTreeSet<&str> = deps
        .values()
        .flatten()
        .map(String::as_str)
        .filter(|d| rank(d).is_none())
        .collect();
    let extra: Vec<&&str> = used.iter().filter(|d| !allowed.contains(**d)).collect();
    assert!(extra.is_empty(), "dependencies not in deps-allow.txt: {extra:?}");
}

/// A Rust source with its comments and the insides of its string and character literals made
/// blank: what is left is code. Line breaks stay where they were.
fn code_only(source: &str) -> String {
    let chars: Vec<char> = source.chars().collect();
    let blank = |c: char| if c == '\n' { '\n' } else { ' ' };
    let ident = |at: usize| chars.get(at).is_some_and(|c| c.is_alphanumeric() || *c == '_');
    let mut out = String::with_capacity(source.len());
    let mut i = 0;
    while i < chars.len() {
        let (c, next) = (chars[i], chars.get(i + 1).copied());
        if c == '/' && next == Some('/') {
            while i < chars.len() && chars[i] != '\n' {
                out.push(' ');
                i += 1;
            }
        } else if c == '/' && next == Some('*') {
            let mut depth = 0;
            while i < chars.len() {
                let pair = (chars[i], chars.get(i + 1).copied());
                if pair == ('/', Some('*')) || pair == ('*', Some('/')) {
                    depth += if pair.0 == '/' { 1 } else { -1 };
                    out.push_str("  ");
                    i += 2;
                    if depth == 0 {
                        break;
                    }
                } else {
                    out.push(blank(chars[i]));
                    i += 1;
                }
            }
        } else if c == 'r'
            && matches!(next, Some('"' | '#'))
            && (i == 0 || !ident(i - 1) || (chars[i - 1] == 'b' && (i == 1 || !ident(i - 2))))
        {
            let mut j = i + 1;
            while chars.get(j) == Some(&'#') {
                j += 1;
            }
            if chars.get(j) != Some(&'"') {
                out.push(c); // a raw identifier
                i += 1;
                continue;
            }
            let hashes = j - i - 1;
            let ends = |at: usize| chars[at] == '"' && (1..=hashes).all(|k| chars.get(at + k) == Some(&'#'));
            out.extend(std::iter::repeat_n(' ', j + 1 - i));
            i = j + 1;
            while i < chars.len() && !ends(i) {
                out.push(blank(chars[i]));
                i += 1;
            }
            let end = (i + 1 + hashes).min(chars.len());
            out.extend(std::iter::repeat_n(' ', end - i));
            i = end;
        } else if c == '"' {
            out.push(' ');
            i += 1;
            while i < chars.len() && chars[i] != '"' {
                let step = if chars[i] == '\\' { 2 } else { 1 };
                out.extend(chars[i..(i + step).min(chars.len())].iter().map(|c| blank(*c)));
                i += step;
            }
            if i < chars.len() {
                out.push(' ');
                i += 1;
            }
        } else if c == '\'' && (next == Some('\\') || chars.get(i + 2) == Some(&'\'')) {
            // a character literal; a lifetime has no closing quote right behind its first letter
            let mut j = if next == Some('\\') { i + 3 } else { i + 2 };
            while j < chars.len() && chars[j] != '\'' {
                j += 1;
            }
            let end = (j + 1).min(chars.len());
            out.extend(std::iter::repeat_n(' ', end - i));
            i = end;
        } else {
            out.push(c);
            i += 1;
        }
    }
    out
}

/// Where `word` stands as a word of its own in `code`: not inside a longer name.
fn found(code: &str, word: &str) -> Vec<usize> {
    let name = |c: char| c.is_alphanumeric() || c == '_';
    code.match_indices(word)
        .filter(|(at, _)| !code[..*at].ends_with(name))
        .filter(|(at, _)| word.ends_with('!') || !code[at + word.len()..].starts_with(name))
        .map(|(at, _)| at)
        .collect()
}

/// Every shipped source, `crates/<crate>/src/**/*.rs`, by its path from the workspace root.
fn sources() -> Vec<(String, String)> {
    fn walk(dir: &std::path::Path, root: &std::path::Path, all: &mut Vec<(String, String)>) {
        let mut entries: Vec<_> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()).collect();
        entries.sort();
        for path in entries {
            if path.is_dir() {
                walk(&path, root, all);
            } else if path.extension().is_some_and(|e| e == "rs") {
                let name = path.strip_prefix(root).unwrap().to_string_lossy().into_owned();
                all.push((name, std::fs::read_to_string(&path).unwrap()));
            }
        }
    }
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let root = root.canonicalize().unwrap();
    let mut all = Vec::new();
    for krate in std::fs::read_dir(root.join("crates")).unwrap() {
        let src = krate.unwrap().path().join("src");
        if src.is_dir() {
            walk(&src, &root, &mut all);
        }
    }
    assert!(
        all.iter().any(|(name, _)| name == "crates/cli/src/main.rs"),
        "the sources are found"
    );
    all
}

/// `path:line: text` for every place where one of `words` is code in a source that `allowed`
/// does not take, given the path and the code from the word on.
fn offences(words: &[&str], allowed: impl Fn(&str, &str) -> bool) -> Vec<String> {
    let mut seen = Vec::new();
    for (path, text) in sources() {
        let code = code_only(&text);
        for word in words {
            for at in found(&code, word) {
                if !allowed(&path, &code[at..]) {
                    let line = code[..at].matches('\n').count() + 1;
                    seen.push(format!("{path}:{line}: {word}"));
                }
            }
        }
    }
    seen
}

#[test]
fn code_only_leaves_out_comments_and_literals() {
    let source = "let a = \"println!(\\\"x\\\")\"; // std::env\n/* unsafe /* dbg! */ */ let b = r#\"process::exit\"#;\nlet c = '\"'; let d = '\\''; let e = \"dbg!\"; fn f<'a>(x: &'a str) { set_current_dir }\n";
    let code = code_only(source);
    assert_eq!(code.lines().count(), source.lines().count());
    for word in ["println!", "std::env", "unsafe", "dbg!", "process::exit"] {
        assert!(found(&code, word).is_empty(), "{word} in {code:?}");
    }
    assert_eq!(found(&code, "set_current_dir").len(), 1, "{code:?}");
    assert!(code.contains("fn f<'a>(x: &'a str)"), "{code:?}");
    assert!(found("eprintln!(x)", "println!").is_empty() && found("unsafe_code", "unsafe").is_empty());
}

#[test]
fn only_the_program_reads_the_environment_of_the_process() {
    let seen = offences(&["std::env"], |path, code| {
        path.starts_with("crates/cli/") || (path == "crates/util/src/temp.rs" && code.starts_with("std::env::temp_dir"))
    });
    assert!(seen.is_empty(), "std::env outside crates/cli: {seen:#?}");
}

#[test]
fn only_the_program_ends_the_process_or_changes_its_folder() {
    let seen = offences(&["process::exit", "set_current_dir"], |path, _| {
        path.starts_with("crates/cli/")
    });
    assert!(seen.is_empty(), "outside crates/cli: {seen:#?}");
}

#[test]
fn no_source_prints_past_the_ui() {
    let seen = offences(&["print!", "println!", "eprint!", "eprintln!", "dbg!"], |_, _| false);
    assert!(seen.is_empty(), "output goes through core::ui: {seen:#?}");
}

#[test]
fn unsafe_code_stays_in_its_two_places() {
    let seen = offences(&["unsafe"], |path, _| {
        path == "crates/util/src/time.rs" || path.starts_with("crates/pty/src/")
    });
    assert!(
        seen.is_empty(),
        "unsafe outside util/src/time.rs and pty/src: {seen:#?}"
    );
}
