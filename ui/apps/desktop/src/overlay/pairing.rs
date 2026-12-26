//! One revocable companion. Bind one private interface for trusted Wi-Fi,
//! or keep the listener on loopback behind an optional HTTPS proxy.
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{IpAddr, Ipv4Addr, TcpListener, TcpStream};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use rune::AppHandle;
use serde_json::{Value, json};
use waja_app::{
    Screen,
    port::{Incoming, Link, Open, Port},
    views::window::Pairing,
};
use waja_protocol::{Allow, FromWaja, PermissionMode, Permissions, ToWaja};

const INVITE: Duration = Duration::from_secs(300);
const IDLE: Duration = Duration::from_secs(1800);
const MAX_BODY: usize = 16384;
const PAGE: &str = include_str!("companion.html");

pub(super) struct ChildGuard(Child);
impl Drop for ChildGuard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
pub(super) fn keep_awake() -> Option<ChildGuard> {
    let mut command = Command::new("/usr/bin/caffeinate");
    command
        .args(["-d", "-w", &std::process::id().to_string()])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    crate::process::start(&mut command).ok().map(ChildGuard)
}

enum Tunnel {
    Local,
    Https(ChildGuard),
}
pub(super) struct Service {
    accept: mpsc::Sender<()>,
    tunnel: Arc<Mutex<Option<Tunnel>>>,
}
impl Drop for Service {
    fn drop(&mut self) {
        // Revoke immediately even if the worker is reading an incomplete request.
        self.tunnel.lock().unwrap_or_else(|e| e.into_inner()).take();
    }
}
impl Service {
    pub(super) fn accept(&self) -> bool {
        self.accept.send(()).is_ok()
    }

    pub(super) fn start(
        app: AppHandle<Screen>,
        generation: u64,
        remote: bool,
        port: Arc<dyn Port>,
        folder: String,
    ) -> Option<Self> {
        let (accept, rx) = mpsc::channel();
        let tunnel = Arc::new(Mutex::new(None));
        let service = Self {
            accept,
            tunnel: tunnel.clone(),
        };
        thread::Builder::new()
            .name("waja-pair".into())
            .spawn(move || {
                let notify = |state| {
                    app.update(move |s, _| {
                        if s.pair_generation == generation {
                            s.pairing = state;
                        }
                    })
                };
                let result = serve(&tunnel, rx, remote, port, folder, &notify);
                tunnel.lock().unwrap_or_else(|e| e.into_inner()).take();
                notify(result.unwrap_or(Pairing::Failed));
            })
            .ok()?;
        Some(service)
    }
}

fn invalid() -> io::Error {
    io::Error::other("Invalid companion request")
}

fn random<const N: usize>() -> io::Result<[u8; N]> {
    let mut bytes = [0; N];
    std::fs::File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    Ok(bytes)
}

fn private_url(line: &str, port: u16) -> Option<String> {
    let url = line.trim().trim_end_matches('/');
    let host = url.strip_prefix("https://")?.strip_suffix(&format!(":{port}"))?;
    (host.ends_with(".ts.net")
        && host
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-')))
    .then(|| url.to_string())
}

// Prefer the physical interface over VPN, bridge and container addresses.
#[cfg(target_os = "macos")]
fn local_address() -> io::Result<Ipv4Addr> {
    for index in 0..8 {
        let mut command = Command::new("/usr/sbin/ipconfig");
        if let Ok(output) = crate::process::output(command.args(["getifaddr", &format!("en{index}")]))
            && output.status.success()
            && let Ok(ip) = String::from_utf8_lossy(&output.stdout).trim().parse::<Ipv4Addr>()
            && ip.is_private()
        {
            return Ok(ip);
        }
    }
    Err(invalid())
}

#[cfg(not(target_os = "macos"))]
fn local_address() -> io::Result<Ipv4Addr> {
    // Select the default route without sending any datagrams.
    let socket = std::net::UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))?;
    socket.connect(("192.0.2.1", 9))?;
    match socket.local_addr()?.ip() {
        IpAddr::V4(ip) if ip.is_private() => Ok(ip),
        _ => Err(invalid()),
    }
}

