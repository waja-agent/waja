//! The team of a chat on a page of its own, in the look of its card: the office, the lanes of time, who gave
//! work to whom, or what was said, and beside it all that is known of one worker. The sample is local, explicitly
//! selected, and never participates in chat, permissions or execution.
mod board;
mod detail;
mod graph;
mod monitor;

use super::{
    agents::{self, PEOPLE},
    art,
    crew::{self, Count, GROUPS, Pick, Times, tr},
    parts::{self, Kind, icons, small, strong},
    window::Screen,
};
use crate::{
    chat::{Chat, Slot},
    language::Language,
    look::{self, Ground},
    shell::{Action, Page, Shell},
    swarm::{Run, Status, Worker},
};
use rune::{Color, El, ScrollSpec, Tx, col, el, row, text};
use rune_kit::ScrollBar;

pub(super) static ICON: rune::Icon = rune::Icon {
    name: "waja-swarm",
    view: 24.,
    body: r#"<g stroke="currentColor" fill="none" stroke-width="1.7" stroke-linejoin="round"><rect x="9" y="2" width="6" height="6" rx="1.5"/><path d="M12 8v4M5 16v-4h14v4"/><rect x="2" y="16" width="6" height="6" rx="1.5"/><rect x="16" y="16" width="6" height="6" rx="1.5"/></g>"#,
};

/// How a team is shown here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Stage {
    Office,
    Monitor,
    Workflow,
    Board,
}

#[derive(Default)]
pub(super) struct Options {
    sample: Option<Run>,
    /// The chat that it is about, when that is not the one in the window: one of a room, or a thread.
    chat: Option<Slot>,
    /// The room that the user came from.
    pub(super) room: Option<String>,
    /// The team that was asked for. Else it is the last one.
    team: Option<u64>,
    selected: Option<u64>,
    /// The worker of whom all is told that it did, however much that is.
    whole: Option<u64>,
    /// The one of [`GROUPS`] that is picked out.
    filter: Option<usize>,
    view: graph::View,
}

impl Options {
    /// Tells of this team, or of a worker in it, whatever else goes on.
    pub(super) fn shows(&mut self, chat: Slot, team: u64, id: Option<u64>) {
        (self.chat, self.team, self.selected) = (Some(chat), Some(team), id);
    }

    pub(super) fn select(&mut self, id: u64) {
        (self.selected, self.whole) = (Some(id), None);
    }

    /// Nothing is chosen of the team of this chat. The user came from this room.
    pub(super) fn about(chat: Option<Slot>, room: Option<String>) -> Options {
        Options {
            chat,
            room,
            ..Default::default()
        }
    }

    pub(super) fn preview(&mut self, lang: Language) {
        *self = Self {
            sample: Some(example(lang)),
            selected: Some(5),
            ..Options::about(self.chat, self.room.take())
        };
    }
}

/// How many seconds the sample has worked.
const SAMPLED: f64 = 7.;

