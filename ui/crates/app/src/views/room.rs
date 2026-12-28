//! The page of a room: who is in it, what was said there, what goes on, and the field for the user.
//!
//! [`board`] draws the lines, [`mention`] the names that can be called, [`form`] makes a room and
//! [`settings`] changes it. [`thread`] is what stands beside a room or a chat, and [`begin`] the form for a new one.

pub(super) mod begin;
mod board;
mod form;
mod mention;
pub(super) mod settings;
pub(super) mod thread;

pub(super) use board::told;
pub(super) use form::form_of;

use rune::{El, KeyEvent, TextEdit, Tx, col, el, row, text};
use rune_kit::{MenuItem, Placement, TextArea, TextAreaMetrics};

use super::composer::{self, Menu, toggle};
use super::panel::Tab;
use super::parts::{self, Kind, icons, line, small};
use super::sure::Sure;
use super::window::Screen;
use super::{agents, art, permissions, talk};
use crate::card;
use crate::chat::{Chat, Slot};
use crate::look::{self, Ground, Look};
use crate::port::{RoomNews, RoomsIn};
use crate::shell::{Action, Event, Page, RoomView};
use crate::words;

/// The field for a message to the room.
pub(super) const FIELD: &str = "room-message";
/// The card around it, on which the list of the names stands.
const CARD: &str = "room-field";
const HEAD: f32 = 48.;
/// How wide the field gets, with what stays free beside it.
const WRITE: f32 = 744.;
const BESIDE: f32 = 12.;
/// What Rune's editor has around its words.
const EDITOR: f32 = 8.;
/// Below this height what was said needs the room of everything else.
const LOW: f32 = 640.;
/// So many faces stand in the head.
const FACES: usize = 4;

/// What the window knows of the rooms beside what the shell does.
#[derive(Default)]
pub(super) struct Room {
    /// The room whose text is in the field, and that text as the shell had it last.
    of: String,
    text: String,
    edit: TextEdit,
    names: mention::Names,
    forms: form::Forms,
    settings: settings::Settings,
    begin: begin::Begin,
}

impl Room {
    /// Whether something was typed or chosen in the dialog that is open.
    pub(super) fn has_unsaved(&self) -> bool {
        self.forms.has_unsaved() || self.begin.has_unsaved()
    }

    /// Whether a dialog of the rooms lies over the window.
    pub(super) fn covers(&self) -> bool {
        self.forms.is_open() || self.begin.is_open()
    }
}

/// The conversation of a room.
fn log(id: &str) -> String {
    format!("room-log-{id}")
}

// ---- what the user does ----

impl Screen {
    pub(super) fn open_room(&mut self, id: &str, tx: &mut Tx) {
        self.lists = false;
        self.act(Action::OpenRoom { room: id.into() }, tx);
    }

    /// Whether the conversation of this chat is before the user, also as a part of its room.
    pub(super) fn sees(&self, slot: Slot) -> bool {
        if self.thread_here() == Some(slot) {
            return true;
        }
        match self.shell.page() {
            Page::Chat => self.shell.shown() == Some(slot),
            Page::Room => {
                let of = |chat: &Chat| !chat.thread && chat.room.as_deref() == self.shell.open_room();
                self.shell.chat(slot).is_some_and(of)
            }
            Page::Needs | Page::Setup => false,
        }
    }

    /// The chat whose question with answers to choose from is seen. There is one at a time, as they have
    /// the same keys.
    pub(super) fn choice_here(&self) -> Option<Slot> {
        let asks = |slot: &Slot| self.shell.chat(*slot).is_some_and(|chat| chat.choice.is_some());
        let shown = self.shell.shown().filter(|_| self.shell.page() == Page::Chat);
        let first = shown.or(self.thread_here()).filter(asks);
        let first = first.or(self.thread_here().filter(asks));
        first.or_else(|| {
            let room = self.room_here()?;
            board::members_at_work(self, &room).map(|chat| chat.slot).find(asks)
        })
    }

