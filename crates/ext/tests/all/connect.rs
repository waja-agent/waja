//! Connecting an app: signing in, what is written then, and what is left when it fails.

use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::io::{Read, Write};
use std::rc::Rc;

use futures_util::future::LocalBoxFuture;
use futures_util::{FutureExt, StreamExt, stream};
use serde_json::{Value, json};
use waja_ai::{HttpRequest, HttpResponse, LlmError, Transport};
use waja_core::App;
use waja_core::testing::run;
use waja_ext::agents::files;
use waja_ext::apps::{self, Connect};
use waja_ext::{gate, llm, tools};
use waja_protocol::{AppDetail, AppSet, AppState, Asks, Level, SignIn};
use waja_util::{Error, Result};

use crate::support::{T, agent, start};

const NOTION: &str = "https://mcp.notion.com/mcp";
const SECRET: &str = "the-token-of-the-user";

/// The computer of a maker: a server of tools, and the pages that let somebody in.
#[derive(Default)]
struct Maker {
    /// Every request: its method and address, and what it carries.
    asked: RefCell<Vec<(String, Value)>>,
    /// The tokens that open the server. Without one it is open to all.
    good: RefCell<BTreeSet<String>>,
    /// Whether the server answers when it is asked for its tools.
    broken: Cell<bool>,
    /// Whether a token is given for an older one.
    renews: Cell<bool>,
    /// Whether it has no page to sign in at.
    has_no_page: Cell<bool>,
    /// Where Waja keeps what opens a server, and whether something was there when the server was asked.
    kept_in: RefCell<Option<std::path::PathBuf>>,
    kept_early: Cell<bool>,
}

impl Maker {
    fn answer(&self, request: &HttpRequest) -> (u16, Value) {
        let header = |name: &str| {
            let mut all = request.headers.iter();
            let found = all.find(|(key, _)| key.eq_ignore_ascii_case(name));
            found.map_or("", |(_, value)| value.as_str())
        };
        let text = String::from_utf8(request.body.clone().unwrap_or_default()).unwrap();
        let body: Value = serde_json::from_str(&text).unwrap_or_else(|_| text.clone().into());
        let asked = format!("{} {}", request.method, request.url);
        self.asked.borrow_mut().push((asked, body.clone()));
        let origin = request.url.split('/').take(3).collect::<Vec<_>>().join("/");
        let path = request.url[origin.len()..].to_string();
        let kept = self.kept_in.borrow();
        let files = kept.iter().filter_map(|folder| std::fs::read_dir(folder).ok());
        if files.flatten().count() > 0 {
            self.kept_early.set(true);
        }
        if self.has_no_page.get() && path.starts_with("/.well-known/") {
            return (404, json!({}));
        }
        if path.starts_with("/.well-known/oauth-protected-resource") {
            return (
                200,
                json!({"resource": format!("{origin}/mcp"), "authorization_servers": [origin]}),
            );
        }
        match path.as_str() {
            "/.well-known/oauth-authorization-server" => (
                200,
                json!({
                    "issuer": origin,
                    "authorization_endpoint": format!("{origin}/authorize"),
                    "token_endpoint": format!("{origin}/token"),
                    "registration_endpoint": format!("{origin}/register"),
                    "code_challenge_methods_supported": ["S256"],
                }),
            ),
            "/register" => (201, json!({"client_id": "waja-1"})),
            "/token" if text.contains("refresh_token=") && !self.renews.get() => {
                (400, json!({"error": "invalid_grant"}))
            }
            "/token" => {
                let token = if text.contains("refresh_token=") {
                    "renewed"
                } else {
                    SECRET
                };
                self.good.borrow_mut().insert(token.into());
                (
                    200,
                    json!({"access_token": token, "refresh_token": "again", "expires_in": 3600, "token_type": "bearer"}),
                )
            }
            _ => {
                let good = self.good.borrow();
                let token = header("authorization").trim_start_matches("Bearer ");
                if !good.is_empty() && !good.contains(token) {
                    return (401, json!({}));
                }
                let result = match body["method"].as_str().unwrap_or_default() {
                    "server/discover" => json!({"supportedVersions": ["2026-07-28"], "capabilities": {"tools": {}}}),
                    "tools/list" if self.broken.get() => return (500, json!({"why": SECRET})),
                    "tools/list" if body["params"]["cursor"].is_null() => {
                        json!({"tools": [{"name": "search", "title": "Search", "description": "Finds pages."}], "nextCursor": "2"})
                    }
                    "tools/list" => json!({"tools": [{"name": "move"}]}),
                    _ => json!({"content": [{"type": "text", "text": "done"}]}),
                };
                (200, json!({"jsonrpc": "2.0", "id": body["id"], "result": result}))
            }
        }
    }

