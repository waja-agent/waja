//! `query quota`: a program that stands for the Codex CLI, and OpenCode on a fake transport.

use std::cell::RefCell;
use std::os::unix::fs::PermissionsExt;
use std::rc::Rc;
use std::time::{Duration, Instant};

use futures_util::future::LocalBoxFuture;
use futures_util::{FutureExt, StreamExt};
use serde_json::{Value, json};
use waja_ai::{HttpRequest, HttpResponse, LlmError, Transport};
use waja_core::boot::{self, Table};
use waja_core::kernel;
use waja_core::testing::{World, run};
use waja_ext::llm;
use waja_protocol::{Query, Quota, QuotaState, decode_query};

const TABLE: Table = Table {
    modules: waja_ext::MODULES,
    plugins: waja_plugins::PLUGINS,
};
const NOW: i64 = 1_800_000_000;

struct OpenCode {
    answer: (u16, String),
    asked: RefCell<Vec<HttpRequest>>,
}

impl Transport for OpenCode {
    fn send(&self, request: HttpRequest) -> LocalBoxFuture<'_, Result<HttpResponse, LlmError>> {
        self.asked.borrow_mut().push(request);
        let (status, body) = self.answer.clone();
        let body = futures_util::stream::iter([Ok(body.into_bytes())]).boxed_local();
        async move {
            Ok(HttpResponse {
                status,
                headers: vec![],
                body,
            })
        }
        .boxed_local()
    }
}

fn opencode(status: u16, body: Value) -> Rc<OpenCode> {
    Rc::new(OpenCode {
        answer: (status, body.to_string()),
        asked: RefCell::default(),
    })
}

/// A home whose `PATH` has a `codex` that is this shell script.
fn with_codex(script: &str) -> World {
    with_program("codex", script)
}

fn with_program(name: &str, script: &str) -> World {
    let world = World::new();
    let folder = world.dir.path().join("programs");
    std::fs::create_dir(&folder).unwrap();
    let program = folder.join(name);
    std::fs::write(&program, format!("#!/bin/sh\n{script}\n")).unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    world
}

/// A `codex` that answers the two questions, the second with `answer`.
fn answering(answer: &str) -> String {
    format!(
        r#"[ "$1" = app-server ] || exit 1
read hello
echo '{{"method":"news","params":{{}}}}'
echo '{{"id":0,"result":{{}}}}'
read ready
read ask
case "$ask" in *account/rateLimits/read*) echo '{answer}';; esac
read rest"#
    )
}

fn quota(world: &World, opencode: &Rc<OpenCode>, env: &[(&str, &str)]) -> Vec<Quota> {
    let mut boot = world.boot();
    boot.argv = vec!["query".into(), "quota".into()];
    let programs = world.dir.path().join("programs").display().to_string();
    boot.env.insert("PATH".into(), format!("{programs}:/usr/bin:/bin"));
    boot.env
        .extend(env.iter().map(|(name, value)| (name.to_string(), value.to_string())));
    let app = boot::boot(boot, &TABLE, None).unwrap();
    llm::set_transport(&app, opencode.clone() as Rc<dyn Transport>);
    let code = run(async { kernel::run(&app, app.argv()).await.unwrap() });
    let (out, err) = (world.out.take(), world.err.take());
    assert_eq!((code, err.as_str()), (0, ""));
    assert!(!out.contains("s3cret"), "{out}");
    match decode_query(out.trim_end()) {
        Ok(Query::Quota(all)) => all,
        other => panic!("{other:?}"),
    }
}

fn silent() -> Rc<OpenCode> {
    opencode(500, json!({}))
}

fn windows(quota: &Quota) -> Vec<(&str, u64, Option<i64>)> {
    let of = |w| {
        let w: &waja_protocol::QuotaWindow = w;
        (w.name.as_str(), w.left(), w.resets)
    };
    quota.windows.iter().map(of).collect()
}

