//! What the island tells in each of its states, in words. It is made from the shell when something
//! has happened, and the view only draws it: two that are equal look the same.

use waja_protocol::{self as protocol, Allow, Reason, StepState};

use crate::chat::{Ask, Chat, Item, Sent, Slot, Trouble, Work};
use crate::island::Island;
use crate::language::Language;
use crate::shell::{Shell, Step};
use crate::words;

/// How many steps of a turn are shown, and how many questions the panel lists.
const LAST: usize = 3;
/// The most characters of an answer that are looked at. Three lines show less.
const ANSWER: usize = 600;

/// One for each state of [`Island`].
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Card {
    #[default]
    Rest,
    Compact {
        says: String,
        /// Whether that is about what waits for the user.
        waits: bool,
    },
    Peek {
        works: Vec<Working>,
    },
    Act(Act),
    Ask(Question),
    Say(Said),
    Panel(Panel),
}

/// A chat that works.
#[derive(Clone, Debug, PartialEq)]
pub struct Working {
    pub slot: Slot,
    pub title: String,
    pub doing: String,
    /// Whether a question of it waits for the user.
    pub waits: bool,
    /// Whether `doing` is why nothing goes on: the provider does not answer.
    pub stuck: bool,
    /// How long it has taken. Empty before its turn begins.
    pub time: String,
    /// Whether it can be stopped.
    pub stops: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Act {
    pub work: Working,
    /// Whether the panel goes to another chat, so that this one has to be named.
    pub named: bool,
    /// The last steps and what goes on now, which is the last line.
    pub lines: Vec<(String, Mark)>,
    /// How many steps the turn began.
    pub steps: u32,
}

/// How a line of the work stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    Runs,
    Done,
    Partial,
    Skipped,
    Blocked,
    Stopped,
    Failed,
    /// It goes on behind the turn, or nobody knows.
    Open,
    /// The provider is waited for.
    Waits,
}

/// All that a person decides by.
#[derive(Clone, Debug, PartialEq)]
pub struct Question {
    pub slot: Slot,
    /// Its [`Ask::id`].
    pub ask: u64,
    /// What is to run or to be typed, whole. A name stands before it when it is not simply a command.
    pub texts: Vec<(Option<String>, String)>,
    /// Where it would run; empty when that is not known.
    pub folder: String,
    pub reason: &'static str,
    /// The permission rule of the user that has it asked, if one does.
    pub rule: Option<ByRule>,
    /// What else happens with it.
    pub notes: Vec<&'static str>,
    /// The chat, when the panel goes to another one.
    pub title: Option<String>,
    /// Whether everything else of the turn can be allowed with it.
    pub whole_turn: bool,
    /// Whether it still takes an answer.
    pub open: bool,
    /// The answer that was given, until `waja` has it.
    pub answered: Option<Allow>,
}

/// A permission rule that has a question asked.
#[derive(Clone, Debug, PartialEq)]
pub struct ByRule {
    /// Its file, as the user knows it.
    from: String,
    /// The rule as it is written, or why the file with it could not be read.
    says: Result<String, String>,
}

impl ByRule {
    /// The one that `waja` tells of. `None` too when this version does not understand it.
    fn of(ask: &protocol::Ask) -> Option<ByRule> {
        let told = ask.args.get(RULE)?;
        let text = |name: &str| told.get(name).and_then(|value| value.as_str());
        let says = match (text("text"), text("broken")) {
            (Some(rule), None) => Ok(short(rule)),
            (None, Some(why)) => Err(short(why)),
            _ => return None,
        };
        let from = line(text("from")?);
        Some(ByRule { from, says })
    }
}

/// The argument of a question that tells of a rule.
const RULE: &str = "rule";
/// The most characters of a rule that are shown.
const LENGTH: usize = 300;

/// The beginning of a text as one line.
pub(crate) fn short(text: &str) -> String {
    let mut chars = text.chars();
    let start: String = chars.by_ref().take(LENGTH).collect();
    let more = if chars.next().is_some() { "…" } else { "" };
    line(&start) + more
}

