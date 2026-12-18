//! The commands `provider`, `model` and `models`, and the status item of the model.

use std::rc::Rc;
use std::time::Duration;

use serde_json::{Value, json};
use tokio::time::timeout;
use waja_ai::Transport;
use waja_ai_replay::{CassetteTransport, chat_text, script, status};
use waja_core::kernel::{self, Outcome};
use waja_core::testing::run;
use waja_core::{App, Setup, config};
use waja_ext::{llm, statusline};
use waja_util::{Error, Result};

use crate::support::{T, start};

const LIMIT: Duration = Duration::from_secs(5);

fn command(app: &App, line: &str) -> Result<()> {
    run(waja_core::commands::run(app, line))
}

fn saved(t: &T) -> Value {
    let file = t.world.boot().home.join("config/.waja/config.json");
    serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap()
}

fn setting(app: &App, key: &str) -> Value {
    config::load(app).unwrap().get(key).cloned().unwrap_or(Value::Null)
}

/// A turn that waits until it is interrupted.
fn waits_for_cancel(setup: &mut Setup) -> Result<()> {
    setup.before_async(&kernel::MESSAGE, 0, |app, _| {
        Box::pin(async move {
            kernel::cancel(app).cancelled().await;
            Err(Error::Interrupted { partial: None })
        })
    });
    Ok(())
}

#[test]
fn a_provider_and_its_address_are_saved() {
    let t = start(Vec::new(), json!({}), None);
    command(&t.app, "provider litellm http://proxy.test/v1").unwrap();
    let file = saved(&t);
    assert_eq!(file["provider"], "litellm");
    assert_eq!(file["model"], "");
    assert_eq!(file["providers"]["litellm"]["url"], "http://proxy.test/v1");
    assert_eq!(file["providers"]["litellm"]["key"], "$LITELLM_API_KEY");
    assert_eq!(t.world.out.text(), "Provider changed to litellm\n");
    assert_eq!(setting(&t.app, "provider"), "litellm");
}

#[test]
fn an_unknown_provider_is_refused() {
    let t = start(Vec::new(), json!({}), None);
    let before = saved(&t);
    match command(&t.app, "provider nope") {
        Err(Error::Lookup(why)) => assert_eq!(why, "Unknown provider: nope"),
        other => panic!("{:?}", other.err().map(|e| e.to_string())),
    }
    assert_eq!(saved(&t), before);
    let out = run(waja_ext::session::receive(
        &t.app,
        json!({"command": "provider nope"}).as_object().unwrap().clone(),
    ))
    .unwrap();
    assert_eq!(out, json!({"output": "Error: Unknown provider: nope\n", "code": 1}));
}

#[test]
fn an_address_that_is_not_one_is_refused_before_anything_is_saved() {
    let t = start(Vec::new(), json!({}), None);
    let before = saved(&t);
    for line in [
        "provider litellm gpt-4",
        "provider litellm ftp://x/v1",
        "provider litellm http://a b/v1",
    ] {
        match command(&t.app, line) {
            Err(Error::Runtime(why)) => {
                assert_eq!(
                    why, "The address of a provider starts with http:// or https://",
                    "{line}"
                );
            }
            other => panic!("{line}: {:?}", other.err().map(|e| e.to_string())),
        }
    }
    assert_eq!(saved(&t), before);
    assert_eq!(setting(&t.app, "provider"), "test");
    assert_eq!(t.world.out.text(), "");
}

#[test]
fn the_same_provider_keeps_the_model_and_another_one_empties_it() {
    let t = start(Vec::new(), json!({"provider": "litellm", "model": "gpt-5"}), None);
    command(&t.app, "provider litellm").unwrap();
    assert_eq!(setting(&t.app, "model"), "gpt-5");
    assert_eq!(saved(&t)["providers"]["litellm"]["key"], "$LITELLM_API_KEY");
    command(&t.app, "provider openai").unwrap();
    assert_eq!(setting(&t.app, "provider"), "openai");
    assert_eq!(setting(&t.app, "model"), "");
}

