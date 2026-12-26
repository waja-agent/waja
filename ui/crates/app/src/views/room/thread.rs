//! A thread: its card where it began, and beside the room or the chat what was said in it, what it asks the
//! user, and a field for them.

use rune::{El, Live, TextEdit, Tx, col, el, row, text};
use rune_kit::TextArea;
use waja_protocol::{BoardLine, LineKind};

use super::board::asks;
use super::{begin, editor, paper};
use crate::card;
use crate::chat::{Chat, Item, Slot, Work};
use crate::language::Language;
use crate::look::{self, Ground, Look};
use crate::shell::{Action, Closed, Stands, ThreadView};
use crate::views::parts::{self, Kind, icons, line, lines, small, strong};
use crate::views::still::Place;
use crate::views::window::Screen;
use crate::views::{agents, art, chat, side, talk};
use crate::words;

/// The field for a message to the thread.
pub(in crate::views) const FIELD: &str = "thread-message";
/// All of it, where it stands beside something else.
pub(in crate::views) const PANE: &str = "thread-pane";
const HEAD: f32 = 48.;
/// Below this height what was said needs the room of everything else.
const LOW: f32 = 640.;

/// What the window knows of the thread beside the page, as it does of the page itself.
pub(in crate::views) struct Beside {
    /// The thread whose text is in the field, and that text as the shell had it last.
    of: Option<Slot>,
    text: String,
    edit: TextEdit,
    /// Where its conversation is seen.
    pub view: Live<Place>,
    /// Whether the end of that is seen, and whether it is far away.
    pub at_end: bool,
    pub far: bool,
    /// How many seconds its turn has taken.
    pub worked: Option<u64>,
    /// Whether the panel was opened after it, and covers it.
    pub under: bool,
}

impl Default for Beside {
    fn default() -> Beside {
        Beside {
            of: None,
            text: String::new(),
            edit: TextEdit::default(),
            view: Live::new([0.; 4]),
            at_end: true,
            far: false,
            worked: None,
            under: false,
        }
    }
}

// ---- what the user does ----

impl Screen {
    /// The thread that is seen beside the page.
    pub(in crate::views) fn thread_here(&self) -> Option<Slot> {
        self.shell.open_thread().filter(|_| !self.beside.under)
    }

    /// Whether this is the chat of a thread, and not that of the page.
    pub(in crate::views) fn is_beside(&self, slot: Slot) -> bool {
        self.shell.open_thread() == Some(slot)
    }

    pub(in crate::views) fn open_thread(&mut self, id: &str, tx: &mut Tx) {
        self.act(Action::OpenThread { thread: id.into() }, tx);
    }

    pub(in crate::views) fn close_thread(&mut self, tx: &mut Tx) {
        self.act(Action::CloseThread, tx);
        self.back_to_field(tx);
    }

    /// Another text for the field, when another thread is open by now, or its text was sent.
    fn other_thread_text(&self) -> Option<TextEdit> {
        let slot = self.shell.open_thread();
        let text = slot.map_or("", |slot| self.shell.draft(Some(slot)));
        (slot != self.beside.of || text != self.beside.text).then(|| {
            let mut edit = TextEdit::new(text);
            edit.focused = self.beside.edit.focused;
            edit
        })
    }

    fn thread_text<R>(&self, show: impl FnOnce(&TextEdit) -> R) -> R {
        show(self.other_thread_text().as_ref().unwrap_or(&self.beside.edit))
    }

    fn thread_edit(&mut self) -> &mut TextEdit {
        if let Some(edit) = self.other_thread_text() {
            self.beside.of = self.shell.open_thread();
            self.beside.text.clone_from(&edit.text);
            self.beside.edit = edit;
        }
        &mut self.beside.edit
    }

    fn typed_in_thread(&mut self, tx: &mut Tx) {
        self.studio.composer = None;
        let text = self.thread_edit().text.clone();
        self.beside.text.clone_from(&text);
        if let Some(slot) = self.beside.of {
            self.act(Action::Type { slot: Some(slot), text }, tx);
        }
    }

    fn says_in_thread(&mut self, tx: &mut Tx) {
        self.studio.composer = None;
        if let Some(slot) = self.shell.open_thread() {
            self.act(Action::SendIn { slot }, tx);
            tx.scroll_to_bottom(chat::log(slot));
        }
    }
}

// ---- the card ----

/// What is said of how a thread stands.
pub(in crate::views) fn state(lang: Language, stands: Stands) -> &'static str {
    lang.text(match stands {
        Stands::Works | Stands::Queued(_) => "กำลังทำ",
        Stands::Waits => "รอคุณ",
        Stands::Done => "เสร็จแล้ว",
        Stands::Failed => "ไม่สำเร็จ",
        Stands::Stopped => "หยุดแล้ว",
    })
}

