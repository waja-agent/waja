use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;
use std::time::Duration;

use futures_util::future::LocalBoxFuture;
use serde_json::{Value, json};
use waja_ai::{HttpRequest, HttpResponse, LlmError, Message, Transport};
use waja_ai_replay::{CassetteTransport, Recorded, Reply, chat_text, script, sse, status};
use waja_core::boot::Table;
use waja_core::hooks::Setup;
use waja_core::testing::run;
use waja_core::{App, config, kernel};
use waja_ext::llm::{self, Messages, Provider, TextSink};
use waja_util::{Error, Result};

use crate::support::{self, T, URL, run_paused, start};

fn object(value: Value) -> serde_json::Map<String, Value> {
    match value {
        Value::Object(map) => map,
        other => panic!("not an object: {other}"),
    }
}

fn conversation(messages: &[Value]) -> Messages {
    Rc::new(RefCell::new(messages.iter().cloned().map(object).collect()))
}

fn hello() -> Messages {
    conversation(&[json!({"role": "user", "content": "hello"})])
}

/// A sink that keeps every piece.
fn collect() -> (TextSink, Rc<RefCell<Vec<String>>>) {
    let pieces: Rc<RefCell<Vec<String>>> = Rc::default();
    let kept = pieces.clone();
    (
        Rc::new(move |text: &str| kept.borrow_mut().push(text.to_string())),
        pieces,
    )
}

fn header<'a>(request: &'a Recorded, name: &str) -> Option<&'a str> {
    request
        .headers
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.as_str())
}

fn set_model(app: &App, model: &Rc<CassetteTransport>) {
    llm::set_transport(app, model.clone() as Rc<dyn Transport>);
}

fn shout() -> Value {
    json!({"type": "function", "function": {"name": "shout", "description": "Say it loud", "parameters": {"type": "object"}}})
}

/// A reply that streams `pieces`, one event each.
fn pieces(pieces: &[&str]) -> Reply {
    let events: Vec<Value> = pieces
        .iter()
        .map(|piece| json!({"choices": [{"delta": {"content": piece}}]}))
        .collect();
    sse(&events)
}

#[test]
fn conversation_with_a_model() {
    let t = start(Vec::new(), json!({"model": "a"}), None);
    let app = &t.app;
    config::forget(app, &["providers", "test", "key"]).unwrap();
    let (provider, model) = llm::current(app).unwrap();
    assert_eq!((provider.key.as_str(), model.as_str()), ("$TEST_API_KEY", "a"));

    let models = r#"{"data": [{"id": "b"}, {"id": "a"}]}"#;
    let mut cassette = script("GET", "http://model.test/v1/models", vec![status(200, models)]);
    let replies = vec![
        status(401, "wrong key"),
        pieces(&["he", "llo"]),
        status(503, "overloaded"),
        status(503, "overloaded"),
        status(503, "overloaded"),
        pieces(&["he", "llo"]),
    ];
    cassette.interactions.extend(script("POST", URL, replies).interactions);
    let server = Rc::new(CassetteTransport::new(cassette));
    set_model(app, &server);

    run_paused(async {
        assert_eq!(llm::models(app, &provider).await.unwrap(), ["a", "b"]);
        match llm::complete(app, hello(), None, Vec::new()).await {
            Err(Error::Runtime(message)) => assert_eq!(message, "test answered 401: wrong key"),
            other => panic!("expected the provider's refusal, got {:?}", other.map(|_| ())),
        }
        assert_eq!(header(&server.requests()[1], "authorization"), None);

        app.set_env("TEST_API_KEY", Some("secret"));
        let (sink, said) = collect();
        let extras = json!({"role": "user", "content": "hello", "_extras": {"test.note": 1}});
        let reply = llm::complete(app, conversation(&[extras]), Some(sink), Vec::new())
            .await
            .unwrap();
        assert_eq!(reply, object(json!({"role": "assistant", "content": "hello"})));
        assert_eq!(*said.borrow(), ["he", "llo"]);
        let sent = server.requests()[2].clone();
        assert_eq!(header(&sent, "authorization"), Some("Bearer secret"));
        // what extensions keep in a message is not sent
        assert_eq!(
            sent.body.unwrap()["messages"],
            json!([{"role": "user", "content": "hello"}])
        );

        // unavailable: tried again at once, then at the pace of WAITS, and said once
        let reply = llm::complete(app, hello(), Some(collect().0), Vec::new())
            .await
            .unwrap();
        assert_eq!(reply["content"], "hello");
    });
    server.assert_exhausted();
    let said = "test answered 503: overloaded. Trying again until it answers; Ctrl+C stops.\n";
    assert_eq!(t.world.out.text(), said);
}

