//! What was said in a room, and below that what each agent does there now.

use std::borrow::Cow;
use std::rc::Rc;

use rune::{Align, El, GrowthSpec, LiveRegion, ScrollSpec, Tx, col, el, memo, row, text};
use rune_kit::ScrollBar;
use waja_protocol::{BoardLine, Doing, LineEnd, LineKind};

use super::{log, small};
use crate::card;
use crate::chat::Chat;
use crate::look::{self, Ground, Look};
use crate::shell::{Action, RoomView};
use crate::views::parts::{self, Kind, lines, strong};
use crate::views::window::Screen;
use crate::views::{agents, art, choice, dock, side, talk};
use crate::words;

/// How wide a face beside a line is, and what stays free behind it.
const FACE: f32 = 30.;
const APART: f32 = 12.;
/// Between two lines.
const BETWEEN: f32 = 20.;

/// Something on the board.
#[derive(Clone, Debug, PartialEq)]
enum Row {
    Earlier,
    /// Another day begins.
    Day(String),
    Line(usize, u64),
    /// What an agent does.
    Now(String),
}

impl Row {
    fn key(&self) -> String {
        match self {
            Row::Earlier => "earlier".into(),
            Row::Day(day) => format!("day-{day}"),
            Row::Line(_, seq) => format!("line-{seq}"),
            Row::Now(agent) => format!("now-{agent}"),
        }
    }
}

/// The chat in which an agent works for the room.
fn chat_of<'a>(s: &'a Screen, room: &str, agent: &str) -> Option<&'a Chat> {
    let own = |chat: &&Chat| chat.room.as_deref() == Some(room) && !chat.thread;
    let mut chats = s.shell.chats().iter().filter(own);
    chats.find(|chat| chat.agent.as_deref() == Some(agent))
}

/// Those that do something: as whoever runs the room tells, and who waits for the user although that was not
/// told yet.
fn at_work(s: &Screen, room: &RoomView) -> Vec<String> {
    let told = room.now.iter().flat_map(|now| &now.agents);
    let mut all: Vec<String> = told.filter(|now| !now.thread).map(|now| now.agent.clone()).collect();
    let id = Some(room.item.id.as_str());
    for chat in s.shell.chats() {
        if let Some(agent) = &chat.agent
            && (chat.room.as_deref() == id && !chat.thread && card::waits(chat))
            && !all.contains(agent)
        {
            all.push(agent.clone());
        }
    }
    all
}

fn day(line: &BoardLine) -> Option<&str> {
    line.on.as_deref()?.split(' ').next()
}

fn rows(s: &Screen, room: &RoomView) -> Vec<Row> {
    let mut rows = vec![];
    if room.earlier {
        rows.push(Row::Earlier);
    }
    let mut before = None;
    for (n, line) in room.lines.iter().enumerate() {
        let now = day(line);
        if let (Some(before), Some(now)) = (before, now)
            && before != now
        {
            rows.push(Row::Day(now.to_owned()));
        }
        before = now.or(before);
        rows.push(Row::Line(n, line.seq));
    }
    rows.extend(at_work(s, room).into_iter().map(Row::Now));
    rows
}

pub(super) fn board(s: &Screen, look: &Look, room: &RoomView, (wide, high): (f32, f32)) -> El {
    let on = &look.window;
    let rows: Rc<[Row]> = rows(s, room).into();
    if rows.is_empty() {
        return nothing(s, on, room);
    }
    let margin = talk::margin(wide);
    let column = wide - 2. * margin;
    let (keys, dark, id) = (Rc::clone(&rows), on.kit.dark, room.item.id.clone());
    let all = col().key("rows").w_full().growth(GrowthSpec::default()).virtual_rows(
        rows.len(),
        64.,
        move |_: &Screen, n| Cow::Owned(keys[n].key()),
        move |s: &Screen, n| {
            let look = s.look.of(dark);
            let what = s
                .shell
                .room(&id)
                .and_then(|room| draw(s, look, &room, &rows[n], (column, high)));
            let above = if n == 0 { 0. } else { BETWEEN };
            el().w_full().px(margin).pt(above).children(what)
        },
    );
    col()
        .key(log(&room.item.id))
        .role("log")
        .live_region(LiveRegion::Off)
        .label(on.lang.text(words::TALK))
        .w_full()
        .h_full()
        .pt(20.)
        .pb(20.)
        .scroll(ScrollSpec { stick_bottom: true })
        .drawn_rect_into(&s.view)
        .child(all)
        .scroll_bar_styled(on.bar())
}

