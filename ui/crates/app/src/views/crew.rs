//! The team of a chat, seen in the conversation: an office in which every worker walks to where its work
//! is done, or lanes that tell how long each thing took. It stands in place of the lines of the steps that
//! gave the work out, and leads to all that is known of a worker.
mod office;

use std::collections::BTreeMap;

use rune::{Color, El, Icon, Tx, col, el, row, text};

use super::{
    art,
    dashboard::accent,
    parts::{self, Kind, icons, lines, small, strong},
    studio::{PEOPLE, View},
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
    /// By the keys of the teams whose offices are open in the chat that is shown.
    floors: BTreeMap<u64, Floor>,
    pictures: office::Pictures,
    /// The chat whose offices are shown.
    shown: Option<Slot>,
    /// The worker that is told of below, by its chat and its team, once the user has chosen one.
    picked: Option<(Slot, u64, u64)>,
    /// The cards that the user opened or shut, by their chat and their team.
    turned: BTreeMap<(Slot, u64), bool>,
}

impl Crew {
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

fn doing(on: &Ground, doing: Doing) -> &'static str {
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

fn glyph(doing: Doing) -> &'static Icon {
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
fn says(on: &Ground, w: &Worker) -> String {
    format!("{} · {}", on.lang.text(&w.role), doing(on, w.doing))
}

/// The teams of a chat that are shown as one each, the earliest first.
fn teams<'a>(s: &Screen, chat: &'a Chat) -> impl Iterator<Item = &'a Run> {
    let rows = s.crew.view == TeamView::Rows;
    chat.teams().filter(move |run| !rows && is_team(run))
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
            Item::User { state: Sent::Read, .. } => {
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
    let shown = s.shell.shown();
    let there = s.shell.page() == Page::Chat && s.studio.page.is_none() && s.crew.view == TeamView::Office;
    let chat = shown.filter(|_| there).and_then(|slot| s.shell.chat(slot));
    let open: Vec<&Run> = chat.map_or(vec![], |chat| {
        teams(s, chat).filter(|run| s.crew.is_open(chat, run)).collect()
    });
    if open.is_empty() {
        if s.crew.shown.take().is_some() {
            s.crew.floors.clear();
            s.crew.pictures.release();
        }
        return false;
    }
    if s.crew.shown != shown {
        s.crew.floors.clear();
        s.crew.shown = shown;
    }
    s.crew.floors.retain(|key, _| open.iter().any(|run| run.key() == *key));
    let mut changed = false;
    for run in open {
        // who opens a chat, or a card, finds everyone at its place
        let still = s.reduced.get() || !s.crew.floors.contains_key(&run.key());
        let floor = s.crew.floors.entry(run.key()).or_default();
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
fn matters(run: &Run) -> Option<&Worker> {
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
    run.workers.iter().max_by_key(rank)
}

fn dot(ink: Color) -> El {
    el().size(7., 7.).radius(3.5).fill(ink).a11y_hidden()
}

/// How many there are of what matters, each with its colour.
fn counts(on: &Ground, run: &Run) -> Vec<(usize, &'static str, Color)> {
    let many = |which: &[Status]| run.workers.iter().filter(|w| which.contains(&w.status)).count();
    [
        (many(&[Status::Done]), tr(on, "Done", "เสร็จ"), Status::Done),
        (many(&[Status::Partial]), tr(on, "Partial", "บางส่วน"), Status::Partial),
        (many(&[Status::Failed]), tr(on, "Failed", "ไม่สำเร็จ"), Status::Failed),
        (many(&[Status::Stopped]), tr(on, "Stopped", "หยุด"), Status::Stopped),
        (
            many(&[Status::Waiting, Status::Approval]),
            tr(on, "Waiting", "รอ"),
            Status::Waiting,
        ),
        (
            many(&[Status::Active, Status::Checking, Status::Correcting]),
            tr(on, "Active", "ทำอยู่"),
            Status::Active,
        ),
    ]
    .into_iter()
    .filter(|(many, ..)| *many > 0)
    .map(|(many, says, status)| (many, says, accent(on, status)))
    .collect()
}

/// From this width on everything of the head is in one line.
const ROOMY: f32 = 600.;

pub(super) fn card(s: &Screen, on: &Ground, chat: &Chat, team: u64, wide: f32, touch: bool) -> Option<El> {
    let run = teams(s, chat).find(|run| run.key() == team)?;
    let slot = chat.slot;
    let open = s.crew.is_open(chat, run);
    let inner = wide - 2.;
    let counts = counts(on, run);
    let parts_of = counts
        .iter()
        .map(|(many, _, ink)| el().h_full().grow(*many as f32).w(0.).fill(*ink));
    let bar = row().w_full().h(2.).a11y_hidden().children(parts_of);
    let picked = s
        .crew
        .picked
        .filter(|(of, whose, _)| (*of, *whose) == (slot, team))
        .and_then(|(.., id)| run.find(id));
    let about = picked.or_else(|| matters(run));
    let seen = open.then(|| match s.crew.view {
        TeamView::Monitor => monitor(s, on, chat, run, about, inner).key("monitor"),
        _ => office::office(s, on, slot, run, about.map(|w| w.id), inner).key("office"),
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
            .child(bar)
            .children(seen)
            .children(about.filter(|_| open).map(|w| strip(s, on, run, w, inner))),
    )
}

#[allow(clippy::too_many_arguments)]
fn head(
    s: &Screen,
    on: &Ground,
    chat: &Chat,
    run: &Run,
    counts: &[(usize, &'static str, Color)],
    open: bool,
    wide: f32,
    touch: bool,
) -> El {
    let (slot, team) = (chat.slot, run.key());
    let (many, works) = (run.workers.len(), run.workers.iter().any(Worker::active));
    let title = match (on.lang.english(), works) {
        (true, true) => format!("Team at work · {many} agents"),
        (true, false) => format!("Team finished · {many} agents"),
        (false, true) => format!("ทีมกำลังทำงาน {many} ตัว"),
        (false, false) => format!("ทีมทำงานจบแล้ว {many} ตัว"),
    };
    let now = s.host.as_ref().and_then(|host| host.visible_time());
    let time = (!run.untimed).then(|| {
        text(on.lang.lasted(run.lasted(now) as u64))
            .font(look::UI.features("\"tnum\""))
            .color(on.mute)
            .a11y_hidden()
    });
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
        .children(counts.iter().map(|(many, says, ink)| {
            row()
                .gap(6.)
                .items_center()
                .child(dot(*ink))
                .child(small(format!("{says} {many}"), on.ink))
        }));
    let views = open.then(|| {
        let one = |view: TeamView, icon: &'static Icon| {
            let on_it = s.crew.view == view;
            let button = el()
                .role("button")
                .label(view.name(on))
                .help(view.name(on))
                .focusable(true)
                .size(28., 26.)
                .center()
                .radius(6.)
                .on_press(move |s: &mut Screen| s.show_team(view))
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
        };
        row()
            .role("group")
            .label(tr(on, "View of the team", "มุมมองทีม"))
            .gap(2.)
            .padding(2.)
            .radius(8.)
            .fill(on.said())
            .child(one(TeamView::Office, &icons::OFFICE))
            .child(one(TeamView::Monitor, &icons::LANES))
    });
    let first = row().w_full().gap(14.).items_center().child(folds);
    let all = col().w_full().pl(14.).pr(10.).py(7.);
    if wide >= ROOMY {
        return all.child(first.child(told).children(views));
    }
    all.gap(2.).child(first.children(views)).child(told)
}

/// The portrait of a role: the figure of the office, or the face that it has everywhere else.
fn face(s: &Screen, on: &Ground, run: &Run, w: &Worker, size: f32) -> El {
    if s.crew.view == TeamView::Office {
        return office::face(&s.crew, on, run, &w.role, size);
    }
    portrait(&w.role, size)
}

fn portrait(role: &str, size: f32) -> El {
    art::face(
        PEOPLE.iter().position(|(name, _)| *name == role).unwrap_or_default(),
        size,
    )
}

/// So many of the last things a worker did are told, and half of them where there is little room.
const TRAIL: usize = 5;

/// The worker that was chosen: what it is to do, what came of it, and the way to all of it.
fn strip(s: &Screen, on: &Ground, run: &Run, w: &Worker, wide: f32) -> El {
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
            s.studio.dashboard.shows(team, id);
        })
        .build();
    let head = row()
        .w_full()
        .gap(8.)
        .items_center()
        .child(strong(on.lang.text(&w.role).to_owned(), on.ink))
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
        .child(face(s, on, run, w, 36.).mt(3.))
        .child(told)
        .child(more)
}

fn nth(run: &Run, id: u64) -> usize {
    run.workers.iter().position(|w| w.id == id).map_or(0, |at| at + 1)
}

/// So many lanes at most. The others are in the dashboard.
const LANES: usize = 40;

/// One lane for each worker, all on the same scale of time.
fn monitor(s: &Screen, on: &Ground, chat: &Chat, run: &Run, about: Option<&Worker>, wide: f32) -> El {
    const IN: f32 = 14.;
    const GAP: f32 = 16.;
    let (slot, team) = (chat.slot, run.key());
    let now = s.host.as_ref().and_then(|host| host.visible_time());
    let span = run.lasted(now).max(1.);
    let columns = if wide >= ROOMY && run.workers.len() > 4 { 2 } else { 1 };
    let lane = (wide - 2. * IN - GAP * (columns - 1) as f32) / columns as f32;
    let (name, state) = (lane * 0.34, 84.);
    // a whole team is seen at once in a window of the usual size
    let high = if run.workers.len() > 16 { 21. } else { 26. };
    let room = (lane - 12. - 18. - name - state - 3. * 8.).max(24.);
    let lanes = run.workers.iter().take(LANES).map(|w| {
        let id = w.id;
        let from = run.since(w);
        let whole = w.lasted(now);
        let parts_of = w
            .history
            .iter()
            .enumerate()
            .filter(|(_, past)| past.doing.goes_on())
            .map(|(n, past)| {
                let end = w.history.get(n + 1).map_or(whole, |next| next.at);
                let left = ((from + past.at) / span) as f32 * room;
                let long = (((end - past.at).max(0.) / span) as f32 * room).max(1.5);
                let pale = match past.doing {
                    Doing::Prepare | Doing::Think => 0.35,
                    Doing::Tool => 0.7,
                    _ => 1.,
                };
                el().absolute(left.min(room - 1.5), 0.)
                    .size(long.min(room - left).max(1.5), 8.)
                    .fill(accent(on, past.doing.status()).alpha(pale))
            });
        // without times all that is known is how it ended
        let whole = run.untimed.then(|| el().size(room, 8.).fill(accent(on, w.status)));
        let line = el()
            .size(room, 8.)
            .clip_rounded(4.)
            .fill(on.said())
            .a11y_hidden()
            .children(parts_of.filter(|_| !run.untimed))
            .children(whole);
        let chosen = about.is_some_and(|about| about.id == id);
        row()
            .key(format!("lane-{id}"))
            .role("button")
            .label(format!("{} {}", parts::honest(w.duty()), doing(on, w.doing)))
            .description(on.lang.text(&w.role))
            .focusable(true)
            .w(lane)
            .h(high)
            .px(6.)
            .gap(8.)
            .items_center()
            .radius(look::radius::SMALL)
            .fill(if chosen { on.press() } else { Color::TRANSPARENT })
            .hover_fill(on.hover())
            .on_press(move |s: &mut Screen| s.crew.picked = Some((slot, team, id)))
            .child(portrait(&w.role, 18.))
            .child(
                text(parts::honest(w.duty()))
                    .font(look::META)
                    .color(on.ink)
                    .w(name)
                    .truncate(),
            )
            .child(line)
            .child(
                text(doing(on, w.doing))
                    .font(look::medium(look::META))
                    .color(accent(on, w.status))
                    .w(state)
                    .truncate(),
            )
    });
    let lanes = row().w_full().flex_wrap().gap(0.).justify_between().children(lanes);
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
    let facts = row().w_full().flex_wrap().gaps(2., 22.).px(6.).children(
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
        .child(facts)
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
pub(super) fn stands(s: &mut Screen, slot: Slot, view: TeamView) {
    s.crew.view = view;
    ready(s);
    if let Some(chat) = s.shell.chat(slot) {
        for run in chat.teams() {
            s.crew.floors.entry(run.key()).or_default().step(run, 0., true);
        }
    }
}

pub(super) fn wakes(s: &mut Screen, waker: rune::Waker) {
    s.crew.pictures.wakes(waker);
}
