//! Rooms: what the app knows of them, what it sends for them, and how they are shown.

use waja_app::chat::Slot;
use waja_app::port::{Incoming, RoomNews, RoomsIn, Tie, Tied};
use waja_app::shell::{Action, Effect, Event, Page, Stands, ThreadFrom};
use waja_app::views::window::{Talk, TeamView};
use waja_app::words;
use waja_protocol::keeper::{Held, NewThread, ToKeeper};
use waja_protocol::{
    AgentItem, AgentNow, AgentSettings, Allow, BoardLine, ChatItem, Doing, Item, LineEnd, LineKind, NoReply,
    PermissionMode, Query, RoomChange, RoomDetail, RoomItem, RoomNow, RoomSave, ThreadItem, ThreadState, encode_query,
};

use rune::Key;
use rune::a11y::Role;

use crate::agents::{agent, agents};
use crate::drive::{DONE, Drive, FOLDER, OK, SETUP, TURN, brief, call, chats, held, item, transcript};
use crate::window::{WIDE, Window, near, sidebar_drag, stands};

mod browser;
mod memory;

const ROOM: &str = "r1";
const ASK: &str = r#"{"step":{"id":1,"state":"running","tool":"terminal","text":"rm a"}}
    {"ask":{"id":4,"step":1,"tool":"terminal","args":{"command":"rm a"},"cwd":"/home/me/Waja","reason":"change"}}"#;

/// The chat of the first agent.
const SESSION: &str = r#"{"session":{"id":"c-ann","protocol":2,"features":["approve","queue"],"agent":"ann"}}"#;

// ---- what `waja` and the keeper tell ----

fn named(id: &str, name: &str) -> AgentItem {
    let settings = serde_json::json!({"v": 1, "name": name});
    AgentItem {
        settings: AgentSettings::checked(&settings).unwrap(),
        ..agent(id)
    }
}

/// Three agents. What comes with Waja is called as the user speaks.
fn cast() -> Vec<AgentItem> {
    vec![named("ann", "แอน"), named("ben", "เบน"), named("t1", "นักแปล")]
}

pub fn room(id: &str, agents: &[&str]) -> RoomItem {
    RoomItem {
        id: id.into(),
        name: format!("ห้อง {id}"),
        folder: FOLDER.into(),
        agents: agents.iter().map(|id| id.to_string()).collect(),
        lead: agents.first().map(|id| id.to_string()),
        updated: 1_800_000_000,
        ..RoomItem::default()
    }
}

fn rooms(all: &[RoomItem]) -> String {
    encode_query(&Query::Rooms(all.to_vec()))
}

fn detail(item: &RoomItem, lines: &[BoardLine], earlier: bool) -> RoomDetail {
    RoomDetail {
        item: item.clone(),
        notes: vec![],
        routines: vec![],
        lines: lines.to_vec(),
        earlier,
    }
}

fn told(item: &RoomItem, lines: &[BoardLine], earlier: bool) -> String {
    encode_query(&Query::Room(Box::new(detail(item, lines, earlier))))
}

/// Something that `from` says to `to`; nobody is the user.
fn line(seq: u64, from: &str, to: &[&str], text: &str) -> BoardLine {
    BoardLine {
        seq,
        at: 1_800_000_000 + seq as i64,
        from: (!from.is_empty()).then(|| from.into()),
        to: to.iter().map(|id| id.to_string()).collect(),
        kind: if from.is_empty() {
            LineKind::Message
        } else {
            LineKind::Reply
        },
        text: text.into(),
        about: None,
        thread: None,
        title: None,
        end: None,
        routine: false,
        on: Some(format!("2027-01-15 09:{seq:02}")),
    }
}

fn works(agent: &str) -> AgentNow {
    AgentNow {
        agent: agent.into(),
        chat: Some(format!("c-{agent}")),
        thread: false,
        doing: Doing::Works,
        behind: None,
        holds_up: 0,
    }
}

fn now(agents: Vec<AgentNow>) -> RoomNow {
    RoomNow {
        room: ROOM.into(),
        turns: 1,
        rests: false,
        agents,
        silent: vec![],
        compacts: None,
    }
}

/// The chat of an agent in the room.
fn member(key: u64, agent: &str) -> Held {
    Held {
        agent: Some(agent.into()),
        room: Some(ROOM.into()),
        ..held(key, &format!("c-{agent}"), Some(0))
    }
}

// ---- the shell ----

impl Drive {
    fn news(&mut self, news: RoomNews) -> Vec<Effect> {
        self.on(Event::Rooms(news))
    }

    /// The board of the room, as the seqs of its lines.
    fn board(&self) -> Vec<u64> {
        let room = self.shell.room(ROOM).expect("the room is there");
        room.lines.iter().map(|line| line.seq).collect()
    }

    fn types_in_room(&mut self, text: &str) {
        let effects = self.act(Action::TypeInRoom {
            room: ROOM.into(),
            text: text.into(),
        });
        assert!(effects.is_empty(), "{effects:?}");
    }

    fn says_in_room(&mut self, text: &str) -> Vec<Effect> {
        self.types_in_room(text);
        self.act(Action::SayInRoom { room: ROOM.into() })
    }

    fn draft(&self) -> &str {
        self.shell.room(ROOM).unwrap().draft
    }

    fn to(&self) -> Vec<String> {
        self.shell.room(ROOM).unwrap().to
    }

    fn note(&self) -> Option<&str> {
        self.shell.room(ROOM).unwrap().note
    }
}

/// The app has begun, the keeper runs the rooms, and this one is open with these lines.
fn opened(item: RoomItem, lines: &[BoardLine]) -> Drive {
    let mut d = Drive::new();
    let effects = d.on(Event::Started);
    d.answer(call(&effects, "query setup"), Ok(SETUP));
    d.answer(call(&effects, "query chats"), Ok(&chats(vec![])));
    d.answer(call(&effects, "query agents"), Ok(&agents(cast())));
    d.tied(vec![]);
    let effects = d.news(RoomNews::In(RoomsIn::Keeper));
    d.answer(call(&effects, "query rooms"), Ok(&rooms(std::slice::from_ref(&item))));
    let effects = d.act(Action::OpenRoom { room: item.id.clone() });
    let detail = told(&item, lines, false);
    d.answer(call(&effects, &format!("query room {}", item.id)), Ok(&detail));
    assert_eq!(d.shell.open_room(), Some(item.id.as_str()));
    d
}

fn two() -> Drive {
    opened(room(ROOM, &["ann", "ben"]), &[])
}

fn orders(effects: &[Effect]) -> Vec<&ToKeeper> {
    let orders = effects.iter().filter_map(|effect| match effect {
        Effect::Room(order) => Some(order),
        _ => None,
    });
    orders.collect()
}

#[test]
fn who_will_answer_is_shown_before_it_is_sent() {
    let mut d = opened(room(ROOM, &["ann", "ben", "t1"]), &[]);
    assert_eq!(d.to(), ["ann"], "who answers when nobody is called");
    d.types_in_room("ดูให้หน่อย");
    assert_eq!(d.to(), ["ann"]);
    d.types_in_room("ถาม @เบน และ @นักแปล ที");
    assert_eq!(d.to(), ["ben", "t1"]);
    let effects = d.act(Action::SayInRoom { room: ROOM.into() });
    let [ToKeeper::RoomSay { room, text, to, rights }] = orders(&effects)[..] else {
        panic!("{:?}", brief(&effects))
    };
    assert_eq!((room.as_str(), text.as_str()), (ROOM, "ถาม @เบน และ @นักแปล ที"));
    assert_eq!(to, &["ben", "t1"]);
    assert_eq!(rights, &d.shell.settings().rights());
    // in English the ones that come with Waja have other names, and both do
    d.act(Action::SetLanguage(waja_app::language::Language::English));
    for name in ["Translator", "นักแปล", "t1"] {
        d.types_in_room(&format!("ask @{name} now"));
        assert_eq!(d.to(), ["t1"], "{name}");
    }
}

/// What the user chooses at the field counts from the next message on.
#[test]
fn a_message_has_the_rights_of_now() {
    let mut d = two();
    d.act(Action::SetPermission(PermissionMode::Auto));
    let effects = d.says_in_room("ทำเลย");
    let [ToKeeper::RoomSay { rights, .. }] = orders(&effects)[..] else {
        panic!()
    };
    assert_eq!(rights.permissions.mode, PermissionMode::Auto);
}

#[test]
fn a_line_comes_once_from_the_past_and_the_present() {
    let mut d = two();
    let news = |line| RoomNews::Line {
        room: ROOM.into(),
        line,
    };
    d.news(news(line(1, "", &["ann"], "หนึ่ง")));
    d.news(news(line(2, "ann", &[], "สอง")));
    d.news(news(line(2, "ann", &[], "สอง")));
    assert_eq!(d.board(), [1, 2]);
    // one is missing, so the board is read again, and what came meanwhile stays
    let effects = d.news(news(line(4, "ann", &[], "สี่")));
    let asked = call(&effects, "query room r1");
    d.news(news(line(5, "ann", &[], "ห้า")));
    let all: Vec<BoardLine> = (1..=4).map(|seq| line(seq, "ann", &[], "x")).collect();
    d.answer(asked, Ok(&told(&room(ROOM, &["ann", "ben"]), &all, false)));
    assert_eq!(d.board(), [1, 2, 3, 4, 5]);
    // one that nobody has open is only counted
    let effects = d.news(RoomNews::Line {
        room: "r2".into(),
        line: line(9, "ann", &[], "x"),
    });
    assert_eq!(brief(&effects), ["query rooms"], "it is a new one");
}

#[test]
fn the_room_with_the_newest_line_is_the_first_of_the_list() {
    let mut d = Drive::new();
    let effects = d.on(Event::Started);
    d.answer(call(&effects, "query setup"), Ok(SETUP));
    d.answer(call(&effects, "query chats"), Ok(&chats(vec![])));
    let effects = d.news(RoomNews::In(RoomsIn::Keeper));
    let all = ["r1", "r2", "r3"].map(|id| room(id, &["ann"]));
    d.answer(call(&effects, "query rooms"), Ok(&rooms(&all)));
    let order = |d: &Drive| -> Vec<String> { d.shell.rooms().iter().map(|item| item.id.clone()).collect() };
    let says = |d: &mut Drive, id: &str, seq| {
        d.news(RoomNews::Line {
            room: id.into(),
            line: line(seq, "ann", &[], "x"),
        })
    };
    assert_eq!(order(&d), ["r1", "r2", "r3"]);
    says(&mut d, "r3", 5);
    assert_eq!(order(&d), ["r3", "r1", "r2"], "the others stay as they were");
    says(&mut d, "r2", 6);
    assert_eq!(order(&d), ["r2", "r3", "r1"]);
    // an answer from before the last lines does not bring the old order back
    let effects = d.news(RoomNews::In(RoomsIn::Keeper));
    d.answer(call(&effects, "query rooms"), Ok(&rooms(&all)));
    assert_eq!(order(&d), ["r2", "r3", "r1"]);
}

#[test]
fn earlier_lines_are_read_when_they_are_wanted() {
    let item = room(ROOM, &["ann"]);
    let mut d = opened(item.clone(), &[line(8, "ann", &[], "x"), line(9, "ann", &[], "x")]);
    assert!(!d.shell.room(ROOM).unwrap().earlier);
    let effects = d.act(Action::OpenRoom { room: ROOM.into() });
    d.answer(
        call(&effects, "query room r1"),
        Ok(&told(&item, &[line(8, "ann", &[], "x")], true)),
    );
    assert!(d.shell.room(ROOM).unwrap().earlier);
    let effects = d.act(Action::EarlierLines { room: ROOM.into() });
    assert_eq!(brief(&effects), ["query room r1 before=8"]);
    assert!(d.act(Action::EarlierLines { room: ROOM.into() }).is_empty(), "once");
    let before = [line(6, "ann", &[], "x"), line(7, "ann", &[], "x")];
    d.answer(
        call(&effects, "query room r1 before=8"),
        Ok(&told(&item, &before, false)),
    );
    assert_eq!(d.board(), [6, 7, 8, 9]);
    assert!(!d.shell.room(ROOM).unwrap().earlier);
}

#[test]
fn a_message_that_is_refused_stays_in_the_field() {
    let mut d = two();
    let effects = d.says_in_room("ลองดู");
    assert_eq!(brief(&effects), ["say in r1 to ann: ลองดู"]);
    assert!(d.shell.room(ROOM).unwrap().sends);
    assert_eq!(d.draft(), "ลองดู", "until it stands on the board");
    assert!(d.act(Action::SayInRoom { room: ROOM.into() }).is_empty(), "once");
    d.news(RoomNews::Refused {
        room: Some(ROOM.into()),
        text: "The disk is full".into(),
    });
    assert_eq!((d.draft(), d.note()), ("ลองดู", Some("The disk is full")));
    // and once more
    let effects = d.act(Action::SayInRoom { room: ROOM.into() });
    assert_eq!((orders(&effects).len(), d.note()), (1, None));
    d.news(RoomNews::Line {
        room: ROOM.into(),
        line: line(1, "", &["ann"], "ลองดู"),
    });
    assert_eq!((d.draft(), d.shell.room(ROOM).unwrap().sends), ("", false));
}

/// Whoever has it may be gone before it stands on the board.
#[test]
fn a_message_that_was_on_its_way_is_found_on_the_board_or_stays() {
    for arrived in [true, false] {
        let mut d = two();
        d.says_in_room("ลองดู");
        d.news(RoomNews::Now(vec![]));
        let effects = d.news(RoomNews::In(RoomsIn::Keeper));
        assert_eq!(brief(&effects), ["query rooms", "query room r1"]);
        let lines = arrived.then(|| line(1, "", &["ann"], "ลองดู"));
        let detail = told(&room(ROOM, &["ann", "ben"]), lines.as_slice(), false);
        d.answer(call(&effects, "query room r1"), Ok(&detail));
        assert!(!d.shell.room(ROOM).unwrap().sends);
        assert_eq!(d.draft(), if arrived { "" } else { "ลองดู" });
    }
}

#[test]
fn nothing_is_sent_to_a_keeper_that_knows_no_rooms() {
    let mut d = two();
    d.news(RoomNews::In(RoomsIn::Nowhere(words::ROOMS_AFTER_OLDER.into())));
    let effects = d.says_in_room("ลองดู");
    assert!(orders(&effects).is_empty(), "{effects:?}");
    assert_eq!((d.draft(), d.note()), ("ลองดู", Some(words::ROOMS_AFTER_OLDER)));
    assert_eq!(d.shell.rooms_in(), &RoomsIn::Nowhere(words::ROOMS_AFTER_OLDER.into()));
    // nobody runs it, so nobody has to close it
    assert_eq!(
        brief(&d.act(Action::DeleteRoom { room: ROOM.into() })),
        ["delete room r1"]
    );
}

#[test]
fn the_chats_of_a_room_are_not_in_the_list() {
    let mut d = two();
    let effects = d.tied(vec![member(7, "ann")]);
    assert_eq!(brief(&effects), ["query chat c-ann until=0"]);
    let effects = d.answer(
        call(&effects, "query chat c-ann until=0"),
        Ok(&crate::drive::kept("c-ann", &[])),
    );
    assert_eq!(brief(&effects), ["attach 7 at 0"]);
    let slot = d.shell.chats()[0].slot;
    d.says(slot, SESSION);
    d.says(slot, TURN);
    d.caught(slot, Some(1.0));
    d.says(slot, ASK);
    assert!(d.shell.unlisted().is_empty());
    assert_eq!(d.shell.chats()[0].asks.len(), 1, "what it asks is here");
    assert_eq!(d.shell.chats()[0].title, "ห้อง r1 · แอน");
    // it is no chat of its own: it leads to its room
    d.act(Action::NewChat {
        from: waja_app::chat::From::Window,
        cwd: None,
    });
    assert_eq!(d.shell.open_room(), None);
    d.act(Action::Show { slot });
    assert_eq!(d.shell.open_room(), Some(ROOM));
    let effects = d.gone(slot, None);
    assert!(
        d.shell.chats().iter().all(|chat| chat.room.is_none()),
        "nothing is left"
    );
    assert!(
        !brief(&effects).iter().any(|what| what.starts_with("query chat")),
        "{effects:?}"
    );
}

#[test]
fn the_list_of_chats_is_not_asked_for_again_and_again() {
    let mut d = two();
    let mut all = vec![member(7, "ann"), member(8, "ben")];
    for _ in 0..3 {
        let effects = d.tied(all.clone());
        assert!(
            !brief(&effects).contains(&"query chats".to_string()),
            "{:?}",
            brief(&effects)
        );
    }
    // one that the user has is still looked for
    all.push(held(9, "a1", None));
    assert!(brief(&d.tied(all)).contains(&"query chats".to_string()));
}

#[test]
fn a_room_at_rest_can_go_on() {
    let mut item = room(ROOM, &["ann", "ben"]);
    item.rests = true;
    let mut d = opened(item, &[line(1, "", &["ann"], "ทำ")]);
    assert!(d.shell.room(ROOM).unwrap().rests());
    let effects = d.act(Action::GoOnRoom { room: ROOM.into() });
    let rights = d.shell.settings().rights();
    let wanted = ToKeeper::RoomGoOn {
        room: ROOM.into(),
        rights,
    };
    assert_eq!(orders(&effects), [&wanted]);
    d.news(RoomNews::Now(vec![now(vec![works("ann")])]));
    assert!(!d.shell.room(ROOM).unwrap().rests());
    assert_eq!(brief(&d.act(Action::StopRoom { room: ROOM.into() })), ["stop room r1"]);
    d.news(RoomNews::Now(vec![RoomNow {
        rests: true,
        ..now(vec![])
    }]));
    assert!(d.shell.room(ROOM).unwrap().rests());
    d.news(RoomNews::Now(vec![]));
    assert!(!d.shell.room(ROOM).unwrap().rests(), "everybody has answered");
}

