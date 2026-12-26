//! Connecting an app as a program does it: a real process, and a maker on localhost.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::Stdio;

use serde_json::{Value, json};
use waja_protocol::{AppState, Query, decode_query};

use crate::machine::{Machine, finish, os, text};

const SECRET: &str = "the-token-of-the-user";

/// A maker that lets in who has [`SECRET`]. It gives its address.
fn maker() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let own = origin.clone();
    std::thread::spawn(move || {
        for socket in listener.incoming().flatten() {
            serve(socket, &own);
        }
    });
    origin
}

fn serve(mut socket: TcpStream, origin: &str) {
    let mut reader = BufReader::new(socket.try_clone().unwrap());
    let mut head = Vec::new();
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
            break;
        }
        head.push(line.trim().to_string());
    }
    let Some(first) = head.first() else { return };
    let path = first.split(' ').nth(1).unwrap_or_default().to_string();
    let header = |name: &str| {
        let mut all = head.iter().filter_map(|line| line.split_once(": "));
        all.find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.to_string())
    };
    let length = header("content-length").and_then(|n| n.parse().ok()).unwrap_or(0);
    let mut body = vec![0; length];
    reader.read_exact(&mut body).unwrap();
    let body: Value = serde_json::from_slice(&body).unwrap_or_default();
    let open = header("authorization").is_some_and(|value| value.ends_with(SECRET));
    let (status, answer) = match path.as_str() {
        "/.well-known/oauth-protected-resource/mcp" => (
            200,
            json!({"resource": format!("{origin}/mcp"), "authorization_servers": [origin]}),
        ),
        "/.well-known/oauth-authorization-server" => (
            200,
            json!({"issuer": origin, "authorization_endpoint": format!("{origin}/authorize"),
                "token_endpoint": format!("{origin}/token"), "registration_endpoint": format!("{origin}/register")}),
        ),
        "/register" => (201, json!({"client_id": "waja-1"})),
        "/token" => (200, json!({"access_token": SECRET, "expires_in": 3600})),
        "/mcp" if !open => (401, json!({})),
        "/mcp" => {
            let result = match body["method"].as_str() {
                Some("server/discover") => json!({"supportedVersions": ["2026-07-28"], "capabilities": {"tools": {}}}),
                _ => json!({"tools": [{"name": "find"}]}),
            };
            (200, json!({"jsonrpc": "2.0", "id": body["id"], "result": result}))
        }
        _ => (404, json!({})),
    };
    let answer = answer.to_string();
    let _ = write!(
        socket,
        "HTTP/1.1 {status} It\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{answer}",
        answer.len()
    );
}

/// The value of a field in the query of an address.
fn field(url: &str, name: &str) -> String {
    let query = url.split_once('?').unwrap().1;
    let value = query
        .split('&')
        .find_map(|pair| pair.strip_prefix(&format!("{name}=")))
        .unwrap();
    value.replace("%3A", ":").replace("%2F", "/")
}

#[test]
fn the_address_to_visit_comes_before_the_answer() {
    let machine = Machine::new();
    let url = format!("{}/mcp", maker());
    let mut command = machine.waja(&os(&["app", "connect"]));
    let mut waja = command.stdin(Stdio::piped()).spawn().unwrap();
    let input = json!({"url": url, "title": "Mine"}).to_string();
    writeln!(waja.stdin.take().unwrap(), "{input}").unwrap();
    let mut out = BufReader::new(waja.stdout.take().unwrap());
    let mut line = String::new();
    out.read_line(&mut line).unwrap();
    let Ok(Query::Visit { url: page }) = decode_query(line.trim_end()) else {
        panic!("{line:?}")
    };
    let back = field(&page, "redirect_uri");
    let (host, path) = back.strip_prefix("http://").unwrap().split_once('/').unwrap();
    let mut browser = TcpStream::connect(host).unwrap();
    write!(
        browser,
        "GET /{path}?code=7&state={} HTTP/1.1\r\nHost: {host}\r\nAccept: */*\r\n\r\n",
        field(&page, "state")
    )
    .unwrap();
    let mut page = String::new();
    browser.read_to_string(&mut page).unwrap();
    assert!(page.contains("You can close this tab"), "{page}");

    let mut rest = String::new();
    out.read_to_string(&mut rest).unwrap();
    let output = finish(waja);
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    let Ok(Query::App(detail)) = decode_query(rest.trim_end()) else {
        panic!("{rest:?}")
    };
    assert_eq!((detail.item.id.as_str(), detail.item.title.as_str()), ("app", "Mine"));
    assert_eq!((detail.item.state, detail.tools.len()), (AppState::Ready, 1));
    assert!(![line, rest, text(&output.stderr)].concat().contains(SECRET));
}

/// The user closes the window of the browser, and whoever started the program ends it.
#[test]
fn a_sign_in_that_is_ended_leaves_nothing() {
    let machine = Machine::new();
    let url = format!("{}/mcp", maker());
    let mut command = machine.waja(&os(&["app", "connect"]));
    let mut waja = command.stdin(Stdio::piped()).spawn().unwrap();
    writeln!(waja.stdin.take().unwrap(), "{}", json!({"url": url})).unwrap();
    let mut line = String::new();
    BufReader::new(waja.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    assert!(line.contains("visit"), "{line}");
    waja.kill().unwrap();
    waja.wait().unwrap();
    assert!(!machine.home().join("config/.waja/config.json").exists());
    let kept = std::fs::read_dir(machine.home().join("mcp-auth"));
    assert_eq!(kept.map_or(0, |files| files.count()), 0);
}