#[test]
fn provider_without_arguments_tells_the_provider() {
    let t = start(Vec::new(), json!({}), None);
    command(&t.app, "provider").unwrap();
    assert_eq!(t.world.out.take(), "test\n");
    config::save(&t.app, json!({"provider": ""}).as_object().unwrap().clone(), true).unwrap();
    command(&t.app, "provider").unwrap();
    assert_eq!(t.world.out.take(), "No provider is set\n");
}

#[test]
fn a_provider_is_not_changed_while_a_turn_runs() {
    let t = start(Vec::new(), json!({}), Some(waits_for_cancel));
    let before = saved(&t);
    run(async {
        let app = t.app.clone();
        tokio::task::spawn_local(async move { kernel::answer(&app, "long", true).await });
        timeout(LIMIT, async {
            while !kernel::busy(&t.app) {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        match command_now(&t.app, "provider litellm").await {
            Err(Error::Runtime(why)) => assert!(why.starts_with("A message is being answered"), "{why}"),
            other => panic!("{:?}", other.err().map(|e| e.to_string())),
        }
        kernel::interrupt(&t.app);
        let ended = kernel::turn(&t.app).unwrap();
        assert_eq!(timeout(LIMIT, ended.wait()).await.unwrap(), Outcome::Interrupted);
    });
    assert_eq!(saved(&t), before);
}

async fn command_now(app: &App, line: &str) -> Result<()> {
    waja_core::commands::run(app, line).await
}

#[test]
fn a_model_needs_a_provider() {
    let t = start(Vec::new(), json!({"provider": ""}), None);
    for line in ["model x", "models"] {
        match command(&t.app, line) {
            Err(Error::Runtime(why)) => assert_eq!(why, "No provider is set. Choose one with: provider <name>"),
            other => panic!("{line}: {:?}", other.err().map(|e| e.to_string())),
        }
    }
    config::save(&t.app, json!({"provider": "nope"}).as_object().unwrap().clone(), true).unwrap();
    assert!(
        command(&t.app, "model x").is_err(),
        "an unknown provider is no provider"
    );
    assert_eq!(setting(&t.app, "model"), "m");
}

#[test]
fn a_model_is_saved_and_told() {
    let t = start(Vec::new(), json!({}), None);
    command(&t.app, "model openai/gpt-5").unwrap();
    assert_eq!(saved(&t)["model"], "openai/gpt-5");
    assert_eq!(t.world.out.take(), "Model changed to openai/gpt-5\n");
    command(&t.app, "model").unwrap();
    assert_eq!(t.world.out.take(), "openai/gpt-5\n");
    config::save(&t.app, json!({"model": ""}).as_object().unwrap().clone(), true).unwrap();
    command(&t.app, "model").unwrap();
    assert_eq!(t.world.out.take(), "No model is set\n");
}

#[test]
fn a_model_change_in_the_session_is_told_to_the_model_with_the_next_message() {
    let t = start(vec![chat_text("seen")], json!({}), None);
    t.world.input.set_tty(true);
    t.world.out.set_tty(true);
    run(kernel::start(&t.app)).unwrap();
    command(&t.app, "model y").unwrap();
    let turn = run(async { kernel::answer(&t.app, "go", true).await.unwrap().unwrap().wait().await });
    assert_eq!(turn, Outcome::Done);
    let body = t.model.requests()[0].body.clone().unwrap();
    assert_eq!(body["model"], "y", "the new model answers");
    assert_eq!(
        body["messages"].as_array().unwrap().last().unwrap()["content"],
        json!([
            {"type": "text", "text": "go"},
            {"type": "text", "text": "The user ran `/model y`:\nModel changed to y"}
        ])
    );
}

/// Differs from the original by ruling: the note of `provider <name> <url>` names the provider
/// only, as the address (of a proxy, with its user and password) is none of the model's business.
#[test]
fn a_provider_change_tells_the_model_the_name_and_not_the_address() {
    let address = "http://me:pw-secret@proxy.test/v1";
    let t = start(Vec::new(), json!({}), None);
    let model = Rc::new(CassetteTransport::new(script(
        "POST",
        &format!("{address}/chat/completions"),
        vec![chat_text("seen")],
    )));
    llm::set_transport(&t.app, model.clone() as Rc<dyn Transport>);
    t.world.input.set_tty(true);
    t.world.out.set_tty(true);
    run(kernel::start(&t.app)).unwrap();
    command(&t.app, &format!("provider test {address}")).unwrap();
    assert_eq!(saved(&t)["providers"]["test"]["url"], address, "saved as typed");
    let turn = run(async { kernel::answer(&t.app, "go", true).await.unwrap().unwrap().wait().await });
    assert_eq!(turn, Outcome::Done);
    let body = model.requests()[0].body.clone().unwrap();
    assert_eq!(
        body["messages"].as_array().unwrap().last().unwrap()["content"],
        json!([
            {"type": "text", "text": "go"},
            {"type": "text", "text": "The user ran `/provider test`:\nProvider changed to test"}
        ])
    );
    let sent = body.to_string();
    let kept = format!("{:?}", waja_ext::chat::events(&t.app));
    for text in [&sent, &kept, &t.world.out.text()] {
        assert!(!text.contains("pw-secret") && !text.contains("proxy.test"), "{text}");
    }
}

fn serve(app: &App, status_code: u16, body: &str) -> Rc<CassetteTransport> {
    let server = Rc::new(CassetteTransport::new(script(
        "GET",
        "http://model.test/v1/models",
        vec![status(status_code, body)],
    )));
    llm::set_transport(app, server.clone() as Rc<dyn Transport>);
    server
}

#[test]
fn models_lists_what_the_provider_offers() {
    let t = start(Vec::new(), json!({}), None);
    serve(&t.app, 200, r#"{"data": [{"id": "b"}, {"id": "a"}, {"id": "C"}]}"#);
    command(&t.app, "models").unwrap();
    assert_eq!(t.world.out.text(), "a\nb\nC\n");
}

#[test]
fn models_says_when_there_are_none() {
    let t = start(Vec::new(), json!({}), None);
    serve(&t.app, 200, r#"{"data": []}"#);
    command(&t.app, "models").unwrap();
    assert_eq!(t.world.out.text(), "No models listed by test\n");
}

fn item(t: &T) -> (String, String) {
    let items = statusline::items(&t.app).unwrap();
    let (name, item) = items.iter().find(|(name, _)| name == "model").unwrap();
    assert_eq!(name, "model");
    (item.text.clone(), item.title.clone())
}

#[test]
fn the_status_line_shows_the_end_of_the_model_id() {
    let t = start(Vec::new(), json!({"model": "openai/gpt-5"}), None);
    assert_eq!(item(&t), ("✻ gpt-5".to_string(), "Model".to_string()));
    config::save(&t.app, json!({"model": "plain"}).as_object().unwrap().clone(), false).unwrap();
    assert_eq!(item(&t).0, "✻ plain");
    config::save(&t.app, json!({"model": ""}).as_object().unwrap().clone(), false).unwrap();
    assert_eq!(item(&t), (String::new(), "Model".to_string()));
}

#[test]
fn the_commands_are_described() {
    let t = start(Vec::new(), json!({}), None);
    let find = |name| waja_core::commands::find(&t.app, name).unwrap().unwrap().description;
    assert_eq!(
        find("provider"),
        "Choose the provider: provider, or provider <name> [url]"
    );
    assert_eq!(find("model"), "Choose the model: model, or model <id>");
    assert_eq!(find("models"), "List the models the provider offers");
}
