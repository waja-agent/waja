//! What was said and done in one chat, as a list in the order of the screen.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Deref;
use std::sync::Arc;

use rune_kit::diff::{self, FileDiff};
use waja_protocol::{self as protocol, StepState, ThreadItem};

use crate::event::Way;
use crate::swarm::Run;

/// What stands between the messages that `waja` makes one of.
const BETWEEN: &str = "\n\n";

#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    Compacted,
    ManualCompacted,
    User {
        id: u64,
        text: String,
        state: Sent,
        compose: protocol::Compose,
    },
    /// What was said to it as a member of a room or as a thread. Nobody is the user, or `waja`.
    Heard {
        from: Option<String>,
        text: String,
    },
    /// What the model said; not `whole` while it comes, or when it broke off.
    Assistant {
        text: String,
        whole: bool,
    },
    /// What it thought before it said something or used a tool.
    Thought {
        text: String,
        /// Whether it still goes on.
        live: bool,
        /// How many seconds it took, if that is known.
        took: Option<f64>,
    },
    /// A step with the number its program gave it; 0 for one from before the app had the chat.
    /// Older chats may lack a recorded outcome.
    Step {
        id: u64,
        tool: String,
        text: String,
        state: StepState,
        /// How many seconds it took, once it has ended and if that is known.
        took: Option<f64>,
        output: String,
        /// How often it called a tool, if it is a script. Its calls are steps behind it, and what only
        /// repeats the one before it does not count.
        calls: usize,
        /// It calls the same tool in the same way as the call of its script before it.
        again: bool,
        /// What it did to files, one after the other, once it has ended and if that is known.
        changes: Arc<[FileDiff]>,
        /// Which turn of `waja` it changed files in, also where what it did to them is not told.
        turn: Option<String>,
        /// What it is for, in the words of the model. The command itself is the text.
        about: Option<String>,
        /// The plan that it gave, if it is a call of `todo`.
        plan: Option<protocol::Plan>,
    },
}

/// What became of a message of the user.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sent {
    /// It waits for the model.
    Queued,
    Read,
    /// It never got to the model, and can be sent again.
    Lost,
}

/// The list. It is read as a slice.
#[derive(Debug, Default)]
pub struct Items {
    all: Vec<Item>,
    /// One for each item.
    numbers: Vec<u64>,
    /// The number of the next one.
    next: u64,
    reply: Reply,
    /// The number of the thought that the reply began with, until the reply is counted, and when it
    /// began, if that is known.
    thought: Option<(u64, Option<f64>)>,
    /// First possible item of the current turn, independent of queued input.
    start: u64,
    /// The messages that the chat has sent by itself.
    scheduled: BTreeSet<u64>,
    /// Keyed by the final answer, never by the most recent progress message.
    pub(crate) usage: BTreeMap<u64, Measurements>,
    pub(crate) live: Vec<protocol::Sample>,
    /// The number of the script, by the number of the step that it called.
    scripts: BTreeMap<u64, u64>,
    /// The turns of `waja` whose changes of files were taken back, each with the snapshot that does them
    /// again.
    pub(crate) undone: BTreeMap<String, String>,
    /// What the last request held, as `waja` told it, the largest first.
    pub(crate) context: Vec<waja_protocol::Share>,
    /// The threads that began here, by the number of the item that they stand behind.
    threads: BTreeMap<u64, Vec<ThreadItem>>,
}
#[derive(Debug, Default)]
pub(crate) struct Measurements {
    pub samples: Vec<protocol::Sample>,
    pub seconds: Option<f64>,
}

/// How far the last [`Item::Assistant`] has come, while that still matters.
#[derive(Debug, Default, PartialEq)]
enum Reply {
    /// It is over.
    #[default]
    None,
    /// Nobody has counted it yet: when the provider breaks off, it is void.
    Loose,
    /// It was counted and stays; its whole text follows.
    Counted,
}

impl Deref for Items {
    type Target = [Item];

    fn deref(&self) -> &[Item] {
        &self.all
    }
}

