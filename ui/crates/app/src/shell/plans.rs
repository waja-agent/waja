//! The plans of the user as the app knows them: what is left of each, and the sign-in to a provider that takes
//! no key.

use waja_protocol::{Quota, QuotaState};

use super::Shell;
use super::commands::{Asked, Question, done};
use crate::event::{Effect, Way};
use crate::link;
use crate::port::{Call, ConnectApp};
use crate::words;

/// The plan of who is signed in to Claude Code. What it tells is off as long as no agent may work with that.
pub const CLAUDE: &str = "claude-code";

/// A provider that the user signs in to now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Signing {
    call: u64,
    pub provider: String,
    /// Where they sign in, once that is known.
    pub page: Option<String>,
}

#[derive(Debug, Default)]
pub(super) struct Plans {
    /// `None` until it was told once. A later question that fails leaves it.
    left: Option<Vec<Quota>>,
    /// It is no call of the shell: the user may leave it open for minutes, and nothing waits for it.
    signing: Option<Signing>,
    /// The provider that was not signed in to or out of last, or the program that was not switched, and why.
    refusal: Option<(String, String)>,
    /// What the user has said of Claude Code, until the plans are told anew.
    claude: Option<bool>,
}

impl Shell {
    /// What is left of each plan, as it was told last.
    pub fn quota(&self) -> Option<&[Quota]> {
        self.plans.left.as_deref()
    }

    pub fn reads_quota(&self) -> bool {
        self.calls.asks(Question::Quota)
    }

    /// Why nothing was told of the plans.
    pub fn no_quota(&self) -> Option<&str> {
        self.failed.why(Question::Quota)
    }

    pub fn signing(&self) -> Option<&Signing> {
        self.plans.signing.as_ref()
    }

    pub fn signs_out(&self, provider: &str) -> bool {
        self.calls
            .any_app(|asked| matches!(asked, Asked::SignOut { provider: one } if one == provider))
    }

    /// Whether agents may work with the Claude Code of the user. `None` until that was told.
    pub fn lets_claude(&self) -> Option<bool> {
        let plan = |plans: &[Quota]| plans.iter().find(|plan| plan.id == CLAUDE).map(|plan| plan.state);
        let told = self.quota().and_then(plan).map(|state| state != QuotaState::Off);
        self.plans.claude.or(told)
    }

    /// Why the user was not signed in to this provider, or out of it.
    pub fn sign_in_refusal(&self, provider: &str) -> Option<&str> {
        let refusal = self.plans.refusal.as_ref().filter(|(of, _)| of == provider);
        refusal.map(|(_, why)| why.as_str())
    }

    /// Whether the user signs in to this provider, in place of giving a key.
    pub fn takes_sign_in(&self, provider: &str) -> bool {
        self.providers.iter().any(|item| item.name == provider && item.sign_in)
    }

    /// Each plan is asked anew, unless that goes on already.
    pub(super) fn read_quota(&mut self, way: &mut Way) {
        if !self.reads_quota() {
            self.ask(Question::Quota, way);
        }
    }

    /// A key may be that of another plan now, whose numbers are not those that were told.
    pub(super) fn forget_quota(&mut self) {
        self.plans.left = None;
        self.calls.forget(Question::Quota);
        self.failed.remove(Question::Quota);
    }

    pub(super) fn learn_quota(&mut self, plans: Vec<Quota>) {
        self.plans.left = Some(plans);
        if !self.is_letting_claude() {
            self.plans.claude = None;
        }
    }

    fn is_letting_claude(&self) -> bool {
        self.calls.any_app(|asked| matches!(asked, Asked::LetClaude))
    }

    /// What was said last holds: one after another, as each is a command of its own.
    pub(super) fn let_claude(&mut self, on: bool, way: &mut Way) {
        if self.is_letting_claude() {
            return;
        }
        self.plans.refusal = None;
        self.plans.claude = Some(on);
        self.call_anywhere(Call::LetClaude { on }, Asked::LetClaude, way);
    }

    pub(super) fn claude_was_let(&mut self, result: Result<String, String>, way: &mut Way) {
        if let Err(why) = result.and_then(|text| done(&text)) {
            self.plans.refusal = Some((CLAUDE.into(), why));
            self.plans.claude = None;
        }
        self.ask(Question::Quota, way); // an answer to an older question tells of the time before
    }

    /// One sign-in at a time: a new one takes the place of what the user has left open.
    pub(super) fn sign_in(&mut self, provider: String, way: &mut Way) {
        if !self.takes_sign_in(&provider) || self.signs_out(&provider) {
            return;
        }
        self.stop_sign_in(way);
        self.plans.refusal = None;
        let (call, cwd) = (way.number(), self.settings.folder.clone());
        let order = ConnectApp {
            provider: Some(provider.clone()),
            ..Default::default()
        };
        self.plans.signing = Some(Signing {
            call,
            provider,
            page: None,
        });
        way.effects.push(Effect::ConnectApp { call, order, cwd });
    }

    pub(super) fn stop_sign_in(&mut self, way: &mut Way) {
        let gone = self.plans.signing.take();
        way.effects
            .extend(gone.map(|one| Effect::StopConnect { call: one.call }));
    }

    /// Whether this is the page of a sign-in. It is opened when it is one of the web.
    pub(super) fn account_page(&mut self, call: u64, url: &str, way: &mut Way) -> bool {
        let Some(signing) = self.plans.signing.as_mut().filter(|one| one.call == call) else {
            return false;
        };
        if link::opens(url) {
            signing.page = Some(url.to_owned());
            way.effects.push(Effect::OpenLink(url.to_owned()));
        } else {
            let provider = signing.provider.clone();
            self.stop_sign_in(way);
            self.plans.refusal = Some((provider, words::ODD_SIGN_IN.into()));
        }
        true
    }

    /// Whether this was the end of a sign-in. One that was given up is none any more.
    pub(super) fn account_told(&mut self, call: u64, result: &Result<String, String>, way: &mut Way) -> bool {
        let Some(signing) = self.plans.signing.take_if(|one| one.call == call) else {
            return false;
        };
        if let Err(why) = result.clone().and_then(|text| done(&text)) {
            self.plans.refusal = Some((signing.provider.clone(), why));
        }
        self.account_changed(&signing.provider, way);
        true
    }

    pub(super) fn sign_out(&mut self, provider: String, way: &mut Way) {
        if self.signs_out(&provider) {
            return;
        }
        self.stop_sign_in(way);
        self.plans.refusal = None;
        let what = Call::SignOut {
            provider: provider.clone(),
        };
        self.call_anywhere(what, Asked::SignOut { provider }, way);
    }

    pub(super) fn signed_out(&mut self, provider: String, result: Result<String, String>, way: &mut Way) {
        if let Err(why) = result.and_then(|text| done(&text)) {
            self.plans.refusal = Some((provider.clone(), why));
        }
        self.account_changed(&provider, way);
    }

    /// Whoever is signed in has other models. The programs of the chats need not begin anew: they look for the
    /// sign-in before each request.
    fn account_changed(&mut self, provider: &str, way: &mut Way) {
        if self.setup.as_ref().is_some_and(|setup| setup.provider == provider) {
            self.forget_models();
        }
        self.ask(Question::Setup, way);
        self.ask(Question::Providers, way);
    }
}
