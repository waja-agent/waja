//! The provider `anthropic`: the key header, the list of models, the reply limit, and one more
//! try without kept thinking. The server is a fake transport that answers by path.

use std::cell::RefCell;
use std::rc::Rc;

use futures_util::FutureExt;
use futures_util::StreamExt;
use futures_util::future::LocalBoxFuture;
use serde_json::{Value, json};
use waja_ai::{HttpRequest, HttpResponse, LlmError, Transport};
use waja_ai_replay::{chat_text, sse};
use waja_core::boot::Table;
use waja_core::config;
use waja_core::testing::run;
use waja_ext::llm::{self, Messages, TextSink};
use waja_util::Error;

use crate::support::{T, start_with};

const TABLE: Table = Table {
    modules: waja_ext::MODULES,
    plugins: waja_plugins::PLUGINS,
};
const BASE: &str = "http://claude.test/v1";
const BAD_SIGNATURE: &str =
    "messages.1.content.0: Invalid `signature` in `thinking` block. The block is bound to a different conversation.";
const EDITED: &str = "messages.1.content.0: `thinking` or `redacted_thinking` blocks in the latest assistant message cannot be modified. These blocks must remain as they were in the original response.";

type Answer = Box<dyn Fn(&Value, usize) -> (u16, String)>;

/// The Messages API on a fake transport: answers `GET /models/m`, `GET /models?limit=1000` and
/// `POST /messages`, and keeps every request.
struct Claude {
    limit: Value,
    answer: Answer,
    asked: RefCell<Vec<HttpRequest>>,
}

impl Claude {
    fn new(limit: Value, answer: impl Fn(&Value, usize) -> (u16, String) + 'static) -> Rc<Claude> {
        Rc::new(Claude {
            limit,
            answer: Box::new(answer),
            asked: RefCell::default(),
        })
    }

    fn posts(&self) -> Vec<Value> {
        self.asked
            .borrow()
            .iter()
            .filter(|r| r.method == "POST")
            .map(|r| serde_json::from_slice(r.body.as_deref().unwrap()).unwrap())
            .collect()
    }

    fn gets(&self) -> Vec<String> {
        let asked = self.asked.borrow();
        asked
            .iter()
            .filter(|r| r.method == "GET")
            .map(|r| r.url.clone())
            .collect()
    }
}

fn header(request: &HttpRequest, name: &str) -> Option<String> {
    request
        .headers
        .iter()
        .find(|(have, _)| have.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.clone())
}

impl Transport for Claude {
    fn send(&self, request: HttpRequest) -> LocalBoxFuture<'_, Result<HttpResponse, LlmError>> {
        let (status, body) = match (request.method, request.url.strip_prefix(BASE).unwrap_or("?")) {
            ("GET", "/models/m") => (200, json!({"id": "m", "max_tokens": self.limit}).to_string()),
            ("GET", "/models/n") => (200, json!({"id": "n", "max_tokens": 5}).to_string()),
            ("GET", "/models?limit=1000") => (200, json!({"data": [{"id": "b"}, {"id": "a"}]}).to_string()),
            ("POST", "/messages") => {
                let body: Value = serde_json::from_slice(request.body.as_deref().unwrap()).unwrap();
                let number = self.asked.borrow().iter().filter(|r| r.method == "POST").count();
                (self.answer)(&body, number)
            }
            _ => (404, "unknown".to_string()),
        };
        self.asked.borrow_mut().push(request);
        let body = futures_util::stream::iter(vec![Ok(body.into_bytes())]).boxed_local();
        async move {
            Ok(HttpResponse {
                status,
                headers: Vec::new(),
                body,
            })
        }
        .boxed_local()
    }
}

fn say(text: &str) -> (u16, String) {
    let events = [
        json!({"type": "message_start", "message": {"usage": {"input_tokens": 2}}}),
        json!({"type": "content_block_start", "index": 0, "content_block": {"type": "text", "text": ""}}),
        json!({"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": text}}),
        json!({"type": "message_delta", "delta": {"stop_reason": "end_turn"}, "usage": {"output_tokens": 4}}),
        json!({"type": "message_stop"}),
    ];
    (200, sse(&events).body)
}

