use std::cell::RefCell;

use futures_util::StreamExt;
use serde_json::{Map, Value, json};
use waja_ai::anthropic::Anthropic;
use waja_ai::{Body, Finished, LlmError, LlmErrorKind, Message, Protocol, Request, StreamEvent, decode};
use waja_util::Cancel;

const FIXTURE: &[u8] = include_bytes!("../fixtures/anthropic.sse");

fn body(chunks: Vec<Vec<u8>>) -> Body {
    futures_util::stream::iter(chunks.into_iter().map(Ok)).boxed_local()
}

fn msg(value: Value) -> Message {
    value.as_object().unwrap().clone()
}

fn request<'a>(
    messages: &'a [Message],
    tools: &'a [Value],
    extra: &'a Map<String, Value>,
    max_tokens: Option<u64>,
) -> Request<'a> {
    Request {
        provider: "p",
        model: "m",
        messages,
        tools,
        body: extra,
        keep: &[],
        cache: "",
        max_tokens,
    }
}

fn encode(messages: &[Value]) -> Value {
    let messages: Vec<Message> = messages.iter().cloned().map(msg).collect();
    let extra = Map::new();
    Anthropic.encode(&request(&messages, &[], &extra, Some(9))).unwrap()
}

async fn run_chunks(chunks: Vec<Vec<u8>>) -> (Result<Finished, LlmError>, Vec<StreamEvent>) {
    let extra = Map::new();
    let request = request(&[], &[], &extra, Some(9));
    let mut decoder = Anthropic.decoder(&request);
    let events = RefCell::new(Vec::new());
    let got = decode("p", body(chunks), decoder.as_mut(), &Cancel::new(), &mut |e| {
        events.borrow_mut().push(e.clone())
    })
    .await;
    (got, events.into_inner())
}

/// A body of `data:` lines for these events, with `event:` names as the API sends them.
fn stream(events: &[Value]) -> Vec<Vec<u8>> {
    let text: String = events
        .iter()
        .map(|e| format!("event: {}\ndata: {e}\n\n", e["type"].as_str().unwrap()))
        .collect();
    vec![text.into_bytes()]
}

async fn decoded(events: &[Value]) -> Finished {
    run_chunks(stream(events)).await.0.unwrap()
}

async fn failed(events: &[Value]) -> LlmError {
    run_chunks(stream(events)).await.0.unwrap_err()
}

fn start(usage: Value) -> Value {
    json!({"type": "message_start", "message": {"usage": usage}})
}

fn block(index: u64, block: Value) -> Value {
    json!({"type": "content_block_start", "index": index, "content_block": block})
}

fn delta(index: u64, delta: Value) -> Value {
    json!({"type": "content_block_delta", "index": index, "delta": delta})
}

fn text_block(text: &str) -> [Value; 2] {
    [
        block(0, json!({"type": "text", "text": ""})),
        delta(0, json!({"type": "text_delta", "text": text})),
    ]
}

fn end(usage: Value) -> Value {
    json!({"type": "message_delta", "delta": {"stop_reason": "end_turn"}, "usage": usage})
}

#[tokio::test]
async fn thinking_text_and_a_tool_call_are_decoded() {
    let (got, events) = run_chunks(vec![FIXTURE.to_vec()]).await;
    let done = got.unwrap();
    let call =
        json!({"id": "t1", "type": "function", "function": {"name": "terminal", "arguments": "{\"command\": \"ls\"}"}});
    let came = json!([
        {"type": "thinking", "thinking": "hm", "signature": "s"},
        {"type": "text", "text": "\nhello สวัสดี"},
        {"type": "tool_use", "id": "t1", "name": "terminal", "input": {"command": "ls"}},
    ]);
    assert_eq!(
        Value::Object(done.message),
        json!({
            "role": "assistant",
            "content": "hello สวัสดี",
            "tool_calls": [call],
            "_extras": {"llm.reasoning": "hm", "anthropic.content": came},
        })
    );
    assert_eq!(
        Value::Object(done.usage),
        json!({
            "prompt_tokens": 6,
            "completion_tokens": 4,
            "total_tokens": 10,
            "prompt_tokens_details": {"cached_tokens": 3},
        })
    );
    assert_eq!(
        events,
        [
            StreamEvent::ReasoningDelta("hm".into()),
            StreamEvent::TextDelta("he".into()),
            StreamEvent::TextDelta("llo ".into()),
            StreamEvent::TextDelta("สวัสดี".into()),
            StreamEvent::ToolCallDelta,
            StreamEvent::ToolCallDelta,
        ]
    );
}

