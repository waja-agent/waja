//! What is told of rooms, and whom a message calls.

use serde_json::{Value, json};
use waja_protocol::keeper::*;
use waja_protocol::*;

use crate::examples::lines;

fn room(agents: &[(&str, &str)]) -> Vec<(String, String)> {
    let own = |(id, name): &(&str, &str)| (id.to_string(), name.to_string());
    agents.iter().map(own).collect()
}

#[test]
fn a_message_calls_whom_it_names() {
    let room = room(&[
        ("researcher", "นักวิจัย"),
        ("senior", "นักวิจัยอาวุโส"),
        ("dev", "dev"),
        ("devops", "Dev Ops"),
        ("analyst", "นักวิเคราะห์"),
    ]);
    for (text, wanted) in [
        ("@นักวิจัย ดูให้หน่อย", &["researcher"][..]),
        ("@นักวิจัยช่วยดูให้หน่อย", &["researcher"]),
        ("@นักวิจัยอาวุโสช่วยดู", &["senior"]),
        ("ให้@นักวิเคราะห์กับ@นักวิจัย ช่วยกัน", &["analyst", "researcher"]),
        ("@dev ops คืออะไร", &["devops"]),
        ("@dev, @devops", &["dev", "devops"]),
        ("(@DEV)", &["dev"]),
        ("@dev ops2", &["dev"]),
        ("@development", &[]),
        ("@dev-server @dev_2", &[]),
        ("mail me@dev.example", &[]),
        ("@นักวิจัย แล้ว @researcher", &["researcher"]),
        ("ไม่เรียกใคร", &[]),
        ("@", &[]),
        ("", &[]),
    ] {
        assert_eq!(addressed(text, &room), wanted, "{text}");
    }
}

#[test]
fn a_name_is_not_found_within_a_syllable() {
    let room = room(&[("short", "นักวิจ"), ("m", "ม"), ("none", "")]);
    for text in ["@นักวิจัย", "@มานี", "@มะม่วง", "@มี", "@ม่", "@นักวิจ\u{301}"]
    {
        assert_eq!(addressed(text, &room), [""; 0], "{text}");
    }
    assert_eq!(addressed("@นักวิจ @มเห", &room), ["short", "m"]);
}

#[test]
fn what_the_composer_puts_in_calls_that_one() {
    let rooms = [
        room(&[("a1", "นักวิจัย"), ("b2", "นักวิจัย"), ("c3", "นักวิจัยอาวุโส")]),
        room(&[("a1", "b1"), ("b1", "a1"), ("c1", "a1")]),
        room(&[("dev", "dev"), ("ops", "dev ops"), ("x", ""), ("y", "@"), ("z", " ")]),
        room(&[("researcher", "นักวิจัย"), ("q7", "researcher")]),
    ];
    for room in rooms {
        for (id, _) in &room {
            let text = mention(id, &room);
            assert!(text.starts_with('@'), "{text}");
            for behind in ["", " ช่วยดู", " and more"] {
                assert_eq!(addressed(&format!("{text}{behind}"), &room), [id.as_str()], "{text}");
            }
        }
    }
    let named = room(&[("researcher", "นักวิจัย")]);
    assert_eq!(mention("researcher", &named), "@นักวิจัย");
}

#[test]
fn a_line_that_names_a_room_is_read_into_its_types() {
    let told: Vec<_> = lines("query.jsonl")
        .into_iter()
        .filter(|(_, value)| value.get("room").is_some() || value.get("rooms").is_some())
        .map(|(line, _)| decode_query(&line).unwrap_or_else(|e| panic!("{line}: {e}")))
        .collect();
    let rooms = told.iter().find_map(|answer| match answer {
        Query::Rooms(rooms) => Some(rooms),
        _ => None,
    });
    let [report, broken] = &rooms.unwrap()[..] else {
        panic!("{rooms:?}")
    };
    assert_eq!((report.agents.len(), report.lead.as_deref()), (3, Some("x1y2z3")));
    assert!(report.rests && broken.broken.is_some());
    assert_eq!(report.threads[0].state, ThreadState::Open);
    let detail = told.iter().find_map(|answer| match answer {
        Query::Room(detail) => Some(detail),
        _ => None,
    });
    let detail = detail.unwrap();
    assert!(detail.earlier);
    let first = &detail.lines[0];
    assert_eq!((first.kind, first.from.as_deref()), (LineKind::Message, None));
    assert!(detail.lines.iter().any(|line| line.end == Some(LineEnd::Failed)));
    assert!(detail.lines.iter().any(|line| line.thread.is_some()));
}

