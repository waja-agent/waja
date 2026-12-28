use std::cell::RefCell;
use std::time::Duration;

use futures_util::StreamExt;
use serde_json::{Map, Value, json};
use waja_ai::{
    Body, Chat, Finished, LlmError, LlmErrorKind, Message, Protocol, Request, StreamEvent, decode, http_error, plain,
};
use waja_util::Cancel;

const FIXTURE: &[u8] = include_bytes!("../fixtures/chat_tool_call.sse");

fn body(chunks: Vec<Vec<u8>>) -> Body {
    futures_util::stream::iter(chunks.into_iter().map(Ok)).boxed_local()
}

fn msg(value: Value) -> Message {
    value.as_object().unwrap().clone()
}

fn request<'a>(messages: &'a [Message], tools: &'a [Value], extra: &'a Map<String, Value>) -> Request<'a> {
    Request {
        provider: "p",
        model: "m",
        messages,
        tools,
        body: extra,
        keep: &[],
        cache: "",
        max_tokens: None,
    }
}

async fn run(chunks: Vec<Vec<u8>>) -> (Result<Finished, LlmError>, Vec<StreamEvent>) {
    let request_body = Map::new();
    let request = request(&[], &[], &request_body);
    let mut decoder = Chat.decoder(&request);
    let events = RefCell::new(Vec::new());
    let got = decode("p", body(chunks), decoder.as_mut(), &Cancel::new(), &mut |e| {
        events.borrow_mut().push(e.clone())
    })
    .await;
    (got, events.into_inner())
}

fn lines(text: &str) -> Vec<Vec<u8>> {
    vec![text.as_bytes().to_vec()]
}

#[test]
fn the_request_is_encoded_as_the_original() {
    let messages = [
        msg(json!({"role": "user", "content": "hi", "_extras": {"x": 1}})),
        msg(json!({"role": "assistant", "content": "yo"})),
    ];
    let extra = msg(json!({"temperature": 0}));
    let wire = Chat.encode(&request(&messages, &[], &extra)).unwrap();
    assert_eq!(Chat.path(&request(&messages, &[], &extra)), "/chat/completions");
    assert_eq!(
        wire,
        json!({
            "model": "m",
            "messages": [
                {"role": "user", "content": "hi"},
                {"role": "assistant", "content": "yo"},
            ],
            "stream": true,
            "stream_options": {"include_usage": true},
            "temperature": 0,
        })
    );
    assert!(wire.get("tools").is_none());
    let keys: Vec<&String> = wire.as_object().unwrap().keys().collect();
    assert_eq!(keys[..4], ["model", "messages", "stream", "stream_options"]);

    let tools = [json!({"type": "function"})];
    let wire = Chat.encode(&request(&messages, &tools, &extra)).unwrap();
    assert_eq!(wire["tools"], json!([{"type": "function"}]));
    assert!(plain(&messages).iter().all(|m| !m.contains_key("_extras")));
}

fn check_fixture(done: &Finished, events: &[StreamEvent]) {
    assert_eq!(done.message["role"], "assistant");
    assert_eq!(done.message["content"], "สวัสดี");
    assert_eq!(done.message["_extras"]["llm.reasoning"], "why");
    assert_eq!(
        done.message["tool_calls"],
        json!([{"id": "c1", "type": "function",
                "function": {"name": "shout", "arguments": "{\"text\": \"hi\"}"}}])
    );
    let keys: Vec<&String> = done.message.keys().collect();
    assert_eq!(keys, ["role", "content", "tool_calls", "_extras"]);
    assert_eq!(done.usage["total_tokens"], 10);
    assert_eq!(done.usage["prompt_tokens_details"]["cached_tokens"], 3);
    assert_eq!(
        events,
        [
            StreamEvent::ReasoningDelta("why".into()),
            StreamEvent::TextDelta("สวัสดี".into()),
            StreamEvent::ToolCallDelta,
            StreamEvent::ToolCallDelta,
        ]
    );
}

#[tokio::test]
async fn text_reasoning_and_a_tool_call_are_decoded() {
    let (got, events) = run(vec![FIXTURE.to_vec()]).await;
    check_fixture(&got.unwrap(), &events);
}

#[tokio::test]
async fn a_split_anywhere_decodes_the_same() {
    for cut in 0..=FIXTURE.len() {
        let (a, b) = FIXTURE.split_at(cut);
        let (got, events) = run(vec![a.to_vec(), b.to_vec()]).await;
        let done = got.unwrap();
        check_fixture(&done, &events);
        assert!(!format!("{:?}", done.message).contains('\u{fffd}'), "cut {cut}");
    }
}

