//! The short commands of `waja`: what each is called for, and what its answer changes.

use std::collections::BTreeMap;

use waja_protocol::{AppSet, ChatItem, KeyState, Query, Setup, decode_query};

use super::{Quit, Shell};
use crate::address;
use crate::chat::{Chat, Slot, Trouble};
use crate::event::{Effect, Page, Step, Way};
use crate::port::{AgentOrder, Call, RoomEdit, Secret};
use crate::words;

/// How long to wait before a question that had no answer is asked again, at first and then.
const SOON: f64 = 5.0;
const LATER: f64 = 30.0;

/// What a command was called for.
#[derive(Debug)]
pub(super) enum Asked {
    Question(Question),
    /// The provider, its key or the model was changed.
    Provider {
        name: String,
        /// The address that it had, as far as `waja` shows it.
        old: String,
        /// The key for the new address. It waits here until that is set, and goes nowhere when it is not.
        key: Option<Secret>,
    },
    Key {
        provider: String,
        /// The address that the provider gets back when the key does not work, as the one that is set
        /// still belongs there. `None` when the address has not changed.
        back: Option<String>,
    },
    /// The address that a provider had, after the key for the new one did not work.
    Back,
    Model,
    Trust {
        folder: String,
        on: bool,
        shown: Option<Slot>,
    },
    Rename {
        chat: String,
    },
    Move {
        chat: String,
        folder: String,
    },
    Delete {
        chat: String,
    },
    SaveAgent {
        id: Option<String>,
    },
    Agent {
        id: String,
        what: AgentOrder,
    },
    Release {
        chat: String,
    },
    /// The change of a schedule: there is one at a time.
    Schedule,
    /// All that is known of an app. Several can be asked for at a time.
    App {
        id: String,
    },
    /// The tools of an app, once its server has told them again; and how much was set before that.
    RefreshApp {
        id: String,
        sets: u64,
    },
    SetApp {
        id: String,
        set: AppSet,
    },
    DisconnectApp {
        id: String,
    },
    SignOut {
        provider: String,
    },
    LetClaude,
    /// A package that is looked at: there is one at a time.
    Check,
    News,
    AddPackage,
    SaveSkill,
    RemoveSkill {
        name: String,
    },
    /// The last lines of a room, or those before the line `before`. Several rooms can be asked for at a time.
    Room {
        id: String,
        before: Option<u64>,
    },
    SaveRoom,
    DeleteRoom {
        id: String,
    },
    EditRoom {
        id: String,
        what: RoomEdit,
    },
}

impl Asked {
    /// Whether it only asks. Nobody waits for the answer when the app quits.
    fn is_question(&self) -> bool {
        matches!(
            self,
            Asked::Question(_)
                | Asked::App { .. }
                | Asked::RefreshApp { .. }
                | Asked::Check
                | Asked::News
                | Asked::Room { .. }
        )
    }

    /// The step of the setup that it was called for.
    fn step(&self) -> Option<Step> {
        match self {
            Asked::Provider { .. } | Asked::Back | Asked::Key { back: Some(_), .. } => Some(Step::Provider),
            Asked::Key { .. } => Some(Step::Key),
            Asked::Model => Some(Step::Model),
            _ => None,
        }
    }
}

/// A question that can be asked again. Only the last answer counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Question {
    Setup,
    Chats,
    Providers,
    Models,
    Past(Slot),
    Folder(Slot),
    /// What the last request of a chat held, and the text of one piece of it.
    Request(Slot),
    Piece(Slot, u64),
    Agents,
    /// The agent that was loaded last.
    Agent,
    Skills,
    Schedules,
    Apps,
    Library,
    /// The skill that was loaded last.
    Skill,
    Rooms,
    /// What is left of the plans.
    Quota,
    /// The permission rules.
    Rules,
}

/// The commands whose answer is still to come, by their numbers.
#[derive(Debug, Default)]
pub(super) struct Calls(BTreeMap<u64, Asked>);

