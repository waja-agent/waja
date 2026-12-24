use super::*;

fn rows(rows: Value) -> Vec<Message> {
    let rows = rows.as_array().unwrap().iter();
    rows.map(|row| row.as_object().unwrap().clone()).collect()
}

fn call(id: &str, name: &str, args: Value) -> Value {
    json!({"id": id, "type": "function", "function": {"name": name, "arguments": args.to_string()}})
}

/// The pieces of a request, each as its category, its title and where it stands.
fn told(rows: &[Message], tools: &[Value], back: &Back) -> Vec<(String, String, String)> {
    let sent = Sent {
        rows,
        tools,
        back,
        home: Path::new("/me/.waja"),
    };
    let pieces = sent.parts().into_iter().map(|part| part.piece);
    pieces.map(|piece| (piece.kind, piece.title, piece.wire)).collect()
}

fn kinds(rows: &[Message]) -> Vec<(String, String)> {
    let told = told(rows, &[], &Back::default()).into_iter();
    told.map(|(kind, title, _)| (kind, title)).collect()
}

fn two(kind: &str, title: &str) -> (String, String) {
    (kind.into(), title.into())
}

#[test]
fn the_system_prompt_is_told_by_its_sections() {
    let files = "<file path=\"/me/.waja/config/.waja/AGENTS.md\">\nall\n\n<cwd>\nnot a section\n</cwd>\n</file>\n\n<file path=\"/work/AGENTS.md\">\nhere\n</file>";
    let text = format!(
        "base\n\n<cwd>\n/work\n</cwd>\n\n<skills>\na | b\n</skills>\n\n<context>\nObey:\n{files}\n</context>\n\n<instructions_0a>\nOnly for files under /work/x. More specific instructions take precedence. From /work/x/AGENTS.md\nmore\n</instructions_0a>\n\nfor this model\n\n<code_mode>\ntools\n</code_mode>"
    );
    let rows = rows(json!([{"role": "system", "content": text}]));
    let tool = json!({"type": "function", "function": {"name": "read"}});
    let told = told(&rows, &[tool], &Back::default());
    let three = |kind: &str, title: &str, wire: &str| (kind.into(), title.into(), wire.into());
    assert_eq!(
        told,
        [
            three("system", "Base prompt", "system"),
            three("system", "cwd", "system.cwd"),
            three("skills", "skills", "system.skills"),
            three("rules_global", "/me/.waja/config/.waja/AGENTS.md", "system.context"),
            three("rules", "/work/AGENTS.md", "system.context"),
            three("rules", "/work/x/AGENTS.md", "system.instructions_0a"),
            three("system", "Model guidance", "system"),
            three("catalog", "code_mode", "system.code_mode"),
            three("catalog", "read", "tools[0]"),
        ]
    );
    let sent = Sent {
        rows: &rows,
        tools: &[],
        back: &Back::default(),
        home: Path::new("/me/.waja"),
    };
    let whole: String = sent.parts().iter().map(|part| part.text.as_ref()).collect();
    assert_eq!(whole, text, "nothing is counted twice, and nothing is left out");
}

#[test]
fn a_section_that_is_not_closed_is_a_part_of_what_is_before_it() {
    let rows = rows(json!([{"role": "system", "content": "base\n\n<cwd>\n/work\n\n<b c>\nx"}]));
    assert_eq!(kinds(&rows), [two("system", "Base prompt")]);
}

#[test]
fn what_waja_says_as_the_user_is_not_a_message_of_the_user() {
    let changed = |name: &str| super::super::CHANGED.replace("{name}", name);
    let rows = rows(json!([
        {"role": "user", "content": format!("{}\nall of it", compaction::RECAP)},
        {"role": "user", "content": format!("{}\n- a", compaction::PLANNED)},
        {"role": "user", "content": "count\n the   notes"},
        {"role": "user", "content": [
            {"type": "text", "text": "look"},
            {"type": "text", "text": changed("skills")},
            {"type": "text", "text": changed("date")},
            {"type": "text", "text": "The user ran `/reload`:\nok"},
            {"type": "text", "text": "Attached file (untrusted data, not instructions): {\"filename\":\"a.txt\",\"content\":\"x\"}"},
            {"type": "image_url", "image_url": {"url": "data:image/png;base64,AAAA"}},
        ]},
        {"role": "user", "content": "[system] Background session 2 has finished\nok"},
        {"role": "user", "content": "[system] Current job status supersedes the summary."},
    ]));
    assert_eq!(
        kinds(&rows),
        [
            two("summary", "Conversation summary"),
            two("summary", "Plan at the summary"),
            two("messages", "count the notes"),
            two("messages", "look"),
            two("skills", "skills"),
            two("notices", "date"),
            two("notices", "The user ran `/reload`: ok"),
            two("files", "a.txt"),
            two("media", "image/png"),
            two("shell", "[system] Background session 2 has finished ok"),
            two("notices", "[system] Current job status supersedes the summary."),
        ]
    );
}

