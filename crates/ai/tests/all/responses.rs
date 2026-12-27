//! The Responses API: what goes out for a conversation, and what its events become.

use serde_json::{Map, Value, json};
use waja_ai::responses::{KEPT, Responses};
use waja_ai::{Finished, LlmError, LlmErrorKind, Message, Protocol, Request, StreamEvent};

fn messages(all: &[Value]) -> Vec<Message> {
    all.iter().map(|m| m.as_object().unwrap().clone()).collect()
}

fn encode(all: &[Value], tools: &[Value], body: Value) -> Value {
    let (messages, body) = (messages(all), body.as_object().unwrap().clone());
    let request = Request {
        provider: "chatgpt",
        model: "m",
        messages: &messages,
        tools,
        body: &body,
        keep: &[],
        cache: "",
        max_tokens: None,
    };
    assert_eq!(Responses.path(&request), "/responses");
    Responses.encode(&request).unwrap()
}

fn decode(events: &[Value]) -> (Vec<StreamEvent>, Result<Finished, LlmError>) {
    let body = Map::new();
    let request = Request {
        provider: "chatgpt",
        model: "m",
        messages: &[],
        tools: &[],
        body: &body,
        keep: &[],
        cache: "",
        max_tokens: None,
    };
    let mut decoder = Responses.decoder(&request);
    let mut seen = Vec::new();
    for event in events {
        match decoder.push(&event.to_string()) {
            Ok(events) => seen.extend(events),
            Err(error) => return (seen, Err(error)),
        }
    }
    (seen, decoder.finish())
}

fn delta(text: &str) -> Value {
    json!({"type": "response.output_text.delta", "delta": text})
}

fn done(item: Value) -> Value {
    json!({"type": "response.output_item.done", "item": item})
}

fn call(id: &str) -> Value {
    json!({"type": "function_call", "id": format!("fc_{id}"), "call_id": id, "name": "terminal", "arguments": "{\"command\":\"ls\"}"})
}

#[test]
fn a_conversation_becomes_instructions_and_items() {
    let wire = encode(
        &[
            json!({"role": "system", "content": "be brief"}),
            json!({"role": "user", "content": [
                {"type": "text", "text": "look"},
                {"type": "image_url", "image_url": {"url": "data:image/png;base64,AA"}},
            ]}),
            json!({"role": "assistant", "content": "one", "tool_calls": [
                {"id": "c1", "type": "function", "function": {"name": "terminal", "arguments": ""}},
            ]}),
            json!({"role": "tool", "tool_call_id": "c1", "content": "done"}),
            json!({"role": "system", "content": "and kind"}),
            json!({"role": "user", "content": ""}),
        ],
        &[],
        json!({}),
    );
    assert_eq!(
        wire,
        json!({
            "model": "m",
            "instructions": "be brief\n\nand kind",
            "input": [
                {"role": "user", "content": [
                    {"type": "input_text", "text": "look"},
                    {"type": "input_image", "image_url": "data:image/png;base64,AA"},
                ]},
                {"role": "assistant", "content": [{"type": "output_text", "text": "one"}]},
                {"type": "function_call", "call_id": "c1", "name": "terminal", "arguments": "{}"},
                {"type": "function_call_output", "call_id": "c1", "output": "done"},
            ],
            "reasoning": {"summary": "auto"},
            "store": false,
            "stream": true,
        })
    );
}

#[test]
fn a_result_with_a_picture_goes_out_in_parts() {
    let wire = encode(
        &[json!({"role": "tool", "tool_call_id": "c1", "content": [
            {"type": "text", "text": "a screen"},
            {"type": "image_url", "image_url": {"url": "data:image/png;base64,AA"}},
        ]})],
        &[],
        json!({}),
    );
    assert_eq!(
        wire["input"][0]["output"],
        json!([
            {"type": "input_text", "text": "a screen"},
            {"type": "input_image", "image_url": "data:image/png;base64,AA"},
        ])
    );
}

