//! What can be done with a chat beside talking to it: its menu, its name, and the questions before
//! something that cannot be taken back.

use rune::{El, Key, KeyEvent, PointerPress, TextEdit, Tx, col, row, text};
use rune_kit::{Dialog, MenuItem, Placement, TextInput};
use waja_protocol::AppState;

use super::agents::Go;
use super::background::{self, Asks};
use super::parts::{self, Kind, icons};
use super::room::settings::For;
use super::still;
use super::window::Screen;
use crate::card;
use crate::chat::{Chat, Slot, Trouble};
use crate::look::{self, Ground};
use crate::port::{AgentOrder, Tie};
use crate::shell::Action;
use crate::words;

/// Where something for a chat was asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    /// Above its conversation.
    Head,
    /// On its row in the list.
    List,
}

/// The menu of a chat that is open.
pub struct Menu {
    /// What `waja` calls the chat.
    id: String,
    place: Place,
    /// Where the pointer was. Without it the menu hangs on its button.
    at: Option<PointerPress>,
}

/// A chat that is getting another name.
pub struct Naming {
    id: String,
    place: Place,
    edit: TextEdit,
}

impl Naming {
    pub fn is(&self, id: &Option<String>, place: Place) -> bool {
        Some(&self.id) == id.as_ref() && self.place == place
    }
}

/// What the user is asked before it is done.
pub enum Sure {
    FullAccess(Option<super::permissions::Target>),
    Delete {
        id: String,
    },
    ToTerminal {
        id: String,
        /// Whether the chat works or something runs in its terminals, so that this stops it.
        stops: bool,
    },
    DeleteAgent {
        id: String,
    },
    /// That an agent of Waja is again as it came.
    ResetAgent {
        id: String,
    },
    /// That an app goes, with what opens it.
    DisconnectApp {
        id: String,
    },
    /// That a room goes, with the chats of its agents.
    DeleteRoom {
        id: String,
    },
    /// That what was said in a room goes, and the chats of its agents, while the room stays.
    ClearRoom {
        id: String,
    },
    /// That an agent leaves a room in which it has something to do.
    TakeOut {
        room: String,
        agent: String,
    },
    /// That a skill goes.
    DeleteSkill {
        name: String,
    },
    /// To go on without what was typed for an agent or a skill, which is lost then.
    Leave(Go),
    /// That something takes the place of what was typed for an agent.
    Replace(With),
    /// What becomes of the work when the app is gone.
    Background(Asks),
}

/// What takes the place of the words in the form of an agent.
pub enum With {
    Draft,
    /// What this other agent has.
    Agent {
        id: String,
    },
}

impl Sure {
    /// The names of the buttons that do it. Each question has its own, so that a press that was meant for
    /// one does not do the other.
    fn buttons(&self, tie: Tie) -> &'static [&'static str] {
        match self {
            Sure::FullAccess(_) => &["enable-full-access"],
            Sure::Delete { .. } => &["delete-now"],
            Sure::ToTerminal { stops: false, .. } => &["copy-command"],
            Sure::ToTerminal { stops: true, .. } => &["stop-and-copy"],
            Sure::DeleteAgent { .. } => &["delete-agent"],
            Sure::ResetAgent { .. } => &["reset-agent"],
            Sure::DisconnectApp { .. } => &["disconnect-app"],
            Sure::DeleteRoom { .. } => &["delete-room"],
            Sure::ClearRoom { .. } => &["clear-room"],
            Sure::TakeOut { .. } => &["take-out"],
            Sure::DeleteSkill { .. } => &["delete-skill"],
            Sure::Leave(_) => &["throw-away"],
            Sure::Replace(_) => &["replace-words"],
            Sure::Background(asks) => asks.buttons(tie),
        }
    }

    /// What `waja` calls the chat that it is about. To quit is about none.
    fn chat(&self) -> Option<&str> {
        match self {
            Sure::Delete { id } | Sure::ToTerminal { id, .. } => Some(id),
            Sure::Background(_) | Sure::FullAccess(_) | Sure::Leave(_) | Sure::Replace(_) => None,
            Sure::DeleteAgent { .. } | Sure::ResetAgent { .. } => None,
            Sure::DisconnectApp { .. } | Sure::DeleteSkill { .. } => None,
            Sure::DeleteRoom { .. } | Sure::ClearRoom { .. } | Sure::TakeOut { .. } => None,
        }
    }
}