    /// The methods that the server was asked for.
    fn methods(&self) -> Vec<String> {
        let asked = self.asked.borrow();
        let methods = asked.iter().filter_map(|(_, body)| body["method"].as_str());
        methods.map(str::to_string).collect()
    }
}

struct Wire(Rc<Maker>);

impl Transport for Wire {
    fn send(&self, request: HttpRequest) -> LocalBoxFuture<'_, std::result::Result<HttpResponse, LlmError>> {
        let (status, body) = self.0.answer(&request);
        let body = stream::iter([Ok(body.to_string().into_bytes())]).boxed_local();
        let headers = vec![("content-type".into(), "application/json".into())];
        async move { Ok(HttpResponse { status, headers, body }) }.boxed_local()
    }
}

/// Waja with this config, and the maker that its requests reach.
struct Desk {
    t: T,
    maker: Rc<Maker>,
    visits: RefCell<Vec<String>>,
}

impl Desk {
    fn new(config: Value) -> Self {
        let t = start(vec![], config, None);
        let maker = Rc::new(Maker::default());
        maker.good.borrow_mut().insert("nobody has it".into());
        maker.renews.set(true);
        llm::set_transport(&t.app, Rc::new(Wire(maker.clone())));
        Self {
            t,
            maker,
            visits: Default::default(),
        }
    }

    fn app(&self) -> &App {
        &self.t.app
    }

    /// Connects, with a user who lets Waja in.
    async fn connect(&self, id: Option<&str>, input: Connect) -> Result<String> {
        self.connect_as(id, input, "code=7").await
    }

    /// As [`Desk::connect`]; the browser comes back with `says`.
    async fn connect_as(&self, id: Option<&str>, input: Connect, says: &str) -> Result<String> {
        let says = says.to_string();
        apps::connect(self.app(), id, &input, &|url: &str| {
            self.visits.borrow_mut().push(url.into());
            let page = reqwest::Url::parse(url).unwrap();
            let of = |name: &str| page.query_pairs().find(|(key, _)| key == name).unwrap().1.to_string();
            let back = reqwest::Url::parse(&of("redirect_uri")).unwrap();
            let line = format!("GET {}?{says}&state={} HTTP/1.1\r\n\r\n", back.path(), of("state"));
            let port = back.port().unwrap();
            std::thread::spawn(move || {
                let mut socket = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
                socket.write_all(line.as_bytes()).unwrap();
                let _ = socket.read_to_end(&mut Vec::new());
            });
            Ok(())
        })
        .await
    }

    fn config(&self) -> Value {
        let file = self.app().home().join("config.json");
        serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap()
    }

    fn detail(&self, id: &str) -> AppDetail {
        apps::detail(self.app(), id).unwrap()
    }

    fn state(&self, id: &str) -> AppState {
        self.detail(id).item.state
    }

