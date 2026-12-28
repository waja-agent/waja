//! What was said and done in a chat, as rows. Only those that are seen are drawn.
//!
//! The look of the rows is adapted from the timeline of opencode's desktop app (MIT, Copyright (c) 2026
//! Anomaly).

mod activity;
pub(super) mod changed;
pub(super) mod diff;
mod files;
mod label;
mod media;
mod paths;
mod plan;
mod question;
mod rhythm;
mod script;
mod shimmer;
mod thought;

use std::borrow::Cow;
use std::ops::Range;
use std::rc::Rc;

use rune::{
    El, GrowthSpec, Link, LinkPaint, Live, LiveRegion, ScrollSpec, SelectionChange, Span, Spring, SpringPair,
    Transition, Tx, col, el, memo, row, text,
};
use rune_kit::markdown::{Block, Dialect, parse_cached_with};
use rune_kit::{Markdown, MissingImage, ScrollBar};
use waja_protocol::StepState;

use super::chat::{self, log};
use super::copied::{self, Size};
use super::crew;
use super::parts::{self, Kind, icons, line, lines as many, small, strong};
use super::still::Place;
use super::window::Screen;
use super::{room, side_room};
use crate::card::{self, Again};
use crate::chat::{Chat, From, Item, Items, Sent, Slot, Trouble, Work};
use crate::link;
use crate::look::{self, Ground, Look};
use crate::nested::shallow;
use crate::shell::Action;
use crate::words;
use changed::Changed;

/// How wide the conversation gets. The field below it is as wide.
pub(super) const ANSWER: f32 = 696.0;
/// How much of that a message of the user may take, and the room at both sides of its words.
pub(super) const SAID: f32 = 0.82;
const BESIDE: f32 = 12.0;
/// A message of more lines than this is folded, and so many of them are seen then.
const LONG: usize = 12;
const FOLDED: usize = 8;
/// The last lines of a folded message fade within this.
const FOLD_FADE: f32 = 40.0;
/// How round a bubble is where the next one of the user follows it.
const JOINED: f32 = 4.0;
/// A longer message is never read as Markdown.
const MOST_MARKDOWN: usize = 64 * 1024;
/// How much is shown of what a step ran, and of what it printed.
const LINES: usize = 200;
const CHARACTERS: usize = 10_000;
/// The most lists and quotes in one another. Each costs a step of the layout.
const DEEPEST: usize = 20;
/// In a narrower conversation buttons stand below what is said, and not beside it.
const NARROW: f32 = 480.0;
/// The least room for the words of an entry.
const WORDS: f32 = 120.0;

/// A row, by where its item is in the list now.
enum Row {
    /// Messages of the user that follow each other are a run, which is known by the number of its last
    /// one. `joined` tells that this one belongs to the one above it, and `last` that none follows.
    User {
        n: usize,
        run: u64,
        joined: bool,
        last: bool,
    },
    Answer(usize),
    /// What was said to it in a room, or as the task of a thread.
    Heard(usize),
    /// The card of a thread that began from the item at `n`: the one at this place among those.
    Thread {
        n: usize,
        at: usize,
    },
    Compacted {
        manual: bool,
    },
    /// Steps that follow each other, with the thoughts between them, below one line.
    Steps(Group),
    /// A step in the open group of `first`, or by itself.
    Step {
        n: usize,
        first: Option<u64>,
    },
    /// What some steps that follow each other in the open group of `first` did to files.
    Files {
        steps: Rc<[usize]>,
        first: u64,
    },
    /// What the model thought, in the open group of `first`, or by itself.
    Thought {
        n: usize,
        first: Option<u64>,
    },
    /// The plan of the turn that goes on, by the first and the last call that gave it.
    Plan(Range<usize>),
    /// What a turn did to files, once it has ended.
    Changed(Changed),
    /// The workers of the team with this key, in place of the steps that gave them their work.
    Team(u64),
    /// What goes on now. It stands for the group of the step that runs, where the model said what that is
    /// for.
    Working {
        group: Option<Group>,
    },
    /// Whether to use the files of a project.
    Trust,
    /// Why the last turn did not come to its end.
    End,
}

/// Steps that stand together, with the number of the first one, and whether they are shown.
struct Group {
    steps: Range<usize>,
    /// Those that its head tells of.
    told: Range<usize>,
    first: u64,
    open: bool,
}

struct Line {
    /// It stays with what the row shows, wherever other rows come and go.
    key: String,
    row: Row,
}

/// The rows of an open group.
fn within(items: &Items, group: &Group) -> Vec<Line> {
    let empty = |item: &Item| matches!(item, Item::Thought { text, .. } if text.trim().is_empty());
    let shown = |n: &usize| !script::is_hidden(items, *n) && !empty(&items[*n]);
    let inside: Vec<usize> = group.steps.clone().filter(|n| group.open && shown(n)).collect();
    let runs = inside.chunk_by(|a, b| files::is_change(&items[*a]) && files::is_change(&items[*b]));
    let line = |run: &[usize]| {
        let (n, key) = (run[0], items.number(run[0]));
        let first = Some(group.first);
        let (key, row) = match &items[n] {
            item if files::is_change(item) => {
                let (steps, first) = (run.into(), group.first);
                (format!("files-{key}"), Row::Files { steps, first })
            }
            Item::Thought { .. } => (format!("inner-{key}"), Row::Thought { n, first }),
            _ => (format!("step-{key}"), Row::Step { n, first }),
        };
        Line { key, row }
    };
    runs.map(line).collect()
}