#[test]
fn closest_config_wins_key_by_key_and_is_the_one_saved_to() {
    let t = start(Vec::new(), json!({"providers": {"far": {"url": "u"}}}), None);
    let key = object(json!({"providers": {"far": {"key": "$K"}}}));
    config::save(&t.app, key, true).unwrap();
    let providers = llm::providers(&t.app).unwrap();
    assert_eq!(
        (providers["far"].url.as_str(), providers["far"].key.as_str()),
        ("u", "$K")
    );
    assert_eq!(providers["openrouter"].key, "$OPENROUTER_API_KEY"); // a bundled preset
}

#[test]
fn settings_are_the_process_own_until_it_starts_again() {
    let t = start(Vec::new(), json!({}), None);
    config::save(&t.app, object(json!({"model": "mine"})), true).unwrap();
    let file = t.app.home().join("config.json");
    let mut saved: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    saved["model"] = json!("theirs"); // another process saves
    std::fs::write(&file, saved.to_string()).unwrap();
    assert_eq!(llm::current(&t.app).unwrap().1, "mine");
    let table = Table {
        modules: waja_ext::MODULES,
        plugins: &[],
    };
    let t = support::again(t, &table, &[], vec![chat_text("hi")]);
    assert_eq!(llm::current(&t.app).unwrap().1, "theirs");
    let reply = run(llm::complete(&t.app, hello(), Some(collect().0), Vec::new())).unwrap();
    assert_eq!(reply["content"], "hi"); // the new process has the new model
}

#[test]
fn presets_stand_behind_the_users_providers() {
    let t = start(Vec::new(), json!({"providers": {"x": {"url": "http://b"}}}), None);
    llm::add_preset(&t.app, "x", object(json!({"url": "http://a", "title": "Ex"})));
    llm::add_preset(&t.app, "y", object(json!({"url": "http://y"})));
    let providers = llm::providers(&t.app).unwrap();
    assert_eq!(
        (providers["x"].url.as_str(), providers["x"].title.as_str()),
        ("http://b", "Ex")
    );
    assert_eq!(providers["y"].url, "http://y");
}

#[test]
fn the_key_defaults_to_the_provider_name() {
    let t = start(Vec::new(), json!({}), None);
    let providers = llm::providers(&t.app).unwrap();
    assert_eq!(providers["waja-go"].key, "$WAJA_GO_API_KEY");
    assert_eq!(providers["waja-go"].title, "Waja Go");
    assert_eq!(providers["test"].title, "test");
    assert_eq!(providers["test"].api, "chat");
    assert_eq!(providers["litellm"].keep, ["thinking_blocks", "reasoning_content"]);
    assert_eq!(providers["litellm"].cache, "cache_control");
    assert_eq!(providers["litellm"].placement.as_deref(), Some("first"));
    assert_eq!(providers["ollama"].key, "");
    assert_eq!(providers["ollama"].ask, ["url"]);
}

#[test]
fn a_provider_row_that_is_no_object_is_skipped_and_a_missing_url_is_empty() {
    let t = start(Vec::new(), json!({"providers": {"bad": 5, "bare": {}}}), None);
    let providers = llm::providers(&t.app).unwrap();
    assert!(!providers.contains_key("bad"));
    assert_eq!(providers["bare"].url, "");
}

#[test]
fn no_model_set_is_said() {
    for config in [json!({"model": ""}), json!({"provider": "nobody"})] {
        let t = start(Vec::new(), config, None);
        match llm::current(&t.app) {
            Err(Error::Runtime(message)) => assert_eq!(message, "No model is set. Run /model to choose one."),
            other => panic!("expected no model, got {:?}", other.map(|_| ())),
        }
    }
}