#[tokio::test]
async fn a_stream_cut_inside_a_tool_call_keeps_what_came() {
    let text = std::str::from_utf8(FIXTURE).unwrap();
    let cut: Vec<&str> = text.split("\n\n").take(3).collect();
    let (got, _) = run(lines(&format!("{}\n\n", cut.join("\n\n")))).await;
    let done = got.unwrap();
    assert_eq!(done.message["tool_calls"][0]["function"]["arguments"], "{\"text\"");
}

#[tokio::test]
async fn a_200_that_is_not_a_stream_is_an_error() {
    let (got, _) = run(lines("<html>busy</html>")).await;
    let e = got.unwrap_err();
    assert_eq!(e.kind, LlmErrorKind::Rejected);
    assert_eq!(e.message, "p answered without a stream: <html>busy</html>");
}

#[tokio::test]
async fn an_empty_body_is_not_that_error() {
    let (got, _) = run(vec![]).await;
    assert_eq!(got.unwrap().message["content"], "");
}

#[tokio::test]
async fn an_error_event_fails_the_request() {
    let (got, _) = run(lines("data: {\"error\":{\"message\":\"slow down\",\"code\":429}}\n\n")).await;
    let e = got.unwrap_err();
    assert_eq!(e.kind, LlmErrorKind::Unavailable);
    assert_eq!(e.message, "p: slow down");
    assert_eq!(e.status, Some(429));

    let (got, _) = run(lines("data: {\"error\":{\"message\":\"slow down\",\"code\":400}}\n\n")).await;
    assert_eq!(got.unwrap_err().kind, LlmErrorKind::Rejected);

    let (got, _) = run(lines("data: {\"error\":\"nope\"}\n\n")).await;
    let e = got.unwrap_err();
    assert_eq!((e.kind, e.message.as_str()), (LlmErrorKind::Rejected, "p: nope"));

    let (got, _) = run(lines("data: {\"error\":{\"code\":\"x\"}}\n\n")).await;
    assert_eq!(got.unwrap_err().message, "p: {\"code\":\"x\"}");
}

#[tokio::test]
async fn data_that_is_not_json_is_rejected() {
    let (got, _) = run(lines("data: hello\n\n")).await;
    let e = got.unwrap_err();
    assert_eq!(e.kind, LlmErrorKind::Rejected);
    assert_eq!(e.message, "p sent what is not JSON: hello");
}

#[tokio::test]
async fn json_that_is_not_an_object_is_ignored() {
    let (got, _) = run(lines("data: 1\n\ndata: {\"choices\":[null,{\"delta\":null}]}\n\n")).await;
    assert_eq!(got.unwrap().message["content"], "");
}

#[tokio::test]
async fn calls_without_an_index_are_appended_and_get_an_id() {
    let (got, _) = run(lines(concat!(
        "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"function\":{\"name\":\"a\",\"arguments\":\"{}\"}}]}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"function\":{\"name\":\"b\",\"arguments\":\"{}\"}}]}}]}\n\n",
    )))
    .await;
    let calls = got.unwrap().message["tool_calls"].clone();
    assert_eq!(calls.as_array().unwrap().len(), 2);
    assert_eq!(calls[0]["id"], "call_1");
    assert_eq!(calls[1]["id"], "call_2");
    assert_eq!(calls[1]["function"]["name"], "b");
}

#[tokio::test]
async fn usage_keys_merge_with_later_events_winning() {
    let (got, _) = run(lines(concat!(
        "data: {\"usage\":{\"a\":1,\"b\":1}}\n\n",
        "data: {\"usage\":{\"b\":2}}\n\n",
    )))
    .await;
    let usage = got.unwrap().usage;
    assert_eq!((usage["a"].clone(), usage["b"].clone()), (json!(1), json!(2)));
}

#[tokio::test]
async fn a_cancelled_stream_returns_what_was_said() {
    let text = std::str::from_utf8(FIXTURE).unwrap();
    let chunks: Vec<Vec<u8>> = text.split_inclusive("\n\n").map(|s| s.as_bytes().to_vec()).collect();
    let request_body = Map::new();
    let request = request(&[], &[], &request_body);
    let mut decoder = Chat.decoder(&request);
    let cancel = Cancel::new();
    let mut seen = 0;
    let e = decode("p", body(chunks), decoder.as_mut(), &cancel, &mut |_| {
        seen += 1;
        if seen == 2 {
            cancel.cancel();
        }
    })
    .await
    .unwrap_err();
    assert_eq!(e.kind, LlmErrorKind::Interrupted);
    assert_eq!(e.partial.unwrap()["content"], "สวัสดี");
}