fn lines(s: &Screen, chat: &Chat) -> Vec<Line> {
    let items = &chat.items;
    let mut lines = vec![];
    let mut add = |key: String, row| lines.push(Line { key, row });
    // the plan that is worked on, and the group of what goes on, stand at the end
    let works = chat.works();
    let turn = if works { items.turn() } else { items.len() };
    let plan = plan::open(items, turn);
    let mut changed = changed::turns(items, turn).into_iter().peekable();
    let of_turn = |turn: Changed| Line {
        key: format!("changed-{}", turn.number(items)),
        row: Row::Changed(turn),
    };
    let (now, mut group_now) = (activity::now(chat), None);
    let (thinks, mut thought_now) = (works && only_thinks(chat), None);
    // the workers of a team are together where the first of them was
    let mut cards = crew::Cards::of(s, chat);
    // the threads that began from an item stand below it, or below the group that it is in
    let threads = |from: usize, to: usize| {
        (from..to).flat_map(|n| {
            let own = items.threads(n).iter().enumerate();
            own.map(move |(at, thread)| (format!("began-{}", thread.chat), Row::Thread { n, at }))
        })
    };
    let (mut n, mut told) = (0, 0);
    while n < items.len() {
        threads(told, n).for_each(|(key, row)| add(key, row));
        told = n;
        while let Some(Line { key, row }) = changed.next_if(|turn| turn.end <= n).map(of_turn) {
            add(key, row);
        }
        match cards.tells(n) {
            crew::Told::Not => {}
            told => {
                if let crew::Told::Here(team) = told {
                    add(format!("team-{team}"), Row::Team(team));
                }
                n += 1;
                continue;
            }
        }
        let number = items.number(n);
        if let Some(steps) = activity::group(items, n, chat.works()) {
            let open = s.unfolded.contains(&(chat.slot, number));
            n = steps.end;
            let goes_on = now.is_some_and(|now| steps.contains(&now));
            let first = number;
            let before = if goes_on {
                activity::before(items, &steps)
            } else {
                Some(steps.clone())
            };
            let told = before.clone().unwrap_or_else(|| steps.clone());
            let group = Group {
                steps,
                told,
                first,
                open,
            };
            // The last line tells what goes on. The head of what is done stays where it is meanwhile, or all
            // that is below it would jump with each step that begins and ends.
            if before.is_none() {
                group_now = Some(group);
                continue;
            }
            let inside = within(items, &group);
            add(format!("steps-{number}"), Row::Steps(group));
            inside.into_iter().for_each(|line| add(line.key, line.row));
            continue;
        }
        match &items[n] {
            Item::Compacted | Item::ManualCompacted => add(
                format!("compacted-{number}"),
                Row::Compacted {
                    manual: matches!(items[n], Item::ManualCompacted),
                },
            ),
            Item::User { .. } => {
                let last = (n..items.len()).take_while(|i| *i == n || joins(items, *i)).last();
                let last = last.unwrap_or(n);
                let user = Row::User {
                    n,
                    run: items.number(last),
                    joined: joins(items, n),
                    last: last == n,
                };
                add(format!("user-{number}"), user);
            }
            Item::Heard { .. } => add(format!("heard-{number}"), Row::Heard(n)),
            Item::Assistant { .. } => add(format!("answer-{number}"), Row::Answer(n)),
            Item::Thought { live: true, .. } if thinks => {
                thought_now = Some((format!("thought-{number}"), Row::Thought { n, first: None }));
            }
            Item::Thought { text, live, .. } => {
                if *live || !text.trim().is_empty() {
                    add(format!("thought-{number}"), Row::Thought { n, first: None });
                }
            }
            item if question::is_open(item) || script::is_hidden(items, n) => {}
            Item::Step { .. } => add(format!("step-{number}"), Row::Step { n, first: None }),
        }
        n += 1;
    }
    threads(told, items.len()).for_each(|(key, row)| add(key, row));
    changed.map(of_turn).for_each(|line| add(line.key, line.row));
    if let Some(team) = cards.rest() {
        add(format!("team-{team}"), Row::Team(team));
    }
    if let Some(plan) = plan {
        add(format!("plan-{}", items.number(plan.start)), Row::Plan(plan));
    }
    if let Some((key, row)) = thought_now {
        add(key, row);
    } else if works {
        let inside = group_now.as_ref().map(|group| within(items, group));
        add("working".into(), Row::Working { group: group_now });
        inside.into_iter().flatten().for_each(|line| add(line.key, line.row));
    }
    if chat::asks_for_trust(chat) {
        add("trust".into(), Row::Trust);
    }
    if chat.trouble != Some(Trouble::OpenElsewhere) && card::failed(s.shell.settings().language, chat).is_some() {
        add("end".into(), Row::End);
    }
    lines
}

impl Screen {
    /// Where the conversation of a chat is seen: on the page, or as a thread beside it.
    pub(super) fn view_of(&self, slot: Slot) -> &Live<Place> {
        if self.is_beside(slot) {
            &self.beside.view
        } else {
            &self.view
        }
    }

    /// Whether the end of it is seen, and whether that is far away.
    fn ends(&mut self, slot: Slot) -> (&mut bool, &mut bool) {
        if self.is_beside(slot) {
            (&mut self.beside.at_end, &mut self.beside.far)
        } else {
            (&mut self.at_end, &mut self.far)
        }
    }

    fn is_at_end(&self, slot: Slot) -> bool {
        if self.is_beside(slot) {
            self.beside.at_end
        } else {
            self.at_end
        }
    }

    /// How many seconds its turn has taken.
    fn worked_in(&self, slot: Slot) -> Option<u64> {
        if self.is_beside(slot) {
            self.beside.worked
        } else {
            self.worked
        }
    }
}

pub(super) fn margin(width: f32) -> f32 {
    side_room(width).max((width - ANSWER) / 2.)
}

/// Whether a message of the user belongs to the one right before it. One with files stands by itself.
fn joins(items: &[Item], n: usize) -> bool {
    let before = n.checked_sub(1).and_then(|before| items.get(before));
    match (before, items.get(n)) {
        (Some(Item::User { text: before, .. }), Some(Item::User { text, compose, .. })) => {
            !before.trim().is_empty() && !text.trim().is_empty() && compose.files.is_empty()
        }
        _ => false,
    }
}

/// Whether the turn of an answer ends with it. Then its buttons are below it.
fn closes(chat: &Chat, n: usize) -> bool {
    if chat.items.usage.contains_key(&chat.items.number(n)) {
        return true;
    }
    let whole = matches!(&chat.items[n], Item::Assistant { whole: true, text } if !text.trim().is_empty());
    let later = chat.items[n + 1..].iter().find(|item| {
        let waits = matches!(item, Item::User { state, .. } if *state != Sent::Read);
        !waits && !matches!(item, Item::Thought { .. })
    });
    whole
        && match later {
            None => !chat.works(),
            Some(item) => matches!(item, Item::User { .. } | Item::Heard { .. }),
        }
}

/// Which place a row has in the rhythm of the conversation.
fn kind(chat: &Chat, row: &Row) -> rhythm::Kind {
    use rhythm::Kind;
    match row {
        Row::User { n, joined, last, .. } => Kind::User {
            joined: *joined,
            foot: *last && matches!(chat.items.get(*n), Some(Item::User { state: Sent::Read, .. })),
        },
        Row::Answer(n) => Kind::Words { foot: closes(chat, *n) },
        Row::Steps(_) | Row::Step { first: None, .. } | Row::Thought { first: None, .. } => Kind::Line,
        Row::Step { .. } | Row::Thought { .. } | Row::Files { .. } => Kind::Inside,
        Row::Working { .. } if !chat.compacting => Kind::Line,
        Row::Working { .. } | Row::Compacted { .. } => Kind::Event,
        Row::Plan(_) | Row::Changed(_) | Row::Team(_) | Row::Trust | Row::End => Kind::Card,
        Row::Heard(_) | Row::Thread { .. } => Kind::Card,
    }
}

/// So far the buttons of an answer stand out of its column, for the first picture to be in line with the
/// words.
const HANGS: f32 = 2.0;
/// How what a press opens grows and shuts, however high it is.
const FOLD: Spring = Spring::new(0.2, 0.0);
/// The last words of a conversation fade into the field instead of being cut by it.
const FADE: f32 = 20.0;
/// How far above the end a button leads there, at least. It is never less than the height of the chat.
const FAR: f32 = 400.0;