#[tokio::test]
async fn a_split_anywhere_decodes_the_same() {
    let whole = run_chunks(vec![FIXTURE.to_vec()]).await.0.unwrap();
    for at in 1..FIXTURE.len() {
        let (got, _) = run_chunks(vec![FIXTURE[..at].to_vec(), FIXTURE[at..].to_vec()]).await;
        let got = got.unwrap();
        assert_eq!(got.message, whole.message, "split at {at}");
        assert_eq!(got.usage, whole.usage, "split at {at}");
    }
    let bytes: Vec<Vec<u8>> = FIXTURE.iter().map(|b| vec![*b]).collect();
    let one_by_one = run_chunks(bytes).await.0.unwrap();
    assert_eq!(one_by_one.message, whole.message);
}

#[tokio::test]
async fn a_refusal_is_an_error() {
    let e = failed(&[
        start(json!({"input_tokens": 1})),
        json!({"type": "message_delta", "delta": {"stop_reason": "refusal"}, "usage": {"output_tokens": 0}}),
    ])
    .await;
    assert_eq!(e.kind, LlmErrorKind::Rejected);
    assert_eq!(e.message, "p: the model declined to answer");
}

#[tokio::test]
async fn an_overloaded_error_can_be_tried_again() {
    for kind in ["overloaded_error", "api_error", "rate_limit_error", "timeout_error"] {
        let e = failed(&[json!({"type": "error", "error": {"type": kind, "message": "Overloaded"}})]).await;
        assert_eq!(
            (e.kind, e.message.as_str()),
            (LlmErrorKind::Unavailable, "p: Overloaded"),
            "{kind}"
        );
    }
    for kind in ["invalid_request_error", "authentication_error", "something_new"] {
        let e = failed(&[json!({"type": "error", "error": {"type": kind, "message": "No"}})]).await;
        assert_eq!(
            (e.kind, e.message.as_str()),
            (LlmErrorKind::Rejected, "p: No"),
            "{kind}"
        );
    }
}

#[tokio::test]
async fn a_null_count_keeps_the_number_a_stream_gave_and_a_later_number_replaces_it() {
    let mut events = vec![start(
        json!({"input_tokens": 5, "cache_read_input_tokens": 2, "output_tokens": 1}),
    )];
    events.extend(text_block("hi"));
    events.push(end(
        json!({"input_tokens": null, "output_tokens": 7, "cache_read_input_tokens": 4}),
    ));
    let done = decoded(&events).await;
    assert_eq!(
        Value::Object(done.usage),
        json!({
            "prompt_tokens": 9,
            "completion_tokens": 7,
            "total_tokens": 16,
            "prompt_tokens_details": {"cached_tokens": 4},
        })
    );
}

#[tokio::test]
async fn missing_counts_are_zero_and_no_usage_is_an_empty_one() {
    let mut events = vec![json!({"type": "message_start", "message": {}})];
    events.extend(text_block("hi"));
    events.push(json!({"type": "message_delta", "delta": {"stop_reason": "end_turn"}}));
    events.push(json!({"type": "message_stop"}));
    assert!(decoded(&events).await.usage.is_empty());
    let only_output = decoded(&[end(json!({"output_tokens": 3}))]).await;
    assert_eq!(
        Value::Object(only_output.usage),
        json!({"prompt_tokens": 0, "completion_tokens": 3, "total_tokens": 3, "prompt_tokens_details": {"cached_tokens": 0}})
    );
}

