//! The provider `chatgpt`: signing in and out, and what goes to OpenAI with a pass. OpenAI is a fake transport
//! that answers by address, and the browser of the user is a thread that comes back to the address it is given.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::rc::Rc;

use futures_util::FutureExt;
use futures_util::StreamExt;
use futures_util::future::LocalBoxFuture;
use serde_json::{Value, json};
use waja_ai::{HttpRequest, HttpResponse, LlmError, Transport};
use waja_ai_replay::sse;
use waja_core::boot::{self, Table};
use waja_core::testing::{World, run};
use waja_core::{App, kernel};
use waja_ext::llm::{self, Messages, TextSink};
use waja_ext::signin;
use waja_protocol::{KeyState, Query, decode_query};
use waja_util::{Error, Result};

const TABLE: Table = Table {
    modules: waja_ext::MODULES,
    plugins: waja_plugins::PLUGINS,
};
const TOKEN: &str = "https://auth.openai.com/api/accounts/oauth/token";
const MODELS: &str = "https://api.openai.com/v1/models";
const RESPONSES: &str = "https://api.openai.com/v1/responses";
const REVOKE: &str = "https://auth.openai.com/api/accounts/oauth/revoke";
const PLAN: &str = "openid chatgpt.tokens.use.direct";
/// The clock of a [`World`].
const NOW: i64 = 1_800_000_000;

type Refuses = Box<dyn Fn(&HttpRequest, usize) -> Option<(u16, String)>>;

/// OpenAI. Each pass it gives out has a number of its own.
struct OpenAi {
    asked: RefCell<Vec<HttpRequest>>,
    /// The number that the browser was sent with, for the ID token.
    nonce: RefCell<String>,
    /// What an ID token says beside what it should.
    says: RefCell<Value>,
    /// What an answer with a pass has beside what it should.
    grants: RefCell<Value>,
    given: Cell<usize>,
    /// Asked first, with how often this address was asked before.
    refuses: RefCell<Refuses>,
}

impl OpenAi {
    fn new() -> Rc<OpenAi> {
        Rc::new(OpenAi {
            asked: RefCell::default(),
            nonce: RefCell::default(),
            says: RefCell::new(json!({})),
            grants: RefCell::new(json!({})),
            given: Cell::new(0),
            refuses: RefCell::new(Box::new(|_, _| None)),
        })
    }

    fn refuse(&self, how: impl Fn(&HttpRequest, usize) -> Option<(u16, String)> + 'static) {
        *self.refuses.borrow_mut() = Box::new(how);
    }

    fn to(&self, url: &str) -> Vec<HttpRequest> {
        let asked = self.asked.borrow();
        asked.iter().filter(|request| request.url == url).cloned().collect()
    }

    fn grant(&self, client: &str) -> String {
        let number = self.given.get() + 1;
        self.given.set(number);
        let mut says = json!({
            "iss": "https://auth.openai.com", "aud": client, "sub": "user-1", "exp": NOW + 600,
            "nonce": *self.nonce.borrow(),
        });
        merge(&mut says, &self.says.borrow());
        let id = format!("h.{}.s", signin::base64(says.to_string().as_bytes(), true));
        let mut grant = json!({
            "access_token": format!("access-secret-{number}"), "refresh_token": format!("refresh-secret-{number}"),
            "id_token": id, "token_type": "Bearer", "expires_in": 3600, "scope": PLAN,
        });
        merge(&mut grant, &self.grants.borrow());
        grant.to_string()
    }
}

fn merge(value: &mut Value, more: &Value) {
    for (name, more) in more.as_object().unwrap() {
        value[name] = more.clone();
    }
}

fn form(request: &HttpRequest) -> BTreeMap<String, String> {
    let text = String::from_utf8(request.body.clone().unwrap()).unwrap();
    pairs(&text)
}

