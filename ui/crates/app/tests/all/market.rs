//! The marketplace: which apps there are, how one is connected, and what is set for its tools.

use rune::{Key, Mods};
use waja_app::chat::From;
use waja_app::language::Language;
use waja_app::port::{Call, ConnectApp};
use waja_app::shell::{Action, Effect, Event};
use waja_app::words;
use waja_protocol::{
    AgentDetail, AgentItem, AgentSettings, AppDetail, AppItem, AppSet, AppState, AppTool, Asks, Level, Query, SignIn,
    Words, encode_query,
};

use crate::agents::{agents, six};
use crate::drive::{Drive, OK, brief, call};
use crate::window::{WIDE, Window, last_call};

mod agents;
mod skills;

const PAGE: &str = "https://example.com/authorize?state=1";

pub fn app(id: &str, title: &str, group: &str, sign_in: SignIn) -> AppItem {
    AppItem {
        id: id.into(),
        title: title.into(),
        says: "ค้นและแก้".into(),
        english: Some(Words {
            title: title.into(),
            says: "Search and edit".into(),
        }),
        host: format!("mcp.{id}.com"),
        group: group.into(),
        builtin: true,
        sign_in,
        state: AppState::Off,
        why: None,
        asks: None,
        agents: vec![],
    }
}

fn notion() -> AppItem {
    AppItem {
        state: AppState::Ready,
        asks: Some(Asks::Writes),
        agents: vec!["lead".into()],
        ..app("notion", "Notion", "work", SignIn::Browser)
    }
}

fn linear() -> AppItem {
    app("linear", "Linear", "work", SignIn::Browser)
}

fn github() -> AppItem {
    app("github", "GitHub", "code", SignIn::Key)
}

fn own() -> AppItem {
    AppItem {
        english: None,
        says: String::new(),
        group: "yours".into(),
        builtin: false,
        state: AppState::Ready,
        asks: Some(Asks::All),
        ..app("notes", "Notes", "yours", SignIn::None)
    }
}

fn tool(name: &str, title: &str, reads: bool, level: Level) -> AppTool {
    AppTool {
        name: name.into(),
        title: title.into(),
        says: format!("{title} it"),
        reads,
        level,
    }
}

pub fn whole(item: AppItem) -> AppDetail {
    AppDetail {
        item,
        tools: vec![
            tool("search", "Search", true, Level::Allow),
            tool("update", "Update", false, Level::Ask),
            tool("move", "Move", false, Level::Off),
        ],
        other: Level::Ask,
        seen: Some(1_800_000_000),
        help: Some("https://example.com/docs".into()),
    }
}

fn told(detail: &AppDetail) -> String {
    encode_query(&Query::App(Box::new(detail.clone())))
}

fn list(apps: Vec<AppItem>) -> String {
    encode_query(&Query::Apps(apps))
}

/// The page of the marketplace, once `waja` has told of these apps.
fn market(apps: Vec<AppItem>) -> Window {
    let mut w = Window::new(WIDE, vec![]);
    w.agents(Ok(&agents(six())));
    w.did();
    w.button("Marketplace");
    tells(&mut w, apps);
    w
}

/// `waja` answers which apps there are.
fn tells(w: &mut Window, apps: Vec<AppItem>) -> Vec<Effect> {
    let effects = w.did();
    w.answer(call(&effects, "query apps"), Ok(&list(apps)));
    w.settle();
    effects
}

/// The page of an app that is connected, as it is known and as the server told it just now.
fn opens(detail: &AppDetail) -> Window {
    let mut w = market(vec![detail.item.clone(), linear()]);
    w.button(&detail.item.title);
    let effects = w.did();
    let id = &detail.item.id;
    w.answer(call(&effects, &format!("query app {id}")), Ok(&told(detail)));
    w.answer(call(&effects, &format!("refresh app {id}")), Ok(&told(detail)));
    w.settle();
    w.did();
    w
}

/// The number of the connection that begins, and what it is given.
fn connects(effects: &[Effect]) -> (u64, &ConnectApp) {
    let mut found = effects.iter().filter_map(|effect| match effect {
        Effect::ConnectApp { call, order, .. } => Some((*call, order)),
        _ => None,
    });
    let one = found.next();
    assert!(found.next().is_none(), "one at a time: {:?}", brief(effects));
    one.unwrap_or_else(|| panic!("nothing is connected: {:?}", brief(effects)))
}

fn set_of(effects: &[Effect]) -> (u64, AppSet) {
    let found = effects.iter().find_map(|effect| match effect {
        Effect::Call {
            call,
            what: Call::SetApp { set, .. },
            ..
        } => Some((*call, set.clone())),
        _ => None,
    });
    found.unwrap_or_else(|| panic!("nothing is set: {:?}", brief(effects)))
}