/// The button that hangs the menu of the shown chat below it.
const MENU: &str = "chat-menu";
const NAME: &str = "name";

impl Screen {
    pub(super) fn opens_menu(&mut self, id: String, place: Place, at: Option<PointerPress>) {
        self.menu = Some(Menu { id, place, at });
    }

    /// The chat that `waja` calls so, if the app has it.
    fn chat_of(&self, id: &str) -> Option<&Chat> {
        self.shell.chats().iter().find(|chat| chat.id.as_deref() == Some(id))
    }

    /// Whether there is such a chat, in the list or not.
    fn knows(&self, id: &str) -> bool {
        self.chat_of(id).is_some() || self.shell.list().iter().any(|item| item.id == id)
    }

    /// The menu that is open, while there is its chat.
    pub(super) fn open_menu(&self) -> Option<&Menu> {
        self.menu.as_ref().filter(|menu| self.knows(&menu.id))
    }

    /// What is asked in a dialog, while there is the chat, the agent or the form that it is about.
    fn asks(&self) -> Option<&Sure> {
        self.sure.as_ref().filter(|sure| match sure {
            Sure::Leave(_) => self.has_unsaved(), // it may have been saved meanwhile
            Sure::Replace(_) => self.sees_agent_form(),
            Sure::DeleteAgent { id } | Sure::ResetAgent { id } => self.shell.agent(id).is_some(),
            Sure::DisconnectApp { id } => self.shell.app(id).is_some_and(|app| app.state != AppState::Off),
            Sure::DeleteRoom { id } => self.shell.room(id).is_some_and(|room| !room.goes),
            // nobody is stopped for it: whoever began to work meanwhile goes on
            Sure::ClearRoom { id } => self.shell.room(id).is_some_and(|room| room.is_quiet()),
            Sure::TakeOut { room, agent } => self
                .shell
                .room(room)
                .is_some_and(|room| room.item.agents.contains(agent)),
            Sure::DeleteSkill { .. } => self.sees_skill_form(),
            Sure::Background(asks) => asks.holds(self.shell.tie()),
            _ => sure.chat().is_none_or(|id| self.knows(id)),
        })
    }