/// `touch` tells that no pointer can rest on anything, so nothing may wait for one.
pub fn talk(s: &Screen, chat: &Chat, on: &Ground, dark: bool, size: (f32, f32), touch: bool) -> El {
    let lang = on.lang;
    let slot = chat.slot;
    let wide = size.0;
    let room = margin(wide);
    let column = (wide - 2.0 * room).min(ANSWER);
    let lines: Rc<[Line]> = lines(s, chat).into();
    let keys = Rc::clone(&lines);
    let rows = col().key("rows").w_full().growth(GrowthSpec::default()).virtual_rows(
        lines.len(),
        72.0,
        move |_: &Screen, n| Cow::Owned(keys[n].key.clone()),
        move |s: &Screen, n| {
            let look = s.look.of(dark);
            let chat = s.shell.chat(slot);
            let what = chat.and_then(|chat| draw(s, chat, look, &lines[n], column, touch));
            let (gap, end, hangs) = chat.map_or((0., 0., 0.), |chat| {
                let before = n.checked_sub(1).map(|n| &lines[n].row);
                let opened = matches!(
                    before,
                    Some(
                        Row::Steps(Group { open: true, .. })
                            | Row::Working {
                                group: Some(Group { open: true, .. })
                            }
                    )
                );
                let own = kind(chat, &lines[n].row);
                let end = if n + 1 == lines.len() { rhythm::end(own) } else { 0. };
                let hangs = if own == (rhythm::Kind::Words { foot: true }) {
                    HANGS
                } else {
                    0.
                };
                (rhythm::gap(before.map(|row| kind(chat, row)), own, opened), end, hangs)
            });
            let row = el().w_full().px(room - hangs).pt(gap).pb(end).children(what);
            match lines[n].row {
                Row::Steps(_) | Row::Step { .. } | Row::Files { .. } | Row::Thought { .. } => {
                    row.fold_glide(FOLD).fold_feather(0.0)
                }
                _ => row,
            }
        },
    );
    let key = log(slot);
    let end = key.clone();
    let beside = s.is_beside(slot);
    let pane = if beside { room::thread::PANE } else { chat::PANE };
    let far = if beside { s.beside.far } else { s.far };
    let scroll = col()
        .key(key)
        .role("log")
        // a screen reader would read each piece that comes; what it is to hear is announced
        .live_region(LiveRegion::Off)
        .label(lang.text(words::TALK))
        .w_full()
        .h_full()
        .pt(16.0)
        .pb(rhythm::END)
        .scroll(ScrollSpec { stick_bottom: true })
        .drawn_rect_into(s.view_of(slot))
        .on_at_bottom_if(move |s: &mut Screen, at_end| std::mem::replace(s.ends(slot).0, at_end) != at_end)
        .on_far_from_bottom_if(FAR, Some(pane), move |s: &mut Screen, far| {
            std::mem::replace(s.ends(slot).1, far) != far
        })
        // what they mark stays under the pointer, whatever comes
        .on_selection_change(move |_: &mut Screen, change: &SelectionChange, tx: &mut Tx| {
            if change.started() {
                tx.release_stick_bottom(end.clone());
            }
            tx.live_only();
        })
        .child(rows);
    let to_end = far.then(|| {
        let button = el()
            .role("button")
            .label(lang.text(words::TO_END))
            .focusable(true)
            .size(32., 32.)
            .radius(8.)
            .fill(on.sheet())
            .hover(on.hover())
            .press(on.press())
            .center()
            .on_press(move |_: &mut Screen, tx: &mut Tx| tx.scroll_to_bottom(log(slot)))
            .child(rune::icon(&icons::DOWN, 16.).color(on.ink).a11y_hidden());
        let button = on.raised(button);
        row().key("to-end").justify_center().child(button)
    });
    // it lies over what is read, and never over an answer: that would look as if it took a press
    let answers = !chat.asks.is_empty() || chat::asks_for_trust(chat);
    let (below, over): (Vec<El>, Vec<El>) = to_end.into_iter().partition(|_| answers);
    let over = over.into_iter().map(|way| {
        way.pin(Some(0.0), None, Some(0.0), Some(10.0))
            .transition(leads(s.reduced.get()))
    });
    let seen = el().w_full().grow(1.0).min_h(0.0);
    let fade = (!answers).then(|| {
        el().h(FADE)
            .gradient(on.paper.alpha(0.0), on.paper)
            .inert()
            .a11y_hidden()
            .pin(Some(0.0), None, Some(0.0), Some(0.0))
    });
    col()
        .w_full()
        .h_full()
        .child(
            seen.child(scroll.scroll_bar_styled(on.bar()))
                .children(fade)
                .children(over),
        )
        .children(below.into_iter().map(|way| way.w_full().py(8.0)))
}

/// How the button to the end comes, and how it goes.
fn leads(still: bool) -> Transition {
    if still {
        return Transition::none();
    }
    let enter = Transition::offset(0.0, 4.0).combined(Transition::opacity());
    Transition::asymmetric(enter, Transition::opacity())
        .springs(SpringPair::new(Spring::new(0.15, 0.0), Spring::new(0.11, 0.0)))
}

/// How many lists and quotes may lie in one another, so that there is room for words in the innermost one.
fn deepest(wide: f32) -> usize {
    (((wide - WORDS) / look::ENTRY) as usize).clamp(4, DEEPEST)
}