fn https(tunnel: &Mutex<Option<Tunnel>>, rx: &mpsc::Receiver<()>, listener: &TcpListener) -> io::Result<String> {
    // The macOS CLI shim is a shell script. Own the foreground process directly
    // so revoking an invitation cannot leave a proxy behind.
    let cli = [
        "/Applications/Tailscale.app/Contents/MacOS/Tailscale",
        "/usr/local/bin/tailscale",
        "/opt/homebrew/bin/tailscale",
        "/usr/bin/tailscale",
    ]
    .into_iter()
    .find(|p| Path::new(p).is_file())
    .ok_or_else(invalid)?;
    let addr = listener.local_addr()?;
    let public = addr.port();
    let (ready, announced) = mpsc::channel();
    {
        let mut guard = tunnel.lock().unwrap_or_else(|e| e.into_inner());
        if rx.try_recv() == Err(mpsc::TryRecvError::Disconnected) {
            return Err(invalid());
        }
        let mut command = Command::new(cli);
        command
            .args(["serve", &format!("--https={public}"), &format!("http://{addr}")])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let mut child = ChildGuard(crate::process::start(&mut command)?);
        let out = child.0.stdout.take().ok_or_else(invalid)?;
        *guard = Some(Tunnel::Https(child));
        thread::Builder::new().name("waja-serve".into()).spawn(move || {
            for line in BufReader::new(out).lines().map_while(Result::ok) {
                if let Some(url) = private_url(&line, public) {
                    let _ = ready.send(url);
                }
            }
        })?;
    }
    announced.recv_timeout(Duration::from_secs(20)).map_err(|_| invalid())
}

fn serve(
    tunnel: &Mutex<Option<Tunnel>>,
    rx: mpsc::Receiver<()>,
    remote: bool,
    port: Arc<dyn Port>,
    folder: String,
    notify: &impl Fn(Pairing),
) -> io::Result<Pairing> {
    let ip = if remote { Ipv4Addr::LOCALHOST } else { local_address()? };
    let listener = crate::process::listen((ip, 0))?;
    listener.set_nonblocking(true)?;
    let url = if remote {
        https(tunnel, &rx, &listener)?
    } else {
        let mut guard = tunnel.lock().unwrap_or_else(|e| e.into_inner());
        if rx.try_recv() == Err(mpsc::TryRecvError::Disconnected) {
            return Ok(Pairing::Off);
        }
        *guard = Some(Tunnel::Local);
        format!("http://{}", listener.local_addr()?)
    };
    run(listener, &url, tunnel, rx, Session::new(port, folder)?, notify)
}