#[test]
fn the_basic_presets_ask_at_their_own_address() {
    let presets = [
        ("litellm", "http://localhost:4000/v1"),
        ("openai", "https://api.openai.com/v1"),
        ("openrouter", "https://openrouter.ai/api/v1"),
        ("ollama", "http://localhost:11434/v1"),
        ("lmstudio", "http://localhost:1234/v1"),
        ("llamacpp", "http://localhost:8080/v1"),
        ("vllm", "http://localhost:8000/v1"),
        ("custom", "http://own.test/v1"),
    ];
    for (name, url) in presets {
        let config = json!({"provider": name, "model": "m", "providers": {"custom": {"url": "http://own.test/v1"}}});
        let t = start(Vec::new(), config, None);
        t.app.set_env("OPENAI_API_KEY", Some("test-openai"));
        let model = Rc::new(CassetteTransport::new(script(
            "POST",
            &format!("{url}/chat/completions"),
            vec![chat_text("hi")],
        )));
        set_model(&t.app, &model);
        let reply = run(llm::complete(&t.app, hello(), Some(collect().0), Vec::new())).unwrap();
        assert_eq!(reply["content"], "hi", "{name}");
        let sent = &model.requests()[0];
        let authorization = header(sent, "authorization");
        match name {
            "openai" => assert_eq!(authorization, Some("Bearer test-openai")),
            _ => assert_eq!(authorization, None, "{name}"),
        }
        assert_eq!(header(sent, "http-referer"), None);
        assert_eq!(header(sent, "x-title"), None);
    }
}

#[test]
fn a_request_carries_the_expected_headers() {
    let config = json!({"providers": {"test": {"headers": {"x-session": "$WAJA_SESSION"}}}});
    let t = start(vec![chat_text("hi")], config, None);
    t.app.set_env("WAJA_SESSION", Some("s1"));
    run(llm::complete(&t.app, hello(), Some(collect().0), Vec::new())).unwrap();
    let sent = &t.model.requests()[0];
    assert_eq!(sent.method, "POST");
    assert_eq!(header(sent, "user-agent"), Some("waja/0.0.0-test"));
    assert_eq!(header(sent, "authorization"), Some("Bearer k"));
    assert_eq!(header(sent, "content-type"), Some("application/json"));
    assert_eq!(header(sent, "x-session"), Some("s1"));
    let body = sent.body.as_ref().unwrap();
    assert_eq!((&body["model"], &body["stream"]), (&json!("m"), &json!(true)));
}

#[test]
fn the_reply_is_written_when_nobody_takes_it_and_its_usage_is_kept() {
    let events = [
        json!({"choices": [{"delta": {"content": "he"}}]}),
        json!({"choices": [{"delta": {"content": "llo"}}]}),
        json!({"choices": [], "usage": {"prompt_tokens": 3, "completion_tokens": 2, "total_tokens": 5}}),
    ];
    let t = start(vec![sse(&events), chat_text("again")], json!({}), None);
    run(llm::complete(&t.app, hello(), None, Vec::new())).unwrap();
    assert_eq!(t.world.out.text(), "hello");
    assert_eq!(llm::usage(&t.app)["total_tokens"], 5);
    run(llm::complete(&t.app, hello(), Some(collect().0), Vec::new())).unwrap();
    assert!(llm::usage(&t.app).is_empty(), "the usage is of the last reply");
}

#[test]
fn a_429_is_tried_again_and_said_once() {
    let replies = vec![status(429, "busy"), status(429, "busy"), chat_text("hi")];
    let t = start(replies, json!({}), None);
    let waited = run_paused(async {
        let began = tokio::time::Instant::now();
        let reply = llm::complete(&t.app, hello(), Some(collect().0), Vec::new())
            .await
            .unwrap();
        assert_eq!(reply["content"], "hi");
        began.elapsed()
    });
    let out = t.world.out.text();
    assert_eq!(
        out.matches("Trying again until it answers; Ctrl+C stops.").count(),
        1,
        "{out}"
    );
    assert!(out.starts_with("test answered 429: busy. Trying again"), "{out}");
    assert!(waited >= Duration::from_secs(54), "{waited:?}");
    assert!(waited <= Duration::from_secs(66), "{waited:?}");
    assert_eq!(llm::last_status(&t.app), None, "the last request did not fail");
}

#[derive(Default)]
struct Waits(RefCell<Vec<String>>);

fn note_waits(setup: &mut Setup) -> Result<()> {
    setup.after(&llm::WAITING, 0, |app, call| {
        app.state::<Waits>().0.borrow_mut().push(call.args.clone());
        Ok(())
    });
    Ok(())
}

#[test]
fn a_hook_is_told_why_waja_waits() {
    let replies = vec![status(503, "down"), status(429, "busy"), chat_text("hi")];
    let t = start(replies, json!({}), Some(note_waits));
    run_paused(llm::complete(&t.app, hello(), Some(collect().0), Vec::new())).unwrap();
    assert_eq!(*t.app.state::<Waits>().0.borrow(), ["test answered 429: busy"]);
}