    /// The files of the home that hold this text.
    fn holding(&self, text: &str) -> Vec<String> {
        let (mut found, mut folders) = (vec![], vec![self.app().home().to_path_buf()]);
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(folder).unwrap().flatten() {
                let path = entry.path();
                if path.is_dir() && !path.is_symlink() {
                    folders.push(path);
                } else if std::fs::read(&path).is_ok_and(|b| String::from_utf8_lossy(&b).contains(text)) {
                    let parent = path.parent().unwrap().file_name().unwrap();
                    found.push(parent.to_string_lossy().into_owned());
                }
            }
        }
        found
    }
}

fn with_key(key: &str) -> Connect {
    Connect {
        key: Some(key.into()),
        ..Default::default()
    }
}

fn at(url: &str) -> Connect {
    Connect {
        url: Some(url.into()),
        ..Default::default()
    }
}

#[test]
fn every_app_of_waja_has_an_https_address_and_a_page_of_its_maker() {
    let all = apps::shipped();
    assert!(all.len() >= 8, "{}", all.len());
    let mut ids = BTreeSet::new();
    for app in all {
        assert!(ids.insert(app.id.clone()), "{} is there twice", app.id);
        assert!(!["servers", "timeout"].contains(&app.id.as_str()));
        for address in [&app.url, &app.docs] {
            let url = reqwest::Url::parse(address).unwrap();
            assert_eq!(url.scheme(), "https", "{address}");
            assert!(url.query().is_none() && url.fragment().is_none(), "{address}");
        }
        assert!(["work", "code"].contains(&app.group.as_str()), "{}", app.group);
        assert!(!app.title.is_empty() && app.says.iter().all(|says| !says.is_empty()));
        let names: BTreeSet<_> = app.reads.iter().collect();
        assert_eq!(names.len(), app.reads.len(), "{}", app.id);
    }
    assert!(ids.contains("notion") && ids.contains("github"));
}

#[test]
fn connecting_keeps_every_server_that_was_there() {
    let old = json!({"url": "https://old.test/mcp", "headers": {"X-A": "1"}, "mine": [1, 2]});
    for (config, place) in [
        (
            json!({"z": 1, "mcp": {"servers": {"old": old}, "timeout": {"startup": 9}}, "a": {"b": null}}),
            "/mcp/servers",
        ),
        (json!({"z": 1, "mcp": {"old": old, "timeout": 9}, "a": 2}), "/mcp"),
        (json!({"z": 1, "a": 2}), "/mcp"),
    ] {
        let desk = Desk::new(config);
        let mut before = desk.config();
        run(desk.connect(Some("notion"), Connect::default())).unwrap();
        let mut now = desk.config();
        let made = now
            .pointer_mut(place)
            .unwrap()
            .as_object_mut()
            .unwrap()
            .shift_remove("notion");
        assert_eq!(made.unwrap()["url"], NOTION);
        if before.get("mcp").is_none() {
            before["mcp"] = json!({});
        }
        assert_eq!(now.to_string(), before.to_string(), "every field in its order");
        assert_eq!(desk.state("notion"), AppState::Ready);
    }
}

#[test]
fn an_app_that_is_connected_shows_its_tools() {
    let desk = Desk::new(json!({}));
    assert_eq!(desk.state("notion"), AppState::Off);
    assert_eq!(run(desk.connect(Some("notion"), Connect::default())).unwrap(), "notion");
    assert_eq!(desk.visits.borrow().len(), 1);
    let detail = desk.detail("notion");
    assert!(detail.item.builtin && detail.seen.is_some() && detail.help.is_some());
    assert_eq!(
        (detail.item.host.as_str(), detail.item.sign_in),
        ("mcp.notion.com", SignIn::Browser)
    );
    let tools: Vec<_> = detail
        .tools
        .iter()
        .map(|tool| (tool.name.as_str(), tool.title.as_str(), tool.says.as_str()))
        .collect();
    assert_eq!(tools, [("search", "Search", "Finds pages."), ("move", "move", "")]);
    assert!(detail.tools.iter().all(|tool| tool.level == Level::Ask));
    // the token is in its own file, and nowhere else
    assert_eq!(desk.holding(SECRET), ["mcp-auth"]);
    assert!(!format!("{detail:?}").contains(SECRET));
}

