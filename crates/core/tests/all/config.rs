//! Port of the `config` tests of `tests/test_llm.py::LlmTest`, plus the Rust-only contracts.

use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use serde_json::{Value, json};
use waja_core::assets::materialize;
use waja_core::config::{self, Settings};
use waja_core::paths::{self, DIR};
use waja_core::testing::World;
use waja_core::{App, Plugin};
use waja_util::{Error, Result};

fn settings(value: Value) -> Settings {
    match value {
        Value::Object(map) => map,
        other => panic!("not an object: {other}"),
    }
}

fn file_json(path: &Path) -> Value {
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

/// An app whose personal root exists, so that `config.json` there is read and written.
fn start(world: &World) -> (Rc<App>, PathBuf) {
    let app = App::new(world.boot());
    let own = paths::personal(&app, None);
    std::fs::create_dir_all(&own).unwrap();
    (app, own)
}

#[test]
fn closest_config_wins_key_by_key_and_is_the_one_saved_to() {
    let world = World::new();
    let (app, own) = start(&world);
    let project = app.cwd().join(DIR);
    std::fs::create_dir_all(&project).unwrap();
    paths::set_trust(&app, &app.cwd(), true).unwrap();
    std::fs::write(
        own.join("config.json"),
        r#"{"model": "far/x", "providers": {"far": {"url": "u"}}}"#,
    )
    .unwrap();
    std::fs::write(project.join("config.json"), r#"{"model": "near/y"}"#).unwrap();
    let app = App::new(world.boot()); // as a restart: the files are read
    let saved = paths::personal(&app, Some(&app.cwd())).join("config.json");
    assert_eq!(config::closest(&app), paths::personal(&app, Some(&app.cwd())));
    assert_eq!(config::load(&app).unwrap()["model"], "near/y");
    assert_eq!(config::load(&app).unwrap()["providers"]["far"], json!({"url": "u"}));
    config::save(&app, settings(json!({"providers": {"far": {"key": "$K"}}})), true).unwrap();
    assert_eq!(file_json(&saved)["providers"], json!({"far": {"key": "$K"}}));
    assert_eq!(
        std::fs::read_to_string(project.join("config.json")).unwrap(),
        r#"{"model": "near/y"}"#,
        "the project is not written"
    );
    config::save(&app, settings(json!({"plugins": {"a/b": false}})), true).unwrap();
    config::forget(&app, &["plugins", "a/b"]).unwrap(); // the further roots decide it again
    assert_eq!(file_json(&saved)["plugins"], json!({}));
    assert_eq!(
        config::load(&app).unwrap()["providers"]["far"],
        json!({"url": "u", "key": "$K"})
    );
}

#[test]
fn settings_are_the_process_own_until_it_starts_again() {
    let world = World::new();
    let (app, own) = start(&world);
    let mine = own.join("config.json");
    config::save(
        &app,
        settings(json!({"model": "mine", "status": {"order": ["a"]}})),
        true,
    )
    .unwrap();
    let mut theirs = file_json(&mine); // another process saves
    theirs["model"] = json!("theirs");
    theirs["update"] = json!("off");
    std::fs::write(&mine, theirs.to_string()).unwrap();
    let now = config::load(&app).unwrap();
    assert_eq!((now["model"].clone(), now.get("update")), (json!("mine"), None));
    let mut copy = config::load(&app).unwrap(); // a dict of the caller's own
    copy["status"]["order"].as_array_mut().unwrap().push(json!("b"));
    assert_eq!(config::load(&app).unwrap()["status"]["order"], json!(["a"]));
    config::save(&app, settings(json!({"status": {"order": ["a", "c"]}})), true).unwrap();
    assert_eq!(
        // saved beside what the other one saved, not over it
        file_json(&mine),
        json!({"model": "theirs", "status": {"order": ["a", "c"]}, "update": "off"})
    );
    let now = config::load(&app).unwrap();
    assert_eq!(
        (&now["model"], &now["status"]),
        (&json!("mine"), &json!({"order": ["a", "c"]}))
    );
    config::save(&app, settings(json!({"model": null})), true).unwrap();
    config::forget(&app, &["model"]).unwrap();
    assert!(!config::load(&app).unwrap().contains_key("model"));
    assert!(file_json(&mine).get("model").is_none());
    let again = App::new(world.boot()); // as a restart
    assert_eq!(config::load(&again).unwrap()["update"], "off");
}

#[test]
fn concurrent_processes_keep_each_others_settings() {
    let world = World::new();
    let (app, own) = start(&world);
    let file = own.join("config.json");
    let home = app.home().to_path_buf();
    let held = paths::locked(&app).unwrap(); // as another process that saves now
    let (started, starting) = mpsc::channel();
    let (finished, done) = mpsc::channel();
    let writer = thread::spawn(move || {
        let world = World::new();
        let mut boot = world.boot();
        boot.home = home;
        let app = App::new(boot);
        started.send(()).unwrap();
        config::save(&app, settings(json!({"one": 1})), true).unwrap();
        finished.send(()).unwrap();
    });
    starting.recv().unwrap();
    let early = done.recv_timeout(Duration::from_millis(500));
    assert!(early.is_err(), "saved while the home was locked");
    assert!(!file.exists());
    // what the holder writes before it lets go is read by the one that waited
    std::fs::write(&file, "{\"two\": 2}\n").unwrap();
    drop(held);
    done.recv().unwrap();
    writer.join().unwrap();
    assert_eq!(file_json(&file), json!({"one": 1, "two": 2}));
}

#[test]
fn two_apps_on_one_home_save_beside_each_other() {
    let world = World::new();
    let (first, own) = start(&world);
    let second = App::new(world.boot());
    for i in 0..3 {
        config::save(&first, settings(json!({"one": i})), true).unwrap();
        config::save(&second, settings(json!({"two": i})), true).unwrap();
    }
    assert_eq!(file_json(&own.join("config.json")), json!({"one": 2, "two": 2}));
}

#[test]
fn env_files_merge_and_stand_behind_config_values() {
    let world = World::new();
    let (app, own) = start(&world);
    let project = app.cwd().join(DIR);
    std::fs::create_dir_all(&project).unwrap();
    paths::set_trust(&app, &app.cwd(), true).unwrap();
    std::fs::write(own.join(".env"), "# keys\nFAR=1\nBOTH=far\n").unwrap();
    std::fs::write(project.join(".env"), "export BOTH='near'").unwrap();
    let found = config::env(&app).unwrap();
    assert_eq!((found["FAR"].as_str(), found["BOTH"].as_str()), ("1", "near"));
    config::set_env(&app, "BOTH", "new").unwrap();
    config::set_env(&app, "MORE", "2").unwrap();
    assert_eq!(
        // secrets stay at home
        std::fs::read_to_string(own.join(".env")).unwrap(),
        "# keys\nFAR=1\nBOTH=new\nMORE=2\n"
    );
    let mode = std::fs::metadata(own.join(".env")).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
    assert_eq!(
        (config::resolve(&app, "$MORE"), config::resolve(&app, "plain")),
        ("2".to_string(), "plain".to_string())
    );
}

#[test]
fn a_broken_config_file_is_named_and_left_alone() {
    let world = World::new();
    let (app, own) = start(&world);
    let file = own.join("config.json");
    std::fs::write(&file, "{\"model\": ").unwrap();
    let error = config::load(&app).unwrap_err();
    assert!(error.to_string().starts_with(&file.display().to_string()), "{error}");
    assert!(config::save(&app, settings(json!({"x": 1})), true).is_err());
    assert_eq!(std::fs::read(&file).unwrap(), b"{\"model\": ");
    std::fs::write(&file, "{\"model\": \"fixed\"}").unwrap(); // nothing was cached: the next call reads again
    assert_eq!(config::load(&app).unwrap()["model"], "fixed");
}

#[test]
fn a_config_file_that_is_not_an_object_is_refused() {
    let world = World::new();
    let (app, own) = start(&world);
    let file = own.join("config.json");
    std::fs::write(&file, "[1]").unwrap();
    let message = config::load(&app).unwrap_err().to_string();
    assert_eq!(message, format!("Expected a JSON object in {}", file.display()));
}

#[test]
fn parse_and_merge_follow_the_original() {
    let error = config::parse("nope", "src").unwrap_err();
    assert!(matches!(&error, Error::Runtime(m) if m.starts_with("src: ")), "{error}");
    assert_eq!(config::parse("{\"a\": 1}", "src").unwrap(), settings(json!({"a": 1})));
    let mut base = settings(json!({"a": {"b": 1, "c": [1]}, "d": {"x": 1}, "e": 1}));
    config::merge(&mut base, settings(json!({"a": {"c": [2]}, "d": 5, "e": {"y": 1}})));
    assert_eq!(base, settings(json!({"a": {"b": 1, "c": [2]}, "d": 5, "e": {"y": 1}})));
}

#[test]
fn forget_of_an_absent_key_changes_and_writes_nothing() {
    let world = World::new();
    let (app, own) = start(&world);
    config::forget(&app, &["a", "b"]).unwrap();
    config::forget(&app, &["a"]).unwrap();
    assert!(!own.join("config.json").exists());
    config::save(&app, settings(json!({"a": 1})), true).unwrap();
    config::forget(&app, &["a", "b"]).unwrap(); // `a` is not an object
    assert_eq!(file_json(&own.join("config.json")), json!({"a": 1}));
}

#[test]
fn saving_without_persisting_stays_in_the_app() {
    let world = World::new();
    let (app, own) = start(&world);
    config::save(&app, settings(json!({"k": 1})), false).unwrap();
    assert_eq!(config::load(&app).unwrap()["k"], 1);
    assert!(!own.join("config.json").exists());
}

#[test]
fn the_local_layer_receives_settings_and_secrets() {
    let world = World::new();
    let (app, own) = start(&world);
    let local = world.dir.path().join("local");
    std::fs::write(own.join(".env"), "A=home\nB=home\n").unwrap();
    std::fs::create_dir_all(&local).unwrap();
    std::fs::write(local.join(".env"), "B=local").unwrap();
    assert_eq!(config::local(&app), None);
    config::set_local(&app, Some(local.clone()));
    assert_eq!(config::local(&app), Some(local.clone()));
    assert_eq!(config::closest(&app), local);
    config::save(&app, settings(json!({"m": "x"})), true).unwrap();
    assert_eq!(file_json(&local.join("config.json")), json!({"m": "x"}));
    assert!(!own.join("config.json").exists());
    assert_eq!(config::load(&app).unwrap()["m"], "x");
    let found = config::env(&app).unwrap();
    assert_eq!((found["A"].as_str(), found["B"].as_str()), ("home", "local"));
    config::set_env(&app, "C", "3").unwrap();
    assert_eq!(std::fs::read_to_string(local.join(".env")).unwrap(), "B=local\nC=3\n");
    assert_eq!(std::fs::read_to_string(own.join(".env")).unwrap(), "A=home\nB=home\n");
}

#[test]
fn an_environment_file_with_a_nul_byte_is_refused() {
    let world = World::new();
    let (app, own) = start(&world);
    std::fs::write(own.join(".env"), "A=1\0\n").unwrap();
    let error = config::env(&app).unwrap_err();
    assert_eq!(
        error.to_string(),
        format!("Invalid environment in {}", own.join(".env").display())
    );
}

#[test]
fn load_env_sets_only_what_the_app_lacks() {
    let world = World::new();
    let (app, own) = start(&world);
    std::fs::write(own.join(".env"), "HAVE=file\nLACK=file\n").unwrap();
    app.set_env("HAVE", Some("mine"));
    config::load_env(&app).unwrap();
    assert_eq!(app.env("HAVE").as_deref(), Some("mine"));
    assert_eq!(app.env("LACK").as_deref(), Some("file"));
    assert!(!app.started_env().iter().any(|(name, _)| name == "LACK"));
}

#[test]
fn a_prompt_comes_from_the_closest_root() {
    let world = World::new();
    let (app, own) = start(&world);
    materialize(&app).unwrap();
    let shipped = std::fs::read_to_string(paths::root(&app).join("prompts/tools.md")).unwrap();
    assert_eq!(config::prompt(&app, "tools").unwrap(), shipped.trim());
    std::fs::create_dir_all(own.join("prompts")).unwrap();
    std::fs::write(own.join("prompts/tools.md"), "\n  mine \n\n").unwrap();
    assert_eq!(config::prompt(&app, "tools").unwrap(), "mine");
    let error = config::prompt(&app, "nope").unwrap_err();
    assert!(
        matches!(&error, Error::Lookup(m) if m == "No prompt named nope"),
        "{error}"
    );
}

#[test]
fn resolve_reads_the_app_environment() {
    let world = World::new();
    let app = App::new(world.boot());
    app.set_env("K", Some("v"));
    assert_eq!(config::resolve(&app, "$K"), "v");
    assert_eq!(config::resolve(&app, "$NOPE"), "");
    assert_eq!(config::resolve(&app, "plain"), "plain");
}

#[test]
fn set_env_keeps_one_line_per_name_and_the_file_private() {
    let world = World::new();
    let (app, own) = start(&world);
    config::set_env(&app, "K", "1").unwrap();
    config::set_env(&app, "K", "2").unwrap();
    let file = own.join(".env");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "K=2\n");
    assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
    assert_eq!(app.env("K").as_deref(), Some("2"));
}

#[test]
fn what_set_env_keeps_is_read_back_the_same() {
    let world = World::new();
    let (app, own) = start(&world);
    for value in ["", "#1#", "a=b==", "=", "a\"b'c", "export", "export K=2", "\\n$HOME`x`"] {
        config::set_env(&app, "K", value).unwrap();
        assert_eq!(config::env(&app).unwrap()["K"], value);
    }
    config::set_env(&app, "K", "kept").unwrap();
    let file = std::fs::read(own.join(".env")).unwrap();
    for value in [
        "\"quoted-1\"",
        "'quoted-1'",
        "quoted-1\"",
        "'",
        " quoted-1",
        "quoted-1\t",
        "a\nquoted-1=2",
        "quoted-1\n",
        "quoted-1\r\n",
        "quoted-1\0",
    ] {
        let error = config::set_env(&app, "K", value).unwrap_err().to_string();
        assert!(error.contains('K') && !error.contains("quoted-1"), "{value:?}: {error}");
        assert_eq!(app.env("K").as_deref(), Some("kept"), "{value:?}");
        assert_eq!(std::fs::read(own.join(".env")).unwrap(), file, "{value:?}");
    }
    for name in ["", "#K", "A=B", "export K", " K", "K\nL"] {
        assert!(config::set_env(&app, name, "1").is_err(), "{name:?}");
        assert_eq!(std::fs::read(own.join(".env")).unwrap(), file, "{name:?}");
    }
}

#[test]
fn set_env_writes_through_a_link() {
    let world = World::new();
    let (app, own) = start(&world);
    let link = own.join(".env");
    let files = world.dir.path().join("dotfiles");
    std::fs::create_dir(&files).unwrap();
    let file = files.join("waja-env");
    std::fs::write(&file, "A=1\nK=old\n").unwrap();
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).unwrap();
    symlink("waja-env", files.join("env")).unwrap(); // a link to a link
    symlink(files.join("env"), &link).unwrap();
    let names = |folder: &Path| std::fs::read_dir(folder).unwrap().count();
    let before = (names(&own), names(&files));

    config::set_env(&app, "K", "new").unwrap();
    assert_eq!(std::fs::read_link(&link).unwrap(), files.join("env"));
    assert_eq!(std::fs::read_link(files.join("env")).unwrap(), Path::new("waja-env"));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "A=1\nK=new\n");
    assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
    assert_eq!(config::env(&app).unwrap()["K"], "new");
    assert_eq!((names(&own), names(&files)), before, "no other file is left");
}