    /// The room in the window, if it is there.
    fn room_here(&self) -> Option<RoomView<'_>> {
        self.shell.room(self.shell.open_room()?)
    }

    /// Another text for the field, when the window shows another room by now, or its text was sent.
    fn other_room_text(&self) -> Option<TextEdit> {
        let room = self.room_here()?;
        (room.item.id != self.room.of || room.draft != self.room.text).then(|| {
            let mut edit = TextEdit::new(room.draft);
            edit.focused = self.room.edit.focused;
            edit
        })
    }

    /// What the field shows.
    fn room_text<R>(&self, show: impl FnOnce(&TextEdit) -> R) -> R {
        show(self.other_room_text().as_ref().unwrap_or(&self.room.edit))
    }

    fn room_edit(&mut self) -> &mut TextEdit {
        if let Some(edit) = self.other_room_text() {
            let of = self.shell.open_room().unwrap_or_default().to_owned();
            let text = edit.text.clone();
            let names = mention::Names::default();
            (self.room.of, self.room.text, self.room.edit, self.room.names) = (of, text, edit, names);
        }
        &mut self.room.edit
    }

    /// Something else stands in the field.
    fn typed_in_room(&mut self, tx: &mut Tx) {
        self.studio.composer = None;
        let text = self.room_edit().text.clone();
        self.room.text.clone_from(&text);
        self.names_typed();
        let room = self.room.of.clone();
        self.act(Action::TypeInRoom { room, text }, tx);
    }

    /// Puts this below what is typed already.
    pub(super) fn adds_in_room(&mut self, text: &str, tx: &mut Tx) {
        let edit = self.room_edit();
        edit.set_caret(edit.text.len());
        if !edit.text.is_empty() && !edit.text.ends_with(char::is_whitespace) {
            edit.insert("\n");
        }
        edit.insert(text);
        self.typed_in_room(tx);
        tx.focus_when_shown(FIELD, false);
    }

    /// Puts this into the empty field.
    pub(super) fn writes_in_room(&mut self, text: &str, tx: &mut Tx) {
        let edit = self.room_edit();
        edit.set_caret(edit.text.len());
        edit.insert(text);
        self.typed_in_room(tx);
    }

    /// The keys that the list of the names wants, or what is suggested.
    fn room_key(&mut self, event: &KeyEvent, tx: &mut Tx) -> bool {
        self.names_key(event, tx) || self.follow_up_key(event, tx)
    }

    fn says_in_room(&mut self, tx: &mut Tx) {
        let Some(room) = self.shell.open_room().map(str::to_owned) else {
            return;
        };
        self.studio.composer = None;
        self.act(Action::SayInRoom { room: room.clone() }, tx);
        tx.scroll_to_bottom(log(&room));
    }

    /// Writes the name of an agent in front of the text, unless that calls it already.
    fn calls_in_room(&mut self, id: &str, tx: &mut Tx) {
        self.studio.composer = None;
        let Some(room) = self.room_here() else { return };
        let cast = self.shell.cast(room.item);
        if !waja_protocol::addressed(room.draft, &cast).iter().any(|one| one == id) {
            let name = format!("{} ", waja_protocol::mention(id, &cast));
            let edit = self.room_edit();
            edit.set_caret(0);
            edit.insert(&name);
            edit.set_caret(edit.text.len());
            self.typed_in_room(tx);
        }
        tx.focus_when_shown(FIELD, false);
    }

    /// What a screen reader is told when somebody writes in the room that is seen.
    pub(super) fn said_in_room(&self, event: &Event) -> Option<String> {
        let Event::Rooms(RoomNews::Line { room, line }) = event else {
            return None;
        };
        let from = line.from.as_deref().filter(|_| self.shell.open_room() == Some(room))?;
        let text = card::plain(&line.text);
        Some(format!("{}: {text}", agents::who(self, Some(from), from).0))
    }

    /// Keeps how far the room in the window was read. Whether that is news.
    pub(super) fn reads_room(&mut self) -> bool {
        let seen = self.host.as_ref().is_some_and(|host| host.visible_time().is_some());
        let Some((id, last)) = self.room_here().map(|room| (room.item.id.clone(), room.item.last)) else {
            return false;
        };
        let lists = self.narrow.get() && self.lists;
        let order = &mut self.sidebar.order;
        if !seen || lists || order.rooms.get(&id).copied().unwrap_or_default() >= last {
            return false;
        }
        order
            .rooms
            .retain(|id, _| self.shell.rooms().iter().any(|item| item.id == *id));
        order.rooms.insert(id, last);
        self.save_sidebar();
        true
    }
}

/// The dialogs of the rooms and the threads.
pub(super) fn dialog(s: &Screen, on: &Ground, over: &mut Vec<El>) {
    form::dialog(s, on, over);
    begin::dialog(s, on, over);
}

/// For a picture: the keyboard is in the field, behind what is typed.
pub(super) fn calls(s: &mut Screen) {
    let edit = s.room_edit();
    edit.set_caret(edit.text.len());
    edit.focused = true;
}

