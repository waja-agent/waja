//! The team of a chat, seen in the conversation: an office in which every worker walks to where its work
//! is done, or lanes that tell how long each thing took. It stands in place of the lines of the steps that
//! gave the work out, and leads to all that is known of a worker.
mod office;

pub(super) use office::{head as face, high as office_high, office, wide as office_wide};

use std::collections::BTreeMap;

use rune::{Color, El, Icon, Tx, col, el, row, text};

use super::{
    agents,
    dashboard::{self, Stage, accent},
    parts::{self, Kind, icons, lines, small, strong},
    studio::View,
    window::Screen,
};
use crate::{
    chat::{Chat, Slot},
    floor::Floor,
    items::{Item, Items, Sent},
    look::{self, Ground},
    shell::Page,
    swarm::{Doing, Past, Review, Run, Status, Worker},
};
use waja_protocol::StepState;

/// How the team of a chat is shown in it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TeamView {
    #[default]
    Office,
    Monitor,
    /// Each worker is a line, as any other step.
    Rows,
}

impl TeamView {
    pub const ALL: [TeamView; 3] = [Self::Office, Self::Monitor, Self::Rows];

    /// What it is called in the kept settings.
    pub fn code(self) -> &'static str {
        match self {
            Self::Office => "office",
            Self::Monitor => "monitor",
            Self::Rows => "rows",
        }
    }

    pub fn of(code: &str) -> Option<TeamView> {
        Self::ALL.into_iter().find(|view| view.code() == code)
    }

    pub(super) fn name(self, on: &Ground) -> &'static str {
        match self {
            Self::Office => "Agent Office",
            Self::Monitor => "Agent Monitor",
            Self::Rows => tr(on, "List", "รายการ"),
        }
    }
}

#[derive(Default)]
pub(super) struct Crew {
    pub view: TeamView,
    /// The offices that are seen, by the chat and the key of their team. That of the sample has no chat.
    floors: BTreeMap<(Option<Slot>, u64), Floor>,
    pictures: office::Pictures,
    /// How the dashboard shows a team, once the user has chosen it there.
    pub stage: Option<Stage>,
    /// The worker that is told of below, by its chat and its team, once the user has chosen one.
    picked: Option<(Slot, u64, u64)>,
    /// The cards that the user opened or shut, by their chat and their team.
    turned: BTreeMap<(Slot, u64), bool>,
}

/// Where the worker is told of that was pressed: below in the card of its chat, or in the dashboard.
#[derive(Clone, Copy)]
pub(super) enum Pick {
    Card(Slot),
    Dashboard,
}

impl Pick {
    pub fn choose(self, s: &mut Screen, team: u64, id: u64) {
        match self {
            Self::Card(slot) => s.crew.picked = Some((slot, team, id)),
            Self::Dashboard => s.studio.dashboard.select(id),
        }
    }
}

impl Crew {
    /// The view of the dashboard: the one that was chosen there, or that of the chat.
    pub fn stage(&self) -> Stage {
        self.stage.unwrap_or(match self.view {
            TeamView::Monitor => Stage::Monitor,
            TeamView::Office | TeamView::Rows => Stage::Office,
        })
    }

    /// Whether the card is open. Only the one of the last team is by itself.
    fn is_open(&self, chat: &Chat, run: &Run) -> bool {
        let last = || chat.teams().rfind(|run| is_team(run)).map(Run::key) == Some(run.key());
        let turned = self.turned.get(&(chat.slot, run.key()));
        turned.copied().unwrap_or_else(last)
    }
}

/// A single worker is a line like any other step.
fn is_team(run: &Run) -> bool {
    run.workers.len() > 1
}

pub(super) fn tr(on: &Ground, english: &'static str, thai: &'static str) -> &'static str {
    if on.lang.english() { english } else { thai }
}

