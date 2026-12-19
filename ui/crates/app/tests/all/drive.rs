//! A [`Shell`] with a clock, and short words for what goes in and comes out.

use waja_app::chat::{Chat, From, Item, Sent, Slot};
use waja_app::port::{Call, Incoming};
use waja_app::shell::{Action, Effect, Event, Settings, Shell};
use waja_protocol::{ToWaja, decode_from};

pub const FOLDER: &str = "/home/me/Waja";
pub const WAJA: &str = "/Applications/Waja.app/Contents/Helpers/waja";

pub struct Drive {
    pub shell: Shell,
    pub now: f64,
}

impl Drive {
    pub fn new() -> Drive {
        let settings = Settings {
            folder: FOLDER.into(),
            every: false,
        };
        Drive {
            shell: Shell::new(settings, WAJA.into()),
            now: 1000.0,
        }
    }

    pub fn on(&mut self, event: Event) -> Vec<Effect> {
        self.shell.on(event, self.now)
    }

    pub fn act(&mut self, action: Action) -> Vec<Effect> {
        self.on(Event::User(action))
    }

    /// Lets time go by, and tells the shell.
    pub fn wait(&mut self, seconds: f64) -> Vec<Effect> {
        self.now += seconds;
        self.on(Event::Tick)
    }

    /// The program of a chat says these lines, as they are on the wire. Gives what came of all.
    pub fn says(&mut self, slot: Slot, lines: &str) -> Vec<Effect> {
        let mut effects = vec![];
        for line in lines.lines().map(str::trim).filter(|line| !line.is_empty()) {
            let what = Incoming::Message(decode_from(line).unwrap_or_else(|e| panic!("{line}: {e}")));
            effects.extend(self.on(Event::Incoming { slot, what }));
        }
        effects
    }

    /// The program of a chat ends.
    pub fn gone(&mut self, slot: Slot, said: Option<&str>) -> Vec<Effect> {
        let what = Incoming::Gone {
            said: said.map(str::to_string),
        };
        self.on(Event::Incoming { slot, what })
    }

    pub fn answer(&mut self, call: u64, result: Result<&str, &str>) -> Vec<Effect> {
        let result = result.map(str::to_string).map_err(str::to_string);
        self.on(Event::Called { call, result })
    }

    /// Types a text where it is to go, and sends it.
    pub fn send(&mut self, from: From, text: &str) -> Vec<Effect> {
        let slot = match from {
            From::Island => self.shell.island_chat(self.now),
            From::Window => self.shell.shown(),
        };
        let typed = self.act(Action::Type {
            slot,
            text: text.into(),
        });
        assert!(typed.is_empty(), "typing does nothing else: {typed:?}");
        self.act(Action::Send { from })
    }

    /// A new chat of the window that has the id `id` and did one turn. It rests.
    pub fn rested(&mut self, id: &str) -> Slot {
        let slot = self.working(id);
        self.says(slot, r#"{"done":{}}"#);
        slot
    }

    /// A new chat of the window that has the id `id`, with a turn that runs.
    pub fn working(&mut self, id: &str) -> Slot {
        self.act(Action::NewChat {
            from: From::Window,
            cwd: None,
        });
        let effects = self.send(From::Window, &format!("begin {id}"));
        let slot = opened(&effects);
        self.says(slot, &session(id));
        self.says(slot, r#"{"turn":{"why":"message"}}"#);
        slot
    }

    pub fn chat(&self, slot: Slot) -> &Chat {
        self.shell.chat(slot).expect("the chat is there")
    }

    /// The messages of the user in a chat, and what became of them.
    pub fn sent(&self, slot: Slot) -> Vec<(&str, Sent)> {
        let sent = self.chat(slot).items.iter().filter_map(|item| match item {
            Item::User { text, state, .. } => Some((text.as_str(), *state)),
            _ => None,
        });
        sent.collect()
    }

    /// The number of the message with this text.
    pub fn number(&self, slot: Slot, wanted: &str) -> u64 {
        let found = self.chat(slot).items.iter().find_map(|item| match item {
            Item::User { id, text, .. } if text == wanted => Some(*id),
            _ => None,
        });
        found.unwrap_or_else(|| panic!("no message {wanted}"))
    }
}

pub fn session(id: &str) -> String {
    format!(r#"{{"session":{{"id":"{id}","protocol":2,"features":["approve","queue"]}}}}"#)
}

/// The chat that was opened.
pub fn opened(effects: &[Effect]) -> Slot {
    let slot = effects.iter().find_map(|effect| match effect {
        Effect::Open { slot, .. } => Some(*slot),
        _ => None,
    });
    slot.unwrap_or_else(|| panic!("nothing is opened: {effects:?}"))
}

/// What is to be done, in a word or two each.
pub fn brief(effects: &[Effect]) -> Vec<String> {
    effects.iter().map(word).collect()
}

fn word(effect: &Effect) -> String {
    match effect {
        Effect::Open { open, .. } => {
            let every = if open.every { " every" } else { "" };
            format!("open {} in {}{every}", open.chat.as_deref().unwrap_or("new"), open.cwd)
        }
        Effect::Send { message, .. } => match message {
            ToWaja::Message { text, .. } => format!("message {text}"),
            ToWaja::Answer { id, allow } => format!("answer {id} {allow:?}"),
            ToWaja::Continue {} => "continue".into(),
            ToWaja::Command { line, .. } => format!("command {line}"),
        },
        Effect::Close { .. } => "close".into(),
        Effect::Call { what, .. } => called(what),
        Effect::Copy(text) => format!("copy {text}"),
        Effect::ShowWindow => "show".into(),
        Effect::AskQuit { working } => format!("ask quit {working}"),
        Effect::AskToTerminal { .. } => "ask to terminal".into(),
        Effect::Quit => "quit".into(),
    }
}

fn called(call: &Call) -> String {
    match call {
        Call::Query { what } => format!("query {what}"),
        Call::Provider { name, url } => format!("provider {name} {url}"),
        Call::Model { id } => format!("model {id}"),
        Call::Key { provider, .. } => format!("key {provider}"),
        Call::Trust { folder, on } => format!("trust {folder} {on}"),
        Call::Rename { chat, title } => format!("rename {chat} {title}"),
        Call::Delete { chat } => format!("delete {chat}"),
    }
}

/// The number of the one call with this word.
pub fn call(effects: &[Effect], wanted: &str) -> u64 {
    let mut found = effects.iter().filter_map(|effect| match effect {
        Effect::Call { call, what, .. } if called(what) == wanted => Some(*call),
        _ => None,
    });
    let call = found
        .next()
        .unwrap_or_else(|| panic!("no call {wanted}: {:?}", brief(effects)));
    assert!(found.next().is_none(), "{wanted} is called once: {:?}", brief(effects));
    call
}

/// The number of the command with this line.
pub fn command(effects: &[Effect], wanted: &str) -> u64 {
    let found = effects.iter().find_map(|effect| match effect {
        Effect::Send {
            message: ToWaja::Command { id, line },
            ..
        } if line == wanted => Some(*id),
        _ => None,
    });
    found.unwrap_or_else(|| panic!("no command {wanted}: {:?}", brief(effects)))
}