#[test]
fn a_sign_in_that_fails_leaves_no_app() {
    for (says, broken) in [("error=access_denied", false), ("code=7", true)] {
        let desk = Desk::new(json!({"z": 1}));
        desk.maker.broken.set(broken);
        let before = desk.config();
        let error = run(desk.connect_as(Some("notion"), Connect::default(), says)).unwrap_err();
        assert!(!error.to_string().contains(SECRET), "{error}");
        assert_eq!(desk.config(), before);
        assert_eq!(desk.state("notion"), AppState::Off);
        assert_eq!(desk.holding(SECRET), [""; 0], "the token goes too");
    }
}

#[test]
fn connecting_again_does_not_open_a_browser_while_the_token_is_good() {
    let desk = Desk::new(json!({}));
    run(desk.connect(Some("notion"), Connect::default())).unwrap();
    run(desk.connect(Some("notion"), Connect::default())).unwrap();
    assert_eq!(desk.visits.borrow().len(), 1);
    // the maker takes it back, with all that came of it
    desk.maker.good.borrow_mut().remove(SECRET);
    desk.maker.renews.set(false);
    run(desk.connect(Some("notion"), Connect::default())).unwrap();
    assert_eq!(desk.visits.borrow().len(), 2);
    assert_eq!(desk.state("notion"), AppState::Ready);
}

#[test]
fn connecting_again_that_fails_keeps_what_was_there() {
    let desk = Desk::new(json!({}));
    run(desk.connect(Some("notion"), Connect::default())).unwrap();
    let (config, before) = (desk.config(), desk.detail("notion"));
    desk.maker.broken.set(true);
    run(desk.connect(Some("notion"), Connect::default())).unwrap_err();
    assert_eq!((desk.config(), desk.detail("notion")), (config, before));
    assert_eq!(desk.holding(SECRET), ["mcp-auth"]);
}

#[test]
fn refreshing_never_opens_a_browser() {
    let desk = Desk::new(json!({}));
    run(desk.connect(Some("notion"), Connect::default())).unwrap();
    // an older token is changed for a new one without the user
    desk.maker.good.borrow_mut().remove(SECRET);
    run(apps::refresh(desk.app(), "notion")).unwrap();
    assert_eq!(desk.state("notion"), AppState::Ready);
    assert_eq!(desk.holding("renewed"), ["mcp-auth"]);
    desk.maker.good.borrow_mut().remove("renewed");
    desk.maker.renews.set(false);
    run(apps::refresh(desk.app(), "notion")).unwrap();
    let detail = desk.detail("notion");
    assert_eq!(detail.item.state, AppState::SignIn);
    assert_eq!(detail.tools.len(), 2, "what it had is still shown");
    assert_eq!(desk.visits.borrow().len(), 1);
    // a maker that is down changes nothing
    let desk = Desk::new(json!({}));
    run(desk.connect(Some("notion"), Connect::default())).unwrap();
    desk.maker.broken.set(true);
    run(apps::refresh(desk.app(), "notion")).unwrap_err();
    assert_eq!(desk.state("notion"), AppState::Ready);
}

