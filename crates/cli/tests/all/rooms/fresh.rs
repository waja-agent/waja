//! A new conversation, shorter ones and none any more, as real processes.

use super::*;

const HANDOFF: &str = "## Objective\nHIDDEN ปิดยอด\n## Requirements\n- none\n## Decisions\n- none\n## Work State\n\
                       ### Completed\n- saved\n### Active\n- none\n### Blocked\n- none\n## Next Move\n- verify\n\
                       ## Relevant Files\n- none\n## Important Context\n- none";
const THREE: [(&str, Files); 3] = [("ann", Files::Read), ("ben", Files::Read), ("cat", Files::Read)];

impl App {
    fn begins_anew(&mut self) {
        self.link.say(&ToKeeper::RoomNewTalk {
            room: self.room.clone(),
        });
    }

    fn compacts(&mut self) {
        self.link.say(&ToKeeper::RoomCompact {
            room: self.room.clone(),
            rights: unasked(),
        });
    }

    fn clears(&mut self) {
        self.link.say(&ToKeeper::RoomClear {
            room: self.room.clone(),
        });
    }

    fn is_gone(&self, chat: u64) -> bool {
        let gone = |line: &FromKeeper| matches!(line, FromKeeper::Gone { number, .. } if *number == chat);
        self.heard.iter().any(gone)
    }

    fn changed(&self) -> usize {
        let changed = |line: &&FromKeeper| matches!(line, FromKeeper::RoomChanged { .. });
        self.heard.iter().filter(changed).count()
    }

    fn until_changed(&mut self) {
        self.until("another room", |app| app.changed() > 0);
    }

    /// How far each of the rooms was that this one was told of.
    fn compacted(&self) -> Vec<Option<(u64, u64)>> {
        let rooms = self.heard.iter().filter_map(|line| match line {
            FromKeeper::Rooms(rooms) => Some(rooms.iter().find_map(|now| now.compacts)),
            _ => None,
        });
        let mut told: Vec<_> = rooms.collect();
        told.dedup();
        told
    }

    fn until_compacted(&mut self) {
        self.until("shorter", |app| {
            let told = app.compacted();
            told.iter().any(Option::is_some) && told.last() == Some(&None)
        });
    }
}

impl Stage {
    fn has_chat(&self, id: &str) -> bool {
        self.home
            .machine
            .home()
            .join("chats")
            .join(id)
            .join("meta.json")
            .is_file()
    }

    /// All that an agent was sent with a request.
    fn sent(&self, agent: &str, request: usize) -> String {
        let asked = self.cast.asked.lock().unwrap();
        let mut own = asked.iter().filter(|(who, _)| who == agent);
        own.nth(request).expect("the request").1["messages"].to_string()
    }
}

fn long(text: &str) -> String {
    format!("{text} {}", "ยอดของสาขา ".repeat(200))
}

fn starts_a_thread(to: &str) -> Reply {
    let order = json!({"action": "thread", "to": [to], "title": "ตรวจ", "text": "ตรวจทุกแถว"}).to_string();
    at_once(chat_tool_calls(&[("t1", "room", &order)]).body)
}

fn uses_the_room(order: Value) -> Reply {
    at_once(chat_tool_calls(&[("t1", "room", &order.to_string())]).body)
}

#[test]
fn nothing_is_over_while_somebody_works() {
    let stage = stage(&THREE);
    let (first, go) = in_two("หนึ่ง", "");
    let (alone, thread_goes) = in_two("สอง", "");
    stage.says("ann", vec![first, starts_a_thread("ben"), says("เริ่มแล้ว")]);
    stage.says("ben alone", vec![alone]);
    let mut app = stage.app();
    let mut refused = 0;
    let mut all_refused = |app: &mut App| {
        let before = std::fs::read(stage.board_file()).unwrap();
        app.begins_anew();
        app.compacts();
        app.clears();
        refused += 3;
        app.until("refused", |app| app.refused().len() == refused);
        assert!(app.refused().iter().all(|why| why.contains("Stop the room first")));
        assert_eq!(std::fs::read(stage.board_file()).unwrap(), before);
    };
    app.say("เริ่ม", &["ann"]);
    app.until_works("ann");
    all_refused(&mut app);
    go.send(()).unwrap();
    app.until_lines(2);
    app.until_quiet();
    // a thread of the room is a part of it
    app.say("ให้เบนตรวจ", &["ann"]);
    app.until("only the thread", |app| {
        app.doing("ann").is_none() && app.doing("ben").is_some_and(|now| now.doing == Doing::Works)
    });
    all_refused(&mut app);
    thread_goes.send(()).unwrap();
    app.until("a result", |app| {
        app.lines().iter().any(|line| line.kind == LineKind::Result)
    });
    app.until_quiet();
    app.begins_anew();
    app.until_changed();
}

