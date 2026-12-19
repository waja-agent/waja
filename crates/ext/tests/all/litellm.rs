//! What LiteLLM needs beyond chat completions: provider fields kept and sent back, the prompt
//! cache marked, and a recorded exchange with a real proxy.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use serde_json::{Value, json};
use waja_ai::{ReqwestTransport, Transport};
use waja_ai_replay::{Cassette, CassetteTransport, RecordingTransport, chat_text, sse, status};
use waja_core::testing::run;
use waja_ext::llm::{self, Messages, TextSink};
use waja_util::Error;

use crate::support::start;

const QUESTION: &str = "Call the tool shout with the text hi.";
const CASSETTE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/cassettes/litellm_tool_call.json");
const LOCAL: &str = "http://localhost:4000";

fn object(value: Value) -> serde_json::Map<String, Value> {
    match value {
        Value::Object(map) => map,
        other => panic!("not an object: {other}"),
    }
}

fn conversation(messages: &[Value]) -> Messages {
    Rc::new(RefCell::new(messages.iter().cloned().map(object).collect()))
}

fn quiet() -> Option<TextSink> {
    let sink: TextSink = Rc::new(|_| {});
    Some(sink)
}

fn keeping() -> Value {
    json!({"providers": {"test": {"keep": ["thinking_blocks"]}}})
}

fn blocks() -> Value {
    json!([{"type": "thinking", "thinking": "hm", "signature": "S"}])
}

/// A user turn, an assistant turn that carries `thinking_blocks` of `provider`, and a user turn.
fn with_thinking(provider: &str) -> Messages {
    let extras = json!({"llm.keep": {"provider": provider, "fields": {"thinking_blocks": blocks()}}});
    conversation(&[
        json!({"role": "user", "content": "one"}),
        json!({"role": "assistant", "content": "two", "_extras": extras}),
        json!({"role": "user", "content": "three"}),
    ])
}

#[test]
fn a_rejected_thinking_block_is_dropped_and_asked_again_once() {
    let t = start(vec![status(400, "bad thinking"), chat_text("ok")], keeping(), None);
    let messages = with_thinking("test");
    let reply = run(llm::complete(&t.app, messages.clone(), quiet(), Vec::new())).unwrap();
    assert_eq!(reply["content"], "ok");
    let sent = t.model.requests();
    assert_eq!(sent.len(), 2);
    assert_eq!(
        sent[0].body.as_ref().unwrap()["messages"][1]["thinking_blocks"],
        blocks()
    );
    assert!(
        sent[1].body.as_ref().unwrap()["messages"][1]
            .get("thinking_blocks")
            .is_none()
    );
    assert!(
        !messages
            .borrow()
            .iter()
            .any(|m| m.get("_extras").is_some_and(|e| e.get("llm.keep").is_some()))
    );
    t.model.assert_exhausted();
}

#[test]
fn the_retry_is_made_once() {
    let t = start(
        vec![status(400, "bad thinking"), status(400, "still bad")],
        keeping(),
        None,
    );
    let messages = with_thinking("test");
    match run(llm::complete(&t.app, messages, quiet(), Vec::new())) {
        Err(Error::Runtime(message)) => assert_eq!(message, "test answered 400: still bad"),
        other => panic!("expected the second refusal, got {:?}", other.map(|_| ())),
    }
    assert_eq!(t.model.requests().len(), 2);
}

#[test]
fn a_refusal_is_final_when_nothing_kept_was_sent() {
    // no kept field in the history, and kept fields of another provider are not sent
    for messages in [
        with_thinking("other"),
        conversation(&[json!({"role": "user", "content": "hi"})]),
    ] {
        let t = start(vec![status(400, "bad thinking")], keeping(), None);
        let result = run(llm::complete(&t.app, messages.clone(), quiet(), Vec::new()));
        assert!(matches!(result, Err(Error::Runtime(_))));
        assert_eq!(t.model.requests().len(), 1);
        let kept = |m: &serde_json::Map<String, Value>| m.get("_extras").is_some_and(|e| e.get("llm.keep").is_some());
        assert_eq!(messages.borrow().iter().any(kept), messages.borrow().len() == 3);
    }
}

