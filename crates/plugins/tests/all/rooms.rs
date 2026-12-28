//! The files of rooms, their boards, and the short commands about them.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::rc::Rc;

use serde_json::{Value, json};
use waja_core::App;
use waja_core::boot::{self, Table};
use waja_core::testing::{World, run};
use waja_ext::{chat, schedule, session};
use waja_plugins::rooms::files::{self, Board, NewThread, Of};
use waja_protocol::{
    BoardLine, Item, LineEnd, LineKind, Query, RoomChange, RoomDetail, RoomItem, RoomRules, RoomSave, ThreadState,
    decode_query,
};

const TABLE: Table = Table {
    modules: waja_ext::MODULES,
    plugins: waja_plugins::PLUGINS,
};

/// A home with a room, and a program on it that has no chat open.
pub struct Machine {
    pub world: World,
    pub app: Rc<App>,
    pub room: String,
}

pub fn form(agents: &[&str], folder: &str) -> RoomSave {
    RoomSave {
        name: "รายงานเดือน".into(),
        folder: folder.into(),
        agents: agents.iter().map(|id| id.to_string()).collect(),
        lead: agents.first().unwrap_or(&"").to_string(),
        rules: RoomChange::default(),
    }
}

pub fn with_a_room(agents: &[&str]) -> Machine {
    let world = World::new();
    let app = boot::boot(world.boot(), &TABLE, None).expect("boot");
    let folder = app.cwd().display().to_string();
    let room = files::save(&app, None, &form(agents, &folder)).expect("a room").id;
    Machine { world, app, room }
}

impl Machine {
    fn board(&self) -> PathBuf {
        self.app.home().join("rooms").join(&self.room).join("board.jsonl")
    }

    fn texts(&self) -> Vec<String> {
        let lines = files::lines(&self.app, &self.kept_room(), 1, u64::MAX).unwrap();
        lines.into_iter().map(|line| line.text).collect()
    }

    fn kept_room(&self) -> files::Room {
        files::load(&self.app, &self.room).unwrap()
    }

    fn member(&self, agent: &str) -> String {
        files::chat_of(&self.app, &self.kept_room(), agent).unwrap()
    }

    /// `waja <argv>` in this home, with this on its input: its exit code, and what it said.
    fn ask(&self, argv: &[&str], input: Option<Value>) -> (i32, String) {
        let mut boot = self.world.boot();
        boot.argv = argv.iter().map(|arg| arg.to_string()).collect();
        if let Some(input) = input {
            self.world.input.push(&input.to_string());
        }
        let app = boot::boot(boot, &TABLE, None).expect("boot");
        let code = run(async { waja_core::kernel::run(&app, app.argv()).await.expect("a code") });
        let (out, err) = (self.world.out.take(), self.world.err.take());
        (code, if code == 0 { out } else { err })
    }

    fn answer(&self, argv: &[&str], input: Option<Value>) -> Query {
        let (code, said) = self.ask(argv, input);
        assert_eq!(code, 0, "{argv:?}: {said}");
        decode_query(said.trim_end()).unwrap_or_else(|e| panic!("{said:?}: {e}"))
    }

    fn refused(&self, argv: &[&str], input: Option<Value>) -> String {
        let (code, said) = self.ask(argv, input);
        assert_eq!(code, 1, "{argv:?}: {said}");
        said
    }

    fn rooms(&self) -> Vec<RoomItem> {
        match self.answer(&["query", "rooms"], None) {
            Query::Rooms(rooms) => rooms,
            other => panic!("{other:?}"),
        }
    }

    fn detail(&self, more: &[&str]) -> RoomDetail {
        let argv: Vec<&str> = ["query", "room", &self.room].iter().chain(more).copied().collect();
        match self.answer(&argv, None) {
            Query::Room(detail) => *detail,
            other => panic!("{other:?}"),
        }
    }

    fn chats(&self) -> Vec<waja_protocol::ChatItem> {
        match self.answer(&["query", "chats"], None) {
            Query::Chats(chats) => chats,
            other => panic!("{other:?}"),
        }
    }

    /// An agent of the user. The room may take it in.
    fn hire(&self, name: &str) -> String {
        let given = json!({"settings": {"v": 1, "name": name}, "instructions": ""});
        match self.answer(&["agent", "save"], Some(given)) {
            Query::Agent(detail) => detail.item.id,
            other => panic!("{other:?}"),
        }
    }

    /// Everything below `rooms`, by its path.
    fn kept(&self) -> Vec<(String, Vec<u8>)> {
        let mut kept = Vec::new();
        let mut folders = vec![self.app.home().join("rooms")];
        while let Some(folder) = folders.pop() {
            for entry in fs::read_dir(folder).unwrap().flatten() {
                match entry.path().is_dir() {
                    true => folders.push(entry.path()),
                    false => kept.push((entry.path().display().to_string(), fs::read(entry.path()).unwrap())),
                }
            }
        }
        kept.sort();
        kept
    }
}

/// A line of the user to everybody.
pub fn says(text: &str) -> BoardLine {
    BoardLine {
        seq: 0,
        at: 0,
        from: None,
        to: vec![],
        kind: LineKind::Message,
        text: text.into(),
        about: None,
        thread: None,
        title: None,
        end: None,
        routine: false,
        on: None,
    }
}

fn to(line: BoardLine, agents: &[&str]) -> BoardLine {
    let to = agents.iter().map(|id| id.to_string()).collect();
    BoardLine { to, ..line }
}

fn by(agent: &str, kind: LineKind, text: &str) -> BoardLine {
    BoardLine {
        from: Some(agent.into()),
        kind,
        ..says(text)
    }
}

#[test]
fn a_room_is_saved_and_read_back() {
    let m = with_a_room(&["researcher", "analyst"]);
    let room = files::load(&m.app, &m.room).unwrap();
    assert_eq!(
        (room.name.as_str(), room.lead.as_deref()),
        ("รายงานเดือน", Some("researcher"))
    );
    assert_eq!(room.agents, ["researcher", "analyst"]);
    let folder = m.app.cwd().display().to_string();
    let changed = RoomSave {
        name: "  ยอดขาย ".into(),
        lead: "analyst".into(),
        ..form(&["analyst", "designer"], &folder)
    };
    let Query::Room(detail) = m.answer(&["room", "save", &m.room], Some(changed.value())) else {
        panic!("no room")
    };
    assert_eq!(
        (detail.item.name.as_str(), detail.item.lead.as_deref()),
        ("ยอดขาย", Some("analyst"))
    );
    assert_eq!(detail.item, m.rooms()[0]);
    assert!(detail.lines.is_empty() && !detail.earlier);
    let Query::Room(new) = m.answer(&["room", "save"], Some(form(&["lead"], &folder).value())) else {
        panic!("no room")
    };
    assert_ne!(new.item.id, m.room);
    assert_eq!(m.rooms().len(), 2);
    assert!(m.refused(&["query", "room", "nowhere"], None).contains("nowhere"));
    assert!(m.refused(&["query", "room", "../chats"], None).contains("No room"));
}