fn badge(on: &Ground, stands: Stands) -> El {
    let (ground, ink) = on.state(match stands {
        Stands::Works | Stands::Queued(_) | Stands::Stopped => on.mute,
        Stands::Waits => on.wait,
        Stands::Done => on.good,
        Stands::Failed => on.bad,
    });
    let works = matches!(stands, Stands::Works | Stands::Queued(_));
    row()
        .h(20.)
        .px(8.)
        .gap(6.)
        .items_center()
        .radius(10.)
        .fill(ground)
        .children(works.then(|| side::working(on).a11y_hidden()))
        .child(text(state(on.lang, stands)).font(look::META).color(ink))
}

/// The way into a thread: what it is about, how it stands, and what it came to last or is to do.
pub(in crate::views) fn card(s: &Screen, on: &Ground, thread: &ThreadView) -> El {
    let (item, lang) = (thread.item, on.lang);
    let open = s.thread_here().and_then(|slot| s.shell.chat(slot)?.id.as_deref()) == Some(item.chat.as_str());
    let title = parts::honest(&item.title);
    let label = lang.opens_thread(&title, state(lang, thread.stands));
    let does = thread.begins.map(|line| line.text.as_str());
    let says = item.says.as_deref().map(|says| (says, on.ink));
    let says = says.or(does.map(|does| (does, on.mute)));
    let says = says.map(|(says, ink)| (parts::honest(&card::plain(says)), ink));
    let who = agents::who(s, Some(&item.agent), &item.agent).0.to_owned();
    // all of it is one button, whose name begins with what it does
    let more = says.iter().map(|(says, _)| says.as_str());
    let more: Vec<&str> = [who.as_str()].into_iter().chain(more).collect();
    let id = item.chat.clone();
    // what stands below the title begins where that does
    let below = |what: El| el().w_full().pl(16. + 10.).child(what);
    col()
        .key(format!("thread-{}", item.chat))
        .role("button")
        .label(label)
        .description(more.join(": "))
        .focusable(true)
        .tab_always(true)
        .focus_ring(2., 2., on.focus())
        .w_full()
        .px(14.)
        .py(12.)
        .gap(4.)
        .radius(look::radius::FIELD)
        .border(1., if open { on.selection() } else { on.soft_border() })
        .hover(on.hover())
        .press(on.press())
        .on_press(move |s: &mut Screen, tx: &mut Tx| s.open_thread(&id, tx))
        .child(
            row()
                .w_full()
                .gap(10.)
                .items_center()
                .child(rune::icon(&icons::THREAD, 16.).color(on.icon_mute()).a11y_hidden())
                .child(strong(title, on.ink).truncate_fade().shrink().min_w(0.))
                .child(el().grow(1.))
                .child(badge(on, thread.stands))
                .a11y_hidden(),
        )
        .children(says.map(|(says, ink)| below(lines(says, ink).wrap_anywhere().max_lines(2)).a11y_hidden()))
        .child(below(small(who, on.mute)).a11y_hidden())
}

/// Where a thread begins on the board: who gives the task to whom, and its card.
pub(super) fn begins(s: &Screen, on: &Ground, line: &BoardLine) -> Option<El> {
    let id = line.thread.as_deref().filter(|_| line.kind == LineKind::Message)?;
    Some(card(s, on, &s.shell.thread(id)?))
}

/// From what a thread has come to, the way back to it.
pub(super) fn way(s: &Screen, on: &Ground, id: &str, seq: u64) -> Option<El> {
    let title = parts::honest(&s.shell.thread(id)?.item.title);
    let id = id.to_owned();
    let way = row()
        .key(format!("thread-of-{seq}"))
        .role("button")
        .label(format!("{} {title}", on.lang.text("เธรด")))
        .focusable(true)
        .self_start()
        .max_w_frac(1.)
        .h(24.)
        .gap(6.)
        .items_center()
        .radius(look::radius::SMALL)
        .focus_ring(2., 0., on.focus())
        .on_press(move |s: &mut Screen, tx: &mut Tx| s.open_thread(&id, tx))
        .child(rune::icon(&icons::THREAD, 14.).color(on.icon_mute()).a11y_hidden())
        .child(small(title, on.mute).truncate_fade().shrink().min_w(0.).a11y_hidden());
    Some(way)
}

/// The way to begin a thread from something that was said. It is seen with the pointer over that, or always
/// where there is no pointer.
pub(in crate::views) fn start(
    on: &Ground,
    key: String,
    always: bool,
    begins: impl Fn(&mut Screen, &mut Tx) + 'static,
) -> El {
    let name = on.lang.text("เริ่มเธรด");
    row()
        .key(key)
        .role("button")
        .label(name)
        .help(name)
        .help_above()
        .focusable(true)
        .size(20., 20.)
        .center()
        .radius(look::radius::SMALL)
        .focus_ring(2., -2., on.focus())
        .hover(on.hover())
        .press(on.press())
        .on_press(begins)
        .child(rune::icon(&icons::THREAD, 14.).color(on.icon_mute()).a11y_hidden())
        .group_opacity(if always { 1. } else { 0. }, 1.)
}

