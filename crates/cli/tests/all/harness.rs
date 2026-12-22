//! Opt-in check against the configured gateway. Only synthetic chat data is sent.
use crate::support::{T, start};
use serde_json::{Value, json};
use std::{rc::Rc, time::Duration};
use waja_ai::ReqwestTransport;
use waja_core::{commands, config, testing::run};
use waja_ext::{agent, chat, llm};

async fn inspect(t: &T, cmd: &str) -> Value {
    t.world.out.take();
    commands::run(&t.app, cmd).await.unwrap();
    serde_json::from_str(&t.world.out.take()).unwrap()
}

#[test]
#[ignore = "requires WAJA_LIVE=1, WAJA_LIVE_URL and LITELLM_API_KEY"]
fn agilis_harness_live() {
    assert_eq!(std::env::var("WAJA_LIVE").as_deref(), Ok("1"));
    let url = std::env::var("WAJA_LIVE_URL").unwrap();
    let key = std::env::var("LITELLM_API_KEY").unwrap();
    let t = start(
        vec![],
        json!({"provider":"litellm","model":"agilis-1","providers":{"litellm":{"url":url,"key":"$LITELLM_API_KEY"}},"code_mode":{"full":true,"snapshots":true},"context_window":9600,"background_compaction":true}),
        None,
    );
    let app = &t.app;
    app.set_env("LITELLM_API_KEY", Some(&key));
    llm::set_transport(app, Rc::new(ReqwestTransport::new().unwrap()));
    run(async {
        chat::new(app, "").unwrap();
        chat::save(app).unwrap();
        let info = inspect(&t, "inspect").await;
        assert_eq!(info["profile"], "qwen");
        assert_eq!(info["capabilities"]["source"], "model/info");
        assert_eq!(info["code_mode"]["snapshots_active"], true);
        assert_eq!(info["direct_tools"][0]["name"], "execute");
        for row in [
            json!({"role":"system","content":"You are a test assistant. Follow only the latest request."}),
            json!({"role":"user","content":"Keep the previous synthetic evidence available."}),
            json!({"role":"assistant","content":"old evidence ".repeat(1300)}),
        ] {
            agent::keep(app, row.as_object().unwrap().clone()).unwrap();
        }
        agent::turn(app, "Do not use tools. Reply with only the word READY.")
            .await
            .unwrap();
        let before = inspect(&t, "inspect last").await;
        assert_eq!(before["summary_draft"]["pending"], true);
        let mut completed = false;
        for _ in 0..60 {
            if inspect(&t, "inspect").await["summary_draft"]["ready"] == true {
                completed = true;
                break;
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
        assert!(completed, "did not receive a valid background summary");
        let previous = llm::usage(app)["prompt_tokens"].as_u64().unwrap();
        let limit = previous.max(3000);
        config::save(app, json!({"context_window":limit}).as_object().unwrap().clone(), false).unwrap();
        agent::turn(app, "Do not use tools. Reply only with the word COMPLETE.")
            .await
            .unwrap();
        let after = inspect(&t, "inspect last").await;
        assert_eq!(after["summary_draft"]["reused"], 1);
        assert!(chat::folder(app, "").unwrap().join("context-summary.json").is_file());
        let log = agent::messages(app);
        assert!(
            log.borrow().last().unwrap()["content"]
                .as_str()
                .unwrap()
                .contains("COMPLETE")
        );
    });
}

#[test]
#[ignore = "requires WAJA_LIVE=1, WAJA_LIVE_URL and LITELLM_API_KEY"]
fn agilis_harness_live_media_and_catalog() {
    assert_eq!(std::env::var("WAJA_LIVE").as_deref(), Ok("1"));
    let url = std::env::var("WAJA_LIVE_URL").unwrap();
    let key = std::env::var("LITELLM_API_KEY").unwrap();
    let t = start(
        vec![],
        json!({"provider":"litellm","model":"agilis-1","providers":{"litellm":{"url":url,"key":"$LITELLM_API_KEY"}},"code_mode":{"full":true},"model_capabilities":{"litellm/agilis-1":{"vision":false}}}),
        None,
    );
    let app = &t.app;
    app.set_env("LITELLM_API_KEY", Some(&key));
    llm::set_transport(app, Rc::new(ReqwestTransport::new().unwrap()));
    run(async {
        chat::new(app, "").unwrap();
        // 64 x 64 solid red PNG, unrelated to anything in the user's files.
        agent::attach(
            app,
            json!({"type":"image_url","image_url":{"url":"data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAEAAAABACAIAAAAlC+aJAAAAb0lEQVR4nO3PAQkAAAyEwO9feoshgnABdLep8QUNyPEFDcjxBQ3I8QUNyPEFDcjxBQ3I8QUNyPEFDcjxBQ3I8QUNyPEFDcjxBQ3I8QUNyPEFDcjxBQ3I8QUNyPEFDcjxBQ3I8QUNyPEFDcjxBQ3IPanc8OLDQitxAAAAAElFTkSuQmCC"}}),
        );
        agent::turn(app, "No tools. Say only OK to acknowledge this turn.")
            .await
            .unwrap();
        assert_eq!(inspect(&t, "inspect last").await["omitted_attachments"], 1);
        config::save(app,json!({"model_capabilities":{"litellm/agilis-1":{"vision":true}},"mcp":{"servers":{"docs":{"url":"https://docs.invalid/mcp"}}}}).as_object().unwrap().clone(),true).unwrap();
        agent::turn(
            app,
            "No tools. What is the color of the image in the previous turn? Return only the English color name.",
        )
        .await
        .unwrap();
        let report = inspect(&t, "inspect last").await;
        assert_eq!(report["omitted_attachments"], 0);
        assert_eq!(report["catalog_updates"], 1);
        assert!(
            agent::messages(app).borrow().last().unwrap()["content"]
                .as_str()
                .unwrap()
                .to_lowercase()
                .contains("red")
        );
    });
}

/// Replies cut at a low output limit are continued, and a summary comes behind the cached request.
/// Prints counts only: never the key, the address, the alias or a text of the model.
#[test]
#[ignore = "requires WAJA_LIVE=1, WAJA_LIVE_URL, WAJA_LIVE_MODEL and LITELLM_API_KEY"]
fn cut_replies_and_summaries_live() {
    use std::io::Write;
    let say = |line: std::fmt::Arguments| _ = writeln!(std::io::stdout(), "{line}");
    assert_eq!(std::env::var("WAJA_LIVE").as_deref(), Ok("1"));
    let get = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("{name} is not set"));
    let (url, model, key) = (get("WAJA_LIVE_URL"), get("WAJA_LIVE_MODEL"), get("LITELLM_API_KEY"));
    let provider = |body: Value| json!({"provider":"litellm","model":model,"providers":{"litellm":{"url":url,"key":"$LITELLM_API_KEY","body":body}}});
    let open = |config: Value| {
        let t = start(vec![], config, None);
        t.app.set_env("LITELLM_API_KEY", Some(&key));
        llm::set_transport(&t.app, Rc::new(ReqwestTransport::new().unwrap()));
        chat::new(&t.app, "").unwrap();
        chat::save(&t.app).unwrap();
        t
    };
    let replies = |t: &T| -> Vec<String> {
        let rows = agent::messages(&t.app);
        let rows = rows.borrow();
        rows.iter()
            .filter(|row| row["role"] == "assistant")
            .map(|row| row["content"].as_str().unwrap_or_default().to_string())
            .collect()
    };

    let t = open(provider(json!({"max_tokens": 600})));
    let task = "Do not use tools. Write the numbers from 1 to 400 as digits, separated by spaces, and nothing else.";
    let ended = run(agent::turn(&t.app, task));
    let said = replies(&t);
    say(format_args!(
        "cut reply: {} replies, turn ended well: {}",
        said.len(),
        ended.is_ok()
    ));
    assert!(said.len() > 1, "the first reply was cut, so there must be another one");
    if ended.is_ok() {
        assert!(said.concat().contains("400"), "the last reply does not reach the end");
    }

    let t = open(provider(json!({})));
    run(async {
        let long = format!(
            "Remember these words, answer only READY and use no tools. {}",
            "orchid river stone ".repeat(1500)
        );
        agent::turn(&t.app, &long).await.unwrap();
        agent::turn(&t.app, "Answer only READY again.").await.unwrap();
        let cached = llm::usage(&t.app)["prompt_tokens_details"]["cached_tokens"]
            .as_u64()
            .unwrap_or_default();
        commands::run(&t.app, "/compact").await.unwrap();
        let usage = llm::usage(&t.app);
        say(format_args!(
            "cached tokens: {cached} of the last reply, {} of {} of the summary",
            usage["prompt_tokens_details"]["cached_tokens"], usage["prompt_tokens"]
        ));
        assert!(chat::folder(&t.app, "").unwrap().join("context-summary.json").is_file());
        if cached > 0 {
            assert!(
                usage["prompt_tokens_details"]["cached_tokens"].as_u64() > Some(0),
                "the summary missed the cache"
            );
        }
    });
}
