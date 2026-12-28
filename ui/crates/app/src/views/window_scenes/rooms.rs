//! The pictures of the rooms.

use waja_protocol::keeper::Held;
use waja_protocol::{
    AgentNote, AgentNow, BoardLine, ChatItem, Doing, LineEnd, LineKind, Missed, NoReply, Query, RoomDetail, RoomItem,
    RoomNow, RoomRoutine, RoomRules, ThreadItem, ThreadState, encode_query,
};

use super::{
    Action, Effect, Event, FOLDER, Incoming, Page, Play, Screen, Stage, Sure, TeamView, Tie, Tied, View, agents, begin,
    kept,
};
use crate::port::{RoomNews, RoomsIn};
use crate::views::room;
use crate::views::room::settings::Shows;

const SALES: &str = "/Users/me/Waja/ยอดขาย-2569";

fn item(id: &str, name: &str, folder: &str, agents: &[&str], last: u64) -> RoomItem {
    RoomItem {
        id: id.into(),
        name: name.into(),
        folder: folder.into(),
        agents: agents.iter().map(|id| (*id).to_owned()).collect(),
        lead: agents.first().map(|id| (*id).to_owned()),
        updated: 1_800_000_000,
        last,
        ..RoomItem::default()
    }
}

fn line(seq: u64, clock: &str, from: Option<&str>, to: &[&str], kind: LineKind, text: &str) -> BoardLine {
    BoardLine {
        seq,
        at: 1_800_000_000 + seq as i64,
        from: from.map(str::to_owned),
        to: to.iter().map(|id| (*id).to_owned()).collect(),
        kind,
        text: text.into(),
        about: None,
        thread: None,
        title: None,
        end: None,
        routine: false,
        on: Some(format!("2026-12-26 {clock}")),
    }
}

/// What was said about the sales.
fn talk() -> Vec<BoardLine> {
    use LineKind::{Inform, Message, Question, Reply};
    let (researcher, analyst, designer) = (Some("researcher"), Some("analyst"), Some("designer"));
    vec![
        line(
            1,
            "09:12",
            None,
            &["researcher"],
            Message,
            "เทียบยอดธันวากับเป้ารายสาขา แล้วทำกราฟให้ดูง่าย ๆ",
        ),
        line(
            2,
            "09:12",
            researcher,
            &["analyst"],
            Question,
            "ไฟล์ยอดขายเดือนธันวาคมครบ 12 สาขา ยอดในไฟล์นี้หักการคืนสินค้าแล้วหรือยัง",
        ),
        line(
            3,
            "09:13",
            analyst,
            &["researcher"],
            Reply,
            "ยังไม่ได้หัก รายการคืนอยู่ใน `คืนสินค้า.csv` มี 214 แถว ใช้รหัสสาขาเดียวกัน",
        ),
        line(
            4,
            "09:15",
            designer,
            &["researcher", "analyst"],
            Inform,
            "วางโครงกราฟแท่ง 12 สาขาไว้แล้ว สาขาที่ต่ำกว่าเป้าอยู่บนสุด รอตัวเลขสุทธิ",
        ),
        line(
            5,
            "09:16",
            researcher,
            &[],
            Message,
            "ยอดสุทธิต่ำกว่าเป้า 3 สาขา\n\n| สาขา | สุทธิ | เป้า |\n| --- | ---: | ---: |\n| บางนา | 378,200 | 400,000 |\n| เชียงใหม่ | 281,900 | 300,000 |\n| ขอนแก่น | 254,100 | 260,000 |",
        ),
    ]
}

fn now(agent: &str, doing: Doing, behind: Option<&str>, holds_up: u64) -> AgentNow {
    AgentNow {
        agent: agent.into(),
        chat: Some(format!("m-{agent}")),
        thread: false,
        doing,
        behind: behind.map(str::to_owned),
        holds_up,
    }
}

