//! The state of the app and the rules for it. Everything that happens goes into [`Shell::on`], which
//! changes the state and gives what is to be done. It starts no program, reads no clock and knows no
//! screen: the screens read it, and the program that hosts them does what it asks for.

mod agents;
mod commands;
mod fields;
mod held;
mod library;
mod market;
mod plans;
mod rooms;
mod rules;
mod schedules;
mod threads;

use std::collections::{BTreeMap, BTreeSet};

use waja_protocol::{ChatItem, FromWaja, KeyState, PermissionMode, ProviderItem, RuleFile, Setup};

use crate::address;
use crate::chat::{Chat, From, Slot, Trouble, Work};
use crate::event::Way;
pub use crate::event::{Action, Effect, Event, Page, Step, ThreadFrom};
use crate::link;
use crate::port::{Call, Incoming, Secret, Tie};
use crate::program::Then;
use crate::words;
pub use agents::Refusal;
use commands::{Asked, Calls, Failed, Question};
use fields::Field;
pub use library::{Added, Check, Wanted};
pub use market::{AppOrder, AppRefusal, Connecting};
pub use plans::{CLAUDE, Signing};
pub use rooms::{RoomRefusal, RoomView};
use schedules::Scheduled;
pub use schedules::Whose;
pub use threads::{Stands, ThreadView};
use waja_protocol::keeper::{Held, KeeperSettings, Rights};

/// The first number the app gives. Smaller ones are those of the questions of `waja`: what it
/// refuses comes back with the number of either.
const FIRST: u64 = 1_000_000;
/// How long a chat that the user wants to see waits for the id of another one. A program says it at
/// once, unless it hangs.
const SAYS_ITS_ID: f64 = 3.0;
/// How long the app waits to hear what is to be done at a time before it quits without that.
const TELLS_SCHEDULES: f64 = 1.0;
/// The most characters of a title, as `waja` has it.
const TITLE: usize = 80;

/// What the app keeps itself. The program that hosts it stores it: see [`Effect::Keep`]. A key is never
/// among it.
#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub language: crate::language::Language,
    /// The folder of a new chat, and of every command that belongs to no chat.
    pub folder: String,
    /// Whether `waja` asks before every step, not only before one that may change something.
    pub every: bool,
    /// Whether the user agreed that Full access covers every command and file. It never grants Auto anything.
    pub allow_all_full_access: bool,
    /// User-selected percentage. None uses the core default or configuration.
    pub compact_at: Option<u8>,
    /// How hard a model is to think, by `provider/model`, as the user last chose it. A new chat goes on with it.
    pub efforts: BTreeMap<String, String>,
    pub permissions: waja_protocol::Permissions,
    pub background: Background,
    /// Whether the user knows that Waja asks before the tools of apps are used. It did not always do so.
    pub knows_apps: bool,
    /// Whether the user has confirmed the folder. It was made then; before, it may not be there.
    pub made: bool,
}

/// How hard a model can be asked to think. Without one of them that is left to the model.
pub const EFFORTS: [&str; 4] = ["low", "medium", "high", "xhigh"];

/// Settings that the program with the app could not read, or not all of them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unread {
    /// Where they are now.
    pub file: String,
    /// Whether that is still the file of the settings. Nothing may be written there then.
    pub stays: bool,
}

/// What becomes of the work when the user quits.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Leave {
    /// They are asked each time.
    #[default]
    Ask,
    Keep,
    Stop,
}

/// How the work goes on when the app is gone, on a computer where there is a keeper.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Background {
    pub leave: Leave,
    /// Whether the user knows that what is to be done at a time is done without the app too.
    pub told: bool,
    pub keeper: KeeperSettings,
}

impl Settings {
    pub fn all_for(&self, mode: PermissionMode) -> bool {
        mode == PermissionMode::Bypass
            && self.allow_all_full_access
            && !self.every
            && self.permissions.can_allow_all_commands()
            && self.permissions.enabled(mode)
    }

    /// The user chose one of the modes. It takes the place of every other choice about asking, and Full
    /// access covers everything that no rule of the settings holds back.
    fn choose(&mut self, mode: PermissionMode) {
        self.every = false;
        self.permissions.mode = mode;
        if mode == PermissionMode::Bypass {
            self.allow_all_full_access = self.permissions.can_allow_all_commands();
        }
    }

    /// What a chat may do that is opened now.
    pub fn rights(&self) -> Rights {
        let mut permissions = self.permissions.clone();
        self.apply_mode(&mut permissions);
        Rights {
            every: self.every,
            permissions,
        }
    }

    /// Only the resolved grant crosses the pipe. Queued messages capture it at submission.
    fn apply_mode(&self, policy: &mut waja_protocol::Permissions) {
        policy.mode = self.permissions.mode;
        policy.allow_all_commands = self.all_for(policy.mode);
        policy.deny_prompts = self.permissions.deny_prompts;
    }
}

/// Names of providers, and for each the place that its key was given for: see [`address::origin`].
pub type Places = BTreeMap<String, String>;

/// Why nothing can be sent to a chat.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Closed {
    /// Another program has it.
    Elsewhere,
    /// Its program ends, for the user to go on with it in a terminal.
    ToTerminal,
    /// It is about to be deleted.
    Deleted,
    Moving,
    /// Its agent is deleted.
    AgentGone,
    /// The files of its agent cannot be used.
    AgentBroken,
}

/// That the user wants to quit.
#[derive(Clone, Copy, Debug)]
struct Leaves {
    since: f64,
    /// To begin again as another version.
    updates: bool,
    /// Whether they hear of the schedules that go on.
    tells: bool,
}

#[derive(Debug, PartialEq)]
enum Quit {
    No,
    /// Every chat was told to close.
    Closing,
    /// The keeper goes on with the chats, once it has all that the user sent.
    Leaving,
    Done,
}

