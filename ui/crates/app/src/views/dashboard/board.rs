//! What was asked for, who does which part of it, and beside that what was said: on the board of the room
//! that the team works for, or else what its leader handed out and what came back.

use std::borrow::Cow;
use std::rc::Rc;

use rune::{Color, El, GrowthSpec, LiveRegion, ScrollSpec, Span, col, el, rich, row, text};
use rune_kit::ScrollBar;
use waja_protocol::{BoardLine, LineEnd, LineKind};

use super::{Pick, Team, Worker, accent, crew};
use crate::card;
use crate::chat::{Chat, Item};
use crate::look::{self, Ground};
use crate::swarm::{Run, Status};
use crate::views::parts::{self, icons, lines, small, strong};
use crate::views::window::Screen;
use crate::views::{agents, art, room};
use crate::words;

/// Who leads the team, in a line of [`handed`]. No agent is called so.
const LEADER: &str = "";
/// What is free at both sides of the tasks and of the lines.
const IN: f32 = 18.;
/// What is free around the words of a task on its ground.
const ROUND: f32 = 6.;
const FACE: f32 = 30.;
/// Between two lines.
const BETWEEN: f32 = 18.;
/// So many characters of a task or of a report are looked at for a line. The details have all of it.
const MOST: usize = 2000;

/// The tasks that the leader of a team gave, and what its workers brought back, in the order of time, where
/// a task comes first. Who still works has brought nothing back.
pub(super) fn handed(run: &Run) -> Vec<BoardLine> {
    let called = |id: Option<u64>| {
        let worker = id.and_then(|id| run.find(id));
        worker.map_or_else(
            || LEADER.to_owned(),
            |w| {
                let old = agents::old(&w.role).unwrap_or(&w.role);
                w.agent.clone().unwrap_or_else(|| old.to_owned())
            },
        )
    };
    let line = |at: f64, from: String, to: String, kind, text: &str, end| BoardLine {
        seq: 0,
        at: at as i64,
        from: Some(from),
        to: vec![to],
        kind,
        text: text.chars().take(MOST).collect(),
        about: None,
        thread: None,
        title: None,
        end,
        routine: false,
        on: None,
    };
    let mut all = vec![];
    for w in &run.workers {
        let (leader, own, began) = (called(w.parent), called(Some(w.id)), run.since(w));
        let task = line(began, leader.clone(), own.clone(), LineKind::Message, w.duty(), None);
        all.push((began, task));
        if !w.active() {
            let end = match w.status {
                Status::Failed => Some(LineEnd::Failed),
                Status::Stopped => Some(LineEnd::Stopped),
                _ => None,
            };
            let ends = began + w.lasted(None);
            all.push((ends, line(ends, own, leader, LineKind::Result, &w.report, end)));
        }
    }
    let back = |line: &BoardLine| line.kind == LineKind::Result;
    all.sort_by(|a, b| a.0.total_cmp(&b.0).then(back(&a.1).cmp(&back(&b.1))));
    let numbered = (1..).zip(all);
    numbered.map(|(seq, (_, line))| BoardLine { seq, ..line }).collect()
}

/// What the work of the team was asked for with: what was said last before its first step.
fn goal<'a>(chat: &'a Chat, run: &Run) -> Option<&'a str> {
    let first = (0..chat.items.len()).find(|n| chat.items.number(*n) == run.key())?;
    chat.items[..first].iter().rev().find_map(|item| match item {
        Item::User { text, .. } | Item::Heard { text, .. } => Some(text.as_str()),
        _ => None,
    })
}

pub(super) fn surface(
    team: &Team,
    chat: Option<&Chat>,
    workers: &[&Worker],
    nothing: impl Fn() -> El,
    wide: f32,
    split: bool,
) -> El {
    let on = team.on;
    let chat = chat.filter(|_| !team.sample);
    let of_room = chat.and_then(|chat| team.s.shell.room(chat.room.as_deref()?));
    let left = if split { (wide * 0.4).round() } else { wide };
    let right = if split { wide - left - 1. } else { wide };
    let said = match &of_room {
        Some(room) => of_a_room(&room.item.id, room.lines.len(), on.kit.dark, right),
        None => of_a_team(team, chat, right),
    };
    let explains = of_room.is_some().then(|| explains(on));
    let tasks = tasks(team, chat, workers, nothing);
    let line = || el().fill(on.border());
    let log = |what: El| {
        what.key("board-lines")
            .role("log")
            .live_region(LiveRegion::Off)
            .label(on.lang.text(words::TALK))
            .w_full()
            .grow(1.)
            .min_h(0.)
            .py(IN)
    };
    let foot = explains.map(|says| col().w_full().child(line().w_full().h(1.)).child(says));
    if !split {
        // there is no room for both beside each other: they are moved together
        let all = col().child(tasks).child(line().w_full().h(1.)).child(said);
        let all = log(all.gap(IN)).scroll(ScrollSpec::default());
        return col().key("board").child(all.scroll_bar_styled(on.bar())).children(foot);
    }
    let tasks = col()
        .key("board-tasks")
        .w(left)
        .h_full()
        .py(IN)
        .scroll(ScrollSpec::default())
        .child(tasks)
        .scroll_bar_styled(on.bar());
    let said = log(col().child(said)).scroll(ScrollSpec { stick_bottom: true });
    row().key("board").child(tasks).child(line().w(1.).h_full()).child(
        col()
            .w(right)
            .h_full()
            .child(said.scroll_bar_styled(on.bar()))
            .children(foot),
    )
}