fn draw(s: &Screen, chat: &Chat, look: &Look, line: &Line, wide: f32, touch: bool) -> Option<El> {
    let deepest = deepest(wide);
    let on = &look.window;
    let still = s.reduced.get();
    Some(match &line.row {
        Row::User { n, run, joined, last } => user(s, on, chat, *n, (*run, *joined, *last), wide, touch)?,
        Row::Answer(n) => {
            let Item::Assistant { text, whole } = chat.items.get(*n)? else {
                return None;
            };
            let number = chat.items.number(*n);
            let comes = !whole && chat.works();
            let says = answer(s, chat, number, on, &line.key, &shallow(text, deepest), comes, wide);
            if closes(chat, *n) {
                let later = &chat.items[*n + 1..];
                let last = !later
                    .iter()
                    .any(|item| matches!(item, Item::User { state: Sent::Read, .. }));
                let foot = super::context::footer(s, on, chat, number, text, last, touch);
                let far = if ends_with_code(text) {
                    rhythm::TO_FOOT_OF_CODE
                } else {
                    rhythm::TO_FOOT
                };
                let foot = foot.h(rhythm::FOOT).mt(far);
                let says = el().w_full().px(HANGS).child(says);
                col().w_full().hover_group().child(says).child(foot)
            } else {
                says
            }
        }
        Row::Heard(n) => {
            let Item::Heard { from, text } = chat.items.get(*n)? else {
                return None;
            };
            room::thread::task(s, on, from.as_deref(), text)
        }
        Row::Thread { n, at } => {
            let item = chat.items.threads(*n).get(*at)?;
            room::thread::card(s, on, &s.shell.thread(&item.chat)?)
        }
        Row::Steps(group) => {
            chat.items.get(group.steps.clone())?;
            activity::fold(on, chat, group, touch, wide, still)
        }
        Row::Plan(plan) => {
            chat.items.get(plan.clone())?;
            plan::card(on, &chat.items, plan)
        }
        Row::Team(team) => crew::card(s, on, chat, *team, wide, touch)?,
        Row::Changed(turn) => {
            chat.items.get(..turn.end)?;
            changed::card(s, on, chat, turn, wide)
        }
        Row::Step { n, first } => match question::line(s, on, &line.key, chat, *n, touch) {
            Some(question) => question,
            None => step(s, on, &line.key, chat, *n, *first, touch)?,
        },
        Row::Files { steps, first } => inside(on, *first, files::card(s, on, chat, steps)?),
        Row::Thought { n, first } => {
            let how = thought::How {
                inner: *first,
                wide,
                deep: deepest,
                touch,
                still,
                now: (first.is_none() && only_thinks(chat) && is_live(&chat.items[*n]))
                    .then_some(s.worked_in(chat.slot)),
            };
            thought::thought(s, on, &line.key, chat, *n, how)?
        }
        Row::Compacted { manual } => compaction(on, false, *manual, wide, still),
        Row::Working { .. } if chat.compacting && matches!(chat.work, Work::Busy { waiting: None, .. }) => {
            compaction(on, true, false, wide, still)
        }
        Row::Working { group } => working(s, chat, on, group.as_ref(), (wide, touch, still)),
        Row::Trust => chat::trust(s, look, chat),
        Row::End => end(on, chat)?,
    })
}

/// The name of a group for the pointer: over one of its rows, it is over all of them.
fn thread(group: u64) -> String {
    format!("thread-{group}")
}

/// What belongs to an open group: a thread at its side, which gets clearer under the pointer, and the
/// words a little further in.
fn inside(on: &Ground, group: u64, what: El) -> El {
    let line = el().w(1.).fill(on.border()).group_opacity(0.5, 1.0);
    row()
        .w_full()
        .hover_group_shared(thread(group))
        .pl(2.)
        .gap(11.)
        .child(line)
        .child(el().grow(1.).w(0.).pt(4.).child(what))
}

/// A line across the conversation that tells that its beginning is a summary now.
fn compaction(on: &Ground, running: bool, manual: bool, wide: f32, still: bool) -> El {
    /// How far each half of the line goes until it is whole.
    const RAMP: f32 = 0.7;
    let label = on.lang.text(if running {
        "กำลังย่อบริบท"
    } else if manual {
        "ย่อบริบทแล้ว"
    } else {
        "ย่อบริบทอัตโนมัติแล้ว"
    });
    let half = |angle: f32| {
        let whole = on.firm_border();
        el().grow(1.)
            .h(1.)
            .linear_gradient(angle, [(0.0, whole.alpha(0.0)), (RAMP, whole)])
            .a11y_hidden()
    };
    let words = if running {
        shimmer::words(on, label.into(), look::UI, wide, still)
    } else {
        line(label, on.faint).shrink().truncate_fade()
    };
    row()
        .w_full()
        .items_center()
        .gap(12.)
        .role("status")
        .label(label)
        .live_region(LiveRegion::Polite)
        .child(half(std::f32::consts::FRAC_PI_2))
        .child(words)
        .child(half(-std::f32::consts::FRAC_PI_2))
}

fn is_live(item: &Item) -> bool {
    matches!(item, Item::Thought { live: true, .. })
}

/// Whether all there is to tell of the work is the thought that goes on. Then its line is the last one.
fn only_thinks(chat: &Chat) -> bool {
    let busy = matches!(chat.work, Work::Busy { waiting: None, .. });
    let team = chat.swarm.workers.iter().any(|w| w.active());
    busy && chat.items.thinks() && !chat.compacting && !card::waits(chat) && !team
}

/// What turns before the words about something that goes on.
fn turns(on: &Ground) -> El {
    rune_kit::Spinner::new()
        .size(14.)
        .color(on.mute)
        .build(&on.kit)
        .a11y_hidden()
}

/// How many seconds the turn has taken.
fn worked_for(on: &Ground, seconds: u64) -> El {
    text(on.lang.lasted(seconds))
        .font(look::UI.features("\"tnum\""))
        .color(on.faint)
        .a11y_hidden()
}