/// The same for a message of a chat, if a thread can begin there.
pub(in crate::views) fn start_in_chat(
    s: &Screen,
    on: &Ground,
    slot: Slot,
    key: String,
    quote: &str,
    always: bool,
) -> Option<El> {
    if quote.trim().is_empty() || !s.shell.may_begin_thread(slot) {
        return None;
    }
    let quote = quote.to_owned();
    Some(start(on, key, always, move |s: &mut Screen, tx: &mut Tx| {
        begin::from_chat(s, slot, &quote, tx);
    }))
}

/// What a thread is to do, and who said so. Nobody is the user.
pub(in crate::views) fn task(s: &Screen, on: &Ground, from: Option<&str>, says: &str) -> El {
    let lang = on.lang;
    let who = match from {
        Some(id) => {
            let (name, look) = agents::who(s, Some(id), id);
            row()
                .role("group")
                .label(lang.task_from(name))
                .gap(5.)
                .child(small(lang.text("โจทย์ที่ได้รับจาก"), on.mute).a11y_hidden())
                .child(small(format!("@{name}"), on.called(art::tint(id, &look))).a11y_hidden())
        }
        None => row().child(small(lang.text("โจทย์จากคุณ"), on.mute)),
    };
    col()
        .w_full()
        .px(14.)
        .py(12.)
        .gap(6.)
        .radius(look::radius::FIELD)
        .border(1., on.soft_border())
        .child(who)
        .child(
            text(parts::honest(says.trim()))
                .font(look::TEXT)
                .color(on.ink)
                .wrap_anywhere()
                .selectable(true)
                .w_full(),
        )
}

// ---- beside the page ----

/// `alone` tells that the page is not seen beside it. `touch` tells that no pointer can rest on anything.
pub(in crate::views) fn pane(s: &Screen, look: &Look, (wide, high): (f32, f32), alone: bool, touch: bool) -> El {
    let on = &look.window;
    let lang = on.lang;
    let chat = s.thread_here().and_then(|slot| s.shell.chat(slot));
    let Some(chat) = chat else { return el() };
    let thread = chat.id.as_deref().and_then(|id| s.shell.thread(id));
    let stands = thread.as_ref().map(|thread| thread.stands);
    let margin = talk::margin(wide);
    let note = |key, says: &str| parts::why(on, key, says, margin).max_h(if high < LOW { 44. } else { 84. });
    let empty = chat.items.is_empty() && !chat.works() && card::failed(lang, chat).is_none();
    let said = if chat.is_being_read() && empty {
        let reads = small(lang.text(words::IS_READ), on.mute);
        col().key("thread-reads").w_full().h_full().center().child(reads)
    } else if empty {
        el()
    } else {
        talk::talk(s, chat, on, on.kit.dark, (wide, high), touch)
    };
    // until its first turn has begun, only the board tells what it is to do
    let told = chat.items.iter().any(|item| matches!(item, Item::Heard { .. }));
    let task = thread.as_ref().and_then(|thread| thread.begins).filter(|_| !told);
    let task = task.map(|line| {
        let task = self::task(s, on, line.from.as_deref(), &line.text);
        col().key("thread-task-first").w_full().px(margin).pt(16.).child(task)
    });
    let waits = match stands {
        Some(Stands::Queued(behind)) => Some(match behind {
            Some(id) => lang.waits_for_files(agents::who(s, Some(id), id).0),
            None => lang.text("รอคิว").to_owned(),
        }),
        _ => None,
    };
    let room_for = (wide - 2. * margin).min(talk::ANSWER);
    let question = asks(s, look, chat, (room_for, high), None);
    let goes = lang.text(if chat.room.is_some() {
        "เสร็จแล้วส่งผลกลับเข้าห้อง ข้อความในเธรดไม่ไปรบกวนตัวอื่น"
    } else {
        "เสร็จแล้วส่งผลกลับเข้าแชท"
    });
    let line_above = |key: &'static str, what: El| col().key(key).w_full().px(margin).pt(6.).child(what);
    col()
        .key(PANE)
        .role("group")
        .label(lang.text("เธรด"))
        .w_full()
        .h_full()
        .child(head(on, chat, thread.as_ref(), alone))
        .child(el().w_full().h(1.).fill(on.soft_border()))
        .children(task)
        .child(col().key("thread-said").w_full().grow(1.).min_h(0.).child(said))
        .children(question.map(|question| line_above("thread-asks", question)))
        .child(chat::foot(s, chat, look, margin, note))
        .children(waits.map(|says| line_above("thread-waits", small(says, on.mute).wrap())))
        .child(line_above("thread-goes", small(goes, on.mute).wrap()))
        .child(field(s, look, chat, high).key("thread-field"))
}

