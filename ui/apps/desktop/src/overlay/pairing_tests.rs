use super::*;
use waja_app::demo::Demo;

fn session() -> Session {
    Session::new(Arc::new(Demo), "/work".into()).unwrap()
}

fn post(session: &mut Session, path: &str, token: &str, body: Value) -> Value {
    let wire = session.respond(Request {
        path: path.into(),
        auth: token.into(),
        body,
    });
    let (head, body) = wire.split_once("\r\n\r\n").unwrap();
    assert!(head.contains("Cache-Control: no-store"));
    serde_json::from_str(body).unwrap()
}

#[test]
fn one_time_code_local_confirmation_isolation_and_revocation() {
    let mut s = session();
    let code = s.code.clone();
    let invite = post(&mut s, "/pair", "", json!({"code":code}));
    let token = invite["token"].as_str().unwrap();
    assert_eq!(token.len(), 64);
    assert_eq!(invite["check"], s.check);
    assert!(s.pending());
    assert!(post(&mut s, "/pair", "", json!({"code":code}))["error"].is_string());
    assert!(post(&mut s, "/send", token, json!({"text":"test"}))["error"].is_string());
    assert!(s.chat.is_none());
    s.approve();
    assert!(post(&mut s, "/send", "", json!({"text":"test"}))["error"].is_string());
    assert!(post(&mut s, "/send", token, json!({"text":" "} ))["error"].is_string());
    assert_eq!(post(&mut s, "/send", token, json!({"text":"สวัสดี"}))["state"], "busy");
    assert!(post(&mut s, "/send", token, json!({"text":"double"}))["error"].is_string());
    for _ in 0..3 {
        s.read_events();
    }
    let result = post(&mut s, "/state", token, json!({}));
    assert_eq!(result["state"], "ready");
    let text = result["reply"].as_str().unwrap();
    assert!(!text.is_empty() && !text.contains("rm -rf") && !text.contains("ลบโฟลเดอร์ build แล้ว"));
    assert!(!result.to_string().contains(token));
    assert!(post(&mut s, "/state", "other", json!({}))["reply"].is_null());
    post(&mut s, "/disconnect", token, json!({}));
    assert!(post(&mut s, "/state", token, json!({}))["error"].is_string());
}

#[test]
fn pending_codes_and_authorized_sessions_expire() {
    let mut s = session();
    for _ in 0..5 {
        post(&mut s, "/pair", "", json!({"code":"bad"}));
    }
    assert!(s.expired());
    let mut s = session();
    let code = s.code.clone();
    s.deadline = Instant::now();
    assert!(post(&mut s, "/pair", "", json!({"code":code}))["error"].is_string());
    let mut s = session();
    let code = s.code.clone();
    let auth = post(&mut s, "/pair", "", json!({"code":code}));
    s.approve();
    s.deadline = Instant::now();
    assert!(post(&mut s, "/send", auth["token"].as_str().unwrap(), json!({"text":"test"}))["error"].is_string());
    assert!(s.chat.is_none());
}

#[test]
fn loopback_proxy_handles_fragmented_browser_posts_only_from_its_own_origin() {
    let origin = "https://host.my-tailnet.ts.net:48015";
    assert_eq!(private_url(&format!("{origin}/"), 48015).as_deref(), Some(origin));
    assert!(private_url("https://host.example.com:48015", 48015).is_none());
    assert!(private_url(origin, 48016).is_none());
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let exchange = |header: &str, body: &str| {
        let mut client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (mut server, _) = listener.accept().unwrap();
        client.write_all(header.as_bytes()).unwrap();
        client.write_all(body.as_bytes()).unwrap();
        client.shutdown(std::net::Shutdown::Write).unwrap();
        request(&mut server, origin)
    };
    let mut s = session();
    let body = json!({"code":s.code}).to_string();
    let header = format!(
        "POST /pair HTTP/1.1\r\nHost: 127.0.0.1\r\nOrigin: {origin}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n",
        body.len()
    );
    assert!(exchange(&header.replace(origin, "https://other.example"), &body).is_err());
    assert!(exchange(&header.replace("application/json", "text/plain"), &body).is_err());
    assert!(
        exchange(
            &header.replace("Content-Length", "Content-Length: 2\r\nContent-Length"),
            &body
        )
        .is_err()
    );
    let req = exchange(&header, &body).unwrap();
    assert!(s.respond(req).contains("200 OK"));
    let page = s.respond(exchange("GET / HTTP/1.1\r\nHost: example\r\n\r\n", "").unwrap());
    assert!(page.contains("frame-ancestors 'none'"));
    assert!(!page.contains(&s.token));
}