#[test]
fn kept_fields_come_back_from_a_reply_and_go_out_with_the_next_request() {
    let events = [
        json!({"choices": [{"delta": {"content": "ok", "thinking_blocks": [{"type": "thinking", "thinking": "a"}]}}]}),
        json!({"choices": [{"delta": {"thinking_blocks": [{"type": "thinking", "thinking": "b", "signature": "S"}]}}]}),
    ];
    let t = start(vec![sse(&events), chat_text("again")], keeping(), None);
    let messages = conversation(&[json!({"role": "user", "content": "hi"})]);
    let reply = run(llm::complete(&t.app, messages.clone(), quiet(), Vec::new())).unwrap();
    messages.borrow_mut().push(reply);
    messages
        .borrow_mut()
        .push(object(json!({"role": "user", "content": "more"})));
    run(llm::complete(&t.app, messages, quiet(), Vec::new())).unwrap();
    let second = t.model.requests()[1].body.clone().unwrap();
    assert_eq!(
        second["messages"][1]["thinking_blocks"],
        json!([{"type": "thinking", "thinking": "ab", "signature": "S"}])
    );
    assert!(second["messages"][1].get("_extras").is_none());
}

#[test]
fn the_cache_marker_goes_out_with_the_request() {
    let config = json!({"providers": {"test": {"cache": "cache_control"}}});
    let t = start(vec![chat_text("ok")], config, None);
    let messages = conversation(&[json!({"role": "user", "content": "hi"})]);
    run(llm::complete(&t.app, messages.clone(), quiet(), Vec::new())).unwrap();
    let body = t.model.requests()[0].body.clone().unwrap();
    let mark = json!({"type": "ephemeral"});
    assert_eq!(
        body["messages"][0]["content"],
        json!([{"type": "text", "text": "hi", "cache_control": mark}])
    );
    assert_eq!(messages.borrow()[0]["content"], "hi", "the conversation is not changed");
}

#[test]
fn usage_keeps_the_cache_counts() {
    let events = [
        json!({"choices": [{"delta": {"content": "ok"}}]}),
        json!({"choices": [], "usage": {
            "prompt_tokens": 20,
            "prompt_tokens_details": {"cached_tokens": 12},
            "cache_creation_input_tokens": 5,
        }}),
    ];
    let t = start(vec![sse(&events)], json!({}), None);
    let messages = conversation(&[json!({"role": "user", "content": "hi"})]);
    run(llm::complete(&t.app, messages, quiet(), Vec::new())).unwrap();
    let usage = llm::usage(&t.app);
    assert_eq!(usage["prompt_tokens_details"]["cached_tokens"], 12);
    assert_eq!(usage["cache_creation_input_tokens"], 5);
}

fn shout() -> Value {
    json!({"type": "function", "function": {
        "name": "shout",
        "description": "Say the text loud",
        "parameters": {"type": "object", "properties": {"text": {"type": "string"}}, "required": ["text"]},
    }})
}

fn asked() -> Messages {
    conversation(&[json!({"role": "user", "content": QUESTION})])
}

fn called_shout(reply: &serde_json::Map<String, Value>) -> bool {
    reply
        .get("tool_calls")
        .and_then(|calls| calls.get(0))
        .and_then(|call| call["function"]["name"].as_str())
        == Some("shout")
}

/// `http://host:port/path` as `http://localhost:4000/path`.
fn local_origin(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let path = rest.find('/').map_or("", |at| &rest[at..]);
    format!("{LOCAL}{path}")
}

fn rename_models(value: &mut Value) {
    match value {
        Value::Object(map) => {
            for (key, inner) in map.iter_mut() {
                if key == "model" && inner.is_string() {
                    *inner = json!("m");
                } else {
                    rename_models(inner);
                }
            }
        }
        Value::Array(list) => list.iter_mut().for_each(rename_models),
        _ => {}
    }
}