fn app_with(config: Value, claude: &Rc<Claude>) -> T {
    let mut settings = json!({
        "provider": "own",
        "model": "m",
        "providers": {"own": {"url": BASE, "api": "anthropic", "key": "secret", "headers": {"anthropic-version": "v"}}},
    });
    let (Value::Object(base), Value::Object(more)) = (&mut settings, config) else {
        panic!("a config is an object");
    };
    config::merge(base, more);
    let t = start_with(&TABLE, &[], Vec::new(), settings, None);
    llm::set_transport(&t.app, claude.clone() as Rc<dyn Transport>);
    t
}

fn conversation(messages: &[Value]) -> Messages {
    Rc::new(RefCell::new(
        messages.iter().map(|m| m.as_object().unwrap().clone()).collect(),
    ))
}

fn quiet() -> Option<TextSink> {
    let sink: TextSink = Rc::new(|_| {});
    Some(sink)
}

fn hi() -> Messages {
    conversation(&[json!({"role": "user", "content": "hi"})])
}

fn kept() -> Value {
    json!([
        {"type": "thinking", "thinking": "hm", "signature": "s"},
        {"type": "tool_use", "id": "t1", "name": "terminal", "input": {"command": "ls"}},
    ])
}

/// A user turn, an assistant turn of tool calls whose thinking was kept, a result, a user turn.
fn with_thinking() -> Messages {
    let call =
        json!({"id": "t1", "type": "function", "function": {"name": "terminal", "arguments": "{\"command\": \"ls\"}"}});
    conversation(&[
        json!({"role": "system", "content": "be brief"}),
        json!({"role": "user", "content": "one"}),
        json!({"role": "assistant", "content": "", "tool_calls": [call],
               "_extras": {"anthropic.content": kept(), "llm.reasoning": "hm"}}),
        json!({"role": "tool", "tool_call_id": "t1", "content": "done"}),
        json!({"role": "assistant", "content": "two", "_extras": {"anthropic.content": [
            {"type": "thinking", "thinking": "x", "signature": "y"}, {"type": "text", "text": "two"}]}}),
        json!({"role": "user", "content": "three"}),
    ])
}

fn has_thinking(body: &Value) -> bool {
    body["messages"].to_string().contains("thinking")
}

fn has_kept(messages: &Messages) -> bool {
    messages
        .borrow()
        .iter()
        .any(|m| m.get("_extras").is_some_and(|e| e.get("anthropic.content").is_some()))
}

#[test]
fn the_preset_stands_behind_the_users_providers() {
    let claude = Claude::new(json!(9), |_, _| say("x"));
    let t = app_with(json!({}), &claude);
    let providers = llm::providers(&t.app).unwrap();
    let preset = &providers["anthropic"];
    assert_eq!(
        (
            preset.title.as_str(),
            preset.description.as_str(),
            preset.url.as_str(),
            preset.api.as_str()
        ),
        (
            "Anthropic API",
            "Claude models, pay-as-you-go API",
            "https://api.anthropic.com/v1",
            "anthropic"
        )
    );
    assert_eq!(preset.headers["anthropic-version"], "2026-10-21");
    assert_eq!(preset.headers.len(), 1);
    assert_eq!(preset.key, "$ANTHROPIC_API_KEY");
}

#[test]
fn the_key_goes_in_x_api_key() {
    let claude = Claude::new(json!(9), |_, _| say("hello"));
    let t = app_with(json!({}), &claude);
    run(llm::complete(&t.app, hi(), quiet(), Vec::new())).unwrap();
    let asked = claude.asked.borrow();
    assert_eq!(asked.len(), 2);
    for request in asked.iter() {
        assert_eq!(
            header(request, "x-api-key").as_deref(),
            Some("secret"),
            "{}",
            request.url
        );
        assert_eq!(header(request, "anthropic-version").as_deref(), Some("v"));
        assert_eq!(header(request, "authorization"), None);
    }
    assert_eq!(asked[1].url, format!("{BASE}/messages"));
}