#[test]
fn a_key_is_in_no_file_but_its_own() {
    let desk = Desk::new(json!({}));
    let error = run(desk.connect(Some("github"), Connect::default())).unwrap_err();
    assert!(error.to_string().contains("key"), "{error}");
    let error = run(desk.connect(Some("github"), with_key(SECRET))).unwrap_err();
    assert!(!error.to_string().contains(SECRET), "{error}");
    assert_eq!(desk.holding(SECRET), [""; 0], "one that opens nothing is not kept");
    assert_eq!(desk.state("github"), AppState::Off);

    desk.maker.good.borrow_mut().insert(SECRET.into());
    run(desk.connect(Some("github"), with_key(SECRET))).unwrap();
    assert_eq!(desk.holding(SECRET), ["mcp-auth"]);
    let detail = desk.detail("github");
    assert_eq!((detail.item.state, detail.item.sign_in), (AppState::Ready, SignIn::Key));
    assert!(!format!("{detail:?}{:?}", apps::all(desk.app()).unwrap()).contains(SECRET));
    assert!(desk.visits.borrow().is_empty());
    for bad in ["", " ", "a\nb"] {
        run(desk.connect(Some("github"), with_key(bad))).unwrap_err();
    }
    assert_eq!(desk.state("github"), AppState::Ready, "the key that is good stays");
    // taken back by its maker
    desk.maker.good.borrow_mut().remove(SECRET);
    run(apps::refresh(desk.app(), "github")).unwrap();
    let item = desk.detail("github").item;
    assert_eq!((item.state, item.sign_in), (AppState::SignIn, SignIn::Key));
}

#[test]
fn an_address_of_the_user_gets_a_name_of_its_own() {
    let desk = Desk::new(json!({}));
    desk.maker.good.borrow_mut().clear(); // open to all
    for (url, id) in [
        ("https://mcp.example.com/mcp", "example"),
        ("https://api.example.org/mcp", "example-2"),
        ("https://tools.example.co.uk/mcp", "example-3"),
        ("https://mcp.servers.com/mcp", "servers-2"),
        ("http://127.0.0.1:81/mcp", "app"),
        ("http://localhost:81/mcp", "localhost"),
        ("https://mcp.example.com/mcp/", "example"), // there already
    ] {
        assert_eq!(run(desk.connect(None, at(url))).unwrap(), id, "{url}");
        assert_eq!(desk.state(id), AppState::Ready);
    }
    assert!(desk.visits.borrow().is_empty(), "who asks for no sign-in gets none");
    // the address of an app of Waja is that app
    assert_eq!(run(desk.connect(None, at(NOTION))).unwrap(), "notion");
    assert_eq!(desk.visits.borrow().len(), 1);
    desk.maker.good.borrow_mut().clear();
    assert!(desk.detail("notion").item.builtin && !desk.detail("example").item.builtin);
    assert_eq!(desk.detail("example").item.title, "example");
    let named = Connect {
        title: Some("My notes".into()),
        ..at("https://notes.test/mcp")
    };
    run(desk.connect(None, named)).unwrap();
    assert_eq!(desk.detail("notes").item.title, "My notes");
    let before = desk.config();
    for bad in [
        "http://mcp.example.net/mcp",
        "https://user:pass@example.net/mcp",
        "file:///etc/passwd",
        "example.net",
        "",
    ] {
        run(desk.connect(None, at(bad))).unwrap_err();
    }
    run(desk.connect(None, Connect::default())).unwrap_err();
    run(desk.connect(Some("nobody"), Connect::default())).unwrap_err();
    assert_eq!(desk.config(), before);
}

#[test]
fn an_address_that_asks_for_a_sign_in_opens_a_browser() {
    let desk = Desk::new(json!({}));
    assert_eq!(
        run(desk.connect(None, at("https://mcp.example.com/mcp"))).unwrap(),
        "example"
    );
    assert_eq!(desk.visits.borrow().len(), 1);
    assert_eq!(desk.detail("example").item.sign_in, SignIn::Browser);
}

#[test]
fn disconnecting_drops_the_token_and_keeps_the_levels() {
    let desk = Desk::new(json!({"mcp": {"servers": {"old": {"url": "https://old.test/mcp"}}}}));
    run(desk.connect(Some("notion"), Connect::default())).unwrap();
    let set = AppSet {
        tools: [("move".to_string(), Level::Off)].into(),
        ..Default::default()
    };
    apps::set(desk.app(), "notion", &set).unwrap();
    apps::disconnect(desk.app(), "notion").unwrap();
    assert_eq!(desk.holding(SECRET), [""; 0]);
    assert_eq!(
        desk.config()["mcp"],
        json!({"servers": {"old": {"url": "https://old.test/mcp"}}})
    );
    assert_eq!(desk.state("notion"), AppState::Off);
    assert!(matches!(apps::disconnect(desk.app(), "notion"), Err(Error::Lookup(_))));
    run(desk.connect(Some("notion"), Connect::default())).unwrap();
    let tools = desk.detail("notion").tools;
    assert_eq!(tools[1].level, Level::Off, "{tools:?}");
}

