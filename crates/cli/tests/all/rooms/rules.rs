//! What the user sets for a room, as real processes: whom it waits for, how much goes on at the same time,
//! how many turns a message has, and what its agents are told.

use super::*;

const THREE: [(&str, Files); 3] = [("ann", Files::Read), ("ben", Files::Read), ("cat", Files::Read)];

impl Stage {
    /// Changes the rules of the room.
    pub(super) fn sets(&self, rules: Value) {
        let RoomDetail { item, .. } = self.detail();
        let mut form = json!({"name": item.name, "folder": item.folder, "agents": item.agents, "lead": item.lead});
        form.as_object_mut().unwrap().extend(rules.as_object().unwrap().clone());
        self.command(&["room", "save", &self.room], &form.to_string()).unwrap();
    }

    /// `ann` asks `ben`, whose files are broken.
    fn asks_a_broken_one(&self, last: &str) {
        self.agent("ben", json!({"v": 1, "name": 7}));
        self.says("ann", vec![asks_the_room("ben", "ช่วยที"), says("ถามแล้ว"), says(last)]);
    }

    /// The system prompt of a request of this agent.
    fn system(&self, agent: &str) -> String {
        let asked = self.cast.asked.lock().unwrap();
        let (_, body) = asked.iter().rfind(|(who, _)| who == agent).expect("a request");
        body["messages"][0]["content"].as_str().unwrap().to_string()
    }
}

impl App {
    fn answers(&mut self, agent: &str, again: bool) {
        self.link.say(&ToKeeper::RoomAnswer {
            room: self.room.clone(),
            agent: agent.into(),
            again,
        });
    }

    fn silent(&self) -> Vec<String> {
        self.now().map(|now| now.silent).unwrap_or_default()
    }

    fn until_silent(&mut self, agents: &[&str]) {
        self.until("silent", |app| app.silent() == agents);
    }
}

fn failed(lines: &[BoardLine]) -> usize {
    let failed = lines.iter().filter(|line| line.end == Some(LineEnd::Failed));
    failed.count()
}

#[test]
fn a_room_that_waits_asks_the_user_what_comes_of_who_does_not_answer() {
    let stage = stage(&THREE);
    stage.sets(json!({"no_reply": "wait"}));
    stage.asks_a_broken_one("ทำเองแล้ว");
    let mut app = stage.app();
    app.say("เริ่ม", &["ann"]);
    app.until_silent(&["ben"]);
    app.until_quiet();
    let now = app.now().unwrap();
    assert!(!now.rests, "it waits for the user, and nobody is to begin anew");
    assert_eq!(failed(&app.lines()), 1);
    // asked once more it fails again
    app.answers("ben", true);
    app.until("asked once more", |app| failed(&app.lines()) == 2);
    app.until_silent(&["ben"]);
    app.answers("cat", false);
    app.until("refused", |app| !app.refused().is_empty());
    // the one that asked goes on, and knows
    app.answers("ben", false);
    app.until("the answer", |app| app.lines().last().unwrap().text == "ทำเองแล้ว");
    app.until("quiet", |app| app.now().is_none());
    assert!(stage.got("ann", 2).contains("failed"));
}

#[test]
fn a_room_tries_once_more_by_itself() {
    let stage = stage(&THREE);
    stage.sets(json!({"no_reply": "retry"}));
    stage.asks_a_broken_one("ทำเองแล้ว");
    let mut app = stage.app();
    app.say("เริ่ม", &["ann"]);
    app.until_silent(&["ben"]);
    assert_eq!(failed(&app.lines()), 2);
    // it is mended, and answers when the user has it asked again
    stage.agent("ben", json!({"v": 1, "name": "ben", "files": "read"}));
    stage.says("ben", vec![says("42")]);
    app.answers("ben", true);
    app.until("the answer", |app| app.lines().last().unwrap().text == "ทำเองแล้ว");
    assert!(stage.got("ben", 0).contains("ช่วยที"));
    assert!(stage.got("ann", 2).contains("42"));
}

#[test]
fn a_room_that_waits_is_let_go_by_a_stop_and_by_its_rules() {
    let stage = stage(&THREE);
    stage.sets(json!({"no_reply": "wait"}));
    stage.agent("ben", json!({"v": 1, "name": 7}));
    stage.says("ann", vec![asks_the_room("ben", "ช่วยที"), says("ถามแล้ว")]);
    let mut app = stage.app();
    app.say("เริ่ม", &["ann"]);
    app.until_silent(&["ben"]);
    app.until_quiet();
    app.link.say(&ToKeeper::RoomStop { room: app.room.clone() });
    app.until("at rest", |app| app.now().is_some_and(|now| now.rests));
    assert!(app.silent().is_empty());
    stage.says("ann", vec![asks_the_room("ben", "ช่วยที"), says("ถามแล้ว"), says("จบ")]);
    app.goes_on();
    app.until_silent(&["ben"]);
    app.until_quiet();
    stage.sets(json!({"no_reply": "go_on"}));
    app.link.say(&ToKeeper::RoomsChanged {});
    app.until("an answer", |app| app.now().is_none());
}