#[tokio::test]
async fn a_redacted_thinking_block_that_arrives_whole_is_kept_in_its_place() {
    let mut events = vec![block(0, json!({"type": "redacted_thinking", "data": "xyz"}))];
    events.push(block(1, json!({"type": "text", "text": ""})));
    events.push(delta(1, json!({"type": "text_delta", "text": "ok"})));
    let done = decoded(&events).await;
    assert_eq!(
        done.message["_extras"],
        json!({"anthropic.content": [
            {"type": "redacted_thinking", "data": "xyz"},
            {"type": "text", "text": "ok"},
        ]})
    );
    assert_eq!(done.message["content"], "ok");
}

#[tokio::test]
async fn omitted_thinking_is_kept_and_gives_no_reasoning() {
    let events = [
        block(0, json!({"type": "thinking", "thinking": "", "signature": ""})),
        delta(0, json!({"type": "thinking_delta", "thinking": ""})),
        delta(0, json!({"type": "signature_delta", "signature": "sig"})),
        block(1, json!({"type": "text", "text": ""})),
        delta(1, json!({"type": "text_delta", "text": "ok"})),
    ];
    let (got, seen) = run_chunks(stream(&events)).await;
    let done = got.unwrap();
    assert_eq!(
        done.message["_extras"],
        json!({"anthropic.content": [
            {"type": "thinking", "thinking": "", "signature": "sig"},
            {"type": "text", "text": "ok"},
        ]})
    );
    assert_eq!(seen, [StreamEvent::TextDelta("ok".into())]);
}

#[tokio::test]
async fn thinking_of_several_blocks_is_joined_by_a_blank_line() {
    let events = [
        block(0, json!({"type": "thinking", "thinking": "", "signature": ""})),
        delta(0, json!({"type": "thinking_delta", "thinking": "one"})),
        block(1, json!({"type": "thinking", "thinking": "", "signature": ""})),
        delta(1, json!({"type": "thinking_delta", "thinking": "two"})),
    ];
    let done = decoded(&events).await;
    assert_eq!(done.message["_extras"]["llm.reasoning"], "one\n\ntwo");
}

#[tokio::test]
async fn a_ping_an_unknown_event_and_a_citation_change_nothing() {
    let mut plain = vec![start(json!({"input_tokens": 1}))];
    plain.extend(text_block("hi"));
    plain.push(end(json!({"output_tokens": 2})));
    let mut noisy = plain.clone();
    noisy.insert(1, json!({"type": "ping"}));
    noisy.insert(
        2,
        json!({"type": "something_new", "delta": {"text": "no"}, "usage": {"output_tokens": 99}}),
    );
    noisy.insert(
        4,
        delta(
            0,
            json!({"type": "citations_delta", "citation": {"type": "char_location"}}),
        ),
    );
    noisy.insert(5, json!({"type": "content_block_stop", "index": 0}));
    noisy.push(json!({"type": "message_stop"}));
    let (a, b) = (decoded(&plain).await, decoded(&noisy).await);
    assert_eq!((a.message, a.usage), (b.message, b.usage));
}

#[tokio::test]
async fn a_piece_before_its_block_is_an_error_and_no_panic() {
    for piece in [
        json!({"type": "text_delta", "text": "x"}),
        json!({"type": "thinking_delta", "thinking": "x"}),
        json!({"type": "input_json_delta", "partial_json": "{"}),
        json!({"type": "signature_delta", "signature": "x"}),
    ] {
        let e = failed(&[delta(0, piece)]).await;
        assert_eq!(e.kind, LlmErrorKind::Rejected);
        assert_eq!(e.message, "p: a piece of the reply came before its block");
    }
}