/// The names and values of a query; `%` stands before two hex digits.
fn pairs(text: &str) -> BTreeMap<String, String> {
    let plain = |text: &str| {
        let (bytes, mut out, mut at) = (text.as_bytes(), Vec::new(), 0);
        while at < bytes.len() {
            match bytes[at] {
                b'%' => {
                    out.push(u8::from_str_radix(&text[at + 1..at + 3], 16).unwrap());
                    at += 2;
                }
                b'+' => out.push(b' '),
                byte => out.push(byte),
            }
            at += 1;
        }
        String::from_utf8(out).unwrap()
    };
    let pair = |pair: &str| pair.split_once('=').map(|(name, value)| (plain(name), plain(value)));
    text.split('&').filter_map(pair).collect()
}

fn header(request: &HttpRequest, name: &str) -> Option<String> {
    let found = request.headers.iter().find(|(have, _)| have.eq_ignore_ascii_case(name));
    found.map(|(_, value)| value.clone())
}

fn hello() -> String {
    let said = json!({"type": "message", "content": [{"type": "output_text", "text": "hello"}]});
    let events = [
        json!({"type": "response.output_item.done", "item": said}),
        json!({"type": "response.completed", "response": {"usage": {"input_tokens": 2, "output_tokens": 4}}}),
    ];
    sse(&events).body
}

fn models() -> String {
    json!({"models": [
        {"slug": "b", "display_name": "B", "visibility": "list"},
        {"slug": "hidden", "visibility": "hide"},
        {"slug": "a", "visibility": "list"},
    ]})
    .to_string()
}

impl Transport for OpenAi {
    fn send(&self, request: HttpRequest) -> LocalBoxFuture<'_, std::result::Result<HttpResponse, LlmError>> {
        async move {
            tokio::task::yield_now().await; // so that others get their turn, as with a real one
            let before = self.to(&request.url).len();
            let refused = (self.refuses.borrow())(&request, before);
            let (status, body) = refused.unwrap_or_else(|| match request.url.as_str() {
                TOKEN => (200, self.grant(&form(&request)["client_id"])),
                MODELS => (200, models()),
                RESPONSES => (200, hello()),
                REVOKE => (200, String::new()),
                "https://auth.openai.com/.well-known/openid-configuration" => {
                    (200, json!({"revocation_endpoint": REVOKE}).to_string())
                }
                _ => (404, "unknown".to_string()),
            });
            self.asked.borrow_mut().push(request);
            let body = futures_util::stream::iter(vec![Ok(body.into_bytes())]).boxed_local();
            Ok(HttpResponse {
                status,
                headers: Vec::new(),
                body,
            })
        }
        .boxed_local()
    }
}

fn start(world: &World, openai: &Rc<OpenAi>, argv: &[&str]) -> Rc<App> {
    let mut boot = world.boot();
    boot.argv = argv.iter().map(|word| word.to_string()).collect();
    let app = boot::boot(boot, &TABLE, None).unwrap();
    llm::set_transport(&app, openai.clone() as Rc<dyn Transport>);
    app
}

struct Said {
    code: i32,
    out: String,
    err: String,
}

impl Said {
    fn last(&self) -> Query {
        assert_eq!((self.code, self.err.as_str()), (0, ""));
        decode_query(self.out.lines().last().unwrap()).unwrap()
    }
}

