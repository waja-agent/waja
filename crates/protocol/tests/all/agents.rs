use serde_json::{Value, json};
use waja_protocol::*;

#[test]
fn settings_are_written_whole_and_read_back() {
    let short = AgentSettings::checked(&json!({"v":1,"name":" เลขายอดขาย "})).unwrap();
    assert_eq!(short.name, "เลขายอดขาย");
    assert_eq!(
        (short.files, short.memory, &short.skills, short.approve),
        (Files::Edit, true, &None, None)
    );
    let whole = short.value();
    let fields: Vec<_> = whole.as_object().unwrap().keys().map(String::as_str).collect();
    assert_eq!(
        fields,
        [
            "v", "name", "job", "look", "model", "approve", "files", "skills", "apps", "memory", "steps"
        ]
    );
    assert_eq!(AgentSettings::checked(&whole).unwrap(), short);
}

#[test]
fn only_an_agent_that_works_with_another_program_says_so() {
    let with = |runs: Value| AgentSettings::checked(&json!({"v":1,"name":"ก","runs":runs}));
    let claude = with(json!("claude")).unwrap();
    assert_eq!(claude.runs, Runs::Claude);
    assert_eq!(claude.value()["runs"], "claude");
    assert_eq!(AgentSettings::checked(&claude.value()).unwrap(), claude);
    let waja = AgentSettings::checked(&json!({"v":1,"name":"ก"})).unwrap();
    assert_eq!((waja.runs, waja.value().get("runs")), (Runs::Waja, None));
    for odd in [json!("waja"), json!(""), json!("codex"), json!(true), json!(null)] {
        assert_eq!(with(odd.clone()).unwrap_err().field, "runs", "{odd}");
    }
}

#[test]
fn a_wrong_field_is_named() {
    for (field, value) in [
        ("name", json!("")),
        ("name", json!("ก@ข")),
        ("name", json!("ก\u{200b}ข")),
        ("name", json!("ก".repeat(41))),
        ("job", json!("a\nb")),
        ("approve", json!("auto")),
        ("approve", json!("bypassPermissions")),
        ("files", json!("all")),
        ("steps", json!(0)),
        ("provider", json!("x")),
        ("v", json!(2)),
        ("apps", json!({"notion":{"move":"allow"}})),
    ] {
        let mut settings = json!({"v":1,"name":"ก"});
        settings[field] = value;
        assert_eq!(
            AgentSettings::checked(&settings).unwrap_err().field,
            field,
            "{settings}"
        );
    }
}

#[test]
fn a_name_holds_nothing_that_shows_as_blank() {
    for c in [
        '\u{34f}',
        '\u{17b4}',
        '\u{17b5}',
        '\u{180b}',
        '\u{180f}',
        '\u{2800}',
        '\u{fe00}',
        '\u{fe0f}',
        '\u{fff9}',
        '\u{fffb}',
        '\u{1d173}',
        '\u{1d17a}',
        '\u{e0100}',
        '\u{e01ef}',
    ] {
        for name in [c.to_string(), format!("Sales{c}")] {
            let error =
                AgentSettings::checked(&json!({"v":1,"name":name})).expect_err(&name.escape_unicode().to_string());
            assert_eq!(error.field, "name", "{c:?}");
        }
    }
}

