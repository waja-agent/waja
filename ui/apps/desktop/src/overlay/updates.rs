//! Only the desktop program enables release checks. Never pass user settings or credentials to GitHub.
use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};
use std::thread;

use rune::AppHandle;
use serde_json::Value;
use waja_app::Screen;
use waja_app::views::updates::Release;

const LATEST: &str = "https://api.github.com/repos/waja-agent/waja/releases/latest";

pub(super) fn check(app: AppHandle<Screen>) -> bool {
    thread::Builder::new()
        .name("waja-release".into())
        .spawn(move || {
            let release = latest();
            app.update(move |s, _| s.release_checked(release));
        })
        .is_ok()
}

fn latest() -> Option<Release> {
    let response = Command::new("/usr/bin/curl")
        .env_clear()
        .args([
            "-q",
            "-fsS",
            "--proto",
            "=https",
            "--connect-timeout",
            "5",
            "--max-time",
            "15",
            "--max-filesize",
            "524288",
            "-A",
            concat!("waja/", env!("CARGO_PKG_VERSION")),
            "-H",
            "Accept: application/vnd.github+json",
            LATEST,
        ])
        .output()
        .ok()?;
    if !response.status.success() {
        return None;
    }
    parse(&response.stdout)
}

fn parse(bytes: &[u8]) -> Option<Release> {
    let json: Value = serde_json::from_slice(bytes).ok()?;
    if json["draft"] != false || json["prerelease"] != false {
        return None;
    }
    let tag = json["tag_name"].as_str()?;
    let dmg = format!("Waja-v{}-macos-arm64.dmg", tag.strip_prefix('v').unwrap_or(tag));
    let digest = json["assets"]
        .as_array()?
        .iter()
        .find(|a| a["name"] == dmg && a["state"] == "uploaded")
        .and_then(|a| a["digest"].as_str());
    Release::new(tag, json["body"].as_str().unwrap_or_default(), digest)
}

pub(super) fn install(app: AppHandle<Screen>, release: &Release) -> bool {
    let Some((tag, digest)) = release.installer() else {
        return false;
    };
    let Ok(exe) = std::env::current_exe() else { return false };
    if !exe.ends_with("Contents/MacOS/Waja") {
        return false;
    }
    let helper = exe.ancestors().nth(2).unwrap().join("Helpers/waja-update");
    let mut command = Command::new(helper);
    command
        .env_clear()
        .arg(std::process::id().to_string())
        .args([env!("CARGO_PKG_VERSION"), tag, digest])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    thread::Builder::new()
        .name("waja-update".into())
        .spawn(move || {
            let Ok(mut child) = command.spawn() else {
                app.update(|s, _| s.update_failed(false));
                return;
            };
            let mut read_only = false;
            for line in BufReader::new(child.stdout.take().unwrap())
                .lines()
                .map_while(Result::ok)
            {
                match line.as_str() {
                    "verifying" => app.update(|s, _| s.verifying_update()),
                    "readonly" => read_only = true,
                    "ready" => {
                        let mut pipe = child.stdin.take().unwrap();
                        app.update(move |s, tx| {
                            s.update_ready(
                                Box::new(move || {
                                    let _ = pipe.write_all(b"install\n");
                                }),
                                tx,
                            );
                        });
                        let _ = child.wait();
                        return;
                    }
                    _ => break,
                }
            }
            drop(child.stdin.take());
            let _ = child.wait();
            app.update(move |s, _| s.update_failed(read_only));
        })
        .is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_published_releases_and_the_matching_mac_installer_are_used() {
        let mut json = serde_json::json!({
            "tag_name":"v12.4.1", "draft":false, "prerelease":false, "body":null,
            "assets":[{"name":"Waja-v12.4.1-macos-arm64.dmg", "state":"uploaded",
                       "digest":format!("sha256:{}", "a".repeat(64)), "browser_download_url":"https://example.org/wrong"}]
        });
        let read = |v: &Value| parse(v.to_string().as_bytes());
        assert_eq!(
            read(&json).unwrap().installer(),
            Some(("v12.4.1", "a".repeat(64).as_str()))
        );
        for bad in ["", "sha256:123", &format!("sha256:{}", "g".repeat(64))] {
            json["assets"][0]["digest"] = bad.into();
            assert!(read(&json).unwrap().installer().is_none());
        }
        json["assets"][0]["digest"] = format!("sha256:{}", "b".repeat(64)).into();
        json["assets"][0]["name"] = "wrong.dmg".into();
        assert!(read(&json).unwrap().installer().is_none());
        for key in ["draft", "prerelease"] {
            json[key] = true.into();
            assert!(read(&json).is_none());
            json[key] = false.into();
        }
        assert!(parse(b"{}").is_none());
        assert!(parse(b"not json").is_none());
    }

    #[test]
    #[ignore = "requires WAJA_LIVE=1 and the public GitHub API"]
    fn published_waja_release() {
        if std::env::var("WAJA_LIVE").as_deref() == Ok("1") {
            assert!(latest().is_some());
        }
    }
}