/// What an agent can do to another one in a room.
fn explains(on: &Ground) -> El {
    let part = |first: &'static str, more: &'static str| {
        let (first, more) = (on.lang.text(first), on.lang.text(more));
        let bold = Span::new(0, first.len()).weight(530.).color(on.ink);
        let says = format!("{first} {more}");
        rich(says, vec![bold]).font(look::SMALL).color(on.mute)
    };
    row()
        .w_full()
        .px(IN)
        .py(12.)
        .gaps(4., 18.)
        .flex_wrap()
        .child(part("ถาม", "ปลุกคนรับให้ตอบ"))
        .child(part("แจ้งไว้", "อ่านในรอบถัดไป ไม่ปลุก"))
        .child(small(on.lang.text("ถามคนเดิมได้ 3 ครั้งต่องาน"), on.mute))
}

// ---- who does what ----

fn tasks(team: &Team, chat: Option<&Chat>, workers: &[&Worker], nothing: impl Fn() -> El) -> El {
    let (on, run) = (team.on, team.run);
    let lang = on.lang;
    let goal = chat.and_then(|chat| goal(chat, run)).map(|goal| {
        let goal = parts::honest(&card::plain(goal));
        col()
            .w_full()
            .padding(16.)
            .gap(8.)
            .radius(look::radius::FIELD)
            .fill(on.said())
            .child(small(lang.text("เป้าหมาย"), on.mute))
            .child(
                text(goal)
                    .font(look::medium(look::TEXT))
                    .color(on.ink)
                    .w_full()
                    .wrap()
                    .wrap_anywhere()
                    .max_lines(4),
            )
    });
    let done = run.workers.iter().filter(|w| w.status == Status::Done).count();
    let head = row()
        .w_full()
        .items_center()
        .child(small(lang.text("งาน"), on.mute).grow(1.))
        .child(small(format!("{done} / {}", run.workers.len()), on.mute));
    let rows = workers.iter().enumerate().map(|(n, w)| {
        let line = (n > 0).then(|| {
            el().w_full()
                .px(ROUND)
                .child(el().w_full().h(1.).fill(on.soft_border()))
        });
        col().w_full().children(line).child(task(team, w))
    });
    let rows = match workers.is_empty() {
        true => nothing(),
        false => col().w_full().children(rows),
    };
    // what a task is pressed at is a little wider than what stands in it
    let inner = |what: El| el().w_full().px(IN).child(what);
    col()
        .w_full()
        .gap(12.)
        .children(goal.map(inner))
        .child(inner(head))
        .child(el().w_full().px(IN - ROUND).child(rows))
}

/// A task: what it is, how it stands, and who does it. All that is known of it is behind it.
fn task(team: &Team, w: &Worker) -> El {
    let on = team.on;
    let (key, id, ink) = (team.run.key(), w.id, accent(on, w.status));
    let took = (!team.run.untimed && !w.active()).then(|| on.lang.lasted(w.lasted(None) as u64));
    let doing = crew::doing(on, w.doing);
    let stands = match took {
        Some(took) => format!("{doing} {took}"),
        None => doing.to_owned(),
    };
    let duty = if w.active() { on.ink } else { on.mute };
    crew::press(team.s, on, w, false)
        .key(format!("task-{id}"))
        .w_full()
        .min_h(52.)
        .px(ROUND)
        .gap(12.)
        .on_press(move |s: &mut Screen| Pick::Dashboard.choose(s, key, id))
        .child(mark(on, w.status, ink))
        .child(
            col()
                .a11y_hidden()
                .grow(1.)
                .w(0.)
                .child(strong(parts::honest(w.duty()), duty).truncate().w_full())
                .child(text(stands).font(look::META).color(ink)),
        )
        .child(team.face(w, 24.))
}

fn mark(on: &Ground, status: Status, ink: Color) -> El {
    let mark = el().size(18., 18.).radius(9.).center().a11y_hidden();
    let filled = |icon| mark.clone().fill(ink).child(rune::icon(icon, 12.).color(on.paper));
    match status {
        Status::Done => filled(&icons::DONE),
        Status::Failed | Status::Stopped => filled(&icons::CLOSE),
        _ => mark.border(1.6, ink).child(crew::dot(ink)),
    }
}

