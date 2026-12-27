//! Whole agents that somebody else made. One of them gets no app and no model, and an update of it changes nothing
//! that the user has decided.
use serde_json::{Value, json};
use waja_ext::agents::files as agents;
use waja_ext::library::{self, Move};
use waja_protocol::{Add, AgentSave, AgentSettings, Change, Files, How, Kind, Runs, Source};

use super::*;

/// What a package can say of its agent, and the user of theirs.
fn settings(more: Value) -> Value {
    let mut all = json!({"v": 1, "name": "Bills", "job": "Read bills"});
    for (field, value) in more.as_object().unwrap() {
        all[field] = value.clone();
    }
    all
}

/// The folder of an agent package in the home of the user.
fn pack(t: &T, folder: &str, settings: &Value, more: &[(&str, &str)]) -> PathBuf {
    let text = settings.to_string();
    let mut files = vec![("agent.json", text.as_str()), ("AGENT.md", "Read every bill.\n")];
    files.retain(|(path, _)| more.iter().all(|(other, _)| other != path));
    files.extend(more);
    source(t, folder, &files)
}

fn add(t: &T, folder: &Path, add: Add) -> String {
    let checked = holds(t, folder);
    let add = Add {
        hash: checked.hash.clone(),
        ..add
    };
    let id = library::add(&t.app, &checked.number, &add).unwrap();
    id.strip_prefix("agent/").unwrap().to_owned()
}

fn agent(t: &T, id: &str) -> AgentSettings {
    agents::load(&t.app, id).unwrap().settings
}

fn folder(t: &T, id: &str) -> PathBuf {
    t.app.home().join("agents").join(id)
}

/// The user changes their agent in the form.
fn changes(t: &T, id: &str, change: impl FnOnce(&mut AgentSave)) {
    let agent = agents::load(&t.app, id).unwrap();
    let mut save = AgentSave {
        settings: agent.settings,
        instructions: agent.instructions,
        hash: Some(agent.hash),
    };
    change(&mut save);
    agents::save(&t.app, Some(id), &save).unwrap();
}

const NOTES: (&str, &str) = (
    "skills/notes/SKILL.md",
    "---\nname: Notes\ndescription: Take notes.\n---\nWrite.\n",
);

#[test]
fn an_agent_of_a_package_gets_no_app_and_no_model() {
    let t = home();
    let wants = settings(json!({
        "look": {"face": "cat", "color": "sky"},
        "model": {"id": "gpt-9", "effort": "high"},
        "approve": "plan",
        "files": "read",
        "skills": ["pdf"],
        "apps": {"notion": {"delete": "ask"}, "linear": {}},
        "memory": false,
        "steps": 7,
    }));
    let folder = pack(
        &t,
        "bills",
        &wants,
        &[NOTES, ("skills/notes/scripts/a.py", "print(1)\n")],
    );
    fs::set_permissions(folder.join("agent.json"), fs::Permissions::from_mode(0o755)).unwrap();
    let checked = holds(&t, &folder);
    assert_eq!(
        (checked.kind, &checked.apps),
        (Kind::Agent, &vec!["notion".to_string(), "linear".into()])
    );
    let id = add(&t, &folder, Add::default());
    assert!(agents::valid_id(&id) && id.len() == 6, "{id}");
    let mut expected = AgentSettings::checked(&wants).unwrap();
    expected.apps.clear();
    expected.model = Default::default();
    let made = agents::load(&t.app, &id).unwrap();
    assert_eq!((made.settings, &*made.instructions), (expected, "Read every bill.\n"));
    let own = self::folder(&t, &id);
    assert_eq!(read(&own.join("skills/notes/scripts/a.py")), "print(1)\n");
    assert_eq!(fs::metadata(&own).unwrap().permissions().mode() & 0o777, 0o700);
    assert_eq!(
        fs::metadata(own.join("agent.json")).unwrap().permissions().mode() & 0o777,
        0o600
    );
    let listed = library::listed(&t.app).unwrap();
    let item = listed.iter().find(|item| item.installed).unwrap();
    assert_eq!((&*item.id, &*item.name), (&*format!("agent/{id}"), &*id));
    assert_eq!((&*item.title, &*item.says, item.edited), ("Bills", "Read bills", false));
    assert_eq!(held(&t).len(), 1, "only the one that was looked at and not added");
}