impl Question {
    /// Why it is asked. A rule comes first, and leaves out what says no more than that it is asked.
    pub fn why(&self, lang: Language) -> Vec<String> {
        let rule = self.rule.as_ref().map(|rule| match &rule.says {
            Ok(text) => lang.by_rule(text, &rule.from),
            Err(why) => lang.by_broken_rules(why, &rule.from),
        });
        let plain = self.reason == words::WHY_REVIEW && rule.is_some();
        let reason = (!plain).then(|| lang.text(self.reason).to_owned());
        rule.into_iter().chain(reason).collect()
    }
}

/// The end of a turn.
#[derive(Clone, Debug, PartialEq)]
pub struct Said {
    pub slot: Slot,
    pub title: String,
    /// Whether the panel goes to another chat, so that this one has to be named.
    pub named: bool,
    pub good: bool,
    pub stopped: bool,
    pub head: &'static str,
    pub text: String,
    /// The way on after a failure, and its name.
    pub again: Option<(&'static str, Again)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Again {
    /// Goes on with the turn.
    GoOn,
    /// Sends the message with this number again.
    Message(u64),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Panel {
    /// The chat the text goes to, and its folder.
    pub title: String,
    pub folder: String,
    /// Whether that chat begins with the text.
    pub new: bool,
    /// Whether the text has to wait there for a turn.
    pub queues: bool,
    /// Why nothing can be sent yet.
    pub missing: Option<String>,
    /// What works. A chat that waits for an answer stands in `waits` alone.
    pub works: Vec<Working>,
    pub waits: Vec<Waits>,
    /// How many more wait than are listed.
    pub more: usize,
}

/// A question, as a row.
#[derive(Clone, Debug, PartialEq)]
pub struct Waits {
    /// Its [`Ask::id`].
    pub ask: u64,
    pub title: String,
    pub text: String,
}

impl Card {
    /// Whether it tells how long something takes, so that it is another one a second later.
    pub fn ticks(&self) -> bool {
        match self {
            Card::Compact { waits, .. } => !waits,
            Card::Peek { works } => !works.is_empty(),
            Card::Panel(panel) => !panel.works.is_empty(),
            Card::Act(_) => true,
            Card::Rest | Card::Ask(_) | Card::Say(_) => false,
        }
    }
}

/// What `shown` tells at `now`. Folders below `home` are written with `~`.
pub fn card(shell: &Shell, shown: &Island, home: &str, now: f64) -> Card {
    let lang = shell.settings().language;
    let card = match *shown {
        Island::Rest => None,
        Island::Compact => Some(compact(shell, now)),
        Island::Peek => Some(Card::Peek {
            works: working(shell, now),
        }),
        Island::Act { slot } => shell.chat(slot).map(|chat| Card::Act(act(shell, chat, now))),
        Island::Ask { slot, ask } => shell.chat(slot).and_then(|chat| {
            let named = shell.island_chat(now) != Some(slot);
            question(lang, chat, ask, home, named).map(Card::Ask)
        }),
        Island::Say { slot } => shell.chat(slot).map(|chat| Card::Say(said(shell, chat, now))),
        Island::Panel => Some(Card::Panel(panel(shell, home, now))),
    };
    card.unwrap_or_default() // what it was about may be gone
}

// ---- work ----

pub(crate) fn title(lang: Language, chat: &Chat) -> String {
    if chat.title.trim().is_empty() {
        lang.text(words::NEW_CHAT).into()
    } else {
        chat.title.clone()
    }
}

/// The questions of all chats, those that wait longest first, also when their answer is on its way.
pub(crate) fn asked(shell: &Shell) -> Vec<(&Chat, &Ask)> {
    let chats = shell.chats().iter();
    let asks = chats.flat_map(|chat| chat.asks.iter().map(move |ask| (chat, ask)));
    let mut asks: Vec<_> = asks.collect();
    asks.sort_by_key(|(_, ask)| ask.id);
    asks
}

/// Those that wait for the user.
pub(crate) fn waiting(shell: &Shell) -> Vec<(&Chat, &Ask)> {
    let mut asks = asked(shell);
    asks.retain(|(_, ask)| ask.answered.is_none());
    asks
}

pub(crate) fn pending_count(shell: &Shell) -> usize {
    waiting(shell).len()
        + shell
            .chats()
            .iter()
            .filter(|c| c.choice.as_ref().is_some_and(|q| !q.sent))
            .count()
}

fn compact(shell: &Shell, now: f64) -> Card {
    let lang = shell.settings().language;
    let waits = pending_count(shell);
    if waits > 0 {
        let says = lang.waits(waits);
        return Card::Compact { says, waits: true };
    }
    let works: Vec<&Chat> = shell.chats().iter().filter(|chat| chat.works()).collect();
    let says = match works[..] {
        [chat] => time(lang, chat, now, true),
        _ => lang.works(works.len()),
    };
    Card::Compact { says, waits: false }
}

fn working(shell: &Shell, now: f64) -> Vec<Working> {
    let lang = shell.settings().language;
    let chats = shell.chats().iter().filter(|chat| chat.works());
    chats.map(|chat| work(lang, chat, now)).collect()
}

/// Whether a question of it waits for the user.
pub(crate) fn waits(chat: &Chat) -> bool {
    chat.choice.is_some() || chat.asks.iter().any(|ask| ask.answered.is_none())
}

/// Whether a step runs only when the user allows it.
pub(crate) fn asks_for(chat: &Chat, step: u64) -> bool {
    let mut open = chat.asks.iter().filter(|ask| ask.answered.is_none());
    open.any(|ask| ask.what.step == Some(step))
}

fn work(lang: Language, chat: &Chat, now: f64) -> Working {
    let waits = waits(chat);
    Working {
        slot: chat.slot,
        title: title(lang, chat),
        doing: doing(lang, chat),
        waits,
        stuck: !waits && matches!(chat.work, Work::Busy { waiting: Some(_), .. }),
        time: time(lang, chat, now, false),
        stops: matches!(chat.work, Work::Busy { .. }),
    }
}

/// What a chat that works does now.
pub(crate) fn doing(lang: Language, chat: &Chat) -> String {
    match &chat.work {
        Work::Stopping => lang.text(words::STOPS).into(),
        _ if waits(chat) => lang.text(words::NEEDS_YOU).into(),
        Work::Idle => lang.text(words::STARTS).into(),
        Work::Busy { waiting: Some(why), .. } => provider_waits(lang, why),
        Work::Busy { .. } if chat.compacting => lang.text("กำลังย่อบริบท").into(),
        Work::Busy { now, .. } if now.trim().is_empty() => lang.text(words::THINKS).into(),
        Work::Busy { now, .. } => line(now),
    }
}

/// Whether the words of its answer come now.
pub(crate) fn writes(chat: &Chat) -> bool {
    matches!(chat.work, Work::Busy { waiting: None, .. })
        && !chat.compacting
        && matches!(
            chat.items.iter().next_back(),
            Some(Item::Assistant { whole: false, .. })
        )
}

/// How long the work of a chat has taken. It is a number that goes up with each whole second of the
/// clock, so that everything that is shown changes at the same time. `short` leaves the minutes of
/// more than an hour out.
fn time(lang: Language, chat: &Chat, now: f64, short: bool) -> String {
    let Work::Busy { since, .. } = chat.work else {
        return String::new();
    };
    let seconds = (now - since).clamp(0.0, 1e9) as u64;
    match (seconds / 3600, seconds / 60 % 60, seconds % 60) {
        (0, minutes, seconds) => format!("{minutes}:{seconds:02}"),
        (hours, _, _) if short => format!("{hours} {}", lang.text(words::HOURS)),
        (hours, minutes, _) => format!(
            "{hours} {} {minutes} {}",
            lang.text(words::HOURS),
            lang.text(words::MINUTES)
        ),
    }
}

fn provider_waits(lang: Language, why: &str) -> String {
    format!("{} {}", lang.text(words::PROVIDER_WAITS), line(why))
}

/// A text as one line.
fn line(text: &str) -> String {
    let words: Vec<&str> = text.split_whitespace().collect();
    words.join(" ")
}

fn act(shell: &Shell, chat: &Chat, now: f64) -> Act {
    let lang = shell.settings().language;
    let (steps, waiting) = match &chat.work {
        Work::Busy { steps, waiting, .. } => (*steps, waiting.as_deref()),
        _ => (0, None),
    };
    let last = chat.items.iter().rev().filter_map(|item| match item {
        Item::Step { text, state, .. } => Some((line(text), mark(*state))),
        _ => None,
    });
    let mut lines: Vec<(String, Mark)> = last.take(LAST.min(steps as usize)).collect();
    lines.reverse();
    if let Some(why) = waiting {
        lines.push((provider_waits(lang, why), Mark::Waits));
    } else if chat.work == Work::Stopping {
        lines.push((lang.text(words::STOPS).into(), Mark::Runs));
    } else if !lines.iter().any(|(_, mark)| *mark == Mark::Runs) {
        let says = if steps == 0 && chat.work == Work::Idle {
            lang.text(words::STARTS)
        } else {
            lang.text(words::THINKS)
        };
        lines.push((says.into(), Mark::Runs));
    }
    lines.drain(..lines.len().saturating_sub(LAST));
    Act {
        work: work(lang, chat, now),
        named: shell.island_chat(now) != Some(chat.slot),
        lines,
        steps,
    }
}

fn mark(state: StepState) -> Mark {
    match state {
        StepState::Running => Mark::Runs,
        StepState::Ok => Mark::Done,
        StepState::Partial => Mark::Partial,
        StepState::Skipped => Mark::Skipped,
        StepState::Blocked => Mark::Blocked,
        StepState::Stopped => Mark::Stopped,
        StepState::Failed => Mark::Failed,
        StepState::Open | StepState::Unknown => Mark::Open,
    }
}

// ---- a question ----

/// The question with the number `id`. It is `named` where it is seen without its chat.
pub(crate) fn question(lang: Language, chat: &Chat, id: u64, home: &str, named: bool) -> Option<Question> {
    let ask = chat.asks.iter().find(|ask| ask.id == id)?;
    let flag = |name: &str| ask.what.args.get(name).and_then(|value| value.as_bool()) == Some(true);
    let notes = [("reset", words::NOTE_RESET), ("background", words::NOTE_BACKGROUND)];
    let notes = notes.into_iter().filter(|(name, _)| flag(name));
    Some(Question {
        slot: chat.slot,
        ask: id,
        texts: texts(lang, &ask.what),
        folder: tilde(&ask.what.cwd, home),
        rule: ByRule::of(&ask.what),
        reason: match ask.what.reason {
            Reason::Change => words::WHY_CHANGE,
            Reason::Secret => words::WHY_SECRET,
            Reason::Critical => words::WHY_CRITICAL,
            Reason::External => words::WHY_EXTERNAL,
            Reason::Review => words::WHY_REVIEW,
            Reason::ProjectScript => words::WHY_SCRIPT,
            Reason::Input => words::WHY_INPUT,
            Reason::Every => words::WHY_EVERY,
            Reason::App => words::WHY_APP,
            Reason::Unknown => words::WHY_UNKNOWN,
        },
        notes: notes.map(|(_, note)| note).collect(),
        title: ask
            .what
            .member
            .and_then(|member| {
                chat.items.iter().rev().find_map(|item| match item {
                    Item::Step { id, text, .. } if *id == member => Some(format!("{text} · {}", title(lang, chat))),
                    _ => None,
                })
            })
            .or_else(|| named.then(|| title(lang, chat))),
        // a reason that this version does not know may be one that is asked about each time, and a rule is
        whole_turn: !ask.what.args.contains_key(RULE)
            && !matches!(
                ask.what.reason,
                Reason::Secret | Reason::Unknown | Reason::Critical | Reason::External | Reason::Review | Reason::App
            ),
        open: ask.answered.is_none() && matches!(chat.work, Work::Busy { .. }),
        answered: ask.answered,
    })
}

/// What a call does. The terminal types the input when something runs there, and runs the command
/// when nothing does, so both are told when both are there.
fn texts(lang: Language, ask: &protocol::Ask) -> Vec<(Option<String>, String)> {
    if let Some((server, tool)) = app(ask) {
        return vec![(Some(lang.app_asks(server, tool)), given_to(ask).unwrap_or(tool.into()))];
    }
    let text = |name: &str| {
        let value = ask.args.get(name).filter(|value| !value.is_null())?;
        Some(value.as_str().map_or_else(|| value.to_string(), str::to_string))
    };
    let given = |name: &str| text(name).filter(|text| !text.is_empty());
    match (given("command"), given("input")) {
        (Some(command), None) if ask.tool == "terminal" => vec![(None, command)],
        (None, Some(input)) if ask.tool == "terminal" => vec![(Some(words::TYPES.into()), input)],
        (Some(command), Some(input)) if ask.tool == "terminal" => {
            vec![(Some(words::RUNS.into()), command), (Some(words::TYPES.into()), input)]
        }
        _ => {
            let ruled = ByRule::of(ask).is_some();
            let all = ask.args.keys().filter(|name| !(ruled && *name == RULE)).map(|name| {
                let value = text(name).unwrap_or_default();
                format!("{name}: {value}")
            });
            let all: Vec<String> = all.collect();
            vec![(Some(ask.tool.clone()), all.join("\n"))]
        }
    }
}

/// The app that a call goes to, and its tool, or the kind of request when it is none.
fn app(ask: &protocol::Ask) -> Option<(&str, &str)> {
    let text = |name: &str| ask.args.get(name).and_then(|value| value.as_str());
    let server = text("server").filter(|_| matches!(ask.tool.as_str(), "mcp" | "websearch"))?;
    Some((server, request(ask).or(text("name"))?))
}

/// What is wanted of an app when it is not one of its tools.
fn request(ask: &protocol::Ask) -> Option<&str> {
    let method = ask.args.get("method")?.as_str()?;
    (method != "tools/call").then_some(method)
}

/// What the tool of an app would get, a line for each. `None` when it gets nothing.
fn given_to(ask: &protocol::Ask) -> Option<String> {
    let own = |name: &str| match name {
        "server" | "method" | "arguments" => false,
        RULE => ByRule::of(ask).is_none(),
        "name" => request(ask).is_some(), // else it stands in the question
        _ => true,
    };
    let inner = ask.args.get("arguments").and_then(|given| given.as_object());
    let all = ask.args.iter().filter(|(name, _)| own(name));
    let lines: Vec<String> = all
        .chain(inner.into_iter().flatten())
        .map(|(name, value)| match value.as_str() {
            Some(text) => format!("{name}: {text}"),
            None => format!("{name}: {value}"),
        })
        .collect();
    (!lines.is_empty()).then(|| lines.join("\n"))
}

/// The first line of it all, for a row.
fn row(lang: Language, ask: &Ask) -> String {
    if let Some((server, tool)) = app(&ask.what) {
        return line(&lang.app_asks(server, tool));
    }
    let texts: Vec<String> = texts(lang, &ask.what)
        .into_iter()
        .map(|(_, text)| line(&text))
        .collect();
    texts.join(" ")
}

pub(crate) fn tilde(path: &str, home: &str) -> String {
    let home = home.trim_end_matches('/');
    match path.strip_prefix(home) {
        Some(rest) if !home.is_empty() && (rest.is_empty() || rest.starts_with('/')) => format!("~{rest}"),
        _ => path.into(),
    }
}

// ---- the end of a turn ----

/// Why a turn did not come to its end.
pub(crate) struct Failed {
    pub head: &'static str,
    pub text: String,
    /// The way on, and its name.
    pub again: Option<(&'static str, Again)>,
}

/// Why the last turn of a chat did not come to its end, if it did not.
pub(crate) fn failed(lang: Language, chat: &Chat) -> Option<Failed> {
    let go_on = |name| chat.broken.then_some((name, Again::GoOn));
    let (head, text, again) = match &chat.trouble {
        Some(Trouble::Died) => (
            lang.text(words::BROKE),
            lang.text(words::DIED).into(),
            go_on(lang.text(words::GO_ON)).or(lost(lang, chat)),
        ),
        Some(Trouble::Said(why)) => (
            lang.text(words::FAILED),
            why.trim().into(),
            go_on(lang.text(words::AGAIN)).or(lost(lang, chat)),
        ),
        Some(Trouble::OpenElsewhere) => (lang.text(words::FAILED), lang.text(words::OPEN_ELSEWHERE).into(), None),
        None if chat.broken => (
            lang.text(words::STEP_STOPPED),
            match chat.limit {
                Some(limit) => lang.ceiling(limit.why, limit.most),
                None => lang.text(words::INTERRUPTED).into(),
            },
            go_on(lang.text(words::GO_ON)),
        ),
        None => return None,
    };
    Some(Failed { head, text, again })
}

/// The first of the messages that were lost with the last turn, at the end of the list.
fn lost(lang: Language, chat: &Chat) -> Option<(&'static str, Again)> {
    let lost = chat.items.iter().rev().map_while(|item| match item {
        Item::User {
            id, state: Sent::Lost, ..
        } => Some(*id),
        _ => None,
    });
    lost.last().map(|id| (lang.text(words::AGAIN), Again::Message(id)))
}

fn said(shell: &Shell, chat: &Chat, now: f64) -> Said {
    let lang = shell.settings().language;
    let failed = failed(lang, chat);
    let lost = lost(lang, chat);
    let good = failed.is_none() && lost.is_none();
    let (head, text, again) = match failed {
        Some(failed) => (failed.head, failed.text, failed.again),
        None if lost.is_some() => (lang.text(words::FAILED), lang.text(words::NOT_SENT).into(), lost),
        None => (lang.text(words::DONE), answer(lang, chat), None),
    };
    Said {
        slot: chat.slot,
        title: title(lang, chat),
        named: shell.island_chat(now) != Some(chat.slot),
        good,
        stopped: chat.broken && chat.trouble.is_none(),
        head,
        text,
        again,
    }
}

/// The last thing that the model said.
fn answer(lang: Language, chat: &Chat) -> String {
    let last = chat.items.iter().rev().find_map(|item| match item {
        Item::Assistant { text, .. } => Some(plain(text)),
        _ => None,
    });
    let last = last.filter(|text| !text.is_empty());
    last.unwrap_or_else(|| lang.text(words::DONE_WITHOUT_WORDS).into())
}

/// The words of a text in markdown, without its marks. Whoever wants to see it whole opens the chat.
pub(crate) fn plain(text: &str) -> String {
    let mut lines = vec![];
    let start: String = text.chars().take(ANSWER).collect();
    for line in start.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with("```") {
            continue;
        }
        let line = line.trim_start_matches(['#', '>']).trim_start();
        let item = ["- ", "* ", "+ "].iter().find_map(|mark| line.strip_prefix(mark));
        let (mark, words) = item.map_or(("", line), |words| ("• ", words));
        let words = words.replace("**", "").replace('`', "");
        lines.push(format!("{mark}{}", without_addresses(&words)));
    }
    lines.join("\n")
}

/// `[words](address)` becomes `words`.
fn without_addresses(line: &str) -> String {
    let mut out = String::new();
    let mut rest = line;
    while let Some((before, behind)) = rest.split_once('[') {
        let link = behind
            .split_once("](")
            .and_then(|(words, address)| Some((words, address.split_once(')')?.1)));
        out.push_str(before);
        match link {
            Some((words, after)) => {
                out.push_str(words);
                rest = after;
            }
            None => {
                out.push('[');
                rest = behind;
            }
        }
    }
    out + rest
}

// ---- the panel ----

fn panel(shell: &Shell, home: &str, now: f64) -> Panel {
    let lang = shell.settings().language;
    let chat = shell.island_chat(now).and_then(|slot| shell.chat(slot));
    let folder = chat.map_or(&shell.settings().folder, |chat| &chat.cwd);
    let all = waiting(shell);
    let waits = all.iter().take(LAST).map(|(chat, ask)| Waits {
        ask: ask.id,
        title: title(lang, chat),
        text: row(lang, ask),
    });
    let works = shell
        .chats()
        .iter()
        .filter(|chat| chat.works() && (!self::waits(chat) || chat.choice.is_some()));
    Panel {
        title: chat.map_or_else(|| lang.text(words::NEW_CHAT).into(), |chat| title(lang, chat)),
        folder: tilde(folder, home),
        new: chat.is_none_or(|chat| chat.items.is_empty() && chat.id.is_none()),
        queues: chat.is_some_and(Chat::works),
        missing: missing(shell),
        works: works.map(|chat| work(lang, chat, now)).collect(),
        waits: waits.collect(),
        more: all.len().saturating_sub(LAST),
    }
}

/// Why nothing can be sent yet.
fn missing(shell: &Shell) -> Option<String> {
    let lang = shell.settings().language;
    let Some(setup) = shell.setup() else {
        return shell.setup_note().map(str::to_string);
    };
    let step = shell.missing()?;
    // a provider is there, and cannot be used as it is
    let half = step == Step::Provider && !setup.provider.is_empty();
    Some(
        if half {
            lang.text(words::NOT_READY)
        } else {
            lang.text(lacks(step))
        }
        .into(),
    )
}

/// That a step of the setup is still to be done.
pub(crate) fn lacks(step: Step) -> &'static str {
    match step {
        Step::Provider => words::NO_PROVIDER,
        Step::Key => words::NO_KEY,
        Step::Model => words::NO_MODEL,
        Step::Folder => words::NO_FOLDER,
    }
}
