//! A [`Shell`] with a clock, and short words for what goes in and comes out.

use waja_app::chat::{self, Chat, From, Sent, Slot};
use waja_app::port::{AgentOrder, Call, Incoming, Tie, Tied};
use waja_app::shell::{Action, Effect, Event, Settings, Shell};
use waja_protocol::keeper::{Held, ToKeeper};
use waja_protocol::{ChatItem, FromWaja, Item, Query, ToWaja, Transcript, decode_from, encode_from, encode_query};

pub const FOLDER: &str = "/home/me/Waja";
pub const WAJA: &str = "/Applications/Waja.app/Contents/Helpers/waja";

pub struct Drive {
    pub shell: Shell,
    pub now: f64,
    /// The number of the last command that was called.
    pub last_call: u64,
}

impl Drive {
    pub fn new() -> Drive {
        Drive::begins(true)
    }

    /// The first time the app is there, when nobody has confirmed a folder.
    pub fn first() -> Drive {
        Drive::begins(false)
    }

    fn begins(made: bool) -> Drive {
        let settings = Settings {
            language: waja_app::language::Language::Thai,
            folder: FOLDER.into(),
            compact_at: None,
            efforts: Default::default(),
            background: Default::default(),
            every: false,
            allow_all_full_access: false,
            knows_apps: false,
            permissions: Default::default(),
            made,
        };
        Drive {
            shell: Shell::new(settings, WAJA.into()),
            now: 1000.0,
            last_call: 0,
        }
    }