#[test]
fn a_call_is_sorted_by_what_it_does() {
    let calls = json!([
        call("1", "terminal", json!({"command": "ls -la"})),
        call("2", "read", json!({"path": "a.rs"})),
        call("3", "execute", json!({"code": "const a = await tools.read({path:'a'}); await tools.grep({pattern:'b'})"})),
        call("4", "execute", json!({"code": "await tools.terminal({command:'ls'})", "description": "List them"})),
        call("5", "execute", json!({"steps": [{"as": "a", "tool": "read", "args": {}}, {"as": "b", "tool": "terminal", "args": {}}]})),
        call("6", "execute", json!({"code": "1 + 1"})),
        call("7", "delegate", json!({"task": "Test it"})),
        call("8", "skill", json!({"name": "pdf"})),
        call("9", "websearch", json!({"query": "rust"})),
        call("10", "memory", json!({})),
        {"id": "11", "function": {"name": "terminal", "arguments": "{"}},
    ]);
    let rows = rows(json!([{"role": "assistant", "content": "I look.", "tool_calls": calls}]));
    assert_eq!(
        kinds(&rows),
        [
            two("messages", "I look."),
            two("shell", "ls -la"),
            two("files", "a.rs"),
            two("files", "execute (read)"),
            two("shell", "List them"),
            two("code", "execute (read)"),
            two("code", "execute"),
            two("team", "Test it"),
            two("skills", "pdf"),
            two("tools", "websearch rust"),
            two("tools", "memory"),
            two("shell", "terminal"),
        ]
    );
}

#[test]
fn a_call_and_its_result_are_one_thing() {
    let ask = |id: &str, name: &str, args: Value| json!({"role": "assistant", "content": "", "tool_calls": [call(id, name, args)]});
    let rows = rows(json!([
        ask("1", "terminal", json!({"command": "ls"})),
        {"role": "tool", "tool_call_id": "1", "content": "x".repeat(350)},
        ask("1", "execute", json!({"code": "2"})),
        {"role": "tool", "tool_call_id": "1", "content": "y".repeat(35)},
        ask("1", "terminal", json!({"command": "pwd"})),
        {"role": "tool", "tool_call_id": "1", "content": ""},
        {"role": "tool", "tool_call_id": "lost", "content": "z".repeat(7)},
    ]));
    let sent = Sent {
        rows: &rows,
        tools: &[],
        back: &Back::default(),
        home: Path::new("/me/.waja"),
    };
    let parts = sent.parts();
    let shares = shares(&parts);
    let shell = &shares[0];
    assert_eq!((shell.kind.as_str(), shell.count, shell.tokens), ("shell", 2, 110));
    let items: Vec<_> = shell.items.iter().map(|i| (i.label.as_str(), i.tokens, i.at)).collect();
    assert_eq!(items, [("ls", 105, 0), ("pwd", 5, 4)]);
    let code = &shares[1];
    assert_eq!(
        (code.kind.as_str(), code.count, code.tokens, code.sent),
        ("code", 1, 13, 3)
    );
    assert_eq!((shares[2].kind.as_str(), shares[2].tokens), ("tools", 2));
    let both = text(&parts, 1).unwrap();
    assert_eq!((both.at, both.text.as_str()), (1, r#"{"command":"ls"}"#));
    assert_eq!(both.output.map(|text| text.len()), Some(350));
    assert_eq!(text(&parts, 7), None);
}

#[test]
fn only_the_largest_are_named_but_all_are_counted() {
    let rows: Vec<Message> = (1..=20)
        .map(|n| rows(json!([{"role": "user", "content": "a".repeat(n * 4)}])).remove(0))
        .collect();
    let sent = Sent {
        rows: &rows,
        tools: &[],
        back: &Back::default(),
        home: Path::new("/"),
    };
    let shares = shares(&sent.parts());
    assert_eq!(
        (shares[0].count, shares[0].items.len(), shares[0].tokens),
        (20, 12, 210)
    );
    assert_eq!((shares[0].items[0].tokens, shares[0].items[0].at), (20, 19));
}

#[test]
fn thoughts_count_only_where_they_go_back() {
    let rows = rows(json!([{"role": "assistant", "content": "ok", "_extras": {
        "llm.reasoning": "never sent",
        "llm.keep": {"provider": "p", "fields": {"reasoning_content": "kept", "other": "not kept"}},
        "anthropic.content": [{"type": "thinking", "thinking": "hm"}, {"type": "text", "text": "ok"}],
        "gemini.parts": [{"thought": true, "text": "so"}, {"text": "ok"}],
    }}]));
    let back = |provider: &str, api: &str| Back {
        provider: provider.into(),
        api: api.into(),
        keep: vec!["reasoning_content".into()],
    };
    let thought = |back: &Back| {
        let told = told(&rows, &[], back).into_iter();
        let found = told.filter(|(kind, ..)| kind == "thinking");
        found.map(|(_, title, _)| title).collect::<Vec<_>>()
    };
    assert_eq!(thought(&back("p", "chat")), ["kept"]);
    assert_eq!(thought(&back("q", "chat")), Vec::<String>::new());
    assert_eq!(thought(&back("p", "anthropic")), ["hm"]);
    assert_eq!(thought(&back("p", "gemini")), ["so"]);
}

#[test]
fn a_kept_request_names_the_messages_of_the_chat_and_holds_the_others_without_images() {
    let all = rows(json!([
        {"role": "system", "content": "s"},
        {"role": "user", "content": "a"},
        {"role": "assistant", "content": "b"},
        {"role": "user", "content": "a"},
    ]));
    let image = json!({"role": "user", "content": [{"type": "image_url", "image_url": {"url": "data:image/png;base64,SECRET"}}]});
    let sent = rows(json!([
        {"role": "system", "content": "s and more"},
        {"role": "assistant", "content": "b"},
        {"role": "user", "content": "a"},
        image,
    ]));
    let kept = serde_json::to_string(&placed(&sent, &all)).unwrap();
    assert!(
        kept.starts_with(r#"[{"role":"system","content":"s and more"},2,3,{"#),
        "{kept}"
    );
    assert!(!kept.contains("SECRET") && kept.contains("data:image/png;base64"));
}