#[test]
fn a_tool_is_told_flat_and_may_leave_fields_out() {
    let parameters = json!({"type": "object", "properties": {"command": {"type": "string"}}});
    let tool =
        json!({"type": "function", "function": {"name": "terminal", "description": "Run", "parameters": parameters}});
    let wire = encode(&[], &[tool], json!({}));
    assert_eq!(
        wire["tools"],
        json!([{"type": "function", "name": "terminal", "description": "Run", "parameters": parameters, "strict": false}])
    );
}

#[test]
fn the_settings_go_where_the_api_has_them_and_the_refused_ones_nowhere() {
    let wire = encode(
        &[],
        &[],
        json!({
            "reasoning_effort": "high", "verbosity": "low", "service_tier": "x", "store": true, "stream": false,
            "max_tokens": 5, "max_output_tokens": 5, "max_completion_tokens": 5, "temperature": 1, "top_p": 1,
            "user": "u", "metadata": {}, "previous_response_id": "r", "truncation": "auto",
        }),
    );
    assert_eq!(
        wire,
        json!({
            "model": "m", "input": [], "text": {"verbosity": "low"}, "service_tier": "x",
            "reasoning": {"summary": "auto", "effort": "high"}, "store": false, "stream": true,
        })
    );
}

#[test]
fn what_was_reasoned_goes_back_only_to_the_same_model_of_the_same_provider() {
    let items = json!([{"type": "reasoning", "id": "rs", "encrypted_content": "e"}, call("c1")]);
    let of = |provider: &str, model: &str| {
        let kept = json!({"provider": provider, "model": model, "items": items});
        let calls = json!([{"id": "c1", "type": "function", "function": {"name": "terminal", "arguments": "{}"}}]);
        let message = json!({"role": "assistant", "content": "", "tool_calls": calls, "_extras": {KEPT: kept}});
        encode(&[message], &[], json!({}))["input"].clone()
    };
    assert_eq!(of("chatgpt", "m"), items);
    for (provider, model) in [("chatgpt", "other"), ("other", "m")] {
        let sent = of(provider, model);
        assert_eq!(sent.as_array().unwrap().len(), 1);
        assert!(!sent.to_string().contains("encrypted_content"), "{provider} {model}");
    }
}