/// Whether this level is the one that is chosen for a tool.
fn is(w: &Window, level: &str, tool: &str) -> bool {
    on(w, &format!("{level} · {tool}"))
}

/// Whether a radio or a switch with this name is on, as a screen reader is told.
fn on(w: &Window, name: &str) -> bool {
    let tree = w.rt.accessibility_tree();
    let mut found = tree.nodes.iter().filter(|(_, node)| node.label() == Some(name));
    let on = found.find_map(|(_, node)| Some(format!("{:?}", node.toggled()?) == "True"));
    on.unwrap_or_else(|| panic!("no {name}: {:?}", w.texts()))
}

fn focused(w: &Window) -> String {
    let at = w.all().into_iter().find(|e| e.focused);
    at.and_then(|e| e.accessible_name).unwrap_or_default()
}

fn tabs_to(w: &mut Window, name: &str) {
    for _ in 0..80 {
        if focused(w) == name {
            return;
        }
        w.key(Key::Tab);
    }
    panic!("the keyboard does not come to {name}: {:?}", w.texts());
}

fn enter(w: &mut Window, name: &str) {
    tabs_to(w, name);
    w.key(Key::Enter);
    w.settle();
}

// ---- the list ----

#[test]
fn the_market_takes_the_place_of_the_tools() {
    let mut out = notion();
    (out.id, out.title, out.state) = ("sentry".into(), "Sentry".into(), AppState::SignIn);
    let mut bad = own();
    (bad.state, bad.why, bad.asks) = (AppState::Broken, Some("Its address is odd".into()), None);
    let w = market(vec![notion(), out, linear(), github(), own(), bad]);
    assert!(!w.has_button("เครื่องมือ"));
    assert!(w.has("heading", "Marketplace"));
    assert!(w.says_it("เชื่อมบริการที่เอเจนต์ใช้ทำงาน"));
    let tops = ["เชื่อมแล้ว", "Notion", "งานประจำ", "Linear", "ข้อมูลและโค้ด", "GitHub"].map(|text| w.place(text)[1]);
    assert!(tops.is_sorted(), "{tops:?}");
    for says in [
        "ถามก่อนเขียน",
        "1 ตัวใช้อยู่",
        "เข้าสู่ระบบหมดอายุ",
        "ถามก่อนทุกอย่าง",
        "Its address is odd",
    ] {
        assert!(w.says_it(says), "{says}: {:?}", w.texts());
    }
    assert!(w.has_button("เชื่อมต่อ · Linear") && w.has_button("เชื่อมต่อ · GitHub"));
    assert!(w.has_button("เชื่อมใหม่ · Sentry") && !w.has_button("เชื่อมต่อ · Notion"));
    assert!(!w.says_it("MCP"), "{:?}", w.texts());
}

#[test]
fn the_market_is_also_in_the_menu_of_the_field() {
    let mut w = Window::new(WIDE, vec![]);
    w.button("เพิ่มเครื่องมือ");
    assert!(!w.has("menuitem", "เครื่องมือทั้งหมด"));
    w.press("menuitem", "Marketplace");
    assert!(w.has("heading", "Marketplace"));
}

#[test]
fn what_waja_does_not_tell_can_be_asked_again() {
    let mut w = Window::new(WIDE, vec![]);
    w.button("Marketplace");
    let effects = w.did();
    w.answer(call(&effects, "query apps"), Err("No way"));
    w.settle();
    assert!(w.says_it("No way"));
    w.button(words::AGAIN);
    tells(&mut w, vec![notion()]);
    assert!(w.has_button("Notion") && !w.says_it("No way"));
}

// ---- connecting ----

#[test]
fn an_app_is_connected_in_the_browser_and_shown_with_its_tools() {
    let mut w = market(vec![linear()]);
    w.button("เชื่อมต่อ · Linear");
    let effects = w.did();
    let (call, order) = connects(&effects);
    assert_eq!(order.id.as_deref(), Some("linear"));
    assert!(order.url.is_none() && order.key.is_none());
    assert!(w.says_it("เข้าสู่ระบบในเบราว์เซอร์ แล้วกลับมาที่นี่"));
    assert!(!w.has_button("เปิดเบราว์เซอร์อีกครั้ง"), "nobody knows the page yet");
    let url = PAGE.to_string();
    w.on(Event::Visit { call, url });
    w.settle();
    assert_eq!(brief(&w.did()), [format!("link {PAGE}")]);
    w.button("เปิดเบราว์เซอร์อีกครั้ง");
    assert_eq!(brief(&w.did()), [format!("link {PAGE}")]);

    let mut item = linear();
    (item.state, item.asks) = (AppState::Ready, Some(Asks::Writes));
    w.announced();
    w.answer(call, Ok(&told(&whole(item.clone()))));
    w.settle();
    assert_eq!(brief(&w.did()), ["query apps"]);
    assert!(w.announced().iter().any(|said| said == "เชื่อม Linear แล้ว"));
    assert!(!w.says_it("เข้าสู่ระบบในเบราว์เซอร์"));
    for (level, name) in [("อนุญาต", "Search"), ("ถามก่อน", "Update"), ("ปิด", "Move")]
    {
        assert!(is(&w, level, name), "{level} {name}");
    }
    assert!(is(&w, "ถามก่อน", "เครื่องมือที่เพิ่มมาทีหลัง"));
    let tops = ["อ่าน", "Search", "เขียน", "Update", "เครื่องมือที่เพิ่มมาทีหลัง"].map(|text| w.place(text)[1]);
    assert!(tops.is_sorted(), "{tops:?}");
    assert!(w.says_it("ไม่เปลี่ยนข้อมูลใน Linear"));
    assert!(w.says_it("เครื่องมือที่ Waja ไม่รู้ว่าอ่านอย่างเดียว นับเป็นเขียนเสมอ"));
    assert!(w.says_it("กุญแจเข้าระบบเก็บในเครื่องนี้ โมเดลและเอเจนต์ไม่เห็น"));
    w.button("Marketplace");
    assert!(w.has_button("Linear") && !w.has_button("เชื่อมต่อ · Linear"));
}

