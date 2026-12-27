//! The pictures of the plans of the user and of the sign-in to a provider. The numbers are made up.

use super::{Action, Done, Effect, Event, MODELS, Page, Play, Screen, set_up};

/// When the pictures are drawn, in Unix seconds.
const NOW: i64 = 1_800_000_000;
const PAGE: &str = "https://auth.openai.com/authorize?state=1";

/// The providers with a plan, `chatgpt` with this state of its sign-in.
fn providers(chatgpt: &str) -> String {
    format!(
        r#"{{"providers":[
{{"name":"chatgpt","title":"ChatGPT","description":"The models of your ChatGPT plan, signed in without a key","url":"https://api.openai.com/v1","key":"{chatgpt}","ask_url":false,"sign_in":true}},
{{"name":"litellm","title":"LiteLLM","description":"Your own LiteLLM proxy and every model it routes to","url":"http://localhost:4000/v1","key":"set","ask_url":true}},
{{"name":"waja-go","title":"Waja Go","description":"The models of an OpenCode Go plan","url":"https://opencode.ai/inference/go/v1","key":"missing","ask_url":false}}]}}"#
    )
}

fn window(name: &str, used: u64, resets: i64) -> String {
    format!(r#"{{"name":"{name}","used":{used},"resets":{}}}"#, NOW + resets)
}

/// The settings with the providers in view, and what was told of the plans.
fn told<'a>(s: &'a mut Screen, setup: &str, chatgpt: &str, plans: &str) -> Play<'a> {
    let mut p = set_up(s, Done::Folder, Some(Ok(MODELS)));
    let asks = p.act(Action::Page(Page::Setup));
    p.answer(&asks, "providers", &providers(chatgpt));
    let models = p.answer(&asks, "setup", setup);
    p.answer(&models, "models", MODELS);
    p.s.set_up.at = Some(NOW);
    p.s.set_up.nav.providers();
    let asks = p.act(Action::ReadQuota);
    p.answer(&asks, "quota", plans);
    p
}

const LITELLM: &str =
    r#"{"setup":{"provider":"litellm","model":"gpt-5","url":"http://localhost:4000/v1","key":"set","ready":true}}"#;

/// Every plan tells its numbers. One is almost used up, and a stretch of another is over.
pub fn plans(s: &mut Screen) {
    let read = NOW - 130;
    let (hours, days) = (3600, 24 * 3600);
    let codex = [window("five_hour", 37, 2 * hours + 900), window("week", 58, 3 * days)].join(",");
    let go = [
        window("five_hour", 12, -300),
        window("week", 94, 5 * days),
        window("month", 71, 19 * days),
    ]
    .join(",");
    let plans = format!(
        r#"{{"quota":[{{"id":"codex","title":"ChatGPT","state":"ok","read":{read},"windows":[{codex}]}},
{{"id":"opencode-go","title":"OpenCode Go","state":"ok","read":{read},"windows":[{go}]}},
{{"id":"opencode-zen","title":"OpenCode Zen","state":"unreadable","windows":[],"why":"OpenCode Zen does not tell what is left"}},
{{"id":"claude-code","title":"Claude Code","state":"ok","read":{},"windows":[{}]}}]}}"#,
        NOW - 3 * hours,
        [window("five_hour", 22, 2 * hours), window("week", 45, 4 * days)].join(",")
    );
    told(s, LITELLM, "set", &plans);
}

pub(super) const NOTHING: &str = r#"{"quota":[{"id":"codex","title":"ChatGPT","state":"missing","windows":[],"why":"The Codex CLI tells what is left, and it is not installed","help":"npm install -g @openai/codex"},
{"id":"opencode-go","title":"OpenCode Go","state":"signed_out","windows":[],"why":"There is no key of OpenCode Go","help":"https://opencode.ai/auth"},
{"id":"claude-code","title":"Claude Code","state":"off","windows":[],"why":"No agent works with Claude Code"}]}"#;

/// The plan of Claude Code alone, as the others would leave no room for it in the picture.
fn alone(s: &mut Screen, plan: &str) {
    let plans = format!(r#"{{"quota":[{{"id":"claude-code","title":"Claude Code",{plan}}}]}}"#);
    told(s, LITELLM, "missing", &plans);
}

/// An agent has worked with it some hours ago, and one stretch is over since.
pub fn claude(s: &mut Screen) {
    let windows = [window("five_hour", 81, -900), window("week", 45, 4 * 24 * 3600)].join(",");
    let read = NOW - 5 * 3600;
    alone(s, &format!(r#""state":"ok","read":{read},"windows":[{windows}]"#));
}

pub fn claude_off(s: &mut Screen) {
    alone(
        s,
        r#""state":"off","windows":[],"why":"No agent works with Claude Code""#,
    );
}

/// It is switched on, and nobody is signed in to it.
pub fn claude_signed_out(s: &mut Screen) {
    alone(
        s,
        r#""state":"signed_out","windows":[],"why":"Claude Code is not signed in","help":"claude auth login""#,
    );
}

/// Nothing is connected yet.
pub fn none(s: &mut Screen) {
    told(s, LITELLM, "missing", NOTHING);
}

const CHATGPT: &str =
    r#"{"setup":{"provider":"chatgpt","model":"","url":"https://api.openai.com/v1","key":"missing","ready":false}}"#;

/// The first use with ChatGPT: a sign-in stands in the place of the key.
fn first<'a>(s: &'a mut Screen) -> Play<'a> {
    let mut p = set_up(s, Done::Provider, None);
    let asks = p.act(Action::Page(Page::Setup));
    p.answer(&asks, "providers", &providers("missing"));
    p.answer(&asks, "setup", CHATGPT);
    p
}

pub fn sign_in(s: &mut Screen) {
    first(s);
}

pub fn signing_in(s: &mut Screen) {
    let mut p = first(s);
    let call = begins(&mut p);
    let url = PAGE.to_owned();
    p.on(Event::Visit { call, url });
}

pub fn not_signed_in(s: &mut Screen) {
    let mut p = first(s);
    let call = begins(&mut p);
    let result = Err("Nobody signed in to ChatGPT within 15 minutes".to_owned());
    let asks = p.on(Event::Called { call, result });
    p.answer(&asks, "providers", &providers("missing"));
    p.answer(&asks, "setup", CHATGPT);
}

fn begins(p: &mut Play) -> u64 {
    let provider = "chatgpt".to_owned();
    let effects = p.act(Action::SignIn { provider });
    let call = effects.iter().find_map(|effect| match effect {
        Effect::ConnectApp { call, .. } => Some(*call),
        _ => None,
    });
    call.unwrap_or_default()
}