impl Calls {
    /// Runs a command in the folder `cwd`.
    pub fn call(&mut self, what: Call, cwd: String, asked: Asked, way: &mut Way) {
        let call = way.number();
        self.0.insert(call, asked);
        way.effects.push(Effect::Call { call, what, cwd });
    }

    /// Asks a question as `waja query <what>`. An answer to the same one that is still to come does
    /// not count any more.
    pub fn ask(&mut self, question: Question, what: String, cwd: String, way: &mut Way) {
        self.forget(question);
        self.call(Call::Query { what }, cwd, Asked::Question(question), way);
    }

    /// An answer to this question that is still to come is an old one.
    pub fn forget(&mut self, question: Question) {
        self.0
            .retain(|_, asked| !matches!(asked, Asked::Question(other) if *other == question));
    }

    /// The command with this number has ended. `None` when its answer does not count.
    pub fn take(&mut self, call: u64) -> Option<Asked> {
        self.0.remove(&call)
    }

    /// Whether an answer to this question is still to come.
    pub fn asks(&self, question: Question) -> bool {
        let asks = |asked: &Asked| matches!(asked, Asked::Question(other) if *other == question);
        self.0.values().any(asks)
    }

    /// The step of the setup that a command changes now.
    pub fn sets(&self) -> Option<Step> {
        self.0.values().find_map(Asked::step)
    }

    /// Whether something is changed now.
    pub fn change(&self) -> bool {
        self.0.values().any(|asked| !asked.is_question())
    }

    /// Whether a short command gives a chat its name.
    pub fn names(&self, id: &str) -> bool {
        let names = |asked: &Asked| matches!(asked, Asked::Rename { chat } if chat == id);
        self.0.values().any(names)
    }

    /// Whether the trust in a folder of the chat is being taken back.
    pub fn distrusts(&self, chat: &Chat) -> bool {
        let distrusts =
            |asked: &Asked| matches!(asked, Asked::Trust { folder, on: false, .. } if chat.is_within(folder));
        self.0.values().any(distrusts)
    }

    /// Whether a command changes something of the chat that a program must not be begun beside: it would be
    /// in the way of the name, and might still find the trust.
    pub fn holds(&self, chat: &Chat) -> bool {
        let is = |changes: fn(&Calls, &str) -> bool| chat.id.as_deref().is_some_and(|id| changes(self, id));
        is(Calls::moves) || (is(Calls::names) && !chat.has_program()) || self.distrusts(chat)
    }

    pub fn moves(&self, id: &str) -> bool {
        self.0
            .values()
            .any(|asked| matches!(asked, Asked::Move { chat, .. } if chat == id))
    }

    pub fn renames(&self, id: &str) -> bool {
        let renames = |asked: &Asked| matches!(asked, Asked::Rename { chat } if chat == id);
        self.0.values().any(renames)
    }

    pub fn saves_agent(&self) -> bool {
        self.0.values().any(|asked| matches!(asked, Asked::SaveAgent { .. }))
    }

    /// Whether this is being done to an agent.
    pub fn orders_agent(&self, id: &str, order: &AgentOrder) -> bool {
        let orders = |asked: &Asked| matches!(asked, Asked::Agent { id: agent, what } if agent == id && what == order);
        self.0.values().any(orders)
    }

    pub fn releases(&self, id: &str) -> bool {
        let releases = |asked: &Asked| matches!(asked, Asked::Release { chat } if chat == id);
        self.0.values().any(releases)
    }

    /// Whether a command about an app is on its way that `is` one of these.
    pub fn any_app(&self, is: impl Fn(&Asked) -> bool) -> bool {
        self.0.values().any(is)
    }

    /// What is being set for an app, the oldest first.
    pub fn app_sets<'a>(&'a self, app: &'a str) -> impl Iterator<Item = &'a AppSet> {
        self.0.values().filter_map(move |asked| match asked {
            Asked::SetApp { id, set } if id == app => Some(set),
            _ => None,
        })
    }

    /// An answer about this app that is still to come is an old one.
    pub fn forget_app(&mut self, app: &str) {
        self.0
            .retain(|_, asked| !matches!(asked, Asked::App { id } if id == app));
    }

