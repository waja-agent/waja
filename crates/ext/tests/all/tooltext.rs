use serde_json::{Value, json};
use waja_ai::Message;
use waja_core::App;
use waja_core::assets::{FILES, materialize};
use waja_core::testing::World;
use waja_ext::tooltext::{self, Visible};

fn message(value: Value) -> Message {
    match value {
        Value::Object(map) => map,
        other => panic!("not a message: {other}"),
    }
}

fn app(world: &World) -> std::rc::Rc<App> {
    let app = App::new(world.boot());
    materialize(&app).unwrap();
    app
}

fn shout() -> Value {
    json!({"type": "function", "function": {"name": "shout", "description": "Say it loud é", "parameters": {"type": "object"}}})
}

fn text(message: &Message) -> &str {
    message["content"].as_str().unwrap()
}

#[test]
fn tools_go_into_the_system_prompt_and_results_become_user_text() {
    let world = World::new();
    let app = app(&world);
    let messages: Vec<Message> = [
        json!({"role": "system", "content": "S"}),
        json!({"role": "user", "content": "u"}),
        json!({"role": "assistant", "content": "ok", "tool_calls": [
            {"id": "c1", "type": "function", "function": {"name": "shout", "arguments": "{\"text\": \"hé\"}"}}]}),
        json!({"role": "tool", "tool_call_id": "c1", "content": "42"}),
    ]
    .into_iter()
    .map(message)
    .collect();
    let plain = tooltext::write(&app, &messages, &[shout()]).unwrap();

    let listed = r#"{"name": "shout", "description": "Say it loud é", "parameters": {"type": "object"}}"#;
    // the shipped prompt, read apart from the code: the tools go where it leaves a place for them
    let (_, shipped) = FILES.iter().find(|(path, _)| *path == "prompts/tools.md").unwrap();
    let (before, after) = shipped.trim().split_once("{tools}").expect("a place for the tools");
    let expected = format!("S\n\n<tools>\n{before}{listed}{after}\n</tools>");
    assert_eq!(text(&plain[0]), expected);
    assert_eq!(plain[0]["role"], "system");
    assert_eq!(plain.len(), 4);
    assert_eq!(plain[1], message(json!({"role": "user", "content": "u"})));
    assert_eq!(
        plain[2],
        message(json!({"role": "assistant", "content":
            "ok\n<tool_call>\n{\"name\": \"shout\", \"arguments\": {\"text\": \"hé\"}}\n</tool_call>"}))
    );
    assert_eq!(
        plain[3],
        message(json!({"role": "user", "content": "<tool_response>\n42\n</tool_response>"}))
    );
    for each in &plain {
        assert_eq!(each.keys().collect::<Vec<_>>(), ["role", "content"]);
    }
}

#[test]
fn text_tools_keep_user_instructions_and_drop_binary_and_hidden_parts() {
    let world = World::new();
    let app = app(&world);
    let user = message(json!({"role":"user","content":[
        {"type":"text","text":"ตรวจสอบ"},
        {"type":"image_url","image_url":{"url":"binary"}},
        {"type":"reasoning","text":"hidden"},
        {"type":"text","text":"Plan mode"}
    ]}));
    let plain = tooltext::write(&app, &[user], &[shout()]).unwrap();
    assert_eq!(text(&plain[1]), "ตรวจสอบ\n\nPlan mode");
}

#[test]
fn neighbours_of_one_role_are_merged_but_not_the_assistants() {
    let world = World::new();
    let app = app(&world);
    let messages: Vec<Message> = [
        json!({"role": "user", "content": "a"}),
        json!({"role": "tool", "content": "1"}),
        json!({"role": "tool", "content": null}),
        json!({"role": "assistant", "content": "x"}),
        json!({"role": "assistant", "content": "y"}),
    ]
    .into_iter()
    .map(message)
    .collect();
    let plain = tooltext::write(&app, &messages, &[]).unwrap();
    assert_eq!(plain.len(), 3, "no system message without text or tools");
    assert_eq!(plain[0]["role"], "user");
    assert_eq!(
        text(&plain[0]),
        "a\n\n<tool_response>\n1\n</tool_response>\n\n<tool_response>\n\n</tool_response>"
    );
    assert_eq!((text(&plain[1]), text(&plain[2])), ("x", "y"));
}

