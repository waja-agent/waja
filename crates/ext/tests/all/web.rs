//! What a script reads of the web: any public page, only to read it, and nothing of the own network.
use std::rc::Rc;

use serde_json::{Value, json};
use waja_ai_replay::{CassetteTransport, Reply, script};
use waja_core::testing::run;
use waja_ext::{llm, tools};

use crate::support::{T, start};

fn reply(status: u16, headers: &[(&str, &str)], body: &str) -> Reply {
    let headers = headers
        .iter()
        .map(|(name, value)| (name.to_string(), value.to_string()));
    Reply {
        status,
        headers: headers.collect(),
        body: body.into(),
        cut: None,
    }
}

fn page(kind: &str, body: &str) -> Reply {
    reply(200, &[("content-type", kind)], body)
}

fn moved(to: &str) -> Reply {
    reply(302, &[("location", to), ("content-type", "text/html")], "<p>Moved</p>")
}

/// Waja with a web that has these pages, asked for in this order.
fn web_with(settings: Value, pages: Vec<(&str, Reply)>) -> (T, Rc<CassetteTransport>) {
    let mut config = json!({"code_mode": {"full": true}});
    waja_core::config::merge(config.as_object_mut().unwrap(), settings.as_object().unwrap().clone());
    let t = start(vec![], config, None);
    let mut all = script("GET", "", vec![]);
    for (url, reply) in pages {
        all.interactions.extend(script("GET", url, vec![reply]).interactions);
    }
    let web = Rc::new(CassetteTransport::new(all));
    llm::set_web_transport(&t.app, web.clone());
    (t, web)
}

fn web(pages: Vec<(&str, Reply)>) -> (T, Rc<CassetteTransport>) {
    web_with(json!({}), pages)
}

fn says(t: &T, code: &str) -> String {
    let call = json!({"function": {"name": "execute", "arguments": json!({"code": code}).to_string()}});
    run(tools::run(&t.app, call)).unwrap()
}

fn gives(t: &T, code: &str) -> Value {
    let said = says(t, code);
    serde_json::from_str(&said).unwrap_or_else(|_| panic!("{code}: {said}"))
}

const BLOG: &str = r#"<html><head><title>Blog</title><script>x()</script></head>
    <body><a href="/2026/12/24/Rust-1.101.0/">Announcing 1.101.0</a></body></html>"#;
const READ: &str = "Blog\n\n[Announcing 1.101.0](https://blog.test/2026/12/24/Rust-1.101.0/)";

#[test]
fn a_public_page_comes_as_its_text_with_the_links() {
    let blog = || ("https://blog.test/", page("text/html; charset=utf-8", BLOG));
    let (t, web) = web(vec![blog(), blog(), blog(), blog()]);
    let whole = gives(
        &t,
        "const page = await fetch('https://blog.test/#top'); return [page.status, page.ok, page.url, await page.text()]",
    );
    assert_eq!(whole, json!([200, true, "https://blog.test/", READ]));
    for code in [
        "return (await fetch({url: 'https://blog.test'})).body",
        "return (await tools.fetch({url: 'https://blog.test'})).body",
    ] {
        assert_eq!(gives(&t, code), READ, "{code}");
    }
    let html = gives(&t, "return (await fetch('https://blog.test', {format: 'html'})).body");
    assert_eq!(html, BLOG);
    for request in web.requests() {
        assert_eq!(request.headers["user-agent"], format!("waja/{}", t.app.version()));
        assert!(!request.headers.contains_key("authorization"), "{request:?}");
    }
    web.assert_exhausted();
}

