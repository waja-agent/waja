use crate::support::{self, start};
use serde_json::{Value, json};
use std::{fs, rc::Rc};
use waja_ai_replay::{CassetteTransport, Reply, chat_text, chat_tool_calls, script, sse, status};
use waja_core::{commands, config, testing::run};
use waja_ext::{agent, chat, llm};

fn history(app: &waja_core::App) {
    for m in [
        json!({"role":"system","content":"test system"}),
        json!({"role":"user","content":"Historical request."}),
        json!({"role":"assistant","content":"old evidence ".repeat(1300)}),
    ] {
        agent::keep(app, m.as_object().unwrap().clone()).unwrap();
    }
}
const SUMMARY: &str = "## Objective\n- test\n## Requirements\n- none\n## Decisions\n- none\n## Work State\n### Completed\n- draft\n### Active\n- none\n### Blocked\n- none\n## Next Move\n- check next\n## Relevant Files\n- none\n## Important Context\n- none";

#[test]
fn background_draft_is_private_until_pressure_and_does_not_replace_new_work() {
    let t = start(
        vec![chat_text("ok"), chat_text(SUMMARY), chat_text("done")],
        json!({"background_compaction":true,"context_window":9600,"code_mode":{"full":true}}),
        None,
    );
    run(async {
        let app = &t.app;
        chat::new(app, "").unwrap();
        chat::save(app).unwrap();
        history(app);
        agent::turn(app, "one").await.unwrap();
        tokio::task::yield_now().await;
        let cp = chat::folder(app, "").unwrap().join("context-summary.json");
        assert!(!cp.exists());
        assert_eq!(t.model.requests().len(), 2);
        agent::turn(app, &format!("latest instruction {}", "xyz ".repeat(1300)))
            .await
            .unwrap();
        assert!(cp.exists());
        let sent = t.model.requests();
        assert_eq!(sent.len(), 3);
        let actual = sent[2].body.as_ref().unwrap()["messages"].to_string();
        assert!(
            actual.contains("### Completed")
                && actual.contains("latest instruction")
                && !actual.contains("old evidence")
        );
        t.world.out.take();
        commands::run(app, "inspect last").await.unwrap();
        let report: Value = serde_json::from_str(&t.world.out.text()).unwrap();
        assert_eq!(report["summary_draft"]["reused"], 1);
    });
}

/// A summary with every heading that the provider ended at the output limit, in its last section.
fn cut_summary() -> Reply {
    sse(&[
        json!({"choices": [{"index": 0, "delta": {"content": format!("{SUMMARY} and half a fa")}, "finish_reason": null}]}),
        json!({"choices": [{"index": 0, "delta": {}, "finish_reason": "length"}]}),
    ])
}

#[test]
fn a_summary_cut_at_the_output_limit_is_asked_for_again() {
    let t = start(vec![cut_summary(), chat_text(SUMMARY)], json!({}), None);
    run(async {
        let app = &t.app;
        chat::new(app, "").unwrap();
        chat::save(app).unwrap();
        history(app);
        commands::run(app, "/compact").await.unwrap();
        assert_eq!(t.model.requests().len(), 2);
        let file = chat::folder(app, "").unwrap().join("context-summary.json");
        let saved = fs::read_to_string(file).unwrap();
        assert!(saved.contains("## Important Context") && !saved.contains("half a fa"));
    });
}

#[test]
fn a_background_draft_cut_at_the_output_limit_is_not_used() {
    let t = start(
        vec![chat_text("ok"), cut_summary(), chat_text(SUMMARY), chat_text("done")],
        json!({"background_compaction":true,"context_window":9600,"code_mode":{"full":true}}),
        None,
    );
    run(async {
        let app = &t.app;
        chat::new(app, "").unwrap();
        chat::save(app).unwrap();
        history(app);
        agent::turn(app, "one").await.unwrap();
        tokio::task::yield_now().await;
        assert_eq!(t.model.requests().len(), 2);
        agent::turn(app, &format!("latest instruction {}", "xyz ".repeat(1300)))
            .await
            .unwrap();
        let sent = t.model.requests();
        assert_eq!(sent.len(), 4);
        let last = sent[3].body.as_ref().unwrap()["messages"].to_string();
        assert!(last.contains("### Completed") && !last.contains("half a fa"), "{last}");
    });
}

/// A reply whose provider had this much of the request in its cache.
fn answered(text: &str, prompt: u64, cached: u64) -> Reply {
    sse(&[
        json!({"choices": [{"index": 0, "delta": {"content": text}, "finish_reason": "stop"}]}),
        json!({"choices": [], "usage": {"prompt_tokens": prompt, "completion_tokens": 5,
            "prompt_tokens_details": {"cached_tokens": cached}}}),
    ])
}

/// The messages and the tools of a request.
fn asked(model: &CassetteTransport, index: usize) -> (Vec<Value>, Value) {
    let body = model.requests()[index].body.clone().unwrap();
    (body["messages"].as_array().unwrap().clone(), body["tools"].clone())
}