#[tokio::test]
async fn two_tool_calls_keep_their_order_and_ids() {
    let events = [
        block(0, json!({"type": "tool_use", "id": "a1", "name": "one", "input": {}})),
        delta(0, json!({"type": "input_json_delta", "partial_json": "{\"x\":"})),
        block(1, json!({"type": "tool_use", "id": "b2", "name": "two", "input": {}})),
        delta(1, json!({"type": "input_json_delta", "partial_json": "{}"})),
        delta(1, json!({"type": "input_json_delta", "partial_json": ""})),
        block(2, json!({"type": "tool_use", "id": "c3", "name": "three", "input": {}})),
    ];
    let done = decoded(&events).await;
    let calls: Vec<(&str, &str, &str)> = done.message["tool_calls"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| {
            (
                c["id"].as_str().unwrap(),
                c["function"]["name"].as_str().unwrap(),
                c["function"]["arguments"].as_str().unwrap(),
            )
        })
        .collect();
    // a call cut in the middle keeps the text it had; one with none has `{}`
    assert_eq!(
        calls,
        [("a1", "one", "{\"x\":"), ("b2", "two", "{}"), ("c3", "three", "{}")]
    );
    assert_eq!(done.message["content"], "");
    assert!(done.message.get("_extras").is_none());
}

#[tokio::test]
async fn a_reply_that_starts_with_white_space_does_not() {
    let events = [
        block(0, json!({"type": "text", "text": ""})),
        delta(0, json!({"type": "text_delta", "text": " \n"})),
        delta(0, json!({"type": "text_delta", "text": "\n a"})),
        delta(0, json!({"type": "text_delta", "text": " b"})),
    ];
    let (got, seen) = run_chunks(stream(&events)).await;
    assert_eq!(got.unwrap().message["content"], "a b");
    assert_eq!(
        seen,
        [StreamEvent::TextDelta("a".into()), StreamEvent::TextDelta(" b".into())]
    );
}

#[tokio::test]
async fn a_stream_that_ends_before_message_stop_keeps_what_came() {
    let mut events = vec![start(json!({"input_tokens": 3}))];
    events.extend(text_block("half"));
    let done = decoded(&events).await;
    assert_eq!(done.message["content"], "half");
    assert_eq!(done.usage["prompt_tokens"], 3);
}

#[tokio::test]
async fn data_that_is_not_json_is_rejected() {
    let e = run_chunks(vec![b"data: <html>\n\n".to_vec()]).await.0.unwrap_err();
    assert_eq!(e.kind, LlmErrorKind::Rejected);
    assert_eq!(e.message, "p sent what is not JSON: <html>");
}

#[test]
fn the_request_is_encoded_as_the_original() {
    let messages = [
        msg(json!({"role": "system", "content": "one"})),
        msg(json!({"role": "user", "content": "hi", "_extras": {"x": 1}})),
        msg(json!({"role": "system", "content": "two"})),
    ];
    let tools = [json!({"type": "function", "function": {"name": "terminal", "parameters": {"type": "object"}}})];
    let extra = Map::new();
    let wire = Anthropic.encode(&request(&messages, &tools, &extra, Some(9))).unwrap();
    assert_eq!(
        Anthropic.path(&request(&messages, &tools, &extra, Some(9))),
        "/messages"
    );
    assert_eq!(
        wire,
        json!({
            "model": "m",
            "max_tokens": 9,
            "messages": [{"role": "user", "content": [{"type": "text", "text": "hi"}]}],
            "stream": true,
            "system": "one\n\ntwo",
            "tools": [{"name": "terminal", "description": "", "input_schema": {"type": "object"}}],
            "cache_control": {"type": "ephemeral"},
        })
    );
    let keys: Vec<&String> = wire.as_object().unwrap().keys().collect();
    assert_eq!(
        keys,
        [
            "model",
            "max_tokens",
            "messages",
            "stream",
            "system",
            "tools",
            "cache_control"
        ]
    );
    let bare = encode(&[json!({"role": "user", "content": "hi"})]);
    assert!(bare.get("system").is_none() && bare.get("tools").is_none());
}

