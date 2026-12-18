//! The provider `gemini`: the key header, the list of models and the protocol on a fake
//! transport that answers like the Gemini API.

use std::cell::RefCell;
use std::rc::Rc;

use futures_util::StreamExt;
use futures_util::future::LocalBoxFuture;
use futures_util::{FutureExt, stream};
use serde_json::{Value, json};
use waja_ai::{HttpRequest, HttpResponse, LlmError, Transport};
use waja_ai_replay::chat_text;
use waja_core::boot::Table;
use waja_core::testing::run;
use waja_core::{config, kernel};
use waja_ext::llm::{self, Messages, TextSink};
use waja_util::Error;

use crate::support::{T, start_with};

const TABLE: Table = Table {
    modules: waja_ext::MODULES,
    plugins: waja_plugins::PLUGINS,
};
const BASE: &str = "http://gemini.test/v1beta";
const MIB: usize = 1024 * 1024;

type Answer = Box<dyn Fn(&Value, usize) -> (u16, String)>;

/// The Gemini API on a fake transport: the list of models, and `streamGenerateContent` for the
/// model `a` with the key in `x-goog-api-key` and no `authorization`; anything else is a 401.
/// Keeps every request.
struct Google {
    models: Value,
    answer: Answer,
    asked: RefCell<Vec<HttpRequest>>,
}

impl Google {
    fn new(answer: impl Fn(&Value, usize) -> (u16, String) + 'static) -> Rc<Google> {
        Google::listing(
            json!([
                {"name": "models/b", "supportedGenerationMethods": ["generateContent"]},
                {"name": "models/a", "supportedGenerationMethods": ["generateContent"]},
                {"name": "models/voice", "supportedGenerationMethods": []},
            ]),
            answer,
        )
    }