impl Items {
    /// The number of the item at `index`. It stays with the item, wherever others come and go, and no
    /// other one of the chat ever gets it.
    pub fn number(&self, index: usize) -> u64 {
        self.numbers[index]
    }

    /// The number of the script that made the call at `index`.
    pub(crate) fn script_number(&self, index: usize) -> Option<u64> {
        self.scripts.get(&self.numbers[index]).copied()
    }

    /// The script that made the call at `index`.
    pub(crate) fn script(&self, index: usize) -> Option<&Item> {
        let at = self.numbers.binary_search(&self.script_number(index)?).ok()?;
        self.all.get(at)
    }

    /// The calls behind the one at `index` that only repeat it.
    pub(crate) fn repeats(&self, index: usize) -> impl Iterator<Item = &Item> {
        let script = self.script_number(index);
        let later = self.scripts.range(self.numbers[index] + 1..);
        later
            .take_while(move |_| script.is_some())
            .filter(move |(_, of)| Some(**of) == script)
            .filter_map(|(call, _)| self.all.get(self.numbers.binary_search(call).ok()?))
            .take_while(|item| matches!(item, Item::Step { again: true, .. }))
    }

    /// The next item is a call of the script at `script`.
    fn is_called_by(&mut self, script: usize, again: bool) {
        if let Some(Item::Step { calls, .. }) = self.all.get_mut(script) {
            *calls += usize::from(!again);
            self.scripts.insert(self.next, self.numbers[script]);
        }
    }

    fn push(&mut self, item: Item) {
        self.all.push(item);
        self.numbers.push(self.next);
        self.next += 1;
    }

    fn remove(&mut self, index: usize) -> Item {
        self.numbers.remove(index);
        self.all.remove(index)
    }

    // ---- the threads ----

    /// Those that began from the item at `index`.
    pub fn threads(&self, index: usize) -> &[ThreadItem] {
        let of = self.numbers.get(index).and_then(|number| self.threads.get(number));
        of.map_or(&[], Vec::as_slice)
    }

    pub(crate) fn all_threads(&self) -> impl Iterator<Item = &ThreadItem> {
        self.threads.values().flatten()
    }

    pub(crate) fn all_threads_mut(&mut self) -> impl Iterator<Item = &mut ThreadItem> {
        self.threads.values_mut().flatten()
    }

    /// One began from what stands last with this text, or from the last of all.
    pub(crate) fn thread_begins(&mut self, quote: &str, thread: ThreadItem) {
        let quoted = |item: &Item| match item {
            Item::User { text, .. } | Item::Assistant { text, .. } => text.trim() == quote.trim(),
            _ => false,
        };
        let at = self.all.iter().rposition(quoted).or(self.all.len().checked_sub(1));
        self.stands_behind(at, thread);
    }

    /// Without an item, it stands behind the next one.
    fn stands_behind(&mut self, at: Option<usize>, thread: ThreadItem) {
        let number = at.map_or(self.next, |at| self.numbers[at]);
        self.threads.entry(number).or_default().push(thread);
    }

    /// Where the answer to the last message begins.
    pub(crate) fn last_turn(&self) -> usize {
        let begins = |item: &Item| matches!(item, Item::User { state: Sent::Read, .. } | Item::Heard { .. });
        self.all.iter().rposition(begins).map_or(0, |at| at + 1)
    }

    // ---- the user ----

    /// What was said to it in a room, or as the task of a thread.
    pub(crate) fn heard(&mut self, from: Option<String>, text: String) {
        self.push(Item::Heard { from, text });
    }

    pub(crate) fn say(&mut self, id: u64, text: String, compose: protocol::Compose) {
        let state = Sent::Queued;
        self.push(Item::User {
            id,
            text,
            state,
            compose,
        });
    }

    /// A message that nobody has typed now. The turn has it.
    pub(crate) fn sent_by_itself(&mut self, id: u64, text: String) {
        self.say(id, text, protocol::Compose::default());
        self.mark([id], Sent::Read);
        self.scheduled.insert(id);
    }

