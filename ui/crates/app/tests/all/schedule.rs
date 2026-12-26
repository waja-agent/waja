//! What chats send by themselves: how a message is set and taken away, what is told of it, and who sends it when
//! there is no keeper.

use rune::Key;
use waja_app::chat::{Item, Slot, Trouble};
use waja_app::language::Language;
use waja_app::port::{Call, NewSchedule, ScheduleOrder, Tie, Tied};
use waja_app::shell::{Action, Effect, Event, Whose};
use waja_app::words;
use waja_protocol::{
    AgentDetail, AgentItem, AgentSettings, ChatItem, LastRound, Missed, PermissionMode, Query, ScheduleItem,
    encode_query,
};

use crate::agents::agents;
use crate::drive::{DONE, Drive, FOLDER, OK, brief, call, chats, item, reply};
use crate::window::{WIDE, Window};

const ID: &str = "x1y2z3";
const AGAIN: &str = "daily 09:00";

fn plan(chat: &str, when: &str, text: &str) -> ScheduleItem {
    ScheduleItem {
        chat: chat.into(),
        title: "One".into(),
        agent: None,
        cwd: FOLDER.into(),
        when: when.into(),
        text: text.into(),
        next: 1_800_000_000,
        on: Some("2026-12-27 09:00".into()),
        missed: None,
        last: None,
    }
}

fn told(items: &[ScheduleItem]) -> String {
    encode_query(&Query::Schedules(items.to_vec()))
}

fn add(when: &str, text: &str) -> ScheduleOrder {
    ScheduleOrder::Add {
        when: when.into(),
        text: text.into(),
    }
}

fn remove(when: &str, text: &str) -> ScheduleOrder {
    ScheduleOrder::Remove {
        when: when.into(),
        text: text.into(),
    }
}

fn of_chat(id: &str, order: ScheduleOrder) -> Action {
    Action::Schedule {
        whose: Whose::Chat(id.into()),
        order,
    }
}

/// The app has begun, and `waja` has told these chats and what they send.
fn started(list: Vec<ChatItem>, plans: &[ScheduleItem]) -> Drive {
    let mut d = Drive::new();
    let effects = d.on(Event::Started);
    d.answer(call(&effects, "query setup"), Ok(crate::drive::SETUP));
    d.answer(call(&effects, "query chats"), Ok(&chats(list)));
    d.answer(call(&effects, "query schedules"), Ok(&told(plans)));
    d
}

fn calls(effects: &[Effect]) -> Vec<String> {
    let calls = effects.iter().filter_map(|effect| match effect {
        Effect::Call { what, .. } => Some(what),
        _ => None,
    });
    let changes = calls.filter(|what| !matches!(what, Call::Query { .. }));
    changes.map(|what| format!("{what:?}")).collect()
}

fn changed(effects: &[Effect]) -> bool {
    effects.iter().any(|effect| matches!(effect, Effect::SchedulesChanged))
}

// ---- how one is set ----

#[test]
fn a_closed_chat_is_changed_by_a_short_command() {
    let mut d = started(vec![item("a1", "One", FOLDER, false)], &[]);
    d.tied(vec![]);
    let effects = d.act(of_chat("a1", add(AGAIN, "look")));
    let wanted = Call::Schedule {
        chat: "a1".into(),
        order: add(AGAIN, "look"),
    };
    assert_eq!(calls(&effects), [format!("{wanted:?}")]);
    assert!(d.shell.is_scheduling());
    // one at a time: the second press of a button sets nothing twice
    assert!(brief(&d.act(of_chat("a1", add(AGAIN, "look")))).is_empty());
    let effects = d.answer(d.last_call, Ok(OK));
    assert!(changed(&effects) && !d.shell.is_scheduling());
    assert_eq!(d.shell.take_unscheduled(), None);
    d.answer(
        call(&effects, "query schedules"),
        Ok(&told(&[plan("a1", AGAIN, "look")])),
    );
    assert_eq!(d.shell.schedules().len(), 1);
}

