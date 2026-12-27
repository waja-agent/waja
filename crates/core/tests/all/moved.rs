//! What is the user's own lies in the home itself. Earlier versions had it in `config/.waja`.

use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::Rc;

use serde_json::json;
use waja_core::boot::{Table, boot};
use waja_core::testing::World;
use waja_core::{App, config, paths};

const TABLE: Table = Table {
    modules: &[],
    plugins: &[],
};

fn start(world: &World) -> Rc<App> {
    boot(world.boot(), &TABLE, None).unwrap()
}

fn home(world: &World) -> PathBuf {
    world.boot().home
}

fn old(world: &World) -> PathBuf {
    home(world).join("config/.waja")
}

fn put(file: PathBuf, text: &str) {
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(file, text).unwrap();
}

/// The home as an earlier version leaves it that was started once.
fn installed(world: &World) {
    start(world);
    fs::remove_file(old(world)).unwrap();
}

fn text(file: impl AsRef<Path>) -> String {
    fs::read_to_string(file).unwrap()
}

fn model(app: &App) -> String {
    config::load(app).unwrap()["model"].as_str().unwrap().to_string()
}

fn values(value: serde_json::Value) -> config::Settings {
    value.as_object().unwrap().clone()
}

#[test]
fn a_new_home_has_it_in_the_home_itself() {
    let world = World::new();
    let app = start(&world);
    assert_eq!(paths::global(&app), home(&world));
    assert_eq!(paths::personal(&app, None), home(&world));
    assert_eq!(paths::personal(&app, Some(Path::new("/"))), home(&world));
    config::save(&app, values(json!({"model": "mine"})), true).unwrap();
    config::set_env(&app, "NAME", "value").unwrap();
    assert!(text(home(&world).join("config.json")).contains("mine"));
    assert_eq!(text(home(&world).join(".env")), "NAME=value\n");
    assert_eq!(paths::left(&app), None);

    // an earlier version finds the same, and one that is stopped before the link is there does it the next time
    assert_eq!(fs::read_link(old(&world)).unwrap(), Path::new(".."));
    fs::remove_file(old(&world)).unwrap();
    symlink("..", home(&world).join("config/.waja-link")).unwrap();
    let app = start(&world);
    assert_eq!(fs::read_link(old(&world)).unwrap(), Path::new(".."));
    assert_eq!(fs::read_dir(home(&world).join("config")).unwrap().count(), 1);
    assert_eq!(model(&app), "mine");
}

