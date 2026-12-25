//! The lasting agents: what the app knows of them, the chats that are theirs, and how both are shown.

use rune::{Color, Key};
use waja_app::chat::{From, Slot};
use waja_app::port::Open;
use waja_app::shell::{Action, Closed, Effect, Event};
use waja_app::words;
use waja_protocol::{
    AgentDetail, AgentItem, AgentSave, AgentSettings, ChatItem, Files, PermissionMode, Query, SkillItem, ToWaja,
    encode_query,
};

use crate::drive::{DONE, Drive, FOLDER, OK, TURN, brief, call, chats, item, opened};
use crate::window::{WIDE, Window};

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

fn agents(list: Vec<AgentItem>) -> String {
    encode_query(&Query::Agents(list))
}

fn detail(id: &str) -> String {
    encode_query(&Query::Agent(Box::new(AgentDetail {
        item: agent(id),
        instructions: "Be brief.".into(),
        hash: "h1".into(),
        notes: vec![],
        chats: 0,
        schedules: 0,
        folder: "/home/me/.waja/agents/a".into(),
    })))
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

fn six() -> Vec<AgentItem> {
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