#[test]
fn the_body_of_the_provider_replaces_keys_of_the_request() {
    let messages = [msg(json!({"role": "user", "content": "hi"}))];
    let extra = msg(
        json!({"max_tokens": 77, "cache_control": {"type": "ephemeral", "ttl": "1h"}, "metadata": {"user_id": "u"}}),
    );
    let wire = Anthropic.encode(&request(&messages, &[], &extra, Some(9))).unwrap();
    assert_eq!(wire["max_tokens"], 77);
    assert_eq!(wire["cache_control"], json!({"type": "ephemeral", "ttl": "1h"}));
    assert_eq!(wire["metadata"], json!({"user_id": "u"}));
    // a max_tokens in the body is enough
    let wire = Anthropic.encode(&request(&messages, &[], &extra, None)).unwrap();
    assert_eq!(wire["max_tokens"], 77);
}

#[test]
fn no_max_tokens_is_an_error() {
    let messages = [msg(json!({"role": "user", "content": "hi"}))];
    let extra = Map::new();
    let e = Anthropic.encode(&request(&messages, &[], &extra, None)).unwrap_err();
    assert_eq!(e.kind, LlmErrorKind::Rejected);
    // only a number in the body counts as one
    for bad in [Value::Null, json!("9"), json!(0), json!(-1), json!(1.5)] {
        let extra = msg(json!({"max_tokens": bad}));
        // a value that is no positive whole number is never sent, with or without a limit of the API
        let e = Anthropic.encode(&request(&messages, &[], &extra, None)).unwrap_err();
        assert_eq!(e.kind, LlmErrorKind::Rejected);
        let e = Anthropic.encode(&request(&messages, &[], &extra, Some(9))).unwrap_err();
        assert_eq!(e.kind, LlmErrorKind::Rejected);
    }
}

#[test]
fn tool_results_and_images_become_blocks() {
    let call =
        json!({"id": "t1", "type": "function", "function": {"name": "terminal", "arguments": "{\"command\": \"ls\"}"}});
    let picture = json!({"type": "image_url", "image_url": {"url": "data:image/png;base64,eA=="}});
    let wire = encode(&[
        json!({"role": "user", "content": "hi"}),
        json!({"role": "assistant", "content": "", "tool_calls": [call]}),
        json!({"role": "tool", "tool_call_id": "t1", "content": "done"}),
        json!({"role": "user", "content": [picture]}),
    ]);
    assert_eq!(
        wire["messages"],
        json!([
            {"role": "user", "content": [{"type": "text", "text": "hi"}]},
            {"role": "assistant", "content": [
                {"type": "tool_use", "id": "t1", "name": "terminal", "input": {"command": "ls"}},
            ]},
            {"role": "user", "content": [
                {"type": "tool_result", "tool_use_id": "t1", "content": [{"type": "text", "text": "done"}]},
                {"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": "eA=="}},
            ]},
        ])
    );
}

#[test]
fn several_tool_results_make_one_turn_with_the_results_first() {
    let calls = json!([
        {"id": "a", "type": "function", "function": {"name": "t", "arguments": "{}"}},
        {"id": "b", "type": "function", "function": {"name": "t", "arguments": "{}"}},
    ]);
    let wire = encode(&[
        json!({"role": "user", "content": "go"}),
        json!({"role": "assistant", "content": "ok", "tool_calls": calls}),
        json!({"role": "user", "content": "while you wait"}),
        json!({"role": "tool", "tool_call_id": "a", "content": "A"}),
        json!({"role": "tool", "tool_call_id": "b", "content": ""}),
        json!({"role": "user", "content": "after"}),
    ]);
    let turns = wire["messages"].as_array().unwrap();
    assert_eq!(turns.len(), 3);
    assert_eq!(
        turns[2]["content"],
        json!([
            {"type": "tool_result", "tool_use_id": "a", "content": [{"type": "text", "text": "A"}]},
            {"type": "tool_result", "tool_use_id": "b"},
            {"type": "text", "text": "while you wait"},
            {"type": "text", "text": "after"},
        ])
    );
    assert_eq!(
        turns[1]["content"],
        json!([
            {"type": "text", "text": "ok"},
            {"type": "tool_use", "id": "a", "name": "t", "input": {}},
            {"type": "tool_use", "id": "b", "name": "t", "input": {}},
        ])
    );
}

