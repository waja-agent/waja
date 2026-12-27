//! What is left of the plans of the user, and signing in to a provider that takes no key.

use std::time::{SystemTime, UNIX_EPOCH};

use waja_app::shell::{Action, Effect, Event, Page};
use waja_app::words;

use crate::background::checked;
use crate::drive::{Drive, OK, SETUP, brief, call};
use crate::window::{WIDE, Window};

const NARROW: (f32, f32) = (360., 780.);
const PAGE: &str = "https://auth.openai.com/authorize?state=1";
/// ChatGPT is chosen, and nobody is signed in.
const CHATGPT: &str =
    r#"{"setup":{"provider":"chatgpt","model":"","url":"https://api.openai.com/v1","key":"missing","ready":false}}"#;
const SIGNED_IN: &str =
    r#"{"setup":{"provider":"chatgpt","model":"gpt-5","url":"https://api.openai.com/v1","key":"set","ready":true}}"#;
const NOTHING: &str = r#"{"quota":[
    {"id":"codex","title":"ChatGPT","state":"missing","windows":[],"why":"The Codex CLI tells what is left, and it is not installed","help":"npm install -g @openai/codex"},
    {"id":"opencode-go","title":"OpenCode Go","state":"signed_out","windows":[],"why":"There is no key of OpenCode Go","help":"https://opencode.ai/auth"},
    {"id":"claude-code","title":"Claude Code","state":"off","windows":[],"why":"No agent works with Claude Code"}]}"#;

fn providers(chatgpt: &str) -> String {
    format!(
        r#"{{"providers":[
        {{"name":"chatgpt","title":"ChatGPT","description":"","url":"https://api.openai.com/v1","key":"{chatgpt}","ask_url":false,"sign_in":true}},
        {{"name":"litellm","title":"LiteLLM","description":"","url":"http://localhost:4000/v1","key":"set","ask_url":true}},
        {{"name":"waja-go","title":"Waja Go","description":"","url":"https://opencode.ai/inference/go/v1","key":"missing","ask_url":false}}]}}"#
    )
}

fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() as i64
}

/// The numbers of ChatGPT: half an hour and a bit from the end of the five hours, and a week that is over.
fn numbers() -> String {
    let (read, soon, over) = (now(), now() + 30 * 60 + 30, now() - 60);
    format!(
        r#"{{"quota":[{{"id":"codex","title":"ChatGPT","state":"ok","read":{read},"windows":[
        {{"name":"five_hour","used":37,"resets":{soon}}},{{"name":"week","used":99,"resets":{over}}}]}}]}}"#
    )
}

/// The page of the setup, as `waja` answers with these.
fn page(size: (f32, f32), setup: &str, chatgpt: &str) -> Window {
    let mut w = Window::with(size, setup, vec![]);
    w.act(Action::Page(Page::Setup));
    answers(&mut w, setup, chatgpt);
    w
}

/// Answers what was asked of the setup and the providers.
fn answers(w: &mut Window, setup: &str, chatgpt: &str) -> Vec<Effect> {
    let effects = w.did();
    for (what, answer) in [("query providers", providers(chatgpt)), ("query setup", setup.into())] {
        if brief(&effects).iter().any(|one| one == what) {
            w.answer(call(&effects, what), Ok(&answer));
        }
    }
    w.settle();
    effects
}

/// Opens the providers in the settings. Gives the number of the question for the plans.
fn asks(w: &mut Window, size: (f32, f32)) -> u64 {
    w.did();
    if size.0 < 720. {
        w.rt.click("settings-menu");
        w.settle();
    }
    w.rt.click("settings-providers");
    w.settle();
    call(&w.did(), "query quota")
}

fn told(size: (f32, f32), chatgpt: &str, plans: &str) -> Window {
    let mut w = page(size, SETUP, chatgpt);
    let call = asks(&mut w, size);
    w.answer(call, Ok(plans));
    w.settle();
    w
}

fn press(w: &mut Window, key: &str) {
    w.rt.update(|_, tx| tx.scroll_into_view(key.to_owned()));
    w.settle();
    w.rt.click(key);
    w.settle();
}