fn run(
    listener: TcpListener,
    url: &str,
    tunnel: &Mutex<Option<Tunnel>>,
    rx: mpsc::Receiver<()>,
    mut session: Session,
    notify: &impl Fn(Pairing),
) -> io::Result<Pairing> {
    let mut paired_ip = None;
    let local = url.starts_with("http://");
    let mut last = 0;
    loop {
        if session.expired() {
            return Ok(Pairing::Expired);
        }
        let remaining = session.deadline.saturating_duration_since(Instant::now()).as_secs() + 1;
        if session.token.is_empty() && last != remaining {
            last = remaining;
            notify(Pairing::Invite {
                link: format!("{url}/#{}", session.code),
                remaining,
            });
        }
        match rx.recv_timeout(Duration::from_millis(50)) {
            Err(mpsc::RecvTimeoutError::Disconnected) => return Ok(Pairing::Off),
            Ok(()) if session.pending() && !session.expired() => {
                session.approve();
                notify(Pairing::Connected);
            }
            _ => {}
        }
        {
            let mut guard = tunnel.lock().unwrap_or_else(|e| e.into_inner());
            let Some(current) = guard.as_mut() else {
                return Ok(Pairing::Off);
            };
            if let Tunnel::Https(child) = current
                && child.0.try_wait()?.is_some()
            {
                return Err(invalid());
            }
        }
        session.read_events();
        match listener.accept() {
            Ok((mut stream, peer)) => {
                if local
                    && (!matches!(peer.ip(), IpAddr::V4(ip) if ip.is_private() || ip.is_loopback())
                        || paired_ip.is_some_and(|approved| approved != peer.ip()))
                {
                    continue;
                }
                stream.set_write_timeout(Some(Duration::from_secs(2)))?;
                if let Ok(req) = request(&mut stream, url) {
                    let was_pending = session.pending();
                    let guard = tunnel.lock().unwrap_or_else(|e| e.into_inner());
                    if guard.is_none() {
                        return Ok(Pairing::Off);
                    }
                    if session.expired() {
                        return Ok(Pairing::Expired);
                    }
                    let response = session.respond(req);
                    drop(guard);
                    if !was_pending && session.pending() {
                        paired_ip = Some(peer.ip());
                        notify(Pairing::Confirm(session.check.clone()));
                    }
                    let _ = stream.write_all(response.as_bytes());
                    if session.closed {
                        return Ok(Pairing::Off);
                    }
                }
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
            Err(e) => return Err(e),
        }
    }
}

struct Request {
    path: String,
    auth: String,
    body: Value,
}
fn request(stream: &mut TcpStream, url: &str) -> io::Result<Request> {
    stream.set_read_timeout(Some(Duration::from_secs(2)))?;
    let mut bytes = Vec::new();
    let mut buf = [0; 4096];
    let start = Instant::now();
    let mut read = |bytes: &mut Vec<u8>| -> io::Result<()> {
        if start.elapsed() > Duration::from_secs(2) {
            return Err(invalid());
        }
        let n = stream.read(&mut buf)?;
        if n == 0 {
            return Err(invalid());
        }
        bytes.extend_from_slice(&buf[..n]);
        Ok(())
    };
    let end = loop {
        if let Some(i) = bytes.windows(4).position(|s| s == b"\r\n\r\n") {
            break i;
        }
        if bytes.len() > 8192 {
            return Err(invalid());
        }
        read(&mut bytes)?;
    };
    let header = std::str::from_utf8(&bytes[..end]).map_err(|_| invalid())?;
    let mut lines = header.split("\r\n");
    let mut first = lines.next().ok_or_else(invalid)?.split(' ');
    let method = first.next().ok_or_else(invalid)?;
    let path = first.next().ok_or_else(invalid)?.to_string();
    if first.next() != Some("HTTP/1.1") || first.next().is_some() {
        return Err(invalid());
    }
    let mut headers = std::collections::BTreeMap::new();
    for line in lines {
        let (key, value) = line.split_once(':').ok_or_else(invalid)?;
        let key = key.to_ascii_lowercase();
        if matches!(
            key.as_str(),
            "host" | "content-length" | "origin" | "authorization" | "transfer-encoding" | "content-type"
        ) && headers.insert(key, value.trim()).is_some()
        {
            return Err(invalid());
        }
    }
    if let Some(host) = url.strip_prefix("http://")
        && headers.get("host") != Some(&host)
    {
        return Err(invalid());
    }
    if method == "GET" && path == "/" {
        return Ok(Request {
            path,
            auth: String::new(),
            body: Value::Null,
        });
    }
    if method != "POST"
        || headers.contains_key("transfer-encoding")
        || headers.get("origin") != Some(&url)
        || headers.get("content-type") != Some(&"application/json")
    {
        return Err(invalid());
    }
    let len = headers
        .get("content-length")
        .and_then(|n| n.parse::<usize>().ok())
        .filter(|n| *n <= MAX_BODY)
        .ok_or_else(invalid)?;
    let auth = headers
        .get("authorization")
        .and_then(|v| v.strip_prefix("Bearer "))
        .unwrap_or("")
        .to_owned();
    while bytes.len() < end + 4 + len {
        read(&mut bytes)?;
    }
    let body: Value = serde_json::from_slice(&bytes[end + 4..end + 4 + len]).map_err(|_| invalid())?;
    if !body.is_object() {
        return Err(invalid());
    }
    Ok(Request { path, auth, body })
}

fn response(status: &str, kind: &str, body: &str) -> String {
    format!(
        "HTTP/1.1 {status}\r\nConnection: close\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nReferrer-Policy: no-referrer\r\nContent-Security-Policy: default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'\r\nContent-Type: {kind}; charset=utf-8\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    )
}
fn ok(data: Value) -> String {
    response("200 OK", "application/json", &data.to_string())
}

struct Session {
    code: String,
    check: String,
    token: String,
    approved: bool,
    closed: bool,
    attempts: u8,
    deadline: Instant,
    port: Arc<dyn Port>,
    folder: String,
    chat: Option<(Box<dyn Link>, mpsc::Receiver<Incoming>)>,
    id: u64,
    busy: bool,
    failed: bool,
    reply: String,
}
impl Session {
    fn new(port: Arc<dyn Port>, folder: String) -> io::Result<Self> {
        Ok(Self {
            code: random::<16>()?.iter().map(|b| format!("{b:02x}")).collect(),
            check: format!("{:04}", u32::from_ne_bytes(random()?) % 10_000),
            token: String::new(),
            approved: false,
            closed: false,
            attempts: 0,
            deadline: Instant::now() + INVITE,
            port,
            folder,
            chat: None,
            id: 0,
            busy: false,
            failed: false,
            reply: String::new(),
        })
    }
    fn pending(&self) -> bool {
        !self.approved && !self.token.is_empty()
    }
    fn expired(&self) -> bool {
        Instant::now() >= self.deadline || self.attempts >= 5
    }
    fn approve(&mut self) {
        self.approved = true;
        self.deadline = Instant::now() + IDLE;
    }
    fn respond(&mut self, req: Request) -> String {
        let denied = || response("403 Forbidden", "application/json", r#"{"error":"Access denied"}"#);
        if self.closed || self.expired() {
            return denied();
        }
        if req.path == "/" {
            return response("200 OK", "text/html", PAGE);
        }
        if req.path == "/pair" && self.token.is_empty() {
            if req.body["code"] != self.code {
                self.attempts += 1;
                return denied();
            }
            let Ok(bytes) = random::<32>() else { return denied() };
            self.token = bytes.iter().map(|b| format!("{b:02x}")).collect();
            self.code.clear();
            return ok(json!({"token":self.token,"state":"pending","check":self.check}));
        }
        if self.token.is_empty() || self.token != req.auth {
            return denied();
        }
        match req.path.as_str() {
            "/disconnect" => {
                self.closed = true;
                return ok(json!({}));
            }
            "/state" if !self.approved => return ok(json!({"state":"pending","check":self.check})),
            "/state" => {}
            "/send" if self.approved && !self.busy => {
                let Some(text) = req.body["text"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty() && s.chars().count() <= 4096)
                else {
                    return denied();
                };
                self.deadline = Instant::now() + IDLE;
                self.send(text);
            }
            _ => return denied(),
        }
        let state = if self.failed {
            "error"
        } else if self.busy {
            "busy"
        } else {
            "ready"
        };
        ok(json!({"state":state,"reply":self.reply}))
    }

    fn send(&mut self, text: &str) {
        self.failed = false;
        self.reply.clear();
        if self.chat.is_none() {
            let (tx, rx) = mpsc::channel();
            let open = Open {
                chat: None,
                cwd: self.folder.clone(),
                every: true,
                agent: None,
                rooms: false,
                permissions: Permissions {
                    mode: PermissionMode::Manual,
                    always_ask: true,
                    deny_prompts: true,
                    disable_auto: true,
                    disable_bypass: true,
                    ..Default::default()
                },
            };
            let Ok(link) = self.port.open(
                open,
                Arc::new(move |event| {
                    let _ = tx.send(event);
                }),
            ) else {
                self.failed = true;
                return;
            };
            self.chat = Some((link, rx));
        }
        if let Some((link, _)) = &self.chat {
            self.id += 1;
            self.busy = true;
            link.send(&ToWaja::Message {
                id: self.id,
                text: text.into(),
                hints: vec![],
                compose: Default::default(),
            });
        }
    }
    fn read_events(&mut self) {
        let Some((link, rx)) = &self.chat else { return };
        for event in rx.try_iter().take(512) {
            match event {
                Incoming::Message(FromWaja::Assistant { text }) => self.reply = text.chars().take(65536).collect(),
                Incoming::Message(FromWaja::Ask(ask)) => link.send(&ToWaja::Answer {
                    id: ask.id,
                    allow: Allow::No,
                }),
                Incoming::Message(FromWaja::Done {}) => {
                    self.busy = false;
                    self.failed = self.reply.is_empty();
                }
                Incoming::Message(
                    FromWaja::Bad { .. } | FromWaja::Error { .. } | FromWaja::Browser { .. } | FromWaja::Choice { .. },
                )
                | Incoming::Gone { .. } => {
                    self.failed = true;
                    self.busy = false;
                    self.chat = None;
                    break;
                }
                _ => {}
            }
        }
    }
}

#[cfg(test)]
#[path = "pairing_tests.rs"]
mod tests;
