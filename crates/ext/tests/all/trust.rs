//! Trust: the consent that gates what a project folder brings.

use std::path::PathBuf;

use serde_json::json;
use waja_core::hooks::Setup;
use waja_core::testing::run;
use waja_core::{App, commands, kernel, paths};
use waja_ext::context;
use waja_util::{Error, Result};

use crate::support::{T, start};
use crate::tree::{go, restart_noted, restarts, write};

/// A project folder with an AGENTS.md, as the working directory.
fn project(t: &T) -> PathBuf {
    let cwd = go(&t.app, "work/project");
    write(&t.app, "work/project/AGENTS.md", "rules");
    cwd
}

fn known(app: &App) -> String {
    std::fs::read_to_string(app.home().join("trust.json")).unwrap_or_default()
}

fn ask_line(app: &App, folders: &str) -> String {
    format!(
        "Not trusted yet, so not used: {folders}. `{} trust` accepts.\n",
        paths::command(app)
    )
}

fn run_help(app: &App) {
    assert_eq!(run(kernel::run(app, vec!["help".into()])).unwrap(), 0);
}

#[test]
fn trust_and_trust_off_say_what_they_did() {
    let t = start(Vec::new(), json!({}), Some(restart_noted));
    let app = &t.app;
    run(commands::run(app, "trust")).unwrap_err(); // nothing here to trust
    let cwd = project(&t);
    run(commands::run(app, "trust")).unwrap();
    assert_eq!(t.world.out.take(), format!("Trusted: {}\n", cwd.display()));
    assert_eq!(paths::trust(app, &cwd), Some(true));
    run(commands::run(app, "trust off")).unwrap();
    assert_eq!(t.world.out.take(), format!("Not trusted: {}\n", cwd.display()));
    assert_eq!(paths::trust(app, &cwd), Some(false));
    assert!(restarts(app).is_empty(), "outside a session nothing restarts");
}

#[test]
fn a_folder_with_nothing_to_trust_is_an_error() {
    let t = start(Vec::new(), json!({}), None);
    let error = run(commands::run(&t.app, "trust")).unwrap_err();
    assert!(matches!(&error, Error::Lookup(_)));
    assert_eq!(
        error.to_string(),
        "No AGENTS.md, .waja or .agents/skills here or in a folder above"
    );
    assert_eq!(known(&t.app), "");
}

#[test]
fn another_word_neither_trusts_nor_changes_anything() {
    let t = start(Vec::new(), json!({}), Some(restart_noted));
    let app = &t.app;
    let cwd = project(&t);
    paths::set_trust(app, &PathBuf::from("/elsewhere"), false).unwrap();
    let before = known(app);
    for args in ["of", "OFF", "off now"] {
        let error = run(commands::run(app, &format!("trust {args}"))).unwrap_err();
        assert!(matches!(&error, Error::Runtime(_)));
        assert_eq!(error.to_string(), "It is trust, or trust off");
    }
    assert_eq!(known(app), before);
    assert_eq!(paths::trust(app, &cwd), None);
    assert_eq!(t.world.out.text(), "");
}

#[test]
fn folders_not_yet_trusted_are_named_at_start() {
    let t = start(Vec::new(), json!({}), None);
    let app = &t.app;
    let cwd = project(&t);
    let parent = cwd.parent().unwrap().to_path_buf();
    write(app, "work/AGENTS.md", "parent rules");
    run_help(app);
    let folders = format!("{}, {}", cwd.display(), parent.display());
    assert_eq!(t.world.err.take(), ask_line(app, &folders));
    assert_eq!(paths::trust(app, &cwd), None, "it never changes trust");
    assert_eq!(known(app), "");
    assert!(
        context::files(app, None).is_empty(),
        "what is not decided on is not used"
    );
    assert!(context::text(app).unwrap().is_empty());
}

#[test]
fn only_what_is_not_decided_is_named() {
    let t = start(Vec::new(), json!({}), None);
    let app = &t.app;
    let cwd = project(&t);
    let parent = cwd.parent().unwrap().to_path_buf();
    write(app, "work/AGENTS.md", "parent rules");
    paths::set_trust(app, &cwd, false).unwrap();
    run_help(app);
    assert_eq!(t.world.err.take(), ask_line(app, &parent.display().to_string()));
}

#[test]
fn trust_off_decides_so_it_is_not_asked_again() {
    let t = start(Vec::new(), json!({}), None);
    let app = &t.app;
    let cwd = project(&t);
    run(commands::run(app, "trust")).unwrap();
    run(commands::run(app, "trust off")).unwrap();
    assert_eq!(paths::trust(app, &cwd), Some(false));
    assert!(known(app).contains("false"));
    t.world.err.take();
    run_help(app);
    assert_eq!(t.world.err.text(), "");
    assert!(context::files(app, None).is_empty());
}

#[test]
fn nothing_is_said_for_the_command_trust_or_a_finished_run() {
    for argv in [vec!["trust"], vec!["/trust"], vec!["--trust"], vec!["trust", "off"]] {
        let t = start(Vec::new(), json!({}), None);
        project(&t);
        let argv = argv.into_iter().map(String::from).collect();
        run(kernel::run(&t.app, argv)).unwrap();
        assert_eq!(t.world.err.text(), "");
    }
    for argv in [vec!["trusted"], vec!["trust-me"]] {
        let t = start(Vec::new(), json!({}), None);
        let cwd = project(&t);
        let argv = argv.into_iter().map(String::from).collect();
        run(kernel::run(&t.app, argv)).unwrap(); // the command is unknown: its own error follows
        let said = t.world.err.take();
        assert!(
            said.starts_with(&ask_line(&t.app, &cwd.display().to_string())),
            "{said}"
        );
    }
    let t = start(Vec::new(), json!({}), Some(finished));
    project(&t);
    assert_eq!(run(kernel::run(&t.app, vec!["help".into()])).unwrap(), 7);
    assert_eq!(t.world.err.text(), "", "a run that is done is not asked about");
}

fn finished(setup: &mut Setup) -> Result<()> {
    setup.before(&kernel::RUN, 0, |_, call| {
        call.result = Some(7);
        Ok(())
    });
    Ok(())
}

#[test]
fn nothing_is_said_where_nothing_is_undecided() {
    let t = start(Vec::new(), json!({}), None);
    run_help(&t.app);
    assert_eq!(t.world.err.text(), "");
}

#[test]
fn in_a_session_trust_restarts() {
    let t = start(Vec::new(), json!({}), Some(restart_noted));
    let app = &t.app;
    project(&t);
    t.world.input.set_tty(true);
    t.world.out.set_tty(true);
    run(kernel::start(app)).unwrap();
    run(commands::run(app, "/trust")).unwrap();
    assert_eq!(restarts(app), ["[] true"]);
}