#[test]
fn a_connection_can_be_given_up() {
    let mut w = market(vec![linear()]);
    w.button("เชื่อมต่อ · Linear");
    let effects = w.did();
    let (call, _) = connects(&effects);
    w.button("ยกเลิก");
    let stops = w.did();
    assert!(
        matches!(stops.as_slice(), [Effect::StopConnect { call: stopped }] if *stopped == call),
        "{:?}",
        brief(&stops)
    );
    assert!(w.has_button("เชื่อมต่อ") && !w.says_it("เข้าสู่ระบบในเบราว์เซอร์"));
    w.on(Event::Visit { call, url: PAGE.into() });
    w.answer(call, Err("The program was stopped"));
    w.settle();
    assert!(
        w.did().is_empty() && !w.says_it("The program was stopped"),
        "it is over"
    );
}

#[test]
fn a_connection_that_fails_says_why_where_it_was_begun() {
    let mut w = market(vec![linear(), github()]);
    w.button("เชื่อมต่อ · Linear");
    let effects = w.did();
    w.announced();
    w.answer(connects(&effects).0, Err("OAuth callback timed out"));
    w.settle();
    assert!(w.says_it("รอเข้าสู่ระบบนานเกินไป"), "{:?}", w.texts());
    assert!(w.announced().iter().any(|said| said.contains("รอเข้าสู่ระบบนานเกินไป")));
    w.button("เชื่อมต่อ");
    connects(&w.did());
    assert!(!w.says_it("รอเข้าสู่ระบบนานเกินไป"));
}

#[test]
fn connecting_twice_keeps_one() {
    let mut d = Drive::new();
    let order = |id: &str| {
        Action::ConnectApp(ConnectApp {
            id: Some(id.into()),
            ..Default::default()
        })
    };
    let first = d.act(order("notion"));
    assert_eq!(brief(&first), ["connect notion"]);
    assert!(d.act(order("notion")).is_empty(), "the first one goes on");
    assert_eq!(brief(&d.act(order("linear"))), ["connect linear"], "another app may");
    let (call, _) = connects(&first);
    d.answer(call, Err("No way"));
    assert_eq!(brief(&d.act(order("notion"))), ["connect notion"]);
}

#[test]
fn quitting_gives_up_what_is_connected() {
    let mut d = Drive::new();
    let effects = d.act(Action::ConnectApp(ConnectApp {
        id: Some("notion".into()),
        ..Default::default()
    }));
    let (call, _) = connects(&effects);
    let effects = d.act(Action::Quit);
    assert_eq!(brief(&effects), ["give up connecting", "quit"]);
    assert!(d.on(Event::Visit { call, url: PAGE.into() }).is_empty());
}

#[test]
fn a_page_that_is_none_is_not_opened() {
    let mut d = Drive::new();
    let effects = d.act(Action::ConnectApp(ConnectApp {
        id: Some("notion".into()),
        ..Default::default()
    }));
    let (call, _) = connects(&effects);
    let url = "file:///etc/passwd".to_string();
    assert_eq!(brief(&d.on(Event::Visit { call, url })), ["give up connecting"]);
    assert!(d.shell.connecting(Some("notion")).is_none());
}

