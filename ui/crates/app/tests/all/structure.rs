use std::collections::BTreeSet;
use std::path::Path;
use std::process::Command;

/// The revision every Rune crate is pinned to.
const RUNE_REV: &str = "9abba7e5047e649493a4cfd80df465f4b9054398";

/// `$CARGO metadata --format-version 1` of the workspace of `ui/`, with or without the resolved
/// dependencies.
fn metadata(resolved: bool) -> serde_json::Value {
    let cargo = std::env::var("CARGO").expect("CARGO is set by cargo test");
    let dir = std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR is set by cargo test");
    let mut args = vec!["metadata", "--format-version", "1"];
    if !resolved {
        args.push("--no-deps");
    }
    // Nothing of the environment goes in but what cargo needs to find its tools; no network.
    let mut command = Command::new(cargo);
    command.env_clear();
    for key in ["HOME", "PATH", "CARGO_HOME", "RUSTUP_HOME", "RUSTUP_TOOLCHAIN"] {
        if let Some(value) = std::env::var_os(key) {
            command.env(key, value);
        }
    }
    let out = command
        .args(args)
        .args(["--locked", "--offline"])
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

#[test]
fn shipped_dependencies_are_allowed() {
    let path = format!("{}/../../deps-allow.txt", env!("CARGO_MANIFEST_DIR"));
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {path}: {e}"));
    let allowed: BTreeSet<&str> = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .collect();
    let meta = metadata(false);
    let packages = meta["packages"].as_array().expect("packages");
    let members: BTreeSet<&str> = packages.iter().map(|p| p["name"].as_str().expect("name")).collect();
    assert!(
        ["waja-app", "waja-desktop", "waja-web"]
            .iter()
            .all(|m| members.contains(m)),
        "the three crates are members: {members:?}"
    );
    // Every kind of dependency, and a `[target...]` table too: `kind` and `target` do not matter.
    let used: BTreeSet<&str> = packages
        .iter()
        .flat_map(|p| p["dependencies"].as_array().expect("dependencies"))
        .map(|d| d["name"].as_str().expect("dep name"))
        .filter(|d| !members.contains(d))
        .collect();
    let extra: Vec<&&str> = used.iter().filter(|d| !allowed.contains(**d)).collect();
    assert!(extra.is_empty(), "dependencies not in deps-allow.txt: {extra:?}");
    assert!(used.contains("wasm-bindgen"), "the target table is read: {used:?}");
}

/// Whether a line of a manifest has a key that names a repository or a place in one: at its start,
/// in a table of its own, or as the last part of a dotted key.
fn names_a_repository(line: &str) -> bool {
    let line: String = line.split_whitespace().collect();
    ["git=", "rev=", "branch=", "tag="].iter().any(|key| {
        line.match_indices(key)
            .any(|(at, _)| at == 0 || line[..at].ends_with(['{', ',', '.']))
    })
}

#[test]
fn a_key_of_a_repository_is_known_from_other_keys() {
    for line in [
        r#"git = "https://example.org/a""#,
        r#"rune = { git = "https://example.org/a" }"#,
        r#"rune = {git="https://example.org/a"}"#,
        r#"rune = { version = "1", rev = "9abba7e" }"#,
        r#"rune = { version = "1", tag = "v1" }"#,
        r#"rune = { version = "1", branch = "main" }"#,
        r#"rune.git = "https://example.org/a""#,
    ] {
        assert!(names_a_repository(line), "missed in {line}");
    }
    for line in [
        "stage = 1",
        "prev = 1",
        "a = { stage = 1 }",
        "rune.workspace = true",
        "",
    ] {
        assert!(!names_a_repository(line), "refused: {line}");
    }
}

/// A member takes every git dependency from `[workspace.dependencies]`, where the revision is
/// written once: a `git` key in the manifest of a member is refused, also at the same revision.
#[test]
fn no_member_names_a_repository_of_its_own() {
    let meta = metadata(false);
    let mut seen = Vec::new();
    for p in meta["packages"].as_array().expect("packages") {
        let path = p["manifest_path"].as_str().expect("manifest_path");
        let text = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("read {path}: {e}"));
        for line in text.lines().map(str::trim).filter(|l| !l.starts_with('#')) {
            if names_a_repository(line) {
                seen.push(format!("{path}: {line}"));
            }
        }
    }
    assert!(seen.is_empty(), "a member must use `.workspace = true`: {seen:#?}");
}