#[test]
fn the_user_chooses_whether_it_may_change_files() {
    let t = home();
    for (says, chosen, gets) in [
        ("edit", Some(Files::Read), Files::Read),
        ("read", Some(Files::Edit), Files::Edit),
        ("edit", None, Files::Edit),
        ("read", None, Files::Read),
    ] {
        let folder = pack(
            &t,
            &format!("{says}-{chosen:?}"),
            &settings(json!({"files": says})),
            &[],
        );
        let files = chosen;
        let id = add(
            &t,
            &folder,
            Add {
                files,
                ..Default::default()
            },
        );
        assert_eq!(agent(&t, &id).files, gets, "{says} {chosen:?}");
    }
}

/// Every field of an agent but what it is for: what the user has, and what the newer package says.
const RIGHTS: [(&str, &str, &str); 9] = [
    ("name", r#""My bills""#, r#""Other bills""#),
    (
        "look",
        r#"{"face": "cat", "color": "sky"}"#,
        r#"{"face": "fox", "color": "leaf"}"#,
    ),
    (
        "model",
        r#"{"id": "mine", "effort": "low"}"#,
        r#"{"id": "theirs", "effort": "high"}"#,
    ),
    ("approve", r#""plan""#, r#""""#),
    ("files", r#""read""#, r#""edit""#),
    ("skills", r#"["pdf"]"#, "null"),
    (
        "apps",
        r#"{"notion": {"delete": "off"}}"#,
        r#"{"notion": {}, "stripe": {}}"#,
    ),
    ("memory", "false", "true"),
    ("steps", "5", "500"),
];

#[test]
fn an_update_never_changes_what_an_agent_may_do() {
    let json = |text: &str| serde_json::from_str::<Value>(text).unwrap();
    let all = RIGHTS.map(|(field, ..)| field);
    for fields in all.iter().map(|field| vec![*field]).chain([all.to_vec()]) {
        let t = home();
        let first = pack(
            &t,
            "bills",
            &settings(json!({})),
            &[NOTES, ("skills/old/SKILL.md", "Old.\n")],
        );
        let id = add(&t, &first, Add::default());
        changes(&t, &id, |save| {
            let mut mine = save.settings.value();
            for (field, mine_is, _) in RIGHTS.iter().filter(|(field, ..)| fields.contains(field)) {
                mine[*field] = json(mine_is);
            }
            save.settings = AgentSettings::checked(&mine).unwrap();
        });
        fs::write(folder(&t, &id).join("memory.json"), "what it knows").unwrap();
        let before = agent(&t, &id);

        let mut wants = settings(json!({}));
        for (field, _, theirs) in RIGHTS.iter().filter(|(field, ..)| fields.contains(field)) {
            wants[*field] = json(theirs);
        }
        // nothing that is taken over is new, so there is nothing to do
        let same = holds(
            &t,
            &pack(&t, "bills", &wants, &[NOTES, ("skills/old/SKILL.md", "Old.\n")]),
        );
        assert_eq!(same.same.as_deref(), Some(&*format!("agent/{id}")), "{fields:?}");
        assert!(!same.edited && same.changes.is_empty(), "{fields:?}");

        wants["job"] = json!("Read bills and add them up");
        let newer = pack(
            &t,
            "bills",
            &wants,
            &[("AGENT.md", "Add them up.\n"), NOTES, ("skills/sum/SKILL.md", "Sum.\n")],
        );
        let checked = holds(&t, &newer);
        assert!(
            !checked.edited,
            "what the user allows is no change of the package: {fields:?}"
        );
        let change = |path: &str, how| Change { path: path.into(), how };
        assert_eq!(
            checked.changes,
            [
                change("AGENT.md", How::Changed),
                change("agent.json", How::Changed),
                change("skills/old/SKILL.md", How::Removed),
                change("skills/sum/SKILL.md", How::Added),
            ]
        );
        assert_eq!(
            add(
                &t,
                &newer,
                Add {
                    files: Some(Files::Edit),
                    ..Default::default()
                }
            ),
            id
        );
        let now = agents::load(&t.app, &id).unwrap();
        let expected = AgentSettings {
            job: "Read bills and add them up".into(),
            ..before
        };
        assert_eq!(now.settings, expected, "{fields:?}");
        assert_eq!(now.instructions, "Add them up.\n");
        let own = folder(&t, &id);
        assert!(!own.join("skills/old").exists() && own.join("skills/sum/SKILL.md").exists());
        assert_eq!(read(&own.join("memory.json")), "what it knows");
        assert!(kept(&t).is_empty());
        assert!(!library::edited(&t.app, &format!("agent/{id}")).unwrap());
    }
}

/// Whose plan an agent works with is for the user to say, not for who wrote it.
#[test]
fn a_package_does_not_choose_the_program_that_does_the_work() {
    let t = home();
    let claude = settings(json!({"runs": "claude"}));
    let id = add(&t, &pack(&t, "bills", &claude, &[]), Add::default());
    assert_eq!(agent(&t, &id).runs, Runs::Waja);
    changes(&t, &id, |save| save.settings.runs = Runs::Claude);
    let newer = settings(json!({"job": "Read bills and add them up"}));
    let update = Add {
        keep: Some(false),
        ..Default::default()
    };
    assert_eq!(add(&t, &pack(&t, "bills", &newer, &[]), update), id);
    assert_eq!(agent(&t, &id).runs, Runs::Claude);
}

/// One whose settings the user broke by hand gets no right back by an update.
#[test]
fn an_update_repairs_an_agent_and_allows_no_more_than_before() {
    let t = home();
    let id = add(&t, &pack(&t, "bills", &settings(json!({})), &[]), Add::default());
    let broken = r#"{"v": 1, "name": "Bills", "job": 7, "files": "reed", "approve": "plan", "steps": 5}"#;
    fs::write(folder(&t, &id).join("agent.json"), broken).unwrap();
    let checked = holds(&t, &pack(&t, "bills", &settings(json!({})), &[("AGENT.md", "New.\n")]));
    let keep = Some(false);
    library::add(&t.app, &checked.number, &Add { keep, ..yes(&checked) }).unwrap();
    let now = agent(&t, &id);
    assert_eq!((now.files, now.steps, &*now.job), (Files::Read, Some(5), "Read bills"));
    assert_eq!(now.approve, Some(waja_protocol::PermissionMode::Plan));
}

#[test]
fn what_the_user_wrote_for_an_agent_is_kept_unless_they_say_so() {
    let next = [("AGENT.md", "Theirs.\n"), NOTES];
    for keep in [None, Some(true), Some(false)] {
        let t = home();
        let id = add(&t, &pack(&t, "bills", &settings(json!({})), &[NOTES]), Add::default());
        changes(&t, &id, |save| save.instructions = "Mine.\n".into());
        fs::write(folder(&t, &id).join("memory.json"), "what it knows").unwrap();
        let checked = holds(&t, &pack(&t, "bills", &settings(json!({})), &next));
        assert!(checked.edited);
        let done = library::add(&t.app, &checked.number, &Add { keep, ..yes(&checked) });
        let now = agents::load(&t.app, &id).unwrap().instructions;
        assert_eq!(read(&folder(&t, &id).join("memory.json")), "what it knows");
        match keep {
            None => assert!(done.unwrap_err().to_string().contains("Say whether your changes stay")),
            Some(true) => assert_eq!(now, "Mine.\n"),
            Some(false) => {
                assert_eq!(now, "Theirs.\n");
                let kept: Vec<_> = fs::read_dir(t.app.home().join("library/kept")).unwrap().collect();
                let [Ok(copy)] = &kept[..] else {
                    panic!("one copy is kept")
                };
                let copy = copy.path();
                assert_eq!(read(&copy.join("AGENT.md")), "Mine.\n");
                assert!(!copy.join("memory.json").exists(), "the memory stays with the agent");
            }
        }
    }
}

#[test]
fn a_stop_at_any_step_leaves_an_agent_with_its_memory() {
    let mut ended = [false; 2];
    for stop in 0..=Move::STEPS {
        let t = home();
        let id = add(&t, &pack(&t, "bills", &settings(json!({})), &[NOTES]), Add::default());
        fs::write(folder(&t, &id).join("memory.json"), "what it knows").unwrap();
        fs::write(folder(&t, &id).join("mine.txt"), "mine").unwrap();
        let before = state(&t);
        let checked = holds(&t, &pack(&t, "bills", &settings(json!({})), &[("AGENT.md", "New.\n")]));
        let moves = Move::adds(&t.app, &checked.number, &yes(&checked)).unwrap();
        (0..stop).for_each(|step| moves.step(&t.app, step).unwrap());
        let own = folder(&t, &id);
        if own.exists() {
            assert_eq!(
                read(&own.join("memory.json")),
                "what it knows",
                "it may work now: {stop}"
            );
        }
        let _ = fs::remove_dir_all(t.app.home().join("library/stage"));
        library::settle(&t.app).unwrap();
        let now = state(&t);
        let is_new = agents::load(&t.app, &id).unwrap().instructions == "New.\n";
        if !is_new {
            assert_eq!(now, before, "{stop}");
        }
        for (name, text) in [("memory.json", "what it knows"), ("mine.txt", "mine")] {
            assert_eq!(read(&folder(&t, &id).join(name)), text, "{stop}");
        }
        assert_eq!(folder(&t, &id).join("skills/notes").exists(), !is_new, "{stop}");
        let left = now.keys().filter(|path| path.starts_with("library/"));
        assert_eq!(left.count(), 0, "{stop}: {:?}", now.keys());
        assert!(!library::edited(&t.app, &format!("agent/{id}")).unwrap());
        ended[usize::from(is_new)] = true;
    }
    assert_eq!(ended, [true; 2]);
}

#[test]
fn a_name_that_is_taken_gets_a_number() {
    let t = home();
    let longest = "ก".repeat(40);
    for (n, (name, gets)) in [
        ("Bills", "Bills"),
        ("bills", "bills 2"),
        ("Bills", "Bills 3"),
        ("waja", "waja 2"),
        ("นักวิจัย", "นักวิจัย 2"),
        (&longest, &longest),
        (&longest, &format!("{} 2", "ก".repeat(38))),
    ]
    .into_iter()
    .enumerate()
    {
        let folder = pack(&t, &format!("from-{n}"), &settings(json!({"name": name})), &[]);
        let id = add(&t, &folder, Add::default());
        assert_eq!(agent(&t, &id).name, gets);
    }
}

#[test]
fn a_package_with_a_memory_leaves_it_out() {
    let t = home();
    let others = [
        "memory.json",
        "README.md",
        "hidden.json",
        "skills/readme.md",
        "scripts/run.sh",
        "sessions/a/meta.json",
    ];
    let mut files = vec![NOTES, ("skills/notes/more/a.md", "More.\n")];
    files.extend(others.map(|path| (path, "{}")));
    let folder_of = pack(&t, "bills", &settings(json!({})), &files);
    let checked = holds(&t, &folder_of);
    let unused: Vec<&str> = checked
        .files
        .iter()
        .filter(|file| file.unused)
        .map(|file| &*file.path)
        .collect();
    let mut expected = others.to_vec();
    expected.sort_unstable();
    assert_eq!(unused, expected, "the user is told");
    let id = add(&t, &folder_of, Add::default());
    let there: Vec<String> = state(&t)
        .into_keys()
        .filter(|path| path.starts_with("agents/"))
        .collect();
    let used = [
        "AGENT.md",
        "agent.json",
        "skills/notes/SKILL.md",
        "skills/notes/more/a.md",
    ];
    assert_eq!(there, used.map(|path| format!("agents/{id}/{path}")));
    // and what is not used does not make a newer one
    let again = holds(&t, &pack(&t, "bills", &settings(json!({})), &files[..2]));
    assert_eq!(again.same, Some(format!("agent/{id}")));
}

#[test]
fn a_skill_in_an_agent_is_looked_through_like_any_other() {
    let long = "a".repeat(65 * 1024);
    for (files, why) in [
        (vec![("skills/notes/a.md", "x")], "skills/notes has no SKILL.md"),
        (
            vec![("skills/notes/SKILL.md", &*long)],
            "skills/notes/SKILL.md is larger than 64 KB",
        ),
    ] {
        let t = home();
        let folder = pack(&t, "bills", &settings(json!({})), &files);
        let told = run(library::stage(&t.app, folder.to_str().unwrap()))
            .unwrap_err()
            .to_string();
        assert_eq!(told, format!("The package cannot be used: {why}"));
        assert!(held(&t).is_empty());
    }
}

#[test]
fn deleting_an_agent_forgets_its_package() {
    let t = home();
    let folder_of = pack(&t, "bills", &settings(json!({})), &[NOTES]);
    for edits in [false, true] {
        let id = add(&t, &folder_of, Add::default());
        fs::write(folder(&t, &id).join("memory.json"), "what it knows").unwrap();
        if edits {
            changes(&t, &id, |save| save.instructions = "Mine.\n".into());
        }
        let package = format!("agent/{id}");
        let refused = library::remove(&t.app, &package).unwrap_err().to_string();
        assert!(
            refused.contains("agent delete"),
            "its chats and its schedules go with it: {refused}"
        );
        agents::remove(&t.app, &id).unwrap();
        assert!(!folder(&t, &id).exists());
        assert!(library::records(&t.app).unwrap().is_empty());
        let left: Vec<String> = state(&t).into_keys().filter(|path| path != "library.json").collect();
        assert!(left.is_empty(), "the user was told that its memory goes: {left:?}");
        assert_eq!(holds(&t, &folder_of).replaces, None, "it can be added again");
    }
}

/// A library that cannot be read is no reason to keep an agent that the user wants to be gone.
#[test]
fn an_agent_goes_also_when_the_library_cannot_be_read() {
    let t = home();
    let id = add(&t, &pack(&t, "bills", &settings(json!({})), &[]), Add::default());
    fs::write(t.app.home().join("library.json"), r#"{"v": 2}"#).unwrap();
    agents::remove(&t.app, &id).unwrap();
    assert!(!folder(&t, &id).exists());
    assert_eq!(read(&t.app.home().join("library.json")), r#"{"v": 2}"#);
}

#[test]
fn every_agent_of_waja_in_the_library_passes_its_own_check() {
    let t = home();
    let listed = library::listed(&t.app).unwrap();
    let all: Vec<_> = listed.iter().filter(|item| item.kind == Kind::Agent).collect();
    let ids: Vec<_> = all.iter().map(|item| (&*item.id, &*item.group)).collect();
    let expected = [
        ("agent/meeting-helper", "suggested"),
        ("agent/tester", "suggested"),
        ("agent/translator", "documents"),
    ];
    assert_eq!(ids, expected);
    for item in all {
        let english = item.english.as_ref().unwrap();
        for text in [&item.title, &item.says, &english.title, &english.says, &item.version] {
            assert!(!text.is_empty(), "{}", item.id);
        }
        assert_eq!(item.source, Source::Waja { id: item.id.clone() });
        let checked = holds(&t, Path::new(&format!("waja:{}", item.id)));
        assert_eq!(format!("agent/{}", checked.name), item.id);
        assert_eq!((&checked.title, &checked.says), (&item.title, &item.says));
        assert_eq!((&checked.version, checked.apps.len()), (&item.version, 0));
        let files: Vec<_> = checked
            .files
            .iter()
            .map(|file| (&*file.path, file.unused, file.runs))
            .collect();
        assert_eq!(files, [("AGENT.md", false, false), ("agent.json", false, false)]);
        assert!(checked.files[0].size <= 4 * 1024, "{}", item.id);
        let sketch = item.agent.as_ref().unwrap();
        let settings = checked.settings.as_ref().unwrap();
        assert_eq!((&sketch.look, sketch.skills, sketch.apps.len()), (&settings.look, 0, 0));
        let reads = settings.files == Files::Read;
        assert_eq!(reads, checked.name != "tester", "{}", item.id);
        let id = library::add(&t.app, &checked.number, &yes(&checked)).unwrap();
        let listed = library::listed(&t.app).unwrap();
        let mine = listed.iter().find(|item| item.id == id).unwrap();
        assert!(mine.installed && !mine.edited && mine.newer.is_none());
        assert!(
            !listed.iter().any(|other| other.id == item.id),
            "it is not offered again"
        );
    }
}