#[test]
fn calls_with_empty_or_broken_arguments_are_written_as_they_are() {
    let world = World::new();
    let app = app(&world);
    let call =
        |arguments: &str| json!({"id": "i", "type": "function", "function": {"name": "n", "arguments": arguments}});
    let messages = vec![message(
        json!({"role": "assistant", "tool_calls": [call(""), call("{oops")]}),
    )];
    let plain = tooltext::write(&app, &messages, &[]).unwrap();
    assert_eq!(
        text(&plain[0]),
        "\n<tool_call>\n{\"name\": \"n\", \"arguments\": {}}\n</tool_call>\n<tool_call>\n{\"name\": \"n\", \"arguments\": \"{oops\"}\n</tool_call>"
    );
}

#[test]
fn a_call_in_text_becomes_a_tool_call() {
    let reply = message(json!({"role": "assistant", "content":
        "ok <tool_call>{\"name\":\"shout\",\"arguments\":{\"text\":\"hi\"}}</tool_call>", "extra": 1}));
    let read = tooltext::read(reply);
    assert_eq!(read["content"], "ok");
    assert_eq!(read["extra"], 1);
    let calls = read["tool_calls"].as_array().unwrap();
    assert_eq!(calls.len(), 1);
    let id = calls[0]["id"].as_str().unwrap();
    let hex = id.strip_prefix("call_").unwrap();
    assert!(hex.len() == 8 && hex.chars().all(|c| c.is_ascii_hexdigit()), "{id}");
    assert_eq!(calls[0]["type"], "function");
    assert_eq!(calls[0]["function"]["name"], "shout");
    let arguments: Value = serde_json::from_str(calls[0]["function"]["arguments"].as_str().unwrap()).unwrap();
    assert_eq!(arguments, json!({"text": "hi"}));
}

#[test]
fn loose_calls_are_read_too() {
    let reply = message(json!({"role": "assistant", "content":
        "a <tool_call>{\"name\":\"p\",\"parameters\":{\"x\":1}}</tool_call> b <tool_call>\n{\"name\":\"q\",\"y\":\"é\"}"}));
    let read = tooltext::read(reply);
    assert_eq!(read["content"], "a  b");
    let calls = read["tool_calls"].as_array().unwrap();
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[0]["function"], json!({"name": "p", "arguments": "{\"x\": 1}"}));
    assert_eq!(
        calls[1]["function"],
        json!({"name": "q", "arguments": "{\"y\": \"é\"}"})
    );
}

#[test]
fn a_block_that_is_no_call_is_answered_as_an_unknown_tool() {
    for body in ["not json", "[1]", "{\"name\": 5}", "{\"arguments\": {}}"] {
        let reply = message(json!({"role": "assistant", "content": format!("<tool_call>{body}</tool_call>")}));
        let read = tooltext::read(reply);
        assert_eq!(read["content"], "");
        assert_eq!(
            read["tool_calls"][0]["function"],
            json!({"name": "", "arguments": "{}"}),
            "{body}"
        );
    }
}

#[test]
fn a_string_of_arguments_is_kept_and_a_reply_without_calls_gains_none() {
    let reply = message(json!({"role": "assistant", "content":
        "<tool_call>{\"name\":\"n\",\"arguments\":\"raw text\"}</tool_call>"}));
    assert_eq!(
        tooltext::read(reply)["tool_calls"][0]["function"]["arguments"],
        "raw text"
    );
    let plain = tooltext::read(message(json!({"role": "assistant", "content": "  hi  "})));
    assert_eq!(plain, message(json!({"role": "assistant", "content": "hi"})));
}

#[test]
fn a_half_arrived_tag_is_held_back() {
    let mut visible = Visible::new();
    assert_eq!(visible.push("say <tool"), ("say ".to_string(), false));
    assert_eq!(visible.push("_call>{"), (String::new(), true));
    assert_eq!(visible.push("more"), (String::new(), false));
}

#[test]
fn text_that_only_looked_like_the_tag_is_shown_in_the_end() {
    let mut visible = Visible::new();
    assert_eq!(visible.push("a <"), ("a ".to_string(), false));
    assert_eq!(visible.push("b é"), ("<b é".to_string(), false));
    assert_eq!(visible.push("<tool_call>"), (String::new(), true));
}

#[test]
fn thai_text_in_pieces_is_shown_whole_before_the_tag() {
    let thai = "สวัสดีครับ ลองดู";
    let split = thai.char_indices().nth(3).unwrap().0; // between two Thai characters
    let mut visible = Visible::new();
    let mut shown = String::new();
    let mut starts = 0;
    for piece in [&thai[..split], &thai[split..], "<tool", "_call>", "{\"name\": \"x\"}"] {
        let (text, started) = visible.push(piece);
        shown.push_str(&text);
        starts += usize::from(started);
    }
    assert_eq!(shown, thai);
    assert_eq!(starts, 1);
}
