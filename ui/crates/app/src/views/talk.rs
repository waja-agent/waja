//! What was said and done in a chat, as rows. Only those that are seen are drawn.

mod activity;
mod label;
mod media;
mod rhythm;
mod shimmer;
mod thought;

use std::borrow::Cow;
use std::ops::Range;
use std::rc::Rc;

use rune::{El, GrowthSpec, LiveRegion, ScrollSpec, SelectionChange, Tx, col, el, memo, row, text};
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

/// How wide the conversation gets. The field below it is as wide.
pub(super) const ANSWER: f32 = 696.0;
/// How wide a question gets.
pub const QUESTION: f32 = 520.0;
/// How much of that a message of the user may take, and the room at both sides of its words.
const SAID: f32 = 0.82;
const BESIDE: f32 = 12.0;
/// A message of more lines than this is folded, and so many of them are seen then.
const LONG: usize = 12;
const FOLDED: usize = 8;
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
    /// What the model thought, by itself or in an open group of steps.
    Thought {
        n: usize,
        inner: bool,
    },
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
            Item::Thought { text, live, .. } => {
                if *live || !text.trim().is_empty() {
                    add(format!("thought-{number}"), Row::Thought { n, inner: false });
                }
            }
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
                        match &items[i] {
                            Item::Step { .. } => add(format!("step-{number}"), Row::Step(i)),
                            Item::Thought { text, .. } if text.trim().is_empty() => {}
                            Item::Thought { .. } => add(format!("inner-{number}"), Row::Thought { n: i, inner: true }),
                            _ => add(format!("note-{number}"), Row::Note(i)),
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

/// Which place a row has in the rhythm of the conversation.
fn kind(chat: &Chat, row: &Row) -> rhythm::Kind {
    use rhythm::Kind;
    match row {
        Row::User(_) => Kind::User,
        Row::Answer(n) => Kind::Words {
            used: chat.items.usage.contains_key(&chat.items.number(*n)),
        },
        Row::Activity { .. } | Row::Steps { .. } | Row::Thought { inner: false, .. } => Kind::Line,
        Row::Note(_) | Row::Step(_) | Row::Thought { inner: true, .. } => Kind::Inside,
        Row::Working if !chat.compacting => Kind::Line,
        Row::Working | Row::Compacted { .. } => Kind::Event,
        Row::Trust | Row::Question(_) | Row::End => Kind::Card,
    }
}

/// The last words of a conversation fade into the field instead of being cut by it.
const FADE: f32 = 20.0;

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
            let gap = chat.map_or(0., |chat| {
                let before = n.checked_sub(1).map(|n| &lines[n].row);
                let opened = matches!(before, Some(Row::Steps { open: true, .. }));
                rhythm::gap(before.map(|row| kind(chat, row)), kind(chat, &lines[n].row), opened)
            });
            el().w_full().px(room).pt(gap).children(what)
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
        .pt(20.0)
        .pb(FADE)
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
            .size(28., 28.)
            .radius(8.)
            .border(1., on.line)
            .fill(on.paper)
            .hover_fill(on.touched(on.paper))
            .press_fill(on.pressed(on.paper))
            .center()
            .on_press(move |_: &mut Screen, tx: &mut Tx| tx.scroll_to_bottom(log(slot)))
            .child(rune::icon(&icons::DOWN, 16.).color(on.ink).a11y_hidden());
        let button = on.raised(button);
        row().key("to-end").justify_center().child(button)
    });
    // it lies over what is read, and never over an answer: that would look as if it took a press
    let answers = !chat.asks.is_empty() || chat::asks_for_trust(chat);
    let (below, over): (Vec<El>, Vec<El>) = to_end.into_iter().partition(|_| answers);
    let over = over
        .into_iter()
        .map(|way| way.pin(Some(0.0), None, Some(0.0), Some(10.0)));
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

/// How many lists and quotes may lie in one another, so that there is room for words in the innermost one.
fn deepest(wide: f32) -> usize {
    (((wide - WORDS) / look::ENTRY) as usize).clamp(4, DEEPEST)
}

