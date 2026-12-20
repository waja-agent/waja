//! What was said and done in a chat, as rows. Only those that are seen are drawn.

use std::borrow::Cow;
use std::ops::Range;
use std::rc::Rc;

use rune::{Color, El, GrowthSpec, LiveRegion, ScrollSpec, SelectionChange, Tx, col, el, memo, row, text};
use rune_kit::{Markdown, MissingImage, ScrollBar};
use waja_protocol::{Allow, StepState};

use super::chat::{self, log};
use super::parts::{self, Kind, icons, lines as many, small, strong};
use super::question;
use super::side_room;
use super::window::Screen;
use crate::card::{self, Again};
use crate::chat::{Chat, Item, Sent, Slot, Trouble};
use crate::link;
use crate::look::{self, Ground, Look};
use crate::nested::shallow;
use crate::shell::Action;
use crate::words;

/// How wide an answer gets.
const ANSWER: f32 = 736.0;
/// How wide a question gets.
pub const QUESTION: f32 = 520.0;
/// How much is shown of what a step ran, and of what it printed.
const LINES: usize = 200;
const CHARACTERS: usize = 10_000;
/// The most lists and quotes in one another. Each costs a step of the layout.
const DEEPEST: usize = 20;
/// The least room for the words of an entry.
const WORDS: f32 = 120.0;

/// A row, by where its item is in the list now.
enum Row {
    User(usize),
    Answer(usize),
    /// Steps that follow one another, with the number of the first. Unfolded, each has a row of its own.
    Steps {
        steps: Range<usize>,
        first: u64,
        open: bool,
    },
    Step(usize),
    /// Whether to use the files of a project.
    Trust,
    /// A question, with its number.
    Question(u64),
    /// Why the last turn did not come to its end.
    End,
}

struct Line {
    /// It stays with what the row shows, wherever other rows come and go.
    key: String,
    row: Row,
}

fn lines(s: &Screen, chat: &Chat) -> Vec<Line> {
    let items = &chat.items;
    let mut lines = vec![];
    let mut add = |key: String, row| lines.push(Line { key, row });
    let mut n = 0;
    while n < items.len() {
        let number = items.number(n);
        match &items[n] {
            Item::User { .. } => add(format!("user-{number}"), Row::User(n)),
            Item::Assistant { .. } => add(format!("answer-{number}"), Row::Answer(n)),
            Item::Step { .. } => {
                let more = items[n..].iter().take_while(|item| matches!(item, Item::Step { .. }));
                let steps = n..n + more.count();
                let open = s.unfolded.contains(&(chat.slot, number));
                n = steps.end;
                let group = Row::Steps {
                    steps: steps.clone(),
                    first: number,
                    open,
                };
                add(format!("steps-{number}"), group);
                for step in steps.filter(|_| open) {
                    add(format!("step-{}", items.number(step)), Row::Step(step));
                }
                continue;
            }
        }
        n += 1;
    }
    if chat::asks_for_trust(chat) {
        add("trust".into(), Row::Trust);
    }
    for ask in &chat.asks {
        add(format!("ask-{}", ask.id), Row::Question(ask.id));
    }
    if chat.trouble != Some(Trouble::OpenElsewhere) && card::failed(chat).is_some() {
        add("end".into(), Row::End);
    }
    lines
}