#[test]
fn each_limit_is_the_last_value_that_is_accepted() {
    let names = |n: usize| vec!["s"; n];
    for (field, fits, over) in [
        ("name", json!("ก".repeat(40)), json!("a\tb")),
        ("name", json!("a b"), json!("a\u{2028}b")),
        ("job", json!("ก".repeat(200)), json!("ก".repeat(201))),
        ("look", json!({"face":"a-1".repeat(10)}), json!({"face":"a".repeat(33)})),
        ("look", json!({"color":""}), json!({"color":"Red"})),
        ("look", json!({}), json!({"hat":"x"})),
        ("model", json!({"id":"m".repeat(200)}), json!({"id":"m".repeat(201)})),
        (
            "model",
            json!({"effort":"e".repeat(32)}),
            json!({"effort":"e".repeat(33)}),
        ),
        ("skills", json!(names(100)), json!(names(101))),
        ("skills", json!([]), json!(["a/b"])),
        (
            "apps",
            json!({"notion":{"move":"ask","find":"off"}}),
            json!({"notion":"off"}),
        ),
        ("steps", json!(1), json!(1.5)),
        ("memory", json!(false), json!(null)),
        ("approve", json!("plan"), json!(null)),
        ("approve", json!("acceptEdits"), json!("manual")),
    ] {
        let with = |value: Value| {
            let mut settings = json!({"v":1,"name":"ก"});
            settings[field] = value;
            settings
        };
        let kept = AgentSettings::checked(&with(fits)).unwrap_or_else(|e| panic!("{field}: {e}"));
        assert_eq!(AgentSettings::checked(&kept.value()), Ok(kept), "{field}");
        let settings = with(over);
        assert_eq!(
            AgentSettings::checked(&settings).unwrap_err().field,
            field,
            "{settings}"
        );
    }
}

#[test]
fn null_and_nothing_chosen_are_as_a_field_that_is_missing() {
    let short = AgentSettings::checked(&json!({"v":1,"name":"ก"}));
    let empty = json!({"v":1,"name":"ก","skills":null,"steps":null,"approve":""});
    assert_eq!(AgentSettings::checked(&empty), short);
}

#[test]
fn settings_without_a_version_are_refused() {
    for value in [json!({"name":"ก"}), json!([])] {
        assert_eq!(AgentSettings::checked(&value).unwrap_err().field, "v", "{value}");
    }
    let error = AgentSettings::checked(&json!({"v":1})).unwrap_err().to_string();
    assert!(error.starts_with("name: "), "{error}");
}

#[test]
fn the_stricter_mode_wins() {
    use PermissionMode::*;
    let order = [Bypass, Auto, AcceptEdits, Manual, DontAsk, Plan];
    for (i, a) in order.into_iter().enumerate() {
        for (j, b) in order.into_iter().enumerate() {
            assert_eq!(a.stricter(b), order[i.max(j)]);
        }
    }
}

#[test]
fn an_answer_with_a_later_field_is_still_read() {
    let line = r#"{"agents":[{"id":"abc123","settings":{"v":1,"name":"ก","later":1,"look":{"face":"rabbit","later":1}},"builtin":false,"edited":false,"hidden":false,"waiting":0,"later":1}]}"#;
    let Ok(Query::Agents(agents)) = decode_query(line) else {
        panic!("{line}")
    };
    assert_eq!(agents[0].settings.look.face, "rabbit");
    let bad = line.replace(r#""name":"ก""#, r#""name":"ก","files":"comment""#);
    let error = decode_query(&bad).unwrap_err();
    assert!(error.contains("agents") && error.contains("files"), "{error}");
}

#[test]
fn what_is_saved_is_read_back_with_and_without_the_hash() {
    let settings = AgentSettings::checked(&json!({"v":1,"name":"ก"})).unwrap();
    for hash in [None, Some("abc".to_string())] {
        let save = AgentSave {
            settings: settings.clone(),
            instructions: "ทำ".into(),
            hash,
        };
        let value = save.value();
        assert_eq!(value.get("hash").is_some(), save.hash.is_some());
        assert_eq!(AgentSave::read(&value), Ok(save));
    }
    assert!(
        AgentSave::read(&json!({"instructions":""}))
            .unwrap_err()
            .contains("settings")
    );
}

#[test]
fn a_form_with_an_unknown_setting_is_refused_by_its_name() {
    let save = json!({"settings":{"v":1,"name":"x","provider":"y"},"instructions":""});
    let error = AgentSave::read(&save).unwrap_err();
    assert!(error.starts_with("provider: "), "{error}");
}
