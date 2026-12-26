//! Whole agents in the marketplace: what one of them may do is told before it is added, and it gets no app by that.

use waja_app::language::Language;
use waja_app::port::Call;
use waja_app::shell::{Action, Effect};
use waja_app::words;
use waja_protocol::{
    Add, AgentItem, AgentSettings, AppSet, AppState, Change, Checked, Files, FoundFile, How, Kind, LibraryItem, Look,
    Query, SignIn, Sketch, Source, Words, encode_query,
};

use super::{app, enter, focused, on, tells};
use crate::agents::{agent, agents, six};
use crate::drive::{brief, call};
use crate::window::{WIDE, Window, last_call};

const LINK: &str = "https://github.com/example/agents/tree/main/bills";
const SEARCH: &str = "ค้นหาเอเจนต์ หรือวางลิงก์ GitHub";
const HASH: &str = "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08";
const ID: &str = "k3v9qa";
/// The switch that lets a new agent change files.
const CHANGES: &str = "แก้ไฟล์และรันคำสั่งได้";

fn git() -> Source {
    Source::Git {
        url: "https://github.com/example/agents".into(),
        branch: Some("main".into()),
        folder: "bills".into(),
        commit: "5b26318d7b0e4f2f9a1c3d5e7f9b1d3f5a7c9e1b".into(),
    }
}

/// One that comes with Waja and is not installed.
fn translator() -> LibraryItem {
    LibraryItem {
        id: "agent/translator".into(),
        kind: Kind::Agent,
        name: "translator".into(),
        title: "นักแปล".into(),
        says: "แปลไทยและอังกฤษ".into(),
        english: Some(Words {
            title: "Translator".into(),
            says: "Thai and English".into(),
        }),
        group: "documents".into(),
        version: "1".into(),
        source: Source::Waja {
            id: "agent/translator".into(),
        },
        installed: false,
        edited: false,
        newer: None,
        failed: None,
        agent: Some(Sketch {
            look: Look {
                face: "fox".into(),
                color: "leaf".into(),
            },
            skills: 0,
            apps: vec![],
        }),
    }
}

fn secretary() -> LibraryItem {
    let look = Look {
        face: "bear".into(),
        color: "teal".into(),
    };
    LibraryItem {
        id: "agent/secretary".into(),
        name: "secretary".into(),
        title: "เลขานุการ".into(),
        says: "สรุปวันของคุณ".into(),
        english: None,
        group: "suggested".into(),
        source: Source::Waja {
            id: "agent/secretary".into(),
        },
        agent: Some(Sketch {
            look,
            skills: 2,
            apps: vec!["notion".into(), "unheard".into()],
        }),
        ..translator()
    }
}

/// One of somebody else that is installed.
fn bills() -> LibraryItem {
    LibraryItem {
        id: format!("agent/{ID}"),
        name: ID.into(),
        title: "Bills".into(),
        says: "Read bills".into(),
        english: None,
        group: "yours".into(),
        version: "5b26318".into(),
        source: git(),
        installed: true,
        agent: None,
        ..translator()
    }
}

fn file(path: &str, unused: bool) -> FoundFile {
    FoundFile {
        path: path.into(),
        size: 12,
        runs: path.ends_with(".py"),
        text: Some("Some words.\n".into()),
        unused,
    }
}

/// What was found behind the link.
fn found() -> Checked {
    let settings = r#"{"v": 1, "name": "Bills", "job": "Read bills", "files": "edit", "approve": "default",
        "look": {"face": "cat", "color": "sky"}, "apps": {"notion": {}, "linear": {}, "unheard": {}}}"#;
    Checked {
        number: "0123456789abcdef".into(),
        hash: HASH.into(),
        kind: Kind::Agent,
        name: "bills".into(),
        title: "Bills".into(),
        says: "Read bills".into(),
        version: "5b26318".into(),
        source: git(),
        files: vec![
            file("AGENT.md", false),
            file("agent.json", false),
            file("memory.json", true),
            file("skills/sum/SKILL.md", false),
            file("tool.py", true),
        ],
        apps: vec!["notion".into(), "linear".into(), "unheard".into()],
        settings: Some(AgentSettings::checked(&serde_json::from_str(settings).unwrap()).unwrap()),
        replaces: None,
        changes: vec![],
        edited: false,
        same: None,
    }
}