#[tokio::test]
async fn a_body_error_keeps_what_came() {
    let first = b"data: {\"choices\":[{\"delta\":{\"content\":\"hi\"}}]}\n\n".to_vec();
    let stream: Body = futures_util::stream::iter(vec![
        Ok(first),
        Err(LlmError::new(LlmErrorKind::Unavailable, "p dropped")),
    ])
    .boxed_local();
    let request_body = Map::new();
    let request = request(&[], &[], &request_body);
    let mut decoder = Chat.decoder(&request);
    let e = decode("p", stream, decoder.as_mut(), &Cancel::new(), &mut |_| {})
        .await
        .unwrap_err();
    assert_eq!(e.kind, LlmErrorKind::Unavailable);
    assert_eq!(e.message, "p dropped");
    assert_eq!(e.partial.unwrap()["content"], "hi");
}

#[test]
fn an_http_error_names_the_provider_and_status() {
    let headers = [("Retry-After".to_string(), "7".to_string())];
    let e = http_error("p", 429, &headers, b" slow ");
    assert_eq!(e.kind, LlmErrorKind::Unavailable);
    assert_eq!(e.message, "p answered 429: slow");
    assert_eq!(e.status, Some(429));
    assert_eq!(e.retry_after, Some(Duration::from_secs(7)));

    let headers = [("retry-after".to_string(), "Wed, 21 Oct".to_string())];
    let e = http_error("p", 400, &headers, b"bad");
    assert_eq!(e.kind, LlmErrorKind::Rejected);
    assert_eq!(e.retry_after, None);
}

#[test]
fn only_some_statuses_are_passing() {
    assert!(waja_ai::passing(408) && waja_ai::passing(429) && waja_ai::passing(500));
    assert!(!waja_ai::passing(400) && !waja_ai::passing(404));
}

#[test]
fn an_http_error_body_is_cut_at_500_bytes() {
    let long = vec![b'x'; 900];
    let e = http_error("p", 500, &[], &long);
    assert_eq!(e.message.len(), "p answered 500: ".len() + 500);
}

#[tokio::test]
async fn a_stream_of_only_done_is_an_empty_reply() {
    let (got, events) = run(lines("data: [DONE]\n\n")).await;
    let done = got.unwrap();
    assert_eq!(done.message["role"], "assistant");
    assert_eq!(done.message["content"], "");
    assert!(events.is_empty());
    assert!(done.usage.is_empty());
}

#[tokio::test]
async fn comments_alone_are_not_a_stream() {
    let (got, _) = run(lines(": ping\n\n")).await;
    let e = got.unwrap_err();
    assert_eq!(e.kind, LlmErrorKind::Rejected);
    assert_eq!(e.message, "p answered without a stream: : ping");
}

fn keeping<'a>(
    provider: &'a str,
    messages: &'a [Message],
    body: &'a Map<String, Value>,
    keep: &'a [String],
    cache: &'a str,
) -> Request<'a> {
    Request {
        provider,
        model: "m",
        messages,
        tools: &[],
        body,
        keep,
        cache,
        max_tokens: None,
    }
}

/// Decodes `deltas` as stream events, keeping `thinking_blocks`.
fn decode_keeping(deltas: &[Value]) -> Message {
    let (body, keep) = (Map::new(), vec!["thinking_blocks".to_string()]);
    let request = keeping("a", &[], &body, &keep, "");
    let mut decoder = Chat.decoder(&request);
    for delta in deltas {
        let event = json!({"choices": [{"delta": delta}]});
        decoder.push(&event.to_string()).unwrap();
    }
    decoder.finish().unwrap().message
}