#[test]
fn a_new_conversation_knows_nothing_of_the_one_before() {
    let stage = stage(&THREE);
    stage.says("ann", vec![says("รับทราบ")]);
    let mut app = stage.app();
    app.say("รหัสคือ 7741", &["ann"]);
    app.until_lines(2);
    app.until_quiet();
    app.attach(7, "ann");
    let old = app.held("ann").unwrap().chat.unwrap();
    app.begins_anew();
    app.until_changed();
    app.until("its chat is closed", |app| app.is_gone(7));
    assert!(stage.has_chat(&old), "it stays with the room");
    let RoomDetail { item, lines, .. } = stage.detail();
    assert_eq!((item.since, lines.len()), (2, 2), "the user still sees it");
    stage.says(
        "ann",
        vec![
            uses_the_room(json!({"action": "read", "line": 1})),
            uses_the_room(json!({"action": "read"})),
            uses_the_room(json!({"action": "thread", "to": ["ben"], "title": "ก", "text": "ข", "line": 1})),
            says("ไม่รู้"),
        ],
    );
    app.say("รหัสคืออะไร", &["ann"]);
    app.until_lines(4);
    // nor does the user begin a thread from it with an app that still offers that
    app.until_quiet();
    app.link.say(&ToKeeper::RoomThread(waja_protocol::keeper::NewThread {
        room: Some(app.room.clone()),
        chat: None,
        seq: 2,
        quote: None,
        agent: "ben".into(),
        title: "ก".into(),
        text: "ข".into(),
        rights: unasked(),
    }));
    app.until("refused", |app| {
        app.refused()
            .iter()
            .any(|why| why.contains("conversation that is over"))
    });
    let sent = stage.sent("ann", 4);
    assert!(!sent.contains("7741") && !sent.contains("รับทราบ"), "{sent}");
    assert!(
        sent.contains("รหัสคืออะไร") && sent.contains("conversation that is over"),
        "{sent}"
    );
    assert_eq!(app.changed(), 1);
}

#[test]
fn what_nobody_has_answered_is_over_with_its_conversation() {
    let stage = stage(&THREE);
    let (first, _go) = in_two("หนึ่ง", "");
    stage.says("ann", vec![first]);
    let mut app = stage.app();
    app.say("เริ่ม", &["ann"]);
    app.until_works("ann");
    app.link.say(&ToKeeper::RoomStop { room: app.room.clone() });
    app.until("at rest", |app| app.now().is_some_and(|now| now.rests));
    app.begins_anew();
    app.until_changed();
    app.until("quiet", |app| app.now().is_none());
    assert!(!stage.detail().item.rests);
    app.goes_on();
    app.until("refused", |app| !app.refused().is_empty());
}

#[test]
fn each_agent_keeps_a_summary_and_who_cannot_is_told() {
    let stage = stage(&THREE);
    stage.says("ann", vec![says(&long("แอนตอบ"))]);
    stage.says("ben", vec![says(&long("เบนตอบ"))]);
    stage.plays("?", |body| match body["messages"].to_string().contains("เบนตอบ") {
        true => says("no summary"),
        false => says(HANDOFF),
    });
    let mut app = stage.app();
    app.say(&long("เริ่ม"), &["ann", "ben"]);
    app.until_lines(3);
    app.until_quiet();
    app.compacts();
    app.until_compacted();
    app.until("who could not", |app| !app.refused().is_empty());
    let refused = app.refused();
    assert!(refused.len() == 1 && refused[0].contains("ben: "), "{refused:?}");
    assert!(!refused[0].contains("ann"), "{refused:?}");
    // the third one has said nothing yet
    assert!(app.compacted().contains(&Some((0, 2))), "{:?}", app.compacted());
    assert_eq!(app.lines().len(), 3, "the board stays as it is");
    app.say("ต่อ", &["ann"]);
    app.until_lines(5);
    let sent = stage.sent("ann", 1);
    assert!(sent.contains("HIDDEN") && !sent.contains("แอนตอบ"), "{sent}");
}

