//! Skills: the frontmatter, the discovery across roots, plugins and trust, the listing.

use serde_json::json;
use waja_core::boot::Table;
use waja_core::testing::run;
use waja_core::{config, kernel, paths};
use waja_ext::skills::{self, DESCRIPTION};

use crate::support::{again, again_in, start};
use crate::tree::{go, write, write_bytes};

const TABLE: Table = Table {
    modules: waja_ext::MODULES,
    plugins: &[],
};

fn parse(text: &str) -> Vec<(String, String)> {
    skills::frontmatter(text).into_iter().collect()
}

fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
    list.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
}

#[test]
fn frontmatter_follows_the_rules_of_the_original() {
    let cases: Vec<(&str, Vec<(&str, &str)>)> = vec![
        ("no frontmatter: name: x", vec![]),
        (
            "---\nname: PDF\ndescription: Reads\n---\nbody: not me",
            vec![("description", "Reads"), ("name", "PDF")],
        ),
        (
            "---\ndescription: one\n   two\n\tthree\n---",
            vec![("description", "one two three")],
        ),
        (
            "---\ndescription: >\n  folded\n  text\nname: n\n---",
            vec![("description", "folded text"), ("name", "n")],
        ),
        ("---\ndescription: |-\n  literal\n---", vec![("description", "literal")]),
        ("---\ndescription: >+\n---", vec![("description", "")]),
        (
            "---\nname: \"Quoted: yes\"\ndescription: 'single'\n---",
            vec![("description", "single"), ("name", "Quoted: yes")],
        ),
        ("---\n  name  :   spaced   out  \n---", vec![("name", "spaced out")]),
        (
            "---\nname: Open\ndescription: never closed",
            vec![("description", "never closed"), ("name", "Open")],
        ),
        ("---\nname: a\nname: b\n---", vec![("name", "b")]),
        ("---\nno colon here\n---", vec![]),
        ("  ---\nname: x\n---", vec![]),
    ];
    for (text, expected) in cases {
        assert_eq!(parse(text), pairs(&expected), "{text:?}");
    }
}

#[test]
fn closest_skill_wins_and_frontmatter_is_read() {
    let t = start(Vec::new(), json!({}), None);
    let app = &t.app;
    let global = |rest: &str| format!(".waja/config/.waja/{rest}");
    write(
        app,
        &global("skills/pdf/SKILL.md"),
        "---\nname: PDF\ndescription: far\n---\nbody",
    );
    write(app, &global("skills/pdf/nested/SKILL.md"), "---\nname: Nested\n---");
    write(app, &global("skills/plain/SKILL.md"), "no frontmatter");
    write(
        app,
        &global("plugins/acme/tools/skills/pdf/SKILL.md"),
        "---\ndescription: plugin\n---",
    );
    let long = format!("---\ndescription: >\n  two\n  lines {}\n---", "x".repeat(600));
    write(app, &global("plugins/acme/tools/skills/long/SKILL.md"), &long);
    let near = write(
        app,
        "work/project/.waja/skills/pdf/SKILL.md",
        "---\nname: PDF\ndescription: \"near: yes\"\n---",
    );
    let t = again(t, &TABLE, &[], Vec::new()); // the plugins that are on are found at boot
    let app = &t.app;
    let cwd = go(app, "work/project");
    paths::set_trust(app, &cwd, true).unwrap();
    let found = skills::discover(app);
    assert_eq!(found.keys().collect::<Vec<_>>(), ["long", "pdf", "plain"]);
    assert!(found["long"].description.starts_with("two lines xxx"));
    assert_eq!(found["long"].description.chars().count(), DESCRIPTION);
    assert_eq!(
        (&found["pdf"].path, found["pdf"].description.as_str()),
        (&near, "near: yes")
    );
    assert_eq!(found["pdf"].title, "PDF");
    assert_eq!(
        (found["plain"].title.as_str(), found["plain"].description.as_str()),
        ("plain", "")
    );
}

#[test]
fn shared_skills_follow_folder_trust_and_precedence() {
    let t = start(Vec::new(), json!({}), None);
    let app = &t.app;
    let home = write(app, ".agents/skills/shared/SKILL.md", "");
    let parent = write(app, "work/.agents/skills/shared/SKILL.md", "");
    assert_eq!(skills::discover(app)["shared"].path, home, "from a folder outside home");
    let global = write(app, ".waja/config/.waja/skills/shared/SKILL.md", "");
    let cwd = go(app, "work/project");
    let work = cwd.parent().unwrap().to_path_buf();
    assert_eq!(paths::projects(app, None), std::slice::from_ref(&work));
    assert_eq!(
        skills::discover(app)["shared"].path,
        global,
        "a folder not trusted gives nothing"
    );
    paths::set_trust(app, &work, true).unwrap();
    assert_eq!(skills::discover(app)["shared"].path, parent);
    write(app, "work/.waja/skills/shared/SKILL.md", "");
    paths::set_trust(app, &cwd, true).unwrap();
    let near = write(app, "work/project/.agents/skills/shared/SKILL.md", "");
    assert_eq!(skills::discover(app)["shared"].path, near);
    let native = write(app, "work/project/.waja/skills/shared/SKILL.md", "");
    assert_eq!(skills::discover(app)["shared"].path, native);
}