// ---- what was said ----

fn rolled(
    many: usize,
    key: impl Fn(usize) -> String + 'static,
    draw: impl Fn(&Screen, usize) -> Option<El> + 'static,
) -> El {
    col().key("lines").w_full().growth(GrowthSpec::default()).virtual_rows(
        many,
        64.,
        move |_: &Screen, n| Cow::Owned(key(n)),
        move |s: &Screen, n| {
            let above = if n == 0 { 0. } else { BETWEEN };
            el().w_full().px(IN).pt(above).children(draw(s, n))
        },
    )
}

fn of_a_room(id: &str, many: usize, dark: bool, wide: f32) -> El {
    let (id, own) = (id.to_owned(), id.to_owned());
    let key = move |n| format!("{own}-{n}");
    rolled(many, key, move |s, n| {
        let on = &s.look.of(dark).window;
        let room = s.shell.room(&id)?;
        Some(room::told(s, on, room.lines.get(n)?, wide - 2. * IN))
    })
}

fn of_a_team(team: &Team, chat: Option<&Chat>, wide: f32) -> El {
    let all: Rc<[BoardLine]> = handed(team.run).into();
    let (dark, untimed) = (team.on.kit.dark, team.run.untimed);
    let leader = chat.and_then(|chat| chat.agent.clone());
    let keys = Rc::clone(&all);
    let key = move |n: usize| format!("handed-{}-{}", keys[n].at, keys[n].seq);
    rolled(all.len(), key, move |s, n| {
        let on = &s.look.of(dark).window;
        let line = all.get(n)?;
        Some(one(s, on, line, leader.as_deref(), untimed, wide - 2. * IN))
    })
}

/// A line of [`handed`].
fn one(s: &Screen, on: &Ground, line: &BoardLine, leader: Option<&str>, untimed: bool, wide: f32) -> El {
    let lang = on.lang;
    let id = |id: &str| {
        if id == LEADER {
            leader.map(str::to_owned)
        } else {
            Some(id.to_owned())
        }
    };
    let name = |id: &Option<String>| match id {
        Some(id) => agents::who(s, Some(id), id).0.to_owned(),
        None => "Waja".to_owned(),
    };
    let from = id(line.from.as_deref().unwrap_or(LEADER));
    let to = id(line.to.first().map_or(LEADER, String::as_str));
    let face = match &from {
        Some(id) => agents::face(s, Some(id), id, FACE),
        None => art::bot(FACE),
    };
    let ink = match &to {
        Some(id) => on.called(art::tint(id, &agents::who(s, Some(id), id).1)),
        None => on.ink,
    };
    let verb = lang.text(match line.kind {
        LineKind::Result => "ส่งผลให้",
        _ => "มอบงานให้",
    });
    let clock = (!untimed).then(|| lang.lasted(line.at.max(0) as u64));
    let (from, to) = (name(&from), format!("@{}", name(&to)));
    let says = [from.as_str(), verb, &to].join(" ");
    let head = row()
        .role("group")
        .label(says)
        .w_full()
        .flex_wrap()
        .gap(6.)
        .items_center()
        .child(strong(from, on.ink).a11y_hidden())
        .child(small(verb, on.mute).a11y_hidden())
        .child(small(to, ink).a11y_hidden())
        .children(clock.map(|clock| text(clock).font(look::META).color(on.faint).a11y_hidden()));
    let said = parts::honest(&card::plain(&line.text));
    let said = (!said.trim().is_empty()).then(|| lines(said, on.ink).wrap_anywhere().max_lines(8).selectable(true));
    let end = line.end.map(|end| match end {
        LineEnd::Failed => small(lang.text(words::STEP_FAILED), on.bad),
        LineEnd::Stopped => small(lang.text(words::STEP_STOPPED), on.mute),
    });
    row()
        .w(wide)
        .gap(12.)
        .items_start()
        .child(face)
        .child(col().grow(1.).w(0.).gap(2.).child(head).children(end).children(said))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::language::Language;

    /// A chat from before there were agents names a role. The board has to show the same face for it as the
    /// tasks beside it.
    #[test]
    fn a_role_of_an_old_chat_is_told_by_the_id_of_its_agent() {
        for lang in [Language::Thai, Language::English] {
            let run = super::super::example(lang);
            let lines = handed(&run);
            let back = lines.iter().filter(|line| line.kind == LineKind::Result).count();
            let ended = run.workers.iter().filter(|w| !w.active()).count();
            assert_eq!((lines.len() - back, back), (run.workers.len(), ended));
            let mut names = lines.iter().flat_map(|line| line.from.iter().chain(&line.to));
            assert!(names.all(|name| agents::old(name).is_none()), "{lines:?}");
            assert!(lines.is_sorted_by_key(|line| (line.at, line.seq)));
        }
    }
}