// ---- the page ----

/// The room that is open, on a page of this size. `touch` tells that no pointer can rest on anything.
/// `inset` is what the buttons of the window take at the start of the head.
pub fn page(s: &Screen, look: &Look, (wide, high): (f32, f32), (narrow, touch): (bool, bool), inset: f32) -> El {
    let on = &look.window;
    let lang = on.lang;
    let Some(room) = s.room_here() else {
        return col()
            .w_full()
            .h_full()
            .center()
            .child(small(lang.text("ไม่มีห้องนี้แล้ว"), on.mute));
    };
    let margin = talk::margin(wide);
    let note = |key, says: &str| parts::why(on, key, says, margin).max_h(if high < LOW { 44. } else { 84. });
    let notes = room.note.map(|why| note("note-room", lang.text(why)));
    let broken = room.item.broken.as_deref().map(|why| {
        let why = format!("{}: {}", lang.cannot_use("room.json"), parts::honest(why));
        note("broken-room", &why)
    });
    let own = s.note.as_ref().map(|says| note("note-window", says));
    col()
        .w_full()
        .h_full()
        .child(head(s, on, &room, (narrow, wide), inset))
        .child(el().w_full().h(1.).fill(on.soft_border()))
        .child(
            col()
                .w_full()
                .grow(1.)
                .min_h(0.)
                .child(board::board(s, look, &room, (wide, high), touch)),
        )
        .children(silent(s, on, &room, margin))
        .children(rests(on, &room, margin))
        .children(notes.into_iter().chain(broken).chain(own))
        .child(
            row()
                .w_full()
                .justify_center()
                .child(field(s, look, &room, high, wide).max_w(WRITE)),
        )
}

fn head(s: &Screen, on: &Ground, room: &RoomView, (narrow, wide): (bool, f32), inset: f32) -> El {
    /// Below this width the folder has no room beside the name.
    const FOLDER_FROM: f32 = 520.;
    /// And below this one what the room is for.
    const TITLE_FROM: f32 = 640.;
    let lang = on.lang;
    let item = room.item;
    let lists = narrow.then(|| {
        parts::button(on, Kind::Plain, lang.text(words::ALL_CHATS))
            .ghost()
            .round(&icons::LIST)
            .on_press(|s: &mut Screen| s.lists = true)
            .build()
    });
    let folder = parts::honest(&card::tilde(&item.folder, &s.home));
    let folder = (wide >= FOLDER_FROM).then(|| {
        let name = parts::honest(super::side::project_name(s, on, &item.folder));
        row()
            .role("group")
            .label(folder.clone())
            .help(folder)
            .gap(6.)
            .items_center()
            .shrink()
            .min_w(0.)
            .child(rune::icon(&icons::FOLDER, 16.).color(on.icon_mute()).a11y_hidden())
            .child(line(name, on.mute).truncate_fade().shrink().a11y_hidden())
    });
    let add = parts::button(on, Kind::Plain, lang.text("เพิ่มเอเจนต์"))
        .ghost()
        .round(&icons::NEW)
        .on_press(|s: &mut Screen, tx: &mut Tx| s.opens_room_settings(settings::For::Adds, tx))
        .build();
    let picture = match &item.rules.look {
        Some(look) => art::agent(s, &item.id, look, 20.),
        None => rune::icon(&icons::ROOM, 16.).color(on.icon_mute()).a11y_hidden(),
    };
    let title = item.rules.title.as_str();
    let title = (wide >= TITLE_FROM && !title.is_empty()).then(|| {
        line(parts::honest(title), on.mute)
            .key("room-title")
            .truncate_fade()
            .shrink()
            .min_w(0.)
    });
    let faces = item.agents.iter().take(FACES).enumerate().map(|(n, id)| {
        // a gap round each has the ground of the page
        el().size(26., 26.)
            .center()
            .radius(13.)
            .fill(on.paper)
            .ml(if n == 0 { 0. } else { -8. })
            .child(agents::face(s, Some(id), id, 22.))
    });
    let faces = row()
        .role("button")
        .label(lang.text("เอเจนต์ในห้อง"))
        .help(lang.text("เอเจนต์ในห้อง"))
        .focusable(true)
        .tab_always(true)
        .h(28.)
        .px(4.)
        .gap(8.)
        .items_center()
        .radius(look::radius::CONTROL)
        .focus_ring(2., -2., on.focus())
        .hover(on.hover())
        .press(on.press())
        .on_press(|s: &mut Screen, tx: &mut Tx| s.opens_room_settings(settings::For::Members, tx))
        .child(row().items_center().children(faces))
        .description(lang.agents_there(item.agents.len()))
        .child(line(item.agents.len().to_string(), on.mute).a11y_hidden());
    let open = s.studio.composer == Some(Menu::Room);
    let more = parts::button(on, Kind::Plain, lang.text("เมนูของห้อง"))
        .ghost()
        .round(&icons::MORE)
        .on_press(|s: &mut Screen| toggle(s, Menu::Room))
        .build();
    let more = rune_kit::Menu::new(MORE)
        .open(open)
        .trigger(more)
        .build_trigger(&on.kit);
    let settings = parts::button(on, Kind::Plain, lang.text("ตั้งค่าห้อง"))
        .ghost()
        .round(&icons::SPLIT)
        .on_press(|s: &mut Screen, tx: &mut Tx| s.toggles_room_settings(tx))
        .build()
        .expanded(s.sees_settings());
    // a note of an agent waits there for the user
    let settings = match room.notes_there().0 {
        waits if waits > 0 && !s.sees_settings() => {
            let dot = el().absolute(22., 4.).size(7., 7.).radius(3.5).fill(on.wait);
            let says = format!("{} · {}", lang.text("ความจำ"), lang.waiting_notes(waits as u64));
            settings.description(says).child(dot)
        }
        _ => settings,
    };
    row()
        .key("head")
        .w_full()
        .h(HEAD)
        .pl(if narrow { 12. } else { 18. + inset })
        .pr(12.)
        .gap(8.)
        .items_center()
        .window_drag_only()
        .children(lists)
        .child(picture)
        .child(
            text(parts::honest(&item.name))
                .key("title")
                .role("heading")
                .font(look::medium(look::TEXT))
                .color(on.ink)
                .truncate_fade()
                .shrink(),
        )
        .children(title)
        .children(folder)
        .child(el().grow(1.))
        .child(faces)
        .child(add)
        .child(more)
        .child(settings)
}