#[derive(Debug)]
pub struct Shell {
    settings: Settings,
    /// Only the latest selection may change the saved mode when its reply arrives.
    pending_access: Option<u64>,
    /// The full path of the program, for the user to run it in a terminal.
    waja: String,
    /// The next number of a chat, a message or a command.
    next: u64,
    chats: Vec<Chat>,
    page: Page,
    /// The chat in the window.
    shown: Option<Slot>,
    /// A saved chat that the user wants to see, as soon as it is clear that it is not the one of a
    /// program that has not said its id yet; and since when.
    wanted: Option<(String, f64)>,
    /// The chat that had the last order from the island, or that its text was begun for.
    island: Option<Slot>,
    /// What was typed in the island.
    island_draft: String,
    /// What was typed in the window while there is no chat for it.
    draft: String,
    compose: waja_protocol::Compose,
    /// The fields whose text goes out once `waja` says that it is ready.
    held: Vec<Field>,
    list: Vec<ChatItem>,
    /// An idle session must release its lock before changing folders.
    relocating: Option<(String, String)>,
    /// Why something was not done with a chat that is only in the list.
    list_note: Option<String>,
    setup: Option<Setup>,
    /// Whether it was ever told, and whether it was told since the last change.
    told: bool,
    fresh: bool,
    /// The providers whose address was changed while nobody has said yet that their key may go there, and
    /// the place that it was given for. No program starts that could carry it.
    strange: Places,
    providers: Vec<ProviderItem>,
    /// `None` until they were told for the provider as it is now.
    models: Option<Vec<String>>,
    windows: BTreeMap<String, u64>,
    /// Why a step of the setup was not done.
    setup_note: Option<(Step, String)>,
    /// The folder that is being made, for the settings.
    makes: Option<String>,
    /// The step that was changed last, until `waja` has told how it is set since then.
    settles: Option<Step>,
    /// Whether the page of the setup came for something that is missing. It goes again when nothing is.
    leads: bool,
    lasting: agents::Lasting,
    market: market::Market,
    plans: plans::Plans,
    unread: Option<Unread>,
    /// The files with permission rules, `None` until they were told once.
    rules: Option<Vec<RuleFile>>,
    library: library::Library,
    rooms: rooms::Rooms,
    threads: threads::Threads,
    tie: Tie,
    /// Whether there is a keeper in this build: it was told how the app stands to it.
    was_tied: bool,
    /// What the keeper holds and the app has not taken over yet.
    others: Vec<Held>,
    /// How much is to be done at a time, as far as it was asked for before the app quits.
    scheduled: Scheduled,
    /// The folders whose trust was taken back since the app is there. A program that the keeper holds may
    /// have begun before that.
    distrusted: BTreeSet<String>,
    calls: Calls,
    failed: Failed,
    /// Whether the user was told that nobody knows how `waja` is set.
    complained: bool,
    /// The user wants to quit, since then. They may be asked about it, as soon as it is known what runs.
    asks_quit: Option<Leaves>,
    quit: Quit,
}

impl Shell {
    /// `waja` is the full path of the program.
    pub fn new(settings: Settings, waja: String) -> Shell {
        Shell {
            settings,
            pending_access: None,
            waja,
            next: FIRST,
            chats: vec![],
            page: Page::Chat,
            shown: None,
            wanted: None,
            island: None,
            island_draft: String::new(),
            draft: String::new(),
            compose: Default::default(),
            held: vec![],
            list: vec![],
            relocating: None,
            list_note: None,
            setup: None,
            told: false,
            fresh: true,
            strange: Places::new(),
            providers: vec![],
            models: None,
            windows: BTreeMap::new(),
            setup_note: None,
            makes: None,
            settles: None,
            leads: false,
            lasting: Default::default(),
            market: Default::default(),
            plans: Default::default(),
            unread: None,
            rules: None,
            library: Default::default(),
            rooms: Default::default(),
            threads: Default::default(),
            tie: Tie::Alone,
            was_tied: false,
            others: vec![],
            scheduled: Scheduled::default(),
            distrusted: BTreeSet::new(),
            calls: Calls::default(),
            failed: Failed::default(),
            complained: false,
            asks_quit: None,
            quit: Quit::No,
        }
    }

    /// With what [`Effect::KeepPlaces`] gave the last time.
    pub fn with_places(mut self, places: Places) -> Shell {
        self.strange = places;
        self
    }

    /// With what was not read of the settings.
    pub fn with_unread(mut self, unread: Option<Unread>) -> Shell {
        self.unread = unread;
        self
    }

    // ---- what the screens read ----

    pub fn unread(&self) -> Option<&Unread> {
        self.unread.as_ref()
    }

    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    /// New messages can use a different mode while an earlier turn finishes.
    pub fn permissions_locked(&self) -> bool {
        self.ends()
    }

    /// The chats that were begun or shown since the app is there.
    pub fn chats(&self) -> &[Chat] {
        &self.chats
    }

    pub fn chat(&self, slot: Slot) -> Option<&Chat> {
        self.chats.iter().find(|chat| chat.slot == slot)
    }

    pub fn page(&self) -> Page {
        self.page
    }

    /// The chat in the window.
    pub fn shown(&self) -> Option<Slot> {
        self.shown
    }

    /// The chat a message from the island goes to: the last one that had an order from there, for as
    /// long as it is in use, or as something is typed for it. With `None` a new one begins.
    pub fn island_chat(&self, now: f64) -> Option<Slot> {
        let chat = self.chat(self.island?)?;
        let shut = self.leaves(chat) || self.agent_closes(chat).is_some();
        let here = chat.trouble != Some(Trouble::OpenElsewhere) && !shut;
        let stays = chat.in_use(now) || !self.island_draft.trim().is_empty();
        (here && stays).then_some(chat.slot)
    }

    pub fn can_compact(&self, slot: Slot) -> bool {
        self.ready_for_request(Some(slot))
            && self.chat(slot).is_some_and(|chat| {
                chat.id.is_some()
                    && !chat.works()
                    && !chat.broken
                    && matches!(
                        chat.items.last(),
                        Some(crate::chat::Item::Assistant { whole: true, .. })
                    )
            })
    }

    /// Whether what a turn did to files can be taken back now, or done again.
    pub fn can_undo(&self, slot: Slot) -> bool {
        let free = |chat: &Chat| chat.can_undo() && !self.calls.holds(chat);
        self.writable(slot) && !self.is_unsure() && self.chat(slot).is_some_and(free)
    }

    /// Whether a message can be sent to the chat.
    pub fn writable(&self, slot: Slot) -> bool {
        self.chat(slot).is_some() && self.closed(slot).is_none()
    }

    /// Why no message can be sent to the chat, if that is so.
    pub fn closed(&self, slot: Slot) -> Option<Closed> {
        let chat = self.chat(slot)?;
        if chat.id.as_deref().is_some_and(|id| self.moving(id)) {
            Some(Closed::Moving)
        } else if self.leaves(chat) {
            Some(Closed::Deleted)
        } else if chat.closes_for(Then::Copy) {
            Some(Closed::ToTerminal)
        } else if chat.trouble == Some(Trouble::OpenElsewhere) {
            Some(Closed::Elsewhere)
        } else {
            self.agent_closes(chat)
        }
    }

    /// Whether the chat is about to be deleted. It takes no text meanwhile.
    pub fn is_being_deleted(&self, slot: Slot) -> bool {
        self.chat(slot).is_some_and(|chat| self.leaves(chat))
    }

