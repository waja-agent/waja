//! Only the desktop program enables release checks. Never pass user settings or credentials to GitHub.
use std::process::Command;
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
    let ready = json["assets"]
        .as_array()?
        .iter()
        .any(|a| a["name"] == dmg && a["state"] == "uploaded");
    Release::new(tag, json["body"].as_str().unwrap_or_default(), ready)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_published_releases_and_the_matching_mac_installer_are_used() {
        let mut json = serde_json::json!({
            "tag_name":"v12.4.1", "draft":false, "prerelease":false, "body":null,
            "assets":[{"name":"Waja-v12.4.1-macos-arm64.dmg", "state":"uploaded",
                       "browser_download_url":"https://example.org/wrong"}]
        });
        let read = |v: &Value| parse(v.to_string().as_bytes());
        assert_eq!(
            read(&json).unwrap().download_url().as_deref(),
            Some("https://github.com/waja-agent/waja/releases/download/v12.4.1/Waja-v12.4.1-macos-arm64.dmg")
        );
        json["assets"][0]["name"] = "wrong.dmg".into();
        assert!(read(&json).unwrap().download_url().is_none());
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
