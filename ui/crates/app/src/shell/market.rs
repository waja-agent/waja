//! The apps as the app knows them: which there are, which are being connected, and what is set for each.

use std::collections::BTreeMap;

use waja_protocol::{AppDetail, AppItem, AppSet, AppState, Level, Query};

use super::Shell;
use super::commands::{Asked, Question, done, read};
use crate::event::{Effect, Way};
use crate::link;
use crate::port::{Call, ConnectApp};
use crate::words;

/// What was to be done with an app.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppOrder {
    Load,
    Refresh,
    Connect,
    Set,
    Disconnect,
}

/// The last that was not done with an app, until something is done with it again.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppRefusal {
    pub what: AppOrder,
    pub why: String,
}

/// An app that is being connected, for which the user may have to sign in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Connecting {
    call: u64,
    /// `None` for one at an address of the user.
    pub app: Option<String>,
    /// Where they sign in, once that is known.
    pub page: Option<String>,
}

/// What `waja` has told of the apps, and what goes on with them.
#[derive(Debug, Default)]
pub(super) struct Market {
    /// `None` until it was told once. A later question that fails leaves it.
    list: Option<Vec<AppItem>>,
    details: BTreeMap<String, AppDetail>,
    /// These are no calls of the shell: the user may leave one open for minutes, and nothing waits for it.
    connecting: Vec<Connecting>,
    refusals: BTreeMap<Option<String>, AppRefusal>,
    /// The app that was connected last, until somebody has shown it.
    connected: Option<String>,
    /// How often something was set.
    sets: u64,
}

impl Shell {
    /// `None` until `waja` has answered for the first time.
    pub fn apps(&self) -> Option<&[AppItem]> {
        self.market.list.as_deref()
    }

    pub fn app(&self, id: &str) -> Option<&AppItem> {
        self.apps()?.iter().find(|app| app.id == id)
    }

    pub fn app_detail(&self, id: &str) -> Option<&AppDetail> {
        self.market.details.get(id)
    }

    pub fn asks_apps(&self) -> bool {
        self.calls.asks(Question::Apps)
    }

    /// Why the apps are not told.
    pub fn no_apps(&self) -> Option<&str> {
        self.failed.why(Question::Apps)
    }

    /// Whether this app is being connected, or without one the app at an address of the user.
    pub fn connecting(&self, app: Option<&str>) -> Option<&Connecting> {
        self.market.connecting.iter().find(|one| one.app.as_deref() == app)
    }

    /// Whether the server of the app is asked for its tools.
    pub fn refreshes_app(&self, app: &str) -> bool {
        self.calls
            .any_app(|asked| matches!(asked, Asked::RefreshApp { id, .. } if id == app))
    }

    pub fn disconnects_app(&self, app: &str) -> bool {
        self.calls
            .any_app(|asked| matches!(asked, Asked::DisconnectApp { id } if id == app))
    }

    fn loads_app(&self, app: &str) -> bool {
        self.calls
            .any_app(|asked| matches!(asked, Asked::App { id } if id == app))
    }

    /// What was not done with this app, or without one with that at an address of the user.
    pub fn app_refusal(&self, app: Option<&str>) -> Option<&AppRefusal> {
        self.market.refusals.get(&app.map(str::to_owned))
    }

    /// The app that was connected last, for who shows it. It is told once.
    pub fn take_connected_app(&mut self) -> Option<String> {
        self.market.connected.take()
    }

    /// What is set for a tool, or without one for those that come later, as the user has chosen it by now.
    pub fn app_level(&self, id: &str, tool: Option<&str>) -> Option<Level> {
        let detail = self.app_detail(id)?;
        let told = match tool {
            Some(name) => detail.tools.iter().find(|tool| tool.name == name)?.level,
            None => detail.other,
        };
        let chosen = self.calls.app_sets(id).filter_map(|set| match tool {
            Some(name) => set.tools.get(name).copied(),
            None => set.other,
        });
        Some(chosen.last().unwrap_or(told))
    }