impl Play<'_> {
    /// There is a room with this name in which this agent answers what calls nobody.
    pub(super) fn led_by(&mut self, agent: &str, name: &str) {
        let room = item("r1", name, SALES, &[agent, "analyst"], 0);
        let asks = self.rooms(RoomNews::In(RoomsIn::Keeper));
        self.answer(&asks, "rooms", &encode_query(&Query::Rooms(vec![room])));
    }

    fn rooms(&mut self, news: RoomNews) -> Vec<Effect> {
        self.on(Event::Rooms(news))
    }

    fn does(&mut self, agents: Vec<AgentNow>) {
        self.rooms(RoomNews::Now(vec![RoomNow {
            room: "r1".into(),
            turns: 4,
            rests: false,
            agents,
            silent: vec![],
            compacts: None,
        }]));
    }

    /// Opens a room, on whose board these lines stand.
    fn opens(&mut self, item: &RoomItem, lines: Vec<BoardLine>) {
        self.opens_with(RoomDetail {
            item: item.clone(),
            notes: vec![],
            routines: vec![],
            lines,
            earlier: false,
        });
    }

    fn opens_with(&mut self, detail: RoomDetail) {
        let item = detail.item.clone();
        let asks = self.act(Action::OpenRoom { room: item.id.clone() });
        let detail = encode_query(&Query::Room(Box::new(detail)));
        self.answer(&asks, &format!("room {}", item.id), &detail);
        let last = self.s.shell.room(&item.id).map_or(0, |room| room.item.last);
        self.s.sidebar.order.rooms.insert(item.id.clone(), last);
    }

    /// The chat of an agent of the first room has a turn, and says this in it.
    fn member(&mut self, agent: &str, lines: &str) {
        let held = held(&format!("m-{agent}"), agent);
        self.goes_on(held, "", lines);
    }

    /// A chat that belongs to a room or to another chat has a turn. This was said there before it, and this
    /// is said now.
    fn goes_on(&mut self, held: Held, before: &str, lines: &str) {
        let id = held.chat.clone().unwrap_or_default();
        let agent = held.agent.clone().unwrap_or_default();
        let knows = self
            .s
            .shell
            .chats()
            .iter()
            .any(|chat| chat.id.as_deref() == Some(id.as_str()));
        let asks = self.on(Event::Tied(Tied {
            tie: Tie::Kept,
            held: vec![held],
        }));
        if !knows {
            let past = format!(r#"{{"chat":{{"id":"{id}","title":"","cwd":"{SALES}","items":[{before}]}}}}"#);
            self.answer(&asks, &format!("chat {id} until=0"), &on_one_line(&past));
        }
        let own = |chat: &&crate::chat::Chat| chat.id.as_deref() == Some(id.as_str());
        self.slot = self.s.shell.chats().iter().find(own).map_or(0, |chat| chat.slot);
        let session = r#"{"session":{"id":"ID","protocol":2,"features":["approve","queue"],"agent":"AGENT"}}"#;
        self.says(&session.replace("ID", &id).replace("AGENT", &agent));
        self.says(r#"{"turn":{"why":"message"}}"#);
        let (slot, what) = (self.slot, Incoming::Caught { worked: Some(1.0) });
        self.on(Event::Incoming { slot, what });
        self.says(lines);
    }
}

/// An answer of `waja` is one line.
fn on_one_line(json: &str) -> String {
    json.lines().map(str::trim).collect()
}

/// The program of a chat of the first room.
fn held(chat: &str, agent: &str) -> Held {
    Held {
        key: 7,
        number: None,
        chat: Some(chat.into()),
        agent: Some(agent.into()),
        cwd: SALES.into(),
        every: false,
        permissions: Default::default(),
        working: true,
        waiting: 0,
        at: Some(0),
        last_id: 0,
        generation: 0,
        limit: None,
        room: Some("r1".into()),
        thread: false,
        parent: None,
    }
}

/// The app with two rooms, the second of which has something new.
fn with_rooms(s: &mut Screen) -> (Play<'_>, RoomItem) {
    let own = |id, title, agent: Option<&str>| waja_protocol::ChatItem {
        agent: agent.map(Into::into),
        ..kept(id, title, FOLDER, false)
    };
    let chats = vec![
        own("c1", "ร่างอีเมลแจ้งสาขา", Some("writer")),
        own("c2", "เทสต์ที่ไม่ผ่าน", Some("developer")),
        own("c3", "สรุปประชุมสาขาลาดพร้าว", None),
    ];
    let mut p = begin(s, chats);
    p.knows(agents());
    let asks = p.rooms(RoomNews::In(RoomsIn::Keeper));
    let sales = item(
        "r1",
        "ยอดขายธันวา",
        SALES,
        &["researcher", "analyst", "designer", "writer"],
        5,
    );
    let web = item("r2", "เว็บจองโต๊ะ", "/Users/me/Waja/จองโต๊ะ", &["lead", "developer"], 12);
    let list = encode_query(&Query::Rooms(vec![sales.clone(), web]));
    p.answer(&asks, "rooms", &list);
    (p, sales)
}

/// One agent works, and another one waits until it is done with the files.
pub fn room(s: &mut Screen) {
    let (mut p, sales) = with_rooms(s);
    works(&mut p, &sales);
}

fn works(p: &mut Play, sales: &RoomItem) {
    p.opens(sales, talk());
    p.does(vec![
        now("designer", Doing::Works, None, 1),
        now("writer", Doing::Queued, Some("designer"), 0),
    ]);
    p.member(
        "designer",
        r#"{"step":{"id":1,"state":"running","tool":"terminal","text":"python3 graph.py --net"}}"#,
    );
}

/// The room with a team that an agent of it has sent out.
fn with_team(s: &mut Screen) -> Play<'_> {
    let (mut p, sales) = with_rooms(s);
    p.opens(&sales, talk());
    p.does(vec![now("designer", Doing::Works, None, 0)]);
    let before = r#"{"heard":{"from":"researcher","text":"ทำกราฟแท่ง 12 สาขาจากยอดสุทธิ แล้วตรวจสีให้อ่านง่าย"}}"#;
    let start = |id: u64, role: &str, task: &str| {
        format!(
            r#"{{"step":{{"id":{id},"state":"running","tool":"delegate","text":"L1 · {role}"}}}}
               {{"agent":{{"id":{id},"depth":1,"limit":32,"phase":"start","role":"{role}","agent":"{role}","task":"{task}"}}}}"#
        )
    };
    let lines = [
        start(10, "analyst", "คิดยอดสุทธิของแต่ละสาขา"),
        start(11, "developer", "เขียนสคริปต์วาดกราฟ"),
        start(12, "checker", "ตรวจสีและตัวหนังสือในกราฟ"),
        r#"{"step":{"id":10,"state":"ok","output":"ครบ 12 สาขา ต่ำกว่าเป้า 3 สาขา","took":14.2}}
           {"agent":{"id":11,"depth":1,"limit":32,"phase":"model"}}"#
            .to_owned(),
    ];
    p.goes_on(held("m-designer", "designer"), before, &lines.join("\n"));
    p
}