// ---- the numbers ----

#[test]
fn the_settings_tell_what_is_left_of_each_plan() {
    let mut w = told(WIDE, "set", &numbers());
    assert!(w.says_it("เหลือ 63%") && w.says_it("รีเซ็ตในอีก 30 นาที"), "{:?}", w.texts());
    assert!(w.says_it("ตัวเลขตามบัญชีของ Codex CLI · อ่านเมื่อครู่นี้"));
    // the numbers of a stretch that is over say nothing about now
    assert!(w.says_it("รีเซ็ตแล้ว กดอ่านใหม่") && !w.says_it("เหลือ 1%"));
    assert!(w.did().is_empty(), "nothing is asked twice by itself");
    w.button("อ่านใหม่");
    let again = call(&w.did(), "query quota");
    assert!(w.is_off("อ่านใหม่") && w.says_it("เหลือ 63%"));
    // what was told stays when it cannot be told anew
    w.answer(again, Err("waja did not answer"));
    w.settle();
    assert!(w.says_it("waja did not answer") && w.says_it("เหลือ 63%"));
    assert!(!w.is_off("อ่านใหม่") && w.did().is_empty());
}

#[test]
fn a_plan_without_numbers_says_what_to_do() {
    let mut w = told(WIDE, "missing", NOTHING);
    assert!(w.says_it("ดูโควต้าได้เมื่อติดตั้ง Codex CLI และล็อกอินด้วยบัญชีเดียวกัน"));
    assert!(w.says_it("npm install -g @openai/codex"));
    assert!(w.says_it("ยังไม่มี key ของ OpenCode Go") && !w.says_it("%"));
    press(&mut w, "usage-page");
    assert_eq!(brief(&w.did()), ["link https://chatgpt.com/settings/usage"]);
    press(&mut w, "connect-go");
    assert!(w.has_button(&words::use_provider("Waja Go")));
    assert!(w.did().is_empty(), "nothing is chosen before the user says so");
}

#[test]
fn a_failure_of_the_first_question_is_told_and_can_be_tried_again() {
    let mut w = page(WIDE, SETUP, "missing");
    let first = asks(&mut w, WIDE);
    w.answer(first, Err("waja did not answer"));
    w.settle();
    assert!(
        w.says_it("waja did not answer") && w.did().is_empty(),
        "it is not asked for ever"
    );
    w.button("อ่านใหม่");
    call(&w.did(), "query quota");
}

#[test]
fn the_plans_fit_both_languages_and_a_narrow_window() {
    use waja_app::language::Language;
    for (size, language) in [
        (NARROW, Language::Thai),
        (NARROW, Language::English),
        (WIDE, Language::English),
    ] {
        for plans in [numbers(), NOTHING.to_owned()] {
            let mut w = told(size, "missing", &plans);
            w.act(Action::SetLanguage(language));
            w.settle();
            let too_wide = w.rt.overflow_warnings();
            assert!(too_wide.is_empty(), "{size:?} {language:?} {too_wide:?}");
            let options = rune::A11yAuditOptions::all().min_target_size(20.).allow_key("input");
            let issues = w.rt.a11y_audit_with(&options);
            assert!(issues.is_empty(), "{size:?} {language:?} {issues:?}");
        }
    }
}

// ---- Claude Code ----