pub(super) fn doing(on: &Ground, doing: Doing) -> &'static str {
    let (english, thai) = match doing {
        Doing::Prepare => ("Getting ready", "เตรียมงาน"),
        Doing::Think => ("Thinking", "คิดอยู่"),
        Doing::Tool => ("Using a tool", "ใช้เครื่องมือ"),
        Doing::Write => ("Writing", "กำลังตอบ"),
        Doing::Check => ("Being reviewed", "ตรวจคำตอบ"),
        Doing::Fix => ("Revising", "แก้คำตอบ"),
        Doing::Ask => ("Needs your approval", "รอคุณอนุมัติ"),
        Doing::Team => ("Waiting for its team", "รอลูกทีม"),
        Doing::Queue => ("In the queue", "รอคิว"),
        Doing::Done => ("Done", "เสร็จแล้ว"),
        Doing::Partial => ("Partial", crate::words::STEP_PARTIAL),
        Doing::Failed => ("Failed", crate::words::STEP_FAILED),
        Doing::Stopped => ("Stopped", crate::words::STEP_STOPPED),
    };
    tr(on, english, thai)
}

pub(super) fn glyph(doing: Doing) -> &'static Icon {
    match doing {
        Doing::Prepare | Doing::Queue => &icons::RUNNING,
        Doing::Think => &icons::MORE,
        Doing::Tool => &icons::TERMINAL,
        Doing::Write => &icons::RENAME,
        Doing::Check => &icons::SEARCH,
        Doing::Fix => &icons::AGAIN,
        Doing::Ask => &icons::NEEDS,
        Doing::Team => &icons::BRANCHES,
        Doing::Done | Doing::Partial => &icons::DONE,
        Doing::Failed | Doing::Stopped => &icons::CLOSE,
    }
}

/// A worker in a few words.
fn says(s: &Screen, on: &Ground, w: &Worker) -> String {
    format!("{} · {}", agents::name(s, w), doing(on, w.doing))
}

/// The teams of a chat that are shown as one each, the earliest first.
fn teams<'a>(s: &Screen, chat: &'a Chat) -> impl Iterator<Item = &'a Run> {
    let rows = s.crew.view == TeamView::Rows;
    chat.teams().filter(move |run| !rows && is_team(run))
}

/// The team that a chat has sent out in its last turn.
fn last_team(chat: &Chat) -> Option<&Run> {
    let run = chat.teams().next_back().filter(|run| is_team(run))?;
    let items = &chat.items;
    let begins = |n: &usize| matches!(items[*n], Item::User { .. } | Item::Heard { .. });
    let from = (0..items.len()).rev().find(begins).unwrap_or(0);
    // before its step is there nothing tells where it belongs, and then it has just begun
    let here = run.key() == u64::MAX || (from..items.len()).any(|n| run.items().any(|own| own == items.number(n)));
    (here && !(chat.works() && run.over)).then_some(run)
}

/// The team of an agent, in the room that it works for. As a list it is one line that leads to the whole.
pub(super) fn of_member(s: &Screen, on: &Ground, chat: &Chat, wide: f32, touch: bool) -> Option<El> {
    let run = last_team(chat)?;
    if s.crew.view != TeamView::Rows {
        return card(s, on, chat, run.key(), wide, touch);
    }
    let (slot, team, title) = (chat.slot, run.key(), title(on, run));
    let counts = counts(on, run, None);
    let says: Vec<&str> = counts.iter().map(|count| count.says.as_str()).collect();
    let told = counts.iter().map(|count| {
        row()
            .gap(6.)
            .items_center()
            .a11y_hidden()
            .child(dot(count.ink))
            .child(small(count.says.clone(), on.ink))
    });
    let line = row()
        .key("team-line")
        .role("button")
        .label(title.clone())
        .description(says.join(" "))
        .focusable(true)
        .tab_always(true)
        .w_full()
        .min_h(36.)
        .px(12.)
        .py(6.)
        .gap(12.)
        .flex_wrap()
        .items_center()
        .radius(look::radius::FIELD)
        .border(1., on.border())
        .hover(on.hover())
        .press(on.press())
        .on_press(move |s: &mut Screen, tx: &mut Tx| {
            s.visit(View::Dashboard, tx);
            s.studio.dashboard.shows(slot, team, None);
        })
        .child(strong(title, on.ink))
        .children(told)
        .child(el().grow(1.))
        .child(rune::icon(&icons::NEXT, 14.).color(on.icon_mute()).a11y_hidden());
    Some(line)
}

/// Which cards stand in the list of a chat in place of the steps that they tell of.
pub(super) struct Cards<'a> {
    items: &'a Items,
    /// The team of a step, by the number of the step.
    teams: BTreeMap<u64, u64>,
    /// Those that have no place yet.
    left: Vec<u64>,
    /// Whether the turn that is looked at has a card already.
    here: bool,
}