    /// What was typed in the window for the chat; without one, for a chat that is not there yet.
    pub fn draft(&self, slot: Option<Slot>) -> &str {
        match slot {
            Some(slot) => self.chat(slot).map_or("", |chat| &chat.draft),
            None => &self.draft,
        }
    }

    pub(crate) fn has_unsent_input(&self) -> bool {
        !self.draft.is_empty()
            || self.has_room_draft()
            || !self.island_draft.is_empty()
            || !self.compose.files.is_empty()
            || self
                .chats
                .iter()
                .any(|c| !c.draft.is_empty() || !c.compose.files.is_empty())
    }

    /// What was typed in the island, for [`island_chat`](Shell::island_chat).
    pub fn island_draft(&self) -> &str {
        &self.island_draft
    }

    /// The chats that have something in them and are not in the list, the latest first: new ones,
    /// and those whose program did not start. They are shown by their slots.
    pub fn unlisted(&self) -> Vec<&Chat> {
        let listed = |chat: &Chat| self.list.iter().any(|item| Some(&item.id) == chat.id.as_ref());
        let empty = |chat: &Chat| chat.is_blank() && chat.draft.trim().is_empty() && chat.compose.files.is_empty();
        let chats = self.chats.iter().rev();
        chats
            .filter(|chat| !listed(chat) && !empty(chat) && !chat.is_apart())
            .collect()
    }

    /// The saved chats, the latest first. `open` says that another program has it, not the app.
    pub fn list(&self) -> &[ChatItem] {
        &self.list
    }

    /// What went wrong with the list, or with a chat that is only there.
    pub fn list_note(&self) -> Option<&str> {
        let note = self.list_note.as_deref();
        note.or_else(|| self.failed.why(Question::Chats))
    }

    /// What `waja` is set to; `None` until it was told.
    pub fn setup(&self) -> Option<&Setup> {
        self.setup.as_ref()
    }

    pub fn providers(&self) -> &[ProviderItem] {
        &self.providers
    }

    pub(crate) fn window(&self, sample: &waja_protocol::Sample) -> Option<u64> {
        self.setup().filter(|setup| setup.provider == sample.provider)?;
        self.windows.get(&sample.model).copied()
    }
    /// The models of the provider. Empty until they were told.
    pub fn models(&self) -> &[String] {
        self.models.as_deref().unwrap_or_default()
    }

    /// What went wrong with the setup, or with asking for what it needs.
    pub fn setup_note(&self) -> Option<&str> {
        let questions = [Question::Setup, Question::Providers, Question::Models];
        let note = self.setup_note.as_ref().map(|(_, why)| why.as_str());
        note.or_else(|| questions.iter().find_map(|question| self.failed.why(*question)))
    }

    /// Why this step of the setup was not done.
    pub fn wrong(&self, step: Step) -> Option<&str> {
        let note = self.setup_note.as_ref().filter(|(of, _)| *of == step);
        let providers = || self.failed.why(Question::Providers).filter(|_| step == Step::Provider);
        note.map(|(_, why)| why.as_str()).or_else(providers)
    }

    /// Why the provider does not tell its models.
    pub fn no_models(&self) -> Option<&str> {
        self.failed.why(Question::Models)
    }

    /// Whether the provider does not take the key, as far as its answer says so.
    pub fn refuses_key(&self) -> bool {
        let says = |status: &str| self.no_models().is_some_and(|why| why.contains(status));
        // a sign-in that has ended is told in words
        says(" answered 401") || says(" answered 403") || says("Sign in again")
    }

    /// Whether the setup was told since the last change.
    pub fn knows_setup(&self) -> bool {
        self.fresh && self.setup.is_some()
    }

    /// The place that the key of a provider was given for, and the one it would go to when the provider
    /// gets this address, if these are two. An empty `url` leaves the address as it is.
    pub fn key_moves(&self, name: &str, url: &str) -> Option<(String, String)> {
        let item = self.providers.iter().find(|item| item.name == name)?;
        let from = self.key_place(item);
        let to = address::origin(if url.is_empty() { &item.url } else { url });
        let has_key = !matches!(item.key, KeyState::Missing | KeyState::NotNeeded);
        (has_key && from != to).then_some((from, to))
    }

    /// The same for the provider as `waja` has it, when nobody has said yet that the key may go there.
    pub fn key_waits(&self) -> Option<(&str, String)> {
        let setup = self.setup.as_ref()?;
        let from = self.strange.get(&setup.provider)?;
        Some((from, address::origin(&setup.url)))
    }

    fn key_place(&self, item: &ProviderItem) -> String {
        let strange = self.strange.get(&item.name).cloned();
        strange.unwrap_or_else(|| address::origin(&item.url))
    }

    /// Whether a program that starts now could carry a key to a place that nobody has said yes to.
    fn is_unsure(&self) -> bool {
        let is_set = |setup: &Setup| self.strange.contains_key(&setup.provider);
        let changes = self.calls.sets().is_some() || !self.fresh;
        !self.strange.is_empty() && (changes || self.setup.as_ref().is_none_or(is_set))
    }

    /// Why it is not known how `waja` is set.
    pub fn unknown(&self) -> Option<&str> {
        self.failed.why(Question::Setup)
    }

    /// The first thing that a message needs and that is not there. `None` also before `waja` has told
    /// how it is set.
    pub fn missing(&self) -> Option<Step> {
        let setup = self.setup.as_ref()?;
        let strange = self.strange.contains_key(&setup.provider);
        if setup.ready && !strange {
            (!self.settings.made).then_some(Step::Folder)
        } else if setup.provider.is_empty() || setup.url.is_empty() {
            Some(Step::Provider)
        } else if setup.key == KeyState::Missing || strange {
            Some(Step::Key)
        } else if setup.model.is_empty() {
            Some(Step::Model)
        } else {
            Some(Step::Provider) // `waja` does not know how to talk to it
        }
    }

    /// The step of the setup that is being changed, until it is known how it stands then.
    pub fn changing(&self) -> Option<Step> {
        let makes = self.makes.as_ref().map(|_| Step::Folder);
        makes.or_else(|| self.calls.sets()).or(self.settles)
    }

    /// The folder that is being made.
    pub fn makes(&self) -> Option<&str> {
        self.makes.as_deref()
    }

    /// Whether the provider is being asked for its models. What comes back shows that its address and
    /// the key are good.
    pub fn asks_models(&self) -> bool {
        // as soon as the setup is told, unless it is clear that there is no key to ask with
        let has_key = |setup: &Setup| setup.key != KeyState::Missing;
        let soon = self.calls.asks(Question::Setup) && self.setup.as_ref().is_some_and(has_key);
        self.calls.asks(Question::Models) || (self.models.is_none() && soon)
    }