    /// Whether an agent has the app, as the user has chosen it by now.
    pub fn app_used_by(&self, id: &str, agent: &str) -> bool {
        let told = self
            .app(id)
            .is_some_and(|app| app.agents.iter().any(|one| one == agent));
        let chosen = self.calls.app_sets(id).filter_map(|set| set.agents.get(agent).copied());
        chosen.last().unwrap_or(told)
    }

    fn app_refused(&mut self, app: Option<String>, what: AppOrder, why: String) {
        self.market.refusals.insert(app, AppRefusal { what, why });
    }

    /// Whether something is known to be connected there, though it may not work.
    fn has_app(&self, id: &str) -> bool {
        self.app(id).is_some_and(|app| app.state != AppState::Off)
    }

    pub(super) fn load_app(&mut self, id: String, fresh: bool, way: &mut Way) {
        self.market.refusals.remove(&Some(id.clone()));
        if fresh && self.has_app(&id) && !self.refreshes_app(&id) && !self.disconnects_app(&id) {
            self.ask_app(id.clone(), way);
            let sets = self.market.sets;
            let what = Call::RefreshApp { id: id.clone() };
            self.call_anywhere(what, Asked::RefreshApp { id, sets }, way);
        } else {
            self.ask_app(id, way);
        }
    }

    fn ask_app(&mut self, id: String, way: &mut Way) {
        self.calls.forget_app(&id);
        let what = format!("app {id}");
        self.call_anywhere(Call::Query { what }, Asked::App { id }, way);
    }

    pub(super) fn connect_app(&mut self, order: ConnectApp, way: &mut Way) {
        let app = order.id.clone();
        let goes = app.as_deref().is_some_and(|id| self.disconnects_app(id));
        if goes || self.connecting(app.as_deref()).is_some() {
            return;
        }
        self.market.refusals.remove(&app);
        let (call, cwd) = (way.number(), self.settings.folder.clone());
        self.market.connecting.push(Connecting { call, app, page: None });
        way.effects.push(Effect::ConnectApp { call, order, cwd });
    }

    pub(super) fn stop_connect(&mut self, app: Option<&str>, way: &mut Way) {
        let connecting = &mut self.market.connecting;
        let gone = connecting.extract_if(.., |one| one.app.as_deref() == app);
        way.effects
            .extend(gone.map(|one| Effect::StopConnect { call: one.call }));
    }

    pub(super) fn stop_connects(&mut self, way: &mut Way) {
        let gone = self.market.connecting.drain(..);
        way.effects
            .extend(gone.map(|one| Effect::StopConnect { call: one.call }));
        self.stop_sign_in(way);
    }

    /// The server says where the user signs in.
    pub(super) fn visits(&mut self, call: u64, url: String, way: &mut Way) {
        let mut connecting = self.market.connecting.iter_mut();
        let Some(one) = connecting.find(|one| one.call == call) else {
            return;
        };
        if link::opens(&url) {
            one.page = Some(url.clone());
            way.effects.push(Effect::OpenLink(url));
        } else {
            let app = one.app.clone();
            self.stop_connect(app.as_deref(), way);
            self.app_refused(app, AppOrder::Connect, words::ODD_SIGN_IN.into());
        }
    }

    /// Whether this was the end of a connection. One that was given up is none any more.
    pub(super) fn app_connected(&mut self, call: u64, result: &Result<String, String>, way: &mut Way) -> bool {
        let connecting = &mut self.market.connecting;
        let Some(at) = connecting.iter().position(|one| one.call == call) else {
            return false;
        };
        let app = connecting.remove(at).app;
        match result.clone().and_then(|text| told(&text)) {
            Ok(detail) => {
                self.market.connected = Some(detail.item.id.clone());
                self.knows_app(detail);
            }
            Err(why) => self.app_refused(app, AppOrder::Connect, why),
        }
        self.ask(Question::Apps, way);
        true
    }