    /// What is still to come of the package that is looked at is not wanted any more.
    pub fn forget_check(&mut self) {
        self.0.retain(|_, asked| !matches!(asked, Asked::Check));
    }

    pub fn reads_room(&self, room: &str) -> bool {
        let reads = |asked: &Asked| matches!(asked, Asked::Room { id, .. } if id == room);
        self.0.values().any(reads)
    }

    /// The lines of this room that are still to come do not count.
    pub fn forget_room(&mut self, room: &str) {
        self.0
            .retain(|_, asked| !matches!(asked, Asked::Room { id, .. } if id == room));
    }

    pub fn saves_room(&self) -> bool {
        self.0.values().any(|asked| matches!(asked, Asked::SaveRoom))
    }

    /// The change of what a room has beside its form that is on its way.
    pub fn edits_room(&self) -> Option<&RoomEdit> {
        self.0.values().find_map(|asked| match asked {
            Asked::EditRoom { what, .. } => Some(what),
            _ => None,
        })
    }

    pub fn deletes_room(&self, room: &str) -> bool {
        let deletes = |asked: &Asked| matches!(asked, Asked::DeleteRoom { id } if id == room);
        self.0.values().any(deletes)
    }

    pub fn deletes(&self, id: &str) -> bool {
        let deletes = |asked: &Asked| matches!(asked, Asked::Delete { chat } if chat == id);
        self.0.values().any(deletes)
    }
}

/// The questions that had no answer, with the reason, until they have one.
#[derive(Debug, Default)]
pub(super) struct Failed(BTreeMap<Question, (String, f64)>);

impl Failed {
    fn add(&mut self, question: Question, why: String, now: f64) {
        let pause = if self.0.contains_key(&question) { LATER } else { SOON };
        self.0.insert(question, (why, now + pause));
    }

    pub fn remove(&mut self, question: Question) {
        self.0.remove(&question);
    }

    pub fn why(&self, question: Question) -> Option<&str> {
        self.0.get(&question).map(|(why, _)| why.as_str())
    }

    /// When the next one is due.
    pub fn until(&self) -> Option<f64> {
        let asked = [Question::Setup, Question::Chats].into_iter();
        let times = asked.filter_map(|question| self.0.get(&question).map(|(_, at)| *at));
        times.filter(|at| at.is_finite()).min_by(f64::total_cmp)
    }

    /// Those that nothing works without, when it is time to ask again. Each is given once: the next
    /// answer sets the next time.
    pub fn due(&mut self, now: f64) -> Vec<Question> {
        let asked = [Question::Setup, Question::Chats].into_iter().filter(|question| {
            let failed = self.0.get_mut(question).filter(|(_, at)| now >= *at);
            failed.map(|(_, at)| *at = f64::INFINITY).is_some()
        });
        asked.collect()
    }
}

impl Shell {
    /// Calls what belongs to no folder.
    pub(super) fn call_anywhere(&mut self, what: Call, asked: Asked, way: &mut Way) {
        let cwd = self.settings.folder.clone();
        self.calls.call(what, cwd, asked, way);
    }

    pub(super) fn ask(&mut self, question: Question, way: &mut Way) {
        if !matches!(self.quit, Quit::No | Quit::Leaving) {
            return;
        }
        let mut cwd = self.settings.folder.clone();
        let what = match question {
            Question::Setup => "setup".into(),
            Question::Chats => "chats".into(),
            Question::Providers => "providers".into(),
            Question::Models => "models".into(),
            Question::Agents => "agents".into(),
            Question::Agent => format!("agent {}", self.loaded_agent()),
            Question::Skills => "skills".into(),
            Question::Schedules => "schedules".into(),
            Question::Apps => "apps".into(),
            Question::Library => "library".into(),
            Question::Skill => format!("skill {}", self.loaded_skill()),
            Question::Rooms => "rooms".into(),
            Question::Quota => "quota".into(),
            Question::Rules => {
                let sent = self.settings.permissions.clone();
                self.calls.forget(question);
                return self
                    .calls
                    .call(Call::Rules { sent }, cwd, Asked::Question(question), way);
            }
            Question::Past(slot) => match self.chat(slot).and_then(|chat| chat.id.as_ref()) {
                Some(id) => match self.chat(slot).and_then(Chat::beginning) {
                    Some(at) => format!("chat {id} until={at}"),
                    None => format!("chat {id}"),
                },
                None => return,
            },
            Question::Folder(slot) => {
                if let Some(chat) = self.chat(slot) {
                    cwd = chat.cwd.clone();
                }
                "folder".into()
            }
            Question::Request(slot) | Question::Piece(slot, _) => {
                let Some(id) = self.chat(slot).and_then(|chat| chat.id.as_ref()) else {
                    return;
                };
                match question {
                    Question::Piece(_, at) => format!("context {id} {at}"),
                    _ => format!("context {id}"),
                }
            }
        };
        self.calls.ask(question, what, cwd, way);
    }