    /// Whether the page of the setup leads the user through what is missing. Else they came to change
    /// something.
    pub fn leads(&self) -> bool {
        self.leads
    }

    /// Whether the app is about to end: every chat was told to close, and nothing begins any more.
    pub fn ends(&self) -> bool {
        self.quit != Quit::No
    }

    // ---- what happens ----

    /// When an [`Event::Tick`] does something next, though nothing else happens, so that the host
    /// wakes up only then.
    pub fn until(&self) -> Option<f64> {
        let wanted = self.wanted.as_ref().map(|(_, since)| since + SAYS_ITS_ID);
        let chats = self.chats.iter().filter_map(Chat::until);
        let asks = |leaves: &Leaves| leaves.tells && self.calls.asks(Question::Schedules);
        let schedules = self.asks_quit.filter(asks);
        let quits = schedules.map(|leaves| leaves.since + TELLS_SCHEDULES);
        let times = chats.chain(wanted).chain(quits).chain(self.failed.until());
        let times = times.chain(self.wakes_until());
        times.min_by(f64::total_cmp).filter(|_| self.quit == Quit::No)
    }

    /// Takes in what happened at `now`, in seconds of any clock that goes forward, and gives what is
    /// to be done.
    pub fn on(&mut self, event: Event, now: f64) -> Vec<Effect> {
        let ends = matches!(event, Event::Incoming { .. } | Event::Called { .. });
        if self.quit == Quit::Done || (self.quit != Quit::No && !ends) {
            return vec![]; // nothing begins any more
        }
        let before = (self.settings.clone(), self.strange.clone());
        let mut way = Way {
            now,
            every: self.settings.every,
            compact_at: self.settings.compact_at,
            permissions: self.settings.permissions.clone(),
            keeper: self.settings.background.keeper.clone(),
            next: self.next,
            effects: vec![],
        };
        self.settings.apply_mode(&mut way.permissions);
        match event {
            Event::Started => {
                self.ask(Question::Setup, &mut way);
                self.ask(Question::Chats, &mut way);
                self.ask(Question::Agents, &mut way);
                self.ask(Question::Schedules, &mut way);
            }
            Event::Incoming { slot, what } => self.incoming(slot, what, &mut way),
            Event::Visit { call, url } => {
                if !self.account_page(call, &url, &mut way) {
                    self.visits(call, url, &mut way);
                }
            }
            Event::Called { call, result } => self.called(call, result, &mut way),
            Event::FolderMade { path, result } => self.folder_made(path, result, &mut way),
            Event::Tied(tied) => self.tied(tied, &mut way),
            Event::NoKeeper => self.scheduled.no_keeper = true,
            Event::Rooms(news) => self.room_news(news, &mut way),
            Event::User(action) => self.act(action, &mut way),
            Event::Tick => {
                for question in self.failed.due(now) {
                    self.ask(question, &mut way);
                }
                for chat in &mut self.chats {
                    chat.tick(&mut way);
                }
            }
        }
        if let Some(leaves) = self.asks_quit
            && !self.chats.iter().any(Chat::is_looked_at)
            && (!leaves.tells || now >= leaves.since + TELLS_SCHEDULES || !self.calls.asks(Question::Schedules))
        {
            self.quit_or_ask(leaves, &mut way);
        }
        if let Some((id, since)) = self.wanted.take() {
            self.pick(id, since, &mut way);
        }
        self.settings.apply_mode(&mut way.permissions);
        way.every = self.settings.every;
        self.advance_move(&mut way);
        self.advance_agents(&mut way);
        for id in self.wait_for_threads() {
            self.delete_now(id, &mut way);
        }
        self.join(&mut way);
        self.advance_schedule(&mut way);
        self.wake(&mut way);
        let mut asks = vec![];
        let unsure = self.is_unsure();
        for chat in &mut self.chats {
            let held = self.calls.holds(chat) || unsure;
            if chat.settle(held, &mut way) {
                asks.push(chat.slot);
            }
        }
        for slot in asks {
            self.ask(Question::Past(slot), &mut way);
        }
        if self.settings != before.0 {
            way.effects.push(Effect::Keep(self.settings.clone()));
        }
        if self.strange != before.1 {
            way.effects.push(Effect::KeepPlaces(self.strange.clone()));
        }
        if self.quit == Quit::Closing && !self.chats.iter().any(Chat::has_program) && !self.calls.change() {
            self.quit = Quit::Done;
            way.effects.push(Effect::Quit);
        }
        if self.quit == Quit::Leaving && !self.chats.iter().any(Chat::is_to_send) && !self.calls.change() {
            self.quit = Quit::Done;
            way.effects.extend([Effect::HangUp, Effect::Quit]);
        }
        self.next = way.next;
        way.effects
    }

    fn incoming(&mut self, slot: Slot, what: Incoming, way: &mut Way) {
        let seen = [self.shown, self.open_thread()].contains(&Some(slot));
        let Some(chat) = self.chat_mut(slot) else { return };
        match what {
            Incoming::Message(message) => {
                if self.schedule_answered(slot, &message, way) {
                    return;
                }
                if self.is_a_round(slot, &message) {
                    self.ask(Question::Schedules, way);
                }
                let over = matches!(message, FromWaja::Done {} | FromWaja::Error { .. });
                let Some(chat) = self.chat_mut(slot) else { return };
                if let Some((id, granted)) = chat.access_reply(&message) {
                    if self.pending_access.take_if(|pending| *pending == id).is_some() && granted {
                        self.settings.choose(PermissionMode::Bypass);
                    }
                } else if chat.hear(message, way) {
                    self.unite(slot, way);
                    let Some(chat) = self.chat_mut(slot) else { return };
                    let unknown = seen && chat.asks_for_its_past();
                    // that of a thread is in the list with the chat that it began from
                    let ends = over && chat.parent.is_some() && !chat.is_joined();
                    if ends {
                        self.thread_turn_ends(slot);
                    }
                    if ends || !self.chat(slot).is_some_and(Chat::is_apart) {
                        self.ask(Question::Chats, way);
                    }
                    if unknown {
                        self.ask(Question::Past(slot), way); // it could not be read before
                    }
                }
            }
            Incoming::Sent(message) => chat.was_sent(message),
            Incoming::Limit(why) => chat.stopped_at(why, way),
            Incoming::Moved { at } => {
                if chat.moved(at, way) {
                    self.ask(Question::Past(slot), way);
                }
            }
            Incoming::Caught { worked } => {
                chat.caught(worked, way);
                if chat.asks_for_its_past() {
                    self.ask(Question::Past(slot), way); // it could not be told before
                }
            }
            Incoming::Gone { said } => {
                self.schedule_is_cut_off(slot, way);
                let Some(chat) = self.chat_mut(slot) else { return };
                let cut = chat.work != Work::Idle;
                let Some(gone) = chat.gone(said, way) else { return };
                if cut {
                    self.thread_turn_ends(slot);
                }
                let chat = self.chat(slot);
                if chat.is_some_and(|chat| chat.is_apart() && !self.keeps_thread(chat)) {
                    self.chats.retain(|chat| chat.slot != slot); // the keeper tells of it when it is there again
                    return;
                }
                if gone.past {
                    self.ask(Question::Past(slot), way);
                }
                if cut && gone.then != Then::Delete {
                    self.ask(Question::Chats, way); // a turn ended, though nobody said so
                }
                let id = self.chat(slot).and_then(|chat| chat.id.clone());
                if let (Some(title), Some(id)) = (gone.name, id) {
                    self.name(id, title, way);
                }
                self.then(slot, gone.then, way);
            }
        }
    }