/// `waja <argv>`; when it gives a page to visit, the browser comes back with what `brings` makes of the page.
fn waja(
    world: &World,
    openai: &Rc<OpenAi>,
    argv: &[&str],
    brings: impl Fn(&BTreeMap<String, String>) -> String,
) -> Said {
    let app = start(world, openai, argv);
    let code = run(async {
        let browser = async {
            loop {
                if let Some(line) = world.out.text().lines().next() {
                    let Ok(Query::Visit { url }) = decode_query(line) else {
                        break;
                    };
                    let page = pairs(url.split_once('?').unwrap().1);
                    *openai.nonce.borrow_mut() = page["nonce"].clone();
                    let back = page["redirect_uri"].strip_prefix("http://").unwrap();
                    let (host, path) = back.split_once('/').unwrap();
                    let line = format!("GET /{path}?{} HTTP/1.1\r\n\r\n", brings(&page));
                    let host = host.to_string();
                    std::thread::spawn(move || {
                        let mut socket = std::net::TcpStream::connect(host).unwrap();
                        socket.write_all(line.as_bytes()).unwrap();
                        let _ = socket.read_to_end(&mut Vec::new());
                    });
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(1)).await;
            }
            std::future::pending::<i32>().await
        };
        tokio::select! {
            code = kernel::run(&app, app.argv()) => code.unwrap(),
            code = browser => code,
        }
    });
    Said {
        code,
        out: world.out.take(),
        err: world.err.take(),
    }
}

fn lets_in(page: &BTreeMap<String, String>) -> String {
    format!("code=c0de&client_id=oaiapp_1&state={}", page["state"])
}

fn connect(world: &World, openai: &Rc<OpenAi>) -> Said {
    waja(world, openai, &["account", "connect", "chatgpt"], lets_in)
}

fn file(world: &World) -> PathBuf {
    world.boot().home.join("model-auth/chatgpt.json")
}

fn kept(world: &World) -> Value {
    serde_json::from_str(&std::fs::read_to_string(file(world)).unwrap()).unwrap()
}

/// A home that is signed in, with a pass that lasts for so many seconds.
fn signed_in(lasts: i64) -> World {
    let world = World::new();
    std::fs::create_dir_all(file(&world).parent().unwrap()).unwrap();
    let kept = json!({"host": "urn:uuid:h", "client": "oaiapp_1", "subject": "user-1", "access": "access-secret-0",
        "refresh": "refresh-secret-0", "expires": NOW + lasts});
    std::fs::write(file(&world), kept.to_string()).unwrap();
    configure(&world, json!({"provider": "chatgpt", "model": "m"}));
    world
}

fn configure(world: &World, settings: Value) {
    let folder = world.boot().home.join("config/.waja");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("config.json"), settings.to_string()).unwrap();
}

fn hi() -> Messages {
    messages(&[json!({"role": "user", "content": "hi"})])
}

fn messages(all: &[Value]) -> Messages {
    Rc::new(RefCell::new(
        all.iter().map(|m| m.as_object().unwrap().clone()).collect(),
    ))
}

fn say(app: &App, messages: Messages) -> Result<String> {
    let quiet: TextSink = Rc::new(|_| {});
    let reply = run(llm::complete(app, messages, Some(quiet), Vec::new()))?;
    Ok(reply["content"].as_str().unwrap().to_string())
}

fn key(world: &World, openai: &Rc<OpenAi>) -> (KeyState, bool) {
    let said = waja(world, openai, &["query", "providers"], lets_in);
    assert!(!said.out.contains("secret"), "{}", said.out);
    let Query::Providers(all) = said.last() else {
        panic!("not providers");
    };
    let one = all.into_iter().find(|one| one.name == "chatgpt").unwrap();
    (one.key, one.sign_in)
}

// ---- signing in ----

