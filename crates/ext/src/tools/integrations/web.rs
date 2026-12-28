//! A page of the public web, which nobody has set up. So it is only read: nothing of the user goes along, and the
//! own network is out of reach, see [`waja_ai::public`]. The permission rules have judged the address before. That
//! is why a page that has moved is not followed here: where it went to is another call.
use futures_util::StreamExt;
use serde_json::{Value, json};
use waja_ai::{HttpRequest, public};
use waja_core::{App, config::Settings};
use waja_util::{Result, html};

use super::super::{ToolResult, javascript, receipt, store};
use super::{WAIT, err, fetches, in_time};
use crate::llm;

/// How much of a page is read, and how much of its text is handed on.
const PAGE: usize = 5 * 1024 * 1024;
const TEXT: usize = 1024 * 1024;
/// The longest address that is asked for, and the longest one that the links of a page are told from. Each link is
/// written out from it, and a page may have very many.
const ADDRESS: usize = 8192;
const BASE: usize = 2000;
/// The longest value of a header.
const HEADER: usize = 200;
const ACCEPT: &str = "text/html, application/xhtml+xml, text/plain, application/json;q=0.9, */*;q=0.5";

fn only_read(what: &str) -> waja_util::Error {
    err(&format!(
        "{what} A public page is only read, with GET or HEAD. Anything else needs its origin in personal code_mode.fetch_origins"
    ))
}

pub(super) async fn read(app: &App, args: &Settings) -> Result<ToolResult> {
    let given = |key: &str| args.get(key).and_then(Value::as_str).unwrap_or_default();
    let page = public::address(given("url")).map_err(|why| err(&why))?;
    if page.as_str().len() > ADDRESS {
        return Err(err("Nothing was sent, as the address is too long"));
    }
    if store::holds_key(given("url")) || store::holds_key(page.as_str()) {
        return Err(err("Nothing was sent, as the address holds a key"));
    }
    let method = match given("method").to_ascii_uppercase().as_str() {
        "" | "GET" => "GET",
        "HEAD" => "HEAD",
        _ => return Err(only_read("Nothing was sent.")),
    };
    if !given("body").is_empty() {
        return Err(only_read("Nothing was sent, as there is a body."));
    }
    let mut headers = vec![("User-Agent".to_string(), format!("waja/{}", app.version()))];
    let mut accept = ACCEPT;
    for (name, value) in args.get("headers").and_then(Value::as_object).into_iter().flatten() {
        // names of types and of languages, and nothing that could carry anything else away
        let plain = |c: char| c.is_ascii_alphanumeric() || "/+*;=,.- ".contains(c);
        let value = value.as_str();
        let value = value.filter(|v| v.len() <= HEADER && v.chars().all(plain) && !store::holds_key(v));
        match (name.to_ascii_lowercase().as_str(), value) {
            ("user-agent", _) => {} // who asks is not for a script to say
            ("accept", Some(value)) => accept = value,
            ("accept-language", Some(value)) => headers.push((name.clone(), value.into())),
            _ => return Err(only_read(&format!("Nothing was sent, as there is the header {name}."))),
        }
    }
    headers.push(("Accept".into(), accept.into()));
    let request = HttpRequest {
        method,
        url: page.as_str().into(),
        headers,
        body: None,
        timeout: WAIT,
    };
    let read = async {
        let web = llm::web_transport(app)?;
        receipt::pending(true);
        let sent = web.send(request).await;
        let mut response = sent.map_err(|why| err(&format!("Fetch failed: {}", why.message)))?;
        let header = |name: &str| {
            let mut all = response.headers.iter();
            let (_, value) = all.find(|(key, _)| key.eq_ignore_ascii_case(name))?;
            Some(value.as_str())
        };
        let mut told = json!({"status": response.status, "url": page.as_str()});
        if matches!(response.status, 301 | 302 | 303 | 307 | 308)
            && let Some(to) = header("location").and_then(|to| page.join(to).ok())
        {
            receipt::pending(false);
            if fetches(app)?.contains(&to.origin().ascii_serialization()) {
                // the user has let the script go there, not this page
                return Err(err(&format!(
                    "{page} has moved to {to}, an origin of code_mode.fetch_origins. That was not followed. Fetch it only if the user asked for it"
                )));
            }
            told["location"] = to.as_str().into();
            told["body"] = "".into();
            return Ok(told);
        }
        let kind = header("content-type").unwrap_or_default();
        let kind = kind.split(';').next().unwrap_or_default().trim().to_ascii_lowercase();
        let is = |part: &str| kind.contains(part);
        let kinds = ["json", "xml", "script", "yaml", "toml"];
        let text = kind.is_empty() || kind.starts_with("text/") || kinds.into_iter().any(is);
        // stores of files say so of each file, so what is in it has to tell
        let open = kind.ends_with("/octet-stream");
        let other = || {
            receipt::pending(false);
            err(&format!("{page} is {kind}, not text"))
        };
        if !text && !open && method == "GET" {
            return Err(other());
        }
        let mut bytes = Vec::new();
        while let Some(part) = response.body.next().await {
            let part = part.map_err(|why| err(&format!("Fetch failed: {}", why.message)))?;
            if open && part.contains(&0) {
                return Err(other());
            }
            bytes.extend_from_slice(&part);
            if bytes.len() > PAGE {
                break;
            }
        }
        receipt::pending(false);
        let mut cut = bytes.len() > PAGE;
        bytes.truncate(PAGE);
        // a letter that is cut at the end is none that is wrong
        if open && std::str::from_utf8(&bytes).is_err_and(|wrong| wrong.error_len().is_some()) {
            return Err(other());
        }
        let mut body = String::from_utf8_lossy(&bytes).into_owned();
        if is("html") && given("format") != "html" {
            body = html::text(&body, TEXT, |to| {
                let near = to.is_empty() || to.starts_with('#') || page.as_str().len() > BASE;
                let to = page.join(to).ok().filter(|_| !near)?;
                matches!(to.scheme(), "http" | "https").then(|| to.into())
            });
        }
        if body.len() > TEXT {
            body.truncate(body.floor_char_boundary(TEXT));
            cut = true;
        }
        told["type"] = kind.into();
        told["body"] = body.into();
        if cut {
            told["truncated"] = true.into();
        }
        Ok(told)
    };
    let told = in_time(app, read).await?.to_string();
    javascript::capture_page(&told);
    Ok(ToolResult::text(told))
}