/// That team in the room itself.
pub fn team_there(s: &mut Screen, view: TeamView) {
    let slot = with_team(s).slot;
    crate::views::crew::stands(s, Some(slot), view);
}

/// That team on a page of its own, with what was said in the room beside it.
pub fn team(s: &mut Screen) {
    let mut p = with_team(s);
    p.act(Action::Page(Page::Chat));
    p.s.studio.dashboard = crate::views::dashboard::Options::about(Some(p.slot), None);
    p.s.studio.page = Some(View::Dashboard);
    p.s.crew.stage = Some(Stage::Board);
}

/// The settings of the room beside it, with those that can be added, while two agents have something to do.
pub fn settings(s: &mut Screen) {
    room::settings::opened(with_rules(s));
}

/// The same with the faces and colours that the room can have, or with its folders.
pub fn settings_at(s: &mut Screen, shows: Shows) {
    room::settings::opened_at(with_rules(s), shows);
}

/// A new conversation has begun in the room, and what can be done with all that was said is beside it.
pub fn anew(s: &mut Screen) {
    let (mut p, sales) = with_rooms(s);
    let lines = talk();
    let since = lines.len() as u64;
    let last = since;
    p.opens(&RoomItem { since, last, ..sales }, lines);
    room::settings::opened_at(p.s, Shows::History);
}

/// Each agent of the room keeps a summary now.
pub fn compacts(s: &mut Screen) {
    let (mut p, sales) = with_rooms(s);
    let lines = talk();
    let last = lines.len() as u64;
    p.opens(&RoomItem { last, ..sales }, lines);
    p.rooms(RoomNews::Now(vec![RoomNow {
        room: "r1".into(),
        compacts: Some((1, 3)),
        ..RoomNow::default()
    }]));
    room::settings::opened_at(p.s, Shows::History);
}

/// What was said in the room is about to be deleted.
pub fn clears(s: &mut Screen) {
    let (mut p, sales) = with_rooms(s);
    p.opens(&sales, talk());
    p.s.sure = Some(Sure::ClearRoom { id: "r1".into() });
}

/// What the room remembers, or what comes there by itself: one such message is on its board.
pub fn remembers(s: &mut Screen, shows: Shows) {
    room::settings::opened_at(by_itself(s), shows);
}