/// A line of the board, without what may be missing.
fn line() -> Value {
    json!({"seq": 3, "at": 1_800_000_000, "from": "x1y2z3", "to": ["a"], "kind": "question", "text": "ยอดธันวา?"})
}

#[test]
fn an_unknown_kind_of_a_line_is_refused() {
    let told = |line: Value| decode_from_keeper(&json!({"room_line": {"room": "r1", "line": line}}).to_string());
    let Ok(FromKeeper::RoomLine { room, line: read }) = told(line()) else {
        panic!("a whole one is read")
    };
    assert_eq!((room.as_str(), read.seq, read.kind), ("r1", 3, LineKind::Question));
    assert_eq!(BoardLine::read(&read.value()), Ok(read));
    for (field, value) in [
        ("kind", json!("order")),
        ("end", json!("tired")),
        ("to", json!("a")),
        ("to", json!([1])),
        ("seq", json!(-1)),
    ] {
        let mut line = line();
        line[field] = value;
        let error = told(line).unwrap_err();
        assert!(error.contains(field), "{field}: {error}");
    }
    for line in [
        r#"{"room":{"id":1,"cause":"dream","text":"","request":"","upto":0}}"#,
        r#"{"room":{"id":1,"text":"","request":"","upto":0}}"#,
    ] {
        assert!(decode_to(line).unwrap_err().contains("cause"), "{line}");
    }
    for line in [
        r#"{"room":{"id":1,"action":"order","to":["a"],"text":"x"}}"#,
        r#"{"room":{"id":1,"action":"ask","to":[],"text":"x"}}"#,
        r#"{"room":{"id":1,"action":"ask","to":["a","b"],"text":"x"}}"#,
        r#"{"room":{"id":1,"action":"thread","to":["a"],"text":"x"}}"#,
    ] {
        assert!(decode_from(line).is_err(), "{line}");
    }
    let now = r#"{"rooms":{"rooms":[{"room":"r1","turns":1,"rests":false,"agents":[{"agent":"a","doing":"sleeps","holds_up":0}]}]}}"#;
    assert!(decode_from_keeper(now).unwrap_err().contains("doing"));
}

#[test]
fn rights_of_a_room_are_read_whole_or_not_at_all() {
    let whole = json!({"defaultMode": "auto", "permissions": {}});
    let orders = |permissions: Value| {
        [
            json!({"room_say": {"room": "r1", "text": "x", "to": ["a"], "every": false, "permissions": permissions}}),
            json!({"room_go_on": {"room": "r1", "every": false, "permissions": permissions}}),
            json!({"room_thread": {"room": "r1", "seq": 3, "agent": "a", "title": "t", "text": "x", "every": false,
                "permissions": permissions}}),
        ]
    };
    for order in orders(whole.clone()) {
        assert!(decode_to_keeper(&order.to_string()).is_ok(), "{order}");
    }
    for permissions in [
        Value::Null,
        json!({}),
        json!({"defaultMode": "auto"}),
        json!({"defaultMode": "sometimes", "permissions": {}}),
    ] {
        for order in orders(permissions.clone()) {
            let error = decode_to_keeper(&order.to_string()).expect_err(&order.to_string());
            assert!(error.contains("permissions"), "{order}: {error}");
        }
    }
    for mut order in orders(whole) {
        let body = order.as_object_mut().unwrap().values_mut().next().unwrap();
        body.as_object_mut().unwrap().remove("every");
        assert!(decode_to_keeper(&order.to_string()).unwrap_err().contains("every"));
    }
}

