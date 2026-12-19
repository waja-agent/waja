//! The state of the app and the rules for it. Everything that happens goes into [`Shell::on`], which
//! changes the state and gives what is to be done. It starts no program, reads no clock and knows no
//! screen: the screens read it, and the program that hosts them does what it asks for.

mod commands;

use waja_protocol::{ChatItem, ProviderItem, Setup};

use crate::chat::{Chat, From, Slot, Trouble, Work};
use crate::event::Way;
pub use crate::event::{Action, Effect, Event, Page};
use crate::port::{Call, Incoming};
use crate::program::Then;
use crate::words;
use commands::{Asked, Calls, Question};

/// The first number the app gives. Smaller ones are those of the questions of `waja`: what it
/// refuses comes back with the number of either.
const FIRST: u64 = 1_000_000;
/// The most characters of a title, as `waja` has it.
const TITLE: usize = 80;

/// What the app keeps itself. The program that hosts it stores it.
#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    /// The folder of a new chat, and of every command that belongs to no chat.
    pub folder: String,
    /// Whether `waja` asks before every step, not only before one that may change something.
    pub every: bool,
}

#[derive(Debug, PartialEq)]
enum Quit {
    No,
    /// Every chat was told to close.
    Closing,
    Done,
}

#[derive(Debug)]
pub struct Shell {
    settings: Settings,
    /// The full path of the program, for the user to run it in a terminal.
    waja: String,
    /// The next number of a chat, a message or a command.
    next: u64,
    chats: Vec<Chat>,
    page: Page,
    /// The chat in the window.
    shown: Option<Slot>,
    /// The chat that had the last order from the island.
    island: Option<Slot>,
    /// What was typed while there is no chat for it.
    draft: String,
    list: Vec<ChatItem>,
    /// Why the list could not be read, until it can be.
    list_trouble: Option<String>,
    /// Why something was not done with a chat that is only in the list.
    list_note: Option<String>,
    setup: Option<Setup>,
    providers: Vec<ProviderItem>,
    /// `None` until they were told for the provider as it is now.
    models: Option<Vec<String>>,
    setup_note: Option<String>,
    calls: Calls,
    quit: Quit,
}

impl Shell {
    /// `waja` is the full path of the program.
    pub fn new(settings: Settings, waja: String) -> Shell {
        Shell {
            settings,
            waja,
            next: FIRST,
            chats: vec![],
            page: Page::Chat,
            shown: None,
            island: None,
            draft: String::new(),
            list: vec![],
            list_trouble: None,
            list_note: None,
            setup: None,
            providers: vec![],
            models: None,
            setup_note: None,
            calls: Calls::default(),
            quit: Quit::No,
        }
    }

    // ---- what the screens read ----