#[test]
fn retry_after_is_respected() {
    let mut busy = status(429, "busy");
    busy.headers.insert("retry-after".to_string(), "120".to_string());
    let t = start(vec![busy.clone(), busy, chat_text("hi")], json!({}), None);
    let waited = run_paused(async {
        let began = tokio::time::Instant::now();
        llm::complete(&t.app, hello(), Some(collect().0), Vec::new())
            .await
            .unwrap();
        began.elapsed()
    });
    assert!(waited >= Duration::from_secs(108), "{waited:?}");
    assert!(waited <= Duration::from_secs(132), "{waited:?}");
}

#[test]
fn pace_waits_as_waits_say() {
    let t = start(Vec::new(), json!({}), None);
    assert_eq!(llm::WAITS, [(0, 60), (900, 300), (7200, 900)]);
    assert_eq!(llm::pace(&t.app, 1, Duration::from_secs(5000)), Duration::ZERO);
    for (since, wait) in [(0, 60.0), (899, 60.0), (900, 300.0), (7200, 900.0)] {
        let paced = llm::pace(&t.app, 2, Duration::from_secs(since)).as_secs_f64();
        assert!((wait * 0.9..=wait * 1.1).contains(&paced), "{since}: {paced}");
    }
}

#[test]
fn a_400_is_not_tried_again() {
    let t = start(vec![status(400, "bad")], json!({}), None);
    match run(llm::complete(&t.app, hello(), Some(collect().0), Vec::new())) {
        Err(Error::Runtime(message)) => assert_eq!(message, "test answered 400: bad"),
        other => panic!("expected the refusal, got {:?}", other.map(|_| ())),
    }
    assert_eq!(t.model.requests().len(), 1);
    assert_eq!(llm::last_status(&t.app), Some(400));
    assert_eq!(t.world.out.text(), "");
}

#[derive(Default)]
struct Calls(Cell<u32>);

fn count_calls(setup: &mut Setup) -> Result<()> {
    setup.after(&llm::CALLING, 0, |app, _| {
        let calls = app.state::<Calls>();
        calls.0.set(calls.0.get() + 1);
        Ok(())
    });
    Ok(())
}

#[test]
fn a_model_that_turns_tools_down_gets_them_in_text() {
    let replies = vec![
        status(400, "tools are not supported"),
        chat_text("<tool_call>{\"name\":\"shout\",\"arguments\":{}}</tool_call>"),
        chat_text("ok"),
    ];
    let t = start(replies, json!({}), Some(count_calls));
    let (sink, said) = collect();
    let reply = run(llm::complete(&t.app, hello(), Some(sink.clone()), vec![shout()])).unwrap();
    let calls = reply["tool_calls"].as_array().unwrap();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0]["function"]["name"], "shout");
    assert!(said.borrow().is_empty(), "the call is not shown: {:?}", said.borrow());
    assert!(t.app.state::<Calls>().0.get() > 0);

    let requests = t.model.requests();
    let first = requests[0].body.as_ref().unwrap();
    assert!(first.get("tools").is_some());
    let second = requests[1].body.as_ref().unwrap();
    assert!(second.get("tools").is_none());
    assert_eq!(second["messages"][0]["role"], "system");
    assert!(second["messages"][0]["content"].as_str().unwrap().contains("<tools>"));

    let reply = run(llm::complete(&t.app, hello(), Some(sink), vec![shout()])).unwrap();
    assert_eq!(reply["content"], "ok");
    let requests = t.model.requests();
    assert_eq!(requests.len(), 3, "sent as text at once");
    assert!(requests[2].body.as_ref().unwrap().get("tools").is_none());
    t.model.assert_exhausted();
}

#[test]
fn tools_as_text_from_the_start_when_the_config_says_so() {
    let t = start(vec![chat_text("ok")], json!({"tools": "text"}), None);
    run(llm::complete(&t.app, hello(), Some(collect().0), vec![shout()])).unwrap();
    let body = t.model.requests()[0].body.clone().unwrap();
    assert!(body.get("tools").is_none());
    assert!(body["messages"][0]["content"].as_str().unwrap().contains("<tools>"));
}

#[test]
fn an_unknown_api_is_named() {
    let t = start(Vec::new(), json!({"providers": {"test": {"api": "smoke"}}}), None);
    match run(llm::complete(&t.app, hello(), Some(collect().0), Vec::new())) {
        Err(Error::Lookup(message)) => assert_eq!(message, "Unknown API: smoke"),
        other => panic!("expected an unknown API, got {:?}", other.map(|_| ())),
    }
}

