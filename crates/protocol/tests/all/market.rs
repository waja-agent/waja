use serde_json::{Value, json};
use waja_protocol::*;

use crate::examples::lines;

/// The answers about apps and about what is installed, as the examples have them.
fn answers() -> Vec<(String, Query)> {
    let kinds = ["apps", "app", "library", "checked", "skill", "visit"];
    lines("query.jsonl")
        .into_iter()
        .filter(|(_, value)| kinds.iter().any(|kind| value.get(kind).is_some()))
        .map(|(line, _)| {
            (
                line.clone(),
                decode_query(&line).unwrap_or_else(|e| panic!("{line}: {e}")),
            )
        })
        .collect()
}

#[test]
fn every_answer_of_the_market_is_read_into_its_types() {
    let answers = answers();
    let apps = answers.iter().find_map(|(_, answer)| match answer {
        Query::Apps(apps) => Some(apps),
        _ => None,
    });
    let notion = &apps.unwrap()[0];
    assert_eq!((notion.id.as_str(), notion.sign_in), ("notion", SignIn::Browser));
    assert_eq!((notion.state, notion.builtin), (AppState::Ready, true));
    assert_eq!((notion.asks, apps.unwrap()[1].asks), (Some(Asks::Writes), None));
    assert_eq!(notion.agents, ["x1y2z3"]);
    assert!(notion.english.as_ref().unwrap().says.starts_with("Search"));
    let detail = answers.iter().find_map(|(_, answer)| match answer {
        Query::App(detail) => Some(detail),
        _ => None,
    });
    let detail = detail.unwrap();
    let levels: Vec<_> = detail.tools.iter().map(|tool| (tool.reads, tool.level)).collect();
    assert_eq!(levels, [(true, Level::Allow), (false, Level::Ask), (false, Level::Off)]);
    assert_eq!(detail.other, Level::Ask);
    let checked: Vec<_> = answers
        .iter()
        .filter_map(|(_, answer)| match answer {
            Query::Checked(checked) => Some(checked),
            _ => None,
        })
        .collect();
    assert!(checked[0].files.iter().any(|file| file.runs));
    assert_eq!(checked[0].changes[0].how, How::Changed);
    assert_eq!(checked[1].kind, Kind::Agent);
    assert_eq!(checked[1].settings.as_ref().unwrap().files, Files::Read);
    let unused: Vec<_> = checked[1].files.iter().map(|file| file.unused).collect();
    assert_eq!(unused, [false, true]);
    let sketches = answers.iter().find_map(|(_, answer)| match answer {
        Query::Library(items) => Some(items.iter().filter_map(|item| item.agent.as_ref()).collect::<Vec<_>>()),
        _ => None,
    });
    let [tester] = sketches.unwrap()[..] else {
        panic!("one of them is told")
    };
    assert_eq!((tester.look.color.as_str(), tester.skills), ("sky", 2));
    assert_eq!(tester.apps, ["playwright"]);
    assert!(
        answers
            .iter()
            .any(|(_, answer)| matches!(answer, Query::Visit { url } if url.starts_with("https://")))
    );
}

#[test]
fn the_stricter_level_is_the_greater_one() {
    assert!(Level::Allow < Level::Ask && Level::Ask < Level::Off);
    assert_eq!(Level::Ask.max(Level::Off), Level::Off);
}

#[test]
fn a_word_that_says_what_is_allowed_is_never_guessed() {
    let mut tried = 0;
    for (line, _) in answers() {
        let mut value: Value = serde_json::from_str(&line).unwrap();
        let (kind, body) = value.as_object_mut().unwrap().iter_mut().next().unwrap();
        let (kind, body) = (kind.clone(), if body.is_array() { &mut body[0] } else { body });
        for (name, inside) in [
            ("sign_in", None),
            ("state", None),
            ("other", None),
            ("kind", None),
            ("level", Some("tools")),
            ("how", Some("changes")),
            ("from", Some("source")),
        ] {
            let mut body = body.clone();
            let place = match inside {
                None => Some(&mut body),
                Some("source") => body.get_mut("source"),
                Some(list) => body.get_mut(list).and_then(|list| list.get_mut(0)),
            };
            let Some(place) = place.filter(|place| place.get(name).is_some()) else {
                continue;
            };
            tried += 1;
            place[name] = json!("sometimes");
            let one = matches!(kind.as_str(), "app" | "checked");
            let line = json!({ kind.as_str(): if one { body } else { json!([body]) } }).to_string();
            let error = decode_query(&line).expect_err(&line);
            assert!(error.contains(name), "{line}: {error}");
        }
    }
    assert_eq!(tried, 13);
}

#[test]
fn a_skill_of_an_older_waja_is_not_yours() {
    let line = r#"{"skills":[{"name":"a","title":"A","description":""}]}"#;
    let Ok(Query::Skills(skills)) = decode_query(line) else {
        panic!()
    };
    assert!(!skills[0].yours);
    // and it is written as the older one wrote it
    assert_eq!(encode_query(&Query::Skills(skills)), line);
}

#[test]
fn an_older_app_reads_a_new_reason_as_unknown() {
    let ask = |reason: &str| {
        let line = json!({"ask":{"id":1,"tool":"mcp","args":{},"cwd":"/","reason":reason}}).to_string();
        let Ok(FromWaja::Ask(ask)) = decode_from(&line) else {
            panic!("{line}")
        };
        ask.reason
    };
    assert_eq!(ask("app"), Reason::App);
    assert_eq!(ask("a reason of tomorrow"), Reason::Unknown);
}

#[test]
fn what_a_form_sends_is_read_back() {
    let set = AppSet {
        tools: [("find".to_string(), Level::Allow), ("drop".to_string(), Level::Off)].into(),
        other: Some(Level::Ask),
        agents: [("x1y2z3".to_string(), false)].into(),
    };
    assert_eq!(AppSet::read(&set.value()), Ok(set));
    assert_eq!(AppSet::read(&json!({})), Ok(AppSet::default()));
    let add = Add {
        hash: "ab".into(),
        agents: vec!["x1y2z3".into()],
        files: Some(Files::Read),
        keep: Some(false),
    };
    assert_eq!(Add::read(&add.value()), Ok(add));
    let save = SkillSave {
        title: "สรุปประชุม".into(),
        says: "ใช้เมื่อมีบันทึกประชุม".into(),
        text: "# Steps\n1. Read it all.\n".into(),
        hash: None,
    };
    assert_eq!(SkillSave::read(&save.value()), Ok(save));
}

#[test]
fn a_wrong_form_names_its_field() {
    for (value, field) in [
        (json!({"tools":{"find":"always"}}), "tools"),
        (json!({"tools":[]}), "tools"),
        (json!({"other":1}), "other"),
        (json!({"agents":{"a":"yes"}}), "agents"),
    ] {
        let error = AppSet::read(&value).unwrap_err();
        assert!(error.contains(field), "{value}: {error}");
    }
    for (value, field) in [
        (json!({}), "hash"),
        (json!({"hash":"a","agents":[1]}), "agents"),
        (json!({"hash":"a","files":"all"}), "files"),
        (json!({"hash":"a","keep":"yes"}), "keep"),
    ] {
        let error = Add::read(&value).unwrap_err();
        assert!(error.contains(field), "{value}: {error}");
    }
    assert!(
        SkillSave::read(&json!({"title":"a","says":"b"}))
            .unwrap_err()
            .contains("text")
    );
}