#[test]
fn an_open_chat_takes_its_schedule_as_a_command() {
    let mut d = started(vec![], &[]);
    let slot = d.rested("a1");
    let effects = d.act(of_chat("a1", add("every 30m", "look\n  twice")));
    assert!(calls(&effects).is_empty(), "its program holds the chat");
    let said = reply(&effects, "schedule every 30m look\n  twice", "1. every 30m, next …");
    let effects = d.says(slot, &said);
    assert!(changed(&effects) && !d.shell.is_scheduling());
    call(&effects, "query schedules");

    let effects = d.act(of_chat("a1", remove("every 30m", "look\n  twice")));
    let said = reply(
        &effects,
        "schedule remove every 30m look\n  twice",
        "Nothing is scheduled",
    );
    assert!(changed(&d.says(slot, &said)));
}

#[test]
fn what_is_refused_is_told_once() {
    let mut d = started(vec![item("a1", "One", FOLDER, false)], &[]);
    d.act(of_chat("a1", add(AGAIN, "look")));
    let effects = d.answer(d.last_call, Err("No way"));
    assert!(!changed(&effects));
    assert_eq!(d.shell.take_unscheduled().as_deref(), Some("No way"));
    assert_eq!(d.shell.take_unscheduled(), None);

    let mut d = started(vec![], &[]);
    let slot = d.rested("a1");
    let effects = d.act(of_chat("a1", add(AGAIN, "look")));
    d.says(slot, &reply(&effects, "schedule daily 09:00 look", "Error: No way"));
    assert_eq!(d.shell.take_unscheduled().as_deref(), Some("No way"));
    assert_eq!(d.chat(slot).note, None, "it is told where it was asked");
    // a program that ends says nothing of it any more
    d.act(of_chat("a1", add(AGAIN, "look")));
    d.gone(slot, None);
    assert!(!d.shell.is_scheduling() && d.shell.take_unscheduled().is_some());
}

#[test]
fn a_chat_whose_program_ends_is_waited_for() {
    let mut d = started(vec![], &[]);
    let slot = d.rested("a1");
    d.act(Action::SetModel { id: "other".into() });
    let effects = d.answer(d.last_call, Ok("ok"));
    // its settings are old, so it is asked what runs there and then ends
    assert!(brief(&d.says(slot, &reply(&effects, "terminals", crate::drive::NOTHING))).contains(&"close".into()));
    let effects = d.act(of_chat("a1", add(AGAIN, "look")));
    assert!(brief(&effects).is_empty() && d.shell.is_scheduling());
    let effects = d.gone(slot, None);
    assert_eq!(calls(&effects).len(), 1, "{:?}", brief(&effects));
}

#[test]
fn an_agent_gets_a_chat_of_its_own_for_it() {
    let mut d = started(vec![], &[]);
    let effects = d.act(Action::Schedule {
        whose: Whose::Agent {
            id: ID.into(),
            cwd: "/work".into(),
        },
        order: add(AGAIN, "report"),
    });
    let wanted = Call::ScheduleAgent {
        id: ID.into(),
        order: NewSchedule {
            cwd: "/work".into(),
            when: AGAIN.into(),
            text: "report".into(),
        },
    };
    assert_eq!(calls(&effects), [format!("{wanted:?}")]);
    let effects = d.answer(d.last_call, Ok(&told(&[plan("b1", AGAIN, "report")])));
    assert!(changed(&effects), "{:?}", brief(&effects));
    for what in ["query schedules", "query chats"] {
        call(&effects, what);
    }
}

#[test]
fn the_keeper_hears_of_what_goes_with_a_chat() {
    let plans = [plan("a1", AGAIN, "look"), plan("b1", AGAIN, "look")];
    let list = || vec![item("a1", "One", FOLDER, false), item("b1", "Two", FOLDER, false)];
    let mut d = started(list(), &plans);
    d.tied(vec![]);
    d.act(Action::Delete { chat: "a1".into() });
    assert!(changed(&d.answer(d.last_call, Ok(OK))));
    let left: Vec<&str> = d.shell.schedules().iter().map(|plan| plan.chat.as_str()).collect();
    assert_eq!(left, ["b1"]);
    d.act(Action::Release { chat: "b1".into() });
    assert!(changed(&d.answer(d.last_call, Ok(OK))));
    assert!(d.shell.schedules().is_empty());
}

// ---- what is sent ----

fn said(d: &Drive, slot: Slot) -> Vec<(String, bool)> {
    let items = &d.chat(slot).items;
    let said = items.iter().filter_map(|item| match item {
        Item::User { id, text, .. } => Some((text.clone(), items.is_scheduled(*id))),
        _ => None,
    });
    said.collect()
}

