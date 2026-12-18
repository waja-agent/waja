use std::collections::BTreeMap;
use std::time::Duration;

use futures_util::StreamExt;
use serde_json::json;
use waja_ai::error::{LlmError, LlmErrorKind};
use waja_ai::transport::{Body, HttpRequest, HttpResponse, Transport};
use waja_ai_replay::{
    Cassette, CassetteTransport, Interaction, Recorded, RecordingTransport, Reply, chat_text, script, scrub,
};
use waja_util::TempDir;

fn post(url: &str, body: serde_json::Value) -> HttpRequest {
    HttpRequest {
        method: "POST",
        url: url.to_string(),
        headers: vec![("Authorization".to_string(), "Bearer sk-secret".to_string())],
        body: Some(serde_json::to_vec(&body).expect("serialize")),
        timeout: Duration::from_secs(30),
    }
}

async fn chunks(body: Body) -> Vec<Result<Vec<u8>, LlmError>> {
    body.collect().await
}

async fn text(response: HttpResponse) -> String {
    let mut bytes = Vec::new();
    for chunk in chunks(response.body).await {
        bytes.extend(chunk.expect("chunk"));
    }
    String::from_utf8(bytes).expect("utf-8")
}

fn reply(body: &str) -> Reply {
    Reply {
        status: 200,
        headers: BTreeMap::new(),
        body: body.to_string(),
        cut: None,
    }
}

fn interaction(body: Option<serde_json::Value>, response: Reply) -> Interaction {
    Interaction {
        request: Recorded {
            method: "POST".into(),
            url: "http://x/a".into(),
            headers: BTreeMap::new(),
            body,
        },
        response,
    }
}

fn cassette(interactions: Vec<Interaction>) -> Cassette {
    Cassette {
        version: 1,
        interactions,
    }
}

#[tokio::test]
async fn replays_interactions_in_order() {
    let transport = CassetteTransport::new(cassette(vec![
        interaction(Some(json!({"n": 1})), reply("one")),
        interaction(Some(json!({"n": 2})), reply("two")),
    ]));
    let first = transport
        .send(post("http://x/a", json!({"n": 1})))
        .await
        .expect("first");
    assert_eq!(first.status, 200);
    assert_eq!(text(first).await, "one");
    let second = transport
        .send(post("http://x/a", json!({"n": 2})))
        .await
        .expect("second");
    assert_eq!(text(second).await, "two");
    transport.assert_exhausted();
}

#[tokio::test]
async fn a_request_that_differs_is_rejected_with_the_pointer() {
    let transport = CassetteTransport::new(cassette(vec![interaction(
        Some(json!({"messages": [{"content": "a"}]})),
        reply("x"),
    )]));
    let err = transport
        .send(post("http://x/a", json!({"messages": [{"content": "b"}]})))
        .await
        .err()
        .expect("mismatch");
    assert_eq!(err.kind, LlmErrorKind::Rejected);
    assert!(err.message.contains("/messages/0/content"), "{}", err.message);
}

#[tokio::test]
async fn a_different_url_is_rejected() {
    let transport = CassetteTransport::new(cassette(vec![interaction(None, reply("x"))]));
    let err = transport
        .send(post("http://x/other", json!({})))
        .await
        .err()
        .expect("mismatch");
    assert_eq!(err.kind, LlmErrorKind::Rejected);
    assert!(err.message.contains("http://x/other"), "{}", err.message);
}

#[tokio::test]
async fn a_request_with_no_interaction_left_is_rejected() {
    let transport = CassetteTransport::new(cassette(vec![]));
    let err = transport
        .send(post("http://x/a", json!({})))
        .await
        .err()
        .expect("exhausted");
    assert_eq!(err.kind, LlmErrorKind::Rejected);
}

#[tokio::test]
async fn chunking_keeps_the_bytes() {
    let body = "สวัสดี data";
    let transport = CassetteTransport::new(cassette(vec![interaction(None, reply(body))])).chunked(1);
    let response = transport.send(post("http://x/a", json!({}))).await.expect("send");
    let parts = chunks(response.body).await;
    assert_eq!(parts.len(), body.len());
    let joined: Vec<u8> = parts.into_iter().flat_map(|c| c.expect("chunk")).collect();
    assert_eq!(joined, body.as_bytes());
}

#[tokio::test]
async fn the_body_is_one_chunk_by_default() {
    let transport = CassetteTransport::new(cassette(vec![interaction(None, reply("hello world"))]));
    let response = transport.send(post("http://x/a", json!({}))).await.expect("send");
    assert_eq!(chunks(response.body).await.len(), 1);
}