/// What it does now and how long the turn has taken, and the way to something else meanwhile. A thought
/// says so itself, in the line above. A press opens the `group` of the step that runs.
fn working(s: &Screen, chat: &Chat, on: &Ground, group: Option<&Group>, (wide, touch, still): (f32, bool, bool)) -> El {
    /// For what turns, the time and the button.
    const BEHIND: f32 = 260.0;
    /// So many seconds something goes on before the button comes, so that it does not for what is short.
    const PATIENCE: f32 = 1.0;
    let lang = on.lang;
    let slot = chat.slot;
    let waits = matches!(&chat.work, Work::Busy { waiting: Some(_), .. });
    let workers = &chat.swarm.workers;
    let running = workers.iter().filter(|w| w.status.running()).count();
    let pending = workers.iter().filter(|w| w.active()).count() - running;
    let busy = matches!(&chat.work, Work::Busy { .. });
    let team = pending + running > 0;
    let asks = card::waits(chat);
    let runs = chat.items.iter().enumerate().rev().find_map(|(n, item)| match item {
        Item::Step {
            state: StepState::Running,
            tool,
            ..
        } => Some((chat.items.number(n), tool.as_str())),
        _ => None,
    });
    let shell = matches!(runs, Some((_, "terminal")));
    let others = matches!(runs, Some((_, "delegate" | "delegate_many")));
    let about = activity::now(chat).and_then(|n| chat.items.purpose(n));
    let quiet = matches!(&chat.work, Work::Busy { now, .. } if now.trim().is_empty());
    let status = if busy && asks {
        let what = if chat.choice.is_some() {
            words::WAITS_ANSWER
        } else {
            words::WAITS_APPROVAL
        };
        lang.text(what).to_string()
    } else if !busy || waits {
        card::doing(lang, chat)
    } else if team {
        if lang.english() {
            format!("{running} active  ·  {pending} waiting")
        } else {
            format!("กำลังทำงาน {running} ตัว  ·  รอ {pending} ตัว")
        }
    } else if let Some(about) = about {
        about.into()
    } else if shell {
        lang.text("กำลังรอเชลล์").into()
    } else if others {
        lang.text("กำลังรอเอเจนต์ย่อย").into()
    } else if runs.is_some() || quiet {
        lang.text(words::WORKS).into()
    } else {
        card::doing(lang, chat)
    };
    let label = if team {
        lang.text("ดู workflow")
    } else {
        lang.text("ย้ายไปที่พื้นหลัง")
    };
    // a thread is something beside the page already
    let action = (busy && !asks && !s.is_beside(slot) && (team || shell || others)).then(|| {
        row()
            .key(format!("behind-{}", runs.map_or(0, |(number, _)| number)))
            .transition(Transition::opacity())
            .enter_delay(PATIENCE)
            .role("button")
            .label(label)
            .focusable(true)
            .tab_always(true)
            .h(24.)
            .hover_group()
            .items_center()
            .radius(look::radius::SMALL)
            .on_press(move |s: &mut Screen, tx: &mut Tx| {
                if s.shell.shown() != Some(slot) {
                    return;
                }
                if team {
                    s.visit(super::studio::View::Dashboard, tx);
                    s.crew.stage = Some(super::dashboard::Stage::Workflow);
                } else {
                    // Only change the foreground chat. The original task and draft stay in their slot.
                    s.act(
                        Action::NewChat {
                            from: From::Window,
                            cwd: None,
                        },
                        tx,
                    );
                    s.back_to_field(tx);
                }
            })
            .child(line(label, on.faint).group_color(on.ink))
    });
    let status = parts::honest(&status.chars().take(400).collect::<String>());
    let says = status.clone();
    let doing = if waits && !asks {
        small(status, on.mute).shrink().max_lines(3)
    } else {
        let behind = if wide < NARROW { BEHIND / 2. } else { BEHIND };
        shimmer::words(on, status, look::UI, wide - behind, still)
    };
    let doing = (waits || asks || team || !chat.items.thinks()).then_some(doing);
    // it stands still while the user is waited for
    let turns = (busy && !asks).then(|| turns(on));
    let time = s
        .worked_in(slot)
        .filter(|_| busy && !asks)
        .map(|worked| worked_for(on, worked));
    let narrow = wide < NARROW;
    let (beside, below) = if narrow { (None, time) } else { (time, None) };
    let head = row()
        .max_w_full()
        .shrink()
        .min_w(0.)
        .min_h(28.)
        .gap(8.)
        .items_center()
        .children(turns)
        .children(doing)
        .children(beside);
    let head = match group {
        None => head,
        Some(Group { steps, first, open, .. }) => {
            let (steps, first, open) = (steps.clone(), *first, *open);
            head.key(format!("tools-{first}"))
                .role("button")
                .label(says)
                .expanded(open)
                .focusable(true)
                .hover_group()
                .radius(look::radius::SMALL)
                .on_press(move |s: &mut Screen| activity::turns(s, slot, first, &steps))
                .child(activity::arrow(on, open, touch).ml(-2.))
        }
    };
    if narrow {
        let rest = (below.is_some() || action.is_some())
            .then(|| row().gap(12.).items_center().children(below).children(action));
        return col().w_full().items_start().child(head).children(rest);
    }
    row().w_full().gap(12.).items_center().child(head).children(action)
}

// ---- what was said ----

/// Whether a message has more than [`LONG`] lines where one is so `wide`. That many fit into the
/// characters that are measured, so a very long one takes no longer than others.
fn is_long(says: &str, wide: f32) -> bool {
    const MEASURED: usize = 4000;
    let end = says.char_indices().nth(MEASURED).map_or(says.len(), |(at, _)| at);
    let most = LONG as f32 * look::BUBBLE.line_px();
    says.lines().nth(LONG).is_some() || rune::text::measure(&says[..end], &[], look::BUBBLE, Some(wide)).1 > most + 1.0
}

/// What the user wrote, with the signs of its sums kept from Markdown: `2*3 and 4*5` has no slanted words.
/// Code, and the words with an address in them, stay as they are.
fn sums(says: &str) -> Cow<'_, str> {
    let (mut out, mut from, mut fence) = (String::new(), 0, None);
    let mut start = 0;
    for line in says.split_inclusive('\n') {
        let (at, words) = (start, line.trim_start());
        start += line.len();
        let mark = ["```", "~~~"].into_iter().find(|mark| words.starts_with(mark));
        if fence.is_some() || mark.is_some() {
            fence = if fence == mark { None } else { fence.or(mark) };
            continue;
        }
        if line.starts_with("    ") || line.starts_with('\t') {
            continue;
        }
        let (bytes, mut n) = (line.as_bytes(), 0);
        while n < bytes.len() {
            if bytes[n] == b'`' {
                // on behind the code, if as many marks end it
                let many = bytes[n..].iter().take_while(|byte| **byte == b'`').count();
                let marks = &line[n..n + many];
                n += many + line[n + many..].find(marks).map_or(0, |end| end + many);
                continue;
            }
            let beside = |byte: Option<&u8>, own: u8| byte.is_some_and(|b| b.is_ascii_alphanumeric() || *b == own);
            if bytes[n] == b'*' && n > 0 && beside(bytes.get(n - 1), b')') && beside(bytes.get(n + 1), b'(') {
                let word = line[..n].rfind(char::is_whitespace).map_or(0, |space| space + 1);
                if !line[word..n].contains("://") {
                    out.push_str(&says[from..at + n]);
                    out.push('\\');
                    from = at + n;
                }
            }
            n += 1;
        }
    }
    if from == 0 {
        return says.into();
    }
    out.push_str(&says[from..]);
    out.into()
}

/// Whether a message is more than plain words. An address alone is not.
fn has_markdown(says: &str) -> bool {
    let plain = Dialect::new().autolink(false).hard_breaks(true).html_as_text(true);
    let more = |block: &Block| match block {
        Block::Para(words) => !words.spans.is_empty() || !words.links.is_empty(),
        _ => true,
    };
    says.len() <= MOST_MARKDOWN && parse_cached_with(says, plain).iter().any(more)
}

/// Whether the last thing in an answer is code.
fn ends_with_code(says: &str) -> bool {
    says.trim_end().ends_with("```")
        && matches!(parse_cached_with(says, Dialect::new()).last(), Some(Block::Code { .. }))
}

/// Whether a message has parts that take the whole width, such as a list or code.
fn has_blocks(says: &str) -> bool {
    let plain = Dialect::new().autolink(false).hard_breaks(true).html_as_text(true);
    let block = |block: &Block| !matches!(block, Block::Para(_));
    parse_cached_with(says, plain).iter().any(block)
}

/// `wide` is how wide the conversation is. The buttons of a run are below its last message, and come up
/// with the pointer over any of them.
/// What the user wrote, and whether something in it needs all the width.
pub(super) fn own_words(on: &Ground, says: &str, ink: rune::Color, native: bool) -> (El, bool) {
    let kept = sums(says);
    if has_markdown(&kept) {
        let words = written(&kept, false, native)
            .hard_breaks(true)
            .render(&on.bubble().text(ink));
        return (words, has_blocks(&kept));
    }
    let words = text(says)
        .font(look::BUBBLE)
        .color(ink)
        .wrap()
        .wrap_anywhere()
        .selectable(true)
        .selection_color(on.kit.selection());
    (words, false)
}

