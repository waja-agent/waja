//! What is left of the plans of the user, and the sign-in to a provider that takes no key.

use rune::{El, LiveRegion, Tx, col, el, row, text};
use waja_protocol::{KeyState, Quota, QuotaState, QuotaWindow, Setup};

use super::{Draw, Screen, switch, tr};
use crate::look;
use crate::shell::{Action, CLAUDE, Page, Step};
use crate::views::parts::{self, Kind, icons, lines, small, strong};
use crate::words;

/// The provider that the user signs in to, the plan that `waja` calls after the program that tells of it, and
/// where its maker tells more.
const CHATGPT: &str = "chatgpt";
const CODEX: &str = "codex";
const USAGE: &str = "https://chatgpt.com/settings/usage";
/// The terms that whoever lets agents work with Claude Code should know.
const TERMS: &str = "https://code.claude.com/docs/en/legal-and-compliance";
const GO: &str = "opencode-go";
const GO_PROVIDER: &str = "waja-go";
/// So little of a plan is told in the colour of what goes wrong, too.
const LITTLE: u64 = 10;

/// Whether what is left of the plans can be seen.
pub(in crate::views) fn sees_plans(s: &Screen) -> bool {
    let page = s.shell.page() == Page::Setup && !s.shell.leads() && s.set_up.nav.current == super::Providers;
    page && s.step().is_none() && s.shell.changing().is_none()
}

impl Screen {
    /// Asks for what is left when the plans have come into view and nothing is known of them.
    pub(in crate::views) fn asks_for_plans(&mut self, tx: &mut Tx) {
        let shell = &self.shell;
        let knows = shell.quota().is_some() || shell.reads_quota() || shell.no_quota().is_some();
        if (sees_plans(self) || self.sees_agent_of_claude()) && !knows {
            self.act(Action::ReadQuota, tx);
        }
    }

    /// Tells what has become of a sign-in, and folds the step that it was for.
    pub(in crate::views) fn sign_in_went_on(&mut self, before: Option<String>, tx: &mut Tx) {
        let Some(provider) = before.filter(|_| self.shell.signing().is_none()) else {
            return;
        };
        let lang = self.shell.settings().language;
        match self.shell.sign_in_refusal(&provider) {
            Some(why) => tx.announce(lang.not_signed_in(why), LiveRegion::Assertive),
            None if self.set_up.open == Some(Step::Key) => self.set_up.done(),
            None => {}
        }
    }
}