    /// Whether the message with this number was sent by itself.
    pub fn is_scheduled(&self, id: u64) -> bool {
        self.scheduled.contains(&id)
    }

    pub(crate) fn mark(&mut self, numbers: impl IntoIterator<Item = u64>, sent: Sent) {
        for number in numbers {
            for item in &mut self.all {
                if let Item::User { id, state, .. } = item
                    && *id == number
                {
                    *state = sent;
                }
            }
        }
    }

    /// Gives other numbers to the messages of the user.
    pub(crate) fn renumber(&mut self, mut other: impl FnMut(u64) -> u64) {
        for item in &mut self.all {
            if let Item::User { id, .. } = item {
                *id = other(*id);
            }
        }
    }

    /// Takes a lost message out of the list, for it to be sent again.
    pub(crate) fn take_lost(&mut self, number: u64) -> Option<(String, protocol::Compose)> {
        let lost = |item: &Item| matches!(item, Item::User { id, state: Sent::Lost, .. } if *id == number);
        let at = self.all.iter().position(lost)?;
        match self.remove(at) {
            Item::User { text, compose, .. } => Some((text, compose)),
            _ => None,
        }
    }

    /// The text of a message.
    pub(crate) fn text(&self, number: u64) -> Option<&str> {
        self.all.iter().find_map(|item| match item {
            Item::User { id, text, .. } if *id == number => Some(text.as_str()),
            _ => None,
        })
    }

    // ---- the model ----

    /// The place of what it said last. A message of the user may stand behind it.
    fn last_said(&self) -> Option<usize> {
        self.all.iter().rposition(|item| matches!(item, Item::Assistant { .. }))
    }

    /// What it says now, while that is not whole.
    fn coming(&mut self) -> Option<(&mut String, &mut bool)> {
        let at = self.last_said().filter(|_| self.reply != Reply::None)?;
        match self.all.get_mut(at) {
            Some(Item::Assistant { text, whole }) if !*whole => Some((text, whole)),
            _ => None,
        }
    }

    /// A piece of a thought came. A reply has one thought here, also if it is told in parts.
    pub(crate) fn think(&mut self, more: &str, now: Option<f64>) {
        let number = self.thought.map(|(number, _)| number);
        let at = number.and_then(|number| self.numbers.binary_search(&number).ok());
        if let Some(Item::Thought { text, live, .. }) = at.and_then(|at| self.all.get_mut(at)) {
            if !std::mem::replace(live, true) {
                text.push_str(BETWEEN);
            }
            text.push_str(more);
            return;
        }
        self.thought = Some((self.next, now));
        self.push(Item::Thought {
            text: more.to_string(),
            live: true,
            took: None,
        });
    }

    /// Something else came, so the thought is over.
    pub(crate) fn thought_ends(&mut self, now: f64) {
        let Some((number, began)) = self.thought else { return };
        let at = self.numbers.binary_search(&number).ok();
        if let Some(Item::Thought { live, took, .. }) = at.and_then(|at| self.all.get_mut(at))
            && std::mem::take(live)
        {
            *took = began.map(|began| (now - began).max(0.0));
        }
    }

    /// Whether the model thinks, and says so in a line of its own.
    pub fn thinks(&self) -> bool {
        let at = self
            .thought
            .and_then(|(number, _)| self.numbers.binary_search(&number).ok());
        at.is_some_and(|at| matches!(self.all[at], Item::Thought { live: true, .. }))
    }

    /// A piece of a reply came.
    pub(crate) fn piece(&mut self, more: &str) {
        let same = self.reply == Reply::Loose;
        match self.coming() {
            Some((text, _)) if same => text.push_str(more),
            _ => {
                let text = more.to_string();
                self.push(Item::Assistant { text, whole: false });
            }
        }
        self.reply = Reply::Loose;
    }

    /// The whole text of a reply came, with pieces before it or without.
    pub(crate) fn whole(&mut self, all: String) {
        if let Some((text, whole)) = self.coming() {
            (*text, *whole) = (all, true);
        } else {
            self.push(Item::Assistant { text: all, whole: true });
        }
        if self.reply == Reply::Counted {
            self.reply = Reply::None;
        }
    }