#[test]
fn an_empty_key_sends_no_key_header() {
    let claude = Claude::new(json!(9), |_, _| say("hello"));
    let t = app_with(json!({"providers": {"own": {"key": ""}}}), &claude);
    run(llm::complete(&t.app, hi(), quiet(), Vec::new())).unwrap();
    let asked = claude.asked.borrow();
    assert!(
        asked
            .iter()
            .all(|r| header(r, "x-api-key").is_none() && header(r, "authorization").is_none())
    );
}

#[test]
fn a_reply_is_read_from_the_stream_and_its_usage_kept() {
    let claude = Claude::new(json!(9), |_, _| say("hello"));
    let t = app_with(json!({}), &claude);
    let messages = conversation(&[
        json!({"role": "system", "content": "be brief"}),
        json!({"role": "user", "content": "hi"}),
    ]);
    let reply = run(llm::complete(&t.app, messages, quiet(), Vec::new())).unwrap();
    assert_eq!(Value::Object(reply), json!({"role": "assistant", "content": "hello"}));
    assert_eq!(
        Value::Object(llm::usage(&t.app)),
        json!({"prompt_tokens": 2, "completion_tokens": 4, "total_tokens": 6, "prompt_tokens_details": {"cached_tokens": 0}})
    );
    let sent = &claude.posts()[0];
    assert_eq!(sent["system"], "be brief");
    assert_eq!(sent["max_tokens"], 9);
    assert_eq!(sent["cache_control"], json!({"type": "ephemeral"}));
    assert_eq!(sent["stream"], true);
}

#[test]
fn max_tokens_is_read_once_per_model() {
    let claude = Claude::new(json!(9), |_, _| say("hello"));
    let t = app_with(json!({}), &claude);
    run(llm::complete(&t.app, hi(), quiet(), Vec::new())).unwrap();
    run(llm::complete(&t.app, hi(), quiet(), Vec::new())).unwrap();
    assert_eq!(claude.gets(), [format!("{BASE}/models/m")]);
    let posts = claude.posts();
    assert_eq!(
        (posts[0]["max_tokens"].clone(), posts[1]["max_tokens"].clone()),
        (json!(9), json!(9))
    );
    // another model is another lookup
    let mut now = serde_json::Map::new();
    now.insert("model".into(), json!("n"));
    config::save(&t.app, now, false).unwrap();
    run(llm::complete(&t.app, hi(), quiet(), Vec::new())).unwrap();
    assert_eq!(claude.gets().len(), 2);
    assert_eq!(claude.posts()[2]["max_tokens"], 5);
}

#[test]
fn a_model_without_max_tokens_is_an_error_and_nothing_is_sent() {
    for limit in [Value::Null, json!(0), json!(-4), json!(1.5), json!("9")] {
        let claude = Claude::new(limit.clone(), |_, _| say("hello"));
        let t = app_with(json!({}), &claude);
        match run(llm::complete(&t.app, hi(), quiet(), Vec::new())) {
            Err(Error::Runtime(why)) => assert_eq!(
                why, "own: the API names no max_tokens for m; set max_tokens in the body of the provider",
                "{limit}"
            ),
            other => panic!("expected the error for {limit}, got {:?}", other.map(|_| ())),
        }
        assert!(claude.posts().is_empty());
    }
}

#[test]
fn a_max_tokens_in_the_body_skips_the_lookup() {
    let claude = Claude::new(Value::Null, |_, _| say("hello"));
    let t = app_with(json!({"providers": {"own": {"body": {"max_tokens": 33}}}}), &claude);
    run(llm::complete(&t.app, hi(), quiet(), Vec::new())).unwrap();
    assert!(claude.gets().is_empty());
    assert_eq!(claude.posts()[0]["max_tokens"], 33);
}

#[test]
fn the_models_are_listed_sorted_in_one_page() {
    let claude = Claude::new(json!(9), |_, _| say("hello"));
    let t = app_with(json!({}), &claude);
    let (provider, _) = llm::current(&t.app).unwrap();
    assert_eq!(run(llm::models(&t.app, &provider)).unwrap(), ["a", "b"]);
    assert_eq!(claude.gets(), [format!("{BASE}/models?limit=1000")]);
    assert_eq!(
        header(&claude.asked.borrow()[0], "x-api-key").as_deref(),
        Some("secret")
    );
}