/// Nobody has said anything yet, or it is still being read.
fn nothing(s: &Screen, on: &Ground, room: &RoomView) -> El {
    let lang = on.lang;
    let middle = |what: El| col().w_full().h_full().center().padding(16.).child(what);
    if room.unread && room.reads {
        return middle(small(lang.text(words::IS_READ), on.mute));
    }
    if room.unread {
        return col().w_full().h_full(); // why it is not read stands above the field
    }
    let lead = room.item.lead.as_deref();
    let who = lead.map(|id| lang.answers_first(agents::who(s, Some(id), id).0));
    let faces = room.item.agents.iter().map(|id| agents::face(s, Some(id), id, 40.));
    middle(
        col()
            .max_w(420.)
            .gap(12.)
            .items_center()
            .child(row().gap(8.).flex_wrap().justify_center().children(faces))
            .child(
                text(lang.text("ยังไม่มีใครพูดอะไรในห้องนี้"))
                    .role("heading")
                    .font(look::HEAD)
                    .color(on.ink)
                    .align(Align::Center),
            )
            .children(who.map(|says| lines(says, on.mute).align(Align::Center))),
    )
}

fn draw(s: &Screen, look: &Look, room: &RoomView, row: &Row, size: (f32, f32)) -> Option<El> {
    let on = &look.window;
    match row {
        Row::Earlier => Some(earlier(on, room)),
        Row::Day(day) => {
            let day = on.lang.day_and_time(&format!("{day} "));
            let day = text(day.trim().to_owned()).font(look::META).color(on.faint);
            Some(self::row().w_full().justify_center().child(day))
        }
        Row::Line(n, _) => {
            let line = room.lines.get(*n)?;
            Some(match &line.from {
                None => said(s, on, line),
                Some(from) => answered(s, on, line, from, size.0),
            })
        }
        Row::Now(agent) => Some(now(s, look, room, agent, size)),
    }
}

fn earlier(on: &Ground, room: &RoomView) -> El {
    let id = room.item.id.clone();
    let more = parts::button(on, Kind::Plain, on.lang.text("ดูก่อนหน้านี้"))
        .low()
        .off(room.reads)
        .on_press(move |s: &mut Screen, tx: &mut Tx| s.act(Action::EarlierLines { room: id.clone() }, tx))
        .build();
    row().w_full().justify_center().child(more)
}

/// What the user wrote, at the right as in a chat.
fn said(s: &Screen, on: &Ground, line: &BoardLine) -> El {
    let round = look::radius::ROW;
    let (words, blocks) = talk::own_words(on, &line.text, on.ink, s.studio.embedded);
    let bubble = col().px(12.).py(8.).radius(round).fill(on.said()).child(words);
    let bubble = match blocks {
        true => row().w_full().justify_end().child(bubble.max_w_frac(1.).shrink()),
        false => bubble.max_w_frac(1.),
    };
    let bubble = col().w_frac(talk::SAID).items_end().child(bubble);
    row().w_full().justify_end().child(bubble)
}

/// The face of an agent, and beside it what it says or does.
fn beside(s: &Screen, agent: &str, what: El) -> El {
    row()
        .w_full()
        .gap(APART)
        .items_start()
        .child(agents::face(s, Some(agent), agent, FACE))
        .child(what.grow(1.).w(0.))
}