fn head(on: &Ground, chat: &Chat, thread: Option<&ThreadView>, alone: bool) -> El {
    let lang = on.lang;
    let button = |name: &'static str, icon| {
        parts::button(on, Kind::Plain, lang.text(name))
            .ghost()
            .round(icon)
            .on_press(|s: &mut Screen, tx: &mut Tx| s.close_thread(tx))
            .build()
    };
    let back = alone.then(|| {
        let name = if chat.room.is_some() {
            "กลับไปที่ห้อง"
        } else {
            words::BACK
        };
        button(name, &icons::BACK)
    });
    let title = thread.map_or(chat.title.as_str(), |thread| thread.item.title.as_str());
    row()
        .w_full()
        .h(HEAD)
        .pl(if alone { 12. } else { 18. })
        .pr(12.)
        .gap(8.)
        .items_center()
        .window_drag_only()
        .children(back)
        .child(rune::icon(&icons::THREAD, 16.).color(on.icon_mute()).a11y_hidden())
        .child(
            text(parts::honest(title))
                .key("thread-title")
                .role("heading")
                .font(look::medium(look::TEXT))
                .color(on.ink)
                .truncate_fade()
                .shrink()
                .min_w(0.),
        )
        .children(thread.map(|thread| badge(on, thread.stands)))
        .child(el().grow(1.))
        .children((!alone).then(|| button("ปิดเธรด", &icons::CLOSE)))
}

/// Why nothing can be written in it.
fn shut(s: &Screen, chat: &Chat) -> Option<&'static str> {
    let room = chat.room.as_deref().and_then(|id| s.shell.room(id));
    match s.shell.closed(chat.slot) {
        Some(Closed::AgentGone) => Some("เอเจนต์ของเธรดนี้ถูกลบแล้ว อ่านได้อย่างเดียว"),
        Some(Closed::AgentBroken) => Some("ไฟล์ของเอเจนต์ของเธรดนี้ใช้ไม่ได้ อ่านได้อย่างเดียว"),
        Some(Closed::Elsewhere) => Some(words::OPEN_ELSEWHERE),
        Some(Closed::ToTerminal | Closed::Moving | Closed::Deleted) => Some(words::IS_DELETED),
        None => {
            let room = room?;
            let here = chat.agent.as_ref().is_some_and(|id| room.item.agents.contains(id));
            match room.item.broken {
                Some(_) => Some("ไฟล์ของห้องนี้ใช้ไม่ได้ อ่านได้อย่างเดียว"),
                None if room.goes => Some("กำลังลบห้อง"),
                None => (!here).then_some("เอเจนต์ของเธรดนี้ไม่อยู่ในห้องแล้ว อ่านได้อย่างเดียว"),
            }
        }
    }
}

fn field(s: &Screen, look: &Look, chat: &Chat, high: f32) -> El {
    let on = &look.write;
    let lang = on.lang;
    let around = |what: El| col().w_full().px(12.).pt(8.).pb(12.).child(what);
    if let Some(why) = shut(s, chat) {
        return around(super::shut(look, &icons::THREAD, lang.text(why)));
    }
    let (area, empty) = s.thread_text(|edit| {
        let area = TextArea::new(edit)
            .label(lang.text("ตอบในเธรด"))
            .placeholder(lang.text("ตอบในเธรด"))
            .on_edit(Screen::thread_edit)
            .on_change(Screen::typed_in_thread)
            .on_submit(Screen::says_in_thread);
        (editor(on, area, high), edit.text.trim().is_empty())
    });
    let slot = chat.slot;
    let send = if empty && matches!(chat.work, Work::Busy { .. }) {
        parts::plate(on, true, lang.text("หยุดเธรด"), &icons::STOP)
            .key("stop-thread")
            .on_press(move |s: &mut Screen, tx: &mut Tx| {
                s.act(Action::Stop { slot }, tx);
                tx.focus_when_shown(FIELD, tx.by_keys());
            })
    } else {
        parts::plate(on, !empty, lang.text(words::SEND), &icons::SEND).on_press(|s: &mut Screen, tx: &mut Tx| {
            s.says_in_thread(tx);
            tx.focus_when_shown(FIELD, tx.by_keys());
        })
    };
    let agent = chat.agent.as_deref().unwrap_or_default();
    let who = row()
        .px(6.)
        .gap(7.)
        .items_center()
        .shrink()
        .min_w(0.)
        .child(agents::face(s, Some(agent), agent, 20.))
        .child(line(lang.goes_to(agents::who(s, Some(agent), agent).0, 0), on.mute).truncate_fade());
    around(paper(on, area.key(FIELD), [who, el().grow(1.), send]))
}