fn echo(app: &App, exchange: llm::Exchange) -> LocalBoxFuture<'_, Result<Message>> {
    Box::pin(async move {
        let _ = app;
        let last = exchange.messages.borrow().last().cloned().unwrap_or_default();
        (exchange.on_text)(last["content"].as_str().unwrap_or_default());
        Ok(object(
            json!({"role": "assistant", "content": format!("{} via {}", last["content"], exchange.model)}),
        ))
    })
}

#[test]
fn an_added_api_takes_the_exchange() {
    let t = start(Vec::new(), json!({"providers": {"test": {"api": "echo"}}}), None);
    llm::add_api(&t.app, "echo", echo);
    let (sink, said) = collect();
    let reply = run(llm::complete(&t.app, hello(), Some(sink), Vec::new())).unwrap();
    assert_eq!(reply["content"], "\"hello\" via m");
    assert_eq!(*said.borrow(), ["hello"]);
}

/// Keeps the content of every reply `COMPLETE` returns.
#[derive(Default)]
struct Replies(RefCell<Vec<String>>);

fn read_replies(setup: &mut Setup) -> Result<()> {
    setup.after_async(&llm::COMPLETE, 0, |app, call| {
        Box::pin(async move {
            if let Some(reply) = &call.result {
                let text = reply["content"].as_str().unwrap_or_default().to_string();
                app.state::<Replies>().0.borrow_mut().push(text);
            }
            Ok(())
        })
    });
    Ok(())
}

#[test]
fn a_hook_on_complete_reads_the_reply() {
    let t = start(vec![chat_text("hi")], json!({}), Some(read_replies));
    run(llm::complete(&t.app, hello(), Some(collect().0), Vec::new())).unwrap();
    assert_eq!(*t.app.state::<Replies>().0.borrow(), ["hi"]);
}

/// A model that never answers.
struct Silent;

impl Transport for Silent {
    fn send(&self, _: HttpRequest) -> LocalBoxFuture<'_, std::result::Result<HttpResponse, LlmError>> {
        Box::pin(futures_util::future::pending())
    }
}

#[test]
fn an_interrupt_during_a_request_ends_it() {
    let t = start(Vec::new(), json!({}), None);
    llm::set_transport(&t.app, Rc::new(Silent));
    let app = &t.app;
    let ended = run(async {
        let asked = llm::complete(app, hello(), Some(collect().0), Vec::new());
        let stop = async {
            tokio::task::yield_now().await;
            kernel::cancel(app).cancel();
        };
        tokio::join!(asked, stop).0
    });
    assert!(
        matches!(ended, Err(Error::Interrupted { .. })),
        "{:?}",
        ended.map(|_| ())
    );
}

#[test]
fn an_interrupt_while_waiting_to_try_again_ends_it() {
    let t = start(vec![status(503, "down"), status(503, "down")], json!({}), None);
    let app = &t.app;
    let ended = run_paused(async {
        let asked = llm::complete(app, hello(), Some(collect().0), Vec::new());
        let stop = async {
            tokio::time::sleep(Duration::from_secs(30)).await;
            kernel::cancel(app).cancel();
        };
        tokio::join!(asked, stop).0
    });
    assert!(
        matches!(ended, Err(Error::Interrupted { .. })),
        "{:?}",
        ended.map(|_| ())
    );
    assert_eq!(t.model.requests().len(), 2);
}

#[test]
fn a_reply_that_broke_off_is_not_tried_again() {
    let mut broken = pieces(&["he", "llo"]);
    broken.cut = Some(broken.body.find("llo").unwrap());
    let t = start(vec![broken], json!({}), None);
    let (sink, said) = collect();
    let ended = run(llm::complete(&t.app, hello(), Some(sink), Vec::new()));
    assert!(matches!(ended, Err(Error::Unavailable(_))), "{:?}", ended.map(|_| ()));
    assert_eq!(*said.borrow(), ["he"]);
    assert_eq!(t.model.requests().len(), 1);
}

#[test]
fn models_are_listed_sorted() {
    let t = start(Vec::new(), json!({}), None);
    let models = r#"{"data": [{"id": "b"}, {"id": "a"}]}"#;
    let server = Rc::new(CassetteTransport::new(script(
        "GET",
        "http://model.test/v1/models",
        vec![status(200, models)],
    )));
    set_model(&t.app, &server);
    let provider = llm::current(&t.app).unwrap().0;
    assert_eq!(run(llm::models(&t.app, &provider)).unwrap(), ["a", "b"]);
    let sent = &server.requests()[0];
    assert_eq!((sent.method.as_str(), sent.body.clone()), ("GET", None));
}

