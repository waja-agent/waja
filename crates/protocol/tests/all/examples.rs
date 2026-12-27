use crate::schema::{check, load, protocol_dir};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use waja_protocol::keeper::Ceiling;
use waja_protocol::*;

#[test]
fn turn_access_needs_an_explicit_boolean_and_positive_generation() {
    for body in [
        r#"{"id":4,"generation":0,"enabled":true}"#,
        r#"{"id":4,"enabled":true}"#,
        r#"{"id":4,"generation":1,"enabled":"false"}"#,
        r#"{"id":4,"generation":1}"#,
    ] {
        let line = format!(r#"{{"turn_access":{body}}}"#);
        assert_eq!(number_of(&line), Some(4));
        assert!(decode_to(&line).is_err());
    }
}

pub fn lines(file: &str) -> Vec<(String, Value)> {
    let text = std::fs::read_to_string(protocol_dir().join("examples").join(file)).expect("read examples");
    let out: Vec<_> = text
        .lines()
        .filter(|l| !l.is_empty())
        .map(|l| (l.to_string(), serde_json::from_str(l).expect("example is JSON")))
        .collect();
    assert!(!out.is_empty(), "{file} is empty");
    out
}

const FILES: [(&str, &str); 5] = [
    ("from_waja.jsonl", "from_waja"),
    ("to_waja.jsonl", "to_waja"),
    ("query.jsonl", "query"),
    ("to_keeper.jsonl", "to_keeper"),
    ("from_keeper.jsonl", "from_keeper"),
];

#[test]
fn every_example_matches_the_schema() {
    let schema = load();
    for (file, part) in FILES {
        for (line, value) in lines(file) {
            assert_eq!(check(&schema, part, &value), Ok(()), "{file}: {line}");
        }
    }
}

#[test]
fn every_kind_of_the_schema_has_an_example() {
    let schema = load();
    for (file, part) in FILES {
        let kinds: BTreeSet<String> = schema["$defs"][part]["oneOf"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|o| o["properties"].as_object().unwrap().keys().cloned())
            .collect();
        let shown: BTreeSet<String> = lines(file)
            .iter()
            .flat_map(|(_, v)| v.as_object().unwrap().keys().cloned())
            .collect();
        assert_eq!(kinds, shown, "{file}");
    }
}

#[test]
fn every_enum_value_of_the_schema_has_an_example() {
    let schema = load();
    let mut shown = BTreeSet::new();
    fn strings(v: &Value, out: &mut BTreeSet<String>) {
        match v {
            Value::String(s) => {
                out.insert(s.clone());
            }
            Value::Array(a) => a.iter().for_each(|x| strings(x, out)),
            Value::Object(o) => o.values().for_each(|x| strings(x, out)),
            _ => {}
        }
    }
    for (file, _) in FILES {
        for (_, v) in lines(file) {
            strings(&v, &mut shown);
        }
    }
    for name in [
        "why",
        "step_state",
        "reason",
        "allow",
        "key_state",
        "quota_state",
        "ceiling",
        "level",
        "sign_in",
        "app_state",
        "package",
        "change",
        "line_kind",
        "line_end",
        "thread_state",
        "room_cause",
        "doing",
    ] {
        for option in schema["$defs"][name]["enum"].as_array().unwrap() {
            assert!(
                shown.contains(option.as_str().unwrap()),
                "{name}: no example of {option}"
            );
        }
    }
}

#[test]
fn every_example_is_read_and_written_back_the_same() {
    for (line, value) in lines("from_waja.jsonl") {
        let message = decode_from(&line).unwrap_or_else(|e| panic!("{line}: {e}"));
        if value.get("member").is_some() {
            // Rust reads `member` as a kind it does not know yet (M3).
            assert_eq!(message, FromWaja::Unknown("member".into()));
            continue;
        }
        assert!(!matches!(message, FromWaja::Unknown(_)), "{line} is unknown");
        let written = encode_from(&message);
        assert!(!written.contains('\n'));
        assert_eq!(serde_json::from_str::<Value>(&written).unwrap(), value, "{line}");
    }
    for (line, value) in lines("to_waja.jsonl") {
        let message = decode_to(&line).unwrap_or_else(|e| panic!("{line}: {e}"));
        let written = encode_to(&message);
        assert!(!written.contains('\n'));
        assert_eq!(serde_json::from_str::<Value>(&written).unwrap(), value, "{line}");
    }
}

#[test]
fn unknown_fields_kinds_and_values_are_passed_over() {
    assert_eq!(decode_from(r#"{"done":{"new":1},"x":2}"#), Ok(FromWaja::Done {}));
    assert_eq!(
        decode_from(r#"{"hologram":{"a":1}}"#),
        Ok(FromWaja::Unknown("hologram".into()))
    );
    assert_eq!(decode_from(r#"{"hologram":{},"done":{}}"#), Ok(FromWaja::Done {}));
    assert_eq!(
        decode_from(r#"{"turn":{"why":"dream"}}"#),
        Ok(FromWaja::Turn {
            why: Why::Unknown,
            at: None,
            text: None,
            from: None,
        })
    );
    assert_eq!(
        decode_from(r#"{"step":{"id":1,"state":"paused"}}"#),
        Ok(FromWaja::Step(Step {
            id: 1,
            state: StepState::Unknown,
            tool: None,
            text: None,
            took: None,
            output: None,
            parent: None,
            again: false,
            diff: None,
            turn: None,
            about: None,
            plan: None,
        }))
    );
    assert!(decode_to(r#"{"hologram":{}}"#).is_err());
    assert_eq!(
        decode_to(r#"{"answer":{"id":3,"allow":"forever"}}"#),
        Ok(ToWaja::Answer {
            id: 3,
            allow: Allow::No
        })
    );
    assert_eq!(
        decode_to(r#"{"message":{"id":1,"text":"hi"}}"#),
        Ok(ToWaja::Message {
            compose: Default::default(),
            id: 1,
            text: "hi".into(),
            hints: vec![]
        })
    );
}

#[test]
fn a_known_kind_with_a_bad_value_is_an_error_naming_it() {
    let cases = [
        (r#"{"asked":{"id":1}}"#, "asked", "allow"),
        (r#"{"step":{"id":"1","state":"ok"}}"#, "step", "id"),
        (r#"{"delta":"x"}"#, "delta", "object"),
        (
            r#"{"ask":{"id":1,"tool":"t","args":[],"cwd":"/","reason":"change"}}"#,
            "ask",
            "args",
        ),
        (r#"{"step":{"id":1,"state":"ok","took":"fast"}}"#, "step", "took"),
        (r#"{"usage":3}"#, "usage", "object"),
    ];
    for (line, kind, what) in cases {
        let error = decode_from(line).expect_err(line);
        assert!(error.contains(kind) && error.contains(what), "{line}: {error}");
    }
    let error = decode_to(r#"{"answer":{"id":1}}"#).unwrap_err();
    assert!(error.contains("answer") && error.contains("allow"), "{error}");
    let error = decode_to(r#"{"message":{"id":1,"text":"x","hints":[{"said":"a"}]}}"#).unwrap_err();
    assert!(error.contains("message") && error.contains("means"), "{error}");
}

#[test]
fn the_number_of_a_line_that_is_refused_is_read_where_there_is_one() {
    for (line, number) in [
        (r#"{"message":{"id":4}}"#, Some(4)),
        (r#"{"answer":{"id":5,"allow":3}}"#, Some(5)),
        (r#"{"command":{"id":6,"line":[]}}"#, Some(6)),
        (r#"{"message":{"id":"4","text":"x"}}"#, None),
        (r#"{"message":{"id":-1,"text":"x"}}"#, None),
        (r#"{"message":"x"}"#, None),
        (r#"{"continue":{"id":7}}"#, None),
        (r#"{"hologram":{"id":8}}"#, None),
        (r#"{"message":{"id":9"#, None),
        ("[]", None),
    ] {
        assert_eq!(number_of(line), number, "{line}");
    }
    let bad = |id| FromWaja::Bad { id, text: "no".into() };
    assert_eq!(encode_from(&bad(None)), r#"{"bad":{"text":"no"}}"#);
    assert_eq!(encode_from(&bad(Some(4))), r#"{"bad":{"id":4,"text":"no"}}"#);
    assert_eq!(decode_from(r#"{"bad":{"id":4,"text":"no"}}"#), Ok(bad(Some(4))));
}

#[test]
fn lines_that_are_not_objects_are_errors() {
    for line in ["", "not json", "[]", "3", "{}"] {
        assert!(decode_from(line).is_err(), "from {line:?}");
        assert!(decode_to(line).is_err(), "to {line:?}");
    }
}

#[test]
fn none_is_not_written_and_empty_hints_are_not_written() {
    let step = FromWaja::Step(Step {
        id: 1,
        state: StepState::Running,
        tool: None,
        text: None,
        took: None,
        output: None,
        parent: None,
        again: false,
        diff: None,
        turn: None,
        about: None,
        plan: None,
    });
    assert_eq!(encode_from(&step), r#"{"step":{"id":1,"state":"running"}}"#);
    let message = ToWaja::Message {
        compose: Default::default(),
        id: 1,
        text: "ก".into(),
        hints: vec![],
    };
    assert_eq!(encode_to(&message), r#"{"message":{"id":1,"text":"ก"}}"#);
    assert_eq!(encode_from(&FromWaja::Unknown("x".into())), r#"{"x":{}}"#);
    assert_eq!(VERSION, 2);
}

#[test]
fn every_answer_example_is_read_and_written_back_the_same() {
    for (line, value) in lines("query.jsonl") {
        let answer = decode_query(&line).unwrap_or_else(|e| panic!("{line}: {e}"));
        assert!(!matches!(answer, Query::Unknown(_)), "{line} is unknown");
        let written = encode_query(&answer);
        assert!(!written.contains('\n'));
        assert_eq!(serde_json::from_str::<Value>(&written).unwrap(), value, "{line}");
    }
}

#[test]
fn what_a_script_called_is_told_with_the_script() {
    let begun = r#"{"step":{"id":2,"state":"running","tool":"read","text":"read a","parent":1}}"#;
    let Ok(FromWaja::Step(step)) = decode_from(begun) else {
        panic!("{begun}")
    };
    assert_eq!((step.parent, step.again), (Some(1), false));
    let same = begun.replace("\"parent\":1", "\"parent\":1,\"again\":true");
    assert!(matches!(decode_from(&same), Ok(FromWaja::Step(step)) if step.again));
    let call = r#"{"tool":"read","text":"read a","output":"1: a","state":"ok"}"#;
    let chat = |calls: &str| {
        let step = format!(r#"{{"tool":"execute","text":"execute","output":"1"{calls}}}"#);
        let line = format!(r#"{{"chat":{{"id":"a","title":"t","cwd":"/","items":[{{"step":{step}}}]}}}}"#);
        match decode_query(&line) {
            Ok(Query::Chat(transcript)) => match transcript.items.as_slice() {
                [Item::Step { calls, .. }] => calls.clone(),
                other => panic!("{other:?}"),
            },
            other => panic!("{other:?}"),
        }
    };
    let read = Call {
        tool: "read".into(),
        text: "read a".into(),
        output: "1: a".into(),
        state: StepState::Ok,
        again: false,
        diff: String::new(),
        turn: String::new(),
    };
    let same = call.replace("\"state\"", "\"again\":true,\"state\"");
    let again = Call {
        again: true,
        ..read.clone()
    };
    assert_eq!(chat(&format!(r#","calls":[{call},{same}]"#)), [read, again]);
    assert_eq!(chat(""), [], "an older one has none");
}

#[test]
fn what_a_step_did_to_files_is_told_with_it() {
    let patch = "--- a/x\n+++ b/x\n@@ -1 +1 @@\n-a\n+b\n";
    let told = json!(patch).to_string();
    let ended = format!(r#"{{"step":{{"id":2,"state":"ok","output":"Updated x","diff":{told},"turn":"0a1b"}}}}"#);
    let Ok(FromWaja::Step(step)) = decode_from(&ended) else {
        panic!("{ended}")
    };
    assert_eq!(
        (step.diff.as_deref(), step.turn.as_deref()),
        (Some(patch), Some("0a1b"))
    );
    assert_eq!(encode_from(&FromWaja::Step(step)), ended);
    let edit = format!(r#"{{"tool":"edit","text":"edit x","output":"Updated x","diff":{told},"turn":"0a1b"}}"#);
    let script = format!(r#"{{"tool":"execute","text":"execute","output":"","calls":[{edit}]}}"#);
    let items = format!(r#"[{{"step":{edit}}},{{"step":{script}}}]"#);
    let line = format!(r#"{{"chat":{{"id":"a","title":"t","cwd":"/","items":{items},"undone":{{"0a1b":"2c3d"}}}}}}"#);
    let Ok(Query::Chat(transcript)) = decode_query(&line) else {
        panic!("{line}")
    };
    match transcript.items.as_slice() {
        [Item::Step { diff, turn, .. }, Item::Step { diff: none, calls, .. }] => {
            assert_eq!((turn.as_str(), calls[0].turn.as_str()), ("0a1b", "0a1b"));
            assert_eq!(
                (diff.as_str(), none.as_str(), calls[0].diff.as_str()),
                (patch, "", patch)
            );
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(transcript.undone.get("0a1b").map(String::as_str), Some("2c3d"));
    assert_eq!(encode_query(&Query::Chat(transcript)), line);
}

#[test]
fn a_step_tells_what_it_is_for_and_the_plan_that_it_gives() {
    let begun = r#"{"step":{"id":3,"state":"running","tool":"todo","text":"todo 1/2 b","about":"Plan it","plan":{"title":"Both","items":[{"text":"a","status":"completed"},{"text":"b","status":"in_progress"},{"text":"c","status":"later"}]}}}"#;
    let Ok(FromWaja::Step(step)) = decode_from(begun) else {
        panic!("{begun}")
    };
    assert_eq!(step.about.as_deref(), Some("Plan it"));
    let plan = step.plan.clone().unwrap();
    let states: Vec<_> = plan
        .items
        .iter()
        .map(|item| (item.text.as_str(), item.status))
        .collect();
    assert_eq!(plan.title.as_deref(), Some("Both"));
    assert_eq!(
        states,
        [
            ("a", PlanStatus::Completed),
            ("b", PlanStatus::InProgress),
            ("c", PlanStatus::Pending), // a word of a later version
        ]
    );
    assert_eq!(encode_from(&FromWaja::Step(step)), begun.replace("later", "pending"));
    for bad in [r#"[]"#, r#"{}"#, r#"{"items":[1]}"#, r#"{"items":[{"text":"a"}]}"#] {
        let line = format!(r#"{{"step":{{"id":3,"state":"running","plan":{bad}}}}}"#);
        assert!(decode_from(&line).unwrap_err().contains("step"), "{line}");
    }
    let cleared = decode_from(r#"{"step":{"id":3,"state":"running","plan":{"items":[]}}}"#);
    assert!(matches!(cleared, Ok(FromWaja::Step(step)) if step.plan.as_deref() == Some(&Plan::default())));
}

#[test]
fn a_kept_chat_tells_the_team_that_worked_in_a_turn() {
    let line = r#"{"chat":{"id":"a","title":"t","cwd":"/","items":[{"team":{"limit":2,"members":[{"id":2,"depth":1,"role":"r","task":"one","state":"ok","output":"1","worktree":"/w","began":0.5,"took":4.0,"did":[{"phase":"tool","tool":"read","at":1.5},{"phase":"verified"}]},{"id":3,"parent":2,"depth":2,"role":"r","task":"two","output":""}]}}]}}"#;
    let Ok(Query::Chat(transcript)) = decode_query(line) else {
        panic!("{line}")
    };
    let [Item::Team { limit, members }] = transcript.items.as_slice() else {
        panic!("{transcript:?}")
    };
    assert_eq!((*limit, members.len()), (Some(2), 2));
    assert_eq!((members[0].began, members[0].took), (Some(0.5), Some(4.)));
    assert_eq!(members[0].worktree.as_deref(), Some("/w"));
    let did: Vec<_> = members[0]
        .did
        .iter()
        .map(|did| (did.phase.as_str(), did.tool.as_deref(), did.at))
        .collect();
    assert_eq!(did, [("tool", Some("read"), Some(1.5)), ("verified", None, None)]);
    assert_eq!((members[1].parent, members[1].state), (Some(2), StepState::Unknown));
    assert_eq!(encode_query(&Query::Chat(transcript)), line);
    for bad in [r#"{}"#, r#"{"members":[{"id":1}]}"#, r#"{"members":1}"#] {
        let line = format!(r#"{{"chat":{{"id":"a","title":"t","cwd":"/","items":[{{"team":{bad}}}]}}}}"#);
        assert!(decode_query(&line).unwrap_err().contains("team"), "{line}");
    }
}

/// One that this version does not know hides no chat.
#[test]
fn a_chat_tells_what_stopped_its_last_turn() {
    let line = |limit: &str| format!(r#"{{"chat":{{"id":"a","title":"t","cwd":"/","items":[]{limit}}}}}"#);
    let limit = |line: &str| match decode_query(line) {
        Ok(Query::Chat(chat)) => chat.limit,
        other => panic!("{other:?}"),
    };
    for (told, read) in [
        ("", None),
        (r#","limit":"time""#, Some(Ceiling::Time)),
        (r#","limit":"tokens""#, Some(Ceiling::Tokens)),
    ] {
        let line = line(told);
        assert_eq!(limit(&line), read);
        assert_eq!(encode_query(&decode_query(&line).unwrap()), line);
    }
    assert_eq!(limit(&line(r#","limit":"moon""#)), None);
}

#[test]
fn an_answer_is_read_into_its_types() {
    let chat = r#"{"chat":{"id":"a1","title":"t","cwd":"/w","items":[
        {"user":{"text":"hi"}},{"hologram":{"x":1}},
        {"step":{"tool":"terminal","text":"ls","output":"","new":true}},
        {"assistant":{"text":"ok"}}],"extra":1},"x":2}"#
        .replace('\n', "");
    assert_eq!(
        decode_query(&chat),
        Ok(Query::Chat(Transcript {
            id: "a1".into(),
            title: "t".into(),
            cwd: "/w".into(),
            items: vec![
                Item::User { text: "hi".into() },
                Item::Step {
                    state: StepState::Unknown,
                    tool: "terminal".into(),
                    text: "ls".into(),
                    output: String::new(),
                    calls: vec![],
                    diff: String::new(),
                    turn: String::new(),
                    about: None,
                    plan: None,
                },
                Item::Assistant {
                    text: "ok".into(),
                    samples: vec![],
                    worked_ms: None
                },
            ],
            undone: Default::default(),
            limit: None,
            context: vec![],
        }))
    );
    assert_eq!(
        decode_query(r#"{"folder":[{"path":"/a","trust":true},{"path":"/","more":1}]}"#),
        Ok(Query::Folder(vec![
            FolderItem {
                path: "/a".into(),
                trust: Some(true)
            },
            FolderItem {
                path: "/".into(),
                trust: None
            },
        ]))
    );
    assert_eq!(
        decode_query(r#"{"setup":{"provider":"p","model":"m","url":"","key":"from_the_future","ready":false}}"#),
        Ok(Query::Setup(Setup {
            provider: "p".into(),
            model: "m".into(),
            url: String::new(),
            key: KeyState::Unknown,
            ready: false
        }))
    );
    assert_eq!(
        decode_query(r#"{"hologram":[]}"#),
        Ok(Query::Unknown("hologram".into()))
    );
    assert_eq!(
        decode_query(r#"{"hologram":[],"models":["a"]}"#),
        Ok(Query::Models(vec!["a".into()], Default::default()))
    );
    assert_eq!(decode_query(r#"{"ok":{"new":1}}"#), Ok(Query::Ok {}));
}

#[test]
fn a_quota_tells_what_is_left_and_never_less_than_nothing() {
    let line = r#"{"quota":[{"id":"x","title":"X","state":"from_the_future","windows":[{"name":"week","used":130}]}]}"#;
    let Ok(Query::Quota(plans)) = decode_query(line) else {
        panic!("{line} is a quota");
    };
    assert_eq!(plans[0].state, QuotaState::Unknown);
    let window = &plans[0].windows[0];
    assert_eq!((window.used, window.left(), window.resets), (100, 0, None));
}

#[test]
fn a_file_with_rules_from_a_later_version_is_read_all_the_same() {
    let line = r#"{"permissions":[{"kind":"from_the_future","grants":false,"rules":[{"effect":"maybe","rule":"Bash"},{"effect":"deny","rule":"Edit"}]}]}"#;
    let Ok(Query::Permissions(files)) = decode_query(line) else {
        panic!("{line} is a list of files");
    };
    let RuleFile { file, kind, rules, .. } = &files[0];
    assert_eq!((file, kind), (&None, &RuleKind::Unknown));
    assert_eq!(rules, &[(PermissionEffect::Deny, "Edit".to_owned())]);
    assert!(files[0].skipped.is_empty() && files[0].broken.is_none());
    for (wrong, what) in [
        (r#"{"kind":"own","grants":true}"#, "rules"),
        (r#"{"kind":"own","grants":true,"rules":["Edit"]}"#, "rules"),
        (r#"{"kind":"own","rules":[]}"#, "grants"),
        (r#"{"grants":true,"rules":[]}"#, "kind"),
        (
            r#"{"kind":"own","grants":true,"rules":[],"skipped":[{"rule":"x"}]}"#,
            "why",
        ),
    ] {
        let error = decode_query(&format!(r#"{{"permissions":[{wrong}]}}"#)).expect_err(wrong);
        assert!(error.contains("permissions") && error.contains(what), "{error}");
    }
}

#[test]
fn a_provider_is_opened_with_a_key_unless_it_says_that_the_user_signs_in() {
    let of = |more: &str| {
        let line = format!(
            r#"{{"providers":[{{"name":"p","title":"","description":"","url":"","key":"set","ask_url":false{more}}}]}}"#
        );
        match decode_query(&line) {
            Ok(Query::Providers(all)) => all[0].sign_in,
            other => panic!("{other:?}"),
        }
    };
    assert!(!of(""));
    assert!(of(r#","sign_in":true"#));
}

#[test]
fn a_bad_answer_is_an_error_naming_it() {
    let cases = [
        (r#"{"chats":{}}"#, "chats", "array"),
        (
            r#"{"chats":[{"id":"a","title":"","cwd":"","updated":"now","open":false}]}"#,
            "chats",
            "updated",
        ),
        (r#"{"models":[1]}"#, "models", "string"),
        (
            r#"{"setup":{"provider":"p","model":"m","url":"","key":"set"}}"#,
            "setup",
            "ready",
        ),
        (r#"{"folder":[{"path":"/","trust":"yes"}]}"#, "folder", "trust"),
        (r#"{"ok":true}"#, "ok", "object"),
        (
            r#"{"chat":{"id":"a","title":"","cwd":"","items":[{"user":{}}]}}"#,
            "user",
            "text",
        ),
    ];
    for (line, kind, what) in cases {
        let error = decode_query(line).expect_err(line);
        assert!(error.contains(kind) && error.contains(what), "{line}: {error}");
    }
    for line in ["", "not json", "[]", "{}"] {
        assert!(decode_query(line).is_err(), "{line:?}");
    }
}

#[test]
fn an_answer_has_one_key_and_leaves_out_what_is_not_there() {
    let folder = Query::Folder(vec![
        FolderItem {
            path: "/a".into(),
            trust: Some(false),
        },
        FolderItem {
            path: "/".into(),
            trust: None,
        },
    ]);
    assert_eq!(
        encode_query(&folder),
        r#"{"folder":[{"path":"/a","trust":false},{"path":"/"}]}"#
    );
    assert_eq!(
        encode_query(&Query::Models(vec![], Default::default())),
        r#"{"models":[]}"#
    );
    assert_eq!(encode_query(&Query::Ok {}), r#"{"ok":{}}"#);
    let setup = Query::Setup(Setup {
        provider: String::new(),
        model: String::new(),
        url: String::new(),
        key: KeyState::NotNeeded,
        ready: false,
    });
    assert_eq!(
        encode_query(&setup),
        r#"{"setup":{"provider":"","model":"","url":"","key":"not_needed","ready":false}}"#
    );
}

#[test]
fn the_schema_refuses_a_bad_answer() {
    let schema = load();
    let bad = [
        r#"{"chats":[{"id":"a","title":"","cwd":"","updated":1}]}"#,
        r#"{"chats":{}}"#,
        r#"{"models":[1]}"#,
        r#"{"setup":{"provider":"","model":"","url":"","key":"maybe","ready":true}}"#,
        r#"{"chat":{"id":"a","title":"","cwd":"","items":[{"step":{"tool":"t"}}]}}"#,
        r#"{"folder":[{"path":"/","trust":"yes"}]}"#,
        r#"{"folder":[],"models":[]}"#,
        r#"{"ok":true}"#,
        r#"{}"#,
    ];
    for line in bad {
        let value: Value = serde_json::from_str(line).unwrap();
        assert!(check(&schema, "query", &value).is_err(), "query accepted {line}");
    }
}

#[test]
fn composer_options_are_additive_and_validate_paths() {
    let wire = r#"{"message":{"id":8,"text":"abc","mode":"plan","model":"m2","effort":"high","fast":true,"files":["/tmp/a.jpg","/tmp/b.txt"]}}"#;
    let m = waja_protocol::decode_to(wire).unwrap();
    assert_eq!(waja_protocol::decode_to(&waja_protocol::encode_to(&m)).unwrap(), m);
    for bad in [
        wire.replace("plan", "execute"),
        wire.replace("m2", " "),
        wire.replace("high", "maximum"),
        wire.replace("true", "1"),
        wire.replace("/tmp/a", "../a"),
        wire.replace("/tmp/b", ""),
    ] {
        assert!(waja_protocol::decode_to(&bad).is_err());
    }
}

#[test]
fn messages_reject_invalid_compaction_percentages() {
    for value in ["-1", "0", "101", "256", "85.5", "null", r#""85""#] {
        let line = format!(r#"{{"message":{{"id":1,"text":"go","compact_at":{value}}}}}"#);
        assert!(waja_protocol::decode_to(&line).is_err(), "{line}");
    }
}