fn example(lang: Language) -> Run {
    use waja_protocol::{Agent, Step, StepState};
    let mut run = Run::default();
    let tasks = [
        "วางแผนเปิดตัวหน้ารายงานยอดขาย",
        "ตรวจโครงสร้างข้อมูลรายสาขา",
        "เตรียมตัวกรองเดือนและสาขา",
        "ทดสอบการคำนวณยอดรวม",
        "เทียบยอดสุทธิกับรายการคืนสินค้าของสาขาบางนา",
        "ออกแบบมุมมองรายเดือน",
        "ตรวจการแสดงผลบนจอเล็ก",
        "รวบรวมข้อเสนอแนะจากผู้ใช้",
    ];
    for id in 1..=32u64 {
        let depth = if id > 5 { 1 } else { id };
        let event = Agent {
            id,
            parent: (depth > 1).then_some(id - 1),
            depth,
            limit: 32,
            phase: "start".into(),
            role: Some(
                PEOPLE[if id <= 5 {
                    [1, 4, 3, 2, 0][id as usize - 1]
                } else {
                    id as usize % 6
                }]
                .1
                .into(),
            ),
            agent: None,
            task: Some(lang.text(tasks[(id as usize - 1) % tasks.len()]).into()),
            tool: None,
            worktree: None,
        };
        run.update(event.clone(), 0.);
        let mut phase = |name: &str, tool: Option<&str>, time: f64| {
            run.update(
                Agent {
                    phase: name.into(),
                    tool: tool.map(str::to_string),
                    ..event.clone()
                },
                time,
            )
        };
        phase("model", None, 0.4);
        if id < 5 {
            phase("children", None, 1.2);
        } else if id == 5 {
            phase("tool", Some("terminal"), 1.8);
            phase("model", None, 3.6);
            phase("writing", None, 5.2);
            phase("checking", None, 5.3);
            phase("correcting", None, 6.2);
        } else if id == 7 {
            phase("checking", None, 4.);
        } else if id == 9 {
            phase("approval", Some("terminal"), 2.);
        } else if id % 3 == 0 || id == 11 {
            let failed = id == 11;
            if !failed {
                phase("checking", None, 2.);
                if id == 6 {
                    phase("correcting", None, 2.5);
                    phase("checking", None, 3.);
                }
                phase("verified", None, 4.);
            }
            run.finish(
                &Step {
                    id,
                    state: if failed { StepState::Failed } else { StepState::Ok },
                    tool: None,
                    text: None,
                    took: Some(4.7),
                    parent: None,
                    again: false,
                    diff: None,
                    turn: None,
                    about: None,
                    plan: None,
                    output: Some(
                        lang.text(if failed {
                            "ไม่พบข้อมูลสาขาที่ระบุ"
                        } else {
                            "ตรวจสอบรายการตามขอบเขตที่ได้รับแล้ว"
                        })
                        .into(),
                    ),
                },
                4.7,
            );
        } else if id % 2 == 0 {
            phase("tool", Some("terminal"), 2.5);
        }
    }
    run
}

pub(super) fn accent(on: &Ground, status: Status) -> Color {
    match status {
        Status::Checking => Color::srgb(if on.kit.dark { 0xc6a6ff } else { 0x6931ab }),
        Status::Correcting => Color::srgb(if on.kit.dark { 0xff9c78 } else { 0xa43a14 }),
        Status::Active => {
            if on.kit.dark {
                Color::srgb(0x82c1ff)
            } else {
                Color::srgb(0x185dae)
            }
        }
        Status::Waiting | Status::Approval => {
            if on.kit.dark {
                Color::srgb(0xf3bf6b)
            } else {
                Color::srgb(0x885408)
            }
        }
        Status::Done => on.good,
        Status::Partial => on.partial(),
        Status::Failed => on.bad,
        Status::Stopped => on.mute,
    }
}
/// The chat whose team is told of.
pub(super) fn subject<'a>(opts: &Options, shell: &'a Shell) -> Option<&'a Chat> {
    let own = opts.chat.and_then(|slot| shell.chat(slot));
    own.or_else(|| match &opts.room {
        // that of the chat that was open before has nothing to do with it
        Some(room) => team_of_room(shell, room),
        None => shell.chat(shell.shown()?),
    })
}

fn has_team(chat: &&Chat) -> bool {
    chat.teams().next().is_some()
}

/// Of those with a team in this room, first one that works.
fn team_of_room<'a>(shell: &'a Shell, room: &str) -> Option<&'a Chat> {
    let all = shell.chats().iter().filter(|chat| chat.room.as_deref() == Some(room));
    all.filter(has_team).max_by_key(|chat| chat.works())
}

impl Screen {
    /// The room to go back to from there.
    pub(super) fn room_before(&mut self) -> Option<String> {
        match self.studio.page {
            Some(super::studio::View::Dashboard) if self.shell.page() == Page::Chat => {
                self.studio.dashboard.room.take()
            }
            _ => self.shell.open_room().map(Into::into),
        }
    }

