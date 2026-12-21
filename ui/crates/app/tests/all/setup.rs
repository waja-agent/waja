//! The first use, the settings, and the page of everything that waits for an answer. The shell is the
//! real one; a test speaks for `waja` and for the program around the window.

use std::collections::BTreeSet;

use rune::{Key, Mods};
use waja_app::address::{checked, is_open};
use waja_app::card::{Card, card};
use waja_app::chat::From;
use waja_app::island::Island;
use waja_app::port::{Call, Incoming, Secret};
use waja_app::shell::{Action, Effect, Event, Page, Shell, Step};
use waja_app::words;
use waja_protocol::{KeyState, ProviderItem, Query, decode_from, encode_query};

use crate::drive::{DONE, Drive, FOLDER, NO_MODEL, OK, SETUP, TURN, WAJA, brief, call, item, session};
use crate::window::{WIDE, Window};

const NOTHING: &str = r#"{"setup":{"provider":"","model":"","url":"","key":"not_needed","ready":false}}"#;
/// LiteLLM is chosen, and has no key yet.
const LITELLM: &str =
    r#"{"setup":{"provider":"litellm","model":"","url":"http://localhost:4000/v1","key":"missing","ready":false}}"#;
const OLLAMA: &str =
    r#"{"setup":{"provider":"ollama","model":"","url":"http://localhost:11434/v1","key":"not_needed","ready":false}}"#;
const CUSTOM: &str = r#"{"setup":{"provider":"custom","model":"","url":"","key":"missing","ready":false}}"#;
const MODELS: &str = r#"{"models":["gpt-5","gpt-5-mini"]}"#;
/// What a user types. It must be seen nowhere.
const SECRET: &str = "sk-Zq81-tiger-lily";

fn providers() -> String {
    let item = |name: &str, title: &str, url: &str, key, ask_url| ProviderItem {
        name: name.into(),
        title: title.into(),
        description: format!("About {title}"),
        url: url.into(),
        key,
        ask_url,
    };
    let missing = KeyState::Missing;
    encode_query(&Query::Providers(vec![
        item(
            "anthropic",
            "Anthropic API",
            "https://api.anthropic.com/v1",
            missing,
            false,
        ),
        item("litellm", "LiteLLM", "http://localhost:4000/v1", missing, true),
        item(
            "ollama",
            "Ollama",
            "http://localhost:11434/v1",
            KeyState::NotNeeded,
            true,
        ),
        item("custom", "Custom provider", "", missing, true),
    ]))
}