    /// The buttons of the dialog that is open.
    pub(super) fn sure_buttons(&self) -> Option<&'static [&'static str]> {
        self.asks().map(|sure| sure.buttons(self.shell.tie()))
    }

    fn is_elsewhere(&self, id: &str) -> bool {
        let listed = || self.shell.list().iter().any(|item| item.id == id && item.open);
        self.chat_of(id)
            .map_or_else(listed, |chat| chat.trouble == Some(Trouble::OpenElsewhere))
    }

    // ---- its name ----

    fn begin_naming(&mut self, tx: &mut Tx) {
        if let Some(Menu { id, place, .. }) = self.menu.take() {
            self.name_anew(id, place);
            tx.focus_when_shown(NAME, false);
        }
    }

    pub(super) fn name_anew(&mut self, id: String, place: Place) {
        let listed = self.shell.list().iter().find(|item| item.id == id);
        let title = self.chat_of(&id).map(|chat| &chat.title);
        let title = title.or(listed.map(|item| &item.title)).cloned().unwrap_or_default();
        let mut edit = TextEdit::new(&title);
        edit.set_selection(0, title.len());
        self.naming = Some(Naming { id, place, edit });
    }

    fn name_it(&mut self, tx: &mut Tx) {
        let Some(naming) = &self.naming else { return };
        let (chat, title) = (naming.id.clone(), naming.edit.text.clone());
        self.act(
            Action::Rename {
                chat: chat.clone(),
                title,
            },
            tx,
        );
        // a name that is refused at once stays to be corrected
        let note = self
            .chat_of(&chat)
            .map_or(self.shell.list_note(), |chat| chat.note.as_deref());
        let refused = [words::TITLE_EMPTY, words::ONE_LINE, words::TITLE_TOO_LONG];
        if !note.is_some_and(|note| refused.contains(&note)) {
            self.end_naming(tx);
        }
    }

    /// Its field goes, and with it the keyboard.
    fn end_naming(&mut self, tx: &mut Tx) {
        self.naming = None;
        self.back_to_field(tx);
    }

    // ---- what is asked first ----

    /// Asks this as soon as it is known whether something runs in the terminals of its chat.
    fn asks_soon(&mut self, sure: Sure, tx: &mut Tx) {
        let slot = sure.chat().and_then(|id| self.chat_of(id)).map(|chat| chat.slot);
        self.soon = Some(sure);
        match slot {
            Some(slot) => self.act(Action::Look { slot }, tx),
            None => self.comes_to_ask(),
        }
    }

    /// Something has happened: it may be known now.
    pub(super) fn comes_to_ask(&mut self) {
        if let Some(Sure::FullAccess(Some(job))) = self.sure
            && super::permissions::target(self) != Some(job)
        {
            self.sure = None;
        }
        let Some(mut sure) = self.soon.take() else { return };
        let chat = sure.chat().and_then(|id| self.chat_of(id));
        if chat.is_some_and(Chat::is_looked_at) {
            self.soon = Some(sure);
            return;
        }
        let runs = chat.is_some_and(|chat| chat.works() || chat.leaves_open());
        if let Sure::ToTerminal { stops, .. } = &mut sure {
            *stops = runs;
        }
        self.sure = Some(sure);
    }

    /// Do not carry a quit or permission confirmation across window closes.
    pub(super) fn asks_quit_no_more(&mut self) {
        self.sure.take_if(|sure| {
            matches!(
                sure,
                Sure::Background(Asks::Quit { .. } | Asks::Notify) | Sure::FullAccess(_) | Sure::Leave(_)
            )
        });
    }

    pub(super) fn ask_before_deleting(&mut self, tx: &mut Tx) {
        if let Some(Menu { id, .. }) = self.menu.take() {
            self.asks_soon(Sure::Delete { id }, tx);
        }
    }

    fn ask_before_the_terminal(&mut self, tx: &mut Tx) {
        if let Some(Menu { id, .. }) = self.menu.take() {
            self.asks_soon(Sure::ToTerminal { id, stops: false }, tx);
        }
    }

    /// The shell wants to know whether a chat is to be stopped for the terminal.
    pub fn ask_to_terminal(&mut self, slot: Slot) {
        let id = self.shell.chat(slot).and_then(|chat| chat.id.clone());
        self.sure = id.map(|id| Sure::ToTerminal { id, stops: true });
    }

    pub(super) fn do_it(&mut self, key: &str, tx: &mut Tx) {
        if !self.is_meant(key, tx) {
            return;
        }
        match self.sure.take() {
            Some(Sure::FullAccess(Some(job))) => {
                if super::permissions::target(self) == Some(job) {
                    self.act(
                        Action::ConfirmFullAccess {
                            slot: job.slot,
                            generation: job.generation,
                        },
                        tx,
                    );
                }
            }
            Some(Sure::FullAccess(None)) => self.act(Action::SetPermission(waja_protocol::PermissionMode::Bypass), tx),
            Some(Sure::Delete { id }) => self.act(Action::Delete { chat: id }, tx),
            Some(Sure::ToTerminal { id, stops }) => self.hand_over(id, stops, tx),
            Some(Sure::DeleteAgent { id }) => self.does_to_agent(id, AgentOrder::Delete, tx),
            Some(Sure::ResetAgent { id }) => self.does_to_agent(id, AgentOrder::Reset, tx),
            Some(Sure::DisconnectApp { id }) => self.disconnects(id, tx),
            Some(Sure::DeleteRoom { id }) => self.act(Action::DeleteRoom { room: id }, tx),
            Some(Sure::ClearRoom { id }) => self.act(Action::ClearRoom { room: id }, tx),
            Some(Sure::TakeOut { room, agent }) => self.takes_out_now(room, agent, tx),
            Some(Sure::DeleteSkill { name }) => self.deletes_skill(name, tx),
            Some(Sure::Leave(go)) => self.throw_away(go, tx),
            Some(Sure::Replace(with)) => self.replace_words(with, tx),
            Some(Sure::Background(asks)) => self.answers(asks, key, tx),
            None => {}
        }
    }

    fn hand_over(&mut self, id: String, stops: bool, tx: &mut Tx) {
        if self.chat_of(&id).is_none() {
            self.act(Action::Pick { chat: id.clone() }, tx); // the app has to have it
        }
        let Some(slot) = self.chat_of(&id).map(|chat| chat.slot) else {
            return;
        };
        let action = if stops {
            Action::ToTerminalNow { slot }
        } else {
            Action::ToTerminal { slot }
        };
        self.act(action, tx);
    }
}