fn library(items: Vec<LibraryItem>) -> String {
    encode_query(&Query::Library(items))
}

fn checked(found: &Checked) -> String {
    encode_query(&Query::Checked(Box::new(found.clone())))
}

/// The six and the one that was added.
fn seven() -> Vec<AgentItem> {
    let mut all = six();
    let mut own = agent(ID);
    own.settings = AgentSettings {
        apps: Default::default(),
        ..found().settings.unwrap()
    };
    all.push(own);
    all
}

/// The tab of the agents, once `waja` has told of these.
fn opens(items: Vec<LibraryItem>, all: Vec<AgentItem>) -> Window {
    let mut w = Window::new(WIDE, vec![]);
    w.agents(Ok(&agents(all)));
    w.did();
    w.button("เพิ่มเครื่องมือ");
    w.press("menuitem", "Marketplace");
    let mut notion = app("notion", "Notion", "work", SignIn::Browser);
    notion.state = AppState::Ready;
    tells(&mut w, vec![notion, app("linear", "Linear", "work", SignIn::Browser)]);
    w.press("radio", "เอเจนต์ · Marketplace");
    let effects = w.did();
    w.answer(call(&effects, "query library"), Ok(&library(items)));
    w.settle();
    w.did();
    w
}

fn page() -> Window {
    opens(vec![translator(), secretary()], six())
}

/// The page once this was found behind the link.
fn shows(found: &Checked) -> Window {
    let mut w = page();
    w.fills(SEARCH, LINK);
    w.button("ตรวจลิงก์นี้");
    let effects = w.did();
    w.answer(call(&effects, &format!("check {LINK}")), Ok(&checked(found)));
    w.settle();
    w.did();
    w
}

fn added(effects: &[Effect]) -> (u64, Add) {
    let found = effects.iter().find_map(|effect| match effect {
        Effect::Call {
            call,
            what: Call::AddPackage { add, .. },
            ..
        } => Some((*call, add.clone())),
        _ => None,
    });
    found.unwrap_or_else(|| panic!("nothing is added: {:?}", brief(effects)))
}

/// The package is added, and `waja` tells of the new agent.
fn adds(w: &mut Window) {
    w.button("เพิ่มเอเจนต์");
    let (id, _) = added(&w.did());
    w.answer(id, Ok(&library(vec![bills()])));
    w.settle();
    let effects = w.did();
    w.answer(call(&effects, "query agents"), Ok(&agents(seven())));
    w.settle();
}

#[test]
fn the_agents_are_told_in_groups() {
    let newer = LibraryItem {
        edited: true,
        newer: Some("9c1b2d3".into()),
        ..bills()
    };
    let w = opens(vec![translator(), secretary(), newer], seven());
    assert!(w.says_it("เอเจนต์สำเร็จรูป พร้อมคำสั่งและทักษะของตัวเอง"));
    let tops = ["มีรุ่นใหม่", "Bills", "แนะนำ", "เลขานุการ", "งานเอกสาร", "นักแปล"].map(|says| w.place(says)[1]);
    assert!(tops.is_sorted(), "{tops:?}");
    assert!(w.says_it("รุ่นใหม่ 9c1b2d3") && w.says_it("คุณแก้ไว้"));
    assert!(
        w.has_button("ดูสิ่งที่เปลี่ยน · Bills"),
        "an update would meet the changes of the user"
    );
    assert!(w.says_it("2 ทักษะ · ต้องใช้ Notion และ unheard"), "{:?}", w.texts());
    assert!(w.has_button("เพิ่ม · นักแปล") && w.has_button("เพิ่ม · เลขานุการ"));
}

