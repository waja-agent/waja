//! Header helpers and the status items.

use std::path::Path;

use serde_json::json;
use waja_core::testing::run;
use waja_core::{Setup, kernel, paths};
use waja_ext::header;
use waja_ext::statusline::{self, Item};
use waja_util::Result;

use crate::support::start;
use crate::tree::{go, write};

#[test]
fn paths_under_home_are_shortened() {
    let t = start(Vec::new(), json!({}), None);
    let home = t.app.user_home().to_path_buf();
    assert_eq!(header::short(&t.app, &home), "~");
    assert_eq!(header::short(&t.app, &home.join("a/b")), "~/a/b");
    assert_eq!(
        header::short(&t.app, &home.join("a.")),
        "~/a.",
        "a name that ends with a dot stays"
    );
    assert_eq!(header::short(&t.app, Path::new("/etc")), "/etc");
    assert_eq!(header::version(&t.app), "0.0.0-test");
}

#[test]
fn the_hierarchy_marks_the_root_that_is_written_to() {
    let t = start(Vec::new(), json!({}), None);
    let app = &t.app;
    let global = paths::personal(app, None);
    assert_eq!(header::name(app, &global), "~");
    assert_eq!(header::hierarchy(app, false).unwrap(), ["~ (read-write)"]);

    let cwd = app.cwd();
    let own = paths::personal(app, Some(&cwd));
    std::fs::create_dir_all(&own).unwrap(); // the user's own root for the working folder
    let shown = cwd.display().to_string();
    assert_eq!(header::name(app, &own), shown);
    assert_eq!(header::shown(app, false), [global.clone(), own.clone()]);
    assert_eq!(
        header::hierarchy(app, false).unwrap(),
        ["~ (read)".to_string(), format!("{shown} (read-write)")]
    );
    let install = paths::root(app);
    assert_eq!(header::shown(app, true), [install.clone(), global.clone(), own.clone()]);
    assert_eq!(
        header::hierarchy(app, true).unwrap(),
        [
            format!("{} (read)", install.display()),
            format!("{} (read)", global.display()),
            format!("{} (read-write)", own.display()),
        ]
    );

    t.world.out.set_tty(true); // on a terminal the mark is muted
    let rows = header::hierarchy(app, false).unwrap();
    assert_eq!(rows[0], "~ \x1b[2m(read)\x1b[0m");
    assert_eq!(rows[1], format!("{shown} \x1b[2m(read-write)\x1b[0m"));
}

fn status(setup: &mut Setup) -> Result<()> {
    setup.after(&statusline::ITEMS, 0, |_, call| {
        if let Some(items) = call.result.as_mut() {
            let item = Item {
                text: "✻ m".into(),
                title: "Model".into(),
                ..Item::default()
            };
            items.push(("model".into(), item));
        }
        Ok(())
    });
    Ok(())
}

#[test]
fn status_items_are_those_modules_add() {
    let bare = start(Vec::new(), json!({}), None);
    let names: Vec<String> = statusline::items(&bare.app)
        .unwrap()
        .into_iter()
        .map(|(name, _)| name)
        .collect();
    assert_eq!(names, ["cwd", "model", "terminals"]); // the bundled modules' own
    let t = start(Vec::new(), json!({}), Some(status));
    let items = statusline::items(&t.app).unwrap();
    assert_eq!(items.len(), 4);
    assert_eq!((items[3].0.as_str(), items[3].1.text.as_str()), ("model", "✻ m"));
    assert!(!items[3].1.off);
}

fn row<'a>(rows: &'a [(String, String)], key: &str) -> &'a str {
    &rows.iter().find(|(name, _)| name == key).expect("a row").1
}

#[test]
fn rows_give_the_four_keys_in_order() {
    let t = start(Vec::new(), json!({}), None);
    let rows = header::rows(&t.app).unwrap();
    let keys: Vec<&str> = rows.iter().map(|(key, _)| key.as_str()).collect();
    assert_eq!(keys, ["CWD", "Configs", "Context", "Skills"]);
}

#[test]
fn the_header_says_where_things_come_from() {
    let t = start(Vec::new(), json!({}), None);
    let app = &t.app;
    t.world.input.set_tty(true);
    run(kernel::start(app)).unwrap();
    let cwd = app.cwd().display().to_string();
    assert_eq!(
        t.world.out.take(),
        format!(
            "Waja 0.0.0-test\nCWD      {cwd}\nConfigs  ~\nRun /init to give this folder a custom config\n\
             Context  none\nSkills   0 built-in, 0 custom\n"
        )
    );
}

#[test]
fn a_project_that_is_not_trusted_is_marked_in_the_header() {
    let t = start(Vec::new(), json!({}), None);
    let app = &t.app;
    let cwd = go(app, "work/project");
    write(app, "work/project/AGENTS.md", "rules");
    t.world.input.set_tty(true);
    run(kernel::start(app)).unwrap();
    let text = t.world.out.take();
    assert!(
        text.starts_with("Waja 0.0.0-test\nCWD      ~/work/project\n▲ Directory not trusted, run /trust to allow\n")
    );
    assert!(text.contains("\nContext  none\n"), "{text}");
    paths::set_trust(app, &cwd, true).unwrap();
    run(kernel::start(app)).unwrap();
    let text = t.world.out.take();
    assert!(
        !text.contains(header::UNTRUSTED) && !text.contains("not trusted"),
        "{text}"
    );
    assert!(text.contains("\nContext  ~/work/project/AGENTS.md\n"), "{text}");
}

#[test]
fn nothing_is_written_when_the_input_is_not_a_terminal() {
    let t = start(Vec::new(), json!({}), None);
    t.world.out.set_tty(true);
    run(kernel::start(&t.app)).unwrap();
    assert_eq!(t.world.out.text(), "");
}

#[test]
fn rows_paint_their_values() {
    let t = start(Vec::new(), json!({}), None);
    let app = &t.app;
    t.world.out.set_tty(true);
    let cwd = go(app, "work/project");
    let rows = header::rows(app).unwrap();
    let hint = "\n\x1b[2mRun /init to give this folder a custom config\x1b[0m";
    assert_eq!(row(&rows, "Configs"), format!("\x1b[1;39m~\x1b[0m{hint}"));
    assert_eq!(row(&rows, "CWD"), "\x1b[2m~/work/project\x1b[0m");
    assert_eq!(row(&rows, "Context"), "\x1b[2mnone\x1b[0m");
    std::fs::create_dir_all(paths::personal(app, Some(&cwd))).unwrap();
    let rows = header::rows(app).unwrap();
    assert_eq!(
        row(&rows, "Configs"),
        "\x1b[2m~\x1b[0m\x1b[2m, \x1b[0m\x1b[1;39m~/work/project\x1b[0m",
        "the config that is written to is bold, and there is no hint"
    );
}

#[test]
fn skills_are_counted_as_built_in_or_custom() {
    let t = start(Vec::new(), json!({}), None);
    let app = &t.app;
    let install = paths::root(app);
    std::fs::create_dir_all(install.join("skills/builtin")).unwrap();
    std::fs::write(install.join("skills/builtin/SKILL.md"), "").unwrap();
    write(app, ".waja/config/.waja/skills/mine/SKILL.md", "");
    run(kernel::run(app, vec!["help".into()])).unwrap();
    let rows = header::rows(app).unwrap();
    assert_eq!(row(&rows, "Skills"), "1 built-in, 1 custom");
}