#[test]
fn all_who_cannot_keep_a_summary_are_told_in_one_sentence() {
    let stage = stage(&THREE);
    stage.says("ann", vec![says(&long("แอนตอบ"))]);
    stage.says("ben", vec![says(&long("เบนตอบ"))]);
    stage.plays("?", |_| says("no summary"));
    let mut app = stage.app();
    app.say(&long("เริ่ม"), &["ann", "ben"]);
    app.until_lines(3);
    app.until_quiet();
    app.compacts();
    app.until("who could not", |app| !app.refused().is_empty());
    let refused = app.refused();
    let [text] = &refused[..] else { panic!("{refused:?}") };
    assert!(text.contains("ann: ") && text.contains("; "), "{text}");
    assert!(!text.contains(".;") && text.ends_with("unchanged."), "{text}");
}

#[test]
fn what_is_said_meanwhile_waits_and_a_stop_ends_it() {
    let stage = stage(&THREE);
    let mut app = stage.app();
    app.compacts();
    app.until("nothing to do", |app| !app.refused().is_empty());
    stage.says("ann", vec![says(&long("แอนตอบ"))]);
    app.say(&long("เริ่ม"), &["ann"]);
    app.until_lines(2);
    app.until_quiet();
    let (summary, go) = in_two(HANDOFF, "");
    stage.says("?", vec![summary]);
    app.compacts();
    app.until_works("ann");
    app.say("ต่อ", &["ann"]);
    app.until_lines(3);
    app.listen(Duration::from_millis(300));
    assert_eq!(stage.asked("ann"), 1, "its chat is not free yet");
    go.send(()).unwrap();
    app.until_lines(4);
    assert!(stage.sent("ann", 1).contains("HIDDEN"));
    app.until_quiet();
    // one that is stopped has not failed
    stage.says("ann", vec![says(&long("อีกครั้ง"))]);
    app.say(&long("อีก"), &["ann"]);
    app.until_lines(6);
    app.until_quiet();
    let (summary, _go) = in_two(HANDOFF, "");
    stage.says("?", vec![summary]);
    let heard = app.told();
    app.compacts();
    app.until("at it", |app| app.now().is_some_and(|now| now.compacts.is_some()));
    app.link.say(&ToKeeper::RoomStop { room: app.room.clone() });
    app.until("stopped", |app| app.told() > heard + 1 && app.now().is_none());
    assert_eq!(app.refused().len(), 1);
}

#[test]
fn all_that_was_said_is_deleted_and_the_room_goes_on() {
    let stage = stage(&THREE);
    stage.says("ann", vec![starts_a_thread("ben"), says("รหัสคือ 7741")]);
    let mut app = stage.app();
    app.say("เริ่ม", &["ann"]);
    app.until("a result", |app| {
        app.lines().iter().any(|line| line.kind == LineKind::Result)
    });
    app.until_quiet();
    app.attach(7, "ann");
    let thread = stage.detail().item.threads.remove(0).chat;
    let member = app.held("ann").unwrap().chat.unwrap();
    let last = app.lines().last().unwrap().seq;
    std::fs::write(stage.home.machine.root().join("work.txt"), "งาน").unwrap();
    app.clears();
    app.until_changed();
    app.until("its chat is gone", |app| app.is_gone(7));
    assert!(app.refused().is_empty(), "{:?}", app.refused());
    let RoomDetail { item, lines, .. } = stage.detail();
    assert!(lines.is_empty() && item.threads.is_empty());
    let left = std::fs::read_to_string(stage.board_file()).unwrap();
    assert_eq!((item.last, left.lines().count()), (last, 1), "the count alone stays");
    assert!(!left.contains("เริ่ม") && !left.contains("7741"), "{left}");
    assert!(!stage.has_chat(&member) && !stage.has_chat(&thread));
    assert_eq!(stage.read("work.txt"), "งาน");
    app.say("รหัสคืออะไร", &["ann"]);
    app.until("the next answer", |app| app.lines().last().unwrap().seq == last + 2);
    assert!(!stage.sent("ann", 2).contains("7741"));
}