    fn listing(models: Value, answer: impl Fn(&Value, usize) -> (u16, String) + 'static) -> Rc<Google> {
        Rc::new(Google {
            models,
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
}

fn header(request: &HttpRequest, name: &str) -> Option<String> {
    request
        .headers
        .iter()
        .find(|(have, _)| have.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.clone())
}

impl Transport for Google {
    fn send(&self, request: HttpRequest) -> LocalBoxFuture<'_, Result<HttpResponse, LlmError>> {
        let path = request.url.strip_prefix(BASE).unwrap_or("?").to_string();
        let signed = header(&request, "authorization").is_none()
            && header(&request, "x-goog-api-key").as_deref() == Some("secret");
        let (status, body) = match request.method {
            "GET" if path == "/models?pageSize=1000" => (200, json!({"models": self.models}).to_string()),
            "POST" if signed && path.contains("/models/a:stream") => {
                let body: Value = serde_json::from_slice(request.body.as_deref().unwrap()).unwrap();
                let number = self.asked.borrow().iter().filter(|r| r.method == "POST").count();
                (self.answer)(&body, number)
            }
            _ => (401, "{}".to_string()),
        };
        self.asked.borrow_mut().push(request);
        let body = stream::iter(vec![Ok(body.into_bytes())]).boxed_local();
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

/// A body of `data:` lines for these events, as `alt=sse` sends them.
fn events(events: &[Value]) -> (u16, String) {
    (200, events.iter().map(|e| format!("data: {e}\n\n")).collect())
}

fn say(text: &str) -> (u16, String) {
    events(&[
        json!({"candidates": [{"content": {"role": "model", "parts": [{"text": text}]}}]}),
        json!({"usageMetadata": {"promptTokenCount": 2, "totalTokenCount": 6}}),
    ])
}

fn app_with(config: Value, google: &Rc<Google>) -> T {
    let mut settings = json!({
        "provider": "own",
        "model": "a",
        "providers": {"own": {"url": BASE, "api": "gemini", "key": "secret"}},
    });
    let (Value::Object(base), Value::Object(more)) = (&mut settings, config) else {
        panic!("a config is an object");
    };
    config::merge(base, more);
    let t = start_with(&TABLE, &[], Vec::new(), settings, None);
    llm::set_transport(&t.app, google.clone() as Rc<dyn Transport>);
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

#[test]
fn the_preset_stands_behind_the_users_providers() {
    let google = Google::new(|_, _| say("x"));
    let t = app_with(json!({}), &google);
    let providers = llm::providers(&t.app).unwrap();
    let preset = &providers["gemini"];
    assert_eq!(
        (
            preset.title.as_str(),
            preset.description.as_str(),
            preset.url.as_str(),
            preset.api.as_str(),
            preset.key.as_str()
        ),
        (
            "Google Gemini",
            "Gemini models, Google AI Studio API",
            "https://generativelanguage.googleapis.com/v1beta",
            "gemini",
            "$GEMINI_API_KEY"
        )
    );
    assert!(preset.headers.is_empty());
    assert!(preset.body.is_empty()); // the reasoning entry of the original is left out
}

#[test]
fn the_key_goes_in_x_goog_api_key_and_in_no_url() {
    let google = Google::new(|_, _| say("hello"));
    let t = app_with(json!({}), &google);
    let (provider, _) = llm::current(&t.app).unwrap();
    run(llm::models(&t.app, &provider)).unwrap();
    run(llm::complete(&t.app, hi(), quiet(), Vec::new())).unwrap();
    let asked = google.asked.borrow();
    assert_eq!(asked.len(), 2);
    for request in asked.iter() {
        assert_eq!(
            header(request, "x-goog-api-key").as_deref(),
            Some("secret"),
            "{}",
            request.url
        );
        assert_eq!(header(request, "authorization"), None);
        assert!(!request.url.contains("secret"), "{}", request.url);
        assert!(!request.url.contains("key="), "{}", request.url);
    }
    assert_eq!(asked[1].url, format!("{BASE}/models/a:streamGenerateContent?alt=sse"));
    assert_eq!(
        llm::auth(&t.app, &provider).unwrap().into_iter().collect::<Vec<_>>(),
        [("x-goog-api-key".to_string(), "secret".to_string())]
    );
}

#[test]
fn an_empty_key_sends_no_key_header() {
    let google = Google::new(|_, _| say("hello"));
    let t = app_with(json!({"providers": {"own": {"key": ""}}}), &google);
    let (provider, _) = llm::current(&t.app).unwrap();
    assert!(llm::auth(&t.app, &provider).unwrap().is_empty());
}

#[test]
fn a_reply_is_read_from_the_stream_and_its_usage_kept() {
    let google = Google::new(|_, _| say("hello"));
    let t = app_with(
        json!({"providers": {"own": {"body": {"generationConfig": {"temperature": 0.5}}}}}),
        &google,
    );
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
    assert_eq!(
        google.posts()[0],
        json!({
            "contents": [{"role": "user", "parts": [{"text": "hi"}]}],
            "systemInstruction": {"parts": [{"text": "be brief"}]},
            "generationConfig": {"temperature": 0.5},
        })
    );
}

#[test]
fn a_blocked_prompt_comes_out_as_an_error() {
    let google = Google::new(|_, _| events(&[json!({"promptFeedback": {"blockReason": "SAFETY"}})]));
    let t = app_with(json!({}), &google);
    let error = run(llm::complete(&t.app, hi(), quiet(), Vec::new())).unwrap_err();
    assert!(
        matches!(&error, Error::Runtime(text) if text == "own turned the request down: SAFETY"),
        "{error:?}"
    );
}

#[test]
fn only_models_that_generate_content_are_listed() {
    let google = Google::listing(
        json!([
            {"name": "models/zeta", "supportedGenerationMethods": ["countTokens", "generateContent"]},
            {"name": "models/embed", "supportedGenerationMethods": ["embedContent"]},
            {"name": "models/none"},
            {"name": "models/odd", "supportedGenerationMethods": "generateContent"},
            {"name": "models/alpha", "supportedGenerationMethods": ["generateContent"]},
            {"name": "bare", "supportedGenerationMethods": ["generateContent"]},
            {"supportedGenerationMethods": ["generateContent"]},
            "x",
        ]),
        |_, _| say("x"),
    );
    let t = app_with(json!({}), &google);
    let (provider, _) = llm::current(&t.app).unwrap();
    assert_eq!(run(llm::models(&t.app, &provider)).unwrap(), ["alpha", "bare", "zeta"]);
    let asked = google.asked.borrow();
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].url, format!("{BASE}/models?pageSize=1000"));
    assert_eq!(asked[0].method, "GET");
}

#[test]
fn an_answer_without_models_is_an_error() {
    let google = Google::listing(json!(5), |_, _| say("x"));
    let t = app_with(json!({}), &google);
    let (provider, _) = llm::current(&t.app).unwrap();
    let error = run(llm::models(&t.app, &provider)).unwrap_err();
    assert!(
        matches!(&error, Error::Runtime(text) if text == "own listed no models"),
        "{error:?}"
    );
}

/// Answers every request with one body.
struct Plain(String, RefCell<Vec<HttpRequest>>);

impl Transport for Plain {
    fn send(&self, request: HttpRequest) -> LocalBoxFuture<'_, Result<HttpResponse, LlmError>> {
        self.1.borrow_mut().push(request);
        let body = stream::iter(vec![Ok(self.0.clone().into_bytes())]).boxed_local();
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
fn a_provider_of_another_api_is_not_touched() {
    let google = Google::new(|_, _| say("hello"));
    let t = app_with(
        json!({"provider": "plain", "providers": {
            "plain": {"url": BASE, "key": "secret"},
            "claude": {"url": BASE, "key": "other", "api": "anthropic"},
        }}),
        &google,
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
        assert_eq!(header(request, "x-goog-api-key"), None);
    }
    let providers = llm::providers(&t.app).unwrap();
    let claude = llm::auth(&t.app, &providers["claude"]).unwrap();
    assert_eq!(
        claude.into_iter().collect::<Vec<_>>(),
        [("x-api-key".to_string(), "other".to_string())]
    );
}

#[test]
fn the_models_of_chat_and_of_anthropic_are_still_read_through_json() {
    let google = Google::new(|_, _| say("x"));
    let t = app_with(json!({"providers": {"plain": {"url": BASE, "key": "k"}}}), &google);
    let plain = llm::providers(&t.app).unwrap()["plain"].clone();
    let transport = Rc::new(Plain(
        json!({"data": [{"id": "y"}, {"id": "x"}, {"nothing": 1}]}).to_string(),
        RefCell::default(),
    ));
    llm::set_transport(&t.app, transport.clone() as Rc<dyn Transport>);
    assert_eq!(run(llm::models(&t.app, &plain)).unwrap(), ["x", "y"]);
    let claude = json!({"providers": {"claude": {"url": BASE, "key": "k", "api": "anthropic"}}});
    let t = app_with(claude, &google);
    let claude = llm::providers(&t.app).unwrap()["claude"].clone();
    let transport = Rc::new(Plain(
        json!({"data": [{"id": "d"}, {"id": "c"}]}).to_string(),
        RefCell::default(),
    ));
    llm::set_transport(&t.app, transport.clone() as Rc<dyn Transport>);
    assert_eq!(run(llm::models(&t.app, &claude)).unwrap(), ["c", "d"]);
    assert_eq!(transport.1.borrow()[0].url, format!("{BASE}/models?limit=1000"));
    // an answer that is no JSON is an error, and one without `data` still says so
    let broken = Rc::new(Plain("<html>".into(), RefCell::default()));
    llm::set_transport(&t.app, broken as Rc<dyn Transport>);
    assert!(run(llm::models(&t.app, &claude)).is_err());
}

fn response(body: waja_ai::Body) -> HttpResponse {
    HttpResponse {
        status: 200,
        headers: Vec::new(),
        body,
    }
}

#[test]
fn json_reads_a_body_up_to_16_mib_and_refuses_more() {
    let google = Google::new(|_, _| say("x"));
    let t = app_with(json!({}), &google);
    let (provider, _) = llm::current(&t.app).unwrap();
    // a body in chunks, 16 MiB exactly: `[`, white space, `]`
    let mut chunks: Vec<Vec<u8>> = vec![b"[".to_vec()];
    chunks.extend((0..15).map(|_| vec![b' '; MIB]));
    chunks.push([vec![b' '; MIB - 3], b"1]".to_vec()].concat());
    assert_eq!(chunks.iter().map(Vec::len).sum::<usize>(), 16 * MIB);
    let body = stream::iter(chunks.into_iter().map(Ok)).boxed_local();
    assert_eq!(run(llm::json(&t.app, &provider, response(body))).unwrap(), json!([1]));
    // one byte more
    let mut chunks: Vec<Vec<u8>> = vec![b"[".to_vec()];
    chunks.extend((0..15).map(|_| vec![b' '; MIB]));
    chunks.push([vec![b' '; MIB - 2], b"1]".to_vec()].concat());
    let body = stream::iter(chunks.into_iter().map(Ok)).boxed_local();
    let error = run(llm::json(&t.app, &provider, response(body))).unwrap_err();
    assert!(
        matches!(&error, Error::Runtime(text) if text == "own: the answer is larger than 16 MiB"),
        "{error:?}"
    );
    // a body that never ends is cut off at the limit
    let endless = stream::repeat_with(|| Ok(vec![b' '; MIB])).boxed_local();
    let error = run(llm::json(&t.app, &provider, response(endless))).unwrap_err();
    assert!(
        matches!(&error, Error::Runtime(text) if text.ends_with("larger than 16 MiB")),
        "{error:?}"
    );
}

#[test]
fn json_parses_and_fails_on_what_is_no_json_and_stops_when_cancelled() {
    let google = Google::new(|_, _| say("x"));
    let t = app_with(json!({}), &google);
    let (provider, _) = llm::current(&t.app).unwrap();
    let parts = vec![Ok(b"{\"a\": [1,".to_vec()), Ok(b" 2]}".to_vec())];
    let body = stream::iter(parts).boxed_local();
    assert_eq!(
        run(llm::json(&t.app, &provider, response(body))).unwrap(),
        json!({"a": [1, 2]})
    );
    let body = stream::iter(vec![Ok(b"nope".to_vec())]).boxed_local();
    assert!(run(llm::json(&t.app, &provider, response(body))).is_err());
    kernel::cancel(&t.app).cancel();
    let body = stream::pending().boxed_local();
    let error = run(llm::json(&t.app, &provider, response(body))).unwrap_err();
    assert!(matches!(error, Error::Interrupted { .. }), "{error:?}");
}

#[test]
fn test_gemini_takes_its_key_in_its_own_header_and_gets_what_it_signed_back() {
    // the port of test_llm.py:419; the fake server is `Google` above (test_llm.py:142): a signed
    // function call first, then text once the result is there
    let google = Google::new(|_, number| {
        let candidate = |parts: Value| json!({"candidates": [{"content": {"role": "model", "parts": parts}}]});
        let mut chunks = vec![
            candidate(json!([{"text": "\nhe"}])),
            candidate(json!([{"text": "llo"}])),
        ];
        if number == 0 {
            chunks = vec![candidate(
                json!([{"functionCall": {"name": "terminal", "args": {"command": "ls"}}, "thoughtSignature": "s"}]),
            )];
        }
        chunks.push(
            json!({"usageMetadata": {"promptTokenCount": 5, "cachedContentTokenCount": 3, "totalTokenCount": 9}}),
        );
        events(&chunks)
    });
    // test_llm.py:420-421: a provider of its own, with the key
    let t = app_with(json!({}), &google);
    // test_llm.py:422: the tool
    let tools = vec![json!({"type": "function", "function": {"name": "terminal", "parameters": {"type": "object"}}})];
    // test_llm.py:423: the models, those that write text
    let (provider, _) = llm::current(&t.app).unwrap();
    assert_eq!(run(llm::models(&t.app, &provider)).unwrap(), ["a", "b"]);
    // test_llm.py:424-425: the first reply
    let messages = conversation(&[
        json!({"role": "system", "content": "be brief"}),
        json!({"role": "user", "content": "hi"}),
    ]);
    let reply = run(llm::complete(&t.app, messages.clone(), None, tools.clone())).unwrap();
    messages.borrow_mut().push(reply);
    // test_llm.py:426-428: what the model signed is kept with the reply
    let call = json!({"id": "call_1", "type": "function", "function": {"name": "terminal", "arguments": "{\"command\": \"ls\"}"}});
    let came = json!([{"functionCall": {"name": "terminal", "args": {"command": "ls"}}, "thoughtSignature": "s"}]);
    assert_eq!(
        Value::Object(messages.borrow().last().unwrap().clone()),
        json!({"role": "assistant", "content": "", "tool_calls": [call], "_extras": {"gemini.parts": came}})
    );
    // test_llm.py:429-430: the result of the tool and a picture
    let picture = json!({"type": "image_url", "image_url": {"url": "data:image/png;base64,eA=="}});
    for next in [
        json!({"role": "tool", "tool_call_id": "call_1", "content": "done"}),
        json!({"role": "user", "content": [picture]}),
    ] {
        messages.borrow_mut().push(next.as_object().unwrap().clone());
    }
    // test_llm.py:431-432: the second reply
    let reply = run(llm::complete(&t.app, messages.clone(), quiet(), tools)).unwrap();
    assert_eq!(Value::Object(reply), json!({"role": "assistant", "content": "hello"}));
    // test_llm.py:433-434: the usage
    assert_eq!(
        Value::Object(llm::usage(&t.app)),
        json!({"prompt_tokens": 5, "completion_tokens": 4, "total_tokens": 9, "prompt_tokens_details": {"cached_tokens": 3}})
    );
    // test_llm.py:435-438: the first request
    let posts = google.posts();
    assert_eq!(posts.len(), 2);
    let (first, second) = (&posts[0], &posts[1]);
    assert_eq!(first["systemInstruction"], json!({"parts": [{"text": "be brief"}]}));
    let declared = json!([{"name": "terminal", "description": "", "parametersJsonSchema": {"type": "object"}}]);
    assert_eq!(first["tools"], json!([{"functionDeclarations": declared}]));
    assert_eq!(first["contents"], json!([{"role": "user", "parts": [{"text": "hi"}]}]));
    // test_llm.py:439-441: the second request, what was signed goes back as it came
    let result = json!({"functionResponse": {"name": "terminal", "response": {"output": "done"}}});
    let image = json!({"inlineData": {"mimeType": "image/png", "data": "eA=="}});
    assert_eq!(
        second["contents"].as_array().unwrap()[1..],
        [
            json!({"role": "model", "parts": came}),
            json!({"role": "user", "parts": [result, image]})
        ]
    );
    // test_llm.py:147-148: the key in the header of its own, never as a bearer token
    for request in google.asked.borrow().iter() {
        assert_eq!(header(request, "authorization"), None);
        assert_eq!(header(request, "x-goog-api-key").as_deref(), Some("secret"));
    }
}