pub(super) enum Told {
    /// The item stands for itself.
    Not,
    /// The card of this team stands here.
    Here(u64),
    /// A card further up tells of it.
    Above,
}

impl<'a> Cards<'a> {
    pub(super) fn of(s: &Screen, chat: &'a Chat) -> Cards<'a> {
        let step = |run: &'a Run| run.items().map(|item| (item, run.key()));
        Cards {
            items: &chat.items,
            teams: teams(s, chat).flat_map(step).collect(),
            left: teams(s, chat).map(Run::key).collect(),
            here: false,
        }
    }

    fn team(&self, n: usize) -> Option<u64> {
        self.teams.get(&self.items.number(n)).copied()
    }

    /// Tells of the items one after the other.
    pub(super) fn tells(&mut self, n: usize) -> Told {
        let many = |item: &Item| matches!(item, Item::Step { tool, .. } if tool == "delegate_many");
        let team = match &self.items[n] {
            Item::User { state: Sent::Read, .. } | Item::Heard { .. } => {
                self.here = false;
                None
            }
            Item::Step { state, .. } if many(&self.items[n]) => {
                // the workers that it sent out stand behind it
                let next = self.items[n..].iter().position(|item| !many(item));
                let team = next.and_then(|next| self.team(n + next));
                // one that hired nobody still tells why by itself
                if team.is_none() && self.here && *state != StepState::Failed {
                    return Told::Above;
                }
                team
            }
            _ => self.team(n),
        };
        let Some(team) = team else { return Told::Not };
        self.here = true;
        match self.left.iter().position(|left| *left == team) {
            Some(at) => Told::Here(self.left.remove(at)),
            None => Told::Above,
        }
    }

    /// The team of the last turn, if its steps are not in the list.
    pub(super) fn rest(self) -> Option<u64> {
        self.left.into_iter().rfind(|team| *team == u64::MAX)
    }
}

impl Screen {
    pub(super) fn show_team(&mut self, view: TeamView) {
        self.crew.view = view;
        if let Some(host) = &mut self.host {
            host.save_team(view);
        }
    }
}

/// Lets everyone in the office go on, and comes back when the next one has something to do.
pub(super) fn poll(s: &mut Screen, tx: &mut Tx) -> bool {
    let slots = s.cards_in_room(); // each of a chat of its own
    let page = s.studio.page.filter(|_| s.shell.page() == Page::Chat);
    let mut open: Vec<((Option<Slot>, u64), &Run)> = vec![];
    match page {
        Some(View::Dashboard) if s.crew.stage() == Stage::Office => {
            let chat = dashboard::subject(&s.studio.dashboard, &s.shell);
            let shown = dashboard::shown(&s.studio.dashboard, chat);
            open.extend(shown.map(|(run, sample)| {
                let of = chat.map(|chat| chat.slot).filter(|_| !sample);
                ((of, run.key()), run)
            }));
        }
        None if s.crew.view == TeamView::Office => {
            let shown = s.shell.shown().filter(|_| s.shell.page() == Page::Chat);
            let whole = shown.into_iter().chain(s.thread_here());
            for chat in whole.filter_map(|slot| s.shell.chat(slot)) {
                let all = teams(s, chat).filter(|run| s.crew.is_open(chat, run));
                open.extend(all.map(|run| ((Some(chat.slot), run.key()), run)));
            }
            for chat in slots.into_iter().filter_map(|slot| s.shell.chat(slot)) {
                let last = last_team(chat).filter(|run| s.crew.is_open(chat, run));
                open.extend(last.map(|run| ((Some(chat.slot), run.key()), run)));
            }
        }
        _ => {}
    }
    if open.is_empty() {
        if !s.crew.floors.is_empty() {
            s.crew.floors.clear();
            s.crew.pictures.release();
        }
        return false;
    }
    s.crew.floors.retain(|key, _| open.iter().any(|(own, _)| own == key));
    let mut changed = false;
    for (key, run) in open {
        // who opens a chat, or a card, finds everyone at its place
        let still = s.reduced.get() || !s.crew.floors.contains_key(&key);
        let floor = s.crew.floors.entry(key).or_default();
        let step = floor.step(run, tx.clock(), still);
        changed |= step.changed;
        if let Some(next) = step.next {
            tx.wake_at(next);
        }
    }
    let (whole, again) = s.crew.pictures.settle(tx.clock());
    if let Some(again) = again {
        tx.wake_at(again);
    }
    changed || whole
}

/// The one to tell of while the user has chosen none: who needs the user, then what is seldom.
pub(super) fn matters<'a>(workers: impl Iterator<Item = &'a Worker>) -> Option<&'a Worker> {
    let rank = |w: &&Worker| {
        let rank = match w.doing {
            Doing::Ask => 7,
            Doing::Fix => 6,
            Doing::Check => 5,
            Doing::Tool | Doing::Write => 4,
            Doing::Think | Doing::Prepare => 3,
            Doing::Queue | Doing::Team => 2,
            Doing::Failed | Doing::Stopped | Doing::Partial => 1,
            Doing::Done => 0,
        };
        (rank, std::cmp::Reverse(w.id))
    };
    workers.max_by_key(rank)
}

