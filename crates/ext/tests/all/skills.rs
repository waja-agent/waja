//! Skills: the frontmatter, the discovery across roots, plugins and trust, the listing.

use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};

use serde_json::json;
use waja_core::boot::Table;
use waja_core::testing::run;
use waja_core::{config, kernel, paths};
use waja_ext::library;
use waja_ext::skills::{self, DESCRIPTION};
use waja_protocol::{Add, SkillSave};
use waja_util::Error;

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
        // unlike the original: only a line of its own ends them, and only a pair of quotes goes
        (
            "---\nname: a --- b\ndescription: say \"hi\"\n---\nmore: x",
            vec![("description", "say \"hi\""), ("name", "a --- b")],
        ),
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

// ---- those that the user writes ----

fn form(title: &str, says: &str, text: &str, hash: Option<&str>) -> SkillSave {
    SkillSave {
        title: title.into(),
        says: says.into(),
        text: text.into(),
        hash: hash.map(str::to_owned),
    }
}

const OWN: &str = ".waja/config/.waja/skills";

#[test]
fn a_skill_is_written_read_changed_and_deleted() {
    let t = start(Vec::new(), json!({}), None);
    let app = &t.app;
    let text = "# Bills\n\n---\n\nRead `a: b`.\n";
    let name = skills::save(app, None, &form(" Read  bills ", "When a bill: comes", text, None)).unwrap();
    assert_eq!(name, "read-bills");
    let file = app.user_home().join(OWN).join("read-bills/SKILL.md");
    let written = fs::read_to_string(&file).unwrap();
    assert_eq!(
        written,
        format!("---\nname: Read bills\ndescription: When a bill: comes\n---\n\n{text}")
    );
    assert_eq!(fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
    let folder = file.parent().unwrap();
    assert_eq!(fs::metadata(folder).unwrap().permissions().mode() & 0o777, 0o700);

    write(app, &format!("{OWN}/read-bills/references/a.md"), "a");
    let detail = skills::detail(app, "read-bills").unwrap();
    assert_eq!((detail.item.title.as_str(), detail.item.yours), ("Read bills", true));
    assert_eq!(detail.item.description, "When a bill: comes");
    assert_eq!(detail.text, text);
    assert_eq!(detail.files, ["SKILL.md", "references/a.md"]);
    assert_eq!(detail.folder, folder.display().to_string());

    let change = form("Read all bills", "", "Do it.", Some(&detail.hash));
    assert_eq!(
        skills::save(app, Some("read-bills"), &change).unwrap(),
        "read-bills",
        "the name stays"
    );
    let now = skills::detail(app, "read-bills").unwrap();
    assert_eq!(
        (now.item.title.as_str(), now.text.as_str()),
        ("Read all bills", "Do it.")
    );
    // what was read before that is old
    let error = skills::save(app, Some("read-bills"), &change).unwrap_err().to_string();
    assert_eq!(error, "The skill was changed since it was read; read it again");
    let blind = form("a", "", "", None);
    assert!(skills::save(app, Some("read-bills"), &blind).is_err());

    skills::delete(app, "read-bills").unwrap();
    assert!(!folder.exists() && skills::detail(app, "read-bills").is_err());
    let kept: Vec<_> = fs::read_dir(app.home().join("library/kept")).unwrap().collect();
    let kept = kept[0].as_ref().unwrap().path();
    assert!(
        fs::read_to_string(kept.join("SKILL.md")).unwrap().ends_with("Do it."),
        "there is a copy"
    );
}

#[test]
fn what_else_stands_above_the_text_of_a_skill_is_kept() {
    let t = start(Vec::new(), json!({}), None);
    let app = &t.app;
    let old = "---\nversion: 1.2\nname: >\n  Old\n  name\ndescription: old\nlicense: MIT\nmore:\n  - a\n---\nText.";
    let file = write(app, &format!("{OWN}/My Skill/SKILL.md"), old);
    let detail = skills::detail(app, "My Skill").unwrap();
    assert_eq!(
        (detail.item.title.as_str(), detail.text.as_str()),
        ("Old name", "Text.")
    );
    skills::save(app, Some("My Skill"), &form("New", "new", "More.", Some(&detail.hash))).unwrap();
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        "---\nversion: 1.2\nname: New\ndescription: new\nlicense: MIT\nmore:\n  - a\n---\n\nMore."
    );
    skills::delete(app, "My Skill").unwrap();
    assert!(!file.exists());
    // one without any lines above
    let file = write(app, &format!("{OWN}/bare/SKILL.md"), "--- not closed\nText.");
    let detail = skills::detail(app, "bare").unwrap();
    assert_eq!(detail.text, "--- not closed\nText.");
    skills::save(app, Some("bare"), &form("Bare", "", &detail.text, Some(&detail.hash))).unwrap();
    assert!(
        fs::read_to_string(&file)
            .unwrap()
            .ends_with("---\n\n--- not closed\nText.")
    );
    assert_eq!(skills::detail(app, "bare").unwrap().text, "--- not closed\nText.");
}

