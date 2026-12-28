//! What comes to the board of a room at a set time, as real processes.

use waja_protocol::RoomRoutine;

use super::*;

const HOUR: i64 = 60 * 60;

fn seconds() -> i64 {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap();
    now.as_secs() as i64
}

impl Stage {
    /// The room has this and nothing else to come, so many seconds from now.
    fn comes(&self, when: &str, text: &str, to: &[&str], more: i64) {
        let routine = json!({"when": when, "text": text, "to": to, "next": seconds() + more});
        let file = self.board_file().with_file_name("routines.json");
        std::fs::write(file, json!({"v": 1, "routines": [routine]}).to_string()).unwrap();
    }

    fn routines(&self) -> Vec<RoomRoutine> {
        self.detail().routines
    }
}

impl App {
    fn looks(&mut self) {
        self.link.say(&ToKeeper::RoomsChanged {});
    }

    fn by_itself(&self) -> Vec<BoardLine> {
        self.lines().into_iter().filter(|line| line.routine).collect()
    }

    fn until_waits(&mut self, agent: &str) {
        self.until("a question", |app| {
            app.doing(agent).is_some_and(|now| now.doing == Doing::Waits)
        });
    }
}

#[test]
fn a_message_comes_at_its_time_and_once() {
    let stage = stage(&TWO);
    let mut app = stage.app();
    stage.comes("every 30m", "สรุปยอด", &[], 1);
    app.looks();
    let lines = app.until_lines(2);
    app.until_quiet();
    let user = said("user", "ann", LineKind::Message, None);
    assert_eq!(plot(&lines)[0], user, "the lead has it");
    assert_eq!((lines[0].text.as_str(), lines[0].routine), ("สรุปยอด", true));
    assert!(!lines[1].routine, "an answer is no such message");
    let [routine] = &stage.routines()[..] else { panic!() };
    assert!(
        routine.next > seconds() + HOUR / 3 && routine.missed.is_none(),
        "{routine:?}"
    );
    // one that comes once is gone then
    stage.comes("at 09:00", "ครั้งเดียว", &["ben"], 0);
    app.looks();
    let lines = app.until_lines(4);
    app.until_quiet();
    assert_eq!((lines[2].to.join(","), lines[2].routine), ("ben".into(), true));
    app.looks();
    app.listen(Duration::from_millis(500));
    assert_eq!(app.lines().len(), 4);
    assert!(stage.routines().is_empty());
}

#[test]
fn a_message_waits_until_nothing_goes_on() {
    let stage = stage(&TWO);
    let (reply, go) = in_two("เสร็จ", "แล้ว");
    stage.says("ann", vec![reply]);
    let mut app = stage.app();
    app.say("ทำงาน", &["ann"]);
    app.until_works("ann");
    stage.comes("every 30m", "สรุปยอด", &["ben"], 0);
    app.looks();
    app.listen(Duration::from_millis(500));
    assert_eq!(app.lines().len(), 1, "it broke into the work");
    go.send(()).unwrap();
    let lines = app.until_lines(4);
    let texts: Vec<&str> = lines.iter().map(|line| line.text.as_str()).collect();
    assert_eq!(texts[..3], ["ทำงาน", "เสร็จแล้ว", "สรุปยอด"]);
    app.until_quiet();
    app.listen(Duration::from_millis(300));
    assert_eq!(app.by_itself().len(), 1);
}

/// The computer was off for longer than a message is made up for.
#[test]
fn a_message_that_is_too_late_is_passed_over() {
    for (when, comes_again) in [("daily 09:00", true), ("at 09:00", false)] {
        let stage = stage(&TWO);
        let mut app = stage.app();
        stage.comes(when, "สรุปยอด", &[], -13 * HOUR);
        let late = seconds() - 13 * HOUR;
        app.looks();
        stage
            .home
            .until("it is told as missed", |_| stage.routines()[0].missed.is_some());
        app.looks();
        app.listen(Duration::from_millis(300));
        assert!(app.lines().is_empty() && stage.board().is_empty(), "{when}");
        let [routine] = &stage.routines()[..] else { panic!() };
        let missed = routine.missed.as_ref().unwrap();
        assert!(missed.why == "late" && missed.on.is_some() && (missed.at - late).abs() < 5);
        assert_eq!(routine.next > seconds(), comes_again, "{routine:?}");
    }
}