fn user(
    s: &Screen,
    on: &Ground,
    chat: &Chat,
    index: usize,
    (run, joined, last): (u64, bool, bool),
    wide: f32,
    touch: bool,
) -> Option<El> {
    let Item::User {
        id,
        text: says,
        state,
        compose,
    } = chat.items.get(index)?
    else {
        return None;
    };
    let (slot, id, state) = (chat.slot, *id, *state);
    let (says, attachments) = media::attachments(s, on, says, &compose.files);
    let lang = on.lang;
    let queued = state == Sent::Queued;
    let ink = if queued { on.mute } else { on.ink };
    let fill = if queued { on.field } else { on.said() };
    let number = chat.items.number(index);
    let key = (slot, number);
    let long = is_long(says, wide * SAID - 2. * BESIDE);
    let folded = long && !s.open_prompts.contains(&key);
    let (words, blocks) = own_words(on, says, ink, s.studio.embedded);
    let words = if folded {
        let fade = el()
            .h(FOLD_FADE)
            .gradient(fill.alpha(0.0), fill)
            .inert()
            .a11y_hidden()
            .pin(Some(0.0), None, Some(0.0), Some(0.0));
        let most = FOLDED as f32 * look::BUBBLE.line_px();
        col().max_h(most).clip_y().child(words).child(fade)
    } else {
        words
    };
    let more = long.then(|| {
        row()
            .role("button")
            .label(lang.text(if folded { words::READ_MORE } else { words::SHOW_LESS }))
            .expanded(!folded)
            .focusable(true)
            .self_start()
            .mt(2.)
            .h(24.)
            .gap(2.)
            .items_center()
            .radius(look::radius::SMALL)
            .hover_group()
            .on_press(move |s: &mut Screen| {
                if !s.open_prompts.remove(&key) {
                    s.open_prompts.insert(key);
                }
            })
            .child(
                text(lang.text(if folded { words::READ_MORE } else { words::SHOW_LESS }))
                    .font(look::medium(look::UI))
                    .color(on.mute)
                    .group_color(on.ink),
            )
            .child(
                rune::icon(&icons::UNFOLDED, 16.)
                    .color(on.icon_mute())
                    .icon_rotation(if folded { 0.0 } else { std::f32::consts::PI })
                    .a11y_hidden(),
            )
    });
    let group = thread(run);
    let round = look::radius::ROW;
    let bubble = col()
        .px(BESIDE)
        .py(8.0)
        .corners([
            round,
            if joined { JOINED } else { round },
            if last { round } else { JOINED },
            round,
        ])
        .fill(fill)
        .hover_group_shared(group.clone())
        .child(words)
        .children(more);
    let bubble = if state == Sent::Lost {
        bubble.border(1.0, on.bad)
    } else {
        bubble
    };
    let bubble = if blocks {
        row().w_full().justify_end().child(bubble.max_w_frac(1.0).shrink())
    } else {
        bubble.max_w_frac(1.0)
    };
    let below = match state {
        Sent::Queued => last.then(|| {
            row()
                .h(24.0)
                .pt(4.0)
                .child(text(lang.text(words::QUEUED)).font(look::META).color(on.faint))
        }),
        Sent::Read => last.then(|| {
            let own = format!("copy-said-{number}");
            let copy = (!says.is_empty()).then(|| {
                let what = says.to_string();
                let name = lang.text(words::COPY_SAID);
                copied::button(on, &own, name, s.copied.has(&own), Size::Small, move || what.clone())
                    .group_opacity(if touch { 1.0 } else { 0.0 }, 1.0)
            });
            let own = format!("thread-from-said-{number}");
            let quote = chat.items.text(id).unwrap_or_default();
            let start = room::thread::start_in_chat(s, on, slot, own, quote, touch);
            row()
                .h(rhythm::SAID_FOOT)
                .items_center()
                .gap(4.)
                .hover_group_shared(group)
                .children(copy)
                .children(start)
        }),
        Sent::Lost => {
            let again = parts::button(on, Kind::Plain, lang.text(words::SEND_AGAIN))
                .small()
                .icon(&icons::AGAIN)
                .on_press(move |s: &mut Screen, tx: &mut Tx| {
                    s.act(Action::SendAgain { slot, id }, tx);
                    s.back_to_field(tx);
                })
                .build();
            let lost = row()
                .gap(4.0)
                .items_center()
                .child(parts::icon(&icons::CLOSE, on.bad))
                .child(strong(lang.text(words::LOST), on.bad));
            Some(row().mt(4.0).gap(10.0).items_center().child(lost).child(again))
        }
    };
    let bubble = (!says.is_empty()).then_some(bubble);
    let tag = chat.items.is_scheduled(id).then(|| super::schedule::tag(on));
    let said = col()
        .w_frac(SAID)
        .items_end()
        .children(tag)
        .children(attachments.map(|files| if bubble.is_some() { files.mb(4.0) } else { files }))
        .children(bubble)
        .children(below);
    Some(row().w_full().justify_end().child(said))
}

/// What the model wrote, no wider than it can be read.
fn said(says: Markdown, style: &rune_kit::MarkdownStyle) -> El {
    col().w_full().max_w(ANSWER).child(says.render(style))
}

/// Markdown while it `comes` or whole. An app that is `native` shows by itself where a link leads.
pub(super) fn written(says: &str, comes: bool, native: bool) -> Markdown {
    Markdown::new(says)
        .key("said")
        .streaming(comes)
        .streaming_motion(false)
        .windowed(true)
        .selectable(true)
        .wrap_anywhere(true)
        .wrap_code(true)
        .scroll_wide(true)
        .html_as_text(true)
        .missing_image(MissingImage::AltText)
        .tasks_read_only()
        .link_targets(link::opens)
        .link_help(move |url| {
            let own = native && !url.starts_with("mailto:") && link::Inside::of(url).is_none();
            (!own).then(|| link::tip(url))
        })
        .on_link_hover(|s: &mut Screen, url, _, _| {
            if let Some(host) = &mut s.host {
                host.hover_link(
                    url.filter(|u| link::opens(u) && (u.starts_with("https://") || u.starts_with("http://"))),
                );
            }
        })
        .on_link_hover_key(0)
        .link_help_key(0)
        .link_menu(false)
        .on_link_tx(|s: &mut Screen, url, tx| s.open_link(url, tx))
}