/// Something that is done in the window, and a word for it or for where it begins.
type Does = (&'static str, fn(&mut Window));

/// How `waja` answers while the app is set up.
impl Window {
    /// Answers what was asked: with this setup, and with these providers.
    fn tells(&mut self, setup: &str) -> Vec<Effect> {
        self.told(setup, &providers())
    }

    fn told(&mut self, setup: &str, providers: &str) -> Vec<Effect> {
        let effects = self.did();
        for (what, answer) in [("providers", providers), ("setup", setup)] {
            let asked = effects.iter().any(|effect| is_query(effect, what));
            if asked {
                self.answer(call(&effects, &format!("query {what}")), Ok(answer));
            }
        }
        self.settle();
        effects
    }

    /// The app is there for the first time, and `waja` is set up like this.
    fn set_up(size: (f32, f32), setup: &str) -> Window {
        let mut w = Window::with(size, setup, vec![]);
        w.act(Action::Page(Page::Setup));
        w.tells(setup);
        w
    }

    fn first_use(size: (f32, f32), setup: &str) -> Window {
        let mut w = Window::first(size, setup);
        w.act(Action::Page(Page::Setup));
        w.tells(setup);
        w
    }

    /// The one command that was called and is none of the questions.
    fn changed(&mut self) -> (u64, String) {
        let effects = self.did();
        let mut calls = effects.iter().filter(|effect| {
            !matches!(
                effect,
                Effect::Call {
                    what: Call::Query { .. },
                    ..
                } | Effect::KeepPlaces(_)
            )
        });
        let Some(Effect::Call { call, .. }) = calls.next() else {
            panic!("a command: {:?}", brief(&effects))
        };
        (*call, brief(&effects)[0].clone())
    }

    fn type_into(&mut self, key: &str, text: &str) {
        self.rt.click(key);
        self.frame();
        self.key(Key::Text(text.into()));
        self.frame();
    }

    fn pastes(&mut self, key: &str, text: &str) {
        self.rt.click(key);
        self.frame();
        self.rt.paste(text);
        self.frame();
        self.frame();
    }

    fn is_off(&self, name: &str) -> bool {
        self.rt
            .find_by_role("button", name)
            .unwrap_or_else(|e| panic!("{e}"))
            .disabled
    }

    /// Everything that can be read of the app from outside: what is drawn, also as a page of the web, what a
    /// screen reader gets, what is announced, and what `Debug` tells of its state.
    fn seen(&mut self) -> String {
        self.seen_at(words::KEY_SEEN)
    }

    /// The same, on a page that says `here`.
    fn seen_at(&mut self, here: &str) -> String {
        let drawn = self.rt.elements();
        let heard = self.rt.accessibility_json().to_string();
        let told = self.announced();
        let page = self.rt.snapshot_static_html(rune::StaticHtmlOptions::default());
        let page = page.map(|page| page.body).unwrap_or_else(|e| panic!("{e}"));
        assert!(page.contains(here), "it is the page that was meant");
        let state = &self.rt.state;
        format!("{drawn:?} {heard} {told:?} {page} {:?} {state:?}", state.shell)
    }

    /// Whether nothing stands in the field for the key.
    fn key_is_empty(&self) -> bool {
        self.is_off(words::SAVE_KEY)
    }
}

fn is_query(effect: &Effect, wanted: &str) -> bool {
    matches!(effect, Effect::Call { what: Call::Query { what }, .. } if what == wanted)
}

// ---- the steps ----

#[test]
fn the_missing_step_opens() {
    for (setup, step, word) in [
        (NOTHING, Step::Provider, words::PROVIDER_MEANS),
        (CUSTOM, Step::Provider, words::PROVIDER_MEANS),
        (LITELLM, Step::Key, words::KEY_MEANS),
        (NO_MODEL, Step::Model, words::MODEL_MEANS),
        (OLLAMA, Step::Model, words::MODEL_MEANS),
        (SETUP, Step::Folder, words::FOLDER_MEANS),
    ] {
        let mut w = Window::first(WIDE, setup);
        assert_eq!(w.rt.state.shell.missing(), Some(step), "{setup}");
        assert_eq!(w.rt.state.shell.page(), Page::Setup, "it opens by itself: {setup}");
        w.act(Action::Page(Page::Setup));
        w.tells(setup);
        let all = [
            words::PROVIDER_MEANS,
            words::KEY_MEANS,
            words::MODEL_MEANS,
            words::FOLDER_MEANS,
        ];
        for other in all {
            assert_eq!(w.says_it(other), other == word, "{setup}: {other}");
        }
    }
    let w = Window::new(WIDE, vec![]);
    assert_eq!(
        (w.rt.state.shell.missing(), w.rt.state.shell.page()),
        (None, Page::Chat)
    );
    assert!(w.rt.find("message").is_some());
}

/// With a folder that nobody has confirmed a chat could not even start, also when `waja` is ready.
#[test]
fn nothing_is_sent_before_the_folder_is_confirmed() {
    for setup in [Some(SETUP), None] {
        let mut d = Drive::first();
        if let Some(setup) = setup {
            let effects = d.on(Event::Started);
            d.answer(call(&effects, "query setup"), Ok(setup));
            assert_eq!(d.shell.page(), Page::Setup);
        }
        let effects = d.send(From::Island, "hello");
        assert_eq!(brief(&effects), ["query setup"]);
        d.answer(call(&effects, "query setup"), Ok(SETUP));
        assert_eq!((d.shell.page(), d.shell.island_draft()), (Page::Setup, "hello"));
        assert_eq!(d.shell.missing(), Some(Step::Folder));
        assert!(d.shell.chats().is_empty());
        let effects = d.moves(FOLDER);
        assert!(brief(&effects).contains(&"keep".to_string()), "{effects:?}");
        d.answer(call(&effects, "query setup"), Ok(SETUP));
        assert_eq!(
            brief(&d.act(Action::Send { from: From::Island })),
            [format!("open new in {FOLDER}"), "message hello".into()]
        );
    }
}

/// The whole first use, as a user goes through it.
#[test]
fn the_first_use_leads_from_step_to_step_to_the_chat() {
    let mut w = Window::first_use(WIDE, NOTHING);
    assert!(w.says_it(words::FIRST_USE));
    for later in [words::NO_KEY, words::NO_MODEL, words::NO_FOLDER] {
        assert!(w.says_it(later), "it says what is still to come: {later}");
    }
    // LiteLLM comes first, whatever `waja` says
    let top = |w: &Window, name: &str| w.rt.find_by_role("option", name).unwrap().rect[1];
    assert!(top(&w, "LiteLLM") < top(&w, "Anthropic API"));
    assert!(
        !w.has_button(&words::use_provider("LiteLLM")),
        "nothing is chosen for the user"
    );
    w.press("option", "LiteLLM");
    w.type_into("address", "/extra");
    w.button(&words::use_provider("LiteLLM"));
    let (called, what) = w.changed();
    assert_eq!(what, "provider litellm http://localhost:4000/v1/extra");
    assert!(w.is_off(&words::use_provider("LiteLLM")), "once is enough");
    w.answer(called, Ok("Provider changed to litellm"));
    assert!(
        w.is_off(&words::use_provider("LiteLLM")),
        "until waja says how it stands now"
    );
    w.tells(LITELLM);

    assert!(
        w.says_it("LiteLLM") && w.says_it("http://localhost:4000/v1"),
        "what is done stays to be seen"
    );
    assert!(w.says_it(words::KEY_SEEN), "the sentence stands beside the field");
    assert!(w.focused().contains("key"), "it can be pasted at once: {}", w.focused());
    w.rt.paste(SECRET);
    w.frame();
    w.button(words::SAVE_KEY);
    let (called, what) = w.changed();
    assert_eq!(what, "key litellm");
    w.answer(called, Ok(OK));
    let effects = w.tells(NO_MODEL);
    assert_eq!(brief(&effects), ["query setup", "query providers"]);

    // the list is the proof that the address and the key work
    assert!(w.says_it(&words::asks_models("LiteLLM")));
    w.models(Ok(MODELS));
    assert!(w.says_it(&words::models_told(2)));
    w.press("option", "gpt-5-mini");
    let (called, what) = w.changed();
    assert_eq!(what, "model gpt-5-mini");
    w.answer(called, Ok("Model changed to gpt-5-mini"));
    w.tells(SETUP);

    assert!(w.says_it("~/Waja"));
    w.button(words::USE_FOLDER);
    let effects = w.did();
    assert_eq!(brief(&effects), [format!("make {FOLDER}")]);
    let path = FOLDER.to_string();
    w.on(Event::FolderMade { path, result: Ok(()) });
    w.tells(SETUP);
    w.did();
    assert_eq!(w.rt.state.shell.page(), Page::Chat, "nothing is missing any more");
    assert!(w.focused().contains("message"), "they can begin: {}", w.focused());
    w.key(Key::Text("hello".into()));
    w.key(Key::Enter);
    let did = brief(&w.did());
    assert!(
        did.ends_with(&[format!("open new in {FOLDER}"), "message hello".into()]),
        "{did:?}"
    );
}

#[test]
fn a_key_that_is_there_or_not_needed_is_not_asked_for() {
    // not needed: the step is left out
    let w = Window::first_use(WIDE, OLLAMA);
    assert!(!w.has_button(words::CHANGE_KEY) && !w.says_it(words::KEY_IS_SET) && !w.says_it(words::NO_KEY));
    // there: it is said, and another one can be given
    let mut w = Window::first_use(WIDE, NO_MODEL);
    assert!(w.says_it(words::KEY_IS_SET) && !w.says_it(words::KEY_MEANS));
    w.button(words::CHANGE_KEY);
    assert!(
        w.says_it(words::KEY_SEEN) && !w.says_it(words::MODEL_MEANS),
        "one step at a time"
    );
    w.button(words::CANCEL);
    assert!(w.says_it(words::MODEL_MEANS) && !w.says_it(words::KEY_SEEN));
}

#[test]
fn a_setup_that_cannot_be_read_is_told_and_asked_for_again() {
    let mut w = Window::first(WIDE, NOTHING);
    w.act(Action::Page(Page::Setup));
    let effects = w.did();
    w.answer(call(&effects, "query providers"), Err("The config is broken"));
    w.settle();
    assert!(w.says_it("The config is broken"));
    w.button(words::AGAIN);
    w.tells(NOTHING);
    assert!(!w.says_it("The config is broken") && w.has("option", "LiteLLM"));
    // nothing is known at all
    let mut d = Drive::first();
    let effects = d.on(Event::Started);
    d.answer(call(&effects, "query setup"), Err("no such program"));
    assert_eq!(d.shell.unknown(), Some("no such program"));
    assert_eq!(d.shell.missing(), None, "nobody knows");
}

/// Who came for one setting stays; who was led here goes on to the chat.
#[test]
fn a_change_in_the_settings_stays_on_the_page() {
    let mut w = Window::set_up(WIDE, SETUP);
    w.did();
    w.button(words::CHANGE_PROVIDER);
    w.press("option", "Ollama");
    w.button(&words::use_provider("Ollama"));
    let (called, _) = w.changed();
    w.answer(called, Ok("Provider changed to ollama"));
    w.tells(OLLAMA);
    assert!(w.says_it(words::MODEL_MEANS), "the model belonged to the other one");
    w.models(Ok(MODELS));
    w.press("option", "gpt-5");
    let (called, _) = w.changed();
    w.answer(called, Ok("Model changed to gpt-5"));
    w.tells(
        &OLLAMA
            .replace(r#""model":"""#, r#""model":"gpt-5""#)
            .replace("false", "true"),
    );
    assert_eq!(
        (w.rt.state.shell.missing(), w.rt.state.shell.page()),
        (None, Page::Setup)
    );
}

/// Also when the page was open before `waja` had told anything.
#[test]
fn who_is_led_goes_on_to_the_chat() {
    let mut d = Drive::first();
    let effects = d.act(Action::Page(Page::Setup));
    d.answer(call(&effects, "query setup"), Ok(SETUP));
    assert!(d.shell.leads());
    let effects = d.moves(FOLDER);
    assert_eq!(d.shell.page(), Page::Setup, "waja may be set otherwise in that folder");
    d.answer(call(&effects, "query setup"), Ok(SETUP));
    assert_eq!(d.shell.page(), Page::Chat);
}

/// A chat that could not be shown at once does not take the page away from who has gone to the settings.
#[test]
fn a_chat_that_comes_late_does_not_cover_the_setup() {
    let mut d = Drive::new();
    d.started(vec![item("b2", "Two", "/work", true)]);
    d.send(From::Window, "hello"); // its program has not said its id yet
    d.act(Action::Pick { chat: "b2".into() });
    d.act(Action::Page(Page::Setup));
    d.wait(5.0);
    assert_eq!(d.shell.page(), Page::Setup);
}

// ---- the address ----

#[test]
fn only_an_address_of_the_web_without_secrets_is_taken() {
    for (typed, wanted) in [
        ("http://localhost:4000", Ok("http://localhost:4000")),
        ("  https://llm.example.com/v1 ", Ok("https://llm.example.com/v1")),
        ("HTTPS://Example.com", Ok("https://Example.com")),
        ("http://[::1]:4000/v1", Ok("http://[::1]:4000/v1")),
        ("https://example.com/a@b", Ok("https://example.com/a@b")),
        ("", Err(words::ADDRESS_EMPTY)),
        ("  ", Err(words::ADDRESS_EMPTY)),
        ("localhost:4000", Err(words::ADDRESS_SCHEME)),
        ("ftp://example.com", Err(words::ADDRESS_SCHEME)),
        ("file:///etc/passwd", Err(words::ADDRESS_SCHEME)),
        ("javascript:alert(1)", Err(words::ADDRESS_SCHEME)),
        ("http://", Err(words::ADDRESS_SCHEME)),
        ("http:///me:pass@example.com", Err(words::ADDRESS_SCHEME)),
        ("http://:4000", Err(words::ADDRESS_SCHEME)),
        ("--help", Err(words::ADDRESS_SCHEME)),
        ("http://me:pass@example.com/v1", Err(words::ADDRESS_USER)),
        ("http://token@example.com", Err(words::ADDRESS_USER)),
        ("https://example.com/v1?key=abc", Err(words::ADDRESS_ODD)),
        ("https://example.com/#abc", Err(words::ADDRESS_ODD)),
        ("https://example.com/a b", Err(words::ADDRESS_ODD)),
        ("https://example.com/\u{202e}moc", Err(words::ADDRESS_ODD)),
        (r"https://example.com\@evil.com", Err(words::ADDRESS_ODD)),
        ("https://example.com/[hidden]/v1", Err(words::ADDRESS_HIDDEN)),
    ] {
        assert_eq!(checked(typed), wanted.map(str::to_string), "{typed}");
    }
}

#[test]
fn a_key_that_travels_unprotected_is_told() {
    for near in [
        "http://localhost:4000/v1",
        "http://api.localhost",
        "http://127.0.0.1:4000",
        "http://127.8.8.8",
        "http://0.0.0.0:8000",
        "http://[::1]:4000",
        "http://10.1.2.3/v1",
        "http://172.16.0.1",
        "http://172.31.255.1",
        "http://192.168.1.20:4000",
        "http://169.254.3.4",
        "http://[fd12:3456::1]",
        "http://[fe80::1]:80",
        "http://nas:4000",
        "http://Studio.local:11434/v1",
        "https://llm.example.com",
        "https://8.8.8.8",
        "not an address",
    ] {
        assert!(!is_open(near), "{near}");
    }
    for far in [
        "http://llm.example.com/v1",
        "http://8.8.8.8:4000",
        "http://172.32.0.1",
        "http://192.169.1.1",
        "http://127.0.0.1.example.com",
        "http://10.0.0.1.nip.io",
        "http://localhost.example.com",
        "http://evil.com/localhost",
        "http://134744072",
        "http://0x8080808",
        "http://010.0.0.1",
        "http://[2001:db8::1]:4000",
        "http://[fc::1]",
        "http://[::2]",
    ] {
        assert!(is_open(far), "{far}");
    }
    let mut w = Window::first_use(WIDE, NOTHING);
    w.press("option", "LiteLLM");
    assert!(!w.says_it(words::ADDRESS_OPEN));
    w.key_with(Key::Text(String::new()), Mods::default());
    w.rt.click("address");
    w.key_with(Key::Text("a".into()), command());
    w.key(Key::Text("http://llm.example.com".into()));
    assert!(w.says_it(words::ADDRESS_OPEN), "while it is typed: {:?}", w.texts());
    // and once more where the key is asked for
    let w = Window::first_use(WIDE, &LITELLM.replace("localhost:4000", "llm.example.com"));
    assert!(w.says_it(words::ADDRESS_OPEN));
}

fn command() -> Mods {
    Mods {
        cmd: true,
        ..Mods::default()
    }
}

/// What `waja` shows of an address may be less than there is. So it goes back only when it was changed.
#[test]
fn an_address_that_was_not_changed_is_left_as_it_is() {
    let mut w = Window::first_use(WIDE, NOTHING);
    w.press("option", "LiteLLM");
    w.button(&words::use_provider("LiteLLM"));
    assert_eq!(w.changed().1, "provider litellm ");
    // one without an address needs one
    let mut w = Window::first_use(WIDE, NOTHING);
    w.press("option", "Custom provider");
    w.button(&words::use_provider("Custom provider"));
    assert!(w.did().is_empty() && w.says_it(words::ADDRESS_EMPTY));
    w.type_into("address", "http://me:pass@127.0.0.1:4000");
    assert!(!w.says_it(words::ADDRESS_EMPTY), "that was about the last one");
    w.button(&words::use_provider("Custom provider"));
    assert!(w.did().is_empty() && w.says_it(words::ADDRESS_USER));
    assert_eq!(w.announced(), [words::ADDRESS_USER], "also to who does not see it");
    // and one that brings its own is not asked for one
    let mut w = Window::first_use(WIDE, NOTHING);
    w.press("option", "Anthropic API");
    assert!(w.rt.find("address").is_none());
    w.button(&words::use_provider("Anthropic API"));
    assert_eq!(w.changed().1, "provider anthropic ");
}

#[test]
fn another_provider_brings_its_own_address() {
    let mut w = Window::first_use(WIDE, NOTHING);
    w.press("option", "LiteLLM");
    w.type_into("address", "/x");
    w.press("option", "Ollama");
    w.button(&words::use_provider("Ollama"));
    assert_eq!(
        w.changed().1,
        "provider ollama ",
        "what was typed was for the other one"
    );
    // a refusal of waja is told where it was asked for
    let mut w = Window::first_use(WIDE, NOTHING);
    w.press("option", "LiteLLM");
    w.button(&words::use_provider("LiteLLM"));
    let (called, _) = w.changed();
    w.answer(called, Err("Invalid JSON in config.json"));
    w.settle();
    assert!(w.says_it("Invalid JSON in config.json"));
    assert!(!w.is_off(&words::use_provider("LiteLLM")), "it can be tried again");
}

// ---- a key and its place ----

const PLACE: &str =
    r#"{"setup":{"provider":"litellm","model":"gpt-5","url":"http://localhost:4000/v1","key":"set","ready":true}}"#;

fn with_key() -> String {
    providers().replacen(
        r#""url":"http://localhost:4000/v1","key":"missing""#,
        r#""url":"http://localhost:4000/v1","key":"set""#,
        1,
    )
}

/// The settings with a key for LiteLLM at `localhost:4000`, where another address is typed and used.
fn moving(url: &str) -> Window {
    let mut w = Window::with(WIDE, PLACE, vec![]);
    w.act(Action::Page(Page::Setup));
    w.told(PLACE, &with_key());
    w.models(Ok(MODELS));
    w.button(words::CHANGE_PROVIDER);
    w.rt.click("address");
    w.key_with(Key::Text("a".into()), command());
    w.key(Key::Text(url.into()));
    w.button(&words::use_provider("LiteLLM"));
    w
}

const NEW: &str = "https://llm.other.example/v1";

fn at_new(key: &str) -> String {
    PLACE
        .replace("http://localhost:4000/v1", NEW)
        .replace(r#""key":"set""#, &format!(r#""key":"{key}""#))
}

#[test]
fn a_key_goes_to_no_new_place_without_a_yes() {
    let mut w = moving(NEW);
    assert!(w.did().is_empty(), "it is asked before anything is changed");
    let asks = words::key_moves("LiteLLM", "http://localhost:4000", "https://llm.other.example");
    assert!(w.says_it(&asks), "both are named: {:?}", w.texts());
    assert!(w.announced().contains(&asks), "also to who does not see it");
    w.key(Key::Enter);
    w.key(Key::Text(" ".into()));
    w.key(Key::Enter);
    assert!(w.did().is_empty(), "no key answers by accident");
    w.key_with(Key::Text("a".into()), command());
    w.key(Key::Text(NEW.into()));
    w.key(Key::Enter);
    w.button(words::CANCEL);
    assert!(w.did().is_empty() && !w.says_it(&asks));

    // the old one may go there, and not by the second press of a double click
    let mut w = moving(NEW);
    w.button(words::CANCEL);
    w.click("button", &words::use_provider("LiteLLM"));
    w.click("button", words::OLD_KEY);
    assert!(w.did().is_empty(), "it has only just come");
    w.settle();
    w.button(words::OLD_KEY);
    let (called, what) = w.changed();
    assert_eq!(what, format!("provider litellm {NEW}"));
    w.answer(called, Ok("Provider changed"));
    w.told(&at_new("set"), &with_key().replace("http://localhost:4000/v1", NEW));
    assert_eq!(brief(&w.did()), ["query models"]);

    // another place is another computer, another port or another way to it, and not another path
    for (url, asks) in [
        ("http://localhost:4001/v1", true),
        ("https://localhost:4000/v1", true),
        ("http://127.0.0.1:4000/v1", true),
        ("http://LOCALHOST:4000", false),
        ("http://localhost:4000/other", false),
    ] {
        let mut w = moving(url);
        assert_eq!(w.did().is_empty(), asks, "{url}");
    }
    // a provider without a key is not asked about
    let mut w = Window::first_use(WIDE, LITELLM);
    w.did();
    w.button(words::CHANGE_PROVIDER);
    w.type_into("address", "0");
    w.button(&words::use_provider("LiteLLM"));
    assert!(w.changed().1.starts_with("provider litellm"));
}

/// A new key for the new address was given. Gives the command for the address, which is called first.
fn begins() -> (Window, u64) {
    let mut w = moving(NEW);
    w.button(words::NEW_KEY);
    w.type_into("key", SECRET);
    w.key(Key::Enter);
    assert!(!w.seen_at(words::PROVIDER_MEANS).contains("tiger"));
    let (called, what) = w.changed();
    assert_eq!(what, format!("provider litellm {NEW}"));
    (w, called)
}

#[test]
fn a_new_key_goes_behind_the_new_address_and_before_the_models() {
    let (mut w, called) = begins();
    // nothing is sent to a model meanwhile
    w.act(Action::TypeIsland { text: "hello".into() });
    w.act(Action::Send { from: From::Island });
    assert!(brief(&w.did()).iter().all(|did| !did.starts_with("open")));
    w.answer(called, Ok("Provider changed"));
    let effects = w.did();
    let [
        Effect::Call {
            call: called,
            what: Call::Key { provider, key },
            ..
        },
    ] = &effects[..]
    else {
        panic!("the key and nothing else: {:?}", brief(&effects))
    };
    assert_eq!((provider.as_str(), key.reveal()), ("litellm", SECRET));
    w.answer(*called, Ok(OK));
    w.told(&at_new("set"), &with_key().replace("http://localhost:4000/v1", NEW));
    let did = brief(&w.did());
    assert!(did.contains(&"query models".to_string()), "{did:?}");
}

/// The address does not work: the key goes nowhere.
#[test]
fn a_new_key_goes_nowhere_without_its_address() {
    let (mut w, called) = begins();
    w.answer(called, Err("The disk is full"));
    assert!(
        brief(&w.did())
            .iter()
            .all(|did| did.starts_with("query") && did != "query models")
    );
}

/// The old one does not stay with the new address.
#[test]
fn a_new_key_that_does_not_work_takes_the_address_back() {
    let (mut w, called) = begins();
    w.answer(called, Ok("Provider changed"));
    let (called, _) = w.changed();
    w.answer(called, Err("The disk is full"));
    let (called, what) = w.changed();
    assert_eq!(what, "provider litellm http://localhost:4000/v1");
    w.answer(called, Ok("Provider changed"));
    w.told(PLACE, &with_key());
    assert!(w.says_it("The disk is full"), "it is told: {:?}", w.texts());
}

/// Nobody knows which key is there when that took too long, so it goes to neither place.
#[test]
fn a_key_that_may_have_been_kept_does_not_go_to_the_old_place() {
    let (mut w, called) = begins();
    w.answer(called, Ok("Provider changed"));
    let (called, _) = w.changed();
    w.answer(called, Err(words::WAJA_TOO_SLOW));
    assert!(brief(&w.did()).iter().all(|did| did.starts_with("query")));
}

/// And when the old address does not come back either.
#[test]
fn nothing_goes_out_as_long_as_the_key_is_in_doubt() {
    let (mut w, called) = begins();
    w.answer(called, Ok("Provider changed"));
    let (called, _) = w.changed();
    w.answer(called, Err("The disk is full"));
    let (called, _) = w.changed();
    w.answer(called, Err("The disk is full"));
    w.told(&at_new("set"), &with_key().replace("http://localhost:4000/v1", NEW));
    w.act(Action::NewChat {
        from: From::Window,
        cwd: None,
    });
    w.types("hello");
    w.key(Key::Enter);
    w.told(&at_new("set"), &with_key().replace("http://localhost:4000/v1", NEW));
    let did = brief(&w.did());
    assert!(
        did.iter().all(|did| did != "query models" && !did.starts_with("open")),
        "{did:?}"
    );
    assert_eq!(w.rt.state.shell.missing(), Some(Step::Key));
    w.button(words::OLD_KEY);
    w.tells(&at_new("set"));
    assert_eq!(w.rt.state.shell.page(), Page::Chat, "now they have said yes");
    w.act(Action::Send { from: From::Window });
    assert!(brief(&w.did()).contains(&"message hello".to_string()));
}

/// The app ends between the new address and the answer about the key. The next start still asks.
#[test]
fn the_question_about_a_key_survives_a_start() {
    let kept = |effects: &[Effect]| {
        let places = effects.iter().find_map(|effect| match effect {
            Effect::KeepPlaces(places) => Some(places.clone()),
            _ => None,
        });
        places.expect("it is kept")
    };
    let starts = |d: &mut Drive, setup: &str, providers: &str| {
        let effects = d.on(Event::Started);
        d.answer(call(&effects, "query setup"), Ok(setup));
        let effects = d.act(Action::Page(Page::Setup));
        d.answer(call(&effects, "query providers"), Ok(providers));
        d.answer(call(&effects, "query setup"), Ok(setup));
    };
    let mut d = Drive::new();
    starts(&mut d, PLACE, &with_key());
    let places = kept(&d.act(Action::MoveProvider {
        name: "litellm".into(),
        url: NEW.into(),
        key: Some(Secret::new(SECRET.into())),
    }));
    assert_eq!(
        places,
        [("litellm".to_string(), "http://localhost:4000".to_string())].into()
    );

    let mut d = Drive::new();
    d.shell = Shell::new(d.shell.settings().clone(), WAJA.into()).with_places(places);
    starts(
        &mut d,
        &at_new("set"),
        &with_key().replace("http://localhost:4000/v1", NEW),
    );
    assert_eq!(d.shell.missing(), Some(Step::Key));
    let asks = ("http://localhost:4000", "https://llm.other.example".to_string());
    assert_eq!(d.shell.key_waits(), Some(asks));
    let did = brief(&d.send(From::Window, "hello"));
    assert!(did.iter().all(|did| !did.starts_with("open")), "{did:?}");
    assert!(kept(&d.act(Action::KeepKey)).is_empty(), "they have said yes");
    assert_eq!(d.shell.missing(), None);
}

/// The key was set elsewhere after the app had looked.
#[test]
fn a_key_that_nobody_knew_of_stays_too() {
    let mut w = Window::first_use(WIDE, NOTHING);
    w.press("option", "LiteLLM");
    w.rt.click("address");
    w.key_with(Key::Text("a".into()), command());
    w.key(Key::Text(NEW.into()));
    w.button(&words::use_provider("LiteLLM"));
    let (called, _) = w.changed();
    w.answer(called, Ok("Provider changed"));
    w.tells(&at_new("set"));
    assert!(w.did().is_empty(), "no models are asked for");
    let asks = words::key_moves("LiteLLM", "http://localhost:4000", "https://llm.other.example");
    assert!(w.says_it(&asks) && w.has_button(words::OLD_KEY), "{:?}", w.texts());
}

#[test]
fn a_key_belongs_to_the_provider_it_was_typed_for() {
    const ANTHROPIC: &str = r#"{"setup":{"provider":"anthropic","model":"","url":"https://api.anthropic.com/v1","key":"missing","ready":false}}"#;
    let elsewhere = LITELLM.replace("localhost:4000", "localhost:4001");
    // a terminal changes the provider or its address while the key is typed
    for other in [ANTHROPIC, &elsewhere] {
        let mut w = Window::first_use(WIDE, LITELLM);
        w.did();
        w.type_into("key", SECRET);
        w.act(Action::Page(Page::Setup));
        w.tells(LITELLM);
        assert!(!w.key_is_empty(), "it is the same one");
        w.act(Action::Page(Page::Setup));
        w.tells(other);
        assert!(w.key_is_empty(), "{other}");
    }
    // nobody types a key before it is known for whom
    let mut w = Window::first_use(WIDE, LITELLM);
    w.did();
    w.button(words::CHANGE_PROVIDER);
    w.press("option", "Anthropic API");
    w.button(&words::use_provider("Anthropic API"));
    let (called, _) = w.changed();
    w.answer(called, Ok("Provider changed"));
    let effects = w.did();
    w.answer(call(&effects, "query setup"), Err("waja is too slow"));
    w.settle();
    assert!(w.rt.find("key").is_none() && w.says_it("waja is too slow"));
    w.button(words::AGAIN);
    w.tells(ANTHROPIC);
    assert!(w.says_it(&words::key_of("Anthropic API")));
    // what failed may have been done all the same
    let mut w = Window::first_use(WIDE, LITELLM);
    w.did();
    w.button(words::CHANGE_PROVIDER);
    w.press("option", "Anthropic API");
    w.button(&words::use_provider("Anthropic API"));
    let (called, _) = w.changed();
    w.answer(called, Err("waja is too slow"));
    assert!(brief(&w.did()).contains(&"query setup".to_string()), "it is looked at");
}

// ---- the key ----

#[test]
fn the_key_leaves_the_field_once_it_is_sent() {
    for works in [true, false] {
        let mut w = Window::first_use(WIDE, LITELLM);
        assert!(w.key_is_empty());
        w.type_into("key", SECRET);
        assert!(!w.key_is_empty(), "it has come into the field");
        assert!(!w.seen().contains("tiger"), "before it is sent");
        w.button(words::SAVE_KEY);
        assert!(w.key_is_empty(), "at once, not only when waja has it");
        let effects = w.did();
        let [
            Effect::Call {
                call,
                what: Call::Key { provider, key },
                ..
            },
        ] = &effects[..]
        else {
            panic!("one call: {:?}", brief(&effects))
        };
        assert_eq!((provider.as_str(), key.reveal()), ("litellm", SECRET));
        assert!(!w.seen().contains("tiger") && !format!("{effects:?}").contains("tiger"));
        w.answer(*call, if works { Ok(OK) } else { Err("The disk is full") });
        w.tells(LITELLM);
        assert!(
            w.key_is_empty() && !w.seen().contains("tiger"),
            "afterwards, works: {works}"
        );
        assert_eq!(w.says_it("The disk is full"), !works);
        // there is nothing to take back
        w.rt.click("key");
        w.key_with(Key::Text("z".into()), command());
        assert!(w.key_is_empty(), "no undo brings it back");
    }
}

#[test]
fn the_key_cannot_be_copied_out_of_the_field() {
    let mut w = Window::first_use(WIDE, LITELLM);
    w.type_into("key", SECRET);
    w.key_with(Key::Text("a".into()), command());
    for letter in ["c", "x"] {
        w.key_with(Key::Text(letter.into()), command());
        assert!(w.rt.take_copy_request().is_none(), "{letter}");
    }
    assert!(!w.key_is_empty(), "nor cut");
}

/// The field is empty when the user goes away from it, by whatever way.
#[test]
fn a_key_that_was_not_sent_does_not_stay() {
    let ways: [Does; 6] = [
        ("another page", |w| w.button(words::CHAT)),
        ("the island", |w| {
            w.act(Action::NewChat {
                from: From::Window,
                cwd: None,
            })
        }),
        ("another step", |w| w.button(words::CHANGE_PROVIDER)),
        ("the window closes", |w| w.rt.update(|s, _| s.closed())),
        ("what waits", |w| w.act(Action::Page(Page::Needs))),
        ("the shell alone", |w| {
            w.rt.update(|s, _| {
                s.shell.on(Event::User(Action::Page(Page::Needs)), 1000.0);
                let _ = s.catches_up();
            });
        }),
    ];
    for (way, go) in ways {
        let mut w = Window::first_use(WIDE, LITELLM);
        w.type_into("key", SECRET);
        go(&mut w);
        w.settle();
        w.act(Action::Page(Page::Setup));
        w.tells(LITELLM);
        if w.has_button(words::CANCEL) {
            w.button(words::CANCEL);
        }
        assert!(w.key_is_empty(), "{way}");
        w.rt.click("key");
        w.key_with(Key::Text("z".into()), command());
        assert!(w.key_is_empty(), "{way}, and back");
    }
}

#[test]
fn a_key_with_a_blank_or_a_line_feed_inside_is_refused() {
    for odd in [
        "sk-Zq81 tiger",
        "sk-Zq81\ttiger",
        "sk-Zq81\u{a0}tiger",
        "sk-Zq81\u{7}tiger",
    ] {
        let mut w = Window::first_use(WIDE, LITELLM);
        w.type_into("key", odd);
        w.button(words::SAVE_KEY);
        assert!(w.did().is_empty(), "{odd:?} is not sent");
        assert!(w.says_it(words::KEY_ODD) && w.key_is_empty());
        assert!(!w.seen().contains("tiger"), "and not repeated");
    }
    // a line feed goes before anybody could see it in a field of one line
    let mut w = Window::first_use(WIDE, LITELLM);
    for odd in ["sk-Zq81\ntiger", "sk-Zq81\r\ntiger\n", "sk-Zq81\u{2028}tiger"] {
        w.pastes("key", odd);
        assert!(w.says_it(words::KEY_ODD) && w.key_is_empty(), "{odd:?}");
        assert!(!w.seen().contains("tiger"));
    }
    // the line end behind a key comes along when it is copied
    for end in ["", "\n", "\r\n"] {
        let mut w = Window::first_use(WIDE, LITELLM);
        w.pastes("key", "bad one\nmore");
        w.pastes("key", &format!("{SECRET}{end}"));
        assert!(!w.says_it(words::KEY_ODD), "{end:?}: that was about the last one");
        w.button(words::SAVE_KEY);
        let effects = w.did();
        let Some(Effect::Call {
            what: Call::Key { key, .. },
            ..
        }) = effects.first()
        else {
            panic!("{end:?}: {:?}", brief(&effects))
        };
        assert_eq!(key.reveal(), SECRET);
    }
}

#[test]
fn blanks_around_a_key_are_cut_off_and_other_letters_are_named() {
    for typed in [
        format!(" {SECRET}  "),
        format!("\u{feff}{SECRET}\u{200b}"),
        format!("\n\t{SECRET}\u{a0}\n"),
    ] {
        let mut w = Window::first_use(WIDE, LITELLM);
        w.did();
        w.pastes("key", &typed);
        w.button(words::SAVE_KEY);
        let effects = w.did();
        let Some(Effect::Call {
            what: Call::Key { key, .. },
            ..
        }) = effects.first()
        else {
            panic!("{typed:?}: {:?}", w.texts())
        };
        assert_eq!(key.reveal(), SECRET);
    }
    // the keyboard was on Thai
    let mut w = Window::first_use(WIDE, LITELLM);
    w.did();
    w.type_into("key", "หา-ๆ๘๑");
    w.button(words::SAVE_KEY);
    assert!(w.did().is_empty() && w.says_it(words::KEY_LETTERS) && w.key_is_empty());
}

#[test]
fn a_key_that_is_dragged_is_looked_at_too() {
    let drops = |text: &str| {
        let mut w = Window::first_use(WIDE, LITELLM);
        w.did();
        let [x, y, wide, h] = w.rt.presented("key").expect("the field").0;
        w.rt.drop_text(text, Some((x + wide / 2.0, y + h / 2.0)));
        w.settle();
        w
    };
    let w = drops("sk-Zq81\ntiger");
    assert!(w.key_is_empty() && w.says_it(words::KEY_ODD));
    let mut w = drops(&format!("{SECRET}\n"));
    w.button(words::SAVE_KEY);
    let effects = w.did();
    let Some(Effect::Call {
        what: Call::Key { key, .. },
        ..
    }) = effects.first()
    else {
        panic!("{:?}", brief(&effects))
    };
    assert_eq!(key.reveal(), SECRET);
}

/// Enter in the field does what the button does.
#[test]
fn enter_sends_the_key_once() {
    let mut w = Window::first_use(WIDE, LITELLM);
    w.rt.click("key");
    w.key(Key::Enter);
    assert!(w.did().is_empty(), "nothing is no key");
    w.type_into("key", SECRET);
    w.key(Key::Enter);
    w.key(Key::Enter);
    let (called, what) = w.changed();
    assert_eq!(what, "key litellm");
    // another one waits in its field for the first
    w.type_into("key", "another");
    w.key(Key::Enter);
    assert!(w.did().is_empty());
    w.answer(called, Err("The disk is full"));
    w.tells(LITELLM);
    w.key(Key::Enter);
    assert_eq!(w.changed().1, "key litellm", "it was not lost");
}

// ---- the models ----

#[test]
fn a_failure_to_list_models_is_told_and_can_be_tried_again() {
    let mut w = Window::first_use(WIDE, NO_MODEL);
    let why = "litellm answered 401 Unauthorized at http://localhost:4000/v1/models";
    w.models(Err(why));
    assert!(w.says_it(why), "in the words of waja: {:?}", w.texts());
    assert!(w.announced().iter().any(|told| told.contains(why)));
    for way_back in [words::CHANGE_PROVIDER, words::CHANGE_KEY] {
        assert!(w.has_button(way_back), "{way_back}");
    }
    w.button(words::AGAIN);
    assert!(!w.says_it(why), "it is tried");
    w.tells(NO_MODEL);
    w.models(Ok(MODELS));
    assert!(w.has("option", "gpt-5") && !w.has_button(words::AGAIN));
    // another key is tried at once
    w.button(words::CHANGE_KEY);
    w.type_into("key", SECRET);
    w.button(words::SAVE_KEY);
    let (called, _) = w.changed();
    w.answer(called, Ok(OK));
    w.tells(NO_MODEL);
    assert_eq!(brief(&w.did()), ["query models"]);
    assert!(!w.has("option", "gpt-5"), "those were told for the other key");
}

#[test]
fn a_long_list_of_models_is_searched_by_typing() {
    let all: Vec<String> = (0..400).map(|n| format!("vendor-{}/model-{n}", n % 7)).collect();
    let mut w = Window::first_use(WIDE, NO_MODEL);
    w.models(Ok(&encode_query(&Query::Models(all, Default::default()))));
    let options = |w: &Window| w.all().iter().filter(|e| e.role == "option").count();
    assert!(options(&w) < 40, "only what is seen is drawn");
    w.rt.click("search");
    w.key(Key::Text("MODEL-399".into()));
    w.settle();
    assert_eq!(options(&w), 1);
    w.key_with(Key::Text("a".into()), command());
    w.key(Key::Text("-6/ 39".into())); // each word for itself
    w.settle();
    assert!(w.has("option", "vendor-6/model-139") && !w.has("option", "vendor-0/model-399"));
    // one that is not in the list can still be meant
    w.key_with(Key::Text("a".into()), command());
    w.key(Key::Text("my/own".into()));
    w.settle();
    assert_eq!(options(&w), 0);
    assert!(w.says_it(words::NO_MATCH));
    w.button(&words::use_model("my/own"));
    assert_eq!(w.changed().1, "model my/own");
    // also when there is no list
    let mut w = Window::first_use(WIDE, NO_MODEL);
    w.models(Ok(r#"{"models":[]}"#));
    assert!(w.says_it(words::MODELS_NONE));
    w.type_into("search", "m1");
    w.settle();
    w.button(&words::use_model("m1"));
    assert_eq!(w.changed().1, "model m1");
}

/// Not every provider tells its models.
#[test]
fn a_model_can_be_named_when_there_is_no_list() {
    for told in [Err("custom answered 404: not found"), Ok(r#"{"models":[]}"#)] {
        let mut w = Window::first_use(WIDE, NO_MODEL);
        w.models(told);
        w.type_into("search", "my/own");
        w.settle();
        w.button(&words::use_model("my/own"));
        let (called, what) = w.changed();
        assert_eq!(what, "model my/own");
        // it is told when that fails, and can be tried again
        w.answer(called, Err("The disk is full"));
        w.tells(NO_MODEL);
        assert!(w.says_it("The disk is full"), "{:?}", w.texts());
        if told.is_err() {
            w.models(told); // it is asked once more
        }
        assert!(w.says_it("The disk is full") && w.rt.find("search").is_some());
    }
}

#[test]
fn the_models_are_those_of_the_provider_that_is_set() {
    let ollama = OLLAMA
        .replace(r#""model":"""#, r#""model":"qwen""#)
        .replace("false", "true");
    let moved = SETUP.replace("localhost:4000", "localhost:4001");
    let other_key = SETUP.replace(r#""key":"set""#, r#""key":"unknown""#);
    for other in [&ollama, &moved, &other_key] {
        let mut w = Window::set_up(WIDE, SETUP);
        w.models(Ok(MODELS));
        assert!(w.says_it(&words::models_told(2)));
        w.button("กลับไปที่แอป");
        w.did();
        w.button(words::SET_UP);
        w.tells(SETUP);
        assert!(
            w.did().is_empty() && w.says_it(&words::models_told(2)),
            "nothing has changed"
        );
        w.act(Action::Page(Page::Setup)); // a terminal has changed it
        w.tells(other);
        assert_eq!(brief(&w.did()), ["query models"], "{other}");
        assert!(!w.says_it(&words::models_told(2)), "nobody has asked that one yet");
    }
}

#[test]
fn why_the_provider_gives_no_models_is_told_in_plain_words() {
    let mut w = Window::first_use(WIDE, NO_MODEL);
    w.models(Err(
        "litellm cannot be reached at http://localhost:4000/v1: error sending request",
    ));
    assert!(w.says_it(words::NOT_REACHED) && w.says_it(words::KEY_IS_SET));
    let mut w = Window::first_use(WIDE, NO_MODEL);
    w.models(Err("litellm answered 401: the key is not valid"));
    assert!(!w.says_it(words::NOT_REACHED));
    assert!(
        w.says_it(words::KEY_REFUSED) && !w.says_it(words::KEY_IS_SET),
        "that is no tick"
    );
    let w = Window::first_use(WIDE, NOTHING);
    assert!(w.says_it(words::PROVIDER_HELP) && w.says_it(words::PROVIDER_KEY));
}

/// A name of a model comes from somebody else's computer.
#[test]
fn the_name_of_a_model_is_honest() {
    let mut w = Window::first_use(WIDE, NO_MODEL);
    w.models(Ok("{\"models\":[\"gpt\\u202e5\"]}"));
    assert!(w.has("option", r"gpt\u{202e}5"), "{:?}", w.texts());
    w.press("option", r"gpt\u{202e}5");
    assert_eq!(w.changed().1, "model gpt\u{202e}5", "what is sent is the name itself");
}

// ---- the folder ----

#[test]
fn the_folder_is_made_when_it_is_confirmed_and_not_before() {
    let mut w = Window::first_use(WIDE, SETUP);
    assert!(brief(&w.did()).iter().all(|did| !did.starts_with("make")));
    assert!(w.says_it("~/Waja") && w.has_button(words::OTHER_FOLDER));
    w.button(words::USE_FOLDER);
    assert_eq!(brief(&w.did()), [format!("make {FOLDER}")]);
    assert!(w.is_off(words::USE_FOLDER));
    let path = || FOLDER.to_string();
    let result = Err("Permission denied".to_string());
    w.on(Event::FolderMade { path: path(), result });
    w.settle();
    assert!(w.says_it("Permission denied"));
    assert_eq!(w.rt.state.shell.missing(), Some(Step::Folder));
    assert!(w.did().is_empty(), "nothing is kept");
    w.button(words::USE_FOLDER);
    assert!(!w.says_it("Permission denied"), "it is tried again");
    w.did();
    w.on(Event::FolderMade {
        path: path(),
        result: Ok(()),
    });
    let effects = w.did();
    let Some(Effect::Keep(settings)) = effects.last() else {
        panic!("{:?}", brief(&effects))
    };
    assert_eq!((settings.folder.as_str(), settings.made), (FOLDER, true));
}

#[test]
fn another_folder_is_shown_before_it_is_confirmed() {
    let mut w = Window::first_use(WIDE, SETUP);
    w.did();
    w.rt.update(|s, _| s.choose_work_folder("/home/me/Documents/งาน".into()));
    w.settle();
    assert!(w.says_it("~/Documents/งาน") && w.did().is_empty());
    w.button(words::USE_FOLDER);
    assert_eq!(brief(&w.did()), ["make /home/me/Documents/งาน"]);
    // one that takes its time does not stand in the way of another one
    w.rt.update(|s, _| s.choose_work_folder("/home/me/Other".into()));
    w.settle();
    w.button(words::USE_FOLDER);
    assert_eq!(brief(&w.did()), ["make /home/me/Other"]);
    // only the last one counts
    let mut d = Drive::first();
    d.act(Action::SetFolder { path: "/a".into() });
    d.act(Action::SetFolder { path: "/b".into() });
    let made = |path: &str| Event::FolderMade {
        path: path.into(),
        result: Ok(()),
    };
    assert!(d.on(made("/a")).is_empty());
    assert_eq!(d.shell.settings().folder, FOLDER);
    d.on(made("/b"));
    assert_eq!(d.shell.settings().folder, "/b");
}

/// The setup may not be told because of the folder, so the way to another one stays.
#[test]
fn the_folder_can_be_changed_when_nothing_else_is_known() {
    for made in [true, false] {
        let mut w = if made {
            Window::new(WIDE, vec![])
        } else {
            Window::first(WIDE, "garbage")
        };
        w.act(Action::Page(Page::Setup));
        let path = "/locked".to_string();
        if made {
            w.did();
            w.act(Action::SetFolder { path: path.clone() });
            w.on(Event::FolderMade { path, result: Ok(()) });
        }
        let effects = w.did();
        w.answer(call(&effects, "query setup"), Err("Permission denied"));
        w.settle();
        assert!(w.says_it("Permission denied"), "{:?}", w.texts());
        if made {
            w.button(words::CHANGE_FOLDER);
        }
        w.rt.update(|s, _| s.choose_work_folder("/home/me/Waja".into()));
        w.settle();
        w.button(words::USE_FOLDER);
        assert_eq!(brief(&w.did()), ["make /home/me/Waja"]);
    }
}

// ---- what was typed before ----

#[test]
fn what_was_typed_before_the_setup_is_still_there() {
    for from in [From::Island, From::Window] {
        let mut d = Drive::first();
        d.types(from, "make a graph");
        let effects = d.on(Event::Started);
        let effects = d.answer(call(&effects, "query setup"), Ok(LITELLM));
        assert_eq!(d.shell.page(), Page::Setup);
        d.answer(call(&effects, "query providers"), Ok(&providers()));
        let draft = |d: &Drive| match from {
            From::Island => d.shell.island_draft().to_string(),
            From::Window => d.shell.draft(d.shell.shown()).to_string(),
        };
        for setup in [NO_MODEL, SETUP] {
            let effects = d.act(Action::SetModel { id: "gpt-5".into() });
            let effects = d.answer(call(&effects, "model gpt-5"), Ok("Changed"));
            d.answer(call(&effects, "query setup"), Ok(setup));
            assert_eq!(draft(&d), "make a graph");
        }
        let effects = d.moves(FOLDER);
        d.answer(call(&effects, "query setup"), Ok(SETUP));
        assert_eq!((d.shell.page(), draft(&d).as_str()), (Page::Chat, "make a graph"));
        assert!(d.shell.chats().is_empty(), "the user sends it, nobody else");
        let sent = brief(&d.act(Action::Send { from }));
        assert!(sent.contains(&"message make a graph".to_string()), "{sent:?}");
    }
}

#[test]
fn the_island_says_that_a_folder_is_missing() {
    let mut d = Drive::first();
    let effects = d.on(Event::Started);
    d.answer(call(&effects, "query setup"), Ok(SETUP));
    let Card::Panel(panel) = card(&d.shell, &Island::Panel, "/home/me", d.now) else {
        panic!("the panel")
    };
    assert_eq!(panel.missing.as_deref(), Some(words::NO_FOLDER));
}

// ---- the settings ----

#[test]
fn settings_navigation_filters_categories_and_keeps_the_chat_draft() {
    for size in [WIDE, (360., 780.)] {
        let mut w = Window::new(size, vec![item("a", "Chat", "/work/Alpha", false)]);
        w.types("draft");
        w.act(Action::Page(Page::Setup));
        w.tells(SETUP);
        assert!(w.rt.find("side").is_none());
        w.rt.click("layout-list");
        w.settle();
        if size.0 < 720. {
            w.rt.click("settings-menu");
            w.settle();
        }
        w.type_into("settings-search", "theme");
        assert!(!w.has_button("โมเดล"));
        w.button("รูปลักษณ์");
        w.press("switch", "ลายพื้นหลัง");
        assert!(!w.rt.find_by_role("switch", "ลายพื้นหลัง").unwrap().item_selected);
        w.rt.click("settings-color");
        w.settle();
        w.press("menuitemradio", "มืด");
        assert!(w.says_it("มืด"));
        w.key(Key::Escape);
        w.settle();
        assert_eq!(w.rt.state.shell.page(), Page::Chat);
        assert_eq!(w.rt.state.shell.draft(None), "draft");
        assert!(!w.says_it("Alpha"));
    }
}

#[test]
fn settings_pages_fit_both_languages_and_narrow_windows() {
    use waja_app::language::Language;
    for (size, language) in [
        (WIDE, Language::English),
        ((360., 780.), Language::Thai),
        ((720., 480.), Language::English),
    ] {
        let mut w = Window::set_up(size, SETUP);
        w.rt.update(|s, _| {
            *s = std::mem::take(s).desktop(true).with_browser(true);
            s.voice.available = true;
        });
        w.act(Action::SetLanguage(language));
        w.models(Ok(MODELS));
        w.settle();
        for section in [
            "shortcuts",
            "providers",
            "models",
            "tools",
            "projects",
            "worktrees",
            "permissions",
            "pairing",
            "browser",
            "about",
            "appearance",
            "preferences",
        ] {
            if size.0 < 720. {
                w.rt.click("settings-menu");
                w.settle();
            }
            let key = format!("settings-{section}");
            w.rt.update(|_, tx| tx.scroll_into_view(key.clone()));
            w.settle();
            w.rt.click(&key);
            w.settle();
            assert!(w.rt.find("setup").is_some());
            assert!(
                w.rt.overflow_warnings().is_empty(),
                "{section} {size:?} {:?}",
                w.rt.overflow_warnings()
            );
            let issues =
                w.rt.a11y_audit_with(&rune::A11yAuditOptions::all().min_target_size(32.).allow_key("input"));
            assert!(issues.is_empty(), "{section} {size:?} {issues:?}");
        }
    }
}

#[test]
fn settings_project_search_and_pin_use_the_actual_chat_folder() {
    let mut w = Window::new(
        WIDE,
        vec![
            item("a", "Chat", "/work/Alpha", false),
            item("b", "Other", "/work/Beta", false),
        ],
    );
    w.act(Action::Page(Page::Setup));
    w.tells(SETUP);
    w.button("โปรเจกต์");
    w.type_into("project-search", "alp");
    assert!(w.says_it("Alpha") && !w.says_it("Beta"));
    w.rt.click("pin-project-/work/Alpha");
    w.settle();
    w.button("กลับไปที่แอป");
    assert!(w.says_it("ปักหมุดไว้"));
}

#[test]
fn settings_connect_waits_for_confirmation_and_forgets_unsent_keys() {
    let mut w = Window::set_up(WIDE, SETUP);
    w.did();
    w.rt.click("settings-providers");
    w.settle();
    w.rt.click("connect-ollama");
    w.settle();
    assert!(w.has_button(&words::use_provider("Ollama")));
    assert!(w.did().is_empty());
    w.button(words::CHANGE_KEY);
    w.type_into("key", SECRET);
    w.rt.click("settings-projects");
    w.settle();
    w.rt.click("settings-providers");
    w.settle();
    w.button(words::CHANGE_KEY);
    assert!(w.key_is_empty());
    assert!(w.did().is_empty());
}

#[test]
fn the_settings_show_what_is_set() {
    let mut w = Window::set_up(WIDE, SETUP);
    for text in [
        "LiteLLM",
        "http://localhost:4000/v1",
        words::KEY_IS_SET,
        "gpt-5",
        "~/Waja",
    ] {
        assert!(w.says_it(text), "{text}: {:?}", w.texts());
    }
    assert!(!w.says_it(words::FIRST_USE));
    for button in [
        words::CHANGE_PROVIDER,
        words::CHANGE_KEY,
        words::CHANGE_MODEL,
        words::CHANGE_FOLDER,
    ] {
        assert!(w.has_button(button), "{button}");
    }
    // whether it can be reached is tried, not guessed
    assert!(w.says_it(&words::asks_models("LiteLLM")));
    w.did();
    w.act(Action::Page(Page::Setup));
    w.tells(SETUP);
    assert!(w.did().is_empty(), "the provider is asked once");
    w.models(Err("litellm cannot be reached"));
    assert!(w.says_it("litellm cannot be reached") && w.says_it("gpt-5") && w.has_button(words::AGAIN));
}

#[test]
fn when_waja_asks_counts_for_the_next_chats() {
    let mut w = Window::set_up(WIDE, SETUP);
    w.did();
    w.button("สิทธิ์การทำงาน");
    assert!(w.says_it(words::ASKS_FROM_NOW));
    let is_on = |w: &Window, name: &str| w.rt.find_by_role("radio", name).unwrap().item_selected;
    assert!(is_on(&w, words::ASKS_CHANGES) && !is_on(&w, words::ASKS_EVERY));
    w.press("radio", words::ASKS_EVERY);
    let effects = w.did();
    let [Effect::Keep(settings)] = &effects[..] else {
        panic!("{:?}", brief(&effects))
    };
    assert!(settings.every);
    assert!(is_on(&w, words::ASKS_EVERY) && !is_on(&w, words::ASKS_CHANGES));
    w.press("radio", words::ASKS_EVERY);
    assert!(w.did().is_empty(), "nothing has changed");
    w.button("กลับไปที่แอป");
    w.types("hello");
    w.key(Key::Enter);
    assert!(brief(&w.did()).contains(&format!("open new in {FOLDER} every")));
    // a program that runs goes on as it was started
    let mut d = Drive::new();
    let slot = d.working("a1");
    assert!(d.shell.every_locked());
    assert!(!d.shell.permissions_locked());
    assert!(d.act(Action::SetEvery { every: true }).is_empty());
    let mode = waja_protocol::PermissionMode::Bypass;
    let effects = d.act(Action::SetPermission(mode));
    assert!(matches!(&effects[..], [Effect::Keep(settings)] if settings.permissions.mode == mode));
    assert_eq!(
        d.chat(slot).active_permission(),
        Some((waja_protocol::PermissionMode::Auto, false))
    );
}

#[test]
fn the_settings_say_whether_the_shortcut_works() {
    let mut w = Window::set_up(WIDE, SETUP);
    w.button(words::SHORTCUT);
    assert!(!w.has("group", words::SHORTCUT), "no global shortcut on a web page");
    w.rt.update(|s, _| s.shortcut = Some(Ok(())));
    w.settle();
    assert!(w.says_it(words::SHORTCUT_WORKS));
    w.rt.update(|s, _| s.shortcut = Some(Err("already taken".into())));
    w.settle();
    assert!(w.says_it(words::SHORTCUT_FAILED) && w.says_it("already taken") && !w.says_it(words::SHORTCUT_WORKS));
}

// ---- the keyboard ----

/// What can be pressed or typed into on each step is reached with Tab, and has a ring then.
#[test]
fn every_step_is_reached_with_the_keyboard() {
    let steps: [Does; 5] = [
        (NOTHING, |w| w.press("option", "LiteLLM")),
        (LITELLM, |w| w.type_into("key", SECRET)),
        (NO_MODEL, |w| w.models(Ok(MODELS))),
        (SETUP, |_| {}),
        (SETUP, |w| {
            let path = FOLDER.to_string();
            w.button(words::USE_FOLDER);
            w.on(Event::FolderMade { path, result: Ok(()) });
            w.tells(SETUP);
            w.act(Action::Page(Page::Setup));
            w.tells(SETUP);
        }),
    ];
    for (setup, go) in steps {
        let mut w = Window::first_use(WIDE, setup);
        go(&mut w);
        w.settle();
        let name = |e: &rune::ElementInfo| e.accessible_name.clone().or(e.label.clone()).unwrap_or_default();
        let wanted: BTreeSet<String> = w
            .all()
            .iter()
            .filter(|e| ["button", "textbox"].contains(&e.role) && !e.disabled && !name(e).is_empty())
            .map(name)
            .collect();
        w.rt.update(|_, tx| tx.blur());
        w.frame();
        let mut reached = BTreeSet::new();
        for _ in 0..60 {
            w.key(Key::Tab);
            let all = w.all();
            let Some(e) = all.iter().find(|e| e.focused) else {
                continue;
            };
            assert!(e.focus_visible || e.role == "textbox", "{} has no ring", name(e));
            reached.insert(name(e));
        }
        let missing: Vec<&String> = wanted.difference(&reached).collect();
        assert!(missing.is_empty(), "never reached: {missing:?} of {reached:?}");
    }
}

/// Who uses the keyboard is at the next step when one is done.
#[test]
fn the_keyboard_goes_on_with_the_steps() {
    let mut w = Window::first_use(WIDE, NO_MODEL);
    w.models(Ok(MODELS));
    w.rt.focus_by_role("option", "gpt-5");
    w.key(Key::Down);
    w.key(Key::Enter);
    let (called, what) = w.changed();
    assert_eq!(what, "model gpt-5-mini");
    w.answer(called, Ok("Changed"));
    w.tells(SETUP);
    assert!(w.focused().contains("use-folder"), "{}", w.focused());
    // with the pointer no button waits for a key
    let mut w = Window::first_use(WIDE, NO_MODEL);
    w.models(Ok(MODELS));
    w.press("option", "gpt-5");
    let (called, _) = w.changed();
    w.answer(called, Ok("Changed"));
    w.tells(SETUP);
    w.key(Key::Enter);
    assert!(w.did().is_empty(), "{}", w.focused());
}

// ---- what waits ----

fn ask(id: u64, command: &str) -> String {
    format!(
        r#"{{"step":{{"id":{id},"state":"running","tool":"terminal","text":"{command}"}}}}
           {{"ask":{{"id":{id},"step":{id},"tool":"terminal","args":{{"command":"{command}"}},"cwd":"{FOLDER}","reason":"change"}}}}"#
    )
}

#[test]
fn questions_of_all_chats_are_in_one_list() {
    let mut w = Window::new(
        WIDE,
        vec![item("a1", "The a1", FOLDER, false), item("b2", "The b2", FOLDER, false)],
    );
    let a = w.saved("a1", &["user x"]);
    let b = w.saved("b2", &["user y"]);
    for (slot, id) in [(a, "a1"), (b, "b2")] {
        w.act(Action::Show { slot });
        w.did();
        let text = "go".to_string();
        w.act(Action::Type { slot: Some(slot), text });
        w.act(Action::Send { from: From::Window });
        w.says(slot, &session(id));
        w.says(slot, TURN);
    }
    w.says(b, &ask(1, "rm b"));
    w.says(a, &ask(1, "rm a"));
    w.says(b, &ask(2, "rm c"));
    w.did();
    w.button(&words::needs(3));
    assert_eq!(w.rt.state.shell.page(), Page::Needs);
    w.did();
    let tops = ["rm b", "rm a", "rm c"].map(|text| w.place(text)[1]);
    assert!(tops.is_sorted(), "the one that waits longest is first: {tops:?}");
    assert_eq!(w.rt.find_all_by_role("button", words::ALLOW_ONCE).len(), 3);

    // it is answered here, and goes from everywhere once waja says so
    let key = |w: &Window, what: &str, n: usize| {
        let keys = w.all().into_iter().filter_map(|e| e.key);
        keys.filter(|key| key.starts_with(what)).nth(n).expect("a button")
    };
    let first = key(&w, "once-", 0);
    w.rt.click(&first);
    w.settle();
    assert_eq!(brief(&w.did()), ["answer 1 Once"]);
    assert!(w.says_it("rm b"), "it stays until waja has the answer");
    w.rt.click(&first);
    w.settle();
    assert!(w.did().is_empty(), "once is enough");
    w.says(b, r#"{"asked":{"id":1,"allow":"once"}}"#);
    assert!(!w.says_it("rm b") && w.says_it("rm a") && w.says_it("rm c"));
    let waits = |w: &Window| match card(&w.rt.state.shell, &Island::Panel, "/home/me", 1000.0) {
        Card::Panel(panel) => panel.waits.len(),
        card => panic!("{card:?}"),
    };
    assert_eq!(waits(&w), 2, "and from the island");

    // the name of its chat leads there
    w.button("The a1");
    assert_eq!((w.rt.state.shell.page(), w.shown()), (Page::Chat, a));
    assert!(w.says_it("rm a") && !w.says_it("rm c"));
    w.button(words::REFUSE);
    assert_eq!(brief(&w.did()).last().unwrap(), "answer 1 No");
    w.says(a, r#"{"asked":{"id":1,"allow":"no"}}"#);
    w.button(&words::needs(1));
    assert!(
        !w.says_it("rm a") && w.says_it("rm c"),
        "what is answered there goes from here"
    );
    w.says(b, r#"{"asked":{"id":2,"allow":"no"}}"#);
    assert!(w.says_it(words::NOTHING_WAITS));
}

/// The same rules as in a chat: on purpose, or not at all.
#[test]
fn a_question_on_the_page_of_what_waits_takes_no_accident() {
    let (mut w, slot) = Window::working();
    w.act(Action::Page(Page::Needs));
    assert!(w.says_it(words::NOTHING_WAITS));
    let tell = |w: &mut Window, lines: &str| {
        for line in lines.lines() {
            let what = Incoming::Message(decode_from(line.trim()).unwrap());
            w.on(Event::Incoming { slot, what });
        }
    };
    w.did();
    tell(&mut w, &ask(4, "rm a"));
    w.wait(0.2);
    w.click("button", words::ALLOW_ONCE);
    assert!(w.did().is_empty(), "it has only just come");
    w.wait(1.0);
    w.key(Key::Enter);
    w.key(Key::Text(" ".into()));
    assert!(w.did().is_empty(), "a click leaves no button ready for a key");
    // the next one comes to lie under the pointer
    tell(&mut w, &ask(5, "rm b"));
    w.settle();
    tell(&mut w, r#"{"asked":{"id":4,"allow":"no"}}"#);
    w.frame();
    w.click("button", words::ALLOW_ONCE);
    assert!(w.did().is_empty(), "it has only just moved");
    w.wait(1.0);
    // with Tab, where a ring shows it
    w.rt.focus_by_role("button", words::ALLOW_ONCE);
    w.key(Key::Enter);
    assert_eq!(brief(&w.did()), ["answer 5 Once"]);
    tell(&mut w, &ask(6, "rm c"));
    tell(&mut w, r#"{"asked":{"id":5,"allow":"once"}}"#);
    w.settle();
    w.key(Key::Enter);
    w.key(Key::Text(" ".into()));
    assert!(w.did().is_empty(), "the next one does not get the keyboard");
    w.key(Key::Tab);
    assert!(w.focused().contains("needs"), "but it is near: {}", w.focused());
    w.says(slot, DONE);
}

#[test]
fn clipboard_setup_accepts_paste_but_never_copies_the_secret() {
    let mut w = Window::first_use(WIDE, NOTHING);
    w.press("option", "LiteLLM");
    w.rt.click("address");
    w.frame();
    crate::clipboard::round_trip(&mut w.rt, "https://example.com/v1");

    let mut w = Window::first_use(WIDE, LITELLM);
    w.rt.click("key");
    w.frame();
    crate::clipboard::replace(&mut w.rt, SECRET);
    assert!(!w.key_is_empty());
    crate::clipboard::chord(&mut w.rt, 'a');
    crate::clipboard::chord(&mut w.rt, 'c');
    assert!(w.rt.take_copy_request().is_none());
    assert!(!w.seen().contains("tiger"));

    let mut w = Window::first_use(WIDE, NO_MODEL);
    w.models(Ok(MODELS));
    w.rt.click("search");
    w.frame();
    crate::clipboard::round_trip(&mut w.rt, "gpt-5");
}

#[test]
fn run_without_prompts_is_a_bilingual_alternative_to_always_ask() {
    use waja_app::language::Language;
    for language in [Language::Thai, Language::English] {
        let mut w = Window::set_up(WIDE, SETUP);
        w.act(Action::SetLanguage(language));
        w.settle();
        w.rt.click("settings-permissions");
        w.settle();
        w.did();
        let quiet = language.text(words::ASKS_QUIET);
        let every = language.text(words::ASKS_EVERY);
        let regular = language.text(words::ASKS_CHANGES);
        let selected = |w: &Window, name: &str| w.rt.find_by_role("radio", name).unwrap().item_selected;
        assert!(selected(&w, regular) && !selected(&w, quiet));
        w.press("radio", quiet);
        assert!(matches!(w.did().as_slice(), [Effect::Keep(settings)] if settings.without_prompts && !settings.every));
        assert!(selected(&w, quiet) && !selected(&w, regular));
        w.press("radio", quiet);
        assert!(w.did().is_empty());
        w.press("radio", every);
        assert!(matches!(w.did().as_slice(), [Effect::Keep(settings)] if !settings.without_prompts && settings.every));
        assert!(selected(&w, every) && !selected(&w, quiet));
        w.press("radio", quiet);
        w.press("radio", regular);
        assert!(selected(&w, regular) && !selected(&w, quiet) && !selected(&w, every));
    }
}

#[test]
fn all_commands_requires_one_deliberate_confirmation_in_both_languages() {
    use waja_app::language::Language;
    for (language, auto, full) in [
        (Language::Thai, "Auto · ทุกสิทธิ์", "Full access · ทุกสิทธิ์"),
        (Language::English, "Auto · All", "Full access · All"),
    ] {
        let mut w = Window::set_up(WIDE, SETUP);
        w.act(Action::SetLanguage(language));
        w.settle();
        w.rt.click("settings-permissions");
        w.settle();
        w.did();
        let all = language.text(words::ASKS_ALL);
        let confirm = language.text(words::ASKS_ALL_CONFIRM);
        let regular = language.text(words::ASKS_CHANGES);
        let selected = |w: &Window, name: &str| w.rt.find_by_role("radio", name).unwrap().item_selected;
        assert!(selected(&w, regular) && !selected(&w, all));
        w.rt.update(move |_, tx| tx.scroll_into_view(all));
        w.settle();
        w.press("radio", all);
        assert!(w.says_it(language.text(words::ASKS_ALL_TITLE)));
        assert!(w.says_it(language.text(words::ASKS_ALL_SCOPE)));
        assert!(w.has_button(confirm) && w.did().is_empty());
        w.key(Key::Enter); // Cancel has initial focus.
        w.settle();
        assert!(!w.has_button(confirm) && selected(&w, regular) && !selected(&w, all));
        w.press("radio", all);
        w.button(confirm);
        assert!(matches!(w.did().as_slice(), [Effect::Keep(settings)] if settings.permissions.unrestricted()));
        assert!(selected(&w, all) && !selected(&w, regular));
        w.press("radio", all);
        assert!(!w.has_button(confirm) && w.did().is_empty());

        w.act(Action::Page(Page::Chat));
        w.settle();
        w.button(auto);
        w.button(full);
        assert!(w.has_button(full) && w.rt.state.shell.settings().permissions.unrestricted());
        w.button(full);
        w.button("Manual");
        assert!(!w.rt.state.shell.settings().permissions.unrestricted());
        w.button("Manual");
        assert!(w.says_it(language.text(words::ASKS_ALL_MEANS)));
        w.button(auto);
        assert!(w.rt.state.shell.settings().permissions.unrestricted());
        let slot = w.begin("a1");
        assert!(w.chat().unrestricted());
        w.act(Action::Page(Page::Setup));
        w.tells(SETUP);
        w.rt.click("settings-permissions");
        w.settle();
        w.rt.click(regular);
        w.settle();
        assert!(selected(&w, regular) && !selected(&w, all));
        assert!(!w.rt.state.shell.settings().permissions.allow_all_commands);
        w.act(Action::Page(Page::Chat));
        w.settle();
        assert!(w.has_button(auto) && w.chat().unrestricted());
        w.says(slot, DONE);
        assert!(w.has_button("Auto") && !w.has_button(auto));
    }
}
