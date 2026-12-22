use std::cell::RefCell;

use futures_util::StreamExt;
use serde_json::{Map, Value, json};
use waja_ai::gemini::{Gemini, KEPT};
use waja_ai::{Body, Finished, LlmError, LlmErrorKind, Message, Protocol, Request, StreamEvent, decode};
use waja_util::Cancel;

const FIXTURE: &[u8] = include_bytes!("../fixtures/gemini.sse");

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

fn try_encode(messages: &[Value]) -> Result<Value, LlmError> {
    let messages: Vec<Message> = messages.iter().cloned().map(msg).collect();
    let extra = Map::new();
    Gemini.encode(&request(&messages, &[], &extra))
}

fn encode(messages: &[Value]) -> Value {
    try_encode(messages).unwrap()
}

async fn run_chunks(chunks: Vec<Vec<u8>>) -> (Result<Finished, LlmError>, Vec<StreamEvent>) {
    let extra = Map::new();
    let request = request(&[], &[], &extra);
    let mut decoder = Gemini.decoder(&request);
    let events = RefCell::new(Vec::new());
    let got = decode("p", body(chunks), decoder.as_mut(), &Cancel::new(), &mut |e| {
        events.borrow_mut().push(e.clone())
    })
    .await;
    (got, events.into_inner())
}

fn stream(events: &[Value]) -> Vec<Vec<u8>> {
    let text: String = events.iter().map(|e| format!("data: {e}\n\n")).collect();
    vec![text.into_bytes()]
}

async fn decoded(events: &[Value]) -> Finished {
    run_chunks(stream(events)).await.0.unwrap()
}

async fn failed(events: &[Value]) -> LlmError {
    run_chunks(stream(events)).await.0.unwrap_err()
}

/// An event with one candidate that holds these parts.
fn parts(parts: Value) -> Value {
    json!({"candidates": [{"content": {"role": "model", "parts": parts}}]})
}

fn usage(prompt: Option<u64>, total: Option<u64>, cached: Option<u64>) -> Value {
    let mut counted = Map::new();
    for (name, value) in [
        ("promptTokenCount", prompt),
        ("totalTokenCount", total),
        ("cachedContentTokenCount", cached),
    ] {
        if let Some(value) = value {
            counted.insert(name.into(), json!(value));
        }
    }
    json!({"usageMetadata": counted})
}

// ---- the decoder