#[test]
fn what_a_room_needs_is_said_and_nothing_is_written() {
    let m = with_a_room(&["researcher"]);
    let folder = m.app.cwd().display().to_string();
    let good = form(&["researcher", "analyst"], &folder);
    let nine: Vec<String> = (0..9)
        .map(|_| m.hire(&format!("ตัวที่ {}", waja_util::id::random_id(4))))
        .collect();
    let nine: Vec<&str> = nine.iter().map(String::as_str).collect();
    let before = m.kept();
    let named = |name: &str| RoomSave {
        name: name.into(),
        ..good.clone()
    };
    let long = "ก".repeat(81);
    for (wrong, why) in [
        (named("  "), "name"),
        (named("a\nb"), "name"),
        (named(&long), "name"),
        (form(&[], &folder), "agent"),
        (form(&nine, &folder), "8"),
        (form(&["researcher", "researcher"], &folder), "twice"),
        (form(&["researcher", "nobody"], &folder), "nobody"),
        (
            RoomSave {
                lead: "designer".into(),
                ..good.clone()
            },
            "answers",
        ),
        (form(&["researcher"], "work"), "folder"),
        (form(&["researcher"], &format!("{folder}/none")), "folder"),
    ] {
        let said = m.refused(&["room", "save"], Some(wrong.value()));
        assert!(said.contains(why), "{why}: {said}");
    }
    let elsewhere = form(&["researcher"], &m.app.home().display().to_string());
    let said = m.refused(&["room", "save", &m.room], Some(elsewhere.value()));
    assert!(said.contains("folder"), "{said}");
    m.refused(&["room", "save", "nowhere"], Some(good.value()));
    m.refused(&["room", "save"], Some(json!({"name": "x"})));
    assert_eq!(m.kept(), before);
    let eight = form(&nine[..8], &folder);
    m.answer(&["room", "save"], Some(eight.value()));
}

#[test]
fn a_room_of_a_newer_waja_is_told_and_kept() {
    let m = with_a_room(&["researcher"]);
    let file = m.app.home().join("rooms").join(&m.room).join("room.json");
    let newer = json!({"v": 2, "name": "x", "mood": "good"}).to_string();
    fs::write(&file, &newer).unwrap();
    let rooms = m.rooms();
    assert!(rooms[0].broken.as_deref().unwrap().contains("newer"), "{rooms:?}");
    let folder = m.app.cwd().display().to_string();
    for (argv, input) in [
        (vec!["query", "room", m.room.as_str()], None),
        (
            vec!["room", "save", m.room.as_str()],
            Some(form(&["researcher"], &folder).value()),
        ),
    ] {
        assert!(m.refused(&argv, input).contains("newer"), "{argv:?}");
    }
    files::without(&m.app, "researcher").unwrap();
    assert_eq!(fs::read_to_string(&file).unwrap(), newer);
    for broken in [
        "",
        "[]",
        r#"{"v":1,"name":"x"}"#,
        r#"{"v":1,"name":"x","folder":"/","agents":["../x"],"lead":"../x"}"#,
    ] {
        fs::write(&file, broken).unwrap();
        assert!(m.rooms()[0].broken.is_some(), "{broken}");
    }
}

#[test]
fn the_files_of_a_room_are_private() {
    let m = with_a_room(&["researcher"]);
    let mut board = Board::open(&m.app, &m.room).unwrap();
    board.write(says("x")).unwrap();
    let folder = m.app.home().join("rooms");
    let mode = |path: &PathBuf| fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&folder), 0o700);
    assert_eq!(mode(&folder.join(&m.room)), 0o700);
    assert_eq!(mode(&folder.join(&m.room).join("room.json")), 0o600);
    assert_eq!(mode(&m.board()), 0o600);
}

#[test]
fn a_board_that_was_cut_off_goes_on_behind_what_is_left() {
    let m = with_a_room(&["researcher", "analyst"]);
    let mut board = Board::open(&m.app, &m.room).unwrap();
    assert_eq!(board.write(says("หนึ่ง")).unwrap().seq, 1);
    drop(board);
    let whole = fs::read(m.board()).unwrap();
    for torn in [
        &b"{\"v\":1,\"seq\":2,\"at\":1,\"ki"[..],
        "{\"v\":1,\"seq\":2,\"at\":1,\"text\":\"ก".as_bytes(),
        b"\xe0\xb8",
    ] {
        fs::write(m.board(), [&whole, torn].concat()).unwrap();
        assert_eq!(m.texts(), ["หนึ่ง"], "read before anybody mends it");
        let mut board = Board::open(&m.app, &m.room).unwrap();
        assert_eq!(board.write(says("สอง")).unwrap().seq, 2);
        assert_eq!(m.texts(), ["หนึ่ง", "สอง"]);
    }
    // only the end of the line was lost
    let line = says("ครบ");
    let line = BoardLine { seq: 2, at: 1, ..line }.value().to_string();
    fs::write(m.board(), [&whole, line.as_bytes()].concat()).unwrap();
    let mut board = Board::open(&m.app, &m.room).unwrap();
    assert_eq!(board.write(says("สาม")).unwrap().seq, 3);
    assert_eq!(m.texts(), ["หนึ่ง", "ครบ", "สาม"]);
}

#[test]
fn a_line_that_cannot_be_written_leaves_the_board_as_it_was() {
    let m = with_a_room(&["researcher"]);
    let mut board = Board::open(&m.app, &m.room).unwrap();
    board.write(says("หนึ่ง")).unwrap();
    let before = fs::read(m.board()).unwrap();
    fs::set_permissions(m.board(), fs::Permissions::from_mode(0o400)).unwrap();
    assert!(board.write(says("สอง")).is_err());
    assert_eq!(fs::read(m.board()).unwrap(), before);
    fs::set_permissions(m.board(), fs::Permissions::from_mode(0o600)).unwrap();
    assert_eq!(board.write(says("สอง")).unwrap().seq, 2, "its number was not used");
    // the board of a room that is gone does not come back
    files::remove(&m.app, &m.room).unwrap();
    assert!(board.write(says("สาม")).is_err());
    assert!(!m.board().exists());
    assert!(Board::open(&m.app, &m.room).is_err());
}