    pub fn on(&mut self, event: Event) -> Vec<Effect> {
        let effects = self.shell.on(event, self.now);
        let mut calls = effects.iter().filter_map(|effect| match effect {
            Effect::Call { call, .. } => Some(*call),
            _ => None,
        });
        self.last_call = calls.next_back().unwrap_or(self.last_call);
        effects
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

    /// The keeper holds these chats.
    pub fn tied(&mut self, held: Vec<Held>) -> Vec<Effect> {
        self.on(Event::Tied(Tied { tie: Tie::Kept, held }))
    }

    /// All that the keeper told of a chat was that, and its last turn has worked for so long.
    pub fn caught(&mut self, slot: Slot, worked: Option<f64>) -> Vec<Effect> {
        let what = Incoming::Caught { worked };
        self.on(Event::Incoming { slot, what })
    }

    /// The keeper tells of a message that an app before this one sent.
    pub fn was_sent(&mut self, slot: Slot, id: u64, text: &str) {
        let what = Incoming::Sent(ToWaja::Message {
            id,
            text: text.into(),
            hints: vec![],
            compose: Default::default(),
        });
        let effects = self.on(Event::Incoming { slot, what });
        assert!(effects.is_empty(), "{effects:?}");
    }

    pub fn answer(&mut self, call: u64, result: Result<&str, &str>) -> Vec<Effect> {
        let result = result.map(str::to_string).map_err(str::to_string);
        self.on(Event::Called { call, result })
    }

    /// Types a text into the field of the island or of the window.
    pub fn types(&mut self, from: From, text: &str) -> Vec<Effect> {
        let text = text.into();
        self.act(match from {
            From::Island => Action::TypeIsland { text },
            From::Window => Action::Type {
                slot: self.shell.shown(),
                text,
            },
        })
    }

    /// Types a text and sends it.
    pub fn send(&mut self, from: From, text: &str) -> Vec<Effect> {
        let typed = self.types(from, text);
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

    /// The user confirms a folder, and it is made. Gives what comes of that.
    pub fn moves(&mut self, path: &str) -> Vec<Effect> {
        let effects = self.act(Action::SetFolder { path: path.into() });
        assert_eq!(brief(&effects), [format!("make {path}")]);
        self.on(Event::FolderMade {
            path: path.into(),
            result: Ok(()),
        })
    }

    pub fn chat(&self, slot: Slot) -> &Chat {
        self.shell.chat(slot).expect("the chat is there")
    }

    /// The messages of the user in a chat, and what became of them.
    pub fn sent(&self, slot: Slot) -> Vec<(&str, Sent)> {
        let sent = self.chat(slot).items.iter().filter_map(|item| match item {
            chat::Item::User { text, state, .. } => Some((text.as_str(), *state)),
            _ => None,
        });
        sent.collect()
    }

    /// The number of the message with this text.
    pub fn number(&self, slot: Slot, wanted: &str) -> u64 {
        let found = self.chat(slot).items.iter().find_map(|item| match item {
            chat::Item::User { id, text, .. } if text == wanted => Some(*id),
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
    effects.iter().filter_map(word).collect()
}

/// `None` for what is kept of places: that follows each change of an address, and has a test of its own.
fn word(effect: &Effect) -> Option<String> {
    Some(match effect {
        Effect::Open { open, .. } => {
            let every = if open.every { " every" } else { "" };
            format!("open {} in {}{every}", open.chat.as_deref().unwrap_or("new"), open.cwd)
        }
        Effect::Attach { key, at: None, .. } => format!("attach {key}"),
        Effect::Attach { key, at: Some(at), .. } => format!("attach {key} at {at}"),
        Effect::SchedulesChanged => return None,
        Effect::Room(order) => ordered(order),
        Effect::HangUp => "hang up".into(),
        Effect::StopAll => "stop all".into(),
        Effect::Send { message, .. } => match message {
            ToWaja::Message { text, .. } => format!("message {text}"),
            ToWaja::BrowserResult { id, .. } => format!("browser_result {id}"),
            ToWaja::Choose { id, .. } => format!("choose {id}"),
            ToWaja::TurnAccess {
                generation, enabled, ..
            } => format!("turn access {generation} {enabled}"),
            ToWaja::Answer { id, allow } => format!("answer {id} {allow:?}"),
            ToWaja::Continue {} => "continue".into(),
            ToWaja::Due {} => "due".into(),
            ToWaja::Room(_) | ToWaja::RoomResult { .. } => panic!("only the keeper says that"),
            ToWaja::Compact { .. } => "compact".into(),
            ToWaja::Command { line, .. } => format!("command {line}"),
        },
        Effect::Close { .. } => "close".into(),
        Effect::Call { what, .. } => called(what),
        Effect::ConnectApp { order, .. } if order.provider.is_some() => {
            format!("sign in to {}", order.provider.as_deref().unwrap_or_default())
        }
        Effect::ConnectApp { order, .. } => format!("connect {}", order.id.as_deref().unwrap_or("new")),
        Effect::StopConnect { .. } => "give up connecting".into(),
        Effect::Copy(text) => format!("copy {text}"),
        Effect::OpenLink(url) => format!("link {url}"),
        Effect::MakeFolder { path } => format!("make {path}"),
        Effect::Keep(_) => "keep".into(),
        Effect::KeepPlaces(_) => return None,
        Effect::ShowWindow => "show".into(),
        Effect::AskQuit { schedules, .. } if *schedules > 0 => format!("tell of {schedules} schedules"),
        Effect::AskQuit {
            working, open: false, ..
        } => format!("ask quit {working}"),
        Effect::AskQuit { working, .. } => format!("ask quit {working} and what is open"),
        Effect::AskToTerminal { .. } => "ask to terminal".into(),
        Effect::Quit => "quit".into(),
    })
}

/// What is said about the rooms.
fn ordered(order: &ToKeeper) -> String {
    match order {
        ToKeeper::RoomSay { room, text, to, .. } => format!("say in {room} to {}: {text}", to.join(" ")),
        ToKeeper::RoomGoOn { room, .. } => format!("go on in room {room}"),
        ToKeeper::RoomAnswer {
            room,
            agent,
            again: true,
        } => format!("ask {agent} again in {room}"),
        ToKeeper::RoomAnswer { room, agent, .. } => format!("go on without {agent} in {room}"),
        ToKeeper::RoomNewTalk { room } => format!("new conversation in {room}"),
        ToKeeper::RoomCompact { room, .. } => format!("compact {room}"),
        ToKeeper::RoomClear { room } => format!("delete what was said in {room}"),
        ToKeeper::RoomStop { room } => format!("stop room {room}"),
        ToKeeper::RoomClose { room } => format!("close room {room}"),
        ToKeeper::RoomThread(new) => {
            let from = match (&new.room, &new.chat, &new.quote) {
                (Some(room), ..) => format!("{room} from {}", new.seq),
                (_, Some(chat), Some(quote)) => format!("chat {chat} from \"{quote}\""),
                other => format!("{other:?}"),
            };
            format!("thread in {from} for {}: {}: {}", new.agent, new.title, new.text)
        }
        ToKeeper::RoomsChanged {} => "rooms changed".into(),
        other => format!("{other:?}"),
    }
}

fn called(call: &Call) -> String {
    match call {
        Call::Query { what } => format!("query {what}"),
        Call::Rules { .. } => "query permissions".into(),
        Call::Provider { name, url } => format!("provider {name} {url}"),
        Call::Model { id } => format!("model {id}"),
        Call::Key { provider, .. } => format!("key {provider}"),
        Call::Trust { folder, on } => format!("trust {folder} {on}"),
        Call::Move { chat } => format!("move {chat}"),
        Call::Rename { chat, title } => format!("rename {chat} {title}"),
        Call::Delete { chat } => format!("delete {chat}"),
        Call::SetApp { id, .. } => format!("set app {id}"),
        Call::DisconnectApp { id } => format!("disconnect app {id}"),
        Call::SignOut { provider } => format!("sign out of {provider}"),
        Call::LetClaude { on } => format!("claude {}", if *on { "on" } else { "off" }),
        Call::RefreshApp { id } => format!("refresh app {id}"),
        Call::CheckPackage { source } => format!("check {source}"),
        Call::CheckUpdate { id } => format!("check update {id}"),
        Call::News => "news".into(),
        Call::AddPackage { number, .. } => format!("add {number}"),
        Call::RemovePackage { id } => format!("remove {id}"),
        Call::SaveSkill { name, .. } => format!("save skill {}", name.as_deref().unwrap_or("new")),
        Call::DeleteSkill { name } => format!("delete skill {name}"),
        Call::SaveRoom { id, .. } => format!("save room {}", id.as_deref().unwrap_or("new")),
        Call::DeleteRoom { id } => format!("delete room {id}"),
        Call::EditRoom { id, what } => format!("edit room {id} {what:?}"),
        Call::SaveAgent { id, .. } => format!("save agent {}", id.as_deref().unwrap_or("new")),
        Call::Agent { id, what } => match what {
            AgentOrder::Keep(note) => format!("agent Keep({:?}) {id}", note.key),
            AgentOrder::Forget(note) => format!("agent Forget({:?}) {id}", note.key),
            _ => format!("agent {what:?} {id}"),
        },
        Call::Release { chat } => format!("release {chat}"),
        Call::Schedule { chat, order } => format!("schedule {chat} {order:?}"),
        Call::ScheduleAgent { id, order } => format!("schedule agent {id} {order:?}"),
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

/// A chat that the keeper holds, whose last turn began at `at`.
pub fn held(key: u64, chat: &str, at: Option<u64>) -> Held {
    Held {
        key,
        number: None,
        chat: Some(chat.into()),
        agent: None,
        cwd: FOLDER.into(),
        every: false,
        permissions: Default::default(),
        working: true,
        waiting: 0,
        at,
        last_id: 1_000_002,
        generation: 0,
        limit: None,
        parent: None,
        room: None,
        thread: false,
    }
}

pub const DONE: &str = r#"{"done":{}}"#;
pub const OK: &str = r#"{"ok":{}}"#;

pub fn item(id: &str, title: &str, cwd: &str, open: bool) -> ChatItem {
    ChatItem {
        id: id.into(),
        title: title.into(),
        cwd: cwd.into(),
        updated: 1_800_000_000,
        open,
        agent: None,
        holder: None,
        mode: None,
        threads: vec![],
    }
}

/// So many messages that are to be sent at a time.
pub fn schedules(count: usize) -> String {
    let item = waja_protocol::ScheduleItem {
        chat: "a1".into(),
        title: "One".into(),
        agent: None,
        cwd: FOLDER.into(),
        when: "daily 09:00".into(),
        text: "look".into(),
        next: 1_800_000_000,
        on: Some("2027-01-15 09:00".into()),
        missed: None,
        last: None,
    };
    encode_query(&Query::Schedules(vec![item; count]))
}

pub fn chats(items: Vec<ChatItem>) -> String {
    encode_query(&Query::Chats(items))
}

pub const SETUP: &str =
    r#"{"setup":{"provider":"litellm","model":"gpt-5","url":"http://localhost:4000/v1","key":"set","ready":true}}"#;
pub const NO_KEY: &str = r#"{"setup":{"provider":"anthropic","model":"","url":"https://api.anthropic.com/v1","key":"missing","ready":false}}"#;
pub const NO_MODEL: &str =
    r#"{"setup":{"provider":"litellm","model":"","url":"http://localhost:4000/v1","key":"set","ready":false}}"#;

impl Drive {
    /// The app has begun, and `waja` has told these chats.
    pub fn started(&mut self, items: Vec<ChatItem>) {
        let effects = self.on(Event::Started);
        self.answer(call(&effects, "query setup"), Ok(SETUP));
        self.answer(call(&effects, "query chats"), Ok(&chats(items)));
    }

    pub fn pick(&mut self, id: &str) -> (Slot, Vec<Effect>) {
        let effects = self.act(Action::Pick { chat: id.into() });
        (self.shell.shown().expect("a chat is shown"), effects)
    }
}

pub fn transcript(id: &str, texts: &[&str]) -> String {
    let items: Vec<String> = texts
        .iter()
        .map(|text| format!(r#"{{"user":{{"text":"{text}"}}}},{{"assistant":{{"text":"re {text}"}}}}"#))
        .collect();
    let items = items.join(",");
    format!(r#"{{"chat":{{"id":"{id}","title":"The {id}","cwd":"/work","items":[{items}]}}}}"#)
}

/// What `waja` has kept of a chat: a line for each piece, `user <text>` or `said <text>`.
pub fn kept(id: &str, lines: &[&str]) -> String {
    let piece = |line: &&str| match line.split_once(' ') {
        Some(("user", text)) => Item::User { text: text.into() },
        Some(("said", text)) => Item::Assistant {
            text: text.into(),
            samples: vec![],
            worked_ms: None,
        },
        _ => panic!("user or said, not {line}"),
    };
    encode_query(&Query::Chat(Transcript {
        limit: None,
        id: id.into(),
        title: format!("The {id}"),
        cwd: FOLDER.into(),
        items: lines.iter().map(piece).collect(),
        undone: Default::default(),
        context: vec![],
    }))
}

/// The reply of a program to the one command with this line.
pub fn reply(effects: &[Effect], line: &str, output: &str) -> String {
    let number = command(effects, line);
    encode_from(&FromWaja::Reply {
        id: number,
        output: output.into(),
        code: i32::from(output.starts_with("Error")),
    })
}

pub const TURN: &str = r#"{"turn":{"why":"message"}}"#;
pub const NOTHING: &str = "No running terminals\n";
pub const SERVER: &str = "1  npm run dev\n";