    fn act(&mut self, action: Action, way: &mut Way) {
        match action {
            Action::CopyText(text) => way.effects.push(Effect::Copy(text)),
            Action::LoadModels => {
                if self.models.is_none()
                    && !self.calls.asks(Question::Models)
                    && self.changing().is_none()
                    && self.setup.as_ref().is_some_and(|s| {
                        !s.provider.is_empty()
                            && !s.url.is_empty()
                            && s.key != KeyState::Missing
                            && !self.strange.contains_key(&s.provider)
                    })
                {
                    self.ask(Question::Models, way);
                }
            }
            Action::LoadRequest { slot, at } => {
                let question = at.map_or(Question::Request(slot), |at| Question::Piece(slot, at));
                if !self.calls.asks(question) {
                    self.ask(question, way);
                }
            }
            Action::Compose { slot, options } => {
                self.held.retain(|field| *field != slot.map_or(Field::New, Field::Chat));
                if let Some(slot) = slot {
                    if let Some(chat) = self.chat_mut(slot) {
                        chat.compose = options;
                    }
                } else {
                    self.compose = options;
                }
            }
            Action::SetEffort { slot, effort } => self.set_effort(slot, effort),
            Action::Type { slot, text } => self.types(slot.map_or(Field::New, Field::Chat), text, way),
            Action::TypeIsland { text } => self.types(Field::Island, text, way),
            Action::Send { from } => self.send(from, way),
            Action::SendVoice { slot, text, hints } => {
                if self.can_send_voice(slot) && !text.trim().is_empty() {
                    self.reviewed(slot, text, hints, way);
                }
            }
            Action::SendAgain { slot, id } => {
                if let Some(chat) = self.writable_mut(slot) {
                    chat.say_again(id, way);
                }
            }
            Action::NewChat { from, cwd } => self.new_chat(from, cwd, None, way),
            Action::NewProjectChat { cwd } => self.new_project_chat(cwd, way),
            Action::Pick { chat } => self.pick(chat, way.now, way),
            Action::Show { slot } => self.look_at(slot, way),
            Action::SetChatFolder { slot, path } => {
                let moved = self.chat_mut(slot).is_some_and(|chat| chat.move_to(path));
                if moved && self.shown == Some(slot) {
                    self.ask(Question::Folder(slot), way);
                }
            }
            Action::Renew { slot } => {
                if let Some(chat) = self.chat_mut(slot) {
                    chat.renew(way);
                }
            }
            Action::BrowserResult { slot, id, ok, text } => {
                if let Some(chat) = self.chat_mut(slot) {
                    chat.browser_result(id, ok, text, way);
                }
            }
            Action::Choose {
                slot,
                question,
                replies,
            } => {
                if let Some(chat) = self.chat_mut(slot) {
                    chat.choose(question, replies, way);
                }
            }
            Action::Answer { slot, ask, allow } => {
                if let Some(chat) = self.chat_mut(slot) {
                    chat.answer(ask, allow, way);
                }
            }
            Action::Stop { slot } => {
                if let Some(chat) = self.chat_mut(slot) {
                    chat.stop(way);
                }
            }
            Action::SetCompactAt(percent) => {
                if (1..=100).contains(&percent) {
                    self.settings.compact_at = Some(percent);
                }
            }
            Action::Compact { slot } => {
                if self.can_compact(slot) {
                    let window = self.context_window(slot, crate::chat::From::Window);
                    let effort = self.kept_effort(Some(slot)).map(String::from);
                    if let Some(chat) = self.writable_mut(slot) {
                        chat.compact(window, effort, way);
                    }
                }
            }
            Action::Undo { slot, turn } => {
                if self.can_undo(slot)
                    && let Some(chat) = self.chat_mut(slot)
                {
                    chat.undo(turn, way);
                }
            }
            Action::GoOn { slot } => {
                if let Some(chat) = self.writable_mut(slot) {
                    chat.go_on(way);
                }
            }
            Action::Rename { chat, title } => self.rename(chat, title, way),
            Action::Title { slot, title } => self.title(slot, title, way),
            Action::Move { chat, folder } => self.move_chat(chat, folder),
            Action::Delete { chat } => self.delete(chat, way),
            Action::LoadAgents => self.ask(Question::Agents, way),
            Action::LoadAgent { id } => self.load_agent(id, way),
            Action::LoadSkills => self.ask(Question::Skills, way),
            Action::SaveAgent { id, save } => self.save_agent(id, save, way),
            Action::OrderAgent { id, what } => self.order_agent(id, what, way),
            Action::Release { chat } => self.release(chat, way),
            Action::LoadSchedules => self.ask(Question::Schedules, way),
            Action::Schedule { whose, order } => self.schedule(whose, order),
            Action::LoadApps => self.ask(Question::Apps, way),
            Action::LoadApp { id, fresh } => self.load_app(id, fresh, way),
            Action::ConnectApp(order) => self.connect_app(order, way),
            Action::StopConnect { app } => self.stop_connect(app.as_deref(), way),
            Action::SetApp { id, set } => self.set_app(id, set, way),
            Action::DisconnectApp { id } => self.disconnect_app(id, way),
            Action::ReadQuota => self.read_quota(way),
            Action::ReadRules => self.read_rules(way),
            Action::SignIn { provider } => self.sign_in(provider, way),
            Action::StopSignIn => self.stop_sign_in(way),
            Action::SignOut { provider } => self.sign_out(provider, way),
            Action::LetClaude { on } => self.let_claude(on, way),
            Action::KnowApps => self.settings.knows_apps = true,
            Action::LoadLibrary => self.load_library(way),
            Action::LookForNews => self.look_for_news(way),
            Action::CheckPackage(what) => self.check_package(what, way),
            Action::DropCheck => self.drop_check(),
            Action::AddPackage(add) => self.add_package(add, way),
            Action::LoadSkill { name } => self.load_skill(name, way),
            Action::SaveSkill { name, save } => self.save_skill(name, save, way),
            Action::RemoveSkill { name } => self.remove_skill(name, way),
            Action::LeaveAgent { slot } => self.leave_agent(slot, way),
            Action::NewAgentChat { agent } => self.new_chat(From::Window, None, Some(agent), way),
            Action::LoadRooms => self.ask(Question::Rooms, way),
            Action::OpenRoom { room } => self.open_the_room(room, way),
            Action::EarlierLines { room } => self.read_earlier(room, way),
            Action::SaveRoom { id, save } => self.save_room(id, save, way),
            Action::DeleteRoom { room } => self.delete_room(room, way),
            Action::TypeInRoom { room, text } => self.type_in_room(&room, text),
            Action::SayInRoom { room } => self.say_in_room(room, way),
            Action::StopRoom { room } => self.stop_room(room, way),
            Action::GoOnRoom { room } => self.go_on_in_room(room, way),
            Action::AnswerRoom { room, agent, again } => self.answer_room(room, agent, again, way),
            Action::RenewRoom { room } => self.renew_room(room, way),
            Action::CompactRoom { room } => self.compact_room(room, way),
            Action::ClearRoom { room } => self.clear_room(room, way),
            Action::LoadRoom { room } => self.load_room(room, way),
            Action::EditRoom { room, what } => self.edit_room(room, what, way),
            Action::BeginThread {
                from,
                agent,
                title,
                text,
            } => self.begin_thread(from, agent, title, text, way),
            Action::OpenThread { thread } => self.open_the_thread(thread, way),
            Action::CloseThread => self.close_the_thread(),
            Action::SendIn { slot } => self.send_from(Field::Chat(slot), way),
            Action::Look { slot } => {
                if let Some(chat) = self.chat_mut(slot) {
                    chat.look(way);
                }
            }
            Action::ToTerminal { slot } => self.go_to_terminal(slot, false, way),
            Action::ToTerminalNow { slot } => self.go_to_terminal(slot, true, way),
            Action::Trust { folder, on } => {
                let shown = self.shown;
                if let Some(chat) = shown.and_then(|slot| self.chat_mut(slot)) {
                    chat.turns_to(way.now);
                }
                let cwd = folder.clone(); // `waja` decides about the folder it runs in and those above
                let what = Call::Trust {
                    folder: folder.clone(),
                    on,
                };
                self.calls.call(what, cwd, Asked::Trust { folder, on, shown }, way);
            }
            Action::SetProvider { name, url } => {
                if self.key_moves(&name, &url).is_none() {
                    self.set_provider(name, url, None, way);
                }
            }
            Action::MoveProvider { name, url, key: None } => {
                let moved = name.clone();
                self.set_provider(name, url, None, way);
                self.strange.remove(&moved); // they have said yes
            }
            Action::MoveProvider { name, url, key } => self.set_provider(name, url, key, way),
            Action::KeepKey => {
                let setup = self.setup.as_ref();
                if setup.is_some_and(|setup| self.strange.remove(&setup.provider).is_some()) {
                    self.setup_note = None;
                    self.ask(Question::Setup, way); // and then for its models
                }
            }
            Action::SetKey { provider, key } => {
                let asked = Asked::Key {
                    provider: provider.clone(),
                    back: None,
                };
                self.set(Call::Key { provider, key }, asked, way);
            }
            Action::SetModel { id } => self.set(Call::Model { id }, Asked::Model, way),
            Action::SetFolder { path } => {
                self.setup_note = None;
                self.makes = Some(path.clone());
                way.effects.push(Effect::MakeFolder { path });
            }
            Action::SetLanguage(language) => self.settings.language = language,
            Action::ConfirmFullAccess { slot, generation } => {
                if self.page == Page::Chat
                    && self.shown == Some(slot)
                    && !self.permissions_locked()
                    && self.settings.permissions.enabled(PermissionMode::Bypass)
                    && !self.settings.permissions.always_ask
                    && let Some(chat) = self.chat_mut(slot)
                    && let Some(id) = chat.confirm_access(generation, way)
                {
                    self.pending_access = Some(id);
                }
            }
            Action::SetPermission(mode) => {
                if self.settings.permissions.enabled(mode)
                    && !self.permissions_locked()
                    && (mode != PermissionMode::Bypass || !self.chats.iter().any(Chat::turn_access_pending))
                {
                    self.pending_access = None;
                    if mode != PermissionMode::Bypass
                        && self.page == Page::Chat
                        && let Some(slot) = self.shown
                        && let Some(chat) = self.chat_mut(slot)
                    {
                        chat.revoke_access(way);
                    }
                    self.settings.choose(mode);
                }
            }
            Action::OpenLink { url } => {
                if link::opens(&url) {
                    way.effects.push(Effect::OpenLink(url));
                }
            }
            Action::Page(Page::Setup) => {
                self.wanted = None;
                self.ask(Question::Setup, way);
                self.open_setup(way);
            }
            Action::Page(page) => {
                self.wanted = None;
                self.page = page;
                way.effects.push(Effect::ShowWindow);
            }
            Action::AskQuit => self.wants_to_quit(false, way),
            Action::QuitToUpdate => self.wants_to_quit(true, way),
            Action::SetBackground(background) => self.settings.background = background,
            Action::StopAll => {
                if matches!(self.tie, Tie::Refused { .. }) {
                    way.effects.push(Effect::StopAll);
                }
            }
            Action::Quit => self.close_all(way),
            Action::QuitKeeping => self.leave(way),
        }
    }