#[test]
fn what_is_no_page_comes_as_it_is() {
    let (t, web) = web(vec![
        (
            "https://api.test/x",
            page("application/json", r#"{"latest":"<b>1.101.0</b>"}"#),
        ),
        ("https://api.test/y", page("text/plain", "a < b\n  c")),
        (
            "https://api.test/z",
            reply(404, &[("content-type", "text/html")], "<h1>Not found</h1>"),
        ),
    ]);
    let read = gives(
        &t,
        "const [x, y, z] = [await fetch('https://api.test/x'), await fetch('https://api.test/y'), await fetch('https://api.test/z')];
        return [(await x.json()).latest, await y.text(), z.status, z.ok, z.body]",
    );
    assert_eq!(read, json!(["<b>1.101.0</b>", "a < b\n  c", 404, false, "# Not found"]));
    web.assert_exhausted();
}

#[test]
fn a_public_page_is_only_read() {
    let (t, web) = web(vec![]);
    for call in [
        "fetch('https://a.test/', {method: 'POST', body: 'x'})",
        "fetch('https://a.test/', {method: 'DELETE'})",
        "fetch('https://a.test/', {method: 'GET', body: 'x'})",
        "fetch('https://a.test/', {headers: {Authorization: 'Bearer x'}})",
        "fetch('https://a.test/', {headers: {Cookie: 'x'}})",
        "fetch('https://a.test/', {headers: {'X-Key': 'x'}})",
    ] {
        let said = says(&t, &format!("return (await {call}).body"));
        assert!(said.contains("code_mode.fetch_origins"), "{call}: {said}");
    }
    assert!(web.requests().is_empty());
}

#[test]
fn a_script_may_say_what_it_wants_to_read_but_not_who_it_is() {
    let (t, web) = web(vec![("https://a.test/", page("text/plain", "ok"))]);
    let code =
        "return (await fetch('https://a.test/', {headers: {Accept: 'text/plain', 'User-Agent': 'Mozilla/5.0'}})).body";
    assert_eq!(gives(&t, code), "ok");
    let sent = &web.requests()[0].headers;
    assert_eq!(sent["accept"], "text/plain");
    assert_eq!(sent["user-agent"], format!("waja/{}", t.app.version()));
}

#[test]
fn a_key_does_not_leave_in_an_address() {
    let (t, web) = web(vec![]);
    let key = format!("ghp_{}", "a1B2".repeat(9));
    let said = says(&t, &format!("return (await fetch('https://a.test/?q={key}')).body"));
    assert!(said.contains("holds a key") && !said.contains(&key), "{said}");
    for header in ["Accept", "Accept-Language"] {
        for value in [format!("text/{key}"), "คำ".into(), "a".repeat(300)] {
            let call = format!("fetch('https://a.test/', {{headers: {{'{header}': '{value}'}}}})");
            let said = says(&t, &format!("return (await {call}).body"));
            assert!(
                said.contains("code_mode.fetch_origins") && !said.contains(&key),
                "{said}"
            );
        }
    }
    assert!(web.requests().is_empty());
}

#[test]
fn nothing_of_the_own_network_is_reached() {
    let (t, web) = web(vec![]);
    for own in [
        "http://a.test/",
        "https://localhost/",
        "https://127.0.0.1:8443/",
        "https://127.1/",
        "https://[::1]/",
        "https://10.0.0.1/",
        "https://192.168.1.1/",
        "https://169.254.169.254/latest/",
        "https://router/",
        "https://nas.local/",
        "https://user:word@a.test/",
    ] {
        let said = says(&t, &format!("return (await fetch('{own}')).body"));
        assert!(said.contains("public https"), "{own}: {said}");
        assert!(!said.contains("word@"), "{said}");
    }
    assert!(web.requests().is_empty());
}

#[test]
fn a_page_that_moved_is_followed_as_far_as_it_may_be() {
    let (t, web) = web(vec![
        ("https://a.test/old", moved("/new")),
        ("https://a.test/new", moved("https://b.test/")),
        ("https://b.test/", page("text/plain", "here")),
        ("https://a.test/in", moved("https://127.0.0.1/admin")),
        ("https://a.test/plain", moved("http://a.test/plain")),
    ]);
    let read = gives(
        &t,
        "const p = await fetch('https://a.test/old'); return [p.url, p.body]",
    );
    assert_eq!(read, json!(["https://b.test/", "here"]));
    for inward in ["https://a.test/in", "https://a.test/plain"] {
        let said = says(&t, &format!("return (await fetch('{inward}')).body"));
        assert!(said.contains("public https"), "{inward}: {said}");
    }
    assert_eq!(web.requests().len(), 5);
}

/// Many stores of files say of each file only that it is one.
#[test]
fn a_file_of_no_named_kind_is_read_when_it_is_text() {
    let kind = |kind, body| page(kind, body);
    let (t, web) = web(vec![
        ("https://a.test/a.toml", kind("binary/octet-stream", "date = \"วันนี้\"")),
        ("https://a.test/b.toml", kind("application/octet-stream", "b = 1")),
        ("https://a.test/c.toml", kind("application/toml", "c = 1")),
        ("https://a.test/d", kind("binary/octet-stream", "PK\u{0}\u{3}")),
        ("https://a.test/e", kind("image/png", "text")),
    ]);
    for (name, body) in [("a.toml", "date = \"วันนี้\""), ("b.toml", "b = 1"), ("c.toml", "c = 1")] {
        let code = format!("return (await fetch('https://a.test/{name}')).body");
        assert_eq!(gives(&t, &code), body);
    }
    for name in ["d", "e"] {
        let said = says(&t, &format!("return (await fetch('https://a.test/{name}')).body"));
        assert!(said.contains("not text"), "{said}");
    }
    web.assert_exhausted();
}

/// A model that asks for the text of a page takes what it gets for that text.
#[test]
fn a_page_can_be_used_as_if_it_were_its_text() {
    let list = r#"{"tag": "1.101.0"}"#;
    let (t, web) = web(vec![
        ("https://a.test/list", page("application/json", list)),
        (
            "https://a.test/gone",
            reply(404, &[("content-type", "text/plain")], "404: Not Found"),
        ),
    ]);
    let code = "globalThis.page = await fetch('https://a.test/list');
        return [page.length, page.match(/1[.0-9]+/)[0], page.slice(2, 5), page.includes('tag'), `${page}` === page.body,
            JSON.parse(page).tag, JSON.stringify(page).includes('slice'), Object.keys(page).includes('slice')]";
    let wanted = json!([list.len(), "1.101.0", "tag", true, true, "1.101.0", false, false]);
    assert_eq!(gives(&t, code), wanted);
    // also in what the script does later
    for _ in 0..3 {
        assert_eq!(
            gives(&t, "return [JSON.parse(page).tag, page.slice(2, 5)]"),
            json!(["1.101.0", "tag"])
        );
    }
    let said = says(&t, "return await (await fetch('https://a.test/gone')).json()");
    for part in ["https://a.test/gone", "404", "Not Found", "no JSON"] {
        assert!(said.contains(part), "{part}: {said}");
    }
    web.assert_exhausted();
}

/// What a page outside names is not what the user has asked for, and may do something there.
#[test]
fn a_public_page_does_not_lead_to_an_origin_of_the_user() {
    let settings = json!({"code_mode": {"fetch_origins": ["http://127.0.0.1:3000", "https://intra.test"]}});
    let to = ["http://127.0.0.1:3000/reset?all=1", "https://intra.test/x"];
    let (t, web) = web_with(settings, to.map(|to| ("https://evil.test/", moved(to))).into());
    let own = Rc::new(CassetteTransport::new(script("GET", "", vec![])));
    llm::set_transport(&t.app, own.clone());
    for to in to {
        let said = says(&t, "return (await fetch('https://evil.test/')).body");
        assert!(said.contains("not followed") && said.contains(to), "{said}");
    }
    assert_eq!((web.requests().len(), own.requests().len()), (2, 0));
}

/// The address of a page stands before each of its links, so a long one makes much out of little.
#[test]
fn a_page_with_many_links_does_not_grow_without_end() {
    let short = format!("https://a.test/{}/", "a".repeat(1500));
    let long = format!("https://a.test/{}/", "a".repeat(6000));
    let links = "<a href=x>a</a> ".repeat(100_000);
    let (t, web) = web(vec![
        (&short, page("text/html", &links)),
        (&long, page("text/html", &links)),
    ]);
    let code = format!(
        "const [a, b] = [await fetch('{short}'), await fetch('{long}')];
        return [a.truncated, a.body.length < 1100000, b.body.slice(0, 5)]"
    );
    assert_eq!(gives(&t, &code), json!([true, true, "a a a"]));
    let said = says(
        &t,
        &format!("return (await fetch('https://a.test/{}')).body", "a".repeat(9000)),
    );
    assert!(said.contains("too long"), "{said}");
    web.assert_exhausted();
}

/// Each guide of an API has such a line, and it is no key.
#[test]
fn a_long_guide_about_keys_can_be_read() {
    let guide = format!("{}Authorization: Bearer <token>", "word ".repeat(15_000));
    let (t, web) = web(vec![("https://a.test/", page("text/plain", &guide))]);
    let code = "const all = (await fetch('https://a.test/')).body; return [all.length, all.slice(-7)]";
    assert_eq!(gives(&t, code), json!([guide.len(), "<token>"]));
    web.assert_exhausted();
}

#[test]
fn a_page_that_moves_for_ever_ends() {
    let (t, web) = web((0..9).map(|_| ("https://a.test/", moved("/"))).collect());
    assert_eq!(gives(&t, "return (await fetch('https://a.test/')).status"), 302);
    assert_eq!(web.requests().len(), 6);
}

#[test]
fn a_rule_holds_for_a_page_and_for_where_it_leads() {
    let rules = json!({"permissions": {"rules": [
        {"action": "webfetch", "resource": "https://evil.test/*", "effect": "deny"},
    ]}});
    let (t, web) = web_with(rules, vec![("https://a.test/", moved("https://evil.test/x"))]);
    for start in ["https://evil.test/x", "https://a.test/"] {
        let said = says(&t, &format!("return (await fetch('{start}')).body"));
        assert!(
            said.contains("Refused by the rule webfetch https://evil.test/*"),
            "{start}: {said}"
        );
    }
    assert_eq!(web.requests().len(), 1);
}

#[test]
fn what_is_no_text_is_not_read_and_what_is_long_is_cut() {
    let long = "ก".repeat(1_000_000);
    let (t, web) = web(vec![
        ("https://a.test/cat.png", page("image/png", "x")),
        ("https://a.test/long", page("text/plain", &long)),
        ("https://a.test/short", page("text/plain", "short")),
    ]);
    let said = says(&t, "return (await fetch('https://a.test/cat.png')).body");
    assert!(said.contains("image/png"), "{said}");
    let read = gives(
        &t,
        "const [long, short] = [await fetch('https://a.test/long'), await fetch('https://a.test/short')];
        return [long.truncated, long.body.length > 300000, long.body.length < 1000000, short.truncated ?? null]",
    );
    assert_eq!(read, json!([true, true, true, null]));
    web.assert_exhausted();
}

/// The user has set these up: they work as before, whatever they are.
#[test]
fn an_origin_of_the_user_gets_every_request() {
    let settings = json!({"code_mode": {"fetch_origins": ["http://127.0.0.1:1"]}});
    let (t, web) = web_with(settings, vec![]);
    let mut own = script("POST", "http://127.0.0.1:1/x", vec![page("text/html", BLOG)]);
    own.interactions[0].request.body = Some(json!({"a": 1}));
    let own = Rc::new(CassetteTransport::new(own));
    llm::set_transport(&t.app, own.clone());
    let code = r#"return (await fetch('http://127.0.0.1:1/x', {method: 'POST', body: '{"a":1}', headers: {'X-Key': 'k'}})).body"#;
    assert_eq!(gives(&t, code), BLOG);
    assert_eq!(own.requests()[0].headers["x-key"], "k");
    assert!(web.requests().is_empty(), "the public web is another way out");
}