#[test]
fn a_long_answer_is_cut_and_says_so() {
    let m = with_a_room(&["researcher"]);
    let mut board = Board::open(&m.app, &m.room).unwrap();
    let whole = "ก".repeat(files::LINE / 3);
    assert_eq!(
        board.write(by("researcher", LineKind::Reply, &whole)).unwrap().text,
        whole
    );
    let cut = board
        .write(by("researcher", LineKind::Reply, &format!("{whole}ข")))
        .unwrap()
        .text;
    assert!(cut.len() <= files::LINE && cut.starts_with("กก") && !cut.contains('ข'));
    assert!(cut.ends_with(files::CUT), "{}", &cut[cut.len() - 200..]);
}

#[test]
fn lines_are_read_by_their_numbers() {
    let m = with_a_room(&["researcher"]);
    let mut board = Board::open(&m.app, &m.room).unwrap();
    for n in 1..=450 {
        board.write(says(&n.to_string())).unwrap();
    }
    let read = files::lines(&m.app, &m.kept_room(), 3, 5).unwrap();
    assert_eq!(read.iter().map(|line| line.seq).collect::<Vec<_>>(), [3, 4, 5]);
    let last = m.detail(&[]);
    assert_eq!(
        (last.lines.len(), last.lines[0].seq, last.earlier, last.item.last),
        (200, 251, true, 450)
    );
    assert_eq!(
        last.lines[0].on.as_deref().map(str::len),
        Some("2027-01-15 09:12".len())
    );
    let first = m.detail(&["before=51"]);
    assert_eq!((first.lines.len(), first.lines[49].seq, first.earlier), (50, 50, false));
    assert!(
        m.refused(&["query", "room", &m.room, "from=2"], None)
            .contains("before=")
    );
}

#[test]
fn one_chat_for_an_agent_in_a_room() {
    let m = with_a_room(&["researcher", "analyst"]);
    let chat = m.member("researcher");
    assert_eq!(m.member("researcher"), chat);
    assert_ne!(m.member("analyst"), chat);
    let meta = chat::stored(&m.app, &chat).unwrap();
    assert_eq!(meta["agent"], "researcher");
    assert_eq!(meta["cwd"], m.app.cwd().display().to_string());
    assert_eq!(meta[chat::ROOM], json!({"id": m.room, "read": 0}));
    assert_eq!(chat::in_room(&meta).as_deref(), Some(m.room.as_str()));
    // a thread of it is another chat, and one that was away comes back to its own
    let folder = m.app.cwd().display().to_string();
    let room = files::load(&m.app, &m.room).unwrap();
    let thread = NewThread {
        of: Of::Room(&room, 1),
        agent: "researcher",
        title: "ตรวจ",
    };
    let thread = files::new_thread(&m.app, &thread).unwrap();
    assert_ne!(thread, chat);
    files::save(&m.app, Some(&m.room), &form(&["analyst"], &folder)).unwrap();
    files::save(&m.app, Some(&m.room), &form(&["analyst", "researcher"], &folder)).unwrap();
    assert_eq!(m.member("researcher"), chat);
}

#[test]
fn chats_of_rooms_are_not_among_the_chats() {
    let m = with_a_room(&["researcher"]);
    let plain = chat::make(&m.app, Default::default()).unwrap();
    m.member("researcher");
    let room = files::load(&m.app, &m.room).unwrap();
    let thread = NewThread {
        of: Of::Room(&room, 1),
        agent: "researcher",
        title: "ตรวจ",
    };
    files::new_thread(&m.app, &thread).unwrap();
    let chats = m.chats();
    assert_eq!(chats.iter().map(|chat| chat.id.as_str()).collect::<Vec<_>>(), [plain]);
}

#[test]
fn a_thread_of_a_chat_stands_with_its_chat() {
    let m = with_a_room(&["researcher"]);
    let mut more = waja_core::config::Settings::new();
    more.insert("agent".into(), "researcher".into());
    let parent = chat::make(&m.app, more).unwrap();
    let thread = NewThread {
        of: Of::Chat(&parent, 4),
        agent: "researcher",
        title: "เทียบปีก่อน",
    };
    let thread = files::new_thread(&m.app, &thread).unwrap();
    let meta = chat::stored(&m.app, &thread).unwrap();
    assert_eq!(chat::in_room(&meta), None);
    let chats = m.chats();
    let [chat] = &chats[..] else { panic!("{chats:?}") };
    let [told] = &chat.threads[..] else { panic!("{chat:?}") };
    assert_eq!(
        (told.chat.as_str(), told.seq, told.state),
        (thread.as_str(), 4, ThreadState::Open)
    );
    assert_eq!((told.title.as_str(), told.agent.as_str()), ("เทียบปีก่อน", "researcher"));
}

/// A chat of an agent that said these, the user first.
fn talked(app: &App, says: &[&str]) -> String {
    let mut more = waja_core::config::Settings::new();
    more.insert("agent".into(), "researcher".into());
    let id = chat::make(app, more).unwrap();
    let roles = ["user", "assistant"].iter().cycle();
    let said = says.iter().zip(roles);
    let said = said.map(|(text, role)| json!({"role": role, "content": text}));
    let rows = std::iter::once(json!({"role": "system", "content": "x"})).chain(said);
    let file = chat::folder(app, &id).unwrap().join("messages.jsonl");
    fs::write(file, rows.map(|row| chat::line(&row)).collect::<String>()).unwrap();
    id
}

#[test]
fn the_place_of_a_thread_in_its_chat_is_kept() {
    let m = with_a_room(&["researcher"]);
    let chat = talked(&m.app, &["หนึ่ง", "ยอดลด", "สอง", "ยอดลด", "สาม", "จบ"]);
    let place = |said: &str| files::place(&m.app, &chat, said).unwrap();
    assert_eq!((place("หนึ่ง"), place("จบ")), (2, 7));
    assert_eq!(place("ยอดลด"), 5, "the last one that said it");
    assert_eq!((place("ไม่มีใครพูด"), place("x")), (7, 7), "else at the end");
    let begin = |seq: u64, title: &str| {
        let thread = NewThread {
            of: Of::Chat(&chat, seq),
            agent: "analyst",
            title,
        };
        files::new_thread(&m.app, &thread).unwrap()
    };
    begin(5, "ก");
    begin(99, "ข"); // of a chat that was cut since
    let told = |more: &[&str]| {
        let argv: Vec<&str> = ["query", "chat", &chat].iter().chain(more).copied().collect();
        let Query::Chat(told) = m.answer(&argv, None) else {
            panic!()
        };
        let items = told.items.into_iter().map(|item| match item {
            Item::User { text } | Item::Assistant { text, .. } => text,
            Item::Thread(thread) => format!("[{}]", thread.title),
            other => panic!("{other:?}"),
        });
        items.collect::<Vec<_>>()
    };
    assert_eq!(told(&[]), ["หนึ่ง", "ยอดลด", "สอง", "ยอดลด", "[ก]", "สาม", "จบ", "[ข]"]);
    // what is told live is behind it, so none may be missing here
    assert_eq!(told(&["until=3"]), ["หนึ่ง", "ยอดลด", "[ก]", "[ข]"]);
}