const MORE: &str = "room-menu";
const TO: &str = "room-to";

/// The lists of this page.
pub(super) fn overlay(s: &Screen, on: &Ground, over: &mut Vec<El>) {
    let Some(room) = s.room_here() else { return };
    let lang = on.lang;
    settings::overlay(s, on, over);
    match s.studio.composer {
        Some(Menu::Room) => {
            let goes = room.item.id.clone();
            let mut menu = rune_kit::Menu::new(MORE)
                .open(true)
                .label(lang.text("เมนูของห้อง"))
                .placement(Placement::BottomEnd)
                .min_width(200.)
                .on_close(|s: &mut Screen| s.studio.composer = None)
                .item(
                    MenuItem::new(lang.text("ตั้งค่าห้อง"))
                        .lead(parts::icon(&icons::SLIDERS, on.ink))
                        .on_select_tx(|s: &mut Screen, tx: &mut Tx| s.opens_room_settings(settings::For::All, tx)),
                );
            if s.studio.embedded {
                menu = menu.item(
                    MenuItem::new(lang.text("เบราว์เซอร์"))
                        .lead(parts::icon(&icons::WORLD, on.ink))
                        .on_select(|s: &mut Screen| {
                            s.studio.composer = None;
                            s.select_panel(Tab::Browser);
                        }),
                );
            }
            menu.separator()
                .item(
                    MenuItem::new(lang.text("ลบห้อง"))
                        .lead(parts::icon(&icons::DELETE, on.bad))
                        .danger(true)
                        .on_select(move |s: &mut Screen| {
                            s.studio.composer = None;
                            s.sure = Some(Sure::DeleteRoom { id: goes.clone() });
                        }),
                )
                .build_overlay(&on.kit, over);
        }
        Some(Menu::To) => {
            let menu = composer::list(TO).label(lang.text(mention::PICKS));
            let menu = room.item.agents.iter().fold(menu, |menu, id| {
                let own = id.clone();
                let choose = move |s: &mut Screen, tx: &mut Tx| s.calls_in_room(&own, tx);
                menu.item(
                    MenuItem::new(agents::who(s, Some(id), id).0)
                        .key(format!("to-{id}"))
                        .lead(agents::face(s, Some(id), id, 20.))
                        .checked(room.to.contains(id))
                        .on_select_tx(choose),
                )
            });
            menu.build_overlay(&on.kit, over);
        }
        Some(_) => {}
        None => mention::overlay(s, on, over),
    }
}