#[test]
fn kept_content_goes_back_unchanged_and_in_order() {
    let came = json!([
        {"type": "redacted_thinking", "data": "xyz"},
        {"type": "thinking", "thinking": "hm", "signature": "s"},
        {"type": "tool_use", "id": "t1", "name": "terminal", "input": {"command": "ls"}},
    ]);
    let call =
        json!({"id": "t1", "type": "function", "function": {"name": "terminal", "arguments": "{\"command\": \"ls\"}"}});
    let wire = encode(&[
        json!({"role": "user", "content": "hi"}),
        json!({"role": "assistant", "content": "ignored", "tool_calls": [call],
               "_extras": {"anthropic.content": came, "llm.reasoning": "hm"}}),
    ]);
    assert_eq!(wire["messages"][1], json!({"role": "assistant", "content": came}));
}

#[test]
fn arguments_that_are_no_object_become_an_empty_object() {
    let calls: Vec<Value> = ["[1]", "not json", "", "5"]
        .iter()
        .enumerate()
        .map(|(i, a)| json!({"id": format!("c{i}"), "type": "function", "function": {"name": "t", "arguments": a}}))
        .collect();
    let wire = encode(&[
        json!({"role": "user", "content": "hi"}),
        json!({"role": "assistant", "content": "", "tool_calls": calls}),
    ]);
    let inputs: Vec<&Value> = wire["messages"][1]["content"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| &b["input"])
        .collect();
    assert_eq!(inputs, [&json!({}), &json!({}), &json!({}), &json!({})]);
}

#[test]
fn an_https_image_is_a_url_source_and_a_data_url_a_base64_one() {
    let wire = encode(&[json!({"role": "user", "content": [
        {"type": "text", "text": "look"},
        {"type": "image_url", "image_url": {"url": "https://x.test/a.png"}},
        {"type": "image_url", "image_url": {"url": "data:image/jpeg;base64,QQ=="}},
    ]})]);
    assert_eq!(
        wire["messages"][0]["content"],
        json!([
            {"type": "text", "text": "look"},
            {"type": "image", "source": {"type": "url", "url": "https://x.test/a.png"}},
            {"type": "image", "source": {"type": "base64", "media_type": "image/jpeg", "data": "QQ=="}},
        ])
    );
}

#[test]
fn turns_without_blocks_and_system_messages_are_left_out() {
    let wire = encode(&[
        json!({"role": "system", "content": "s"}),
        json!({"role": "user", "content": "a"}),
        json!({"role": "assistant", "content": ""}),
        json!({"role": "assistant", "content": null}),
        json!({"role": "user", "content": "b"}),
    ]);
    assert_eq!(
        wire["messages"],
        json!([{"role": "user", "content": [{"type": "text", "text": "a"}, {"type": "text", "text": "b"}]}])
    );
}

#[tokio::test]
async fn a_reply_that_ends_at_the_output_limit_is_told_apart() {
    for (reason, truncated) in [
        ("max_tokens", true),
        ("model_context_window_exceeded", true),
        ("end_turn", false),
        ("tool_use", false),
    ] {
        let [begin, text] = text_block("so far");
        let end = json!({"type": "message_delta", "delta": {"stop_reason": reason}, "usage": {"output_tokens": 2}});
        let done = decoded(&[start(json!({"input_tokens": 1})), begin, text, end]).await;
        assert_eq!(done.truncated, truncated, "{reason}");
        assert_eq!(done.message["content"], "so far");
    }
}

#[tokio::test]
async fn a_call_cut_before_its_input_is_not_taken_for_one_without_arguments() {
    let call = |index: u64, id: &str| block(index, json!({"type": "tool_use", "id": id, "name": "t", "input": {}}));
    for (reason, last) in [("max_tokens", ""), ("tool_use", "{}")] {
        let end = json!({"type": "message_delta", "delta": {"stop_reason": reason}});
        let done = decoded(&[call(0, "a"), call(1, "b"), end]).await;
        let calls = &done.message["tool_calls"];
        assert_eq!(calls[0]["function"]["arguments"], "{}", "{reason}");
        assert_eq!(calls[1]["function"]["arguments"], last, "{reason}");
    }
}