#[test]
fn kept_fields_go_back_to_the_provider_that_sent_them() {
    let reply = decode_keeping(&[
        json!({"content": "hi", "thinking_blocks": [{"type": "thinking", "thinking": "x", "signature": "S"}]}),
        json!({"unrelated": 1}),
    ]);
    let kept = json!({"provider": "a", "fields": {"thinking_blocks": [{"type": "thinking", "thinking": "x", "signature": "S"}]}});
    assert_eq!(reply["_extras"], json!({"llm.keep": kept}));
    let keep = vec!["thinking_blocks".to_string()];
    let (history, body) = ([msg(json!({"role": "user", "content": "q"})), reply], Map::new());
    let sent = Chat.encode(&keeping("a", &history, &body, &keep, "")).unwrap();
    assert_eq!(
        sent["messages"][1],
        json!({"role": "assistant", "content": "hi", "thinking_blocks": [{"type": "thinking", "thinking": "x", "signature": "S"}]})
    );
    let sent = Chat.encode(&keeping("b", &history, &body, &keep, "")).unwrap();
    assert_eq!(sent["messages"][1], json!({"role": "assistant", "content": "hi"}));
    // a field the provider no longer keeps is not sent either
    let sent = Chat.encode(&keeping("a", &history, &body, &[], "")).unwrap();
    assert_eq!(sent["messages"][1], json!({"role": "assistant", "content": "hi"}));
}

#[test]
fn nothing_arrives_nothing_is_kept_and_reasoning_stays_before_the_kept_fields() {
    let reply = decode_keeping(&[json!({"content": "hi"})]);
    assert!(reply.get("_extras").is_none());
    let reply = decode_keeping(&[
        json!({"reasoning_content": "why", "thinking_blocks": [{"type": "redacted_thinking", "data": "d"}]}),
    ]);
    let keys: Vec<&String> = reply["_extras"].as_object().unwrap().keys().collect();
    assert_eq!(keys, ["llm.reasoning", "llm.keep"]);
    assert_eq!(reply.keys().next_back().map(String::as_str), Some("_extras"));
}

#[test]
fn thinking_blocks_in_pieces_become_one_block() {
    let reply = decode_keeping(&[
        json!({"thinking_blocks": [{"type": "thinking", "thinking": "ab"}]}),
        json!({"thinking_blocks": [{"type": "thinking", "thinking": "cd"}]}),
        json!({"thinking_blocks": [{"type": "thinking", "thinking": "", "signature": "S"}]}),
    ]);
    assert_eq!(
        reply["_extras"]["llm.keep"]["fields"]["thinking_blocks"],
        json!([{"type": "thinking", "thinking": "abcd", "signature": "S"}])
    );
    // another kind stays whole and splits two runs of thinking; the last signature that is not empty wins
    let reply = decode_keeping(&[
        json!({"thinking_blocks": [{"type": "thinking", "thinking": "a", "signature": "1"}]}),
        json!({"thinking_blocks": [{"type": "thinking", "thinking": "b", "signature": "2"}, {"type": "redacted_thinking", "data": "d"}]}),
        json!({"thinking_blocks": [{"type": "thinking", "thinking": "c"}]}),
    ]);
    assert_eq!(
        reply["_extras"]["llm.keep"]["fields"]["thinking_blocks"],
        json!([
            {"type": "thinking", "thinking": "ab", "signature": "2"},
            {"type": "redacted_thinking", "data": "d"},
            {"type": "thinking", "thinking": "c"},
        ])
    );
}

#[test]
fn kept_strings_join_and_other_values_take_the_last() {
    let (body, keep) = (Map::new(), vec!["s".to_string(), "n".to_string()]);
    let request = keeping("a", &[], &body, &keep, "");
    let mut decoder = Chat.decoder(&request);
    for delta in [json!({"s": "ab", "n": 1}), json!({"s": "cd", "n": 2})] {
        decoder
            .push(&json!({"choices": [{"delta": delta}]}).to_string())
            .unwrap();
    }
    let message = decoder.finish().unwrap().message;
    assert_eq!(message["_extras"]["llm.keep"]["fields"], json!({"s": "abcd", "n": 2}));
}

#[test]
fn cache_marks_the_system_prompt_and_the_last_message() {
    let mark = json!({"type": "ephemeral"});
    let messages = [
        msg(json!({"role": "system", "content": "rules"})),
        msg(json!({"role": "user", "content": "one"})),
        msg(json!({"role": "assistant", "content": "two"})),
        msg(json!({"role": "user", "content": "three"})),
    ];
    let body = Map::new();
    let wire = Chat
        .encode(&keeping("a", &messages, &body, &[], "cache_control"))
        .unwrap();
    assert_eq!(
        wire["messages"],
        json!([
            {"role": "system", "content": [{"type": "text", "text": "rules", "cache_control": mark}]},
            {"role": "user", "content": "one"},
            {"role": "assistant", "content": "two"},
            {"role": "user", "content": [{"type": "text", "text": "three", "cache_control": mark}]},
        ])
    );
    // the conversation itself is not changed, and no setting means no marker
    assert_eq!(messages[3]["content"], "three");
    let wire = Chat.encode(&keeping("a", &messages, &body, &[], "")).unwrap();
    assert!(!wire.to_string().contains("cache_control"));
}

