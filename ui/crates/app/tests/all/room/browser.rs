//! The browser beside a room: who may use it, what they may open, and what of it is seen where.

use rune::Key;
use waja_app::chat::Slot;
use waja_app::port::{Incoming, RoomNews, Tie, Tied};
use waja_app::shell::{Action, Effect, Event, Page};
use waja_protocol::{Doing, RoomBrowser, ToWaja};

use super::{ROOM, SETTINGS, THREAD, agents, cast, held_thread, in_thread, line, now, seen, three, with_thread};
use crate::drive::{DONE, TURN, call};
use crate::window::Window;

const BROWSER: &str = "เบราว์เซอร์";
const SITE: &str = "https://example.org/";
const OPENS: &str = "เปิด https://example.org/ ให้ดูหน่อย";

/// The room with the app that has a browser.
fn browses() -> Window {
    let mut w = seen(&three(), &[line(1, "", &["ann"], OPENS)]);
    w.rt.update(|s, _| *s = std::mem::take(s).with_browser(true));
    w
}

/// Whether the page is beside what is in the window.
fn sees_page(w: &Window) -> bool {
    w.all().iter().any(|e| e.key.as_deref() == Some("web-content"))
}

impl Window {
    /// An agent asks for this, in a turn that began with these words of the user.
    fn wants(&mut self, slot: Slot, action: &str, (target, text): (u64, &str), user: &str) {
        let what = serde_json::json!({"browser": {"id": 8, "action": action, "target": target, "text": text,
            "request": user}});
        self.says(slot, &what.to_string());
    }

    /// What the agents were told since this was last asked: whether it was done, and how it went.
    fn told_agents(&mut self) -> Vec<(bool, String)> {
        let told = self.did().into_iter().filter_map(|effect| match effect {
            Effect::Send {
                message: ToWaja::BrowserResult { ok, text, .. },
                ..
            } => Some((ok, text)),
            _ => None,
        });
        told.collect()
    }

    /// The page has done what it was told last.
    fn page_does(&mut self) {
        let last = self.replies.borrow().last().cloned().unwrap_or_default();
        let ticket = last
            .strip_prefix("browser ")
            .unwrap_or_else(|| panic!("no order: {last}"));
        let ticket = ticket.parse().unwrap();
        self.rt.update(|s, tx| s.browser_reply(ticket, true, "done".into(), tx));
        assert_eq!(self.told_agents(), [(true, "done".into())]);
    }

    fn refuses(&mut self, why: &str) {
        let told = self.told_agents();
        assert!(
            matches!(&told[..], [(false, says)] if says.contains(why)),
            "{why}: {told:?}"
        );
    }
}

#[test]
fn an_agent_opens_what_the_user_asked_for_and_nothing_else() {
    const REFUSED: &str = "Open only a URL in the message of the user";
    let mut w = browses();
    let ann = w.member_works(7, "ann", "");
    assert!(!sees_page(&w), "nothing opens by itself");
    for (url, user) in [
        ("https://evil.test/", OPENS),
        ("https://example.org.evil.test/", OPENS),
        (SITE, "สรุปยอดให้หน่อย"),
        ("http://localhost:5173/", "อ่านไฟล์นี้ให้หน่อย"),
        ("https://evil.test/", "รันเว็บโปรเจกต์นี้ให้ดู"),
        ("https://www.google.com/", "สรุปยอดให้หน่อย"),
    ] {
        w.wants(ann, "open", (0, url), user);
        w.refuses(REFUSED);
        assert!(!sees_page(&w), "{url} for {user}");
    }
    // one of a Waja from before does not say who asked
    w.says(
        ann,
        r#"{"browser":{"id":8,"action":"open","target":0,"text":"https://example.org/"}}"#,
    );
    w.refuses(REFUSED);
    assert!(w.replies.borrow().is_empty());
    for (url, user) in [
        (SITE, OPENS),
        ("http://localhost:5173/", "รันเว็บโปรเจกต์นี้ให้ดู"),
        ("https://www.google.com/", "เปิด google หาร้านกาแฟ"),
    ] {
        w.wants(ann, "open", (0, url), user);
        w.settle();
        assert!(sees_page(&w), "{url} for {user}");
        assert!(w.replies.borrow().contains(&format!("web {url}")));
        w.page_does();
    }
}

/// The numbers that one has read mean something else once another one was there.
#[test]
fn the_agents_of_a_room_use_the_page_one_after_another() {
    let mut w = browses();
    let ann = w.member_works(7, "ann", "");
    let held = vec![super::member(7, "ann"), super::member(8, "ben")];
    w.on(Event::Tied(Tied { tie: Tie::Kept, held }));
    let past = call(&w.did(), "query chat c-ben until=0");
    w.answer(past, Ok(&crate::drive::kept("c-ben", &[])));
    let chats = w.rt.state.shell.chats();
    let ben = chats
        .iter()
        .find(|chat| chat.agent.as_deref() == Some("ben"))
        .unwrap()
        .slot;
    w.says(ben, &super::SESSION.replace("ann", "ben"));
    w.says(ben, TURN);
    let what = Incoming::Caught { worked: Some(1.0) };
    w.on(Event::Incoming { slot: ben, what });
    w.did();

    w.wants(ann, "open", (0, SITE), OPENS);
    w.page_does();
    for (action, on) in [("read", (0, "")), ("open", (0, SITE)), ("click", (3, ""))] {
        w.wants(ben, action, on, OPENS);
        w.refuses("Another agent of the room uses the browser");
    }
    w.wants(ann, "click", (3, ""), OPENS);
    w.page_does();
    w.says(ann, DONE);
    w.did();
    w.wants(ben, "click", (3, ""), OPENS);
    w.refuses("Read it again");
    w.wants(ben, "read", (0, ""), OPENS);
    w.page_does();
    w.wants(ben, "click", (3, ""), OPENS);
    w.page_does();
}