#[test]
fn a_deleted_chat_takes_its_threads() {
    let m = with_a_room(&["researcher"]);
    let (chat, other) = (talked(&m.app, &["หนึ่ง"]), talked(&m.app, &["สอง"]));
    let thread = |parent: &str| {
        let thread = NewThread {
            of: Of::Chat(parent, 1),
            agent: "analyst",
            title: "ก",
        };
        files::new_thread(&m.app, &thread).unwrap()
    };
    let (first, second, stays) = (thread(&chat), thread(&chat), thread(&other));
    let open = session::lock(&m.app, &second).unwrap();
    let said = m.refused(&["chat", "delete", &chat], None);
    assert!(said.contains("thread") && said.contains("open"), "{said}");
    assert_eq!(chat::folders(&m.app).len(), 5, "nothing is changed");
    drop(open);
    assert_eq!(m.answer(&["chat", "delete", &chat], None), Query::Ok {});
    let mut left = vec![other, stays];
    left.sort();
    assert_eq!(chat::folders(&m.app), left);
    assert!(!left.contains(&first));
}

/// The chat of Waja itself has no agent that could begin beside it.
#[test]
fn a_thread_begins_from_a_chat_of_an_agent_and_from_no_thread() {
    let m = with_a_room(&["researcher"]);
    let plain = chat::make(&m.app, Default::default()).unwrap();
    let own = talked(&m.app, &["หนึ่ง"]);
    let begin = |parent: &str| {
        let thread = NewThread {
            of: Of::Chat(parent, 1),
            agent: "analyst",
            title: "ก",
        };
        files::new_thread(&m.app, &thread)
    };
    let thread = begin(&own).unwrap();
    assert!(begin(&plain).unwrap_err().to_string().contains("of an agent"));
    assert!(begin(&thread).unwrap_err().to_string().contains("is a thread"));
    assert!(
        begin(&m.member("researcher"))
            .unwrap_err()
            .to_string()
            .contains("belongs to a room")
    );
}

#[test]
fn a_room_tells_its_threads_from_its_board() {
    let m = with_a_room(&["researcher", "analyst"]);
    let mut board = Board::open(&m.app, &m.room).unwrap();
    for thread in ["t1", "t2", "t3", "t4"] {
        let line = to(by("researcher", LineKind::Message, "โจทย์"), &["analyst"]);
        let title = Some(format!("เรื่อง {thread}"));
        board
            .write(BoardLine {
                thread: Some(thread.into()),
                title,
                ..line
            })
            .unwrap();
    }
    let ends = [
        ("t1", None),
        ("t2", Some(LineEnd::Failed)),
        ("t3", Some(LineEnd::Stopped)),
        ("t2", None),
    ];
    for (thread, end) in ends {
        let line = by("analyst", LineKind::Result, &"ผ".repeat(500));
        board
            .write(BoardLine {
                thread: Some(thread.into()),
                end,
                ..line
            })
            .unwrap();
    }
    let room = m.rooms().remove(0);
    let states: Vec<_> = room.threads.iter().map(|thread| thread.state).collect();
    assert_eq!(
        states,
        [
            ThreadState::Done,
            ThreadState::Done,
            ThreadState::Stopped,
            ThreadState::Open
        ]
    );
    assert_eq!((room.threads[1].seq, room.threads[1].agent.as_str()), (2, "analyst"));
    assert_eq!(room.threads[0].says.as_ref().unwrap().chars().count(), 400);
    assert_eq!(room.last, 8);
}

#[test]
fn who_has_no_answer_yet_is_known_from_the_board() {
    let m = with_a_room(&["researcher", "analyst"]);
    let mut board = Board::open(&m.app, &m.room).unwrap();
    let mut owed = |line: BoardLine| {
        board.write(line).unwrap();
        files::unanswered(&files::lines(&m.app, &m.kept_room(), 1, u64::MAX).unwrap())
    };
    let both = |seq: u64| Some((seq, vec!["researcher".to_string(), "analyst".to_string()]));
    let one = |seq: u64, id: &str| Some((seq, vec![id.to_string()]));
    let reply = |agent: &str, about: u64| BoardLine {
        about: Some(about),
        ..by(agent, LineKind::Reply, "ตอบ")
    };
    assert_eq!(owed(to(says("ก"), &["researcher", "analyst"])), both(1));
    // what is said on the way, to another one, or in a thread is no answer to the user
    assert_eq!(owed(by("researcher", LineKind::Message, "กำลังดู")), both(1));
    assert_eq!(owed(to(reply("researcher", 1), &["analyst"])), both(1));
    assert_eq!(
        owed(BoardLine {
            end: Some(LineEnd::Stopped),
            ..reply("researcher", 1)
        }),
        both(1)
    );
    assert_eq!(owed(reply("researcher", 1)), one(1, "analyst"));
    assert_eq!(owed(reply("analyst", 1)), None);
    // the next message counts alone, also when an older one is answered behind it
    assert_eq!(owed(to(says("ข"), &["analyst"])), one(7, "analyst"));
    assert_eq!(owed(reply("analyst", 1)), one(7, "analyst"));
    let thread = BoardLine {
        thread: Some("t1".into()),
        title: Some("เรื่อง".into()),
        ..to(says("ค"), &["researcher"])
    };
    assert_eq!(owed(thread), one(7, "analyst"));
    assert!(m.rooms()[0].rests);
    let folder = m.app.cwd().display().to_string();
    files::save(&m.app, Some(&m.room), &form(&["researcher"], &folder)).unwrap();
    assert!(!m.rooms()[0].rests, "who is gone owes nothing");
}