    // ---- chats ----

    fn chat_mut(&mut self, slot: Slot) -> Option<&mut Chat> {
        self.chats.iter_mut().find(|chat| chat.slot == slot)
    }

    fn writable_mut(&mut self, slot: Slot) -> Option<&mut Chat> {
        self.writable(slot).then_some(())?;
        self.chat_mut(slot)
    }

    fn slot_of(&self, id: &str) -> Option<Slot> {
        let chat = self.chats.iter().find(|chat| chat.id.as_deref() == Some(id));
        chat.map(|chat| chat.slot)
    }

    /// Whether the chat is about to be deleted.
    fn leaves(&self, chat: &Chat) -> bool {
        let goes = |one: &Chat| one.closes_for(Then::Delete) || one.id.as_deref().is_some_and(|id| self.deletes(id));
        // a thread goes with its chat
        let above = chat.parent.as_deref().and_then(|id| self.chat(self.slot_of(id)?));
        goes(chat) || above.is_some_and(goes)
    }

    /// Whether this one is being deleted, or is as soon as its threads are let go.
    fn deletes(&self, id: &str) -> bool {
        self.calls.deletes(id) || self.waits_for_threads(id)
    }

    /// Puts a chat into the window.
    fn show(&mut self, slot: Slot, way: &mut Way) {
        self.wanted = None;
        self.shown = Some(slot);
        self.page = Page::Chat;
        self.ask(Question::Folder(slot), way);
    }