// ---- the field ----

/// Somebody still owes the user an answer, and nobody works on it.
fn rests(on: &Ground, room: &RoomView, margin: f32) -> Option<El> {
    let lang = on.lang;
    if !room.rests() || room.is_only_read() || room.goes {
        return None;
    }
    let id = room.item.id.clone();
    let on_we_go = parts::button(on, Kind::Plain, lang.text("ทำต่อ"))
        .low()
        .on_press(move |s: &mut Screen, tx: &mut Tx| {
            s.act(Action::GoOnRoom { room: id.clone() }, tx);
            tx.focus_when_shown(FIELD, false);
        })
        .build();
    Some(
        row()
            .key("rests")
            .w_full()
            .px(margin)
            .pt(4.)
            .gap(10.)
            .items_center()
            .child(
                small(lang.text("ห้องหยุดอยู่ ข้อความล่าสุดของคุณยังไม่ได้คำตอบ"), on.mute)
                    .wrap()
                    .shrink()
                    .min_w(0.),
            )
            .child(on_we_go),
    )
}

/// Those that have not answered another agent, which waits until the user says what comes of it.
fn silent(s: &Screen, on: &Ground, room: &RoomView, margin: f32) -> Option<El> {
    if room.silent().is_empty() || room.is_only_read() || room.goes {
        return None;
    }
    let lang = on.lang;
    let one = |agent: &String| {
        let name = agents::who(s, Some(agent), agent).0;
        let button = |says: &'static str, again: bool| {
            let (room, agent) = (room.item.id.clone(), agent.clone());
            let button = parts::button(on, Kind::Plain, lang.text(says)).low();
            let button = button.on_press(move |s: &mut Screen, tx: &mut Tx| {
                let (room, agent) = (room.clone(), agent.clone());
                s.act(Action::AnswerRoom { room, agent, again }, tx);
                tx.focus_when_shown(FIELD, false);
            });
            button.build().description(lang.has_not_answered(name))
        };
        row()
            .key(format!("silent-{agent}"))
            .w_full()
            .flex_wrap()
            .gap(8.)
            .items_center()
            .child(agents::face(s, Some(agent), agent, 20.))
            .child(small(lang.has_not_answered(name), on.mute).wrap().shrink().min_w(0.))
            .child(button(words::AGAIN, true))
            .child(button("ไปต่อโดยไม่รอ", false))
    };
    Some(
        col()
            .key("silent")
            .role("status")
            .w_full()
            .px(margin)
            .pt(4.)
            .gap(4.)
            .children(room.silent().iter().map(one)),
    )
}

/// How many lines of a message are seen at once.
fn most_lines(high: f32) -> usize {
    (((high - 380.) / 40.) as usize).clamp(2, 7)
}