#[test]
fn a_key_is_typed_and_goes_to_the_app_alone() {
    const KEY: &str = "ghp_1234567890";
    let mut w = market(vec![github()]);
    w.button("เชื่อมต่อ · GitHub");
    assert!(
        w.did()
            .iter()
            .all(|effect| !matches!(effect, Effect::ConnectApp { .. })),
        "a key comes first"
    );
    let typed_in = w.all().into_iter().find(|e| e.focused);
    assert_eq!(typed_in.and_then(|e| e.key).as_deref(), Some("app-key"));
    let tree = w.rt.accessibility_tree();
    assert!(
        tree.nodes
            .iter()
            .any(|(_, node)| node.label() == Some("key ของ GitHub"))
    );
    w.types_anywhere(KEY);
    w.settle();
    assert!(!w.says_it(KEY), "it is not shown");
    w.key(Key::Enter);
    w.settle();
    let effects = w.did();
    let (call, order) = connects(&effects);
    assert_eq!(order.key.as_ref().map(|key| key.reveal()), Some(KEY));
    assert!(!format!("{effects:?}{:?}", w.rt.state).contains(KEY));
    w.answer(call, Err("The app does not take this key"));
    w.settle();
    assert!(w.says_it("แอปไม่รับ key นี้"), "{:?}", w.texts());
    assert_eq!(brief(&w.did()), ["query apps"]);
    w.button("เชื่อมต่อ");
    assert!(brief(&w.did()).is_empty(), "the field is empty by now");
}

#[test]
fn an_own_app_has_a_name_and_an_address() {
    let mut w = market(vec![linear()]);
    w.button("เพิ่มเอง");
    w.did();
    assert!(w.has("heading", "เพิ่มแอปเอง"));
    assert!(w.has("textbox", "ชื่อ") && w.has("textbox", "ที่อยู่ (https)"));
    let below = |w: &Window, field: &str, why: &str| {
        let field = w.rt.find_by_role("textbox", field).unwrap().rect;
        let why = w.place(why)[1];
        why > field[1] && why < field[1] + field[3] + 30.
    };
    w.button("เชื่อมต่อ");
    assert!(below(&w, "ที่อยู่ (https)", "ต้องมีที่อยู่"));
    for odd in [
        "notes.example.com",
        "ftp://notes.example.com",
        "http://notes.example.com",
    ] {
        w.fills("ที่อยู่ (https)", odd);
        w.button("เชื่อมต่อ");
        assert!(below(&w, "ที่อยู่ (https)", "ที่อยู่ต้องขึ้นต้นด้วย https://"), "{odd}");
    }
    w.fills("ชื่อ", &"n".repeat(81));
    w.fills("ที่อยู่ (https)", " https://notes.example.com/mcp ");
    w.button("เชื่อมต่อ");
    assert!(below(&w, "ชื่อ", "ชื่อยาวได้ไม่เกิน 80 ตัวอักษร"));
    assert!(brief(&w.did()).is_empty());
    w.fills("ชื่อ", "Notes");
    w.button("เชื่อมต่อ");
    let effects = w.did();
    let (call, order) = connects(&effects);
    assert_eq!(order.id, None);
    assert_eq!(order.url.as_deref(), Some("https://notes.example.com/mcp"));
    assert_eq!(order.title.as_deref(), Some("Notes"));
    w.answer(call, Err("Service returned HTTP 404"));
    w.settle();
    assert!(below(&w, "ที่อยู่ (https)", "Service returned HTTP 404"));
    assert!(w.says_it("Notes"), "what was typed stays");
    w.button("เชื่อมต่อ");
    let effects = w.did();
    let mut detail = whole(own());
    detail
        .tools
        .iter_mut()
        .for_each(|tool| (tool.reads, tool.level) = (false, Level::Ask));
    w.answer(connects(&effects).0, Ok(&told(&detail)));
    w.settle();
    assert!(
        w.has("heading", "Notes") && is(&w, "ถามก่อน", "Search"),
        "{:?}",
        w.texts()
    );
    assert!(!w.has("heading", "อ่าน"), "nothing is known to only read");
}

// ---- one app ----

#[test]
fn a_page_shows_what_is_known_while_the_server_is_asked() {
    let mut w = market(vec![notion()]);
    w.button("Notion");
    let effects = w.did();
    assert_eq!(
        brief(&effects),
        ["query agents", "query app notion", "refresh app notion"]
    );
    w.answer(call(&effects, "query app notion"), Ok(&told(&whole(notion()))));
    w.settle();
    assert!(w.has("radio", "อนุญาต · Search"));
    let refresh = call(&effects, "refresh app notion");
    let mut newer = whole(notion());
    newer.tools.push(tool("archive", "Archive", false, Level::Ask));
    w.answer(refresh, Ok(&told(&newer)));
    w.settle();
    assert!(w.has("radio", "ถามก่อน · Archive"));
    assert!(brief(&w.did()).is_empty(), "it is asked once");

    // one that is out of reach keeps what is known
    let mut w = market(vec![notion()]);
    w.button("Notion");
    let effects = w.did();
    w.answer(call(&effects, "query app notion"), Ok(&told(&whole(notion()))));
    w.answer(call(&effects, "refresh app notion"), Err("No route to host"));
    w.settle();
    assert!(w.has("radio", "อนุญาต · Search") && w.says_it("No route to host"));
}