#[test]
fn a_fetch_hook_can_answer_in_place_of_the_provider() {
    fn answer(setup: &mut Setup) -> Result<()> {
        setup.before(&llm::FETCH, 0, |_, call| {
            let body = futures_util::stream::iter([Ok(br#"{"data": [{"id": "z"}]}"#.to_vec())]);
            call.result = Some(Some(HttpResponse {
                status: 200,
                headers: Vec::new(),
                body: Box::pin(body),
            }));
            Ok(())
        });
        Ok(())
    }
    let t: T = start(Vec::new(), json!({}), Some(answer));
    let provider = Provider {
        name: "own".into(),
        url: "http://own.test".into(),
        ..Provider::default()
    };
    assert_eq!(run(llm::models(&t.app, &provider)).unwrap(), ["z"]);
    assert!(t.model.requests().is_empty());
    let auth = llm::auth(&t.app, &provider).unwrap();
    assert_eq!(auth, BTreeMap::new(), "no key, no header");
}

fn note_calls(setup: &mut Setup) -> Result<()> {
    setup.before(&llm::CALLING, 0, |app, _| waja_core::ui::write(app, "calling noted"));
    Ok(())
}

#[test]
fn again_starts_a_new_app_with_the_same_extra_setup() {
    let t = start(Vec::new(), json!({}), Some(note_calls));
    llm::calling(&t.app).unwrap();
    assert_eq!(t.world.out.take(), "calling noted\n");
    let first = t.app.clone();
    let table = Table {
        modules: waja_ext::MODULES,
        plugins: &[],
    };
    let t = support::again(t, &table, &[], Vec::new());
    assert!(!Rc::ptr_eq(&first, &t.app));
    assert_eq!(first.home(), t.app.home());
    llm::calling(&t.app).unwrap();
    assert_eq!(t.world.out.take(), "calling noted\n");
}

#[test]
fn a_provider_prints_without_its_key_or_header_values() {
    let provider = Provider {
        name: "own".into(),
        url: "http://own.test".into(),
        key: "sk-very-secret".into(),
        headers: BTreeMap::from([("x-token".to_string(), "header-secret".to_string())]),
        ..Provider::default()
    };
    let shown = format!("{provider:?} {provider:#?}");
    assert!(!shown.contains("sk-very-secret") && !shown.contains("header-secret"));
    assert!(shown.contains("own") && shown.contains("http://own.test") && shown.contains("REDACTED"));
}

#[test]
fn a_fetch_hook_that_answers_leaves_no_status_of_an_earlier_request() {
    fn answer(setup: &mut Setup) -> Result<()> {
        setup.before(&llm::FETCH, 0, |_, call| {
            if call.args.path == "/answered" {
                call.result = Some(Some(HttpResponse {
                    status: 200,
                    headers: Vec::new(),
                    body: Box::pin(futures_util::stream::iter([Ok(b"{}".to_vec())])),
                }));
            }
            Ok(())
        });
        Ok(())
    }
    let mut slow = status(429, "slow");
    slow.headers.insert("retry-after".into(), "1000".into());
    let t = start(vec![slow], json!({}), Some(answer));
    let provider = llm::providers(&t.app).unwrap().remove("test").unwrap();
    assert!(run(llm::fetch(&t.app, &provider, "/chat/completions", Some(json!({})))).is_err());
    assert_eq!(llm::last_status(&t.app), Some(429));
    assert!(llm::pace(&t.app, 2, Duration::ZERO) >= Duration::from_secs(900));
    run(llm::fetch(&t.app, &provider, "/answered", None)).unwrap();
    assert_eq!(llm::last_status(&t.app), None);
    assert!(llm::pace(&t.app, 2, Duration::ZERO) <= Duration::from_secs(66));
}

#[test]
fn the_text_fallback_is_not_taken_without_a_reason() {
    // a 400 that does not speak of tools, with tools given
    let t = start(vec![status(400, "bad")], json!({}), None);
    let result = run(llm::complete(&t.app, hello(), Some(collect().0), vec![shout()]));
    assert!(matches!(&result, Err(Error::Runtime(m)) if m == "test answered 400: bad"));
    assert_eq!(t.model.requests().len(), 1);
    // a 400 that speaks of tools, with none given
    let t = start(vec![status(400, "tool x")], json!({}), None);
    let result = run(llm::complete(&t.app, hello(), Some(collect().0), Vec::new()));
    assert!(matches!(&result, Err(Error::Runtime(m)) if m == "test answered 400: tool x"));
    assert_eq!(t.model.requests().len(), 1);
}

#[test]
fn an_address_is_shown_without_its_user_and_password() {
    for (typed, shown) in [
        ("http://me:pw-secret@own.test:8080/v1", "http://own.test:8080/v1"),
        ("https://me@own.test", "https://own.test"),
        ("http://me:pw@own.test?a=b", "http://own.test?a=b"),
        ("http://own.test/v1/a@b", "http://own.test/v1/a@b"),
        ("http://own.test/v1", "http://own.test/v1"),
        ("me:pw@own.test", "me:pw@own.test"),
        ("", ""),
    ] {
        assert_eq!(llm::shown_url(typed), shown, "{typed}");
    }
    let provider = Provider {
        name: "own".into(),
        url: "http://me:pw-secret@own.test/v1".into(),
        ..Provider::default()
    };
    let printed = format!("{provider:?} {provider:#?}");
    assert!(
        !printed.contains("pw-secret") && !printed.contains("me:pw"),
        "{printed}"
    );
    assert!(printed.contains("http://own.test/v1"), "{printed}");
}

/// A network that cannot be reached, and why.
struct Refused(&'static str);

impl Transport for Refused {
    fn send(&self, _: HttpRequest) -> LocalBoxFuture<'_, std::result::Result<HttpResponse, LlmError>> {
        let why = self.0;
        Box::pin(async move { Err(LlmError::new(waja_ai::LlmErrorKind::Unavailable, why)) })
    }
}

#[test]
fn a_provider_that_cannot_be_reached_is_named_without_the_password_of_its_address() {
    let t = start(Vec::new(), json!({}), None);
    llm::set_transport(&t.app, Rc::new(Refused("connection refused")));
    let provider = Provider {
        name: "own".into(),
        url: "http://me:pw-secret@own.test/v1".into(),
        ..Provider::default()
    };
    match run(llm::fetch(&t.app, &provider, "/models", None)) {
        Err(Error::Unavailable(why)) => {
            assert_eq!(why, "own cannot be reached at http://own.test/v1: connection refused");
        }
        other => panic!("expected the provider to be unavailable, got {:?}", other.map(|_| ())),
    }
}

/// A network that shows a certificate nobody trusts, and how often it was asked.
#[derive(Default)]
struct Untrusted(Cell<u32>);

impl Transport for Untrusted {
    fn send(&self, _: HttpRequest) -> LocalBoxFuture<'_, std::result::Result<HttpResponse, LlmError>> {
        self.0.set(self.0.get() + 1);
        let why = "invalid peer certificate: UnknownIssuer";
        Box::pin(async move { Err(LlmError::new(waja_ai::LlmErrorKind::Rejected, why)) })
    }
}

#[test]
fn a_certificate_that_is_not_trusted_ends_the_request_and_names_the_provider() {
    let t = start(Vec::new(), json!({}), None);
    let network = Rc::new(Untrusted::default());
    llm::set_transport(&t.app, network.clone());
    match run(llm::complete(&t.app, hello(), Some(collect().0), Vec::new())) {
        Err(Error::Runtime(why)) => assert_eq!(
            why,
            "test cannot be reached at http://model.test/v1: invalid peer certificate: UnknownIssuer"
        ),
        other => panic!("expected an error for good, got {:?}", other.map(|_| ())),
    }
    assert_eq!(network.0.get(), 1);
}

const KEY: &str = "sk-SECRETKEY12345";

/// Waja whose provider has [`KEY`] for its key and another secret in a header.
fn with_secrets(replies: Vec<Reply>) -> T {
    let headers = json!({"X-Proxy": "Basic proxy-pass-1", "X-Org": "acme"});
    let test = json!({"key": "$TEST_API_KEY", "headers": headers});
    let t = start(replies, json!({"providers": {"test": test}}), None);
    t.app.set_env("TEST_API_KEY", Some(KEY));
    t
}

/// Why a conversation fails at the first try.
fn refusal(t: &T) -> String {
    match run(llm::complete(&t.app, hello(), Some(collect().0), Vec::new())) {
        Err(error) => error.to_string(),
        Ok(_) => panic!("expected an error"),
    }
}

#[test]
fn a_refusal_that_repeats_a_secret_is_told_without_it() {
    let body = format!("acme: no such key {KEY}, nor proxy-pass-1");
    assert_eq!(
        refusal(&with_secrets(vec![status(401, &body)])),
        "test answered 401: acme: no such key [hidden], nor [hidden]"
    );
    // cut at 500 bytes, in the middle of the key
    let body = format!("{}{KEY}", "x".repeat(490));
    assert_eq!(
        refusal(&with_secrets(vec![status(401, &body)])),
        format!("test answered 401: {}[hidden]", "x".repeat(490))
    );
}

#[test]
fn a_stream_that_breaks_with_a_secret_is_told_without_it() {
    let event = json!({"error": {"message": format!("the key {KEY} was taken back"), "code": 401}});
    let mut reply = pieces(&["he"]);
    let event = format!("data: {event}\n\n");
    reply.body = reply.body.replace("data: [DONE]\n\n", &event);
    let why = refusal(&with_secrets(vec![reply]));
    assert!(why.contains("the key [hidden] was taken back"), "{why}");
    let no_stream = status(200, &format!("hello {KEY}"));
    assert_eq!(
        refusal(&with_secrets(vec![no_stream])),
        "test answered without a stream: hello [hidden]"
    );
}

#[test]
fn a_provider_that_cannot_be_reached_is_told_without_a_secret() {
    let t = with_secrets(Vec::new());
    llm::set_transport(&t.app, Rc::new(Refused("the proxy refused sk-SECRETKEY12345")));
    let mut provider = llm::providers(&t.app).unwrap().remove("test").unwrap();
    // only its host is shown whatever the key is, and a short value is no secret
    for (url, shown) in [
        ("http://own.test/v1", "http://own.test/v1"),
        ("http://own.test/v1?key=sk-SECRETKEY12345&x=acme", "http://own.test/v1"),
        ("http://own.test/sk-SECRETKEY12345/v1", "http://own.test/[hidden]/v1"),
        ("http://own.test/sk%2DSECRETKEY12345/v1", "http://own.test/[hidden]/v1"),
        ("http://sk-SECRETKEY12345:80/v1", "http://sk-SECRETKEY12345:80/v1"),
    ] {
        provider.url = url.into();
        let why = run(llm::fetch(&t.app, &provider, "/models", None))
            .err()
            .unwrap()
            .to_string();
        assert_eq!(
            why,
            format!("test cannot be reached at {shown}: the proxy refused [hidden]")
        );
    }
}

#[test]
fn a_redirect_is_an_answer_that_names_its_status() {
    let mut moved = status(302, "moved");
    moved
        .headers
        .insert("location".into(), "http://elsewhere.test/v1".into());
    let t = start(vec![moved], json!({}), None);
    match run(llm::complete(&t.app, hello(), Some(collect().0), Vec::new())) {
        Err(Error::Runtime(why)) => assert_eq!(why, "test answered 302: moved"),
        other => panic!("expected the redirect to be refused, got {:?}", other.map(|_| ())),
    }
    assert_eq!(llm::last_status(&t.app), Some(302));
    t.model.assert_exhausted();
}

/// Fails as an API does that cannot encode the conversation: before any request, with no status.
fn unencodable(app: &App, exchange: llm::Exchange) -> LocalBoxFuture<'_, Result<Message>> {
    Box::pin(async move {
        let asked = app.state::<Asked>();
        asked.0.borrow_mut().push(exchange.tools.len());
        if asked.0.borrow().len() == 1 {
            return Err(Error::Runtime("test: a tool result has no call before it".into()));
        }
        Ok(object(json!({"role": "assistant", "content": "ok"})))
    })
}

/// How many tools the API was given, each time it was asked.
#[derive(Default)]
struct Asked(RefCell<Vec<usize>>);

#[test]
fn an_error_of_waja_that_names_a_tool_is_passed_on_and_switches_nothing() {
    let t = start(
        vec![status(400, "bad request")],
        json!({"providers": {"own": {"api": "unencodable"}}}),
        None,
    );
    let app = &t.app;
    llm::add_api(app, "unencodable", unencodable);
    // the status of an earlier request is not taken for this one
    let test = llm::providers(app).unwrap().remove("test").unwrap();
    assert!(run(llm::fetch(app, &test, "/chat/completions", Some(json!({})))).is_err());
    assert_eq!(llm::last_status(app), Some(400));
    config::save(app, object(json!({"provider": "own"})), true).unwrap();
    match run(llm::complete(app, hello(), Some(collect().0), vec![shout()])) {
        Err(Error::Runtime(why)) => assert_eq!(why, "test: a tool result has no call before it"),
        other => panic!("expected the API's own error, got {:?}", other.map(|_| ())),
    }
    let reply = run(llm::complete(app, hello(), Some(collect().0), vec![shout()])).unwrap();
    assert_eq!(reply["content"], "ok");
    assert_eq!(
        *app.state::<Asked>().0.borrow(),
        [1, 1],
        "asked with its tools both times"
    );
}