pub(super) fn dot(ink: Color) -> El {
    el().size(7., 7.).radius(3.5).fill(ink).a11y_hidden()
}

/// What the workers of a team are counted by, each with the state whose colour it has.
pub(super) const GROUPS: [(&[Status], &str, &str, Status); 6] = [
    (&[Status::Done], "Done", "เสร็จ", Status::Done),
    (&[Status::Partial], "Partial", "บางส่วน", Status::Partial),
    (&[Status::Failed], "Failed", "ไม่สำเร็จ", Status::Failed),
    (&[Status::Stopped], "Stopped", "หยุด", Status::Stopped),
    (&[Status::Waiting, Status::Approval], "Waiting", "รอ", Status::Waiting),
    (
        &[Status::Active, Status::Checking, Status::Correcting],
        "Active",
        "ทำอยู่",
        Status::Active,
    ),
];

/// How many there are of one of [`GROUPS`], by its place there.
pub(super) struct Count {
    pub group: usize,
    pub many: usize,
    pub says: String,
    pub ink: Color,
}

/// How many there are of what matters, each with its colour. The group that is `kept` is there also without
/// anyone.
pub(super) fn counts(on: &Ground, run: &Run, kept: Option<usize>) -> Vec<Count> {
    let groups = GROUPS.iter().enumerate();
    groups
        .map(|(group, (which, english, thai, status))| {
            let many = run.workers.iter().filter(|w| which.contains(&w.status)).count();
            Count {
                group,
                many,
                says: format!("{} {many}", tr(on, english, thai)),
                ink: accent(on, *status),
            }
        })
        .filter(|count| count.many > 0 || kept == Some(count.group))
        .collect()
}

/// One line in the colours of all of them, each as long as its part of the team.
pub(super) fn shares(counts: &[Count]) -> El {
    let part = |count: &Count| el().h_full().grow(count.many as f32).w(0.).fill(count.ink);
    row().w_full().h(2.).a11y_hidden().children(counts.iter().map(part))
}

/// From this width on everything of the head is in one line.
const ROOMY: f32 = 600.;

pub(super) fn card(s: &Screen, on: &Ground, chat: &Chat, team: u64, wide: f32, touch: bool) -> Option<El> {
    let run = teams(s, chat).find(|run| run.key() == team)?;
    let slot = chat.slot;
    let open = s.crew.is_open(chat, run);
    let inner = wide - 2.;
    let counts = counts(on, run, None);
    let picked = s
        .crew
        .picked
        .filter(|(of, whose, _)| (*of, *whose) == (slot, team))
        .and_then(|(.., id)| run.find(id));
    let about = picked.or_else(|| matters(run.workers.iter()));
    let seen = open.then(|| match s.crew.view {
        TeamView::Monitor => monitor(s, on, chat, run, about, inner).key("monitor"),
        _ => {
            let of = (Some(slot), run);
            office(s, on, of, about.map(|w| w.id), |_| true, Pick::Card(slot), inner).key("office")
        }
    });
    Some(
        col()
            .key("team")
            .role("group")
            .label(tr(on, "Agent team", "ทีมเอเจนต์"))
            .w_full()
            .radius(look::radius::FIELD)
            .border(1., on.border())
            .clip_rounded(look::radius::FIELD)
            .child(head(s, on, chat, run, &counts, open, inner, touch))
            .child(shares(&counts))
            .children(seen)
            .children(about.filter(|_| open).map(|w| strip(s, on, (chat.slot, run), w, inner))),
    )
}

