//! AGENTS.md files: which apply, in which order, and what reaches the model.

use serde_json::json;
use waja_ai_replay::chat_text;
use waja_core::kernel::Outcome;
use waja_core::testing::run;
use waja_core::{App, paths};
use waja_ext::{agent, chat, context};

use crate::agent::answer;
use crate::support::{T, start};
use crate::tree::{go, write, write_bytes};

fn mine(app: &App, folder: &std::path::Path) -> String {
    let relative = paths::personal(app, Some(folder));
    relative
        .strip_prefix(app.user_home())
        .expect("under home")
        .display()
        .to_string()
}

fn system(t: &T, index: usize) -> String {
    let body = t.model.requests()[index].body.clone().expect("a body");
    body["messages"][0]["content"]
        .as_str()
        .expect("a system prompt")
        .to_string()
}

#[test]
fn agents_files_of_cwd_parents_and_config_roots() {
    let t = start(Vec::new(), json!({}), None);
    let app = &t.app;
    let outside = app.cwd();
    let cwd = go(app, "work/project");
    let expected = [
        write(app, "work/project/.waja/AGENTS.md", "project config"),
        write(app, "work/project/AGENTS.md", "project"),
        write(app, "AGENTS.md", "home"),
        write(app, ".waja/config/.waja/AGENTS.md", "user config"),
    ];
    let inside = |files: Vec<std::path::PathBuf>| -> Vec<_> {
        files.into_iter().filter(|f| f.starts_with(app.user_home())).collect()
    };
    // The project is not decided on: only the user's own file counts.
    assert_eq!(inside(context::files(app, None)), [expected[3].clone()]);
    paths::set_trust(app, &cwd, true).unwrap();
    assert_eq!(
        inside(context::files(app, None)),
        [expected[0].clone(), expected[1].clone(), expected[3].clone()],
        "the home folder's own is not trusted yet"
    );
    paths::set_trust(app, app.user_home(), true).unwrap();
    let own = write(app, &format!("{}/AGENTS.md", mine(app, &cwd)), "mine");
    assert_eq!(
        inside(context::files(app, None)),
        [
            own.clone(),
            expected[0].clone(),
            expected[1].clone(),
            expected[2].clone(),
            expected[3].clone()
        ],
        "the global one is the furthest"
    );
    assert_eq!(
        inside(context::files(app, Some(outside.as_path()))),
        [expected[3].clone()]
    );
    let text = context::text(app).unwrap();
    assert!(text.ends_with(&format!("<file path=\"{}\">\nmine\n</file>", own.display())));
    let order: Vec<usize> = [
        "\nuser config\n",
        "\nhome\n",
        "\nproject\n",
        "\nproject config\n",
        "\nmine\n",
    ]
    .iter()
    .map(|part| text.find(part).unwrap_or_else(|| panic!("{part} is in the text")))
    .collect();
    assert!(order.windows(2).all(|w| w[0] < w[1]), "the closest is last: {text}");
}

#[test]
fn the_text_trims_each_file_and_each_file_is_listed_once() {
    let t = start(Vec::new(), json!({}), None);
    let app = &t.app;
    let cwd = go(app, "work");
    paths::set_trust(app, &cwd, true).unwrap();
    let file = write(app, "work/AGENTS.md", "\n  body  \n\n");
    assert_eq!(context::files(app, None), std::slice::from_ref(&file));
    assert_eq!(
        context::text(app).unwrap(),
        format!("<file path=\"{}\">\nbody\n</file>", file.display())
    );
}

#[test]
fn the_files_of_a_folder_that_is_not_trusted_reach_no_request() {
    let t = start(vec![chat_text("a"), chat_text("b"), chat_text("c")], json!({}), None);
    let app = &t.app;
    let cwd = go(app, "work/project");
    write(app, "work/project/AGENTS.md", "SECRET-PROJECT-RULE");
    write(app, "work/project/.waja/AGENTS.md", "SECRET-CONFIG-RULE");
    let ask = |label: &str| {
        agent::messages(app).borrow_mut().clear(); // a new conversation, a new system prompt
        chat::new(app, "").unwrap();
        assert_eq!(run(answer(app, label)), Outcome::Done);
    };
    ask("undecided");
    paths::set_trust(app, &cwd, false).unwrap();
    ask("refused");
    for index in 0..2 {
        let prompt = system(&t, index);
        assert!(!prompt.contains("SECRET"), "request {index}");
        assert!(!prompt.contains("<context>"), "request {index}");
    }
    assert!(context::files(app, None).is_empty());
    paths::set_trust(app, &cwd, true).unwrap();
    ask("trusted");
    let prompt = system(&t, 2);
    assert!(prompt.contains("SECRET-PROJECT-RULE") && prompt.contains("SECRET-CONFIG-RULE"));
    assert!(prompt.contains("<context>\nInstructions from AGENTS.md"));
}

#[test]
fn the_user_s_own_file_for_a_folder_needs_no_trust() {
    let t = start(Vec::new(), json!({}), None);
    let app = &t.app;
    let cwd = go(app, "work/project");
    write(app, "work/project/AGENTS.md", "not yet");
    let own = write(app, &format!("{}/AGENTS.md", mine(app, &cwd)), "mine");
    assert_eq!(paths::trust(app, &cwd), None);
    assert_eq!(context::files(app, None), [own]);
}

#[test]
fn a_file_that_cannot_be_read_fails_the_text_and_names_it() {
    let t = start(Vec::new(), json!({}), None);
    let app = &t.app;
    let cwd = go(app, "work");
    paths::set_trust(app, &cwd, true).unwrap();
    let file = write_bytes(app, "work/AGENTS.md", &[0xff, 0xfe]);
    let error = context::text(app).unwrap_err().to_string();
    assert!(error.contains(&file.display().to_string()), "{error}");
    assert!(agent::sections(app).is_err());
}

#[test]
fn a_directory_called_agents_md_is_no_file() {
    let t = start(Vec::new(), json!({}), None);
    let app = &t.app;
    let cwd = go(app, "work");
    paths::set_trust(app, &cwd, true).unwrap();
    std::fs::create_dir_all(cwd.join("AGENTS.md")).unwrap();
    assert!(context::files(app, None).is_empty());
    let names: Vec<String> = agent::sections(app).unwrap().into_iter().map(|(n, _)| n).collect();
    assert!(
        !names.contains(&"context".to_string()),
        "no text, no section: {names:?}"
    );
}