/// The form in which a time is set for a room.
pub fn schedule(s: &mut Screen) {
    let s = by_itself(s);
    room::settings::opened_at(s, Shows::Routines);
    s.schedule_for_room("r1", "analyst", "เทียบยอดเมื่อวานกับเป้า แล้วบอกสาขาที่ต่ำกว่าเป้า");
}

fn by_itself(s: &mut Screen) -> &mut Screen {
    let (mut p, sales) = with_rooms(s);
    let mut lines = talk();
    let text = "สรุปยอดเมื่อวาน 3 บรรทัด";
    lines.push(BoardLine {
        routine: true,
        ..line(6, "09:30", None, &["researcher"], LineKind::Message, text)
    });
    let answer = "ยอดรวม 1.24 ล้านบาท ต่ำกว่าวันก่อน 3% สาขาบางนายังขายดีที่สุด";
    lines.push(line(7, "09:31", Some("researcher"), &[], LineKind::Reply, answer));
    let note = |key: &str, value: &str, waiting| AgentNote {
        key: key.into(),
        value: value.into(),
        waiting,
    };
    let comes = |when: &str, text: &str, to: &[&str], on: &str| RoomRoutine {
        when: when.into(),
        text: text.into(),
        to: to.iter().map(|id| (*id).to_owned()).collect(),
        next: 1_800_000_000,
        on: Some(on.into()),
        missed: None,
    };
    let missed = Missed {
        at: 1_799_000_000,
        why: "late".into(),
        on: Some("2026-12-25 18:00".into()),
    };
    let rules = RoomRules {
        memory: true,
        ..RoomRules::default()
    };
    p.opens_with(RoomDetail {
        item: RoomItem {
            last: 7,
            rules,
            ..sales
        },
        notes: vec![
            note("returns", "ยอดสุทธิคือยอดขายหักรายการใน คืนสินค้า.csv", true),
            note("units", "ตัวเลขในรายงานเป็นพันบาท", false),
            note("fiscal", "ปีบัญชีเริ่มเดือนเมษายน", false),
        ],
        routines: vec![
            comes("daily 09:30", text, &[], "2026-12-27 09:30"),
            RoomRoutine {
                missed: Some(missed),
                ..comes(
                    "daily 18:00",
                    "ตรวจว่าไฟล์ยอดขายของวันนี้ครบทุกสาขา",
                    &["analyst"],
                    "2026-12-27 18:00",
                )
            },
        ],
        lines,
        earlier: false,
    });
    p.s
}

/// The room, for which the user has set something.
fn with_rules(s: &mut Screen) -> &mut Screen {
    let (mut p, sales) = with_rooms(s);
    let rules = RoomRules {
        title: "ยอดขายรายเดือนของทุกสาขา".into(),
        instructions: "ตอบเป็นภาษาไทย\nตัวเลขทุกตัวบอกว่ามาจากไฟล์ไหน".into(),
        no_reply: NoReply::Retry,
        folders: vec!["/Users/me/Waja/เป้า-2569".into()],
        ..RoomRules::default()
    };
    works(&mut p, &RoomItem { rules, ..sales });
    p.s.studio.embedded = true;
    p.s
}

/// An agent has not answered another one, which waits for the user.
pub fn silent(s: &mut Screen) {
    let (mut p, sales) = with_rooms(s);
    let mut lines = talk();
    lines.truncate(2);
    p.opens(&sales, lines);
    p.rooms(RoomNews::Now(vec![RoomNow {
        room: "r1".into(),
        turns: 2,
        silent: vec!["analyst".into()],
        ..RoomNow::default()
    }]));
}

/// The room is quiet, and something is suggested for the field.
pub fn follow_up(s: &mut Screen) {
    let (mut p, sales) = with_rooms(s);
    let mut lines = talk();
    let last = lines.len() as u64;
    lines[last as usize - 1].kind = LineKind::Reply;
    p.opens(&sales, lines);
    let next = "ขอรายชื่อสาขาที่ต่ำกว่าเป้า พร้อมยอดที่ขาด".to_owned();
    p.s.suggests(crate::views::window::Talk::Room("r1".into()), last, next);
}

/// The names that can be called, with one that is picked.
pub fn mention(s: &mut Screen) {
    let (mut p, sales) = with_rooms(s);
    p.opens(&sales, talk());
    let text = "ขอกราฟแยกรายเดือนด้วย @".to_owned();
    p.act(Action::TypeInRoom {
        room: "r1".into(),
        text,
    });
    room::calls(p.s);
}

