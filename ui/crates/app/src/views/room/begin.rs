//! The form with which the user begins a thread from something that was said: what it is about, who does it,
//! and what that is.

use rune::{El, LiveRegion, ScrollSpec, TextEdit, Tx, col, row};
use rune_kit::{Dialog, ScrollBar, TextArea, TextInput};

use super::form::one;
use super::thread;
use crate::card;
use crate::chat::Slot;
use crate::look::{self, Ground};
use crate::shell::{Action, ThreadFrom};
use crate::views::parts::{self, Kind, icons, lines, small, strong};
use crate::views::still;
use crate::views::window::Screen;
use crate::words;

const DIALOG: &str = "thread-form";
const TITLE: &str = "thread-title-field";
const TASK: &str = "thread-task";
/// So many characters a title can have, as for `waja`, and so many of what was said stand there at first.
const LENGTH: usize = 80;
const FIRST: usize = 60;

#[derive(Default)]
pub(super) struct Begin {
    form: Option<Form>,
    /// Whether it is on its way.
    sent: bool,
}

struct Form {
    from: ThreadFrom,
    /// What was said there.
    quote: String,
    agents: Vec<String>,
    agent: String,
    title: TextEdit,
    task: TextEdit,
    /// Why it did not begin.
    why: Option<String>,
}

impl Begin {
    pub fn is_open(&self) -> bool {
        self.form.is_some()
    }

    pub fn has_unsaved(&self) -> bool {
        self.form.as_ref().is_some_and(|form| !form.task.text.trim().is_empty())
    }
}

impl Form {
    fn is_ready(&self) -> bool {
        let title = self.title.text.trim();
        !title.is_empty() && title.chars().count() <= LENGTH && !self.task.text.trim().is_empty()
    }
}

/// What a thread is called at first: the beginning of what was said.
fn title(quote: &str) -> String {
    let plain = card::plain(quote);
    let first = plain
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or_default();
    let mut title: String = first.chars().filter(|c| !c.is_control()).collect();
    if let Some((cut, _)) = title.char_indices().nth(FIRST) {
        title.truncate(cut);
        title.push('…');
    }
    title
}

/// Whether there is anybody to do it.
fn opens(s: &mut Screen, from: ThreadFrom, quote: &str, agents: Vec<String>, who: Option<&str>) -> bool {
    let first = who.filter(|who| agents.iter().any(|id| id == who)).map(str::to_owned);
    let Some(agent) = first.or_else(|| agents.first().cloned()) else {
        return false;
    };
    s.studio.composer = None;
    s.room.begin.form = Some(Form {
        title: TextEdit::new(title(quote)),
        from,
        quote: quote.to_owned(),
        agents,
        agent,
        task: TextEdit::default(),
        why: None,
    });
    true
}

/// From a line of the room in the window. Whoever wrote it does it, or the one that answers when nobody is
/// called.
pub(super) fn from_line(s: &mut Screen, seq: u64, tx: &mut Tx) {
    if opens_at(s, seq) {
        tx.focus_when_shown(TASK, false);
    }
}

fn opens_at(s: &mut Screen, seq: u64) -> bool {
    let Some(room) = s.room_here() else { return false };
    let Some(line) = room.lines.iter().find(|line| line.seq == seq) else {
        return false;
    };
    let who = line.from.clone().filter(|id| room.item.agents.contains(id));
    let who = who.or_else(|| room.item.lead.clone());
    let from = ThreadFrom::Room {
        room: room.item.id.clone(),
        seq,
    };
    let (quote, agents) = (line.text.clone(), room.item.agents.clone());
    opens(s, from, &quote, agents, who.as_deref())
}

/// From a message of a chat of an agent.
pub(super) fn from_chat(s: &mut Screen, slot: Slot, quote: &str, tx: &mut Tx) {
    let own = s.shell.chat(slot).and_then(|chat| chat.agent.clone());
    let all = s.shell.agents().unwrap_or_default().iter();
    let fit = all.filter(|agent| agent.broken.is_none() && (!agent.hidden || Some(&agent.id) == own.as_ref()));
    let agents = fit.map(|agent| agent.id.clone()).collect();
    let from = ThreadFrom::Chat {
        slot,
        quote: quote.to_owned(),
    };
    if opens(s, from, quote, agents, own.as_deref()) {
        tx.focus_when_shown(TASK, false);
    }
}

/// For a picture: what is typed there, and who does it.
pub(in crate::views) fn filled(s: &mut Screen, seq: u64, title: &str, agent: &str, task: &str) {
    opens_at(s, seq);
    if let Some(form) = &mut s.room.begin.form {
        (form.title, form.task) = (TextEdit::new(title), TextEdit::new(task));
        form.agent = agent.to_owned();
    }
}

impl Screen {
    fn begins_thread(&mut self, tx: &mut Tx) {
        let Some(form) = self.room.begin.form.as_mut().filter(|_| !self.room.begin.sent) else {
            return;
        };
        form.title.finish_composition();
        form.task.finish_composition();
        if !form.is_ready() {
            return;
        }
        form.why = None;
        let action = Action::BeginThread {
            from: form.from.clone(),
            agent: form.agent.clone(),
            title: form.title.text.trim().to_owned(),
            text: form.task.text.trim().to_owned(),
        };
        self.room.begin.sent = true;
        self.act(action, tx);
    }

