//! Header helpers and the status items.

use std::path::Path;

use serde_json::json;
use waja_core::{Setup, paths};
use waja_ext::header;
use waja_ext::statusline::{self, Item};
use waja_util::Result;

use crate::support::start;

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
    assert_eq!(names, ["model", "terminals"]); // the bundled modules' own
    let t = start(Vec::new(), json!({}), Some(status));
    let items = statusline::items(&t.app).unwrap();
    assert_eq!(items.len(), 3);
    assert_eq!((items[2].0.as_str(), items[2].1.text.as_str()), ("model", "✻ m"));
    assert!(!items[2].1.off);
}