#[test]
fn an_app_whose_sign_in_has_run_out_is_connected_again() {
    let mut detail = whole(notion());
    detail.item.state = AppState::SignIn;
    let mut w = opens(&detail);
    assert!(w.says_it("เข้าสู่ระบบหมดอายุ"));
    w.button("เชื่อมใหม่");
    assert_eq!(connects(&w.did()).1.id.as_deref(), Some("notion"));
    assert!(w.has("radio", "อนุญาต · Search"), "its tools stay");
}

/// `ปิด` is a level, a button that closes a window, and one that ends Waja; each has a word of its own in English.
#[test]
fn a_tool_that_is_off_is_not_told_to_quit() {
    let mut w = opens(&whole(notion()));
    w.act(Action::SetLanguage(Language::English));
    assert!(is(&w, "Allow", "Search") && is(&w, "Ask first", "Update") && is(&w, "Off", "Move"));
    assert!(!w.says_it("Quit"), "{:?}", w.texts());
}

#[test]
fn a_level_is_set_and_seen_at_once() {
    let mut w = opens(&whole(notion()));
    w.press("radio", "อนุญาต · Update");
    assert!(is(&w, "อนุญาต", "Update"), "before waja has answered");
    let (one, set) = set_of(&w.did());
    assert_eq!(set.tools, [("update".to_string(), Level::Allow)].into());
    assert_eq!((set.other, set.agents.len()), (None, 0));
    w.press("radio", "ปิด · เครื่องมือที่เพิ่มมาทีหลัง");
    let (two, set) = set_of(&w.did());
    assert_eq!((set.tools.len(), set.other), (0, Some(Level::Off)));
    let mut now = whole(notion());
    now.tools[1].level = Level::Allow;
    w.answer(one, Ok(&told(&now)));
    w.settle();
    assert!(is(&w, "ปิด", "เครื่องมือที่เพิ่มมาทีหลัง"), "the second one is on its way");
    now.other = Level::Off;
    w.answer(two, Ok(&told(&now)));
    w.settle();
    assert!(is(&w, "อนุญาต", "Update") && is(&w, "ปิด", "เครื่องมือที่เพิ่มมาทีหลัง"));
}

#[test]
fn a_level_goes_back_when_it_is_not_saved() {
    let mut w = opens(&whole(notion()));
    w.press("radio", "อนุญาต · Update");
    let (call, _) = set_of(&w.did());
    w.announced();
    w.answer(call, Err("No room on the disk"));
    w.settle();
    assert!(is(&w, "ถามก่อน", "Update"));
    assert!(w.says_it("No room on the disk"));
    assert!(w.announced().iter().any(|said| said.contains("No room on the disk")));
    w.press("radio", "ปิด · Update");
    assert!(!w.says_it("No room on the disk"), "it is tried again");
}

#[test]
fn what_was_set_meanwhile_is_not_undone_by_an_older_answer() {
    let mut w = market(vec![notion()]);
    w.button("Notion");
    let effects = w.did();
    w.answer(call(&effects, "query app notion"), Ok(&told(&whole(notion()))));
    w.settle();
    w.press("radio", "อนุญาต · Update");
    let (set, _) = set_of(&w.did());
    let mut now = whole(notion());
    now.tools[1].level = Level::Allow;
    w.answer(set, Ok(&told(&now)));
    w.did();
    w.answer(call(&effects, "refresh app notion"), Ok(&told(&whole(notion()))));
    w.settle();
    assert!(is(&w, "อนุญาต", "Update"));
    assert_eq!(brief(&w.did()), ["query app notion"], "both are read again");
}

#[test]
fn agents_get_an_app_and_lose_it_on_its_page() {
    let mut w = opens(&whole(notion()));
    assert!(w.says_it("Waja ใช้ได้ทุกแอปที่เชื่อมไว้"));
    assert!(on(&w, "หัวหน้าทีม") && !on(&w, "นักวิจัย"));
    w.press("switch", "นักวิจัย");
    assert!(on(&w, "นักวิจัย"));
    let effects = w.did();
    let (call, set) = set_of(&effects);
    assert_eq!(set.agents, [("researcher".to_string(), true)].into());
    let mut now = whole(notion());
    now.item.agents.push("researcher".into());
    w.answer(call, Ok(&told(&now)));
    w.settle();
    assert!(on(&w, "นักวิจัย"));
    assert_eq!(brief(&w.did()), ["query agents"], "their settings are other ones now");
}

