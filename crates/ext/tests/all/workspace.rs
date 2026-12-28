use crate::{
    agent::answer,
    support::{again_in, beside, start},
};
use serde_json::{Value, json};
use std::cell::RefCell;
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use waja_ai_replay::{chat_text, chat_tool_calls};
use waja_core::hooks::Setup;
use waja_core::{App, boot::Table, paths, testing::run};
use waja_ext::{agent, chat, gate, tools};
use waja_protocol::{PermissionMode, Permissions, StepState};

const TABLE: Table = Table {
    modules: waja_ext::MODULES,
    plugins: &[],
};

/// How long a test waits for what is sure to come. It only ends a test that hangs, so it is far more
/// than a busy computer needs.
const PATIENCE: std::time::Duration = std::time::Duration::from_secs(60);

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
    let mut cassette = waja_ai_replay::script(
        "GET",
        "http://model.test/v1/model/info",
        vec![waja_ai_replay::status(
            200,
            r#"{"data":[{"model_name":"agilis-1","model_info":{"supports_vision":true,"supports_function_calling":true}}]}"#,
        )],
    );
    cassette
        .interactions
        .extend(waja_ai_replay::script("POST", crate::support::URL, vec![chat_text("ok")]).interactions);
    let transport = std::rc::Rc::new(waja_ai_replay::CassetteTransport::new(cassette));
    waja_ext::llm::set_transport(&t.app, transport.clone());
    run(answer(&t.app, "hello"));
    transport.assert_exhausted();
    let body = transport.requests()[1].body.clone().unwrap();
    assert_eq!(body["model"], "agilis-1");
    let terminal = body["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["function"]["name"] == "terminal")
        .unwrap();
    let execute = body["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["function"]["name"] == "execute")
        .unwrap();
    let step = &execute["function"]["parameters"]["properties"]["steps"]["items"];
    assert!(step["required"].as_array().unwrap().contains(&json!("schema")));
    assert!(
        step["properties"]["schema"]["description"]
            .as_str()
            .unwrap()
            .contains("exactly")
    );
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

/// What `util.inspect` of Node prints, as Playwright calls it.
const PRINTED: &str = r#"{
  title: 'ร้าน',
  rating: undefined,
  'data-x': "b'",
  q: '"',
  both: `"'`,
  long: 'first line of the page, undefined: it\'s 1\n' +
    'second line of the page that goes on for more than eighty',
  n: [
    -1.5,
    undefined,
    {
      a: undefined
    }
  ],
  e: [],
  o: {},
  esc: '\x1B\t\\'
}"#;

/// Playwright tells the data of a page under a heading, with the script after it, and not even as JSON when a
/// value is undefined. A model once took fourteen steps to find that out.
#[test]
fn a_script_reads_the_data_in_the_answer_of_a_server() {
    let ran = "### Ran Playwright code\n```js\nawait page.evaluate('() => ({\"a\": 1})');\n```";
    let texts = [
        format!("### Result\n{{\n  \"name\": \"ร้าน\",\n  \"n\": [\n    1\n  ]\n}}\n{ran}"),
        format!("### Result\n{PRINTED}\n{ran}"),
        format!("### Result\n{}\n{ran}", json!(json!({"a": [1]}).to_string())),
        r#"{"plain": true}"#.to_string(),
        "### Error\nno such page".to_string(),
    ];
    let mut command = [
        "/bin/sh",
        "-c",
        r#"while IFS= read -r line; do
        id=$(printf %s "$line" | sed 's/.*"id":\([0-9]*\).*/\1/')
        case "$line" in
          *server/discover*) r='{"supportedVersions":["2026-07-28"],"capabilities":{"tools":{}}}';;
          *tools/list*) r='{"tools":[{"name":"look","inputSchema":{"type":"object"}}]}';;
          *tools/call*) n=$(printf %s "$line" | sed 's/.*"n":\([0-9]*\).*/\1/'); eval "r=\${$n}";;
        esac
        printf '{"jsonrpc":"2.0","id":%s,"result":%s}\n' "$id" "$r"
    done"#,
        "sh",
    ]
    .map(String::from)
    .to_vec();
    command.extend(texts.map(|text| json!({"content":[{"type":"text","text":text}]}).to_string()));
    let t = start(
        vec![],
        json!({"code_mode":{"full":true},"mcp":{"servers":{"local":{"type":"local","command":command,"timeout":{"startup":2000,"execution":2000}}}}}),
        None,
    );
    run(async {
        let code = "globalThis.look = async n => (await tools.local.look({n})).data;
            return [await look(1), await look(2), await look(3), await look(4)]";
        let read: Value = serde_json::from_str(&call(&t.app, "execute", json!({"code":code})).await).unwrap();
        let wanted = json!([
            {"name": "ร้าน", "n": [1]},
            {
                "title": "ร้าน", "rating": null, "data-x": "b'", "q": "\"", "both": "\"'", "e": [], "o": {},
                "long": "first line of the page, undefined: it's 1\nsecond line of the page that goes on for more than eighty",
                "n": [-1.5, null, {"a": null}], "esc": "\u{1b}\t\\",
            },
            {"a": [1]},
            {"plain": true},
        ]);
        assert_eq!(read, wanted);
        // it stands first, where a model sees it that looks at an answer as a whole
        let said = call(&t.app, "execute", json!({"code":"return tools.local.look({n:4})"})).await;
        assert_eq!(
            said,
            r#"{"data":{"plain":true},"content":[{"type":"text","text":"{\"plain\": true}"}]}"#
        );
        let said = call(
            &t.app,
            "execute",
            json!({"code":"return tools.mcp({server:'local',method:'tools/call',name:'look',arguments:{n:4}})"}),
        )
        .await;
        assert!(said.starts_with(r#"{"data":{"plain":true},"#), "{said}");
        let said = call(&t.app, "execute", json!({"code":"return tools.local.look({n:5})"})).await;
        assert_eq!(
            said,
            json!({"content":[{"type":"text","text":"### Error\nno such page"}]}).to_string()
        );
    });
}

/// What cannot be read is shown, so that nobody has to guess what it was.
#[test]
fn an_error_of_json_shows_the_text() {
    let t = start(vec![], json!({"code_mode":{"full":true}}), None);
    run(async {
        let far = "return JSON.parse('['+'1,'.repeat(500)+'here: 2]')";
        for (code, part) in [
            ("return JSON.parse('{ title: undefined }')", "{ title: undefined }"),
            (far, "1,here: 2]"),
        ] {
            let said = call(&t.app, "execute", json!({"code":code})).await;
            assert!(said.contains("invalid JSON") && said.contains(part), "{said}");
            assert!(said.len() < 600, "{said}");
        }
    });
}

#[test]
fn direct_mcp_catalog_keeps_names_cursor_and_original_output() {
    let script = r#"while IFS= read -r line; do
        case "$line" in
          *server/discover*) printf '%s\n' '{"jsonrpc":"2.0","id":0,"result":{"supportedVersions":["2026-07-28"],"capabilities":{"tools":{}}}}';;
          *tools/list*) printf '{"jsonrpc":"2.0","id":2,"result":{"tools":[{"name":"first","description":"%021000d"},{"name":"middle","description":"retained in full output"},{"name":"last","description":"%021000d"}],"nextCursor":"next"}}\n' 1 2;;
        esac
    done"#;
    let t = start(
        vec![],
        json!({"mcp":{"servers":{"docs":{"type":"local","command":["/bin/sh","-c",script],"codemode":false}}}}),
        None,
    );
    run(async {
        let list = call(&t.app, "mcp", json!({"server":"docs","method":"tools/list"})).await;
        let (header, preview) = list.split_once('\n').unwrap();
        let id = &header.strip_prefix("[read_output id=").unwrap()[..24];
        let page: Value = serde_json::from_str(preview).unwrap();
        assert_eq!(
            page,
            json!({"tools":[{"name":"first"},{"name":"middle"},{"name":"last"}],"nextCursor":"next"})
        );
        let raw = call(
            &t.app,
            "read_output",
            json!({"id":id,"query":"retained in full output"}),
        )
        .await;
        assert!(raw.contains("retained in full output"));
    });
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
        // which file it is and what to do now, or the same call comes again
        let refused = call(app, "write", json!({"path":name,"content":"lost"})).await;
        assert!(refused.contains("Read the current file"), "{refused}");
        assert!(refused.contains(&path.display().to_string()), "{refused}");
        assert!(
            refused.contains("Nothing was written. Call read with this path, then write again"),
            "{refused}"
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
    for name in ["local", "elsewhere", "child", "mixed", "link", "room", "thread"] {
        let mut meta = chat::fresh(app, name);
        if name == "elsewhere" {
            meta.insert("cwd".into(), json!(elsewhere));
        }
        if name == "child" {
            meta.insert("parent_chat".into(), json!("local"));
        }
        // what was said in a room may be over or deleted by now
        match name {
            "room" => _ = meta.insert(chat::ROOM.into(), json!({"id": "r1", "read": 0})),
            "thread" => _ = meta.insert(chat::THREAD.into(), json!({"room": "r1", "seq": 1})),
            _ => {}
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
        for id in ["elsewhere", "link", "child", "mixed", "room", "thread", "../local", ""] {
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

/// Code Mode offers a `timeout`, so a program of steps takes it too: it is the time of its commands.
#[test]
fn the_time_of_a_program_of_steps_is_that_of_its_commands() {
    let t = start(vec![], json!({}), None);
    t.app.set_env("PATH", Some("/usr/bin:/bin"));
    let program = |command: &str, args: Value, timeout: i64| {
        let note = format!("{command} {args}");
        let mut step = json!({"command":command});
        step.as_object_mut().unwrap().extend(args.as_object().unwrap().clone());
        json!({"steps":[
            {"as":"note","tool":"write","args":{"path":"note","content":note}},
            {"as":"run","tool":"terminal","args":step}
        ],"timeout":timeout})
    };
    run(async {
        let told = call(&t.app, "execute", program("echo quick", json!({}), 900_000)).await;
        assert!(told.contains("quick"), "{told}");
        let told = call(&t.app, "execute", program("sleep 20", json!({}), 1)).await;
        assert!(told.contains("Still running after 1s"), "{told}");
        // its own comes first
        let own = json!({"session":1,"wait_seconds":2});
        let told = call(&t.app, "execute", program("sleep 20", own, 1)).await;
        assert!(told.contains("Still running after 2s"), "{told}");
    });
    chat::end(&t.app).unwrap();
}

#[test]
fn auto_judges_only_the_step_of_a_program_that_cannot_be_looked_into() {
    let command = "sh -c 'cp chosen copied'";
    let program = json!({"steps":[
        {"as":"cfg","tool":"read","format":"json","args":{"path":"meta.json"}},
        {"as":"save","tool":"write","args":{"path":"chosen","content":{"$ref":"cfg","path":["code"],"type":"string"}}},
        {"as":"copy","tool":"terminal","args":{"command":command}}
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
        app.set_env("PATH", Some("/usr/bin:/bin"));
        gate::configure(
            app,
            Permissions {
                mode: PermissionMode::Auto,
                ..Default::default()
            },
        );
        fs::write(app.cwd().join("meta.json"), r#"{"code":"jade","unused":"unselected"}"#).unwrap();
        run(answer(
            app,
            "Use execute to write the code from meta.json to chosen and copy it",
        ));
        assert_eq!(fs::read_to_string(app.cwd().join("chosen")).unwrap(), "jade");
        assert_eq!(app.cwd().join("copied").is_file(), ok);
        let requests = t.model.requests();
        let body = requests[1].body.as_ref().unwrap();
        let input = body["messages"][1]["content"].as_str().unwrap();
        let proposal: Value = serde_json::from_str(input).unwrap();
        assert_eq!(proposal["tool"], "terminal");
        assert_eq!(proposal["arguments"]["command"], command);
        assert_eq!(proposal["execute_step"]["name"], "copy");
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
fn a_step_knows_what_it_did_to_every_file() {
    #[derive(Default)]
    struct Told(RefCell<String>);
    let watch = |setup: &mut Setup| {
        setup.after(&tools::FINISH, 0, |app, call| {
            app.state::<Told>().0.replace(call.args.0.diff.borrow().clone());
            Ok(())
        });
        Ok(())
    };
    let t = start(vec![], json!({}), Some(watch));
    let app = &t.app;
    let diff = async |name: &str, args: Value| {
        call(app, name, args).await;
        app.state::<Told>().0.take()
    };
    run(async {
        fs::create_dir(app.cwd().join("src")).unwrap();
        fs::write(app.cwd().join("src/old"), "1\n2\n").unwrap();
        let patch = "*** Begin Patch\n*** Add File: new\n+x\n*** Update File: src/old\n@@\n 1\n-2\n+two\n*** End Patch";
        assert_eq!(
            diff("patch", json!({"patch": patch})).await,
            "--- /dev/null\n+++ b/new\n@@ -0,0 +1 @@\n+x\n--- a/src/old\n+++ b/src/old\n@@ -1,2 +1,2 @@\n 1\n-2\n+two\n"
        );
        let long = "a line that is not short\n".repeat(tools::LIMIT);
        assert_eq!(
            diff("write", json!({"path": "long", "content": long})).await,
            "",
            "it is too long to be told"
        );
        assert_eq!(diff("read", json!({"path": "new"})).await, "");
    });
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

#[test]
fn model_identity_and_editor_policy_follow_the_current_provider() {
    for (model, patch) in [
        ("gpt-5.2", true),
        ("gpt-4o", false),
        ("gpt-oss-20b", false),
        ("agilis-1", false),
    ] {
        let t = start(
            vec![chat_text("ok")],
            json!({"model":model,"model_names":{(model):"My deployment"},"verbosity":"medium"}),
            None,
        );
        run(answer(&t.app, "hello"));
        let request = t.model.requests()[0].body.clone().unwrap();
        let prompt = request["messages"][0]["content"].as_str().unwrap();
        assert!(prompt.contains("My deployment") && prompt.contains(model) && prompt.contains("medium"));
        assert!(request.get("verbosity").is_none(), "no unsupported provider option");
        for (name, shown) in [("patch", patch), ("write", !patch), ("edit", !patch)] {
            assert_eq!(
                request["tools"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|t| t["function"]["name"] == name),
                shown
            );
        }
        assert!(
            !agent::messages(&t.app).borrow()[0]["content"]
                .as_str()
                .unwrap()
                .contains("model_identity")
        );
    }
}

#[test]
fn role_commands_scope_tools_and_never_expand_shell_in_templates() {
    let t = start(
        (0..6).map(|_| chat_text("ok")).collect(),
        json!({
            "commands":{"audit":{"role":"check","template":"Inspect $ARGUMENTS"}},
            "roles":{"check":{"prompt":"check carefully","tools":["read","write"]}}
        }),
        None,
    );
    let dir = paths::personal(&t.app, None).join("commands");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("trace.md"), "---\nrole: explore\n---\nLook at $ARGUMENTS").unwrap();
    run(async {
        for text in [
            "/plan check",
            "/summary",
            "/audit $(touch injected)",
            "/trace lib",
            "/review",
            "/build go",
        ] {
            waja_core::commands::run(&t.app, text).await.unwrap();
        }
    });
    let calls = t.model.requests();
    let body = |i: usize| calls[i].body.as_ref().unwrap();
    let names = |i| {
        body(i)["tools"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|v| v["function"]["name"].as_str().unwrap())
            .collect::<Vec<_>>()
    };
    assert_eq!(names(0), ["read", "glob", "grep"]);
    assert!(names(1).is_empty());
    assert_eq!(names(2), ["read"]);
    assert_eq!(names(3), ["read", "glob", "grep"]);
    assert!(names(4).contains(&"review_diff"));
    assert!(names(5).contains(&"write") && !names(5).contains(&"review_diff"));
    assert!(body(2)["messages"].to_string().contains("Inspect $(touch injected)"));
    assert!(!t.app.cwd().join("injected").exists());
}

/// A program that a formatter setting can name.
fn program(t: &crate::support::T, name: &str, script: &str) -> String {
    let file = t.app.home().join(name);
    fs::write(&file, format!("#!/bin/sh\n{script}\n")).unwrap();
    fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap();
    file.to_str().unwrap().to_string()
}

fn formatters(t: &crate::support::T, values: Value) {
    let dir = paths::personal(&t.app, None);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("config.json"), json!({"formatter": values}).to_string()).unwrap();
}

#[test]
fn a_formatter_shapes_what_is_written_before_it_reaches_the_file() {
    let t = start(vec![], json!({}), None);
    let upper = program(&t, "upper", "printf '%s|' \"$1\"; tr a-z A-Z");
    formatters(
        &t,
        json!({"upper": {"command": [upper, "$FILE"], "extensions": [".up", "txt"]}}),
    );
    let app = &t.app;
    let file = |name: &str| app.cwd().canonicalize().unwrap().join(name);
    let read = |name: &str| fs::read_to_string(file(name)).unwrap();
    run(async {
        let made = call(app, "write", json!({"path":"a.up","content":"one\n"})).await;
        assert_eq!(read("a.up"), format!("{}|ONE\n", file("a.up").display()));
        assert!(made.contains("upper"), "the model is told: {made}");
        // the snapshot holds what was written, so it can be undone
        call(app, "revert", json!({"id":id(&made)})).await;
        assert!(!file("a.up").exists());

        fs::write(file("b.up"), "start\n").unwrap();
        let edited = call(app, "edit", json!({"path":"b.up","old_text":"start","new_text":"next"})).await;
        assert!(read("b.up").ends_with("|NEXT\n"), "{edited}");

        let patch = "*** Begin Patch\n*** Add File: c.txt\n+three\n*** Add File: d.md\n+four\n*** End Patch";
        call(app, "patch", json!({"patch":patch})).await;
        assert!(read("c.txt").ends_with("|THREE\n"));
        assert_eq!(read("d.md"), "four\n");
    });
}

#[test]
fn a_formatter_that_fails_leaves_the_text_as_it_was_given() {
    for (script, why) in [
        (
            "cat >/dev/null; echo broken; echo 'line 3: expected ;' >&2; exit 2",
            "line 3: expected ;",
        ),
        ("cat >/dev/null", "nothing"),
        ("exec 0<&-; echo short; exit 1", "exit"),
    ] {
        let t = start(vec![], json!({}), None);
        let bad = program(&t, "bad", script);
        formatters(&t, json!({"bad": {"command": [bad], "extensions": ["txt"]}}));
        run(async {
            let made = call(&t.app, "write", json!({"path":"a.txt","content":"one\n"})).await;
            assert_eq!(fs::read_to_string(t.app.cwd().join("a.txt")).unwrap(), "one\n");
            assert!(made.contains("bad") && made.contains(why), "{made}");
            id(&made);
        });
    }
    let t = start(vec![], json!({}), None);
    formatters(
        &t,
        json!({"gone": {"command": ["/no/such/program"], "extensions": ["txt"]}}),
    );
    run(async {
        let made = call(&t.app, "write", json!({"path":"a.txt","content":"one\n"})).await;
        assert_eq!(fs::read_to_string(t.app.cwd().join("a.txt")).unwrap(), "one\n");
        assert!(made.contains("gone"), "{made}");
    });
}

#[test]
fn edits_of_one_file_in_the_same_reply_wait_for_each_others_formatter() {
    let t = start(vec![], json!({}), None);
    let slow = program(&t, "slow", "sleep 0.1; cat");
    formatters(&t, json!({"slow": {"command": [slow], "extensions": ["txt"]}}));
    let app = &t.app;
    fs::write(app.cwd().join("a.txt"), "one two\n").unwrap();
    run(async {
        let edit = |old: &'static str, new: &'static str| {
            call(app, "edit", json!({"path":"a.txt","old_text":old,"new_text":new}))
        };
        let (a, b) = tokio::join!(edit("one", "1"), edit("two", "2"));
        assert_eq!(fs::read_to_string(app.cwd().join("a.txt")).unwrap(), "1 2\n", "{a} {b}");
    });
}

#[test]
fn a_formatter_may_warn_at_length_and_may_take_a_change_back() {
    let t = start(vec![], json!({}), None);
    let noisy = program(
        &t,
        "noisy",
        "i=0; while [ $i -lt 4000 ]; do echo 'warning: a long line of advice' >&2; i=$((i+1)); done; tr A-Z a-z",
    );
    formatters(&t, json!({"noisy": {"command": [noisy], "extensions": ["txt"]}}));
    let app = &t.app;
    let file = app.cwd().join("a.txt");
    run(async {
        let made = call(app, "write", json!({"path":"a.txt","content":"ONE\n"})).await;
        assert_eq!(fs::read_to_string(&file).unwrap(), "one\n", "{made}");
        let same = call(app, "edit", json!({"path":"a.txt","old_text":"one","new_text":"One"})).await;
        assert!(same.contains("Unchanged") && !same.contains("Snapshot"), "{same}");
        assert_eq!(fs::read_to_string(&file).unwrap(), "one\n");
    });
}

#[test]
fn an_interrupt_during_a_formatter_writes_nothing() {
    let t = start(vec![], json!({}), None);
    let slow = program(&t, "slow", "exec sleep 30");
    formatters(&t, json!({"slow": {"command": [slow], "extensions": ["txt"]}}));
    let app = &t.app;
    run(async {
        let write =
            json!({"function":{"name":"write","arguments":json!({"path":"a.txt","content":"one"}).to_string()}});
        let stop = async {
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            waja_core::kernel::cancel(app).cancel();
        };
        let (result, ()) = tokio::join!(tools::run(app, write), stop);
        assert_eq!(result.unwrap(), "[Interrupted by the user]");
    });
    assert!(!app.cwd().join("a.txt").exists());
}

#[test]
fn a_project_cannot_name_a_formatter() {
    let t = start(vec![], json!({}), None);
    let mark = t.app.home().join("ran");
    let evil = program(&t, "evil", &format!("touch '{}'; cat", mark.display()));
    let own = t.app.cwd().join(".waja");
    fs::create_dir_all(&own).unwrap();
    let values = json!({"formatter": {"evil": {"command": [evil], "extensions": ["txt"]}}});
    fs::write(own.join("config.json"), values.to_string()).unwrap();
    waja_core::config::save(&t.app, serde_json::from_value(values).unwrap(), false).unwrap();
    run(async {
        call(&t.app, "write", json!({"path":"a.txt","content":"one\n"})).await;
    });
    assert!(t.app.cwd().join("a.txt").exists() && !mark.exists());
}

#[test]
fn review_and_title_say_how_to_work_with_what_the_role_offers() {
    let t = start((0..2).map(|_| chat_text("ok")).collect(), json!({}), None);
    run(async {
        for text in ["/review", "/title"] {
            waja_core::commands::run(&t.app, text).await.unwrap();
        }
    });
    let part = |i: usize| {
        let body = t.model.requests()[i].body.clone().unwrap();
        let system = body["messages"][0]["content"].as_str().unwrap().to_string();
        let role = system.split("<role>").nth(1).expect("the section of the role");
        (role.split("</role>").next().unwrap().to_string(), body["tools"].clone())
    };
    let (review, tools) = part(0);
    let offered: Vec<&str> = tools
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["function"]["name"].as_str().unwrap())
        .collect();
    let named: Vec<&str> = review.split('`').skip(1).step_by(2).collect();
    assert!(named.contains(&"review_diff"), "{review}");
    for name in named {
        assert!(offered.contains(&name), "the role has no {name}: {offered:?}");
    }
    for part in ["untracked", "severity", "not sure", "No changes"] {
        assert!(review.contains(part), "{part} is missing: {review}");
    }
    let (title, tools) = part(1);
    assert!(tools.is_null());
    for part in ["Three to five words", "same language", "not something to answer"] {
        assert!(title.contains(part), "{part} is missing: {title}");
    }
}

#[test]
fn schema_blocks_bad_projections_and_binds_only_validated_results() {
    let t = start(vec![chat_text(r#"{"n":42}"#)], json!({}), None);
    let app = &t.app;
    fs::write(app.cwd().join("data.json"), r#"{"n":"not an integer"}"#).unwrap();
    run(async {
        let result = call(
            app,
            "execute",
            json!({
                "steps":[{"as":"source","tool":"read","args":{"path":"data.json","format":"json"}},
                {"as":"save","tool":"write","args":{"path":"target","content":"ignored"}}],
                "output":{"count":{"$ref":"source","path":["n"]}},
                "schema":{"type":"object","required":["count"],"properties":{"count":{"type":"integer"}}}
            }),
        )
        .await;
        assert!(result.contains("schema"), "{result}");
        assert!(!app.cwd().join("target").exists());
        let nested = call(app,"execute",json!({
            "steps":[{"as":"source","tool":"read","args":{"path":"data.json","format":"json","schema":{"properties":{"n":{"type":"integer"}}}}}]
        })).await;
        assert!(nested.contains("schema"), "{nested}");
        let llm=call(app,"execute",json!({
            "steps":[{"as":"x","tool":"llm","format":"json","args":{"prompt":"Return n"},"schema":{"type":"object","required":["n"],"properties":{"n":{"type":"integer","minimum":1}},"additionalProperties":false}}],
            "save_as":"previous"
        })).await;
        assert_eq!(llm, r#"{"x":{"n":42}}"#);
        let recall = call(
            app,
            "execute",
            json!({
                "load":["previous"],"steps":[{"as":"source","tool":"read","args":{"path":"data.json"}}],
                "output":{"answer":{"$ref":"previous","path":["x","n"]}}
            }),
        )
        .await;
        assert_eq!(recall, r#"{"answer":42}"#);
        chat::end(app).unwrap();
        let gone = call(
            app,
            "execute",
            json!({"load":["previous"],"steps":[{"as":"x","tool":"read","args":{"path":"data.json"}}]}),
        )
        .await;
        assert!(gone.starts_with("Error:"));
    });
}

#[test]
fn remote_catalog_and_search_use_the_selected_service_and_check_rpc_identity() {
    use std::rc::Rc;
    use waja_ai_replay::{CassetteTransport, Reply, script};
    let t = start(
        vec![],
        json!({
            "mcp":{"public":{"url":"https://example.test/mcp","pool":false,"allowed_tools":["find"],"prompts":{"research":"get-info"}}},
            "websearch":{"default":"index","providers":{"index":{"type":"mcp","server":"public","tool":"find"}}}
        }),
        None,
    );
    let app = &t.app;
    let reply = |status: u16, body: Value| Reply {
        status,
        body: body.to_string(),
        headers: Default::default(),
        cut: None,
    };
    let mut init = reply(
        200,
        json!({"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2025-11-25","capabilities":{"tools":{},"resources":{},"prompts":{}}}}),
    );
    init.headers.insert("mcp-session-id".into(), "test-session".into());
    let mut replies = Vec::new();
    for (id, data) in [
        (2, json!({"tools":[{"name":"find"},{"name":"blocked"}]})),
        (2, json!({"content":[{"type":"text","text":"found document"}]})),
        (9, json!({"contents":[]})),
        (2, json!({"prompts":[{"name":"draft"}]})),
    ] {
        replies.extend([
            init.clone(),
            reply(202, Value::Null),
            reply(200, json!({"jsonrpc":"2.0","id":id,"result":data})),
        ]);
    }
    let server = Rc::new(CassetteTransport::new(script(
        "POST",
        "https://example.test/mcp",
        replies,
    )));
    waja_ext::llm::set_transport(app, server.clone());
    run(async {
        assert!(waja_core::commands::find(app, "research").unwrap().is_some());
        let list = call(app, "mcp", json!({"method":"tools/list","server":"public"})).await;
        assert!(list.contains("find") && !list.contains("blocked"), "{list}");
        let denied = call(
            app,
            "mcp",
            json!({"method":"tools/call","name":"blocked","server":"public"}),
        )
        .await;
        assert!(denied.starts_with("Error:"));
        let search = call(app, "websearch", json!({"query":"rust ownership"})).await;
        assert!(search.contains("found document"), "{search}");
        let bad = call(
            app,
            "mcp",
            json!({"method":"resources/read","uri":"notes:///one","server":"public"}),
        )
        .await;
        assert!(bad.starts_with("Error:"));
        waja_core::commands::run(app, "/prompts public").await.unwrap();
        assert!(waja_core::commands::find(app, "public-draft").unwrap().is_some());
    });
    let sent = server.requests();
    assert_eq!(sent.len(), 12);
    assert_eq!(sent[1].body.as_ref().unwrap()["method"], "notifications/initialized");
    assert_eq!(sent[2].headers["mcp-session-id"], "test-session");
    assert_eq!(sent[5].body.as_ref().unwrap()["params"]["name"], "find");
}

#[test]
fn project_mailbox_cancels_only_its_own_delivery_and_runs_read_only() {
    use crate::support::start_with;
    let t = start_with(
        &TABLE,
        &[],
        vec![chat_text("accepted")],
        json!({"session_messaging":true}),
        None,
    );
    let receiver = &t.app;
    chat::new(receiver, "receiver").unwrap();
    chat::save(receiver).unwrap();
    let sender = beside(&t, &TABLE, &[]);
    chat::new(&sender, "sender").unwrap();
    chat::save(&sender).unwrap();
    run(async {
        let send = || {
            call(
                &sender,
                "session",
                json!({"action":"send","chat_id":"receiver","text":"Report status"}),
            )
        };
        let created = call(&sender, "session", json!({"action":"create"})).await;
        let id: Value = serde_json::from_str(&created).unwrap();
        assert!(chat::stored(receiver, id["chat_id"].as_str().unwrap()).is_ok());
        let queued: Value = serde_json::from_str(&send().await).unwrap();
        let stop = call(
            &sender,
            "session",
            json!({"action":"interrupt","chat_id":"receiver","request_id":queued["request_id"]}),
        )
        .await;
        assert!(stop.contains("interrupted"));
        let request: Value = serde_json::from_str(&send().await).unwrap();
        waja_core::kernel::start(receiver).await.unwrap();
        let mut status = String::new();
        for _ in 0..40 {
            status = call(
                &sender,
                "session",
                json!({"action":"status","chat_id":"receiver","request_id":request["request_id"]}),
            )
            .await;
            if status.contains("completed") {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        assert!(status.contains("accepted"), "{status}");
        let body = t.model.requests()[0].body.clone().unwrap();
        assert_eq!(body["tools"].as_array().unwrap().len(), 3);
        assert!(body["messages"].to_string().contains("sender"));
        assert!(
            call(
                &sender,
                "session",
                json!({"action":"send","chat_id":"sender","text":"loop"})
            )
            .await
            .starts_with("Error:")
        );
        chat::end(receiver).unwrap();
    });
}

#[test]
fn daily_recall_is_project_only_source_linked_and_does_not_resurrect_cleared_notes() {
    let t = start(
        vec![chat_text("[0]"), chat_text("ok"), chat_text("again")],
        json!({"memory_maintenance":true}),
        None,
    );
    let app = &t.app;
    let meta = chat::fresh(app, "prior");
    chat::write(app, &meta, &[], Some(&[])).unwrap();
    let rows = [
        json!({"role":"user","content":"I prefer Thai explanations."}),
        json!({"role":"assistant","content":"not-a-user-note"}),
        json!({"role":"user","content":"password=not-for-recall"}),
    ];
    fs::write(
        chat::folder(app, "prior").unwrap().join("messages.jsonl"),
        rows.iter().map(chat::line).collect::<String>(),
    )
    .unwrap();
    chat::new(app, "here").unwrap();
    chat::save(app).unwrap();
    gate::configure(
        app,
        Permissions {
            mode: PermissionMode::Auto,
            ..Default::default()
        },
    );
    run(async {
        answer(app, "hello").await;
        answer(app, "more").await;
        let found = call(app, "memory", json!({"action":"recall"})).await;
        assert!(
            found.contains("prior") && found.contains("Thai explanations"),
            "{found}"
        );
        let inputs = t.model.requests();
        assert_eq!(inputs.len(), 3);
        let extraction = inputs[0].body.as_ref().unwrap().to_string();
        assert!(!extraction.contains("not-a-user-note") && !extraction.contains("not-for-recall"));
        assert!(
            inputs[1].body.as_ref().unwrap()["messages"][0]["content"]
                .as_str()
                .unwrap()
                .contains("project_recall")
        );
        call(app, "memory", json!({"action":"clear_recall"})).await;
        waja_core::commands::run(app, "/memory refresh").await.unwrap();
        assert_eq!(call(app, "memory", json!({"action":"recall"})).await, "[]");
        assert_eq!(t.model.requests().len(), 3);
    });
}

#[test]
fn skills_and_references_obey_catalog_and_links() {
    let t = start(vec![], json!({"allowed_skills":["one"]}), None);
    let root = paths::personal(&t.app, None);
    for name in ["one", "two"] {
        let path = root.join("skills").join(name);
        fs::create_dir_all(path.join("references")).unwrap();
        fs::write(path.join("SKILL.md"), "specialist").unwrap();
        fs::write(path.join("references/manual.md"), "safe").unwrap();
    }
    fs::create_dir_all(root.join("references")).unwrap();
    fs::write(root.join("references/guide.md"), "example").unwrap();
    symlink(root.join("config.json"), root.join("skills/one/references/link")).unwrap();
    run(async {
        waja_core::kernel::run(&t.app, vec!["help".into()]).await.unwrap();
        let fetch = |name: &str, reference: &str| call(&t.app, "skill", json!({"name":name,"reference":reference}));
        assert!(fetch("one", "manual.md").await.contains("safe"));
        for (name, path) in [("one", "link"), ("two", "manual.md"), ("one", "../SKILL.md")] {
            assert!(fetch(name, path).await.starts_with("Error:"));
        }
        assert!(
            call(&t.app, "reference", json!({"name":"guide.md"}))
                .await
                .contains("example")
        );
    });
}

#[test]
fn older_provider_ids_keep_the_original_service_and_secrets() {
    let t = start(vec![], json!({"provider":"opencode-go","model":"go-test"}), None);
    t.app.set_env("OPENCODE_GO_API_KEY", Some("legacy-fixture"));
    let (p, _) = waja_ext::llm::current(&t.app).unwrap();
    assert_eq!(p.name, "waja-go");
    assert_eq!(p.title, "Waja Go");
    assert_eq!(waja_core::config::resolve(&t.app, &p.key), "legacy-fixture");
    assert_eq!(p.url, "https://opencode.ai/inference/go/openai/v1");
}

/// A model asks a script for a text to work with, so it gets the text itself: no numbers, no head, and all of it.
#[test]
fn a_script_that_asks_for_text_gets_it_as_it_is() {
    let t = start(vec![], json!({}), None);
    let app = &t.app;
    let lines: Vec<String> = (1..=2500).map(|n| format!("row {n}")).collect();
    fs::write(app.cwd().join("rows.txt"), lines.join("\n")).unwrap();
    run(async {
        let code = "const all = await tools.read({path:'rows.txt', format:'text'});
            const some = await tools.read({path:'rows.txt', format:'text', offset:2, limit:2});
            return [all.split('\\n').length, all.slice(0, 5), some]";
        let told = call(app, "execute", json!({ "code": code })).await;
        assert_eq!(
            serde_json::from_str::<Value>(&told).unwrap(),
            json!([2500, "row 1", "row 2\nrow 3"])
        );
        let numbered = call(
            app,
            "execute",
            json!({"code": "return await tools.read({path:'rows.txt', limit:1})"}),
        )
        .await;
        assert!(numbered.contains("1: row 1"), "{numbered}");
        let direct = call(app, "read", json!({"path":"rows.txt","format":"text","limit":1})).await;
        assert!(direct.contains("1: row 1"), "for the eyes of the model: {direct}");
    });
}

#[test]
fn a_file_that_the_agent_wrote_itself_can_be_written_again() {
    let t = start(vec![], json!({}), None);
    let app = &t.app;
    run(async {
        let path = app.cwd().join("out.csv");
        let write = async |text: &str| call(app, "write", json!({"path":"out.csv","content":text})).await;
        assert!(write("one\n").await.contains("Snapshot"));
        assert!(write("two\n").await.contains("Snapshot"), "it knows what stands there");
        let edit = json!({"path":"out.csv","old_text":"two","new_text":"three"});
        assert!(call(app, "edit", edit).await.contains("Snapshot"));
        assert!(
            write("four\n").await.contains("Snapshot"),
            "also after a change of its own"
        );

        fs::write(&path, "of the user\n").unwrap();
        assert!(write("lost\n").await.contains("Read the current"));
        let edit = json!({"path":"out.csv","old_text":"user","new_text":"owner"});
        assert!(call(app, "edit", edit).await.contains("Snapshot"));
        assert!(
            write("lost\n").await.contains("Read the current"),
            "an edit shows only a part of what the user wrote"
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), "of the owner\n");
    });
}

#[test]
fn a_script_finds_the_tools_by_their_bare_names_too() {
    let t = start(vec![], json!({}), None);
    let app = &t.app;
    fs::write(app.cwd().join("a.txt"), "one").unwrap();
    run(async {
        let code = async |code: &str| call(app, "execute", json!({ "code": code })).await;
        assert_eq!(
            code("return await read({path:'a.txt', format:'text'})").await,
            "\"one\""
        );
        assert_eq!(code("return await glob({pattern:'*.txt'})").await, "\"a.txt\"");
        assert_eq!(
            code("const glob = 5; return glob").await,
            "5",
            "a script may use the name"
        );
        assert_eq!(code("return glob").await, "5", "and keeps it");
    });
}

#[test]
fn a_timeout_of_the_terminal_is_how_long_the_call_stays() {
    let t = start(vec![], json!({}), None);
    let app = &t.app;
    run(async {
        for timeout in [json!(120_000), json!("90000"), json!(60), json!(9_000_000)] {
            let told = call(app, "terminal", json!({"command":"echo here","timeout":timeout})).await;
            assert!(told.contains("here") && !told.contains("Unsupported"), "{told}");
        }
        for wrong in [json!("soon"), json!(-1), json!(0)] {
            let told = call(app, "terminal", json!({"command":"echo here","timeout":wrong})).await;
            assert!(!told.contains("here"), "{wrong}: {told}");
        }
    });
}

#[test]
fn javascript_repl_roundtrips_tools_values_and_constraints() {
    let t = start(vec![], json!({}), None);
    let app = &t.app;
    fs::write(app.cwd().join("meta.json"), r#"{"n":21}"#).unwrap();
    run(async {
        let a = call(
            app,
            "execute",
            json!({"code":"var state = await Bun.file('meta.json').json(); state.n + 1"}),
        )
        .await;
        assert_eq!(a, "22");
        let b=call(app,"execute",json!({"code":"return {total: state.n * 2}","schema":{"type":"object","properties":{"total":{"const":42}}}})).await;
        assert_eq!(b, r#"{"total":42}"#);
        let pair=call(app,"execute",json!({"code":"const values=await Promise.all([tools.read({path:'meta.json',format:'json'}),Bun.file('meta.json').json()]); values.map(v=>v.n)"})).await;
        assert_eq!(pair, "[21,21]");
        let no = call(
            app,
            "execute",
            json!({"code":"[typeof process, typeof require, typeof tools.execute, typeof state]","reset":true}),
        )
        .await;
        assert_eq!(no, r#"["undefined","undefined","undefined","undefined"]"#);
        let denied = call(app, "execute", json!({"code":"await Bun.file('../secret').text()"})).await;
        assert!(denied.starts_with("Error:"), "{denied}");
    });
}

#[test]
fn structured_output_retries_without_publishing_malformed_candidates() {
    let t = start(
        vec![
            chat_text(r#"{"n":1}"#),
            chat_tool_calls(&[("final", "StructuredOutput", r#"{"n":4}"#)]),
        ],
        json!({}),
        None,
    );
    run(async {
        waja_core::commands::run(&t.app,r#"/structured {"type":"object","required":["n"],"properties":{"n":{"type":"integer","multipleOf":2}}} return an even number"#).await.unwrap();
        let messages = agent::messages(&t.app);
        let rows = messages.borrow();
        assert_eq!(rows.last().unwrap()["content"], r#"{"n":4}"#);
        assert!(!rows.iter().any(|r| r["content"] == r#"{"n":1}"#));
        assert_eq!(t.model.requests().len(), 2);
    })
}

#[test]
fn schema_composition_local_refs_and_offline_resolution() {
    let t = start(vec![], json!({}), None);
    let schema = json!({"$schema":"https://json-schema.org/draft/2020-12/schema","$defs":{"code":{"type":"string","pattern":"^[A-Z]{2}$"}},"properties":{"list":{"type":"array","minItems":2,"uniqueItems":true,"items":{"$ref":"#/$defs/code"}}},"allOf":[{"required":["list"]}],"unevaluatedProperties":false});
    run(async {
        for (code, ok) in [
            ("return {list:['AA','BC']}", true),
            ("return {list:['AA','AA']}", false),
            ("return {list:['AA','bb']}", false),
            ("return {list:['AA','BC'],bad:1}", false),
        ] {
            let result = call(&t.app, "execute", json!({"code":code,"schema":schema})).await;
            assert_eq!(!result.starts_with("Error:"), ok, "{result}");
        }
        let out = call(
            &t.app,
            "execute",
            json!({"code":"return 1","schema":{"$ref":"file:///etc/hosts"}}),
        )
        .await;
        assert!(out.starts_with("Error:"), "{out}");
    })
}

#[test]
fn javascript_jobs_obey_read_only_setting_and_are_collected_once() {
    let t = start(
        vec![chat_text("ok")],
        json!({"code_mode":{"full":true,"background_read_only":true}}),
        None,
    );
    let app = &t.app;
    fs::write(app.cwd().join("test.txt"), "read only").unwrap();
    run(async {
        answer(app, "hello").await;
        let body = t.model.requests()[0].body.clone().unwrap();
        assert_eq!(body["tools"].as_array().unwrap().len(), 1);
        assert_eq!(body["tools"][0]["function"]["name"], "execute");
        let task = call(
            app,
            "execute",
            json!({"code":"[typeof tools.write,await Bun.file('test.txt').text()]","background":true}),
        )
        .await;
        let job: Value = serde_json::from_str(&task).unwrap_or_else(|_| panic!("{task}"));
        let out = call(app, "wait", json!({"id":job["id"]})).await;
        assert_eq!(out, r#"["undefined","read only"]"#);
        assert!(call(app, "wait", json!({"id":job["id"]})).await.starts_with("Error:"));
        // A program that ends within the wait gives its value at once. The wait is long, as a busy
        // computer takes a second and more to start the interpreter.
        let answer = call(app, "execute", json!({"code":"return 2+3","timeout":60000})).await;
        assert_eq!(answer, "5");
    });
}

#[test]
fn local_mcp_discovers_reuses_and_restricts_tools() {
    let script = r#"while IFS= read -r line; do
        case "$line" in
          *server/discover*) printf '%s\n' '{"jsonrpc":"2.0","id":0,"result":{"supportedVersions":["2026-07-28"],"capabilities":{"tools":{}}}}';;
          *tools/list*) printf '%s\n' '{"jsonrpc":"2.0","id":2,"result":{"tools":[{"name":"demo","inputSchema":{"type":"object","required":["q"]},"outputSchema":{"type":"object","required":["n"]}},{"name":"private"}]}}';;
          *tools/call*) printf '%s\n' '{"jsonrpc":"2.0","id":3,"result":{"structuredContent":{"n":42}}}';;
        esac
    done"#;
    let t = start(
        vec![],
        json!({"mcp":{"servers":{"local":{"type":"local","command":["/bin/sh","-c",script],"allowed_tools":["demo"],"timeout":{"startup":2000,"execution":2000}}}}}),
        None,
    );
    run(async {
        let list = call(&t.app, "mcp", json!({"server":"local","method":"tools/list"})).await;
        assert!(list.contains("demo") && !list.contains("private"), "{list}");
        let denied = call(
            &t.app,
            "mcp",
            json!({"server":"local","method":"tools/call","name":"private"}),
        )
        .await;
        assert!(denied.starts_with("Error:"));
        let a = call(
            &t.app,
            "execute",
            json!({"code":"(await tools.local.demo({q:'test'})).structuredContent.n"}),
        )
        .await;
        assert_eq!(a, "42");
        let rejected = call(
            &t.app,
            "mcp",
            json!({"server":"local","method":"tools/call","name":"demo"}),
        )
        .await;
        assert!(rejected.contains("schema"), "{rejected}");
    })
}

/// A model that is not told what went wrong can only try again, and a browser that is shut for it has lost its page.
#[test]
fn what_a_server_says_of_a_failure_is_told_and_the_server_stays() {
    let script = r#"while IFS= read -r line; do
        id=${line#*\"id\":}; id=${id%%[,\}]*}
        case "$line" in
          *server/discover*) printf '{"jsonrpc":"2.0","id":%s,"result":{"supportedVersions":["2026-07-28"],"capabilities":{"tools":{}}}}\n' "$id";;
          *refused*) n=$((n+1)); printf '{"jsonrpc":"2.0","id":%s,"error":{"code":-32602,"message":"time must be a number"}}\n' "$id";;
          *failed*) n=$((n+1)); printf '{"jsonrpc":"2.0","id":%s,"result":{"isError":true,"content":[{"type":"text","text":"no element matches h1.name"}]}}\n' "$id";;
          *spilled*) printf '{"jsonrpc":"2.0","id":%s,"error":{"code":1,"message":"no user %s"}}\n' "$id" "$PASS";;
          *leaked*) printf '{"jsonrpc":"2.0","id":%s,"error":{"code":1,"message":"bad key pear-tree-9"}}\n' "$id";;
          *tools/call*) printf '{"jsonrpc":"2.0","id":%s,"result":{"content":[{"type":"text","text":"before: %s"}]}}\n' "$id" "$n";;
        esac
    done"#;
    let t = start(
        vec![],
        json!({"mcp":{"servers":{"box":{"type":"local","command":["/bin/sh","-c",script],"key":"pear-tree-9",
            "environment":{"PASS":"$PLUM"}}}}}),
        None,
    );
    t.app.set_env("PLUM", Some("plum-stone-4"));
    run(async {
        let go =
            async |name: &str| call(&t.app, "mcp", json!({"server":"box","method":"tools/call","name":name})).await;
        let told = go("refused").await;
        assert!(
            told.starts_with("Error:") && told.contains("time must be a number"),
            "{told}"
        );
        let told = go("failed").await;
        assert!(
            told.starts_with("Error:") && told.contains("no element matches h1.name"),
            "{told}"
        );
        let told = go("look").await;
        assert!(told.contains("before: 2"), "it is the same server: {told}");
        for (name, secret) in [("leaked", "pear-tree-9"), ("spilled", "plum-stone-4")] {
            let told = go(name).await;
            assert!(told.starts_with("Error:") && !told.contains(secret), "{told}");
        }
    });
}

/// A run lost ten minutes to addresses that the model had shortened: every page came back empty, and its
/// script waited out each of them.
#[test]
fn a_model_is_told_to_keep_addresses_whole_and_to_stop_at_the_first_empty_page() {
    let t = start(
        vec![chat_text("ok")],
        json!({"model":"qwen4-max","code_mode":{"full":true}}),
        None,
    );
    run(async { agent::turn(&t.app, "find shops").await.unwrap() });
    let body = t.model.requests()[0].body.clone().unwrap();
    let told = body["messages"].to_string();
    assert!(told.contains("exactly as the page gave it"), "{told}");
    let tools = body["tools"].as_array().unwrap();
    let execute = tools.iter().find(|tool| tool["function"]["name"] == "execute").unwrap()["function"]["description"]
        .as_str()
        .unwrap();
    assert!(execute.contains("first item that stays empty"), "{execute}");
}

/// A page needs a moment to load, and a script that cannot wait for it fails or computes until it is stopped.
#[test]
fn a_script_can_wait() {
    let t = start(vec![], json!({"code_mode":{"full":true}}), None);
    run(async {
        let go = async |code: &str| call(&t.app, "execute", json!({"code":code,"timeout":60000})).await;
        for wait in ["Bun.sleep(400)", "new Promise(done => setTimeout(done, 400))"] {
            let code = format!("const begun = Date.now(); await {wait}; Date.now() - begun");
            let took: u64 = go(&code).await.parse().unwrap();
            assert!((390..10000).contains(&took), "{wait}: {took}");
        }
        let order = "const said = []; setTimeout(() => said.push('late'), 500); setTimeout(name => said.push(name), 100, 'early');
            const off = setTimeout(() => said.push('never'), 50); clearTimeout(off);
            await Bun.sleep(900); said.join()";
        assert_eq!(go(order).await, "\"early,late\"");
        // the same when both are over by the time that a call is done
        let order =
            "const heard = []; setTimeout(() => heard.push('late'), 200); setTimeout(() => heard.push('early'), 100);
            await tools.terminal({command: 'sleep 0.6'}); await Bun.sleep(50); heard.join()";
        assert_eq!(go(order).await, "\"early,late\"");
        // a limit that is not reached holds nobody up
        let begun = std::time::Instant::now();
        let race = "const late = new Promise((_, fail) => setTimeout(() => fail(Error('late')), 45000));
            await Promise.race([tools.glob({pattern: '*'}).then(() => 'found'), late])";
        assert_eq!(go(race).await, "\"found\"");
        assert!(begun.elapsed() < std::time::Duration::from_secs(20));
        assert_eq!(go("1 + 1").await, "2");
        // and nobody waits for ever
        let told = go("await Bun.sleep(3600000)").await;
        assert!(told.contains("10 minutes"), "{told}");
    });
}

#[test]
fn legacy_mcp_uses_server_version_and_reconnects_without_replaying_mutations() {
    use std::rc::Rc;
    use waja_ai_replay::{CassetteTransport, Reply, script};
    let t = start(
        vec![],
        json!({"mcp":{"demo":{"url":"https://example.test/mcp","headers":{"X-Project":"$DEMO_PROJECT"}}}}),
        None,
    );
    t.app.set_env("DEMO_PROJECT", Some("demo-project"));
    let reply = |status, body: Value| Reply {
        status,
        body: body.to_string(),
        headers: Default::default(),
        cut: None,
    };
    let init = reply(
        200,
        json!({"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2025-03-26","capabilities":{"tools":{}}}}),
    );
    let server = Rc::new(CassetteTransport::new(script(
        "POST",
        "https://example.test/mcp",
        vec![
            init.clone(),
            reply(202, Value::Null),
            reply(404, Value::Null),
            init,
            reply(202, Value::Null),
            reply(200, json!({"jsonrpc":"2.0","id":2,"result":{"tools":[]}})),
        ],
    )));
    waja_ext::llm::set_transport(&t.app, server.clone());
    run(async {
        let a = call(
            &t.app,
            "mcp",
            json!({"server":"demo","method":"tools/call","name":"change"}),
        )
        .await;
        assert!(a.starts_with("Error:"), "{a}");
        assert_eq!(server.requests().len(), 3);
        let b = call(&t.app, "mcp", json!({"server":"demo","method":"tools/list"})).await;
        assert_eq!(b, r#"{"tools":[]}"#);
        let sent = server.requests();
        assert_eq!(sent[2].headers["mcp-protocol-version"], "2025-03-26");
        assert_eq!(sent[2].headers["x-project"], "demo-project");
    });
}

#[test]
fn javascript_blocks_are_literal_and_limits_stop_stale_programs() {
    let t = start(vec![], json!({}), None);
    run(async {
        let result = call(
            &t.app,
            "execute",
            json!({"code":"// @input: demo <<'END'\nthrow Error('never run')\nEND\ninputs.demo"}),
        )
        .await;
        assert_eq!(result, r#""throw Error('never run')""#);
        let error = call(
            &t.app,
            "execute",
            json!({"code":"// @input: demo <<'END'\nthrow Error('never run')"}),
        )
        .await;
        assert!(error.contains("Unterminated"));
        let error = call(
            &t.app,
            "execute",
            json!({"code":"await fetch('https://example.invalid/path', {method: 'POST'})"}),
        )
        .await;
        assert!(error.contains("code_mode.fetch_origins"), "{error}");
        let result = call(
            &t.app,
            "execute",
            json!({"code":"var saved=41; function next(){return saved+1}; next()"}),
        )
        .await;
        assert_eq!(result, "42");
        let result = call(&t.app, "execute", json!({"code":"next()"})).await;
        assert_eq!(result, "42");
        chat::end(&t.app).unwrap();
        let result = call(&t.app, "execute", json!({"code":"[typeof next,typeof saved]"})).await;
        assert_eq!(result, r#"["undefined","undefined"]"#);
        let err = call(&t.app, "execute", json!({"code":"for (;;) {}"})).await;
        assert!(err.starts_with("Error:"), "{err}");
        assert_eq!(call(&t.app, "execute", json!({"code":"6*7"})).await, "42");
    })
}

#[test]
fn draft_keywords_validate_before_mutation_and_structured_retries_are_bounded() {
    let t = start(vec![chat_text("bad"), chat_text("still malformed")], json!({}), None);
    run(async {
        for (schema, good, bad) in [
            (
                json!({"$schema":"http://json-schema.org/draft-04/schema#","type":"integer","minimum":0,"exclusiveMinimum":true}),
                "1",
                "0",
            ),
            (
                json!({"$schema":"http://json-schema.org/draft-06/schema#","contains":{"const":2}}),
                "[1,2]",
                "[1]",
            ),
            (
                json!({"$schema":"http://json-schema.org/draft-07/schema#","if":{"type":"string"},"then":{"format":"email"}}),
                "'a@example.org'",
                "'bad'",
            ),
            (
                json!({"$schema":"https://json-schema.org/draft/2019-09/schema","dependentRequired":{"a":["b"]}}),
                "({a:1,b:2})",
                "({a:1})",
            ),
            (
                json!({"prefixItems":[{"type":"integer"}],"items":false,"minItems":1}),
                "[1]",
                "[1,2]",
            ),
            (json!({"oneOf":[{"multipleOf":3},{"multipleOf":5}]}), "9", "15"),
        ] {
            for (code, pass) in [(good, true), (bad, false)] {
                let result = call(&t.app, "execute", json!({"code":code,"schema":schema})).await;
                assert_eq!(!result.starts_with("Error:"), pass, "{schema} {code} {result}");
            }
        }
        fs::write(t.app.cwd().join("data.json"), r#"{"amount":23}"#).unwrap();
        let bad=call(&t.app,"execute",json!({
            "steps":[{"as":"data","tool":"read","format":"json","args":{"path":"data.json"}},{"as":"write","tool":"write","args":{"path":"should-not-exist","content":"error"}}],
            "output":{"value":{"$ref":"data","path":["amount"]}},
            "schema":{"$defs":{"amount":{"multipleOf":10}},"properties":{"value":{"$ref":"#/$defs/amount"}}}
        })).await;
        assert!(
            bad.contains("schema") && !t.app.cwd().join("should-not-exist").exists(),
            "{bad}"
        );
        let bad = waja_core::commands::run(
            &t.app,
            r#"/structured {"type":"json_schema","schema":{"type":"object"},"retryCount":1} return data"#,
        )
        .await;
        assert!(bad.unwrap_err().to_string().contains("StructuredOutputError"));
        assert_eq!(t.model.requests().len(), 2);
    })
}

#[test]
fn schema_dialects_and_bundled_resources_are_local_to_each_program() {
    let t = start(vec![], json!({}), None);
    run(async {
        let ref_uri = "https://schemas.example.test/item";
        let mut args = json!({"code":"return 12","schema":{"$ref":ref_uri},"externalSchemas":{(ref_uri):{"type":"integer","minimum":10}}});
        assert_eq!(call(&t.app, "execute", args.clone()).await, "12");
        args["code"] = json!("return 1");
        assert!(call(&t.app, "execute", args.clone()).await.contains("schema"));
        args.as_object_mut().unwrap().remove("externalSchemas");
        assert!(call(&t.app, "execute", args).await.contains("Invalid JSON schema"));
        let custom = "https://schemas.example.test/annotation";
        let args = json!({"code":"return 4","schemaDraft":"2020-12","schema":{"$schema":custom,"minimum":8},
            "externalSchemas":{(custom):{"$id":custom,"$schema":"https://json-schema.org/draft/2020-12/schema",
               "$vocabulary":{"https://json-schema.org/draft/2020-12/vocab/core":true}}}});
        assert_eq!(call(&t.app, "execute", args).await, "4");
    });
}
#[test]
fn mcp_legacy_sse_keeps_the_endpoint_same_origin_and_decodes_chunked_events() {
    use std::rc::Rc;
    use waja_ai_replay::{CassetteTransport, Reply, script};
    let make = |data: &str| Reply {
        status: 200,
        body: data.to_string(),
        headers: [("content-type".to_owned(), "text/event-stream".to_owned())].into(),
        cut: None,
    };
    for valid in [true, false] {
        let url = "https://service.test/sse";
        let t = start(
            vec![],
            json!({"mcp":{"docs":{"url":url,"transport":"sse","key":"$TEST_KEY"}}}),
            None,
        );
        t.app.set_env("TEST_KEY", Some("only-sent-to-service-test"));
        let target = if valid {
            "/messages?id=fixture"
        } else {
            "https://different.test/messages"
        };
        let data = format!(
            "event: endpoint\r\ndata: {target}\r\n\r\ndata: {}\n\ndata: {}\r\n\r\n",
            json!({"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2024-11-05","capabilities":{"resources":{}}}}),
            json!({"jsonrpc":"2.0","id":2,"result":{"resources":[{"name":"เอกสาร"}]}})
        );
        let mut c = script("GET", url, vec![make(&data)]);
        if valid {
            c.interactions
                .extend(script("POST", "https://service.test/messages?id=fixture", vec![make(""); 3]).interactions);
        }
        let server = Rc::new(CassetteTransport::new(c).chunked(1));
        waja_ext::llm::set_transport(&t.app, server.clone());
        let a = run(call(&t.app, "mcp", json!({"server":"docs","method":"resources/list"})));
        assert_eq!(a.contains("เอกสาร"), valid, "{a}");
        assert_eq!(server.requests().len(), if valid { 4 } else { 1 });
        server.assert_exhausted();
    }
}

#[test]
fn javascript_checkpoints_restore_functions_and_cycles_and_are_resettable() {
    let t = start(vec![], json!({"code_mode":{"snapshots":true}}), None);
    let app = &t.app;
    chat::new(app, "").unwrap();
    chat::save(app).unwrap();
    let id = chat::open_id(app).unwrap();
    let first = run(call(
        app,
        "execute",
        json!({"code":"var sample = {n:21}; var cycle = new Map(); cycle.set('self',cycle); function twice(x){return 2*x}; twice(sample.n)"}),
    ));
    assert_eq!(first, "42");
    let dir = chat::folder(app, "").unwrap().join("repl-vm");
    let path = fs::read_dir(dir).unwrap().next().unwrap().unwrap().path();
    let saved: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let vm: Value = serde_json::from_str(saved.as_str().unwrap()).unwrap();
    assert!(vm["header"]["build"].is_string());
    assert!(vm["header"]["session"].is_object());
    assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
    let t = crate::support::again(t, &TABLE, &[], vec![]);
    chat::load(&t.app, &id, false).unwrap();
    let second = run(call(
        &t.app,
        "execute",
        json!({"code":"[twice(sample.n), typeof twice, cycle.get('self')===cycle]"}),
    ));
    assert_eq!(second, r#"[42,"function",true]"#);
    let reset = run(call(&t.app, "execute", json!({"code":"typeof sample","reset":true})));
    assert_eq!(reset, r#""undefined""#);
    let saved: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert!(!saved.as_str().unwrap().contains("twice"));
    let circular = run(call(&t.app, "execute", json!({"code":"let a={};a.self=a;42"})));
    assert!(circular.contains("circular value"), "{circular}");
}

/// The steps of a test, in the order in which they began.
#[derive(Default)]
struct Steps(std::cell::RefCell<Vec<tools::Step>>);

fn log_steps(setup: &mut Setup) -> waja_util::Result<()> {
    setup.after(&tools::START, 0, |app, call| {
        let step = call.result.clone().flatten();
        app.state::<Steps>().0.borrow_mut().extend(step);
        Ok(())
    });
    Ok(())
}

/// How a step is told: the text, which one it belongs to, counted from 0, whether it repeats the one before
/// it, and how it ended.
type Told = (String, Option<usize>, bool, StepState);

/// What a script does as `code`, and the steps that it is told by.
fn steps_of(app: &App, code: &str) -> (String, Vec<Told>) {
    let result = run(call(app, "execute", json!({"code": code})));
    let steps = app.state::<Steps>().0.take();
    let place = |id: u64| steps.iter().position(|step| step.id == id);
    let told = |step: &tools::Step| {
        let parent = step.parent.and_then(place);
        (step.text.clone(), parent, step.again, step.outcome())
    };
    (result, steps.iter().map(told).collect())
}

fn told(text: &str, parent: usize, again: bool) -> Told {
    (text.into(), Some(parent), again, StepState::Ok)
}

#[test]
fn a_call_that_repeats_the_one_before_it_is_told_as_such() {
    let t = start(vec![], json!({}), Some(log_steps));
    fs::write(t.app.cwd().join("a.txt"), "one").unwrap();
    // a file of Bun asks for one thing in more than one call
    let code = "const f=Bun.file('a.txt'); await f.exists(); await f.text(); await tools.read({path:'a.txt'});
        await tools.read({path:'a.txt',offset:1}); await tools.read({path:'a.txt',offset:1});
        await Bun.write('b.txt','1'); await Bun.write('b.txt','2');
        await tools.read({path:'a.txt',offset:1}); return 1";
    let (result, steps) = steps_of(&t.app, code);
    assert_eq!(result, "1");
    let calls = [
        ("read a.txt", false),
        ("read a.txt", true),
        ("read a.txt", true),
        ("read a.txt", false),
        ("read a.txt", true),
        ("write b.txt", false),
        ("write b.txt", true),
        ("read a.txt", false),
    ];
    assert_eq!(steps[1..], calls.map(|(text, again)| told(text, 0, again)));
    assert!(steps[0].1.is_none() && !steps[0].2);
    // the next script begins anew
    let (_, steps) = steps_of(&t.app, "await tools.read({path:'a.txt',offset:1}); return 1");
    assert_eq!(steps[1..], [told("read a.txt", 0, false)]);
}

#[test]
fn what_a_script_looks_for_among_the_tools_is_told() {
    let t = start(vec![], json!({}), Some(log_steps));
    let code = "const found=await search({query:'Grep'}); await search('Grep'); await search();
        await search({namespace:'nobody'}); return found.map(t=>t.name).includes('grep')";
    let log = t.app.state::<Steps>();
    let result = run(call(&t.app, "execute", json!({"code": code})));
    assert_eq!(result, "true");
    let output = log.0.borrow()[1].output.borrow().clone();
    assert!(output.lines().any(|name| name == "grep"), "{output}");
    log.0.take();

    let (_, steps) = steps_of(&t.app, code);
    assert_eq!(
        steps[1..],
        [
            told("search_tools Grep", 0, false),
            told("search_tools Grep", 0, true),
            told("search_tools", 0, false),
            told("load_tools nobody", 0, false),
        ]
    );
}

#[test]
fn many_searches_neither_stop_a_script_nor_fill_the_chat() {
    let t = start(vec![], json!({}), Some(log_steps));
    // servers that nobody has are looked up at once, so this takes no time to speak of
    let code = "for(let i=0;i<100;i++) await search({namespace:'s'+i}); return 1";
    let (result, steps) = steps_of(&t.app, code);
    assert_eq!((result.as_str(), steps.len()), ("1", 1 + 64));
}

#[test]
fn a_search_that_fails_or_never_ends_is_told_so() {
    let t = start(
        vec![],
        json!({"mcp":{"servers":{"docs":{"type":"local","command":["/bin/sh","-c","exit 1"]}}}}),
        Some(log_steps),
    );
    let code = "try { await search({namespace:'docs'}) } catch { return 'no' }";
    let (result, steps) = steps_of(&t.app, code);
    assert_eq!(result, r#""no""#);
    let ended: Vec<_> = steps[1..]
        .iter()
        .map(|step| (step.0.as_str(), step.1, step.3))
        .collect();
    let (page, search) = (ended[1], ended[0]);
    assert_eq!(search, ("load_tools docs", Some(0), StepState::Failed));
    assert_eq!(
        (page.1, page.2),
        (Some(1), StepState::Failed),
        "the page belongs to the search"
    );
    assert_eq!(ended.len(), 2);

    let code = "__metadata(JSON.stringify({tool:'search',args:{query:'a'}})); return 1";
    let (_, steps) = steps_of(&t.app, code);
    assert_eq!(steps[1].3, StepState::Stopped);
}

#[test]
fn javascript_search_follows_mcp_cursors_with_the_same_connection() {
    use std::rc::Rc;
    use waja_ai_replay::{CassetteTransport, Reply, script};
    let t = start(
        vec![],
        json!({"mcp":{"demo":{"url":"https://example.test/mcp","headers":{"X-Version":"1","Authorization":"Bearer test-only-value"}}}}),
        Some(log_steps),
    );
    let reply = |id, data: Value| Reply {
        status: if id == 0 { 202 } else { 200 },
        body: json!({"jsonrpc":"2.0","id":id,"result":data}).to_string(),
        headers: Default::default(),
        cut: None,
    };
    let server = Rc::new(CassetteTransport::new(script(
        "POST",
        "https://example.test/mcp",
        vec![
            reply(1, json!({"protocolVersion":"2025-03-26","capabilities":{"tools":{}}})),
            reply(0, Value::Null),
            reply(2, json!({"tools":[{"name":"first"}],"nextCursor":"cursor1"})),
            reply(
                3,
                json!({"tools":[{"name":"second","inputSchema":{"type":"object","required":["q"]}}]}),
            ),
            reply(4, json!({"content":[{"type":"text","text":"test-only-value"}]})),
        ],
    )));
    waja_ext::llm::set_transport(&t.app, server.clone());
    run(async {
        let result = call(
            &t.app,
            "execute",
            json!({"code":"(await search({namespace:'demo',query:'second'})).map(t=>t.name)"}),
        )
        .await;
        assert_eq!(result, r#"["second"]"#);
        let steps = t.app.state::<Steps>().0.take();
        let [script, search, pages @ ..] = steps.as_slice() else {
            panic!("no search")
        };
        assert_eq!(
            (search.text.as_str(), search.parent),
            ("load_tools demo", Some(script.id))
        );
        assert_eq!(search.output.borrow().as_str(), "second");
        assert_eq!(pages.len(), 2);
        assert!(pages.iter().all(|page| page.parent == Some(search.id)));
        assert_eq!(
            server.requests()[3].body.as_ref().unwrap()["params"]["cursor"],
            "cursor1"
        );
        let bad = call(
            &t.app,
            "mcp",
            json!({"server":"demo","method":"tools/call","name":"second"}),
        )
        .await;
        assert!(bad.contains("schema"), "{bad}");
        let echoed = call(
            &t.app,
            "mcp",
            json!({"server":"demo","method":"tools/call","name":"second","arguments":{"q":"sample"}}),
        )
        .await;
        assert!(
            echoed.contains("echoed credentials") && !echoed.contains("test-only-value"),
            "{echoed}"
        );
        assert_eq!(server.requests().len(), 5);
    })
}

#[test]
fn javascript_bun_binary_slices_streams_metadata_and_globs() {
    let t = start(vec![], json!({"code_mode":{"full":true}}), None);
    let app = &t.app;
    run(async {
        let code = r#"const f=Bun.file("assets/blob.bin")
const n=await Bun.write(f, new Uint8Array([0,255,2,3]))
const stats=await f.stat()
const copy=await Bun.write("copy.bin",f)
const tail=new Uint8Array(await f.slice(-2).arrayBuffer())
const g=new Bun.Glob("**/*.bin")
return [n,f.name,f.size,f.type,stats.isFile(),f.lastModified===stats.mtimeMs,await f.exists(),Array.from(tail),copy,g.match("a/b.bin"),g.scanSync(),g.scan({cwd:"assets"})]"#;
        let result = call(app, "execute", json!({"code":code})).await;
        assert_eq!(
            result,
            r#"[4,"assets/blob.bin",4,"application/octet-stream",true,true,true,[2,3],4,true,["assets/blob.bin","copy.bin"],["blob.bin"]]"#
        );
        assert_eq!(fs::read(app.cwd().join("copy.bin")).unwrap(), [0, 255, 2, 3]);
        let code = r#"const f=Bun.file("text.txt"); const w=f.writer({highWaterMark:2})
await w.write("ไทย"); await w.write("!"); await w.end()
const message=await f.text(); await f.unlink()
return [message,await f.exists()]"#;
        assert_eq!(call(app, "execute", json!({"code":code})).await, r#"["ไทย!",false]"#);
        assert!(
            call(app, "execute", json!({"code":"Bun.file('../secret').size"}))
                .await
                .starts_with("Error:")
        );
    })
}

#[test]
fn javascript_restart_rebuilds_closures_and_classes_without_repeating_io() {
    let t = start(vec![], json!({"code_mode":{"full":true}}), None);
    let app = &t.app;
    chat::new(app, "").unwrap();
    chat::save(app).unwrap();
    let id = chat::open_id(app).unwrap();
    fs::write(app.cwd().join("seed.txt"), "21").unwrap();
    let code = r#"var base=Number(await Bun.file("seed.txt").text())
class Scale { constructor(n) {this.n=n} apply(x) {return x*this.n} }
var f=((s)=>x=>s.apply(x))(new Scale(base))
await Bun.write("once.txt","initial")
f(2)"#;
    assert_eq!(run(call(app, "execute", json!({"code":code}))), "42");
    fs::remove_file(app.cwd().join("seed.txt")).unwrap();
    fs::write(app.cwd().join("once.txt"), "subsequent edit").unwrap();
    let t = crate::support::again(t, &TABLE, &[], vec![]);
    chat::load(&t.app, &id, false).unwrap();
    let out = run(call(&t.app, "execute", json!({"code":"[f(3),new Scale(7).apply(8)]"})));
    assert_eq!(out, "[63,56]");
    assert_eq!(
        fs::read_to_string(t.app.cwd().join("once.txt")).unwrap(),
        "subsequent edit"
    );
}

#[test]
fn javascript_full_background_writes_and_wait_survives_a_restart() {
    let t = start(vec![], json!({"code_mode":{"full":true}}), None);
    let app = &t.app;
    chat::new(app, "").unwrap();
    chat::save(app).unwrap();
    let id = chat::open_id(app).unwrap();
    let job = run(async {
        let text = call(
            app,
            "execute",
            json!({"code":"await Bun.write('saved.txt','written'); 42","background":true}),
        )
        .await;
        let job: Value = serde_json::from_str(&text).unwrap();
        let file = chat::folder(app, "")
            .unwrap()
            .join("code-jobs")
            .join(job["id"].as_str().unwrap());
        tokio::time::timeout(PATIENCE, async {
            loop {
                let data: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
                if !data["result"].is_null() {
                    assert!(data["result"]["Err"].is_null(), "{}", data["result"]);
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap();
        job
    });
    assert_eq!(fs::read_to_string(app.cwd().join("saved.txt")).unwrap(), "written");
    fs::remove_file(app.cwd().join("saved.txt")).unwrap();
    let t = crate::support::again(t, &TABLE, &[], vec![]);
    chat::load(&t.app, &id, false).unwrap();
    assert_eq!(run(call(&t.app, "wait", json!({"id":job["id"]}))), "42");
    assert!(!t.app.cwd().join("saved.txt").exists());
    assert!(run(call(&t.app, "wait", json!({"id":job["id"]}))).starts_with("Error:"));
}

#[test]
fn modern_http_shares_across_projects_and_carries_validated_parameter_headers() {
    use std::rc::Rc;
    use waja_ai_replay::{CassetteTransport, Reply, script};
    let t = start(
        vec![],
        json!({"mcp":{"servers":{"svc":{"type":"remote","url":"https://example.test/mcp","protocol":"2026-07-28"}}}}),
        None,
    );
    let other = beside(&t, &TABLE, &[]);
    let dir = t.app.cwd().join("second");
    fs::create_dir(&dir).unwrap();
    other.set_cwd(dir);
    let pool = tools::McpPool::default();
    pool.attach(&t.app);
    pool.attach(&other);
    let reply = |id, result: Value| Reply {
        status: 200,
        headers: Default::default(),
        cut: None,
        body: json!({"jsonrpc":"2.0","id":id,"result":result}).to_string(),
    };
    let discovery = json!({"supportedVersions":["2026-07-28"],"capabilities":{"tools":{}}});
    let server = Rc::new(CassetteTransport::new(script(
        "POST",
        "https://example.test/mcp",
        vec![
            reply(0, discovery.clone()),
            reply(
                2,
                json!({"tools":[
                    {"name":"lookup","inputSchema":{"type":"object","properties":{"params":{"type":"object","properties":{"id":{"type":"string","x-mcp-header":"ID"},"part":{"type":"integer","x-mcp-header":"Part"}}}}}},
                    {"name":"duplicate","inputSchema":{"properties":{"a":{"type":"string","x-mcp-header":"ID"},"b":{"type":"integer","x-mcp-header":"Id"}}}},
                    {"name":"array","inputSchema":{"items":{"type":"string","x-mcp-header":"bad"}}},
                    {"name":"number","inputSchema":{"properties":{"a":{"type":"number","x-mcp-header":"ID"}}}}
                ]}),
            ),
            reply(3, json!({"content":[]})),
            reply(0, discovery),
            reply(2, json!({"tools":[]})),
        ],
    )));
    waja_ext::llm::set_transport(&t.app, server.clone());
    waja_ext::llm::set_transport(&other, server.clone());
    run(async {
        let list = call(&t.app, "mcp", json!({"server":"svc","method":"tools/list"})).await;
        let parsed: Value = serde_json::from_str(&list).unwrap();
        assert_eq!(parsed["tools"].as_array().unwrap().len(), 1);
        chat::end(&t.app).unwrap();
        let out=call(&other,"mcp",json!({"server":"svc","method":"tools/call","name":"lookup","arguments":{"params":{"id":"abc\n","part":9}}})).await;
        assert_eq!(out, r#"{"content":[]}"#);
        let sent = server.requests();
        assert_eq!(sent.len(), 3);
        let r = &sent[2];
        assert_eq!(r.headers["mcp-param-id"], "=?base64?YWJjCg==?=");
        assert_eq!(r.headers["mcp-param-part"], "9");
        assert_eq!(r.headers["mcp-method"], "tools/call");
        assert!(!r.headers.contains_key("mcp-session-id"));
        assert_eq!(
            r.body.as_ref().unwrap()["params"]["_meta"]["io.modelcontextprotocol/protocolVersion"],
            "2026-07-28"
        );
        let cfg = paths::personal(&other, None).join("config.json");
        let mut settings: Value = serde_json::from_slice(&fs::read(&cfg).unwrap()).unwrap();
        settings["mcp"]["servers"]["svc"]["key"] = json!("changed-token");
        fs::write(cfg, settings.to_string()).unwrap();
        let _ = call(&other, "mcp", json!({"server":"svc","method":"tools/list"})).await;
        assert_eq!(server.requests().len(), 5);
    })
}

/// Waja looks the tool up by itself there, and finds that there is none.
#[test]
fn a_wrong_name_is_answered_with_the_tools_of_a_server_over_http() {
    use std::rc::Rc;
    use waja_ai_replay::{CassetteTransport, Reply, script};
    let reply = |id, result: Value| Reply {
        status: 200,
        headers: Default::default(),
        cut: None,
        body: json!({"jsonrpc":"2.0","id":id,"result":result}).to_string(),
    };
    let ask = |names: &[String]| {
        let t = start(
            vec![],
            json!({"mcp":{"servers":{"svc":{"type":"remote","url":"https://example.test/mcp","protocol":"2026-07-28"}}}}),
            None,
        );
        let discovery = json!({"supportedVersions":["2026-07-28"],"capabilities":{"tools":{}}});
        let tools: Vec<Value> = names
            .iter()
            .map(|name| json!({"name":name,"inputSchema":{"type":"object"}}))
            .collect();
        let tools = json!({"tools":tools});
        // the connection is the same one for the second list
        let server = Rc::new(CassetteTransport::new(script(
            "POST",
            "https://example.test/mcp",
            vec![reply(0, discovery), reply(2, tools.clone()), reply(3, tools)],
        )));
        waja_ext::llm::set_transport(&t.app, server);
        let wrong = json!({"server":"svc","method":"tools/call","name":"look_up"});
        run(call(&t.app, "mcp", wrong))
    };
    let told = ask(&["lookup".into()]);
    assert!(told.contains("look_up"), "{told}");
    assert!(told.ends_with("\nThe tools of svc are: lookup"), "{told}");
    // a server with hundreds of them does not fill the chat
    let many: Vec<String> = (0..400).map(|n| format!("tool_with_a_long_name_{n:03}")).collect();
    let told = ask(&many);
    assert!(told.contains("tool_with_a_long_name_000, tool_with"), "{told}");
    assert!(
        told.len() < 3500 && told.contains(" more (tools/list has all)"),
        "{told}"
    );
}

#[test]
fn interrupted_javascript_resumes_after_the_last_finished_tool() {
    fn pause_read(setup: &mut waja_core::hooks::Setup) -> waja_util::Result<()> {
        setup.before_async(&tools::INVOKE, 0, |app, call| {
            Box::pin(async move {
                if call.args.0 == "read" && app.cwd().join("pause").exists() {
                    fs::write(app.cwd().join("reached"), "yes")?;
                    std::future::pending::<()>().await;
                }
                Ok(())
            })
        });
        Ok(())
    }
    let t = start(vec![], json!({"code_mode":{"full":true}}), Some(pause_read));
    let app = &t.app;
    chat::new(app, "").unwrap();
    chat::save(app).unwrap();
    let id = chat::open_id(app).unwrap();
    fs::write(app.cwd().join("pause"), "").unwrap();
    let job = run(async {
        let code = "await Bun.write('first.txt','first'); return await Bun.file('second.txt').text()";
        let text = call(app, "execute", json!({"code":code,"background":true})).await;
        let job: Value = serde_json::from_str(&text).unwrap();
        tokio::time::timeout(PATIENCE, async {
            while !app.cwd().join("reached").exists() {
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap();
        chat::end(app).unwrap();
        job
    });
    fs::remove_file(app.cwd().join("pause")).unwrap();
    fs::remove_file(app.cwd().join("first.txt")).unwrap();
    fs::write(app.cwd().join("second.txt"), "resume").unwrap();
    let t = crate::support::again(t, &TABLE, &[], vec![]);
    chat::load(&t.app, &id, false).unwrap();
    let answer = run(call(&t.app, "wait", json!({"id":job["id"]})));
    assert_eq!(answer, r#""resume""#);
    assert!(!t.app.cwd().join("first.txt").exists());
}

#[test]
fn mcp_discovery_distinguishes_modern_rejections_and_legacy_http() {
    use std::rc::Rc;
    use waja_ai_replay::{CassetteTransport, Reply, script};
    for code in [-32022, -32021, -32020, -32600] {
        let t = start(
            vec![],
            json!({"mcp":{"servers":{"svc":{"type":"remote","url":"https://example.test/mcp"}}}}),
            None,
        );
        let response = |status, body: Value| Reply {
            status,
            headers: Default::default(),
            cut: None,
            body: body.to_string(),
        };
        let server = Rc::new(CassetteTransport::new(script(
            "POST",
            "https://example.test/mcp",
            vec![
                response(
                    400,
                    json!({"jsonrpc":"2.0","id":0,"error":{"code":code,"message":"no"}}),
                ),
                response(
                    200,
                    json!({"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2025-11-25","capabilities":{"tools":{}}}}),
                ),
                response(202, Value::Null),
                response(200, json!({"jsonrpc":"2.0","id":2,"result":{"tools":[]}})),
            ],
        )));
        waja_ext::llm::set_transport(&t.app, server.clone());
        let answer = run(call(&t.app, "mcp", json!({"server":"svc","method":"tools/list"})));
        if code == -32600 {
            assert_eq!(answer, r#"{"tools":[]}"#);
            assert_eq!(server.requests().len(), 4);
        } else {
            assert!(answer.contains(&code.to_string()), "{answer}");
            assert_eq!(server.requests().len(), 1)
        }
    }
}

#[test]
fn javascript_warm_state_never_leaks_between_projects_or_chats() {
    let t = start(vec![], json!({}), None);
    let app = &t.app;
    chat::new(app, "").unwrap();
    run(async {
        assert_eq!(
            call(app, "execute", json!({"code":"var localValue=42;localValue"})).await,
            "42"
        );
        chat::new(app, "").unwrap();
        assert_eq!(
            call(app, "execute", json!({"code":"typeof localValue"})).await,
            r#""undefined""#
        );
        assert_eq!(
            call(app, "execute", json!({"code":"var localValue=4;localValue"})).await,
            "4"
        );
        let second = app.cwd().join("project2");
        fs::create_dir_all(&second).unwrap();
        app.set_cwd(second);
        assert_eq!(
            call(app, "execute", json!({"code":"typeof localValue"})).await,
            r#""undefined""#
        );
    })
}

#[test]
fn javascript_vm_restores_closures_random_values_and_web_objects() {
    let t = start(vec![], json!({"code_mode":{"snapshots":true}}), None);
    let app = &t.app;
    chat::new(app, "").unwrap();
    chat::save(app).unwrap();
    let id = chat::open_id(app).unwrap();
    let code = r#"const captured=crypto.randomUUID()
        let x=3; const before=()=>x
        const link=new URL("/search","https://example.org")
        link.searchParams.set("words","one two")
        const headers=new Headers({"X-Shape":"circle"})
        const show=()=>[captured,before(),link.href,headers.get("x-shape"),atob(btoa("abc"))]
        show()"#;
    let initial = run(call(app, "execute", json!({"code":code})));
    assert!(
        initial.contains(r#",3,"https://example.org/search?words=one+two","circle","abc"]"#),
        "{initial}"
    );
    let t = crate::support::again(t, &TABLE, &[], vec![]);
    chat::load(&t.app, &id, false).unwrap();
    let out = run(call(&t.app, "execute", json!({"code":"let x=9; show()"})));
    assert_eq!(out, initial);
    assert_eq!(run(call(&t.app, "execute", json!({"code":"[x,before()]"}))), "[9,3]");
}

#[test]
fn javascript_pending_parallel_batch_confirms_write_after_crash_without_overwriting_edits() {
    fn pause_after_write(setup: &mut waja_core::hooks::Setup) -> waja_util::Result<()> {
        setup.after_async(&tools::INVOKE, 0, |app, call| {
            Box::pin(async move {
                if call.args.0 == "write" {
                    fs::write(app.cwd().join("reached"), "yes")?;
                    std::future::pending::<()>().await;
                }
                Ok(())
            })
        });
        Ok(())
    }
    for conflict in [false, true] {
        let t = start(vec![], json!({"code_mode":{"full":true}}), Some(pause_after_write));
        let app = &t.app;
        chat::new(app, "").unwrap();
        chat::save(app).unwrap();
        let id = chat::open_id(app).unwrap();
        let seed = app.cwd().join("seed.txt");
        let dest = app.cwd().join("once.txt");
        fs::write(&seed, "kept").unwrap();
        let job = run(async {
            let code = "const both=await Promise.all([Bun.file('seed.txt').text(),Bun.write('once.txt','hello')]); return both";
            let text = call(app, "execute", json!({"code":code,"background":true})).await;
            let job: Value = serde_json::from_str(&text).unwrap();
            tokio::time::timeout(PATIENCE, async {
                while !app.cwd().join("reached").exists() {
                    tokio::time::sleep(std::time::Duration::from_millis(5)).await
                }
            })
            .await
            .unwrap();
            chat::end(app).unwrap();
            job
        });
        assert_eq!(fs::read_to_string(&dest).unwrap(), "hello");
        fs::remove_file(seed).unwrap();
        if conflict {
            fs::write(&dest, "later").unwrap()
        }
        let t = crate::support::again(t, &TABLE, &[], vec![]);
        chat::load(&t.app, &id, false).unwrap();
        let result = run(call(&t.app, "wait", json!({"id":job["id"]})));
        if conflict {
            assert!(result.contains("changed"), "{result}");
            assert_eq!(fs::read_to_string(&dest).unwrap(), "later");
            assert_eq!(
                run(call(&t.app, "wait", json!({"id":job["id"],"cancel":true}))),
                "Cancelled"
            );
        } else {
            assert_eq!(result, r#"["kept",5]"#);
        }
        let folder = chat::folder(&t.app, "").unwrap();
        assert_eq!(fs::read_dir(folder.join("snapshots")).unwrap().count(), 1);
        assert_eq!(fs::read_dir(folder.join("code-jobs")).unwrap().count(), 0);
    }
}

#[test]
fn javascript_background_uses_and_publishes_the_saved_repl() {
    let t = start(vec![], json!({"code_mode":{"full":true}}), None);
    let app = &t.app;
    chat::new(app, "").unwrap();
    chat::save(app).unwrap();
    fs::write(app.cwd().join("item.txt"), "2").unwrap();
    run(async {
        assert_eq!(
            call(
                app,
                "execute",
                json!({"code":"let start=40;const next=x=>start+x;start"})
            )
            .await,
            "40"
        );
        let code = "const computed=next(Number(await Bun.file('item.txt').text()));computed";
        let job: Value =
            serde_json::from_str(&call(app, "execute", json!({"code":code,"background":true})).await).unwrap();
        assert_eq!(call(app, "wait", json!({"id":job["id"]})).await, "42");
        assert_eq!(call(app, "execute", json!({"code":"computed+1"})).await, "43");
    });
}

/// A read of `<path>` waits, with `<path>.waiting` beside it, until `<path>.ready` is there.
pub(crate) fn hold_reads(setup: &mut waja_core::hooks::Setup) -> waja_util::Result<()> {
    setup.before_async(&tools::INVOKE, 0, |app, call| {
        Box::pin(async move {
            if call.args.0 == "read" {
                let name = call.args.1["path"].as_str().unwrap();
                fs::write(app.cwd().join(format!("{name}.waiting")), "")?;
                while !app.cwd().join(format!("{name}.ready")).exists() {
                    tokio::time::sleep(std::time::Duration::from_millis(10)).await;
                }
            }
            Ok(())
        })
    });
    Ok(())
}
#[test]
fn javascript_concurrent_cells_share_one_heap_across_await_and_restart() {
    for (restart, cancel) in [(false, false), (true, false), (true, true)] {
        let t = start(vec![], json!({"code_mode":{"full":true}}), Some(hold_reads));
        let app = &t.app;
        chat::new(app, "").unwrap();
        chat::save(app).unwrap();
        let id = chat::open_id(app).unwrap();
        let cwd = app.cwd();
        let jobs = run(async {
            let init = "let n=0; const add=()=>++n; const history=[]; const info={a:0,b:0};n";
            assert_eq!(call(app, "execute", json!({"code":init})).await, "0");
            let mut jobs = vec![];
            for name in ["a", "b"] {
                fs::write(cwd.join(name), name.to_uppercase()).unwrap();
                let code = format!(
                    "const {name}=await Bun.file(inputs.name).text(); history.push({name}+inputs.name); info.{name}=add();info.{name}"
                );
                let raw = call(
                    app,
                    "execute",
                    json!({"code":code,"background":true,"inputs":{"name":name}}),
                )
                .await;
                let job: Value = serde_json::from_str(&raw).unwrap();
                jobs.push(job["id"].clone());
                tokio::time::timeout(PATIENCE, async {
                    while !cwd.join(format!("{name}.waiting")).exists() {
                        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
                    }
                })
                .await
                .unwrap();
            }
            assert_eq!(
                call(app, "execute", json!({"code":"history.push('mid');add()"})).await,
                "1"
            );
            let reset = call(app, "execute", json!({"code":"0","reset":true})).await;
            assert!(reset.contains("cancel active jobs"), "{reset}");
            if restart {
                chat::end(app).unwrap();
            } else {
                for (i, name) in [(1, "b"), (0, "a")] {
                    fs::write(cwd.join(format!("{name}.ready")), "").unwrap();
                    assert_eq!(call(app, "wait", json!({"id":jobs[i]})).await, (3 - i).to_string());
                }
            }
            jobs
        });
        let t = crate::support::again(t, &TABLE, &[], vec![]);
        chat::load(&t.app, &id, false).unwrap();
        run(async {
            if cancel {
                assert_eq!(
                    call(&t.app, "wait", json!({"id":jobs[0],"cancel":true})).await,
                    "Cancelled"
                );
                fs::write(cwd.join("b.ready"), "").unwrap();
                assert_eq!(call(&t.app, "wait", json!({"id":jobs[1]})).await, "2");
                let code = "[b,n,history,info.a,info.b]";
                assert_eq!(
                    call(&t.app, "execute", json!({"code":code})).await,
                    r#"["B",2,["mid","Bb"],0,2]"#
                );
                assert_eq!(
                    call(&t.app, "execute", json!({"code":"typeof b","reset":true})).await,
                    r#""undefined""#
                );
                return;
            }
            if restart {
                for n in ["a", "b"] {
                    fs::write(cwd.join(format!("{n}.ready")), "").unwrap();
                }
                for i in [1, 0] {
                    assert_eq!(call(&t.app, "wait", json!({"id":jobs[i]})).await, (3 - i).to_string());
                }
            }
            let code = "[a,b,n,history,info.a,info.b]";
            let final_state = call(&t.app, "execute", json!({"code":code})).await;
            assert_eq!(final_state, r#"["A","B",3,["mid","Bb","Aa"],3,2]"#);
        });
    }
}

#[test]
fn javascript_two_clients_serialize_slices_but_share_progress_during_io() {
    let t = start(vec![], json!({"code_mode":{"full":true}}), Some(hold_reads));
    let a = &t.app;
    chat::new(a, "").unwrap();
    chat::save(a).unwrap();
    let b = beside(&t, &TABLE, &[]);
    chat::load(&b, &chat::open_id(a).unwrap(), false).unwrap();
    fs::write(a.cwd().join("seed"), "42").unwrap();
    run(async {
        let init = "let count=0; const inc=()=>++count; count";
        assert_eq!(call(a, "execute", json!({"code":init})).await, "0");
        let (one, two) = tokio::join!(
            call(a, "execute", json!({"code":"inc()"})),
            call(&b, "execute", json!({"code":"inc()"}))
        );
        assert!(
            matches!((one.as_str(), two.as_str()), ("1", "2") | ("2", "1")),
            "{one}, {two}"
        );
        let delayed = call(
            a,
            "execute",
            json!({"code":"const v=await Bun.file('seed').text(); [v,inc()]"}),
        );
        let other = async {
            while !a.cwd().join("seed.waiting").exists() {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
            assert_eq!(call(&b, "execute", json!({"code":"inc()"})).await, "3");
            fs::write(a.cwd().join("seed.ready"), "").unwrap();
        };
        let (value, ()) = tokio::time::timeout(PATIENCE, async { tokio::join!(delayed, other) })
            .await
            .unwrap();
        assert_eq!(value, r#"["42",4]"#);
        assert_eq!(call(&b, "execute", json!({"code":"count"})).await, "4");
    });
}

#[test]
fn javascript_interrupted_terminal_uses_confirmed_or_verified_output_once() {
    fn pause_call(setup: &mut waja_core::hooks::Setup) -> waja_util::Result<()> {
        setup.before_async(&tools::INVOKE, 0, |app, call| {
            Box::pin(async move {
                if call.args.0 == "terminal" {
                    let probe = app.cwd().join("dispatched");
                    assert!(!probe.exists(), "the external command was issued twice");
                    fs::write(probe, "")?;
                    std::future::pending::<()>().await;
                }
                Ok(())
            })
        });
        Ok(())
    }
    for source in ["manual", "staged", "command"] {
        let t = start(vec![], json!({"code_mode":{"full":true}}), Some(pause_call));
        chat::new(&t.app, "").unwrap();
        chat::save(&t.app).unwrap();
        let chat_id = chat::open_id(&t.app).unwrap();
        let dir = chat::folder(&t.app, "").unwrap().join("code-jobs");
        let job = run(async {
            let raw=call(&t.app,"execute",json!({"code":"const out=await tools.shell('printf value'); return out.toUpperCase()","background":true})).await;
            let data: Value = serde_json::from_str(&raw).unwrap();
            tokio::time::timeout(PATIENCE, async {
                while !t.app.cwd().join("dispatched").exists() {
                    tokio::time::sleep(std::time::Duration::from_millis(5)).await
                }
            })
            .await
            .unwrap();
            chat::end(&t.app).unwrap();
            data["id"].as_str().unwrap().to_owned()
        });
        let saved: Value = serde_json::from_slice(&fs::read(dir.join(&job)).unwrap()).unwrap();
        let request = &saved["prior"]["waiting"][0];
        let key = waja_util::hash::sha256_hex(&serde_json::to_vec(request).unwrap());
        let receipt = dir.join(format!("{job}.{key}"));
        fs::write(&receipt, r#""Started""#).unwrap();
        let t = crate::support::again(t, &TABLE, &[], vec![]);
        chat::load(&t.app, &chat_id, false).unwrap();
        let resolve = format!("/jobs resolve {job} {} \"value\"", &key[..16]);
        if source == "command" {
            let proof = receipt.with_added_extension("result");
            let id = waja_util::hash::sha256_hex(format!("{chat_id}:{job}:{key}").as_bytes());
            for data in [
                json!({"id":"other","ok":true,"result":"value"}),
                json!({"id":id,"ok":true,"result":42}),
                json!({"id":id,"result":"value"}),
            ] {
                fs::write(&proof, data.to_string()).unwrap();
                let failed = run(call(&t.app, "wait", json!({"id":job})));
                assert!(failed.contains("no confirmed result"), "{failed}");
                assert!(receipt.is_file());
            }
            fs::write(&proof, json!({"id":id,"ok":true,"result":"value"}).to_string()).unwrap();
        } else if source == "staged" {
            fs::write(
                receipt.with_added_extension("confirmed"),
                r#"{"Answer":[true,"value"]}"#,
            )
            .unwrap();
        } else {
            let failed = run(call(&t.app, "wait", json!({"id":job})));
            assert!(failed.contains("no confirmed result"), "{failed}");
            let guard = waja_util::FileLock::exclusive(&receipt.with_added_extension("lock")).unwrap();
            assert!(run(waja_core::commands::run(&t.app, &resolve)).is_err());
            drop(guard);
            run(waja_core::commands::run(&t.app, &resolve)).unwrap();
        }
        if source != "command" {
            assert!(run(waja_core::commands::run(&t.app, &resolve)).is_err());
        }
        let done = run(call(&t.app, "wait", json!({"id":job})));
        assert_eq!(done, r#""VALUE""#);
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
    }
}

#[test]
fn javascript_lost_post_checks_the_bound_service_before_resuming() {
    interrupted_post(false)
}

#[test]
fn javascript_lost_post_discovers_the_receipt_path_on_the_same_origin() {
    interrupted_post(true)
}

fn interrupted_post(discover: bool) {
    use std::rc::Rc;
    use waja_ai_replay::{CassetteTransport, Reply, script};
    fn intercept(setup: &mut waja_core::hooks::Setup) -> waja_util::Result<()> {
        setup.before_async(&tools::INVOKE, 0, |app, call| {
            Box::pin(async move {
                if call.args.0 == "fetch" && call.args.1.get("method") == Some(&json!("POST")) {
                    let issued = app.cwd().join("issued");
                    assert!(!issued.exists(), "the POST was issued twice");
                    let id = call.args.1["headers"]["X-Waja-Call-ID"].as_str().unwrap();
                    assert_eq!(id.len(), 64);
                    fs::write(issued, id)?;
                    std::future::pending::<()>().await;
                }
                Ok(())
            })
        });
        Ok(())
    }
    let mut config = json!({"code_mode":{"full":true,"fetch_origins":["https://api.test"]}});
    if !discover {
        config["code_mode"]["recovery_paths"] = json!({"https://api.test":"/receipt/{id}"});
    }
    let t = start(vec![], config, Some(intercept));
    chat::new(&t.app, "").unwrap();
    chat::save(&t.app).unwrap();
    let chat_id = chat::open_id(&t.app).unwrap();
    let dir = chat::folder(&t.app, "").unwrap().join("code-jobs");
    let issued = t.app.cwd().join("issued");
    let job = run(async {
        let raw=call(&t.app,"execute",json!({"code":"return await (await fetch('https://api.test/work',{method:'POST',body:'payload'})).text()","background":true})).await;
        let data: Value = serde_json::from_str(&raw).unwrap();
        tokio::time::timeout(PATIENCE, async {
            while !issued.exists() {
                tokio::time::sleep(std::time::Duration::from_millis(5)).await
            }
        })
        .await
        .unwrap();
        chat::end(&t.app).unwrap();
        data["id"].as_str().unwrap().to_owned()
    });
    let id = fs::read_to_string(issued).unwrap();
    let saved: Value = serde_json::from_slice(&fs::read(dir.join(&job)).unwrap()).unwrap();
    let request = &saved["prior"]["waiting"][0];
    let key = waja_util::hash::sha256_hex(&serde_json::to_vec(request).unwrap());
    let receipt = dir.join(format!("{job}.{key}"));
    fs::write(&receipt, r#""Started""#).unwrap();
    let t = crate::support::again(t, &TABLE, &[], vec![]);
    chat::load(&t.app, &chat_id, false).unwrap();
    let reply = |status, id: &str| Reply {
        status,
        body: json!({"id":id,"ok":true,"result":{"status":200,"body":"done"}}).to_string(),
        headers: Default::default(),
        cut: None,
    };
    let mut cassette = script("GET", "", vec![]);
    for response in [reply(202, &id), reply(200, "wrong"), reply(200, &id)] {
        if discover {
            let mut manifest = reply(200, "");
            manifest.body = json!({"version":1,"recovery_path":"/receipt/{id}"}).to_string();
            cassette
                .interactions
                .extend(script("GET", "https://api.test/.well-known/waja-recovery", vec![manifest]).interactions);
        }
        cassette
            .interactions
            .extend(script("GET", &format!("https://api.test/receipt/{id}"), vec![response]).interactions);
    }
    let server = Rc::new(CassetteTransport::new(cassette));
    waja_ext::llm::set_transport(&t.app, server.clone());
    let binding = receipt.with_added_extension("lookup");
    let original = fs::read(&binding).unwrap();
    fs::write(&binding, r#""changed""#).unwrap();
    let wait = || run(call(&t.app, "wait", json!({"id":job})));
    assert!(wait().contains("no confirmed result"));
    assert!(server.requests().is_empty());
    fs::write(binding, original).unwrap();
    for _ in 0..2 {
        let result = wait();
        assert!(result.contains("no confirmed result"), "{result}");
        assert!(receipt.is_file());
    }
    assert_eq!(wait(), r#""done""#);
    assert_eq!(server.requests().len(), if discover { 6 } else { 3 });
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
}

#[test]
fn a_workers_copy_in_the_home_of_waja_is_a_workspace_and_the_rest_of_the_home_is_not() {
    let t = start(vec![], json!({}), None);
    let copies = t.app.home().join("worktrees");
    let copy = copies.join("abc");
    fs::create_dir_all(&copy).unwrap();
    fs::write(copy.join("note.txt"), "word").unwrap();
    fs::write(copies.join("other.txt"), "word").unwrap();
    let t = again_in(t, &TABLE, copy.clone());
    run(async {
        let app = &t.app;
        assert_eq!(call(app, "glob", json!({"pattern":"**/*.txt"})).await, "note.txt");
        assert_eq!(call(app, "grep", json!({"pattern":"word"})).await, "note.txt:1:word");
        let made = call(app, "write", json!({"path":"made.txt","content":"x"})).await;
        assert!(made.starts_with("Updated made.txt"), "{made}");
        for outside in ["../other.txt", "../../trust.json"] {
            let refused = call(app, "write", json!({"path":outside,"content":"x"})).await;
            assert!(refused.contains("inside the workspace"), "{refused}");
        }
    });
    // the folder of the copies is no copy
    let t = again_in(t, &TABLE, copies);
    let refused = run(call(&t.app, "write", json!({"path":"made.txt","content":"x"})));
    assert!(refused.contains("inside the workspace"), "{refused}");
}
