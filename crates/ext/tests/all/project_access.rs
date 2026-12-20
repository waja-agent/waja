//! The same narrowly recognized project edits are available in both forms of Full access.

use std::cell::Cell;

use serde_json::{Value, json};
use waja_core::{App, hooks::Setup, testing::run};
use waja_ext::{chat, gate, tools};
use waja_protocol::{PermissionMode as Mode, Permissions};
use waja_util::Result;

use crate::support::{T, start};

const DOCUMENT: &str = "python3 - <<'PY'\nopen('first.txt','w').write('one')\nPY";
const INLINE: &str = r#"python3 -c "open('second.txt','w').write('two')""#;

#[derive(Default)]
struct Prompts(Cell<usize>);

fn begin(policy: Permissions) -> T {
    fn refuse(setup: &mut Setup) -> Result<()> {
        setup.before(&gate::ASK, 0, |app, call| {
            let count = app.state::<Prompts>();
            count.0.set(count.0.get() + 1);
            call.result = Some(gate::Allow::No);
            Ok(())
        });
        Ok(())
    }
    let t = start(vec![], json!({}), Some(refuse));
    t.app.set_env("PATH", Some("/usr/bin:/bin"));
    gate::configure(&t.app, policy);
    t
}

async fn invoke(app: &App, args: Value) -> Option<bool> {
    tools::invoke(app, "terminal", args.as_object().unwrap().clone())
        .await
        .unwrap()
        .ok
}

#[test]
fn startup_and_live_full_access_run_recognized_project_edits_without_prompts() {
    for mode in [Mode::Bypass, Mode::Auto] {
        let t = begin(Permissions {
            mode,
            ..Default::default()
        });
        let app = &t.app;
        if mode == Mode::Auto {
            assert!(gate::set_turn_access(app, true));
        }
        run(async {
            for command in [DOCUMENT, INLINE] {
                assert_eq!(invoke(app, json!({"command":command})).await, Some(true), "{mode:?}");
            }
        });
        assert_eq!(std::fs::read_to_string(app.cwd().join("first.txt")).unwrap(), "one");
        assert_eq!(std::fs::read_to_string(app.cwd().join("second.txt")).unwrap(), "two");
        assert_eq!(app.state::<Prompts>().0.get(), 0);
        assert!(t.model.requests().is_empty());
        chat::end(app).unwrap();
    }
}

#[test]
fn startup_full_access_keeps_project_edits_inside_the_same_bounds() {
    let t = begin(Permissions {
        mode: Mode::Bypass,
        ..Default::default()
    });
    let app = &t.app;
    let target = app.cwd().join("original.txt");
    std::fs::write(&target, "original").unwrap();
    std::os::unix::fs::symlink(&target, app.cwd().join("link.txt")).unwrap();
    run(async {
        for args in [
            json!({"command":DOCUMENT,"background":true}),
            json!({"command":INLINE,"reset":true}),
            json!({"command":DOCUMENT.replace("first.txt", ".env")}),
            json!({"command":INLINE.replace("second.txt", "link.txt")}),
            json!({"command":INLINE.replace("second.txt", ".hidden")}),
            json!({"command":format!("{INLINE} && touch other")}),
            json!({"command":format!("{DOCUMENT}\ntouch other")}),
            json!({"command":DOCUMENT.replace("open(", "import os\nopen(")}),
        ] {
            assert_eq!(invoke(app, args.clone()).await, Some(false), "{args}");
        }
    });
    for name in ["first.txt", "second.txt", ".env", ".hidden", "other"] {
        assert!(!app.cwd().join(name).exists(), "{name}");
    }
    assert_eq!(std::fs::read_to_string(target).unwrap(), "original");
    chat::end(app).unwrap();
}

#[test]
fn startup_full_access_obeys_explicit_restrictions_on_project_edits() {
    for (permissions, prompts) in [
        (json!({"alwaysAsk":true}), 2),
        (json!({"disableBypassPermissionsMode":"disable"}), 2),
        (json!({"denyInsteadOfPrompting":true}), 0),
        (
            json!({"rules":[{"action":"shell","resource":"python3 *","effect":"ask"}]}),
            2,
        ),
        (
            json!({"rules":[{"action":"shell","resource":"python3 *","effect":"deny"}]}),
            0,
        ),
    ] {
        let t = begin(Permissions::read(
            &json!({"defaultMode":"bypassPermissions","permissions":permissions}),
        ));
        let app = &t.app;
        run(async {
            for command in [DOCUMENT, INLINE] {
                assert_eq!(
                    invoke(app, json!({"command":command})).await,
                    Some(false),
                    "{permissions}"
                );
            }
        });
        assert_eq!(app.state::<Prompts>().0.get(), prompts, "{permissions}");
        assert!(!app.cwd().join("first.txt").exists() && !app.cwd().join("second.txt").exists());
        chat::end(app).unwrap();
    }
}