#[test]
fn a_provider_of_another_api_is_not_touched() {
    let claude = Claude::new(json!(9), |_, _| say("hello"));
    let t = app_with(
        json!({"provider": "plain", "providers": {"plain": {"url": BASE, "key": "secret"}}}),
        &claude,
    );
    let (provider, _) = llm::current(&t.app).unwrap();
    assert_eq!(provider.api, "chat");
    let transport = Rc::new(Plain(chat_text("yo").body, RefCell::default()));
    llm::set_transport(&t.app, transport.clone() as Rc<dyn Transport>);
    let reply = run(llm::complete(&t.app, hi(), quiet(), Vec::new())).unwrap();
    assert_eq!(reply["content"], "yo");
    run(llm::models(&t.app, &provider)).ok();
    let seen = transport.1.borrow();
    assert_eq!(seen[0].url, format!("{BASE}/chat/completions"));
    assert_eq!(seen[1].url, format!("{BASE}/models"));
    for request in seen.iter() {
        assert_eq!(header(request, "authorization").as_deref(), Some("Bearer secret"));
        assert_eq!(header(request, "x-api-key"), None);
    }
}

/// Answers every request with one body.
struct Plain(String, RefCell<Vec<HttpRequest>>);

impl Transport for Plain {
    fn send(&self, request: HttpRequest) -> LocalBoxFuture<'_, Result<HttpResponse, LlmError>> {
        self.1.borrow_mut().push(request);
        let body = futures_util::stream::iter(vec![Ok(self.0.clone().into_bytes())]).boxed_local();
        async move {
            Ok(HttpResponse {
                status: 200,
                headers: Vec::new(),
                body,
            })
        }
        .boxed_local()
    }
}