pub(super) fn title(on: &Ground, run: &Run) -> String {
    let (many, works) = (run.workers.len(), run.workers.iter().any(Worker::active));
    match (on.lang.english(), works) {
        (true, true) => format!("Team at work · {many} agents"),
        (true, false) => format!("Team finished · {many} agents"),
        (false, true) => format!("ทีมกำลังทำงาน {many} ตัว"),
        (false, false) => format!("ทีมทำงานจบแล้ว {many} ตัว"),
    }
}

/// How long the team has worked, if that is known.
pub(super) fn time(on: &Ground, run: &Run, now: Option<f64>) -> Option<El> {
    (!run.untimed).then(|| {
        text(on.lang.lasted(run.lasted(now) as u64))
            .font(look::UI.features("\"tnum\""))
            .color(on.mute)
            .a11y_hidden()
    })
}

/// A view that can be switched to, or that is on.
pub(super) fn tab(on: &Ground, name: &'static str, icon: &'static Icon, on_it: bool) -> El {
    let button = el()
        .role("button")
        .label(name)
        .help(name)
        .focusable(true)
        .size(28., 26.)
        .center()
        .radius(6.)
        .child(
            rune::icon(icon, 16.)
                .color(if on_it { on.ink } else { on.mute })
                .a11y_hidden(),
        );
    if on_it {
        on.raised(button.fill(on.sheet())).current(rune::Current::True)
    } else {
        button.hover_fill(on.hover())
    }
}

pub(super) fn switch(on: &Ground, tabs: impl IntoIterator<Item = El>) -> El {
    row()
        .role("group")
        .label(tr(on, "View of the team", "มุมมองทีม"))
        .gap(2.)
        .padding(2.)
        .radius(8.)
        .fill(on.said())
        .children(tabs)
}

#[allow(clippy::too_many_arguments)]
fn head(s: &Screen, on: &Ground, chat: &Chat, run: &Run, counts: &[Count], open: bool, wide: f32, touch: bool) -> El {
    let (slot, team) = (chat.slot, run.key());
    let title = title(on, run);
    let now = s.host.as_ref().and_then(|host| host.visible_time());
    let time = time(on, run, now);
    let folds = row()
        .key("team-folds")
        .role("button")
        .label(title.clone())
        .expanded(open)
        .focusable(true)
        .hover_group()
        .h(36.)
        .gap(9.)
        .grow(1.)
        .min_w(0.)
        .items_center()
        .radius(look::radius::SMALL)
        .on_press(move |s: &mut Screen| {
            s.crew.turned.insert((slot, team), !open);
        })
        .child(strong(title, on.ink).truncate().shrink())
        .children(time)
        .child(
            rune::icon(if open { &icons::UNFOLDED } else { &icons::FOLD }, 14.)
                .color(on.mute)
                .a11y_hidden()
                .group_opacity(if touch { 1. } else { 0.6 }, 1.),
        );
    let told = row()
        .gap(12.)
        .items_center()
        .flex_wrap()
        .children(counts.iter().map(|count| {
            row()
                .gap(6.)
                .items_center()
                .child(dot(count.ink))
                .child(small(count.says.clone(), on.ink))
        }));
    let views = open.then(|| {
        let one = |view: TeamView, icon: &'static Icon| {
            tab(on, view.name(on), icon, s.crew.view == view).on_press(move |s: &mut Screen| s.show_team(view))
        };
        switch(
            on,
            [
                one(TeamView::Office, &icons::OFFICE),
                one(TeamView::Monitor, &icons::LANES),
            ],
        )
    });
    let first = row().w_full().gap(14.).items_center().child(folds);
    let all = col().w_full().pl(14.).pr(10.).py(7.);
    if wide >= ROOMY {
        return all.child(first.child(told).children(views));
    }
    all.gap(2.).child(first.children(views)).child(told)
}

/// So many of the last things a worker did are told, and half of them where there is little room.
const TRAIL: usize = 5;