pub fn talk(s: &Screen, chat: &Chat, on: &Ground, dark: bool, size: (f32, f32)) -> El {
    let slot = chat.slot;
    let wide = size.0;
    let room = side_room(wide).max((wide - ANSWER) / 2.);
    let deepest = deepest((wide - 2.0 * room).min(ANSWER));
    let lines: Rc<[Line]> = lines(s, chat).into();
    let keys = Rc::clone(&lines);
    let rows = col().key("rows").w_full().growth(GrowthSpec::default()).virtual_rows(
        lines.len(),
        72.0,
        move |_: &Screen, n| Cow::Owned(keys[n].key.clone()),
        move |s: &Screen, n| {
            let look = s.look.of(dark);
            let what = s
                .shell
                .chat(slot)
                .and_then(|chat| draw(s, chat, look, &lines[n], deepest));
            // the arrow of a fold stands where the words of an answer begin
            let left = if matches!(lines[n].row, Row::Steps { .. }) {
                room - 8.0
            } else {
                room
            };
            el().w_full().pl(left).pr(room).pb(16.0).children(what)
        },
    );
    let key = log(slot);
    let end = key.clone();
    let scroll = col()
        .key(key)
        .role("log")
        // a screen reader would read each piece that comes; what it is to hear is announced
        .live_region(LiveRegion::Off)
        .label(words::TALK)
        .w_full()
        .h_full()
        .pt(22.0)
        .scroll(ScrollSpec { stick_bottom: true })
        .drawn_rect_into(&s.view)
        .on_at_bottom_if(|s: &mut Screen, at_end| std::mem::replace(&mut s.at_end, at_end) != at_end)
        // what they mark stays under the pointer, whatever comes
        .on_selection_change(move |_: &mut Screen, change: &SelectionChange, tx: &mut Tx| {
            if change.started() {
                tx.release_stick_bottom(end.clone());
            }
            tx.live_only();
        })
        .child(rows);
    let to_end = (!s.at_end).then(|| {
        let button = parts::button(on, Kind::First, words::TO_END)
            .small()
            .icon(&icons::DOWN)
            .on_press(move |_: &mut Screen, tx: &mut Tx| tx.scroll_to_bottom(log(slot)))
            .build();
        row().key("to-end").justify_center().child(button)
    });
    // it lies over what is read, and never over an answer: that would look as if it took a press
    let (below, over): (Vec<El>, Vec<El>) = to_end
        .into_iter()
        .partition(|_| !chat.asks.is_empty() || chat::asks_for_trust(chat));
    let over = over
        .into_iter()
        .map(|way| way.pin(Some(0.0), None, Some(0.0), Some(8.0)));
    let seen = el().w_full().grow(1.0).min_h(0.0);
    col()
        .w_full()
        .h_full()
        .child(seen.child(scroll.scroll_bar_styled(on.bar())).children(over))
        .children(below.into_iter().map(|way| way.w_full().py(8.0)))
}

/// How many lists and quotes may lie in one another, so that there is room for words in the innermost one.
fn deepest(wide: f32) -> usize {
    (((wide - WORDS) / look::ENTRY) as usize).clamp(4, DEEPEST)
}

fn draw(s: &Screen, chat: &Chat, look: &Look, line: &Line, deepest: usize) -> Option<El> {
    let on = &look.window;
    Some(match &line.row {
        Row::User(n) => match chat.items.get(*n)? {
            Item::User { id, text, state } => user(on, chat.slot, *id, text, *state),
            _ => return None,
        },
        Row::Answer(n) => match chat.items.get(*n)? {
            Item::Assistant { text, whole } => answer(on, &line.key, &shallow(text, deepest), !whole && chat.works()),
            _ => return None,
        },
        Row::Steps { steps, first, open } => {
            let steps = chat.items.get(steps.clone())?;
            fold(on, chat, *first, steps, *open)
        }
        Row::Step(n) => step(on, &line.key, chat, chat.items.get(*n)?)?,
        Row::Trust => chat::trust(s, look, chat),
        Row::Question(ask) => asks(s, look, &card::question(chat, *ask, &s.home, false)?),
        Row::End => end(look, chat)?,
    })
}

// ---- what was said ----

fn user(on: &Ground, slot: Slot, id: u64, says: &str, state: Sent) -> El {
    let ink = match state {
        Sent::Queued => on.mute,
        Sent::Read => on.ink,
        Sent::Lost => on.ink,
    };
    let words = text(says)
        .font(look::TEXT)
        .color(ink)
        .wrap()
        .wrap_anywhere()
        .selectable(true)
        .selection_color(if state == Sent::Read {
            look::toward(on.ink, on.paper, 0.35)
        } else {
            on.kit.selection()
        });
    let bubble = col()
        .max_w_full()
        .px(16.0)
        .py(9.0)
        .corners([20.0, 20.0, 4.0, 20.0])
        .child(words);
    let bubble = match state {
        Sent::Queued => bubble.border(1.0, on.mute).border_dash(4.0, 4.0),
        Sent::Read => bubble.fill(on.field),
        Sent::Lost => bubble.border(1.0, on.bad),
    };
    let below = match state {
        Sent::Queued => Some(small(words::QUEUED, on.mute)),
        Sent::Read => None,
        Sent::Lost => {
            let again = parts::button(on, Kind::Plain, words::SEND_AGAIN)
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
                .child(strong(words::LOST, on.bad));
            Some(row().gap(10.0).items_center().child(lost).child(again))
        }
    };
    let said = col().max_w_frac(0.8).gap(4.0).items_end().child(bubble).children(below);
    row().w_full().justify_end().child(said)
}