#[test]
fn a_word_and_a_source_narrow_the_agents() {
    let mut w = opens(vec![translator(), secretary(), bills()], seven());
    assert!(w.says_it("เพิ่มไว้แล้ว") && w.has_button("Bills"));
    w.fills(SEARCH, "แปล");
    assert!(w.says_it("นักแปล") && !w.says_it("เลขานุการ") && !w.has_button("Bills"));
    w.fills(SEARCH, "");
    w.press("radio", "ภายนอก · ที่มา");
    assert!(w.has_button("Bills") && !w.says_it("นักแปล"));
    w.press("radio", "มากับ Waja · ที่มา");
    assert!(!w.has_button("Bills") && w.says_it("นักแปล"));
    w.fills(SEARCH, "nobody");
    assert!(w.says_it("ไม่พบเอเจนต์ที่ตรงกัน"));
    // a word for agents is none for skills
    w.press("radio", "ทักษะ · Marketplace");
    assert!(!w.says_it("nobody"));
}

#[test]
fn an_own_agent_is_made_in_the_form() {
    let mut w = page();
    w.button("สร้างเอง");
    assert!(w.has("heading", "สร้างเอเจนต์"), "{:?}", w.texts());
}

#[test]
fn what_an_agent_wants_and_what_it_gets_is_told_before_it_is_added() {
    let mut w = shows(&found());
    for says in [
        "Bills",
        "ภายนอก ยังไม่มีใครตรวจ",
        "บอกว่าต้องใช้",
        "Notion",
        "unheard",
        "เพิ่มแล้วยังไม่ได้แอปใด เปิดให้ในหน้าของเอเจนต์",
        "ไม่ได้ใช้",
        "ถามก่อนแก้",
    ] {
        assert!(w.says_it(says), "{says}: {:?}", w.texts());
    }
    assert!(!w.says_it("ให้ใครใช้"));
    assert!(
        !w.says_it("รันโค้ดได้") && !w.says_it("มีสคริปต์"),
        "what is left out runs nowhere"
    );
    assert!(
        w.says_it("example/agents/bills · 5b26318"),
        "one that has no version is told once"
    );
    w.act(Action::SetLanguage(Language::English));
    assert!(w.has_button("Close") && !w.has_button("Quit"), "{:?}", w.texts());
    w.act(Action::SetLanguage(Language::Thai));
    // what the package says is only where the choice begins
    assert!(on(&w, CHANGES));
    w.press("switch", CHANGES);
    assert!(!on(&w, CHANGES) && w.says_it("อ่านอย่างเดียว"));
    w.button("เพิ่มเอเจนต์");
    let (_, add) = added(&w.did());
    assert_eq!((add.hash.as_str(), add.files), (HASH, Some(Files::Read)));
    assert!(add.agents.is_empty() && add.keep.is_none());
}

#[test]
fn a_choice_for_one_package_is_none_for_the_next() {
    let mut w = shows(&found());
    w.press("switch", CHANGES);
    w.button(words::CANCEL);
    w.button("ตรวจลิงก์นี้");
    let id = last_call(&w.did());
    w.answer(id, Ok(&checked(&found())));
    w.settle();
    w.button("เพิ่มเอเจนต์");
    assert_eq!(added(&w.did()).1.files, Some(Files::Edit), "as it was shown");
}