fn field(s: &Screen, look: &Look, room: &RoomView, high: f32, wide: f32) -> El {
    let lang = look.window.lang;
    let on = &look.write;
    let foot = |what: El, below: Option<&str>| {
        let below = below.map(|says| {
            text(says)
                .font(look::META)
                .color(look.window.mute)
                .wrap()
                .w_full()
                .px(10.)
                .pt(6.)
        });
        col().w_full().px(BESIDE).pt(8.).pb(BESIDE).child(what).children(below)
    };
    let below = match s.shell.rooms_in() {
        RoomsIn::Keeper | RoomsIn::OldKeeper => None,
        RoomsIn::App => Some(lang.text("ห้องหยุดเมื่อปิดแอป")),
        // when it was in the way of something, that is told above
        RoomsIn::Nowhere(why) => (room.note != Some(why)).then(|| lang.text(why)),
    };
    if room.is_only_read() || room.goes {
        let says = match room.item.broken {
            _ if room.goes => "กำลังลบห้อง",
            Some(_) => "ไฟล์ของห้องนี้ใช้ไม่ได้ อ่านได้อย่างเดียว",
            None => "ไม่มีเอเจนต์ในห้องแล้ว อ่านได้อย่างเดียว",
        };
        return foot(shut(look, &icons::ROOM, lang.text(says)), below);
    }
    let names = s.names_here();
    let active = names.as_ref().map(mention::Called::active);
    let works = room.now.is_some_and(|now| !now.agents.is_empty());
    let suggestion = s.follow_up_text();
    let hint = match suggestion {
        Some(suggestion) => suggestion,
        None if works => lang.text(words::MESSAGE_HINT_BUSY),
        None => lang.text("ส่งถึงห้อง พิมพ์ @ เพื่อเลือกคนรับ"),
    };
    let (area, empty) = s.room_text(|edit| {
        let area = TextArea::new(edit)
            .label(lang.text("ข้อความถึงห้อง"))
            .placeholder(hint)
            .on_edit(Screen::room_edit)
            .on_change(Screen::typed_in_room)
            .on_submit(Screen::says_in_room)
            .on_key_preview(Screen::room_key);
        // what is suggested stays out of the text until Tab
        let area = match suggestion {
            Some(_) => area.description(s.follow_up_keys()),
            None => area,
        };
        (editor(on, area, high), edit.text.trim().is_empty())
    });
    let area = match active {
        Some(active) => area.active_descendant(active),
        None => area,
    };
    // one that did not answer keeps the room waiting too
    let goes_on = works || room.now.is_some_and(|now| !now.silent.is_empty());
    let send = if goes_on && empty {
        let id = room.item.id.clone();
        parts::plate(on, true, lang.text("หยุดห้อง"), &icons::STOP)
            .key("stop-room")
            .on_press(move |s: &mut Screen, tx: &mut Tx| {
                s.act(Action::StopRoom { room: id.clone() }, tx);
                tx.focus_when_shown(FIELD, tx.by_keys());
            })
    } else {
        parts::plate(on, !empty && !room.sends, lang.text(words::SEND), &icons::SEND).on_press(
            |s: &mut Screen, tx: &mut Tx| {
                s.says_in_room(tx);
                tx.focus_when_shown(FIELD, tx.by_keys());
            },
        )
    };
    let bar = [
        to(s, on, room, wide),
        permissions::button(s, on, wide < 440.),
        el().grow(1.),
        send,
    ];
    foot(paper(on, area.key(FIELD), bar).key(CARD), below)
}

/// The place for a message, in the way of this page: it grows with what is written, up to a share of the
/// height.
fn editor(on: &Ground, area: TextArea, high: f32) -> El {
    let mut kit = on.kit.clone();
    kit.metrics.text_area = Some(TextAreaMetrics {
        style: look::BUBBLE,
        padding: EDITOR,
    });
    area.width(None)
        .plain()
        .auto_grow(1, most_lines(high))
        .scroll_bar_styled(on.bar())
        .build(&kit)
}

/// The card around it, with a row of buttons below.
fn paper<const N: usize>(on: &Ground, area: El, bar: [El; N]) -> El {
    let bar = row().w_full().h(44.).px(8.).gap(2.).items_center().children(bar);
    let editor = col()
        .w_full()
        .pl(16. - EDITOR)
        .pr(12. - EDITOR)
        .pt(16. - EDITOR)
        .child(area.w_full());
    let card = col().w_full().radius(look::radius::ROW).fill(on.paper);
    on.raised(card.child(editor).child(bar))
}

/// What stands in the place of the field where nothing can be written.
fn shut(look: &Look, icon: &'static rune::Icon, says: &'static str) -> El {
    let on = &look.write;
    row()
        .w_full()
        .min_h(52.)
        .px(16.)
        .gap(10.)
        .items_center()
        .radius(look::radius::ROW)
        .fill(look.panel.paper)
        .child(parts::icon(icon, on.mute))
        .child(text(says).font(look::TEXT).color(on.ink).wrap().grow(1.).w(0.))
}

/// Who will answer what stands in the field, and the way to choose somebody else.
fn to(s: &Screen, on: &Ground, room: &RoomView, wide: f32) -> El {
    let lang = on.lang;
    let first = room.to.first().map(String::as_str).unwrap_or_default();
    let name = agents::who(s, Some(first), first).0;
    let says = lang.goes_to(name, room.to.len().saturating_sub(1));
    let words = row()
        .items_center()
        .gap(7.)
        .shrink()
        .min_w(0.)
        .child(agents::face(s, Some(first), first, 20.))
        .child(line(says.clone(), on.ink).shrink().truncate_fade());
    let open = s.studio.composer == Some(Menu::To);
    let button = composer::trigger(on, open, words)
        .label(says)
        .pl(5.)
        .max_w((wide * 0.5).min(280.))
        .on_press(|s: &mut Screen| toggle(s, Menu::To));
    rune_kit::Menu::new(TO).trigger(button).build_trigger(&on.kit)
}