/// An answer in markdown. A model wrote it, so nothing of it does anything by itself: pictures are
/// words, HTML is text, and a link is opened only by a press, after it was seen where it leads.
fn answer(on: &Ground, key: &str, says: &str, comes: bool) -> El {
    memo(key.to_string(), (says, comes, on.ink, rune::text::font_epoch()), || {
        let says = Markdown::new(says)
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
            .link_help(|url| Some(link::tip(url)))
            .link_help_key(0)
            .link_menu(false)
            .on_link_tx(|s: &mut Screen, url, tx| s.open_link(url, tx))
            .render(&on.markdown);
        col()
            .w_full()
            .max_w(ANSWER - 24.)
            .gap(8.)
            .child(
                row()
                    .items_center()
                    .gap(8.)
                    .child(super::art::bot(21.))
                    .child(strong("Waja", on.ink)),
            )
            .child(says)
    })
}

// ---- what was done ----

fn fold(on: &Ground, chat: &Chat, first: u64, steps: &[Item], open: bool) -> El {
    let group = (chat.slot, first);
    let count = |wanted: StepState| {
        let same = |item: &&Item| matches!(item, Item::Step { state, .. } if *state == wanted);
        steps.iter().filter(same).count()
    };
    let (failed, goes_on) = (count(StepState::Failed), count(StepState::Open));
    let waits = steps.iter().filter(|step| waits(chat, step)).count();
    let more = [
        (waits > 0).then(|| small(words::STEP_WAITS, on.ink)),
        (count(StepState::Running) > waits).then(|| small(words::STEP_RUNS, on.ink)),
        (failed > 0).then(|| small(words::steps_failed(failed), on.bad)),
        (goes_on > 0).then(|| small(words::steps_open(goes_on), on.ink)),
    ];
    let row = row()
        .role("button")
        .expanded(open)
        .min_h(32.0)
        .pl(2.0)
        .pr(10.0)
        .gap(6.0)
        .items_center()
        .radius(look::radius::ROW)
        .fill(on.paper)
        .hover_fill(on.touched(on.paper))
        .press_fill(on.pressed(on.paper))
        .focusable(true)
        .on_press(move |s: &mut Screen| {
            if !s.unfolded.remove(&group) {
                s.unfolded.insert(group);
            }
        })
        .child(parts::icon(if open { &icons::UNFOLDED } else { &icons::FOLD }, on.mute))
        .children(
            (failed == 0 && goes_on == 0 && count(StepState::Running) == 0).then(|| parts::icon(&icons::DONE, on.good)),
        )
        .child(small(words::steps(steps.len()), on.mute))
        .children(more.into_iter().flatten().map(|more| more.ml(4.0)));
    el().w_full().items_start().child(row)
}

/// Whether a step has begun only to ask whether it may run.
fn waits(chat: &Chat, step: &Item) -> bool {
    matches!(step, Item::Step { id, state: StepState::Running, .. } if card::asks_for(chat, *id))
}

fn step(on: &Ground, key: &str, chat: &Chat, item: &Item) -> Option<El> {
    let Item::Step {
        tool,
        text,
        state,
        took,
        output,
        ..
    } = item
    else {
        return None;
    };
    let (text, less_text) = beginning(text);
    let (output, less) = beginning(output);
    let less = less_text.or(less);
    let colours = [on.ink, on.mute, on.field, on.bad, on.good];
    let waits = waits(chat, item);
    let version = (
        text,
        output,
        &less,
        tool,
        (*state as u8, waits),
        took.map(f64::to_bits),
        colours,
    );
    let step = memo(key.to_string(), (version, rune::text::font_epoch()), || {
        let dot = |colour: Color| el().size(8.0, 8.0).radius(4.0).fill(colour);
        let (mark, how) = match state {
            StepState::Ok => (parts::icon(&icons::DONE, on.good), words::STEP_DONE),
            StepState::Failed => (parts::icon(&icons::CLOSE, on.bad), words::STEP_FAILED),
            StepState::Running if waits => (dot(on.wait), words::STEP_WAITS),
            StepState::Running => (dot(on.ink), words::STEP_RUNS),
            StepState::Open => (dot(on.ink), words::STEP_OPEN),
            StepState::Unknown => (dot(on.mute), words::STEP_UNKNOWN),
        };
        let mut says = row()
            .w_full()
            .gap(8.0)
            .items_center()
            .child(el().size(look::ICON, look::ICON).center().child(mark))
            .child(small(how, if *state == StepState::Unknown { on.mute } else { on.ink }));
        if let Some(took) = took {
            says = says.child(small(words::took(*took), on.mute));
        }
        if !tool.is_empty() && tool != "terminal" {
            let tool: String = tool.chars().take(60).collect();
            says = says.child(small(parts::honest(&tool), on.mute).truncate().shrink());
        }
        col()
            .w_full()
            .max_w(ANSWER)
            .gap(6.0)
            .child(says)
            .child(parts::step_text(on, "text", text, output))
            .children(less.as_ref().map(|less| many(less, on.mute)))
    });
    Some(step)
}