#[test]
fn codex_tells_each_window_that_the_plan_has() {
    let both = r#"{"id":1,"result":{"rateLimits":{"primary":{"usedPercent":26,"windowDurationMins":10080,"resetsAt":1800400000},"secondary":{"usedPercent":30.4,"windowDurationMins":300,"resetsAt":1800003600}}}}"#;
    let all = quota(&with_codex(&answering(both)), &silent(), &[]);
    let codex = &all[0];
    assert_eq!(
        (codex.id.as_str(), codex.state, codex.read),
        ("codex", QuotaState::Ok, Some(NOW))
    );
    assert_eq!(
        windows(codex),
        [
            ("five_hour", 70, Some(1_800_003_600)),
            ("week", 74, Some(1_800_400_000))
        ]
    );

    let one = r#"{"id":1,"result":{"rateLimits":{"primary":{"usedPercent":100,"windowDurationMins":43200,"resetsAt":null},"secondary":null}}}"#;
    let all = quota(&with_codex(&answering(one)), &silent(), &[]);
    assert_eq!(windows(&all[0]), [("month", 0, None)]);
}

#[test]
fn codex_that_tells_nothing_says_what_the_user_can_do() {
    let signed_out =
        r#"{"id":1,"error":{"code":-32600,"message":"codex account authentication required to read rate limits"}}"#;
    let odd = r#"{"id":1,"error":{"message":"s3cret"}}"#;
    let none = r#"{"id":1,"result":{"rateLimits":{"primary":null,"secondary":null}}}"#;
    for (script, state, help) in [
        (answering(signed_out), QuotaState::SignedOut, Some("codex login")),
        (answering(odd), QuotaState::Unreadable, None),
        (answering(none), QuotaState::Unreadable, None),
        ("exit 1".into(), QuotaState::Unreadable, None),
        ("echo no json; read x".into(), QuotaState::Unreadable, None),
    ] {
        let codex = quota(&with_codex(&script), &silent(), &[]).remove(0);
        assert_eq!((codex.state, codex.help.as_deref()), (state, help), "{script}");
        assert!(
            codex.why.is_some() && codex.windows.is_empty() && codex.read.is_none(),
            "{script}"
        );
    }
    let codex = quota(&World::new(), &silent(), &[]).remove(0);
    assert_eq!(codex.state, QuotaState::Missing);
}

#[test]
fn codex_gets_none_of_the_other_secrets_and_no_folder_of_a_project() {
    let world = with_codex("env > \"$HOME/seen\"; pwd >> \"$HOME/seen\"; exit 1");
    let env = [
        ("OPENAI_API_KEY", "s3cret"),
        ("ANTHROPIC_API_KEY", "s3cret"),
        ("CODEX_HOME", "/c"),
    ];
    quota(&world, &silent(), &env);
    let home = world.boot().user_home;
    let seen = std::fs::read_to_string(home.join("seen")).unwrap();
    assert!(!seen.contains("s3cret"), "{seen}");
    assert!(seen.contains("CODEX_HOME=/c"));
    assert!(seen.ends_with(&format!("{}\n", home.display())), "{seen}");
}

#[test]
fn codex_that_hangs_holds_up_nobody_for_long() {
    let go = opencode(200, json!({"usage": {"weekly": {"percent": 18}}}));
    let world = with_codex("exec sleep 60");
    let began = Instant::now();
    let mut boot = world.boot();
    boot.argv = vec!["query".into(), "quota".into()];
    let programs = world.dir.path().join("programs").display().to_string();
    boot.env.insert("PATH".into(), format!("{programs}:/usr/bin:/bin"));
    boot.env.insert("WAJA_GO_API_KEY".into(), "s3cret".into());
    let app = boot::boot(boot, &TABLE, None).unwrap();
    llm::set_transport(&app, go as Rc<dyn Transport>);
    let code = crate::support::run_paused(async { kernel::run(&app, app.argv()).await.unwrap() });
    assert_eq!(code, 0);
    assert!(
        began.elapsed() < Duration::from_secs(10),
        "the clock of the test moves on by itself"
    );
    let Ok(Query::Quota(all)) = decode_query(world.out.take().trim_end()) else {
        panic!("no quota");
    };
    assert_eq!((all[0].state, all[1].state), (QuotaState::Unreadable, QuotaState::Ok));
    assert!(all[0].why.as_deref().unwrap().contains("20 seconds"));
}

