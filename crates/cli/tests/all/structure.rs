use std::collections::{BTreeMap, BTreeSet};
use std::process::Command;

const RANK: &[(&str, u8)] = &[
    ("waja-util", 0),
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