/// Its rooms were closed for that, and nothing comes at its time in one that is.
#[test]
fn whoever_runs_the_rooms_hears_of_an_agent_that_was_not_deleted() {
    let mut d = opened(three(), &[]);
    let what = waja_app::port::AgentOrder::Delete;
    let id = "ben".to_string();
    d.act(Action::OrderAgent { id, what });
    let effects = d.news(RoomNews::Closed { room: ROOM.into() });
    let effects = d.answer(call(&effects, "agent Delete ben"), Err("The disk is full"));
    assert!(
        brief(&effects).iter().any(|what| what == "rooms changed"),
        "{:?}",
        brief(&effects)
    );
}

#[test]
fn a_room_is_closed_before_it_is_deleted() {
    let mut d = two();
    let delete = || Action::DeleteRoom { room: ROOM.into() };
    assert_eq!(brief(&d.act(delete())), ["close room r1"]);
    assert!(d.act(delete()).is_empty(), "once");
    assert!(
        orders(&d.says_in_room("อีกอย่าง")).is_empty(),
        "it takes nothing any more"
    );
    let effects = d.news(RoomNews::Closed { room: ROOM.into() });
    assert_eq!(brief(&effects), ["delete room r1"]);
    let effects = d.answer(call(&effects, "delete room r1"), Ok(OK));
    assert_eq!(brief(&effects), ["query rooms", "rooms changed"]);
    assert!(d.shell.room(ROOM).is_none());
    assert_eq!(d.shell.open_room(), None);
}

// ---- a new beginning ----

fn renew() -> Action {
    Action::RenewRoom { room: ROOM.into() }
}

fn compact() -> Action {
    Action::CompactRoom { room: ROOM.into() }
}

fn clear() -> Action {
    Action::ClearRoom { room: ROOM.into() }
}

fn talked_over() -> [BoardLine; 2] {
    [line(1, "", &["ann"], "หนึ่ง"), line(2, "ann", &[], "สอง")]
}

/// `item` once all that it has is over.
fn over(item: &RoomItem) -> RoomItem {
    RoomItem {
        since: item.last,
        rests: false,
        ..item.clone()
    }
}

impl Drive {
    /// It is told that something else took the place of what was said, and reads that.
    fn turned(&mut self, item: &RoomItem, lines: &[BoardLine]) {
        let effects = self.news(RoomNews::Changed { room: ROOM.into() });
        self.answer(call(&effects, "query room r1"), Ok(&told(item, lines, false)));
    }
}

#[test]
fn a_new_conversation_begins_once_and_the_lines_stay() {
    let mut item = room(ROOM, &["ann", "ben"]);
    (item.last, item.rests) = (2, true);
    let mut d = opened(item.clone(), &talked_over());
    assert_eq!(brief(&d.act(renew())), ["new conversation in r1"]);
    assert!(d.shell.room(ROOM).unwrap().turns);
    assert!(d.act(renew()).is_empty() && d.act(clear()).is_empty(), "one at a time");
    d.turned(&over(&item), &talked_over());
    let room = d.shell.room(ROOM).unwrap();
    assert_eq!((room.item.since, room.turns, room.rests()), (2, false, false));
    assert_eq!(d.board(), [1, 2]);
}

#[test]
fn what_was_deleted_is_not_seen_any_more_and_what_came_since_is() {
    let mut item = room(ROOM, &["ann", "ben"]);
    item.last = 2;
    item.threads = vec![thread(THREAD, "เทียบยอด", "ben", 1)];
    let mut d = opened(item.clone(), &talked_over());
    let effects = d.act(Action::OpenThread { thread: THREAD.into() });
    d.answer(call(&effects, "query chat t-1"), Ok(&past(THREAD, &[])));
    assert!(d.shell.open_thread().is_some());
    assert_eq!(brief(&d.act(clear())), ["delete what was said in r1"]);
    // a list that was read before that
    let list = d.act(Action::LoadRooms);
    let effects = d.news(RoomNews::Changed { room: ROOM.into() });
    call(&effects, "query rooms");
    d.news(RoomNews::Line {
        room: ROOM.into(),
        line: line(3, "", &["ann"], "ใหม่"),
    });
    let empty = RoomItem {
        threads: vec![],
        ..over(&item)
    };
    d.answer(call(&effects, "query room r1"), Ok(&told(&empty, &[], false)));
    d.answer(call(&list, "query rooms"), Ok(&rooms(&[item])));
    assert_eq!(d.board(), [3]);
    let room = d.shell.room(ROOM).unwrap();
    assert!(room.item.threads.is_empty() && !room.earlier && !room.turns);
    assert_eq!((room.item.since, room.item.last), (2, 3));
    assert!(d.shell.open_thread().is_none());
}

/// An answer that was on its way when it was deleted still has the lines.
#[test]
fn an_older_answer_brings_nothing_back() {
    let mut item = room(ROOM, &["ann", "ben"]);
    item.last = 2;
    let mut d = opened(item.clone(), &talked_over());
    d.act(clear());
    let old = d.news(RoomNews::Changed { room: ROOM.into() });
    let new = d.news(RoomNews::Changed { room: ROOM.into() });
    d.answer(call(&new, "query room r1"), Ok(&told(&over(&item), &[], false)));
    d.answer(call(&old, "query room r1"), Ok(&told(&item, &talked_over(), false)));
    assert!(d.board().is_empty());
    // and what cannot be read is not shown as if it were there
    let mut d = opened(item.clone(), &talked_over());
    let effects = d.news(RoomNews::Changed { room: ROOM.into() });
    d.news(RoomNews::Line {
        room: ROOM.into(),
        line: line(3, "", &["ann"], "ใหม่"),
    });
    d.answer(call(&effects, "query room r1"), Err("no"));
    assert_eq!(d.board(), [3]);
    assert!(d.note().is_some());
}

/// Whoever has deleted it was gone before it could say so.
#[test]
fn what_was_deleted_unheard_goes_with_the_next_look() {
    let mut item = room(ROOM, &["ann", "ben"]);
    item.last = 2;
    item.threads = vec![thread(THREAD, "เทียบยอด", "ben", 1)];
    let mut d = opened(item.clone(), &talked_over());
    let effects = d.act(Action::OpenThread { thread: THREAD.into() });
    d.answer(call(&effects, "query chat t-1"), Ok(&past(THREAD, &[])));
    d.act(clear());
    let effects = d.news(RoomNews::In(RoomsIn::Keeper));
    let empty = RoomItem {
        threads: vec![],
        ..over(&item)
    };
    d.answer(call(&effects, "query room r1"), Ok(&told(&empty, &[], false)));
    assert!(d.board().is_empty() && d.shell.open_thread().is_none());
    // the same when somebody has said something since
    let mut d = opened(item, &talked_over());
    let effects = d.news(RoomNews::In(RoomsIn::Keeper));
    let last = RoomItem { last: 3, ..empty };
    let new = [line(3, "", &["ann"], "ใหม่")];
    d.answer(call(&effects, "query room r1"), Ok(&told(&last, &new, false)));
    assert_eq!(d.board(), [3]);
}

#[test]
fn nothing_is_over_while_a_room_works_or_with_a_keeper_from_before() {
    let mut item = room(ROOM, &["ann", "ben"]);
    item.last = 2;
    let mut d = opened(item, &talked_over());
    let busy = [
        now(vec![works("ann")]),
        now(vec![in_thread("ben", THREAD, Doing::Works)]),
        RoomNow {
            silent: vec!["ben".into()],
            ..now(vec![])
        },
        RoomNow {
            compacts: Some((0, 2)),
            ..now(vec![])
        },
    ];
    for busy in busy {
        d.news(RoomNews::Now(vec![busy]));
        for action in [renew(), compact(), clear()] {
            assert!(orders(&d.act(action)).is_empty());
        }
    }
    d.news(RoomNews::Now(vec![]));
    d.news(RoomNews::In(RoomsIn::OldKeeper));
    for action in [renew(), compact(), clear()] {
        assert!(orders(&d.act(action)).is_empty(), "it would never answer");
    }
    assert!(!d.shell.room(ROOM).unwrap().turns);
}

#[test]
fn each_agent_keeps_a_summary_with_the_rights_of_now() {
    let mut item = room(ROOM, &["ann", "ben"]);
    item.last = 2;
    let mut d = opened(item, &talked_over());
    let effects = d.act(compact());
    let rights = d.shell.settings().rights();
    let room = ROOM.into();
    assert_eq!(orders(&effects), [&ToKeeper::RoomCompact { room, rights }]);
    d.news(RoomNews::Now(vec![RoomNow {
        compacts: Some((1, 2)),
        ..now(vec![])
    }]));
    let room = d.shell.room(ROOM).unwrap();
    assert_eq!(
        (room.compacts(), room.turns, room.is_quiet()),
        (Some((1, 2)), false, false)
    );
    d.news(RoomNews::Now(vec![]));
    assert!(d.shell.room(ROOM).unwrap().is_quiet());
    assert_eq!(d.board(), [1, 2]);
}

#[test]
fn a_new_beginning_that_is_refused_can_be_wanted_again() {
    let mut item = room(ROOM, &["ann", "ben"]);
    item.last = 2;
    let mut d = opened(item, &talked_over());
    d.act(clear());
    d.news(RoomNews::Refused {
        room: Some(ROOM.into()),
        text: "Somebody works in the room. Stop the room first".into(),
    });
    assert!(d.note().is_some() && !d.shell.room(ROOM).unwrap().turns);
    assert_eq!(d.board(), [1, 2]);
    assert_eq!(brief(&d.act(clear())), ["delete what was said in r1"]);
    // nobody is left to answer
    d.news(RoomNews::In(RoomsIn::Keeper));
    assert!(!d.shell.room(ROOM).unwrap().turns);
}

/// Whoever was to close it is gone, and the next one has not heard of that.
#[test]
fn a_room_that_was_to_be_deleted_is_closed_by_the_next_one() {
    let mut d = two();
    d.act(Action::DeleteRoom { room: ROOM.into() });
    let effects = d.news(RoomNews::In(RoomsIn::App));
    assert_eq!(orders(&effects), [&ToKeeper::RoomClose { room: ROOM.into() }]);
    d.news(RoomNews::Refused {
        room: Some(ROOM.into()),
        text: "No".into(),
    });
    assert_eq!(d.note(), Some("No"));
    assert_eq!(
        brief(&d.act(Action::DeleteRoom { room: ROOM.into() })),
        ["close room r1"]
    );
}

#[test]
fn a_room_that_is_saved_is_told_to_who_runs_it() {
    let mut d = two();
    let save = RoomSave {
        name: "รายงาน".into(),
        folder: FOLDER.into(),
        agents: vec!["ann".into()],
        lead: "ann".into(),
        rules: Default::default(),
    };
    let action = || Action::SaveRoom {
        id: None,
        save: save.clone(),
    };
    let effects = d.act(action());
    assert_eq!(brief(&effects), ["save room new"]);
    assert!(d.shell.saving_room() && d.act(action()).is_empty(), "once");
    let made = room("n1", &["ann"]);
    let effects = d.answer(call(&effects, "save room new"), Ok(&told(&made, &[], false)));
    assert_eq!(brief(&effects), ["query rooms", "rooms changed"]);
    assert_eq!(d.shell.saved_room(), Some("n1"));
    assert!(d.shell.room("n1").is_some(), "its page can be shown at once");
    let effects = d.act(action());
    d.answer(call(&effects, "save room new"), Err("name: is empty"));
    assert_eq!(d.shell.take_unsaved_room().as_deref(), Some("name: is empty"));
}

#[test]
fn quitting_with_a_busy_room_asks_first() {
    let mut d = two();
    let agents = vec![
        works("ann"),
        AgentNow {
            doing: Doing::Queued,
            behind: Some("ann".into()),
            ..works("ben")
        },
    ];
    d.news(RoomNews::Now(vec![now(agents)]));
    // its chat counts once
    let effects = d.tied(vec![member(7, "ann")]);
    d.answer(
        call(&effects, "query chat c-ann until=0"),
        Ok(&crate::drive::kept("c-ann", &[])),
    );
    let mut asked = d.act(Action::AskQuit);
    asked.extend(d.wait(1.0)); // for what runs in the terminals
    assert!(brief(&asked).contains(&"ask quit 2".to_string()), "{:?}", brief(&asked));
}

/// Without a keeper the room ends with the app, and that is asked in the same way.
#[test]
fn a_room_of_the_app_alone_ends_with_it() {
    let mut d = Drive::new();
    d.started(vec![]);
    d.news(RoomNews::In(RoomsIn::App));
    d.news(RoomNews::Now(vec![now(vec![works("ann")])]));
    assert_eq!(brief(&d.act(Action::AskQuit)), ["ask quit 1"]);
    assert_eq!(brief(&d.act(Action::Quit)), ["quit"]);
}

/// The names of these chats are those of their rooms.
#[test]
fn a_room_and_its_chats_stay_apart_from_what_the_user_does_with_chats() {
    let mut d = two();
    let effects = d.tied(vec![member(7, "ann")]);
    d.answer(
        call(&effects, "query chat c-ann until=0"),
        Ok(&crate::drive::kept("c-ann", &[])),
    );
    let slot = d.shell.chats()[0].slot;
    d.says(slot, SESSION);
    d.says(slot, TURN);
    d.caught(slot, Some(1.0));
    let effects = d.says(slot, DONE);
    assert!(
        !brief(&effects).contains(&"query chats".to_string()),
        "{:?}",
        brief(&effects)
    );
    let title = |d: &mut Drive| {
        d.act(Action::Title {
            slot,
            title: "ชื่ออื่น".into(),
        })
    };
    assert!(title(&mut d).is_empty());
    assert_eq!(d.shell.chat(slot).unwrap().title, "ห้อง r1 · แอน");
}

// ---- threads ----

const THREAD: &str = "t-1";

/// The line with which a thread begins: `from` gives `agent` a task.
fn begins(seq: u64, from: &str, agent: &str, thread: &str, title: &str) -> BoardLine {
    BoardLine {
        kind: LineKind::Message,
        thread: Some(thread.into()),
        title: Some(title.into()),
        ..line(seq, from, &[agent], &format!("โจทย์ของ {title}"))
    }
}

/// What a thread came to.
fn result(seq: u64, agent: &str, thread: &str, end: Option<LineEnd>, text: &str) -> BoardLine {
    BoardLine {
        kind: LineKind::Result,
        thread: Some(thread.into()),
        end,
        ..line(seq, agent, &[], text)
    }
}

fn thread(chat: &str, title: &str, agent: &str, seq: u64) -> ThreadItem {
    ThreadItem {
        chat: chat.into(),
        title: title.into(),
        agent: agent.into(),
        seq,
        state: ThreadState::Open,
        says: None,
    }
}

/// An agent that does something in this thread.
fn in_thread(agent: &str, chat: &str, doing: Doing) -> AgentNow {
    AgentNow {
        chat: Some(chat.into()),
        thread: true,
        doing,
        ..works(agent)
    }
}

/// The program of a thread of the room.
fn held_thread(key: u64, agent: &str, chat: &str) -> Held {
    Held {
        agent: Some(agent.into()),
        room: Some(ROOM.into()),
        thread: true,
        ..held(key, chat, None)
    }
}

/// The program of a thread that began from a chat.
fn held_apart(key: u64, agent: &str, chat: &str, parent: &str) -> Held {
    Held {
        agent: Some(agent.into()),
        parent: Some(parent.into()),
        thread: true,
        ..held(key, chat, None)
    }
}

impl Drive {
    fn stands(&self, chat: &str) -> Stands<'_> {
        self.shell.thread(chat).expect("the thread is known").stands
    }

    fn told_line(&mut self, line: BoardLine) -> Vec<Effect> {
        self.news(RoomNews::Line {
            room: ROOM.into(),
            line,
        })
    }

    fn slot_of(&self, id: &str) -> Slot {
        let chats = self.shell.chats();
        chats.iter().find(|chat| chat.id.as_deref() == Some(id)).unwrap().slot
    }
}

/// The user begins one from what an agent said, and it opens as soon as it is there.
#[test]
fn a_thread_that_the_user_begins_opens_once_it_is_there() {
    let mut d = opened(room(ROOM, &["ann", "ben"]), &[line(1, "ann", &[], "ยอดนี้ยังไม่หักคืน")]);
    let from = ThreadFrom::Room {
        room: ROOM.into(),
        seq: 1,
    };
    let begin = || Action::BeginThread {
        from: from.clone(),
        agent: "ben".into(),
        title: "เทียบยอด".into(),
        text: "หักคืนแล้วส่งยอดสุทธิ".into(),
    };
    let effects = d.act(begin());
    let [ToKeeper::RoomThread(new)] = orders(&effects)[..] else {
        panic!("{:?}", brief(&effects))
    };
    let expected = NewThread {
        room: Some(ROOM.into()),
        chat: None,
        seq: 1,
        quote: None,
        agent: "ben".into(),
        title: "เทียบยอด".into(),
        text: "หักคืนแล้วส่งยอดสุทธิ".into(),
        rights: d.shell.settings().rights(),
    };
    assert_eq!(new, &expected);
    assert!(d.shell.begins_thread());
    assert!(d.act(begin()).is_empty(), "once");
    d.news(RoomNews::ThreadBegan {
        room: Some("r9".into()),
        chat: None,
        thread: "t-9".into(),
    });
    assert!(d.shell.begins_thread(), "that is one of another room");
    d.told_line(begins(2, "", "ben", THREAD, "เทียบยอด"));
    assert_eq!(d.shell.open_thread(), None, "it may be of somebody else");
    let effects = d.news(RoomNews::ThreadBegan {
        room: Some(ROOM.into()),
        chat: None,
        thread: THREAD.into(),
    });
    assert_eq!(brief(&effects), ["show", "query chat t-1"]);
    assert!(!d.shell.begins_thread());
    assert_eq!(d.shell.open_thread(), Some(d.slot_of(THREAD)));
    assert_eq!(d.chat(d.slot_of(THREAD)).title, "เทียบยอด");
    assert_eq!(d.stands(THREAD), Stands::Works, "it is about to begin");
    d.news(RoomNews::Now(vec![now(vec![in_thread("ben", THREAD, Doing::Works)])]));
    d.news(RoomNews::Now(vec![]));
    assert_eq!(
        d.stands(THREAD),
        Stands::Stopped,
        "nobody works on it, and it came to nothing"
    );
    // one that is refused says why, once, and nothing opens
    d.act(Action::CloseThread);
    d.act(begin());
    d.news(RoomNews::Refused {
        room: Some(ROOM.into()),
        text: "There is no agent ben".into(),
    });
    assert!(!d.shell.begins_thread());
    assert_eq!(d.shell.take_unbegun_thread().as_deref(), Some("There is no agent ben"));
    assert_eq!(d.shell.take_unbegun_thread(), None);
    assert_eq!((d.shell.open_thread(), d.note()), (None, None));
}