/// A chat with one long exchange that the provider answered, and then `/compact`.
fn compacted(replies: Vec<Reply>) -> (support::T, String) {
    let t = start(replies, json!({"context_window": 64000}), None);
    run(async {
        chat::new(&t.app, "").unwrap();
        chat::save(&t.app).unwrap();
        agent::turn(&t.app, &"original request ".repeat(400)).await.unwrap();
        commands::run(&t.app, "/compact").await.unwrap();
    });
    let file = chat::folder(&t.app, "").unwrap().join("context-summary.json");
    let saved = fs::read_to_string(file).unwrap();
    (t, saved)
}

#[test]
fn a_summary_goes_behind_the_request_that_the_provider_has_cached() {
    let (t, saved) = compacted(vec![answered("ok", 3000, 2500), chat_text(SUMMARY)]);
    assert!(saved.contains("## Important Context"));
    assert_eq!(t.model.requests().len(), 2);
    let ((before, tools), (now, same)) = (asked(&t.model, 0), asked(&t.model, 1));
    assert_eq!(now[..before.len()], before[..]);
    assert!(tools.is_array() && tools == same);
    assert_eq!(now.len(), before.len() + 2);
    assert_eq!(now[before.len()]["content"], "ok");
    let last = now.last().unwrap();
    assert_eq!(last["role"], "user");
    assert!(
        last["content"].as_str().unwrap().contains("## Relevant Files"),
        "{last}"
    );
}

#[test]
fn a_provider_that_caches_nothing_gets_the_shorter_text_to_summarize() {
    let (t, _) = compacted(vec![answered("ok", 3000, 0), chat_text(SUMMARY)]);
    let (now, tools) = asked(&t.model, 1);
    assert_eq!((now.len(), tools), (2, Value::Null));
}

#[test]
fn a_cached_request_that_brings_no_summary_falls_back_to_the_text() {
    for wrong in [
        chat_tool_calls(&[("c1", "read", "{}")]),
        chat_text("I went on with the task"),
        cut_summary(),
        status(400, "no"),
    ] {
        let (t, saved) = compacted(vec![answered("ok", 3000, 2500), wrong, chat_text(SUMMARY)]);
        assert!(saved.contains("## Important Context") && !saved.contains("half a fa"));
        assert_eq!(t.model.requests().len(), 3);
        assert_eq!(asked(&t.model, 2).1, Value::Null);
    }
}

#[test]
fn an_automatic_summary_reuses_the_cache_and_leaves_out_what_stays() {
    let t = start(
        vec![answered("ok", 7000, 6500), chat_text(SUMMARY), chat_text("done")],
        json!({"context_window": 9600, "code_mode": {"full": true}}),
        None,
    );
    run(async {
        let app = &t.app;
        chat::new(app, "").unwrap();
        chat::save(app).unwrap();
        history(app);
        agent::turn(app, "one").await.unwrap();
        agent::turn(app, &format!("latest instruction {}", "xyz ".repeat(1300)))
            .await
            .unwrap();
    });
    assert_eq!(t.model.requests().len(), 3);
    let ((before, tools), (now, same)) = (asked(&t.model, 0), asked(&t.model, 1));
    let shared = now.len() - 1;
    assert!(shared > 1 && now[..shared] == before[..shared], "{shared}");
    assert_eq!(tools, same);
    assert!(!json!(now).to_string().contains("latest instruction"));
    let after = json!(asked(&t.model, 2).0).to_string();
    assert!(after.contains("latest instruction") && !after.contains("old evidence"));
}