/// What the user lets the room do by now is the most, and the least where nobody knows.
#[test]
fn a_message_has_the_rights_that_the_room_had_last() {
    let stage = stage(&TWO);
    let made = |name: &str| stage.home.machine.root().join(name).exists();
    let does = |name: &str| stage.says("ann", vec![runs(&format!("echo made > {name}"))]);
    let mut app = stage.app();
    does("unknown");
    stage.comes("every 30m", "ลงมือ", &[], 0);
    app.looks();
    app.until_waits("ann");
    assert!(!made("unknown"));
    app.link.say(&ToKeeper::RoomStop { room: app.room.clone() });
    app.until("quiet", |app| app.now().is_none_or(|now| now.agents.is_empty()));
    // as the user wrote there last
    app.say("เริ่ม", &["ben"]);
    app.until("the answer", |app| {
        app.lines().last().unwrap().from.as_deref() == Some("ben")
    });
    app.until_quiet();
    does("known");
    stage.comes("every 30m", "ลงมือ", &[], 0);
    app.looks();
    stage.home.until("it is done", |_| made("known"));
    app.until("two of them", |app| app.by_itself().len() == 2);
    app.until("the answer", |app| {
        app.lines().last().unwrap().from.as_deref() == Some("ann")
    });
    app.until_quiet();
    // and no more than they allow by now
    app.link.say(&ToKeeper::Rights(allowing(asks())));
    does("narrowed");
    stage.comes("every 30m", "ลงมือ", &[], 0);
    app.looks();
    app.until("three of them", |app| app.by_itself().len() == 3);
    app.until_waits("ann");
    assert!(!made("narrowed"));
}

#[test]
fn the_lead_stands_in_for_who_has_left() {
    let stage = stage(&TWO);
    let mut app = stage.app();
    stage.save(&[&stage.room], &["ann"]);
    stage.comes("every 30m", "สรุปยอด", &["ben"], 0);
    app.looks();
    let lines = app.until_lines(2);
    assert_eq!(lines[0].to, ["ann"]);
    app.until_quiet();
}

#[test]
fn a_keeper_stays_for_a_message_and_needs_no_app() {
    let stage = stage(&TWO);
    let mut app = stage.app();
    stage.comes("every 30m", "สรุปยอด", &[], 2);
    app.looks();
    app.link.leave();
    stage.home.until("it has its answer", |_| stage.board().len() == 2);
    assert!(stage.board()[0].routine);
    std::thread::sleep(Duration::from_millis(SOON * 3));
    assert!(!stage.home.is_gone(), "the next one is to come");
    let [routine] = &stage.routines()[..] else { panic!() };
    let taken = json!({"remove": {"when": routine.when, "text": routine.text}});
    stage
        .command(&["room", "schedule", &stage.room], &taken.to_string())
        .unwrap();
    let mut app = stage.app();
    app.looks();
    app.link.leave();
    stage.home.until("the keeper ends", Home::is_gone);
}

#[test]
fn rooms_on_a_pipe_have_their_messages_too() {
    let stage = stage(&TWO);
    let mut app = stage.alone();
    stage.comes("every 30m", "สรุปยอด", &[], 1);
    app.looks();
    let lines = app.until_lines(2);
    assert!(lines[0].routine);
    app.until_quiet();
    assert!(!stage.home.machine.home().join("keeper.json").exists());
}

/// The app closes a room before it deletes it. Until it says how that went, no time may open a chat there.
#[test]
fn no_message_comes_to_a_room_that_was_closed_to_be_deleted() {
    let stage = stage(&TWO);
    let (reply, go) = in_two("ค้าง", "ไว้");
    stage.says("ann", vec![reply]);
    let mut app = stage.app_with(json!({}));
    app.say("ทำงาน", &["ann"]);
    app.until_works("ann");
    stage.comes("every 30m", "สรุปยอด", &["ben"], 0);
    app.looks();
    let room = app.room.clone();
    app.link.say(&ToKeeper::RoomClose { room });
    app.until("closed", |app| {
        let closed = |line: &FromKeeper| matches!(line, FromKeeper::RoomClosed { .. });
        app.heard.iter().any(closed)
    });
    drop(go);
    // whatever else happens makes the keeper look again
    let other = "nowhere".to_string();
    app.link.say(&ToKeeper::RoomStop { room: other });
    app.listen(Duration::from_millis(500));
    assert!(
        app.by_itself().is_empty() && stage.asked("ben") == 0,
        "{:?}",
        app.by_itself()
    );
    // it was not deleted after all
    app.looks();
    app.until("the message", |app| app.by_itself().len() == 1);
    app.until_quiet();
}
