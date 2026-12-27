//! Agents that work with the Claude Code of the user.

use serde_json::json;
use waja_core::boot::{self, Table};
use waja_core::kernel;
use waja_core::paths;
use waja_core::testing::{World, run};
use waja_plugins::claude;

const TABLE: Table = Table {
    modules: waja_ext::MODULES,
    plugins: waja_plugins::PLUGINS,
};

/// Runs `waja <words>`: its exit code and what it wrote.
fn waja(world: &World, words: &[&str]) -> (i32, String, String) {
    let mut boot = world.boot();
    boot.argv = words.iter().map(|word| word.to_string()).collect();
    let app = boot::boot(boot, &TABLE, None).unwrap();
    let code = run(async { kernel::run(&app, app.argv()).await.unwrap() });
    (code, world.out.take(), world.err.take())
}

fn allowed(world: &World) -> bool {
    claude::allowed(&boot::boot(world.boot(), &TABLE, None).unwrap())
}

#[test]
fn it_is_off_until_the_user_switches_it_on() {
    let world = World::new();
    assert!(!allowed(&world));
    let ok = || (0, "{\"ok\":{}}\n".to_string(), String::new());
    assert_eq!(waja(&world, &["claude", "on"]), ok());
    assert!(allowed(&world));
    assert_eq!(waja(&world, &["claude", "off"]), ok());
    assert!(!allowed(&world));

    let (code, out, err) = waja(&world, &["claude", "yes"]);
    assert_eq!((code, out.as_str()), (1, ""));
    assert!(err.contains("It is claude on | off"), "{err}");
}

#[test]
fn what_is_no_yes_is_a_no() {
    let world = World::new();
    waja(&world, &["claude", "on"]);
    let app = boot::boot(world.boot(), &TABLE, None).unwrap();
    let switch = app.home().join("claude-code.json");
    for text in ["", "{", "[]", "true", r#"{"on":"true"}"#, r#"{"on":1}"#, "{}"] {
        std::fs::write(&switch, text).unwrap();
        assert!(!claude::allowed(&app), "{text}");
    }
    std::fs::write(&switch, r#"{"on":true}"#).unwrap();
    assert!(claude::allowed(&app));
}

/// The config of a project that the user trusts can set much, but not whose plan is used.
#[test]
fn a_project_cannot_switch_it_on() {
    let world = World::new();
    let app = boot::boot(world.boot(), &TABLE, None).unwrap();
    let own = app.cwd().join(".waja");
    std::fs::create_dir_all(&own).unwrap();
    std::fs::write(own.join("claude-code.json"), r#"{"on":true}"#).unwrap();
    let config = json!({"claude": {"on": true}, "claude-code": {"on": true}, "on": true});
    std::fs::write(own.join("config.json"), config.to_string()).unwrap();
    paths::set_trust(&app, &app.cwd(), true).unwrap();
    assert!(!allowed(&world));
}