/// The button of the menu, above the conversation of the chat `id`.
pub fn menu_button(on: &Ground, id: &str) -> El {
    let lang = on.lang;
    let id = id.to_string();
    let button = parts::button(on, Kind::Plain, lang.text(words::CHAT_MENU))
        .ghost()
        .round(&icons::MORE)
        .on_press(move |s: &mut Screen| s.opens_menu(id.clone(), Place::Head, None))
        .build();
    rune_kit::Menu::new(MENU).trigger(button).build_trigger(&on.kit)
}

pub fn menu(s: &Screen, on: &Ground, over: &mut Vec<El>) {
    let lang = on.lang;
    let Some(menu) = s.open_menu() else { return };
    let item = |name: &str, icon| MenuItem::new(name).lead(parts::icon(icon, on.ink));
    let mut all = rune_kit::Menu::new(MENU)
        .label(lang.text(words::CHAT_MENU))
        .open(true)
        // its button stands after the title, so there is room at the right of it
        .placement(if menu.place == Place::Head {
            Placement::BottomStart
        } else {
            Placement::BottomEnd
        })
        .min_width(220.0)
        .on_close(|s: &mut Screen| s.menu = None)
        .item(
            item(lang.text(words::RENAME), &icons::RENAME)
                .on_select_tx(|s: &mut Screen, tx: &mut Tx| s.begin_naming(tx)),
        );
    let key = format!("chat-{}", menu.id);
    let label = if s.sidebar.order.pins.contains(&key) {
        "เลิกปักหมุดแชท"
    } else {
        "ปักหมุดแชท"
    };
    all = all.item(item(lang.text(label), &icons::PIN).on_select(move |s: &mut Screen| {
        s.menu = None;
        s.toggle_pin(&key);
    }));
    if let Some(at) = &menu.at {
        all = all.at(at.x, at.y);
    }
    if !s.is_elsewhere(&menu.id) {
        all = all.item(
            item(lang.text(words::TO_TERMINAL), &icons::TERMINAL)
                .on_select_tx(|s: &mut Screen, tx: &mut Tx| s.ask_before_the_terminal(tx)),
        );
        let id = menu.id.clone();
        all = all.item(
            item(lang.text(words::SCHEDULE_IT), &icons::CLOCK)
                .on_select_tx(move |s: &mut Screen, tx: &mut Tx| s.schedules_chat(id.clone(), tx)),
        );
    }
    all.separator()
        .item(
            MenuItem::new(lang.text(words::DELETE))
                .lead(parts::icon(&icons::DELETE, on.bad))
                .danger(true)
                .on_select_tx(|s: &mut Screen, tx: &mut Tx| s.ask_before_deleting(tx)),
        )
        .build_overlay(&on.kit, over);
}

/// The field for the name, in the place of the title.
pub fn name_field(on: &Ground, naming: &Naming) -> El {
    let lang = on.lang;
    let input = TextInput::new(&naming.edit)
        .height(if naming.place == Place::List {
            super::side::ROW
        } else {
            44.
        })
        .label(lang.text(words::NAME))
        .placeholder(lang.text(words::NAME))
        .width(None)
        .on_edit_opt(|s: &mut Screen| Some(&mut s.naming.as_mut()?.edit))
        .on_submit(|s: &mut Screen, tx: &mut Tx| s.name_it(tx))
        .on_key_preview(|s: &mut Screen, event: &KeyEvent, tx: &mut Tx| {
            let composes = s.naming.as_ref().is_some_and(|naming| naming.edit.is_composing());
            let ends = event.key == Key::Escape && !composes;
            if ends {
                s.end_naming(tx);
            }
            ends
        });
    let save = parts::button(on, Kind::First, lang.text(words::SAVE))
        .small()
        .round(&icons::DONE)
        .on_press(|s: &mut Screen, tx: &mut Tx| s.name_it(tx));
    let cancel = parts::button(on, Kind::Plain, lang.text(words::CANCEL))
        .small()
        .round(&icons::CLOSE)
        .on_press(|s: &mut Screen, tx: &mut Tx| s.end_naming(tx));
    // the list is narrow, and Escape does the same
    let cancel = (naming.place == Place::Head).then(|| cancel.build());
    row()
        .w_full()
        .gap(6.0)
        .items_center()
        .child(parts::field(on, input).key(NAME).grow(1.0).w(0.0))
        .child(save.build())
        .children(cancel)
}