#[test]
fn a_long_description_is_cut_by_characters() {
    let t = start(Vec::new(), json!({}), None);
    let app = &t.app;
    let text = format!("---\ndescription: {}\n---", "สวัสดี".repeat(200));
    write(app, ".waja/config/.waja/skills/thai/SKILL.md", &text);
    let found = skills::discover(app);
    let description = &found["thai"].description;
    assert_eq!(description.chars().count(), DESCRIPTION);
    assert!(text.contains(description.as_str()));
}

#[test]
fn a_skill_that_is_not_text_is_left_out() {
    let t = start(Vec::new(), json!({}), None);
    let app = &t.app;
    write_bytes(
        app,
        ".waja/config/.waja/skills/binary/SKILL.md",
        &[0xff, 0xfe, 0x00, b'-'],
    );
    write(
        app,
        ".waja/config/.waja/skills/fine/SKILL.md",
        "---\ndescription: ok\n---",
    );
    let found = skills::discover(app);
    assert_eq!(found.keys().collect::<Vec<_>>(), ["fine"]);
}

#[test]
fn skills_are_empty_until_the_run_starts() {
    let t = start(Vec::new(), json!({}), None);
    let app = &t.app;
    let file = write(
        app,
        ".waja/config/.waja/skills/one/SKILL.md",
        "---\nname: One\ndescription: first\n---",
    );
    assert!(skills::skills(app).is_empty());
    assert_eq!(skills::listing(app), "");
    assert_eq!(run(kernel::run(app, vec!["help".into()])).unwrap(), 0);
    let found = skills::skills(app);
    assert_eq!(found.keys().collect::<Vec<_>>(), ["one"]);
    assert_eq!(skills::listing(app), format!("{} | One | first", file.display()));
}

/// A JSON file of a root, with these keys added to what the file has.
fn add_json(app: &waja_core::App, relative: &str, extra: serde_json::Value) {
    let file = app.user_home().join(relative);
    let mut have: serde_json::Value = std::fs::read_to_string(&file)
        .map(|text| serde_json::from_str(&text).unwrap())
        .unwrap_or_else(|_| json!({}));
    have.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    write(app, relative, &have.to_string());
}

#[test]
fn every_part_of_a_config_root_works_from_deep_inside_nested_roots() {
    let t = start(Vec::new(), json!({}), None);
    let app = &t.app;
    for (level, root) in [
        ("home", ".waja/config/.waja"),
        ("work", "work/.waja"),
        ("project", "work/project/.waja"),
    ] {
        write(
            app,
            &format!("{root}/skills/shared/SKILL.md"),
            &format!("---\ndescription: {level}\n---"),
        );
        write(app, &format!("{root}/skills/{level}/SKILL.md"), "");
        write(
            app,
            &format!("{root}/prompts/compaction.md"),
            &format!("compaction of {level}"),
        );
        add_json(
            app,
            &format!("{root}/config.json"),
            json!({"model": level, "levels": {level: true}}),
        );
        write(
            app,
            &format!("{root}/.env"),
            &format!("WAJA_TEST_LEVEL={level}\nWAJA_TEST_{}=1", level.to_uppercase()),
        );
        write(app, &format!("{root}/AGENTS.md"), level);
    }
    write(app, ".waja/config/.waja/prompts/system.md", "system of home");
    write(
        app,
        "work/.waja/plugins/acme/tools/skills/shared/SKILL.md",
        "---\ndescription: plugin\n---",
    );
    let plugged = write(app, "work/.waja/plugins/acme/tools/skills/plugged/SKILL.md", "");
    let deep = go(app, "work/project/src/deep");
    paths::set_trust(app, &app.user_home().join("work/project"), true).unwrap();
    paths::set_trust(app, &app.user_home().join("work"), true).unwrap();
    let t = again_in(t, &TABLE, deep.clone()); // a program that starts deep inside the roots
    let app = &t.app;
    assert_eq!(app.cwd(), deep);

    let found = skills::discover(app);
    assert_eq!(found["shared"].description, "project");
    assert_eq!(
        found["plugged"].path, plugged,
        "the plugin of a trusted nested root is loaded"
    );
    for level in ["home", "work", "project"] {
        assert!(found.contains_key(level), "{level}");
    }
    assert_eq!(config::prompt(app, "system").unwrap(), "system of home");
    assert_eq!(config::prompt(app, "compaction").unwrap(), "compaction of project");
    assert!(
        config::prompt(app, "tools").unwrap().contains("{tools}"),
        "the installation's"
    );
    let settings = config::load(app).unwrap();
    assert_eq!(settings["model"], "project");
    assert_eq!(settings["levels"], json!({"home": true, "work": true, "project": true}));
    assert!(
        settings["providers"].get("litellm").is_some(),
        "the bundled config is the furthest level"
    );
    let project = app.user_home().join("work/project");
    assert_eq!(
        config::closest(app),
        paths::personal(app, Some(&project)),
        "never the project folder itself"
    );
    let variables = config::env(app).unwrap();
    assert_eq!(variables["WAJA_TEST_LEVEL"], "project");
    assert_eq!(variables["WAJA_TEST_HOME"], "1");
    let texts: Vec<String> = waja_ext::context::files(app, None)
        .iter()
        .map(|file| std::fs::read_to_string(file).unwrap())
        .collect();
    assert_eq!(texts, ["project", "work", "home"]);
}