#[test]
fn a_first_sign_in_is_kept_for_the_owner_alone() {
    let (world, openai) = (World::new(), OpenAi::new());
    assert_eq!(key(&world, &openai), (KeyState::Missing, true));
    let said = connect(&world, &openai);
    assert_eq!(said.last(), Query::Ok {});
    assert!(!said.out.contains("secret"), "{}", said.out);

    let Ok(Query::Visit { url }) = decode_query(said.out.lines().next().unwrap()) else {
        panic!("{}", said.out);
    };
    let (place, page) = url.split_once('?').unwrap();
    let page = pairs(page);
    assert_eq!(place, "https://auth.openai.com/api/accounts/authorize");
    for (name, value) in [
        ("client_id", "dynamic_agent_client"),
        ("agent_name_hint", "Waja"),
        ("response_type", "code"),
        ("resource", "https://api.openai.com/v1"),
        ("code_challenge_method", "S256"),
        (
            "scope",
            "openid profile email offline_access resource.invoke chatgpt.tokens.use.direct",
        ),
    ] {
        assert_eq!(page[name], value, "{name}");
    }
    let host = &page["ext_agent_host_id"];
    let parts: Vec<&str> = host.strip_prefix("urn:uuid:").unwrap().split('-').collect();
    assert_eq!(parts.iter().map(|p| p.len()).collect::<Vec<_>>(), [8, 4, 4, 4, 12]);
    assert!(parts[2].starts_with('4') && parts[3].starts_with(['8', '9', 'a', 'b']));

    let form = form(&openai.to(TOKEN)[0]);
    assert_eq!(form["grant_type"], "authorization_code");
    assert_eq!(
        (form["client_id"].as_str(), form["code"].as_str()),
        ("oaiapp_1", "c0de")
    );
    assert_eq!(form["redirect_uri"], page["redirect_uri"]);
    assert_eq!(form["resource"], "https://api.openai.com/v1");
    let mode = |path: PathBuf| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(file(&world)), 0o600);
    assert_eq!(mode(file(&world).parent().unwrap().into()), 0o700);
    assert_eq!(kept(&world)["expires"], NOW + 3600);
    assert_eq!(key(&world, &openai), (KeyState::Set, true));
}

#[test]
fn a_later_sign_in_is_of_the_same_waja_and_the_same_user() {
    let (world, openai) = (World::new(), OpenAi::new());
    connect(&world, &openai);
    let host = kept(&world)["host"].clone();
    let again = |brings: &str| {
        let seen = RefCell::new(BTreeMap::new());
        let said = waja(&world, &openai, &["account", "connect", "chatgpt"], |page| {
            *seen.borrow_mut() = page.clone();
            format!("{brings}&state={}", page["state"])
        });
        (said, seen.into_inner())
    };
    // the id may be left out by then
    let (said, page) = again("code=c");
    assert_eq!(said.last(), Query::Ok {});
    assert_eq!(page["client_id"], "oaiapp_1");
    assert!(!page.contains_key("agent_name_hint"));
    assert_eq!(page["ext_agent_host_id"], host.as_str().unwrap());

    *openai.says.borrow_mut() = json!({"sub": "user-2"});
    let before = kept(&world);
    let (said, _) = again("code=c");
    assert!(said.err.contains("another ChatGPT account"), "{}", said.err);
    assert_eq!(kept(&world)["access"], before["access"]);

    // the one after that starts anew, in case OpenAI has forgotten the id
    let (said, page) = again("code=c&client_id=oaiapp_2");
    assert_eq!(said.last(), Query::Ok {});
    assert_eq!(page["client_id"], "dynamic_agent_client");
    assert_eq!(
        (&kept(&world)["client"], &kept(&world)["subject"]),
        (&json!("oaiapp_2"), &json!("user-2"))
    );
    assert_eq!(kept(&world)["host"], host);
}

#[test]
fn a_sign_in_that_goes_wrong_keeps_nothing_and_tells_no_secret() {
    let ok = json!({});
    for (says, grants, why) in [
        (
            json!({"iss": "https://evil.test"}),
            ok.clone(),
            "something else than expected",
        ),
        (json!({"aud": "other"}), ok.clone(), "something else than expected"),
        (json!({"aud": ["other"]}), ok.clone(), "something else than expected"),
        (json!({"nonce": "other"}), ok.clone(), "something else than expected"),
        (json!({"exp": NOW}), ok.clone(), "something else than expected"),
        (json!({"sub": ""}), ok.clone(), "something else than expected"),
        (ok.clone(), json!({"id_token": null}), "something else than expected"),
        (ok.clone(), json!({"token_type": "mac"}), "something else than expected"),
        (
            ok.clone(),
            json!({"refresh_token": null}),
            "something else than expected",
        ),
        (
            ok.clone(),
            json!({"scope": "openid email"}),
            "did not allow Waja to use your ChatGPT plan",
        ),
    ] {
        let (world, openai) = (World::new(), OpenAi::new());
        *openai.says.borrow_mut() = says.clone();
        *openai.grants.borrow_mut() = grants.clone();
        let said = connect(&world, &openai);
        assert_ne!(said.code, 0, "{says} {grants}");
        assert!(said.err.contains(why), "{says} {grants}: {}", said.err);
        assert!(!(said.err + &said.out).contains("secret"), "{says} {grants}");
        assert!(!file(&world).exists(), "{says} {grants}");
    }
}