    /// Shows a chat that the app has, and asks for what may have changed there.
    fn look_at(&mut self, slot: Slot, way: &mut Way) {
        let Some(chat) = self.chat_mut(slot) else { return };
        chat.turns_to(way.now);
        let (room, parent) = (chat.room.clone(), chat.parent.clone());
        if room.is_some() || parent.is_some() {
            let thread = chat.id.clone().filter(|_| chat.thread);
            if let Some(thread) = thread.filter(|id| self.thread(id).is_some()) {
                return self.open_the_thread(thread, way);
            }
            return match (room, parent) {
                (Some(room), _) => self.open_the_room(room, way),
                (None, parent) => self.pick(parent.unwrap_or_default(), way.now, way),
            };
        }
        let elsewhere = chat.trouble == Some(Trouble::OpenElsewhere);
        if elsewhere {
            chat.forget_its_past(); // it goes on there
        }
        let unknown = chat.asks_for_its_past();
        self.list_note = None;
        way.effects.push(Effect::ShowWindow);
        if elsewhere {
            self.ask(Question::Chats, way); // it may be free by now
        }
        if unknown {
            self.ask(Question::Past(slot), way);
        }
        self.show(slot, way);
    }

    /// Shows a saved chat, which the user wants to see `since` then.
    fn pick(&mut self, id: String, since: f64, way: &mut Way) {
        self.wanted = None;
        if let Some(slot) = self.slot_of(&id) {
            self.look_at(slot, way);
            return;
        }
        let Some(item) = self.list.iter().find(|item| item.id == id) else {
            return;
        };
        if item.open && self.chats.iter().any(Chat::is_nameless) && way.now < since + SAYS_ITS_ID {
            self.wanted = Some((id, since)); // it may be that one, so nobody makes a second
            return;
        }
        let slot = way.number();
        let mut chat = Chat::saved(slot, id, item.title.clone(), item.cwd.clone(), way.now);
        chat.agent = item.agent.clone();
        if item.open {
            chat.trouble = Some(Trouble::OpenElsewhere);
        }
        self.chats.push(chat);
        self.look_at(slot, way);
    }

    /// A chat was told its id. If it was shown from the list meanwhile, as that of somebody else, there
    /// is only this one from now on. Nothing could be sent there, but something may have been typed.
    fn unite(&mut self, slot: Slot, way: &mut Way) {
        let Some(id) = self.chat(slot).and_then(|chat| chat.id.clone()) else {
            return;
        };
        let same = |chat: &Chat| chat.slot != slot && chat.id.as_ref() == Some(&id) && !chat.has_program();
        let Some(at) = self.chats.iter().position(same) else {
            return;
        };
        let other = self.chats.remove(at);
        if let Some(chat) = self.chat_mut(slot) {
            chat.types_too(other.draft);
            if chat.compose.files.is_empty() {
                chat.compose = other.compose;
            }
        }
        if self.shown == Some(other.slot) {
            self.shown = Some(slot);
            self.ask(Question::Folder(slot), way);
        }
    }

    /// Gives a provider an address, and then its new `key`, if there is one. As long as `waja` has not told
    /// that no key is there, or the user has said yes, the one that is set belongs to the old place.
    fn set_provider(&mut self, name: String, url: String, key: Option<Secret>, way: &mut Way) {
        let item = self.providers.iter().find(|item| item.name == name);
        let old = item.map(|item| (self.key_place(item), item.url.clone()));
        if let Some((place, _)) = old.as_ref().filter(|_| !url.is_empty()) {
            self.strange.insert(name.clone(), place.clone());
        }
        let asked = Asked::Provider {
            name: name.clone(),
            old: old.map(|(_, url)| url).unwrap_or_default(),
            key,
        };
        self.set(Call::Provider { name, url }, asked, way);
    }

    /// A folder was made, or not. Only the one that was confirmed last counts.
    fn folder_made(&mut self, path: String, result: Result<(), String>, way: &mut Way) {
        if self.makes.take_if(|makes| *makes == path).is_none() {
            return;
        }
        match result {
            Ok(()) => {
                self.settings.made = true;
                self.settles = Some(Step::Folder);
                self.set_folder(path, way);
            }
            Err(why) => self.setup_note = Some((Step::Folder, why)),
        }
    }

    /// New chats begin in another folder, and so does one that nothing was said in.
    fn set_folder(&mut self, path: String, way: &mut Way) {
        let old = std::mem::replace(&mut self.settings.folder, path.clone());
        self.forget_rules();
        self.ask(Question::Setup, way); // they are asked for in this folder
        self.ask(Question::Chats, way);
        for chat in &mut self.chats {
            if chat.is_blank() && chat.cwd == old {
                chat.move_to(path.clone());
            }
        }
        if let Some(slot) = self.shown.filter(|slot| self.chat(*slot).is_some_and(Chat::is_blank)) {
            self.ask(Question::Folder(slot), way);
        }
    }

    pub(crate) fn moving(&self, id: &str) -> bool {
        self.relocating.as_ref().is_some_and(|(chat, _)| chat == id) || self.calls.moves(id)
    }

    fn move_chat(&mut self, id: String, folder: String) {
        if self.relocating.is_some()
            || self.calls.moves(&id)
            || self.deletes(&id)
            || !folder.starts_with('/')
            || !self.list.iter().any(|c| c.id == id && c.cwd != folder)
        {
            return;
        }
        self.list_note = None;
        if let Some(slot) = self.slot_of(&id) {
            if !self.writable(slot)
                || self
                    .chat(slot)
                    .is_some_and(|c| c.works() || !c.rests() || c.leaves_open())
            {
                self.list_note = Some(self.settings.language.text("รอให้งานในแชทจบก่อนย้ายโปรเจกต์").into());
                return;
            }
            // Reuse the terminal check on settings changes. Never interrupt background work.
            if let Some(chat) = self.chat_mut(slot) {
                chat.outdate(false);
            }
        }
        self.relocating = Some((id, folder));
    }