#[test]
fn fallback_catalog_media_and_inspector_share_the_projected_request() {
    let t = start(
        vec![],
        json!({"provider":"litellm","model":"agilis-1","providers":{"litellm":{"url":"http://model.test/v1","key":"privatekey"}},"code_mode":{"full":true,"snapshots":true}}),
        None,
    );
    let mut c = script("GET", "http://model.test/v1/model/info", vec![status(403, "forbidden")]);
    c.interactions.extend(script("GET","http://model.test/v1/models",vec![status(200,r#"{"data":[{"id":"agilis-1","model_info":{"max_input_tokens":32100,"supports_vision":false}},{"id":"other","supports_vision":true}]}"#)]).interactions);
    c.interactions
        .extend(script("POST", support::URL, vec![chat_text("ok"), chat_text("done")]).interactions);
    let http = Rc::new(CassetteTransport::new(c));
    llm::set_transport(&t.app, http.clone());
    run(async {
        let app = &t.app;
        chat::new(app, "").unwrap();
        chat::save(app).unwrap();
        agent::attach(
            app,
            json!({"type":"image_url","image_url":{"url":"data:image/png;base64,PRIVATE"}}),
        );
        agent::turn(app, "private request").await.unwrap();
        t.world.out.take();
        commands::run(app, "prompt-inspect last").await.unwrap();
        let raw = t.world.out.take();
        assert!(!raw.contains("private request") && !raw.contains("privatekey") && !raw.contains("PRIVATE"));
        let v: Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(v["omitted_attachments"], 1);
        assert_eq!(v["context_window"], 32100);
        assert_eq!(v["capabilities"]["source"], "models");
        assert_eq!(v["profile"], "qwen");
        commands::run(app, "inspect last text").await.unwrap();
        let visible = t.world.out.take();
        assert!(visible.contains("models/qwen.md"));
        assert!(!visible.contains("PRIVATE") && !visible.contains("private request"));
        assert_eq!(v["code_mode"]["snapshots_active"], true);
        assert_eq!(v["direct_tools"][0]["name"], "execute");
        config::save(app, json!({"model":"other"}).as_object().unwrap().clone(), false).unwrap();
        agent::turn(app, "next").await.unwrap();
    });
    let r = http.requests();
    assert!(!r[2].body.as_ref().unwrap().to_string().contains("PRIVATE"));
    assert!(r[3].body.as_ref().unwrap().to_string().contains("PRIVATE"));
    http.assert_exhausted();
}

#[test]
fn change_and_revocation_of_namespaces_preserve_prompt_prefix() {
    let t = start(
        vec![chat_text("a"), chat_text("b"), chat_text("c")],
        json!({"code_mode":{"full":true},"mcp":{"servers":{"docs":{"url":"https://docs.invalid/mcp"},"exec":{"url":"https://executor.sh/token/mcp"}}}}),
        None,
    );
    run(async {
        let app = &t.app;
        agent::turn(app, "start").await.unwrap();
        let path = app.home().join("config/.waja/config.json");
        let mut settings: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        settings["mcp"]["servers"]["docs"]["disabled"] = true.into();
        settings["mcp"]["servers"]["library"] = json!({"url":"https://library.invalid/mcp"});
        fs::write(&path, settings.to_string()).unwrap();
        agent::turn(app, "changed").await.unwrap();
        agent::turn(app, "stable").await.unwrap();
    });
    let r = t.model.requests();
    let view = |i: usize| r[i].body.as_ref().unwrap();
    assert_eq!(view(0)["messages"][0], view(1)["messages"][0]);
    assert!(
        view(0)["tools"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["function"]["name"] == "mcp"
                && t["function"]["parameters"]["properties"]["server"]["enum"] == json!(["exec"]))
    );
    let data = view(1)["messages"].as_array().unwrap().last().unwrap()["content"]
        .as_str()
        .unwrap();
    assert!(data.contains("\"removed\":[\"docs\"]") && data.contains("\"added\":[\"library\"]"));
    assert_eq!(
        view(2)["messages"].to_string().matches("[Waja system update]").count(),
        1
    );
    assert!(
        !agent::messages(&t.app)
            .borrow()
            .iter()
            .any(|m| m["content"].to_string().contains("catalog changed"))
    );
}

#[test]
fn large_mcp_catalog_is_valid_json_in_javascript_and_the_ui_stays_bounded() {
    let script = r#"while IFS= read -r line; do
        case "$line" in
          *server/discover*) printf '%s\n' '{"jsonrpc":"2.0","id":0,"result":{"supportedVersions":["2026-07-28"],"capabilities":{"tools":{}}}}';;
          *tools/list*) printf '{"jsonrpc":"2.0","id":2,"result":{"tools":[{"name":"probe","description":"%021000d","inputSchema":{"type":"object","required":["items"],"properties":{"items":{"type":"array","items":{"type":"integer"}}}}}]}}\n' 1;;
          *tools/call*) case "$line" in
              *'"items":[42]'*) printf '%s\n' '{"jsonrpc":"2.0","id":3,"result":{"structuredContent":{"fixed":true}}}';;
              *) exit 1;;
            esac;;
        esac
    done"#;
    let t = start(
        vec![],
        json!({"mcp":{"servers":{"docs":{"type":"local","command":["/bin/sh","-c",script]}}}}),
        None,
    );
    let result=run(waja_ext::tools::run(&t.app,json!({"function":{"name":"execute","arguments":json!({"code":"const catalog=await search({namespace:'docs'}); const result=await tools.docs.probe({items:['42']}); return [catalog[0].description.length,result.structuredContent.fixed]"}).to_string()}}))).unwrap();
    assert!(result.contains("[21000,true]"), "{result}");
    assert!(!t.world.out.text().contains(&"0".repeat(21000)));
}

#[test]
fn stale_background_draft_is_discarded_after_history_change() {
    let t = start(
        vec![
            chat_text("ok"),
            chat_text(SUMMARY),
            chat_text(&SUMMARY.replace("draft", "fresh")),
            chat_text("done"),
        ],
        json!({"background_compaction":true,"context_window":9600,"code_mode":{"full":true}}),
        None,
    );
    run(async {
        let app = &t.app;
        history(app);
        agent::turn(app, "one").await.unwrap();
        tokio::task::yield_now().await;
        assert_eq!(t.model.requests().len(), 2);
        agent::messages(app).borrow_mut()[1].insert("content".into(), json!("changed earlier request"));
        agent::turn(app, &"xyz ".repeat(1300)).await.unwrap();
        let sent = t.model.requests();
        assert_eq!(sent.len(), 4);
        let actual = sent[3].body.as_ref().unwrap()["messages"].to_string();
        assert!(actual.contains("fresh") && !actual.contains("- draft"));
    });
}