#[test]
fn opencode_go_is_asked_with_the_key_of_its_provider() {
    let limit = |percent: u64, resets: &str| json!({"status": "ok", "percent": percent, "resetsAt": resets});
    let go = opencode(
        200,
        json!({"usage": {
            "rolling": limit(30, "2027-01-15T09:00:00.000Z"),
            "weekly": limit(18, "2027-01-18T00:00:00Z"),
            "monthly": limit(9, "soon"),
        }}),
    );
    let all = quota(&World::new(), &go, &[("WAJA_GO_API_KEY", "s3cret")]);
    let ids: Vec<&str> = all.iter().map(|plan| plan.id.as_str()).collect();
    assert_eq!(ids, ["codex", "opencode-go", "claude-code"]);
    assert_eq!((all[1].id.as_str(), all[1].read), ("opencode-go", Some(NOW)));
    assert_eq!(
        windows(&all[1]),
        [
            ("five_hour", 70, Some(1_800_003_600)),
            ("week", 82, Some(1_800_230_400)),
            ("month", 91, None),
        ]
    );
    let asked = go.asked.borrow();
    assert_eq!(asked.len(), 1);
    assert_eq!(
        (asked[0].method, asked[0].url.as_str()),
        ("GET", "https://opencode.ai/inference/go/v1/usage")
    );
    let pass = asked[0].headers.iter().find(|(name, _)| name == "Authorization");
    assert_eq!(pass.unwrap().1, "Bearer s3cret");
}

#[test]
fn opencode_go_without_a_plan_says_why() {
    for (status, state) in [
        (401, QuotaState::SignedOut),
        (403, QuotaState::Unreadable),
        (500, QuotaState::Unreadable),
        (200, QuotaState::Unreadable), // an answer that tells of no window
    ] {
        let go = opencode(status, json!({"error": "s3cret"}));
        let all = quota(&World::new(), &go, &[("WAJA_GO_API_KEY", "s3cret")]);
        assert_eq!(all[1].state, state, "{status}");
        assert!(all[1].windows.is_empty() && all[1].why.is_some(), "{status}");
    }
    let go = silent();
    let all = quota(&World::new(), &go, &[]);
    assert_eq!(all[1].state, QuotaState::SignedOut);
    assert!(go.asked.borrow().is_empty(), "nobody is asked without a key");
}

#[test]
fn the_key_of_opencode_goes_nowhere_else() {
    for url in [
        "https://evil.test/",
        "http://opencode.ai/x",
        "https://opencode.ai.evil.test/",
    ] {
        let world = World::new();
        let folder = world.boot().home;
        std::fs::create_dir_all(&folder).unwrap();
        let config = json!({"providers": {"waja-go": {"url": url}}});
        std::fs::write(folder.join("config.json"), config.to_string()).unwrap();
        let go = silent();
        let all = quota(&world, &go, &[("WAJA_GO_API_KEY", "s3cret")]);
        assert_eq!(all[1].state, QuotaState::Unreadable, "{url}");
        assert!(go.asked.borrow().is_empty(), "{url}");
    }
}

#[test]
fn opencode_zen_is_there_only_for_who_has_it_and_is_not_asked() {
    let go = silent();
    let all = quota(&World::new(), &go, &[("WAJA_ZEN_API_KEY", "s3cret")]);
    assert_eq!(
        (all[2].id.as_str(), all[2].state),
        ("opencode-zen", QuotaState::Unreadable)
    );
    assert!(go.asked.borrow().is_empty());
}

// ---- Claude Code ----

const SIGNED_IN: &str =
    r#"[ "$1 $2" = "auth status" ] && echo '{"loggedIn":true,"authMethod":"claude.ai","email":"s3cret"}'"#;