/// The worker that was chosen: what it is to do, what came of it, and the way to all of it.
fn strip(s: &Screen, on: &Ground, (slot, run): (Slot, &Run), w: &Worker, wide: f32) -> El {
    let ink = accent(on, w.status);
    let now = s.host.as_ref().and_then(|host| host.visible_time());
    let whole = w.lasted(now);
    // what it told more of while it did the same is one thing here
    let runs: Vec<&[Past]> = w.history.chunk_by(|one, next| one.doing == next.doing).collect();
    let trail: Vec<String> = runs
        .iter()
        .enumerate()
        .skip(runs.len().saturating_sub(if wide >= ROOMY { TRAIL } else { TRAIL / 2 }))
        .map(|(n, run)| {
            let past = &run[0];
            let ends = runs.get(n + 1).map(|next| next[0].at);
            let took = ends
                .or_else(|| w.active().then_some(whole))
                .map(|end| (end - past.at).max(0.));
            let took = took
                .filter(|took| *took >= 1.)
                .map(|took| format!(" {}", on.lang.lasted(took as u64)));
            format!("{}{}", doing(on, past.doing), took.unwrap_or_default())
        })
        .collect();
    let (team, id) = (run.key(), w.id);
    let more = parts::button(on, Kind::Plain, tr(on, "Details", "รายละเอียด"))
        .small()
        .on_press(move |s: &mut Screen, tx: &mut Tx| {
            s.visit(View::Dashboard, tx);
            s.studio.dashboard.shows(slot, team, Some(id));
        })
        .build();
    let head = row()
        .w_full()
        .gap(8.)
        .items_center()
        .child(strong(agents::name(s, w).to_owned(), on.ink))
        .child(strong(doing(on, w.doing), ink).truncate().shrink())
        .children(
            w.verification()
                .map(|told| small(on.lang.text(told).to_owned(), on.mute)),
        )
        .child(el().grow(1.))
        .children((wide >= ROOMY).then(|| small(format!("#{id} · {}/{}", nth(run, id), run.workers.len()), on.faint)));
    let words = |what: &str, ink| lines(parts::honest(what), ink).max_lines(2).wrap_anywhere();
    let report = Some(crate::card::plain(&w.report)).filter(|report| !report.is_empty());
    let told = col()
        .grow(1.)
        .w(0.)
        .child(head)
        .child(words(w.duty(), on.ink))
        .children(report.map(|report| words(&report, on.mute)))
        .child(
            text(trail.join("  ›  "))
                .font(look::META)
                .color(on.mute)
                .w_full()
                .wrap(),
        );
    row()
        .key("team-about")
        .w_full()
        .gap(12.)
        .px(14.)
        .py(10.)
        .items_start()
        .fill(on.said().alpha(0.5))
        .child(agents::portrait(s, w, 36.).mt(3.))
        .child(told)
        .child(more)
}

fn nth(run: &Run, id: u64) -> usize {
    run.workers.iter().position(|w| w.id == id).map_or(0, |at| at + 1)
}

/// So many lanes at most. The others are in the dashboard.
const LANES: usize = 40;

/// How strong the colour of its state is for something a worker does.
pub(super) fn strength(doing: Doing) -> f32 {
    match doing {
        Doing::Prepare | Doing::Think => 0.35,
        Doing::Tool => 0.7,
        _ => 1.,
    }
}

/// The scale of time that all lanes of a team have.
#[derive(Clone, Copy)]
pub(super) struct Times<'a> {
    pub run: &'a Run,
    pub now: Option<f64>,
    /// How many seconds it is long.
    pub span: f64,
}