#[test]
fn thinking_comes_back_as_it_came_until_the_history_is_edited() {
    // the port of the original: thinking and a tool call first, text once the result is there,
    // and the thinking of an edited history refused
    let events = |first: bool| {
        let mut e = vec![
            json!({"type": "message_start", "message": {"usage": {"input_tokens": 2, "cache_read_input_tokens": 3, "cache_creation_input_tokens": 1, "output_tokens": 0}}}),
        ];
        if first {
            e.extend([
                json!({"type": "content_block_start", "index": 0, "content_block": {"type": "thinking", "thinking": "", "signature": ""}}),
                json!({"type": "content_block_delta", "index": 0, "delta": {"type": "thinking_delta", "thinking": "hm"}}),
                json!({"type": "content_block_delta", "index": 0, "delta": {"type": "signature_delta", "signature": "s"}}),
                json!({"type": "content_block_start", "index": 1, "content_block": {"type": "tool_use", "id": "t1", "name": "terminal", "input": {}}}),
                json!({"type": "content_block_delta", "index": 1, "delta": {"type": "input_json_delta", "partial_json": "{\"command\":"}}),
                json!({"type": "content_block_delta", "index": 1, "delta": {"type": "input_json_delta", "partial_json": " \"ls\"}"}}),
            ]);
        } else {
            e.extend([
                json!({"type": "content_block_start", "index": 0, "content_block": {"type": "text", "text": ""}}),
                json!({"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": "\nhe"}}),
                json!({"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": "llo"}}),
            ]);
        }
        e.push(json!({"type": "message_delta", "delta": {"stop_reason": "end_turn"}, "usage": {"output_tokens": 4}}));
        (200, sse(&e).body)
    };
    let claude = Claude::new(json!(9), move |body, number| {
        if body["system"] == "edited" && has_thinking(body) {
            return (400, BAD_SIGNATURE.to_string());
        }
        events(number == 0)
    });
    let t = app_with(json!({}), &claude);
    let tools = vec![json!({"type": "function", "function": {"name": "terminal", "parameters": {"type": "object"}}})];
    let messages = conversation(&[
        json!({"role": "system", "content": "be brief"}),
        json!({"role": "user", "content": "hi"}),
    ]);
    // test_llm.py:396: the models of the provider
    let (provider, _) = llm::current(&t.app).unwrap();
    assert_eq!(run(llm::models(&t.app, &provider)).unwrap(), ["a", "b"]);
    // test_llm.py:398-401: the first reply with its kept content
    let reply = run(llm::complete(&t.app, messages.clone(), quiet(), tools.clone())).unwrap();
    let call =
        json!({"id": "t1", "type": "function", "function": {"name": "terminal", "arguments": "{\"command\": \"ls\"}"}});
    let came = json!([
        {"type": "thinking", "thinking": "hm", "signature": "s"},
        {"type": "tool_use", "id": "t1", "name": "terminal", "input": {"command": "ls"}},
    ]);
    assert_eq!(
        Value::Object(reply.clone()),
        json!({"role": "assistant", "content": "", "tool_calls": [call],
               "_extras": {"llm.reasoning": "hm", "anthropic.content": came}})
    );
    messages.borrow_mut().push(reply);
    let picture = json!({"type": "image_url", "image_url": {"url": "data:image/png;base64,eA=="}});
    for next in [
        json!({"role": "tool", "tool_call_id": "t1", "content": "done"}),
        json!({"role": "user", "content": [picture]}),
    ] {
        messages.borrow_mut().push(next.as_object().unwrap().clone());
    }
    // test_llm.py:404-405: the second reply
    let reply = run(llm::complete(&t.app, messages.clone(), quiet(), tools.clone())).unwrap();
    assert_eq!(Value::Object(reply), json!({"role": "assistant", "content": "hello"}));
    assert_eq!(
        Value::Object(llm::usage(&t.app)),
        json!({"prompt_tokens": 6, "completion_tokens": 4, "total_tokens": 10, "prompt_tokens_details": {"cached_tokens": 3}})
    );
    // test_llm.py:406-407: what was read from the cache and written there is part of the prompt (usage above)
    // test_llm.py:408-411: the first request
    let posts = claude.posts();
    assert_eq!(posts[0]["stream"], true);
    assert_eq!(posts[0]["system"], "be brief");
    assert_eq!(posts[0]["max_tokens"], 9);
    assert_eq!(posts[0]["cache_control"], json!({"type": "ephemeral"}));
    assert_eq!(
        posts[0]["messages"],
        json!([{"role": "user", "content": [{"type": "text", "text": "hi"}]}])
    );
    assert_eq!(
        posts[0]["tools"],
        json!([{"name": "terminal", "description": "", "input_schema": {"type": "object"}}])
    );
    // test_llm.py:412-414: the second request
    let result = json!({"type": "tool_result", "tool_use_id": "t1", "content": [{"type": "text", "text": "done"}]});
    let image = json!({"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": "eA=="}});
    assert_eq!(
        posts[1]["messages"].as_array().unwrap()[1..],
        [
            json!({"role": "assistant", "content": came}),
            json!({"role": "user", "content": [result, image]})
        ]
    );
    // test_llm.py:415-417: edited, the API turns the thinking down and the conversation goes on without it
    // edited: the API turns the thinking down, and the conversation goes on without it
    messages.borrow_mut()[0].insert("content".into(), json!("edited"));
    let reply = run(llm::complete(&t.app, messages.clone(), quiet(), tools)).unwrap();
    assert_eq!(reply["content"], "hello");
    let posts = claude.posts();
    assert_eq!(posts.len(), 4);
    assert_eq!(posts[3]["messages"][1]["content"], json!([came[1]])); // what was read of it stays
    assert_eq!(messages.borrow()[2]["_extras"], json!({"llm.reasoning": "hm"}));
}

/// The documented error body of the API, with the text as its `message`.
fn documented(message: &str) -> String {
    json!({"type": "error", "error": {"type": "invalid_request_error", "message": message}, "request_id": "req_011CSHoEeqs5C35K2UUqR7Fy"})
        .to_string()
}