    /// The chat with a team that the user has before them beside the one in the window: a thread, or an agent
    /// of the room that is open, first one that works. It stays the same while its team is told of.
    pub(super) fn other_team(&self) -> Option<Slot> {
        if self.shell.page() == Page::Chat && self.studio.page == Some(super::studio::View::Dashboard) {
            return self.studio.dashboard.chat;
        }
        let of = |slot: Option<Slot>| slot.and_then(|slot| self.shell.chat(slot));
        let shown = of(self.shell.shown()).filter(|_| self.shell.page() == Page::Chat);
        if shown.as_ref().is_some_and(has_team) {
            return None;
        }
        let of_room = self.shell.open_room().and_then(|room| team_of_room(&self.shell, room));
        of(self.thread_here())
            .filter(has_team)
            .or(of_room)
            .map(|chat| chat.slot)
    }
}

/// The team to tell of, and whether it is the sample.
pub(super) fn shown<'a>(opts: &'a Options, chat: Option<&'a Chat>) -> Option<(&'a Run, bool)> {
    let working = chat.is_some_and(|c| c.works());
    let asked = opts.team.and_then(|team| chat?.teams().find(|run| run.key() == team));
    // a turn that goes on may send out another one
    let last = || chat?.teams().next_back().filter(|run| !working || !run.over);
    let sample = || opts.sample.as_ref().filter(|_| !working);
    let live = asked.or_else(last).map(|run| (run, false));
    live.or_else(|| sample().map(|run| (run, true)))
}

/// The team that is told of, with what every part of the page needs of it.
struct Team<'a> {
    s: &'a Screen,
    on: &'a Ground,
    run: &'a Run,
    /// The chat whose team it is. That of the sample is nobody's.
    of: Option<Slot>,
    sample: bool,
    times: Times<'a>,
}

impl Team<'_> {
    fn face(&self, w: &Worker, size: f32) -> El {
        agents::portrait(self.s, w, size)
    }
}

/// What lies at both sides of the lanes and the facts.
const IN: f32 = 14.;
/// The facts in one line.
const FACTS: f32 = 28.;
/// From this width on the head is in one line.
const ROOMY: f32 = 860.;
/// From this width on the details are beside the view and not in place of it.
const SPLIT: f32 = 610.;