#[test]
fn all_of_it_moves_and_an_earlier_version_finds_it() {
    let world = World::new();
    let files = [
        "config.json",
        ".env",
        "AGENTS.md",
        "skills/pdf/SKILL.md",
        "prompts/system.md",
        "plugins/me/one/plugin.json",
        "commands/go.md",
        "references/rates.md",
        "extensions/more/a.txt",
        "notes of mine.txt",
    ];
    for file in files {
        put(old(&world).join(file), &format!(r#"{{"model": "{file}"}}"#));
    }
    fs::set_permissions(old(&world).join(".env"), fs::Permissions::from_mode(0o600)).unwrap();
    let own = home(&world).join("config/work/.waja/config.json");
    put(own.clone(), r#"{"provider": "of the folder"}"#);

    let app = start(&world);
    assert_eq!(paths::global(&app), home(&world));
    for file in files {
        let said = format!(r#"{{"model": "{file}"}}"#);
        assert_eq!(text(home(&world).join(file)), said);
        assert_eq!(text(old(&world).join(file)), said, "by the path of an earlier version");
    }
    assert_eq!(fs::metadata(home(&world).join(".env")).unwrap().mode() & 0o777, 0o600);
    assert_eq!(fs::read_link(old(&world)).unwrap(), Path::new(".."));
    assert!(own.is_file(), "that of a single folder stays");
    assert_eq!(model(&app), "config.json");
    assert_eq!(paths::left(&app), None);

    // an earlier version writes by the old path
    waja_util::fs::write_atomic(&old(&world).join("config.json"), br#"{"model": "earlier"}"#).unwrap();
    let app = start(&world);
    assert_eq!(model(&app), "earlier");
    assert_eq!(fs::read_link(old(&world)).unwrap(), Path::new(".."));
    assert_eq!(paths::left(&app), None);
}

#[test]
fn programs_that_start_at_once_move_it_once() {
    let world = World::new();
    for n in 0..50 {
        put(old(&world).join(format!("skills/s{n}/SKILL.md")), "x");
    }
    put(old(&world).join("config.json"), r#"{"model": "mine"}"#);
    let home = home(&world);
    std::thread::scope(|threads| {
        for _ in 0..8 {
            threads.spawn(|| {
                let other = World::new();
                let mut it = other.boot();
                it.home = home.clone();
                let app = boot(it, &TABLE, None).unwrap();
                assert_eq!(model(&app), "mine");
                assert_eq!(paths::global(&app), home);
                assert_eq!(paths::left(&app), None);
            });
        }
    });
    assert_eq!(fs::read_dir(home.join("skills")).unwrap().count(), 50);
}

#[test]
fn what_was_used_goes_on_and_the_other_is_laid_aside() {
    let world = World::new();
    put(home(&world).join("config.json"), r#"{"model": "never used"}"#);
    put(home(&world).join("skills/a/SKILL.md"), "never used");
    put(home(&world).join(".DS_Store"), "of the home");
    put(old(&world).join("config.json"), r#"{"model": "used"}"#);
    put(old(&world).join("skills/a/SKILL.md"), "used");
    put(old(&world).join("AGENTS.md"), "used");
    put(old(&world).join(".DS_Store"), "of the old place");
    let app = start(&world);
    let aside = home(&world).join("config/.waja-before");
    assert_eq!(model(&app), "used");
    assert_eq!(text(home(&world).join("skills/a/SKILL.md")), "used");
    assert_eq!(text(home(&world).join("AGENTS.md")), "used");
    assert_eq!(text(home(&world).join(".DS_Store")), "of the home");
    assert_eq!(text(aside.join("config.json")), r#"{"model": "never used"}"#);
    assert_eq!(text(aside.join("skills/a/SKILL.md")), "never used");
    assert_eq!(fs::read_dir(&aside).unwrap().count(), 2);
    assert_eq!(fs::metadata(&aside).unwrap().mode() & 0o777, 0o700);
    let said = paths::left(&app).unwrap();
    for name in ["config.json", "skills"] {
        assert!(said.contains(&aside.join(name).display().to_string()), "{said}");
    }

    // once more, as by a copy of an old home that was laid over this one
    fs::remove_file(old(&world)).unwrap();
    put(old(&world).join("config.json"), r#"{"model": "of the copy"}"#);
    let app = start(&world);
    assert_eq!(model(&app), "of the copy");
    assert_eq!(text(aside.join("config.json")), r#"{"model": "never used"}"#);
    let second = home(&world).join("config/.waja-before-2");
    assert_eq!(text(second.join("config.json")), r#"{"model": "used"}"#);
    assert!(paths::left(&app).unwrap().contains(".waja-before-2"));

    for folder in [aside, second] {
        fs::remove_dir_all(folder).unwrap();
    }
    assert_eq!(paths::left(&start(&world)), None);
}

#[test]
fn a_link_between_the_two_places_does_not_become_a_loop() {
    for from_home in [true, false] {
        let world = World::new();
        fs::create_dir_all(old(&world)).unwrap();
        let (files, links, way) = if from_home {
            (old(&world), home(&world), "config/.waja")
        } else {
            (home(&world), old(&world), "../..")
        };
        put(files.join("config.json"), r#"{"model": "mine"}"#);
        put(files.join(".env"), "NAME=value\n");
        put(files.join("skills/a/SKILL.md"), "mine");
        for name in ["config.json", ".env", "skills"] {
            symlink(Path::new(way).join(name), links.join(name)).unwrap();
        }
        let app = start(&world);
        assert_eq!(model(&app), "mine");
        assert_eq!(config::env(&app).unwrap()["NAME"], "value");
        assert_eq!(text(home(&world).join("skills/a/SKILL.md")), "mine");
        for name in ["config.json", ".env", "skills"] {
            assert!(!home(&world).join(name).is_symlink(), "{name}");
        }
        assert_eq!(paths::left(&app), None, "nothing is lost by it");
        assert_eq!(fs::read_dir(home(&world).join("config")).unwrap().count(), 1);
    }
}

#[test]
fn what_the_home_has_for_itself_does_not_come_from_there() {
    let world = World::new();
    put(old(&world).join("Trust.json"), r#"{"/work": true}"#);
    put(old(&world).join("agents/a/agent.json"), "{}");
    put(old(&world).join("AGENTS.md"), "mine");
    let app = start(&world);
    assert_eq!(paths::trust(&app, Path::new("/work")), None);
    assert!(!home(&world).join("agents").exists());
    assert!(home(&world).join("AGENTS.md").is_file());
    let said = paths::left(&app).unwrap();
    assert!(
        said.contains(".waja-before/Trust.json") && said.contains(".waja-before/agents"),
        "{said}"
    );
}

#[test]
fn secrets_that_the_old_folder_kept_from_others_stay_so() {
    let world = World::new();
    let dots = world.boot().user_home.join("dots.json");
    put(old(&world).join(".env"), "NAME=value\n");
    put(dots.clone(), "{}");
    symlink(&dots, old(&world).join("config.json")).unwrap();
    for file in [old(&world).join(".env"), dots.clone()] {
        fs::set_permissions(file, fs::Permissions::from_mode(0o644)).unwrap();
    }
    fs::set_permissions(old(&world), fs::Permissions::from_mode(0o700)).unwrap();
    start(&world);
    let mode = |file: PathBuf| fs::metadata(file).unwrap().mode() & 0o777;
    assert_eq!(mode(home(&world).join(".env")), 0o600);
    assert_eq!(mode(dots), 0o644, "a file of the user elsewhere is left alone");
}

#[test]
fn what_cannot_be_moved_is_used_where_it_is() {
    let world = World::new();
    installed(&world);
    put(old(&world).join("config.json"), r#"{"model": "mine"}"#);
    put(old(&world).join("AGENTS.md"), "mine");
    let modes = |mode| fs::set_permissions(home(&world), fs::Permissions::from_mode(mode)).unwrap();
    modes(0o500);
    if fs::write(home(&world).join("probe"), "").is_ok() {
        return; // root may write anywhere
    }
    let app = start(&world);
    modes(0o700);
    assert_eq!(model(&app), "mine");
    assert_eq!(paths::global(&app), old(&world));
    assert!(old(&world).join("AGENTS.md").is_file());
    let said = paths::left(&app).unwrap();
    assert!(said.contains("could not be moved"), "{said}");
    let app = start(&world);
    assert_eq!(paths::global(&app), home(&world), "the next start does it");
    assert_eq!(paths::left(&app), None);
}

#[test]
fn an_error_on_the_way_takes_all_back() {
    let world = World::new();
    installed(&world);
    put(old(&world).join("AGENTS.md"), "mine");
    put(home(&world).join("AGENTS.md"), "never used");
    put(old(&world).join("config.json"), r#"{"model": "mine"}"#);
    put(old(&world).join("skills/a/SKILL.md"), "mine");
    // a folder that may not be written to does not go to another one
    let skills = old(&world).join("skills");
    let modes = |mode| fs::set_permissions(&skills, fs::Permissions::from_mode(mode)).unwrap();
    modes(0o500);
    let app = start(&world);
    if skills.symlink_metadata().is_ok() && paths::left(&app).is_none() {
        return; // this system, or root, moves it all the same
    }
    modes(0o700);
    assert_eq!(paths::global(&app), old(&world));
    assert_eq!(model(&app), "mine");
    for file in ["config.json", "skills/a/SKILL.md"] {
        assert!(old(&world).join(file).is_file(), "{file}");
        assert!(!home(&world).join(file).exists(), "{file}");
    }
    assert_eq!(text(old(&world).join("AGENTS.md")), "mine");
    assert_eq!(text(home(&world).join("AGENTS.md")), "never used");
    assert_eq!(fs::read_dir(home(&world).join("config")).unwrap().count(), 1);
}

#[test]
fn links_go_on_leading_to_the_same_place() {
    let world = World::new();
    let dots = world.boot().user_home.join("dots");
    put(dots.join("pdf/SKILL.md"), "pdf");
    put(dots.join("prompts/system.md"), "prompt");
    put(home(&world).join("config/shared.md"), "shared");
    put(old(&world).join("notes.md"), "notes");
    fs::create_dir_all(old(&world).join("skills")).unwrap();
    for (link, target) in [
        ("skills/pdf", "../../../../dots/pdf"),
        ("prompts", "./../../../dots/prompts"),
        ("commands", "../shared.md"),
        ("AGENTS.md", "notes.md"),
        ("skills/notes.md", "../notes.md"),
        ("gone", "../../../nowhere"),
        ("references", "skills/../../../../dots/prompts"),
    ] {
        symlink(target, old(&world).join(link)).unwrap();
    }
    start(&world);
    let at = home(&world);
    assert_eq!(text(at.join("skills/pdf/SKILL.md")), "pdf");
    assert_eq!(text(at.join("prompts/system.md")), "prompt");
    assert_eq!(text(at.join("references/system.md")), "prompt");
    assert_eq!(text(at.join("commands")), "shared");
    assert_eq!(text(at.join("AGENTS.md")), "notes");
    assert_eq!(fs::read_link(at.join("AGENTS.md")).unwrap(), Path::new("notes.md"));
    assert_eq!(
        fs::read_link(at.join("skills/notes.md")).unwrap(),
        Path::new("../notes.md")
    );
    let gone = fs::read_link(at.join("gone")).unwrap();
    assert_eq!(gone, world.boot().user_home.join("nowhere"));
}

#[test]
fn a_link_of_the_user_to_elsewhere_stays_and_counts() {
    for whole in [false, true] {
        let world = World::new();
        let dots = world.boot().user_home.join("dots");
        let (link, folder) = if whole {
            (home(&world).join("config"), dots.join(".waja"))
        } else {
            (old(&world), dots.clone())
        };
        put(folder.join("config.json"), r#"{"model": "dots"}"#);
        put(home(&world).join("config.json"), r#"{"model": "home"}"#);
        fs::create_dir_all(link.parent().unwrap()).unwrap();
        symlink(&dots, &link).unwrap();
        let app = start(&world);
        assert_eq!(paths::global(&app), old(&world));
        assert_eq!(model(&app), "dots");
        config::save(&app, values(json!({"model": "changed"})), true).unwrap();
        assert!(text(folder.join("config.json")).contains("changed"));
        assert_eq!(fs::read_link(&link).unwrap(), dots);
        let said = paths::left(&app).unwrap();
        assert!(
            said.contains(&home(&world).join("config.json").display().to_string()),
            "{said}"
        );
        fs::remove_file(home(&world).join("config.json")).unwrap();
        assert_eq!(paths::left(&app), None);
    }
}

#[test]
fn a_link_to_what_is_not_there_now_is_not_passed_over() {
    let world = World::new();
    fs::create_dir_all(home(&world).join("config")).unwrap();
    symlink("/nowhere/at/all", old(&world)).unwrap();
    let app = start(&world);
    assert_eq!(paths::global(&app), old(&world));
    assert!(config::save(&app, values(json!({"model": "x"})), true).is_err());
    assert!(!home(&world).join("config.json").exists());
}

#[test]
fn a_folder_of_its_own_still_wins() {
    let world = World::new();
    put(
        old(&world).join("config.json"),
        r#"{"model": "all", "provider": "all"}"#,
    );
    let app = start(&world);
    assert_eq!(config::closest(&app), home(&world));
    let own = paths::personal(&app, Some(&app.cwd()));
    put(own.join("config.json"), r#"{"model": "here"}"#);
    let app = start(&world);
    assert_eq!(model(&app), "here");
    assert_eq!(config::load(&app).unwrap()["provider"], "all");
    assert_eq!(config::closest(&app), own);
}

#[test]
fn the_home_is_no_project() {
    let world = World::new();
    put(home(&world).join("AGENTS.md"), "for all folders");
    let copy = home(&world).join("worktrees/one");
    fs::create_dir_all(&copy).unwrap();
    let app = start(&world);
    assert_eq!(paths::projects(&app, Some(&copy)), Vec::<PathBuf>::new());
    assert_eq!(paths::projects(&app, Some(&home(&world))), Vec::<PathBuf>::new());

    // nor is that of another Waja, whose settings and keys are there
    let mut second = world.boot();
    second.home = second.user_home.join("second");
    let user = second.user_home.clone();
    put(home(&world).join("config.json"), r#"{"model": "of the first"}"#);
    let second = boot(second, &TABLE, None).unwrap();
    assert_eq!(paths::projects(&second, Some(&user)), Vec::<PathBuf>::new());
    put(user.join("AGENTS.md"), "of the folder");
    paths::set_trust(&second, &user, true).unwrap();
    assert_eq!(paths::projects(&second, Some(&user)), std::slice::from_ref(&user));
    assert!(!paths::roots(&second, Some(&user), true).contains(&home(&world)));

    // also when it is reached by another name
    let link = world.boot().user_home.join("by link");
    symlink(home(&world), &link).unwrap();
    assert!(!paths::projects(&app, Some(&link)).contains(&link));
}

fn git(folder: &Path, home: &Path, args: &[&str]) -> String {
    let out = Command::new("/usr/bin/git")
        .args(["-c", "user.name=a", "-c", "user.email=a@a.test"])
        .args(args)
        .current_dir(folder)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", home)
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8(out.stdout).unwrap()
}

/// Somebody keeps their settings in a repository of their own, right where they lay.
#[test]
fn a_repository_of_the_settings_takes_in_no_keys_and_chats() {
    let world = World::new();
    let home = world.boot().home;
    let user = world.boot().user_home;
    let old = old(&world);
    put(old.join("config.json"), r#"{"model": "mine"}"#);
    put(old.join(".gitignore"), ".env\n");
    put(old.join(".env"), "KEY=made-up\n");
    git(&old, &user, &["init", "-q"]);
    git(&old, &user, &["add", "-A"]);
    git(&old, &user, &["commit", "-qm", "settings"]);
    put(home.join("mcp-auth/abc"), "made-up token");
    put(home.join("model-auth/chatgpt"), "made-up token");
    put(home.join("chats/1234567890/messages.jsonl"), "private");
    let app = start(&world);
    assert_eq!((paths::global(&app), model(&app)), (old.clone(), "mine".into()));
    let told = paths::left(&app).unwrap();
    assert!(
        told.contains("repository (.git)") && told.contains("are used where they are"),
        "{told}"
    );
    // what the user has always done
    git(&old, &user, &["add", "-A"]);
    let taken = git(&old, &user, &["diff", "--cached", "--name-only"]);
    for name in ["mcp-auth", "model-auth", "chats"] {
        assert!(!taken.contains(name), "about to be committed:\n{taken}");
    }
}

/// `WAJA_HOME` of another Waja is the `.waja` of a folder that the user trusts in this one.
#[test]
fn the_keys_of_another_home_are_not_those_of_a_project() {
    let world = World::new();
    let folder = world.boot().user_home.join("second");
    let mut other = world.boot();
    other.home = folder.join(".waja");
    put(other.home.join("config/.waja/.env"), "OTHER_KEY=made-up\n");
    put(
        other.home.join("config/.waja/config.json"),
        r#"{"model": "of the other"}"#,
    );
    let mut mine = world.boot();
    mine.cwd = folder.clone();
    let first = boot(mine, &TABLE, None).unwrap();
    paths::set_trust(&first, &folder, true).unwrap();
    let before = (config::env(&first).unwrap(), config::load(&first).unwrap());
    boot(other, &TABLE, None).unwrap();
    let mut mine = world.boot();
    mine.cwd = folder.clone();
    let again = boot(mine, &TABLE, None).unwrap();
    let after = (config::env(&again).unwrap(), config::load(&again).unwrap());
    assert_eq!(after, before);
}