/// An event stream with every `model` renamed; lines that are no JSON stay as they are.
fn rename_in_stream(body: &str) -> String {
    let lines: Vec<String> = body
        .split('\n')
        .map(|line| match line.strip_prefix("data: ") {
            Some(data) => match serde_json::from_str::<Value>(data) {
                Ok(mut event) => {
                    rename_models(&mut event);
                    format!("data: {event}")
                }
                Err(_) => line.to_string(),
            },
            None => line.to_string(),
        })
        .collect();
    lines.join("\n")
}

/// The cassette as it may be committed: the local address, the model `m`, `content-type` only.
fn sanitize(cassette: &mut Cassette) {
    for interaction in &mut cassette.interactions {
        let (request, response) = (&mut interaction.request, &mut interaction.response);
        request.url = local_origin(&request.url);
        if let Some(Value::Object(body)) = &mut request.body
            && body.contains_key("model")
        {
            body.insert("model".into(), json!("m"));
        }
        request.headers.retain(|name, _| name == "content-type");
        response.headers.retain(|name, _| name == "content-type");
        response.body = rename_in_stream(&response.body);
    }
}

/// The keys of the deltas of the recorded streams, sorted, without values.
fn delta_keys(cassette: &Cassette) -> Vec<String> {
    let mut keys = std::collections::BTreeSet::new();
    for interaction in &cassette.interactions {
        for line in interaction.response.body.lines() {
            let event = line
                .strip_prefix("data: ")
                .and_then(|data| serde_json::from_str::<Value>(data).ok());
            for choice in event.iter().filter_map(|e| e["choices"].as_array()).flatten() {
                keys.extend(choice["delta"].as_object().into_iter().flat_map(|d| d.keys().cloned()));
            }
        }
    }
    keys.into_iter().collect()
}

/// One line for the person who runs the live test; the test never passes it anything secret.
fn say(line: std::fmt::Arguments) {
    use std::io::Write;
    let _ = writeln!(std::io::stdout(), "{line}");
}

/// The host of an address, without scheme, port or path.
fn host_of(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let authority = rest.split('/').next().unwrap_or_default();
    let authority = authority.rsplit('@').next().unwrap_or_default();
    authority.split(':').next().unwrap_or_default().to_string()
}

/// Asks the proxy of the user for one tool call and records it. Runs only with `WAJA_LIVE=1`, and
/// prints and asserts nothing that could hold the key, the address, the alias or a header.
#[test]
fn live_tool_call_with_litellm() {
    if std::env::var("WAJA_LIVE").as_deref() != Ok("1") {
        return;
    }
    let url = match std::env::var("WAJA_LIVE_URL") {
        Ok(value) => value,
        Err(_) => panic!("WAJA_LIVE_URL is not set"),
    };
    let alias = match std::env::var("WAJA_LIVE_MODEL") {
        Ok(value) => value,
        Err(_) => panic!("WAJA_LIVE_MODEL is not set"),
    };
    let key = match std::env::var("LITELLM_API_KEY") {
        Ok(value) => value,
        Err(_) => panic!("LITELLM_API_KEY is not set"),
    };
    assert!(
        !key.is_empty() && !url.is_empty() && !alias.is_empty(),
        "a live setting is empty"
    );

    let config = json!({"provider": "litellm", "model": alias, "providers": {"litellm": {"url": url}}});
    let t = start(Vec::new(), config, None);
    t.app.set_env("LITELLM_API_KEY", Some(&key));
    let Ok(inner) = ReqwestTransport::new() else {
        panic!("the network transport could not be made");
    };
    let recorder = Rc::new(RecordingTransport::new(inner));
    llm::set_transport(&t.app, recorder.clone() as Rc<dyn Transport>);

    let reply = run(llm::complete(&t.app, asked(), quiet(), vec![shout()]));
    let Ok(reply) = reply else {
        panic!("the request to the proxy failed");
    };
    let mut cassette = recorder.take();
    let called = called_shout(&reply);
    say(format_args!("requests: {}", cassette.interactions.len()));
    say(format_args!("a tool call named shout came back: {called}"));
    say(format_args!(
        "keys seen in the stream deltas: {:?}",
        delta_keys(&cassette)
    ));
    assert!(called, "no tool call named shout came back");

    sanitize(&mut cassette);
    let text = serde_json::to_string_pretty(&cassette).expect("a cassette serializes");
    let host = host_of(&url);
    if text.contains(&key) {
        panic!("the cassette would contain the key");
    }
    if host != "localhost" && text.contains(&host) {
        panic!("the cassette would contain the host of the proxy");
    }
    if alias != "m" && text.contains(&alias) {
        panic!("the cassette would contain the model alias");
    }
    cassette.save(&PathBuf::from(CASSETTE)).expect("write the cassette");
    say(format_args!(
        "cassette written to crates/ext/tests/cassettes/litellm_tool_call.json"
    ));
}