    /// Changes a setting of `waja`.
    pub(super) fn set(&mut self, what: Call, asked: Asked, way: &mut Way) {
        self.setup_note = None;
        self.call_anywhere(what, asked, way);
    }

    pub(super) fn open_setup(&mut self, way: &mut Way) {
        if self.page != Page::Setup {
            self.leads = self.missing().is_some();
        }
        self.page = Page::Setup;
        self.setup_note = None;
        way.effects.push(Effect::ShowWindow);
        self.ask(Question::Providers, way);
    }

    /// Tells why something was not done: in its chat, or in the list when it is not here.
    pub(super) fn tell(&mut self, slot: Option<Slot>, why: String) {
        match slot.and_then(|slot| self.chat_mut(slot)) {
            Some(chat) => chat.note = Some(why),
            None => self.list_note = Some(why),
        }
    }

    pub(super) fn called(&mut self, call: u64, result: Result<String, String>, way: &mut Way) {
        if self.app_connected(call, &result, way) || self.account_told(call, &result, way) {
            return;
        }
        let Some(asked) = self.calls.take(call) else { return };
        match asked {
            asked if asked.is_question() && !matches!(self.quit, Quit::No | Quit::Leaving) => {}
            Asked::Question(question) => {
                if question == Question::Agent {
                    self.agent_is_told();
                }
                let known = result.and_then(|text| read(&text));
                match known.and_then(|answer| self.learn(question, call, answer, way)) {
                    Ok(()) => self.failed.remove(question),
                    Err(why) => self.not_told(question, why, way),
                }
            }
            asked @ (Asked::Provider { .. } | Asked::Key { .. } | Asked::Back | Asked::Model) => {
                self.set_or_not(asked, result, way);
            }
            Asked::Trust { folder, on, shown } => match result.and_then(|text| done(&text)) {
                Ok(()) => {
                    match on {
                        true => _ = self.distrusted.remove(&folder),
                        false => _ = self.distrusted.insert(folder.clone()),
                    }
                    for chat in self.chats.iter_mut().filter(|chat| chat.is_within(&folder)) {
                        chat.outdate(!on);
                    }
                    if let Some(slot) = self.shown {
                        self.ask(Question::Folder(slot), way);
                    }
                }
                Err(why) => self.tell(shown, why),
            },
            Asked::Rename { chat } => match result.and_then(|text| done(&text)) {
                Ok(()) => self.ask(Question::Chats, way),
                Err(why) => self.tell(self.slot_of(&chat), why),
            },
            Asked::Move { chat, folder } => match result.and_then(|text| done(&text)) {
                Ok(()) => {
                    if let Some(item) = self.list.iter_mut().find(|item| item.id == chat) {
                        item.cwd = folder.clone();
                    }
                    if let Some(slot) = self.slot_of(&chat) {
                        let current = self.chat_mut(slot).expect("known slot");
                        current.cwd = folder;
                        current.folders.clear();
                        if current.reading_history() {
                            self.ask(Question::Past(slot), way);
                        }
                        self.ask(Question::Folder(slot), way);
                    }
                    self.ask(Question::Chats, way);
                }
                Err(why) => self.list_note = Some(why),
            },
            Asked::SaveAgent { id } => self.agent_saved(id, result, way),
            Asked::Agent { id, what } => self.agent_ordered(id, what, result, way),
            Asked::Release { chat } => self.released(chat, result, way),
            // one for an agent is answered with what was made
            Asked::Schedule => self.rescheduled(result.and_then(|text| read(&text)).map(drop), way),
            Asked::App { id } => self.app_told(id, result),
            Asked::RefreshApp { id, sets } => self.app_refreshed(id, sets, result, way),
            Asked::SetApp { id, set } => self.app_was_set(id, &set, result, way),
            Asked::DisconnectApp { id } => self.app_disconnected(id, result, way),
            Asked::SignOut { provider } => self.signed_out(provider, result, way),
            Asked::LetClaude => self.claude_was_let(result, way),
            Asked::Check => self.package_checked(result),
            Asked::News => self.news_told(result),
            Asked::AddPackage => self.package_added(result, way),
            Asked::SaveSkill => self.skill_saved(result, way),
            Asked::RemoveSkill { name } => self.skill_removed(&name, result, way),
            Asked::Room { id, before } => self.room_told(id, before, result),
            Asked::SaveRoom => self.room_saved(result, way),
            Asked::DeleteRoom { id } => self.room_deleted(id, result, way),
            Asked::EditRoom { id, what } => self.room_edited(id, what, result, way),
            Asked::Delete { chat } => match result.and_then(|text| done(&text)) {
                Ok(()) => self.deleted(&chat, way),
                Err(why) if why.starts_with(&format!("The chat {chat} is deleted, but")) => {
                    self.deleted(&chat, way);
                    self.list_note = Some(why);
                }
                Err(why) => {
                    let slot = self.slot_of(&chat);
                    self.tell(slot, why);
                    if let Some(slot) = slot
                        && self.chat_mut(slot).is_some_and(Chat::asks_for_its_past)
                    {
                        self.ask(Question::Past(slot), way); // it stays, so it matters again
                    }
                }
            },
        }
    }