pub fn dialog(s: &Screen, on: &Ground, over: &mut Vec<El>) {
    let lang = on.lang;
    let Some(sure) = s.asks() else { return };
    let of = sure.chat().and_then(|id| s.chat_of(id));
    let works = of.is_some_and(Chat::works);
    // a chat that works says so, and that tells enough
    let open = (!works && of.is_some_and(Chat::leaves_open)).then_some(lang.text(words::OPEN_STOPS));
    let (mut goes, mut leads) = (vec![], vec![]);
    let mut first = false; // whether something else has to be done before
    let (title, says, kind, name) = match sure {
        Sure::FullAccess(_) => {
            let (title, label) = if lang.english() {
                ("Turn on Full Access?", "Confirm")
            } else {
                ("เปิดสิทธิ์เข้าถึงเต็มรูปแบบไหม", "ยืนยัน")
            };
            (title.into(), [None, None], Kind::Danger, label)
        }
        Sure::Delete { id } => {
            let threads = s.shell.threads_of_chat(id).count();
            goes.extend((threads > 0).then(|| lang.threads_go(threads)));
            first = s.shell.a_thread_works(id);
            goes.extend(first.then(|| lang.text(words::THREADS_WORK).to_owned()));
            let left = s.shell.threads_there(id).any(Chat::leaves_open);
            let open = open.or(left.then_some(lang.text(words::OPEN_STOPS)));
            let stops = works.then_some(lang.text(words::DELETE_STOPS)).or(open);
            let says = [Some(lang.text(words::DELETE_MEANS)), stops];
            (
                lang.text(words::DELETE_ASKS).to_string(),
                says,
                Kind::Danger,
                lang.text(words::DELETE),
            )
        }
        Sure::ToTerminal { stops, .. } => {
            let (more, name) = if *stops {
                (
                    open.unwrap_or(lang.text(words::TERMINAL_STOPS)),
                    lang.text(words::STOP_AND_COPY),
                )
            } else {
                (lang.text(words::TERMINAL_COPIES), lang.text(words::COPY_COMMAND))
            };
            let says = [Some(lang.text(words::TERMINAL_MEANS)), Some(more)];
            (lang.text(words::TERMINAL_ASKS).to_string(), says, Kind::First, name)
        }
        Sure::DeleteAgent { id } => {
            goes = with_agent(s, on, id);
            leads = led_by(s, id);
            let closes = "แชทที่เปิดอยู่จะถูกปิด รวมถึงสิ่งที่ยังรันในเทอร์มินัลของแชทนั้น";
            let closes = s.shell.deleting_closes(id).then(|| lang.text(closes));
            (
                lang.deletes_agent(&s.agent_called(id)),
                [Some(lang.text("คำสั่งและความจำถูกลบถาวร")), closes],
                Kind::Danger,
                lang.text("ลบเอเจนต์"),
            )
        }
        Sure::ResetAgent { id } => {
            let says = [
                Some(lang.text("สิ่งที่คุณแก้ไว้จะหายไป และเอเจนต์กลับเป็นอย่างที่มากับ Waja")),
                Some(lang.text("ความจำยังอยู่")),
            ];
            let title = lang.resets_agent(&s.agent_called(id));
            (title, says, Kind::Danger, lang.text("คืนค่าเดิม"))
        }
        Sure::DisconnectApp { id } => {
            let name = s
                .shell
                .app(id)
                .map_or(id.as_str(), |app| super::market::title(lang, app));
            let who = s.with_app(id);
            goes = (!who.is_empty())
                .then(|| lang.app_is_used_by(&who.join(" · ")))
                .into_iter()
                .collect();
            let says = "กุญแจเข้าระบบถูกลบจากเครื่องนี้ สิ่งที่ตั้งไว้ให้เครื่องมือยังอยู่ และกลับมาเมื่อเชื่อมใหม่";
            let title = lang.disconnects_app(&parts::honest(name));
            let is_own = s.shell.app(id).is_some_and(|app| !app.builtin);
            let stays = is_own.then(|| lang.text("สิ่งที่คุณเขียนเพิ่มไว้ใน config.json จะถูกปิดไว้ ไม่ถูกลบ"));
            (
                title,
                [Some(lang.text(says)), stays],
                Kind::Danger,
                lang.text("เลิกเชื่อม"),
            )
        }
        Sure::DeleteRoom { id } => {
            let room = s.shell.room(id);
            let name = room.as_ref().map_or(id.as_str(), |room| &room.item.name);
            let works = room.as_ref().and_then(|room| room.now);
            let stops = works.is_some_and(|now| !now.agents.is_empty());
            let says = "บทสนทนาของเอเจนต์ในห้องและเธรดถูกลบด้วย ไฟล์ในโฟลเดอร์งานไม่ถูกแตะ";
            (
                lang.deletes_room(&parts::honest(name)),
                [Some(lang.text(says)), stops.then(|| lang.text("งานที่ทำอยู่ในห้องจะหยุด"))],
                Kind::Danger,
                lang.text("ลบห้อง"),
            )
        }
        Sure::ClearRoom { id } => {
            let room = s.shell.room(id);
            let name = room.as_ref().map_or(id.as_str(), |room| &room.item.name);
            let threads = room.as_ref().map_or(0, |room| room.item.threads.len());
            goes = (threads > 0)
                .then(|| lang.threads_of_room_go(threads))
                .into_iter()
                .collect();
            goes.push(lang.text("คำสั่งที่ค้างในเทอร์มินัลของห้องนี้จะหยุด").into());
            let says = "ข้อความในห้องและบทสนทนาของเอเจนต์ถูกลบถาวร กู้คืนไม่ได้";
            let stays = "ห้อง ค่าที่ตั้งไว้ ความจำ งานตามเวลา สมาชิก และไฟล์ในโฟลเดอร์งานยังอยู่";
            (
                lang.clears_room(&parts::honest(name)),
                [Some(lang.text(says)), Some(lang.text(stays))],
                Kind::Danger,
                lang.text("ลบประวัติ"),
            )
        }
        Sure::TakeOut { agent, .. } => (
            format!("{}?", lang.takes_out(&s.agent_called(agent))),
            [
                Some(lang.text("งานที่เอเจนต์นี้ทำหรือรอคำตอบอยู่ในห้องจะหยุด")),
                Some(lang.text("เธรดของเอเจนต์นี้ในห้องหยุดด้วย")),
            ],
            Kind::Danger,
            lang.text("นำออก"),
        ),
        Sure::DeleteSkill { name } => {
            let (title, copy, who) = s.skill_goes(name);
            goes = vec![copy];
            goes.extend((!who.is_empty()).then(|| lang.app_is_used_by(&who.join(" · "))));
            (
                lang.deletes_skill(&title),
                [None, None],
                Kind::Danger,
                lang.text("ลบทักษะ"),
            )
        }
        Sure::Leave(_) => (
            lang.text("ทิ้งสิ่งที่แก้ไว้ไหม").into(),
            [
                Some(lang.text(if s.sees_skill_form() {
                    "สิ่งที่พิมพ์ไว้ในฟอร์มของทักษะจะหายไป"
                } else {
                    "สิ่งที่พิมพ์และเลือกไว้ในฟอร์มของเอเจนต์จะหายไป"
                })),
                None,
            ],
            Kind::Danger,
            lang.text("ทิ้ง"),
        ),
        Sure::Replace(with) => {
            let (title, says) = match with {
                With::Draft => ("แทนที่คำสั่งที่มีอยู่ไหม", "ร่างจาก Waja จะมาแทนคำสั่งในช่องนี้"),
                With::Agent { .. } => ("แทนที่หน้าที่และคำสั่งที่มีอยู่ไหม", "ค่าของเอเจนต์ที่เลือกจะมาแทนสิ่งที่พิมพ์ไว้ ชื่อยังอยู่"),
            };
            let says = [Some(lang.text(says)), None];
            (lang.text(title).into(), says, Kind::First, lang.text("แทนที่"))
        }
        Sure::Background(asks) => return background::dialog(s, on, asks, over),
    };
    let key = sure.buttons(s.shell.tie())[0];
    let chat = sure.chat().and_then(|id| s.title_of(id));
    let not = match sure {
        Sure::Leave(_) => lang.text("แก้ต่อ"),
        _ => lang.text(words::CANCEL),
    };
    let line = |says: &str| text(says).font(look::TEXT).color(on.ink).wrap().w_full();
    let cancel = parts::button(on, Kind::Plain, not)
        .on_press(|s: &mut Screen| s.sure = None)
        .build();
    // what goes with an agent is told first, as it is now
    let waits = matches!(sure, Sure::DeleteAgent { .. }) && (s.shell.asks_agent() || s.shell.no_agent().is_some());
    let waits = waits || first || !leads.is_empty();
    let does_it = parts::button(on, kind, name).off(waits);
    let full = matches!(sure, Sure::FullAccess(_));
    let does_it = if full { does_it.icon(&icons::WARNING) } else { does_it }
        .on_press(move |s: &mut Screen, tx: &mut Tx| s.do_it(key, tx))
        .build();
    let does_it = if full {
        let red = look::toward(on.paper, on.bad, 0.14);
        does_it.fill(red).hover_fill(on.touched(red))
    } else {
        does_it
    };
    let actions = row()
        .w_full()
        .pt(8.)
        .gap(10.)
        .flex_wrap()
        .justify_end()
        .child(cancel.key("sure-not")) // the first one gets the keyboard
        .child(s.careful(does_it, key, None));
    let body = if full {
        super::permissions::warning(on, &title, actions, sure)
    } else {
        col()
            .w_full()
            .gap(8.)
            .children(chat.map(|title| parts::strong(title, on.mute).truncate_middle().w_full()))
            .children(says.into_iter().flatten().map(line))
            .children(goes.iter().map(|says| line(says)))
            .children((!leads.is_empty()).then(|| {
                let names: Vec<&str> = leads.iter().map(|(name, _)| name.as_str()).collect();
                line(&lang.needs_another_lead(&names.join(", ")))
            }))
            .children(leads.into_iter().filter_map(|(name, id)| {
                let id = id?;
                let way = parts::button(on, Kind::Plain, lang.changes_room(&name))
                    .icon(&icons::ROOM)
                    .on_press(move |s: &mut Screen, tx: &mut Tx| {
                        s.sure = None;
                        s.open_room(&id, tx);
                        s.opens_room_settings(For::Members, tx);
                    });
                Some(way.build().max_w_frac(1.))
            }))
            .child(actions)
    };
    // a dialog keeps its presses and its keys to itself
    let body = still::hears_keys::<Screen>(still::hears::<Screen>(body));
    Dialog::alert("sure", title)
        .open(true)
        .fit()
        .header(!full)
        .body_padded(!full)
        .body_scrollable(full)
        .width(if full { 520. } else { 440. })
        .close_button(false)
        .on_close(|s: &mut Screen| s.sure = None)
        .child(body)
        .build(&on.kit, over);
}