#[test]
fn an_app_goes_only_after_its_agents_were_named() {
    let mut w = opens(&whole(notion()));
    w.button("เลิกเชื่อม");
    assert!(brief(&w.did()).is_empty());
    assert!(
        w.says_it("เลิกเชื่อม Notion ไหม") && w.says_it("เอเจนต์ที่ใช้อยู่: หัวหน้าทีม"),
        "{:?}",
        w.texts()
    );
    w.button(words::CANCEL);
    assert!(brief(&w.did()).is_empty());
    w.button("เลิกเชื่อม");
    w.click("button", "เลิกเชื่อม");
    w.settle();
    let effects = w.did();
    assert_eq!(brief(&effects), ["disconnect app notion"]);
    w.answer(last_call(&effects), Ok(OK));
    w.settle();
    let mut left = notion();
    (left.state, left.asks) = (AppState::Off, None);
    assert_eq!(brief(&tells(&mut w, vec![left, linear()])), ["query apps"]);
    assert!(
        w.has("heading", "Marketplace") && w.has_button("เชื่อมต่อ · Notion"),
        "{:?}",
        w.texts()
    );
}

/// What the user wrote in `config.json` stays there when it is disconnected, and is connected from here again.
#[test]
fn a_server_that_is_switched_off_is_connected_again() {
    let mut w = opens(&whole(own()));
    w.button("เลิกเชื่อม");
    assert!(
        w.says_it("สิ่งที่คุณเขียนเพิ่มไว้ใน config.json จะถูกปิดไว้ ไม่ถูกลบ"),
        "{:?}",
        w.texts()
    );
    w.click("button", "เลิกเชื่อม");
    w.settle();
    let effects = w.did();
    w.answer(last_call(&effects), Ok(OK));
    w.settle();
    let mut left = own();
    (left.state, left.asks) = (AppState::Off, None);
    tells(&mut w, vec![left.clone(), linear()]);
    assert!(w.says_it("ปิดอยู่ใน config.json"));
    w.button("เชื่อมต่อ · Notes");
    let effects = w.did();
    let (call, order) = connects(&effects);
    assert_eq!(order.id.as_deref(), Some("notes"));
    w.answer(call, Err("The program was stopped"));
    w.settle();
    w.did();
    // its page is shown now, and has the same way back, and nothing that is done already
    assert!(w.has_button("เชื่อมต่อ") && !w.has_button("เลิกเชื่อม"), "{:?}", w.texts());
    w.button("เชื่อมต่อ");
    assert_eq!(connects(&w.did()).1.id.as_deref(), Some("notes"));
}

#[test]
fn an_address_that_waja_cannot_sign_in_to_says_what_to_do() {
    const WHY: &str = "This app needs a key, or a sign-in that Waja does not know. Set it in config.json";
    let mut w = market(vec![linear()]);
    w.button("เชื่อมต่อ · Linear");
    let call = connects(&w.did()).0;
    w.answer(call, Err(WHY));
    w.settle();
    let says = "แอปนี้ต้องใช้ key หรือวิธีเข้าสู่ระบบที่ Waja ไม่รู้จัก ตั้งใน config.json ตามคู่มือข้อ 3";
    assert!(w.says_it(says), "{:?}", w.texts());
    w.act(Action::SetLanguage(Language::English));
    w.settle();
    let says = "This app needs a key, or a sign-in that Waja doesn’t know. Set it in config.json as chapter 3 of the guide tells.";
    assert!(w.says_it(says), "{:?}", w.texts());
}

#[test]
fn the_page_leads_to_the_page_of_its_maker() {
    let mut w = opens(&whole(notion()));
    w.press("link", "คู่มือของ Notion");
    assert_eq!(brief(&w.did()), ["link https://example.com/docs"]);
}

// ---- the note, the form and the examples ----

#[test]
fn the_note_about_older_servers_comes_once() {
    const NOTE: &str = "Waja ถามก่อนใช้เครื่องมือของแอปทุกครั้งแล้ว เลือกตัวที่ไม่ต้องถามได้ในหน้าของแอป";
    let keeps = |effects: &[Effect]| {
        let knows = effects.iter().find_map(|effect| match effect {
            Effect::Keep(settings) => Some(settings.knows_apps),
            _ => None,
        });
        knows == Some(true)
    };
    // nobody without an app has to hear of a change
    let mut w = market(vec![linear()]);
    assert!(!w.says_it(NOTE));
    assert!(w.rt.state.shell.settings().knows_apps);
    w.did();

    let mut w = market(vec![own(), linear()]);
    assert!(w.says_it(NOTE), "{:?}", w.texts());
    assert!(!w.rt.state.shell.settings().knows_apps);
    w.button("ปิดข้อความนี้");
    assert!(!w.says_it(NOTE) && keeps(&w.did()));
    w.button("เอเจนต์");
    w.button("Marketplace");
    tells(&mut w, vec![own()]);
    assert!(!w.says_it(NOTE));
}