impl<'a> Times<'a> {
    pub fn of(run: &'a Run, now: Option<f64>) -> Times<'a> {
        Times {
            run,
            now,
            span: run.lasted(now).max(1.),
        }
    }

    /// What a worker spent its time on, in a lane that is `room` long.
    pub fn lane(&self, on: &Ground, w: &Worker, room: f32, high: f32) -> El {
        let from = self.run.since(w);
        let whole = w.lasted(self.now);
        let place = |seconds: f64| (seconds / self.span) as f32 * room;
        let parts_of = w
            .history
            .iter()
            .enumerate()
            .filter(|(_, past)| past.doing.goes_on())
            .map(|(n, past)| {
                let end = w.history.get(n + 1).map_or(whole, |next| next.at);
                let left = place(from + past.at);
                let long = place((end - past.at).max(0.)).max(1.5);
                el().absolute(left.min(room - 1.5), 0.)
                    .size(long.min(room - left).max(1.5), high)
                    .fill(accent(on, past.doing.status()).alpha(strength(past.doing)))
            });
        // without times all that is known is how it ended
        let untimed = self.run.untimed;
        let whole = untimed.then(|| el().size(room, high).fill(accent(on, w.status)));
        el().size(room, high)
            .clip_rounded(high / 2.)
            .fill(on.said())
            .a11y_hidden()
            .children(parts_of.filter(|_| !untimed))
            .children(whole)
    }
}

/// The lanes of these workers, as wide as there is room, in two columns if there are many.
#[allow(clippy::too_many_arguments)]
pub(super) fn lanes(
    s: &Screen,
    on: &Ground,
    times: Times,
    workers: &[&Worker],
    about: Option<u64>,
    pick: Pick,
    wide: f32,
    high: f32,
) -> El {
    const GAP: f32 = 16.;
    let team = times.run.key();
    let columns = if wide >= ROOMY - 2. * IN && workers.len() > 4 {
        2
    } else {
        1
    };
    let lane = (wide - GAP * (columns - 1) as f32) / columns as f32;
    let (name, state) = (lane * 0.34, 84.);
    let room = (lane - 12. - 18. - name - state - 3. * 8.).max(24.);
    let lanes = workers.iter().map(|w| {
        let id = w.id;
        press(s, on, w, about == Some(id))
            .key(format!("lane-{id}"))
            .w(lane)
            .h(high)
            .px(6.)
            .gap(8.)
            .on_press(move |s: &mut Screen| pick.choose(s, team, id))
            .child(agents::portrait(s, w, 18.))
            .child(
                text(parts::honest(w.duty()))
                    .font(look::META)
                    .color(on.ink)
                    .w(name)
                    .truncate(),
            )
            .child(times.lane(on, w, room, 8.))
            .child(
                text(doing(on, w.doing))
                    .font(look::medium(look::META))
                    .color(accent(on, w.status))
                    .w(state)
                    .truncate(),
            )
    });
    row().w_full().flex_wrap().gap(0.).justify_between().children(lanes)
}

/// The row of a worker, to be pressed.
pub(super) fn press(s: &Screen, on: &Ground, w: &Worker, chosen: bool) -> El {
    row()
        .role("button")
        .label(format!("{} {}", parts::honest(w.duty()), doing(on, w.doing)))
        .description(agents::name(s, w))
        .focusable(true)
        .items_center()
        .radius(look::radius::SMALL)
        .fill(if chosen { on.press() } else { Color::TRANSPARENT })
        .hover_fill(on.hover())
}

/// What there is to count of a team besides the states of its workers.
pub(super) fn facts(on: &Ground, run: &Run) -> El {
    let passed = run.workers.iter().filter(|w| w.review == Some(Review::Passed)).count();
    let fixed = run.workers.iter().filter(|w| w.corrections > 0).count();
    let running = run.workers.iter().filter(|w| w.status.running()).count();
    let deep = run.workers.iter().map(|w| w.depth).max().unwrap_or_default();
    let facts = [
        (
            if run.limit == 0 {
                String::new()
            } else {
                format!("{running}/{}", run.limit)
            },
            tr(on, "at once", "ทำพร้อมกัน"),
        ),
        (passed.to_string(), tr(on, "passed the review", "ผ่านการตรวจ")),
        (fixed.to_string(), tr(on, "were revised", "ถูกแก้คำตอบ")),
        (deep.to_string(), tr(on, "levels deep", "ชั้นลึกสุด")),
    ];
    row().w_full().flex_wrap().gaps(2., 22.).px(6.).children(
        facts
            .into_iter()
            .filter(|(many, _)| !many.is_empty())
            .map(|(many, says)| {
                row()
                    .gap(6.)
                    .items_center()
                    .child(text(many).font(look::HEAD.features("\"tnum\"")).color(on.ink))
                    .child(small(says, on.mute))
            }),
    )
}

/// What the lanes of a card leave free at each side.
const IN: f32 = 14.;

/// One lane for each worker, all on the same scale of time.
fn monitor(s: &Screen, on: &Ground, chat: &Chat, run: &Run, about: Option<&Worker>, wide: f32) -> El {
    let now = s.host.as_ref().and_then(|host| host.visible_time());
    // a whole team is seen at once in a window of the usual size
    let high = if run.workers.len() > 16 { 21. } else { 26. };
    let workers: Vec<&Worker> = run.workers.iter().take(LANES).collect();
    let lanes = lanes(
        s,
        on,
        Times::of(run, now),
        &workers,
        about.map(|w| w.id),
        Pick::Card(chat.slot),
        wide - 2. * IN,
        high,
    );
    let more = run.workers.len().saturating_sub(LANES);
    let more = (more > 0).then(|| {
        let says = if on.lang.english() {
            format!("Show {more} more in the dashboard")
        } else {
            format!("ดูอีก {more} ตัวใน Swarm Dashboard")
        };
        parts::button(on, Kind::Plain, says)
            .small()
            .on_press(|s: &mut Screen, tx: &mut Tx| s.visit(View::Dashboard, tx))
            .build()
    });
    col()
        .w_full()
        .px(IN)
        .pt(6.)
        .pb(8.)
        .gap(6.)
        .child(facts(on, run))
        .child(lanes)
        .children(more)
}

/// The choice of the view, for the settings.
pub(in crate::views) fn choice(s: &Screen, on: &Ground) -> El {
    let title = tr(on, "Agent teams in the chat", "ทีมเอเจนต์ในแชท");
    row()
        .role("radiogroup")
        .label(title)
        .gap(10.)
        .flex_wrap()
        .children(TeamView::ALL.map(|view| {
            let chosen = s.crew.view == view;
            let bar = |wide: f32, ink: Color| el().size(wide, 5.).radius(2.5).fill(ink);
            let picture = match view {
                TeamView::Office => office::small(&s.crew, 132., 74.),
                TeamView::Monitor => col().size(132., 74.).justify_center().gap(6.).px(14.).children(
                    [
                        (22., 58., Status::Active),
                        (40., 36., Status::Checking),
                        (12., 74., Status::Done),
                        (30., 50., Status::Correcting),
                    ]
                    .map(|(off, long, status)| row().child(bar(long, accent(on, status)).ml(off))),
                ),
                TeamView::Rows => col()
                    .size(132., 74.)
                    .justify_center()
                    .gap(8.)
                    .px(16.)
                    .children([76., 56., 84.].map(|long| {
                        row()
                            .gap(7.)
                            .items_center()
                            .child(dot(on.mute))
                            .child(bar(long, on.edge))
                    })),
            };
            col()
                .key(format!("team-view-{}", view.code()))
                .role("radio")
                .label(view.name(on))
                .checked(chosen)
                .focusable(true)
                .tab_always(true)
                .padding(6.)
                .gap(5.)
                .items_center()
                .radius(9.)
                .fill(on.paper)
                .border(
                    if chosen { 2. } else { 1. },
                    if chosen { on.selection() } else { on.line },
                )
                .hover_fill(on.touched(on.paper))
                .on_press(move |s: &mut Screen| s.show_team(view))
                .child(row().clip_rounded(5.).fill(on.said()).child(picture).a11y_hidden())
                .child(strong(view.name(on), if chosen { on.ink } else { on.mute }))
        }))
}

/// The pictures are there at once, for a picture of the window.
pub(super) fn ready(s: &mut Screen) {
    s.crew.pictures.ready();
}

/// Everyone is in place at once, for a picture of the window.
pub(super) fn stands(s: &mut Screen, slot: Option<Slot>, view: TeamView) {
    s.crew.view = view;
    ready(s);
    if let Some(chat) = slot.and_then(|slot| s.shell.chat(slot)) {
        for run in chat.teams() {
            let floor = s.crew.floors.entry((Some(chat.slot), run.key())).or_default();
            floor.step(run, 0., true);
        }
    }
    if let Some((run, true)) = dashboard::shown(&s.studio.dashboard, None) {
        s.crew.floors.entry((None, run.key())).or_default().step(run, 0., true);
    }
}

pub(super) fn wakes(s: &mut Screen, waker: rune::Waker) {
    s.crew.pictures.wakes(waker);
}