#[test]
fn set_env_refuses_a_link_that_leads_nowhere() {
    let world = World::new();
    let (app, own) = start(&world);
    let link = own.join(".env");
    for target in [world.dir.path().join("nowhere"), link.clone()] {
        symlink(&target, &link).unwrap();
        let error = config::set_env(&app, "K", "secret-1").unwrap_err().to_string();
        assert!(error.starts_with(&format!("{}: ", link.display())), "{error}");
        assert!(!error.contains("secret-1"), "{error}");
        assert_eq!(std::fs::read_link(&link).unwrap(), target, "the link stays");
        assert!(!world.dir.path().join("nowhere").exists());
        std::fs::remove_file(&link).unwrap();
    }
}

#[test]
fn set_env_leaves_a_file_of_another_owner_alone() {
    let other = Path::new("/etc/hosts");
    if std::fs::File::options().append(true).open(other).is_ok() {
        return; // whoever runs this may write everywhere: there is no file to be refused
    }
    let world = World::new();
    let (app, own) = start(&world);
    let before = std::fs::read(other).unwrap();
    symlink(other, own.join(".env")).unwrap();
    let error = config::set_env(&app, "K", "secret-1").unwrap_err().to_string();
    assert!(!error.contains("secret-1"), "{error}");
    assert_eq!(std::fs::read_link(own.join(".env")).unwrap(), other);
    assert_eq!(std::fs::read(other).unwrap(), before);
}

#[test]
fn load_is_a_hook_point_and_a_hook_may_use_the_state() {
    let world = World::new();
    let (app, _) = start(&world);
    config::save(&app, settings(json!({"k": 1})), false).unwrap();
    assert!(app.register(&Plugin {
        id: "tests/config",
        setup: |s| -> Result<()> {
            s.after(&config::LOAD, 0, |app, call| {
                config::save(app, settings(json!({"during": true})), false)?; // no borrow is held here
                if let Some(result) = call.result.as_mut() {
                    result.insert("hooked".into(), json!(true));
                }
                Ok(())
            });
            Ok(())
        }
    }));
    let first = config::load(&app).unwrap();
    assert_eq!((first["k"].clone(), first["hooked"].clone()), (json!(1), json!(true)));
    assert!(!first.contains_key("during"), "the copy was made before the hook saved");
    assert_eq!(config::load(&app).unwrap()["during"], true);
}