fn agent_with(apps: serde_json::Value) -> AgentDetail {
    let settings = serde_json::json!({"v": 1, "name": "Ann", "apps": apps});
    AgentDetail {
        item: AgentItem {
            id: "x1y2z3".into(),
            settings: AgentSettings::checked(&settings).unwrap(),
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

/// The form of this agent, when these apps are there.
fn form(detail: &AgentDetail, apps: Vec<AppItem>) -> Window {
    let mut w = Window::new(WIDE, vec![]);
    let mut all = six();
    all.push(detail.item.clone());
    w.agents(Ok(&agents(all)));
    w.did();
    w.rt.update(|s, tx| s.edit_agent("x1y2z3", None, tx));
    w.frame();
    let effects = w.did();
    let agent = encode_query(&Query::Agent(Box::new(detail.clone())));
    w.answer(call(&effects, "query apps"), Ok(&list(apps)));
    w.answer(call(&effects, "query agent x1y2z3"), Ok(&agent));
    w.settle();
    w
}

fn saves(w: &mut Window) -> serde_json::Value {
    w.did();
    w.button(words::SAVE);
    let effects = w.did();
    let apps = effects.iter().find_map(|effect| match effect {
        Effect::Call {
            what: Call::SaveAgent { save, .. },
            ..
        } => Some(save.settings.value()["apps"].clone()),
        _ => None,
    });
    apps.unwrap_or_else(|| panic!("nothing is saved: {:?}", w.texts()))
}

#[test]
fn nothing_offers_a_looser_level_in_the_form_of_an_agent() {
    let detail = agent_with(serde_json::json!({"notion": {"update": "off"}, "gone": {"x": "ask"}}));
    let mut w = form(&detail, vec![notion(), linear(), own()]);
    assert!(w.has("switch", "Notion") && w.has("switch", "Notes") && !w.has("switch", "Linear"));
    w.button("ตั้งให้เข้มกว่า · Notion");
    let effects = w.did();
    assert_eq!(brief(&effects), ["query app notion"], "no server is asked");
    w.answer(last_call(&effects), Ok(&told(&whole(notion()))));
    w.settle();
    let radios: Vec<String> = w
        .all()
        .into_iter()
        .filter(|e| e.role == "radio")
        .filter_map(|e| e.accessible_name)
        .filter(|name| name.contains(" · "))
        .collect();
    assert!(radios.iter().any(|name| name == "ตามแอป · Search"), "{radios:?}");
    let offered = ["ตามแอป", "ถามก่อน", "ปิด"];
    assert!(
        radios
            .iter()
            .all(|name| offered.iter().any(|level| name.starts_with(level))),
        "{radios:?}"
    );
    assert!(
        !radios.iter().any(|name| name.contains("Move")),
        "it is off for everyone already"
    );
    assert!(
        !radios.iter().any(|name| name == "ถามก่อน · Update"),
        "the app itself asks"
    );
    assert!(is(&w, "ปิด", "Update"));
    w.press("radio", "ถามก่อน · Search");
    w.press("radio", "ตามแอป · Update");
    w.press("switch", "Notes");
    assert_eq!(
        saves(&mut w),
        serde_json::json!({"notion": {"search": "ask"}, "gone": {"x": "ask"}, "notes": {}}),
        "one that is not connected stays as it is"
    );
}

#[test]
fn an_app_that_is_taken_away_takes_its_rules_along() {
    let detail = agent_with(serde_json::json!({"notion": {"update": "off"}}));
    let mut w = form(&detail, vec![notion()]);
    w.press("switch", "Notion");
    assert!(!w.has_button("ตั้งให้เข้มกว่า · Notion"));
    assert_eq!(saves(&mut w), serde_json::json!({}));
}

#[test]
fn a_form_without_an_app_leads_to_the_market() {
    let mut w = form(&agent_with(serde_json::json!({})), vec![linear()]);
    assert!(w.says_it("ยังไม่ได้เชื่อมแอป"), "{:?}", w.texts());
    w.button("เปิด Marketplace");
    assert!(w.has("heading", "Marketplace"));
}

#[test]
fn the_eight_examples_are_in_a_new_chat() {
    const EIGHT: [&str; 8] = [
        "ตรวจโค้ด",
        "วางแผนทดสอบ",
        "สำรวจโปรเจกต์",
        "ออกแบบหน้าจอ",
        "สรุปเอกสาร",
        "วิเคราะห์ข้อมูล",
        "แปลภาษา",
        "ร่างอีเมล",
    ];
    for size in [WIDE, (360., 780.)] {
        let mut w = Window::new(size, vec![]);
        assert!(EIGHT.iter().all(|name| w.has_button(name)), "{size:?}: {:?}", w.texts());
        w.button("แปลภาษา");
        assert_eq!(
            w.rt.state.shell.draft(None),
            "ช่วยแปลเป็นภาษาไทยโดยรักษาความหมายเดิม\n",
            "{size:?}"
        );
        assert!(w.did().is_empty(), "nothing is sent");
        w.types_anywhere("hi");
        assert!(
            w.rt.state.shell.draft(None).ends_with("hi"),
            "the keyboard is in the field"
        );
    }
    let mut w = Window::new(WIDE, vec![]);
    w.button("เพิ่มเครื่องมือ");
    assert!(EIGHT.iter().all(|name| w.has("menuitem", name)));
    w.key(Key::Escape);
    let slot = w.begin("a1");
    w.says(slot, crate::drive::DONE);
    w.settle();
    assert!(
        EIGHT.iter().all(|name| !w.has_button(name)),
        "only where nothing was said"
    );
    w.act(Action::NewChat {
        from: From::Window,
        cwd: None,
    });
    w.settle();
    assert!(w.has_button("แปลภาษา"));
}

#[test]
fn all_of_it_works_with_the_keyboard_alone() {
    let mut w = market(vec![linear(), notion()]);
    enter(&mut w, "เชื่อมต่อ · Linear");
    let effects = w.did();
    let (call, _) = connects(&effects);
    assert_eq!(focused(&w), "ยกเลิก", "what can be done now");
    w.key(Key::Enter);
    w.settle();
    assert_eq!(focused(&w), "เชื่อมต่อ");
    assert_eq!(brief(&w.did()), ["give up connecting"]);
    w.key(Key::Enter);
    w.settle();
    let effects = w.did();
    let (again, _) = connects(&effects);
    assert_ne!(call, again);
    let mut item = linear();
    (item.state, item.asks) = (AppState::Ready, Some(Asks::Writes));
    w.answer(again, Ok(&told(&whole(item))));
    w.settle();
    assert_eq!(focused(&w), "กลับ");
    w.did();
    // one stop for each tool, and the arrows choose
    tabs_to(&mut w, "ถามก่อน · Update");
    w.key(Key::Left);
    w.settle();
    assert_eq!(set_of(&w.did()).1.tools, [("update".to_string(), Level::Allow)].into());
    assert_eq!(focused(&w), "อนุญาต · Update");
    w.key(Key::Tab);
    assert_eq!(focused(&w), "ปิด · Move");
    enter(&mut w, "นักวิจัย");
    assert_eq!(set_of(&w.did()).1.agents.len(), 1);
    enter(&mut w, "เลิกเชื่อม");
    assert!(w.says_it("เลิกเชื่อม Linear ไหม"));
    w.key(Key::Escape);
    w.settle();
    w.key(Key::Escape);
    w.settle();
    assert!(w.has("heading", "Marketplace"), "{:?}", w.texts());
    enter(&mut w, "เพิ่มเอง");
    assert_eq!(focused(&w), "ชื่อ");
    w.types_anywhere("Notes");
    w.key(Key::Tab);
    w.types_anywhere("https://notes.example.com/mcp");
    w.did();
    w.key_with(Key::Enter, Mods::default());
    w.settle();
    assert_eq!(connects(&w.did()).1.title.as_deref(), Some("Notes"));
}

#[test]
fn long_names_fit_a_small_window() {
    let mut long = whole(notion());
    long.item.title = "พื้นที่ทำงานของทีมวิเคราะห์ยอดขายรายสาขาและภาคทั้งหมด".into();
    long.tools[1].title = "update-a-page-with-a-name-that-is-longer-than-the-window".into();
    long.tools[1].says = "Changes the page, its title and what stands in it. ".repeat(6);
    for (width, height) in [WIDE, (360., 780.)] {
        let mut w = Window::new((width, height), vec![]);
        w.button("เพิ่มเครื่องมือ");
        w.press("menuitem", "Marketplace");
        tells(&mut w, vec![long.item.clone(), linear(), github()]);
        let fits = |w: &Window| {
            for e in w
                .all()
                .into_iter()
                .filter(|e| ["button", "radio", "switch"].contains(&e.role))
            {
                let [x, _, wide, _] = e.rect;
                assert!(
                    x >= 0. && x + wide <= width + 0.5,
                    "{:?} at {x} + {wide}",
                    e.accessible_name
                );
            }
        };
        fits(&w);
        w.button(&long.item.title);
        let effects = w.did();
        w.answer(call(&effects, "query app notion"), Ok(&told(&long)));
        w.settle();
        fits(&w);
    }
}

#[test]
fn a_host_that_cannot_connect_has_no_button_for_it() {
    let mut w = market(vec![notion(), linear(), github()]);
    w.connects.set(false);
    w.act(Action::LoadApps); // it draws again
    w.settle();
    assert!(w.has_button("Linear"));
    for name in ["เชื่อมต่อ · Linear", "เชื่อมต่อ · GitHub", "เพิ่มเอง"]
    {
        assert!(!w.has_button(name), "{name}");
    }
    w.button("Linear");
    assert!(!w.has_button("เชื่อมต่อ"));
}