#[test]
#[should_panic(expected = "unused")]
fn an_unused_interaction_fails_the_test() {
    CassetteTransport::new(cassette(vec![interaction(None, reply("x"))])).assert_exhausted();
}

#[test]
fn scrub_hides_secret_headers() {
    let mut headers: BTreeMap<String, String> = [
        ("authorization", "Bearer sk-x"),
        ("x-api-key", "k"),
        ("x-goog-api-key", "g"),
        ("accept", "*/*"),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_string(), v.to_string()))
    .collect();
    scrub(&mut headers);
    assert_eq!(headers["authorization"], "REDACTED");
    assert_eq!(headers["x-api-key"], "REDACTED");
    assert_eq!(headers["x-goog-api-key"], "REDACTED");
    assert_eq!(headers["accept"], "*/*");
}

#[tokio::test]
async fn recording_then_replaying_gives_the_same_response() {
    let inner = CassetteTransport::new(cassette(vec![interaction(
        None,
        Reply {
            status: 201,
            headers: [("x-api-key".to_string(), "server-secret".to_string())].into(),
            body: "recorded body".into(),
            cut: None,
        },
    )]));
    let recorder = RecordingTransport::new(inner);
    let response = recorder.send(post("http://x/a", json!({"q": 1}))).await.expect("send");
    assert_eq!(text(response).await, "recorded body");

    let dir = TempDir::new("waja-replay").expect("temp dir");
    let path = dir.path().join("cassette.json");
    recorder.take().save(&path).expect("save");
    let saved = std::fs::read_to_string(&path).expect("read");
    assert!(!saved.contains("sk-secret"), "{saved}");
    assert!(!saved.contains("server-secret"), "{saved}");

    let loaded = Cassette::load(&path).expect("load");
    assert_eq!(loaded.interactions[0].request.body, Some(json!({"q": 1})));
    assert_eq!(loaded.interactions[0].request.headers["authorization"], "REDACTED");
    let replay = CassetteTransport::new(loaded);
    let response = replay.send(post("http://x/a", json!({"q": 1}))).await.expect("replay");
    assert_eq!(response.status, 201);
    assert_eq!(text(response).await, "recorded body");
    replay.assert_exhausted();
}

#[tokio::test]
async fn a_null_body_matches_any_body() {
    let transport = CassetteTransport::new(script("POST", "http://x/a", vec![chat_text("hi")]));
    let sent = json!({"anything": [1, 2, 3]});
    let response = transport.send(post("http://x/a", sent.clone())).await.expect("send");
    assert_eq!(response.status, 200);
    assert!(text(response).await.contains("\"content\":\"hi\""));
    assert_eq!(transport.requests()[0].body, Some(sent));
    transport.assert_exhausted();
}

#[tokio::test]
async fn a_cut_reply_breaks_the_stream() {
    let mut cut = reply("0123456789");
    cut.cut = Some(5);
    let transport = CassetteTransport::new(cassette(vec![interaction(None, cut)]));
    let response = transport.send(post("http://x/a", json!({}))).await.expect("send");
    let parts = chunks(response.body).await;
    let (ok, errors): (Vec<_>, Vec<_>) = parts.into_iter().partition(Result::is_ok);
    let bytes: Vec<u8> = ok.into_iter().flat_map(|c| c.expect("ok")).collect();
    assert_eq!(bytes, b"01234");
    assert_eq!(errors.len(), 1);
    let err = errors.into_iter().next().expect("one error").expect_err("err");
    assert_eq!(err.kind, LlmErrorKind::Unavailable);
    assert_eq!(err.message, "connection lost");
}

#[tokio::test]
async fn builders_make_the_documented_replies() {
    use waja_ai_replay::{chat_tool_calls, sse, status};
    let reply = sse(&[json!({"a": 1})]);
    assert_eq!(reply.status, 200);
    assert_eq!(reply.headers["content-type"], "text/event-stream");
    assert_eq!(reply.body, "data: {\"a\":1}\n\ndata: [DONE]\n\n");

    let calls = chat_tool_calls(&[("c1", "bash", "{\"cmd\":\"ls\"}")]);
    assert!(calls.body.contains("\"id\":\"c1\""));
    assert!(calls.body.contains("\"finish_reason\":\"tool_calls\""));

    let failed = status(429, "slow down");
    assert_eq!((failed.status, failed.body.as_str()), (429, "slow down"));
}
