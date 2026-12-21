//! What was said and done in a chat, as rows. Only those that are seen are drawn.

mod activity;
mod media;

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
use crate::chat::{Chat, From, Item, Sent, Slot, Trouble, Work};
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
    Compacted {
        manual: bool,
    },
    Activity {
        first: u64,
        range: Range<usize>,
        seconds: Option<f64>,
        open: bool,
    },
    /// Related commands and their intervening updates. Each retains its own key.
    Steps {
        steps: Range<usize>,
        first: u64,
        open: bool,
    },
    Note(usize),
    Step(usize),
    Working,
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
    let mut activity_end = 0;
    while n < items.len() {
        let number = items.number(n);
        if let Some((length, seconds)) = items.activity(number) {
            let open = s.open_activity.contains(&(chat.slot, number));
            let range = n..n + length;
            add(
                format!("activity-{number}"),
                Row::Activity {
                    first: number,
                    range,
                    seconds,
                    open,
                },
            );
            if !open {
                n += length; // Keep the final answer as an independent, stable row.
                continue;
            }
            activity_end = n + length;
        }
        match &items[n] {
            Item::Compacted | Item::ManualCompacted => add(
                format!("compacted-{number}"),
                Row::Compacted {
                    manual: matches!(items[n], Item::ManualCompacted),
                },
            ),
            Item::User { .. } => add(format!("user-{number}"), Row::User(n)),
            Item::Assistant { .. } => add(format!("answer-{number}"), Row::Answer(n)),
            Item::Step { .. } => {
                let limit = if n < activity_end { activity_end } else { items.len() };
                let steps = n..activity::group_end(items, n, limit);
                let open = s.unfolded.contains(&(chat.slot, number));
                n = steps.end;
                let group = Row::Steps {
                    steps: steps.clone(),
                    first: number,
                    open,
                };
                add(format!("steps-{number}"), group);
                if open {
                    for i in steps {
                        let number = items.number(i);
                        if matches!(&items[i], Item::Step { .. }) {
                            add(format!("step-{number}"), Row::Step(i));
                        } else {
                            add(format!("note-{number}"), Row::Note(i));
                        }
                    }
                }
                continue;
            }
        }
        n += 1;
    }
    if chat.works() && chat.choice.is_none() {
        add("working".into(), Row::Working);
    }
    if chat::asks_for_trust(chat) {
        add("trust".into(), Row::Trust);
    }
    for ask in &chat.asks {
        add(format!("ask-{}", ask.id), Row::Question(ask.id));
    }
    if chat.trouble != Some(Trouble::OpenElsewhere) && card::failed(s.shell.settings().language, chat).is_some() {
        add("end".into(), Row::End);
    }
    lines
}

pub(super) fn margin(width: f32) -> f32 {
    side_room(width).max((width - ANSWER) / 2.)
}

pub fn talk(s: &Screen, chat: &Chat, on: &Ground, dark: bool, size: (f32, f32)) -> El {
    let lang = on.lang;
    let slot = chat.slot;
    let wide = size.0;
    let room = margin(wide);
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
            let gap = match lines[n].row {
                Row::Step(_) | Row::Note(_) | Row::Steps { open: true, .. } => 0.,
                Row::Steps { open: false, .. }
                    if matches!(lines.get(n + 1).map(|line| &line.row), Some(Row::Steps { .. })) =>
                {
                    5.
                }
                Row::User(_) => 24.,
                Row::Activity { .. } | Row::Steps { .. } => 10.,
                _ => 15.,
            };
            el().w_full().px(room).pb(gap).children(what)
        },
    );
    let key = log(slot);
    let end = key.clone();
    let scroll = col()
        .key(key)
        .role("log")
        // a screen reader would read each piece that comes; what it is to hear is announced
        .live_region(LiveRegion::Off)
        .label(lang.text(words::TALK))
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
        let button = el()
            .role("button")
            .label(lang.text(words::TO_END))
            .focusable(true)
            .size(34., 34.)
            .radius(17.)
            .border(1., on.line)
            .fill(on.paper)
            .hover_fill(on.touched(on.paper))
            .center()
            .on_press(move |_: &mut Screen, tx: &mut Tx| tx.scroll_to_bottom(log(slot)))
            .child(parts::icon(&icons::DOWN, on.ink));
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
            Item::User {
                id,
                text,
                state,
                compose,
            } => user(s, on, chat.slot, *id, text, *state, &compose.files),
            _ => return None,
        },
        Row::Answer(n) => match chat.items.get(*n)? {
            Item::Assistant { text, whole } => {
                let answer = answer(
                    s,
                    chat,
                    chat.items.number(*n),
                    on,
                    &line.key,
                    &shallow(text, deepest),
                    !whole && chat.works(),
                );
                let number = chat.items.number(*n);
                if let Some(stats) = chat.items.usage.get(&number) {
                    col()
                        .w_full()
                        .gap(6.)
                        .child(answer)
                        .child(super::context::footer(on, chat.slot, number, text, stats))
                } else {
                    answer
                }
            }
            _ => return None,
        },
        Row::Activity {
            first,
            range,
            seconds,
            open,
        } => activity::summary(on, (chat.slot, *first), chat.items.get(range.clone())?, *seconds, *open),
        Row::Steps { steps, first, open } => {
            let steps = chat.items.get(steps.clone())?;
            activity::fold(on, chat, *first, steps, *open)
        }
        Row::Step(n) => step(s, on, &line.key, chat, *n)?,
        Row::Note(n) => {
            let Item::Assistant { text, .. } = chat.items.get(*n)? else {
                return None;
            };
            row()
                .w_full()
                .pl(3.)
                .gap(11.)
                .child(el().w(1.).fill(on.line))
                .child(el().grow(1.).w(0.).py(5.).child(answer(
                    s,
                    chat,
                    chat.items.number(*n),
                    on,
                    &line.key,
                    &shallow(text, deepest),
                    false,
                )))
        }
        Row::Compacted { manual } => compaction(on, false, *manual),
        Row::Working if chat.compacting && matches!(chat.work, Work::Busy { waiting: None, .. }) => {
            compaction(on, true, false)
        }
        Row::Working => working(chat, on, s.elapsed),
        Row::Trust => chat::trust(s, look, chat),
        Row::Question(ask) => asks(
            s,
            look,
            &card::question(s.shell.settings().language, chat, *ask, &s.home, false)?,
        ),
        Row::End => end(look, chat)?,
    })
}