/// What is shown of a command or of what it printed, and a word when that is not all.
fn beginning(output: &str) -> (&str, Option<String>) {
    let output = output.trim_end();
    let end = output.char_indices().nth(CHARACTERS).map_or(output.len(), |(at, _)| at);
    let line_end = output
        .match_indices('\n')
        .nth(LINES - 1)
        .map_or(output.len(), |(at, _)| at);
    if end < line_end {
        return (&output[..end], Some(words::ONLY_THE_BEGINNING.into()));
    }
    let less = (line_end < output.len()).then(|| words::first_lines(LINES, output.lines().count()));
    (&output[..line_end], less)
}

// ---- what is to be decided ----

pub fn asks(s: &Screen, look: &Look, question: &card::Question) -> El {
    let on = &look.asking;
    let (slot, ask, open) = (question.slot, question.ask, question.open);
    let button = |what: &str, kind: Kind, name: &str, allow: Allow| {
        let key = format!("{what}-{ask}");
        let own = key.clone();
        let button = parts::button(on, kind, name)
            .off(!open)
            .on_press(move |s: &mut Screen, tx: &mut Tx| {
                if s.is_meant(&own, tx) {
                    s.act(Action::Answer { slot, ask, allow }, tx);
                    s.leaves_button(tx);
                }
            })
            .build();
        s.careful(button, &key, Some(&s.view))
    };
    let turn = question
        .whole_turn
        .then(|| button("whole-turn", Kind::Plain, words::ALLOW_TURN, Allow::Turn));
    let answers = row()
        .w_full()
        .gap(10.0)
        .flex_wrap()
        .child(button("once", Kind::Answer, words::ALLOW_ONCE, Allow::Once))
        .children(turn)
        .child(button("refuse", Kind::Plain, words::REFUSE, Allow::No));
    let says = question.answered.map_or_else(
        || words::NEEDS_YOU.to_string(),
        |allow| {
            words::answered(match allow {
                Allow::Once => words::ALLOW_ONCE,
                Allow::Turn => words::ALLOW_TURN,
                Allow::No => words::REFUSE,
            })
        },
    );
    let who = row()
        .gap(10.0)
        .items_center()
        .child(parts::mark(on, 32.0).a11y_hidden())
        .child(strong(says, on.ink));
    parts::card(on)
        .role("group")
        .label(format!("{}: {}", words::NEEDS_YOU, question::head(question)))
        .w_full()
        .max_w(QUESTION)
        .child(who)
        .child(text(question::head(question)).font(look::HEAD).color(on.ink))
        .child(question::says(on, question))
        .child(answers)
}

fn end(look: &Look, chat: &Chat) -> Option<El> {
    let on = &look.panel;
    let failed = card::failed(chat)?;
    let slot = chat.slot;
    let again = failed.again.map(|(name, again)| {
        parts::button(on, Kind::First, name)
            .small()
            .on_press(move |s: &mut Screen, tx: &mut Tx| {
                let action = match again {
                    Again::GoOn => Action::GoOn { slot },
                    Again::Message(id) => Action::SendAgain { slot, id },
                };
                s.act(action, tx);
                s.back_to_field(tx);
            })
            .build()
    });
    let says = text(&failed.text)
        .font(look::TEXT)
        .color(on.ink)
        .wrap()
        .wrap_anywhere()
        .w_full()
        .selectable(true);
    Some(
        parts::card(on)
            .w_full()
            .max_w(QUESTION)
            .items_start()
            .child(strong(failed.head, on.bad))
            .child(says)
            .children(again),
    )
}
