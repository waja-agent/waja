//! The lasting agents: what the app knows of them, and the chats that are theirs.

use waja_app::chat::{From, Slot};
use waja_app::port::Open;
use waja_app::shell::{Action, Closed, Effect, Event};
use waja_protocol::{AgentDetail, AgentItem, AgentSave, AgentSettings, ChatItem, Query, SkillItem, encode_query};

use crate::drive::{DONE, Drive, FOLDER, OK, TURN, brief, call, chats, item, opened};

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
