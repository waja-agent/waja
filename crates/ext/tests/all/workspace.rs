use crate::{
    agent::answer,
    support::{beside, start},
};
use serde_json::{Value, json};
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use waja_ai_replay::{chat_text, chat_tool_calls};
use waja_core::{App, boot::Table, paths, testing::run};
use waja_ext::{agent, chat, gate, tools};
use waja_protocol::{PermissionMode, Permissions};

const TABLE: Table = Table {
    modules: waja_ext::MODULES,
    plugins: &[],
};

async fn call(app: &App, name: &str, args: Value) -> String {
    tools::run(app, json!({"function":{"name":name,"arguments":args.to_string()}}))
        .await
        .unwrap()
}
fn id(result: &str) -> &str {
    result
        .split_once("Snapshot ")
        .unwrap_or_else(|| panic!("Missing snapshot: {result}"))
        .1
}

#[test]
fn litellm_keeps_alias_and_receives_the_qwen4_profile() {
    let t = start(
        vec![chat_text("ok")],
        json!({
            "provider":"litellm","model":"agilis-1","providers":{"litellm":{"url":"http://model.test/v1","key":"test"}}
        }),
        None,
    );
    run(answer(&t.app, "hello"));
    let body = t.model.requests()[0].body.clone().unwrap();
    assert_eq!(body["model"], "agilis-1");
    let terminal = body["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["function"]["name"] == "terminal")
        .unwrap();
    let required = terminal["function"]["parameters"]["required"].as_array().unwrap();
    for name in ["session", "background"] {
        assert!(required.contains(&json!(name)));
    }
    let prompt = body["messages"][0]["content"].to_string();
    assert!(
        prompt.contains("Follow the tool schema exactly") && prompt.contains("Qwen4 via LiteLLM"),
        "{prompt}"
    );
    assert!(
        body["tools"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v["function"]["name"] == "read_output")
    );
}

#[test]
fn only_trusted_nested_rules_reach_the_next_model_call_once() {
    let t = start(
        vec![
            chat_tool_calls(&[("a", "read", r#"{"path":"src/lib/code"}"#)]),
            chat_tool_calls(&[("b", "read", r#"{"path":"src/lib/code"}"#)]),
            chat_text("ok"),
        ],
        json!({}),
        None,
    );
    let app = &t.app;
    let src = app.cwd().join("src");
    let lib = src.join("lib");
    fs::create_dir_all(&lib).unwrap();
    fs::write(src.join("AGENTS.md"), "TRUSTED_OUTER").unwrap();
    fs::write(lib.join("AGENTS.md"), "UNTRUSTED_INNER").unwrap();
    fs::write(lib.join("code"), "hello").unwrap();
    paths::set_trust(app, &src, true).unwrap();
    chat::new(app, "").unwrap();
    run(answer(app, "go"));
    let requests = t.model.requests();
    assert_eq!(requests.len(), 3);
    for (i, request) in requests.iter().enumerate() {
        let body = request.body.as_ref().unwrap()["messages"].to_string();
        assert_eq!(body.matches("TRUSTED_OUTER").count(), usize::from(i != 0));
        assert!(!body.contains("UNTRUSTED_INNER"));
    }
    fs::write(src.join("AGENTS.md"), "UPDATED_OUTER").unwrap();
    assert!(
        agent::sections(app)
            .unwrap()
            .iter()
            .any(|(_, s)| s.contains("UPDATED_OUTER"))
    );
    paths::set_trust(app, &src, false).unwrap();
    assert!(
        !agent::sections(app)
            .unwrap()
            .iter()
            .any(|(_, s)| s.contains("UPDATED_OUTER"))
    );
}

#[test]
fn repair_runs_before_permissions_and_rejects_ambiguous_inputs() {
    let t = start(vec![], json!({}), None);
    let app = &t.app;
    gate::configure(
        app,
        Permissions {
            mode: PermissionMode::DontAsk,
            ..Permissions::default()
        },
    );
    run(async {
        let result = call(app, "Bash", json!({"cmd":"touch forbidden","session":"0"})).await;
        assert!(
            result.contains("Normalized tool call to terminal") && result.contains(gate::REFUSED),
            "{result}"
        );
        assert!(!app.cwd().join("forbidden").exists());
        let result = call(app, "bash", json!({"command":"pwd","cwd":"/tmp"})).await;
        assert!(result.contains("Unsupported argument"), "{result}");
        let result = call(app, "read", json!({"path":"a","filePath":"b"})).await;
        assert!(result.contains("Conflicting"));
        fs::write(app.cwd().join("note"), "one\ntwo\nthree").unwrap();
        let result = call(app, "read_file", json!({"file_path":"note","offset":"2","limit":"1"})).await;
        assert!(result.ends_with("2: two\n[Continue at offset 3]"), "{result}");
    });
}

#[test]
fn terminal_retains_middle_and_exit_code_with_private_chat_scoped_lookup() {
    let t = start(vec![], json!({}), None);
    let app = &t.app;
    app.set_env("PATH", Some("/usr/bin:/bin"));
    chat::new(app, "").unwrap();
    chat::save(app).unwrap();
    run(async {
        let result = call(
            app,
            "Bash",
            json!({"cmd":"printf '%015000d' 0; printf 'กลาง'; printf '%015000d\\n' 1; false"}),
        )
        .await;
        assert!(
            result.contains("read_output id=") && !result.contains("กลาง") && result.ends_with("[exit code 1]"),
            "{}",
            result.chars().take(128).collect::<String>()
        );
        let id = &result.split_once("read_output id=").unwrap().1[..24];
        let file = chat::folder(app, "").unwrap().join("outputs").join(id);
        assert_eq!(file.metadata().unwrap().permissions().mode() & 0o777, 0o600);
        let part = call(app, "read_output", json!({"id":id,"query":"กลาง","limit":4})).await;
        assert!(part.ends_with("กลาง"), "{part}");
        let part = call(app, "read_output", json!({"id":id,"offset":15000,"limit":4})).await;
        assert!(part.ends_with("กลาง"), "{part}");
        let other = beside(&t, &TABLE, &[]);
        assert!(
            call(&other, "read_output", json!({"id":id}))
                .await
                .starts_with("Error:")
        );
        assert!(
            call(app, "read_output", json!({"id":"../meta.json"}))
                .await
                .starts_with("Error:")
        );
    });
    chat::end(app).unwrap();
}

#[test]
fn native_files_are_scoped_searchable_and_require_current_content() {
    let t = start(vec![], json!({}), None);
    let app = &t.app;
    let root = app.cwd();
    fs::write(root.join(".env"), "secret").unwrap();
    symlink(app.home(), root.join("outside")).unwrap();
    run(async {
        for path in ["../escape", "outside/config.json", ".env", ".git/config", "/etc/hosts"] {
            assert!(
                call(app, "read", json!({"path":path})).await.starts_with("Error:"),
                "{path}"
            );
            assert!(
                call(app, "write", json!({"path":path,"content":"no"}))
                    .await
                    .starts_with("Error:"),
                "{path}"
            );
        }
        let name = "src/ชื่อ.rs";
        let path = root.join(name);
        let created = call(app, "write", json!({"path":name,"content":"abc\nabc\n"})).await;
        assert!(created.contains("Snapshot"), "{created}");
        assert_eq!(call(app, "glob", json!({"pattern":"**/*.rs"})).await, name);
        assert_eq!(
            call(app, "grep", json!({"pattern":"^ab.","include":"*.rs"})).await,
            format!("{name}:1:abc\n{name}:2:abc")
        );
        assert!(
            call(app, "edit", json!({"path":name,"old_text":"abc","new_text":"XYZ"}))
                .await
                .starts_with("Error:")
        );
        let edited = call(
            app,
            "edit_file",
            json!({"filePath":name,"oldString":"abc","newString":"XYZ","replaceAll":"true"}),
        )
        .await;
        assert_eq!(fs::read_to_string(&path).unwrap(), "XYZ\nXYZ\n");
        call(app, "revert", json!({"id":id(&edited)})).await;
        assert_eq!(fs::read_to_string(&path).unwrap(), "abc\nabc\n");
        call(app, "read", json!({"path":name})).await;
        fs::write(&path, "newer").unwrap();
        assert!(
            call(app, "write", json!({"path":name,"content":"lost"}))
                .await
                .contains("Read the current")
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), "newer");
    });
}

#[test]
fn patch_checks_every_file_and_can_be_undone_after_resume() {
    let t = start(vec![], json!({}), None);
    let app = &t.app;
    chat::new(app, "").unwrap();
    chat::save(app).unwrap();
    let a = app.cwd().join("a");
    let b = app.cwd().join("b");
    let c = app.cwd().join("c");
    fs::write(&a, "one\r\ntwo\r\n").unwrap();
    fs::write(&b, "original").unwrap();
    let patch = "*** Begin Patch\n*** Update File: a\n@@\n one\n-two\n+new\n*** Delete File: b\n*** Add File: c\n+three\n*** End Patch";
    run(async {
        let invalid = patch.replace("Delete File: b", "Delete File: missing");
        assert!(call(app, "patch", json!({"patch":invalid})).await.starts_with("Error:"));
        assert_eq!(fs::read_to_string(&a).unwrap(), "one\r\ntwo\r\n");
        let changed = call(app, "apply_patch", json!({"patchText":patch})).await;
        assert_eq!(fs::read_to_string(&a).unwrap(), "one\r\nnew\r\n");
        assert!(!b.exists());
        let sid = id(&changed);
        assert!(call(app, "revert", json!({})).await.contains(sid));
        fs::write(&c, "user edit").unwrap();
        let result = call(app, "revert", json!({"id":sid})).await;
        assert!(result.contains("Refusing"), "{result}");
        assert_eq!(fs::read_to_string(&a).unwrap(), "one\r\nnew\r\n");
        assert!(!b.exists());
        fs::write(&c, "three\n").unwrap();
        let other = beside(&t, &TABLE, &[]);
        chat::load(&other, &chat::open_id(app).unwrap(), false).unwrap();
        let undone = call(&other, "revert", json!({"id":sid})).await;
        assert!(undone.contains("Snapshot"), "{undone}");
        assert_eq!(fs::read_to_string(&a).unwrap(), "one\r\ntwo\r\n");
        assert_eq!(fs::read_to_string(&b).unwrap(), "original");
        assert!(!c.exists());
    });
}

#[test]
fn project_memory_is_distinct_from_global_across_chats() {
    let t = start(vec![], json!({}), None);
    run(async {
        for (scope, note) in [("global", "GLOBAL_NOTE"), ("project", "LOCAL_NOTE")] {
            let result = call(
                &t.app,
                "memory",
                json!({"scope":scope,"action":"set","key":"style","value":note}),
            )
            .await;
            assert!(result.contains("Updated"), "{result}");
        }
        let other = beside(&t, &TABLE, &[]);
        let prompt = || {
            agent::sections(&other)
                .unwrap()
                .into_iter()
                .map(|(_, s)| s)
                .collect::<String>()
        };
        assert!(prompt().contains("LOCAL_NOTE") && prompt().contains("GLOBAL_NOTE"));
        other.set_cwd(t.app.user_home().to_owned());
        assert!(!prompt().contains("LOCAL_NOTE") && prompt().contains("GLOBAL_NOTE"));
        call(
            &other,
            "memory",
            json!({"scope":"global","action":"forget","key":"style"}),
        )
        .await;
        assert!(!prompt().contains("GLOBAL_NOTE"));
        assert!(
            call(
                &other,
                "memory",
                json!({"action":"set","key":"key","value":"password=oops"})
            )
            .await
            .starts_with("Error:")
        );
    });
}

#[test]
fn code_mode_binds_results_and_stops_on_denial_or_error() {
    let t = start(vec![], json!({}), None);
    let app = &t.app;
    fs::write(app.cwd().join("a.txt"), "text").unwrap();
    run(async {
        let steps = json!([
            {"as":"found","tool":"glob","args":{"pattern":"*.txt"}},
            {"as":"body","tool":"read","args":{"path":{"$ref":"found"}}},
            {"as":"saved","tool":"write","args":{"path":"out","content":{"$ref":"body"}}}
        ]);
        gate::configure(
            app,
            Permissions {
                mode: PermissionMode::Plan,
                ..Permissions::default()
            },
        );
        let result = call(app, "execute", json!({"steps":steps})).await;
        assert!(result.contains("Stopped at write"), "{result}");
        assert!(!app.cwd().join("out").exists());
        gate::configure(
            app,
            Permissions {
                mode: PermissionMode::AcceptEdits,
                ..Permissions::default()
            },
        );
        let result = call(app, "execute", json!({"steps":steps,"return":["saved"]})).await;
        assert!(result.contains("Snapshot") && !result.contains("1: text"), "{result}");
        assert!(fs::read_to_string(app.cwd().join("out")).unwrap().ends_with("1: text"));
        for tool in ["execute", "terminal", "read"] {
            let result = call(
                app,
                "execute",
                json!({"steps":[
                    {"as":"first","tool":"glob","args":{"pattern":"*"}},
                    {"as":"second","tool":tool,"args":{"command":{"$ref":"first"}}},
                    {"as":"third","tool":"write","args":{"path":"never","content":"bad"}}
                ]}),
            )
            .await;
            assert!(
                result.starts_with("Error:") || result.contains("Stopped at"),
                "{result}"
            );
            assert!(!app.cwd().join("never").exists());
        }
    });
}

#[test]
fn repair_handles_double_json_but_never_an_ambiguous_path_or_command() {
    let t = start(vec![], json!({}), None);
    run(async {
        let app = &t.app;
        fs::write(app.cwd().join("sample"), "alpha\nbeta").unwrap();
        let inner = json!({"filePath":"sample","offset":"2"}).to_string();
        let result = call(app, "Read", json!(inner)).await;
        assert!(result.ends_with("2: beta"), "{result}");
        for args in [
            json!({"cmd":"touch bad","command":"pwd"}),
            json!({"cmd":"touch bad","cwd":".","workdir":".."}),
            json!({"command":"touch bad","input":"yes"}),
            json!({"command":["touch","bad"]}),
        ] {
            let result = call(app, "Bash", args).await;
            assert!(result.starts_with("Error:"), "{result}");
        }
        assert!(!app.cwd().join("bad").exists());
    });
}

#[test]
fn slash_commands_manage_notes_and_undo_without_a_model() {
    let t = start(vec![], json!({}), None);
    let app = &t.app;
    chat::new(app, "").unwrap();
    chat::save(app).unwrap();
    run(async {
        waja_core::commands::run(app, "/memory set language ภาษาไทย")
            .await
            .unwrap();
        assert!(call(app, "memory", json!({"action":"list"})).await.contains("ภาษาไทย"));
        waja_core::commands::run(app, "/memory forget language").await.unwrap();
        assert_eq!(call(app, "memory", json!({"action":"list"})).await, "{}");
        let result = call(app, "write", json!({"path":"draft","content":"new"})).await;
        waja_core::commands::run(app, &format!("/revert {}", id(&result)))
            .await
            .unwrap();
        assert!(!app.cwd().join("draft").exists());
        assert!(t.model.requests().is_empty());
    });
}

#[test]
fn long_results_hide_common_credentials_and_expire_by_chat() {
    let t = start(vec![], json!({}), None);
    let app = &t.app;
    chat::new(app, "").unwrap();
    chat::save(app).unwrap();
    run(async {
        let path = app.cwd().join("report");
        fs::write(&path, format!("Authorization: Bearer EXAMPLE\n{}", "x".repeat(24000))).unwrap();
        let result = call(app, "read", json!({"path":"report"})).await;
        assert!(result.contains("withheld") && !result.contains("EXAMPLE"));
        fs::write(&path, "ก".repeat(19000)).unwrap();
        let result = call(app, "read", json!({"path":"report"})).await;
        assert!(result.starts_with("[read_output id="));
        let id = &result.split_once("id=").unwrap().1[..24];
        let dir = chat::folder(app, "").unwrap().join("outputs");
        let file = fs::OpenOptions::new().write(true).open(dir.join(id)).unwrap();
        file.set_modified(std::time::UNIX_EPOCH).unwrap();
        assert!(call(app, "read_output", json!({"id":id})).await.contains("expired"));
        call(app, "read", json!({"path":"report"})).await;
        assert!(!dir.join(id).exists());
    });
}

#[test]
fn trusted_subdirectories_cannot_import_symlinked_rules_or_oversized_files() {
    let t = start(vec![], json!({}), None);
    let app = &t.app;
    chat::new(app, "").unwrap();
    let dir = app.cwd().join("sub");
    fs::create_dir(&dir).unwrap();
    fs::write(dir.join("code"), "hello").unwrap();
    paths::set_trust(app, &dir, true).unwrap();
    fs::write(app.home().join("outside"), "IGNORE_THIS").unwrap();
    let file = dir.join("AGENTS.md");
    symlink(app.home().join("outside"), &file).unwrap();
    run(async {
        for i in 0..2 {
            if i == 1 {
                fs::remove_file(&file).unwrap();
                fs::write(&file, format!("IGNORE_THIS {}", "a".repeat(512 * 1024))).unwrap();
            }
            let result = call(app, "read", json!({"path":"sub/code"})).await;
            assert!(result.ends_with("1: hello"));
            assert!(
                !agent::sections(app)
                    .unwrap()
                    .iter()
                    .any(|(_, s)| s.contains("IGNORE_THIS"))
            );
        }
    });
}

#[test]
fn session_lookup_is_project_scoped_and_only_returns_visible_conversation() {
    let t = start(vec![], json!({}), None);
    let app = &t.app;
    let elsewhere = app.cwd().join("other");
    fs::create_dir(&elsewhere).unwrap();
    for name in ["local", "elsewhere", "child", "mixed", "link"] {
        let mut meta = chat::fresh(app, name);
        if name == "elsewhere" {
            meta.insert("cwd".into(), json!(elsewhere));
        }
        if name == "child" {
            meta.insert("parent_chat".into(), json!("local"));
        }
        chat::write_meta(app, &meta).unwrap();
        let path = chat::folder(app, name).unwrap().join("messages.jsonl");
        if name == "link" {
            symlink(chat::folder(app, "local").unwrap().join("messages.jsonl"), path).unwrap();
            continue;
        }
        let mut rows = vec![
            json!({"role":"system","content":"system jewel"}),
            json!({"role":"user","content":[{"type":"text","text":"รหัส Jewel 64"},{"type":"text","text":"attached jewel"}]}),
            json!({"role":"assistant","content":"answer jewel","reasoning_content":"private jewel"}),
            json!({"role":"tool","content":"tool jewel"}),
            json!({"role":"user","content":"jewel password=avoid"}),
            json!({"role":"assistant","content":"jewel","tool_calls":[{"function":{"name":"private"}}]}),
        ];
        if name == "mixed" {
            rows.push(json!({"role":"user","content":"The <cwd> section of your system prompt changed."}));
        }
        fs::write(path, rows.iter().map(chat::line).collect::<String>()).unwrap();
    }
    run(async {
        let hits = call(app, "session_search", json!({"query":"JEWEL"})).await;
        let hits: Value = serde_json::from_str(&hits).unwrap();
        assert_eq!(hits["matches"].as_array().unwrap().len(), 2, "{hits}");
        assert_eq!(hits["matches"][0]["chat_id"], "local");
        assert_eq!(hits["matches"][0]["message"], 2);
        assert_eq!(hits["matches"][0]["excerpt"], "รหัส Jewel 64");
        let read = |id: &'static str, n| call(app, "session_read", json!({"chat_id":id,"message":n}));
        let body = read("local", 3).await;
        assert!(body.contains("answer jewel") && !body.contains("private"));
        for n in [1, 4, 5, 6] {
            assert!(read("local", n).await.starts_with("Error:"));
        }
        for id in ["elsewhere", "link", "child", "mixed", "../local", ""] {
            assert!(read(id, 2).await.starts_with("Error:"), "{id}");
        }
    });
}

#[test]
fn typed_steps_project_json_and_fail_before_a_dependent_write() {
    let t = start(vec![], json!({}), None);
    let app = &t.app;
    fs::write(
        app.cwd().join("version.json"),
        r#"{"release":{"codes":["jade"],"revision":72}}"#,
    )
    .unwrap();
    let file = app.cwd().join("chosen");
    run(async {
        let program = json!({
            "steps":[
                {"as":"paths","tool":"glob","format":"lines","args":{"pattern":"*.json"}},
                {"as":"cfg","tool":"read","format":"json","args":{"path":{"$ref":"paths","path":[0],"type":"string"}}},
                {"as":"save","tool":"write","args":{"path":"chosen","content":{"$ref":"cfg","path":["release","codes",0],"type":"string"}}}
            ],
            "output":{"revision":{"$ref":"cfg","path":["release","revision"],"type":"integer"}}
        });
        for bad in [
            json!({"$ref":"cfg","path":["missing"]}),
            json!({"$ref":"cfg","path":["release","revision"],"type":"string"}),
            json!({"$ref":"later"}),
            json!({"$ref":"cfg","type":"invalid"}),
        ] {
            let mut changed = program.clone();
            changed["output"]["revision"] = bad;
            let result = call(app, "execute", changed).await;
            assert!(result.starts_with("Error:"), "{result}");
            assert!(!file.exists());
        }
        let result = call(app, "execute", program).await;
        assert_eq!(result, r#"{"revision":72}"#);
        assert_eq!(fs::read_to_string(file).unwrap(), "jade");
    });
}

#[test]
fn auto_checks_the_resolved_write_and_its_json_source_independently() {
    let program = json!({"steps":[
        {"as":"cfg","tool":"read","format":"json","args":{"path":"meta.json"}},
        {"as":"save","tool":"write","args":{"path":"chosen","content":{"$ref":"cfg","path":["code"],"type":"string"}}}
    ]});
    for (verdict, ok) in [("ALLOW", true), ("ASK", false)] {
        let t = start(
            vec![
                chat_tool_calls(&[("program", "execute", &program.to_string())]),
                chat_text(verdict),
                chat_text("done"),
            ],
            json!({}),
            None,
        );
        let app = &t.app;
        gate::configure(
            app,
            Permissions {
                mode: PermissionMode::Auto,
                ..Default::default()
            },
        );
        fs::write(app.cwd().join("meta.json"), r#"{"code":"jade","unused":"unselected"}"#).unwrap();
        run(answer(app, "Use execute to write the code from meta.json to chosen"));
        assert_eq!(app.cwd().join("chosen").is_file(), ok);
        let requests = t.model.requests();
        let body = requests[1].body.as_ref().unwrap();
        let input = body["messages"][1]["content"].as_str().unwrap();
        let proposal: Value = serde_json::from_str(input).unwrap();
        assert_eq!(proposal["tool"], "write");
        assert_eq!(proposal["arguments"]["content"], "jade");
        let source = &proposal["execute_step"]["resolved_arguments"]["content"];
        assert_eq!(source["source"]["path"], "meta.json");
        assert_eq!(source["selection"]["path"], json!(["code"]));
        assert!(!input.contains("unselected"));
        assert!(
            !requests[2]
                .body
                .as_ref()
                .unwrap()
                .to_string()
                .contains("resolved_arguments")
        );
    }
}

#[test]
fn turn_preview_conflict_and_redo_after_resume() {
    let t = start(
        vec![
            chat_tool_calls(&[("first", "edit", r#"{"path":"a","old_text":"red","new_text":"green"}"#)]),
            chat_tool_calls(&[
                ("second", "edit", r#"{"path":"a","old_text":"green","new_text":"blue"}"#),
                ("last", "write", r#"{"path":"b","content":"extra"}"#),
            ]),
            chat_text("done"),
        ],
        json!({}),
        None,
    );
    let app = &t.app;
    chat::new(app, "").unwrap();
    chat::save(app).unwrap();
    let a = app.cwd().join("a");
    let b = app.cwd().join("b");
    fs::write(&a, "red\n").unwrap();
    run(async {
        answer(app, "change files").await;
        let other = beside(&t, &TABLE, &[]);
        chat::load(&other, &chat::open_id(app).unwrap(), false).unwrap();
        gate::configure(
            &other,
            Permissions {
                mode: PermissionMode::Auto,
                ..Default::default()
            },
        );
        let list = call(&other, "revert", json!({})).await;
        let ids: Vec<_> = list
            .split_whitespace()
            .filter_map(|s| s.strip_prefix("turn_id="))
            .collect();
        assert_eq!(ids.len(), 3, "{list}");
        let turn = ids[0];
        assert!(ids.iter().all(|v| *v == turn));
        let preview = call(&other, "revert", json!({"turn_id":turn,"id":turn,"preview":true})).await;
        assert!(
            preview.contains("-blue\n+red\n") && preview.contains("-extra") && !preview.contains("green"),
            "{preview}"
        );
        assert_eq!(fs::read_to_string(&a).unwrap(), "blue\n");
        assert_eq!(fs::read_to_string(&b).unwrap(), "extra");
        assert!(
            call(&other, "revert", json!({"turn_id":turn,"id":turn}))
                .await
                .starts_with("Error:")
        );
        fs::write(&b, "user").unwrap();
        let restore = || call(&other, "revert", json!({"turn_id":turn}));
        assert!(restore().await.contains("Refusing"));
        assert_eq!(fs::read_to_string(&a).unwrap(), "blue\n");
        assert_eq!(fs::read_to_string(&b).unwrap(), "user");
        fs::write(&b, "extra").unwrap();
        let result = restore().await;
        assert_eq!(fs::read_to_string(&a).unwrap(), "red\n");
        assert!(!b.exists());
        call(&other, "revert", json!({"id":id(&result)})).await;
        assert_eq!(fs::read_to_string(&a).unwrap(), "blue\n");
        assert_eq!(fs::read_to_string(&b).unwrap(), "extra");
    });
}

#[test]
fn checkpoint_uses_current_jobs_and_does_not_revive_workers_after_restart() {
    let summary = "## Objective\n- check\n## Requirements\n- none\n## Decisions\n- none\n## Work State\n### Completed\n- none\n### Active\n- none\n### Blocked\n- none\n## Next Move\n- verify\n## Relevant Files\n- none\n## Important Context\n- none";
    let t = start(
        vec![chat_text("ok"), chat_text(summary), chat_text("after")],
        json!({"context_window":64000}),
        None,
    );
    let app = &t.app;
    chat::new(app, "").unwrap();
    chat::save(app).unwrap();
    run(async {
        answer(app, &"original request ".repeat(400)).await;
        let active = agent::jobs::Worker::start(app, "Analyst");
        active.attach("work123");
        let done = agent::jobs::Worker::start(app, "Reviewer");
        done.attach("work456");
        done.finish(true);
        agent::compaction::manual(app).await.unwrap();
        let file = chat::folder(app, "").unwrap().join("context-summary.json");
        let cp: Value = serde_json::from_slice(&fs::read(file).unwrap()).unwrap();
        assert_eq!(cp["jobs"]["workers"][1]["status"], "running");
        active.finish(false);
        answer(app, "current?").await;
        let body = t.model.requests()[2].body.clone().unwrap();
        let note = body["messages"][2]["content"].as_str().unwrap();
        assert!(note.contains("work123") && note.contains("failed") && note.contains("completed"));
        assert!(!note.contains(cp["jobs"]["workers"][1]["id"].as_str().unwrap()));
    });
    let id = chat::open_id(app).unwrap();
    let resumed = crate::support::again(t, &TABLE, &[], vec![chat_text("resumed")]);
    chat::load(&resumed.app, &id, false).unwrap();
    run(answer(&resumed.app, "check again after restart"));
    let body = resumed.model.requests()[0].body.clone().unwrap();
    let note = body["messages"][2]["content"].as_str().unwrap();
    let view: Value = serde_json::from_str(note.lines().last().unwrap()).unwrap();
    assert_eq!(view["workers"][0]["status"], "completed");
    assert_eq!(view["workers"][1]["chat_id"], "work123");
    assert_eq!(view["workers"][1]["status"], "no_longer_active");
    let original = fs::read_to_string(chat::folder(&resumed.app, "").unwrap().join("messages.jsonl")).unwrap();
    assert!(!original.contains("Current job status"));
}