#[test]
fn an_agent_that_leads_others_is_not_deleted() {
    let m = with_a_room(&["researcher"]);
    let folder = m.app.cwd().display().to_string();
    let ann = m.hire("แอน");
    files::save(&m.app, Some(&m.room), &form(&[&ann, "researcher"], &folder)).unwrap();
    let before = m.kept();
    let said = m.refused(&["agent", "delete", &ann], None);
    assert!(said.contains("รายงานเดือน"), "{said}");
    assert_eq!(m.kept(), before);
    let Query::Agent(detail) = m.answer(&["query", "agent", &ann], None) else {
        panic!("it is there")
    };
    assert_eq!((detail.rooms, detail.leads), (1, vec!["รายงานเดือน".to_string()]));
}

#[test]
fn an_agent_that_is_deleted_leaves_its_rooms() {
    let m = with_a_room(&["researcher"]);
    let folder = m.app.cwd().display().to_string();
    let ann = m.hire("แอน");
    files::save(&m.app, Some(&m.room), &form(&["researcher", &ann], &folder)).unwrap();
    let alone = files::save(&m.app, None, &form(&[&ann], &folder)).unwrap().id;
    let chat = m.member(&ann);
    let Query::Agent(detail) = m.answer(&["query", "agent", &ann], None) else {
        panic!("it is there")
    };
    assert_eq!((detail.rooms, detail.leads.len()), (2, 0));
    assert_eq!(detail.chats, 0, "a chat of a room is no chat of its own");
    assert_eq!(m.answer(&["agent", "delete", &ann], None), Query::Ok {});
    let room = files::load(&m.app, &m.room).unwrap();
    assert_eq!(
        (room.agents, room.lead.as_deref()),
        (vec!["researcher".to_string()], Some("researcher"))
    );
    let alone = files::load(&m.app, &alone).unwrap();
    assert_eq!((alone.agents.len(), alone.lead), (0, None));
    // what it said is still there, and Waja does not go on in its place
    let said = m.refused(&["chat", "release", &chat], None);
    assert!(said.contains("room"), "{said}");
}

#[test]
fn a_room_with_an_open_chat_is_not_deleted() {
    let m = with_a_room(&["researcher", "analyst"]);
    let chat = m.member("researcher");
    m.member("analyst");
    let lock = session::lock(&m.app, &chat).unwrap();
    let before = m.kept();
    let said = m.refused(&["room", "delete", &m.room], None);
    assert!(said.contains("open"), "{said}");
    assert_eq!(m.kept(), before);
    assert_eq!(chat::folders(&m.app).len(), 2);
    drop(lock);
}

#[test]
fn a_deleted_room_takes_its_chats_and_no_work_files() {
    let m = with_a_room(&["researcher", "analyst"]);
    let work = m.app.cwd().join("report.md");
    fs::write(&work, "x").unwrap();
    m.member("researcher");
    m.member("analyst");
    let room = files::load(&m.app, &m.room).unwrap();
    let thread = NewThread {
        of: Of::Room(&room, 1),
        agent: "analyst",
        title: "ตรวจ",
    };
    files::new_thread(&m.app, &thread).unwrap();
    // of one that has left, and of nobody here
    let folder = m.app.cwd().display().to_string();
    files::save(&m.app, Some(&m.room), &form(&["researcher"], &folder)).unwrap();
    let plain = chat::make(&m.app, Default::default()).unwrap();
    assert_eq!(m.answer(&["room", "delete", &m.room], None), Query::Ok {});
    assert_eq!(chat::folders(&m.app), [plain]);
    assert_eq!(fs::read_to_string(work).unwrap(), "x");
    assert!(m.kept().is_empty() && m.rooms().is_empty());
    assert!(m.refused(&["room", "delete", &m.room], None).contains("No room"));
}

#[test]
fn a_chat_of_a_room_has_no_schedule_and_no_mail() {
    let m = with_a_room(&["researcher"]);
    let folder = m.app.home().to_path_buf();
    fs::create_dir_all(&folder).unwrap();
    fs::write(
        folder.join("config.json"),
        json!({"session_messaging": true}).to_string(),
    )
    .unwrap();
    let member = m.member("researcher");
    let mut more = waja_core::config::Settings::new();
    more.insert("agent".into(), "researcher".into());
    let parent = chat::make(&m.app, more).unwrap();
    let thread = NewThread {
        of: Of::Chat(&parent, 1),
        agent: "researcher",
        title: "ตรวจ",
    };
    let thread = files::new_thread(&m.app, &thread).unwrap();
    let given = json!({"add": {"when": "daily 09:00", "text": "x"}});
    for id in [&member, &thread] {
        let said = m.refused(&["chat", "schedule", id], Some(given.clone()));
        assert!(said.contains("room") || said.contains("thread"), "{said}");
        assert!(m.refused(&["chat", "move", id], None).contains(id.as_str()));
        let app = boot::boot(m.world.boot(), &TABLE, None).expect("boot");
        chat::load(&app, id, false).unwrap();
        let said = run(async { waja_core::commands::run(&app, "/schedule daily 09:00 hello").await });
        assert!(said.is_err(), "{id}");
        let meta = chat::stored(&m.app, id).unwrap();
        assert!(schedule::of(&meta).is_empty(), "{meta:?}");
        assert!(!waja_ext::tools::takes_mail(&m.app, id), "{id}");
    }
    assert!(waja_ext::tools::takes_mail(&m.app, &parent));
}

/// What the user sets for a room, without who is in it.
fn set(m: &Machine, rules: Value) -> Result<RoomRules, String> {
    let folder = m.app.cwd().display().to_string();
    let mut form = form(&["researcher", "analyst"], &folder).value();
    form.as_object_mut().unwrap().extend(rules.as_object().unwrap().clone());
    let (code, said) = m.ask(&["room", "save", &m.room], Some(form));
    match code {
        0 => Ok(m.rooms()[0].rules.clone()),
        _ => Err(said),
    }
}

#[test]
fn a_room_that_was_saved_before_it_had_rules_is_as_it_was() {
    let m = with_a_room(&["researcher"]);
    let file = m.app.home().join("rooms").join(&m.room).join("room.json");
    let folder = m.app.cwd().display().to_string();
    let old = json!({"v": 1, "name": "x", "folder": folder, "agents": ["researcher"], "lead": "researcher"});
    fs::write(&file, old.to_string()).unwrap();
    assert_eq!(files::load(&m.app, &m.room).unwrap().rules, RoomRules::default());
    // and one that is as it is by itself looks like that to an older Waja
    m.answer(&["room", "save", &m.room], Some(form(&["researcher"], &folder).value()));
    let kept: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    let names: Vec<&String> = kept.as_object().unwrap().keys().collect();
    assert_eq!(names, ["v", "name", "folder", "agents", "lead"]);
}

