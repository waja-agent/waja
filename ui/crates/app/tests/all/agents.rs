//! The lasting agents: what the app knows of them, the chats that are theirs, and how both are shown.

use rune::{Color, ElementInfo, Key};
use waja_app::chat::{From, Slot};
use waja_app::language::Language;
use waja_app::port::{Call, Open};
use waja_app::shell::{Action, Closed, Effect, Event};
use waja_app::views::agents::Field;
use waja_app::words;
use waja_protocol::{
    AgentDetail, AgentItem, AgentNote, AgentSave, AgentSettings, ChatItem, Files, ModelChoice, PermissionMode, Query,
    SkillItem, ToWaja, encode_query,
};

use crate::drive::{DONE, Drive, FOLDER, OK, TURN, brief, call, chats, item, opened};
use crate::window::{WIDE, Window, last_call};

const ID: &str = "x1y2z3";

fn settings(name: &str) -> AgentSettings {
    AgentSettings::checked(&serde_json::json!({"v": 1, "name": name})).unwrap()
}

fn agent(id: &str) -> AgentItem {
    AgentItem {
        id: id.into(),
        settings: settings("Ann"),
        builtin: false,
        edited: false,
        hidden: false,
        waiting: 0,
        broken: None,
    }
}

fn broken(id: &str) -> AgentItem {
    AgentItem {
        broken: Some("agent.json: v: must be 1".into()),
        ..agent(id)
    }
}

pub fn agents(list: Vec<AgentItem>) -> String {
    encode_query(&Query::Agents(list))
}

fn whole(item: AgentItem) -> AgentDetail {
    AgentDetail {
        item,
        instructions: "Be brief.".into(),
        hash: "h1".into(),
        notes: vec![],
        chats: 0,
        schedules: 0,
        folder: "/home/me/.waja/agents/a".into(),
    }
}

fn told(detail: &AgentDetail) -> String {
    encode_query(&Query::Agent(Box::new(detail.clone())))
}

fn detail(id: &str) -> String {
    told(&whole(agent(id)))
}

fn of(id: &str, agent: &str) -> ChatItem {
    ChatItem {
        agent: Some(agent.into()),
        ..item(id, "One", FOLDER, false)
    }
}

