//! The working directory, the date, and the order of the sections of the system prompt.

use serde_json::json;
use waja_ai_replay::chat_text;
use waja_core::kernel::{self, Outcome};
use waja_core::testing::run;
use waja_core::{App, commands, paths};
use waja_ext::statusline;
use waja_ext::{agent, chat};
use waja_util::time::local_time;

use crate::agent::answer;
use crate::support::start;
use crate::tree::{go, restart_noted, restarts, write};

#[test]
fn cwd_moves_the_session_and_restarts() {
    let t = start(Vec::new(), json!({}), Some(restart_noted));
    let app = &t.app;
    let base = app.cwd();
    std::fs::create_dir_all(base.join("sub")).unwrap();
    run(commands::run(app, "cwd sub")).unwrap();
    let moved = std::fs::canonicalize(base.join("sub")).unwrap();
    assert_eq!(app.cwd(), moved);
    assert!(app.cwd().ends_with("work/sub"));
    assert_eq!(restarts(app), ["[] true"]);
    assert_eq!(
        t.world.out.take(),
        format!("Working directory changed to {}\n", moved.display())
    );

    run(kernel::attempt(app, "/cwd nope")).unwrap();
    assert_eq!(t.world.err.take(), "Error: No such directory: nope\n");
    assert_eq!(app.cwd(), moved, "a failed move changes nothing");
    assert_eq!(restarts(app).len(), 1);

    run(commands::run(app, "cwd ..")).unwrap();
    assert_eq!(
        app.cwd(),
        std::fs::canonicalize(&base).unwrap(),
        "a relative path starts at the directory"
    );
}

#[test]
fn cwd_knows_the_home_of_the_user() {
    let t = start(Vec::new(), json!({}), Some(restart_noted));
    let app = &t.app;
    let home = app.user_home().to_path_buf();
    std::fs::create_dir_all(home.join("x")).unwrap();
    run(commands::run(app, "cwd ~")).unwrap();
    assert_eq!(app.cwd(), home);
    run(commands::run(app, "cwd ~/x")).unwrap();
    assert_eq!(app.cwd(), home.join("x"));
    run(kernel::attempt(app, "/cwd ~x")).unwrap();
    assert!(t.world.err.text().contains("No such directory: ~x"));
    assert_eq!(restarts(app).len(), 2);
}

#[test]
fn cwd_without_an_argument_tells_the_directory_and_does_not_restart() {
    let t = start(Vec::new(), json!({}), Some(restart_noted));
    let app = &t.app;
    run(commands::run(app, "cwd")).unwrap();
    assert_eq!(t.world.out.take(), format!("{}\n", app.cwd().display()));
    assert!(restarts(app).is_empty());
}

#[test]
fn a_path_to_a_file_is_not_a_directory() {
    let t = start(Vec::new(), json!({}), Some(restart_noted));
    let app = &t.app;
    let before = app.cwd();
    write(app, "file.txt", "x");
    let error = run(commands::run(app, "cwd ~/file.txt")).unwrap_err();
    assert_eq!(error.to_string(), "No such directory: ~/file.txt");
    assert_eq!(app.cwd(), before);
    assert!(restarts(app).is_empty());
}

#[test]
fn cwd_echoes_only_in_the_session() {
    let t = start(Vec::new(), json!({}), Some(restart_noted));
    let app = &t.app;
    t.world.input.set_tty(true);
    t.world.out.set_tty(true);
    run(kernel::start(app)).unwrap();
    chat::new(app, "").unwrap();
    let path = app.cwd().display().to_string();
    run(commands::run(app, "/cwd")).unwrap();
    let events = chat::events(app);
    let [.., first, second] = events.as_slice() else {
        panic!("two events: {events:?}");
    };
    assert_eq!((first.kind.as_str(), first.text.as_str()), ("in", "/cwd"));
    assert_eq!(
        (second.kind.as_str(), second.text.as_str()),
        ("out", format!("{path}\n").as_str())
    );
    assert!(restarts(app).is_empty());
}