#[test]
fn the_rules_of_a_room_are_kept_one_by_one() {
    let m = with_a_room(&["researcher", "analyst"]);
    let data = m.app.home().display().to_string();
    let all = json!({"title": " ปิดยอด ", "instructions": "ตอบสั้น ๆ\r\nเป็นภาษาไทย", "no_reply": "wait",
        "look": {"face": "fox", "color": "teal"}, "at_once": 1, "handoffs": 4, "browser": "lead", "memory": true,
        "folders": [data]});
    let rules = set(&m, all).unwrap();
    assert_eq!((rules.title.as_str(), rules.at_once), ("ปิดยอด", 1));
    assert_eq!(rules.instructions, "ตอบสั้น ๆ\nเป็นภาษาไทย");
    // what is not said stays, null is as it is by itself
    let wanted = RoomRules {
        title: String::new(),
        look: None,
        handoffs: 24,
        ..rules
    };
    assert_eq!(
        set(&m, json!({"title": "", "look": null, "handoffs": 24})),
        Ok(wanted.clone())
    );
    assert_eq!(set(&m, json!({})), Ok(wanted.clone()));
    // also when an agent goes
    files::without(&m.app, "analyst").unwrap();
    assert_eq!(files::load(&m.app, &m.room).unwrap().rules, wanted);
}

#[test]
fn rules_that_cannot_be_kept_are_refused_and_nothing_is_written() {
    let m = with_a_room(&["researcher", "analyst"]);
    let own = m.app.cwd().display().to_string();
    let data = m.app.home().display().to_string();
    let before = m.kept();
    for (wrong, why) in [
        (json!({"title": "ก".repeat(81)}), "80"),
        (json!({"title": "a\nb"}), "title"),
        (json!({"instructions": "a".repeat(8193)}), "8 KB"),
        (json!({"instructions": "a\u{1}"}), "instructions"),
        (json!({"at_once": 9}), "at_once"),
        (json!({"handoffs": 100}), "handoffs"),
        (json!({"no_reply": "guess"}), "no_reply"),
        (json!({"folders": [format!("{data}/none")]}), "not there"),
        (json!({"folders": [own]}), "already"),
        (json!({"folders": [data, data]}), "already"),
        (json!({"folders": ["data"]}), "whole path"),
    ] {
        let said = set(&m, wrong.clone()).unwrap_err();
        assert!(said.contains(why), "{wrong}: {said}");
    }
    assert_eq!(m.kept(), before);
}

#[test]
fn a_folder_that_is_gone_since_hinders_no_other_change() {
    let m = with_a_room(&["researcher", "analyst"]);
    let data = m.app.home().join("data");
    fs::create_dir(&data).unwrap();
    let folder = data.display().to_string();
    set(&m, json!({"folders": [folder]})).unwrap();
    fs::remove_dir(&data).unwrap();
    let rules = set(&m, json!({"folders": [folder], "at_once": 2})).unwrap();
    assert_eq!((rules.folders, rules.at_once), (vec![folder], 2));
}

#[test]
fn a_rule_that_cannot_be_read_breaks_the_room_and_is_not_guessed() {
    let m = with_a_room(&["researcher"]);
    let file = m.app.home().join("rooms").join(&m.room).join("room.json");
    let kept: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    for (rule, value) in [
        ("no_reply", json!("ask")),
        ("at_once", json!(40)),
        ("browser", json!(1)),
    ] {
        let mut kept = kept.clone();
        kept[rule] = value;
        fs::write(&file, kept.to_string()).unwrap();
        let broken = m.rooms()[0].broken.clone().unwrap();
        assert!(broken.contains(rule), "{broken}");
    }
}

// ---- a new beginning ----

impl Machine {
    /// Two lines, a thread, and the chat of an agent in which something was said. Gives both chats.
    fn talked_over(&self, agent: &str) -> (String, String) {
        let room = self.kept_room();
        let mut board = Board::open(&self.app, &self.room).unwrap();
        board.write(to(says("หนึ่ง"), &[agent])).unwrap();
        let thread = NewThread {
            of: Of::Room(&room, board.last() + 1),
            agent,
            title: "ตรวจ",
        };
        let thread = files::new_thread(&self.app, &thread).unwrap();
        let begins = BoardLine {
            thread: Some(thread.clone()),
            title: Some("ตรวจ".into()),
            ..to(says("ตรวจทุกแถว"), &[agent])
        };
        board.write(begins).unwrap();
        (self.member(agent), thread)
    }

    /// What `room.json` is once the user has deleted all up to this line, and nothing else is done yet.
    fn says_cleared(&self, line: u64) {
        let file = self.board().with_file_name("room.json");
        let mut kept: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
        (kept["cleared"], kept["since"]) = (line.into(), line.into());
        fs::write(&file, kept.to_string()).unwrap();
    }

    fn has_chat(&self, id: &str) -> bool {
        chat::stored(&self.app, id).is_ok()
    }

    /// A chat with these fields in its meta.
    fn chat_with(&self, more: Value) -> String {
        chat::make(&self.app, more.as_object().unwrap().clone()).unwrap()
    }
}

#[test]
fn a_new_conversation_leaves_the_board_and_gives_new_chats() {
    let m = with_a_room(&["researcher"]);
    let (old, thread) = m.talked_over("researcher");
    assert!(m.detail(&[]).item.rests, "nobody has answered yet");
    let room = files::renew(&m.app, &m.room).unwrap();
    assert_eq!((room.since, room.cleared), (2, 0));
    let RoomDetail { item, lines, .. } = m.detail(&[]);
    assert_eq!((item.since, item.last, item.rests, lines.len()), (2, 2, false, 2));
    assert_eq!(item.threads.len(), 1);
    let new = m.member("researcher");
    assert_ne!(new, old);
    assert_eq!(m.member("researcher"), new, "one chat for a conversation");
    assert!(m.has_chat(&old) && m.has_chat(&thread));
    // it knows all of the board that it may not read
    let meta = chat::stored(&m.app, &new).unwrap();
    assert_eq!(meta["room"], json!({"id": m.room, "read": 2, "since": 2}));
    // what the user sets later leaves it as it is, and nobody sets it from outside
    let folder = m.app.cwd().display().to_string();
    let mut form = form(&["researcher"], &folder).value();
    form["since"] = 0.into();
    m.answer(&["room", "save", &m.room], Some(form));
    assert_eq!(m.kept_room().since, 2);
    // a room that is deleted takes the chats of all its conversations
    m.answer(&["room", "delete", &m.room], None);
    assert!([old, new, thread].iter().all(|chat| !m.has_chat(chat)));
}