/// Resolve project assets locally. Remote images never trigger a background request.
#[allow(clippy::too_many_arguments)]
fn answer(s: &Screen, chat: &Chat, number: u64, on: &Ground, key: &str, says: &str, comes: bool, wide: f32) -> El {
    let assets = media::assets(s, on, &chat.cwd, says);
    let gallery = media::gallery(s, on, chat, number, &assets);
    let native = s.studio.embedded;
    let content = memo(
        key.to_string(),
        (
            says,
            comes,
            native,
            on.ink,
            wide.to_bits(),
            rune::text::font_epoch(),
            &chat.cwd,
            s.names_known,
        ),
        || {
            let mut markdown = written(says, comes, native);
            if !comes {
                markdown = paths::linked(markdown, s, on, &chat.cwd, says);
            }
            // it has to know how wide it is, for a table to break the lines of its cells and fit
            said(markdown, &on.markdown.clone().text_width(wide.min(ANSWER)))
        },
    );
    if assets.pictures.is_empty() && assets.cards.is_empty() {
        return content;
    }
    let single = if let [(path, image)] = assets.pictures.as_slice() {
        Some(media::tile(
            image.clone(),
            path.clone(),
            Some(chat.cwd.clone()),
            std::rc::Rc::from([path.clone()]),
            (288., 162.),
            rune::SurfaceFit::Fit,
        ))
    } else {
        None
    };
    col()
        .w_full()
        .gap(12.)
        .child(content)
        .children(single)
        .children(gallery)
        .children(assets.cards)
}

// ---- what was done ----

/// Whether a step has begun only to ask whether it may run.
fn waits(chat: &Chat, step: &Item) -> bool {
    matches!(step, Item::Step { id, state: StepState::Running, .. } if card::asks_for(chat, *id))
}

/// What a tool is called, if it is one of those that everyone has.
fn known(lang: crate::language::Language, tool: &str) -> Option<&'static str> {
    let (english, thai) = match tool {
        "terminal" => ("Shell", "เชลล์"),
        script::TOOL => ("Script", "สคริปต์"),
        "read" => ("Read", "อ่าน"),
        "edit" => ("Edit", "แก้ไข"),
        "write" => ("Write", "เขียน"),
        "patch" => ("Patch", "แพตช์"),
        "glob" => ("Glob", "Glob"),
        "grep" => ("Grep", "Grep"),
        "fetch" => ("Fetch", "ดึงข้อมูล"),
        "websearch" => ("Search web", "ค้นหาเว็บ"),
        "browser" => ("Browser", "เบราว์เซอร์"),
        "skill" => ("Skill", "ทักษะ"),
        script::SEARCH => ("Searched tools", "ค้นหาเครื่องมือแล้ว"),
        script::LOAD => ("Loaded", "โหลดเครื่องมือ"),
        "delegate" | "delegate_many" => ("Agent", "เอเจนต์"),
        "land" => ("Land", "นำเข้า"),
        "ask_user" => ("Questions", words::QUESTIONS),
        "" => ("Tool", "เครื่องมือ"),
        _ => return None,
    };
    Some(if lang.english() { english } else { thai })
}

fn tool_name(lang: crate::language::Language, tool: &str) -> String {
    let own = || parts::honest(&tool.chars().take(60).collect::<String>());
    known(lang, tool).map_or_else(own, str::to_string)
}

/// How often a call was made, on a tag. Its ink stands in the middle, not its line.
fn times(on: &Ground, says: &str) -> El {
    let (wide, high) = rune::text::measure(says, &[], look::TIMES, None);
    let centre = rune::text::ink(says, look::TIMES).map(|ink| ink.centre());
    let half = |shift: f32| (shift * 2.0).round() / 2.0;
    let [right, down] = centre.map_or([0.0; 2], |[x, y]| [half(wide / 2.0 - x), half(high / 2.0 - y)]);
    row()
        .h(20.)
        .px(5.)
        .center()
        .radius(look::radius::SMALL)
        .fill(on.tag(false))
        .role("status")
        .label(says.to_string())
        .child(
            text(says.to_string())
                .font(look::TIMES)
                .color(on.mute)
                .offset(right, down)
                .a11y_hidden(),
        )
}

/// What a tool does, as its row tells it. In a terminal the name of the tool stands in front of that, and
/// a row has it already. A command of the shell is left as it is.
fn without_name<'a>(tool: &str, text: &'a str) -> &'a str {
    match text.strip_prefix(tool) {
        Some(rest) if tool != "terminal" && !tool.is_empty() && (rest.is_empty() || rest.starts_with(' ')) => {
            rest.trim_start()
        }
        _ => text,
    }
}

