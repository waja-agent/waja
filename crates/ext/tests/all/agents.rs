//! The files of the lasting agents.

use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::PathBuf;

use serde_json::{Value, json};
use waja_ext::agents::files::{self, Origin};
use waja_protocol::{AgentSave, AgentSettings, Files};
use waja_util::Error;

use crate::support::{T, start};

fn home() -> T {
    start(vec![], json!({}), None)
}

fn settings(name: &str) -> AgentSettings {
    AgentSettings::checked(&json!({"v": 1, "name": name})).unwrap()
}

fn form(name: &str, instructions: &str, hash: Option<&str>) -> AgentSave {
    AgentSave {
        settings: settings(name),
        instructions: instructions.into(),
        hash: hash.map(str::to_string),
    }
}

/// Puts a file into the folder of an agent, as a user would by hand.
fn put(t: &T, id: &str, file: &str, text: &str) -> PathBuf {
    let folder = files::folder(&t.app, id).unwrap();
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join(file);
    std::fs::write(&path, text).unwrap();
    path
}

/// The reason an agent cannot be used.
fn reason(t: &T, id: &str) -> String {
    match files::load(&t.app, id) {
        Err(Error::Runtime(why)) => why,
        other => panic!("{id} should be broken: {other:?}"),
    }
}

fn refused<V: std::fmt::Debug>(result: waja_util::Result<V>) -> String {
    result.expect_err("should be refused").to_string()
}

#[test]
fn the_six_agents_of_waja_are_what_the_roles_were() {
    let t = home();
    let all = files::all(&t.app);
    let names: Vec<_> = all
        .iter()
        .map(|(id, a)| (id.as_str(), a.as_ref().unwrap().settings.name.as_str()))
        .collect();
    assert_eq!(
        names,
        [
            ("analyst", "นักวิเคราะห์"),
            ("lead", "หัวหน้าทีม"),
            ("reviewer", "ผู้ตรวจสอบ"),
            ("developer", "นักพัฒนา"),
            ("researcher", "นักวิจัย"),
            ("designer", "นักออกแบบ")
        ]
    );
    assert_eq!(
        files::BUILTIN.to_vec(),
        names.iter().map(|(id, _)| *id).collect::<Vec<_>>()
    );
    let reviewer = files::load(&t.app, "reviewer").unwrap();
    assert_eq!(
        reviewer.instructions,
        "Independently review correctness, risks and tests. Do not modify files."
    );
    assert_eq!(reviewer.origin, Origin::Builtin);
    let said: Vec<_> = all
        .iter()
        .map(|(_, a)| {
            let a = a.as_ref().unwrap();
            (
                a.settings.job.as_str(),
                a.settings.look.face.as_str(),
                a.settings.look.color.as_str(),
                a.instructions.as_str(),
            )
        })
        .collect();
    assert_eq!(
        said,
        [
            (
                "แยกเป้าหมาย ขอบเขต และข้อกำหนดทางธุรกิจ",
                "rabbit",
                "brick",
                "Identify requirements, scope and acceptance criteria."
            ),
            (
                "วางลำดับงาน แบ่งหน้าที่ และสรุปผล",
                "rabbit",
                "blue",
                "Plan the work and identify dependencies."
            ),
            (
                "ตรวจความถูกต้อง ความเสี่ยง และกรณีพิเศษ",
                "fox",
                "slate",
                "Independently review correctness, risks and tests. Do not modify files."
            ),
            (
                "เขียนโค้ด แก้บั๊ก และทดสอบการทำงาน",
                "cat",
                "sky",
                "Implement and test requested changes. Respect the requested scope."
            ),
            (
                "รวบรวมข้อมูล เปรียบเทียบหลักฐาน และระบุที่มา",
                "bear",
                "violet",
                "Gather evidence, compare sources and report uncertainty. Do not modify files."
            ),
            (
                "ออกแบบหน้าจอและลำดับการใช้งาน",
                "fox",
                "teal",
                "Design the interaction and visual layout, including edge cases."
            ),
        ]
    );
    assert!(all.iter().all(|(_, a)| {
        let s = &a.as_ref().unwrap().settings;
        s.files == Files::Edit
            && s.skills.is_none()
            && s.apps.is_empty()
            && s.approve.is_none()
            && s.model.id.is_empty()
            && s.model.effort.is_empty()
            && s.memory
            && s.steps.is_none()
    }));
}

