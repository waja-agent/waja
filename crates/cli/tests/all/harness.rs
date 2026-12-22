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