fn draw(s: &Screen, chat: &Chat, look: &Look, line: &Line, wide: f32, touch: bool) -> Option<El> {
    let deepest = deepest(wide);
    let on = &look.window;
    let still = s.reduced.get();
    Some(match &line.row {
        Row::User(n) => user(s, on, chat, *n, wide)?,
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
        } => {
            let items = chat.items.get(range.clone())?;
            activity::summary(on, (chat.slot, *first), items, *seconds, *open, touch)
        }
        Row::Steps { steps, first, open } => {
            let steps = chat.items.get(steps.clone())?;
            // the arrow stands behind it
            let light = (!still).then_some(wide - 20.0);
            activity::fold(on, chat, *first, steps, *open, touch, light)
        }
        Row::Step(n) => step(s, on, &line.key, chat, *n, touch)?,
        Row::Thought { n, inner } => {
            let how = thought::How {
                inner: *inner,
                wide,
                deep: deepest,
                touch,
                still,
            };
            thought::thought(s, on, &line.key, chat, *n, how)?
        }
        Row::Note(n) => {
            let Item::Assistant { text, .. } = chat.items.get(*n)? else {
                return None;
            };
            let number = chat.items.number(*n);
            let says = answer(s, chat, number, on, &line.key, &shallow(text, deepest), false);
            inside(on, says.py(5.))
        }
        Row::Compacted { manual } => compaction(on, false, *manual),
        Row::Working if chat.compacting && matches!(chat.work, Work::Busy { waiting: None, .. }) => {
            compaction(on, true, false)
        }
        Row::Working => working(chat, on, s.elapsed, wide, still),
        Row::Trust => chat::trust(s, look, chat),
        Row::Question(ask) => asks(
            s,
            look,
            &card::question(s.shell.settings().language, chat, *ask, &s.home, false)?,
        ),
        Row::End => end(look, chat)?,
    })
}