    /// What comes of a command that changes the setup. One that failed may have done it all the same, as
    /// when it took too long, so the setup is looked at in any case.
    fn set_or_not(&mut self, asked: Asked, result: Result<String, String>, way: &mut Way) {
        let sentence = !matches!(asked, Asked::Key { .. }); // in words, for a terminal
        let step = asked.step();
        let result = result.and_then(|text| if sentence { Ok(()) } else { done(&text) });
        self.fresh = false;
        let Err(why) = result else {
            match asked {
                Asked::Provider {
                    name,
                    old,
                    key: Some(key),
                } => {
                    let provider = name.clone();
                    let back = Some(old);
                    let asked = Asked::Key { provider, back };
                    self.call_anywhere(Call::Key { provider: name, key }, asked, way);
                    return; // nobody looks before that is done
                }
                Asked::Key { provider, .. } => drop(self.strange.remove(&provider)),
                _ => {}
            }
            // the address is back, and why it had to be is still to be seen
            self.settles = step.filter(|_| self.setup_note.is_none());
            self.changed(step != Some(Step::Model), way);
            return;
        };
        // one that gave no reason may have kept the new key, which must not go to the old place either
        let has_failed = ![words::WAJA_TOO_SLOW, words::WAJA_SAID_NOTHING].contains(&why.as_str());
        if self.setup_note.is_none() {
            self.setup_note = step.map(|step| (step, why));
        }
        match asked {
            Asked::Key {
                provider,
                back: Some(url),
            } if has_failed && !url.is_empty() => {
                self.call_anywhere(Call::Provider { name: provider, url }, Asked::Back, way);
            }
            _ => self.changed(step != Some(Step::Model), way),
        }
    }

    /// `waja` has another provider, key or model. A program keeps those it was started with, so each
    /// ends as soon as it has nothing to do and nothing runs in its terminals, and the next message
    /// starts one with the new ones.
    fn changed(&mut self, provider: bool, way: &mut Way) {
        for chat in &mut self.chats {
            chat.outdate(false);
        }
        self.ask(Question::Setup, way);
        if provider {
            self.forget_models();
            self.forget_quota();
            if self.page == Page::Setup {
                self.ask(Question::Providers, way);
            }
        }
    }