#[test]
fn an_older_keeper_has_no_rooms() {
    let line = r#"{"welcome":{"version":"0.2.5","chats":[]}}"#;
    let old = FromKeeper::Welcome {
        version: "0.2.5".into(),
        chats: vec![],
        rooms: false,
        room_settings: false,
    };
    assert_eq!(decode_from_keeper(line), Ok(old.clone()));
    assert_eq!(encode_from_keeper(&old), line);
    let new = r#"{"welcome":{"version":"0.2.6","chats":[],"rooms":true}}"#;
    assert!(matches!(
        decode_from_keeper(new),
        Ok(FromKeeper::Welcome { rooms: true, .. })
    ));
}

fn told_again(room: RoomItem) -> Value {
    let told: Value = serde_json::from_str(&encode_query(&Query::Rooms(vec![room]))).unwrap();
    told["rooms"][0].clone()
}

/// A room as it was told before it had rules.
fn plain() -> Value {
    json!({"id": "r1", "name": "n", "folder": "/w", "agents": ["a"], "lead": "a", "updated": 1, "last": 0,
        "rests": false})
}

fn item(room: Value) -> Result<RoomItem, String> {
    match decode_query(&json!({"rooms": [room]}).to_string())? {
        Query::Rooms(rooms) => Ok(rooms[0].clone()),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_room_without_rules_is_as_it_was() {
    let read = item(plain()).unwrap();
    assert_eq!(read.rules, RoomRules::default());
    let rules = &read.rules;
    assert_eq!((rules.at_once, rules.handoffs), (4, 12));
    assert_eq!((rules.no_reply, rules.browser), (NoReply::GoOn, RoomBrowser::Every));
    assert!(!rules.memory && rules.look.is_none());
    assert_eq!(told_again(read), plain(), "and is told as before");
}

#[test]
fn the_rules_of_a_room_are_read_whole_or_not_at_all() {
    let rules = json!({"title": "งาน", "instructions": "ตอบสั้น ๆ", "look": {"face": "fox", "color": "teal"},
        "no_reply": "wait", "at_once": 1, "handoffs": 24, "browser": "none", "memory": true, "folders": ["/d"]});
    let with = |more: &Value| {
        let mut room = plain();
        room.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        room
    };
    let read = item(with(&rules)).unwrap();
    assert_eq!((read.rules.at_once, read.rules.no_reply), (1, NoReply::Wait));
    assert_eq!(told_again(read), with(&rules));
    for (field, value) in [
        ("title", json!("a\nb")),
        ("title", json!("a".repeat(81))),
        ("instructions", json!("a".repeat(8193))),
        ("look", json!({"face": "fox"})),
        ("no_reply", json!("ask")),
        ("at_once", json!(0)),
        ("at_once", json!(5)),
        ("handoffs", json!(5)),
        ("browser", json!(true)),
        ("memory", json!("yes")),
        ("folders", json!(["data"])),
        ("folders", json!(vec!["/d"; 9])),
    ] {
        let error = item(with(&json!({field: value.clone()}))).unwrap_err();
        assert!(error.contains(field), "{field} {value}: {error}");
    }
}

#[test]
fn what_is_not_given_in_a_save_stays_and_null_is_as_it_is_by_itself() {
    let mut save = json!({"name": "n", "folder": "/w", "agents": ["a"], "lead": "a"});
    let read = |save: &Value| RoomSave::read(save).unwrap();
    assert_eq!(read(&save).rules, RoomChange::default());
    assert_eq!(read(&save).value(), save);
    save["look"] = Value::Null;
    save["at_once"] = json!(2);
    save["title"] = json!("");
    assert_eq!(read(&save).value(), save, "null goes on its way");
    let mut rules = RoomRules {
        title: "before".into(),
        instructions: "stays".into(),
        look: Some(Look::default()),
        ..RoomRules::default()
    };
    read(&save).rules.makes(&mut rules);
    let wanted = RoomRules {
        instructions: "stays".into(),
        at_once: 2,
        ..RoomRules::default()
    };
    assert_eq!(rules, wanted);
}
