//! The short commands of `waja`: what each is called for, and what its answer changes.

use std::collections::BTreeMap;

use waja_protocol::{ChatItem, KeyState, Query, decode_query};

use super::{Quit, Shell};
use crate::chat::{Chat, Slot, Trouble};
use crate::event::{Effect, Page, Step, Way};
use crate::port::Call;
use crate::words;

/// How long to wait before a question that had no answer is asked again, at first and then.
const SOON: f64 = 5.0;
const LATER: f64 = 30.0;

/// What a command was called for.
#[derive(Debug)]
pub(super) enum Asked {
    Question(Question),
    /// The provider, its key or the model was changed.
    Provider,
    Key,
    Model,
    Trust {
        folder: String,
        on: bool,
        shown: Option<Slot>,
    },
    Rename {
        chat: String,
    },
    Delete {
        chat: String,
    },
}

impl Asked {
    /// The step of the setup that it was called for.
    fn step(&self) -> Option<Step> {
        match self {
            Asked::Provider => Some(Step::Provider),
            Asked::Key => Some(Step::Key),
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
        self.0.values().any(|asked| !matches!(asked, Asked::Question(_)))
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

    fn remove(&mut self, question: Question) {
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
        if self.quit != Quit::No {
            return;
        }
        let mut cwd = self.settings.folder.clone();
        let what = match question {
            Question::Setup => "setup".into(),
            Question::Chats => "chats".into(),
            Question::Providers => "providers".into(),
            Question::Models => "models".into(),
            Question::Past(slot) => match self.chat(slot).and_then(|chat| chat.id.as_ref()) {
                Some(id) => format!("chat {id}"),
                None => return,
            },
            Question::Folder(slot) => {
                if let Some(chat) = self.chat(slot) {
                    cwd = chat.cwd.clone();
                }
                "folder".into()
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
        let Some(asked) = self.calls.take(call) else { return };
        match asked {
            Asked::Question(_) if self.quit != Quit::No => {}
            Asked::Question(question) => {
                let known = result.and_then(|text| read(&text));
                match known.and_then(|answer| self.learn(question, call, answer, way)) {
                    Ok(()) => self.failed.remove(question),
                    Err(why) => self.not_told(question, why, way),
                }
            }
            Asked::Provider | Asked::Key | Asked::Model => {
                let sentence = !matches!(asked, Asked::Key); // in words, for a terminal
                let step = asked.step();
                match result.and_then(|text| if sentence { Ok(()) } else { done(&text) }) {
                    Ok(()) => {
                        self.settles = step;
                        self.changed(step != Some(Step::Model), way);
                    }
                    Err(why) => self.setup_note = step.map(|step| (step, why)),
                }
            }
            Asked::Trust { folder, on, shown } => match result.and_then(|text| done(&text)) {
                Ok(()) => {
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

    /// `waja` has another provider, key or model. A program keeps those it was started with, so each
    /// ends as soon as it has nothing to do and nothing runs in its terminals, and the next message
    /// starts one with the new ones.
    fn changed(&mut self, provider: bool, way: &mut Way) {
        for chat in &mut self.chats {
            chat.outdate(false);
        }
        self.ask(Question::Setup, way);
        if provider {
            self.models = None;
            self.calls.forget(Question::Models); // it would be the list of the last one
            self.failed.remove(Question::Models);
            if self.page == Page::Setup {
                self.ask(Question::Providers, way);
            }
        }
    }

    fn deleted(&mut self, id: &str, way: &mut Way) {
        self.list.retain(|item| item.id != id);
        if let Some(slot) = self.slot_of(id) {
            self.chats.retain(|chat| chat.slot != slot);
            self.shown = self.shown.filter(|shown| *shown != slot);
            self.island = self.island.filter(|island| *island != slot);
        }
        self.ask(Question::Chats, way);
    }

    /// Takes in the answer to a question that was asked under the number `call`.
    fn learn(&mut self, question: Question, call: u64, answer: Query, way: &mut Way) -> Result<(), String> {
        match (question, answer) {
            (Question::Setup, Query::Setup(setup)) => {
                // the page opens for a message, and when the app has just begun
                let first = self.setup.is_none();
                let can_ask = !setup.provider.is_empty() && !setup.url.is_empty() && setup.key != KeyState::Missing;
                self.setup = Some(setup);
                self.settles = None;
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
                let asks = self.models.is_none() && !self.calls.asks(Question::Models);
                if can_ask && self.page == Page::Setup && asks {
                    self.ask(Question::Models, way);
                }
            }
            (Question::Providers, Query::Providers(providers)) => self.providers = providers,
            (Question::Models, Query::Models(models)) => self.models = Some(models),
            (Question::Chats, Query::Chats(list)) => self.listed(list, call, way),
            (Question::Past(slot), Query::Chat(told)) => {
                if let Some(chat) = self.chat_mut(slot) {
                    chat.remember(told, way);
                }
            }
            (Question::Folder(slot), Query::Folder(folders)) => {
                if let Some(chat) = self.chat_mut(slot) {
                    chat.folders = folders;
                }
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
            _ => {
                self.failed.add(question, why, way.now);
                if question == Question::Setup {
                    self.settles = None;
                    if !std::mem::take(&mut self.held).is_empty() {
                        self.open_setup(way);
                    }
                }
            }
        }
    }

    fn listed(&mut self, mut list: Vec<ChatItem>, call: u64, way: &mut Way) {
        let mut free = vec![];
        for chat in &mut self.chats {
            let Some(item) = list.iter_mut().find(|item| Some(&item.id) == chat.id.as_ref()) else {
                continue;
            };
            chat.named(item.title.clone(), item.cwd.clone());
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
    }
}

/// An answer in JSON.
fn read(text: &str) -> Result<Query, String> {
    decode_query(text).map_err(|error| format!("{}: {error}", words::WAJA_NOT_UNDERSTOOD))
}

/// The answer of a command that changes something.
fn done(text: &str) -> Result<(), String> {
    match read(text)? {
        Query::Ok {} => Ok(()),
        _ => Err(words::WAJA_NOT_UNDERSTOOD.into()),
    }
}