    /// The provider counted the reply, so it is one.
    pub(crate) fn count(&mut self) {
        self.thought = None;
        if self.reply == Reply::Loose {
            self.reply = Reply::Counted;
        }
    }

    /// The reply broke off, and comes again from its start.
    pub(crate) fn take_back(&mut self) {
        if self.reply == Reply::Loose
            && let Some(at) = self.last_said()
        {
            self.remove(at);
        }
        self.reply = Reply::None;
        if let Some((number, _)) = self.thought.take()
            && let Ok(at) = self.numbers.binary_search(&number)
        {
            self.remove(at);
        }
    }

    pub(crate) fn compacted(&mut self, manual: bool) {
        self.reply = Reply::None;
        self.push(if manual { Item::ManualCompacted } else { Item::Compacted });
    }

    pub(crate) fn begin_turn(&mut self) {
        self.live.clear();
        self.thought = None;
        self.start = self.next;
    }

    /// Keeps what a completed run took, with the answer that it ends in. A partial reply or an
    /// interrupted command has none.
    pub(crate) fn finish_turn(&mut self, seconds: Option<f64>) {
        let start = self.start;
        self.start = self.next;
        let Some(last) = self.all.iter().rposition(|item| {
            !matches!(
                item,
                Item::Thought { .. }
                    | Item::User {
                        state: Sent::Queued | Sent::Lost,
                        ..
                    }
            )
        }) else {
            return;
        };
        let manual = matches!(&self.all[last], Item::ManualCompacted);
        if !manual && !matches!(&self.all[last], Item::Assistant { whole: true, text } if !text.trim().is_empty()) {
            return;
        }
        if !self.live.is_empty() && self.number(last) >= start {
            self.usage.insert(
                self.number(last),
                Measurements {
                    samples: std::mem::take(&mut self.live),
                    seconds,
                },
            );
        }
    }

    // ---- its steps ----

    /// Takes in how a step stands. True when it begins one. A step is known by its number only while
    /// it runs, and none runs beyond its turn, so it cannot be taken for one of another program.
    pub(crate) fn step(&mut self, step: protocol::Step) -> bool {
        self.reply = Reply::None;
        self.thought = None;
        let this =
            |item: &&mut Item| matches!(item, Item::Step { id, state: StepState::Running, .. } if *id == step.id);
        match (step.state, self.all.iter_mut().rev().find(this)) {
            (StepState::Unknown, _) | (StepState::Running, Some(_)) => {}
            (StepState::Running, None) => {
                let runs = |item: &Item| matches!(item, Item::Step { id, state: StepState::Running, .. } if Some(*id) == step.parent);
                let script = self.all.iter().rposition(runs);
                if let Some(script) = script {
                    self.is_called_by(script, step.again);
                }
                self.push(Item::Step {
                    id: step.id,
                    tool: step.tool.unwrap_or_default(),
                    text: step.text.unwrap_or_default(),
                    state: StepState::Running,
                    took: None,
                    output: String::new(),
                    calls: 0,
                    // without its script, nothing tells which call it repeats
                    again: step.again && script.is_some(),
                    changes: Arc::default(),
                    turn: None,
                    about: step.about,
                    plan: step.plan.map(|plan| *plan),
                });
                return true;
            }
            (
                ended,
                Some(Item::Step {
                    state,
                    took,
                    output,
                    changes,
                    turn,
                    ..
                }),
            ) => {
                *state = ended;
                *took = step.took;
                *output = step.output.unwrap_or_default();
                *changes = files(&step.diff.unwrap_or_default());
                *turn = step.turn;
            }
            _ => {} // the end of nothing
        }
        false
    }

    /// The number of the item of a step that runs, by the number that its program gave it.
    pub(crate) fn number_of(&self, step: u64) -> Option<u64> {
        let runs = |item: &Item| matches!(item, Item::Step { id, state: StepState::Running, .. } if *id == step);
        self.all.iter().rposition(runs).map(|at| self.numbers[at])
    }