/// Whoever was to begin it is gone, so nobody knows whether it began.
#[test]
fn a_thread_that_was_on_its_way_when_the_link_ended_is_not_waited_for() {
    let mut d = two();
    let begin = |d: &mut Drive| {
        let from = ThreadFrom::Room {
            room: ROOM.into(),
            seq: 1,
        };
        let [agent, title, text] = ["ben", "เทียบยอด", "ทำเลย"].map(String::from);
        d.act(Action::BeginThread {
            from,
            agent,
            title,
            text,
        })
    };
    begin(&mut d);
    d.news(RoomNews::Now(vec![]));
    d.news(RoomNews::In(RoomsIn::Keeper));
    assert!(!d.shell.begins_thread());
    assert_eq!(d.shell.take_unbegun_thread().as_deref(), Some(words::THREAD_UNSURE));
    // and where nobody runs the rooms, none begins
    d.news(RoomNews::In(RoomsIn::Nowhere(words::ROOMS_AFTER_OLDER.into())));
    assert!(orders(&begin(&mut d)).is_empty());
    assert_eq!(d.shell.take_unbegun_thread().as_deref(), Some(words::ROOMS_AFTER_OLDER));
}

/// Its last result, unless somebody does something in it now.
#[test]
fn how_a_thread_stands_follows_the_board_and_what_goes_on() {
    let mut d = two();
    d.told_line(begins(1, "ann", "ben", THREAD, "เทียบยอด"));
    d.news(RoomNews::Now(vec![now(vec![in_thread("ben", THREAD, Doing::Works)])]));
    assert_eq!(d.stands(THREAD), Stands::Works);
    let queued = AgentNow {
        behind: Some("ann".into()),
        ..in_thread("ben", THREAD, Doing::Queued)
    };
    d.news(RoomNews::Now(vec![now(vec![queued])]));
    assert_eq!(d.stands(THREAD), Stands::Queued(Some("ann")));
    d.news(RoomNews::Now(vec![now(vec![in_thread("ben", THREAD, Doing::Waits)])]));
    assert_eq!(d.stands(THREAD), Stands::Waits);
    d.told_line(result(2, "ben", THREAD, None, "ยอดสุทธิ 12 สาขา"));
    d.news(RoomNews::Now(vec![]));
    assert_eq!(d.stands(THREAD), Stands::Done);
    let says = |d: &Drive| d.shell.thread(THREAD).unwrap().item.says.clone();
    assert_eq!(says(&d).as_deref(), Some("ยอดสุทธิ 12 สาขา"));
    d.told_line(result(3, "ben", THREAD, Some(LineEnd::Failed), "โมเดลไม่ตอบ"));
    assert_eq!(d.stands(THREAD), Stands::Failed);
    d.told_line(result(4, "ben", THREAD, Some(LineEnd::Stopped), "Stopped"));
    assert_eq!(d.stands(THREAD), Stands::Stopped);
    // a long result is as short on the card as `waja` tells it
    d.told_line(result(5, "ben", THREAD, None, &"ก".repeat(500)));
    assert_eq!(says(&d).unwrap().chars().count(), 400);
}

/// What is written there is sent to its own chat, which whoever runs the rooms opens.
#[test]
fn an_answer_in_a_thread_is_for_its_chat_and_not_for_the_room() {
    let mut d = two();
    d.told_line(begins(1, "ann", "ben", THREAD, "เทียบยอด"));
    d.told_line(result(2, "ben", THREAD, None, "เสร็จ"));
    let effects = d.act(Action::OpenThread { thread: THREAD.into() });
    d.answer(call(&effects, "query chat t-1"), Ok(&past(THREAD, &[says("เสร็จ")])));
    let slot = d.slot_of(THREAD);
    assert!(d.shell.shown() != Some(slot), "it takes the place of no chat");
    d.types_in_room("ข้อความถึงห้อง");
    let effects = d.act(Action::Type {
        slot: Some(slot),
        text: "แยกตามภาคด้วย".into(),
    });
    assert!(effects.is_empty());
    let effects = d.act(Action::SendIn { slot });
    let opens = effects.iter().find_map(|effect| match effect {
        Effect::Open { slot: to, open } if *to == slot => Some(open),
        _ => None,
    });
    let open = opens.expect("its chat is opened");
    assert_eq!((open.chat.as_deref(), open.rooms), (Some(THREAD), true));
    assert_eq!(open.cwd, FOLDER);
    assert!(brief(&effects).contains(&"message แยกตามภาคด้วย".into()), "{effects:?}");
    assert!(orders(&effects).is_empty());
    assert_eq!((d.draft(), d.shell.draft(Some(slot))), ("ข้อความถึงห้อง", ""));
    // its program ends, and what was said there stays before the user
    d.says(
        slot,
        &format!(
            "{}\n{TURN}",
            r#"{"session":{"id":"t-1","protocol":2,"features":["approve","queue"],"agent":"ben"}}"#
        ),
    );
    d.says(slot, DONE);
    d.gone(slot, None);
    assert_eq!(d.shell.open_thread(), Some(slot));
}

#[test]
fn a_thread_is_gone_with_its_room_and_not_with_a_look_at_another_one() {
    let mut d = two();
    d.told_line(begins(1, "ann", "ben", THREAD, "เทียบยอด"));
    d.act(Action::OpenThread { thread: THREAD.into() });
    assert!(d.shell.open_thread().is_some());
    d.act(Action::Page(Page::Needs));
    assert_eq!(d.shell.open_thread(), None);
    d.act(Action::OpenRoom { room: ROOM.into() });
    assert!(d.shell.open_thread().is_some(), "it is where it was left");
    let effects = d.news(RoomNews::In(RoomsIn::Keeper));
    let both = [d.shell.room(ROOM).unwrap().item.clone(), room("r2", &["ann"])];
    d.answer(call(&effects, "query rooms"), Ok(&rooms(&both)));
    d.act(Action::OpenRoom { room: "r2".into() });
    assert_eq!((d.shell.open_room(), d.shell.open_thread()), (Some("r2"), None));
    d.act(Action::OpenRoom { room: ROOM.into() });
    assert!(d.shell.open_thread().is_some());
    d.act(Action::CloseThread);
    assert_eq!(d.shell.open_thread(), None);
    // from anywhere else it leads to its room
    d.act(Action::Page(Page::Needs));
    d.act(Action::OpenThread { thread: THREAD.into() });
    assert_eq!(d.shell.open_room(), Some(ROOM));
    assert!(d.shell.open_thread().is_some());
    let none = d.act(Action::OpenThread { thread: "t-9".into() });
    assert!(none.is_empty(), "nobody knows that one");
}

/// A chat of an agent, with threads that began from it.
fn parent(threads: Vec<ThreadItem>) -> ChatItem {
    ChatItem {
        agent: Some("ann".into()),
        threads,
        ..item("p1", "แชทของแอน", FOLDER, false)
    }
}

/// The app has begun, and shows the chat of an agent, in which this was said.
fn with_chat(threads: Vec<ThreadItem>, items: &[Item]) -> (Drive, Slot) {
    let mut d = Drive::new();
    let effects = d.on(Event::Started);
    d.answer(call(&effects, "query setup"), Ok(SETUP));
    d.answer(call(&effects, "query agents"), Ok(&agents(cast())));
    d.answer(call(&effects, "query chats"), Ok(&chats(vec![parent(threads)])));
    d.tied(vec![]);
    let effects = d.news(RoomNews::In(RoomsIn::Keeper));
    d.answer(call(&effects, "query rooms"), Ok(&rooms(&[])));
    let (slot, effects) = d.pick("p1");
    d.answer(call(&effects, "query chat p1"), Ok(&past("p1", items)));
    (d, slot)
}

/// What `waja` has kept of a chat.
fn past(id: &str, items: &[Item]) -> String {
    let mut told = match waja_protocol::decode_query(&transcript(id, &[])) {
        Ok(Query::Chat(told)) => told,
        other => panic!("{other:?}"),
    };
    told.items = items.to_vec();
    told.cwd = FOLDER.into();
    encode_query(&Query::Chat(told))
}

fn says(text: &str) -> Item {
    Item::Assistant {
        text: text.into(),
        worked_ms: None,
        samples: vec![],
    }
}

fn asks(text: &str) -> Item {
    Item::User { text: text.into() }
}