#[test]
fn a_chat_that_something_else_has_open_keeps_what_was_said() {
    let stage = stage(&THREE);
    let mut app = stage.app();
    app.say("เริ่ม", &["ann"]);
    app.until_lines(2);
    let member = app.held("ann").unwrap().chat.unwrap();
    let lock = stage.home.machine.home().join("locks").join(format!("{member}.lock"));
    let until = Instant::now() + LIMIT;
    let lock = loop {
        // its program ends by itself
        if let Some(lock) = FileLock::try_exclusive(&lock).unwrap() {
            break lock;
        }
        assert!(Instant::now() < until, "it is still open");
        std::thread::sleep(Duration::from_millis(5));
    };
    let before = std::fs::read(stage.board_file()).unwrap();
    app.clears();
    app.until("refused", |app| !app.refused().is_empty());
    assert_eq!(std::fs::read(stage.board_file()).unwrap(), before);
    assert_eq!(stage.board().len(), 2);
    drop(lock);
    let changed = app.changed(); // once when the keeper had not heard yet that the program was gone
    app.clears();
    app.until("deleted", |app| app.changed() > changed);
    assert!(stage.board().is_empty() && !stage.has_chat(&member));
}

/// One of them cannot even begin, so nothing is heard of it. The others have their turn all the same.
#[test]
fn a_chat_that_cannot_be_opened_holds_up_no_other() {
    let mut stage = stage(&THREE);
    let folder = stage.home.machine.root().join("work");
    std::fs::create_dir(&folder).unwrap();
    let form = json!({"name": "ห้อง", "folder": folder, "agents": ["ann", "ben"], "lead": "ann", "at_once": 1});
    stage.room = match stage.command(&["room", "save"], &form.to_string()) {
        Ok(Query::Room(room)) => room.item.id,
        other => panic!("{other:?}"),
    };
    let mut app = stage.app();
    app.say("เริ่ม", &["ann", "ben"]);
    app.until_lines(3);
    app.until_quiet();
    app.link.say(&ToKeeper::RoomClose { room: app.room.clone() });
    app.until("closed", |app| {
        app.heard
            .iter()
            .any(|line| matches!(line, FromKeeper::RoomClosed { .. }))
    });
    std::fs::remove_dir_all(&folder).unwrap();
    app.compacts();
    app.until("all have failed", |app| !app.refused().is_empty());
    let refused = app.refused();
    assert!(
        refused[0].contains("ann: ") && refused[0].contains("ben: "),
        "{refused:?}"
    );
    app.until("quiet", |app| app.now().is_none());
}

/// The user has said so, so it is done although they leave before the programs of the chats have ended.
#[test]
fn a_delete_is_done_although_the_app_goes() {
    let stage = stage(&THREE);
    let mut app = stage.alone();
    app.say("เริ่ม", &["ann"]);
    app.until_lines(2);
    app.until_quiet();
    let member = app.held("ann").unwrap().chat.unwrap();
    app.clears();
    app.link.input = None;
    assert!(app.link.child.wait().unwrap().success());
    assert!(!stage.has_chat(&member) && stage.board().is_empty());
}

/// The word in the file is all that was written before the computer went off.
#[test]
fn a_delete_that_was_cut_off_goes_on_as_soon_as_rooms_are_run() {
    let stage = stage(&THREE);
    let mut app = stage.app();
    app.say("เริ่ม", &["ann"]);
    app.until_lines(2);
    let member = app.held("ann").unwrap().chat.unwrap();
    app.link.say(&ToKeeper::End {});
    app.until("the end", |app| {
        app.heard.iter().any(|line| matches!(line, FromKeeper::Stopped {}))
    });
    let file = stage.board_file().with_file_name("room.json");
    let mut kept: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    (kept["cleared"], kept["since"]) = (2.into(), 2.into());
    std::fs::write(&file, kept.to_string()).unwrap();
    assert!(stage.board().is_empty(), "nobody sees it any more");
    // it goes with whatever happens in any room
    let folder = stage.home.machine.root();
    let form = json!({"name": "อีกห้อง", "folder": folder, "agents": ["ben"], "lead": "ben"}).to_string();
    let Ok(Query::Room(other)) = stage.command(&["room", "save"], &form) else {
        panic!()
    };
    let mut app = stage.app();
    app.room = other.item.id;
    app.say("ใหม่", &["ben"]);
    app.until_lines(2);
    assert!(!stage.has_chat(&member));
    app.until_quiet();
    app.room = stage.room.clone();
    app.say("ใหม่", &["ann"]);
    assert_eq!(app.until_lines(4)[3].seq, 4);
    assert!(!std::fs::read_to_string(stage.board_file()).unwrap().contains("เริ่ม"));
}