    /// The items with the numbers from `first` to the one before `end`.
    pub(crate) fn between(&self, first: u64, end: u64) -> &[Item] {
        let at = |number: u64| self.numbers.partition_point(|this| *this < number);
        self.all.get(at(first)..at(end)).unwrap_or_default()
    }

    /// What a step is for, in the words of the model. A call of a script has those of the script.
    pub(crate) fn purpose(&self, n: usize) -> Option<&str> {
        fn about(item: &Item) -> Option<&str> {
            match item {
                Item::Step { about, .. } => about.as_deref(),
                _ => None,
            }
        }
        about(&self.all[n]).or_else(|| self.script(n).and_then(about))
    }

    /// What the latest step that runs is for, or its text when the model did not say.
    pub(crate) fn running(&self) -> Option<&str> {
        self.all.iter().enumerate().rev().find_map(|(n, item)| match item {
            Item::Step {
                text,
                state: StepState::Running,
                ..
            } => Some(self.purpose(n).unwrap_or(text)),
            _ => None,
        })
    }

    /// Where the turn begins that goes on now, or the next one.
    pub(crate) fn turn(&self) -> usize {
        self.numbers.partition_point(|number| *number < self.start)
    }

    /// Only an acknowledged interruption can stop unfinished steps. A lost
    /// connection leaves their outcomes unknown. Explicit results always win.
    pub(crate) fn rest(&mut self, interrupted: bool, now: f64) {
        self.reply = Reply::None;
        self.thought_ends(now);
        self.thought = None;
        for item in &mut self.all {
            if let Item::Step { state, .. } = item
                && *state == StepState::Running
            {
                *state = if interrupted {
                    StepState::Stopped
                } else {
                    StepState::Unknown
                };
            }
        }
    }

    // ---- what waja has kept ----

    /// Which of `last` are not in what `waja` has kept. They are the last messages that a turn took,
    /// in their order, and nothing came behind them: what was kept of them stands at the very end,
    /// with nothing but messages around it. If somebody else went on with the chat since, it stands
    /// further up, and is told from what was said before by how often it is there.
    pub(crate) fn not_kept(&self, told: &[protocol::Item], last: &[u64]) -> Vec<u64> {
        let last: Vec<(u64, &str)> = last.iter().filter_map(|id| Some((*id, self.text(*id)?))).collect();
        let mut told_end: Vec<&str> = told.iter().rev().map_while(said).collect();
        told_end.reverse();
        let told_end = told_end.join(BETWEEN);
        // the same may have been said before, and be there for that
        let is_last = |item: &&Item| matches!(item, Item::User { id, .. } if last.iter().any(|(this, _)| this == id));
        let here_end = self
            .all
            .iter()
            .rev()
            .take_while(|item| matches!(item, Item::User { .. }));
        let mut before: Vec<&str> = here_end.filter(|item| !is_last(item)).filter_map(read).collect();
        before.reverse();
        let before = before.join(BETWEEN);
        let stands_there = |count: &usize| {
            let wanted: Vec<&str> = last[..*count].iter().map(|(_, text)| *text).collect();
            let wanted = wanted.join(BETWEEN);
            let all = format!("{before}{BETWEEN}{wanted}");
            ends_with(&told_end, &all) || (ends_with(&told_end, &wanted) && !ends_with(&before, &wanted))
        };
        let count = (1..=last.len()).rev().find(stands_there).unwrap_or(0);

        let rest: Vec<u64> = last[count..].iter().map(|(id, _)| *id).collect();
        self.not_there(told, &rest)
    }