    /// Something has happened: the thread may have begun by now, or was refused.
    pub(in crate::views) fn thread_form_goes_on(&mut self, tx: &mut Tx) {
        if !self.room.begin.sent || self.shell.begins_thread() {
            return;
        }
        self.room.begin.sent = false;
        let lang = self.shell.settings().language;
        let Some(why) = self.shell.take_unbegun_thread() else {
            self.room.begin.form = None;
            return tx.focus_when_shown(thread::FIELD, false);
        };
        let why = parts::honest(lang.text(&why));
        tx.announce(why.clone(), LiveRegion::Assertive);
        match &mut self.room.begin.form {
            Some(form) => form.why = Some(why),
            None => self.note = Some(why),
        }
    }
}

pub(in crate::views) fn dialog(s: &Screen, on: &Ground, over: &mut Vec<El>) {
    let Some(form) = &s.room.begin.form else { return };
    let lang = on.lang;
    let busy = s.room.begin.sent;
    let part = || col().w_full().gap(8.);
    let label = |name: &'static str| strong(lang.text(name), on.ink).a11y_hidden();
    let long = form.title.text.trim().chars().count() > LENGTH;
    let title = TextInput::new(&form.title)
        .label(lang.text("เรื่อง"))
        .invalid(long)
        .read_only(busy)
        .width(None)
        .on_edit_opt(|s: &mut Screen| Some(&mut s.room.begin.form.as_mut()?.title))
        .on_submit(|s: &mut Screen, tx: &mut Tx| s.begins_thread(tx));
    let task = TextArea::new(&form.task)
        .label(lang.text("โจทย์"))
        .read_only(busy)
        .width(None)
        .auto_grow(3, 8)
        .on_edit_opt(|s: &mut Screen| Some(&mut s.room.begin.form.as_mut()?.task));
    let who = form.agents.iter().map(|id| {
        let own = id.clone();
        let row = one(s, on, id, "radio", form.agent == *id, busy).key(format!("thread-to-{id}"));
        row.on_press(move |s: &mut Screen| {
            if let Some(form) = &mut s.room.begin.form {
                form.agent.clone_from(&own);
            }
        })
    });
    let who = col()
        .key("thread-agents")
        .role("radiogroup")
        .label(lang.text("ให้ใครทำ"))
        .w_full()
        .max_h(160.)
        .padding(4.)
        .radius(look::radius::CONTROL)
        .border(1., on.soft_border())
        .scroll(ScrollSpec::default())
        .children(who)
        .scroll_bar_styled(on.bar());
    let quote = parts::honest(&card::plain(&form.quote));
    let quote = row()
        .w_full()
        .gap(10.)
        .child(rune::el().w(2.).radius(1.).fill(on.edge))
        .child(lines(quote, on.mute).wrap_anywhere().max_lines(3).grow(1.).w(0.));
    let why = form.why.clone().map(|why| {
        row()
            .w_full()
            .gap(8.)
            .items_start()
            .child(parts::icon(&icons::WARNING, on.bad))
            .child(lines(why, on.ink).wrap_anywhere().selectable(true).grow(1.).w(0.))
    });
    let begin = parts::button(on, Kind::First, lang.text("เริ่ม"))
        .off(busy || !form.is_ready())
        .on_press(|s: &mut Screen, tx: &mut Tx| s.begins_thread(tx))
        .build()
        .key("thread-begin");
    let cancel = parts::button(on, Kind::Plain, lang.text(words::CANCEL))
        .on_press(|s: &mut Screen, tx: &mut Tx| {
            s.room.begin.form = None;
            s.back_to_field(tx);
        })
        .build();
    let body = col()
        .w_full()
        .gap(16.)
        .child(quote)
        .child(
            part()
                .child(label("เรื่อง"))
                .child(parts::field(on, title).key(TITLE).w_full())
                .children(long.then(|| small(lang.text("ชื่อเรื่องยาวเกิน 80 ตัวอักษร"), on.bad))),
        )
        .child(part().child(label("ให้ใครทำ")).child(who))
        .child(
            part()
                .child(label("โจทย์"))
                .child(task.build(&on.kit).key(TASK).w_full()),
        )
        .children(why)
        .child(
            row()
                .w_full()
                .gap(10.)
                .flex_wrap()
                .justify_end()
                .child(cancel)
                .child(begin),
        );
    // a dialog keeps its presses and its keys to itself
    let body = still::hears_keys::<Screen>(still::hears::<Screen>(body));
    Dialog::new(DIALOG, lang.text("เริ่มเธรด").to_owned())
        .open(true)
        .fit()
        .width(480.)
        .body_padded(true)
        .body_scrollable(true)
        .close_label(lang.text("ปิด"))
        .on_close(|s: &mut Screen| s.room.begin.form = None)
        .child(body)
        .build(&on.kit, over);
}