    fn advance_move(&mut self, way: &mut Way) {
        let Some((id, folder)) = self.relocating.take() else {
            return;
        };
        if let Some(chat) = self.chats.iter().find(|c| c.id.as_ref() == Some(&id)) {
            if chat.kept_for_terminals() {
                self.list_note = Some(self.settings.language.text("รอให้งานในแชทจบก่อนย้ายโปรเจกต์").into());
                return;
            }
            if chat.has_program() {
                self.relocating = Some((id, folder));
                return;
            }
        }
        self.calls.call(
            Call::Move { chat: id.clone() },
            folder.clone(),
            Asked::Move { chat: id, folder },
            way,
        );
    }

    fn rename(&mut self, id: String, title: String, way: &mut Way) {
        if self.moving(&id) || self.deletes(&id) {
            return;
        }
        let slot = self.slot_of(&id);
        self.list_note = None;
        if let Some(chat) = slot.and_then(|slot| self.chat_mut(slot)) {
            chat.turns_to(way.now);
        }
        let wrong = if title.trim().is_empty() {
            Some(words::TITLE_EMPTY)
        } else if title.contains('\n') {
            Some(words::ONE_LINE)
        } else if title.chars().count() > TITLE {
            Some(words::TITLE_TOO_LONG)
        } else {
            None
        };
        if let Some(wrong) = wrong {
            self.tell(slot, wrong.into());
            return;
        }
        if let Some(chat) = slot.and_then(|slot| self.chat_mut(slot))
            && (chat.closes_for(Then::Delete) || chat.rename(&title, way))
        {
            return;
        }
        self.name(id, title, way);
    }

    /// Gives a chat the name that the model has found, unless it has one of its own by now. Nobody asked
    /// for it, so nothing is said when it does not do.
    fn title(&mut self, slot: Slot, title: String, way: &mut Way) {
        let title = title.trim();
        if title.is_empty() || title.contains(char::is_control) || title.chars().count() > TITLE {
            return;
        }
        let unnamed = self.chat(slot).filter(|chat| chat.is_unnamed() && !chat.is_apart());
        let Some(id) = unnamed.and_then(|chat| chat.id.clone()) else {
            return;
        };
        if self.moving(&id) || self.deletes(&id) || self.calls.renames(&id) {
            return;
        }
        if let Some(chat) = self.chat_mut(slot)
            && (chat.closes_for(Then::Delete) || chat.rename(title, way))
        {
            return;
        }
        self.name(id, title.into(), way);
    }

    /// Names a chat that has no program. It gets none until that is done.
    fn name(&mut self, id: String, title: String, way: &mut Way) {
        let chat = id.clone();
        self.call_anywhere(Call::Rename { chat: id, title }, Asked::Rename { chat }, way);
    }

    fn delete(&mut self, id: String, way: &mut Way) {
        if self.moving(&id) || self.deletes(&id) {
            return;
        }
        self.list_note = None;
        if self.a_thread_works(&id) {
            self.tell(self.slot_of(&id), words::THREADS_WORK.into());
            return;
        }
        self.let_threads_go(&id, way);
        if let Some(chat) = self.slot_of(&id).and_then(|slot| self.chat_mut(slot)) {
            chat.turns_to(way.now);
            if chat.close(Then::Delete, way) {
                return; // it is still locked by its program
            }
        }
        self.delete_now(id, way);
    }

    /// The chat has no program any more. `waja` does not delete it while one of its threads is open.
    fn delete_now(&mut self, id: String, way: &mut Way) {
        if self.holds_threads(&id) {
            self.deletes_later(id);
            return;
        }
        let what = Call::Delete { chat: id.clone() };
        self.call_anywhere(what, Asked::Delete { chat: id }, way);
    }

    fn go_to_terminal(&mut self, slot: Slot, sure: bool, way: &mut Way) {
        let Some(chat) = self.chat(slot) else { return };
        if chat.id.as_deref().is_none_or(|id| self.moving(id)) || self.leaves(chat) {
            return;
        }
        if (chat.works() || chat.leaves_open()) && !sure {
            way.effects.push(Effect::AskToTerminal { slot });
            return;
        }
        let Some(chat) = self.chat_mut(slot) else { return };
        chat.turns_to(way.now);
        if !chat.close(Then::Copy, way) {
            self.then(slot, Then::Copy, way);
        }
    }

    /// Does what a chat was closed for, now that it has no program.
    fn then(&mut self, slot: Slot, then: Then, way: &mut Way) {
        let waja = quoted(&self.waja);
        let Some(chat) = self.chat_mut(slot) else { return };
        let Some(id) = chat.id.clone() else { return };
        match then {
            Then::Nothing => {}
            Then::Copy => {
                chat.forget_its_past(); // it goes on there
                chat.copied = true;
                let cwd = quoted(&chat.cwd);
                let line = format!("cd {cwd} && {waja} resume {id}");
                way.effects.push(Effect::Copy(line));
            }
            Then::Delete => self.delete_now(id, way),
        }
    }

    /// Finds out what goes on, or would end with the app.
    fn wants_to_quit(&mut self, updates: bool, way: &mut Way) {
        for chat in &mut self.chats {
            chat.look(way);
        }
        let background = &self.settings.background;
        let tells = self.tie == Tie::Kept && !updates && !background.told;
        self.asks_quit.get_or_insert(Leaves {
            since: way.now,
            updates,
            tells,
        });
        if tells && self.at_work() == 0 && !self.calls.asks(Question::Schedules) {
            self.ask(Question::Schedules, way);
        }
    }

    /// How many turns run or are about to, in the chats and in the rooms.
    pub fn at_work(&self) -> usize {
        let own = self.chats.iter().filter(|chat| chat.room.is_none() && chat.works());
        own.count() + self.turns_of_rooms()
    }

    /// It is known now what goes on, or would end with the app.
    fn quit_or_ask(&mut self, leaves: Leaves, way: &mut Way) {
        self.asks_quit = None;
        let told = !self.calls.asks(Question::Schedules); // what was known before may be old
        let working = self.at_work();
        let open = self.chats.iter().any(|chat| chat.leaves_open() && !chat.works());
        let works = working > 0 || open;
        // without a keeper the user was never asked what they have chosen
        let chosen = self.tie == Tie::Kept && !leaves.updates;
        let schedules = if leaves.tells && told {
            self.schedules().len()
        } else {
            0
        };
        match self.settings.background.leave {
            Leave::Stop if chosen && works => self.close_all(way),
            Leave::Keep if chosen && works => self.leave(way),
            _ if works || schedules > 0 => way.effects.push(Effect::AskQuit {
                working,
                open,
                schedules: if works { 0 } else { schedules },
            }),
            _ => self.leave(way), // the keeper goes on with what is to come
        }
    }
}

/// The text as one word of a shell.
fn quoted(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}