pub(super) fn page(s: &Screen, on: &Ground, width: f32, height: f32) -> El {
    const GAP: f32 = 10.;
    const BELOW: f32 = 12.;
    let lang = on.lang;
    let opts = &s.studio.dashboard;
    let chat = subject(opts, &s.shell);
    let found = shown(opts, chat);
    let sample = found.is_some_and(|(_, sample)| sample);
    let pad = if width >= 800. { 24. } else { 12. };
    let room = width - 2. * pad;
    let title_height = if room < 550. { 36. } else { 44. };
    let drag_height = if width >= 600. { 36. } else { 4. };
    let asks = chat.map_or(0, |c| c.asks.iter().filter(|a| a.answered.is_none()).count());
    let header = row()
        .h(title_height)
        .w_full()
        .items_center()
        .gap(8.)
        .child(
            text("Swarm Dashboard")
                .role("heading")
                .font(if room < 550. { look::HEAD } else { look::TITLE })
                .color(on.ink)
                .grow(1.)
                .w(0.)
                .truncate(),
        )
        .children((sample && room >= 560.).then(|| {
            parts::button(on, Kind::Plain, lang.text("ปิดตัวอย่าง"))
                .small()
                .on_press(|s: &mut Screen| {
                    let opts = &mut s.studio.dashboard;
                    *opts = Options::about(opts.chat, opts.room.take());
                })
                .build()
        }))
        .child(match found {
            Some((_, false)) => back(s, on, chat.and_then(|chat| chat.room.as_deref()), asks),
            _ => back(s, on, opts.room.as_deref(), 0),
        });
    let page = col()
        .w_full()
        .h_full()
        .px(pad)
        .pb(BELOW)
        .gap(GAP)
        .child(row().h(drag_height).w_full().window_drag())
        .child(header);
    let Some((run, sample)) = found else {
        return page.child(nobody(on, chat, room));
    };
    let now = if sample {
        Some(SAMPLED)
    } else {
        s.host.as_ref().and_then(|host| host.visible_time())
    };
    let team = Team {
        s,
        on,
        run,
        of: chat.map(|chat| chat.slot).filter(|_| !sample),
        sample,
        times: Times::of(run, now),
    };
    let meant = |w: &Worker| opts.filter.is_none_or(|group| GROUPS[group].0.contains(&w.status));
    // Keep the delegators in a filtered workflow, without counting them as matches.
    let branch = run.branch();
    let mut included = std::collections::BTreeSet::new();
    for &w in branch.iter().filter(|w| meant(w)) {
        let mut next = Some(w);
        while let Some(node) = next {
            if !included.insert(node.id) {
                break;
            }
            next = node.parent.and_then(|id| run.find(id));
        }
    }
    let chosen = opts
        .selected
        .filter(|id| included.contains(id))
        .and_then(|id| run.find(id));
    let frame = || {
        col()
            .key("team")
            .role("group")
            .label(tr(on, "Agent team", "ทีมเอเจนต์"))
            .w_full()
            .grow(1.)
            .min_h(0.)
            .radius(look::radius::FIELD)
            .border(1., on.border())
            .clip_rounded(look::radius::FIELD)
    };
    let stage = s.crew.stage();
    // what was said takes the place of the details
    let split = room >= SPLIT && stage != Stage::Board;
    if !split && let Some(w) = chosen {
        return page
            .child(
                parts::button(on, Kind::Plain, lang.text("กลับไปดูทุกงาน"))
                    .small()
                    .on_press(|s: &mut Screen| s.studio.dashboard.selected = None)
                    .build(),
            )
            .child(frame().child(detail::detail(&team, w, chat).w_full().grow(1.).min_h(0.)));
    }
    let chosen = chosen.or_else(|| crew::matters(run.workers.iter().filter(|w| meant(w))));
    let counts = crew::counts(on, run, opts.filter);
    let inner = room - 2.;
    let (head, head_height) = head(&team, &counts, inner);
    // Reserve what is above and below before the first paint. The buttons of the graph must already be
    // hit-testable on that frame.
    let high = height - drag_height - title_height - 2. * GAP - BELOW - 2. - head_height - 2.;
    let beside = chosen.filter(|_| split);
    let details_width = (inner * 0.2875).round().clamp(268., 340.);
    let wide = beside.map_or(inner, |_| inner - details_width);
    let about = chosen.map(|w| w.id);
    let nothing = || {
        col()
            .w_full()
            .grow(1.)
            .center()
            .child(small(lang.text("ไม่มีงานในสถานะนี้"), on.mute))
    };
    let stage = match stage {
        Stage::Office => office(&team, about, meant, nothing, wide, high),
        Stage::Monitor => {
            let workers: Vec<&Worker> = run.workers.iter().filter(|w| meant(w)).collect();
            let lanes = if workers.is_empty() {
                nothing()
            } else {
                monitor::lanes(&team, &workers, about, wide - 2. * IN)
            };
            col()
                .key("monitor")
                .px(IN)
                .pt(8.)
                .gap(6.)
                .child(crew::facts(on, run))
                .child(lanes)
        }
        Stage::Workflow => {
            let visible: Vec<&Worker> = branch.into_iter().filter(|w| included.contains(&w.id)).collect();
            let above = if wide >= 500. { FACTS } else { 2. * FACTS + 2. };
            let graph = if visible.is_empty() {
                nothing()
            } else {
                graph::surface(&team, &opts.view, &visible, about, [wide, high - above - 8.])
            };
            col()
                .key("workflow")
                .pt(8.)
                .child(crew::facts(on, run).px(IN + 6.).h(above))
                .child(graph)
        }
        Stage::Board => {
            let workers: Vec<&Worker> = run.workers.iter().filter(|w| meant(w)).collect();
            board::surface(&team, chat, &workers, nothing, wide, wide >= SPLIT)
        }
    };
    let details = beside.map(|w| {
        row()
            .w(details_width)
            .h_full()
            .child(el().w(1.).h_full().fill(on.border()))
            .child(detail::detail(&team, w, chat).grow(1.).w(0.).h_full())
    });
    page.child(
        frame().child(head).child(crew::shares(&counts)).child(
            row()
                .w_full()
                .grow(1.)
                .min_h(0.)
                .child(stage.w(wide).h_full())
                .children(details),
        ),
    )
}