/// A gateway caches the text that it has read. A result that went out as a block with the marker and
/// comes back as plain text is another text there, and nothing behind it is found again.
#[test]
fn a_tool_result_keeps_its_form_when_the_cache_marker_moves_on() {
    let mark = json!({"type": "ephemeral"});
    let body = Map::new();
    let call = |id: &str| {
        msg(json!({"role": "assistant", "content": "", "tool_calls": [
            {"id": id, "type": "function", "function": {"name": "ls", "arguments": "{}"}},
        ]}))
    };
    let result = |id: &str, text: &str| msg(json!({"role": "tool", "tool_call_id": id, "content": text}));
    let mut messages = vec![
        msg(json!({"role": "system", "content": "rules"})),
        msg(json!({"role": "user", "content": "look"})),
        call("a"),
        result("a", "one"),
    ];
    let sent = |messages: &[Message]| {
        let wire = Chat
            .encode(&keeping("a", messages, &body, &[], "cache_control"))
            .unwrap();
        wire["messages"].as_array().unwrap().clone()
    };
    let mut first = sent(&messages);
    assert_eq!(
        first[3],
        json!({"role": "tool", "tool_call_id": "a", "content": "one", "cache_control": mark})
    );
    messages.extend([call("b"), result("b", "two")]);
    let second = sent(&messages);
    first[3].as_object_mut().unwrap().remove("cache_control");
    assert_eq!(first, second[..4], "all but the marker is as it was");
    assert_eq!(second[5]["cache_control"], mark);
    // an empty result takes no marker, and a picture carries it as before
    let empty = [result("a", "")];
    assert!(sent(&empty)[0].get("cache_control").is_none());
    let picture = [msg(
        json!({"role": "tool", "tool_call_id": "a", "content": [{"type": "text", "text": "x"}]}),
    )];
    assert_eq!(sent(&picture)[0]["content"][0]["cache_control"], mark);
}

#[test]
fn cache_marks_a_message_once_and_leaves_an_array_and_empty_content_alone() {
    let mark = json!({"type": "ephemeral"});
    let body = Map::new();
    let only = [msg(json!({"role": "system", "content": "rules"}))];
    let wire = Chat.encode(&keeping("a", &only, &body, &[], "cache_control")).unwrap();
    assert_eq!(
        wire["messages"][0]["content"],
        json!([{"type": "text", "text": "rules", "cache_control": mark}])
    );

    let parts = [
        msg(json!({"role": "system", "content": "rules"})),
        msg(
            json!({"role": "user", "content": [{"type": "text", "text": "a"}, {"type": "image_url", "image_url": {"url": "u"}}]}),
        ),
    ];
    let wire = Chat.encode(&keeping("a", &parts, &body, &[], "cache_control")).unwrap();
    assert_eq!(
        wire["messages"][1]["content"],
        json!([{"type": "text", "text": "a"}, {"type": "image_url", "image_url": {"url": "u"}, "cache_control": mark}])
    );

    let empty = [
        msg(json!({"role": "user", "content": "q"})),
        msg(json!({"role": "assistant", "content": "", "tool_calls": []})),
    ];
    let wire = Chat.encode(&keeping("a", &empty, &body, &[], "cache_control")).unwrap();
    assert_eq!(wire["messages"][1]["content"], "");
    let none = [msg(json!({"role": "assistant", "tool_calls": []}))];
    let wire = Chat.encode(&keeping("a", &none, &body, &[], "cache_control")).unwrap();
    assert!(wire["messages"][0].get("content").is_none());
}

#[tokio::test]
async fn a_reply_that_ends_at_the_output_limit_is_told_apart() {
    for (reason, truncated) in [("length", true), ("stop", false), ("tool_calls", false)] {
        let events = [
            json!({"choices": [{"index": 0, "delta": {"content": "so far"}, "finish_reason": null}]}),
            json!({"choices": [{"index": 0, "finish_reason": reason}]}), // some leave the delta out
            json!({"choices": [], "usage": {"total_tokens": 3}}),
        ];
        let text: String = events.iter().map(|e| format!("data: {e}\n\n")).collect();
        let done = run(lines(&text)).await.0.unwrap();
        assert_eq!(done.truncated, truncated, "{reason}");
        assert_eq!(done.message["content"], "so far");
    }
}