impl Draw<'_> {
    /// The time in Unix seconds, or that of a picture.
    fn now(&self) -> i64 {
        self.s.set_up.at.unwrap_or(self.s.unix.get())
    }

    /// The plans, each with its numbers or with why there are none.
    pub(super) fn plans(&self) -> El {
        let (s, on) = (self.s, self.on);
        let reads = s.shell.reads_quota();
        let title = tr(on, "Plans and quota", "แผนและโควต้า");
        let again = parts::button(on, Kind::Plain, tr(on, "Refresh", "อ่านใหม่"))
            .low()
            .icon(&icons::AGAIN)
            .off(reads)
            .on_press(|s: &mut Screen, tx: &mut Tx| s.act(Action::ReadQuota, tx))
            .build()
            .key("read-quota");
        let head = row()
            .w_full()
            .min_h(28.)
            .gap(12.)
            .items_center()
            .child(
                text(title)
                    .font(look::strong(look::TEXT))
                    .color(on.ink)
                    .role("heading")
                    .grow(1.)
                    .w(0.),
            )
            .children(reads.then(|| small(tr(on, "Reading…", "กำลังอ่าน"), on.mute)))
            .child(again);
        let rows = match (s.shell.quota(), s.shell.no_quota()) {
            (Some(plans), _) => plans.iter().map(|plan| self.plan(plan)).collect(),
            (None, Some(why)) => {
                vec![
                    col()
                        .w_full()
                        .py(16.)
                        .child(parts::why(on, "note-quota", on.lang.text(why), 0.)),
                ]
            }
            (None, None) => vec![el().w_full().py(16.).child(lines(
                tr(
                    on,
                    "What is left of each plan is read here.",
                    "ที่นี่จะแสดงว่าแต่ละแผนเหลือเท่าไร",
                ),
                on.mute,
            ))],
        };
        let known = s.shell.quota().is_some();
        let failed = s.shell.no_quota().filter(|_| known);
        col()
            .key("plans")
            .w_full()
            .gap(14.)
            .child(head)
            .children(failed.map(|why| parts::why(on, "note-quota", on.lang.text(why), 0.)))
            .child(self.group("", rows))
    }

    fn plan(&self, plan: &Quota) -> El {
        let on = self.on;
        let head = row()
            .w_full()
            .min_h(28.)
            .gap(12.)
            .items_center()
            .child(strong(parts::honest(&plan.title), on.ink).grow(1.).w(0.))
            .children(self.plan_button(plan));
        let command = plan.help.as_deref().filter(|help| !help.contains("://"));
        col()
            .key(format!("plan-{}", plan.id))
            .role("group")
            .label(plan.title.clone())
            .w_full()
            .py(16.)
            .gap(10.)
            .child(head)
            .children((plan.id == CLAUDE).then(|| self.lets_claude()))
            .children(plan.windows.iter().map(|window| self.window(window, plan.id != CLAUDE)))
            .children(
                Some(self.plan_says(plan))
                    .filter(|says| !says.is_empty())
                    .map(|says| lines(says, on.mute)),
            )
            .children(command.map(|command| parts::command_text(on, &format!("help-{}", plan.id), command)))
            .children((plan.id == CODEX && plan.state != QuotaState::Ok).then(|| row().child(self.usage_page())))
            .children(
                self.refusal(CHATGPT)
                    .filter(|_| plan.id == CODEX && self.s.step().is_none()),
            )
    }

    /// Whether agents may work with the Claude Code of the user, and what they should know before that.
    fn lets_claude(&self) -> El {
        let on = self.on;
        let name = tr(on, "Let agents work with Claude Code", "ให้เอเจนต์ทำงานด้วย Claude Code");
        let means = tr(
            on,
            "Uses your Claude plan through the Claude Code program on this computer. The documents of Anthropic do not clearly say that another app may drive it like this. Read the terms before you switch it on.",
            "ใช้แผน Claude ของคุณผ่านโปรแกรม Claude Code ในเครื่อง เอกสารของ Anthropic ไม่ได้บอกชัดว่าให้แอปอื่นสั่งแบบนี้ได้ อ่านเงื่อนไขก่อนเปิด",
        );
        let lets = self.s.shell.lets_claude() == Some(true);
        let control = switch(on, name, means, lets)
            .on_press(move |s: &mut Screen, tx: &mut Tx| s.act(Action::LetClaude { on: !lets }, tx))
            .key("let-claude");
        let copy = col()
            .grow(1.)
            .w(0.)
            .gap(2.)
            .child(lines(name, on.ink))
            .child(lines(means, on.mute));
        let terms = parts::button(on, Kind::Plain, tr(on, "Read the terms", "อ่านเงื่อนไข"))
            .low()
            .on_press(|s: &mut Screen, tx: &mut Tx| s.act(Action::OpenLink { url: TERMS.into() }, tx))
            .build()
            .key("claude-terms");
        let why = self.s.shell.sign_in_refusal(CLAUDE);
        let why = why.map(|why| parts::why(on, "note-claude", &parts::honest(on.lang.text(why)), 0.));
        col()
            .w_full()
            .gap(10.)
            .child(row().w_full().gap(16.).items_center().child(copy).child(control))
            .child(row().child(terms))
            .children(why)
    }

    /// What the user can do about a plan: sign in or out, or give a key.
    fn plan_button(&self, plan: &Quota) -> Option<El> {
        let (s, on) = (self.s, self.on);
        let button = |name: &str| parts::button(on, Kind::Plain, name).low();
        match plan.id.as_str() {
            CODEX => {
                let item = s.shell.providers().iter().find(|item| item.name == CHATGPT)?;
                if s.shell.signing().is_some() {
                    return Some(
                        button(on.lang.text(words::CANCEL))
                            .on_press(|s: &mut Screen, tx: &mut Tx| s.act(Action::StopSignIn, tx))
                            .build()
                            .key("stop-sign-in"),
                    );
                }
                let provider = CHATGPT.to_owned();
                Some(if item.key == KeyState::Set {
                    button(on.lang.text(words::SIGN_OUT))
                        .off(s.shell.signs_out(CHATGPT))
                        .on_press(move |s: &mut Screen, tx: &mut Tx| {
                            let provider = provider.clone();
                            s.act(Action::SignOut { provider }, tx)
                        })
                        .build()
                        .key("sign-out")
                } else {
                    button(&on.lang.sign_in_to(&item.title))
                        .on_press(move |s: &mut Screen, tx: &mut Tx| {
                            let provider = provider.clone();
                            s.act(Action::SignIn { provider }, tx)
                        })
                        .build()
                        .key("sign-in")
                })
            }
            GO if plan.state == QuotaState::SignedOut => Some(
                button(tr(on, "Connect", "เชื่อมต่อ"))
                    .on_press(|s: &mut Screen, tx: &mut Tx| {
                        let set = s.shell.setup().is_some_and(|setup| setup.provider == GO_PROVIDER);
                        s.unfold(Some(if set { Step::Key } else { Step::Provider }), tx);
                        s.set_up.marked = Some(GO_PROVIDER.into());
                    })
                    .build()
                    .label(format!("{} · {}", tr(on, "Connect", "เชื่อมต่อ"), plan.title))
                    .key("connect-go"),
            ),
            _ => None,
        }
    }

    /// Below a plan: whose numbers these are and how old, or why there are none.
    fn plan_says(&self, plan: &Quota) -> String {
        let on = self.on;
        let mut says: Vec<String> = vec![];
        if plan.id == CODEX {
            if let Some(signing) = self.s.shell.signing() {
                says.push(self.waits_for(signing.page.is_some()).to_owned());
            } else if let Some(item) = self.s.shell.providers().iter().find(|item| item.name == CHATGPT) {
                says.push(match item.key {
                    KeyState::Set => tr(on, "Signed in to Waja.", "ล็อกอินใน Waja แล้ว").to_owned(),
                    _ => tr(on, "Sign in to use its models in Waja.", "ล็อกอินเพื่อใช้โมเดลในแผนนี้กับ Waja").to_owned(),
                });
            }
        }
        match plan.state {
            QuotaState::Ok => {
                let read = plan.read.map(|read| on.lang.read_ago(self.now() - read));
                let whose = match plan.id.as_str() {
                    CODEX => Some(tr(on, "From the account of the Codex CLI", "ตัวเลขตามบัญชีของ Codex CLI").to_owned()),
                    CLAUDE => Some(tr(on, "From the last work of an agent", "ตัวเลขจากงานล่าสุดของเอเจนต์").to_owned()),
                    _ => None,
                };
                let line: Vec<String> = whose.into_iter().chain(read).collect();
                says.push(line.join(" · "));
            }
            _ => says.push(self.why_not(plan)),
        }
        says.retain(|line| !line.is_empty());
        says.join("\n")
    }

    fn why_not(&self, plan: &Quota) -> String {
        let on = self.on;
        let known = match (plan.id.as_str(), plan.state) {
            // the switch tells it, also while what it does is not told yet
            (CLAUDE, QuotaState::Off) => "",
            (CLAUDE, _) if self.s.shell.lets_claude() == Some(false) => "",
            (CLAUDE, QuotaState::Missing) => tr(
                on,
                "Claude Code is not installed. Open a terminal and run",
                "ยังไม่ได้ติดตั้ง Claude Code เปิดเทอร์มินัลแล้วรัน",
            ),
            (CLAUDE, QuotaState::SignedOut) => tr(
                on,
                "Claude Code is not signed in. Open a terminal and run",
                "ยังไม่ได้ล็อกอิน Claude Code เปิดเทอร์มินัลแล้วรัน",
            ),
            (CODEX, QuotaState::Missing) => tr(
                on,
                "The quota can be read once the Codex CLI is installed and signed in with the same account.",
                "ดูโควต้าได้เมื่อติดตั้ง Codex CLI และล็อกอินด้วยบัญชีเดียวกัน",
            ),
            (CODEX, QuotaState::SignedOut) => tr(
                on,
                "The quota can be read once the Codex CLI is signed in with the same account.",
                "ดูโควต้าได้เมื่อล็อกอิน Codex CLI ด้วยบัญชีเดียวกัน",
            ),
            _ => {
                let why = plan.why.as_deref().unwrap_or_default();
                return on.lang.no_quota(why).unwrap_or_else(|| parts::honest(why));
            }
        };
        known.to_owned()
    }

    /// One stretch of a plan: how much of it is left, and when it begins anew. `again` is whether its numbers can
    /// be asked for.
    fn window(&self, window: &QuotaWindow, again: bool) -> El {
        let on = self.on;
        let name = on.lang.window_of(&window.name, window.minutes);
        let now = self.now();
        let resets = window.resets.map(|at| match at <= now && !again {
            true => tr(on, "Reset since", "รีเซ็ตแล้ว").to_owned(),
            false => on.lang.resets_in(at - now),
        });
        // the numbers are those of a stretch that is over
        let over = window.resets.is_some_and(|at| at <= now);
        let left = if over { 100 } else { window.left() };
        let little = !over && left <= LITTLE;
        let colour = if little { on.bad } else { on.ink };
        let bar = row()
            .key("bar")
            .h(6.)
            .radius(3.)
            .fill(look::toward(on.paper, on.ink, if self.dark { 0.2 } else { 0.12 }))
            .a11y_hidden()
            .children((left > 0 && !over).then(|| el().h(6.).radius(3.).fill(colour).grow(left as f32).w(0.)))
            .children((left < 100 && !over).then(|| el().h(6.).grow((100 - left) as f32).w(0.)));
        let says = if over { "–".to_owned() } else { on.lang.left(left) };
        let says = strong(says, colour);
        let resets = resets.map(|resets| small(resets, on.mute));
        let all = if self.narrow {
            let head = row()
                .w_full()
                .gap(8.)
                .child(small(name, on.ink).grow(1.).w(0.))
                .child(says);
            col().gap(6.).child(head).child(bar.w_full()).children(resets)
        } else {
            row()
                .gap(14.)
                .items_center()
                .child(small(name, on.ink).w(84.))
                .child(bar.grow(1.).w(0.))
                .child(says.w(84.))
                .child(el().w(172.).children(resets))
        };
        all.key(format!("window-{}", window.name)).w_full()
    }

    // ---- signing in as a step of the setup ----

    fn waits_for(&self, browser: bool) -> &'static str {
        if browser {
            tr(
                self.on,
                "Go on in the browser. Waja waits up to 15 minutes.",
                "ทำต่อในเบราว์เซอร์ Waja รอได้ 15 นาที",
            )
        } else {
            tr(self.on, "Opening the sign-in page", "กำลังเปิดหน้าล็อกอิน")
        }
    }

    fn refusal(&self, provider: &str) -> Option<El> {
        let why = self.s.shell.sign_in_refusal(provider)?;
        let why = parts::honest(&self.on.lang.not_signed_in(why));
        Some(parts::why(self.on, "note-sign-in", &why, 0.))
    }

    /// The step of the key, for a provider that takes a sign-in in its place.
    pub(in crate::views::setup) fn account(&self, is_done: bool, setup: &Setup) -> El {
        let (s, on) = (self.s, self.on);
        let lang = on.lang;
        let means = tr(
            on,
            "Waja uses the models of your plan, and what it uses counts against the quota of the plan. You can take this back in the settings of ChatGPT.",
            "Waja จะใช้โมเดลในแผนของคุณ และนับรวมในโควต้าของแผน ยกเลิกสิทธิ์ได้ทุกเมื่อในหน้าตั้งค่าของ ChatGPT",
        );
        let body = col().child(lines(means, on.mute));
        let provider = setup.provider.clone();
        if let Some(signing) = s.shell.signing() {
            let open = signing.page.clone().map(|url| {
                parts::button(on, Kind::Plain, tr(on, "Open the page again", "เปิดหน้านั้นอีกครั้ง"))
                    .on_press(move |s: &mut Screen, tx: &mut Tx| s.act(Action::OpenLink { url: url.clone() }, tx))
                    .build()
                    .key("open-sign-in")
            });
            let stop = parts::button(on, Kind::Plain, lang.text(words::CANCEL))
                .on_press(|s: &mut Screen, tx: &mut Tx| s.act(Action::StopSignIn, tx))
                .build()
                .key("stop-sign-in");
            return body
                .child(lines(self.waits_for(signing.page.is_some()), on.ink))
                .child(row().key("buttons").gap(10.).flex_wrap().children(open).child(stop));
        }
        let does = parts::button(on, Kind::First, lang.sign_in_to(self.set_title()))
            .off(s.shell.signs_out(&provider))
            .on_press({
                let provider = provider.clone();
                move |s: &mut Screen, tx: &mut Tx| {
                    let provider = provider.clone();
                    s.act(Action::SignIn { provider }, tx)
                }
            })
            .build()
            .key("sign-in");
        let out = is_done.then(|| {
            let provider = provider.clone();
            parts::button(on, Kind::Plain, lang.text(words::SIGN_OUT))
                .off(s.shell.signs_out(&provider))
                .on_press(move |s: &mut Screen, tx: &mut Tx| {
                    let provider = provider.clone();
                    s.act(Action::SignOut { provider }, tx)
                })
                .build()
                .key("sign-out")
        });
        let does = row().gap(10.).flex_wrap().child(does).children(out);
        body.children(self.refusal(&provider))
            .children(self.buttons(Step::Key, is_done, Some(does)))
    }

    /// The page of the maker, where the numbers are when they cannot be read here.
    fn usage_page(&self) -> El {
        let on = self.on;
        parts::button(
            on,
            Kind::Plain,
            tr(on, "Open the usage page of ChatGPT", "เปิดหน้า Usage ของ ChatGPT"),
        )
        .low()
        .on_press(|s: &mut Screen, tx: &mut Tx| s.act(Action::OpenLink { url: USAGE.into() }, tx))
        .build()
        .key("usage-page")
    }
}