/// The way to the chat, and how many requests wait there for the user, or to its room. A thread is still open
/// beside either.
fn back(s: &Screen, on: &Ground, room: Option<&str>, asks: usize) -> El {
    if let Some(room) = room.and_then(|room| s.shell.room(room)) {
        let id = room.item.id.clone();
        let name = on.lang.to_room(&parts::honest(&room.item.name));
        return parts::button(on, Kind::First, name)
            .small()
            .icon(&icons::ROOM)
            .on_press(move |s: &mut Screen, tx: &mut Tx| s.act(Action::OpenRoom { room: id.clone() }, tx))
            .build();
    }
    let (kind, words) = match (asks, on.lang.english()) {
        (0, _) => (Kind::Plain, on.lang.text("กลับแชท").to_owned()),
        (_, true) => (Kind::First, format!("Review {asks} in chat")),
        (_, false) => (Kind::First, format!("ไปตอบในแชท {asks} เรื่อง")),
    };
    parts::button(on, kind, words)
        .small()
        .icon(&icons::CHAT)
        .on_press(|s: &mut Screen| s.studio.page = None)
        .build()
}

/// What is there before a team is.
fn nobody(on: &Ground, chat: Option<&Chat>, room: f32) -> El {
    let lang = on.lang;
    let working = chat.is_some_and(|c| c.works());
    let hint = if chat.is_some_and(|c| !c.asks.is_empty()) {
        lang.text("มีคำขอรออนุมัติในแชท")
    } else if working {
        lang.text("รอหัวหน้าทีมมอบงานให้เอเจนต์")
    } else {
        lang.text("เลือกทีมในแชทแล้วส่งงาน สถานะและสายการมอบงานจะแสดงที่นี่")
    };
    col()
        .grow(1.)
        .w_full()
        .center()
        .gap(14.)
        .child(art::bot(56.))
        .child(text("Dynamic Swarm").font(look::HEAD).color(on.ink))
        .child(small(hint, on.mute).max_w(room - 24.).wrap())
        .children((!working).then(|| {
            parts::button(on, Kind::First, lang.text("ดูตัวอย่าง 32 ตัว"))
                .small()
                .on_press(move |s: &mut Screen| {
                    s.studio.dashboard.preview(lang);
                    if s.crew.stage() == Stage::Board {
                        s.studio.dashboard.selected = None;
                    }
                })
                .build()
        }))
}