    /// Which of these messages are nowhere in what `waja` has kept. The same may have been said at
    /// another time: a message is there when its text is there more often than the others tell.
    pub(crate) fn not_there(&self, told: &[protocol::Item], numbers: &[u64]) -> Vec<u64> {
        let others = self.all.iter().filter(|item| match item {
            Item::User { id, .. } => !numbers.contains(id),
            _ => false,
        });
        let others: Vec<&str> = others.filter_map(read).collect();
        let mut found: Vec<&str> = vec![];
        let mut lost = vec![];
        for number in numbers {
            let Some(text) = self.text(*number) else { continue };
            let told = told.iter().filter_map(said).filter(|all| holds(all, text)).count();
            let here = others.iter().chain(&found).filter(|all| holds(all, text)).count();
            if told > here {
                found.push(text);
            } else {
                lost.push(*number);
            }
        }
        lost
    }

    /// Takes what `waja` has kept in place of the list. It knows nothing of the lost messages and of
    /// those in `waiting`, which were not sent yet: they stay, at the end. And it may have made a
    /// long conversation shorter: what the user said there stays, ahead of the rest.
    /// Gives the teams that were kept, the earliest first.
    pub(crate) fn replace(&mut self, told: Vec<protocol::Item>, waiting: &[u64], way: &mut Way) -> Vec<Run> {
        let stays = |item: &Item| match item {
            Item::User { id, state, .. } => *state == Sent::Lost || waiting.contains(id),
            _ => false,
        };
        let gone =
            |item: &Item| read(item).is_some_and(|text| !told.iter().filter_map(said).any(|all| holds(all, text)));
        let here = std::mem::take(&mut self.all);
        self.numbers.clear();
        self.scripts.clear();
        let threads = std::mem::take(&mut self.threads);
        let (end, rest): (Vec<Item>, Vec<Item>) = here.into_iter().partition(stays);
        let rest: Vec<Item> = rest.into_iter().filter(gone).collect();
        self.usage.clear();
        self.begin_turn();
        let mut teams = vec![];
        for item in rest {
            self.push(item);
        }
        for mut item in told {
            // Older transcripts have no timings. Use message boundaries and
            // display an untimed disclosure rather than guessing the duration.
            if matches!(item, protocol::Item::User { .. } | protocol::Item::Heard { .. }) {
                self.finish_turn(None);
            }
            let elapsed = match &mut item {
                protocol::Item::ManualCompacted { samples } => {
                    self.live = std::mem::take(samples);
                    None
                }
                protocol::Item::Assistant { worked_ms, samples, .. } => {
                    self.live = std::mem::take(samples);
                    *worked_ms
                }
                _ => None,
            };
            if let protocol::Item::Team { limit, members } = item {
                let first = self.next;
                members.iter().for_each(|member| self.push(hired(member)));
                let numbers: Vec<u64> = (first..self.next).collect();
                teams.push(Run::kept(limit, members, &numbers));
                continue;
            }
            if let protocol::Item::Thread(thread) = item {
                self.stands_behind(self.all.len().checked_sub(1), thread);
                continue;
            }
            let calls = match &mut item {
                protocol::Item::Step { calls, .. } => std::mem::take(calls),
                _ => vec![],
            };
            self.push(kept(item, way));
            let script = self.all.len() - 1;
            for call in calls {
                self.is_called_by(script, call.again);
                self.push(kept_step(call));
            }
            if elapsed.is_some() || !self.live.is_empty() {
                self.finish_turn(elapsed.map(|ms| ms as f64 / 1000.));
            }
        }
        self.finish_turn(None);
        // one may have begun since `waja` looked
        for thread in threads.into_values().flatten() {
            if !self.all_threads().any(|told| told.chat == thread.chat) {
                self.stands_behind(self.all.len().checked_sub(1), thread);
            }
        }
        for item in end {
            self.push(item);
        }
        teams
    }
}

/// The step of a member of a team, as it was shown while it worked.
fn hired(member: &protocol::Member) -> Item {
    /// So much of its task the line of a step tells.
    const TASK: usize = 80;
    let mut task: String = member.task.split_whitespace().collect::<Vec<_>>().join(" ");
    if let Some((cut, _)) = task.char_indices().nth(TASK) {
        task.truncate(cut);
        task.push('…');
    }
    let mut step = kept_step(protocol::Call {
        tool: "delegate".into(),
        text: format!("L{} · {} · {task}", member.depth, member.role),
        output: member.output.clone(),
        state: member.state,
        again: false,
        diff: String::new(),
        turn: String::new(),
    });
    if let Item::Step { took, .. } = &mut step {
        *took = member.took;
    }
    step
}