#[test]
fn both_documented_texts_of_a_refused_thinking_block_get_one_more_try_without_it() {
    for answer in [
        BAD_SIGNATURE.to_string(),
        EDITED.to_string(),
        documented(BAD_SIGNATURE),
        documented(EDITED),
    ] {
        let text = answer.clone();
        let claude = Claude::new(json!(9), move |body, _| {
            if has_thinking(body) {
                (400, text.clone())
            } else {
                say("fine")
            }
        });
        let t = app_with(json!({}), &claude);
        let messages = with_thinking();
        let reply = run(llm::complete(&t.app, messages.clone(), quiet(), Vec::new())).unwrap();
        assert_eq!(reply["content"], "fine");
        let posts = claude.posts();
        assert_eq!(posts.len(), 2, "{answer}");
        assert!(has_thinking(&posts[0]));
        assert!(!has_thinking(&posts[1]));
        assert!(!has_kept(&messages));
        let held = messages.borrow();
        assert_eq!(held[2]["_extras"], json!({"llm.reasoning": "hm"}));
        assert!(held[4].get("_extras").is_none(), "an `_extras` left empty goes too");
    }
}

#[test]
fn a_phrase_beyond_the_500_bytes_the_error_keeps_is_not_seen_and_nothing_is_tried_again() {
    // `http_error` keeps the first 500 bytes of the body; a long position prefix pushes the
    // documented phrase out of them
    let message = format!("messages.{}.content.0: {EDITED}", "1".repeat(600));
    let answer = documented(&message);
    let claude = Claude::new(json!(9), move |_, _| (400, answer.clone()));
    let t = app_with(json!({}), &claude);
    let messages = with_thinking();
    let result = run(llm::complete(&t.app, messages.clone(), quiet(), Vec::new()));
    assert!(matches!(result, Err(Error::Runtime(why)) if !why.contains("redacted_thinking")));
    assert_eq!(claude.posts().len(), 1);
    assert!(has_kept(&messages));
}

#[test]
fn a_max_tokens_in_the_body_that_is_no_positive_whole_number_fails_before_any_request() {
    for bad in [Value::Null, json!("9"), json!(0), json!(1.5)] {
        let claude = Claude::new(json!(9), |_, _| say("hello"));
        let t = app_with(json!({"providers": {"own": {"body": {"max_tokens": bad}}}}), &claude);
        match run(llm::complete(&t.app, hi(), quiet(), Vec::new())) {
            Err(Error::Runtime(why)) => assert_eq!(
                why, "own: max_tokens in the body of the provider is not a positive whole number",
                "{bad}"
            ),
            other => panic!("expected the error for {bad}, got {:?}", other.map(|_| ())),
        }
        assert!(claude.asked.borrow().is_empty(), "{bad}");
    }
}

#[test]
fn the_retry_is_made_once() {
    let claude = Claude::new(json!(9), |_, _| (400, BAD_SIGNATURE.to_string()));
    let t = app_with(json!({}), &claude);
    let result = run(llm::complete(&t.app, with_thinking(), quiet(), Vec::new()));
    assert!(matches!(result, Err(Error::Runtime(_))));
    assert_eq!(claude.posts().len(), 2);
}

#[test]
fn an_unrelated_400_is_not_tried_again_and_keeps_the_thinking() {
    let claude = Claude::new(json!(9), |_, _| (400, "max_tokens: too large".to_string()));
    let t = app_with(json!({}), &claude);
    let messages = with_thinking();
    let result = run(llm::complete(&t.app, messages.clone(), quiet(), Vec::new()));
    assert!(matches!(result, Err(Error::Runtime(why)) if why.contains("max_tokens: too large")));
    assert_eq!(claude.posts().len(), 1);
    assert!(has_kept(&messages));
}

#[test]
fn a_failure_without_kept_content_is_not_tried_again() {
    let claude = Claude::new(json!(9), |_, _| (400, BAD_SIGNATURE.to_string()));
    let t = app_with(json!({}), &claude);
    let result = run(llm::complete(&t.app, hi(), quiet(), Vec::new()));
    assert!(matches!(result, Err(Error::Runtime(_))));
    assert_eq!(claude.posts().len(), 1);
}