/// `group` is the open group that the step stands in, if it is in one.
fn step(s: &Screen, on: &Ground, key: &str, chat: &Chat, index: usize, group: Option<u64>, touch: bool) -> Option<El> {
    const NAME: f32 = 200.0;
    let lang = on.lang;
    let still = s.reduced.get();
    let item = chat.items.get(index)?;
    let number = chat.items.number(index);
    let id = (chat.slot, number);
    let open = s.open_steps.contains(&id);
    let (count, state, last) = script::joined(&chat.items, index);
    let (
        Item::Step {
            tool,
            text,
            about: purpose,
            ..
        },
        Item::Step { took, output, .. },
    ) = (item, last)
    else {
        return None;
    };
    let (text, less_text) = beginning(on.lang, text);
    let (output, less) = beginning(on.lang, output);
    let less = less_text.or(less);
    let colours = [on.ink, on.mute, on.field, on.bad];
    let waits = std::iter::once(item)
        .chain(chat.items.repeats(index))
        .any(|item| waits(chat, item));
    let repeated = (count > 1).then(|| format!("×{count}"));
    let counts = script::counts(lang, &chat.items, index);
    let copies = ["ran", "printed"].map(|part| format!("copy-{part}-{number}"));
    let copied = [&copies[0], &copies[1]].map(|key| s.copied.has(key));
    let version = (
        (text, &counts, count),
        output,
        &less,
        tool,
        (state as u8, waits, id, open, touch, still, group, copied, purpose),
        took.map(f64::to_bits),
        colours,
    );
    let step = memo(key.to_string(), (version, lang, rune::text::font_epoch()), || {
        let shell = tool == "terminal";
        let how = match state {
            StepState::Ok => lang.text(words::STEP_DONE),
            StepState::Partial => lang.text(words::STEP_PARTIAL),
            StepState::Skipped => lang.text(words::STEP_SKIPPED),
            StepState::Blocked => lang.text(words::STEP_BLOCKED),
            StepState::Stopped => lang.text(words::STEP_STOPPED),
            StepState::Failed => lang.text(words::STEP_FAILED),
            StepState::Running if waits => lang.text(words::STEP_WAITS),
            StepState::Running => lang.text(words::STEP_RUNS),
            StepState::Open if shell && activity::foreground(output) => lang.text("กำลังรอเชลล์"),
            StepState::Open => lang.text(words::STEP_OPEN),
            StepState::Unknown => lang.text(words::STEP_UNKNOWN),
        };
        let code = exit_code(output).filter(|_| shell && state == StepState::Failed);
        let exited = code.map(|code| lang.exited(code));
        let how = exited.as_deref().unwrap_or(how);
        // What went well or goes on says nothing of itself, also while it waits for the user: the last line
        // of the conversation tells that. The rest is seen at once.
        let quiet = matches!(state, StepState::Ok | StepState::Running);
        let tag = (!quiet).then(|| {
            let bad = state == StepState::Failed;
            row()
                .h(20.)
                .px(5.)
                .items_center()
                .radius(look::radius::SMALL)
                .fill(on.tag(bad))
                .child(
                    rune::text(how.to_string())
                        .font(look::TAG)
                        .color(if bad { on.bad } else { on.mute }),
                )
        });
        let took = took
            .filter(|_| open && !matches!(state, StepState::Blocked | StepState::Skipped))
            .map(|took| lang.took(took));
        let own = tool_name(lang, tool);
        let name = match known(lang, tool) {
            Some(_) => own,
            None if lang.english() => format!("Called `{own}`"),
            None => format!("เรียกใช้ `{own}`"),
        };
        let first = without_name(tool, text.lines().next().unwrap_or_default());
        let first = match (&counts, purpose) {
            (_, Some(purpose)) => parts::honest(purpose),
            (Some(counts), None) => counts.clone(),
            (None, None) => parts::honest(&first.chars().take(120).collect::<String>()),
        };
        let file = matches!(tool.as_str(), "read" | "edit" | "write" | "patch");
        let about = if file { label::file_name(&first) } else { &first };
        // the tools of a server are taken in, so its name stands among the words for that
        let load = tool == script::LOAD;
        let behind = load.then(|| if lang.english() { "tools" } else { "แล้ว" });
        let told = [
            Some(name.as_str()),
            Some(&first),
            behind,
            Some(how),
            took.as_deref(),
            repeated.as_deref(),
        ];
        let told: Vec<&str> = told.into_iter().flatten().filter(|part| !part.is_empty()).collect();
        // an open one has its command below
        let runs = state == StepState::Running;
        let subtitle = (!about.is_empty() && !(open && shell)).then(|| {
            if load && runs {
                return shimmer::words(on, about.to_string(), look::UI, NAME, still);
            }
            let font = if shell && purpose.is_none() {
                look::TOOL
            } else {
                look::UI
            };
            let quiet = matches!(tool.as_str(), "glob" | "grep");
            rune::text(about)
                .font(font)
                .color(if quiet { on.mute } else { on.ink })
                .shrink()
                .min_w(0.0)
                .truncate_fade()
        });
        // how commands ended stands below each other, at the end of the line
        let subtitle = match shell {
            true => Some(row().w(0.0).grow(1.0).items_center().children(subtitle)),
            false => subtitle,
        };
        let head = if shell { row().w_full() } else { row().max_w_full() };
        let head = head
            .h(28.)
            .role("button")
            .label(told.join(" "))
            .expanded(open)
            .focusable(true)
            .hover_group()
            .radius(look::radius::SMALL)
            .gap(if shell || load || tool == script::SEARCH {
                6.
            } else {
                8.
            })
            .items_center()
            .on_press(move |s: &mut Screen| {
                if !s.open_steps.remove(&id) {
                    s.open_steps.insert(id);
                }
            })
            .child({
                // a long command is cut, not the name before it
                let wide = rune::text::measure(&name, &[], look::UI, None).0.ceil().min(NAME);
                let name = if runs && !load {
                    shimmer::words(on, name, look::UI, NAME, still)
                } else {
                    line(name, on.mute).truncate()
                };
                name.min_w(wide).max_w(NAME)
            })
            .children(subtitle)
            .children(behind.map(|behind| line(behind, on.mute).ml(-2.)))
            .children(tag)
            .children(repeated.as_deref().map(|says| times(on, says)))
            .child(activity::arrow(on, open, touch));
        let mut body = col().w_full().items_start().child(head);
        if open {
            let [ran, printed] = [text, output].map(str::to_string);
            let [ran_key, printed_key] = &copies;
            let copy = [
                copied::button(on, ran_key, lang.text(words::COPY), copied[0], Size::Large, move || {
                    ran.clone()
                }),
                copied::button(
                    on,
                    printed_key,
                    lang.text(words::COPY_OUTPUT),
                    copied[1],
                    Size::Large,
                    move || printed.clone(),
                ),
            ];
            let less = less.as_ref().map(|less| many(less, on.mute).pt(4.));
            body = body
                .pb(6.)
                .child(parts::step_text(on, "text", shell, text, output, copy).mt(10.))
                .children(less);
        }
        match group {
            Some(group) => inside(on, group, body),
            None => body,
        }
    });
    Some(step)
}

/// The code that a command ended with. It is told in the last line of what the command printed.
fn exit_code(output: &str) -> Option<u32> {
    let last = output.trim_end().lines().last()?;
    last.strip_prefix("[exit code ")?.strip_suffix(']')?.parse().ok()
}

/// What is shown of a command or of what it printed, and a word when that is not all.
fn beginning(lang: crate::language::Language, output: &str) -> (&str, Option<String>) {
    let output = output.trim_end();
    let end = output.char_indices().nth(CHARACTERS).map_or(output.len(), |(at, _)| at);
    let line_end = output
        .match_indices('\n')
        .nth(LINES - 1)
        .map_or(output.len(), |(at, _)| at);
    if end < line_end {
        return (&output[..end], Some(lang.text(words::ONLY_THE_BEGINNING).into()));
    }
    let less = (line_end < output.len()).then(|| lang.first_lines(LINES, output.lines().count()));
    (&output[..line_end], less)
}

// ---- how a turn ends ----

/// Why the turn did not go on, and the way on at the end of the same line.
fn end(on: &Ground, chat: &Chat) -> Option<El> {
    let failed = card::failed(on.lang, chat)?;
    let slot = chat.slot;
    // that somebody stopped it is no failure
    let stopped = chat.trouble.is_none();
    let (mut says, strong) = if stopped {
        (failed.text.clone(), 0)
    } else {
        (format!("{}: {}", failed.head, failed.text), failed.head.len() + 1)
    };
    let mut spans = vec![Span::new(0, strong).weight(530.0)];
    let link = failed.again.map(|(name, again)| {
        says.push_str(" · ");
        let at = says.len();
        says.push_str(name);
        spans.push(Span::new(at, says.len()).weight(530.0).color(on.ink));
        let link = Link::new(at..says.len(), "again").role("button").label(name);
        (link.hover(LinkPaint::new().underline(on.ink)), again)
    });
    let line = rune::rich(says, spans)
        .font(look::UI)
        .color(if stopped { on.mute } else { on.ink })
        .wrap_anywhere()
        .selectable(true)
        .w(0.)
        .grow(1.);
    let line = match link {
        None => line,
        Some((link, again)) => line.link(link).on_link(move |s: &mut Screen, _, tx: &mut Tx| {
            let action = match again {
                Again::GoOn => Action::GoOn { slot },
                Again::Message(id) => Action::SendAgain { slot, id },
            };
            s.act(action, tx);
            s.back_to_field(tx);
        }),
    };
    let what = row().key("error").w_full().gap(8.);
    if stopped {
        return Some(what.child(line));
    }
    let mark = rune::icon(&icons::FAILED, 16.).color(on.bad).a11y_hidden();
    Some(what.role("alert").label(failed.text).child(mark).child(line))
}