    /// What was or will be told of the models is no longer about the provider that is set.
    pub(super) fn forget_models(&mut self) {
        self.compose.inference = Default::default();
        for chat in &mut self.chats {
            chat.compose.inference = Default::default();
        }
        self.models = None;
        self.windows.clear();
        self.calls.forget(Question::Models);
        self.failed.remove(Question::Models);
    }

    fn deleted(&mut self, id: &str, way: &mut Way) {
        self.list.retain(|item| item.id != id);
        self.schedules_end(|plan| plan.chat == id, way);
        if let Some(slot) = self.slot_of(id) {
            self.chats.retain(|chat| chat.slot != slot);
            self.shown = self.shown.filter(|shown| *shown != slot);
            self.island = self.island.filter(|island| *island != slot);
        }
        self.chats.retain(|chat| chat.parent.as_deref() != Some(id)); // they went with it
        self.ask(Question::Chats, way);
    }

    /// Takes in the answer to a question that was asked under the number `call`.
    fn learn(&mut self, question: Question, call: u64, answer: Query, way: &mut Way) -> Result<(), String> {
        match (question, answer) {
            (Question::Setup, Query::Setup(setup)) => {
                // the page opens for a message, and when the app has just begun
                let first = !std::mem::replace(&mut self.told, true);
                let is = |setup: &Setup| (setup.provider.clone(), setup.url.clone(), setup.key);
                if self.setup.as_ref().map(is) != Some(is(&setup)) {
                    self.forget_models(); // they are those of another one
                }
                // a key that is not there goes nowhere, and one may go where it was given for
                let place = address::origin(&setup.url);
                let has_key = !matches!(setup.key, KeyState::Missing | KeyState::NotNeeded);
                let is_home = self.strange.get(&setup.provider).is_some_and(|from| *from == place);
                if self.calls.sets().is_none() && (!has_key || is_home) {
                    self.strange.remove(&setup.provider);
                }
                let can_ask = !setup.provider.is_empty()
                    && !setup.url.is_empty()
                    && setup.key != KeyState::Missing
                    && !self.strange.contains_key(&setup.provider);
                self.setup = Some(setup);
                (self.settles, self.fresh) = (None, true);
                let held = std::mem::take(&mut self.held);
                if self.missing().is_none() {
                    if std::mem::take(&mut self.leads) && self.page == Page::Setup {
                        self.page = Page::Chat; // where they were on their way to
                    }
                    for field in held {
                        self.send_text(field, way);
                    }
                } else if (first && self.page != Page::Setup) || !held.is_empty() {
                    self.open_setup(way);
                } else {
                    self.leads |= first;
                }
                // the field for a message shows what the provider is called
                let named = |setup: &Setup| self.providers.iter().any(|item| item.name == setup.provider);
                let nameless = self
                    .setup
                    .as_ref()
                    .is_some_and(|setup| !setup.provider.is_empty() && !named(setup));
                if first && nameless && !self.calls.asks(Question::Providers) {
                    self.ask(Question::Providers, way);
                }
                let asks = self.models.is_none() && !self.calls.asks(Question::Models);
                if can_ask && self.page == Page::Setup && asks {
                    self.ask(Question::Models, way);
                }
            }
            (Question::Providers, Query::Providers(providers)) => self.providers = providers,
            (Question::Schedules, Query::Schedules(all)) => self.learn_schedules(all),
            (Question::Apps, Query::Apps(apps)) => self.learn_apps(apps),
            (Question::Library, Query::Library(items)) => self.learn_library(items, way),
            (Question::Skill, Query::Skill(skill)) => self.learn_skill(*skill),
            (Question::Rooms, Query::Rooms(rooms)) => self.learn_rooms(rooms, way),
            (Question::Quota, Query::Quota(plans)) => self.learn_quota(plans),
            (Question::Rules, Query::Permissions(files)) => self.rules = Some(files),
            (Question::Models, Query::Models(models, windows)) => {
                self.models = Some(models);
                self.windows = windows;
            }
            (Question::Chats, Query::Chats(list)) => self.listed(list, call, way),
            (Question::Past(slot), Query::Chat(told)) => {
                if let Some(chat) = self.chat_mut(slot) {
                    chat.remember(told, way);
                }
            }
            (Question::Request(slot), Query::Context(_, pieces)) => {
                if let Some(chat) = self.chat_mut(slot) {
                    chat.request.told(Ok(pieces));
                }
            }
            (Question::Piece(slot, at), Query::Piece(piece)) => {
                if let Some(chat) = self.chat_mut(slot) {
                    chat.request.told_text(at, Ok(piece));
                }
            }
            (Question::Folder(slot), Query::Folder(folders)) => {
                if let Some(chat) = self.chat_mut(slot) {
                    chat.folders = folders;
                }
            }
            (question @ (Question::Agents | Question::Agent | Question::Skills), answer) => {
                self.learn_agents(question, answer)?;
            }
            _ => return Err(words::WAJA_NOT_UNDERSTOOD.into()),
        }
        Ok(())
    }