/// What the team is, how many are in which state, and the views. Also how high all of that is.
fn head(team: &Team, counts: &[Count], wide: f32) -> (El, f32) {
    const LINE: f32 = 50.;
    const CHIP: f32 = 28.;
    /// Beside the words of a count: the dot, its gap and the ends.
    const DOT: f32 = 29.;
    /// What the views take in the line, with what is free beside them, and what a time may take.
    const VIEWS: f32 = 164.;
    const TIME: f32 = 96.;
    let (s, on, run) = (team.s, team.on, team.run);
    let (title, time) = if team.sample {
        let many = run.workers.len();
        let title = if on.lang.english() {
            format!("Sample team · {many} agents")
        } else {
            format!("ทีมตัวอย่าง {many} ตัว")
        };
        (title, Some(small(tr(on, "No API calls", "ไม่มีการเรียก API"), on.mute)))
    } else {
        (crew::title(on, run), crew::time(on, run, team.times.now))
    };
    let long = rune::text::measure(&title, &[], look::medium(look::SMALL), None).0;
    let time = time.filter(|_| team.sample || long + TIME + VIEWS <= wide);
    let picked = s.studio.dashboard.filter;
    let chip = |count: &Count| {
        let group = count.group;
        let chosen = picked == Some(group);
        row()
            .key(format!("swarm-filter-{group}"))
            .role("button")
            .label(count.says.clone())
            .checked(chosen)
            .focusable(true)
            .h(CHIP)
            .px(8.)
            .gap(6.)
            .items_center()
            .radius(look::radius::CONTROL)
            .fill(if chosen { on.press() } else { Color::TRANSPARENT })
            .hover_fill(on.hover())
            .child(crew::dot(count.ink))
            .child(small(count.says.clone(), on.ink))
            .on_press(move |s: &mut Screen| {
                let dash = &mut s.studio.dashboard;
                dash.filter = (!chosen).then_some(group);
                dash.selected = None;
                dash.view.fit();
            })
    };
    let filters = || {
        row()
            .role("group")
            .label(tr(on, "Filter by state", "กรองตามสถานะ"))
            .gap(2.)
            .items_center()
    };
    let one = |stage: Stage, name: &'static str, icon: &'static rune::Icon| {
        crew::tab(on, name, icon, s.crew.stage() == stage).on_press(move |s: &mut Screen| {
            s.crew.stage = Some(stage);
            if stage == Stage::Board {
                s.studio.dashboard.selected = None; // the details would cover it
            }
        })
    };
    let views = crew::switch(
        on,
        [
            one(Stage::Office, "Agent Office", &icons::OFFICE),
            one(Stage::Monitor, "Agent Monitor", &icons::LANES),
            one(Stage::Workflow, tr(on, "Workflow", "สายงาน"), &ICON),
            one(Stage::Board, tr(on, "Board", "กระดาน"), &icons::CHAT),
        ],
    );
    let first = row()
        .w_full()
        .h(LINE)
        .gap(9.)
        .items_center()
        .child(strong(title, on.ink).truncate().shrink())
        .children(time)
        .child(el().grow(1.));
    let head = col().w_full().pl(14.).pr(10.);
    if wide >= ROOMY {
        let first = first.child(filters().children(counts.iter().map(chip))).child(views);
        return (head.child(first), LINE);
    }
    // as many beside each other as there is room for
    let mut lines: Vec<(f32, Vec<El>)> = vec![];
    for count in counts {
        let long = DOT + rune::text::measure(&count.says, &[], look::SMALL, None).0.ceil();
        match lines.last_mut().filter(|(used, _)| used + 2. + long <= wide - 16.) {
            Some((used, chips)) => {
                *used += 2. + long;
                chips.push(chip(count));
            }
            None => lines.push((long, vec![chip(count)])),
        }
    }
    let high = LINE + lines.len() as f32 * CHIP + 6.;
    let lines = lines.into_iter().map(|(_, chips)| filters().children(chips));
    // the dots stand below the title
    let lines = col().w_full().ml(-8.).children(lines);
    (head.h(high).child(first.child(views)).child(lines), high)
}

/// The office with everyone in it, and below it what they spent their time on.
fn office(
    team: &Team,
    about: Option<u64>,
    meant: impl Fn(&Worker) -> bool,
    nothing: impl Fn() -> El,
    wide: f32,
    high: f32,
) -> El {
    /// So much of the height the office takes at most, and so much the lanes need.
    const MOST: f32 = 0.66;
    const LEAST: f32 = 130.;
    let (on, run) = (team.on, team.run);
    let room = wide.min(crew::office_wide(high * MOST));
    let office_height = crew::office_high(room);
    let workers: Vec<&Worker> = run.workers.iter().filter(|w| meant(w)).collect();
    let lanes = if workers.is_empty() {
        nothing()
    } else {
        crew::lanes(
            team.s,
            on,
            team.times,
            &workers,
            about,
            Pick::Dashboard,
            wide - 2. * IN,
            22.,
        )
    };
    let office = crew::office(team.s, on, (team.of, run), about, meant, Pick::Dashboard, room);
    let office = col().w_full().items_center().child(office.w(room));
    let line = el().w_full().h(1.).fill(on.border());
    let below = col().w_full().px(IN).pt(6.).gap(4.).child(crew::facts(on, run));
    if high - office_height < LEAST {
        // too low for both: they are moved together
        let below = below.pb(8.).child(lanes);
        return col()
            .key("office")
            .scroll(ScrollSpec::default())
            .child(office)
            .child(line)
            .child(below)
            .scroll_bar_styled(on.bar());
    }
    let lanes = col()
        .key("office-lanes")
        .w_full()
        .grow(1.)
        .min_h(0.)
        .pb(8.)
        .scroll(ScrollSpec::default())
        .child(lanes)
        .scroll_bar_styled(on.bar());
    col()
        .key("office")
        .child(office)
        .child(line)
        .child(below.grow(1.).min_h(0.).child(lanes))
}