/// The real pipe, with temporary preferences and a local model endpoint.
#[test]
fn paired_chat_reaches_the_configured_waja_model() {
    use crate::process::Processes;
    use waja_app::port::Call;
    let root = std::env::temp_dir().join(format!("waja-pair-test-{}", u64::from_ne_bytes(random().unwrap())));
    std::fs::create_dir(&root).unwrap();
    let cwd = root.to_string_lossy().into_owned();
    let bin = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../target/debug/waja");
    let port = Processes::new(
        bin,
        vec![
            ("HOME".into(), cwd.clone()),
            ("WAJA_HOME".into(), format!("{cwd}/.test")),
            ("PATH".into(), "/usr/bin:/bin".into()),
            ("SHELL".into(), "/bin/sh".into()),
        ],
    );
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let url = format!("http://{}/v1", listener.local_addr().unwrap());
    let timeout = Duration::from_secs(15);
    port.run(
        &Call::Provider {
            name: "ollama".into(),
            url,
        },
        &cwd,
        timeout,
    )
    .unwrap();
    port.run(&Call::Model { id: "m1".into() }, &cwd, timeout).unwrap();
    let model = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream.set_read_timeout(Some(timeout)).unwrap();
        let mut reader = BufReader::new(&mut stream);
        let mut length = 0;
        loop {
            let mut line = String::new();
            assert_ne!(reader.read_line(&mut line).unwrap(), 0);
            if line == "\r\n" {
                break;
            }
            if let Some(n) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                length = n.trim().parse().unwrap();
            }
        }
        let mut data = vec![0; length];
        reader.read_exact(&mut data).unwrap();
        assert!(String::from_utf8_lossy(&data).contains("hello from the companion"));
        let delta =
            json!({"choices":[{"index":0,"delta":{"role":"assistant","content":"paired reply"},"finish_reason":null}]});
        let done = json!({"choices":[{"index":0,"delta":{},"finish_reason":"stop"}]});
        let body = format!("data: {delta}\n\ndata: {done}\n\ndata: [DONE]\n\n");
        write!(stream,"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).unwrap();
    });
    let mut s = Session::new(Arc::new(port), cwd).unwrap();
    let code = s.code.clone();
    let invite = post(&mut s, "/pair", "", json!({"code":code}));
    let token = invite["token"].as_str().unwrap();
    s.approve();
    let response = post(&mut s, "/send", token, json!({"text":"hello from the companion"}));
    assert_eq!(response["state"], "busy");
    let start = Instant::now();
    while s.busy && start.elapsed() < timeout {
        thread::sleep(Duration::from_millis(20));
        s.read_events();
    }
    let reply = post(&mut s, "/state", token, json!({}));
    drop(s);
    assert_eq!(reply["state"], "ready");
    assert_eq!(reply["reply"], "paired reply");
    model.join().unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn scan_link_on_loopback_then_confirm_and_disconnect() {
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let addr = listener.local_addr().unwrap();
    let origin = format!("http://{addr}");
    let (allow, approvals) = mpsc::channel();
    let (tx, events) = mpsc::channel();
    let host = origin.clone();
    let worker = thread::spawn(move || {
        let tunnel = Mutex::new(Some(Tunnel::Local));
        listener.set_nonblocking(true).unwrap();
        run(listener, &host, &tunnel, approvals, session(), &|event| {
            tx.send(event).unwrap()
        })
        .unwrap()
    });
    let next = || events.recv_timeout(Duration::from_secs(5)).unwrap();
    let Pairing::Invite { link, remaining } = next() else {
        panic!()
    };
    assert!((299..=300).contains(&remaining));
    let key = link.strip_prefix(&format!("{origin}/#")).unwrap();
    assert_eq!(key.len(), 32);
    assert!(key.bytes().all(|v| v.is_ascii_hexdigit()));
    let exchange = |request: String| {
        let mut client = TcpStream::connect(addr).unwrap();
        client.set_read_timeout(Some(Duration::from_secs(4))).unwrap();
        client.write_all(request.as_bytes()).unwrap();
        let mut response = String::new();
        client.read_to_string(&mut response).unwrap();
        response
    };
    assert!(exchange("GET / HTTP/1.1\r\nHost: other.example\r\n\r\n".into()).is_empty());
    let page = exchange(format!("GET / HTTP/1.1\r\nHost: {addr}\r\n\r\n"));
    assert!(page.contains("location.hash") && !page.contains(key));
    let send = |path: &str, token: &str, data: Value| -> Value {
        let body = data.to_string();
        let response = exchange(format!(
            "POST /{path} HTTP/1.1\r\nHost: {addr}\r\nOrigin: {origin}\r\nContent-Type: application/json\r\nAuthorization: Bearer {token}\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        ));
        serde_json::from_str(response.split_once("\r\n\r\n").unwrap().1).unwrap()
    };
    let paired = send("pair", "", json!({"code":key}));
    let token = paired["token"].as_str().unwrap();
    assert!(matches!(next(),Pairing::Confirm(n) if paired["check"]==n));
    assert_eq!(send("state", token, json!({}))["state"], "pending");
    allow.send(()).unwrap();
    assert!(matches!(next(), Pairing::Connected));
    assert_eq!(send("state", token, json!({}))["state"], "ready");
    send("disconnect", token, json!({}));
    assert!(matches!(worker.join().unwrap(), Pairing::Off));
}
