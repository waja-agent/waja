//! The pictures of the rooms.

use waja_protocol::keeper::Held;
use waja_protocol::{
    AgentNow, BoardLine, Doing, LineEnd, LineKind, Query, RoomDetail, RoomItem, RoomNow, encode_query,
};

use super::{Action, Effect, Event, FOLDER, Incoming, Play, Screen, Sure, Tie, Tied, agents, begin, kept};
use crate::port::{RoomNews, RoomsIn};
use crate::views::room;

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
        rests: false,
        threads: vec![],
        broken: None,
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
    fn rooms(&mut self, news: RoomNews) -> Vec<Effect> {
        self.on(Event::Rooms(news))
    }

    fn does(&mut self, agents: Vec<AgentNow>) {
        self.rooms(RoomNews::Now(vec![RoomNow {
            room: "r1".into(),
            turns: 4,
            rests: false,
            agents,
        }]));
    }

    /// Opens a room, on whose board these lines stand.
    fn opens(&mut self, item: &RoomItem, lines: Vec<BoardLine>) {
        let asks = self.act(Action::OpenRoom { room: item.id.clone() });
        let detail = RoomDetail {
            item: item.clone(),
            lines,
            earlier: false,
        };
        let detail = encode_query(&Query::Room(Box::new(detail)));
        self.answer(&asks, &format!("room {}", item.id), &detail);
        let last = self.s.shell.room(&item.id).map_or(0, |room| room.item.last);
        self.s.sidebar.order.rooms.insert(item.id.clone(), last);
    }

    /// The chat of an agent of the first room has a turn, and says this in it.
    fn member(&mut self, agent: &str, lines: &str) {
        let id = format!("m-{agent}");
        let held = Held {
            key: 7,
            number: None,
            chat: Some(id.clone()),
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
        };
        let asks = self.on(Event::Tied(Tied {
            tie: Tie::Kept,
            held: vec![held],
        }));
        let past = format!(r#"{{"chat":{{"id":"{id}","title":"","cwd":"{SALES}","items":[]}}}}"#);
        self.answer(&asks, &format!("chat {id} until=0"), &past);
        let own = |chat: &&crate::chat::Chat| chat.id.as_deref() == Some(id.as_str());
        self.slot = self.s.shell.chats().iter().find(own).map_or(0, |chat| chat.slot);
        let session = r#"{"session":{"id":"ID","protocol":2,"features":["approve","queue"],"agent":"AGENT"}}"#;
        self.says(&session.replace("ID", &id).replace("AGENT", agent));
        self.says(r#"{"turn":{"why":"message"}}"#);
        let (slot, what) = (self.slot, Incoming::Caught { worked: Some(1.0) });
        self.on(Event::Incoming { slot, what });
        self.says(lines);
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
    p.opens(&sales, talk());
    p.does(vec![
        now("designer", Doing::Works, None, 1),
        now("writer", Doing::Queued, Some("designer"), 0),
    ]);
    p.member(
        "designer",
        r#"{"step":{"id":1,"state":"running","tool":"terminal","text":"python3 graph.py --net"}}"#,
    );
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