/// The plans with this one of Claude Code.
fn with_claude(plan: &str) -> String {
    format!(r#"{{"quota":[{{"id":"claude-code","title":"Claude Code","windows":[],{plan}}}]}}"#)
}

fn is_on(w: &Window) -> bool {
    checked(w, "ให้เอเจนต์ทำงานด้วย Claude Code").expect("the switch")
}

#[test]
fn claude_code_is_off_until_the_user_has_switched_it_on() {
    let mut w = told(WIDE, "set", NOTHING);
    assert!(!is_on(&w));
    assert!(w.says_it("ใช้แผน Claude ของคุณผ่านโปรแกรม Claude Code ในเครื่อง เอกสารของ Anthropic ไม่ได้บอกชัดว่าให้แอปอื่นสั่งแบบนี้ได้ อ่านเงื่อนไขก่อนเปิด"));
    assert!(!w.says_it("No agent works with Claude Code"));
    press(&mut w, "claude-terms");
    assert_eq!(
        brief(&w.did()),
        ["link https://code.claude.com/docs/en/legal-and-compliance"]
    );
    press(&mut w, "let-claude");
    let effects = w.did();
    assert_eq!(brief(&effects), ["claude on"]);
    assert!(is_on(&w), "it is seen at once");
    press(&mut w, "let-claude");
    assert!(w.did().is_empty() && is_on(&w), "one after another");
    w.answer(call(&effects, "claude on"), Ok(OK));
    let asks = w.did();
    assert_eq!(brief(&asks), ["query quota"]);
    let out = r#""state":"signed_out","why":"Claude Code is not signed in","help":"claude auth login""#;
    w.answer(call(&asks, "query quota"), Ok(&with_claude(out)));
    w.settle();
    assert!(is_on(&w) && w.says_it("ยังไม่ได้ล็อกอิน Claude Code เปิดเทอร์มินัลแล้วรัน") && w.says_it("claude auth login"));
}

#[test]
fn a_switch_that_failed_goes_back_and_says_why() {
    let mut w = told(WIDE, "set", NOTHING);
    press(&mut w, "let-claude");
    let on = call(&w.did(), "claude on");
    w.answer(on, Err("The disk is full"));
    w.settle();
    assert!(!is_on(&w) && w.says_it("The disk is full"), "{:?}", w.texts());
}

/// What is told of the time before the switch does not turn it back.
#[test]
fn an_older_answer_does_not_count_against_the_switch() {
    let mut d = knows();
    let asked = d.act(Action::ReadQuota);
    let on = d.act(Action::LetClaude { on: true });
    d.answer(call(&asked, "query quota"), Ok(NOTHING));
    assert_eq!(d.shell.lets_claude(), Some(true));
    let again = d.answer(call(&on, "claude on"), Ok(OK));
    assert_eq!(d.shell.lets_claude(), Some(true));
    let ok = with_claude(r#""state":"unreadable","why":"Claude Code tells what is left only while it works""#);
    d.answer(call(&again, "query quota"), Ok(&ok));
    assert_eq!(d.shell.lets_claude(), Some(true));
}

#[test]
fn the_numbers_of_claude_code_are_those_of_its_last_work() {
    let read = now() - 3 * 3600;
    let plan = format!(
        r#"{{"quota":[{{"id":"claude-code","title":"Claude Code","state":"ok","read":{read},"windows":[
        {{"name":"five_hour","used":81,"resets":{}}},{{"name":"week","used":45}}]}}]}}"#,
        now() - 60
    );
    let w = told(WIDE, "set", &plan);
    assert!(
        w.says_it("เหลือ 55%") && w.says_it("ตัวเลขจากงานล่าสุดของเอเจนต์ · อ่านเมื่อ 3 ชม.ที่แล้ว"),
        "{:?}",
        w.texts()
    );
    assert!(w.says_it("รีเซ็ตแล้ว"));
    assert!(!w.says_it("รีเซ็ตแล้ว กดอ่านใหม่"), "reading again brings no new numbers");
}

// ---- signing in ----

/// The number of the sign-in that was begun.
fn begun(effects: &[Effect]) -> u64 {
    let call = effects.iter().find_map(|effect| match effect {
        Effect::ConnectApp { call, order, .. } if order.provider.as_deref() == Some("chatgpt") => Some(*call),
        _ => None,
    });
    call.unwrap_or_else(|| panic!("no sign-in: {:?}", brief(effects)))
}

/// The first use with ChatGPT.
fn first_use() -> Window {
    let mut w = Window::first(WIDE, CHATGPT);
    w.act(Action::Page(Page::Setup));
    answers(&mut w, CHATGPT, "missing");
    w.did();
    w
}