/// What the user wrote cannot be made again on a screen, so it is only switched off.
#[test]
fn a_server_that_the_user_wrote_is_switched_off_and_on_again() {
    let written = [
        json!({"type": "local", "command": ["my-server", "--root", "/work"], "environment": {"A": "b"}}),
        json!({"url": "https://a.test/mcp", "headers": {"X-Team": "one"}, "protocol": "auto"}),
        json!({"type": "remote", "url": "https://a.test/mcp", "protocol": "auto", "allowed_tools": ["search"]}),
    ];
    for nested in [false, true] {
        for spec in &written {
            let servers = json!({"files": spec, "old": {"url": "https://old.test/mcp"}});
            let mcp = if nested { json!({"servers": servers}) } else { servers };
            let desk = Desk::new(json!({"mcp": mcp}));
            desk.maker.good.borrow_mut().clear();
            let there = |desk: &Desk| {
                let mcp = desk.config()["mcp"].clone();
                if nested { mcp["servers"].clone() } else { mcp }
            };
            apps::disconnect(desk.app(), "files").unwrap();
            let mut off = spec.clone();
            off["enabled"] = json!(false);
            assert_eq!(there(&desk)["files"], off);
            assert_eq!(desk.state("files"), AppState::Off);
            if spec["type"] == "local" {
                continue; // there is no such program here
            }
            run(desk.connect(Some("files"), Connect::default())).unwrap();
            assert_eq!(there(&desk)["files"], *spec);
            assert_eq!(desk.state("files"), AppState::Ready);
            assert_eq!(there(&desk)["old"], json!({"url": "https://old.test/mcp"}));
        }
    }
}

#[test]
fn an_app_that_is_switched_off_in_the_config_is_on_once_it_is_connected() {
    for off in [json!({"enabled": false}), json!({"disabled": true})] {
        let mut spec = json!({"url": NOTION, "protocol": "auto", "allowed_tools": ["search"]});
        spec.as_object_mut().unwrap().extend(off.as_object().unwrap().clone());
        let desk = Desk::new(json!({"mcp": {"notion": spec}}));
        // one that does not come through stays as it is
        run(desk.connect_as(Some("notion"), Connect::default(), "error=access_denied")).unwrap_err();
        assert_eq!(desk.config()["mcp"]["notion"], spec);
        run(desk.connect(Some("notion"), Connect::default())).unwrap();
        assert_eq!(desk.state("notion"), AppState::Ready);
        let now = json!({"url": NOTION, "protocol": "auto", "allowed_tools": ["search"]});
        assert_eq!(desk.config()["mcp"]["notion"], now);
    }
}

/// An agent names an app by its id, and what was given for one address is not good for another.
#[test]
fn the_name_of_an_app_that_was_there_is_not_given_to_another_address() {
    let desk = Desk::new(json!({}));
    desk.maker.good.borrow_mut().clear();
    run(desk.connect(None, at("https://mcp.example.com/mcp"))).unwrap();
    let agent = files::all(desk.app())[0].0.clone();
    let set = AppSet {
        agents: [(agent, true)].into(),
        ..Default::default()
    };
    apps::set(desk.app(), "example", &set).unwrap();
    apps::disconnect(desk.app(), "example").unwrap();
    let id = run(desk.connect(None, at("https://mcp.example.org/mcp"))).unwrap();
    assert_eq!(id, "example-2");
    assert!(desk.detail(&id).item.agents.is_empty());
    // the one that was there gets its own back
    let id = run(desk.connect(None, at("https://mcp.example.com/mcp"))).unwrap();
    assert_eq!((id.as_str(), desk.detail(&id).item.agents.len()), ("example", 1));
}