fn compaction(on: &Ground, running: bool, manual: bool) -> El {
    let mut label = on
        .lang
        .text(if running {
            "กำลังย่อบริบท"
        } else if manual {
            "ย่อบริบทแล้ว"
        } else {
            "ย่อบริบทอัตโนมัติแล้ว"
        })
        .to_string();
    let mut spans = vec![];
    if running {
        label.push_str(" · ");
        let start = label.len();
        label.push_str(on.lang.text("อาจใช้เวลาสักครู่"));
        spans.push(rune::Span::new(start, label.len()).color(look::toward(on.mute, on.ink, 0.55)));
    }
    row()
        .w_full()
        .min_h(26.)
        .items_center()
        .gap(8.)
        .role("status")
        .label(label.clone())
        .live_region(LiveRegion::Polite)
        .child(rune::icon(&icons::COMPACT, 16.).color(on.mute))
        .child(
            rune::rich(label, spans)
                .font(look::TEXT)
                .color(on.mute)
                .wrap()
                .wrap_anywhere()
                .shrink(),
        )
}

fn working(chat: &Chat, on: &Ground, elapsed: Option<u64>) -> El {
    let lang = on.lang;
    let slot = chat.slot;
    let waits = matches!(&chat.work, Work::Busy { waiting: Some(_), .. });
    let workers = &chat.swarm.workers;
    let running = workers.iter().filter(|w| w.status.running()).count();
    let pending = workers.iter().filter(|w| w.active()).count() - running;
    let busy = matches!(&chat.work, Work::Busy { .. });
    let team = pending + running > 0;
    let status = if !busy || waits || card::waits(chat) {
        card::doing(lang, chat)
    } else if team {
        if lang.english() {
            format!("{running} active  ·  {pending} waiting")
        } else {
            format!("กำลังทำงาน {running} ตัว  ·  รอ {pending} ตัว")
        }
    } else {
        chat.items
            .iter()
            .rev()
            .find_map(|item| match item {
                Item::Step {
                    state: StepState::Running,
                    tool,
                    ..
                } => Some(
                    match tool.as_str() {
                        "terminal" => lang.text("รอผลจาก Shell"),
                        "delegate" | "delegate_many" => lang.text("กำลังมอบงานให้ทีม"),
                        _ => lang.text("กำลังใช้เครื่องมือ"),
                    }
                    .to_string(),
                ),
                _ => None,
            })
            .unwrap_or_else(|| card::doing(lang, chat))
    };
    let label = if team {
        lang.text("ดู workflow")
    } else {
        lang.text("ทำงานเบื้องหลัง")
    };
    let action = busy.then(|| {
        row()
            .role("button")
            .label(label)
            .focusable(true)
            .tab_always(true)
            .h(32.)
            .px(8.)
            .gap(6.)
            .items_center()
            .radius(6.)
            .hover_fill(on.touched(on.paper))
            .on_press(move |s: &mut Screen, tx: &mut Tx| {
                if s.shell.shown() != Some(slot) {
                    return;
                }
                if team {
                    s.visit(super::studio::View::Dashboard, tx);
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
            .child(small(label, on.mute))
            .child(rune::icon(if team { &super::dashboard::ICON } else { &icons::GROW }, 14.).color(on.mute))
    });
    let doing = text(parts::honest(&status.chars().take(400).collect::<String>()))
        .font(look::TEXT)
        .color(on.mute)
        .shrink();
    let duration = elapsed
        .filter(|secs| *secs >= 1 && !waits && !card::waits(chat))
        .map(|secs| small(format!("{}:{:02}", secs / 60, secs % 60), on.mute));
    row()
        .w_full()
        .gap(10.)
        .items_center()
        .min_h(36.)
        .child(parts::icon(&icons::RUNNING, on.mute))
        .child(if waits { doing.max_lines(3) } else { doing.truncate() })
        .children(duration)
        .children(action)
}

// ---- what was said ----

fn user(s: &Screen, on: &Ground, slot: Slot, id: u64, says: &str, state: Sent, files: &[String]) -> El {
    let (says, attachments) = media::attachments(s, on, says, files);
    let lang = on.lang;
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
    let bubble = col().max_w_full().px(16.0).py(9.0).radius(20.0).child(words);
    let bubble = match state {
        Sent::Queued => bubble.border(1.0, on.mute).border_dash(4.0, 4.0),
        Sent::Read => bubble.fill(look::toward(on.paper, on.ink, 0.16)),
        Sent::Lost => bubble.border(1.0, on.bad),
    };
    let below = match state {
        Sent::Queued => Some(small(lang.text(words::QUEUED), on.mute)),
        Sent::Read => None,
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
            Some(row().gap(10.0).items_center().child(lost).child(again))
        }
    };
    let said = col()
        .max_w_frac(0.72)
        .gap(4.0)
        .items_end()
        .children(attachments)
        .children((!says.is_empty()).then_some(bubble))
        .children(below);
    row().w_full().justify_end().child(said)
}

/// Resolve project assets locally. Remote images never trigger a background request.
fn answer(s: &Screen, chat: &Chat, number: u64, on: &Ground, key: &str, says: &str, comes: bool) -> El {
    let assets = media::assets(s, on, &chat.cwd, says);
    let gallery = media::gallery(s, on, chat, number, &assets);
    let native = s.studio.embedded;
    let render = || {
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
            .link_help(move |url| (!native || url.starts_with("mailto:")).then(|| link::tip(url)))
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
            .render(&on.markdown);
        col().w_full().max_w(ANSWER - 24.).child(says)
    };
    let content = memo(
        key.to_string(),
        (says, comes, native, on.ink, rune::text::font_epoch()),
        render,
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

fn step(s: &Screen, on: &Ground, key: &str, chat: &Chat, index: usize) -> Option<El> {
    let lang = on.lang;
    let item = chat.items.get(index)?;
    let id = (chat.slot, chat.items.number(index));
    let open = s.open_steps.contains(&id);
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
    let (text, less_text) = beginning(on.lang, text);
    let (output, less) = beginning(on.lang, output);
    let less = less_text.or(less);
    let colours = [on.ink, on.mute, on.field, on.bad, on.good, on.partial(), on.blocked()];
    let waits = waits(chat, item);
    let version = (
        text,
        output,
        &less,
        tool,
        (*state as u8, waits, id, open),
        took.map(f64::to_bits),
        colours,
    );
    let step = memo(key.to_string(), (version, lang, rune::text::font_epoch()), || {
        let dot = |colour: Color| el().size(8.0, 8.0).radius(4.0).fill(colour);
        let (mark, how) = match state {
            StepState::Ok => (parts::icon(&icons::DONE, on.good), lang.text(words::STEP_DONE)),
            StepState::Partial => (
                parts::icon(&icons::PARTIAL, on.partial()),
                lang.text(words::STEP_PARTIAL),
            ),
            StepState::Skipped => (parts::icon(&icons::SKIPPED, on.mute), lang.text(words::STEP_SKIPPED)),
            StepState::Blocked => (
                parts::icon(&icons::BLOCKED, on.blocked()),
                lang.text(words::STEP_BLOCKED),
            ),
            StepState::Stopped => (parts::icon(&icons::STOP, on.mute), lang.text(words::STEP_STOPPED)),
            StepState::Failed => (parts::icon(&icons::CLOSE, on.bad), lang.text(words::STEP_FAILED)),
            StepState::Running if waits => (dot(on.wait), lang.text(words::STEP_WAITS)),
            StepState::Running => (dot(on.ink), lang.text(words::STEP_RUNS)),
            StepState::Open if tool == "terminal" && activity::foreground(output) => {
                (dot(on.mute), lang.text("รอผลจาก Shell"))
            }
            StepState::Open => (dot(on.ink), lang.text(words::STEP_OPEN)),
            StepState::Unknown => (dot(on.mute), lang.text(words::STEP_UNKNOWN)),
        };
        let name = match tool.as_str() {
            "terminal" => "Shell".into(),
            "" => lang.text("เครื่องมือ").into(),
            _ => parts::honest(&tool.chars().take(60).collect::<String>()),
        };
        let mut says = row()
            .w_full()
            .min_h(32.)
            .role("button")
            .expanded(open)
            .focusable(true)
            .radius(6.)
            .hover_fill(on.touched(on.paper))
            .gap(6.)
            .items_center()
            .on_press(move |s: &mut Screen| {
                if !s.open_steps.remove(&id) {
                    s.open_steps.insert(id);
                }
            })
            .child(small(name, on.mute).truncate().shrink())
            .children((!open).then(|| {
                let first = text
                    .lines()
                    .next()
                    .unwrap_or_default()
                    .chars()
                    .take(120)
                    .collect::<String>();
                rune::text(parts::honest(&first))
                    .font(look::CODE)
                    .color(on.ink)
                    .grow(1.)
                    .w(0.)
                    .truncate()
            }))
            .children(open.then(|| el().grow(1.)))
            .child(el().size(look::ICON, look::ICON).center().child(mark))
            .child(small(
                how,
                match state {
                    StepState::Partial => on.partial(),
                    StepState::Failed => on.bad,
                    StepState::Blocked => on.blocked(),
                    _ => on.mute,
                },
            ));
        if let Some(took) = took
            && !matches!(state, StepState::Blocked | StepState::Skipped)
        {
            says = says.child(small(lang.took(*took), on.mute));
        }
        says = says.child(rune::icon(if open { &icons::UNFOLDED } else { &icons::FOLD }, 13.).color(on.mute));
        let mut body = col().grow(1.).w(0.).gap(6.).pb(9.).child(says);
        if open {
            body = body
                .child(parts::step_text(on, "text", text, output))
                .children(less.as_ref().map(|less| many(less, on.mute)));
        }
        row()
            .w_full()
            .max_w(ANSWER)
            .pl(3.)
            .gap(11.)
            .child(el().w(1.).fill(on.line))
            .child(body)
    });
    Some(step)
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

// ---- what is to be decided ----

pub fn asks(s: &Screen, look: &Look, question: &card::Question) -> El {
    let lang = look.window.lang;
    let on = &look.asking;
    let (slot, ask, open) = (question.slot, question.ask, question.open);
    // Once Stop is requested, pending permissions can no longer be answered.
    // Keep the request readable until the worker acknowledges cancellation.
    let stopping = !open && question.answered.is_none();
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
        .then(|| button("whole-turn", Kind::Plain, lang.text(words::ALLOW_TURN), Allow::Turn));
    let answers = row()
        .w_full()
        .gap(10.0)
        .flex_wrap()
        .child(button("once", Kind::Answer, lang.text(words::ALLOW_ONCE), Allow::Once))
        .children(turn)
        .child(button("refuse", Kind::Plain, lang.text(words::REFUSE), Allow::No));
    let says = question.answered.map_or_else(
        || {
            if stopping {
                lang.text(words::STOPS)
            } else {
                lang.text(words::NEEDS_YOU)
            }
            .to_string()
        },
        |allow| {
            lang.answered(match allow {
                Allow::Once => lang.text(words::ALLOW_ONCE),
                Allow::Turn => lang.text(words::ALLOW_TURN),
                Allow::No => lang.text(words::REFUSE),
            })
        },
    );
    let who = row()
        .gap(10.0)
        .items_center()
        .child(parts::mark(on, 32.0).a11y_hidden())
        .child(strong(says, on.ink).shrink().wrap())
        .child(rune::el().grow(1.))
        .child(
            text(super::permissions::active_label(s, on, slot))
                .color(on.mute)
                .shrink()
                .wrap(),
        );
    parts::card(on)
        .role("group")
        .label(format!(
            "{}: {}",
            if stopping {
                lang.text(words::STOPS)
            } else {
                lang.text(words::NEEDS_YOU)
            },
            lang.text(question::head(question))
        ))
        .w_full()
        .max_w(QUESTION)
        .child(who)
        .child(text(lang.text(question::head(question))).font(look::HEAD).color(on.ink))
        .child(question::says(on, question))
        .children((!stopping).then_some(answers))
}

fn end(look: &Look, chat: &Chat) -> Option<El> {
    let on = &look.panel;
    let failed = card::failed(look.window.lang, chat)?;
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
            .child(strong(
                failed.head,
                if chat.trouble.is_none() { on.mute } else { on.bad },
            ))
            .child(says)
            .children(again),
    )
}
