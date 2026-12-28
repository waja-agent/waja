use waja_core::App;
use waja_core::assets::{FILES, LIBRARY, materialize};
use waja_core::paths;
use waja_core::testing::World;

#[test]
fn assets_are_written_once() {
    let world = World::new();
    let app = App::new(world.boot());
    let root = materialize(&app).unwrap();
    assert_eq!(root, paths::root(&app));
    for (path, text) in FILES {
        assert_eq!(&std::fs::read_to_string(root.join(path)).unwrap(), text, "{path}");
    }
    let edited = root.join("prompts/system.md");
    std::fs::write(&edited, "mine").unwrap();
    assert_eq!(materialize(&app).unwrap(), root);
    assert_eq!(std::fs::read_to_string(&edited).unwrap(), "mine");
    let left: Vec<_> = std::fs::read_dir(app.home().join("app")).unwrap().collect();
    assert_eq!(left.len(), 1, "no temporary folder is left behind");
}

#[test]
fn assets_name_no_other_product() {
    assert_eq!(FILES.len(), 37);
    for (path, text) in FILES.iter().chain(LIBRARY) {
        let lower = text.to_lowercase();
        for word in ["agent zero", "a0lite", "a0 lite"] {
            assert!(!lower.contains(word), "{path} names {word}");
        }
    }
    let (_, text) = FILES.iter().find(|(path, _)| *path == "config.json").unwrap();
    let config: serde_json::Value = serde_json::from_str(text).unwrap();
    let providers = config["providers"].as_object().unwrap();
    assert_eq!(providers.len(), 27);
    assert_eq!(providers.keys().next().unwrap(), "litellm");
    assert!(!providers.contains_key("a0"));
    assert!(providers["openrouter"].get("headers").is_none());
    assert_eq!(
        providers["litellm"]["keep"],
        serde_json::json!(["thinking_blocks", "reasoning_content"])
    );
    assert_eq!(providers["litellm"]["cache"], "cache_control");
    assert_eq!(providers["waja-zen"]["headers"]["x-opencode-session"], "$WAJA_SESSION");
    assert_eq!(providers["waja-go"]["headers"]["x-opencode-session"], "$WAJA_SESSION");
    let (_, system) = FILES.iter().find(|(path, _)| *path == "prompts/system.md").unwrap();
    assert!(system.starts_with("Waja on user's machine\n"));
}

/// An installed home keeps its assets per version: a change of them that kept the version would
/// never reach a home that has the version already.
#[test]
fn a_change_of_the_assets_raises_the_version() {
    const PINNED: (&str, &str) = (
        "0.2.8",
        "4f797ac973c767eee5573a013979d9ee9c7caf7edc4003040e433ca31f8a95d3",
    );
    let mut all = Vec::new();
    for (path, text) in FILES.iter().chain(LIBRARY) {
        for part in [path.as_bytes(), text.as_bytes()] {
            all.extend_from_slice(&(part.len() as u64).to_be_bytes());
            all.extend_from_slice(part);
        }
    }
    let now = (env!("CARGO_PKG_VERSION"), waja_util::hash::sha256_hex(&all));
    assert!(
        now == (PINNED.0, PINNED.1.to_string()),
        "the assets or the version changed: {now:?}, pinned {PINNED:?}. When the assets changed, \
         raise the version in the workspace Cargo.toml, then pin the new pair here."
    );
}