#[test]
fn what_was_said_is_deleted_and_nothing_else() {
    let m = with_a_room(&["researcher", "analyst"]);
    let rules = json!({"title": "ปิดยอด", "instructions": "ตอบสั้น"});
    let rules = set(&m, rules).unwrap();
    let work = m.app.cwd().join("work.txt");
    fs::write(&work, "งาน").unwrap();
    let (member, thread) = m.talked_over("researcher");
    let helper = m.chat_with(json!({"parent_chat": member}));
    let helps_it = m.chat_with(json!({"parent_chat": helper}));
    let other = files::save(&m.app, None, &form(&["researcher"], &m.app.cwd().display().to_string())).unwrap();
    let elsewhere = files::chat_of(&m.app, &other, "researcher").unwrap();
    let own = m.chat_with(json!({"title": "ของฉัน"}));
    assert_eq!(files::clear(&m.app, &m.room).unwrap(), Vec::<String>::new());
    let RoomDetail {
        item, lines, earlier, ..
    } = m.detail(&[]);
    assert!(lines.is_empty() && !earlier && item.threads.is_empty() && !item.rests);
    assert_eq!((item.last, item.since, item.rules), (2, 2, rules));
    // Waja 0.2.7 counts from the last line that it finds
    let left = fs::read_to_string(m.board()).unwrap();
    let line: Value = serde_json::from_str(left.trim_end()).unwrap();
    assert_eq!(
        (left.lines().count(), &line["seq"], &line["kind"]),
        (1, &json!(2), &json!("inform"))
    );
    assert!(!left.contains("หนึ่ง") && !left.contains("researcher"), "{left}");
    assert_eq!(files::finish(&m.app, &m.kept_room()), Vec::<String>::new());
    assert_eq!(fs::read_to_string(m.board()).unwrap(), left);
    assert_eq!(m.board().metadata().unwrap().permissions().mode() & 0o777, 0o600);
    for gone in [&member, &thread, &helper, &helps_it] {
        assert!(!m.has_chat(gone));
    }
    assert!(m.has_chat(&elsewhere) && m.has_chat(&own));
    assert_eq!(fs::read_to_string(work).unwrap(), "งาน");
    // the numbers go on, so that nobody takes a new line for one that they have read
    let new = m.member("researcher");
    let mut board = Board::open(&m.app, &m.room).unwrap();
    assert_eq!(board.write(says("ใหม่")).unwrap().seq, 3);
    assert_eq!(files::finish(&m.app, &m.kept_room()), Vec::<String>::new());
    assert!(m.has_chat(&new));
    assert_eq!(m.texts(), ["ใหม่"]);
}

#[test]
fn a_delete_that_was_cut_off_shows_nothing_and_goes_on_later() {
    // the computer went off behind each of the steps: the word in the file, the board, some of the chats
    for steps in 0..3 {
        let m = with_a_room(&["researcher"]);
        let (member, thread) = m.talked_over("researcher");
        let helper = m.chat_with(json!({"parent_chat": member}));
        let helps_it = m.chat_with(json!({"parent_chat": helper}));
        m.says_cleared(2);
        if steps > 0 {
            fs::write(m.board(), "").unwrap();
        }
        if steps > 1 {
            chat::discard(&m.app, &thread).unwrap();
            chat::discard(&m.app, &helps_it).unwrap();
        }
        let RoomDetail { item, lines, .. } = m.detail(&[]);
        assert!(lines.is_empty() && item.threads.is_empty() && !item.rests, "{steps}");
        assert_eq!(item.last, 2);
        assert!(m.detail(&["before=2"]).lines.is_empty());
        let mut board = Board::open(&m.app, &m.room).unwrap();
        assert_eq!(board.write(says("ใหม่")).unwrap().seq, 3, "{steps}");
        assert_eq!(files::finish(&m.app, &m.kept_room()), Vec::<String>::new());
        let all = [&member, &thread, &helper, &helps_it];
        assert!(all.iter().all(|chat| !m.has_chat(chat)), "{steps}");
        assert!(!fs::read_to_string(m.board()).unwrap().contains("หนึ่ง"), "{steps}");
        assert_eq!(m.texts(), ["ใหม่"]);
    }
}

#[test]
fn nothing_is_deleted_while_a_chat_of_the_room_is_open() {
    let m = with_a_room(&["researcher"]);
    let (member, thread) = m.talked_over("researcher");
    let before = m.kept();
    let lock = session::lock(&m.app, &thread).unwrap();
    let why = files::clear(&m.app, &m.room).unwrap_err().to_string();
    assert!(why.contains(&thread) && why.contains("Stop the room first"), "{why}");
    drop(lock);
    // nor one of a helper, which only its chat leads to
    let helper = m.chat_with(json!({"parent_chat": member}));
    let lock = session::lock(&m.app, &helper).unwrap();
    assert!(files::clear(&m.app, &m.room).is_err());
    assert_eq!(m.kept(), before);
    assert!(m.has_chat(&member) && m.has_chat(&thread));
    // one that is opened in the last moment keeps the chat that leads to it, so that both go the next time
    let left = files::discard(&m.app, [member.clone()]);
    assert!(left.len() == 1 && left[0].contains(&helper), "{left:?}");
    assert!(m.has_chat(&member) && m.has_chat(&helper));
    drop(lock);
    assert_eq!(files::clear(&m.app, &m.room).unwrap(), Vec::<String>::new());
    assert!(!m.has_chat(&member) && !m.has_chat(&helper));
}

/// The last lines were not on the disk yet when the computer went off, and what `room.json` says was.
#[test]
fn no_number_of_a_line_is_used_twice() {
    let m = with_a_room(&["researcher"]);
    m.talked_over("researcher");
    files::renew(&m.app, &m.room).unwrap();
    let text = fs::read_to_string(m.board()).unwrap();
    let first = text.split_inclusive('\n').next().unwrap();
    fs::write(m.board(), first).unwrap();
    assert_eq!(m.detail(&[]).item.last, 2);
    // its agent has a chat, and what it was called with is lost too
    let member = m.member("researcher");
    assert_eq!(files::clear(&m.app, &m.room).unwrap(), Vec::<String>::new());
    assert!(!m.has_chat(&member));
    let mut board = Board::open(&m.app, &m.room).unwrap();
    assert_eq!(board.write(says("ใหม่")).unwrap().seq, 4);
    assert_ne!(m.member("researcher"), member);
}