#[test]
fn an_address_without_a_page_to_sign_in_at_says_that_it_needs_a_key() {
    let desk = Desk::new(json!({}));
    desk.maker.has_no_page.set(true);
    let before = desk.config();
    let error = run(desk.connect(None, at("https://mcp.example.com/mcp"))).unwrap_err();
    let error = error.to_string();
    assert!(
        error.starts_with("This app needs a key, or a sign-in that Waja does not know"),
        "{error}"
    );
    assert!(error.contains("config.json"), "{error}");
    assert_eq!(desk.config(), before);
}

/// The one who waits may give up at any moment, and then nothing puts back what was there.
#[test]
fn a_key_is_kept_only_once_the_app_has_taken_it() {
    let desk = Desk::new(json!({}));
    *desk.maker.kept_in.borrow_mut() = Some(desk.app().home().join("mcp-auth"));
    desk.maker.good.borrow_mut().insert(SECRET.into());
    run(desk.connect(Some("github"), with_key(SECRET))).unwrap();
    assert!(!desk.maker.kept_early.get());
    assert_eq!(desk.holding(SECRET), ["mcp-auth"]);
    // also one that looks like the name of a variable
    desk.maker.good.borrow_mut().insert("$HOME".into());
    run(desk.connect(Some("github"), with_key("$HOME"))).unwrap();
    assert_eq!(desk.state("github"), AppState::Ready);
}

#[test]
fn an_app_tells_in_one_word_what_is_asked_for() {
    let desk = Desk::new(json!({}));
    let asks = || {
        let all = apps::all(desk.app()).unwrap();
        let notion = all.into_iter().find(|app| app.id == "notion").unwrap();
        assert_eq!(notion.asks, desk.detail("notion").item.asks);
        notion.asks
    };
    assert_eq!(asks(), None, "it is not connected");
    run(desk.connect(Some("notion"), Connect::default())).unwrap();
    assert_eq!(asks(), Some(Asks::All), "nothing is known of these tools");
    for (levels, other, told) in [
        ([Level::Allow, Level::Ask], Level::Ask, Asks::Part),
        ([Level::Allow, Level::Allow], Level::Allow, Asks::Nothing),
        ([Level::Off, Level::Off], Level::Off, Asks::Off),
        ([Level::Off, Level::Off], Level::Ask, Asks::All),
    ] {
        let set = AppSet {
            tools: ["search", "move"].map(str::to_string).into_iter().zip(levels).collect(),
            other: Some(other),
            ..Default::default()
        };
        apps::set(desk.app(), "notion", &set).unwrap();
        assert_eq!(asks(), Some(told), "{levels:?} {other:?}");
    }
    std::fs::write(desk.app().home().join("apps.json"), "{").unwrap();
    assert_eq!(asks(), None, "no rule can be read");
}

#[test]
fn a_chat_that_is_open_uses_an_app_connected_meanwhile() {
    let desk = Desk::new(json!({}));
    let offered = || {
        tools::list_tools(desk.app())
            .unwrap()
            .iter()
            .any(|tool| tool.name == "mcp")
    };
    assert!(!offered());
    run(async {
        // another process connects it
        let other = crate::support::beside(
            &desk.t,
            &waja_core::boot::Table {
                modules: waja_ext::MODULES,
                plugins: &[],
            },
            &[],
        );
        llm::set_transport(&other, Rc::new(Wire(desk.maker.clone())));
        desk.maker.good.borrow_mut().insert(SECRET.into());
        apps::connect(&other, Some("github"), &with_key(SECRET), &|_| panic!("no browser"))
            .await
            .unwrap();
        assert!(offered());
        gate::set(desk.app(), None);
        let args = json!({"server": "github", "method": "tools/call", "name": "search"}).to_string();
        let call = json!({"function": {"name": "mcp", "arguments": args}});
        let said = tools::run(desk.app(), call).await.unwrap();
        assert!(said.contains("done"), "{said}");
    });
    assert!(desk.maker.methods().contains(&"tools/call".into()));
}