#[test]
fn an_agent_needs_only_a_name() {
    let t = home();
    put(&t, "mine", "agent.json", r#"{"v":1,"name":"Sales"}"#);
    let agent = files::load(&t.app, "mine").unwrap();
    assert_eq!(agent.settings, settings("Sales"));
    assert_eq!(agent.instructions, "");
    assert_eq!(agent.origin, Origin::Own);

    let made = files::save(&t.app, None, &form("Stock", "Count.", Some("ignored"))).unwrap();
    let id = made.id.as_bytes();
    assert!(
        files::valid_id(&made.id) && id.len() == 6 && id.iter().any(u8::is_ascii_digit),
        "{}",
        made.id
    );
    assert_eq!(
        (made.settings.name.as_str(), made.instructions.as_str()),
        ("Stock", "Count.")
    );
    let ids: Vec<_> = files::all(&t.app).into_iter().map(|(id, _)| id).collect();
    assert_eq!(ids[..6], files::BUILTIN);
    assert_eq!(ids[6..], ["mine".to_string(), made.id], "by name: Sales, Stock");
}

#[test]
fn an_edited_agent_of_waja_hides_the_one_in_the_program_until_it_is_reset() {
    let t = home();
    let before = files::load(&t.app, "analyst").unwrap();
    let memory = put(&t, "analyst", "memory.json", "{}");
    assert_eq!(files::load(&t.app, "analyst").unwrap().origin, Origin::Builtin);
    assert_eq!(
        files::hash(&t.app, "analyst").unwrap(),
        before.hash,
        "memory is not part of it"
    );

    put(&t, "analyst", "AGENT.md", "Mine.");
    let half = files::load(&t.app, "analyst").unwrap();
    assert_eq!(
        (half.origin, half.settings.clone()),
        (Origin::Edited, before.settings.clone())
    );
    assert_ne!(half.hash, before.hash);

    let saved = files::save(&t.app, Some("analyst"), &form("Planner", "Mine.", Some(&half.hash))).unwrap();
    assert_eq!(
        (saved.origin, saved.settings.name.as_str()),
        (Origin::Edited, "Planner")
    );
    let folder = files::folder(&t.app, "analyst").unwrap();
    assert!(folder.join("agent.json").is_file() && folder.join("AGENT.md").is_file());

    files::reset(&t.app, "analyst").unwrap();
    assert_eq!(files::load(&t.app, "analyst").unwrap().hash, before.hash);
    assert_eq!(files::load(&t.app, "analyst").unwrap().origin, Origin::Builtin);
    assert!(memory.is_file());
}

#[test]
fn a_save_with_an_old_hash_is_refused_and_changes_nothing() {
    let t = home();
    let made = files::save(&t.app, None, &form("Sales", "one", None)).unwrap();
    files::save(&t.app, Some(&made.id), &form("Sales", "two", Some(&made.hash))).unwrap();
    for hash in [Some(made.hash.as_str()), None] {
        let why = refused(files::save(&t.app, Some(&made.id), &form("Sales", "three", hash)));
        assert!(why.starts_with("The agent was changed since it was read"), "{why}");
    }
    assert_eq!(files::load(&t.app, &made.id).unwrap().instructions, "two");
    let gone = files::save(&t.app, Some("nobody1"), &form("x", "", Some(&made.hash)));
    assert!(matches!(gone, Err(Error::Lookup(_))), "{gone:?}");
}

#[test]
fn a_form_past_the_limits_is_not_written() {
    let t = home();
    let mut save = form("Sales", "", None);
    save.settings.name = "a@b".into();
    assert!(refused(files::save(&t.app, None, &save)).starts_with("name: "));
    let long = form("Sales", &"a".repeat(32 * 1024 + 1), None);
    assert!(refused(files::save(&t.app, None, &long)).starts_with("instructions: "));
    let mut large = form("Sales", "", None);
    large
        .settings
        .apps
        .insert("app".into(), json!({"t".repeat(64 * 1024): "off"}));
    assert!(refused(files::save(&t.app, None, &large)).starts_with("agent.json is larger"));
    assert_eq!(files::all(&t.app).len(), 6);

    let mut spaced = form("Sales", "", None);
    spaced.settings.name = " Sales ".into();
    assert_eq!(files::save(&t.app, None, &spaced).unwrap().settings.name, "Sales");
}

#[test]
fn two_agents_cannot_have_names_that_read_the_same() {
    let t = home();
    let first = files::save(&t.app, None, &form("Sales", "", None)).unwrap();
    files::set_hidden(&t.app, &first.id, true).unwrap();
    for name in [" sales ", "SALES", "นักพัฒนา"] {
        let mut save = form("x", "", None);
        save.settings.name = name.into();
        assert_eq!(
            refused(files::save(&t.app, None, &save)),
            "name: another agent has this name",
            "{name}"
        );
    }
    files::save(&t.app, Some(&first.id), &form("sales", "", Some(&first.hash))).unwrap();
}

#[test]
fn a_broken_file_is_listed_with_its_reason() {
    let t = home();
    put(&t, "json", "agent.json", "{");
    put(&t, "field", "agent.json", r#"{"v":1,"name":"a","key":"s"}"#);
    put(&t, "later", "agent.json", r#"{"v":2,"name":"b"}"#);
    put(&t, "empty", "memory.json", "{}");
    let real = put(&t, "linked", "real.json", r#"{"v":1,"name":"c"}"#);
    symlink(&real, real.with_file_name("agent.json")).unwrap();
    symlink(
        files::folder(&t.app, "linked").unwrap(),
        files::folder(&t.app, "folder").unwrap(),
    )
    .unwrap();
    put(&t, "big", "agent.json", r#"{"v":1,"name":"d"}"#);
    put(&t, "big", "AGENT.md", &"a".repeat(32 * 1024 + 1));
    put(&t, "developer", "agent.json", "[]");
    std::fs::create_dir_all(files::folder(&t.app, "analyst").unwrap().with_file_name(".gone-ab")).unwrap();

    for (id, part) in [
        ("json", "agent.json: "),
        ("field", "key: is not a known field"),
        ("later", "v: must be 1"),
        ("empty", "agent.json is missing"),
        ("linked", "agent.json is a symlink"),
        ("folder", "the folder is a symlink"),
        ("big", "AGENT.md is larger than 32 KB"),
        ("developer", "agent.json: "),
    ] {
        let why = reason(&t, id);
        assert!(why.contains(part), "{id}: {why}");
    }
    let all = files::all(&t.app);
    let broken: Vec<_> = all
        .iter()
        .filter(|(_, a)| a.is_err())
        .map(|(id, _)| id.as_str())
        .collect();
    assert_eq!(
        broken,
        [
            "developer",
            "big",
            "empty",
            "field",
            "folder",
            "json",
            "later",
            "linked"
        ]
    );
    assert_eq!(all.len(), 13);
    assert!(matches!(files::load(&t.app, "nobody"), Err(Error::Lookup(_))));
    assert!(matches!(files::load(&t.app, "../x"), Err(Error::Lookup(_))));

    // broken, not newer: a save with the hash of what is there repairs it
    for id in ["json", "empty", "big", "developer"] {
        let hash = files::hash(&t.app, id).unwrap();
        files::save(&t.app, Some(id), &form(&format!("mended {id}"), "", Some(&hash))).unwrap();
    }
}

#[test]
fn a_file_of_a_later_version_is_not_written_over() {
    let t = home();
    let text = r#"{"v":2,"name":"b"}"#;
    let path = put(&t, "later", "agent.json", text);
    let hash = files::hash(&t.app, "later").unwrap();
    let why = refused(files::save(&t.app, Some("later"), &form("b", "", Some(&hash))));
    assert!(why.contains("newer"), "{why}");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
    assert!(!path.with_file_name("AGENT.md").exists());

    let hidden = path.parent().unwrap().with_file_name("hidden.json");
    let text = r#"{"v":2,"ids":[]}"#;
    std::fs::write(&hidden, text).unwrap();
    assert!(refused(files::hidden(&t.app)).contains("newer"));
    assert!(refused(files::set_hidden(&t.app, "lead", true)).contains("newer"));
    assert_eq!(std::fs::read_to_string(&hidden).unwrap(), text);
}

#[test]
fn files_are_private() {
    let t = home();
    let made = files::save(&t.app, None, &form("Sales", "x", None)).unwrap();
    files::set_hidden(&t.app, &made.id, true).unwrap();
    let folder = files::folder(&t.app, &made.id).unwrap();
    let mode = |path: PathBuf| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
    let agents = folder.parent().unwrap().to_path_buf();
    assert_eq!(mode(agents.clone()), 0o700);
    assert_eq!(mode(folder.clone()), 0o700);
    for file in [
        folder.join("agent.json"),
        folder.join("AGENT.md"),
        agents.join("hidden.json"),
    ] {
        assert_eq!(mode(file.clone()), 0o600, "{}", file.display());
    }
    let kept: Value = serde_json::from_str(&std::fs::read_to_string(agents.join("hidden.json")).unwrap()).unwrap();
    assert_eq!(kept, json!({"v": 1, "ids": [made.id]}));
}

#[test]
fn an_agent_of_waja_cannot_be_deleted_but_hidden() {
    let t = home();
    assert!(refused(files::remove(&t.app, "lead")).contains("comes with Waja"));
    files::set_hidden(&t.app, "lead", true).unwrap();
    assert_eq!(files::hidden(&t.app).unwrap().into_iter().collect::<Vec<_>>(), ["lead"]);
    assert_eq!(files::all(&t.app).len(), 6, "a hidden one is still listed");
    files::set_hidden(&t.app, "lead", false).unwrap();
    assert!(files::hidden(&t.app).unwrap().is_empty());
    assert!(matches!(
        files::set_hidden(&t.app, "nobody1", true),
        Err(Error::Lookup(_))
    ));

    let made = files::save(&t.app, None, &form("Sales", "", None)).unwrap();
    assert!(refused(files::reset(&t.app, &made.id)).contains("comes with Waja"));
    put(&t, &made.id, "memory.json", "{}");
    files::remove(&t.app, &made.id).unwrap();
    let agents = files::folder(&t.app, "lead").unwrap().parent().unwrap().to_path_buf();
    let left: Vec<_> = std::fs::read_dir(agents)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(left, ["hidden.json"]);
    assert!(matches!(files::remove(&t.app, &made.id), Err(Error::Lookup(_))));
}

#[test]
fn a_reset_is_refused_when_its_name_was_taken() {
    let t = home();
    let shipped = files::load(&t.app, "reviewer").unwrap();
    let renamed = files::save(&t.app, Some("reviewer"), &form("Critic", "Mine.", Some(&shipped.hash))).unwrap();
    files::save(&t.app, None, &form(&shipped.settings.name, "", None)).unwrap();

    assert_eq!(
        refused(files::reset(&t.app, "reviewer")),
        "name: another agent has this name"
    );
    let after = files::load(&t.app, "reviewer").unwrap();
    assert_eq!((after.origin, after.hash), (Origin::Edited, renamed.hash));
}

#[test]
fn a_reset_that_stops_half_way_keeps_the_settings() {
    let t = home();
    let settings = put(&t, "lead", "agent.json", r#"{"v":1,"name":"Boss","files":"read"}"#);
    std::fs::create_dir(settings.with_file_name("AGENT.md")).unwrap();
    assert!(files::reset(&t.app, "lead").is_err());
    assert!(settings.is_file());
}

#[test]
fn a_reset_does_not_delete_a_file_of_a_later_version() {
    let t = home();
    let text = r#"{"v":2,"name":"b"}"#;
    let settings = put(&t, "lead", "agent.json", text);
    let instructions = put(&t, "lead", "AGENT.md", "Theirs.");
    let why = refused(files::reset(&t.app, "lead"));
    assert_eq!(why, "The agent was written by a newer Waja and is not written over");
    assert_eq!(std::fs::read_to_string(&settings).unwrap(), text);
    assert_eq!(std::fs::read_to_string(&instructions).unwrap(), "Theirs.");

    // a link is removed, whatever is behind it
    let real = settings.with_file_name("real.json");
    std::fs::rename(&settings, &real).unwrap();
    symlink(&real, &settings).unwrap();
    files::reset(&t.app, "lead").unwrap();
    assert_eq!(files::load(&t.app, "lead").unwrap().origin, Origin::Builtin);
    assert_eq!(std::fs::read_to_string(&real).unwrap(), text);
}
