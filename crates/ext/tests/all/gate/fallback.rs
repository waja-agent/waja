use super::*;
use std::os::unix::fs::{PermissionsExt, symlink};
use waja_protocol::{PermissionMode, Permissions};

fn program(bin: &Path, name: &str, body: &str) {
    let path = bin.join(name);
    std::fs::write(&path, format!("#!/bin/bash\n{body}\n")).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

fn isolated(policy: Permissions) -> T {
    let t = begin(vec![], Some(answering));
    let bin = t.app.cwd().join("bin");
    std::fs::create_dir(&bin).unwrap();
    symlink("/bin/bash", bin.join("bash")).unwrap();
    t.app.set_env("PATH", Some(bin.to_str().unwrap()));
    gate::configure(&t.app, policy);
    t
}

#[test]
fn lookup_preserves_status_and_only_lists_installed_candidates() {
    let t = isolated(Permissions::default());
    let app = &t.app;
    program(&app.cwd().join("bin"), "node", "> unexpected");
    run(async {
        let probe = |command: &str| call(app, json!({"command":command}));
        let r = probe("command -v deno").await.unwrap();
        assert_eq!(r.ok, Some(false), "{}", r.text);
        assert!(
            r.text.contains("deno not found") && r.text.contains("Available candidate: node"),
            "{}",
            r.text
        );
        assert!(!r.text.contains("candidate: bun"));
        assert!(r.text.contains("[exit code 1]"));
        assert!(!app.cwd().join("unexpected").exists());
        let r = probe("command -v deno || command -v node").await.unwrap();
        assert_eq!(r.ok, Some(true), "{}", r.text);
        assert!(!r.text.contains("candidate:"));
        program(&app.cwd().join("bin"), "deno", "> unexpected");
        let r = probe("command -v deno").await.unwrap();
        assert_eq!(r.ok, Some(true));
        assert!(r.text.ends_with("/deno"));
        assert!(!app.cwd().join("unexpected").exists());
    });
    assert!(asked(&t).is_empty());
    chat::end(app).unwrap();
}

#[test]
fn substitutes_only_missing_programs_and_preserves_the_real_result() {
    for mode in [PermissionMode::Auto, PermissionMode::Bypass] {
        let t = isolated(Permissions {
            mode,
            ..Default::default()
        });
        let app = &t.app;
        let bin = app.cwd().join("bin");
        std::fs::write(app.cwd().join("ผล test.txt"), "data").unwrap();
        run(async {
            let probe = |command: &str| call(app, json!({"command":command}));
            program(&bin, "shasum", "> unexpected");
            let system = Path::new("/usr/bin/shasum");
            for bits in [256, 512] {
                let r = probe(&format!("sha{bits}sum 'ผล test.txt'")).await.unwrap();
                if system.exists() {
                    assert_eq!(r.ok, Some(true), "{}", r.text);
                    assert!(r.text.contains(&format!("Using shasum -a {bits}")));
                    let expected = std::process::Command::new(system)
                        .current_dir(app.cwd())
                        .args(["-a", &bits.to_string(), "ผล test.txt"])
                        .output()
                        .unwrap();
                    assert!(expected.status.success());
                    assert_eq!(
                        r.text.lines().last().unwrap(),
                        String::from_utf8(expected.stdout).unwrap().trim_end()
                    );
                } else {
                    assert_eq!(r.ok, Some(false));
                    assert!(r.text.contains("[exit code 127]"), "{}", r.text);
                }
            }
            let missing = probe("sha512sum missing").await.unwrap();
            assert_eq!(missing.ok, Some(false), "{}", missing.text);
            program(&bin, "sha256sum", "exit 8");
            let r = probe("sha256sum missing").await.unwrap();
            assert_eq!(r.ok, Some(false));
            assert_eq!(r.text, "[exit code 8]");
            assert!(!app.cwd().join("unexpected").exists());
        });
        assert!(asked(&t).is_empty());
        chat::end(app).unwrap();
    }
}

#[test]
fn fallback_does_not_expand_permission_scope() {
    let other = TempDir::new("waja-tool-test").unwrap();
    let t = isolated(Permissions::default());
    let app = &t.app;
    program(&app.cwd().join("bin"), "shasum", "> unexpected");
    symlink(other.path(), app.cwd().join("link")).unwrap();
    run(async {
        let r = call(app, json!({"command":"sha256sum .env"})).await.unwrap();
        assert_eq!(r.text, REFUSED);
        assert_eq!(asked(&t).len(), 1);
        // Auto runs these as they are, without the program that would stand in for a missing one
        for command in [
            "sha512sum link/file",
            "sha256sum ../file",
            "sha256sum x; touch b",
            "sha512sum --check list",
        ] {
            let r = call(app, json!({"command":command})).await.unwrap();
            assert!(r.prevented.is_none(), "{command}: {}", r.text);
            assert!(r.text.contains("[exit code 127]"), "{command}: {}", r.text);
        }
        gate::configure(
            app,
            Permissions::read(
                &json!({"defaultMode":"auto","permissions":{"rules":[{"action":"shell","resource":"shasum *","effect":"deny"}]}}),
            ),
        );
        // nothing stands in for a missing program where rules are set
        let r = call(app, json!({"command":"sha256sum file"})).await.unwrap();
        assert!(r.text.contains("[exit code 127]"), "{}", r.text);
    });
    assert!(!app.cwd().join("unexpected").exists());
    assert_eq!(asked(&t).len(), 1);
    chat::end(app).unwrap();
}
