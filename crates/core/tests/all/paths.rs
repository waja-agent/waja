use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

use waja_core::App;
use waja_core::paths::{self, DIR};
use waja_core::testing::World;

fn dirs(paths: &[&Path]) {
    for path in paths {
        std::fs::create_dir_all(path).unwrap();
    }
}

#[test]
fn another_home_is_an_instance_of_its_own() {
    let one = World::new();
    let two = World::new();
    let mut boot = two.boot();
    boot.home = two.dir.path().join("dev");
    let (first, second) = (App::new(one.boot()), App::new(boot));
    assert_eq!(paths::personal(&first, None), first.home());
    assert_eq!(paths::personal(&second, None), second.home());
    assert_ne!(paths::personal(&first, None), paths::personal(&second, None));
    assert_ne!(paths::root(&first), paths::root(&second));
    assert_eq!(paths::root(&second), second.home().join("app").join(second.version()));
}

#[test]
fn roots_closest_first_then_home_then_installation() {
    let world = World::new();
    let app = App::new(world.boot());
    let user = app.user_home().to_path_buf();
    let work = user.join("work");
    let cwd = work.join("project");
    let own = paths::personal(&app, None);
    assert_eq!(own, app.home());
    let installation = paths::root(&app);
    dirs(&[
        &cwd.join(DIR),
        &work.join(DIR),
        &own,
        &app.home().join("chats"),
        &installation,
    ]);
    assert_eq!(
        paths::roots(&app, Some(&cwd), false),
        [own.clone(), installation.clone()]
    );
    assert_eq!(paths::projects(&app, Some(&cwd)), [cwd.clone(), work.clone()]);
    assert_eq!(paths::trust(&app, &work), None);
    std::fs::write(
        work.join(DIR).join("trust.json"),
        format!("{{\"{}\": true}}", work.display()),
    )
    .unwrap();
    assert_eq!(
        paths::roots(&app, Some(&cwd), false),
        [own.clone(), installation.clone()]
    );
    paths::set_trust(&app, &cwd, true).unwrap();
    paths::set_trust(&app, &work, true).unwrap();
    assert_eq!(
        paths::roots(&app, Some(&cwd), false),
        [cwd.join(DIR), work.join(DIR), own.clone(), installation.clone()]
    );
    let mine = paths::personal(&app, Some(&cwd));
    assert_eq!(
        mine,
        app.home().join("config").join(cwd.strip_prefix("/").unwrap()).join(DIR)
    );
    dirs(&[&mine]);
    assert_eq!(
        paths::roots(&app, Some(&cwd.join("src")), false),
        [mine, cwd.join(DIR), work.join(DIR), own.clone(), installation.clone()]
    );
    std::fs::write(user.join("AGENTS.md"), "").unwrap();
    assert_eq!(paths::projects(&app, Some(&cwd)), [cwd.clone(), work, user.clone()]);
    paths::set_trust(&app, &user, true).unwrap();
    let homes = |roots: Vec<PathBuf>| roots.iter().filter(|root| *root == app.home()).count();
    let roots = paths::roots(&app, Some(&cwd), false);
    assert_eq!(roots[roots.len() - 2..], [own.clone(), installation.clone()]);
    assert_eq!(
        homes(roots),
        1,
        "it is for all folders, and not that of the folder it lies in"
    );
    let outside = world.dir.path().join("elsewhere");
    dirs(&[&outside]);
    assert_eq!(paths::roots(&app, Some(&outside), false), [own, installation]);
}

#[test]
fn skills_roots_add_agents_folders() {
    let world = World::new();
    let app = App::new(world.boot());
    let user = app.user_home().to_path_buf();
    let cwd = user.join("work");
    dirs(&[&cwd.join(".agents/skills"), &user.join(".agents")]);
    assert_eq!(paths::projects(&app, Some(&cwd)), std::slice::from_ref(&cwd));
    paths::set_trust(&app, &cwd, true).unwrap();
    let own = app.home().to_path_buf();
    assert_eq!(paths::roots(&app, Some(&cwd), false), std::slice::from_ref(&own));
    assert_eq!(
        paths::roots(&app, Some(&cwd), true),
        [cwd.join(".agents"), own, user.join(".agents")]
    );
}

