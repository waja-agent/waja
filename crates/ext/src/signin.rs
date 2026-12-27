//! What every sign-in in the browser needs: the proof that whoever brings the code is who asked for it, the
//! place on this computer that the browser comes back to, and the form that changes a code for a pass.

use std::collections::BTreeMap;
use std::time::Duration;

use futures_util::StreamExt;
use reqwest::Url;
use serde_json::Value;
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use waja_ai::{HttpRequest, LlmErrorKind};
use waja_core::App;
use waja_util::id::random_hex;
use waja_util::{Error, Result};

use crate::llm;

/// The most bytes of an answer to a form.
const LIMIT: usize = 1024 * 1024;
const WAIT: Duration = Duration::from_secs(30);

pub fn base64(input: &[u8], urlsafe: bool) -> String {
    let table = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for block in input.chunks(3) {
        let n = u32::from_be_bytes([0, block[0], *block.get(1).unwrap_or(&0), *block.get(2).unwrap_or(&0)]);
        for i in 0..4 {
            if i > block.len() {
                if !urlsafe {
                    out.push('=')
                }
                continue;
            }
            out.push(table[((n >> (18 - i * 6)) & 63) as usize] as char)
        }
    }
    if urlsafe {
        out.replace('+', "-").replace('/', "_")
    } else {
        out
    }
}

/// What a text of the urlsafe alphabet stands for; `None` when it is none.
fn plain(text: &str) -> Option<Vec<u8>> {
    let (mut out, mut held, mut bits) = (Vec::new(), 0u32, 0);
    for letter in text.trim_end_matches('=').bytes() {
        let value = match letter {
            b'A'..=b'Z' => letter - b'A',
            b'a'..=b'z' => letter - b'a' + 26,
            b'0'..=b'9' => letter - b'0' + 52,
            b'-' => 62,
            b'_' => 63,
            _ => return None,
        };
        held = (held << 6 | u32::from(value)) & 0xffff;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((held >> bits) as u8);
        }
    }
    Some(out)
}

/// What an ID token says. Its signature is not looked at: that is only sound for a token that came straight
/// from who gives it out, over TLS.
pub fn claims(token: &str) -> Option<Value> {
    let mut parts = token.split('.');
    let (_, said, _) = (parts.next()?, parts.next()?, parts.next()?);
    let said: Value = serde_json::from_slice(&plain(said)?).ok()?;
    (parts.next().is_none() && said.is_object()).then_some(said)
}

/// A secret that is made for one sign-in, and what is told of it ahead (PKCE, S256).
pub struct Proof {
    pub verifier: String,
    pub challenge: String,
}

impl Proof {
    pub fn new() -> Self {
        let verifier = random_hex(32);
        let challenge = base64(&Sha256::digest(verifier.as_bytes()), true);
        Self { verifier, challenge }
    }
}

impl Default for Proof {
    fn default() -> Self {
        Self::new()
    }
}

/// An address with these pairs in its query.
pub fn address(base: &str, pairs: &[(&str, &str)]) -> Result<String> {
    let mut url = Url::parse(base).map_err(|_| Error::Runtime("Not an address to sign in at".into()))?;
    url.query_pairs_mut().extend_pairs(pairs);
    Ok(url.into())
}