#[test]
fn an_update_offers_no_right() {
    let change = |path: &str, how| Change { path: path.into(), how };
    let newer = LibraryItem {
        newer: Some("9c1b2d3".into()),
        ..bills()
    };
    let mut w = opens(vec![newer], seven());
    w.button("อัปเดต · Bills");
    let effects = w.did();
    let found = Checked {
        replaces: Some(format!("agent/{ID}")),
        changes: vec![change("AGENT.md", How::Changed)],
        ..found()
    };
    w.answer(
        call(&effects, &format!("check update agent/{ID}")),
        Ok(&checked(&found)),
    );
    w.settle();
    w.did();
    assert!(w.says_it("อัปเดตไม่เปลี่ยนสิทธิ์และแอปที่ตั้งไว้"), "{:?}", w.texts());
    assert!(!w.has("switch", CHANGES) && !w.says_it("เพิ่มแล้วยังไม่ได้แอปใด"));
    w.button("อัปเดตเอเจนต์");
    let (id, add) = added(&w.did());
    assert_eq!(add.files, None);
    w.answer(id, Ok(&library(vec![bills()])));
    w.settle();
    let effects = w.did();
    w.answer(call(&effects, "query agents"), Ok(&agents(seven())));
    w.settle();
    assert!(w.has("heading", "Marketplace"), "{:?}", w.texts());
    w.button("เอเจนต์");
    w.button("Bills");
    assert!(!w.says_it("เอเจนต์นี้บอกว่าต้องใช้แอป"));
}

#[test]
fn the_apps_that_an_agent_asks_for_are_offered_after_it_is_added() {
    let mut w = shows(&found());
    adds(&mut w);
    assert!(
        w.has("heading", "Bills") && w.has_button("แก้ไข"),
        "its page is open: {:?}",
        w.texts()
    );
    assert!(w.says_it("เอเจนต์นี้บอกว่าต้องใช้แอป") && w.says_it("ไม่รู้จักแอปนี้"));
    assert!(!on(&w, "Notion"), "it got none by itself");
    w.did();
    w.press("switch", "Notion");
    let effects = w.did();
    let set = effects.iter().find_map(|effect| match effect {
        Effect::Call {
            what: Call::SetApp { id, set },
            ..
        } => Some((id.clone(), set.clone())),
        _ => None,
    });
    let expected = AppSet {
        agents: [(ID.to_owned(), true)].into(),
        ..Default::default()
    };
    assert_eq!(set, Some(("notion".into(), expected)));
    // one that is not connected leads to where that is done
    assert!(!w.has("switch", "Linear"));
    w.button("เชื่อมต่อ · Linear");
    assert!(w.has("heading", "Linear"), "{:?}", w.texts());
    // and it is still offered when the user comes back
    w.act(Action::LoadAgents);
    w.button("เอเจนต์");
    w.button("Bills");
    assert!(w.says_it("เอเจนต์นี้บอกว่าต้องใช้แอป"));
    w.button("ปิด · เอเจนต์นี้บอกว่าต้องใช้แอป");
    assert!(!w.says_it("เอเจนต์นี้บอกว่าต้องใช้แอป") && w.has("heading", "Bills"));
}

#[test]
fn who_went_on_to_something_else_is_left_there() {
    let mut w = shows(&found());
    w.button("เพิ่มเอเจนต์");
    let (id, _) = added(&w.did());
    w.answer(id, Ok(&library(vec![bills()])));
    w.settle();
    w.did();
    w.button("เอเจนต์");
    let effects = w.did(); // which asks once more
    w.answer(call(&effects, "query agents"), Ok(&agents(seven())));
    w.settle();
    assert!(!w.has("heading", "Bills") && w.has_button("Bills"), "{:?}", w.texts());
}

#[test]
fn an_agent_is_added_with_the_keyboard_alone() {
    let mut w = page();
    enter(&mut w, "ค้นหาเอเจนต์ หรือวางลิงก์ GitHub");
    w.fills(SEARCH, LINK);
    enter(&mut w, "ตรวจลิงก์นี้");
    let id = last_call(&w.did());
    w.answer(id, Ok(&checked(&found())));
    w.settle();
    enter(&mut w, "เพิ่มเอเจนต์");
    let (id, _) = added(&w.did());
    w.answer(id, Ok(&library(vec![bills()])));
    w.settle();
    let effects = w.did();
    w.answer(call(&effects, "query agents"), Ok(&agents(seven())));
    w.settle();
    assert_eq!(focused(&w), "แก้ไข");
}