/// A message of the user, as `waja` has kept it.
fn said(item: &protocol::Item) -> Option<&str> {
    match item {
        protocol::Item::User { text } => Some(text),
        _ => None,
    }
}

/// A message of the user that a turn took.
fn read(item: &Item) -> Option<&str> {
    match item {
        Item::User {
            text,
            state: Sent::Read,
            ..
        } => Some(text),
        _ => None,
    }
}

/// Whether a message is in a text that `waja` made of one or more.
fn holds(all: &str, message: &str) -> bool {
    format!("{BETWEEN}{all}{BETWEEN}").contains(&format!("{BETWEEN}{message}{BETWEEN}"))
}

/// Whether the messages in `all` end with those in `last`.
fn ends_with(all: &str, last: &str) -> bool {
    let rest = all.strip_suffix(last);
    rest.is_some_and(|rest| rest.is_empty() || rest.ends_with(BETWEEN))
}

// Old transcripts only contain tool output. Limit this display hint to exact
// legacy terminal decisions. Never override a recorded state or a live event.
fn historical_state(state: StepState, tool: &str, output: &str) -> StepState {
    if state != StepState::Unknown || tool != "terminal" {
        return state;
    }
    let reason = output
        .strip_prefix("Auto skipped this call. Nothing ran. ")
        .and_then(|rest| {
            rest.strip_suffix(
                " Continue the allowed parts of the task. Do not retry the blocked operation or wait for approval.",
            )
        });
    match reason {
        Some(
            "The operation is outside the allowed working directories."
            | "This could expose credentials or environment values."
            | "This could expose credentials or environment values. Use env_status with one exact variable name if only presence matters."
            | "Destructive, privileged and publishing actions require explicit review."
            | "Interactive input requires explicit review.",
        ) => StepState::Blocked,
        Some(
            "The action could not be confirmed as low risk and in scope for this request."
            | "The command could not be safely inspected. Keep independent checks in separate calls. Submit one change at a time and verify it in another call.",
        ) => StepState::Skipped,
        _ => StepState::Unknown,
    }
}

fn kept(item: protocol::Item, way: &mut Way) -> Item {
    match item {
        protocol::Item::Compacted => Item::Compacted,
        protocol::Item::ManualCompacted { .. } => Item::ManualCompacted,
        protocol::Item::User { text } => Item::User {
            id: way.number(),
            compose: Default::default(),
            text,
            state: Sent::Read,
        },
        protocol::Item::Thought { text, took } => Item::Thought {
            text,
            live: false,
            took,
        },
        protocol::Item::Assistant { text, .. } => Item::Assistant { text, whole: true },
        protocol::Item::Heard { from, text } => Item::Heard { from, text },
        protocol::Item::Thread(_) | protocol::Item::Team { .. } => {
            unreachable!("they are no item of their own")
        }
        protocol::Item::Step {
            tool,
            text,
            output,
            state,
            diff,
            turn,
            about: purpose,
            plan: given,
            ..
        } => {
            let call = protocol::Call {
                tool,
                text,
                output,
                state,
                again: false,
                diff,
                turn,
            };
            let mut step = kept_step(call);
            if let Item::Step { about, plan, .. } = &mut step {
                (*about, *plan) = (purpose, given);
            }
            step
        }
    }
}

fn kept_step(step: protocol::Call) -> Item {
    Item::Step {
        id: 0,
        state: historical_state(step.state, &step.tool, &step.output),
        tool: step.tool,
        text: step.text,
        took: None,
        output: step.output,
        calls: 0,
        again: step.again,
        changes: files(&step.diff),
        turn: Some(step.turn).filter(|turn| !turn.is_empty()),
        about: None,
        plan: None,
    }
}

/// The files that a patch is about.
fn files(patch: &str) -> Arc<[FileDiff]> {
    diff::parse(patch).into()
}