#[test]
fn the_recorded_litellm_tool_call_replays() {
    let path = PathBuf::from(CASSETTE);
    let cassette = Cassette::load(&path).expect("the cassette loads");
    let t = start(Vec::new(), json!({"provider": "litellm", "model": "m"}), None);
    let model = Rc::new(CassetteTransport::new(cassette));
    llm::set_transport(&t.app, model.clone() as Rc<dyn Transport>);
    let reply = run(llm::complete(&t.app, asked(), quiet(), vec![shout()])).unwrap();
    assert!(called_shout(&reply), "no tool call named shout came back");
    let arguments = &reply["tool_calls"][0]["function"]["arguments"];
    let arguments: Value = serde_json::from_str(arguments.as_str().expect("arguments")).unwrap();
    assert_eq!(arguments, json!({"text": "hi"}));
    model.assert_exhausted();
}

#[test]
fn the_sanitizer_keeps_no_address_model_or_header() {
    let mut cassette = waja_ai_replay::script(
        "POST",
        "https://proxy.example.net:8443/v1/chat/completions",
        vec![sse(&[
            json!({"model": "secret-alias", "choices": [{"delta": {"content": "x"}}]}),
        ])],
    );
    let request = &mut cassette.interactions[0].request;
    request.headers.insert("content-type".into(), "application/json".into());
    request.headers.insert("x-secret".into(), "v".into());
    request.body = Some(json!({"model": "secret-alias", "messages": []}));
    cassette.interactions[0]
        .response
        .headers
        .insert("x-litellm-call-id".into(), "z".into());
    sanitize(&mut cassette);
    let text = serde_json::to_string(&cassette).unwrap();
    for leaked in ["proxy.example.net", "secret-alias", "x-secret", "x-litellm-call-id"] {
        assert!(
            !text.contains(leaked),
            "the sanitized cassette still holds something it must not"
        );
    }
    assert_eq!(
        cassette.interactions[0].request.url,
        "http://localhost:4000/v1/chat/completions"
    );
    assert_eq!(cassette.interactions[0].request.body.as_ref().unwrap()["model"], "m");
    assert_eq!(host_of("https://u:p@proxy.example.net:8443/v1"), "proxy.example.net");
}

#[test]
fn a_reply_without_a_tool_call_is_not_a_shout() {
    let call = |name: &str| json!({"id": "c", "type": "function", "function": {"name": name, "arguments": "{}"}});
    let replies = [
        json!({"role": "assistant", "content": "hi"}),
        json!({"role": "assistant", "content": "", "tool_calls": []}),
        json!({"role": "assistant", "content": "", "tool_calls": [call("other")]}),
        json!({"role": "assistant", "content": "", "tool_calls": [call("shout")]}),
    ];
    let got: Vec<bool> = replies.into_iter().map(|reply| called_shout(&object(reply))).collect();
    assert_eq!(got, [false, false, false, true]);
}
