//! What a question tells that a rule has asked.
use super::*;

/// Neither a link nor `~` tells where it leads, so the question of a rule does too.
#[test]
fn a_question_by_a_rule_tells_where_a_file_lies() {
    for (name, policy) in hosts() {
        if matches!(name, "plan" | "silent" | "none") {
            continue; // nobody is asked
        }
        let t = with_box();
        host(&t, &policy);
        let outside = dir(&t).join("outside.txt");
        fs::write(&outside, "x").unwrap();
        symlink(&outside, t.app.cwd().join("notes.txt")).unwrap();
        claude(&t, json!({"ask": ["Edit"]}));
        let (_, asked) = becomes(&t, "write", json!({"path": "notes.txt", "content": "y"}));
        assert!(asked[0].args.contains_key("leads_to"), "{name}: {:?}", asked[0].args);
        chat::end(&t.app).unwrap();
    }
}

/// What a restoring would write is told in a question of a rule too.
#[test]
fn a_question_by_a_rule_tells_what_is_taken_back() {
    for (name, policy) in hosts() {
        if matches!(name, "plan" | "silent" | "none") {
            continue;
        }
        let t = with_box();
        host(&t, &hosts()[4].1);
        let wrote = run(tools::invoke(
            &t.app,
            "write",
            object(json!({"path": "made.txt", "content": "new"})),
        ))
        .unwrap();
        let id = wrote
            .text
            .split(|c: char| !c.is_ascii_alphanumeric())
            .find(|w| w.len() >= 16)
            .map(str::to_owned);
        host(&t, &policy);
        claude(&t, json!({"ask": ["Edit"]}));
        let (_, asked) = becomes(&t, "revert", json!({"id": id}));
        assert!(asked[0].args.contains_key("remove"), "{name}: {:?}", asked[0].args);
        chat::end(&t.app).unwrap();
    }
}
