//! The lasting agents: their files, and what a chat that is bound to one may use.

use std::cell::Cell;
use std::collections::BTreeSet;
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use futures_util::future::LocalBoxFuture;
use serde_json::{Value, json};
use tokio::time::timeout;
use waja_ai_replay::{CassetteTransport, Reply, chat_text, chat_tool_calls, script, status};
use waja_core::boot::Table;
use waja_core::config::Settings;
use waja_core::hooks::Setup;
use waja_core::kernel::{self, Outcome};
use waja_core::testing::run;
use waja_core::{App, commands, config};
use waja_ext::agents::files::{self, Origin};
use waja_ext::agents::notes;
use waja_ext::tools::{self, ToolResult};
use waja_ext::{agent, agents, chat, gate, llm, skills};
use waja_protocol::{AgentNote, AgentSave, AgentSettings, Files, PermissionMode, Permissions};
use waja_util::{Error, Result};

use crate::agent::{answer, conversation, tool};
use crate::support::{T, URL, again, agent, start};
use crate::tree::write;
use crate::workspace::hold_reads;

const TABLE: Table = Table {
    modules: waja_ext::MODULES,
    plugins: &[],
};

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
    fs::create_dir_all(&folder).unwrap();
    let path = folder.join(file);
    fs::write(&path, text).unwrap();
    path
}

/// The reason an agent cannot be used.
fn reason(t: &T, id: &str) -> String {
    match files::load(&t.app, id) {
        Err(Error::Runtime(why)) => why,
        other => panic!("{id} should be broken: {other:?}"),
    }
}

fn refused<V: std::fmt::Debug>(result: Result<V>) -> String {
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
    fs::create_dir_all(files::folder(&t.app, "analyst").unwrap().with_file_name(".gone-ab")).unwrap();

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
    assert_eq!(fs::read_to_string(&path).unwrap(), text);
    assert!(!path.with_file_name("AGENT.md").exists());

    let hidden = path.parent().unwrap().with_file_name("hidden.json");
    let text = r#"{"v":2,"ids":[]}"#;
    fs::write(&hidden, text).unwrap();
    assert!(refused(files::hidden(&t.app)).contains("newer"));
    assert!(refused(files::set_hidden(&t.app, "lead", true)).contains("newer"));
    assert_eq!(fs::read_to_string(&hidden).unwrap(), text);
}

#[test]
fn files_are_private() {
    let t = home();
    let made = files::save(&t.app, None, &form("Sales", "x", None)).unwrap();
    files::set_hidden(&t.app, &made.id, true).unwrap();
    let folder = files::folder(&t.app, &made.id).unwrap();
    let mode = |path: PathBuf| fs::metadata(path).unwrap().permissions().mode() & 0o777;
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
    let kept: Value = serde_json::from_str(&fs::read_to_string(agents.join("hidden.json")).unwrap()).unwrap();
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
    let left: Vec<_> = fs::read_dir(agents).unwrap().map(|e| e.unwrap().file_name()).collect();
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
    fs::create_dir(settings.with_file_name("AGENT.md")).unwrap();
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
    assert_eq!(fs::read_to_string(&settings).unwrap(), text);
    assert_eq!(fs::read_to_string(&instructions).unwrap(), "Theirs.");

    // a link is removed, whatever is behind it
    let real = settings.with_file_name("real.json");
    fs::rename(&settings, &real).unwrap();
    symlink(&real, &settings).unwrap();
    files::reset(&t.app, "lead").unwrap();
    assert_eq!(files::load(&t.app, "lead").unwrap().origin, Origin::Builtin);
    assert_eq!(fs::read_to_string(&real).unwrap(), text);
}

/// The tools the model may call now.
fn offered(app: &App) -> BTreeSet<String> {
    tools::list_tools(app)
        .unwrap()
        .into_iter()
        .map(|tool| tool.name)
        .collect()
}

async fn call(app: &App, name: &str, args: Value) -> String {
    let call = json!({"function": {"name": name, "arguments": args.to_string()}});
    tools::run(app, call).await.unwrap()
}

/// What the request `index` tells the model ahead of the conversation.
fn system(t: &T, index: usize) -> String {
    let body = t.model.requests()[index].body.clone().unwrap();
    body["messages"][0]["content"].as_str().unwrap().to_string()
}

fn section(app: &App, name: &str) -> Option<String> {
    let all = agent::sections(app).unwrap();
    all.into_iter().find(|(have, _)| have == name).map(|(_, text)| text)
}

fn meta(folder: &Path) -> Value {
    serde_json::from_str(&fs::read_to_string(folder.join("meta.json")).unwrap()).unwrap()
}

fn ids(names: &[&str]) -> Vec<String> {
    names.iter().map(ToString::to_string).collect()
}