/// What belongs to an open group: a thread at its side, and the words a little further in.
fn inside(on: &Ground, what: El) -> El {
    row()
        .w_full()
        .pl(2.)
        .gap(11.)
        .child(el().w(1.).fill(on.line))
        .child(el().grow(1.).w(0.).pt(4.).child(what))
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

/// What it does now, for how long, and the way to something else meanwhile. A thought says so itself, in
/// the line above.
fn working(chat: &Chat, on: &Ground, elapsed: Option<u64>, wide: f32, still: bool) -> El {
    /// For the time and the button.
    const BEHIND: f32 = 230.0;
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
            .h(28.)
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
    let status = parts::honest(&status.chars().take(400).collect::<String>());
    let asks = card::waits(chat);
    let doing = if waits {
        small(status, on.mute).shrink().max_lines(3)
    } else {
        shimmer::words(on, status, look::SMALL, wide - BEHIND, still || asks)
    };
    let doing = (waits || asks || team || !chat.items.thinks()).then_some(doing);
    let duration = elapsed
        .filter(|secs| *secs >= 1 && !waits && !asks)
        .map(|secs| small(format!("{}:{:02}", secs / 60, secs % 60), on.mute));
    row()
        .w_full()
        .gap(10.)
        .items_center()
        .min_h(28.)
        .children(doing)
        .children(duration)
        .children(action)
}

// ---- what was said ----

/// Whether a message has more than [`LONG`] lines where one is so `wide`. That many fit into the
/// characters that are measured, so a very long one takes no longer than others.
fn is_long(says: &str, wide: f32) -> bool {
    const MEASURED: usize = 4000;
    let end = says.char_indices().nth(MEASURED).map_or(says.len(), |(at, _)| at);
    let most = LONG as f32 * look::TEXT.line_px();
    says.lines().nth(LONG).is_some() || rune::text::measure(&says[..end], &[], look::TEXT, Some(wide)).1 > most + 1.0
}

/// `wide` is how wide the conversation is.
fn user(s: &Screen, on: &Ground, chat: &Chat, index: usize, wide: f32) -> Option<El> {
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
    let ink = match state {
        Sent::Queued => on.mute,
        Sent::Read => on.ink,
        Sent::Lost => on.ink,
    };
    let key = (slot, chat.items.number(index));
    let (long, open) = (is_long(says, wide * SAID - 2. * BESIDE), s.open_prompts.contains(&key));
    let words = text(says).font(look::TEXT).color(ink).wrap();
    let words = if long && !open { words.max_lines(FOLDED) } else { words };
    let words = words
        .wrap_anywhere()
        .selectable(true)
        .selection_color(if state == Sent::Read {
            look::toward(on.ink, on.paper, 0.35)
        } else {
            on.kit.selection()
        });
    let bubble = col()
        .max_w_full()
        .px(BESIDE)
        .py(8.0)
        .radius(look::radius::ROW)
        .child(words)
        .children(long.then(|| {
            row()
                .role("button")
                .expanded(open)
                .focusable(true)
                .h(28.)
                .gap(4.)
                .items_center()
                .on_press(move |s: &mut Screen| {
                    if !s.open_prompts.remove(&key) {
                        s.open_prompts.insert(key);
                    }
                })
                .child(small(lang.text(if open { "ย่อ" } else { "อ่านต่อ" }), on.mute))
                .child(activity::arrow(on, true, true))
        }));
    let bubble = match state {
        Sent::Queued => bubble.border(1.0, on.mute).border_dash(4.0, 4.0),
        Sent::Read => bubble.fill(on.said()),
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
        .max_w_frac(SAID)
        .gap(4.0)
        .items_end()
        .children(attachments)
        .children((!says.is_empty()).then_some(bubble))
        .children(below);
    Some(row().w_full().justify_end().child(said))
}

/// What the model wrote, while it `comes` or whole. An app that is `native` shows by itself where a link
/// leads.
fn said(says: &str, comes: bool, native: bool, style: &rune_kit::MarkdownStyle) -> El {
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
        .render(style);
    col().w_full().max_w(ANSWER).child(says)
}

/// Resolve project assets locally. Remote images never trigger a background request.
fn answer(s: &Screen, chat: &Chat, number: u64, on: &Ground, key: &str, says: &str, comes: bool) -> El {
    let assets = media::assets(s, on, &chat.cwd, says);
    let gallery = media::gallery(s, on, chat, number, &assets);
    let native = s.studio.embedded;
    let content = memo(
        key.to_string(),
        (says, comes, native, on.ink, rune::text::font_epoch()),
        || said(says, comes, native, &on.markdown),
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

fn step(s: &Screen, on: &Ground, key: &str, chat: &Chat, index: usize, touch: bool) -> Option<El> {
    const NAME: f32 = 200.0;
    let lang = on.lang;
    let still = s.reduced.get();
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
    let colours = [on.ink, on.mute, on.field, on.bad, on.partial(), on.blocked()];
    let waits = waits(chat, item);
    let version = (
        text,
        output,
        &less,
        tool,
        (*state as u8, waits, id, open, touch, still),
        took.map(f64::to_bits),
        colours,
    );
    let step = memo(key.to_string(), (version, lang, rune::text::font_epoch()), || {
        let how = match state {
            StepState::Ok => lang.text(words::STEP_DONE),
            StepState::Partial => lang.text(words::STEP_PARTIAL),
            StepState::Skipped => lang.text(words::STEP_SKIPPED),
            StepState::Blocked => lang.text(words::STEP_BLOCKED),
            StepState::Stopped => lang.text(words::STEP_STOPPED),
            StepState::Failed => lang.text(words::STEP_FAILED),
            StepState::Running if waits => lang.text(words::STEP_WAITS),
            StepState::Running => lang.text(words::STEP_RUNS),
            StepState::Open if tool == "terminal" && activity::foreground(output) => lang.text("รอผลจาก Shell"),
            StepState::Open => lang.text(words::STEP_OPEN),
            StepState::Unknown => lang.text(words::STEP_UNKNOWN),
        };
        // What went well says nothing of itself until it is opened. The rest is seen at once.
        let mark = match state {
            StepState::Ok => open.then(|| small(how, on.mute)),
            StepState::Running if !waits => Some(small(how, on.mute)),
            _ => {
                let colour = match state {
                    StepState::Partial => on.partial(),
                    StepState::Failed => on.bad,
                    StepState::Blocked => on.blocked(),
                    StepState::Running => on.ink,
                    _ => on.mute,
                };
                let tag = row().px(6.).radius(4.).fill(on.tag(colour));
                Some(tag.child(small(how, colour)))
            }
        };
        let took = took
            .filter(|_| open && !matches!(state, StepState::Blocked | StepState::Skipped))
            .map(|took| lang.took(took));
        let name = match tool.as_str() {
            "terminal" => "Shell".into(),
            "" => lang.text("เครื่องมือ").into(),
            _ => parts::honest(&tool.chars().take(60).collect::<String>()),
        };
        let first = without_name(tool, text.lines().next().unwrap_or_default());
        let first = parts::honest(&first.chars().take(120).collect::<String>());
        let told = [Some(name.as_str()), Some(&first), Some(how), took.as_deref()];
        let told: Vec<&str> = told.into_iter().flatten().filter(|part| !part.is_empty()).collect();
        let head = row()
            .max_w_full()
            .min_h(28.)
            .role("button")
            .label(told.join(" "))
            .expanded(open)
            .focusable(true)
            .hover_group()
            .radius(look::radius::CONTROL)
            .gap(6.)
            .items_center()
            .on_press(move |s: &mut Screen| {
                if !s.open_steps.remove(&id) {
                    s.open_steps.insert(id);
                }
            })
            .child({
                // a long command is cut, not the name before it
                let wide = rune::text::measure(&name, &[], look::SMALL, None).0.ceil().min(NAME);
                let name = if *state == StepState::Running && !waits {
                    shimmer::words(on, name, look::SMALL, NAME, still)
                } else {
                    small(name, on.mute).truncate()
                };
                name.min_w(wide).max_w(NAME)
            })
            .children(
                (!open && !first.is_empty())
                    .then(|| rune::text(first).font(look::CODE).color(on.ink).shrink().truncate()),
            )
            .children(mark)
            .children(took.map(|took| small(took, on.faint)))
            .child(activity::arrow(on, open, touch));
        let mut body = col().w_full().gap(4.).items_start().child(head);
        if open {
            let less = less.as_ref().map(|less| many(less, on.mute));
            body = body
                .pb(8.)
                .child(parts::step_text(on, "text", text, output))
                .children(less);
        }
        inside(on, body)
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