/// An agent asks before it does something, and others wait behind it.
pub fn asks(s: &mut Screen) {
    let (mut p, sales) = with_rooms(s);
    p.opens(&sales, talk());
    p.does(vec![
        now("analyst", Doing::Waits, None, 2),
        now("designer", Doing::Queued, Some("analyst"), 0),
        now("writer", Doing::Queued, Some("analyst"), 0),
    ]);
    let command = "python3 net.py --write ยอดสุทธิ-ธันวา.csv";
    p.member(
        "analyst",
        &format!(
            r#"{{"step":{{"id":9,"state":"running","tool":"terminal","text":"{command}"}}}}
               {{"ask":{{"id":9,"step":9,"tool":"terminal","args":{{"command":"{command}"}},"cwd":"{SALES}","reason":"change"}}}}"#
        ),
    );
}

/// The room was stopped before the user had an answer, and one turn had failed.
pub fn rests(s: &mut Screen) {
    let (mut p, mut sales) = with_rooms(s);
    sales.rests = true;
    let mut lines = talk();
    lines.truncate(3);
    lines.push(BoardLine {
        end: Some(LineEnd::Failed),
        ..line(
            4,
            "09:14",
            Some("designer"),
            &[],
            LineKind::Message,
            "HTTP 529: overloaded",
        )
    });
    lines.push(BoardLine {
        end: Some(LineEnd::Stopped),
        ..line(5, "09:15", Some("researcher"), &[], LineKind::Message, "")
    });
    let list = encode_query(&Query::Rooms(vec![sales.clone()]));
    let asks = p.rooms(RoomNews::In(RoomsIn::App));
    p.answer(&asks, "rooms", &list);
    p.opens(&sales, lines);
}

/// The form for a new room, over the one that is open.
pub fn new(s: &mut Screen) {
    let (mut p, sales) = with_rooms(s);
    p.opens(&sales, talk());
    room::form_of(
        p.s,
        "เปิดสาขาภูเก็ต",
        "/Users/me/Waja/ภูเก็ต",
        &["analyst", "writer", "sales"],
        "sales",
    );
}

const NET: &str = "หักรายการคืนสินค้าออกจากยอดธันวาของทั้ง 12 สาขา แล้วส่งยอดสุทธิกลับพร้อมชื่อไฟล์ที่ใช้";
const GRAPH: &str = "กราฟแท่ง 12 สาขา สาขาที่ต่ำกว่าเป้าอยู่บนสุด อยู่ใน `กราฟ-สาขา.png`";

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

/// The room with two threads: one asks the user, and the other one is done.
fn with_threads(s: &mut Screen) -> Play<'_> {
    use LineKind::{Message, Result};
    let (mut p, mut sales) = with_rooms(s);
    let researcher = Some("researcher");
    let of = |thread: &str, title: Option<&str>, line: BoardLine| BoardLine {
        thread: Some(thread.into()),
        title: title.map(Into::into),
        ..line
    };
    let (net, graph) = ("เทียบยอดกับการคืนสินค้า", "ทำกราฟรายสาขา");
    let mut lines = talk();
    lines.truncate(1);
    lines.extend([
        of(
            "t-net",
            Some(net),
            line(2, "09:13", researcher, &["analyst"], Message, NET),
        ),
        of(
            "t-graph",
            Some(graph),
            line(
                3,
                "09:13",
                researcher,
                &["designer"],
                Message,
                "ทำกราฟยอดขายของแต่ละสาขา",
            ),
        ),
        of("t-graph", None, line(4, "09:15", Some("designer"), &[], Result, GRAPH)),
    ]);
    let done = ThreadItem {
        state: ThreadState::Done,
        says: Some(GRAPH.into()),
        ..thread("t-graph", graph, "designer", 3)
    };
    sales.threads = vec![thread("t-net", net, "analyst", 2), done];
    p.opens(&sales, lines);
    p.does(vec![AgentNow {
        chat: Some("t-net".into()),
        thread: true,
        ..now("analyst", Doing::Waits, None, 0)
    }]);
    p
}