#[test]
fn a_user_who_declines_and_a_code_that_is_refused_keep_nothing() {
    let (world, openai) = (World::new(), OpenAi::new());
    let argv = ["account", "connect", "chatgpt"];
    let said = waja(&world, &openai, &argv, |page| {
        format!("error=access_denied&state={}", page["state"])
    });
    assert!(said.err.contains("declined"), "{}", said.err);
    let said = waja(&world, &openai, &argv, |page| {
        format!("code=c&state={}", page["state"]) // whoever it is did not get an id
    });
    assert!(said.err.contains("something else than expected"), "{}", said.err);
    assert!(openai.asked.borrow().is_empty());

    openai.refuse(|_, _| Some((400, r#"{"error":"invalid_grant","said":"secret"}"#.into())));
    let said = connect(&world, &openai);
    assert!(said.err.contains("answered 400"), "{}", said.err);
    assert!(!said.err.contains("secret"), "{}", said.err);
    assert!(!file(&world).exists());
}

#[test]
fn only_a_provider_that_is_signed_in_to_can_be_connected() {
    let (world, openai) = (World::new(), OpenAi::new());
    for argv in [
        &["account"][..],
        &["account", "connect"],
        &["account", "connect", "anthropic"],
    ] {
        let said = waja(&world, &openai, argv, lets_in);
        assert!(said.code != 0 && said.out.is_empty(), "{argv:?}");
    }
}

/// The command that chooses a provider stays what it is.
#[test]
fn the_provider_is_chosen_by_name() {
    let (world, openai) = (World::new(), OpenAi::new());
    let said = waja(&world, &openai, &["provider", "chatgpt"], lets_in);
    assert_eq!((said.code, said.err.as_str()), (0, ""));
    assert_eq!(waja(&world, &openai, &["provider"], lets_in).out.trim(), "chatgpt");
    assert_eq!(key(&world, &openai), (KeyState::Missing, true));
}

#[test]
fn signing_out_forgets_everything_and_tells_openai() {
    let (world, openai) = (signed_in(600), OpenAi::new());
    let out = || waja(&world, &openai, &["account", "disconnect", "chatgpt"], lets_in);
    assert_eq!(out().last(), Query::Ok {});
    assert!(!file(&world).exists());
    let form = form(&openai.to(REVOKE)[0]);
    assert_eq!(form["token"], "refresh-secret-0");
    assert_eq!(
        (form["token_type_hint"].as_str(), form["client_id"].as_str()),
        ("refresh_token", "oaiapp_1")
    );
    assert_eq!(key(&world, &openai).0, KeyState::Missing);
    assert_eq!(out().last(), Query::Ok {}, "there is nothing to sign out of");
    assert_eq!(openai.to(REVOKE).len(), 1);
}

#[test]
fn signing_out_works_without_openai() {
    let (world, openai) = (signed_in(600), OpenAi::new());
    openai.refuse(|_, _| Some((500, String::new())));
    let said = waja(&world, &openai, &["account", "disconnect", "chatgpt"], lets_in);
    assert_eq!(said.last(), Query::Ok {});
    assert!(!file(&world).exists());
}

// ---- using it ----

#[test]
fn the_pass_goes_with_each_request_and_the_listed_models_are_told() {
    let (world, openai) = (signed_in(600), OpenAi::new());
    let app = start(&world, &openai, &[]);
    let (provider, _) = llm::current(&app).unwrap();
    assert_eq!(run(llm::models(&app, &provider)).unwrap(), ["a", "b"]);
    assert_eq!(say(&app, hi()).unwrap(), "hello");
    let asked = openai.asked.borrow();
    assert_eq!(asked.len(), 2, "a pass that lasts is not renewed");
    for request in asked.iter() {
        assert_eq!(
            header(request, "authorization").as_deref(),
            Some("Bearer access-secret-0")
        );
    }
    let sent: Value = serde_json::from_slice(asked[1].body.as_deref().unwrap()).unwrap();
    assert_eq!((&sent["store"], &sent["model"]), (&json!(false), &json!("m")));
}

#[test]
fn whoever_is_not_signed_in_is_told_so_and_nothing_is_sent() {
    let openai = OpenAi::new();
    let world = World::new();
    configure(&world, json!({"provider": "chatgpt", "model": "m"}));
    let error = say(&start(&world, &openai, &[]), hi()).unwrap_err().to_string();
    assert!(error.contains("not signed in to ChatGPT"), "{error}");
    assert!(openai.asked.borrow().is_empty());
}

#[test]
fn a_config_with_another_address_gets_no_pass() {
    for url in [
        "https://evil.test/v1",
        "http://api.openai.com/v1",
        "https://api.openai.com/v1/../v2",
        "https://api.openai.com/v1@evil.test",
    ] {
        let (world, openai) = (signed_in(600), OpenAi::new());
        configure(
            &world,
            json!({"provider": "chatgpt", "model": "m", "providers": {"chatgpt": {"url": url}}}),
        );
        openai.refuse(|_, _| Some((400, "no".into())));
        say(&start(&world, &openai, &[]), hi()).unwrap_err();
        let asked = openai.asked.borrow();
        assert_eq!(asked.len(), 1, "{url}");
        assert!(asked.iter().all(|r| header(r, "authorization").is_none()), "{url}");
        drop(asked);
        assert_eq!(key(&world, &openai).0, KeyState::Missing, "{url}");
    }
    // and so does another provider that says of itself that it is signed in to
    let (world, openai) = (signed_in(600), OpenAi::new());
    let other = json!({"url": "https://api.openai.com/v1", "api": "responses", "sign_in": true, "key": ""});
    configure(
        &world,
        json!({"provider": "x", "model": "m", "providers": {"x": other}}),
    );
    say(&start(&world, &openai, &[]), hi()).unwrap();
    assert_eq!(header(&openai.asked.borrow()[0], "authorization"), None);
}

#[test]
fn a_pass_that_ends_is_renewed_once_by_whoever_comes_first() {
    let (world, openai) = (signed_in(59), OpenAi::new());
    let (one, two) = (start(&world, &openai, &[]), start(&world, &openai, &[]));
    let (provider, _) = llm::current(&one).unwrap();
    run(async {
        let (a, b) = tokio::join!(llm::models(&one, &provider), llm::models(&two, &provider));
        a.unwrap();
        b.unwrap();
    });
    let renewed = openai.to(TOKEN);
    assert_eq!(renewed.len(), 1);
    let form = form(&renewed[0]);
    assert_eq!(form["grant_type"], "refresh_token");
    assert_eq!(
        (form["client_id"].as_str(), form["refresh_token"].as_str()),
        ("oaiapp_1", "refresh-secret-0")
    );
    for request in openai.to(MODELS) {
        assert_eq!(
            header(&request, "authorization").as_deref(),
            Some("Bearer access-secret-1")
        );
    }
    let now = kept(&world);
    assert_eq!(
        (&now["refresh"], &now["subject"]),
        (&json!("refresh-secret-1"), &json!("user-1"))
    );
}

#[test]
fn a_pass_that_is_refused_before_its_time_is_renewed_once() {
    let (world, openai) = (signed_in(600), OpenAi::new());
    let app = start(&world, &openai, &[]);
    openai.refuse(|request, _| {
        let old = header(request, "authorization").is_some_and(|pass| pass.ends_with("-0"));
        old.then(|| (401, "no".into()))
    });
    assert_eq!(say(&app, hi()).unwrap(), "hello");
    openai.refuse(|request, _| (request.url == RESPONSES).then(|| (401, "no".into())));
    let before = openai.to(RESPONSES).len();
    say(&app, hi()).unwrap_err();
    assert_eq!(openai.to(RESPONSES).len(), before + 2, "it is not renewed for ever");
}

#[test]
fn a_sign_in_that_has_ended_is_dropped_but_not_who_the_user_is() {
    for answer in [
        r#"{"error":"invalid_grant"}"#,
        r#"{"error":{"code":"refresh_token_reused"}}"#,
    ] {
        let (world, openai) = (signed_in(0), OpenAi::new());
        openai.refuse(move |_, _| Some((400, answer.into())));
        let error = say(&start(&world, &openai, &[]), hi()).unwrap_err().to_string();
        assert!(error.contains("Sign in again"), "{error}");
        assert_eq!(
            kept(&world),
            json!({"host": "urn:uuid:h", "client": "oaiapp_1", "subject": "user-1"})
        );
        assert_eq!(key(&world, &openai).0, KeyState::Missing);
    }
}

#[test]
fn a_renewal_that_only_fails_for_now_keeps_the_sign_in() {
    let (world, openai) = (signed_in(0), OpenAi::new());
    let app = start(&world, &openai, &[]);
    let (provider, _) = llm::current(&app).unwrap();
    for (status, passing) in [(503, true), (400, false)] {
        openai.refuse(move |_, _| Some((status, "secret".into())));
        let error = run(llm::models(&app, &provider)).unwrap_err();
        assert_eq!(matches!(error, Error::Unavailable(_)), passing, "{error}");
        assert!(!error.to_string().contains("secret"));
        assert_eq!(kept(&world)["refresh"], "refresh-secret-0");
    }
}

#[test]
fn a_plan_that_is_used_up_is_told_at_once_and_not_tried_again() {
    let spent = |place: &str| {
        let body = json!({"error": {"message": "no", "code": "subscription_sharing_usage_limit_exceeded"}});
        match place {
            "answer" => (429, body.to_string()),
            _ => (200, sse(&[json!({"type": "response.failed", "response": body})]).body),
        }
    };
    for place in ["answer", "stream"] {
        let (world, openai) = (signed_in(600), OpenAi::new());
        openai.refuse(move |_, _| Some(spent(place)));
        let error = say(&start(&world, &openai, &[]), hi()).unwrap_err();
        assert!(
            matches!(&error, Error::Runtime(why) if why.contains("https://chatgpt.com/settings/usage")),
            "{error}"
        );
        assert_eq!(openai.asked.borrow().len(), 1, "{place}");
    }
}

#[test]
fn what_was_reasoned_is_left_out_once_it_is_refused() {
    let (world, openai) = (signed_in(600), OpenAi::new());
    openai.refuse(|request, _| {
        let body = String::from_utf8_lossy(request.body.as_deref().unwrap_or_default());
        body.contains("encrypted").then(|| (400, "bad item".into()))
    });
    let items = json!([{"type": "reasoning", "encrypted_content": "e"}]);
    let kept = json!({"provider": "chatgpt", "model": "m", "items": items});
    let talk = messages(&[
        json!({"role": "user", "content": "one"}),
        json!({"role": "assistant", "content": "two", "_extras": {"responses.items": kept}}),
        json!({"role": "user", "content": "three"}),
    ]);
    assert_eq!(say(&start(&world, &openai, &[]), talk.clone()).unwrap(), "hello");
    assert_eq!(openai.asked.borrow().len(), 2);
    assert!(!talk.borrow()[1].contains_key("_extras"));
}