#[test]
fn a_place_in_the_board_that_cannot_be_read_breaks_the_room() {
    let m = with_a_room(&["researcher"]);
    m.says_cleared(2);
    let file = m.board().with_file_name("room.json");
    let text = fs::read_to_string(&file)
        .unwrap()
        .replace("\"cleared\":2", "\"cleared\":\"2\"");
    fs::write(&file, text).unwrap();
    assert!(files::load(&m.app, &m.room).is_err());
}

// ---- its memory and its times ----

impl Machine {
    fn changed(&self, argv: &[&str], input: Value) -> RoomDetail {
        match self.answer(argv, Some(input)) {
            Query::Room(detail) => *detail,
            other => panic!("{other:?}"),
        }
    }

    fn notes(&self) -> Vec<(String, String, bool)> {
        let notes = self.detail(&[]).notes.into_iter();
        notes.map(|note| (note.key, note.value, note.waiting)).collect()
    }
}

fn note(key: &str, value: &str, waiting: bool) -> (String, String, bool) {
    (key.into(), value.into(), waiting)
}

/// Somebody may have it open while the user deletes the room.
#[test]
fn a_note_does_not_bring_a_deleted_room_back() {
    let m = with_a_room(&["researcher"]);
    let room = m.kept_room();
    let notes = files::notes(&m.app, &room).unwrap();
    let folder = m.board().parent().unwrap().to_path_buf();
    m.answer(&["room", "delete", &m.room], None);
    let why = notes.propose("units", "หน่วยเป็นพันบาท").unwrap_err();
    assert_eq!(why.to_string(), "The room is gone");
    assert!(!folder.exists());
}

#[test]
fn the_user_decides_what_a_room_remembers() {
    let m = with_a_room(&["researcher"]);
    let room = m.kept_room();
    let notes = files::notes(&m.app, &room).unwrap();
    notes.propose("units", "หน่วยเป็นพันบาท").unwrap();
    notes.propose("fiscal", "ปีบัญชีเริ่มเมษายน").unwrap();
    assert_eq!(notes.section().unwrap(), None, "no prompt holds what waits");
    let read = |value: &str| json!({"value": value, "waiting": true});
    // only as it was read
    let why = m.refused(&["room", "keep", &m.room, "units"], Some(read("หน่วยเป็นล้านบาท")));
    assert!(why.contains("changed since it was read"), "{why}");
    let detail = m.changed(&["room", "keep", &m.room, "units"], read("หน่วยเป็นพันบาท"));
    assert_eq!(detail.item.id, m.room);
    m.changed(&["room", "forget", &m.room, "fiscal"], read("ปีบัญชีเริ่มเมษายน"));
    m.changed(&["room", "note", &m.room], json!({"key": "tone", "value": "ตอบสั้น"}));
    assert_eq!(
        m.notes(),
        [note("tone", "ตอบสั้น", false), note("units", "หน่วยเป็นพันบาท", false)]
    );
    let file = m.board().with_file_name("memory.json");
    assert_eq!(file.metadata().unwrap().permissions().mode() & 0o777, 0o600);
    // what the memory of an agent refuses is refused here too
    for (key, value) in [("a", "password=hunter2"), ("-a", "x"), ("a", ""), ("a b", "x")] {
        m.refused(&["room", "note", &m.room], Some(json!({"key": key, "value": value})));
        assert!(notes.propose(key, value).is_err(), "{key}: {value}");
    }
    m.refused(&["room", "note", "nowhere"], Some(json!({"value": "x"})));
    assert_eq!(m.notes().len(), 2);
    // it is of the room, not of what was said there
    files::clear(&m.app, &m.room).unwrap();
    assert_eq!(m.notes().len(), 2);
    m.answer(&["room", "delete", &m.room], None);
    assert!(!file.exists());
}

#[test]
fn a_message_is_set_for_a_room_and_taken_back() {
    let m = with_a_room(&["researcher", "analyst"]);
    let schedule = ["room", "schedule", &m.room];
    let daily = json!({"when": "daily 09:00", "text": "สรุปยอด", "to": ["analyst"]});
    m.changed(&schedule, json!({"add": {"when": "every 30d", "text": "ทบทวน"}}));
    let detail = m.changed(&schedule, json!({"add": daily}));
    let set: Vec<_> = detail
        .routines
        .iter()
        .map(|one| (&*one.when, &*one.text, &one.to))
        .collect();
    // the next one first
    assert_eq!(
        set,
        [
            ("daily 09:00", "สรุปยอด", &vec!["analyst".to_string()]),
            ("every 30d", "ทบทวน", &vec![])
        ]
    );
    assert!(
        detail
            .routines
            .iter()
            .all(|one| one.on.is_some() && one.missed.is_none())
    );
    let file = m.board().with_file_name("routines.json");
    assert_eq!(file.metadata().unwrap().permissions().mode() & 0o777, 0o600);
    assert!(
        !fs::read_to_string(&file).unwrap().contains("\"on\""),
        "it is told, never kept"
    );
    let before = fs::read(&file).unwrap();
    for (wrong, why) in [
        (json!({"add": {"when": "sometimes", "text": "x"}}), "every 30m"),
        (json!({"add": {"when": "daily 09:00", "text": "/compact"}}), "every 30m"),
        (
            json!({"add": {"when": "daily 09:00", "text": "x", "to": ["designer"]}}),
            "designer is not in the room",
        ),
        (
            json!({"add": {"when": "daily 09:00", "text": "x", "to": "analyst"}}),
            "It is",
        ),
        (json!({"add": {"when": "daily 09:00"}}), "It is"),
        (
            json!({"remove": {"when": "daily 09:00", "text": "สรุปยอด"}}),
            "no such message",
        ),
        (json!({}), "It is"),
    ] {
        let said = m.refused(&schedule, Some(wrong.clone()));
        assert!(said.contains(why), "{wrong}: {said}");
    }
    assert_eq!(fs::read(&file).unwrap(), before);
    assert_eq!(m.changed(&schedule, json!({"remove": daily})).routines.len(), 1);
    for n in 0..19 {
        m.changed(&schedule, json!({"add": {"when": "every 1h", "text": format!("{n}")}}));
    }
    let more = json!({"add": {"when": "every 1h", "text": "x"}});
    assert!(m.refused(&schedule, Some(more.clone())).contains("Up to 20"));
    // a file of a later Waja is not written over, and the board is there all the same
    fs::write(&file, r#"{"v":2,"routines":[]}"#).unwrap();
    assert!(m.refused(&schedule, Some(more)).contains("newer Waja"));
    assert!(m.detail(&[]).routines.is_empty());
}
