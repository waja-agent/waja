//! Trust: the consent that gates what a project folder brings.

use std::path::PathBuf;

use serde_json::json;
use waja_core::hooks::Setup;
use waja_core::testing::run;
use waja_core::{App, commands, kernel, paths};
use waja_ext::{context, session};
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
    for argv in [
        vec!["trust"],
        vec!["/trust"],
        vec!["--trust"],
        vec!["trust", "off"],
        vec!["trust", "only", "."],
        vec!["trust", "off", "only", "."],
    ] {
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

/// Two project folders, one in the other, the inner one the working directory: the outer and the
/// inner one.
fn nested(t: &T) -> (PathBuf, PathBuf) {
    let inner = project(t);
    write(&t.app, "work/AGENTS.md", "outer rules");
    (inner.parent().unwrap().to_path_buf(), inner)
}

/// What `trust <args>` writes when it decides.
fn decided(t: &T, args: &str) -> String {
    run(commands::run(&t.app, &format!("trust {args}"))).unwrap_or_else(|error| panic!("{args}: {error}"));
    t.world.out.take()
}

/// The error of `trust <args>`, which changes nothing and writes nothing.
fn refused(t: &T, args: &str) -> String {
    let before = known(&t.app);
    let error = run(commands::run(&t.app, &format!("trust {args}"))).expect_err(args);
    assert_eq!(known(&t.app), before, "{args}");
    assert_eq!(t.world.out.text(), "", "{args}");
    error.to_string()
}

const OK: &str = "{\"ok\":{}}\n";

#[test]
fn one_folder_is_decided_alone() {
    let t = start(Vec::new(), json!({}), None);
    let app = &t.app;
    let (outer, inner) = nested(&t);
    let trust = || (paths::trust(app, &outer), paths::trust(app, &inner));

    assert_eq!(decided(&t, &format!("only {}", inner.display())), OK);
    assert_eq!(trust(), (None, Some(true)));
    assert_eq!(decided(&t, &format!("only {}", outer.display())), OK);
    assert_eq!(trust(), (Some(true), Some(true)));
    assert_eq!(decided(&t, &format!("off only {}", inner.display())), OK);
    assert_eq!(trust(), (Some(true), Some(false)));
    assert_eq!(decided(&t, &format!("only {}", inner.display())), OK);
    assert_eq!(trust(), (Some(true), Some(true)));
    assert!(restarts(app).is_empty(), "outside a session nothing restarts");
}

#[test]
fn a_folder_that_is_no_project_here_is_refused() {
    let t = start(Vec::new(), json!({}), None);
    let app = &t.app;
    let (outer, inner) = nested(&t);
    write(app, "work/project/deeper/AGENTS.md", "below the working directory");
    write(app, "work/sibling/AGENTS.md", "beside it");
    write(app, "work/projects/AGENTS.md", "begins with the same name");
    paths::set_trust(app, &outer, false).unwrap();
    for folder in [
        "/".to_string(),
        app.user_home().display().to_string(), // above, but nothing in it
        inner.join("deeper").display().to_string(),
        outer.join("sibling").display().to_string(),
        outer.join("projects").display().to_string(),
        inner.join("AGENTS.md").display().to_string(),
        "../nowhere".to_string(),
        format!("{} now", inner.display()),
    ] {
        for args in [format!("only {folder}"), format!("off only {folder}")] {
            let error = refused(&t, &args);
            assert_eq!(error, format!("No project folder here or above: {folder}"), "{args}");
        }
    }
    assert_eq!(
        (paths::trust(app, &outer), paths::trust(app, &inner)),
        (Some(false), None)
    );
}

#[test]
fn a_folder_is_known_however_it_is_written() {
    let t = start(Vec::new(), json!({}), None);
    let app = &t.app;
    let root = go(app, "with two  blanks");
    write(app, "with two  blanks/AGENTS.md", "rules");
    let cwd = go(app, "with two  blanks/only");
    write(app, "with two  blanks/only/AGENTS.md", "rules");
    let link = app.user_home().join("link");
    std::os::unix::fs::symlink(&root, &link).unwrap();
    let written = [
        (root.display().to_string(), &root),
        (format!("{}/", root.display()), &root),
        ("..".to_string(), &root),
        ("../only/../".to_string(), &root),
        (link.display().to_string(), &root),
        (".".to_string(), &cwd),
        ("../only".to_string(), &cwd),
        (link.join("only").display().to_string(), &cwd),
    ];
    for (folder, project) in written {
        for (args, trusted) in [(format!("only {folder}"), true), (format!("off only {folder}"), false)] {
            assert_eq!(decided(&t, &args), OK, "{args}");
            assert_eq!(paths::trust(app, project), Some(trusted), "{args}");
        }
        let other = if *project == root { &cwd } else { &root };
        assert_eq!(paths::trust(app, other), None, "{folder}");
        std::fs::remove_file(app.home().join("trust.json")).unwrap();
    }
}

#[test]
fn a_folder_with_two_names_is_decided_under_both() {
    // the working directory goes through a link to a folder above it
    let t = start(Vec::new(), json!({}), None);
    let app = &t.app;
    let root = go(app, "real");
    write(app, "real/AGENTS.md", "rules");
    let again = root.join("again");
    std::os::unix::fs::symlink(&root, &again).unwrap();
    app.set_cwd(again.clone());
    run(commands::run(app, "trust")).unwrap();
    t.world.out.take();
    assert_eq!(decided(&t, &format!("off only {}", root.display())), OK);
    assert_eq!(
        (paths::trust(app, &root), paths::trust(app, &again)),
        (Some(false), Some(false)),
        "the rules in it are used under no name"
    );
}

#[test]
fn only_needs_a_folder() {
    let t = start(Vec::new(), json!({}), None);
    project(&t);
    for args in ["only", "off only"] {
        assert_eq!(
            refused(&t, args),
            "It is trust only <folder>, or trust off only <folder>"
        );
    }
    for args in ["onl .", "on only .", "off onl .", "off off only ."] {
        assert_eq!(refused(&t, args), "It is trust, or trust off", "{args}");
    }
}

#[test]
fn what_cannot_be_kept_is_decided_for_no_folder() {
    let t = start(Vec::new(), json!({}), None);
    let (_, inner) = nested(&t);
    std::fs::write(t.app.home().join("trust.json"), "{broken").unwrap();
    for args in ["", "off", &format!("only {}", inner.display())] {
        assert!(refused(&t, args).contains("trust.json"), "{args}");
    }
}

#[test]
fn in_a_session_one_folder_restarts_it_too() {
    let t = start(Vec::new(), json!({}), Some(restart_noted));
    let app = &t.app;
    let cwd = project(&t);
    t.world.input.set_tty(true);
    t.world.out.set_tty(true);
    run(kernel::start(app)).unwrap();
    run(commands::run(app, "/trust only .")).unwrap();
    assert_eq!(paths::trust(app, &cwd), Some(true));
    assert_eq!(restarts(app), ["[] true"]);
}

#[test]
fn asked_from_outside_a_session_decides_and_restarts_nothing() {
    // whoever asks from outside, such as a front end, reads an answer; the program goes on
    for (line, said) in [
        ("trust", "Trusted: {cwd}\n"),
        ("trust off", "Not trusted: {cwd}\n"),
        ("trust only .", OK),
        ("trust off only .", OK),
    ] {
        let t = start(Vec::new(), json!({}), Some(restart_noted));
        let app = &t.app;
        let cwd = project(&t);
        t.world.input.set_tty(true);
        t.world.out.set_tty(true);
        run(kernel::start(app)).unwrap();
        let request = serde_json::Map::from_iter([("command".to_string(), json!(line))]);
        let answer = run(session::receive(app, request)).unwrap();
        let said = said.replace("{cwd}", &cwd.display().to_string());
        assert_eq!(answer, json!({"output": said, "code": 0}), "{line}");
        assert_eq!(paths::trust(app, &cwd), Some(!line.contains("off")), "{line}");
        assert!(restarts(app).is_empty(), "{line}");
    }
}

#[test]
fn nothing_is_said_for_what_a_front_end_asks_often() {
    for first in ["query", "chat", "key"] {
        let t = start(Vec::new(), json!({}), None);
        project(&t);
        run(kernel::run(&t.app, vec![first.into(), "x".into()])).unwrap();
        let said = t.world.err.text(); // no plugin is here to bring the command
        assert_eq!(said, format!("Error: Unknown command: {first}\n"));
    }
}

#[test]
fn what_is_wrong_with_permission_rules_is_told_in_a_line_for_each_file() {
    let says = |text: &str| {
        let t = start(Vec::new(), json!({}), None);
        let file = t.app.user_home().join(".claude/settings.json");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, text).unwrap();
        run_help(&t.app);
        (t.world.err.take(), paths::command(&t.app))
    };
    for (text, told) in [
        (r#"{"permissions":{"deny":["Bash(rm *)"]}}"#, None),
        (r#"{"env":{"A":"s3cret"}}"#, None),
        (
            r#"{"env":{"A":"s3cret"},"permissions":{"deny":["TodoWrite"]}}"#,
            Some("hold a rule that is not used: TodoWrite (Waja has no tool TodoWrite)"),
        ),
        (
            r#"{"permissions":{"deny":["Bash(\u001b[2J\n","TodoWrite"]}}"#,
            Some("hold 2 rules that are not used, the first: Bash( [2J  (a bracket does not end)"),
        ),
        (
            "{\"env\": s3cret",
            Some("cannot be read (line 1, column 9), so every call has to be allowed by the user"),
        ),
        (
            r#"{"permissions":{"deny":["TodoWrite", 7]}}"#,
            Some(
                "cannot be read (deny holds something that is no text), so every call has to be allowed by the user, and hold a rule that is not used: TodoWrite (Waja has no tool TodoWrite)",
            ),
        ),
    ] {
        let (said, waja) = says(text);
        let line = told.map(|told| {
            format!("The permissions in ~/.claude/settings.json {told}. `{waja} query permissions` tells more.\n")
        });
        assert_eq!(said, line.unwrap_or_default(), "{text}");
    }
}