#[test]
fn a_sign_in_stands_in_the_place_of_the_key() {
    let mut w = first_use();
    assert!(w.rt.find("key").is_none(), "there is no key to be typed");
    w.button("ล็อกอินด้วย ChatGPT");
    let effects = w.did();
    assert_eq!(brief(&effects), ["sign in to chatgpt"]);
    let call = begun(&effects);
    assert!(!w.has_button("เปิดหน้านั้นอีกครั้ง"), "nobody knows the page yet");
    w.on(Event::Visit { call, url: PAGE.into() });
    w.settle();
    assert_eq!(brief(&w.did()), [format!("link {PAGE}")]);
    w.button("เปิดหน้านั้นอีกครั้ง");
    assert_eq!(brief(&w.did()), [format!("link {PAGE}")]);

    w.answer(call, Ok(OK));
    let setup = SIGNED_IN
        .replace(r#""model":"gpt-5""#, r#""model":"""#)
        .replace(r#""ready":true"#, r#""ready":false"#);
    answers(&mut w, &setup, "set");
    assert!(
        w.says_it(words::SIGNED_IN) && !w.has_button("ล็อกอินด้วย ChatGPT"),
        "{:?}",
        w.texts()
    );
    let models = w.did();
    assert_eq!(brief(&models), ["query models"], "the models of the plan come next");
}

#[test]
fn a_sign_in_that_fails_says_why() {
    let mut w = first_use();
    w.button("ล็อกอินด้วย ChatGPT");
    let call = begun(&w.did());
    w.announced();
    w.answer(call, Err("Nobody signed in to ChatGPT within 15 minutes"));
    answers(&mut w, CHATGPT, "missing");
    let why = "รอล็อกอินเกิน 15 นาทีแล้ว กดล็อกอินอีกครั้ง";
    assert!(w.says_it(why) && w.announced().iter().any(|said| said == why));
    w.button("ล็อกอินด้วย ChatGPT");
    begun(&w.did());
    assert!(!w.says_it(why));
}

#[test]
fn a_sign_in_can_be_given_up() {
    let mut w = first_use();
    w.button("ล็อกอินด้วย ChatGPT");
    let call = begun(&w.did());
    w.button(words::CANCEL);
    assert_eq!(brief(&w.did()), ["give up connecting"]);
    // what still comes of it counts for nothing
    w.on(Event::Visit { call, url: PAGE.into() });
    w.answer(call, Err("The program was stopped"));
    w.settle();
    assert!(w.did().is_empty() && !w.says_it("The program was stopped"));
    assert!(w.has_button("ล็อกอินด้วย ChatGPT"));
}

#[test]
fn the_user_signs_in_and_out_beside_the_quota() {
    let mut w = told(WIDE, "missing", NOTHING);
    press(&mut w, "sign-in");
    let call = begun(&w.did());
    w.answer(call, Ok(OK));
    answers(&mut w, SETUP, "set");
    assert!(w.says_it("ล็อกอินใน Waja แล้ว"), "{:?}", w.texts());
    w.did();
    press(&mut w, "sign-out");
    let effects = w.did();
    assert_eq!(brief(&effects), ["sign out of chatgpt"]);
    assert!(w.is_off(words::SIGN_OUT), "once is enough");
    w.answer(crate::drive::call(&effects, "sign out of chatgpt"), Ok(OK));
    answers(&mut w, SETUP, "missing");
    assert!(w.has_button("ล็อกอินด้วย ChatGPT") && !w.says_it("ล็อกอินใน Waja แล้ว"));
}

// ---- the shell ----

/// The providers are known, with `chatgpt` among them.
fn knows() -> Drive {
    let mut d = Drive::new();
    let effects = d.act(Action::Page(Page::Setup));
    d.answer(call(&effects, "query providers"), Ok(&providers("missing")));
    d
}

fn signs_in(d: &mut Drive, provider: &str) -> Vec<Effect> {
    let provider = provider.to_owned();
    d.act(Action::SignIn { provider })
}

#[test]
fn only_a_page_of_the_web_is_opened() {
    let mut d = knows();
    let call = begun(&signs_in(&mut d, "chatgpt"));
    let url = "file:///etc/passwd".to_owned();
    assert_eq!(brief(&d.on(Event::Visit { call, url })), ["give up connecting"]);
    assert!(d.shell.signing().is_none());
    assert_eq!(d.shell.sign_in_refusal("chatgpt"), Some(words::ODD_SIGN_IN));
}

#[test]
fn only_a_provider_that_takes_a_sign_in_gets_one() {
    let mut d = knows();
    assert!(signs_in(&mut d, "litellm").is_empty() && signs_in(&mut d, "nobody").is_empty());
}

#[test]
fn there_is_one_sign_in_at_a_time_and_none_after_the_end() {
    let mut d = knows();
    let first = begun(&signs_in(&mut d, "chatgpt"));
    let effects = signs_in(&mut d, "chatgpt");
    assert_eq!(brief(&effects), ["give up connecting", "sign in to chatgpt"]);
    assert!(d.answer(first, Ok(OK)).is_empty(), "it is over");
    let effects = d.act(Action::Quit);
    assert_eq!(brief(&effects), ["give up connecting", "quit"]);
    assert!(d.shell.signing().is_none());
}

#[test]
fn a_question_is_asked_once_until_it_is_answered() {
    let mut d = knows();
    let effects = d.act(Action::ReadQuota);
    let asked = call(&effects, "query quota");
    assert!(d.act(Action::ReadQuota).is_empty());
    d.answer(asked, Ok(NOTHING));
    assert_eq!(d.shell.quota().map(<[_]>::len), Some(3));
    call(&d.act(Action::ReadQuota), "query quota");
}

const GO: &str = r#"{"setup":{"provider":"waja-go","model":"m","url":"https://opencode.ai/inference/go/v1","key":"set","ready":true}}"#;

/// The page still says that there is no key once there is one.
#[test]
fn a_new_key_of_opencode_go_is_seen_beside_the_quota() {
    let mut w = page(WIDE, GO, "missing");
    let asked = asks(&mut w, WIDE);
    w.answer(asked, Ok(NOTHING));
    w.settle();
    press(&mut w, "connect-go");
    w.did();
    w.act(Action::SetKey {
        provider: "waja-go".into(),
        key: waja_app::port::Secret::new("made-up".into()),
    });
    let effects = w.did();
    let set = effects
        .iter()
        .find_map(|e| match e {
            Effect::Call { call, .. } => Some(*call),
            _ => None,
        })
        .unwrap();
    w.answer(set, Ok(OK));
    w.settle();
    let mut all = answers(&mut w, GO, "missing");
    all.extend(w.did());
    let brief = brief(&all);
    assert!(brief.iter().any(|one| one == "query quota"), "{brief:?}");
    assert!(!w.says_it("ยังไม่มี key ของ OpenCode Go"), "{:?}", w.texts());
}

#[test]
fn a_sign_in_that_has_ended_is_not_told_as_signed_in() {
    let mut w = page(WIDE, SIGNED_IN, "set");
    asks(&mut w, WIDE);
    w.models(Err("Your ChatGPT sign-in has ended. Sign in again"));
    w.settle();
    assert!(w.says_it(words::SIGN_IN_REFUSED) || !w.says_it(words::SIGNED_IN));
}

#[test]
fn a_plan_offers_the_effort_and_no_fast_mode() {
    let mut w = page(WIDE, SIGNED_IN, "set");
    w.act(Action::Page(Page::Chat));
    w.settle();
    w.button("gpt-5 · เปลี่ยนโมเดล");
    w.models(Ok(r#"{"models":["gpt-5"]}"#));
    assert!(!w.says_it("Enable fast mode"), "{:?}", w.texts());
    w.press("menuitem", "Effort");
    w.press("menuitemcheckbox", "High");
    let picked = w.rt.state.shell.composer().inference.effort.clone();
    assert_eq!(picked.as_deref(), Some("high"));
}