#[test]
fn every_rune_crate_has_one_revision() {
    let meta = metadata(true);
    // A Rune crate is one from the repository of Rune, or one named for it from anywhere but the
    // registry; an unrelated name such as `runestone` from the registry is not.
    let sources: BTreeSet<&str> = meta["packages"]
        .as_array()
        .expect("packages")
        .iter()
        .filter(|p| {
            let name = p["name"].as_str().expect("name");
            let source = p["source"].as_str().unwrap_or("a path");
            source.contains("github.com/anomalyco/rune")
                || ((name == "rune" || name.starts_with("rune-")) && !source.starts_with("registry+"))
        })
        .map(|p| p["source"].as_str().unwrap_or("a path"))
        .collect();
    assert!(sources.len() == 1, "Rune comes from more than one source: {sources:?}");
    let source = sources.iter().next().expect("one source");
    assert!(
        source.starts_with("git+") && source.ends_with(&format!("#{RUNE_REV}")),
        "Rune is not at {RUNE_REV}: {source}"
    );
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

/// The code without white space, but for one space between two names: `std :: { fs }` is
/// `std::{fs}`, `use std` stays `use std`.
fn squashed(code: &str) -> String {
    let name = |c: char| c.is_alphanumeric() || c == '_';
    let mut out = String::new();
    let mut gap = false;
    for c in code.chars() {
        if c.is_whitespace() {
            gap = true;
            continue;
        }
        if gap && out.chars().last().is_some_and(name) && name(c) {
            out.push(' ');
        }
        gap = false;
        out.push(c);
    }
    out
}

/// What `touches` says of a `std` that is renamed, globbed or `self`: a path it cannot follow.
const RENAMED: &str = "std without a plain path";

/// The parts of the system that `waja-app` must not touch, as modules of `std`.
const SYSTEM: &[&str] = &["process", "thread", "fs", "env", "net", "time"];

/// What in `source` reaches the system: a path `std::<module>`, one of the modules inside a group
/// as in `use std::{fs, env}`, `target_os`, or a `std` that is renamed, globbed or `self`, which
/// hides what comes after it.
fn touches(source: &str) -> Vec<String> {
    let code = squashed(&code_only(source));
    let name = |c: char| c.is_alphanumeric() || c == '_';
    let word_at = |at: usize, word: &str| !code[..at].ends_with(name) && !code[at + word.len()..].starts_with(name);
    let mut seen = Vec::new();
    for module in SYSTEM {
        let path = format!("std::{module}");
        if code.match_indices(&path).any(|(at, _)| word_at(at, &path)) {
            seen.push(path);
        }
    }
    if code.match_indices("target_os").any(|(at, _)| word_at(at, "target_os")) {
        seen.push("target_os".to_string());
    }
    for (at, _) in code.match_indices("std") {
        if !word_at(at, "std") {
            continue;
        }
        // After `std` only `::` and a plain name or a group of plain names can be followed here.
        let Some(after) = code[at + "std".len()..].strip_prefix("::") else {
            seen.push(RENAMED.to_string());
            continue;
        };
        let plain = |item: &str| item.starts_with(name) && !(item.starts_with("self") && !item[4..].starts_with(name));
        if !after.starts_with('{') {
            if !plain(after) {
                seen.push(RENAMED.to_string());
            }
            continue;
        }
        let mut depth = 0;
        let mut item = String::new();
        let mut items = Vec::new();
        for c in after.chars() {
            match c {
                '{' => {
                    depth += 1;
                    if depth > 1 {
                        item.push(c);
                    }
                }
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                    item.push(c);
                }
                ',' if depth == 1 => items.push(std::mem::take(&mut item)),
                _ => item.push(c),
            }
        }
        items.push(item);
        // behind a trailing comma nothing stands
        for item in items.into_iter().filter(|item| !item.is_empty()) {
            if !plain(&item) {
                seen.push(RENAMED.to_string());
            }
            for module in SYSTEM {
                if item.starts_with(module) && !item[module.len()..].starts_with(name) {
                    seen.push(format!("std::{module}"));
                }
            }
        }
    }
    seen
}