fn session(id: &str, agent: &str) -> String {
    format!(r#"{{"session":{{"id":"{id}","protocol":2,"features":["approve","queue"],"agent":"{agent}"}}}}"#)
}

/// The app has begun, and `waja` has told these chats and agents.
fn started(chats_told: Vec<ChatItem>, list: Vec<AgentItem>) -> Drive {
    let mut d = Drive::new();
    let effects = d.on(Event::Started);
    d.answer(call(&effects, "query setup"), Ok(crate::drive::SETUP));
    d.answer(call(&effects, "query chats"), Ok(&chats(chats_told)));
    d.answer(call(&effects, "query agents"), Ok(&agents(list)));
    d
}

fn new_of(d: &mut Drive, agent: &str) -> Slot {
    d.act(Action::NewAgentChat { agent: agent.into() });
    d.shell.shown().unwrap()
}

fn open_of(effects: &[Effect]) -> &Open {
    let open = effects.iter().find_map(|effect| match effect {
        Effect::Open { open, .. } => Some(open),
        _ => None,
    });
    open.unwrap_or_else(|| panic!("nothing is opened: {effects:?}"))
}

/// A chat of the agent with the id `id` that did one turn. Its program is still there.
fn rested_of(d: &mut Drive, id: &str, agent: &str) -> Slot {
    new_of(d, agent);
    let slot = opened(&d.send(From::Window, "hi"));
    d.says(slot, &session(id, agent));
    d.says(slot, TURN);
    d.says(slot, DONE);
    slot
}

#[test]
fn the_app_asks_for_the_agents_when_it_starts() {
    let mut d = Drive::new();
    let effects = d.on(Event::Started);
    assert!(d.shell.agents().is_none(), "not told yet");
    d.answer(call(&effects, "query agents"), Ok(&agents(vec![agent(ID)])));
    assert_eq!(d.shell.agents().map(<[_]>::len), Some(1));
    assert_eq!(d.shell.agent(ID), Some(&agent(ID)));
    assert_eq!(d.shell.agent_note(), None);
    let effects = d.act(Action::LoadAgents);
    assert_eq!(brief(&effects), ["query agents"]);
    d.answer(call(&effects, "query agents"), Err("No way"));
    assert_eq!(d.shell.agent_note(), Some("No way"));
    assert_eq!(d.shell.agent(ID), Some(&agent(ID)), "the list it had stays");
}

#[test]
fn an_agent_is_loaded_with_the_skills_and_an_old_answer_does_not_count() {
    let mut d = started(vec![], vec![agent(ID), agent("b2")]);
    let old = d.act(Action::LoadAgent { id: ID.into() });
    assert_eq!(brief(&old), [format!("query agent {ID}"), "query skills".into()]);
    let new = d.act(Action::LoadAgent { id: "b2".into() });
    d.answer(call(&old, &format!("query agent {ID}")), Ok(&detail(ID)));
    assert_eq!(d.shell.agent_detail(ID), None);
    d.answer(call(&new, "query agent b2"), Ok(&detail("b2")));
    assert_eq!(
        d.shell.agent_detail("b2").map(|a| a.instructions.as_str()),
        Some("Be brief.")
    );
    let skill = SkillItem {
        name: "pdf".into(),
        title: "PDF".into(),
        description: "Reads them".into(),
    };
    let told = encode_query(&Query::Skills(vec![skill.clone()]));
    d.answer(call(&new, "query skills"), Ok(&told));
    assert_eq!(d.shell.skills(), [skill]);
}

#[test]
fn a_chat_of_an_agent_opens_with_it_once() {
    let mut d = started(vec![], vec![agent(ID)]);
    let slot = new_of(&mut d, ID);
    assert_eq!(d.chat(slot).agent.as_deref(), Some(ID));
    let effects = d.send(From::Window, "hi");
    assert_eq!(open_of(&effects).agent.as_deref(), Some(ID));
    d.says(slot, &session("a1", ID));
    d.gone(slot, None);
    let effects = d.send(From::Window, "again");
    let open = open_of(&effects);
    assert_eq!((open.chat.as_deref(), &open.agent), (Some("a1"), &None));
    assert_eq!(d.chat(slot).agent.as_deref(), Some(ID));
}

#[test]
fn a_message_to_an_agent_has_the_room_of_its_own_model() {
    let mut own = agent(ID);
    own.settings.model.id = "small".into();
    let mut d = started(vec![], vec![own]);
    let effects = d.act(Action::LoadModels);
    let models = r#"{"models":["gpt-5","small"],"windows":{"gpt-5":400000,"small":32000}}"#;
    d.answer(call(&effects, "query models"), Ok(models));
    rested_of(&mut d, "a1", ID);
    let room = d
        .send(From::Window, "more")
        .into_iter()
        .find_map(|effect| match effect {
            Effect::Send {
                message: ToWaja::Message { compose, .. },
                ..
            } => compose.context_window,
            _ => None,
        });
    assert_eq!(room, Some(32_000));
}

#[test]
fn an_empty_chat_of_another_agent_is_not_taken() {
    let mut d = started(vec![], vec![agent(ID), agent("b2")]);
    let first = new_of(&mut d, ID);
    assert_eq!(new_of(&mut d, ID), first);
    assert_ne!(new_of(&mut d, "b2"), first);
    d.act(Action::NewChat {
        from: From::Window,
        cwd: None,
    });
    let own = d.shell.shown().unwrap();
    assert_eq!(d.chat(own).agent, None);
    assert_eq!(open_of(&d.send(From::Window, "hi")).agent, None);
}

#[test]
fn a_chat_whose_agent_is_gone_takes_no_text_until_released() {
    let mut d = Drive::new();
    let effects = d.on(Event::Started);
    d.answer(call(&effects, "query setup"), Ok(crate::drive::SETUP));
    d.answer(call(&effects, "query chats"), Ok(&chats(vec![of("a1", ID)])));
    let (slot, _) = d.pick("a1");
    assert_eq!(d.shell.closed(slot), None, "the agents are not told yet");
    let effects = d.answer(call(&effects, "query agents"), Ok(&agents(vec![])));
    d.answer(call(&effects, "query agents"), Ok(&agents(vec![])));
    assert_eq!(d.shell.closed(slot), Some(Closed::AgentGone));
    assert!(d.send(From::Window, "wait").is_empty());
    let effects = d.act(Action::Release { chat: "a1".into() });
    assert_eq!(brief(&effects), ["release a1"]);
    assert!(d.act(Action::Release { chat: "a1".into() }).is_empty());
    let effects = d.answer(call(&effects, "release a1"), Ok(OK));
    assert_eq!(brief(&effects), ["query agents", "query chats"]);
    assert_eq!(d.shell.closed(slot), None);
    assert_eq!(d.chat(slot).agent, None);
    assert_eq!(d.shell.list()[0].agent, None);
}

#[test]
fn a_broken_agent_closes_its_chats_and_a_release_ends_their_program_first() {
    let mut d = started(vec![], vec![agent(ID)]);
    let slot = rested_of(&mut d, "a1", ID);
    let effects = d.act(Action::LoadAgents);
    d.answer(call(&effects, "query agents"), Ok(&agents(vec![broken(ID)])));
    assert_eq!(d.shell.closed(slot), Some(Closed::AgentBroken));
    let effects = d.act(Action::Release { chat: "a1".into() });
    assert_eq!(brief(&effects), ["close"], "it holds the chat");
    let effects = d.gone(slot, None);
    let why = "The agent x1y2z3 is there. Release is for a chat whose agent is gone";
    d.answer(call(&effects, "release a1"), Err(why));
    assert_eq!(d.chat(slot).note.as_deref(), Some(why));
    assert_eq!(d.chat(slot).agent.as_deref(), Some(ID));
}

#[test]
fn deleting_waits_for_the_programs_of_its_chats() {
    let mut d = started(vec![], vec![agent(ID)]);
    let one = rested_of(&mut d, "a1", ID);
    let two = rested_of(&mut d, "b2", ID);
    let delete = || Action::OrderAgent {
        id: ID.into(),
        what: waja_app::port::AgentOrder::Delete,
    };
    assert_eq!(brief(&d.act(delete())), ["close", "close"]);
    assert!(!d.shell.writable(one), "no new program begins meanwhile");
    assert!(d.send(From::Window, "wait").is_empty());
    assert!(d.act(delete()).is_empty());
    assert!(d.gone(one, None).is_empty());
    let effects = d.gone(two, None);
    assert_eq!(brief(&effects), ["agent Delete x1y2z3"]);
    assert!(d.act(delete()).is_empty());
    let effects = d.answer(call(&effects, "agent Delete x1y2z3"), Ok(OK));
    assert_eq!(brief(&effects), ["query agents", "query chats"]);
    assert_eq!(d.shell.agent(ID), None);
    assert_eq!(d.shell.closed(one), Some(Closed::AgentGone));
}

#[test]
fn deleting_is_refused_while_a_chat_works() {
    let mut d = started(vec![], vec![agent(ID)]);
    let idle = rested_of(&mut d, "a1", ID);
    new_of(&mut d, ID);
    let busy = opened(&d.send(From::Window, "long"));
    let effects = d.act(Action::OrderAgent {
        id: ID.into(),
        what: waja_app::port::AgentOrder::Delete,
    });
    assert!(effects.is_empty(), "nothing is closed: {effects:?}");
    assert_eq!(d.shell.agent_note(), Some("หยุดงานของเอเจนต์นี้ก่อนลบ"));
    assert!(d.shell.writable(idle) && d.shell.writable(busy));
}

#[test]
fn a_failed_save_leaves_a_note() {
    let mut d = started(vec![], vec![]);
    let save = || Action::SaveAgent {
        id: None,
        save: AgentSave {
            settings: settings("Ann"),
            instructions: "Be brief.".into(),
            hash: None,
        },
    };
    let effects = d.act(save());
    assert_eq!(brief(&effects), ["save agent new"]);
    assert!(d.shell.saving_agent());
    assert!(d.act(save()).is_empty(), "not a second agent");
    let effects = d.answer(call(&effects, "save agent new"), Err("name: is taken"));
    assert_eq!(brief(&effects), ["query agents"]);
    assert!(!d.shell.saving_agent());
    assert_eq!(d.shell.agent_note(), Some("name: is taken"));
    let effects = d.act(save());
    assert_eq!(d.shell.agent_note(), None);
    d.answer(call(&effects, "save agent new"), Ok(&detail(ID)));
    assert!(d.shell.agent_detail(ID).is_some());
}

#[test]
fn what_is_done_to_the_loaded_agent_is_read_again() {
    let mut d = started(vec![], vec![agent(ID)]);
    d.act(Action::LoadAgent { id: ID.into() });
    let effects = d.act(Action::OrderAgent {
        id: ID.into(),
        what: waja_app::port::AgentOrder::Reset,
    });
    let effects = d.answer(call(&effects, "agent Reset x1y2z3"), Ok(OK));
    assert_eq!(brief(&effects), ["query agents", "query agent x1y2z3"]);
}

#[test]
fn a_note_of_waja_is_shown_below_the_one_there() {
    let mut d = started(vec![], vec![agent(ID)]);
    new_of(&mut d, ID);
    let slot = opened(&d.send(From::Window, "hi"));
    d.says(slot, r#"{"note":{"text":"One"}}"#);
    assert_eq!(d.chat(slot).note.as_deref(), Some("One"));
    d.says(slot, r#"{"note":{"text":"Two"}}"#);
    assert_eq!(d.chat(slot).note.as_deref(), Some("One\nTwo"));
}

/// It may have been made in a terminal after the app was told of the others.
#[test]
fn an_agent_that_nobody_told_of_is_asked_for_once_more_before_it_counts_as_gone() {
    let mut d = started(vec![of("a1", ID), of("b2", ID)], vec![]);
    let (slot, effects) = d.pick("a1");
    assert_eq!(d.shell.closed(slot), None, "it is asked for");
    d.answer(call(&effects, "query agents"), Ok(&agents(vec![agent(ID)])));
    assert_eq!(d.shell.closed(slot), None, "it is there after all");

    let effects = d.act(Action::LoadAgents);
    let effects = d.answer(call(&effects, "query agents"), Ok(&agents(vec![])));
    assert_eq!(brief(&effects), ["query agents"]);
    let effects = d.answer(call(&effects, "query agents"), Err("No way"));
    assert!(effects.is_empty(), "not in a loop: {effects:?}");
    assert_eq!(d.shell.closed(slot), Some(Closed::AgentGone));
    let (other, effects) = d.pick("b2");
    assert!(!brief(&effects).contains(&"query agents".into()), "{effects:?}");
    assert_eq!(d.shell.closed(other), Some(Closed::AgentGone));
    d.act(Action::LoadAgents);
    assert_eq!(
        d.shell.closed(slot),
        Some(Closed::AgentGone),
        "also while it is looked for"
    );
}

// ---- the window ----

/// One that comes with Waja, as its files have it.
macro_rules! of_waja {
    ($id:literal) => {{
        let file = include_str!(concat!("../../../../../assets/agents/", $id, "/agent.json"));
        AgentItem {
            settings: AgentSettings::checked(&serde_json::from_str(file).unwrap()).unwrap(),
            builtin: true,
            ..agent($id)
        }
    }};
}

pub fn six() -> Vec<AgentItem> {
    vec![
        of_waja!("analyst"),
        of_waja!("lead"),
        of_waja!("reviewer"),
        of_waja!("developer"),
        of_waja!("researcher"),
        of_waja!("designer"),
    ]
}

/// Ann with two skills. She only reads.
fn ann() -> AgentItem {
    let mut ann = agent(ID);
    ann.settings.job = "Sums up the sales".into();
    ann.settings.look.color = "leaf".into();
    ann.settings.skills = Some(vec!["pdf".into(), "csv".into()]);
    ann.settings.files = Files::Read;
    ann
}

/// The window once `waja` has told these agents.
fn window(items: Vec<ChatItem>, list: Vec<AgentItem>) -> Window {
    let mut w = Window::new(WIDE, items);
    w.agents(Ok(&agents(list)));
    w
}

fn page(w: &mut Window, list: Vec<AgentItem>) {
    w.button("เอเจนต์");
    w.agents(Ok(&agents(list)));
}

/// The colours of the rings round the faces that are drawn, from the top to the bottom.
fn rings(w: &Window) -> Vec<&'static str> {
    const TINTS: [(&str, u32); 8] = [
        ("brick", 0xc4574f),
        ("orange", 0xd9823b),
        ("leaf", 0x4f9a5b),
        ("teal", 0x2f9c95),
        ("sky", 0x3f8fd0),
        ("blue", 0x4a6fd6),
        ("violet", 0x7d63c9),
        ("slate", 0x6f7a88),
    ];
    let tint = |fill: Color| TINTS.iter().find(|(_, tint)| Color::srgb(*tint).hex() == fill.hex());
    let all = w.all().into_iter();
    all.filter_map(|e| tint(e.fill).map(|(name, _)| *name)).collect()
}

#[test]
fn the_page_lists_the_agents_that_waja_told() {
    let mut w = Window::new(WIDE, vec![]);
    w.did();
    w.button("เอเจนต์");
    assert!(w.has("status", "กำลังโหลดเอเจนต์"));
    assert!(!w.has_button("แชท · Ann"));
    let hidden = AgentItem {
        hidden: true,
        settings: settings("Bob"),
        ..agent("b2")
    };
    let mut list = six();
    list.extend([ann(), hidden]);
    w.agents(Ok(&agents(list)));
    assert!(!w.has("status", "กำลังโหลดเอเจนต์"));
    for says in [
        "Waja",
        "ตัวหลัก",
        "นักวิจัย",
        "รวบรวมข้อมูล เปรียบเทียบหลักฐาน และระบุที่มา",
        "Ann",
        "Sums up the sales",
    ] {
        assert!(w.says_it(says), "{says}: {:?}", w.texts());
    }
    let count = |w: &Window, text: &str| w.texts().iter().filter(|all| *all == text).count();
    assert_eq!(count(&w, "ทุกทักษะ"), 6);
    assert_eq!(count(&w, "2 ทักษะ · อ่านอย่างเดียว"), 1);
    assert_eq!(count(&w, "ว่าง"), 7);
    assert_eq!(count(&w, "7"), 1, "so many are shown");
    assert!(!w.says_it("Bob"));
    w.button("ที่ซ่อนไว้ 1");
    assert!(w.says_it("Bob") && w.has_button("แชท · Bob"));
}

#[test]
fn the_page_tells_what_the_chats_of_an_agent_do() {
    let mut w = window(vec![], vec![ann(), of_waja!("developer")]);
    w.act(Action::NewAgentChat { agent: ID.into() });
    w.types("hi");
    w.act(Action::Send { from: From::Window });
    let slot = w.shown();
    w.says(slot, &session("a1", ID));
    w.says(slot, TURN);
    page(&mut w, vec![ann(), of_waja!("developer")]);
    let beside = |w: &Window, says: &str, name: &str| (w.place(says)[1] - w.place(name)[1]).abs() < 4.;
    assert!(beside(&w, "กำลังทำงาน", "Ann"));
    let ask = r#"{"step":{"id":1,"state":"running","tool":"terminal","text":"rm a"}}
        {"ask":{"id":4,"step":1,"tool":"terminal","args":{"command":"rm a"},"cwd":"/home/me/Waja","reason":"change"}}"#;
    w.says(slot, ask);
    assert!(w.says_it("รอคุณอนุมัติ 1 เรื่อง") && !w.says_it("กำลังทำงาน"));
    // the developer works for the team of that chat
    w.says(
        slot,
        r#"{"step":{"id":2,"state":"running","tool":"delegate","text":"L1 · นักพัฒนา"}}
        {"agent":{"id":2,"depth":1,"limit":4,"phase":"start","role":"นักพัฒนา","agent":"developer","task":"Look"}}"#,
    );
    assert!(beside(&w, "กำลังทำงาน", "นักพัฒนา"));
}

#[test]
fn the_page_says_why_the_agents_are_not_told_and_asks_again() {
    let mut w = Window::new(WIDE, vec![]);
    w.did();
    w.button("เอเจนต์");
    w.agents(Err("waja is not there"));
    assert!(w.says_it("waja is not there"), "{:?}", w.texts());
    assert!(!w.has("status", "กำลังโหลดเอเจนต์"));
    w.button(words::AGAIN);
    assert!(w.says_it("waja is not there"), "nothing jumps meanwhile");
    w.agents(Ok(&agents(vec![ann()])));
    assert!(!w.says_it("waja is not there") && w.has_button("แชท · Ann"));
}

#[test]
fn the_button_of_an_agent_begins_a_chat_with_it() {
    let mut w = window(vec![], vec![ann()]);
    page(&mut w, vec![ann()]);
    w.button("แชท · Ann");
    assert_eq!(w.chat().agent.as_deref(), Some(ID));
    assert!(!w.has_button("แชท · Ann"), "the page is closed");
    w.types("hi");
    assert_eq!(w.chat().draft, "hi");
    w.button("เอเจนต์");
    w.button("Waja");
    assert_eq!(w.chat().agent, None);
}

#[test]
fn a_team_is_written_with_ids_and_shown_with_faces() {
    let mut list = six();
    // one that is hidden can be a member, as for `waja`
    let ann = AgentItem { hidden: true, ..ann() };
    list.extend([ann, broken("b2")]);
    let mut w = window(vec![], list.clone());
    page(&mut w, list);
    w.button("ทีมพัฒนา");
    assert!(!w.has_button("b2"), "one that cannot be used is no member");
    w.button("นักวิจัย");
    w.button("Ann");
    w.button("ใช้ทีมนี้");
    let draft = w.rt.state.shell.draft(None).to_owned();
    let header = format!("@ทีม อัตโนมัติ lead developer reviewer {ID} agents=4 depth=3 budget=32 worktree=auto\n");
    assert_eq!(draft, header);
    for name in ["หัวหน้าทีม", "นักพัฒนา", "ผู้ตรวจสอบ", "Ann"]
    {
        assert!(w.texts().iter().any(|text| text == name), "{name}: {:?}", w.texts());
    }
    assert_eq!(rings(&w), ["blue", "sky", "slate", "leaf"]);
}

#[test]
fn an_old_team_keeps_its_faces() {
    let member = |id: u64, role: &str| serde_json::json!({"id":id,"depth":1,"role":role,"task":"x","state":"ok","output":"y","began":0.0,"took":6.0,"did":[{"phase":"model","at":0.5}]});
    let mut w = crate::window::opens(serde_json::json!([
        {"user":{"text":"@ทีม พร้อมกัน นักวิจัย นักพัฒนา\nx"}},
        {"team":{"limit":8,"members":[member(1, "นักวิจัย"), member(2, "นักพัฒนา"), member(3, "คนครัว")]}},
        {"assistant":{"text":"done"}},
    ]));
    w.agents(Ok(&agents(six())));
    assert_eq!(rings(&w)[..2], ["violet", "sky"], "the members above the chat");
    w.wheel(4000.);
    w.button("Agent Monitor");
    let seen = rings(&w);
    assert_eq!(seen[2..4], ["violet", "sky"], "{seen:?}");
    let stranger = seen[4];
    w.act(Action::LoadAgents);
    w.agents(Ok(&agents(vec![ann()])));
    assert_eq!(rings(&w)[4], stranger, "one that nobody knows has always the same");
    assert_eq!(
        rings(&w)[2..4],
        ["violet", "sky"],
        "also when waja does not tell of them"
    );
}

#[test]
fn a_chat_of_an_agent_shows_its_name_and_its_model() {
    let mut own = ann();
    own.settings.model.id = "claude-opus-5-5".into();
    own.settings.model.effort = "high".into();
    own.settings.approve = Some(PermissionMode::Manual);
    let mut w = window(vec![of("a1", ID)], vec![own.clone()]);
    assert_eq!(rings(&w), ["leaf"], "before its chat in the list");
    w.act(Action::NewAgentChat { agent: ID.into() });
    w.settle();
    assert!(w.says_it("Ann") && w.says_it("Sums up the sales"));
    assert!(w.has_button("Effort · High"));
    w.button("Opus 5.5 · เปลี่ยนโมเดล");
    w.models(Ok(r#"{"models":["claude-opus-5-5","gpt-5"]}"#));
    w.press("menuitemcheckbox", "gpt-5");
    let model = |w: &Window| w.rt.state.shell.composer().inference.model.clone();
    assert_eq!(
        model(&w).as_deref(),
        Some("gpt-5"),
        "the one of Waja is another one here"
    );
    w.button("gpt-5 · เปลี่ยนโมเดล");
    w.press("menuitemcheckbox", "Opus 5.5");
    assert_eq!(model(&w), None, "its own is followed");

    w.button("Auto");
    assert!(w.says_it("เอเจนต์นี้ตั้งไว้เข้มกว่า: Manual"), "{:?}", w.texts());
    own.settings.approve = Some(PermissionMode::AcceptEdits);
    w.act(Action::SetPermission(PermissionMode::Manual));
    w.act(Action::LoadAgents);
    w.agents(Ok(&agents(vec![own])));
    assert!(w.has_button("Accept edits"), "the menu is still open");
    assert!(!w.says_it("เอเจนต์นี้ตั้งไว้เข้มกว่า"), "the chat is stricter");
}

#[test]
fn a_chat_without_its_agent_offers_to_go_on_with_waja() {
    let mut w = window(vec![of("a1", ID)], vec![ann()]);
    w.saved("a1", &["user hi"]);
    w.act(Action::LoadAgents);
    w.agents(Ok(&agents(vec![])));
    w.agents(Ok(&agents(vec![])));
    assert!(w.says_it("เอเจนต์ของแชทนี้ถูกลบแล้ว"), "{:?}", w.texts());
    assert!(w.says_it("Waja อาจทำได้มากกว่าเอเจนต์ตัวเดิม งานตามเวลาของแชทนี้จะถูกลบ"));
    w.did();
    w.button("คุยต่อกับ Waja");
    let effects = w.did();
    assert_eq!(brief(&effects), ["release a1"]);
    w.answer(call(&effects, "release a1"), Ok(OK));
    w.types("on");
    assert_eq!(w.chat().draft, "on");
}

#[test]
fn a_broken_agent_says_why_and_cannot_be_chatted_with() {
    let mut w = window(vec![of("a1", ID)], vec![broken(ID)]);
    page(&mut w, vec![broken(ID)]);
    assert!(w.says_it("agent.json: v: must be 1"));
    assert!(!w.has_button("แชท · Ann"));
    w.saved("a1", &["user hi"]);
    assert!(w.says_it("agent.json: v: must be 1"), "{:?}", w.texts());
    assert!(!w.has("textbox", words::MESSAGE));
}

#[test]
fn the_page_is_used_with_the_keyboard_alone() {
    let hidden = AgentItem {
        hidden: true,
        settings: settings("Bob"),
        ..agent("b2")
    };
    let list = || vec![ann(), hidden.clone()];
    let mut w = window(vec![], list());
    page(&mut w, list());
    let focused = |w: &Window| w.all().into_iter().find(|e| e.focused).and_then(|e| e.accessible_name);
    let goes = |w: &mut Window, name: &str| {
        for _ in 0..40 {
            w.key(Key::Tab);
            if focused(w).as_deref() == Some(name) {
                return;
            }
        }
        panic!("the keyboard does not come to {name}");
    };
    for name in ["Waja", "แชท · Ann", "จัดทีม", "ทีมพัฒนา", "ทีมวางแผน", "ที่ซ่อนไว้ 1"]
    {
        w.key(Key::Tab);
        if focused(&w).as_deref() != Some(name) {
            goes(&mut w, name);
        }
    }
    w.key(Key::Enter);
    w.settle();
    w.key(Key::Tab);
    assert_eq!(focused(&w).as_deref(), Some("แชท · Bob"));
    w.key(Key::Enter);
    w.settle();
    assert_eq!(w.chat().agent.as_deref(), Some("b2"));
    w.types_anywhere("hi");
    assert_eq!(w.chat().draft, "hi", "the keyboard is in the field");
}

#[test]
fn a_page_with_long_names_fits_a_small_window() {
    let mut long = ann();
    long.settings.name = "ผู้ช่วยสรุปยอดขายรายสาขาและภาคทั้งหมด".into();
    long.settings.job = "รวมยอดขายของทุกสาขาในแต่ละวัน เทียบกับเป้าของเดือน แล้วบอกสาขาที่ต่ำกว่าเป้า ".repeat(2);
    let mut bad = broken("b2");
    bad.broken = Some("agent.json: skills: must be a list of names, each of them once".into());
    for (width, height) in [WIDE, (360., 780.)] {
        let mut w = Window::new((width, height), vec![]);
        if width < WIDE.0 {
            // there is no list beside the chat, so the way goes over the field
            w.button("Build mode · ทีมเอเจนต์");
            w.press("menuitem", "ทีมเอเจนต์");
            w.agents(Ok(&agents(vec![long.clone(), bad.clone()])));
        } else {
            page(&mut w, vec![long.clone(), bad.clone()]);
        }
        for e in w.all().into_iter().filter(|e| e.role == "button") {
            let [x, _, wide, _] = e.rect;
            assert!(
                x >= 0. && x + wide <= width + 0.5,
                "{:?} at {x} + {wide}",
                e.accessible_name
            );
        }
        let [_, top, _, high] = w.place(&long.settings.name);
        let button = w.rt.find_by_role("button", &format!("แชท · {}", long.settings.name));
        assert!(button.unwrap().rect[1] < top + 4. * high, "beside its name");
    }
}

// ---- the form ----

fn skills() -> String {
    let skill = |name: &str, title: &str| SkillItem {
        name: name.into(),
        title: title.into(),
        description: "Reads them".into(),
    };
    encode_query(&Query::Skills(vec![skill("pdf", "PDF"), skill("csv", "Tables")]))
}

/// `waja` tells everything of the agent that it was asked for.
fn reads(w: &mut Window, detail: &AgentDetail) {
    let effects = w.did();
    let asked = call(&effects, &format!("query agent {}", detail.item.id));
    w.answer(call(&effects, "query skills"), Ok(&skills()));
    w.answer(asked, Ok(&told(detail)));
    w.settle();
}

/// The form of an agent among the six and itself, with the keyboard at a field.
fn form_at(detail: &AgentDetail, at: Option<Field>) -> Window {
    let mut list = six();
    list.push(detail.item.clone());
    let mut w = window(vec![], list);
    w.did();
    w.rt.update(|s, tx| s.edit_agent(&detail.item.id, at, tx));
    w.frame();
    reads(&mut w, detail);
    w
}

fn form(detail: &AgentDetail) -> Window {
    form_at(detail, None)
}

/// What is to be saved, and as which agent.
fn saved(effects: &[Effect]) -> Option<(Option<String>, AgentSave)> {
    effects.iter().find_map(|effect| match effect {
        Effect::Call {
            what: Call::SaveAgent { id, save },
            ..
        } => Some((id.clone(), save.clone())),
        _ => None,
    })
}

/// Presses the button that saves, and gives what comes of that.
fn saves(w: &mut Window, name: &str) -> (Option<String>, AgentSave) {
    w.did();
    w.button(name);
    let effects = w.did();
    saved(&effects).unwrap_or_else(|| panic!("nothing is saved: {:?} {:?}", brief(&effects), w.texts()))
}

fn at(w: &Window) -> Option<ElementInfo> {
    w.all().into_iter().find(|e| e.focused)
}

/// What has the keyboard, by its name.
fn focused(w: &Window) -> String {
    at(w).and_then(|e| e.accessible_name).unwrap_or_default()
}

/// Goes on with Tab until this has the keyboard.
fn tabs_to(w: &mut Window, name: &str) {
    for _ in 0..80 {
        if focused(w) == name {
            return;
        }
        w.key(Key::Tab);
    }
    panic!("the keyboard does not come to {name}");
}

fn drafted(w: &mut Window, number: u64, result: Result<&str, &str>) {
    let result = result.map(str::to_string).map_err(str::to_string);
    w.rt.update(|s, tx| s.agent_drafted(number, result, tx));
    w.settle();
}

/// The window is to be closed. Gives whether the user is asked first.
fn asks_to_close(w: &mut Window) -> bool {
    let mut asks = false;
    w.rt.update(|s, _| asks = s.asks_to_close());
    w.settle();
    asks
}

const LEAVE: &str = "ทิ้งสิ่งที่แก้ไว้ไหม";

#[test]
fn only_a_name_is_needed() {
    let mut w = Window::with_agents();
    w.button("สร้างเอเจนต์");
    assert!(w.has("heading", "สร้างเอเจนต์"));
    assert_eq!(focused(&w), "ชื่อ", "the first field has the keyboard");
    w.types_anywhere("  เลขายอดขาย ");
    let (id, save) = saves(&mut w, "สร้างเอเจนต์");
    let nothing_else = AgentSave {
        settings: settings("เลขายอดขาย"),
        instructions: String::new(),
        hash: None,
    };
    assert_eq!((id, save), (None, nothing_else));
}

#[test]
fn a_saved_agent_is_seen_on_the_page() {
    let mut w = Window::with_agents();
    w.button("สร้างเอเจนต์");
    w.fills("ชื่อ", "Ann");
    w.did();
    w.button("สร้างเอเจนต์");
    let effects = w.did();
    w.answer(call(&effects, "save agent new"), Ok(&detail(ID)));
    let mut list = six();
    list.push(ann());
    w.agents(Ok(&agents(list)));
    assert!(w.has_button("แชท · Ann") && !w.has("textbox", "ชื่อ"), "{:?}", w.texts());
}

#[test]
fn a_save_that_fails_keeps_what_was_typed() {
    for why in [
        "name: another agent has this name",
        "The agent was changed since it was read",
        words::WAJA_TOO_SLOW,
    ] {
        let mut w = Window::with_agents();
        w.button("สร้างเอเจนต์");
        w.fills("ชื่อ", "เลขายอดขาย");
        w.fills("คำสั่ง", "สรุปยอดของแต่ละสาขา");
        w.button("สร้างเอเจนต์");
        let effects = w.did();
        w.answer(last_call(&effects), Err(why));
        assert!(
            w.says_it("เลขายอดขาย") && w.says_it("สรุปยอดของแต่ละสาขา"),
            "{why}: {:?}",
            w.texts()
        );
        assert!(w.has_button("สร้างเอเจนต์"));
    }
}

#[test]
fn why_a_save_failed_is_told_above_the_button_and_nowhere_else() {
    let mut w = Window::with_agents();
    w.button("สร้างเอเจนต์");
    w.fills("ชื่อ", "Ann");
    w.button("สร้างเอเจนต์");
    let effects = w.did();
    w.announced();
    w.answer(last_call(&effects), Err("No room on the disk"));
    w.settle();
    let button = w.rt.find_by_role("button", "สร้างเอเจนต์").unwrap();
    assert!(w.place("No room on the disk")[1] < button.rect[1]);
    assert!(w.announced().iter().any(|said| said.contains("No room on the disk")));
    w.button("ยกเลิก");
    w.button("ทิ้ง");
    assert!(w.has_button("แชท · นักวิจัย") && !w.says_it("No room on the disk"));
}

#[test]
fn what_is_refused_beside_the_fields_is_told_above_the_button() {
    let mut w = Window::with_agents();
    w.did();
    w.button("สร้างเอเจนต์");
    let effects = w.did();
    let odd = SkillItem {
        name: "a/b".into(),
        title: "Odd".into(),
        description: String::new(),
    };
    w.answer(
        call(&effects, "query skills"),
        Ok(&encode_query(&Query::Skills(vec![odd]))),
    );
    w.fills("ชื่อ", "Eve");
    w.button("เพิ่มทักษะ");
    w.did();
    w.settle();
    w.press("menuitemcheckbox", "Odd");
    w.key(Key::Escape);
    w.button("สร้างเอเจนต์");
    assert!(saved(&w.did()).is_none());
    assert!(
        w.says_it("skills: must be a list of up to 100 names without /"),
        "{:?}",
        w.texts()
    );
    assert!(w.says_it("Eve"));
}

#[test]
fn a_save_runs_once_and_the_fields_stay_meanwhile() {
    let mut w = Window::with_agents();
    w.button("สร้างเอเจนต์");
    w.fills("ชื่อ", "Ann");
    w.button("สร้างเอเจนต์");
    let first = w.did();
    assert!(saved(&first).is_some());
    assert!(!w.has_button("สร้างเอเจนต์"), "the button says that it is busy");
    w.button(words::SAVES);
    w.press("textbox", "ชื่อ");
    w.types_anywhere("x");
    w.press("switch", "ความจำของตัวเอง");
    assert!(saved(&w.did()).is_none());
    w.answer(call(&first, "save agent new"), Err("No"));
    let (_, save) = saves(&mut w, "สร้างเอเจนต์");
    assert_eq!(save.settings, settings("Ann"));
}

#[test]
fn a_wrong_field_is_told_at_the_field() {
    let mut w = Window::with_agents();
    w.button("สร้างเอเจนต์");
    w.fills("หน้าที่", "สรุปยอด");
    let long = "ก".repeat(41);
    for (field, text, says) in [
        ("ชื่อ", "", "ต้องมีชื่อ"),
        ("ชื่อ", long.as_str(), "ชื่อยาวได้ไม่เกิน 40 ตัวอักษร"),
        ("ชื่อ", "a@b", "ชื่อใช้ @ หรืออักขระที่มองไม่เห็นไม่ได้"),
        ("หน้าที่", &"ก".repeat(201), "หน้าที่ยาวได้ไม่เกิน 200 ตัวอักษร"),
    ] {
        w.fills("ชื่อ", "Ann");
        w.fills(field, text);
        assert!(!w.says_it(says), "nothing is told before it is asked for");
        w.did();
        w.announced();
        w.button("สร้างเอเจนต์");
        assert!(saved(&w.did()).is_none(), "{says}");
        let of = w.rt.find_by_role("textbox", field).unwrap();
        let [_, y, _, high] = of.rect;
        let told = w.place(says)[1];
        assert!(told >= y + high - 12. && told < y + high + 24., "{says}: {told} {y}");
        assert_eq!(focused(&w), field);
        assert!(w.announced().iter().any(|said| said == says), "{says}");
        w.types_anywhere("x");
        assert!(!w.says_it(says), "it goes as soon as the field is changed");
    }
}

#[test]
fn a_name_that_another_agent_has_is_not_sent() {
    let hidden = AgentItem {
        hidden: true,
        settings: settings("Bob"),
        ..agent("b2")
    };
    let mut list = six();
    list.extend([ann(), hidden, broken("bad")]);
    let mut w = window(vec![], list.clone());
    page(&mut w, list);
    w.button("สร้างเอเจนต์");
    for name in ["นักวิจัย", " bob ", "ANN"] {
        w.fills("ชื่อ", name);
        w.did();
        w.button("สร้างเอเจนต์");
        assert!(saved(&w.did()).is_none(), "{name}");
        assert!(w.says_it("มีเอเจนต์ชื่อนี้แล้ว"), "{name}");
        assert_eq!(focused(&w), "ชื่อ");
    }
    let mut w = form(&whole(ann()));
    w.fills("หน้าที่", "Counts");
    assert_eq!(
        saves(&mut w, words::SAVE).1.settings.name,
        "Ann",
        "its own name is free"
    );
}

/// Ann with everything that an agent can have.
fn rich() -> AgentDetail {
    let mut rich = whole(ann());
    rich.item.settings.apps = serde_json::from_str(r#"{"drive":{"delete":"off"}}"#).unwrap();
    rich.item.settings.steps = Some(12);
    rich.item.settings.model = ModelChoice {
        id: "gpt-5".into(),
        effort: "high".into(),
    };
    rich.item.settings.approve = Some(PermissionMode::Plan);
    rich.item.settings.memory = false;
    rich.notes = vec![AgentNote {
        key: "n1".into(),
        value: "A note of Ann".into(),
        waiting: false,
    }];
    rich
}

#[test]
fn a_copy_begins_without_name_hash_or_notes() {
    let ann = rich();
    let mut w = Window::with_agents();
    w.did();
    w.rt.update(|s, tx| s.begin_agent(Some(ID), tx));
    w.frame();
    reads(&mut w, &ann);
    assert!(w.has("heading", "สร้างเอเจนต์") && w.says_it("Be brief."));
    assert!(!w.says_it("A note of Ann"));
    assert_eq!(focused(&w), "ชื่อ");
    w.button("สร้างเอเจนต์");
    assert!(w.says_it("ต้องมีชื่อ"), "the name is not copied");
    w.fills("ชื่อ", "Eve");
    let (id, save) = saves(&mut w, "สร้างเอเจนต์");
    let mut settings = ann.item.settings.clone();
    settings.name = "Eve".into();
    let copy = AgentSave {
        settings,
        instructions: "Be brief.".into(),
        hash: None,
    };
    assert_eq!((id, save), (None, copy));
}

#[test]
fn beginning_from_an_agent_asks_before_it_replaces_what_was_typed() {
    let mut developer = whole(of_waja!("developer"));
    developer.instructions = "Write code.".into();
    let mut w = Window::with_agents();
    w.button("สร้างเอเจนต์");
    w.fills("ชื่อ", "Eve");
    w.did();
    w.button("นักวิเคราะห์");
    let mut analyst = whole(of_waja!("analyst"));
    analyst.instructions = "Find the goal.".into();
    reads(&mut w, &analyst);
    assert!(
        w.says_it("Find the goal.") && w.says_it("Eve"),
        "nothing was typed there"
    );
    w.fills("คำสั่ง", "My own words");
    w.did();
    w.button("เอเจนต์ตัวอื่น");
    w.press("menuitem", "นักพัฒนา");
    assert!(w.says_it("แทนที่หน้าที่และคำสั่งที่มีอยู่ไหม"), "{:?}", w.texts());
    assert!(brief(&w.did()).is_empty());
    w.button("ยกเลิก");
    assert!(w.says_it("My own words"));
    w.button("เอเจนต์ตัวอื่น");
    w.press("menuitem", "นักพัฒนา");
    w.button("แทนที่");
    reads(&mut w, &developer);
    assert!(w.says_it("Write code.") && w.says_it("Eve") && !w.says_it("My own words"));
}

#[test]
fn what_the_form_does_not_show_is_kept() {
    let ann = rich();
    let mut w = form(&ann);
    assert!(w.has("heading", "แก้ไข Ann"));
    assert!(!w.says_it("เริ่มจาก"), "that is for a new one");
    w.fills("หน้าที่", "Counts");
    let (id, save) = saves(&mut w, words::SAVE);
    let mut settings = ann.item.settings.clone();
    settings.job = "Counts".into();
    assert_eq!(id.as_deref(), Some(ID));
    assert_eq!(save.hash.as_deref(), Some("h1"));
    assert_eq!((save.settings, save.instructions), (settings, "Be brief.".into()));
}

#[test]
fn what_is_chosen_beside_the_fields_is_saved() {
    let mut w = Window::with_agents();
    w.button("สร้างเอเจนต์");
    let effects = w.did();
    w.answer(call(&effects, "query skills"), Ok(&skills()));
    w.fills("ชื่อ", "Eve");
    w.press("radio", "หมี");
    w.press("radio", "ม่วง");
    w.button("ค่าหลัก · โมเดล");
    w.models(Ok(r#"{"models":["gpt-5","small"]}"#));
    w.press("menuitemradio", "small");
    assert!(w.has_button("small · โมเดล"), "{:?}", w.texts());
    w.button("เพิ่มทักษะ");
    w.press("menuitemcheckbox", "PDF");
    w.press("menuitemcheckbox", "Tables");
    w.key(Key::Escape);
    w.settle();
    assert!(w.says_it("2 จาก 2"));
    w.button("เอาออก · PDF");
    w.press("switch", "แก้ไฟล์และรันคำสั่ง");
    w.press("switch", "ความจำของตัวเอง");
    w.button("ตามแชท · การอนุมัติ");
    w.press("menuitemradio", "ถามก่อนแก้");
    let mut wanted = settings("Eve");
    wanted.look = waja_protocol::Look {
        face: "bear".into(),
        color: "violet".into(),
    };
    wanted.model.id = "small".into();
    wanted.skills = Some(vec!["csv".into()]);
    wanted.files = Files::Read;
    wanted.memory = false;
    wanted.approve = Some(PermissionMode::Manual);
    assert_eq!(saves(&mut w, "สร้างเอเจนต์").1.settings, wanted);
}

#[test]
fn taking_the_last_skill_away_leaves_none_and_not_all() {
    let mut ann = whole(ann());
    ann.item.settings.skills = Some(vec!["pdf".into()]);
    let mut w = form(&ann);
    w.button("เอาออก · PDF");
    assert_eq!(saves(&mut w, words::SAVE).1.settings.skills, Some(vec![]));
}

#[test]
fn leaving_with_changes_asks_first() {
    type Way = (&'static str, fn(&mut Window), fn(&Window) -> bool);
    let ways: [Way; 6] = [
        ("back", |w| w.button("กลับ"), |w| w.has_button("แชท · Ann")),
        ("cancel", |w| w.button("ยกเลิก"), |w| w.has_button("แชท · Ann")),
        ("escape", |w| w.key(Key::Escape), |w| w.has_button("แชท · Ann")),
        ("the page itself", |w| w.button("เอเจนต์"), |w| w.has_button("แชท · Ann")),
        ("tools", |w| w.button("เครื่องมือ"), |w| w.has("heading", "เครื่องมือ")),
        (
            "a new chat",
            |w| w.button("สร้างแชทใหม่"),
            |w| w.has("textbox", words::MESSAGE),
        ),
    ];
    for (name, leaves, is_there) in ways {
        let mut w = form(&whole(ann()));
        leaves(&mut w);
        w.settle();
        assert!(!w.says_it(LEAVE) && is_there(&w), "{name}: nothing was changed");

        let mut w = form(&whole(ann()));
        w.fills("คำสั่ง", "My own words");
        leaves(&mut w);
        w.settle();
        assert!(w.says_it(LEAVE), "{name}: {:?}", w.texts());
        w.button("แก้ต่อ");
        assert!(!w.says_it(LEAVE) && w.says_it("My own words"), "{name}");
        leaves(&mut w);
        w.settle();
        w.button("ทิ้ง");
        assert!(is_there(&w) && !w.says_it("My own words"), "{name}: {:?}", w.texts());
        w.rt.update(|s, tx| s.edit_agent(ID, None, tx));
        w.frame();
        reads(&mut w, &whole(ann()));
        assert!(
            w.says_it("Be brief.") && !w.says_it("My own words"),
            "{name}: it is gone"
        );
    }
}

#[test]
fn the_app_does_not_close_or_quit_over_what_was_typed() {
    let mut w = form(&whole(ann()));
    assert!(!asks_to_close(&mut w), "nothing was changed");
    w.fills("คำสั่ง", "My own words");
    assert!(asks_to_close(&mut w));
    assert!(w.says_it(LEAVE));
    w.button("แก้ต่อ");

    // the island shows a chat over it: what was typed waits
    w.act(Action::NewAgentChat { agent: ID.into() });
    w.settle();
    assert!(!w.says_it("My own words") && !w.says_it(LEAVE));
    w.did();
    w.act(Action::AskQuit);
    w.settle();
    let effects = w.did();
    assert!(!brief(&effects).contains(&"quit".into()), "{:?}", brief(&effects));
    assert!(brief(&effects).contains(&"show".into()), "the question can be seen");
    assert!(w.says_it(LEAVE) && w.says_it("My own words"), "{:?}", w.texts());
    w.button("ทิ้ง");
    assert!(brief(&w.did()).contains(&"quit".into()));
}

#[test]
fn what_was_typed_waits_while_the_island_shows_something_else() {
    let mut w = Window::with_agents();
    w.button("สร้างเอเจนต์");
    w.fills("ชื่อ", "Eve");
    w.act(Action::NewAgentChat { agent: ID.into() });
    w.settle();
    assert!(!w.has("textbox", "ชื่อ"));
    w.button("เอเจนต์");
    assert!(w.has("textbox", "ชื่อ") && w.says_it("Eve"), "{:?}", w.texts());
}

#[test]
fn a_draft_fills_the_instructions() {
    let mut w = Window::with_agents();
    w.button("สร้างเอเจนต์");
    w.asked_host();
    w.button("ให้ Waja ช่วยร่าง");
    assert!(w.says_it("ต้องมีชื่อหรือหน้าที่ก่อน"));
    assert!(w.asked_host().is_empty());
    w.fills("ชื่อ", "Eve");
    w.fills("หน้าที่", "Counts");
    w.button("ให้ Waja ช่วยร่าง");
    assert_eq!(w.asked_host(), ["draft 1 Eve | Counts"], "nothing else goes out");
    assert!(!w.has_button("ให้ Waja ช่วยร่าง") && w.has_button("กำลังร่าง"));
    w.button("กำลังร่าง");
    assert!(w.asked_host().is_empty(), "once");
    drafted(&mut w, 1, Ok("Count the sales."));
    assert!(w.says_it("Count the sales.") && w.has_button("ให้ Waja ช่วยร่าง"));
    w.button("ให้ Waja ช่วยร่าง");
    assert!(w.says_it("แทนที่คำสั่งที่มีอยู่ไหม"));
    assert!(w.asked_host().is_empty());
    w.button("แทนที่");
    assert_eq!(w.asked_host(), ["draft 2 Eve | Counts"]);
    drafted(&mut w, 2, Ok("Count them all."));
    assert!(w.says_it("Count them all.") && !w.says_it("Count the sales."));
}

#[test]
fn a_job_alone_is_enough_for_a_draft() {
    let mut w = Window::with_agents();
    w.button("สร้างเอเจนต์");
    w.fills("หน้าที่", "Counts");
    w.asked_host();
    w.button("ให้ Waja ช่วยร่าง");
    let asked = w.asked_host();
    let (name, job) = asked[0].strip_prefix("draft 1 ").unwrap().split_once(" | ").unwrap();
    assert_eq!(job, "Counts");
    let request = serde_json::json!({"v": 1, "name": name, "job": job});
    assert!(
        AgentSettings::checked(&request).is_ok(),
        "waja takes none without a name"
    );
    drafted(&mut w, 1, Ok("Count the sales."));
    assert!(w.says_it("Count the sales."));
    w.button("สร้างเอเจนต์");
    assert!(w.says_it("ต้องมีชื่อ"), "it gives the agent no name");
}

#[test]
fn a_draft_never_replaces_what_was_typed_meanwhile() {
    let mut w = Window::with_agents();
    w.button("สร้างเอเจนต์");
    w.fills("ชื่อ", "Eve");
    w.button("ให้ Waja ช่วยร่าง");
    w.fills("คำสั่ง", "My own words");
    assert!(w.has_button("ให้ Waja ช่วยร่าง"), "it waits for no draft any more");
    drafted(&mut w, 1, Ok("Count the sales."));
    assert!(w.says_it("My own words") && !w.says_it("Count the sales."));

    // nor does it come into the next form
    w.button("ให้ Waja ช่วยร่าง");
    w.button("แทนที่");
    w.button("กลับ");
    w.button("ทิ้ง");
    w.button("สร้างเอเจนต์");
    w.fills("ชื่อ", "Eve");
    w.button("ให้ Waja ช่วยร่าง");
    drafted(&mut w, 2, Ok("The old one."));
    assert!(!w.says_it("The old one.") && w.has_button("กำลังร่าง"));
    drafted(&mut w, 3, Ok("The new one."));
    assert!(w.says_it("The new one."));
}

#[test]
fn an_empty_or_failed_draft_changes_nothing_and_is_told_near_the_button() {
    let mut w = Window::with_agents();
    w.button("สร้างเอเจนต์");
    w.fills("ชื่อ", "Eve");
    w.fills("คำสั่ง", "My own words");
    let says = ["โมเดลไม่ได้ส่งร่างมา ลองอีกครั้ง", "ร่างไม่ได้: No key"];
    for (n, result) in [(1, Ok(" \n")), (2, Err("No key"))] {
        w.button("ให้ Waja ช่วยร่าง");
        w.button("แทนที่");
        w.announced();
        drafted(&mut w, n, result);
        let said = says[n as usize - 1];
        assert!(w.says_it("My own words") && w.says_it(said), "{:?}", w.texts());
        assert!(w.announced().iter().any(|all| all == said));
        let button = w.rt.find_by_role("button", "ให้ Waja ช่วยร่าง").unwrap();
        assert!((w.place(said)[1] - button.rect[1]).abs() < 48.);
    }
}

#[test]
fn a_change_from_elsewhere_can_be_read_again() {
    let mut w = form(&whole(ann()));
    w.fills("คำสั่ง", "My own words");
    w.button(words::SAVE);
    let effects = w.did();
    let why = "The agent was changed since it was read; read it again";
    w.answer(call(&effects, &format!("save agent {ID}")), Err(why));
    w.settle();
    assert!(w.says_it("มีการแก้เอเจนต์นี้จากที่อื่น") && !w.says_it(why));
    w.did();
    w.button("อ่านค่าล่าสุด");
    let mut newest = whole(ann());
    newest.item.settings.job = "Counts everything".into();
    newest.instructions = "Be loud.".into();
    newest.hash = "h2".into();
    reads(&mut w, &newest);
    assert!(!w.says_it("มีการแก้เอเจนต์นี้จากที่อื่น"));
    assert!(w.says_it("Counts everything"), "what the user left alone is the newest");
    assert!(w.says_it("My own words"), "what was typed stays");
    let (_, save) = saves(&mut w, words::SAVE);
    assert_eq!(save.hash.as_deref(), Some("h2"));
    assert_eq!(
        (save.settings.job.as_str(), save.instructions.as_str()),
        ("Counts everything", "My own words")
    );
}

#[test]
fn a_broken_agent_is_written_anew_when_the_user_says_so() {
    let mut bad = whole(broken(ID));
    bad.item.settings = settings(ID);
    let mut w = window(vec![of("a1", ID)], vec![bad.item.clone()]);
    page(&mut w, vec![bad.item.clone()]);
    w.did();
    w.button("แก้ไข · x1y2z3");
    reads(&mut w, &bad);
    assert!(w.says_it("agent.json ใช้ไม่ได้: v: must be 1"), "{:?}", w.texts());
    assert!(w.says_it("เมื่อบันทึก Waja จะเขียนไฟล์ใหม่ตามที่เห็นในหน้านี้"));
    assert!(saved(&w.did()).is_none(), "nothing is saved by itself");
    let (id, save) = saves(&mut w, words::SAVE);
    assert_eq!((id.as_deref(), save.hash.as_deref()), (Some(ID), Some("h1")));

    // the way there from a chat that cannot go on
    let mut w = window(vec![of("a1", ID)], vec![bad.item.clone()]);
    w.saved("a1", &["user hi"]);
    w.did();
    w.button("แก้ไข");
    bad.hash = String::new();
    reads(&mut w, &bad);
    assert!(w.says_it("agent.json ใช้ไม่ได้: v: must be 1"));
    assert!(!w.has_button(words::SAVE), "there is nothing to save it over");
    assert!(w.says_it("อ่านไฟล์ของเอเจนต์นี้ไม่ได้ จึงบันทึกทับไม่ได้"));
    assert!(!w.says_it("เมื่อบันทึก Waja จะเขียนไฟล์ใหม่ตามที่เห็นในหน้านี้"));
}

#[test]
fn escape_closes_what_lies_over_the_form_and_not_the_form() {
    let lists = |w: &Window| w.all().iter().any(|e| e.role == "menu");
    let mut w = form(&whole(ann()));
    w.fills("คำสั่ง", "My own words");
    for opens in ["ค่าหลัก · โมเดล", "ตามแชท · การอนุมัติ", "เพิ่มทักษะ"]
    {
        w.button(opens);
        w.settle();
        assert!(lists(&w), "{opens}");
        w.key(Key::Escape);
        w.settle();
        assert!(!lists(&w) && !w.says_it(LEAVE), "{opens}");
    }
    w.key(Key::Escape);
    w.settle();
    assert!(w.says_it(LEAVE));
    w.key(Key::Escape);
    w.settle();
    assert!(!w.says_it(LEAVE) && w.says_it("My own words"));
}

#[test]
fn a_draft_does_not_change_what_is_being_saved() {
    let mut w = form(&whole(ann()));
    w.fills("คำสั่ง", "");
    w.button("ให้ Waja ช่วยร่าง");
    let asked = w.asked_host();
    assert_eq!(asked.len(), 1, "{asked:?}");
    w.button(words::SAVE);
    let did = w.did();
    assert!(saved(&did).is_some());
    drafted(&mut w, 1, Ok("A draft"));
    w.answer(last_call(&did), Err("The disk is full"));
    assert!(
        !w.says_it("A draft") && w.says_it("The disk is full"),
        "{:?}",
        w.texts()
    );
}

#[test]
fn a_form_that_cannot_be_read_says_why_and_asks_again() {
    let mut w = window(vec![], vec![ann()]);
    w.did();
    w.rt.update(|s, tx| s.edit_agent(ID, None, tx));
    w.frame();
    let effects = w.did();
    w.answer(call(&effects, &format!("query agent {ID}")), Err("No way"));
    w.settle();
    assert!(w.says_it("No way") && !w.has("textbox", "ชื่อ"));
    w.button(words::AGAIN);
    reads(&mut w, &whole(ann()));
    assert!(!w.says_it("No way") && w.says_it("Be brief."));
}

#[test]
fn the_form_opens_at_a_field() {
    for (field, name) in [
        (Field::Name, "ชื่อ"),
        (Field::Job, "หน้าที่"),
        (Field::Instructions, "คำสั่ง"),
        (Field::Model, "ค่าหลัก · โมเดล"),
        (Field::Skills, "เพิ่มทักษะ"),
        (Field::Files, "แก้ไฟล์และรันคำสั่ง"),
        (Field::Memory, "ความจำของตัวเอง"),
        (Field::Approve, "ตามแชท · การอนุมัติ"),
    ] {
        let w = form_at(&whole(ann()), Some(field));
        assert_eq!(focused(&w), name);
        let [_, y, _, high] = at(&w).unwrap().visible;
        assert!(high > 0. && y < WIDE.1, "{name} is seen");
    }
}

#[test]
fn the_form_is_used_with_the_keyboard_alone() {
    let mut w = Window::with_agents();
    tabs_to(&mut w, "สร้างเอเจนต์");
    w.key(Key::Enter);
    w.settle();
    let effects = w.did();
    w.answer(call(&effects, "query skills"), Ok(&skills()));
    assert_eq!(focused(&w), "ชื่อ");
    w.types_anywhere("Eve");
    w.key(Key::Tab);
    assert_eq!(focused(&w), "หน้าที่");
    w.types_anywhere("Counts");
    tabs_to(&mut w, "คำสั่ง");
    w.types_anywhere("One");
    w.key(Key::Enter);
    w.types_anywhere("Two");
    w.key(Key::Tab);
    tabs_to(&mut w, "ค่าหลัก · โมเดล");
    tabs_to(&mut w, "เพิ่มทักษะ");
    w.key(Key::Enter);
    w.settle();
    w.key(Key::Down);
    w.key(Key::Enter);
    w.key(Key::Escape);
    w.settle();
    assert_eq!(focused(&w), "เพิ่มทักษะ", "the menu gives the keyboard back");
    tabs_to(&mut w, "แก้ไฟล์และรันคำสั่ง");
    w.key(Key::Text(" ".into()));
    // the faces and the colours are one stop each, and the arrows choose
    tabs_to(&mut w, "กระต่าย");
    for name in ["แมว", "หมี"] {
        w.key(Key::Right);
        assert_eq!(focused(&w), name);
    }
    w.key(Key::Tab);
    assert_ne!(focused(&w), "จิ้งจอก", "one stop");
    tabs_to(&mut w, "แดงอิฐ");
    w.key(Key::Left);
    assert_eq!(focused(&w), "เทา", "round the end");
    w.did();
    tabs_to(&mut w, "สร้างเอเจนต์");
    w.key(Key::Enter);
    w.settle();
    let (_, save) = saved(&w.did()).expect("it is saved");
    let mut wanted = settings("Eve");
    wanted.job = "Counts".into();
    wanted.look = waja_protocol::Look {
        face: "bear".into(),
        color: "slate".into(),
    };
    wanted.files = Files::Read;
    wanted.skills = Some(vec!["pdf".into()]);
    assert_eq!((save.settings, save.instructions), (wanted, "One\nTwo".into()));
}

#[test]
fn an_agent_of_waja_keeps_its_name_when_it_is_changed_in_english() {
    let mut w = Window::with_agents();
    w.act(Action::SetLanguage(Language::English));
    w.did();
    w.rt.update(|s, tx| s.edit_agent("researcher", None, tx));
    w.frame();
    reads(&mut w, &whole(of_waja!("researcher")));
    assert!(
        w.has("heading", "Edit Researcher") && !w.says_it("นักวิจัย"),
        "{:?}",
        w.texts()
    );
    w.fills("Instructions", "Find it.");
    assert_eq!(saves(&mut w, "Save").1.settings, of_waja!("researcher").settings);
}

#[test]
fn the_form_fits_a_small_window() {
    let mut long = rich();
    long.item.settings.name = "ผู้ช่วยสรุปยอดขายรายสาขาและภาคทั้งหมด".into();
    long.item.settings.model.id = "a-provider/with-a-model-that-has-a-very-long-name-2026-12-25".into();
    long.item.settings.skills = Some(vec![
        "a-skill-with-a-name-that-is-longer-than-the-window-is-wide".into(),
    ]);
    long.instructions = "ถ้าข้อมูลของสาขาไหนขาด ให้บอกว่าขาด ห้ามเดาตัวเลข\n".repeat(60);
    for language in [Language::Thai, Language::English] {
        for (width, height) in [WIDE, (900., 700.), (360., 780.), (360., 480.)] {
            let mut list = six();
            list.push(long.item.clone());
            let mut w = Window::new((width, height), vec![]);
            w.agents(Ok(&agents(list)));
            w.act(Action::SetLanguage(language));
            for new in [false, true] {
                w.did();
                w.rt.update(|s, tx| {
                    if new {
                        s.begin_agent(Some(ID), tx);
                    } else {
                        s.edit_agent(ID, None, tx);
                    }
                });
                w.frame();
                reads(&mut w, &long);
                for e in w.all() {
                    if ["button", "textbox", "switch", "radio"].contains(&e.role) {
                        let [x, _, wide, _] = e.rect;
                        let name = e.accessible_name;
                        assert!(
                            x >= 0. && x + wide <= width + 0.5,
                            "{name:?} at {x} + {wide} of {width}"
                        );
                    }
                }
                let save = match (language, new) {
                    (Language::Thai, true) => "สร้างเอเจนต์",
                    (Language::Thai, false) => words::SAVE,
                    (Language::English, true) => "Create agent",
                    (Language::English, false) => "Save",
                };
                let [_, y, _, high] = w.rt.find_by_role("button", save).unwrap().visible;
                assert!(high >= 28. && y + high <= height, "{save} is always seen");
            }
        }
    }
}