#[tokio::test]
async fn text_and_a_signed_call_are_decoded_from_the_fixture() {
    let (got, events) = run_chunks(vec![FIXTURE.to_vec()]).await;
    let done = got.unwrap();
    let call = json!({"id": "call_1", "type": "function", "function": {"name": "terminal", "arguments": "{\"command\": \"ls\"}"}});
    let came = json!([
        {"text": "\nhello สวัสดี"},
        {"functionCall": {"name": "terminal", "args": {"command": "ls"}}, "thoughtSignature": "s"},
    ]);
    assert_eq!(
        Value::Object(done.message),
        json!({"role": "assistant", "content": "hello สวัสดี", "tool_calls": [call], "_extras": {"gemini.parts": came}})
    );
    assert_eq!(
        Value::Object(done.usage),
        json!({"prompt_tokens": 5, "completion_tokens": 4, "total_tokens": 9, "prompt_tokens_details": {"cached_tokens": 3}})
    );
    assert_eq!(
        events,
        [
            StreamEvent::TextDelta("he".into()),
            StreamEvent::TextDelta("llo สวัสดี".into()),
            StreamEvent::ToolCallDelta,
        ]
    );
    assert_eq!(KEPT, "gemini.parts");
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
async fn text_that_goes_on_over_several_events_is_one_reply_without_leading_white_space() {
    let (got, events) = run_chunks(stream(&[
        parts(json!([{"text": " \n"}])),
        parts(json!([{"text": "\n  one"}])),
        parts(json!([{"text": " two\n"}])),
        parts(json!([{"text": "three"}])),
    ]))
    .await;
    let done = got.unwrap();
    assert_eq!(done.message["content"], "one two\nthree");
    assert_eq!(
        events,
        [
            StreamEvent::TextDelta("one".into()),
            StreamEvent::TextDelta(" two\n".into()),
            StreamEvent::TextDelta("three".into()),
        ]
    );
    assert_eq!(done.message.get("_extras"), None); // nothing was signed, nothing is kept
    assert_eq!(done.message.get("tool_calls"), None);
}

#[tokio::test]
async fn thought_text_is_reasoning_and_is_not_kept() {
    let (got, events) = run_chunks(stream(&[
        parts(json!([{"text": "hm", "thought": true}])),
        parts(json!([{"text": " more", "thought": true}, {"text": "answer"}])),
        parts(json!([{"text": "!", "thoughtSignature": "z"}])),
    ]))
    .await;
    let done = got.unwrap();
    assert_eq!(
        Value::Object(done.message),
        json!({
            "role": "assistant",
            "content": "answer!",
            "_extras": {
                "llm.reasoning": "hm more",
                "gemini.parts": [{"text": "answer"}, {"text": "!", "thoughtSignature": "z"}],
            },
        })
    );
    assert_eq!(
        events,
        [
            StreamEvent::ReasoningDelta("hm".into()),
            StreamEvent::ReasoningDelta(" more".into()),
            StreamEvent::TextDelta("answer".into()),
            StreamEvent::TextDelta("!".into()),
        ]
    );
}

#[tokio::test]
async fn thoughts_alone_are_reasoning_and_nothing_is_kept() {
    let done = decoded(&[parts(
        json!([{"text": "  hm ", "thought": true, "thoughtSignature": "t"}]),
    )])
    .await;
    assert_eq!(
        Value::Object(done.message),
        json!({"role": "assistant", "content": "", "_extras": {"llm.reasoning": "hm"}})
    );
}

#[tokio::test]
async fn a_signed_call_is_kept_as_it_came_and_a_second_call_gets_call_2() {
    let (got, events) = run_chunks(stream(&[
        parts(json!([{"functionCall": {"name": "a", "args": {"x": 1}}, "thoughtSignature": "s"}])),
        parts(json!([{"functionCall": {"name": "b"}}])),
    ]))
    .await;
    let done = got.unwrap();
    let calls = json!([
        {"id": "call_1", "type": "function", "function": {"name": "a", "arguments": "{\"x\": 1}"}},
        {"id": "call_2", "type": "function", "function": {"name": "b", "arguments": "{}"}},
    ]);
    assert_eq!(done.message["tool_calls"], calls);
    assert_eq!(
        done.message["_extras"],
        json!({"gemini.parts": [
            {"functionCall": {"name": "a", "args": {"x": 1}}, "thoughtSignature": "s"},
            {"functionCall": {"name": "b"}},
        ]})
    );
    assert_eq!(events, [StreamEvent::ToolCallDelta, StreamEvent::ToolCallDelta]);
}

#[tokio::test]
async fn arguments_are_written_as_json_text_with_spaces_after_colons_and_commas() {
    let done = decoded(&[parts(json!([{"functionCall": {
        "name": "a",
        "args": {"s": "q\"\n", "n": [1, 2.5, null, true], "o": {"k": {}}, "e": []},
    }}]))])
    .await;
    let text = done.message["tool_calls"][0]["function"]["arguments"].as_str().unwrap();
    assert_eq!(
        text,
        r#"{"s": "q\"\n", "n": [1, 2.5, null, true], "o": {"k": {}}, "e": []}"#
    );
}

#[tokio::test]
async fn a_call_with_its_own_id_keeps_it() {
    let done = decoded(&[
        parts(json!([{"functionCall": {"name": "a", "id": "g7", "args": {}}}])),
        parts(json!([{"functionCall": {"name": "b", "args": {"y": 2}}}])),
    ])
    .await;
    let ids: Vec<&Value> = done.message["tool_calls"]
        .as_array()
        .unwrap()
        .iter()
        .map(|call| &call["id"])
        .collect();
    assert_eq!(ids, ["g7", "call_2"]);
    assert_eq!(done.message["tool_calls"][0]["function"]["arguments"], "{}");
    // a call with an id of its own is kept as it came, with that id, though nothing is signed
    assert_eq!(
        done.message["_extras"],
        json!({"gemini.parts": [
            {"functionCall": {"name": "a", "id": "g7", "args": {}}},
            {"functionCall": {"name": "b", "args": {"y": 2}}},
        ]})
    );
}

#[tokio::test]
async fn a_reply_with_neither_a_signature_nor_an_id_of_its_own_is_not_kept() {
    let done = decoded(&[parts(
        json!([{"text": "x"}, {"functionCall": {"name": "a", "args": {"y": 2}}}]),
    )])
    .await;
    assert_eq!(done.message.get("_extras"), None);
}

#[test]
fn a_call_with_an_id_and_no_signature_goes_back_with_its_id_and_is_answered_with_it() {
    let kept = json!([{"functionCall": {"name": "terminal", "id": "g7", "args": {"command": "ls"}}}]);
    let wire = encode(&[
        json!({"role": "user", "content": "go"}),
        json!({"role": "assistant", "content": "", "_extras": {"gemini.parts": kept},
               "tool_calls": [{"id": "g7", "type": "function", "function": {"name": "terminal", "arguments": "{\"command\": \"ls\"}"}}]}),
        json!({"role": "tool", "tool_call_id": "g7", "content": "done"}),
    ]);
    assert_eq!(wire["contents"][1], json!({"role": "model", "parts": kept}));
    assert_eq!(
        wire["contents"][2]["parts"],
        json!([{"functionResponse": {"name": "terminal", "id": "g7", "response": {"output": "done"}}}])
    );
}

#[test]
fn a_call_the_turn_does_not_hold_is_not_matched_to_an_earlier_one_of_the_same_id() {
    let call =
        |id: &str, name: &str| json!({"id": id, "type": "function", "function": {"name": name, "arguments": "{}"}});
    let round = |first: &str, second: &str| {
        vec![
            json!({"role": "assistant", "content": "", "tool_calls": [call("call_1", first), call("call_2", second)]}),
            json!({"role": "tool", "tool_call_id": "call_1", "content": "1"}),
            json!({"role": "tool", "tool_call_id": "call_2", "content": "2"}),
        ]
    };
    // two full rounds with repeated ids: each result has the name of the call of its own turn
    let mut both = round("a", "b");
    both.extend(round("c", "d"));
    let wire = encode(&both);
    let names: Vec<&Value> = wire["contents"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|turn| turn["role"] == "user")
        .flat_map(|turn| turn["parts"].as_array().unwrap())
        .map(|part| &part["functionResponse"]["name"])
        .collect();
    assert_eq!(names, ["a", "b", "c", "d"]);
    // the second round's kept parts hold one call only: its call_2 has no call before it
    let mut stale = round("a", "b");
    stale.push(json!({"role": "assistant", "content": "", "tool_calls": [call("call_1", "c"), call("call_2", "d")],
                      "_extras": {"gemini.parts": [{"functionCall": {"name": "c", "args": {}}, "thoughtSignature": "s"}]}}));
    stale.push(json!({"role": "tool", "tool_call_id": "call_1", "content": "1"}));
    let ok = encode(&stale);
    assert_eq!(ok["contents"].as_array().unwrap().len(), 4);
    assert_eq!(ok["contents"][3]["parts"][0]["functionResponse"]["name"], "c");
    stale.push(json!({"role": "tool", "tool_call_id": "call_2", "content": "2"}));
    let e = try_encode(&stale).unwrap_err();
    assert_eq!(
        (e.kind, e.message.as_str()),
        (LlmErrorKind::Rejected, "p: a tool result has no call before it")
    );
}

#[tokio::test]
async fn an_empty_usage_metadata_counts_as_none() {
    let done = decoded(&[parts(json!([{"text": "x"}])), json!({"usageMetadata": {}})]).await;
    assert!(done.usage.is_empty());
    let done = decoded(&[usage(Some(5), Some(9), None), json!({"usageMetadata": {}})]).await;
    assert_eq!(done.usage["total_tokens"], 9);
    assert_eq!(done.usage["prompt_tokens"], 5);
}

#[tokio::test]
async fn parts_of_every_candidate_are_read_in_order() {
    let event = json!({"candidates": [
        {"content": {"parts": [{"text": "a"}]}},
        {"content": {"parts": [{"text": "b"}]}},
    ]});
    assert_eq!(decoded(&[event]).await.message["content"], "ab");
}

#[tokio::test]
async fn usage_with_thoughts_is_the_difference_of_total_and_prompt() {
    let done = decoded(&[
        parts(json!([{"text": "x"}])),
        usage(Some(5), Some(20), Some(2)),
        usage(Some(6), Some(30), None),
    ])
    .await;
    assert_eq!(
        Value::Object(done.usage),
        json!({"prompt_tokens": 6, "completion_tokens": 24, "total_tokens": 30, "prompt_tokens_details": {"cached_tokens": 0}})
    );
}

#[tokio::test]
async fn a_missing_count_is_zero_and_no_usage_gives_none() {
    let done = decoded(&[parts(json!([{"text": "x"}])), usage(None, Some(7), None)]).await;
    assert_eq!(
        Value::Object(done.usage),
        json!({"prompt_tokens": 0, "completion_tokens": 7, "total_tokens": 7, "prompt_tokens_details": {"cached_tokens": 0}})
    );
    let done = decoded(&[parts(json!([{"text": "x"}]))]).await;
    assert!(done.usage.is_empty());
}

#[tokio::test]
async fn a_total_below_the_prompt_count_gives_no_negative_completion() {
    let done = decoded(&[usage(Some(9), Some(4), Some(1))]).await;
    assert_eq!(
        Value::Object(done.usage),
        json!({"prompt_tokens": 9, "completion_tokens": 0, "total_tokens": 4, "prompt_tokens_details": {"cached_tokens": 1}})
    );
}

#[tokio::test]
async fn an_error_event_passes_or_not_by_its_code() {
    for (code, kind) in [
        (json!(503), LlmErrorKind::Unavailable),
        (json!(429), LlmErrorKind::Unavailable),
        (json!(408), LlmErrorKind::Unavailable),
        (json!(400), LlmErrorKind::Rejected),
        (json!(403), LlmErrorKind::Rejected),
        (json!("UNAVAILABLE"), LlmErrorKind::Rejected),
        (json!("503"), LlmErrorKind::Rejected),
        (json!(null), LlmErrorKind::Rejected),
        (json!(-1), LlmErrorKind::Rejected),
        (json!(99999999999u64), LlmErrorKind::Rejected),
    ] {
        let e = failed(&[json!({"error": {"code": code, "message": "No way", "status": "X"}})]).await;
        assert_eq!((e.kind, e.message.as_str()), (kind, "p: No way"), "{code}");
    }
}

#[tokio::test]
async fn an_error_without_a_message_is_shown_as_json() {
    let e = failed(&[json!({"error": {"code": 503, "status": "UNAVAILABLE"}})]).await;
    assert_eq!(e.kind, LlmErrorKind::Unavailable);
    assert_eq!(e.message, r#"p: {"code":503,"status":"UNAVAILABLE"}"#);
    let e = failed(&[json!({"error": {"code": 400, "message": ""}})]).await;
    assert_eq!(
        (e.kind, e.message.as_str()),
        (LlmErrorKind::Rejected, r#"p: {"code":400,"message":""}"#)
    );
    let e = failed(&[json!({"error": "plain"})]).await;
    assert_eq!((e.kind, e.message.as_str()), (LlmErrorKind::Rejected, "p: plain"));
}

#[tokio::test]
async fn a_blocked_prompt_is_an_error() {
    let e = failed(&[json!({"promptFeedback": {"blockReason": "SAFETY"}})]).await;
    assert_eq!(e.kind, LlmErrorKind::Rejected);
    assert_eq!(e.message, "p turned the request down: SAFETY");
}

#[tokio::test]
async fn a_stop_for_safety_without_any_part_is_an_error() {
    for reason in ["SAFETY", "RECITATION", "OTHER", "MALFORMED_FUNCTION_CALL"] {
        let e = failed(&[json!({"candidates": [{"finishReason": reason}]})]).await;
        assert_eq!(e.kind, LlmErrorKind::Rejected);
        assert_eq!(e.message, format!("p stopped without a reply: {reason}"));
    }
    // a thought is no reply
    let e = failed(&[
        parts(json!([{"text": "hm", "thought": true}])),
        json!({"candidates": [{"finishReason": "SAFETY"}]}),
    ])
    .await;
    assert_eq!(e.message, "p stopped without a reply: SAFETY");
}

#[tokio::test]
async fn a_stop_with_a_reply_or_a_normal_stop_gives_the_reply() {
    let done = decoded(&[
        parts(json!([{"text": "cut"}])),
        json!({"candidates": [{"finishReason": "MAX_TOKENS"}]}),
    ])
    .await;
    assert_eq!(done.message["content"], "cut");
    let done = decoded(&[
        parts(json!([{"text": "part"}])),
        json!({"candidates": [{"finishReason": "SAFETY"}]}),
    ])
    .await;
    assert_eq!(done.message["content"], "part");
    let done = decoded(&[
        parts(json!([{"functionCall": {"name": "a"}}])),
        json!({"candidates": [{"finishReason": "SAFETY"}]}),
    ])
    .await;
    assert_eq!(done.message["tool_calls"].as_array().unwrap().len(), 1);
    // an empty reply that ended normally is a reply
    for reason in ["STOP", "MAX_TOKENS"] {
        let done = decoded(&[json!({"candidates": [{"finishReason": reason}]})]).await;
        assert_eq!(Value::Object(done.message), json!({"role": "assistant", "content": ""}));
    }
}

#[tokio::test]
async fn an_event_without_candidates_changes_nothing() {
    let (got, events) = run_chunks(stream(&[
        json!({"modelVersion": "x"}),
        parts(json!([{"text": "hi"}])),
        json!({"candidates": []}),
        json!({"candidates": null}),
        json!({"responseId": "r"}),
    ]))
    .await;
    let done = got.unwrap();
    assert_eq!(
        Value::Object(done.message),
        json!({"role": "assistant", "content": "hi"})
    );
    assert_eq!(events, [StreamEvent::TextDelta("hi".into())]);
    assert!(done.usage.is_empty());
}

#[tokio::test]
async fn a_stream_that_ends_early_keeps_what_came() {
    let done = decoded(&[
        parts(json!([{"text": "half"}])),
        parts(json!([{"functionCall": {"name": "a", "args": {"q": 1}}}])),
    ])
    .await;
    assert_eq!(done.message["content"], "half");
    assert_eq!(done.message["tool_calls"][0]["function"]["arguments"], "{\"q\": 1}");
}

#[tokio::test]
async fn odd_events_are_passed_over_and_data_that_is_no_json_is_an_error() {
    let done = decoded(&[
        json!([1, 2]),
        json!("text"),
        json!({"candidates": "x"}),
        json!({"candidates": [1, null, {"content": 5}, {"content": {"parts": "x"}}, {"content": {"parts": [3, null, {"text": 4}, {"functionCall": 5}]}}]}),
        json!({"usageMetadata": "x"}),
        json!({"promptFeedback": "x"}),
        json!({"error": null}),
        json!({"error": {}}),
    ])
    .await;
    assert_eq!(Value::Object(done.message), json!({"role": "assistant", "content": ""}));
    let (got, _) = run_chunks(vec![b"data: not json\n\n".to_vec()]).await;
    let e = got.unwrap_err();
    assert_eq!(e.kind, LlmErrorKind::Rejected);
    assert!(e.message.starts_with("p sent what is not JSON"), "{}", e.message);
}

// ---- the encoder

#[test]
fn the_request_and_its_path() {
    let messages: Vec<Message> = [
        json!({"role": "system", "content": "be brief"}),
        json!({"role": "system", "content": "be kind"}),
        json!({"role": "user", "content": "hi"}),
    ]
    .into_iter()
    .map(msg)
    .collect();
    let tools = vec![
        json!({"type": "function", "function": {"name": "terminal", "parameters": {"type": "object"}}}),
        json!({"type": "function", "function": {"name": "read", "description": "Reads", "parameters": {"type": "object", "properties": {}}}}),
        json!({"type": "function", "function": {"name": "bare"}}),
    ];
    let extra = Map::new();
    let request = request(&messages, &tools, &extra);
    assert_eq!(Gemini.path(&request), "/models/m:streamGenerateContent?alt=sse");
    let wire = Gemini.encode(&request).unwrap();
    assert_eq!(
        wire,
        json!({
            "contents": [{"role": "user", "parts": [{"text": "hi"}]}],
            "systemInstruction": {"parts": [{"text": "be brief\n\nbe kind"}]},
            "tools": [{"functionDeclarations": [
                {"name": "terminal", "description": "", "parametersJsonSchema": {"type": "object"}},
                {"name": "read", "description": "Reads", "parametersJsonSchema": {"type": "object", "properties": {}}},
                {"name": "bare", "description": "", "parametersJsonSchema": {"type": "object"}},
            ]}],
        })
    );
    let keys: Vec<&String> = wire.as_object().unwrap().keys().collect();
    assert_eq!(keys, ["contents", "systemInstruction", "tools"]);
}

#[test]
fn no_system_message_and_no_tools_leave_their_keys_out() {
    let wire = encode(&[json!({"role": "user", "content": "hi"})]);
    assert_eq!(wire, json!({"contents": [{"role": "user", "parts": [{"text": "hi"}]}]}));
    // a system message without text gives none
    let wire = encode(&[
        json!({"role": "system", "content": ""}),
        json!({"role": "user", "content": "hi"}),
    ]);
    assert!(wire.get("systemInstruction").is_none());
}

#[test]
fn a_key_of_the_body_replaces_a_key_of_the_request() {
    let messages = vec![msg(json!({"role": "user", "content": "hi"}))];
    let mut extra = Map::new();
    extra.insert("contents".into(), json!("mine"));
    extra.insert("generationConfig".into(), json!({"temperature": 0.5}));
    let wire = Gemini.encode(&request(&messages, &[], &extra)).unwrap();
    assert_eq!(
        wire,
        json!({"contents": "mine", "generationConfig": {"temperature": 0.5}})
    );
}

#[test]
fn the_tool_result_carries_the_name_and_the_id_of_its_call_and_no_args() {
    let wire = encode(&[
        json!({"role": "user", "content": "go"}),
        json!({"role": "assistant", "content": "", "tool_calls": [
            {"id": "call_1", "type": "function", "function": {"name": "terminal", "arguments": "{\"command\": \"ls\"}"}},
        ]}),
        json!({"role": "tool", "tool_call_id": "call_1", "content": "done"}),
    ]);
    assert_eq!(
        wire["contents"],
        json!([
            {"role": "user", "parts": [{"text": "go"}]},
            {"role": "model", "parts": [{"functionCall": {"name": "terminal", "args": {"command": "ls"}}}]},
            {"role": "user", "parts": [{"functionResponse": {"name": "terminal", "response": {"output": "done"}}}]},
        ])
    );
    // a call that had its own id: it comes through the kept part
    let kept =
        json!([{"functionCall": {"name": "terminal", "id": "g7", "args": {"command": "ls"}}, "thoughtSignature": "s"}]);
    let wire = encode(&[
        json!({"role": "user", "content": "go"}),
        json!({"role": "assistant", "content": "", "_extras": {"gemini.parts": kept}, "tool_calls": [
            {"id": "g7", "type": "function", "function": {"name": "terminal", "arguments": "{\"command\": \"ls\"}"}},
        ]}),
        json!({"role": "tool", "tool_call_id": "g7"}),
    ]);
    assert_eq!(
        wire["contents"][2],
        json!({"role": "user", "parts": [{"functionResponse": {"name": "terminal", "id": "g7", "response": {"output": ""}}}]})
    );
}

#[test]
fn kept_parts_go_back_unchanged_and_in_order_and_their_calls_are_matched_by_id() {
    let kept = json!([
        {"text": "let me look", "thoughtSignature": "t"},
        {"functionCall": {"name": "a", "args": {"x": 1}}, "thoughtSignature": "s"},
        {"functionCall": {"name": "b", "id": "own", "args": {}}},
        {"inlineData": {"mimeType": "image/png", "data": "eA=="}},
    ]);
    let wire = encode(&[
        json!({"role": "user", "content": "go"}),
        json!({"role": "assistant", "content": "ignored when kept", "_extras": {"gemini.parts": kept},
        "tool_calls": [
            {"id": "call_1", "type": "function", "function": {"name": "a", "arguments": "{\"x\": 1}"}},
            {"id": "own", "type": "function", "function": {"name": "b", "arguments": "{}"}},
        ]}),
        json!({"role": "tool", "tool_call_id": "own", "content": "B"}),
        json!({"role": "tool", "tool_call_id": "call_1", "content": "A"}),
    ]);
    assert_eq!(wire["contents"][1], json!({"role": "model", "parts": kept}));
    assert_eq!(
        wire["contents"][2],
        json!({"role": "user", "parts": [
            {"functionResponse": {"name": "b", "id": "own", "response": {"output": "B"}}},
            {"functionResponse": {"name": "a", "response": {"output": "A"}}},
        ]})
    );
}

#[test]
fn several_tool_results_after_one_model_turn_become_one_user_turn() {
    let call =
        |id: &str, name: &str| json!({"id": id, "type": "function", "function": {"name": name, "arguments": "{}"}});
    let picture = json!({"type": "image_url", "image_url": {"url": "data:image/png;base64,eA=="}});
    let wire = encode(&[
        json!({"role": "user", "content": "go"}),
        json!({"role": "assistant", "content": "", "tool_calls": [call("call_1", "a"), call("call_2", "b")]}),
        json!({"role": "tool", "tool_call_id": "call_1", "content": "one"}),
        json!({"role": "tool", "tool_call_id": "call_2", "content": "two"}),
        json!({"role": "user", "content": [picture]}),
        json!({"role": "assistant", "content": "ok"}),
    ]);
    let turns = wire["contents"].as_array().unwrap();
    assert_eq!(turns.len(), 4);
    assert_eq!(
        turns[2],
        json!({"role": "user", "parts": [
            {"functionResponse": {"name": "a", "response": {"output": "one"}}},
            {"functionResponse": {"name": "b", "response": {"output": "two"}}},
            {"inlineData": {"mimeType": "image/png", "data": "eA=="}},
        ]})
    );
    assert_eq!(turns[3], json!({"role": "model", "parts": [{"text": "ok"}]}));
}

#[test]
fn arguments_that_are_no_object_become_an_empty_object() {
    let call =
        |arguments: Value| json!({"id": "c", "type": "function", "function": {"name": "a", "arguments": arguments}});
    for arguments in [
        json!("[1, 2]"),
        json!("not json"),
        json!(""),
        json!("\"s\""),
        json!("{\"cut\": "),
        json!(7),
        json!(null),
        json!([1]),
    ] {
        let wire = encode(&[json!({"role": "assistant", "content": "", "tool_calls": [call(arguments.clone())]})]);
        assert_eq!(
            wire["contents"][0]["parts"],
            json!([{"functionCall": {"name": "a", "args": {}}}]),
            "{arguments}"
        );
    }
    let wire = encode(&[json!({"role": "assistant", "content": "", "tool_calls": [call(json!({"q": 1}))]})]);
    assert_eq!(wire["contents"][0]["parts"][0]["functionCall"]["args"], json!({"q": 1}));
}

#[test]
fn a_tool_result_whose_call_is_not_in_the_conversation_is_an_error() {
    for messages in [
        vec![json!({"role": "tool", "tool_call_id": "nope", "content": "x"})],
        vec![
            json!({"role": "assistant", "content": "", "tool_calls": [{"id": "a", "type": "function", "function": {"name": "t", "arguments": "{}"}}]}),
            json!({"role": "tool", "tool_call_id": "b", "content": "x"}),
        ],
        vec![json!({"role": "tool", "content": "x"})],
        vec![json!({"role": "tool", "tool_call_id": 5, "content": "x"})],
    ] {
        let e = try_encode(&messages).unwrap_err();
        assert_eq!(e.kind, LlmErrorKind::Rejected);
        assert_eq!(e.message, "p: a tool result has no call before it");
    }
}

#[test]
fn a_data_image_is_inline_data_and_another_url_is_an_error() {
    let image = |url: &str| json!({"role": "user", "content": [{"type": "text", "text": "see"}, {"type": "image_url", "image_url": {"url": url}}]});
    let wire = encode(&[image("data:image/jpeg;base64,/9j/4A==")]);
    assert_eq!(
        wire["contents"][0]["parts"],
        json!([{"text": "see"}, {"inlineData": {"mimeType": "image/jpeg", "data": "/9j/4A=="}}])
    );
    for url in ["https://example.com/a.png", "file:///a.png", ""] {
        let e = try_encode(&[image(url)]).unwrap_err();
        assert_eq!(e.kind, LlmErrorKind::Rejected);
        assert_eq!(e.message, "p: an image has to be a data: URL");
    }
    let e = try_encode(&[json!({"role": "user", "content": [{"type": "image_url"}]})]).unwrap_err();
    assert_eq!(e.message, "p: an image has to be a data: URL");
}

#[test]
fn empty_text_system_turns_and_turns_without_parts_are_left_out_and_equal_roles_join() {
    let wire = encode(&[
        json!({"role": "system", "content": "s"}),
        json!({"role": "user", "content": ""}),
        json!({"role": "user", "content": "a"}),
        json!({"role": "user", "content": [{"type": "text", "text": ""}, {"type": "text", "text": "b"}]}),
        json!({"role": "assistant", "content": ""}),
        json!({"role": "assistant", "content": "c"}),
        json!({"role": "assistant", "content": null}),
        json!({"role": "user", "content": "d"}),
    ]);
    assert_eq!(
        wire["contents"],
        json!([
            {"role": "user", "parts": [{"text": "a"}, {"text": "b"}]},
            {"role": "model", "parts": [{"text": "c"}]},
            {"role": "user", "parts": [{"text": "d"}]},
        ])
    );
}

#[test]
fn an_odd_conversation_gives_a_request_or_an_error_and_never_a_panic() {
    let odd = [
        json!({"role": "user", "content": 5}),
        json!({"role": "user", "content": {"a": 1}}),
        json!({"role": "user", "content": [1, null, "x", {"type": "text"}, {"type": "text", "text": 3}, {"type": 4}]}),
        json!({"role": "assistant", "content": true, "tool_calls": "x"}),
        json!({"role": "assistant", "content": [], "tool_calls": [1, null]}),
        json!({"role": "assistant", "tool_calls": [{"id": "x"}]}),
        json!({"role": "assistant", "tool_calls": [{"id": "x", "function": 3}]}),
        json!({"role": "assistant", "tool_calls": [{"function": {"name": "a"}}], "_extras": 5}),
        json!({"role": "assistant", "_extras": {"gemini.parts": "x"}}),
        json!({"role": "assistant", "_extras": {"gemini.parts": [1, null]}, "tool_calls": [{"id": "a", "function": {"name": "n", "arguments": "{}"}}]}),
        json!({"role": "tool", "content": 5}),
        json!({"role": "tool", "tool_call_id": "x"}),
        json!({"role": 5, "content": "x"}),
        json!({"content": "no role"}),
        json!({}),
    ];
    for message in &odd {
        let _ = try_encode(std::slice::from_ref(message));
    }
    // all together, in several orders
    let all: Vec<Value> = odd.to_vec();
    let _ = try_encode(&all);
    let reversed: Vec<Value> = odd.iter().rev().cloned().collect();
    let _ = try_encode(&reversed);
    // a few that must be requests
    let wire = encode(&[
        json!({"role": "user", "content": 5}),
        json!({"role": "user", "content": "x"}),
    ]);
    assert_eq!(wire["contents"], json!([{"role": "user", "parts": [{"text": "x"}]}]));
    // a call without a function is an error, not a request that loses the call
    let e = try_encode(&[json!({"role": "assistant", "tool_calls": [{"id": "x"}]})]).unwrap_err();
    assert_eq!(e.kind, LlmErrorKind::Rejected);
    assert_eq!(e.message, "p: a tool call has no function");
}

#[tokio::test]
async fn a_reply_that_ends_at_the_output_limit_is_told_apart() {
    for (reason, truncated) in [("MAX_TOKENS", true), ("STOP", false)] {
        let end = json!({"candidates": [{"finishReason": reason}]});
        let done = decoded(&[parts(json!([{"text": "so far"}])), end]).await;
        assert_eq!(done.truncated, truncated, "{reason}");
        assert_eq!(done.message["content"], "so far");
    }
}