    /// To be stored whenever they have changed.
    pub fn settings(&self) -> &Settings {
        &self.settings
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
    /// long as it is in use. With `None` a new one begins.
    pub fn island_chat(&self, now: f64) -> Option<Slot> {
        let chat = self.chat(self.island?)?;
        (chat.in_use(now) && self.writable(chat.slot)).then_some(chat.slot)
    }

    /// Whether a message can be sent to the chat: no other program has it, and it is not about to be
    /// deleted.
    pub fn writable(&self, slot: Slot) -> bool {
        let chat = self.chat(slot);
        chat.is_some_and(|chat| chat.trouble != Some(Trouble::OpenElsewhere) && !self.leaves(chat))
    }

    /// What was typed for the chat; without one, for a chat that is not there yet.
    pub fn draft(&self, slot: Option<Slot>) -> &str {
        match slot {
            Some(slot) => self.chat(slot).map_or("", |chat| &chat.draft),
            None => &self.draft,
        }
    }

    /// The saved chats, the latest first. `open` says that another program has it, not the app.
    pub fn list(&self) -> &[ChatItem] {
        &self.list
    }

    /// What went wrong with the list, or with a chat that is only there.
    pub fn list_note(&self) -> Option<&str> {
        self.list_note.as_deref().or(self.list_trouble.as_deref())
    }

    /// What `waja` is set to; `None` until it was told.
    pub fn setup(&self) -> Option<&Setup> {
        self.setup.as_ref()
    }

    pub fn providers(&self) -> &[ProviderItem] {
        &self.providers
    }

    /// The models of the provider. Empty until they were told.
    pub fn models(&self) -> &[String] {
        self.models.as_deref().unwrap_or_default()
    }

    /// What went wrong with the provider, its key or the model, or with asking for them.
    pub fn setup_note(&self) -> Option<&str> {
        self.setup_note.as_deref()
    }

    // ---- what happens ----

    /// Takes in what happened at `now`, in seconds of any clock that goes forward, and gives what is
    /// to be done.
    pub fn on(&mut self, event: Event, now: f64) -> Vec<Effect> {
        let incoming = matches!(event, Event::Incoming { .. });
        if self.quit == Quit::Done || (self.quit == Quit::Closing && !incoming) {
            return vec![]; // nothing begins any more
        }
        let mut way = Way {
            now,
            every: self.settings.every,
            next: self.next,
            effects: vec![],
        };
        match event {
            Event::Started => {
                self.ask(Question::Setup, &mut way);
                self.ask(Question::Chats, &mut way);
            }
            Event::Incoming { slot, what } => self.incoming(slot, what, &mut way),
            Event::Called { call, result } => self.called(call, result, &mut way),
            Event::User(action) => self.act(action, &mut way),
            Event::Tick => {
                for chat in &mut self.chats {
                    chat.tick(&mut way);
                }
            }
        }
        for chat in &mut self.chats {
            chat.renew(&mut way); // whatever it was that ended its work
        }
        if self.quit == Quit::Closing && !self.chats.iter().any(Chat::has_program) {
            self.quit = Quit::Done;
            way.effects.push(Effect::Quit);
        }
        self.next = way.next;
        way.effects
    }

    fn incoming(&mut self, slot: Slot, what: Incoming, way: &mut Way) {
        let Some(chat) = self.chat_mut(slot) else { return };
        match what {
            Incoming::Message(message) => {
                if chat.hear(message, way) {
                    self.ask(Question::Chats, way);
                }
            }
            Incoming::Gone { said } => {
                let cut = chat.work != Work::Idle;
                let then = chat.gone(said, way);
                if cut && then != Then::Delete {
                    self.ask(Question::Chats, way); // a turn ended, though nobody said so
                }
                self.then(slot, then, way);
            }
        }
    }

    fn act(&mut self, action: Action, way: &mut Way) {
        match action {
            Action::Type { slot: None, text } => self.draft = text,
            Action::Type { slot: Some(slot), text } => {
                if let Some(chat) = self.chat_mut(slot) {
                    chat.touch(way.now);
                    chat.draft = text;
                }
            }
            Action::Send { from } => self.send(from, way),
            Action::SendAgain { slot, id } => {
                if let Some(chat) = self.writable_mut(slot) {
                    chat.say_again(id, way);
                }
            }
            Action::NewChat { from, cwd } => self.new_chat(from, cwd, way),
            Action::Pick { chat } => self.pick(&chat, way),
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
            Action::GoOn { slot } => {
                if let Some(chat) = self.writable_mut(slot) {
                    chat.go_on(way);
                }
            }
            Action::Rename { chat, title } => self.rename(chat, title, way),
            Action::Delete { chat } => self.delete(chat, way),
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
                self.calls.call(what, cwd, Asked::Trust { folder, shown }, way);
            }
            Action::SetProvider { name, url } => self.set(Call::Provider { name, url }, Asked::Provider, way),
            Action::SetKey { provider, key } => self.set(Call::Key { provider, key }, Asked::Key, way),
            Action::SetModel { id } => self.set(Call::Model { id }, Asked::Model, way),
            Action::SetFolder { path } => self.settings.folder = path,
            Action::Page(Page::Setup) => {
                self.ask(Question::Setup, way);
                self.open_setup(way);
            }
            Action::Page(page) => {
                self.page = page;
                way.effects.push(Effect::ShowWindow);
            }
            Action::AskQuit => {
                let working = self.chats.iter().filter(|chat| chat.works()).count();
                if working > 0 {
                    way.effects.push(Effect::AskQuit { working });
                } else {
                    self.close_all(way);
                }
            }
            Action::Quit => self.close_all(way),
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
        chat.closes_for(Then::Delete) || chat.id.as_deref().is_some_and(|id| self.calls.deletes(id))
    }

    fn send(&mut self, from: From, way: &mut Way) {
        let to = match from {
            From::Island => self.island_chat(way.now),
            From::Window => self.shown,
        };
        if self.draft(to).trim().is_empty() || to.is_some_and(|slot| !self.writable(slot)) {
            return;
        }
        if self.setup.as_ref().is_some_and(|setup| !setup.ready) {
            self.open_setup(way); // what was typed waits for it
            return;
        }
        let text = self.take_draft(to);
        let slot = to.unwrap_or_else(|| self.begin(from, None, way));
        if let Some(chat) = self.chat_mut(slot) {
            chat.from = from;
            chat.say(text, way);
        }
    }

    fn take_draft(&mut self, slot: Option<Slot>) -> String {
        match slot {
            Some(slot) => self
                .chat_mut(slot)
                .map(|chat| std::mem::take(&mut chat.draft))
                .unwrap_or_default(),
            None => std::mem::take(&mut self.draft),
        }
    }

    /// Makes a chat for a place. One that was begun there and never used is taken again.
    fn begin(&mut self, from: From, cwd: Option<String>, way: &mut Way) -> Slot {
        let cwd = cwd.unwrap_or_else(|| self.settings.folder.clone());
        let blank = self.chats.iter_mut().find(|chat| chat.is_blank() && chat.from == from);
        let slot = if let Some(chat) = blank {
            chat.touch(way.now);
            chat.cwd = cwd;
            chat.slot
        } else {
            let slot = way.number();
            self.chats.push(Chat::new(slot, from, cwd, way.now));
            slot
        };
        match from {
            From::Island => self.island = Some(slot),
            From::Window => self.show(slot, way),
        }
        slot
    }

    /// Begins a chat for the user to type in. What was typed for a chat that is not there yet goes
    /// with it. So does what stands in the field of the island: the user sees there where it would
    /// go, and wants it elsewhere.
    fn new_chat(&mut self, from: From, cwd: Option<String>, way: &mut Way) {
        let before = match from {
            From::Island => self.island_chat(way.now),
            From::Window => None,
        };
        let slot = self.begin(from, cwd, way);
        if before == Some(slot) || !self.draft(Some(slot)).is_empty() {
            return;
        }
        let mut typed = self.take_draft(before);
        if typed.is_empty() {
            typed = self.take_draft(None);
        }
        if let Some(chat) = self.chat_mut(slot) {
            chat.draft = typed;
        }
    }

    /// Puts a chat into the window.
    fn show(&mut self, slot: Slot, way: &mut Way) {
        self.shown = Some(slot);
        self.page = Page::Chat;
        self.ask(Question::Folder(slot), way);
    }

    fn pick(&mut self, id: &str, way: &mut Way) {
        let slot = match (self.slot_of(id), self.list.iter().find(|item| item.id == id)) {
            (Some(slot), _) => slot,
            (None, Some(item)) => {
                let slot = way.number();
                let mut chat = Chat::saved(slot, item.id.clone(), item.title.clone(), item.cwd.clone(), way.now);
                if item.open {
                    chat.trouble = Some(Trouble::OpenElsewhere);
                }
                self.chats.push(chat);
                slot
            }
            (None, None) => return,
        };
        self.list_note = None;
        way.effects.push(Effect::ShowWindow);
        let Some(chat) = self.chat_mut(slot) else { return };
        chat.turns_to(way.now);
        let elsewhere = chat.trouble == Some(Trouble::OpenElsewhere);
        if elsewhere {
            chat.forget_its_past(); // it goes on there
        }
        let unknown = chat.asks_for_its_past();
        if elsewhere {
            self.ask(Question::Chats, way); // it may be free by now
        }
        if unknown {
            self.ask(Question::Past(slot), way);
        }
        self.show(slot, way);
    }

    fn rename(&mut self, id: String, title: String, way: &mut Way) {
        if self.calls.deletes(&id) {
            return;
        }
        let slot = self.slot_of(&id);
        self.list_note = None;
        if let Some(chat) = slot.and_then(|slot| self.chat_mut(slot)) {
            chat.turns_to(way.now);
        }
        let wrong = if title.contains('\n') {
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
        let what = Call::Rename {
            chat: id.clone(),
            title,
        };
        self.call_anywhere(what, Asked::Rename { chat: id }, way);
    }

    fn delete(&mut self, id: String, way: &mut Way) {
        if self.calls.deletes(&id) {
            return;
        }
        self.list_note = None;
        if let Some(chat) = self.slot_of(&id).and_then(|slot| self.chat_mut(slot)) {
            chat.turns_to(way.now);
            if chat.close(Then::Delete, way) {
                return; // it is still locked by its program
            }
        }
        self.delete_now(id, way);
    }

    fn delete_now(&mut self, id: String, way: &mut Way) {
        let what = Call::Delete { chat: id.clone() };
        self.call_anywhere(what, Asked::Delete { chat: id }, way);
    }

    fn go_to_terminal(&mut self, slot: Slot, sure: bool, way: &mut Way) {
        let Some(chat) = self.chat(slot) else { return };
        if chat.id.is_none() || self.leaves(chat) {
            return;
        }
        if chat.works() && !sure {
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
                let cwd = quoted(&chat.cwd);
                let line = format!("cd {cwd} && {waja} resume {id}");
                way.effects.push(Effect::Copy(line));
            }
            Then::Delete => self.delete_now(id, way),
        }
    }

    fn close_all(&mut self, way: &mut Way) {
        self.quit = Quit::Closing;
        for chat in &mut self.chats {
            chat.close(Then::Nothing, way);
        }
    }
}

/// The text as one word of a shell.
fn quoted(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}