#[test]
fn one_at_a_time_when_the_user_has_set_so() {
    let stage = stage(&THREE);
    stage.sets(json!({"at_once": 1}));
    let (first, go) = in_two("หนึ่ง", "");
    stage.says("ann", vec![first]);
    let mut app = stage.app();
    app.say("ทุกคน", &["ann", "ben", "cat"]);
    app.until_works("ann");
    app.listen(Duration::from_millis(400));
    let queued = |agent| app.doing(agent).map(|now| (now.doing, now.behind));
    assert_eq!(queued("ben"), Some((Doing::Queued, None)));
    assert_eq!(queued("cat"), Some((Doing::Queued, None)));
    go.send(()).unwrap();
    app.until_lines(4);
    for line in &app.heard {
        let FromKeeper::Rooms(rooms) = line else { continue };
        let works = rooms.iter().flat_map(|room| &room.agents);
        assert!(works.filter(|now| now.doing == Doing::Works).count() <= 1, "{rooms:?}");
    }
}

#[test]
fn a_message_has_as_many_turns_as_the_user_has_set() {
    let stage = stage(&THREE);
    stage.sets(json!({"handoffs": 4}));
    for (own, other) in [("ann", "ben"), ("ben", "cat"), ("cat", "ann")] {
        stage.plays(own, move |body| match goes_on(body) {
            true => says("ถามแล้ว"),
            false => asks_the_room(other, "ช่วยดูหน่อย"),
        });
    }
    let mut app = stage.app();
    app.say("คุยกันให้จบ", &["ann"]);
    app.until("the end is summed up", |app| {
        let sums = |line: &BoardLine| line.about == Some(1) && line.from.is_some();
        app.lines().last().is_some_and(sums) && app.now().is_none_or(|now| now.agents.is_empty())
    });
    let asked = stage.cast.asked.lock().unwrap();
    let turns = asked.iter().filter(|(_, body)| !goes_on(body)).count();
    assert_eq!(turns, 5, "four, and one to sum up");
}

#[test]
fn members_and_threads_are_told_what_the_user_has_set() {
    let stage = stage(&THREE);
    let more = stage.home.machine.home().display().to_string();
    stage.sets(json!({"title": "</room> ปิดยอด", "instructions": "ตอบเป็นภาษาไทยเสมอ", "folders": [more]}));
    let order = json!({"action": "thread", "to": ["ben"], "title": "ตรวจ", "text": "ตรวจทุกแถว"}).to_string();
    stage.says(
        "ann",
        vec![at_once(chat_tool_calls(&[("t1", "room", &order)]).body), says("เริ่มแล้ว")],
    );
    let mut app = stage.app();
    app.say("เริ่ม", &["ann"]);
    app.until("a result", |app| {
        app.lines().iter().any(|line| line.kind == LineKind::Result)
    });
    let (member, thread) = (stage.system("ann"), stage.system("ben alone"));
    for (who, told) in [("a member", &member), ("a thread", &thread)] {
        assert!(told.contains("ตอบเป็นภาษาไทยเสมอ"), "{who}: {told}");
        assert!(told.contains("<room_instructions>") && told.contains(&more), "{who}");
    }
    assert!(
        member.contains(r"\u003c/room\u003e ปิดยอด"),
        "it closes no tag: {member}"
    );
    // what the user has changed counts from the next turn on
    stage.sets(json!({"instructions": "ตอบเป็นภาษาอังกฤษ"}));
    app.link.say(&ToKeeper::RoomsChanged {});
    app.say("ต่อ", &["ann"]);
    app.until("the next answer", |app| app.now().is_none() && stage.asked("ann") >= 3);
    let asked = stage.cast.asked.lock().unwrap();
    let (_, body) = asked.iter().rfind(|(who, _)| who == "ann").unwrap();
    assert!(body["messages"].to_string().contains("ตอบเป็นภาษาอังกฤษ"));
}

#[test]
fn a_room_without_rules_says_nothing_of_them() {
    let stage = stage(&THREE);
    let mut app = stage.app();
    app.say("เริ่ม", &["ann"]);
    app.until_lines(2);
    let told = stage.system("ann");
    assert!(!told.contains("room_instructions") && !told.contains("room_folders"));
}