/// It has no board: what it came to is told as soon as it is there.
#[test]
fn a_thread_of_a_chat_shows_its_result_at_once() {
    let (mut d, slot) = with_chat(vec![], &[asks("ดูยอด"), says("ยอดนี้ยังไม่หักคืน"), asks("แล้วไงต่อ")]);
    let effects = d.act(Action::BeginThread {
        from: ThreadFrom::Chat {
            slot,
            quote: "ยอดนี้ยังไม่หักคืน".into(),
        },
        agent: "ben".into(),
        title: "เทียบยอด".into(),
        text: "หักคืน".into(),
    });
    let [ToKeeper::RoomThread(new)] = orders(&effects)[..] else {
        panic!("{:?}", brief(&effects))
    };
    assert_eq!(
        (new.room.as_deref(), new.chat.as_deref(), new.seq),
        (None, Some("p1"), 0)
    );
    assert_eq!(new.quote.as_deref(), Some("ยอดนี้ยังไม่หักคืน"));
    let effects = d.news(RoomNews::ThreadBegan {
        room: None,
        chat: Some("p1".into()),
        thread: THREAD.into(),
    });
    assert!(brief(&effects).contains(&"query chats".into()), "{:?}", brief(&effects));
    let thread_slot = d.slot_of(THREAD);
    assert_eq!(
        (d.shell.shown(), d.shell.open_thread()),
        (Some(slot), Some(thread_slot))
    );
    assert_eq!(d.stands(THREAD), Stands::Works);
    // the card stands behind the message that it began from
    let cards = |d: &Drive| -> Vec<(usize, String)> {
        let items = &d.chat(slot).items;
        (0..items.len())
            .flat_map(|n| items.threads(n).iter().map(move |one| (n, one.chat.clone())))
            .collect()
    };
    assert_eq!(cards(&d), [(1, THREAD.to_string())]);
    d.answer(call(&effects, "query chat t-1"), Ok(&past(THREAD, &[])));
    d.tied(vec![held_apart(9, "ben", THREAD, "p1")]);
    d.says(
        thread_slot,
        &format!(
            "{}\n{TURN}",
            r#"{"session":{"id":"t-1","protocol":2,"features":["approve","queue"],"agent":"ben"}}"#
        ),
    );
    d.caught(thread_slot, Some(1.0));
    assert_eq!(d.stands(THREAD), Stands::Works);
    d.says(thread_slot, r#"{"assistant":{"text":"ยอดสุทธิ 12 สาขา"}}"#);
    let effects = d.says(thread_slot, DONE);
    assert_eq!(d.stands(THREAD), Stands::Done);
    let says = d.shell.thread(THREAD).unwrap().item.says.clone();
    assert_eq!(says.as_deref(), Some("ยอดสุทธิ 12 สาขา"));
    assert!(brief(&effects).contains(&"query chats".into()), "{:?}", brief(&effects));
    assert_eq!(cards(&d).len(), 1);
}

/// A thread that is done may still be held. It is let go before its chat is deleted.
#[test]
fn a_chat_is_deleted_once_its_threads_are_let_go() {
    let done = ThreadItem {
        state: ThreadState::Done,
        ..thread(THREAD, "เทียบยอด", "ben", 2)
    };
    let (mut d, slot) = with_chat(vec![done.clone()], &[asks("ดูยอด"), says("ยังไม่หัก"), Item::Thread(done)]);
    d.tied(vec![Held {
        working: false,
        ..held_apart(9, "ben", THREAD, "p1")
    }]);
    let thread_slot = d.slot_of(THREAD);
    let idle = r#"{"session":{"id":"t-1","protocol":2,"features":["approve","queue"],"agent":"ben"}}"#;
    d.says(
        thread_slot,
        &format!(
            "{idle}
{TURN}
{DONE}"
        ),
    );
    d.caught(thread_slot, None);
    let delete = || Action::Delete { chat: "p1".into() };
    assert_eq!(
        brief(&d.act(delete())),
        ["close"],
        "nothing is deleted while it is held"
    );
    assert!(!d.shell.writable(slot) && !d.shell.writable(thread_slot));
    assert!(d.act(delete()).is_empty());
    let effects = d.gone(thread_slot, None);
    assert_eq!(brief(&effects), ["delete p1"]);
    d.answer(call(&effects, "delete p1"), Ok(OK));
    assert!(d.shell.chat(slot).is_none() && d.shell.chat(thread_slot).is_none());
}

/// Whoever deletes a chat does not end by that what somebody does in a thread.
#[test]
fn a_chat_is_not_deleted_while_a_thread_of_it_works() {
    let open = thread(THREAD, "เทียบยอด", "ben", 2);
    let (mut d, slot) = with_chat(vec![open.clone()], &[asks("ดูยอด"), says("ยังไม่หัก"), Item::Thread(open)]);
    d.tied(vec![held_apart(9, "ben", THREAD, "p1")]);
    let thread_slot = d.slot_of(THREAD);
    d.says(
        thread_slot,
        &format!(
            "{}\n{TURN}",
            r#"{"session":{"id":"t-1","protocol":2,"features":["approve","queue"],"agent":"ben"}}"#
        ),
    );
    d.caught(thread_slot, Some(1.0));
    let effects = d.act(Action::Delete { chat: "p1".into() });
    assert!(effects.is_empty(), "{:?}", brief(&effects));
    assert_eq!(d.chat(slot).note.as_deref(), Some("หยุดงานในเธรดของแชทนี้ก่อนลบ"));
    assert!(d.shell.writable(slot) && d.shell.writable(thread_slot));
}

/// What `waja` tells of a chat has its threads where they began.
#[test]
fn the_threads_of_a_chat_stand_where_they_began() {
    let first = ThreadItem {
        state: ThreadState::Done,
        says: Some("ครบแล้ว".into()),
        ..thread(THREAD, "เทียบยอด", "ben", 2)
    };
    let items = [
        asks("ดูยอด"),
        says("ยังไม่หัก"),
        Item::Thread(first.clone()),
        asks("ต่อ"),
        says("ครับ"),
    ];
    let (d, slot) = with_chat(vec![first], &items);
    let items = &d.chat(slot).items;
    assert_eq!(items.len(), 4, "it is no message of its own");
    assert_eq!(items.threads(1).len(), 1);
    assert_eq!(d.stands(THREAD), Stands::Done);
}

/// The task comes first, with who gave it.
#[test]
fn the_past_of_a_thread_begins_with_its_task() {
    let mut d = two();
    d.told_line(begins(1, "ann", "ben", THREAD, "เทียบยอด"));
    let effects = d.act(Action::OpenThread { thread: THREAD.into() });
    let heard = Item::Heard {
        from: Some("ann".into()),
        text: "หักคืน".into(),
    };
    d.answer(
        call(&effects, "query chat t-1"),
        Ok(&past(THREAD, &[heard, says("เสร็จ")])),
    );
    let slot = d.slot_of(THREAD);
    let task = |d: &Drive| match &d.chat(slot).items[0] {
        waja_app::chat::Item::Heard { from, text } => (from.clone(), text.clone()),
        other => panic!("{other:?}"),
    };
    assert_eq!(task(&d), (Some("ann".into()), "หักคืน".into()));
    // and the same while it is told
    let mut d = two();
    d.told_line(begins(1, "", "ben", THREAD, "เทียบยอด"));
    let effects = d.tied(vec![held_thread(9, "ben", THREAD)]);
    d.answer(call(&effects, "query chat t-1"), Ok(&past(THREAD, &[])));
    let slot = d.slot_of(THREAD);
    d.says(slot, r#"{"turn":{"why":"room","at":0,"text":"หักคืน"}}"#);
    let items = &d.chat(slot).items;
    assert!(
        matches!(&items[0], waja_app::chat::Item::Heard { from: None, text } if text == "หักคืน"),
        "{items:?}"
    );
}

// ---- the window ----

const FIELD: &str = "room-message";
const NAMES: &str = "เลือกคนรับ";

/// The window with this room open, and the keyboard in its field.
fn seen_at(size: (f32, f32), item: &RoomItem, lines: &[BoardLine]) -> Window {
    let mut w = Window::new(size, vec![item_of_a_chat()]);
    w.agents(Ok(&agents(cast())));
    w.on(Event::Rooms(RoomNews::In(RoomsIn::Keeper)));
    let effects = w.did();
    w.answer(call(&effects, "query rooms"), Ok(&rooms(std::slice::from_ref(item))));
    w.act(Action::OpenRoom { room: item.id.clone() });
    let effects = w.did();
    let detail = told(item, lines, false);
    w.answer(call(&effects, &format!("query room {}", item.id)), Ok(&detail));
    w.settle();
    w
}

fn item_of_a_chat() -> waja_protocol::ChatItem {
    item("a1", "แชทเดิม", FOLDER, false)
}

fn seen(item: &RoomItem, lines: &[BoardLine]) -> Window {
    seen_at(WIDE, item, lines)
}

fn three() -> RoomItem {
    room(ROOM, &["ann", "ben", "t1"])
}

impl Window {
    fn rooms(&mut self, news: RoomNews) {
        self.on(Event::Rooms(news));
        self.settle();
    }

    /// What was ordered of whoever runs the rooms since this was last asked.
    fn ordered(&mut self) -> Vec<String> {
        let effects = self.did();
        let orders: Vec<Effect> = effects
            .into_iter()
            .filter(|effect| matches!(effect, Effect::Room(_)))
            .collect();
        brief(&orders)
    }

    /// The names in the list that opens behind an `@`.
    fn names(&self) -> Vec<String> {
        if !self.has("listbox", NAMES) {
            return vec![];
        }
        let own = |e: &rune::ElementInfo| e.key.as_ref().is_some_and(|key| key.starts_with("name-of-"));
        let all = self.all().into_iter().filter(own);
        all.filter_map(|e| e.accessible_name).collect()
    }

    fn written(&self) -> String {
        self.rt.state.shell.room(ROOM).unwrap().draft.to_string()
    }

    /// The chat of a member has come from the keeper and has a turn.
    fn member_works(&mut self, key: u64, agent: &str, more: &str) -> waja_app::chat::Slot {
        let held = vec![member(key, agent)];
        self.on(Event::Tied(Tied { tie: Tie::Kept, held }));
        let effects = self.did();
        let past = call(&effects, &format!("query chat c-{agent} until=0"));
        self.answer(past, Ok(&crate::drive::kept(&format!("c-{agent}"), &[])));
        let chats = self.rt.state.shell.chats();
        let slot = chats
            .iter()
            .find(|chat| chat.agent.as_deref() == Some(agent))
            .unwrap()
            .slot;
        self.says(slot, &SESSION.replace("ann", agent));
        self.says(slot, TURN);
        let what = Incoming::Caught { worked: Some(1.0) };
        self.on(Event::Incoming { slot, what });
        self.says(slot, more);
        self.did();
        slot
    }
}

/// Who says what to whom, and when, in the order of the board.
#[test]
fn the_board_tells_who_says_what_to_whom() {
    let lines = [
        line(1, "", &["ann"], "เทียบยอดให้หน่อย"),
        BoardLine {
            kind: LineKind::Question,
            ..line(2, "ann", &["ben"], "ยอดนี้หักคืนแล้วหรือยัง")
        },
        BoardLine {
            about: Some(2),
            ..line(3, "ben", &["ann"], "ยังไม่ได้หัก")
        },
        BoardLine {
            kind: LineKind::Inform,
            ..line(4, "ben", &["ann", "t1"], "ไฟล์อยู่ในโฟลเดอร์เดิม")
        },
        line(5, "ann", &[], "สรุปแล้ว"),
        BoardLine {
            end: Some(LineEnd::Failed),
            ..line(6, "ben", &[], "โมเดลไม่ตอบ")
        },
        BoardLine {
            end: Some(LineEnd::Stopped),
            ..line(7, "ann", &[], "")
        },
    ];
    let w = seen(&three(), &lines);
    let heads: Vec<String> = w
        .all()
        .into_iter()
        .filter(|e| e.key.as_ref().is_some_and(|key| key.starts_with("line-head-")))
        .filter_map(|e| e.accessible_name)
        .collect();
    assert_eq!(
        heads,
        [
            "แอน ถาม @เบน 09:02",
            "เบน ตอบ @แอน 09:03",
            "เบน แจ้งไว้ @แอน @นักแปล 09:04",
            "แอน 09:05",
            "เบน 09:06",
            "แอน 09:07",
        ]
    );
    for says in ["เทียบยอดให้หน่อย", "ยังไม่ได้หัก", "ไม่สำเร็จ: โมเดลไม่ตอบ", "หยุดแล้ว"]
    {
        assert!(w.says_it(says), "{says}: {:?}", w.texts());
    }
    let mine = w.place("เทียบยอดให้หน่อย");
    assert!(
        mine[0] > w.place("สรุปแล้ว")[0] + 200.,
        "what the user wrote is at the right"
    );
}

#[test]
fn the_names_are_picked_with_the_keyboard_alone() {
    let mut w = seen(&three(), &[]);
    assert!(w.focused().contains(FIELD), "{}", w.focused());
    assert!(w.has_button("ถึง แอน"), "who answers when nobody is called");
    w.types_anywhere("@");
    assert_eq!(w.names(), ["แอน", "เบน", "นักแปล"]);
    // Escape closes it, and nothing of the text goes
    w.key(Key::Escape);
    assert_eq!((w.names().len(), w.written().as_str()), (0, "@"));
    w.key(Key::Backspace);
    w.types_anywhere("@");
    w.key(Key::Down);
    w.key(Key::Enter);
    w.settle();
    assert_eq!((w.names().len(), w.written().as_str()), (0, "@เบน "));
    assert!(w.has_button("ถึง เบน"));
    assert!(w.ordered().is_empty(), "nothing is sent by that");
    // what is typed behind the sign looks for a name
    w.types_anywhere("และ @นัก");
    assert_eq!(w.names(), ["นักแปล"]);
    w.key(Key::Enter);
    w.settle();
    assert_eq!(w.written(), "@เบน และ @นักแปล ");
    assert!(w.has_button("ถึง เบน และอีก 1"));
    w.types_anywhere("ดูให้หน่อย");
    w.key(Key::Enter);
    assert_eq!(w.ordered(), ["say in r1 to ben t1: @เบน และ @นักแปล ดูให้หน่อย"]);
}

/// A name that is written out calls its agent already, and Enter sends.
#[test]
fn a_name_that_is_typed_whole_needs_no_list() {
    let mut w = seen(&three(), &[]);
    w.types_anywhere("@เบน");
    assert!(w.names().is_empty());
    w.key(Key::Enter);
    assert_eq!(w.ordered(), ["say in r1 to ben: @เบน"]);
}

#[test]
fn who_is_to_answer_can_be_chosen_at_the_field() {
    let mut w = seen(&three(), &[]);
    w.types_anywhere("ดูให้หน่อย");
    w.button("ถึง แอน");
    w.press("menuitemcheckbox", "นักแปล");
    assert_eq!(w.written(), "@นักแปล ดูให้หน่อย");
    assert!(w.has_button("ถึง นักแปล"));
    assert!(w.focused().contains(FIELD), "{}", w.focused());
}

#[test]
fn a_question_of_a_member_is_answered_in_the_room() {
    let mut w = seen(&three(), &[line(1, "", &["ann"], "ลบไฟล์ a")]);
    // the question may be there before it is told what the room does
    w.rooms(RoomNews::Now(vec![now(vec![works("ann")])]));
    let slot = w.member_works(7, "ann", ASK);
    assert!(!w.says_it("แอน กำลังทำ"), "{:?}", w.texts());
    w.wait(1.0);
    w.button(words::ALLOW_ONCE);
    let effects = w.did();
    let answered = effects.iter().any(|effect| {
        matches!(effect, Effect::Send { slot: to, message: waja_protocol::ToWaja::Answer { id: 4, allow: Allow::Once } } if *to == slot)
    });
    assert!(answered, "{effects:?}");
    assert_eq!(w.rt.state.shell.open_room(), Some(ROOM));
}

/// While its answer comes it is not told to wait for the model.
#[test]
fn a_member_that_writes_its_answer_is_told_to_write() {
    let mut w = seen(&three(), &[line(1, "", &["ann"], "เล่ายอด")]);
    w.rooms(RoomNews::Now(vec![now(vec![works("ann")])]));
    let slot = w.member_works(7, "ann", "");
    assert!(w.says_it(words::THINKS) && !w.says_it("กำลังตอบ"), "{:?}", w.texts());
    w.says(slot, r#"{"delta":{"text":"ยอดเดือนนี้"}}"#);
    assert!(w.says_it("กำลังตอบ") && !w.says_it(words::THINKS), "{:?}", w.texts());
    // the answer itself comes to the board as a whole
    assert!(!w.says_it("ยอดเดือนนี้"));
    w.says(slot, r#"{"assistant":{"text":"ยอดเดือนนี้ขึ้น"}}"#);
    assert!(!w.says_it("กำลังตอบ"), "{:?}", w.texts());
}

/// What waits for the user leads to the room.
#[test]
fn what_waits_for_the_user_leads_to_the_room() {
    let mut w = seen(&three(), &[]);
    w.member_works(7, "ann", ASK);
    w.act(Action::Page(Page::Needs));
    w.settle();
    w.button("ห้อง r1 · แอน");
    assert_eq!(w.rt.state.shell.open_room(), Some(ROOM));
}

#[test]
fn who_waits_for_the_files_says_for_whom() {
    let mut w = seen(&three(), &[]);
    let queued = |agent: &str, behind: Option<&str>| AgentNow {
        doing: Doing::Queued,
        behind: behind.map(Into::into),
        ..works(agent)
    };
    let waits = |others| AgentNow {
        doing: Doing::Waits,
        holds_up: others,
        ..works("ann")
    };
    w.rooms(RoomNews::Now(vec![now(vec![
        waits(2),
        queued("ben", Some("ann")),
        queued("t1", None),
    ])]));
    for says in ["รอคุณตอบ มีอีก 2 ตัวรออยู่ข้างหลัง", "รอ แอน ทำไฟล์เสร็จ", "รอคิว"]
    {
        assert!(w.says_it(says), "{says}: {:?}", w.texts());
    }
    w.rooms(RoomNews::Now(vec![now(vec![works("ann")])]));
    assert!(w.says_it("แอน กำลังทำ"), "{:?}", w.texts());
}

/// The one button at the field stops the room until there is something to send.
#[test]
fn a_room_that_works_is_stopped_at_the_field() {
    let mut w = seen(&three(), &[]);
    assert!(!w.has_button("หยุดห้อง"));
    w.rooms(RoomNews::Now(vec![now(vec![works("ann")])]));
    w.button("หยุดห้อง");
    assert_eq!(w.ordered(), ["stop room r1"]);
    w.types_anywhere("อีกอย่าง");
    assert!(!w.has_button("หยุดห้อง"));
    w.button(words::SEND);
    assert_eq!(w.ordered(), ["say in r1 to ann: อีกอย่าง"]);
    // Escape is no way to stop it by accident
    w.key(Key::Escape);
    assert!(w.ordered().is_empty());
}

#[test]
fn a_room_that_rests_has_a_button_to_go_on() {
    let mut item = three();
    item.rests = true;
    let mut w = seen(&item, &[line(1, "", &["ann"], "ทำ")]);
    w.button("ทำต่อ");
    assert_eq!(w.ordered(), ["go on in room r1"]);
    w.rooms(RoomNews::Now(vec![now(vec![works("ann")])]));
    assert!(!w.has_button("ทำต่อ"));
}

#[test]
fn a_room_without_agents_is_only_read() {
    let mut item = room(ROOM, &[]);
    item.last = 1;
    let w = seen(&item, &[line(1, "", &["ann"], "ที่เคยคุยไว้")]);
    assert!(w.says_it("ที่เคยคุยไว้") && w.says_it("ไม่มีเอเจนต์ในห้องแล้ว อ่านได้อย่างเดียว"));
    assert!(!w.has("textbox", "ข้อความถึงห้อง"));
    assert!(!w.has_button("เริ่มเธรด"), "nobody could do it: {:?}", w.texts());
}

/// Where the rooms run in the app they stop with it, and that is told.
#[test]
fn a_room_of_the_app_says_that_it_stops_with_it() {
    let mut w = seen(&three(), &[]);
    let says = "ห้องหยุดเมื่อปิดแอป";
    assert!(!w.says_it(says));
    w.rooms(RoomNews::In(RoomsIn::App));
    assert!(w.says_it(says));
}

fn nine() -> Vec<AgentItem> {
    (1..=9).map(|n| named(&format!("a{n}"), &format!("ตัวที่ {n}"))).collect()
}

/// Those of the check boxes or the radio buttons that are on, by their names.
fn checked(w: &mut Window, role: rune::a11y::Role) -> Vec<String> {
    let tree = w.rt.accessibility_tree();
    let own = tree.nodes.iter().filter(|(_, node)| node.role() == role);
    let on = own.filter(|(_, node)| node.toggled().is_some_and(|is| format!("{is:?}") == "True"));
    on.filter_map(|(_, node)| Some(node.label()?.to_string())).collect()
}

#[test]
fn the_ninth_agent_cannot_be_picked() {
    let mut w = seen(&three(), &[]);
    w.act(Action::LoadAgents);
    w.agents(Ok(&agents(nine())));
    w.button("สร้างห้อง");
    assert!(w.has("dialog", "สร้างห้อง"));
    for n in 1..=8 {
        w.chooses("checkbox", n);
    }
    assert_eq!(checked(&mut w, Role::CheckBox).len(), 8);
    let ninth = w.rt.find_by_role("checkbox", "ตัวที่ 9").unwrap();
    assert!(ninth.disabled, "the room is full");
    w.chooses("checkbox", 9);
    assert_eq!(checked(&mut w, Role::CheckBox).len(), 8);
    w.chooses("checkbox", 1);
    w.chooses("checkbox", 9);
    assert_eq!(checked(&mut w, Role::CheckBox).len(), 8);
    // who answers when nobody is called is one of them, first the one that was chosen first
    assert_eq!(checked(&mut w, Role::RadioButton), ["ตัวที่ 2"]);
    w.chooses("radio", 9);
    w.fills("ชื่อห้อง", "รายงานเดือนนี้");
    w.first_of_dialog("สร้างห้อง");
    let effects = w.did();
    let save = effects.iter().find_map(|effect| match effect {
        Effect::Call {
            what: waja_app::port::Call::SaveRoom { id: None, save },
            ..
        } => Some(save.clone()),
        _ => None,
    });
    let save = save.unwrap_or_else(|| panic!("{:?}", brief(&effects)));
    let wanted = ["a2", "a3", "a4", "a5", "a6", "a7", "a8", "a9"].map(String::from);
    assert_eq!((save.agents, save.lead.as_str()), (wanted.to_vec(), "a9"));
    assert_eq!((save.name.as_str(), save.folder.as_str()), ("รายงานเดือนนี้", FOLDER));
}

impl Window {
    /// Presses one of [`nine`], which may have to be scrolled to.
    fn chooses(&mut self, role: &str, n: usize) {
        self.rt.update(|_, tx| tx.scroll_into_view(format!("{role}-a{n}")));
        self.settle();
        self.press(role, &format!("ตัวที่ {n}"));
    }

    /// The button with this name in the dialog, and not the one that opened it.
    fn first_of_dialog(&mut self, name: &str) {
        let all = self.rt.find_all_by_role("button", name);
        let [x, y, w, h] = all.last().unwrap_or_else(|| panic!("no {name}")).visible;
        let (x, y) = (x + w / 2., y + h / 2.);
        self.rt.pointer_move(x, y);
        self.rt.pointer_down(x, y);
        self.rt.pointer_up(x, y);
        self.settle();
    }
}

#[test]
fn a_room_that_is_made_opens_and_one_that_is_not_says_why() {
    let mut w = seen(&three(), &[]);
    w.button("สร้างห้อง");
    w.first_of_dialog("สร้างห้อง");
    assert!(w.says_it("ห้องต้องมีชื่อ"), "{:?}", w.texts());
    w.fills("ชื่อห้อง", "ใหม่");
    w.first_of_dialog("สร้างห้อง");
    assert!(w.says_it("เลือกเอเจนต์อย่างน้อยหนึ่งตัว"), "{:?}", w.texts());
    w.press("checkbox", "เบน");
    w.first_of_dialog("สร้างห้อง");
    let save = call(&w.did(), "save room new");
    w.answer(save, Err("The folder /x is not there"));
    w.settle();
    assert!(w.has("dialog", "สร้างห้อง"), "what was typed stays");
    assert!(w.says_it("The folder /x is not there"));
    w.first_of_dialog("สร้างห้อง");
    let made = RoomItem {
        name: "ใหม่".into(),
        ..room("n1", &["ben"])
    };
    let save = call(&w.did(), "save room new");
    w.answer(save, Ok(&told(&made, &[], false)));
    w.settle();
    assert!(!w.has("dialog", "สร้างห้อง"));
    assert_eq!(w.rt.state.shell.open_room(), Some("n1"));
}

// ---- the settings beside a room ----

const SETTINGS: &str = "ตั้งค่าห้อง";
/// Opens the same where the members are.
const MEMBERS: &str = "เอเจนต์ในห้อง";

impl Window {
    /// Whether the settings of the room are seen beside it.
    fn sees_settings(&self) -> bool {
        self.has("group", SETTINGS)
    }

    /// Scrolls to the end of them.
    fn down_the_settings(&mut self) {
        let (x, y) = self.rt.find("room-settings-body").unwrap();
        self.rt.pointer_move(x, y);
        self.rt.wheel(x, y, -2000.);
        self.settle();
    }

    /// Opens the page of the folders, whose row may have to be scrolled to.
    fn opens_folders(&mut self) {
        self.rt.update(|_, tx| tx.scroll_into_view("room-settings-to-folders"));
        self.settle();
        self.button(words::FOLDER);
    }

    /// Those that are in the room, as the settings have them.
    fn members(&self) -> Vec<String> {
        let own = |e: &rune::ElementInfo| e.key.as_ref().is_some_and(|key| key.starts_with("member-of-room-"));
        let all = self.all().into_iter().filter(own);
        all.filter_map(|e| e.accessible_name).collect()
    }

    /// What is to be saved now, with the number of the question.
    fn saves(&mut self) -> Option<(u64, RoomSave)> {
        self.did().into_iter().find_map(|effect| match effect {
            Effect::Call {
                call,
                what: waja_app::port::Call::SaveRoom { id, save },
                ..
            } => {
                assert_eq!(id.as_deref(), Some(ROOM));
                Some((call, save))
            }
            _ => None,
        })
    }

    /// `waja` has kept what it was told, and says so.
    fn keeps(&mut self, number: u64, save: &RoomSave) {
        let before = self.rt.state.shell.room(ROOM).unwrap().item.clone();
        let mut item = RoomItem {
            name: save.name.clone(),
            agents: save.agents.clone(),
            lead: Some(save.lead.clone()),
            ..before
        };
        save.rules.clone().makes(&mut item.rules);
        self.answer(number, Ok(&told(&item, &[], false)));
        self.settle();
    }
}

#[test]
fn the_settings_of_a_room_open_beside_it() {
    let mut w = seen(&three(), &[]);
    assert!(!w.sees_settings());
    for way in ["เอเจนต์ในห้อง", "เพิ่มเอเจนต์", SETTINGS] {
        w.button(way);
        assert!(w.sees_settings(), "{way}");
        assert!(w.has("textbox", "ข้อความถึงห้อง"), "the room is still there");
        assert!(!w.has("dialog", "แก้ห้อง"));
        assert_eq!(w.members(), ["แอน", "เบน", "นักแปล"]);
        assert_eq!(w.has("group", "เอเจนต์ที่เพิ่มได้"), way == "เพิ่มเอเจนต์");
        w.key(Key::Escape);
        w.settle();
        assert!(!w.sees_settings(), "{way}");
    }
    w.button("เมนูของห้อง");
    w.press("menuitem", SETTINGS);
    assert!(w.sees_settings());
    // the same button closes them
    w.button(SETTINGS);
    assert!(!w.sees_settings());
}

/// What was opened last lies on top, and what lay below it is there again.
#[test]
fn the_settings_and_a_thread_take_turns() {
    let mut w = with_thread(WIDE);
    w.button(SETTINGS);
    w.act(Action::OpenThread { thread: THREAD.into() });
    w.settle();
    assert!(w.has("group", "เธรด") && !w.sees_settings());
    w.button(SETTINGS);
    assert!(w.sees_settings() && !w.has("group", "เธรด"));
    w.key(Key::Escape);
    w.settle();
    assert!(w.has("group", "เธรด") && !w.sees_settings());
}

#[test]
fn a_member_is_added_led_and_taken_out_there() {
    let mut w = seen(&three(), &[]);
    let mut all = cast();
    all.push(named("dan", "แดน"));
    w.act(Action::LoadAgents);
    w.agents(Ok(&agents(all)));
    w.button("เพิ่มเอเจนต์");
    w.did();
    assert!(w.rt.find("adds-ann").is_none(), "she is there already");
    w.button("แดน");
    let (number, save) = w.saves().expect("it is saved at once");
    assert_eq!(save.agents, ["ann", "ben", "t1", "dan"]);
    assert_eq!((save.name.as_str(), save.lead.as_str()), ("ห้อง r1", "ann"));
    assert_eq!(w.members().len(), 4, "it is seen before it is kept");
    w.keeps(number, &save);

    w.button("ให้ เบน เป็นตัวหลัก");
    let (number, save) = w.saves().unwrap();
    assert_eq!((save.agents.len(), save.lead.as_str()), (4, "ben"));
    w.keeps(number, &save);
    assert!(!w.has_button("ให้ เบน เป็นตัวหลัก"), "he is it");

    // whoever answers goes: the first one of the others answers then
    w.button("นำ เบน ออกจากห้อง");
    let (number, save) = w.saves().unwrap();
    assert_eq!(save.agents, ["ann", "t1", "dan"]);
    assert_eq!(save.lead, "ann");
    w.keeps(number, &save);
    for name in ["แดน", "นักแปล"] {
        w.button(&format!("นำ {name} ออกจากห้อง"));
        let (number, save) = w.saves().unwrap();
        w.keeps(number, &save);
    }
    assert_eq!(w.members(), ["แอน"]);
    assert!(!w.has_button("นำ แอน ออกจากห้อง"), "somebody has to be there");
}

#[test]
fn a_ninth_member_cannot_be_added() {
    let ids: Vec<String> = (1..=8).map(|n| format!("a{n}")).collect();
    let ids: Vec<&str> = ids.iter().map(String::as_str).collect();
    let mut w = seen(&room(ROOM, &ids), &[]);
    w.act(Action::LoadAgents);
    w.agents(Ok(&agents(nine())));
    w.button("เพิ่มเอเจนต์");
    w.did();
    let ninth = w.rt.find_by_role("button", "ตัวที่ 9").unwrap();
    assert!(ninth.disabled, "the room is full");
    assert!(w.says_it("ห้องมีได้ไม่เกิน 8 ตัว"), "{:?}", w.texts());
    assert!(w.saves().is_none());
}

/// What it does ends with that.
#[test]
fn a_member_at_work_is_taken_out_after_a_question() {
    let mut w = seen(&three(), &[]);
    w.rooms(RoomNews::Now(vec![now(vec![works("ben")])]));
    w.button(MEMBERS);
    w.did();
    w.button("นำ เบน ออกจากห้อง");
    assert!(w.saves().is_none());
    assert!(w.has("alertdialog", "นำ เบน ออกจากห้อง?"), "{:?}", w.texts());
    assert!(w.says_it("งานที่เอเจนต์นี้ทำหรือรอคำตอบอยู่ในห้องจะหยุด"));
    w.wait(1.0);
    w.button("นำออก");
    let (_, save) = w.saves().unwrap();
    assert_eq!(save.agents, ["ann", "t1"]);
}

/// The app is not told who waits for the answer of whom.
#[test]
fn a_member_that_may_wait_for_another_is_taken_out_after_a_question() {
    let mut w = seen(&three(), &[]);
    w.rooms(RoomNews::Now(vec![now(vec![works("ben")])]));
    w.button(MEMBERS);
    w.did();
    w.button("นำ แอน ออกจากห้อง");
    assert!(w.saves().is_none());
    assert!(w.has("alertdialog", "นำ แอน ออกจากห้อง?"), "{:?}", w.texts());
}

/// The answer to the first change comes after the second one was made.
#[test]
fn two_quick_changes_are_both_kept() {
    let mut w = seen(&three(), &[]);
    w.button(MEMBERS);
    w.did();
    w.button("ให้ เบน เป็นตัวหลัก");
    let (first, save) = w.saves().unwrap();
    w.button("นำ นักแปล ออกจากห้อง");
    assert!(w.saves().is_none(), "one after the other");
    assert_eq!(w.members(), ["แอน", "เบน"]);
    w.keeps(first, &save);
    let (second, save) = w.saves().expect("the second one is not lost");
    assert_eq!(
        (save.agents.clone(), save.lead.as_str()),
        (vec!["ann".into(), "ben".into()], "ben")
    );
    w.keeps(second, &save);
    assert_eq!(w.members(), ["แอน", "เบน"]);
    assert!(w.saves().is_none());
}

#[test]
fn the_name_is_kept_when_the_keyboard_leaves_it() {
    let mut w = seen(&three(), &[]);
    w.button(SETTINGS);
    w.did();
    w.fills("ชื่อห้อง", "ยอดขาย");
    assert!(w.saves().is_none(), "not while it is typed");
    w.press("textbox", "ข้อความถึงห้อง");
    let (number, save) = w.saves().unwrap();
    assert_eq!(save.name, "ยอดขาย");
    w.keeps(number, &save);
    // Enter does it as well, and the same name is no change
    w.fills("ชื่อห้อง", "ยอดขายธันวา");
    w.key(Key::Enter);
    let (number, save) = w.saves().unwrap();
    assert_eq!(save.name, "ยอดขายธันวา");
    w.keeps(number, &save);
    w.press("textbox", "ข้อความถึงห้อง");
    assert!(w.saves().is_none());
}

#[test]
fn a_name_that_is_not_kept_stays_in_the_field_with_why() {
    let mut w = seen(&three(), &[]);
    w.button(SETTINGS);
    w.did();
    w.fills("ชื่อห้อง", " ");
    w.key(Key::Enter);
    assert!(w.saves().is_none());
    assert!(w.says_it("ห้องต้องมีชื่อ"), "{:?}", w.texts());
    w.fills("ชื่อห้อง", "ยอดขาย");
    assert!(!w.says_it("ห้องต้องมีชื่อ"));
    w.key(Key::Enter);
    let (number, _) = w.saves().unwrap();
    w.answer(number, Err("The disk is full"));
    w.settle();
    assert!(w.says_it("The disk is full"), "{:?}", w.texts());
    let tree = w.rt.accessibility_json().to_string();
    assert!(tree.contains("ยอดขาย"), "what was typed is still there");
    w.key(Key::Enter);
    assert_eq!(w.saves().unwrap().1.name, "ยอดขาย", "it can be tried again");
}

/// Nobody types eight kilobytes twice.
#[test]
fn what_cannot_be_kept_is_still_there_when_the_settings_are_opened_again() {
    const TOLD: &str = "คำสั่งของห้อง";
    const WHY: &str = "คำสั่งของห้องยาวเกิน 8 KB";
    let long = "ก".repeat(2731);
    let mut w = seen(&three(), &[]);
    w.button(SETTINGS);
    w.did();
    w.fills(TOLD, &long);
    w.button("ปิดแผง");
    assert!(w.saves().is_none() && w.says_it(WHY), "{:?}", w.texts());
    w.button(SETTINGS);
    assert_eq!(w.typed_in(TOLD), long);
    assert!(w.says_it(WHY));
    // the text of another room does not take its place
    w.rooms(RoomNews::In(RoomsIn::App));
    let effects = w.did();
    let both = [three(), room("r2", &["ann"])];
    w.answer(call(&effects, "query rooms"), Ok(&rooms(&both)));
    w.act(Action::OpenRoom { room: "r2".into() });
    w.settle();
    w.button(SETTINGS);
    assert_eq!(w.typed_in(TOLD), "");
    w.fills(TOLD, "ตอบสั้น");
    w.act(Action::OpenRoom { room: ROOM.into() });
    w.settle();
    w.button(SETTINGS);
    assert_eq!(w.typed_in(TOLD), long);
}

#[test]
fn what_is_typed_in_the_settings_is_kept_when_the_app_is_quit() {
    let mut w = seen(&three(), &[]);
    w.button(SETTINGS);
    w.did();
    w.fills("คำอธิบายห้อง", "ปิดยอด");
    w.act(Action::AskQuit);
    assert_eq!(w.saves().unwrap().1.rules.title.as_deref(), Some("ปิดยอด"));
}

/// It would bring the old settings back, and the next change would be made to those.
#[test]
fn an_answer_from_before_a_change_is_not_taken() {
    let mut d = opened(three(), &[]);
    let effects = d.act(Action::LoadRoom { room: ROOM.into() });
    let before = call(&effects, "query room r1");
    let mut new = three();
    new.name = "ยอดขาย".into();
    let effects = d.act(Action::SaveRoom {
        id: Some(ROOM.into()),
        save: RoomSave {
            name: new.name.clone(),
            folder: FOLDER.into(),
            agents: new.agents.clone(),
            lead: "ann".into(),
            rules: RoomChange::default(),
        },
    });
    let saves = effects.iter().find_map(|effect| match effect {
        Effect::Call {
            call,
            what: waja_app::port::Call::SaveRoom { .. },
            ..
        } => Some(*call),
        _ => None,
    });
    let effects = d.answer(saves.unwrap(), Ok(&told(&new, &[], false)));
    d.answer(before, Ok(&told(&three(), &[], false)));
    assert_eq!(d.shell.room(ROOM).unwrap().item.name, "ยอดขาย");
    d.answer(call(&effects, "query room r1"), Ok(&told(&new, &[], false)));
    assert_eq!(d.shell.room(ROOM).unwrap().item.name, "ยอดขาย");
}

/// Changes nothing but this.
fn only(save: &RoomSave, rules: RoomChange) {
    let wanted = RoomSave {
        name: "ห้อง r1".into(),
        folder: FOLDER.into(),
        agents: three().agents,
        lead: "ann".into(),
        rules,
    };
    assert_eq!(*save, wanted);
}

#[test]
fn what_a_room_is_for_and_its_instructions_are_kept_when_the_keyboard_leaves() {
    const TITLE: &str = "คำอธิบายห้อง";
    const TOLD: &str = "คำสั่งของห้อง";
    let mut w = seen(&three(), &[]);
    w.button(SETTINGS);
    w.did();
    w.fills(TITLE, "ปิดยอดก่อนวันที่ห้า");
    w.press("textbox", TOLD);
    let (number, save) = w.saves().unwrap();
    let title = Some("ปิดยอดก่อนวันที่ห้า".to_string());
    only(
        &save,
        RoomChange {
            title,
            ..RoomChange::default()
        },
    );
    w.keeps(number, &save);
    // Enter begins a line there
    w.types_anywhere("ตอบสั้น");
    w.key(Key::Enter);
    w.types_anywhere("เป็นภาษาไทย");
    assert!(w.saves().is_none(), "not while it is typed");
    w.press("textbox", "ข้อความถึงห้อง");
    let (number, save) = w.saves().unwrap();
    let instructions = Some("ตอบสั้น\nเป็นภาษาไทย".to_string());
    only(
        &save,
        RoomChange {
            instructions,
            ..RoomChange::default()
        },
    );
    w.keeps(number, &save);
    // what is too long stays there and is not sent
    w.fills(TOLD, &"ก".repeat(2731));
    w.press("textbox", TITLE);
    assert!(w.saves().is_none());
    assert!(w.says_it("คำสั่งของห้องยาวเกิน 8 KB"), "{:?}", w.texts());
    w.fills(TITLE, &"ก".repeat(81));
    w.key(Key::Enter);
    assert!(w.saves().is_none());
    assert!(w.says_it("คำอธิบายยาวเกิน 80 ตัวอักษร"));
    // closing the pane keeps what can be kept
    w.fills(TITLE, "ปิดยอด");
    w.button("ปิดแผง");
    assert_eq!(w.saves().unwrap().1.rules.title.as_deref(), Some("ปิดยอด"));
    assert!(w.rt.find("room-title").is_some(), "it stands in the head");
}

#[test]
fn how_the_agents_work_together_is_chosen_and_kept_at_once() {
    let mut w = seen(&three(), &[]);
    w.button(SETTINGS);
    w.did();
    w.button("ไปต่อด้วยสิ่งที่มี · เมื่อเอเจนต์ไม่ตอบ");
    w.press("menuitemradio", "รอฉัน");
    let (number, save) = w.saves().unwrap();
    let no_reply = Some(NoReply::Wait);
    only(
        &save,
        RoomChange {
            no_reply,
            ..RoomChange::default()
        },
    );
    // the next choice does not wait for the answer, and is not lost
    w.button("4 (ค่าเริ่มต้น) · ทำพร้อมกัน");
    w.press("menuitemradio", "2");
    assert!(w.saves().is_none(), "one after the other");
    assert!(w.has_button("2 · ทำพร้อมกัน"));
    w.keeps(number, &save);
    let (number, save) = w.saves().unwrap();
    assert_eq!((save.rules.at_once, save.rules.no_reply), (Some(2), None));
    w.keeps(number, &save);
    w.button("12 (ค่าเริ่มต้น) · ส่งต่องานต่อคำขอ");
    w.press("menuitemradio", "24");
    let (number, save) = w.saves().unwrap();
    assert_eq!(save.rules.handoffs, Some(24));
    // one that is refused is as it was, with why
    w.answer(number, Err("The disk is full"));
    w.settle();
    assert!(w.says_it("The disk is full"), "{:?}", w.texts());
    assert!(w.has_button("12 (ค่าเริ่มต้น) · ส่งต่องานต่อคำขอ"));
    assert!(w.has_button("รอฉัน · เมื่อเอเจนต์ไม่ตอบ"));
}

#[test]
fn a_room_has_a_face_of_its_own_or_those_of_its_members() {
    let mut w = seen(&three(), &[]);
    w.button(SETTINGS);
    w.did();
    assert!(!w.has("radiogroup", "ตัวละคร"));
    w.button("เปลี่ยนรูปของห้อง");
    w.press("radio", "จิ้งจอก");
    let (number, save) = w.saves().unwrap();
    let look = save.rules.look.clone().unwrap().unwrap();
    assert_eq!(look.face, "fox");
    assert!(!look.color.is_empty(), "a colour comes with it");
    w.keeps(number, &save);
    w.press("radio", "ส้ม");
    let (number, save) = w.saves().unwrap();
    let look = save.rules.look.clone().unwrap().unwrap();
    assert_eq!((look.face.as_str(), look.color.as_str()), ("fox", "orange"));
    w.keeps(number, &save);
    w.button("ใช้ใบหน้าของสมาชิก");
    let (_, save) = w.saves().unwrap();
    assert_eq!(save.rules.look, Some(None));
}

#[test]
fn folders_are_added_and_taken_out_on_a_page_of_their_own() {
    let mut w = seen(&three(), &[]);
    w.button(SETTINGS);
    w.did();
    w.opens_folders();
    assert!(!w.has("textbox", "ชื่อห้อง"));
    for (chosen, kept) in [("/data/เป้า", true), ("/data/เป้า", false), (FOLDER, false)] {
        w.button("เพิ่มโฟลเดอร์");
        w.rt.resolve_file_dialog(Some(chosen.into())).unwrap();
        w.settle();
        let Some((number, save)) = w.saves() else {
            assert!(!kept, "{chosen}");
            assert!(w.says_it("โฟลเดอร์นี้อยู่ในห้องแล้ว"));
            continue;
        };
        assert!(kept, "{chosen}");
        assert_eq!(save.rules.folders, Some(vec![chosen.to_string()]));
        w.keeps(number, &save);
    }
    w.button("นำโฟลเดอร์ เป้า ออก");
    let (_, save) = w.saves().unwrap();
    assert_eq!(save.rules.folders, Some(vec![]));
    // Escape goes one page back, and then out
    w.key(Key::Escape);
    w.settle();
    assert!(w.sees_settings() && w.has("textbox", "ชื่อห้อง"));
    w.key(Key::Escape);
    w.settle();
    assert!(!w.sees_settings());
}

#[test]
fn a_keeper_from_before_is_told_of_where_it_matters() {
    let mut w = seen(&three(), &[]);
    let says = "ตัวดูแลงานที่เปิดอยู่เป็นรุ่นเก่า ค่าเหล่านี้มีผลหลังเปิด Waja ใหม่";
    w.button(SETTINGS);
    assert!(!w.says_it(says));
    w.rooms(RoomNews::In(RoomsIn::OldKeeper));
    assert!(w.says_it(says), "{:?}", w.texts());
}

#[test]
fn the_user_says_what_comes_of_an_agent_that_has_not_answered() {
    let mut w = seen(&three(), &[]);
    let waits = RoomNow {
        silent: vec!["ben".into()],
        ..now(vec![])
    };
    w.rooms(RoomNews::Now(vec![waits]));
    w.ordered();
    assert!(w.says_it("เบน ไม่ได้ตอบ"), "{:?}", w.texts());
    assert!(!w.has_button("ทำต่อ"));
    assert!(w.has_button("หยุดห้อง"), "it need not be answered first");
    w.button(words::AGAIN);
    assert_eq!(w.ordered(), ["ask ben again in r1"]);
    w.button("ไปต่อโดยไม่รอ");
    assert_eq!(w.ordered(), ["go on without ben in r1"]);
    w.rooms(RoomNews::Now(vec![now(vec![works("ann")])]));
    assert!(!w.says_it("เบน ไม่ได้ตอบ"));
}

#[test]
fn a_narrow_window_shows_the_settings_alone_with_a_way_back() {
    let mut w = seen_at((720., 780.), &three(), &[]);
    w.button(SETTINGS);
    assert!(w.sees_settings());
    assert!(!w.has("textbox", "ข้อความถึงห้อง"));
    w.button("กลับไปที่ห้อง");
    assert!(!w.sees_settings());
    assert!(w.has("textbox", "ข้อความถึงห้อง"));
}

/// The chats of a room work in its folder, so that stays.
#[test]
fn the_settings_show_the_folder_and_can_delete_the_room() {
    let mut w = seen(&three(), &[]);
    w.button(SETTINGS);
    assert!(!w.has_button(words::CHOOSE_FOLDER));
    w.opens_folders();
    assert!(w.says_it("เปลี่ยนโฟลเดอร์ของห้องที่สร้างแล้วไม่ได้"));
    w.button("กลับไปที่ตั้งค่าห้อง");
    w.down_the_settings();
    w.button("ลบห้อง");
    assert!(w.has("alertdialog", "ลบห้อง ห้อง r1?"));
}

const RENEW: &str = "เริ่มบทสนทนาใหม่";
const COMPACT: &str = "ย่อบริบท";
const CLEAR: &str = "ลบประวัติ";

impl Window {
    /// Whether these buttons can be pressed now.
    fn can(&mut self, names: [&str; 3]) -> [bool; 3] {
        let tree = self.rt.accessibility_tree();
        names.map(|name| {
            let is = |node: &&rune::a11y::Node| node.role() == Role::Button && node.label() == Some(name);
            let node = tree.nodes.iter().map(|(_, node)| node).find(is);
            !node.unwrap_or_else(|| panic!("no button {name}")).is_disabled()
        })
    }
}

#[test]
fn the_history_of_a_room_is_in_its_settings() {
    let mut w = with_thread(WIDE);
    w.button(SETTINGS);
    w.down_the_settings();
    w.ordered();
    let all = [RENEW, COMPACT, CLEAR];
    assert_eq!(w.can(all), [true; 3]);
    w.button(RENEW);
    assert_eq!(w.ordered(), ["new conversation in r1"]);
    assert_eq!(w.can(all), [false; 3], "until it is answered");
    w.rooms(RoomNews::Changed { room: ROOM.into() });
    let room = w.rt.state.shell.room(ROOM).unwrap();
    let (item, lines) = (over(room.item), room.lines.to_vec());
    let effects = w.did();
    w.answer(call(&effects, "query room r1"), Ok(&told(&item, &lines, false)));
    w.settle();
    assert!(w.says_it("บทสนทนาใหม่เริ่มตรงนี้"), "{:?}", w.texts());
    assert!(
        !w.has("button", "เริ่มเธรดจากข้อความนี้"),
        "nothing begins from what is over"
    );
    assert_eq!(w.can(all), [false, false, true], "nothing new was said");
    w.rooms(RoomNews::Line {
        room: ROOM.into(),
        line: line(4, "", &["ann"], "ใหม่"),
    });
    w.button(COMPACT);
    assert_eq!(w.ordered(), ["compact r1"]);
    w.rooms(RoomNews::Now(vec![RoomNow {
        compacts: Some((1, 2)),
        ..now(vec![])
    }]));
    assert!(w.says_it("เสร็จ 1 จาก 2") && !w.has_button(COMPACT), "{:?}", w.texts());
    w.rooms(RoomNews::Now(vec![now(vec![works("ann")])]));
    assert_eq!(w.can(all), [false; 3]);
    assert!(w.says_it("ห้องกำลังทำงาน หยุดห้องก่อนจึงจะใช้ปุ่มเหล่านี้ได้"));
}

#[test]
fn what_was_said_is_deleted_only_after_a_question() {
    let mut w = with_thread(WIDE);
    w.button(SETTINGS);
    w.down_the_settings();
    w.ordered();
    w.button(CLEAR);
    assert!(w.has("alertdialog", "ลบประวัติของห้อง ห้อง r1?"));
    for says in [
        "ข้อความในห้องและบทสนทนาของเอเจนต์ถูกลบถาวร กู้คืนไม่ได้",
        "ห้อง ค่าที่ตั้งไว้ ความจำ งานตามเวลา สมาชิก และไฟล์ในโฟลเดอร์งานยังอยู่",
        "เธรดของห้อง 1 เธรดถูกลบด้วย",
        "คำสั่งที่ค้างในเทอร์มินัลของห้องนี้จะหยุด",
    ] {
        assert!(w.says_it(says), "{says}: {:?}", w.texts());
    }
    assert!(w.ordered().is_empty());
    // somebody has begun to work meanwhile
    w.rooms(RoomNews::Now(vec![now(vec![works("ann")])]));
    assert!(!w.has("alertdialog", "ลบประวัติของห้อง ห้อง r1?"));
    w.rooms(RoomNews::Now(vec![]));
    w.wait(1.0);
    w.tap("clear-room");
    assert_eq!(w.ordered(), ["delete what was said in r1"]);
}

#[test]
fn a_member_leads_to_its_page() {
    let mut w = seen(&three(), &[]);
    w.button(MEMBERS);
    w.did();
    w.button("เบน");
    assert!(brief(&w.did()).contains(&"query agent ben".to_string()));
    assert!(!w.sees_settings());
}

#[test]
fn a_room_is_deleted_only_after_a_question() {
    let mut w = seen(&three(), &[]);
    w.button("เมนูของห้อง");
    w.press("menuitem", "ลบห้อง");
    assert!(w.has("alertdialog", "ลบห้อง ห้อง r1?"));
    assert!(w.says_it("บทสนทนาของเอเจนต์ในห้องและเธรดถูกลบด้วย ไฟล์ในโฟลเดอร์งานไม่ถูกแตะ"));
    w.wait(1.0);
    w.button("ลบห้อง");
    assert_eq!(w.ordered(), ["close room r1"]);
}

/// The threads of a chat are conversations of their own, and they go with it.
#[test]
fn whoever_deletes_a_chat_is_told_of_its_threads() {
    let done = |chat: &str| ThreadItem {
        state: ThreadState::Done,
        ..thread(chat, "เทียบยอด", "ben", 2)
    };
    let items = [asks("ดูยอด"), says("ยังไม่หัก")];
    let asks_it = |w: &mut Window| {
        w.button(words::CHAT_MENU);
        w.press("menuitem", words::DELETE);
        w.wait(1.0);
    };
    let (mut w, _) = chat_window(WIDE, Some("ann"), vec![done("t-1"), done("t-2")], &items);
    asks_it(&mut w);
    assert!(w.says_it("เธรด 2 รายการของแชทนี้ถูกลบด้วย"), "{:?}", w.texts());
    w.button(words::DELETE);
    assert_eq!(brief(&w.did()), ["delete p1"]);
    // one without threads says nothing of them
    let (mut w, _) = chat_window(WIDE, Some("ann"), vec![], &items);
    asks_it(&mut w);
    assert!(
        w.says_it(words::DELETE_MEANS) && !w.says_it("ถูกลบด้วย"),
        "{:?}",
        w.texts()
    );
    // and one in which a thread works is not deleted now
    let (mut w, _) = chat_window(WIDE, Some("ann"), vec![done("t-1")], &items);
    w.on(Event::Tied(Tied {
        tie: Tie::Kept,
        held: vec![held_apart(9, "ben", THREAD, "p1")],
    }));
    let slot =
        w.rt.state
            .shell
            .chats()
            .iter()
            .find(|chat| chat.parent.is_some())
            .unwrap()
            .slot;
    w.says(slot, &SESSION.replace("c-ann", THREAD).replace("ann", "ben"));
    w.says(slot, TURN);
    let what = Incoming::Caught { worked: Some(1.0) };
    w.on(Event::Incoming { slot, what });
    w.did();
    asks_it(&mut w);
    assert!(w.says_it("หยุดงานในเธรดของแชทนี้ก่อนลบ"), "{:?}", w.texts());
    w.button(words::DELETE);
    assert!(!brief(&w.did()).contains(&"delete p1".to_string()));
}

/// An update does not throw away what was typed for a room.
#[test]
fn an_update_waits_for_what_is_typed_in_a_room() {
    let waits = "รอให้งานจบ ปิดเทอร์มินัล และส่งหรือล้างข้อความร่างก่อนอัปเดต";
    let updates = |w: &mut Window| {
        w.rt.update(|s, tx| s.update_ready(Box::new(|| panic!("what was typed is lost")), tx));
        w.settle();
        w.rt.update(|s, _| assert!(!s.shell.ends()));
        assert!(w.says_it(waits), "{:?}", w.texts());
    };
    let mut w = seen(&three(), &[line(1, "ann", &[], "ยอดนี้ยังไม่หักคืน")]);
    w.types_anywhere("อีกอย่าง");
    updates(&mut w);
    // what stands in a form that is open
    let mut w = seen(&three(), &[]);
    w.button("สร้างห้อง");
    w.fills("ชื่อห้อง", "ยอดขาย");
    updates(&mut w);
    let mut w = seen(&three(), &[line(1, "ann", &[], "ยอดนี้ยังไม่หักคืน")]);
    w.button("เริ่มเธรด");
    w.fills("โจทย์", "หักคืนให้ด้วย");
    updates(&mut w);
}

/// The rooms stand above the projects. A mark tells that somebody wrote there, or that one waits.
#[test]
fn the_rooms_are_in_the_list_beside_the_page() {
    let mut w = seen(&three(), &[line(1, "", &["ann"], "หนึ่ง")]);
    let effects = {
        w.on(Event::Rooms(RoomNews::In(RoomsIn::Keeper)));
        w.did()
    };
    let other = RoomItem {
        name: "เว็บจองโต๊ะ".into(),
        ..room("r2", &["ben"])
    };
    w.answer(call(&effects, "query rooms"), Ok(&rooms(&[three(), other])));
    w.settle();
    assert!(w.place("ห้อง")[1] < w.place("โปรเจกต์")[1]);
    let options = |w: &Window| -> Vec<(String, bool)> {
        let all = w.all().into_iter().filter(|e| e.role == "option");
        let rooms = all.filter(|e| e.key.as_ref().is_some_and(|key| key.starts_with("open-room-")));
        rooms
            .filter_map(|e| Some((e.accessible_name?, e.item_selected)))
            .collect()
    };
    let shown = |name: &str, selected| (name.to_string(), selected);
    assert_eq!(options(&w), [shown("ห้อง r1", true), shown("เว็บจองโต๊ะ", false)]);
    w.rooms(RoomNews::Line {
        room: "r2".into(),
        line: line(1, "ben", &[], "เสร็จแล้ว"),
    });
    assert_eq!(options(&w)[0].0, "เว็บจองโต๊ะ มีบรรทัดใหม่", "the newest is the first");
    // what is said in the one that is seen is no news
    w.rooms(RoomNews::Line {
        room: ROOM.into(),
        line: line(2, "ann", &[], "สอง"),
    });
    assert_eq!(options(&w)[0].0, "ห้อง r1");
    // but in a window that is closed nobody sees it
    w.hidden.set(true);
    w.rooms(RoomNews::Line {
        room: ROOM.into(),
        line: line(3, "ann", &[], "สาม"),
    });
    assert_eq!(options(&w)[0].0, "ห้อง r1 มีบรรทัดใหม่");
    w.hidden.set(false);
    w.settle();
    assert_eq!(options(&w)[0].0, "ห้อง r1");
    w.press("option", "เว็บจองโต๊ะ มีบรรทัดใหม่");
    assert_eq!(options(&w), [shown("ห้อง r1", false), shown("เว็บจองโต๊ะ", true)]);
    w.member_works(7, "ann", ASK);
    assert_eq!(options(&w)[0].0, "ห้อง r1 รอคุณตอบ");
    w.act(Action::Page(Page::Chat));
    w.settle();
    assert_eq!(options(&w)[1].0, "เว็บจองโต๊ะ", "it was read");
}

/// The page has no room for the list of chats beside it, and everything can be done all the same.
#[test]
fn a_narrow_window_has_the_whole_room() {
    let lines = [line(1, "", &["ann"], "ทำ"), line(2, "ann", &[], "เสร็จ")];
    let mut w = seen_at((720., 780.), &three(), &lines);
    for button in [SETTINGS, "เมนูของห้อง", "ถึง แอน"] {
        let place =
            w.rt.find_by_role("button", button)
                .unwrap_or_else(|e| panic!("{e}"))
                .visible;
        assert!(
            place[2] > 0. && place[0] >= 0. && place[0] + place[2] <= 720.,
            "{button} {place:?}"
        );
    }
    w.types_anywhere("ต่อเลย");
    w.key(Key::Enter);
    assert_eq!(w.ordered(), ["say in r1 to ann: ต่อเลย"]);
    w.button(words::ALL_CHATS);
    assert!(w.has("option", "ห้อง r1"), "the rooms are in the list there too");
    w.press("option", "ห้อง r1");
    assert!(w.has("textbox", "ข้อความถึงห้อง"));
}

#[test]
fn text_of_a_room_stays_while_another_page_is_shown() {
    let mut w = seen(&three(), &[]);
    w.types_anywhere("ยังไม่ส่ง");
    w.act(Action::Page(Page::Chat));
    w.settle();
    assert!(!w.has("textbox", "ข้อความถึงห้อง"));
    w.press("option", "ห้อง r1");
    assert_eq!(w.written(), "ยังไม่ส่ง");
    assert!(w.focused().contains(FIELD), "{}", w.focused());
}

/// The head of the projects is where the first pin is made, also when the rooms stand above it.
#[test]
fn a_chat_is_pinned_and_let_go_again_below_the_rooms() {
    let mut w = seen(&three(), &[]);
    sidebar_drag(&mut w, "แชทเดิม", "โปรเจกต์", false, false);
    assert!(w.says_it("ปักหมุดไว้"));
    assert!(w.place("แชทเดิม")[1] < w.place("ห้อง")[1], "the pins are above the rooms");
    sidebar_drag(&mut w, "แชทเดิม", "โปรเจกต์", true, false);
    assert!(!w.says_it("ปักหมุดไว้"));
    assert!(w.place("แชทเดิม")[1] > w.place("โปรเจกต์")[1]);
}

/// A screen reader is told what is said in the room that is seen, once, and not what goes on in the chats.
#[test]
fn what_is_said_in_the_room_is_read_out() {
    let mut w = seen(&three(), &[]);
    let slot = w.member_works(7, "ann", "");
    w.announced();
    w.says(slot, r#"{"assistant":{"text":"คิดอยู่"}}"#);
    let told = w.announced();
    assert!(told.is_empty(), "{told:?}");
    let line = line(1, "ann", &["ben"], "**เสร็จ** แล้ว");
    w.rooms(RoomNews::Line {
        room: ROOM.into(),
        line,
    });
    let told = w.announced();
    assert_eq!(w.rt.state.shell.chat(slot).unwrap().items.len(), 1);
    assert!(told.contains(&"แอน: เสร็จ แล้ว".to_string()), "{told:?}");
}

// ---- threads in the window ----

const REPLY: &str = "ตอบในเธรด";

/// What was opened, sent or ordered since this was last asked.
fn sent(effects: Vec<Effect>) -> Vec<String> {
    let goes = |effect: &Effect| matches!(effect, Effect::Room(_) | Effect::Open { .. } | Effect::Send { .. });
    brief(&effects.into_iter().filter(goes).collect::<Vec<_>>())
}

fn three_with_thread() -> RoomItem {
    RoomItem {
        threads: vec![thread(THREAD, "เทียบยอด", "ben", 1)],
        ..three()
    }
}

/// The room with a thread that ann gave to ben, which has come to something.
fn with_thread(size: (f32, f32)) -> Window {
    let lines = [
        line(1, "", &["ann"], "เทียบยอดธันวา"),
        begins(2, "ann", "ben", THREAD, "เทียบยอดกับการคืนสินค้า"),
        result(3, "ben", THREAD, None, "ยอดสุทธิครบ 12 สาขา"),
    ];
    let done = ThreadItem {
        state: ThreadState::Done,
        says: Some("ยอดสุทธิครบ 12 สาขา".into()),
        ..thread(THREAD, "เทียบยอดกับการคืนสินค้า", "ben", 2)
    };
    let item = RoomItem {
        last: 3,
        threads: vec![done],
        ..three()
    };
    seen_at(size, &item, &lines)
}

/// Opens the thread from its card. This was said there.
fn opened_thread(w: &mut Window, items: &[Item]) -> Slot {
    w.did();
    w.button("เปิดเธรด เทียบยอดกับการคืนสินค้า เสร็จแล้ว");
    let effects = w.did();
    w.answer(call(&effects, "query chat t-1"), Ok(&past(THREAD, items)));
    w.settle();
    w.rt.state.shell.open_thread().expect("a thread is open")
}

impl Window {
    /// Presses the element with this key.
    fn tap(&mut self, key: &str) {
        self.rt.click(key);
        self.settle();
    }

    /// Whether this is the one that is chosen among those that can be.
    fn picked(&mut self, name: &str) -> bool {
        checked(self, Role::RadioButton) == [name]
    }

    /// What is in the field with this name.
    fn typed_in(&mut self, name: &str) -> String {
        let tree = self.rt.accessibility_tree();
        let own = tree
            .nodes
            .iter()
            .find(|(_, node)| node.label() == Some(name) && node.value().is_some());
        let (_, node) = own.unwrap_or_else(|| panic!("no field {name}"));
        node.value().unwrap_or_default().to_owned()
    }

    /// The names of the threads in the list, each of which stands below this row.
    fn below(&self, row: &str) -> Vec<String> {
        let all = self.all().into_iter().filter(|e| e.role == "option");
        let below = all.skip_while(|e| e.key.as_deref() != Some(row)).skip(1);
        let own = below.take_while(|e| e.key.as_deref().is_some_and(|key| key.starts_with("open-thread-")));
        own.filter_map(|e| e.accessible_name).collect()
    }
}

/// The form is about the line, and the thread opens beside the board as soon as it is there.
#[test]
fn a_thread_begins_from_a_line_and_opens_beside_the_room() {
    let mut w = seen(
        &three(),
        &[line(1, "", &["ann"], "เทียบยอด"), line(2, "ben", &[], "ยอดนี้ยังไม่หักคืน")],
    );
    w.did();
    w.tap("thread-from-2");
    assert!(w.has("dialog", "เริ่มเธรด"));
    assert!(w.says_it("ยอดนี้ยังไม่หักคืน"));
    assert!(w.picked("เบน"), "who wrote it");
    assert!(w.is_off("เริ่ม"), "there is no task yet");
    w.fills("เรื่อง", "เทียบยอดกับการคืนสินค้า");
    w.fills("โจทย์", "หักการคืนออกแล้วส่งยอดสุทธิ");
    w.tap("thread-to-t1");
    w.button("เริ่ม");
    assert_eq!(
        w.ordered(),
        ["thread in r1 from 2 for t1: เทียบยอดกับการคืนสินค้า: หักการคืนออกแล้วส่งยอดสุทธิ"]
    );
    assert!(w.has("dialog", "เริ่มเธรด"), "until it is there");
    w.rooms(RoomNews::Line {
        room: ROOM.into(),
        line: begins(3, "", "t1", THREAD, "เทียบยอดกับการคืนสินค้า"),
    });
    w.rooms(RoomNews::ThreadBegan {
        room: Some(ROOM.into()),
        chat: None,
        thread: THREAD.into(),
    });
    assert!(!w.has("dialog", "เริ่มเธรด"));
    assert!(
        w.has("textbox", REPLY) && w.has("textbox", "ข้อความถึงห้อง"),
        "both are there"
    );
    assert!(w.has("heading", "เทียบยอดกับการคืนสินค้า"));
    assert!(w.says_it("โจทย์จากคุณ"), "{:?}", w.texts());
    assert!(w.says_it("เสร็จแล้วส่งผลกลับเข้าห้อง ข้อความในเธรดไม่ไปรบกวนตัวอื่น"));
    w.button("ปิดเธรด");
    assert!(!w.has("textbox", REPLY));
}

/// What the user wrote is for the one that answers when nobody is called.
#[test]
fn a_thread_from_what_the_user_wrote_is_for_the_lead_and_one_that_is_refused_stays() {
    let led = RoomItem {
        lead: Some("t1".into()),
        ..three()
    };
    let mut w = seen(&led, &[line(1, "", &["ben"], "เทียบยอด")]);
    w.tap("thread-from-1");
    assert!(w.picked("นักแปล"));
    w.fills("โจทย์", "ทำเลย");
    w.did();
    w.button("เริ่ม");
    assert_eq!(w.ordered(), ["thread in r1 from 1 for t1: เทียบยอด: ทำเลย"]);
    w.rooms(RoomNews::Refused {
        room: Some(ROOM.into()),
        text: "The disk is full".into(),
    });
    assert!(w.has("dialog", "เริ่มเธรด") && w.says_it("The disk is full"));
    assert_eq!(w.typed_in("โจทย์"), "ทำเลย");
}

#[test]
fn a_card_tells_how_its_thread_stands() {
    let states = [
        (ThreadState::Open, None, Some(Doing::Works), "กำลังทำ"),
        (ThreadState::Open, None, Some(Doing::Waits), "รอคุณ"),
        (ThreadState::Done, Some("ครบ 12 สาขา"), None, "เสร็จแล้ว"),
        (ThreadState::Failed, Some("โมเดลไม่ตอบ"), None, "ไม่สำเร็จ"),
        (ThreadState::Stopped, None, None, "หยุดแล้ว"),
        // nobody works on it, and it came to nothing
        (ThreadState::Open, None, None, "หยุดแล้ว"),
    ];
    for (state, says, doing, word) in states {
        let item = RoomItem {
            threads: vec![ThreadItem {
                state,
                says: says.map(Into::into),
                ..thread(THREAD, "เทียบยอด", "ben", 1)
            }],
            ..three()
        };
        let mut w = seen(&item, &[begins(1, "ann", "ben", THREAD, "เทียบยอด")]);
        if let Some(doing) = doing {
            w.rooms(RoomNews::Now(vec![now(vec![in_thread("ben", THREAD, doing)])]));
        }
        assert!(
            w.has_button(&format!("เปิดเธรด เทียบยอด {word}")),
            "{word}: {:?}",
            w.texts()
        );
        assert!(w.says_it(word), "{word}: {:?}", w.texts());
        // what it came to, or else what it is to do
        assert!(w.says_it(says.unwrap_or("โจทย์ของ เทียบยอด")), "{word}: {:?}", w.texts());
    }
}

#[test]
fn an_answer_in_a_thread_goes_to_its_chat_and_not_to_the_room() {
    let mut w = with_thread(WIDE);
    let heard = Item::Heard {
        from: Some("ann".into()),
        text: "หักการคืนออก".into(),
    };
    let slot = opened_thread(&mut w, &[heard, says("ยอดสุทธิครบ 12 สาขา")]);
    assert!(w.has("group", "โจทย์ที่ได้รับจาก @แอน"), "{:?}", w.texts());
    w.press("textbox", REPLY);
    w.types_anywhere("แยกตามภาคด้วย");
    assert_eq!(w.rt.state.shell.draft(Some(slot)), "แยกตามภาคด้วย");
    assert_eq!(w.written(), "", "the field of the room is another one");
    w.key(Key::Enter);
    assert_eq!(
        sent(w.did()),
        [format!("open {THREAD} in {FOLDER}"), "message แยกตามภาคด้วย".into()]
    );
    assert!(w.focused().contains("thread-message"), "{}", w.focused());
    w.press("textbox", "ข้อความถึงห้อง");
    w.types_anywhere("ขอบคุณ");
    w.key(Key::Enter);
    assert_eq!(sent(w.did()), ["say in r1 to ann: ขอบคุณ"]);
}

#[test]
fn a_thread_that_waits_for_the_files_says_for_whom() {
    let mut w = seen(&three_with_thread(), &[begins(1, "", "ben", THREAD, "เทียบยอด")]);
    let queued = AgentNow {
        behind: Some("ann".into()),
        ..in_thread("ben", THREAD, Doing::Queued)
    };
    w.rooms(RoomNews::Now(vec![now(vec![queued])]));
    w.did();
    w.button("เปิดเธรด เทียบยอด กำลังทำ");
    let effects = w.did();
    w.answer(call(&effects, "query chat t-1"), Ok(&past(THREAD, &[])));
    w.settle();
    assert!(w.says_it("รอ แอน ทำไฟล์เสร็จ"), "{:?}", w.texts());
    // it has no past yet, and what it is to do is on the board
    assert!(
        w.says_it("โจทย์จากคุณ") && w.says_it("โจทย์ของ เทียบยอด"),
        "{:?}",
        w.texts()
    );
}

#[test]
fn a_question_in_a_thread_is_in_what_waits_for_you() {
    let mut w = seen(&three_with_thread(), &[begins(1, "ann", "ben", THREAD, "เทียบยอด")]);
    let held = vec![held_thread(9, "ben", THREAD)];
    w.on(Event::Tied(Tied { tie: Tie::Kept, held }));
    let effects = w.did();
    w.answer(call(&effects, "query chat t-1"), Ok(&past(THREAD, &[])));
    let slot = w.rt.state.shell.chats().iter().find(|chat| chat.thread).unwrap().slot;
    w.says(slot, &SESSION.replace("c-ann", THREAD).replace("ann", "ben"));
    w.says(slot, TURN);
    let what = Incoming::Caught { worked: Some(1.0) };
    w.on(Event::Incoming { slot, what });
    w.says(slot, ASK);
    assert!(w.has_button("เปิดเธรด เทียบยอด รอคุณ"), "{:?}", w.texts());
    assert!(!w.has_button(words::ALLOW_ONCE), "it is asked in the thread");
    w.act(Action::Page(Page::Needs));
    w.settle();
    w.button("เทียบยอด");
    let shell = &w.rt.state.shell;
    assert_eq!((shell.open_room(), shell.open_thread()), (Some(ROOM), Some(slot)));
    w.wait(1.0);
    w.did();
    w.button(words::ALLOW_ONCE);
    assert_eq!(sent(w.did()), ["answer 4 Once"]);
}

#[test]
fn only_threads_that_go_on_stand_in_the_side() {
    let done = ThreadItem {
        state: ThreadState::Done,
        ..thread("t-2", "ทำกราฟ", "ann", 2)
    };
    let item = RoomItem {
        threads: vec![thread(THREAD, "เทียบยอด", "ben", 1), done],
        ..three()
    };
    const ROW: &str = "open-room-r1";
    let mut w = seen(&item, &[]);
    assert!(w.below(ROW).is_empty());
    let doing = |doing| RoomNews::Now(vec![now(vec![in_thread("ben", THREAD, doing)])]);
    w.rooms(doing(Doing::Works));
    assert_eq!(w.below(ROW), ["เธรด เทียบยอด กำลังทำ"]);
    w.rooms(doing(Doing::Waits));
    assert_eq!(w.below(ROW), ["เธรด เทียบยอด รอคุณ"]);
    w.act(Action::Page(Page::Needs));
    w.settle();
    w.tap("open-thread-t-1");
    assert_eq!(w.rt.state.shell.open_room(), Some(ROOM));
    assert!(w.rt.state.shell.open_thread().is_some());
    w.rooms(RoomNews::Now(vec![]));
    assert!(w.below(ROW).is_empty());
}

/// A window with the chat of an agent, in which this was said.
fn chat_window(size: (f32, f32), agent: Option<&str>, threads: Vec<ThreadItem>, items: &[Item]) -> (Window, Slot) {
    let own = ChatItem {
        agent: agent.map(Into::into),
        ..parent(threads)
    };
    let mut w = Window::new(size, vec![own]);
    w.agents(Ok(&agents(cast())));
    w.on(Event::Tied(Tied {
        tie: Tie::Kept,
        held: vec![],
    }));
    w.rooms(RoomNews::In(RoomsIn::Keeper));
    w.act(Action::Pick { chat: "p1".into() });
    let effects = w.did();
    w.answer(call(&effects, "query chat p1"), Ok(&past("p1", items)));
    w.settle();
    let slot = w.shown();
    (w, slot)
}

#[test]
fn a_thread_of_a_chat_has_its_card_there_and_opens_beside_it() {
    let done = ThreadItem {
        state: ThreadState::Done,
        says: Some("ครบ 12 สาขา".into()),
        ..thread(THREAD, "เทียบยอด", "ben", 2)
    };
    let items = [asks("ดูยอด"), says("ยังไม่หัก"), Item::Thread(done.clone())];
    let (mut w, slot) = chat_window(WIDE, Some("ann"), vec![done], &items);
    assert!(w.says_it("ครบ 12 สาขา"));
    w.button("เปิดเธรด เทียบยอด เสร็จแล้ว");
    let effects = w.did();
    let task = Item::Heard {
        from: None,
        text: "หักคืน".into(),
    };
    w.answer(
        call(&effects, "query chat t-1"),
        Ok(&past(THREAD, &[task, says("ครบ 12 สาขา")])),
    );
    w.settle();
    assert_eq!(w.shown(), slot);
    assert!(w.has("textbox", REPLY) && w.has("textbox", words::MESSAGE));
    assert!(w.says_it("โจทย์จากคุณ") && w.says_it("เสร็จแล้วส่งผลกลับเข้าแชท"));
    // a file that is opened now covers the thread, which is there again behind it
    w.button("ไฟล์และเบราว์เซอร์");
    assert!(!w.has("textbox", REPLY));
    w.key(Key::Escape); // out of the field
    w.key(Key::Escape);
    assert!(w.has("textbox", REPLY), "it closes what is seen: {:?}", w.texts());
    w.button("ไฟล์และเบราว์เซอร์");
    w.button("ปิดแผง");
    assert!(w.has("textbox", REPLY));
    // and a thread that is opened behind the panel comes before it
    w.button("ไฟล์และเบราว์เซอร์");
    w.button("เปิดเธรด เทียบยอด เสร็จแล้ว");
    assert!(w.has("textbox", REPLY));
    // what is said there is read out as long as nothing covers it
    let slot = w.rt.state.shell.open_thread().unwrap();
    w.says(slot, &SESSION.replace("c-ann", THREAD).replace("ann", "ben"));
    w.says(slot, TURN);
    let says = |w: &mut Window, text: &str| {
        w.announced();
        w.says(slot, &format!(r#"{{"assistant":{{"text":"{text}"}}}}"#));
        w.announced().iter().any(|told| told.contains(text))
    };
    assert!(says(&mut w, "อ่านไฟล์แล้ว"));
    w.button("ไฟล์และเบราว์เซอร์");
    assert!(!says(&mut w, "เขียนไฟล์แล้ว"));
}

/// It is heard like the chat in the window, as long as it is seen.
#[test]
fn what_is_said_in_an_open_thread_is_read_out() {
    let mut w = seen(&three_with_thread(), &[begins(1, "ann", "ben", THREAD, "เทียบยอด")]);
    let held = vec![held_thread(9, "ben", THREAD)];
    w.on(Event::Tied(Tied { tie: Tie::Kept, held }));
    let effects = w.did();
    w.answer(call(&effects, "query chat t-1"), Ok(&past(THREAD, &[])));
    let slot = w.rt.state.shell.chats().iter().find(|chat| chat.thread).unwrap().slot;
    w.says(slot, &SESSION.replace("c-ann", THREAD).replace("ann", "ben"));
    w.says(slot, TURN);
    let what = Incoming::Caught { worked: Some(1.0) };
    w.on(Event::Incoming { slot, what });
    w.settle();
    w.announced();
    w.says(slot, r#"{"assistant":{"text":"อ่านไฟล์แล้ว"}}"#);
    let told = w.announced();
    assert!(!told.iter().any(|told| told.contains("อ่านไฟล์แล้ว")), "{told:?}");
    w.button("เปิดเธรด เทียบยอด กำลังทำ");
    w.announced();
    w.says(slot, r#"{"assistant":{"text":"ยอดสุทธิครบ"}}"#);
    let told = w.announced();
    assert!(told.iter().any(|told| told.contains("ยอดสุทธิครบ")), "{told:?}");
}

#[test]
fn a_chat_of_waja_and_a_thread_begin_no_thread() {
    let items = [asks("ดูยอด"), says("ยังไม่หัก")];
    let (w, _) = chat_window(WIDE, None, vec![], &items);
    assert!(!w.has_button("เริ่มเธรด"));
    let (mut w, _) = chat_window(WIDE, Some("ann"), vec![], &items);
    let count = |w: &Window| {
        w.all()
            .into_iter()
            .filter(|e| e.accessible_name.as_deref() == Some("เริ่มเธรด"))
            .count()
    };
    assert_eq!(count(&w), 2, "one for each message");
    w.did();
    w.tap("thread-from-answer-1");
    assert!(w.picked("แอน"));
    w.fills("โจทย์", "ทำเลย");
    w.button("เริ่ม");
    assert_eq!(
        w.ordered(),
        ["thread in chat p1 from \"ยังไม่หัก\" for ann: ยังไม่หัก: ทำเลย"]
    );
    let mut w = with_thread(WIDE);
    let before = count(&w);
    opened_thread(&mut w, &[asks("ต่อ"), says("ได้")]);
    assert_eq!(count(&w), before, "none in the thread");
}

/// There is no room for both.
#[test]
fn a_narrow_window_shows_the_thread_alone() {
    let mut w = with_thread((720., 780.));
    opened_thread(&mut w, &[says("ยอดสุทธิครบ 12 สาขา")]);
    assert!(w.has("textbox", REPLY) && !w.has("textbox", "ข้อความถึงห้อง"));
    w.button("กลับไปที่ห้อง");
    assert!(!w.has("textbox", REPLY) && w.has("textbox", "ข้อความถึงห้อง"));
    // Escape leads back too
    w.button("เปิดเธรด เทียบยอดกับการคืนสินค้า เสร็จแล้ว");
    assert!(w.has("textbox", REPLY));
    w.key(Key::Escape); // out of the field, as in a chat
    assert!(w.has("textbox", REPLY));
    w.key(Key::Escape);
    assert!(!w.has("textbox", REPLY));
}

// ---- the team of an agent, with what was said beside it ----

const TEAM: &str = r#"{"step":{"id":3,"state":"running","tool":"delegate","text":"L1 · developer"}}
    {"agent":{"id":3,"depth":1,"limit":32,"phase":"start","agent":"developer","role":"นักพัฒนา","task":"เขียนตัวกรอง"}}"#;

/// Who works for the room has nobody else to answer to: what was said stands on the board of the room.
#[test]
fn a_team_in_a_room_shows_the_board_of_the_room() {
    let lines = [
        line(1, "", &["ann"], "เทียบยอดธันวา"),
        line(2, "ann", &["ben"], "หักการคืนแล้วหรือยัง"),
    ];
    let mut w = seen(&three(), &lines);
    w.member_works(7, "ann", TEAM);
    w.button("Swarm Dashboard");
    assert!(w.says_it("เขียนตัวกรอง"), "it is about the team of ann: {:?}", w.texts());
    w.button("กระดาน");
    assert!(w.says_it("หักการคืนแล้วหรือยัง") && w.says_it("เทียบยอดธันวา"));
    assert!(w.says_it("ถาม ปลุกคนรับให้ตอบ") && w.says_it("แจ้งไว้ อ่านในรอบถัดไป ไม่ปลุก"));
    assert!(w.says_it("ถามคนเดิมได้ 3 ครั้งต่องาน"));
    assert!(!w.says_it("มอบงานให้"), "{:?}", w.texts());
    // what is said now comes there too
    w.rooms(RoomNews::Line {
        room: ROOM.into(),
        line: line(3, "ben", &["ann"], "ยังไม่ได้หัก"),
    });
    assert!(w.says_it("ยังไม่ได้หัก"));
    assert!(!w.has_button("กลับแชท"));
    w.button("ไปที่ห้อง ห้อง r1");
    assert!(w.has("textbox", "ข้อความถึงห้อง"));
}

/// Whoever comes from a room without a team goes back to it.
#[test]
fn the_empty_dashboard_leads_back_to_the_room() {
    let mut w = seen(&three(), &[]);
    w.button("Swarm Dashboard");
    assert!(w.says_it("Dynamic Swarm") && !w.has_button("กลับแชท"), "{:?}", w.texts());
    // neither the sample nor the same button again makes it forget
    w.button("ดูตัวอย่าง 32 ตัว");
    assert!(w.has_button("ไปที่ห้อง ห้อง r1"));
    w.button("ปิดตัวอย่าง");
    w.button("Swarm Dashboard");
    w.button("ไปที่ห้อง ห้อง r1");
    assert_eq!(w.rt.state.shell.open_room(), Some(ROOM));
    assert!(w.has("textbox", "ข้อความถึงห้อง"));
}

/// The team of a chat that was open before is not that of the room.
#[test]
fn a_room_without_a_team_does_not_show_that_of_another_chat() {
    let (mut w, slot) = chat_window(WIDE, Some("ann"), vec![], &[asks("ดูยอด")]);
    w.rooms(RoomNews::In(RoomsIn::Keeper));
    let effects = w.did();
    w.answer(call(&effects, "query rooms"), Ok(&rooms(&[three()])));
    w.says(slot, &SESSION.replace("c-ann", "p1"));
    w.says(slot, TURN);
    w.says(slot, TEAM);
    w.act(Action::OpenRoom { room: ROOM.into() });
    w.settle();
    w.button("Swarm Dashboard");
    assert!(
        w.says_it("Dynamic Swarm") && !w.says_it("เขียนตัวกรอง"),
        "{:?}",
        w.texts()
    );
    assert!(w.has_button("ไปที่ห้อง ห้อง r1"));
    // a team that begins there comes by itself
    w.member_works(7, "ben", &TEAM.replace("เขียนตัวกรอง", "อ่านรายงาน"));
    assert!(w.says_it("อ่านรายงาน"), "{:?}", w.texts());
}

/// Of those that have a team the one is told of that works.
#[test]
fn the_team_that_works_is_the_one_that_is_told_of() {
    let mut w = seen(&three(), &[]);
    let done = r#"
        {"step":{"id":3,"state":"ok","output":"ครบ"}}
        {"done":{}}"#;
    let ann = w.member_works(7, "ann", TEAM);
    let ben = w.member_works(8, "ben", &TEAM.replace("เขียนตัวกรอง", "อ่านรายงาน"));
    w.says(ben, done);
    w.button("Swarm Dashboard");
    assert!(w.says_it("เขียนตัวกรอง") && !w.says_it("อ่านรายงาน"), "{:?}", w.texts());
    // whoever is in the office there goes where the work is
    w.button("Agent Office");
    let phase = r#"{"agent":{"id":3,"depth":1,"limit":32,"phase":"checking"}}"#;
    w.on(Event::Incoming {
        slot: ann,
        what: Incoming::Message(waja_protocol::decode_from(phase).unwrap()),
    });
    w.wait(1.2);
    let on_the_way = stands(&w, "นักพัฒนา · ตรวจคำตอบ");
    w.wait(2.5);
    let there = stands(&w, "นักพัฒนา · ตรวจคำตอบ");
    assert!(!near(on_the_way, there), "{on_the_way:?} {there:?}");
    // it stays the one that is told of, also when its next team begins
    w.says(ann, done);
    w.says(ann, TURN);
    w.button("Swarm Dashboard");
    assert!(w.says_it("รอหัวหน้าทีม"), "{:?}", w.texts());
    w.says(ann, &TEAM.replace("เขียนตัวกรอง", "ตรวจตัวเลข"));
    assert!(w.says_it("ตรวจตัวเลข"), "{:?}", w.texts());
}

#[test]
fn the_team_of_a_thread_leads_back_to_it() {
    // in a room
    let mut w = with_thread(WIDE);
    let slot = opened_thread(&mut w, &[says("ยอดสุทธิครบ 12 สาขา")]);
    let works = |w: &mut Window, slot, held| {
        let held = vec![held];
        w.on(Event::Tied(Tied { tie: Tie::Kept, held }));
        w.says(slot, &SESSION.replace("c-ann", THREAD).replace("ann", "ben"));
        w.says(slot, TURN);
        let what = Incoming::Caught { worked: Some(1.0) };
        w.on(Event::Incoming { slot, what });
        w.says(slot, TEAM);
    };
    works(&mut w, slot, held_thread(9, "ben", THREAD));
    w.button("Swarm Dashboard");
    w.button("กระดาน");
    assert!(w.says_it("เขียนตัวกรอง") && w.says_it("เทียบยอดธันวา"), "{:?}", w.texts());
    w.button("ไปที่ห้อง ห้อง r1");
    assert!(w.has("textbox", REPLY) && w.has("textbox", "ข้อความถึงห้อง"));

    // and beside a chat, where nobody wakes anybody
    let own = vec![thread(THREAD, "เทียบยอด", "ben", 2)];
    let items = [asks("ดูยอด"), says("ยังไม่หัก"), Item::Thread(own[0].clone())];
    let (mut w, chat) = chat_window(WIDE, Some("ann"), own, &items);
    w.act(Action::OpenThread { thread: THREAD.into() });
    let effects = w.did();
    let past = past(THREAD, &[asks("หักคืน")]);
    w.answer(call(&effects, "query chat t-1"), Ok(&past));
    w.settle();
    let slot = w.rt.state.shell.open_thread().unwrap();
    works(&mut w, slot, held_apart(9, "ben", THREAD, "p1"));
    w.button("Swarm Dashboard");
    w.button("กระดาน");
    assert!(w.has("group", "เบน มอบงานให้ @นักพัฒนา"), "{:?}", w.texts());
    assert!(w.says_it("หักคืน") && !w.says_it("ถามคนเดิมได้ 3 ครั้งต่องาน"));
    w.button("กลับแชท");
    assert!(w.shown() == chat && w.has("textbox", REPLY));
}

// ---- what could be written next ----

/// The room is quiet, and an agent has just answered the user there.
fn answered(w: &mut Window) {
    w.predict.set(true);
    for line in [
        line(1, "", &["ann"], "เทียบยอดกับเป้า"),
        line(2, "ann", &[], "ต่ำกว่าเป้า 3 สาขา"),
    ] {
        let room = ROOM.into();
        w.rooms(RoomNews::Line { room, line });
    }
}

const NEXT: &str = "ขอรายชื่อ 3 สาขานั้น";

fn hint(w: &Window) -> String {
    let tree = w.rt.accessibility_json().to_string();
    let hints = [NEXT, words::MESSAGE_HINT_BUSY, "ส่งถึงห้อง พิมพ์ @ เพื่อเลือกคนรับ"];
    let is = |hint: &&str| tree.contains(&format!(r#""placeholder":"{hint}""#));
    hints.into_iter().find(is).unwrap_or_default().to_owned()
}

#[test]
fn a_follow_up_in_a_room_is_accepted_with_tab_and_not_sent() {
    let mut w = seen(&three(), &[]);
    answered(&mut w);
    assert_eq!(*w.replies.borrow(), ["follow-up เทียบยอดกับเป้า | ต่ำกว่าเป้า 3 สาขา"]);
    w.rt.update(|s, _| s.follow_up_received(Talk::Room(ROOM.into()), 2, Some(NEXT.into())));
    w.settle();
    assert_eq!((hint(&w).as_str(), w.written().as_str()), (NEXT, ""));
    w.did();
    w.rt.click(FIELD);
    w.key(Key::Enter);
    assert!(w.ordered().is_empty(), "it is no message until it is taken");
    w.key(Key::Tab);
    assert_eq!(w.written(), NEXT);
    assert!(w.ordered().is_empty());
    w.key(Key::Enter);
    assert_eq!(w.ordered().len(), 1);
    assert_eq!(w.replies.borrow().len(), 1, "it is asked once for an answer");
}

#[test]
fn a_follow_up_in_a_room_goes_with_escape_and_with_the_next_line() {
    let mut w = seen(&three(), &[]);
    answered(&mut w);
    let suggests = |w: &mut Window| {
        w.rt.update(|s, _| s.follow_up_received(Talk::Room(ROOM.into()), 2, Some(NEXT.into())));
        w.settle();
    };
    suggests(&mut w);
    w.rt.click(FIELD);
    w.key(Key::Escape);
    w.settle();
    assert_ne!(hint(&w), NEXT);
    suggests(&mut w);
    assert_ne!(hint(&w), NEXT, "it was not asked for again");

    let mut w = seen(&three(), &[]);
    answered(&mut w);
    let line = line(3, "", &["ben"], "แล้วเดือนก่อนล่ะ");
    w.rooms(RoomNews::Line {
        room: ROOM.into(),
        line,
    });
    suggests(&mut w);
    assert_ne!(hint(&w), NEXT, "it was about an older answer");
}

/// It costs a question to the model, and it would be in the way.
#[test]
fn no_follow_up_while_a_room_works_or_failed() {
    let asked = |lines: Vec<BoardLine>, agents: Vec<AgentNow>, draft: &str| {
        let mut w = seen(&three(), &[]);
        w.act(Action::TypeInRoom {
            room: ROOM.into(),
            text: draft.into(),
        });
        w.rooms(RoomNews::Now(vec![now(agents)]));
        w.predict.set(true);
        for line in lines {
            w.rooms(RoomNews::Line {
                room: ROOM.into(),
                line,
            });
        }
        w.replies.borrow().len()
    };
    let own = || line(1, "", &["ann"], "ดูให้หน่อย");
    let good = || line(2, "ann", &[], "ได้แล้ว");
    assert_eq!(asked(vec![own(), good()], vec![], ""), 1);
    assert_eq!(asked(vec![own(), good()], vec![works("ben")], ""), 0);
    assert_eq!(asked(vec![own(), good()], vec![], "กำลังพิมพ์"), 0);
    let failed = BoardLine {
        end: Some(LineEnd::Failed),
        ..good()
    };
    assert_eq!(asked(vec![own(), failed], vec![], ""), 0);
    let to_ben = line(2, "ann", &["ben"], "ตอบเบน");
    assert_eq!(asked(vec![own(), to_ben], vec![], ""), 0, "it is not for the user");
}

#[test]
fn a_busy_room_takes_a_follow_up() {
    let mut w = seen(&three(), &[]);
    assert_eq!(hint(&w), "ส่งถึงห้อง พิมพ์ @ เพื่อเลือกคนรับ");
    w.rooms(RoomNews::Now(vec![now(vec![works("ann")])]));
    assert_eq!(hint(&w), words::MESSAGE_HINT_BUSY);
}

// ---- the teams of those in the room ----

/// Another worker beside the one of [`TEAM`].
fn second() -> String {
    TEAM.replace(r#""id":3"#, r#""id":4"#)
        .replace("developer", "checker")
        .replace("นักพัฒนา", "ผู้ตรวจสอบ")
        .replace("เขียนตัวกรอง", "ตรวจตัวเลข")
}

fn two_hired() -> String {
    format!("{TEAM}\n{}", second())
}

const TEAM_DONE: &str = r#"{"step":{"id":3,"state":"ok","output":"ครบ"}}
    {"step":{"id":4,"state":"ok","output":"ถูกต้อง"}}
    {"done":{}}"#;

/// The offices that are drawn, by where they begin.
fn offices(w: &Window) -> Vec<f32> {
    let all = w.rt.find_all_by_role("group", "สำนักงานของทีม");
    all.iter().map(|office| office.rect[1]).collect()
}

#[test]
fn the_team_of_a_member_stands_in_the_room() {
    let mut w = seen(&three(), &[line(1, "", &["ann"], "เทียบยอด")]);
    w.rooms(RoomNews::Now(vec![now(vec![works("ann")])]));
    let ann = w.member_works(7, "ann", TEAM);
    w.settle();
    assert!(offices(&w).is_empty(), "one worker is no team");
    w.says(ann, &second());
    w.settle();
    assert_eq!(offices(&w).len(), 1, "{:?}", w.texts());
    assert!(w.says_it("ทีมกำลังทำงาน 2 ตัว"));
    let [x, y] = stands(&w, "นักพัฒนา · เตรียมงาน");
    assert!((0. ..2000.).contains(&x) && (200. ..1129.).contains(&y), "{x} {y}");
    // somebody else has one too
    w.rooms(RoomNews::Now(vec![now(vec![works("ann"), works("ben")])]));
    w.member_works(8, "ben", &two_hired());
    w.settle();
    w.rt.update(|_, tx| tx.scroll_into_view("now-ben"));
    w.settle();
    assert_eq!(w.rt.find_all_by_role("group", "ทีมเอเจนต์").len(), 2, "{:?}", w.texts());
}

#[test]
fn a_team_that_is_done_stands_below_its_answer() {
    let mut w = seen(&three(), &[line(1, "", &["ann"], "เทียบยอด")]);
    w.rooms(RoomNews::Now(vec![now(vec![works("ann")])]));
    let ann = w.member_works(7, "ann", &two_hired());
    w.says(ann, TEAM_DONE);
    w.rooms(RoomNews::Line {
        room: ROOM.into(),
        line: line(2, "ann", &[], "ยอดตรงทุกสาขา"),
    });
    w.rooms(RoomNews::Now(vec![]));
    assert!(w.says_it("ทีมทำงานจบแล้ว 2 ตัว"), "{:?}", w.texts());
    let answer = w.place("ยอดตรงทุกสาขา");
    assert!(offices(&w)[0] > answer[1], "it is below the answer");
    // the next turn has no team, and the one before is not shown as its own
    w.says(ann, TURN);
    w.rooms(RoomNews::Line {
        room: ROOM.into(),
        line: line(3, "", &["ann"], "ขอบคุณ"),
    });
    w.rooms(RoomNews::Now(vec![now(vec![works("ann")])]));
    assert!(offices(&w).is_empty(), "{:?}", w.texts());
}

#[test]
fn as_a_list_a_team_is_one_line_that_leads_to_the_dashboard() {
    let mut w = seen(&three(), &[line(1, "", &["ben"], "อ่านรายงาน")]);
    w.rt.update(|s, _| *s = std::mem::take(s).with_team(TeamView::Rows));
    w.rooms(RoomNews::Now(vec![now(vec![works("ann"), works("ben")])]));
    w.member_works(7, "ann", TEAM);
    w.member_works(8, "ben", &two_hired().replace("เขียนตัวกรอง", "อ่านรายงาน"));
    w.settle();
    assert!(offices(&w).is_empty());
    w.button("ทีมกำลังทำงาน 2 ตัว");
    assert!(w.has("heading", "Swarm Dashboard"));
    assert!(w.says_it("อ่านรายงาน"), "it is about the team of ben: {:?}", w.texts());
}