fn answered(s: &Screen, on: &Ground, line: &BoardLine, from: &str, wide: f32) -> El {
    let lang = on.lang;
    let name = agents::who(s, Some(from), from).0;
    let verb = match line.kind {
        _ if line.to.is_empty() => None,
        LineKind::Question => Some("ถาม"),
        LineKind::Reply => Some("ตอบ"),
        LineKind::Inform => Some("แจ้งไว้"),
        LineKind::Message | LineKind::Result => None,
    };
    let verb = verb.map(|verb| lang.text(verb));
    let to = line.to.iter().filter(|_| verb.is_some()).map(|id| {
        let (name, look) = agents::who(s, Some(id), id);
        (format!("@{name}"), on.called(art::tint(id, &look)))
    });
    let to: Vec<_> = to.collect();
    let clock = line.on.as_deref().and_then(|on| on.split(' ').nth(1));
    let says = [name].into_iter().chain(verb);
    let says = says.chain(to.iter().map(|(name, _)| name.as_str())).chain(clock);
    let says: Vec<&str> = says.collect();
    let head = row()
        .key(format!("line-head-{}", line.seq))
        .role("group")
        .label(says.join(" "))
        .w_full()
        .flex_wrap()
        .gap(6.)
        .items_center()
        .child(strong(name.to_owned(), on.ink).a11y_hidden())
        .children(verb.map(|verb| small(verb.to_owned(), on.mute).a11y_hidden()))
        .children(to.iter().map(|(name, ink)| small(name.clone(), *ink).a11y_hidden()))
        .children(clock.map(|clock| {
            let whole = lang.day_and_time(line.on.as_deref().unwrap_or_default());
            let clock = text(clock.to_owned()).font(look::META).color(on.faint);
            clock.help(whole).a11y_hidden()
        }));
    let what = match line.end {
        Some(LineEnd::Failed) => lines(lang.failed_because(&parts::honest(lang.text(&line.text))), on.bad)
            .wrap_anywhere()
            .selectable(true)
            .w_full(),
        Some(LineEnd::Stopped) => small(lang.text("หยุดแล้ว"), on.mute),
        None => written(s, on, line, wide - FACE - APART),
    };
    beside(s, from, col().gap(2.).child(head).child(what))
}

fn written(s: &Screen, on: &Ground, line: &BoardLine, wide: f32) -> El {
    let native = s.studio.embedded;
    let wide = wide.min(talk::ANSWER);
    memo(
        format!("said-{}", line.seq),
        (&line.text, native, on.ink, wide.to_bits(), rune::text::font_epoch()),
        || {
            let says = talk::written(&line.text, false, native);
            col().w_full().child(says.render(&on.markdown.clone().text_width(wide)))
        },
    )
}

/// What an agent does now. What it asks the user stands below that, and is answered there.
fn now(s: &Screen, look: &Look, room: &RoomView, agent: &str, (wide, high): (f32, f32)) -> El {
    let on = &look.window;
    let lang = on.lang;
    let name = |id: &str| agents::who(s, Some(id), id).0.to_owned();
    let told = room.now.iter().flat_map(|now| &now.agents);
    let told = told.into_iter().find(|now| now.agent == agent && !now.thread);
    let chat = chat_of(s, &room.item.id, agent);
    let waits = chat.is_some_and(card::waits);
    let doing = match told {
        _ if waits => Doing::Waits,
        Some(now) => now.doing,
        None => Doing::Works,
    };
    let head = match doing {
        Doing::Works => row()
            .gap(8.)
            .items_center()
            .child(strong(lang.is_working(&name(agent)), on.ink))
            .child(side::working(on)),
        Doing::Waits => row()
            .gap(8.)
            .flex_wrap()
            .items_center()
            .child(strong(name(agent), on.ink))
            .child(el().size(7., 7.).radius(3.5).fill(on.wait))
            .child(small(lang.waits_in_front(told.map_or(0, |now| now.holds_up)), on.ink)),
        Doing::Queued => {
            let behind = told.and_then(|now| now.behind.as_deref());
            let why = behind.map_or_else(|| lang.text("รอคิว").to_owned(), |one| lang.waits_for_files(&name(one)));
            row()
                .gap(8.)
                .flex_wrap()
                .items_center()
                .child(strong(name(agent), on.ink))
                .child(small(why, on.mute))
        }
    };
    let step = chat.filter(|chat| doing == Doing::Works && chat.works()).map(|chat| {
        let step = text(parts::honest(&card::doing(lang, chat)));
        step.font(look::UI).color(on.mute).truncate_fade().w_full()
    });
    let room_for = wide - FACE - APART;
    let asks = chat.and_then(|chat| {
        if let Some(q) = &chat.choice {
            // one at a time: they have the same keys
            let mut others = at_work(s, room)
                .into_iter()
                .filter_map(|one| chat_of(s, &room.item.id, &one));
            let first = others.find(|chat| chat.choice.is_some())?.slot;
            return (first == chat.slot).then(|| choice::panel(s, look, chat.slot, q, (room_for, high)));
        }
        let ask = chat.asks.first()?;
        let question = card::question(lang, chat, ask.id, &s.home, false)?;
        let many = chat.asks.len();
        Some(dock::permission(s, look, &question, many, high, Some(&s.view)))
    });
    let what = col()
        .gap(4.)
        .child(head)
        .children(step)
        .children(asks.map(|asks| asks.mt(6.)));
    beside(s, agent, what)
}