#[test]
fn a_reply_is_text_thoughts_calls_and_counts() {
    let reasoning = json!({"type": "reasoning", "id": "rs", "encrypted_content": "e", "summary": []});
    let (seen, finished) = decode(&[
        json!({"type": "response.created", "response": {}}),
        json!({"type": "response.reasoning_summary_text.delta", "delta": "hm"}),
        json!({"type": "response.reasoning_summary_part.added"}),
        json!({"type": "response.reasoning_summary_text.delta", "delta": "so"}),
        done(reasoning.clone()),
        json!({"type": "response.output_item.added", "item": {"type": "message"}}),
        delta("\n Hel"),
        delta("lo"),
        done(json!({"type": "message", "content": [{"type": "output_text", "text": "Hello"}]})),
        json!({"type": "response.function_call_arguments.delta", "delta": "{"}),
        done(call("a")),
        done(call("b")),
        json!({"type": "response.completed", "response": {"usage": {
            "input_tokens": 75, "input_tokens_details": {"cached_tokens": 5},
            "output_tokens": 20, "output_tokens_details": {"reasoning_tokens": 8}, "total_tokens": 95,
        }}}),
    ]);
    let finished = finished.unwrap();
    let text = |piece: &str| StreamEvent::TextDelta(piece.into());
    let thought = |piece: &str| StreamEvent::ReasoningDelta(piece.into());
    let piece = StreamEvent::ToolCallDelta;
    assert_eq!(
        seen,
        [
            thought("hm"),
            thought("\n\n"),
            thought("so"),
            text("Hel"),
            text("lo"),
            piece.clone(),
            piece.clone(),
            piece
        ]
    );
    let message = finished.message;
    assert_eq!(message["content"], "Hello");
    let called: Vec<&str> = message["tool_calls"]
        .as_array()
        .unwrap()
        .iter()
        .map(|call| call["id"].as_str().unwrap())
        .collect();
    assert_eq!(called, ["a", "b"]);
    assert_eq!(message["tool_calls"][0]["function"]["arguments"], r#"{"command":"ls"}"#);
    assert_eq!(message["_extras"]["llm.reasoning"], "hm\n\nso");
    let kept = &message["_extras"][KEPT];
    assert_eq!((&kept["provider"], &kept["model"]), (&json!("chatgpt"), &json!("m")));
    assert_eq!(kept["items"].as_array().unwrap().len(), 4);
    assert_eq!(kept["items"][0], reasoning);
    assert_eq!(
        Value::Object(finished.usage),
        json!({
            "prompt_tokens": 75, "completion_tokens": 20, "total_tokens": 95,
            "prompt_tokens_details": {"cached_tokens": 5}, "completion_tokens_details": {"reasoning_tokens": 8},
        })
    );
    assert!(!finished.truncated);
}

#[test]
fn two_messages_of_a_reply_are_two_paragraphs() {
    let added = json!({"type": "response.output_item.added", "item": {"type": "message"}});
    let (_, finished) = decode(&[added.clone(), delta("one"), added, delta("two")]);
    assert_eq!(finished.unwrap().message["content"], "one\n\ntwo");
}

#[test]
fn a_message_that_comes_at_once_is_shown_too() {
    let message = json!({"type": "message", "content": [{"type": "output_text", "text": "Hi"}]});
    let (seen, finished) = decode(&[done(message)]);
    assert_eq!(seen, [StreamEvent::TextDelta("Hi".into())]);
    assert_eq!(finished.unwrap().message["content"], "Hi");
}

#[test]
fn what_nobody_can_send_back_is_not_kept() {
    // without its encrypted content the API would look for an item that nobody stored
    let (_, finished) = decode(&[done(json!({"type": "reasoning", "id": "rs"})), delta("x")]);
    assert!(!finished.unwrap().message.contains_key("_extras"));
}

#[test]
fn a_reply_that_is_stopped_keeps_what_has_come_and_no_half_a_call() {
    let piece = json!({"type": "response.function_call_arguments.delta", "delta": "{\"comm"});
    let (_, finished) = decode(&[delta("so far"), piece]);
    let message = finished.unwrap().message;
    assert_eq!(message["content"], "so far");
    assert!(!message.contains_key("tool_calls"));
}

#[test]
fn a_reply_that_is_too_long_is_told_as_that_and_a_filtered_one_is_an_error() {
    let ends =
        |reason: &str| json!({"type": "response.incomplete", "response": {"incomplete_details": {"reason": reason}}});
    assert!(decode(&[delta("x"), ends("max_output_tokens")]).1.unwrap().truncated);
    let error = decode(&[delta("x"), ends("content_filter")]).1.unwrap_err();
    assert_eq!(error.kind, LlmErrorKind::Rejected);
}

#[test]
fn an_error_tells_its_code_and_whether_another_try_helps() {
    let failed =
        |code: &str| json!({"type": "response.failed", "response": {"error": {"code": code, "message": "no"}}});
    let limit = "subscription_sharing_usage_limit_exceeded";
    for (code, kind) in [
        ("server_error", LlmErrorKind::Unavailable),
        ("rate_limit_exceeded", LlmErrorKind::Unavailable),
        ("subscription_sharing_usage_unavailable", LlmErrorKind::Unavailable),
        (limit, LlmErrorKind::Rejected),
        ("invalid_prompt", LlmErrorKind::Rejected),
    ] {
        let error = decode(&[failed(code)]).1.unwrap_err();
        assert_eq!(error.kind, kind, "{code}");
        assert_eq!(error.message, format!("chatgpt: no ({code})"));
    }
    let flat = json!({"type": "error", "code": "server_error", "message": "no"});
    let nested = json!({"type": "error", "error": {"code": "server_error", "message": "no"}});
    for event in [flat, nested] {
        assert_eq!(decode(&[event]).1.unwrap_err().kind, LlmErrorKind::Unavailable);
    }
}