/// Waits for the browser to come back to `redirect` with this `state`: what it brought. That may be a refusal,
/// which has no `code`. Whatever else knocks is sent away.
pub async fn callback(listener: TcpListener, redirect: &str, state: &str) -> Result<BTreeMap<String, String>> {
    let redirect = Url::parse(redirect).map_err(|_| Error::Runtime("Not an address to come back to".into()))?;
    loop {
        let (mut socket, _) = listener.accept().await?;
        let mut buf = Vec::new();
        let read = async {
            // all of it: a socket closed with something unread is reset, and the browser shows no page
            let mut part = [0; 1024];
            while buf.len() < 65536 && !buf.windows(4).any(|end| end == b"\r\n\r\n") {
                match socket.read(&mut part).await? {
                    0 => break,
                    n => buf.extend_from_slice(&part[..n]),
                }
            }
            Result::Ok(())
        };
        if !matches!(tokio::time::timeout(Duration::from_secs(3), read).await, Ok(Ok(()))) {
            continue;
        }
        let request = String::from_utf8_lossy(&buf);
        let line = request.lines().next().unwrap_or_default();
        let target = line
            .strip_prefix("GET ")
            .and_then(|v| v.split_whitespace().next())
            .and_then(|v| redirect.join(v).ok());
        if let Some(target) = target
            && target.origin() == redirect.origin()
            && target.path() == redirect.path()
        {
            let brought: BTreeMap<String, String> = target.query_pairs().into_owned().collect();
            if brought.get("state").is_some_and(|v| v == state) {
                let says = if brought.contains_key("code") {
                    "Waja received the code. You can close this tab."
                } else {
                    "Waja was not let in. You can close this tab."
                };
                let page = format!(
                    "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Type: text/plain\r\nCache-Control: no-store\r\n\r\n{says}"
                );
                let _ = socket.write_all(page.as_bytes()).await;
                return Ok(brought);
            }
        }
        let _ = socket
            .write_all(b"HTTP/1.1 400 Bad Request\r\nConnection: close\r\n\r\n")
            .await;
    }
}

/// Sends a form: the status, and the JSON of the answer, `Null` when it is none. No error repeats a word of the
/// form or of the answer. It is not cut short when the user stops a turn: a pass that is renewed is a new one
/// at once, and who does not hear of it has lost both.
pub async fn post_form(app: &App, url: &str, pairs: &[(&str, &str)]) -> Result<(u16, Value)> {
    let form = address("https://localhost/", pairs)?;
    let form = form.split_once('?').map(|(_, form)| form).unwrap_or_default();
    ask(app, url, Some(form.as_bytes().to_vec())).await
}

/// Reads an address that holds JSON, as [`post_form`] does.
pub async fn get(app: &App, url: &str) -> Result<(u16, Value)> {
    ask(app, url, None).await
}

async fn ask(app: &App, url: &str, form: Option<Vec<u8>>) -> Result<(u16, Value)> {
    let host = Url::parse(url).ok().and_then(|url| url.host_str().map(str::to_owned));
    let host = host.unwrap_or_default();
    let mut headers = vec![
        ("Accept".to_string(), "application/json".to_string()),
        ("User-Agent".to_string(), format!("waja/{}", app.version())),
    ];
    if form.is_some() {
        headers.push(("Content-Type".into(), "application/x-www-form-urlencoded".into()));
    }
    let request = HttpRequest {
        method: if form.is_some() { "POST" } else { "GET" },
        url: url.into(),
        headers,
        body: form,
        timeout: WAIT,
    };
    let sent = async {
        let mut response = llm::transport(app)?
            .send(request)
            .await
            .map_err(|error| match error.kind {
                LlmErrorKind::Unavailable => Error::Unavailable(format!("{host} cannot be reached")),
                _ => Error::Runtime(format!("{host} cannot be asked")),
            })?;
        let mut bytes = Vec::new();
        while let Some(part) = response.body.next().await {
            let part = part.map_err(|_| Error::Unavailable(format!("{host} broke off its answer")))?;
            if bytes.len() + part.len() > LIMIT {
                return Err(Error::Runtime(format!("{host} answered with too much")));
            }
            bytes.extend(part);
        }
        Ok((response.status, serde_json::from_slice(&bytes).unwrap_or_default()))
    };
    tokio::time::timeout(WAIT, sent)
        .await
        .unwrap_or_else(|_| Err(Error::Unavailable(format!("{host} did not answer in time"))))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_is_read_back_as_it_was_written() {
        for said in ["", "a", "ab", "abc", "{\"sub\":\"ü?>~\"}"] {
            assert_eq!(plain(&base64(said.as_bytes(), true)).as_deref(), Some(said.as_bytes()));
        }
        assert_eq!(plain("a b"), None);
    }

    #[test]
    fn claims_are_the_middle_of_three_parts() {
        let said = base64(br#"{"sub":"u"}"#, true);
        assert_eq!(claims(&format!("h.{said}.s")).unwrap()["sub"], "u");
        for wrong in [
            said.clone(),
            format!("h.{said}"),
            format!("h.{said}.s.x"),
            "h.W10.s".into(),
        ] {
            assert_eq!(claims(&wrong), None, "{wrong}");
        }
    }
}