/// The form changes what the user has changed in it, and no line beside that.
#[test]
fn what_was_not_changed_in_the_form_stays_as_it_was_written() {
    let long = "สวัสดี ".repeat(200);
    let long = long.trim();
    let folded = format!("description: >\n  {long}\n");
    for (above, says) in [
        (format!("name: Bills\ndescription: {long}\n"), long),
        (format!("license: MIT\nname: 'Bills'\n{folded}"), long),
        ("description: a --- b\nname: Bills\nlicense: MIT\n".into(), "a --- b"),
        ("name: Bills\ndescription: say \"hi\"\n".into(), "say \"hi\""),
        ("  name: Bills\nversion: 2\n".into(), ""),
    ] {
        let t = start(Vec::new(), json!({}), None);
        let app = &t.app;
        let file = write(
            app,
            &format!("{OWN}/bills/SKILL.md"),
            &format!("---\n{above}---\n\nOld."),
        );
        let detail = skills::detail(app, "bills").unwrap();
        assert_eq!(
            (
                detail.item.title.as_str(),
                detail.item.description.as_str(),
                detail.text.as_str()
            ),
            ("Bills", says, "Old.")
        );
        let change = form("Bills", says, "New.", Some(&detail.hash));
        skills::save(app, Some("bills"), &change).unwrap();
        let now = fs::read_to_string(&file).unwrap();
        let mut lines: Vec<_> = now.lines().collect();
        let mut were: Vec<_> = above.lines().chain(["---", "---", "", "New."]).collect();
        lines.sort_unstable();
        were.sort_unstable();
        assert_eq!(lines, were, "{now}");
        assert_eq!(skills::detail(app, "bills").unwrap().item, detail.item);
        // one that is changed has to fit
        let hash = skills::detail(app, "bills").unwrap().hash;
        let more = form("Bills", &format!("{long} more"), "New.", Some(&hash));
        let error = skills::save(app, Some("bills"), &more).unwrap_err().to_string();
        assert_eq!(error, "The description is longer than 500 characters");
    }
}

#[test]
fn a_new_skill_gets_a_name_that_is_free() {
    let t = start(Vec::new(), json!({}), None);
    let app = &t.app;
    let save = |title: &str| skills::save(app, None, &form(title, "", "x", None));
    assert_eq!(save("Bills").unwrap(), "bills");
    assert_eq!(save("bills!").unwrap(), "bills-2");
    let thai = save("อ่านบิล").unwrap();
    assert!(thai.starts_with("skill-") && thai.len() > 10, "{thai}");
    assert_eq!(skills::detail(app, &thai).unwrap().item.title, "อ่านบิล");
    // a skill nearer to the work would hide it
    write(app, "work/.waja/skills/notes/SKILL.md", "x");
    paths::set_trust(app, &go(app, "work"), true).unwrap();
    assert_eq!(save("Notes").unwrap(), "notes-2");
}

#[test]
fn what_cannot_be_kept_as_it_is_is_refused_and_nothing_is_written() {
    let t = start(Vec::new(), json!({}), None);
    let app = &t.app;
    let long = "x".repeat(64 * 1024);
    for (title, says, text, why) in [
        ("  ", "", "x", "A skill needs a name"),
        (&"n".repeat(81)[..], "", "x", "The name is longer than 80 characters"),
        (
            "n",
            &"d".repeat(501)[..],
            "x",
            "The description is longer than 500 characters",
        ),
        (">", "", "x", "The name cannot be written down as it is"),
        ("n", "\"hi\"", "x", "The description cannot be written down as it is"),
        ("a\u{202e}b", "", "x", "The name cannot be written down as it is"),
        ("n", "", &long[..], "The skill is larger than 64 KB"),
    ] {
        let error = skills::save(app, None, &form(title, says, text, None)).unwrap_err();
        assert_eq!(
            error.to_string(),
            why,
            "{:?}",
            title.chars().take(9).collect::<String>()
        );
    }
    assert!(!app.user_home().join(OWN).exists());
}

#[test]
fn a_skill_of_a_project_is_not_changed_or_deleted() {
    let t = start(Vec::new(), json!({}), None);
    let app = &t.app;
    let file = write(
        app,
        "work/.waja/skills/theirs/SKILL.md",
        "---\nname: Theirs\n---\nText.",
    );
    let linked = write(app, "elsewhere/SKILL.md", "Text.");
    fs::create_dir_all(app.user_home().join(OWN)).unwrap();
    symlink(linked.parent().unwrap(), app.user_home().join(OWN).join("linked")).unwrap();
    paths::set_trust(app, &go(app, "work"), true).unwrap();
    let detail = skills::detail(app, "theirs").unwrap();
    assert!(!detail.item.yours && detail.text == "Text.");
    for name in ["theirs", "linked"] {
        let hash = skills::detail(app, name).unwrap().hash;
        for error in [
            skills::save(app, Some(name), &form("Mine", "", "Mine.", Some(&hash))).unwrap_err(),
            skills::delete(app, name).unwrap_err(),
        ] {
            let error = error.to_string();
            assert!(
                error.contains("not one of yours") || error.contains("is a symlink"),
                "{error}"
            );
        }
    }
    assert!(file.exists() && linked.exists());
    for name in ["gone", "../skills/theirs", "", "."] {
        assert!(matches!(skills::detail(app, name), Err(Error::Lookup(_))), "{name}");
        assert!(matches!(skills::delete(app, name), Err(Error::Lookup(_))), "{name}");
    }
}

#[test]
fn one_that_was_installed_is_changed_and_deleted_like_the_others() {
    let t = start(Vec::new(), json!({}), None);
    let app = &t.app;
    let checked = run(library::stage(app, "waja:skill/write-tests")).unwrap();
    let hash = checked.hash;
    library::add(
        app,
        &checked.number,
        &Add {
            hash,
            ..Default::default()
        },
    )
    .unwrap();
    let detail = skills::detail(app, "write-tests").unwrap();
    skills::save(app, Some("write-tests"), &form("Mine", "", "Mine.", Some(&detail.hash))).unwrap();
    assert!(library::edited(app, "skill/write-tests").unwrap());
    skills::delete(app, "write-tests").unwrap();
    assert!(
        library::records(app).unwrap().is_empty(),
        "the library knows that it is gone"
    );
    let kept: Vec<_> = fs::read_dir(app.home().join("library/kept")).unwrap().collect();
    assert_eq!(kept.len(), 1);
}