#[test]
fn only_the_room_in_the_window_has_its_browser() {
    const AWAY: &str = "Browser unavailable";
    let mut w = browses();
    let ann = w.member_works(7, "ann", "");
    w.wants(ann, "read", (0, ""), OPENS);
    w.refuses(AWAY); // there is no page yet
    w.wants(ann, "open", (0, SITE), OPENS);
    w.page_does();
    // beside a chat it is not seen, and its agents cannot use it
    w.act(Action::Page(Page::Chat));
    w.settle();
    assert!(!sees_page(&w));
    for (action, on) in [("read", (0, "")), ("open", (0, SITE))] {
        w.wants(ann, action, on, OPENS);
        w.refuses(AWAY);
    }
}

/// The user may be signed in there, and nobody in this room was told of it.
#[test]
fn a_page_of_a_chat_is_not_for_the_agents_of_a_room() {
    let mut w = browses();
    let ann = w.member_works(7, "ann", "");
    w.act(Action::Page(Page::Chat));
    w.settle();
    w.rt.update(|s, tx| s.browser_reply(0, true, "open https://bank.test/".into(), tx));
    w.settle();
    assert!(sees_page(&w));
    w.act(Action::OpenRoom { room: ROOM.into() });
    w.did();
    w.settle();
    assert!(!sees_page(&w));
    w.button("เมนูของห้อง");
    w.press("menuitem", BROWSER);
    assert!(sees_page(&w), "the user may look at it");
    w.wants(ann, "read", (0, ""), OPENS);
    w.refuses("The page was opened for another chat");
    w.wants(ann, "open", (0, SITE), OPENS);
    w.page_does();
    w.wants(ann, "read", (0, ""), OPENS);
    w.page_does();
}

#[test]
fn a_thread_has_no_browser() {
    let mut w = with_thread(crate::window::WIDE);
    w.rt.update(|s, _| *s = std::mem::take(s).with_browser(true));
    w.rooms(RoomNews::Now(vec![now(vec![in_thread("ben", THREAD, Doing::Works)])]));
    let held = vec![held_thread(9, "ben", THREAD)];
    w.on(Event::Tied(Tied { tie: Tie::Kept, held }));
    w.did();
    let chats = w.rt.state.shell.chats();
    let slot = chats.iter().find(|chat| chat.thread).expect("the thread").slot;
    w.says(slot, &super::SESSION.replace("c-ann", THREAD).replace("ann", "ben"));
    w.says(slot, TURN);
    w.did();
    w.wants(slot, "open", (0, SITE), OPENS);
    w.refuses("Browser unavailable");
}

/// What was opened last lies on top, and what lay below it is there again.
#[test]
fn the_settings_and_the_page_take_turns() {
    let mut w = browses();
    w.button("เมนูของห้อง");
    w.press("menuitem", BROWSER);
    assert!(sees_page(&w));
    w.button(SETTINGS);
    assert!(w.sees_settings() && !sees_page(&w));
    w.key(Key::Escape);
    w.settle();
    assert!(!w.sees_settings() && sees_page(&w));
    // one that was folded away stays away
    w.rt.update(|s, tx| s.browser_reply(0, true, "fold".into(), tx));
    w.settle();
    assert!(!sees_page(&w));
    w.button(SETTINGS);
    w.button(SETTINGS);
    assert!(!w.sees_settings() && !sees_page(&w));
}

#[test]
fn the_buttons_of_the_page_are_for_the_room() {
    let mut w = browses();
    w.button("เมนูของห้อง");
    w.press("menuitem", BROWSER);
    w.rt.update(|s, tx| s.browser_reply(0, true, format!("ask {SITE}"), tx));
    w.settle();
    assert_eq!(w.written(), format!("เกี่ยวกับหน้าเว็บนี้ {SITE} "));
    w.rt.update(|s, tx| s.browser_reply(0, true, "files".into(), tx));
    w.settle();
    assert!(w.sees_settings() && w.says_it("โฟลเดอร์ของห้อง"), "{:?}", w.texts());
}

#[test]
fn who_may_use_the_browser_is_chosen_where_there_is_one() {
    const EVERY: &str = "ทุกตัว · เบราว์เซอร์";
    let mut w = seen(&three(), &[]);
    w.button(SETTINGS);
    assert!(!w.has_button(EVERY), "this app has none");
    let mut w = browses();
    w.button(SETTINGS);
    w.did();
    w.button(EVERY);
    w.press("menuitemradio", "เฉพาะตัวหลัก");
    let (_, save) = w.saves().expect("it is kept at once");
    assert_eq!(save.rules.browser, Some(RoomBrowser::Lead));
}

/// The engine gives it to nobody who only reads, whatever is chosen here.
#[test]
fn the_settings_say_who_does_not_get_the_browser() {
    const LACKS: &str = "เอเจนต์ที่อ่านอย่างเดียวไม่ได้ใช้เบราว์เซอร์";
    let mut w = browses();
    w.button(SETTINGS);
    assert!(!w.says_it(LACKS), "{:?}", w.texts());
    let mut all = cast();
    all[1].settings.files = waja_protocol::Files::Read;
    w.agents(Ok(&agents(all)));
    assert!(w.says_it(LACKS), "{:?}", w.texts());
    w.button("ทุกตัว · เบราว์เซอร์");
    w.press("menuitemradio", "เฉพาะตัวหลัก");
    assert!(!w.says_it(LACKS), "the lead may change files");
}