#[test]
fn the_check_catches_each_name() {
    let cases = [
        ("std::process::exit(1);", "std::process"),
        ("std::thread::spawn(f);", "std::thread"),
        ("let t = std::fs::read(p);", "std::fs"),
        ("let v = std::env::var(k);", "std::env"),
        ("let s = std::net::TcpStream::connect(a);", "std::net"),
        ("let n = std::time::Instant::now();", "std::time"),
        ("#[cfg(target_os = \"macos\")] fn f() {}", "target_os"),
        ("use std::process;", "std::process"),
        ("use std::{fs, env};", "std::fs"),
        ("use std::{fs, env};", "std::env"),
        ("use std::{io, thread};", "std::thread"),
        (
            "use std::{\n    collections::BTreeMap,\n    net::{self, TcpStream},\n};",
            "std::net",
        ),
        ("use std::{time::Duration, sync::Arc};", "std::time"),
        ("use std :: { fs as f };", "std::fs"),
        ("use std as s;\nlet a = s::fs::read(p);", RENAMED),
        ("extern crate std as s;", RENAMED),
        ("use std::{self as s};", RENAMED),
        ("use std::*;\nlet a = fs::read(p);", RENAMED),
        ("use ::std as s;", RENAMED),
        ("use std::{*};", RENAMED),
        ("use std::{io, self};", RENAMED),
        ("use std::{\n    fmt,\n    fs,\n};", "std::fs"),
    ];
    for (source, name) in cases {
        assert!(touches(source).iter().any(|s| s == name), "{name} missed in {source:?}");
    }
}

#[test]
fn the_check_leaves_out_what_is_not_the_system() {
    let clean = [
        "use std::collections::BTreeMap;",
        "use std::{fmt, sync::{Arc, Mutex}};",
        "use std::{cell::RefCell, rc::Rc};",
        "// std::fs and std::env are not for us\nlet a = \"std::process\";",
        "/* std::thread */ let b = r#\"target_os\"#;",
        "use std::{collections::{BTreeMap, BTreeSet}, rc::Rc};",
        "let a = std::mem::take(&mut b); let c = stdin(); let stdout = 1;",
        "use std::{io::{self, Read}, fmt};",
        "use std::{\n    fmt,\n    rc::Rc,\n};",
        "use std::{\n    fmt,\n    sync::{\n        Arc,\n        Mutex,\n    },\n};",
        "let std_fs = 1; let thread = 2; let time = 3; use std::{fmt::time_of, io::env_like};",
    ];
    for source in clean {
        assert!(touches(source).is_empty(), "{:?} in {source:?}", touches(source));
    }
}

/// The Rust sources below a folder, each with its path.
fn sources(dir: &Path) -> Vec<(String, String)> {
    let mut entries: Vec<_> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()).collect();
    entries.sort();
    let mut all = Vec::new();
    for path in entries {
        if path.is_dir() {
            all.extend(sources(&path));
        } else if path.extension().is_some_and(|e| e == "rs") {
            all.push((path.display().to_string(), std::fs::read_to_string(&path).unwrap()));
        }
    }
    all
}

#[test]
fn the_app_crate_touches_no_system() {
    let all = sources(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"));
    assert!(
        all.iter().any(|(path, _)| path.ends_with("src/lib.rs")),
        "the sources are found"
    );
    let seen: Vec<String> = all
        .iter()
        .flat_map(|(path, text)| touches(text).into_iter().map(move |n| format!("{path}: {n}")))
        .collect();
    assert!(seen.is_empty(), "waja-app touches the system: {seen:#?}");
}

/// What the app needs of macOS, also the size of the notch, Rune gives without it.
#[test]
fn nothing_in_ui_is_unsafe() {
    let ui = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let unsafe_word = |code: &str| {
        code.split(|c: char| !c.is_alphanumeric() && c != '_')
            .any(|w| w == "unsafe")
    };
    assert!(unsafe_word("let a = unsafe { b() };") && !unsafe_word("#![forbid(unsafe_code)]"));
    let mut all = sources(&ui.join("crates"));
    all.extend(sources(&ui.join("apps")));
    for found in ["desktop/src/screen.rs", "web/src/lib.rs", "app/src/lib.rs"] {
        assert!(all.iter().any(|(path, _)| path.ends_with(found)), "{found} is read");
    }
    let seen = all.iter().filter(|(_, text)| unsafe_word(&code_only(text)));
    let seen: Vec<&String> = seen.map(|(path, _)| path).collect();
    assert!(seen.is_empty(), "{seen:#?}");
    // and the compiler sees to it in every crate
    let read = |path: &Path| std::fs::read_to_string(path).unwrap();
    assert!(read(&ui.join("Cargo.toml")).contains("unsafe_code = \"forbid\""));
    for p in metadata(false)["packages"].as_array().expect("packages") {
        let path = p["manifest_path"].as_str().expect("manifest_path");
        let text = read(Path::new(path));
        assert!(text.contains("[lints]\nworkspace = true"), "{path} has its own lints");
    }
}