    pub(super) fn set_app(&mut self, id: String, set: AppSet, way: &mut Way) {
        self.market.refusals.remove(&Some(id.clone()));
        self.market.sets += 1;
        let asked = Asked::SetApp {
            id: id.clone(),
            set: set.clone(),
        };
        self.call_anywhere(Call::SetApp { id, set }, asked, way);
    }

    pub(super) fn disconnect_app(&mut self, id: String, way: &mut Way) {
        if self.disconnects_app(&id) {
            return;
        }
        self.stop_connect(Some(&id), way);
        self.market.refusals.remove(&Some(id.clone()));
        let what = Call::DisconnectApp { id: id.clone() };
        self.call_anywhere(what, Asked::DisconnectApp { id }, way);
    }

    /// Keeps all that was told of an app, which is newer than what is still to come.
    fn knows_app(&mut self, detail: AppDetail) {
        let id = detail.item.id.clone();
        self.calls.forget_app(&id);
        if let Some(list) = &mut self.market.list {
            match list.iter_mut().find(|app| app.id == id) {
                Some(app) => app.clone_from(&detail.item),
                None => list.push(detail.item.clone()), // so that its page can be shown at once
            }
        }
        self.market.details.insert(id, detail);
    }

    pub(super) fn app_told(&mut self, id: String, result: Result<String, String>) {
        match result.and_then(|text| told(&text)) {
            Ok(detail) => self.knows_app(detail),
            Err(why) => self.app_refused(Some(id), AppOrder::Load, why),
        }
    }

    pub(super) fn app_refreshed(&mut self, id: String, sets: u64, result: Result<String, String>, way: &mut Way) {
        match result.and_then(|text| told(&text)) {
            // it may have been read before that was set
            Ok(_) if sets != self.market.sets => self.ask_app(id, way),
            Ok(detail) => self.knows_app(detail),
            // what else went wrong matters more
            Err(_) if self.app_refusal(Some(&id)).is_some() => {}
            Err(why) => self.app_refused(Some(id), AppOrder::Refresh, why),
        }
    }

    pub(super) fn app_was_set(&mut self, id: String, set: &AppSet, result: Result<String, String>, way: &mut Way) {
        match result.and_then(|text| told(&text)) {
            Ok(detail) => self.knows_app(detail),
            Err(why) => {
                self.app_refused(Some(id.clone()), AppOrder::Set, why);
                if !self.loads_app(&id) {
                    self.ask_app(id, way); // it may have been set all the same
                }
            }
        }
        if !set.agents.is_empty() {
            self.ask(Question::Agents, way);
        }
    }

    pub(super) fn app_disconnected(&mut self, id: String, result: Result<String, String>, way: &mut Way) {
        match result.and_then(|text| done(&text)) {
            Ok(()) => {
                self.calls.forget_app(&id);
                self.market.details.remove(&id);
                if let Some(list) = &mut self.market.list {
                    list.retain(|app| app.id != id || app.builtin);
                    if let Some(app) = list.iter_mut().find(|app| app.id == id) {
                        (app.state, app.asks, app.why) = (AppState::Off, None, None);
                    }
                }
            }
            Err(why) => self.app_refused(Some(id), AppOrder::Disconnect, why),
        }
        self.ask(Question::Apps, way);
    }

    pub(super) fn learn_apps(&mut self, apps: Vec<AppItem>) {
        if self.market.list.is_none() && apps.iter().all(|app| app.state == AppState::Off) {
            self.settings.knows_apps = true; // nothing has changed for who has none
        }
        self.market.details.retain(|id, _| apps.iter().any(|app| app.id == *id));
        self.market.list = Some(apps);
    }
}

fn told(text: &str) -> Result<AppDetail, String> {
    match read(text)? {
        Query::App(detail) => Ok(*detail),
        _ => Err(words::WAJA_NOT_UNDERSTOOD.into()),
    }
}