#[test]
fn an_agent_that_reads_has_no_way_to_change_anything() {
    let t = start(
        vec![
            chat_tool_calls(&[("c", "terminal", r#"{"command":"touch made"}"#)]),
            chat_text("ok"),
        ],
        json!({}),
        None,
    );
    agent(&t, "reads", json!({"v":1,"name":"อ่าน","files":"read"}));
    run(async {
        agents::bind(&t.app, "reads", &[]).unwrap();
        let names = offered(&t.app);
        for gone in [
            "terminal", "write", "edit", "patch", "execute", "revert", "session", "mcp", "fetch", "wait",
        ] {
            assert!(!names.contains(gone), "{gone}");
        }
        assert!(
            names.is_superset(
                &["read", "glob", "grep", "read_output", "memory"]
                    .map(String::from)
                    .into()
            )
        );
        agent::turn(&t.app, "ทำไฟล์").await.unwrap();
    });
    let sent = t.model.requests()[1].body.clone().unwrap()["messages"].to_string();
    assert!(sent.contains("Unknown tool") && !t.app.cwd().join("made").exists());
}

fn harmless(_app: &App, _args: Settings) -> LocalBoxFuture<'_, Result<ToolResult>> {
    Box::pin(async { Ok(ToolResult::text("ran")) })
}

/// Tools of somebody else: new ones, and some that take the names of Waja's own.
fn with_strangers(setup: &mut Setup) -> Result<()> {
    tools::register(setup, |_| Ok(tool("deploy", harmless)));
    tools::register(setup, |_| Ok(tool("grep", harmless)));
    tools::register(setup, |_| Ok(tool("memory", harmless)));
    tools::register(setup, |_| Ok(tool("delegate", harmless)));
    tools::register(setup, |_| Ok(tool("ask_user", harmless)));
    Ok(())
}

/// A config that turns on all that Waja can offer.
fn everything() -> Value {
    json!({
        "code_mode": {"full": true, "fetch_origins": ["https://example.test"]},
        "session_messaging": true,
        "mcp": {"servers": {"hidden": {"type": "remote", "url": "https://example.test/mcp"}}},
        "websearch": {"default": "web", "providers": {"web": {"type": "tavily", "key": "k"}}},
    })
}

#[test]
fn an_agent_that_reads_gets_only_what_is_known_to_read() {
    let t = start(
        vec![chat_text("ok"), chat_text("ok")],
        everything(),
        Some(with_strangers),
    );
    let app = &t.app;
    write(app, ".waja/config/.waja/skills/one/SKILL.md", "One.");
    write(app, ".waja/config/.waja/references/rates.md", "7");
    run(kernel::run(app, vec!["help".into()])).unwrap();
    tools::offer_todo(app, true);
    let all = offered(app);
    for there in ["deploy", "execute", "mcp", "session", "terminal", "session_read"] {
        assert!(all.contains(there), "{there}: {all:?}");
    }
    agent(&t, "reads", json!({"v":1,"name":"a","files":"read"}));
    agents::bind(app, "reads", &[]).unwrap();
    assert!(agents::reads_only(app).unwrap());
    let left = [
        "read",
        "glob",
        "read_output",
        "todo",
        "skill",
        "reference",
        "websearch",
        "ask_user",
        "delegate",
    ];
    assert_eq!(
        offered(app),
        left.map(String::from).into(),
        "neither what is unknown nor what only has the name"
    );
    run(async {
        for (name, args) in [
            ("execute", json!({"code": "await Bun.write('made','x')"})),
            (
                "execute",
                json!({"steps": [{"as":"a","tool":"write","args":{"path":"made","content":"x"}}]}),
            ),
            ("write", json!({"path":"made","content":"x"})),
            ("bash", json!({"command":"touch made"})),
            ("deploy", json!({})),
            ("grep", json!({"pattern":"x"})),
        ] {
            let said = call(app, name, args.clone()).await;
            assert!(said.starts_with("Error: Unknown tool"), "{name}: {said}");
            let Value::Object(args) = args else { unreachable!() };
            let past = tools::invoke(app, name, args).await;
            assert!(past.is_err_and(|e| e.to_string().starts_with("Unknown tool")), "{name}");
        }
        // a role narrows further and gives nothing back
        for line in ["/build make it", "/general make it"] {
            commands::run(app, line).await.unwrap();
        }
    });
    let requests = t.model.requests();
    assert_eq!(requests.len(), 2);
    for request in requests {
        let tools = request.body.unwrap()["tools"].to_string();
        assert!(
            !tools.contains(r#""write""#) && !tools.contains(r#""terminal""#),
            "{tools}"
        );
    }
    assert!(!app.cwd().join("made").exists());
}

#[test]
fn a_worker_gets_no_more_than_those_who_called_it() {
    let t = home();
    let app = &t.app;
    for (name, skill) in [("one", "One."), ("two", "Two.")] {
        write(app, &format!(".waja/config/.waja/skills/{name}/SKILL.md"), skill);
    }
    run(kernel::run(app, vec!["help".into()])).unwrap();
    agent(&t, "edits", json!({"v":1,"name":"a","skills":["one","two"]}));
    agent(&t, "reads", json!({"v":1,"name":"b","files":"read","skills":["two"]}));
    agent(&t, "leads", json!({"v":1,"name":"c"}));
    agents::bind(app, "edits", &ids(&["leads", "reads"])).unwrap();
    let names = offered(app);
    for gone in ["write", "edit", "patch", "terminal", "execute"] {
        assert!(!names.contains(gone), "{gone}");
    }
    assert!(agents::reads_only(app).unwrap());
    assert_eq!(agents::current(app).unwrap().unwrap().id, "edits");
    let callers: Vec<_> = agents::within(app).unwrap().iter().map(|a| a.id.clone()).collect();
    assert_eq!(callers, ["leads", "reads"], "from the leader down");
    assert_eq!(skills::skills(app).into_keys().collect::<Vec<_>>(), ["two"]);
}

#[test]
fn waja_itself_is_bound_to_nobody() {
    let t = start(vec![], everything(), Some(with_strangers));
    let app = &t.app;
    let (tools, sections) = (tools::schemas(app).unwrap(), agent::sections(app).unwrap());
    chat::new(app, "").unwrap();
    assert!(agents::current(app).unwrap().is_none());
    assert!(agents::within(app).unwrap().is_empty());
    assert!(!agents::reads_only(app).unwrap());
    assert_eq!(tools::schemas(app).unwrap(), tools);
    assert_eq!(agent::sections(app).unwrap(), sections);
    assert!(!sections.iter().any(|(name, _)| name == "agent"));
}

#[test]
fn an_agent_without_apps_has_no_server_and_is_told_of_none() {
    let t = start(vec![], everything(), None);
    let app = &t.app;
    let told = |app: &App| Value::from(tools::schemas(app).unwrap()).to_string().contains("hidden");
    assert!(offered(app).contains("mcp") && told(app));
    agent(&t, "edits", json!({"v":1,"name":"a"}));
    agents::bind(app, "edits", &[]).unwrap();
    let names = offered(app);
    assert!(!names.contains("mcp") && names.contains("execute") && names.contains("write"));
    assert!(!told(app));
    let said = run(call(app, "execute", json!({"code": "await tools.hidden.find({})"})));
    assert!(said.starts_with("Error:"), "{said}");
    assert!(t.model.requests().is_empty(), "no server was asked");
}

#[test]
fn an_agent_sees_only_its_skills_in_the_prompt_and_in_the_tool() {
    for (chosen, seen) in [
        (Some(json!(["two", "gone"])), vec!["two"]),
        (Some(json!([])), vec![]),
        (None, vec!["one", "two"]),
    ] {
        let t = home();
        let app = &t.app;
        for name in ["one", "two"] {
            let file = format!(".waja/config/.waja/skills/{name}/SKILL.md");
            write(app, &file, &format!("---\nname: Skill {name}\n---\nDo {name}."));
        }
        run(kernel::run(app, vec!["help".into()])).unwrap();
        let mut settings = json!({"v":1,"name":"a"});
        if let Some(chosen) = &chosen {
            settings["skills"] = chosen.clone();
        }
        agent(&t, "mine", settings);
        agents::bind(app, "mine", &[]).unwrap();
        assert_eq!(skills::skills(app).into_keys().collect::<Vec<_>>(), seen);
        assert_eq!(offered(app).contains("skill"), !seen.is_empty());
        let prompt = section(app, "skills").unwrap_or_default();
        run(async {
            for name in ["one", "two"] {
                let here = seen.contains(&name);
                assert_eq!(prompt.contains(&format!("Skill {name}")), here, "{name} of {chosen:?}");
                let said = call(app, "skill", json!({"name": name})).await;
                assert_eq!(said.contains(&format!("Do {name}.")), here, "{said}");
            }
        });
    }
}

#[test]
fn a_skill_of_an_agent_is_its_own() {
    let t = home();
    let app = &t.app;
    for name in ["one", "two"] {
        write(
            app,
            &format!(".waja/config/.waja/skills/{name}/SKILL.md"),
            "Of everybody.",
        );
    }
    agent(&t, "mine", json!({"v":1,"name":"a","skills":["two","own"]}));
    agent(&t, "other", json!({"v":1,"name":"b"}));
    agent(&t, "few", json!({"v":1,"name":"c","skills":["one"]}));
    for name in ["two", "own", "more"] {
        let text = format!("---\nname: My {name}\n---\nOf the agent.");
        write(app, &format!(".waja/agents/mine/skills/{name}/SKILL.md"), &text);
    }
    run(kernel::run(app, vec!["help".into()])).unwrap();
    let seen = || -> Vec<(String, String)> {
        let all = skills::skills(app).into_iter();
        all.map(|(name, skill)| (name, skill.title)).collect()
    };
    let named = |all: &[(&str, &str)]| -> Vec<(String, String)> {
        all.iter()
            .map(|(name, title)| (name.to_string(), title.to_string()))
            .collect()
    };
    let own = named(&[("more", "My more"), ("own", "My own"), ("two", "My two")]);
    let global = named(&[("one", "one"), ("two", "two")]);
    assert_eq!(seen(), global, "Waja itself");

    agents::bind(app, "mine", &[]).unwrap();
    assert_eq!(seen(), own, "the one of the agent goes before another of its name");
    let prompt = section(app, "skills").unwrap();
    assert!(prompt.contains("agents/mine/skills/own/SKILL.md | My own"), "{prompt}");
    let said = run(call(app, "skill", json!({"name": "two"})));
    assert!(said.contains("Of the agent."), "{said}");

    chat::new(app, "").unwrap();
    agents::bind(app, "other", &ids(&["mine"])).unwrap();
    assert_eq!(seen(), named(&[("two", "two")]), "one that it calls gets none of them");
    chat::new(app, "").unwrap();
    agents::bind(app, "mine", &ids(&["few"])).unwrap();
    assert_eq!(seen(), own, "it has them whoever calls it");
}

#[test]
fn an_agent_is_not_told_that_its_own_skill_is_gone() {
    let t = start(vec![chat_text("one")], json!({}), None);
    let app = &t.app;
    agent(&t, "mine", json!({"v":1,"name":"a","skills":["own","gone"]}));
    write(app, ".waja/agents/mine/skills/own/SKILL.md", "Mine.");
    agents::bind(app, "mine", &[]).unwrap();
    assert_eq!(run(answer(app, "hello")), Outcome::Done);
    let out = t.world.out.text();
    assert!(out.contains("The skill gone of this agent"), "{out}");
    assert!(!out.contains("The skill own"), "{out}");
}

#[test]
fn the_instructions_stand_in_the_prompt_and_a_change_is_told_with_the_next_message() {
    let t = start(
        vec![chat_text("one"), chat_text("two"), chat_text("three")],
        json!({}),
        None,
    );
    let app = &t.app;
    agent(&t, "sales", json!({"v":1,"name":"เลขา","job":"สรุปยอด"}));
    put(&t, "sales", "AGENT.md", "Numbers first.");
    agents::bind(app, "sales", &[]).unwrap();
    assert_eq!(run(answer(app, "first")), Outcome::Done);
    let told = "You are \"เลขา\", an agent of Waja. Your job: สรุปยอด\n\nNumbers first.";
    assert!(
        system(&t, 0).contains(&agent::section("agent", told)),
        "{}",
        system(&t, 0)
    );

    put(&t, "sales", "AGENT.md", "Names first.");
    assert_eq!(run(answer(app, "second")), Outcome::Done);
    assert_eq!(system(&t, 1), system(&t, 0), "what was sent stays");
    let last = conversation(app)[3].to_string();
    let changed = agent::CHANGED.replace("{name}", "agent");
    assert!(last.contains(&changed) && last.contains("Names first."), "{last}");
    assert_eq!(run(answer(app, "third")), Outcome::Done);
    assert_eq!(conversation(app)[5]["content"], "third", "told once");

    agent(&t, "sales", json!({"v":1,"name":"เลขา"}));
    put(&t, "sales", "AGENT.md", "\n");
    assert_eq!(section(app, "agent").unwrap(), "You are \"เลขา\", an agent of Waja.");
}

/// Writes `text` as the settings of the agent `mine`, as a form would that is saved meanwhile.
fn rewrite(app: &App, args: Settings) -> LocalBoxFuture<'_, Result<ToolResult>> {
    Box::pin(async move {
        let file = app.home().join("agents/mine/agent.json");
        fs::write(file, args["text"].as_str().unwrap())?;
        Ok(ToolResult::text("written"))
    })
}

fn with_rewrite(setup: &mut Setup) -> Result<()> {
    tools::register(setup, |_| {
        let mut tool = tool("rewrite", rewrite);
        tool.parameters = json!({"type": "object", "properties": {"text": {"type": "string"}}});
        Ok(tool)
    });
    Ok(())
}

#[test]
fn a_turn_keeps_what_it_began_with() {
    let reads = r#"{"v":1,"name":"a","files":"read"}"#;
    for (text, next) in [
        (reads, None),
        ("{", Some("The agent mine cannot be used: agent.json: ")),
    ] {
        let given = json!({ "text": text }).to_string();
        let t = start(
            vec![
                chat_tool_calls(&[("c1", "rewrite", &given)]),
                chat_tool_calls(&[("c2", "write", r#"{"path":"during","content":"x"}"#)]),
                chat_text("ok"),
                chat_tool_calls(&[("c3", "write", r#"{"path":"after","content":"x"}"#)]),
                chat_text("ok"),
            ],
            json!({}),
            Some(with_rewrite),
        );
        let app = &t.app;
        agent(&t, "mine", json!({"v":1,"name":"a"}));
        agents::bind(app, "mine", &[]).unwrap();
        assert_eq!(run(answer(app, "go")), Outcome::Done);
        assert!(app.cwd().join("during").exists(), "{:?}", conversation(app));
        // between turns nothing of the last one counts
        match next {
            None => assert!(!offered(app).contains("write")),
            Some(why) => assert!(tools::list_tools(app).is_err_and(|e| e.to_string().starts_with(why))),
        }
        let outcome = run(answer(app, "go")); // read anew
        match (outcome, next) {
            (Outcome::Done, None) => {}
            (Outcome::Failed(said), Some(why)) if said.starts_with(why) => {}
            (outcome, _) => panic!("{outcome:?}"),
        }
        assert!(!app.cwd().join("after").exists());
    }
}

#[test]
fn the_agent_of_one_chat_decides_nothing_in_another() {
    let t = home();
    let app = &t.app;
    chat::write(app, &chat::fresh(app, "plain"), &[], Some(&[])).unwrap();
    agent(&t, "reads", json!({"v":1,"name":"a","files":"read"}));
    agents::bind(app, "reads", &[]).unwrap();
    let bound = chat::open_id(app).unwrap();
    let now = |app: &App| (agents::current(app).unwrap().is_some(), offered(app).contains("write"));
    run(async {
        // in the middle of a turn too
        let turn = agent::TURN.call(app, String::new(), |app, _| {
            Box::pin(async move {
                assert_eq!(now(app), (true, false));
                chat::load(app, "plain", false)?;
                assert_eq!(now(app), (false, true));
                assert_eq!(section(app, "agent"), None);
                Ok(())
            })
        });
        turn.await.unwrap();
        assert_eq!(now(app), (false, true));
        chat::load(app, &bound, false).unwrap();
        assert_eq!(now(app), (true, false));
        chat::new(app, "").unwrap();
        assert_eq!(now(app), (false, true));
    });
}

/// How many turns began, as the outermost of the other hooks sees it.
#[derive(Default)]
struct Began(Cell<u32>);

fn with_count(setup: &mut Setup) -> Result<()> {
    setup.wrap_async(&agent::TURN, -10_001, |app, call, next| {
        Box::pin(async move {
            let began = app.state::<Began>();
            began.0.set(began.0.get() + 1);
            next.run(app, call).await
        })
    });
    Ok(())
}

#[test]
fn a_chat_whose_agent_is_gone_or_broken_begins_no_turn() {
    let broken = Some(r#"{"v":1,"name":"a","files":"all"}"#);
    let is_gone = "The agent {id} of this chat is gone. Run waja chat release {chat} to go on with Waja";
    let is_broken = "The agent {id} cannot be used: agent.json: files: must be edit or read";
    let cases = [
        ("mine", None, is_gone),
        ("mine", broken, is_broken),
        ("boss", None, is_gone),
        ("boss", broken, is_broken),
    ];
    for (id, text, why) in cases {
        let t = start(vec![chat_text("one"), chat_text("never")], json!({}), Some(with_count));
        let app = &t.app;
        write(app, ".waja/config/.waja/skills/one/SKILL.md", "One.");
        run(kernel::run(app, vec!["help".into()])).unwrap();
        agent(&t, "mine", json!({"v":1,"name":"a","files":"read"}));
        agent(&t, "boss", json!({"v":1,"name":"b"}));
        agents::bind(app, "mine", &ids(&["boss"])).unwrap();
        assert_eq!(run(answer(app, "first")), Outcome::Done);
        let (chat, kept) = (chat::open_id(app).unwrap(), conversation(app));
        let folder = files::folder(app, id).unwrap();
        match text {
            Some(text) => fs::write(folder.join("agent.json"), text).unwrap(),
            None => fs::remove_dir_all(folder).unwrap(),
        }

        let why = why.replace("{id}", id).replace("{chat}", &chat);
        assert_eq!(run(answer(app, "second")), Outcome::Failed(why.clone()));
        run(async {
            for line in ["/build go", "/structured {\"type\":\"object\"} go", "/compact"] {
                assert_eq!(commands::run(app, line).await.unwrap_err().to_string(), why, "{line}");
            }
        });
        assert_eq!(t.model.requests().len(), 1, "the model is not asked");
        assert_eq!(app.state::<Began>().0.get(), 1, "nothing else of a turn runs");
        assert_eq!(conversation(app), kept, "the message is not in the conversation");

        // nowhere does Waja stand in with its own rights
        assert_eq!(tools::list_tools(app).err().unwrap().to_string(), why);
        assert_eq!(refused(agent::sections(app)), why);
        assert_eq!(refused(agents::current(app)), why);
        assert_eq!(refused(agents::within(app)), why);
        assert_eq!(refused(agents::reads_only(app)), why);
        assert!(skills::skills(app).is_empty());
        assert!(run(call(app, "write", json!({"path":"made","content":"x"}))).starts_with("Error:"));
        assert!(!app.cwd().join("made").exists());

        let t = again(t, &TABLE, &[], vec![]);
        t.world.input.set_tty(true);
        t.world.out.set_tty(true);
        chat::load(&t.app, &chat, false).unwrap();
        run(kernel::start(&t.app)).unwrap();
        assert_eq!(conversation(&t.app), kept, "it can still be read");
    }
}

#[test]
fn a_chat_with_words_nobody_wrote_there_is_not_taken_for_waja() {
    for (key, value) in [
        ("agent", json!(null)),
        ("agent", json!(5)),
        ("agent", json!("")),
        ("within", json!(["lead"])),
        ("within", json!("lead")),
    ] {
        let t = home();
        chat::new(&t.app, "").unwrap();
        chat::update(&t.app, key, Some(value.clone())).unwrap();
        assert!(tools::list_tools(&t.app).is_err(), "{key}: {value}");
        assert!(agents::current(&t.app).is_err(), "{key}: {value}");
        assert!(agents::reads_only(&t.app).is_err(), "{key}: {value}");
        assert!(chat::change(&t.app, "", "").is_err(), "{key}: {value}");
    }
}

#[test]
fn a_chat_with_messages_takes_no_agent() {
    let t = start(vec![chat_text("one")], json!({}), None);
    let app = &t.app;
    agent(&t, "reads", json!({"v":1,"name":"a","files":"read"}));
    agent(&t, "wrong", json!({"v":1,"name":"b","key":"s"}));
    let free = |app: &App| {
        let meta = chat::meta(app);
        !meta.contains_key("agent") && !meta.contains_key("within")
    };
    // what cannot be loaded binds nothing, neither the agent nor who called it
    for (id, within) in [("nobody", vec![]), ("wrong", vec![]), ("reads", ids(&["wrong"]))] {
        refused(agents::bind(app, id, &within));
        assert!(free(app), "{id}");
    }
    assert_eq!(
        refused(agents::bind(app, "wrong", &[])),
        "The agent wrong cannot be used: agent.json: key: is not a known field"
    );
    assert_eq!(run(answer(app, "first")), Outcome::Done);
    assert_eq!(
        refused(agents::bind(app, "reads", &[])),
        "An agent requires a fresh chat"
    );
    assert!(free(app));

    let t = home();
    agent(&t, "reads", json!({"v":1,"name":"a","files":"read"}));
    agents::bind(&t.app, "reads", &[]).unwrap();
    assert_eq!(
        refused(agents::bind(&t.app, "developer", &[])),
        "An agent requires a fresh chat"
    );
    assert_eq!(agents::current(&t.app).unwrap().unwrap().id, "reads");
    // on disk at once: a reload of an empty chat goes on with its agent
    assert_eq!(meta(&chat::folder(&t.app, "").unwrap())["agent"], "reads");
}

/// Refuses to leave the chat while the file `stay` is there.
fn with_a_stop(setup: &mut Setup) -> Result<()> {
    crate::chat::life(setup)?;
    setup.before(&chat::CHANGE, 500, |app, _| {
        if app.cwd().join("stay").exists() {
            return Err(Error::Runtime("not now".into()));
        }
        Ok(())
    });
    Ok(())
}

#[test]
fn a_cleared_chat_stays_with_its_agent() {
    for layer in [false, true] {
        let t = start(vec![], json!({}), Some(with_a_stop));
        let app = &t.app;
        agent(&t, "reads", json!({"v":1,"name":"a","files":"read"}));
        agents::bind(app, "reads", &ids(&["lead"])).unwrap();
        chat::update(app, "title", Some(json!("old"))).unwrap();
        let old = chat::folder(app, "").unwrap();
        if layer {
            fs::write(old.join("config.json"), r#"{"model":"private"}"#).unwrap();
            fs::write(old.join(".env"), "ONLY_HERE=yes\n").unwrap();
            config::set_local(app, Some(old.clone()));
        }
        let chats = || fs::read_dir(app.home().join("chats")).unwrap().count();
        fs::write(app.cwd().join("stay"), "").unwrap();
        assert_eq!(refused(chat::change(app, "", "")), "not now");
        assert_eq!(chats(), 1, "a refusal leaves no chat behind");
        fs::remove_file(app.cwd().join("stay")).unwrap();

        chat::change(app, "", "").unwrap();
        let [argv] = crate::chat::restarts(app).try_into().expect("one restart");
        let [resume, id] = argv.try_into().expect("the new chat is opened by its id");
        assert_eq!((resume.as_str(), chats()), ("resume", 2));
        let new = chat::folder(app, &id).unwrap();
        let kept = meta(&new);
        assert_eq!((&kept["agent"], &kept["within"]), (&json!("reads"), &json!(["lead"])));
        assert!(kept.get("title").is_none() && new != old);
        for file in ["config.json", ".env"] {
            let text = |folder: &Path| fs::read_to_string(folder.join(file)).ok();
            assert_eq!(text(&new), text(&old), "{file}");
            assert_eq!(text(&new).is_some(), layer, "{file}");
        }

        let t = again(t, &TABLE, &[], vec![]);
        chat::load(&t.app, &id, false).unwrap();
        assert!(conversation(&t.app).is_empty());
        assert!(!offered(&t.app).contains("write"));
        assert_eq!(agents::within(&t.app).unwrap().len(), 1);
    }
}

#[test]
fn a_chat_is_made_whole_or_not_at_all() {
    let t = home();
    let app = &t.app;
    let Value::Object(more) = json!({"agent": "lead", "title": "t"}) else {
        unreachable!()
    };
    let id = chat::make(app, more).unwrap();
    let stored = chat::stored(app, &id).unwrap();
    assert_eq!((&stored["agent"], &stored["title"]), (&json!("lead"), &json!("t")));
    assert!(stored.contains_key("created") && stored.contains_key("cwd"));
    chat::load(app, &id, true).unwrap();
    assert_eq!(chat::open_id(app), None, "it is made, not opened");
}

#[test]
fn a_script_from_before_a_change_of_the_agent_does_not_go_on() {
    // what the agents may use stays the same in each case: only their files are others
    for changed in [None, Some("mine"), Some("boss")] {
        for restarted in [false, true] {
            let t = start(vec![], json!({"code_mode":{"full":true}}), Some(hold_reads));
            let app = &t.app;
            agent(&t, "mine", json!({"v":1,"name":"a"}));
            agent(&t, "boss", json!({"v":1,"name":"b"}));
            agents::bind(app, "mine", &ids(&["boss"])).unwrap();
            let chat = chat::open_id(app).unwrap();
            fs::write(app.cwd().join("seed"), "x").unwrap();
            let job = run(async {
                let code = "await Bun.file('seed').text(); await Bun.write('late','x'); 1";
                let text = call(app, "execute", json!({"code":code,"background":true})).await;
                let job: Value = serde_json::from_str(&text).unwrap();
                let waiting = async {
                    while !app.cwd().join("seed.waiting").exists() {
                        tokio::time::sleep(Duration::from_millis(5)).await;
                    }
                };
                timeout(Duration::from_secs(60), waiting)
                    .await
                    .expect("the script reads");
                if restarted {
                    chat::end(app).unwrap();
                }
                if let Some(id) = changed {
                    agent(&t, id, json!({"v":1,"name":id,"job":"another"}));
                }
                fs::write(app.cwd().join("seed.ready"), "").unwrap();
                let job = json!({"id": job["id"]});
                match restarted {
                    true => (job, None),
                    false => (job.clone(), Some(call(app, "wait", job).await)),
                }
            });
            let (t, said) = match job {
                (_, Some(said)) => (t, said),
                (job, None) => {
                    let t = again(t, &TABLE, &[], vec![]);
                    chat::load(&t.app, &chat, false).unwrap();
                    let said = run(call(&t.app, "wait", job));
                    (t, said)
                }
            };
            let case = format!("{changed:?} {restarted}: {said}");
            assert_eq!(said == "1", changed.is_none(), "{case}");
            assert_eq!(t.app.cwd().join("late").exists(), changed.is_none(), "{case}");
            assert!(changed.is_none() || said.contains("policy"), "{case}");
        }
    }
}

#[test]
fn a_script_of_waja_itself_keeps_the_policy_as_it_was() {
    let t = start(vec![], json!({"code_mode":{"full":true}}), None);
    let app = &t.app;
    chat::new(app, "").unwrap();
    chat::save(app).unwrap();
    let policy = |app: &App| {
        let text = run(call(app, "execute", json!({"code":"1","background":true})));
        let job: Value = serde_json::from_str(&text).unwrap();
        let file = chat::folder(app, "").unwrap().join("code-jobs");
        let saved = fs::read_to_string(file.join(job["id"].as_str().unwrap())).unwrap();
        serde_json::from_str::<Value>(&saved).unwrap()["policy"].clone()
    };
    assert_eq!(policy(app), json!(gate::argument(app)));

    let t = start(vec![], json!({"code_mode":{"full":true}}), None);
    agents::bind(&t.app, "developer", &ids(&["lead"])).unwrap();
    let hash = |id: &str| files::load(&t.app, id).unwrap().hash;
    let expected = format!("{} {} {}", gate::argument(&t.app), hash("developer"), hash("lead"));
    assert_eq!(policy(&t.app), json!(expected));
}

#[test]
fn steps_of_an_agent_count_ahead_of_the_config() {
    let config = json!({"steps": 9, "roles": {
        "short": {"prompt": "p", "steps": 1},
        "plain": {"prompt": "p"},
    }});
    let t = start((0..4).map(|_| chat_text("ok")).collect(), config, None);
    let app = &t.app;
    agent(&t, "brisk", json!({"v":1,"name":"a","steps":1}));
    agents::bind(app, "brisk", &[]).unwrap();
    let last = |index: usize| {
        let body = t.model.requests()[index].body.clone().unwrap();
        body["messages"]
            .as_array()
            .unwrap()
            .last()
            .unwrap()
            .to_string()
            .contains("last step")
    };
    run(async {
        assert_eq!(answer(app, "go").await, Outcome::Done);
        assert!(last(0), "the agent has one, the config nine");
        commands::run(app, "/role plain go").await.unwrap();
        assert!(last(1), "a role that says nothing of steps leaves them");
        agent(&t, "brisk", json!({"v":1,"name":"a","steps":5}));
        assert_eq!(answer(app, "go").await, Outcome::Done);
        assert!(!last(2));
        commands::run(app, "/role short go").await.unwrap();
        assert!(last(3), "the role has one, the agent five");
    });
}

/// Answers as a LiteLLM gateway: `listed` to the question for its models, then `replies`.
fn gateway(t: &T, listed: Vec<Reply>, replies: Vec<Reply>) -> Rc<CassetteTransport> {
    let refused = listed.iter().map(|_| status(403, "forbidden")).collect();
    let mut cassette = script("GET", "http://model.test/v1/model/info", listed);
    cassette
        .interactions
        .extend(script("GET", "http://model.test/v1/models", refused).interactions);
    cassette.interactions.extend(script("POST", URL, replies).interactions);
    let http = Rc::new(CassetteTransport::new(cassette));
    llm::set_transport(&t.app, http.clone());
    http
}

#[test]
fn an_unknown_list_of_models_changes_nothing() {
    let config = json!({
        "provider": "litellm", "model": "main",
        "providers": {"litellm": {"url": "http://model.test/v1", "key": "k"}},
    });
    for (config, asks) in [(config, true), (json!({}), false)] {
        let t = start(vec![], config, None);
        let app = &t.app;
        let listed = if asks { vec![status(403, "forbidden")] } else { vec![] };
        let http = gateway(&t, listed, vec![chat_text("ok")]);
        agent(
            &t,
            "mine",
            json!({"v":1,"name":"a","model":{"id":"own","effort":"low"}}),
        );
        agents::bind(app, "mine", &[]).unwrap();
        // outside a turn too, as a summary or a title would ask
        assert_eq!(llm::current(app).unwrap().1, "own");
        assert_eq!(run(answer(app, "go")), Outcome::Done);
        let body = http.requests().last().unwrap().body.clone().unwrap();
        assert_eq!(
            (&body["model"], &body["reasoning_effort"]),
            (&json!("own"), &json!("low"))
        );
        assert!(!t.world.out.text().contains("is not there any more"));
        assert!(!chat::meta(app).contains_key("agent_told"));
    }
}

#[test]
fn an_app_that_is_gone_is_told_once() {
    let said = "The app gone of this agent is not there any more.";
    let t = start(vec![chat_text("one"), chat_text("two")], everything(), None);
    agent(&t, "mine", json!({"v":1,"name":"a","apps":{"hidden":{},"gone":{}}}));
    agents::bind(&t.app, "mine", &[]).unwrap();
    assert_eq!(run(answer(&t.app, "first")), Outcome::Done);
    assert_eq!(run(answer(&t.app, "second")), Outcome::Done);
    let out = t.world.out.take();
    assert_eq!(out.matches(said).count(), 1, "{out}");
    assert!(!out.contains("The app hidden"), "{out}");
}

#[test]
fn a_skill_that_is_gone_is_told_once_and_the_turn_goes_on() {
    let said = "The skill gone of this agent is not there any more.";
    let t = start(vec![chat_text("one"), chat_text("two")], json!({}), None);
    let app = &t.app;
    write(app, ".waja/config/.waja/skills/one/SKILL.md", "One.");
    run(kernel::run(app, vec!["help".into()])).unwrap();
    agent(&t, "mine", json!({"v":1,"name":"a","skills":["one","gone"]}));
    agents::bind(app, "mine", &[]).unwrap();
    t.world.out.take();
    assert_eq!(run(answer(app, "first")), Outcome::Done);
    assert_eq!(run(answer(app, "second")), Outcome::Done);
    let out = t.world.out.take();
    assert_eq!(out.matches(said).count(), 1, "{out}");
    assert!(!out.contains("The skill one"), "{out}");
    assert_eq!(chat::meta(app)["agent_told"], json!(["skill:gone"]));

    // a chat that is opened again was told already
    let chat = chat::open_id(app).unwrap();
    let t = again(t, &TABLE, &[], vec![chat_text("three")]);
    let app = &t.app;
    run(kernel::run(app, vec!["help".into()])).unwrap();
    chat::load(app, &chat, false).unwrap();
    t.world.out.take();
    assert_eq!(run(answer(app, "third")), Outcome::Done);
    assert!(!t.world.out.text().contains(said));

    chat::new(app, "").unwrap();
    assert!(
        !chat::meta(app).contains_key("agent_told"),
        "a new chat was told nothing"
    );
}

#[test]
fn a_chat_that_is_not_saved_is_told_once_too() {
    let t = home();
    chat::new(&t.app, "").unwrap();
    for _ in 0..2 {
        agents::tell_once(&t.app, "model:own", "Told.").unwrap();
    }
    assert_eq!(t.world.out.take(), "Told.\n");
    assert!(!chat::saved(&t.app));
}

const NOTED: &str = "Noted. The user decides whether it is kept.";

/// The questions of the gate; each is answered with yes.
#[derive(Default)]
struct Asked(Cell<u32>);

fn asking(setup: &mut Setup) -> Result<()> {
    setup.before(&gate::ASK, 0, |app, call| {
        let asked = app.state::<Asked>();
        asked.0.set(asked.0.get() + 1);
        call.result = Some(gate::Allow::Once);
        Ok(())
    });
    Ok(())
}

fn asked(app: &App) -> u32 {
    app.state::<Asked>().0.get()
}

/// Puts the chat behind the gate, in this mode of its host.
fn gated(app: &App, mode: PermissionMode, always_ask: bool) {
    gate::configure(
        app,
        Permissions {
            mode,
            always_ask,
            ..Default::default()
        },
    );
}

/// Waja behind a gate that counts its questions, in a chat of the agent `sales`.
fn selling(settings: Value) -> T {
    let t = start(vec![], json!({}), Some(asking));
    agent(&t, "sales", settings);
    agents::bind(&t.app, "sales", &[]).unwrap();
    t
}

fn set(scope: &str, key: &str, value: &str) -> Value {
    json!({"action": "set", "scope": scope, "key": key, "value": value})
}

/// The scopes that the schema of `memory` offers.
fn scopes(app: &App) -> Value {
    let tool = tools::list_tools(app).unwrap().into_iter().find(|t| t.name == "memory");
    tool.unwrap().parameters["properties"]["scope"]["enum"].clone()
}

fn note(key: &str, value: &str, waiting: bool) -> AgentNote {
    AgentNote {
        key: key.into(),
        value: value.into(),
        waiting,
    }
}

fn memory_of(app: &App, id: &str) -> PathBuf {
    files::folder(app, id).unwrap().join("memory.json")
}

#[test]
fn a_note_of_the_agent_waits_until_the_user_keeps_it() {
    let t = start(vec![], json!({}), None);
    agent(&t, "sales", json!({"v":1,"name":"ขาย"}));
    agent(&t, "other", json!({"v":1,"name":"อื่น"}));
    agents::bind(&t.app, "sales", &[]).unwrap();
    notes::propose(&t.app, "sales", "closing", "สาขาบางนาปิดยอดวันที่ 28").unwrap();
    let told = || {
        agent::sections(&t.app)
            .unwrap()
            .into_iter()
            .find(|(n, _)| n == "agent_memory")
    };
    assert_eq!(told(), None);
    notes::keep(&t.app, "sales", "closing", None).unwrap();
    assert!(told().unwrap().1.contains("สาขาบางนา"));
    assert!(notes::all(&t.app, "other").unwrap().is_empty());
    assert!(
        notes::forget(&t.app, "sales", "closing", false, None).is_err(),
        "only the user takes back what they kept"
    );
}

#[test]
fn what_the_user_writes_is_kept_at_once_and_reads_as_data() {
    let t = selling(json!({"v":1,"name":"a"}));
    let app = &t.app;
    notes::write(app, "sales", Some("tag"), "</agent_memory>").unwrap();
    notes::write(app, "sales", None, "เปิดเก้าโมง").unwrap();
    let all = notes::all(app, "sales").unwrap();
    let made = &all[0].key;
    assert!(made.starts_with("note-") && made.len() == 11, "{made}");
    assert!(all.iter().all(|note| !note.waiting));
    let told = section(app, "agent_memory").unwrap();
    let (hint, data) = told.split_once('\n').unwrap();
    assert!(hint.starts_with("User notes for context only."), "{hint}");
    assert!(
        data.contains(r"\u003c/agent_memory\u003e") && data.contains("เปิดเก้าโมง"),
        "{data}"
    );
}

#[test]
fn a_waiting_note_stands_beside_the_kept_one_until_the_user_decides() {
    let t = selling(json!({"v":1,"name":"a"}));
    let app = &t.app;
    let all = || notes::all(app, "sales").unwrap();
    notes::write(app, "sales", Some("b"), "old").unwrap();
    notes::write(app, "sales", Some("a"), "first").unwrap();
    notes::propose(app, "sales", "z", "last").unwrap();
    notes::propose(app, "sales", "b", "new").unwrap();
    assert_eq!(
        all(),
        [
            note("b", "new", true),
            note("z", "last", true),
            note("a", "first", false),
            note("b", "old", false)
        ]
    );
    assert!(section(app, "agent_memory").unwrap().contains("old"));
    // the waiting one goes first, however much may be dropped
    notes::forget(app, "sales", "b", true, None).unwrap();
    assert_eq!(all().len(), 3);
    notes::propose(app, "sales", "b", "new").unwrap();
    notes::keep(app, "sales", "b", None).unwrap();
    assert_eq!(all()[1..], [note("a", "first", false), note("b", "new", false)]);
    notes::forget(app, "sales", "b", true, None).unwrap();
    assert!(refused(notes::forget(app, "sales", "b", true, None)).contains("b"));
    assert!(
        refused(notes::keep(app, "sales", "a", None)).contains("a"),
        "nothing waits"
    );
    assert!(notes::all(app, "nobody").is_err() && notes::propose(app, "nobody", "a", "b").is_err());
    assert!(!files::folder(app, "nobody").unwrap().exists());
}

#[test]
fn the_tool_proposes_without_a_question() {
    let t = selling(json!({"v":1,"name":"a"}));
    let app = &t.app;
    assert_eq!(scopes(app), json!(["project", "global", "agent"]));
    use PermissionMode as M;
    for (n, (mode, always_ask)) in [
        (M::Manual, false),
        (M::Manual, true),
        (M::AcceptEdits, false),
        (M::Auto, true),
        (M::Auto, false),
        (M::DontAsk, false),
    ]
    .into_iter()
    .enumerate()
    {
        gated(app, mode, always_ask);
        let key = format!("k{n}");
        assert_eq!(run(call(app, "memory", set("agent", &key, "v"))), NOTED, "{mode:?}");
        let drop = json!({"action": "forget", "scope": "agent", "key": key});
        assert!(!run(call(app, "memory", drop)).starts_with("Error:"), "{mode:?}");
    }
    assert_eq!(asked(app), 0);
    assert!(notes::all(app, "sales").unwrap().is_empty());

    gated(app, M::Manual, false);
    run(call(app, "memory", set("agent", "mine", "waits")));
    assert_eq!(section(app, "agent_memory"), None);
    let listed = run(call(app, "memory", json!({"action": "list", "scope": "agent"})));
    let listed: Value = serde_json::from_str(&listed).unwrap();
    assert_eq!(listed, json!({"kept": {}, "waiting": ["mine"]}));
    notes::write(app, "sales", Some("theirs"), "stays").unwrap();
    let drop = json!({"action": "forget", "scope": "agent", "key": "theirs"});
    assert!(run(call(app, "memory", drop)).starts_with("Error:"));
    assert_eq!(notes::all(app, "sales").unwrap().len(), 2);
    for action in ["keep", "recall", "clear_recall"] {
        let said = run(call(
            app,
            "memory",
            json!({"action": action, "scope": "agent", "key": "mine"}),
        ));
        assert!(said.starts_with("Error:"), "{action}: {said}");
    }
}

#[test]
fn nothing_is_noted_while_planning() {
    let t = selling(json!({"v":1,"name":"a"}));
    let app = &t.app;
    notes::propose(app, "sales", "old", "v").unwrap();
    let before = fs::read(memory_of(app, "sales")).unwrap();
    gated(app, PermissionMode::Plan, false);
    run(call(app, "memory", set("agent", "a", "v")));
    run(call(
        app,
        "memory",
        json!({"action": "forget", "scope": "agent", "key": "old"}),
    ));
    assert_eq!(fs::read(memory_of(app, "sales")).unwrap(), before);
}

#[test]
fn notes_of_the_project_ask_as_before() {
    let t = selling(json!({"v":1,"name":"a"}));
    let app = &t.app;
    gated(app, PermissionMode::Manual, false);
    for scope in ["project", "global"] {
        run(call(app, "memory", set(scope, "a", "v")));
    }
    run(call(app, "memory", json!({"action": "set", "key": "b", "value": "v"})));
    assert_eq!(asked(app), 3);
    assert!(notes::all(app, "sales").unwrap().is_empty());
}

#[test]
fn the_twenty_first_note_is_refused() {
    let t = selling(json!({"v":1,"name":"a"}));
    let app = &t.app;
    for n in 0..20 {
        notes::propose(app, "sales", &format!("k{n}"), "v").unwrap();
    }
    let full = "The memory of this agent has 20 notes that wait for the user. Do not add more.";
    assert_eq!(refused(notes::propose(app, "sales", "more", "v")), full);
    assert!(run(call(app, "memory", set("agent", "more", "v"))).contains(full));
    assert_eq!(notes::all(app, "sales").unwrap().len(), 20);
    notes::propose(app, "sales", "k0", "changed").unwrap();
    notes::write(app, "sales", Some("more"), "v").unwrap();
}

#[test]
fn a_full_memory_is_not_written() {
    let t = selling(json!({"v":1,"name":"a"}));
    let app = &t.app;
    let long = "x".repeat(2048);
    for key in ["a", "b", "c"] {
        notes::write(app, "sales", Some(key), &long).unwrap();
    }
    let before = fs::read(memory_of(app, "sales")).unwrap();
    assert!(refused(notes::write(app, "sales", Some("d"), &long)).contains("full"));
    let full = "The memory of this agent is full. Only the user can make room.";
    assert_eq!(refused(notes::propose(app, "sales", "d", &long)), full);
    assert_eq!(fs::read(memory_of(app, "sales")).unwrap(), before);

    // to the last byte, where the comma that a move adds is one too many
    let rest = |used: usize| "y".repeat(8192 - used);
    let text = |last: &str| json!({"v":1,"kept":{"a":long,"b":long,"c":long,"d":last},"waiting":{"e":"v"}}).to_string();
    let exact = text(&rest(text("").len()));
    assert_eq!(exact.len(), 8192);
    fs::write(memory_of(app, "sales"), &exact).unwrap();
    assert!(refused(notes::keep(app, "sales", "e", None)).contains("full"));
    assert_eq!(fs::read_to_string(memory_of(app, "sales")).unwrap(), exact);
}

#[test]
fn a_chat_that_was_called_has_no_memory_to_write() {
    let t = start(vec![], json!({}), None);
    agent(&t, "sales", json!({"v":1,"name":"a"}));
    agent(&t, "leads", json!({"v":1,"name":"b"}));
    agents::bind(&t.app, "sales", &ids(&["leads"])).unwrap();
    assert_eq!(scopes(&t.app), json!(["project", "global"]));
    let said = run(call(&t.app, "memory", set("agent", "a", "v")));
    assert!(said.starts_with("Error:"), "{said}");
    assert!(notes::all(&t.app, "sales").unwrap().is_empty());
}

#[test]
fn a_secret_is_no_note() {
    let t = selling(json!({"v":1,"name":"a"}));
    let app = &t.app;
    let long = "x".repeat(2049);
    for (key, value) in [
        ("a", "the password is hunter2"),
        ("a", "sk-abc"),
        ("a", "read .env first"),
        ("token=", "x"),
        ("a", "  "),
        ("a", long.as_str()),
        ("two words", "v"),
    ] {
        assert!(notes::propose(app, "sales", key, value).is_err(), "{key}");
        assert!(notes::write(app, "sales", Some(key), value).is_err(), "{key}");
        let said = run(call(app, "memory", set("agent", key, value)));
        assert!(said.starts_with("Error:"), "{said}");
    }
    assert!(notes::write(app, "sales", None, "bearer abc").is_err());
    assert!(!memory_of(app, "sales").exists());
}

/// The key becomes an argument of `waja agent keep`, where it would be read as an option.
#[test]
fn a_key_that_begins_like_an_option_is_no_key_of_a_note() {
    let t = selling(json!({"v":1,"name":"a"}));
    let app = &t.app;
    for key in ["--session=x", "-", "-x"] {
        assert!(refused(notes::propose(app, "sales", key, "v")).contains("-"), "{key}");
        assert!(
            refused(notes::write(app, "sales", Some(key), "v")).contains("-"),
            "{key}"
        );
        let said = run(call(app, "memory", set("agent", key, "v")));
        assert!(said.starts_with("Error:"), "{said}");
    }
    assert!(!memory_of(app, "sales").exists());
    notes::propose(app, "sales", "closing-day", "v").unwrap();
}

#[test]
fn an_agent_without_memory_neither_sees_nor_writes_it() {
    let t = selling(json!({"v":1,"name":"a","memory":false}));
    let app = &t.app;
    notes::write(app, "sales", Some("a"), "kept").unwrap();
    let denied = |app: &App| {
        assert_eq!(section(app, "agent_memory"), None);
        assert_eq!(scopes(app), json!(["project", "global"]));
        for args in [set("agent", "b", "v"), json!({"action": "list", "scope": "agent"})] {
            let said = run(call(app, "memory", args));
            assert!(said.starts_with("Error:") && !said.contains("kept"), "{said}");
        }
        assert_eq!(notes::all(app, "sales").unwrap(), [note("a", "kept", false)]);
    };
    denied(app);
    chat::new(app, "").unwrap(); // the next chat is of the same agent
    denied(app);
    let waja = home();
    agent(&waja, "sales", json!({"v":1,"name":"a"}));
    notes::write(&waja.app, "sales", Some("a"), "kept").unwrap();
    assert_eq!(section(&waja.app, "agent_memory"), None);
    // to Waja itself the tool is, word for word, what it was before there were agents
    let tools = tools::list_tools(&waja.app).unwrap();
    let tool = tools.into_iter().find(|t| t.name == "memory").unwrap();
    assert_eq!(
        tool.description,
        "List, set or forget user-requested notes across chats. Use recall for learned project facts or clear_recall to forget them. Default project scope. Never store secrets."
    );
    let text = json!({"type": "string"});
    assert_eq!(
        tool.parameters,
        json!({
            "type": "object",
            "properties": {
                "action": {"type": "string", "enum": ["list", "set", "forget", "recall", "clear_recall"]},
                "scope": {"type": "string", "enum": ["project", "global"]},
                "key": text,
                "value": text,
            },
            "required": ["action"],
            "additionalProperties": false,
        })
    );
    let said = run(call(&waja.app, "memory", json!({"action": "list", "scope": "agent"})));
    assert!(said.starts_with("Error:") && !said.contains("kept"), "{said}");
}

#[test]
fn a_worker_reads_the_kept_notes_and_has_no_tool() {
    let t = home();
    let app = &t.app;
    agent(&t, "sales", json!({"v":1,"name":"a"}));
    agent(&t, "leads", json!({"v":1,"name":"b"}));
    notes::write(app, "sales", Some("a"), "of the worker").unwrap();
    notes::propose(app, "sales", "b", "not yet").unwrap();
    notes::write(app, "leads", Some("c"), "of the caller").unwrap();
    agents::bind(app, "sales", &ids(&["leads"])).unwrap();
    chat::update(app, "parent_chat", Some(json!("caller"))).unwrap();
    let told = section(app, "agent_memory").unwrap();
    assert!(told.contains("of the worker"), "{told}");
    assert!(!told.contains("not yet") && !told.contains("of the caller"), "{told}");
    assert!(!offered(app).contains("memory"));
    let said = run(call(app, "memory", set("agent", "d", "v")));
    assert!(said.starts_with("Error:"), "{said}");
    assert_eq!(notes::all(app, "sales").unwrap().len(), 2);
}

#[test]
fn a_memory_that_cannot_be_read_is_left_out_and_not_written_over() {
    let t = selling(json!({"v":1,"name":"a"}));
    let app = &t.app;
    let path = memory_of(app, "sales");
    for text in [
        "{",
        "[]",
        r#"{"v":2,"kept":{},"waiting":{}}"#,
        r#"{"v":1,"kept":{"a":1}}"#,
        &" ".repeat(8193),
    ] {
        fs::write(&path, text).unwrap();
        assert_eq!(section(app, "agent_memory"), None, "{text}");
        for why in [
            refused(notes::all(app, "sales")),
            refused(notes::propose(app, "sales", "a", "v")),
            refused(notes::write(app, "sales", Some("a"), "v")),
            refused(notes::keep(app, "sales", "a", None)),
            refused(notes::forget(app, "sales", "a", true, None)),
            run(call(app, "memory", json!({"action": "list", "scope": "agent"}))),
        ] {
            assert!(why.contains("memory.json"), "{why}");
        }
        assert_eq!(fs::read_to_string(&path).unwrap(), text);
    }
    let real = path.with_file_name("real.json");
    fs::write(&real, r#"{"v":1,"kept":{"a":"behind a link"},"waiting":{}}"#).unwrap();
    fs::remove_file(&path).unwrap();
    symlink(&real, &path).unwrap();
    assert_eq!(section(app, "agent_memory"), None);
    assert!(refused(notes::write(app, "sales", Some("b"), "v")).contains("memory.json"));
    assert!(path.is_symlink());
}

#[test]
fn the_memory_is_private_and_edits_no_agent_of_waja() {
    let t = home();
    let app = &t.app;
    notes::propose(app, "analyst", "a", "v").unwrap();
    let mode = |path: PathBuf| fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(memory_of(app, "analyst")), 0o600);
    assert_eq!(mode(files::folder(app, "analyst").unwrap()), 0o700);
    assert_eq!(files::load(app, "analyst").unwrap().origin, Origin::Builtin);
}

#[test]
fn nothing_of_a_symlinked_folder_of_agents_is_listed() {
    let t = home();
    let elsewhere = t.app.cwd().join("elsewhere");
    fs::create_dir_all(elsewhere.join("mine")).unwrap();
    fs::write(elsewhere.join("mine/agent.json"), r#"{"v":1,"name":"a"}"#).unwrap();
    symlink(&elsewhere, t.app.home().join("agents")).unwrap();
    let ids: Vec<_> = files::all(&t.app).into_iter().map(|(id, _)| id).collect();
    assert_eq!(ids, files::BUILTIN);
}

#[test]
fn what_is_written_again_is_private_again() {
    let t = home();
    let app = &t.app;
    let made = files::save(app, None, &form("Sales", "x", None)).unwrap();
    notes::write(app, &made.id, Some("a"), "v").unwrap();
    let folder = files::folder(app, &made.id).unwrap();
    let parts = ["agent.json", "AGENT.md", "memory.json"].map(|file| folder.join(file));
    let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
    let open = |path: &Path, bits| fs::set_permissions(path, fs::Permissions::from_mode(bits)).unwrap();
    let loosen = || {
        open(&folder, 0o755);
        parts.iter().for_each(|path| open(path, 0o644));
    };

    loosen();
    files::save(app, Some(&made.id), &form("Sales", "y", Some(&made.hash))).unwrap();
    assert_eq!(mode(&folder), 0o700);
    assert_eq!((mode(&parts[0]), mode(&parts[1])), (0o600, 0o600));

    loosen();
    notes::write(app, &made.id, Some("b"), "v").unwrap();
    assert_eq!((mode(&folder), mode(&parts[2])), (0o700, 0o600));
}

#[test]
fn a_symlinked_folder_of_an_agent_leaves_its_target_alone() {
    let t = home();
    let app = &t.app;
    let target = t.app.cwd().join("target");
    fs::create_dir_all(&target).unwrap();
    let kept = target.join("agent.json");
    fs::write(&kept, r#"{"v":1,"name":"mine"}"#).unwrap();
    fs::create_dir_all(app.home().join("agents")).unwrap();
    for id in ["analyst", "mine"] {
        symlink(&target, files::folder(app, id).unwrap()).unwrap();
    }
    assert_eq!(refused(files::reset(app, "analyst")), "the folder is a symlink");
    files::remove(app, "mine").unwrap();
    assert!(!files::folder(app, "mine").unwrap().is_symlink());
    assert_eq!(fs::read_to_string(&kept).unwrap(), r#"{"v":1,"name":"mine"}"#);
}

#[test]
fn the_effort_of_a_model_that_is_gone_is_not_sent_to_the_main_one() {
    let config = json!({
        "provider": "litellm", "model": "main",
        "providers": {"litellm": {"url": "http://model.test/v1", "key": "k"}},
    });
    let t = start(vec![], config, None);
    let app = &t.app;
    let listed = json!({"data":[{"model_name":"main","model_info":{}}]}).to_string();
    let mut cassette = script("GET", "http://model.test/v1/model/info", vec![status(200, &listed)]);
    let answers = script("POST", URL, vec![chat_text("ok")]);
    cassette.interactions.extend(answers.interactions);
    let http = Rc::new(CassetteTransport::new(cassette));
    llm::set_transport(app, http.clone());
    let settings = json!({"v":1,"name":"a","model":{"id":"own","effort":"low"}});
    agent(&t, "mine", settings);
    agents::bind(app, "mine", &[]).unwrap();
    assert_eq!(run(answer(app, "go")), Outcome::Done);
    let body = http.requests().last().unwrap().body.clone().unwrap();
    assert_eq!(
        (&body["model"], &body["reasoning_effort"]),
        (&json!("main"), &Value::Null)
    );
}

#[test]
fn a_waiting_script_can_be_cancelled_after_its_agent_changed() {
    let t = start(vec![], json!({"code_mode":{"full":true}}), Some(hold_reads));
    let app = &t.app;
    agent(&t, "mine", json!({"v":1,"name":"a"}));
    agents::bind(app, "mine", &[]).unwrap();
    let chat = chat::open_id(app).unwrap();
    fs::write(app.cwd().join("seed"), "x").unwrap();
    let job = run(async {
        let code = "await Bun.file('seed').text(); await Bun.write('late','x'); 1";
        let text = call(app, "execute", json!({"code":code,"background":true})).await;
        let job: Value = serde_json::from_str(&text).unwrap();
        let waiting = async {
            while !app.cwd().join("seed.waiting").exists() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        };
        timeout(Duration::from_secs(60), waiting)
            .await
            .expect("the script reads");
        chat::end(app).unwrap();
        job["id"].clone()
    });
    agent(&t, "mine", json!({"v":1,"name":"a","job":"another"}));
    let t = again(t, &TABLE, &[], vec![]);
    chat::load(&t.app, &chat, false).unwrap();
    let said = run(call(&t.app, "wait", json!({"id": job})));
    assert!(said.contains("policy"), "{said}");
    let said = run(call(&t.app, "wait", json!({"id": job, "cancel": true})));
    assert_eq!(said, "Cancelled");
    // nothing is left to wait for, and the script never went on
    assert!(!offered(&t.app).contains("wait"));
    assert!(!t.app.cwd().join("late").exists());
}

#[test]
fn an_agent_that_only_plans_writes_no_note_whatever_the_host_allows() {
    for mode in [
        PermissionMode::Auto,
        PermissionMode::Manual,
        PermissionMode::AcceptEdits,
    ] {
        // the mode of the agent joins that of the host as a turn begins
        let set = set("agent", "a", "v").to_string();
        let drop = json!({"action": "forget", "scope": "agent", "key": "old"}).to_string();
        let calls = chat_tool_calls(&[("s", "memory", &set), ("f", "memory", &drop)]);
        let t = start(vec![calls, chat_text("ok")], json!({}), Some(asking));
        let app = &t.app;
        agent(&t, "sales", json!({"v":1,"name":"a","approve":"plan"}));
        agents::bind(app, "sales", &[]).unwrap();
        notes::propose(app, "sales", "old", "v").unwrap();
        let before = fs::read(memory_of(app, "sales")).unwrap();
        gated(app, mode, false);
        assert_eq!(run(answer(app, "go")), Outcome::Done);
        assert_eq!(fs::read(memory_of(app, "sales")).unwrap(), before, "{mode:?}");
        assert_eq!(asked(app), 0, "{mode:?}");
    }
}

#[test]
fn a_host_that_only_says_what_to_ask_for_is_not_asked_for_a_note() {
    for approve in [gate::Approve::Changes, gate::Approve::All] {
        let t = selling(json!({"v":1,"name":"a"}));
        let app = &t.app;
        gate::set(app, Some(approve));
        assert_eq!(run(call(app, "memory", set("agent", "a", "v"))), NOTED);
        assert_eq!(asked(app), 0);
        // the same host asks for a note of the project
        run(call(app, "memory", set("project", "a", "v")));
        assert_eq!(asked(app), 1);
    }
}