/// What goes with an agent that is deleted and what stays, or why that is not known.
fn with_agent(s: &Screen, on: &Ground, id: &str) -> Vec<String> {
    let lang = on.lang;
    if let Some(why) = s.shell.no_agent().filter(|_| !s.shell.asks_agent()) {
        return vec![parts::honest(why)];
    }
    let Some(detail) = s.shell.agent_detail(id) else {
        return vec![lang.text("กำลังนับแชทและงานตามเวลา").into()];
    };
    let chats = (detail.chats > 0).then(|| lang.chats_stay(detail.chats));
    let schedules = (detail.schedules > 0).then(|| lang.schedules_go(detail.schedules));
    let rooms = (detail.rooms > 0).then(|| lang.leaves_rooms(detail.rooms));
    chats.into_iter().chain(schedules).chain(rooms).collect()
}

/// The names of the rooms with others in them in which this agent answers what calls nobody, and which room
/// that is, if the app knows it. The agent cannot go before somebody else does that.
fn led_by(s: &Screen, id: &str) -> Vec<(String, Option<String>)> {
    let names = s.shell.agent_detail(id).map(|detail| detail.leads.as_slice());
    let own = |name: &String| {
        let mut all = s.shell.rooms().iter();
        let room = all.find(|room| room.name == *name && room.lead.as_deref() == Some(id))?;
        Some(room.id.clone())
    };
    let names = names.unwrap_or_default().iter();
    names.map(|name| (parts::honest(name), own(name))).collect()
}

impl Screen {
    fn title_of(&self, id: &str) -> Option<String> {
        let listed = self.shell.list().iter().find(|item| item.id == id);
        let title = self
            .chat_of(id)
            .map(|chat| card::title(self.shell.settings().language, chat));
        title.or_else(|| Some(listed?.title.clone()).filter(|title| !title.is_empty()))
    }
}