#[test]
fn the_status_line_shows_the_directory() {
    let t = start(Vec::new(), json!({}), None);
    let app = &t.app;
    go(app, "work/project");
    let items = statusline::items(app).unwrap();
    let (name, item) = &items[0];
    assert_eq!(name, "cwd", "ahead of the others");
    assert_eq!(
        (item.text.as_str(), item.title.as_str()),
        ("~/work/project", "Working directory")
    );
}

#[test]
fn the_date_section_is_the_local_day() {
    let t = start(Vec::new(), json!({}), None);
    let day = local_time(1_800_000_000);
    let expected = format!("{:04}-{:02}-{:02}", day.year, day.month, day.day);
    assert!(expected.starts_with("2027-01-1"), "{expected}");
    let sections = agent::sections(&t.app).unwrap();
    let date = sections
        .iter()
        .find(|(name, _)| name == "date")
        .expect("a date section");
    assert_eq!(date.1, format!("Today is {expected}."));
}

#[test]
fn the_cwd_section_names_the_directory() {
    let t = start(Vec::new(), json!({}), None);
    let sections = agent::sections(&t.app).unwrap();
    let found = sections.iter().find(|(name, _)| name == "cwd").expect("a cwd section");
    assert_eq!(
        found.1,
        format!("Working directory, your shell starts here: {}", t.app.cwd().display())
    );
}

fn environment(app: &App) -> String {
    let sections = agent::sections(app).unwrap();
    let found = sections.into_iter().find(|(name, _)| name == "environment");
    found.expect("an environment section").1
}

#[test]
fn the_environment_section_names_the_platform_the_repository_and_the_temporary_folder() {
    let t = start(Vec::new(), json!({}), None);
    let app = &t.app;
    let cwd = go(app, "work/project/deep");
    app.set_env("TMPDIR", Some("/var/some/tmp/"));
    let system = if cfg!(target_os = "macos") { "macOS" } else { "Linux" };
    let said = environment(app);
    assert!(said.starts_with(&format!("Platform: {system} ")), "{said}");
    assert!(said.contains("\nGit repository: none\n"), "{said}");
    assert!(said.contains(" /var/some/tmp/"), "{said}");

    // a worktree has a file of that name
    let root = cwd.parent().unwrap();
    std::fs::write(root.join(".git"), "gitdir: elsewhere").unwrap();
    app.set_env("TMPDIR", None);
    let said = environment(app);
    assert!(
        said.contains(&format!("\nGit repository: {}\n", root.display())),
        "{said}"
    );
    assert!(said.contains(" /tmp"), "{said}");
}

#[test]
fn the_system_prompt_holds_the_sections_in_order() {
    let t = start(vec![chat_text("ok")], json!({}), None);
    let app = &t.app;
    let cwd = go(app, "work/project");
    paths::set_trust(app, &cwd, true).unwrap();
    write(app, "work/project/AGENTS.md", "RULES");
    write(
        app,
        "work/project/.waja/skills/pdf/SKILL.md",
        "---\ndescription: Reads PDFs\n---",
    );
    assert_eq!(run(kernel::run(app, vec!["help".into()])).unwrap(), 0); // the skills are read at the start of a run
    let names: Vec<String> = agent::sections(app)
        .unwrap()
        .into_iter()
        .map(|(name, _)| name)
        .collect();
    assert_eq!(names, ["cwd", "environment", "context", "skills", "date"]);
    chat::new(app, "").unwrap();
    assert_eq!(run(answer(app, "go")), Outcome::Done);
    let body = t.model.requests()[0].body.clone().expect("a body");
    let prompt = body["messages"][0]["content"].as_str().unwrap().to_string();
    let at: Vec<usize> = ["<cwd>", "<context>", "<skills>", "<date>"]
        .iter()
        .map(|tag| prompt.find(tag).unwrap_or_else(|| panic!("{tag} is in the prompt")))
        .collect();
    assert!(at.windows(2).all(|w| w[0] < w[1]), "{at:?}");
    assert!(prompt.starts_with(&waja_core::config::prompt(app, "system").unwrap()));
    assert!(prompt.contains(&format!(
        "\n\n<cwd>\nWorking directory, your shell starts here: {}\n</cwd>",
        cwd.display()
    )));
    assert!(prompt.contains("RULES"));
    assert!(prompt.contains("SKILL.md | pdf | Reads PDFs\n</skills>"));
}