    fn not_told(&mut self, question: Question, why: String, way: &mut Way) {
        match question {
            Question::Past(slot) => {
                if let Some(chat) = self.chat_mut(slot) {
                    chat.not_told(why);
                }
            }
            Question::Folder(slot) => {
                if let Some(chat) = self.chat_mut(slot) {
                    chat.note = Some(why);
                }
            }
            Question::Request(slot) => {
                if let Some(chat) = self.chat_mut(slot) {
                    chat.request.told(Err(why));
                }
            }
            Question::Piece(slot, at) => {
                if let Some(chat) = self.chat_mut(slot) {
                    chat.request.told_text(at, Err(why));
                }
            }
            _ => {
                self.failed.add(question, why, way.now);
                if question == Question::Setup {
                    self.settles = None;
                    if !self.fresh {
                        self.setup = None; // it is another one by now, and nobody knows which
                    }
                    // at the first start nobody has asked for anything yet, so they are told unasked, once
                    let silent = !self.told && !std::mem::replace(&mut self.complained, true);
                    if !std::mem::take(&mut self.held).is_empty() || silent {
                        self.open_setup(way);
                        self.leads |= silent; // it goes again when nothing is missing after all
                    }
                }
            }
        }
    }

    fn listed(&mut self, mut list: Vec<ChatItem>, call: u64, way: &mut Way) {
        for item in &mut list {
            item.open &= !self.is_free(item);
        }
        let mut free = vec![];
        for chat in &mut self.chats {
            let Some(item) = list.iter_mut().find(|item| Some(&item.id) == chat.id.as_ref()) else {
                continue;
            };
            chat.named(item.title.clone(), item.cwd.clone());
            chat.agent = item.agent.clone();
            if chat.held(call) {
                item.open = false; // by the app itself, as far as the list can tell
            } else if item.open {
                chat.trouble = Some(Trouble::OpenElsewhere);
            } else if chat.trouble == Some(Trouble::OpenElsewhere) {
                chat.trouble = None;
                chat.forget_its_past(); // something may have been said there
                free.push(chat.slot);
            }
        }
        for slot in free {
            if self.chat_mut(slot).is_some_and(Chat::asks_for_its_past) {
                self.ask(Question::Past(slot), way);
            }
        }
        self.list = list;
        self.threads_told();
        self.name_members();
    }
}

/// An answer in JSON.
pub(super) fn read(text: &str) -> Result<Query, String> {
    decode_query(text).map_err(|error| format!("{}: {error}", words::WAJA_NOT_UNDERSTOOD))
}

/// The answer of a command that changes something.
pub(super) fn done(text: &str) -> Result<(), String> {
    match read(text)? {
        Query::Ok {} => Ok(()),
        _ => Err(words::WAJA_NOT_UNDERSTOOD.into()),
    }
}