#[test]
fn a_scheduled_turn_shows_its_words() {
    let mut d = started(vec![], &[plan("a1", AGAIN, "look")]);
    let slot = d.rested("a1");
    let effects = d.says(slot, r#"{"turn":{"why":"schedule","text":"look"}}"#);
    call(&effects, "query schedules"); // it has another time now
    assert_eq!(said(&d, slot), [("begin a1".into(), false), ("look".into(), true)]);
    d.says(slot, r#"{"assistant":{"text":"All is well"}}"#);
    let effects = d.says(slot, DONE);
    call(&effects, "query schedules"); // and what it has used is known
    let kinds: Vec<bool> = d
        .chat(slot)
        .items
        .iter()
        .map(|item| matches!(item, Item::User { .. }))
        .collect();
    assert_eq!(kinds, [true, true, false], "the words stand above their answer");
}

#[test]
fn a_round_has_the_mode_that_the_chat_had_last() {
    let with = |mode: Option<&str>| ChatItem {
        mode: mode.map(str::to_string),
        ..item("a1", "One", FOLDER, false)
    };
    for (mode, wanted) in [
        (Some("acceptEdits"), Some(PermissionMode::AcceptEdits)),
        (Some("later"), None),
        (None, None),
    ] {
        let mut d = started(vec![with(mode)], &[]);
        d.tied(vec![]);
        assert_eq!(d.shell.round_mode("a1"), wanted, "{mode:?}");
    }
    // the program that is there has it now
    let mut d = started(vec![with(None)], &[]);
    d.tied(vec![]);
    d.rested("a1");
    assert_eq!(d.shell.round_mode("a1"), Some(PermissionMode::Auto));
    // and no round does more than the user allows by now, whether its program is there or not
    d.act(Action::SetPermission(PermissionMode::Manual));
    assert_eq!(d.shell.round_mode("a1"), Some(PermissionMode::Manual));
    let mut d = started(
        vec![with(Some("bypassPermissions")), item("a2", "Two", FOLDER, false)],
        &[],
    );
    d.tied(vec![]);
    assert_eq!(d.shell.round_mode("a1"), Some(PermissionMode::Auto));
    d.act(Action::SetPermission(PermissionMode::DontAsk));
    assert_eq!(d.shell.round_mode("a1"), Some(PermissionMode::DontAsk));
    assert_eq!(
        d.shell.round_mode("a2"),
        Some(PermissionMode::DontAsk),
        "nobody had it, and it does not ask"
    );
    assert_eq!(d.shell.new_round_mode(), Some(PermissionMode::DontAsk));
    // without a keeper the app begins it, as it would now
    let mut d = started(vec![with(Some("plan"))], &[]);
    d.on(Event::NoKeeper);
    assert_eq!(d.shell.round_mode("a1"), Some(PermissionMode::Auto));
}

// ---- without a keeper ----

/// A chat with a schedule, in an app that has no keeper.
fn alone() -> (Drive, Vec<Effect>) {
    let mut d = Drive::new();
    d.on(Event::NoKeeper);
    let effects = d.on(Event::Started);
    d.answer(call(&effects, "query setup"), Ok(crate::drive::SETUP));
    d.answer(
        call(&effects, "query chats"),
        Ok(&chats(vec![item("a1", "One", FOLDER, false)])),
    );
    let effects = d.answer(
        call(&effects, "query schedules"),
        Ok(&told(&[plan("a1", AGAIN, "look")])),
    );
    (d, effects)
}

#[test]
fn without_a_keeper_a_chat_with_a_schedule_stays_open() {
    let (mut d, effects) = alone();
    let did = brief(&effects);
    assert!(did.contains(&format!("open a1 in {FOLDER}")), "{did:?}");
    assert_eq!(d.shell.shown(), None, "nobody has asked to see it");
    let slot = crate::drive::opened(&effects);
    d.answer(
        call(&effects, "query chat a1"),
        Ok(&crate::drive::kept("a1", &["user hi", "said yes"])),
    );
    d.says(slot, &crate::drive::session("a1"));
    // its own clock runs there, so it is not closed when nobody uses it
    for _ in 0..30 {
        assert!(brief(&d.wait(100.0)).is_empty());
    }
    // one that ends is opened again, but not at once for ever
    let effects = d.gone(slot, None);
    assert!(brief(&effects).contains(&format!("open a1 in {FOLDER}")));
    assert!(!brief(&d.gone(slot, None)).contains(&format!("open a1 in {FOLDER}")));
    let at = d.shell.until().expect("it is tried again later");
    d.now = at;
    assert!(brief(&d.on(Event::Tick)).contains(&format!("open a1 in {FOLDER}")));
    // and one that cannot be opened says so and stays closed
    d.gone(slot, Some("No provider"));
    assert_eq!(d.chat(slot).trouble, Some(Trouble::Said("No provider".into())));
    assert!(brief(&d.wait(100.0)).is_empty());
}

#[test]
fn nothing_is_opened_before_it_is_known_that_it_can_answer() {
    let open = format!("open a1 in {FOLDER}");
    for setup in [crate::drive::SETUP, crate::drive::NO_MODEL] {
        let mut d = Drive::new();
        d.on(Event::NoKeeper);
        let effects = d.on(Event::Started);
        d.answer(
            call(&effects, "query chats"),
            Ok(&chats(vec![item("a1", "One", FOLDER, false)])),
        );
        let known = d.answer(
            call(&effects, "query schedules"),
            Ok(&told(&[plan("a1", AGAIN, "look")])),
        );
        assert!(!brief(&known).contains(&open));
        let known = d.answer(call(&effects, "query setup"), Ok(setup));
        assert_eq!(brief(&known).contains(&open), setup == crate::drive::SETUP);
    }
}

#[test]
fn a_program_that_turns_out_to_be_another_chat_is_not_opened_again_and_again() {
    let (mut d, effects) = alone();
    let slot = crate::drive::opened(&effects);
    let opens = |effects: &[Effect]| effects.iter().any(|effect| matches!(effect, Effect::Open { .. }));
    assert!(!opens(&d.says(slot, &crate::drive::session("z9"))));
    assert!(!opens(&d.wait(59.0)));
    assert!(opens(&d.wait(2.0)), "but it is tried again");
}

#[test]
fn a_chat_without_a_schedule_ends_as_before() {
    let (mut d, effects) = alone();
    let slot = crate::drive::opened(&effects);
    d.says(slot, &crate::drive::session("a1"));
    let effects = d.act(of_chat("a1", remove(AGAIN, "look")));
    let effects = d.says(
        slot,
        &reply(&effects, "schedule remove daily 09:00 look", "Nothing is scheduled"),
    );
    d.answer(call(&effects, "query schedules"), Ok(&told(&[])));
    let effects = d.wait(700.0);
    let effects = d.says(slot, &reply(&effects, "terminals", crate::drive::NOTHING));
    assert!(brief(&effects).contains(&"close".into()));
    assert!(brief(&d.gone(slot, None)).iter().all(|what| !what.starts_with("open")));
}

#[test]
fn with_a_keeper_the_app_opens_nothing_for_a_schedule() {
    let plans = [plan("a1", AGAIN, "look")];
    let list = || vec![item("a1", "One", FOLDER, false)];
    let mut d = started(list(), &plans);
    assert!(d.shell.chats().is_empty(), "it may still come");
    d.tied(vec![]);
    assert!(d.shell.chats().is_empty());
    // once it is gone the app does it
    let effects = d.on(Event::Tied(Tied {
        tie: Tie::Alone,
        held: vec![],
    }));
    assert!(brief(&effects).contains(&format!("open a1 in {FOLDER}")));
    // but not what is open somewhere else
    let mut d = started(vec![item("a1", "One", FOLDER, true)], &plans);
    let effects = d.on(Event::NoKeeper);
    assert!(brief(&effects).is_empty() && d.shell.chats().is_empty());
}

// ---- on the screen ----

const TEXT: &str = "ข้อความที่จะส่ง";
const CLOCK: &str = "เวลา";
const COUNT: &str = "ทุก";
const SET: &str = "ตั้งเวลา";

fn ann() -> AgentDetail {
    let settings = AgentSettings::checked(&serde_json::json!({"v": 1, "name": "Ann", "job": "Sums up"})).unwrap();
    AgentDetail {
        item: AgentItem {
            id: ID.into(),
            settings,
            builtin: false,
            edited: false,
            hidden: false,
            waiting: 0,
            broken: None,
        },
        instructions: "Be brief.".into(),
        hash: "h1".into(),
        notes: vec![],
        chats: 0,
        schedules: 0,
        folder: "/home/me/.waja/agents/x1y2z3".into(),
        leads: vec![],
        rooms: 0,
    }
}

fn of_ann(chat: &str, when: &str, text: &str) -> ScheduleItem {
    ScheduleItem {
        agent: Some(ID.into()),
        ..plan(chat, when, text)
    }
}

/// `waja` tells what is sent by itself.
fn tells(w: &mut Window, plans: &[ScheduleItem]) {
    w.act(Action::LoadSchedules);
    let effects = w.did();
    w.answer(call(&effects, "query schedules"), Ok(&told(plans)));
    w.settle();
}

/// A chat has something to send.
pub fn has_one(w: &mut Window) {
    tells(w, &[plan("a1", AGAIN, "look")]);
}

/// The page of Ann, for whom these messages are sent.
fn page(chats: Vec<ChatItem>, plans: &[ScheduleItem]) -> Window {
    let mut w = Window::new(WIDE, chats);
    let list = agents(vec![ann().item]);
    w.agents(Ok(&list));
    w.button("เอเจนต์");
    w.agents(Ok(&list));
    w.did();
    w.button("Ann");
    let effects = w.did();
    let detail = encode_query(&Query::Agent(Box::new(ann())));
    w.answer(call(&effects, &format!("query agent {ID}")), Ok(&detail));
    w.answer(call(&effects, "query schedules"), Ok(&told(plans)));
    w.settle();
    w
}

/// A chat that is open in the window, and the form for it.
fn form_of_a_chat() -> (Window, Slot) {
    let mut w = Window::new(WIDE, vec![]);
    let slot = w.begin("a1");
    w.says(slot, DONE);
    w.settle();
    w.did();
    w.button(words::CHAT_MENU);
    w.press("menuitem", SET);
    (w, slot)
}

fn alerts(w: &mut Window) -> String {
    w.announced().join("\n")
}

#[test]
fn a_schedule_is_set_from_the_page_of_an_agent() {
    let mut w = page(vec![], &[]);
    assert!(w.says_it("งานตามเวลา"));
    w.button("ตั้งงานตามเวลา");
    assert!(w.has("dialog", "ตั้งงานตามเวลา"));
    assert!(w.says_it("ถามก่อนแก้ จนกว่าคุณส่งข้อความในแชทนั้นด้วยโหมดอื่น"), "{:?}", w.texts());
    w.fills(TEXT, "Sum up the sales");
    w.fills(CLOCK, "7:05");
    w.did();
    w.button(SET);
    let effects = w.did();
    let wanted = Call::ScheduleAgent {
        id: ID.into(),
        order: NewSchedule {
            cwd: FOLDER.into(),
            when: "daily 07:05".into(),
            text: "Sum up the sales".into(),
        },
    };
    assert_eq!(calls(&effects), [format!("{wanted:?}")]);
    let made = of_ann("b1", "daily 07:05", "Sum up the sales");
    w.answer(
        crate::window::last_call(&effects),
        Ok(&told(std::slice::from_ref(&made))),
    );
    let effects = w.did();
    assert!(changed(&effects));
    w.answer(call(&effects, "query schedules"), Ok(&told(&[made])));
    w.settle();
    assert!(!w.has("dialog", "ตั้งงานตามเวลา"));
    assert!(w.says_it("ทุกวัน 07:05"), "{:?}", w.texts());
}

#[test]
fn what_a_chat_has_to_send_is_on_the_page_of_its_agent() {
    let mut first = of_ann("a1", "every 30m", "look");
    first.last = Some(LastRound { at: 1, tokens: 12_340 });
    let plans = [first, of_ann("a2", "at 18:30", "say it"), plan("a3", AGAIN, "not hers")];
    let chat = |id: &str| ChatItem {
        agent: Some(ID.into()),
        ..item(id, "One", "/work/shop", false)
    };
    let mut w = page(vec![chat("a1"), chat("a2")], &plans);
    let all = w.texts().join("\n");
    for told in [
        "ทุก 30 นาที",
        "ครั้งเดียว 18:30",
        "27 ธ.ค. 09:00",
        "12,340 โทเคน",
        "look",
        "say it",
    ] {
        assert!(all.contains(told), "{told}: {all}");
    }
    assert!(!all.contains("not hers"));
    // a row leads to its chat
    let row = |w: &Window, begins: &str| {
        let mut names = w
            .all()
            .into_iter()
            .filter(|e| e.role == "button")
            .filter_map(|e| e.accessible_name);
        names.find(|name| name.starts_with(begins)).unwrap()
    };
    let name = row(&w, "ทุก 30 นาที");
    w.button(&name);
    assert_eq!(w.chat().id.as_deref(), Some("a1"));
}

#[test]
fn one_is_taken_away_from_the_page_of_an_agent() {
    let mut w = page(vec![item("a1", "One", FOLDER, false)], &[of_ann("a1", AGAIN, "look")]);
    w.did();
    w.button("เอาออก ทุกวัน 09:00");
    let effects = w.did();
    let wanted = Call::Schedule {
        chat: "a1".into(),
        order: remove(AGAIN, "look"),
    };
    assert_eq!(calls(&effects), [format!("{wanted:?}")]);
    w.answer(
        crate::window::last_call(&effects),
        Err("The chat a1 is open in another session"),
    );
    w.settle();
    assert!(w.says_it("The chat a1 is open in another session"), "{:?}", w.texts());
    assert!(w.says_it("ทุกวัน 09:00"));
    w.button("เอาออก ทุกวัน 09:00");
    let effects = w.did();
    w.answer(crate::window::last_call(&effects), Ok(OK));
    w.settle();
    assert!(!w.says_it("ทุกวัน 09:00") && !w.says_it("The chat a1 is open in another session"));
}

#[test]
fn a_chat_that_is_open_is_changed_in_its_window() {
    let (mut w, slot) = form_of_a_chat();
    assert!(!w.has_button(words::CHOOSE_FOLDER), "it has its folder");
    assert!(w.says_it("ใช้โหมดล่าสุดของแชทนี้: Auto"), "{:?}", w.texts());
    w.fills(TEXT, "look");
    w.press("radio", "ทำซ้ำ");
    w.fills(COUNT, "2");
    w.press("radio", "ชั่วโมง");
    w.did();
    w.button(SET);
    let effects = w.did();
    w.says(slot, &reply(&effects, "schedule every 2h look", "1. every 2h"));
    let effects = w.did();
    let mut made = plan("a1", "every 2h", "look");
    made.on = Some("2026-12-26 11:00".into());
    w.answer(call(&effects, "query schedules"), Ok(&told(&[made])));
    w.settle();
    assert!(!w.has("dialog", "ตั้งเวลา"));
    // the strip above the field tells it, and leads back to it
    w.button("รอบถัดไป 26 ธ.ค. 11:00");
    assert!(w.has("dialog", "ตั้งเวลา") && w.says_it("ทุก 2 ชั่วโมง"));
    w.did();
    w.button("เอาออก ทุก 2 ชั่วโมง");
    let effects = w.did();
    reply(&effects, "schedule remove every 2h look", "");
}

#[test]
fn a_wrong_time_is_told_at_its_field() {
    let (mut w, _) = form_of_a_chat();
    let wrong = |w: &Window, field: &str, why: &str| {
        let e = w.rt.find_by_role("textbox", field).unwrap();
        assert!(w.says_it(why), "{why}: {:?}", w.texts());
        assert!(
            w.focused().contains(e.key.as_deref().unwrap_or("?")),
            "{} for {field}",
            w.focused()
        );
    };
    w.button(SET);
    wrong(&w, TEXT, "พิมพ์ข้อความก่อน");
    w.fills(TEXT, "/clear");
    w.button(SET);
    wrong(&w, TEXT, "ข้อความขึ้นต้นด้วย / ไม่ได้");
    w.fills(TEXT, &"a".repeat(8193));
    w.button(SET);
    wrong(&w, TEXT, "ข้อความยาวเกินไป");
    w.fills(TEXT, "look");
    for clock in ["25:00", "9", "09:60", "09:5", "", "+9:00"] {
        w.fills(CLOCK, clock);
        w.button(SET);
        wrong(&w, CLOCK, "ใส่เวลา 00:00 ถึง 23:59");
    }
    w.press("radio", "ทำซ้ำ");
    for (count, unit) in [
        ("0", "นาที"),
        ("31", "วัน"),
        ("721", "ชั่วโมง"),
        ("43201", "นาที"),
        ("x", "นาที"),
    ] {
        w.fills(COUNT, count);
        w.press("radio", unit);
        w.button(SET);
        wrong(&w, COUNT, "ใส่ได้ตั้งแต่ 1 นาที ถึง 30 วัน");
    }
    assert!(calls(&w.did()).is_empty() && !w.rt.state.shell.is_scheduling());
    w.fills(COUNT, "30");
    w.press("radio", "วัน");
    w.button(SET);
    assert!(w.rt.state.shell.is_scheduling());
}

#[test]
fn a_missed_round_tells_why() {
    let mut plans = vec![];
    for (why, chat) in [("terminal", "a1"), ("late", "a2"), ("No provider", "a3")] {
        let mut plan = of_ann(chat, AGAIN, "look");
        plan.missed = Some(Missed {
            at: 1,
            why: why.into(),
            on: Some("2026-12-26 09:00".into()),
        });
        plans.push(plan);
    }
    let w = page(vec![], &plans);
    let all = w.texts().join("\n");
    for why in ["แชทเปิดอยู่ในเทอร์มินัล", "เลยเวลาเกิน 12 ชั่วโมง", "No provider"]
    {
        assert!(all.contains(&format!("ข้ามรอบ 26 ธ.ค. 09:00: {why}")), "{why}: {all}");
    }
}

#[test]
fn a_failed_save_keeps_the_form() {
    let mut w = page(vec![], &[]);
    w.button("ตั้งงานตามเวลา");
    w.fills(TEXT, "Sum up the sales");
    w.fills(CLOCK, "07:05");
    w.did();
    w.button(SET);
    let effects = w.did();
    w.announced();
    w.answer(crate::window::last_call(&effects), Err("No space left on device"));
    w.settle();
    assert!(w.has("dialog", "ตั้งงานตามเวลา") && w.says_it("No space left on device"));
    assert!(alerts(&mut w).contains("No space left on device"));
    assert!(w.says_it("Sum up the sales") && w.says_it("07:05"), "{:?}", w.texts());
    // what was typed is there also after the form was closed
    w.key(Key::Escape);
    w.settle();
    assert!(!w.has("dialog", "ตั้งงานตามเวลา"));
    w.button("ตั้งงานตามเวลา");
    assert!(w.says_it("Sum up the sales"), "{:?}", w.texts());
}

#[test]
fn without_a_keeper_the_form_says_when_it_is_done() {
    const ONLY: &str = "ทำเฉพาะตอนเปิด Waja";
    let (mut w, _) = form_of_a_chat();
    assert!(!w.says_it(ONLY), "a keeper may come");
    assert!(w.says_it("ใช้โหมดล่าสุดของแชทนี้: Auto"), "{:?}", w.texts());
    w.on(Event::NoKeeper);
    w.settle();
    assert!(w.says_it(ONLY));
    // nobody keeps the mode of the chat then, and the form does not say so
    assert!(w.says_it("ใช้โหมดของ Waja ตอนถึงรอบ ตอนนี้: Auto"), "{:?}", w.texts());
    w.act(Action::SetPermission(PermissionMode::Manual));
    w.settle();
    assert!(!w.says_it("ใช้โหมดล่าสุดของแชทนี้: Auto") && w.says_it("ใช้โหมดของ Waja ตอนถึงรอบ ตอนนี้: Manual"));
}

/// A chat without an agent has no other place for it.
#[test]
fn a_missed_round_is_told_in_its_chat() {
    const WHY: &str = "ข้ามรอบ 26 ธ.ค. 09:00: แชทเปิดอยู่ในเทอร์มินัล";
    for size in [WIDE, (360., 640.)] {
        let mut w = Window::new(size, vec![]);
        let slot = w.begin("a1");
        w.says(slot, DONE);
        let mut plans = vec![plan("a1", AGAIN, "look"), plan("a1", "every 2h", "listen")];
        for plan in &mut plans {
            plan.missed = Some(Missed {
                at: 1,
                why: "terminal".into(),
                on: Some("2026-12-26 09:00".into()),
            });
        }
        tells(&mut w, &plans);
        assert!(w.says_it(WHY), "{:?}", w.texts());
        let of_strip = |e: &rune::ElementInfo| e.accessible_name.as_deref().is_some_and(|name| name.contains(WHY));
        let strip = w.all().into_iter().find(of_strip).expect("a screen reader hears it");
        assert!(strip.rect[0] + strip.rect[2] <= size.0 + 0.5, "{:?}", strip.rect);
        assert!(
            w.all().iter().all(|e| !e.text_cut || e.text.as_deref() != Some(WHY)),
            "it is whole"
        );
        w.rt.click("schedule-strip");
        w.settle();
        let told = w.texts().iter().filter(|text| **text == WHY).count();
        assert_eq!(told, 2, "above the field, and once in the form: it is about the chat");
        plans.iter_mut().for_each(|plan| plan.missed = None);
        w.did();
        tells(&mut w, &plans);
        assert!(!w.says_it(WHY));
    }
}

#[test]
fn a_scheduled_message_has_a_tag() {
    let mut w = Window::new(WIDE, vec![]);
    let slot = w.begin("a1");
    w.says(slot, DONE);
    assert!(!w.says_it("ตามเวลา"));
    w.says(slot, r#"{"turn":{"why":"schedule","text":"look around"}}"#);
    w.settle();
    assert!(w.says_it("look around") && w.says_it("ตามเวลา"));
}

#[test]
fn the_form_is_never_cut() {
    let sizes = [WIDE, (720., 700.), (360., 640.)];
    for (language, (wide, high)) in [Language::Thai, Language::English]
        .into_iter()
        .flat_map(|language| sizes.map(|size| (language, size)))
    {
        let mut w = Window::new((wide, high), vec![]);
        let slot = w.begin("a1");
        w.says(slot, DONE);
        let plans: Vec<ScheduleItem> = (0..20)
            .map(|n| plan("a1", &format!("every {}m", n + 1), &"long ".repeat(50)))
            .collect();
        tells(&mut w, &plans);
        w.act(Action::SetLanguage(language));
        w.settle();
        w.button(match language {
            Language::Thai => "รอบถัดไป 27 ธ.ค. 09:00",
            Language::English => "Next round 27 Dec 09:00",
        });
        w.rt.click("schedule-every");
        w.settle();
        for e in w.all() {
            if (["button", "textbox", "radio"].contains(&e.role) || e.text.is_some()) && e.visible[2] > 0. {
                let [x, _, w, _] = e.rect;
                assert!(
                    x >= 0. && x + w <= wide + 0.5,
                    "{:?} {:?} at {x} + {w} of {wide}",
                    e.accessible_name,
                    e.text
                );
            }
        }
        w.rt.click("schedule-set");
        w.settle();
        assert!(w.says_it(match language {
            Language::Thai => "พิมพ์ข้อความก่อน",
            Language::English => "Enter a message first",
        }));
    }
}

#[test]
fn it_is_set_and_taken_away_with_the_keyboard_alone() {
    fn tabs_to(w: &mut Window, name: &str) {
        let is_there = |w: &Window| {
            let on = w.all().into_iter().find(|e| e.focused);
            on.and_then(|e| e.accessible_name).as_deref() == Some(name)
        };
        for _ in 0..80 {
            if is_there(w) {
                return;
            }
            w.key(Key::Tab);
        }
        panic!("the keyboard does not come to {name}");
    }
    let mut w = page(vec![], &[of_ann("a1", AGAIN, "look")]);
    tabs_to(&mut w, "ตั้งงานตามเวลา");
    w.key(Key::Enter);
    w.settle();
    // it begins in the message
    w.key(Key::Text("Sum up".into()));
    tabs_to(&mut w, "ทุกวัน");
    w.key(Key::Right);
    w.settle();
    tabs_to(&mut w, COUNT);
    tabs_to(&mut w, SET);
    w.did();
    w.key(Key::Enter);
    w.settle();
    let wanted = Call::ScheduleAgent {
        id: ID.into(),
        order: NewSchedule {
            cwd: FOLDER.into(),
            when: "every 30m".into(),
            text: "Sum up".into(),
        },
    };
    assert_eq!(calls(&w.did()), [format!("{wanted:?}")]);

    let mut w = page(vec![], &[of_ann("a1", AGAIN, "look")]);
    tabs_to(&mut w, "เอาออก ทุกวัน 09:00");
    w.key(Key::Enter);
    w.settle();
    let wanted = Call::Schedule {
        chat: "a1".into(),
        order: remove(AGAIN, "look"),
    };
    assert_eq!(calls(&w.did()), [format!("{wanted:?}")]);
}