#[test]
fn trust_is_kept_in_the_home_in_order() {
    let world = World::new();
    let app = App::new(world.boot());
    let file = app.home().join("trust.json");
    paths::set_trust(&app, Path::new("/b"), true).unwrap();
    paths::set_trust(&app, Path::new("/a"), false).unwrap();
    paths::set_trust(&app, Path::new("/b"), false).unwrap();
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        "{\n  \"/b\": false,\n  \"/a\": false\n}\n"
    );
    assert_eq!(paths::trust(&app, Path::new("/b")), Some(false));
    assert_eq!(paths::trust(&app, Path::new("/c")), None);
    std::fs::write(&file, r#"{"/x": "yes", "/y": true}"#).unwrap();
    assert_eq!(paths::trust(&app, Path::new("/x")), None);
    assert_eq!(paths::trust(&app, Path::new("/y")), Some(true));
    std::fs::write(&file, "{broken").unwrap();
    assert_eq!(paths::trust(&app, Path::new("/y")), None);
}

#[test]
fn one_answer_is_kept_for_several_folders() {
    let world = World::new();
    let app = App::new(world.boot());
    let trust = || ["/a", "/b", "/c"].map(|folder| paths::trust(&app, Path::new(folder)));
    paths::set_trust(&app, Path::new("/c"), true).unwrap();
    paths::set_trust_all(&app, &["/a".into(), "/b".into()], false).unwrap();
    assert_eq!(trust(), [Some(false), Some(false), Some(true)]);
    paths::set_trust_all(&app, &["/b".into(), "/c".into()], true).unwrap();
    assert_eq!(trust(), [Some(false), Some(true), Some(true)]);
}

#[test]
fn set_trust_refuses_a_file_that_is_not_an_object() {
    let world = World::new();
    let app = App::new(world.boot());
    let file = app.home().join("trust.json");
    for text in ["[1]", "{broken"] {
        std::fs::write(&file, text).unwrap();
        let error = paths::set_trust(&app, Path::new("/a"), true).unwrap_err();
        assert!(error.to_string().contains("trust.json"), "{error}");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), text);
    }
}

#[test]
fn command_is_the_short_name_when_path_leads_here() {
    let world = World::new();
    let base = world.dir.path().join("bin");
    let (real, other, link) = (base.join("real"), base.join("other"), base.join("link"));
    dirs(&[&real, &other, &link]);
    let program: PathBuf = real.join("waja");
    std::fs::write(&program, "").unwrap();
    std::fs::write(other.join("waja"), "").unwrap();
    symlink(&program, link.join("waja")).unwrap();
    let app_with = |path: Option<String>| {
        let mut boot = world.boot();
        boot.program = program.clone();
        if let Some(path) = path {
            boot.env.insert("PATH".into(), path);
        }
        App::new(boot)
    };
    let join = |dirs: &[&Path]| std::env::join_paths(dirs).unwrap().into_string().unwrap();
    let full = program.display().to_string();
    assert_eq!(paths::command(&app_with(Some(join(&[&link])))), "waja");
    assert_eq!(paths::command(&app_with(Some(join(&[&base, &link])))), "waja");
    assert_eq!(paths::command(&app_with(Some(join(&[&other, &link])))), full);
    assert_eq!(paths::command(&app_with(Some(join(&[&base])))), full);
    assert_eq!(paths::command(&app_with(None)), full);
}

#[test]
fn command_ignores_relative_path_entries() {
    let world = World::new();
    let base = world.dir.path().join("bin");
    dirs(&[&base]);
    let program = base.join("waja");
    std::fs::write(&program, "").unwrap();
    let mut boot = world.boot();
    boot.program = program.clone();
    boot.cwd = base.parent().unwrap().to_path_buf();
    // From any working folder of the process, enough `..` reach the root: this relative entry
    // finds the program wherever the tests run, as an entry that is taken would.
    let up = "../".repeat(64);
    let found = format!("{up}{}", base.strip_prefix("/").unwrap().display());
    assert!(Path::new(&found).join("waja").is_file());
    boot.env.insert("PATH".into(), format!("bin:./bin::{found}"));
    assert_eq!(paths::command(&App::new(boot)), program.display().to_string());
}