/// A world with this `claude`, the switch on, and these numbers from its last work.
fn with_claude(script: &str, kept: &str) -> World {
    let world = with_program("claude", script);
    let home = world.boot().home;
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(home.join("claude-code.json"), r#"{"on":true}"#).unwrap();
    if !kept.is_empty() {
        std::fs::write(home.join("claude-code-quota.json"), kept).unwrap();
    }
    world
}

fn claude(world: &World) -> Quota {
    quota(world, &silent(), &[]).pop().unwrap()
}

#[test]
fn claude_code_tells_the_numbers_of_its_last_work() {
    let kept = json!({
        "five_hour": {"used": 37, "resets": 1_800_003_600, "read": NOW - 60},
        "week": {"used": 58, "resets": null, "read": NOW - 7200},
    });
    let plan = claude(&with_claude(SIGNED_IN, &kept.to_string()));
    assert_eq!((plan.id.as_str(), plan.state), ("claude-code", QuotaState::Ok));
    assert_eq!(plan.read, Some(NOW - 7200), "that of the oldest number");
    assert_eq!(
        windows(&plan),
        [("five_hour", 63, Some(1_800_003_600)), ("week", 42, None)]
    );
}

#[test]
fn claude_code_without_numbers_says_what_the_user_can_do() {
    let kept = r#"{"week":{"used":58,"resets":null,"read":1}}"#;
    let out = r#"echo '{"loggedIn":false,"authMethod":"none"}'; exit 1"#;
    for (script, kept, state, help) in [
        (out, kept, QuotaState::SignedOut, Some("claude auth login")),
        ("exit 1", kept, QuotaState::Unreadable, None),
        // signed in, but to what is billed by use
        (
            r#"echo '{"loggedIn":true,"authMethod":"api_key","apiKeySource":"ANTHROPIC_API_KEY"}'"#,
            kept,
            QuotaState::Unreadable,
            Some("claude auth login"),
        ),
        ("echo s3cret", kept, QuotaState::Unreadable, None),
        (SIGNED_IN, "", QuotaState::Unreadable, None),
        (SIGNED_IN, "{broken", QuotaState::Unreadable, None),
        (SIGNED_IN, r#"{"week":{"used":"58"}}"#, QuotaState::Unreadable, None),
    ] {
        let plan = claude(&with_claude(script, kept));
        assert_eq!((plan.state, plan.help.as_deref()), (state, help), "{script} {kept}");
        assert!(plan.windows.is_empty() && plan.why.is_some());
    }
    let world = with_claude(SIGNED_IN, kept);
    std::fs::remove_file(world.dir.path().join("programs/claude")).unwrap();
    let plan = claude(&world);
    assert_eq!(plan.state, QuotaState::Missing);
    assert_eq!(plan.help.as_deref(), Some("npm install -g @anthropic-ai/claude-code"));
}

/// Nothing of it is started before the user has switched it on.
#[test]
fn claude_code_is_not_asked_while_it_is_switched_off() {
    let world = with_claude(r#"touch "$HOME/started""#, "");
    let started = world.boot().user_home.join("started");
    claude(&world);
    assert!(started.exists());
    std::fs::remove_file(&started).unwrap();
    std::fs::remove_file(world.boot().home.join("claude-code.json")).unwrap();
    assert_eq!(claude(&world).state, QuotaState::Off);
    assert!(!started.exists());
}

#[test]
fn nothing_that_codex_started_goes_on_once_it_was_given_up() {
    // as npm installs it: a program that starts the real one, and waits for it
    let world = with_codex("sleep 47 & echo $! > \"$HOME/child\"; wait");
    let mut boot = world.boot();
    let child = boot.user_home.join("child");
    boot.argv = vec!["query".into(), "quota".into()];
    let programs = world.dir.path().join("programs").display().to_string();
    boot.env.insert("PATH".into(), format!("{programs}:/usr/bin:/bin"));
    let app = boot::boot(boot, &TABLE, None).unwrap();
    llm::set_transport(&app, silent() as Rc<dyn Transport>);
    let code = run(async { kernel::run(&app, app.argv()).await.unwrap() });
    assert_eq!(code, 0);
    let pid = std::fs::read_to_string(child).unwrap();
    let pid = pid.trim();
    let kill = |signal: &str| {
        std::process::Command::new("/bin/kill")
            .args([signal, pid])
            .output()
            .unwrap()
            .status
            .success()
    };
    let lives = kill("-0");
    kill("-9");
    assert!(!lives, "the program that codex started still runs");
}