/// A thread beside its room, with what it asks.
pub fn thread_beside(s: &mut Screen) {
    let mut p = with_threads(s);
    let held = Held {
        thread: true,
        ..held("t-net", "analyst")
    };
    let before = format!(
        r#"{{"heard":{{"from":"researcher","text":"{NET}"}}}},
           {{"step":{{"tool":"read","text":"read คืนสินค้า.csv","state":"ok","output":""}}}},
           {{"step":{{"tool":"terminal","text":"python3 net.py","state":"ok","output":""}}}},
           {{"assistant":{{"text":"รายการคืนมี 214 แถว ใช้รหัสสาขาเดียวกับไฟล์ยอดขาย จับคู่ได้ครบ สาขาบางนาเปลี่ยนมากที่สุด ลดลง 8.2% หลังหักการคืน"}}}}"#
    );
    let command = "python3 net.py --write ยอดสุทธิ-ธันวา.csv";
    p.goes_on(
        held,
        &before,
        &format!(
            r#"{{"step":{{"id":9,"state":"running","tool":"terminal","text":"{command}"}}}}
               {{"ask":{{"id":9,"step":9,"tool":"terminal","args":{{"command":"{command}"}},"cwd":"{SALES}","reason":"change"}}}}"#
        ),
    );
    p.act(Action::OpenThread { thread: "t-net".into() });
}

/// The form for a new thread, from something that an agent has said.
pub fn thread_new(s: &mut Screen) {
    let (mut p, sales) = with_rooms(s);
    p.opens(&sales, talk());
    room::begin::filled(p.s, 3, "เทียบยอดกับการคืนสินค้า", "analyst", NET);
}

/// A thread beside the chat that it began from.
pub fn thread_of_chat(s: &mut Screen) {
    let done = ThreadItem {
        state: ThreadState::Done,
        says: Some(GRAPH.into()),
        ..thread("t-graph", "ทำกราฟรายสาขา", "designer", 0)
    };
    let own = |id, title, agent: Option<&str>, threads| ChatItem {
        agent: agent.map(Into::into),
        threads,
        ..kept(id, title, FOLDER, false)
    };
    let chats = vec![
        own("c1", "ยอดขายเดือนธันวา", Some("analyst"), vec![done]),
        own("c2", "เทสต์ที่ไม่ผ่าน", Some("developer"), vec![]),
    ];
    let mut p = begin(s, chats);
    p.knows(agents());
    let asks = p.rooms(RoomNews::In(RoomsIn::Keeper));
    p.answer(&asks, "rooms", &encode_query(&Query::Rooms(vec![])));
    let card = format!(
        r#"{{"thread":{{"chat":"t-graph","title":"ทำกราฟรายสาขา","agent":"designer","seq":0,"state":"done","says":"{GRAPH}"}}}}"#
    );
    p.pick(
        "c1",
        &on_one_line(&format!(
            r#"{{"user":{{"text":"ยอดขายเดือนธันวาเทียบกับเป้าเป็นอย่างไร"}}}},
               {{"assistant":{{"text":"ยอดสุทธิต่ำกว่าเป้า 3 สาขา คือบางนา เชียงใหม่ และขอนแก่น ที่เหลือถึงเป้าทั้งหมด"}}}},
               {card},
               {{"user":{{"text":"บางนาต่ำเพราะอะไร"}}}},
               {{"assistant":{{"text":"มีการคืนสินค้า 41 รายการในสัปดาห์สุดท้าย รวม 33,800 บาท ถ้าไม่นับส่วนนี้ยอดจะเกินเป้า"}}}}"#
        )),
    );
    let asks = p.act(Action::OpenThread {
        thread: "t-graph".into(),
    });
    let past = format!(
        r#"{{"chat":{{"id":"t-graph","title":"ทำกราฟรายสาขา","cwd":"{FOLDER}","items":[
            {{"heard":{{"text":"ทำกราฟยอดขายของแต่ละสาขา เทียบกับเป้า"}}}},
            {{"step":{{"tool":"terminal","text":"python3 graph.py --by branch","state":"ok","output":""}}}},
            {{"assistant":{{"text":"{GRAPH}"}}}}]}}}}"#
    );
    p.answer(&asks, "chat t-graph", &on_one_line(&past));
}

/// A room in which nobody has said anything.
pub fn empty(s: &mut Screen) {
    let (mut p, mut sales) = with_rooms(s);
    sales.last = 0;
    p.opens(&sales, vec![]);
}

pub fn delete(s: &mut Screen) {
    let (mut p, sales) = with_rooms(s);
    p.opens(&sales, talk());
    p.s.sure = Some(Sure::DeleteRoom { id: "r1".into() });
}