#[test]
fn an_app_is_given_to_an_agent_and_taken_back() {
    let desk = Desk::new(json!({}));
    run(desk.connect(Some("notion"), Connect::default())).unwrap();
    agent(
        &desk.t,
        "sales",
        json!({"v": 1, "name": "Sales", "job": "sell", "apps": {"notion": {"move": "off"}}}),
    );
    agent(&desk.t, "ops", json!({"v": 1, "name": "Ops"}));
    let give = |id: &str, has: bool| {
        let set = AppSet {
            agents: [(id.to_string(), has)].into(),
            ..Default::default()
        };
        apps::set(desk.app(), "notion", &set)
    };
    let apps_of = |id: &str| files::load(desk.app(), id).unwrap().settings.apps;
    assert_eq!(desk.detail("notion").item.agents, ["sales"]);
    give("ops", true).unwrap();
    give("sales", true).unwrap();
    assert_eq!(desk.detail("notion").item.agents, ["ops", "sales"]);
    assert_eq!(apps_of("sales")["notion"], json!({"move": "off"}), "its own rules stay");
    assert_eq!(apps_of("ops")["notion"], json!({}));
    give("sales", false).unwrap();
    assert!(apps_of("sales").is_empty());
    assert_eq!(files::load(desk.app(), "sales").unwrap().settings.job, "sell");
    // nothing is set when one of them is not there
    let set = AppSet {
        other: Some(Level::Allow),
        agents: [("ops".to_string(), false), ("nobody".to_string(), true)].into(),
        ..Default::default()
    };
    apps::set(desk.app(), "notion", &set).unwrap_err();
    assert_eq!(desk.detail("notion").other, Level::Ask);
    assert_eq!(desk.detail("notion").item.agents, ["ops"]);
    // and nothing for an app that is not connected
    assert!(matches!(
        apps::set(desk.app(), "linear", &AppSet::default()),
        Err(Error::Lookup(_))
    ));
}

#[test]
fn servers_of_the_config_are_in_the_list_with_what_is_wrong_with_them() {
    let desk = Desk::new(json!({"mcp": {"servers": {
        "box": {"type": "local", "command": ["npx", "box"], "description": "Files"},
        "off": {"url": "https://off.test/mcp", "enabled": false},
        "bare": {"url": "https://bare.test/mcp", "key": "$NOT_SET"},
        "odd": {"url": "http://odd.test/mcp?token=secret"},
        "notion": {"url": "https://elsewhere.test/mcp"},
    }}}));
    let all = apps::all(desk.app()).unwrap();
    let of = |id: &str| {
        all.iter()
            .find(|app| app.id == id)
            .unwrap_or_else(|| panic!("{id}"))
            .clone()
    };
    assert_eq!(
        (of("box").state, of("box").sign_in, of("box").says.as_str()),
        (AppState::Ready, SignIn::None, "Files")
    );
    assert_eq!(of("off").state, AppState::Off);
    assert_eq!(of("bare").state, AppState::Broken);
    assert!(of("bare").why.unwrap().contains("NOT_SET"));
    let odd = of("odd");
    assert_eq!((odd.state, odd.host.as_str()), (AppState::Broken, "odd.test"));
    assert!(!format!("{odd:?}").contains("secret"), "{odd:?}");
    // the name of an app of Waja, and another address
    assert!(!of("notion").builtin && of("notion").host == "elsewhere.test");
    assert_eq!(all.iter().filter(|app| app.id == "notion").count(), 1);
    assert_eq!(of("linear").state, AppState::Off);
    assert!(of("linear").english.is_some());
    assert_eq!(desk.maker.asked.borrow().len(), 0, "a list asks no server");
}
