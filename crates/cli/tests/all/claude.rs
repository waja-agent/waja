//! `waja --claude-gate`: what Claude Code asks before a tool, and the worker that answers.

use std::path::Path;
use std::time::Duration;

use serde_json::{Value, json};
use waja_core::testing::run;
use waja_plugins::claude::door::{ARGUMENT, Door};
use waja_util::child::Tended;

const LONG: Duration = Duration::from_secs(20);

/// The server, as Claude Code starts it.
struct Server(Tended);

impl Server {
    fn new(folder: &Path) -> Server {
        let env = [("HOME".to_string(), "/nowhere".to_string())];
        let args = [ARGUMENT.to_string(), folder.display().to_string()];
        let program = Path::new(env!("CARGO_BIN_EXE_waja"));
        Server(Tended::spawn(program, &args, &env, Path::new("/")).unwrap())
    }

    async fn asks(&mut self, id: impl Into<Value>, method: &str, params: Value) {
        let line = json!({"jsonrpc": "2.0", "id": id.into(), "method": method, "params": params});
        self.0.write(&line.to_string()).await.unwrap();
    }

    async fn wants(&mut self, id: u64, tool: &str, input: Value) {
        let asks = json!({"tool_name": tool, "input": input, "tool_use_id": format!("toolu_{id}")});
        self.asks(id, "tools/call", json!({"name": "approve", "arguments": asks}))
            .await;
    }

    async fn says(&mut self) -> Value {
        let line = tokio::time::timeout(LONG, self.0.read()).await.expect("in time");
        serde_json::from_str(&line.unwrap().expect("a line")).unwrap()
    }

    /// The id that is answered, and what Claude Code gets.
    async fn verdict(&mut self) -> (Value, Value) {
        let said = self.says().await;
        let text = said["result"]["content"][0]["text"].as_str().unwrap();
        (said["id"].clone(), serde_json::from_str(text).unwrap())
    }
}

#[test]
fn it_is_a_server_with_one_tool() {
    run(async {
        let door = Door::open().unwrap();
        let mut server = Server::new(door.folder());
        // the first question of Claude Code 2.1.358, which this server does not know
        server.asks("probe-1", "server/discover", json!({})).await;
        let said = server.says().await;
        assert_eq!(
            (&said["id"], &said["error"]["code"]),
            (&json!("probe-1"), &json!(-32601))
        );
        server.0.write("no json").await.unwrap();
        server
            .0
            .write(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#)
            .await
            .unwrap();
        server
            .asks(0, "initialize", json!({"protocolVersion": "2025-06-18"}))
            .await;
        let said = server.says().await;
        assert_eq!(
            (&said["id"], &said["result"]["protocolVersion"]),
            (&json!(0), &json!("2025-06-18"))
        );
        server.asks(1, "tools/list", json!({})).await;
        let tools = server.says().await["result"]["tools"].clone();
        assert_eq!(tools.as_array().unwrap().len(), 1);
        assert_eq!(tools[0]["name"], "approve");
    });
}

#[test]
fn a_yes_gives_back_just_what_was_asked_for() {
    run(async {
        let mut door = Door::open().unwrap();
        let mut server = Server::new(door.folder());
        let input = json!({"z": 1, "command": "echo \"ก\"\n", "a": {"b": [1.5, null, true]}});
        server.wants(1, "Bash", input.clone()).await;
        let asked = door.next().await;
        assert_eq!((asked.id.as_str(), asked.tool.as_str()), ("toolu_1", "Bash"));
        assert_eq!(Value::Object(asked.input.clone()), input);
        asked.answer(None).await;
        let (id, verdict) = server.verdict().await;
        assert_eq!(id, 1);
        assert_eq!(
            verdict.to_string(),
            json!({"behavior": "allow", "updatedInput": input}).to_string()
        );

        server.wants(2, "Bash", input).await;
        door.next().await.answer(Some("not that")).await;
        assert_eq!(
            server.verdict().await.1,
            json!({"behavior": "deny", "message": "not that"})
        );
    });
}

#[test]
fn two_questions_wait_side_by_side() {
    run(async {
        let mut door = Door::open().unwrap();
        let mut server = Server::new(door.folder());
        server.wants(1, "Read", json!({"file_path": "a"})).await;
        let first = door.next().await;
        server.wants(2, "Read", json!({"file_path": "b"})).await;
        let second = door.next().await;
        second.answer(None).await;
        let (id, verdict) = server.verdict().await;
        assert_eq!((id, &verdict["updatedInput"]["file_path"]), (json!(2), &json!("b")));
        first.answer(Some("no")).await;
        let (id, verdict) = server.verdict().await;
        assert_eq!((id, &verdict["behavior"]), (json!(1), &json!("deny")));
    });
}

#[test]
fn nobody_there_is_a_no() {
    run(async {
        let mut door = Door::open().unwrap();
        let folder = door.folder().to_path_buf();
        let mut server = Server::new(&folder);
        // a question that is let go of
        server.wants(1, "Read", json!({"file_path": "a"})).await;
        drop(door.next().await);
        assert_eq!(server.verdict().await.1["behavior"], "deny");
        // the worker ends while one is open
        server.wants(2, "Read", json!({"file_path": "a"})).await;
        let open = door.next().await;
        drop((open, door));
        assert_eq!(server.verdict().await.1["behavior"], "deny");
        assert!(!folder.exists(), "the socket is gone");
        // and is not there any more
        server.wants(3, "Read", json!({"file_path": "a"})).await;
        let (_, verdict) = server.verdict().await;
        assert_eq!(verdict["behavior"], "deny");
        assert!(verdict["message"].as_str().unwrap().contains("cannot be reached"));
    });
}

#[test]
fn a_folder_that_others_can_open_is_not_used() {
    run(async {
        let dir = waja_util::TempDir::new("waja-gate").unwrap();
        let mode = <std::fs::Permissions as std::os::unix::fs::PermissionsExt>::from_mode(0o755);
        std::fs::set_permissions(dir.path(), mode).unwrap();
        let mut server = Server::new(dir.path());
        assert_eq!(server.0.read().await.unwrap(), None);
        let ended = server.0.ended().await;
        assert!(ended.contains("Unsafe local socket directory"), "{ended}");
    });
}

#[test]
fn the_socket_is_for_the_user_alone() {
    run(async {
        let door = Door::open().unwrap();
        let mode = std::os::unix::fs::PermissionsExt::mode(&door.folder().metadata().unwrap().permissions());
        assert_eq!(mode & 0o777, 0o700);
    });
}
