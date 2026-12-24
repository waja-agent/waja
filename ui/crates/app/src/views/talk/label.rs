//! What a group of steps did, in one line. A call that the model told the purpose of is told by that:
//! "Count the lines of each log · 2 more steps". Different work stands side by side, each with a verb of
//! its own: "Edited a.rs, b.rs +12 -3 · Ran 2 commands · Read 3 files, 1 search". All of it is muted, so
//! the eye finds what the model says between the lines. In a narrow window a purpose may take two of them.
//!
//! Adapted from the labels of opencode's desktop app (MIT, Copyright (c) 2026 Anomaly).

use std::ops::Range;

use rune::{El, row, text};

use super::activity::{foreground, poll};
use super::{Chat, Ground, Item, StepState, look, script, waits};
use crate::{language::Language, words};

/// The room beside a dot, and between a verb and what it was done to.
const BESIDE: f32 = 6.0;
/// The most files that are named. More are counted.
const NAMED: usize = 2;

/// What was done with one verb.
struct Part {
    verb: &'static str,
    things: Vec<String>,
    /// How many lines came and went, if that is known. They stand behind the things.
    lines: (usize, usize),
}

impl Part {
    fn new(verb: &'static str, things: Vec<String>) -> Part {
        let lines = (0, 0);
        Part { verb, things, lines }
    }

    fn counts(&self) -> impl Iterator<Item = (bool, String)> {
        let (came, went) = self.lines;
        let counts = [(true, came, '+'), (false, went, '-')];
        let some = counts.into_iter().filter(|(_, count, _)| *count > 0);
        some.map(|(came, count, mark)| (came, format!("{mark}{}", thousands(count))))
    }

    /// A verb alone counts as one thing.
    fn things(&self) -> impl Iterator<Item = &str> {
        let alone = self.things.is_empty().then_some("");
        self.things.iter().map(String::as_str).chain(alone)
    }
}

pub(super) struct Label {
    parts: Vec<Part>,
}

impl Label {
    fn one(thing: impl Into<String>) -> Label {
        Label {
            parts: vec![Part::new("", vec![thing.into()])],
        }
    }

    /// The whole label, as its button is called.
    pub fn text(&self) -> String {
        let part = |part: &Part| {
            let things = part.things.join(", ");
            let counts = part.counts().map(|(_, count)| count);
            let told: Vec<String> = [part.verb.to_string(), things].into_iter().chain(counts).collect();
            told.join(" ").trim().to_string()
        };
        self.parts.iter().map(part).collect::<Vec<_>>().join(" · ")
    }

    /// How many of its things there is `room` for, at least one, and whether that one needs more lines.
    fn fits(&self, room: f32) -> (usize, bool) {
        let wide = |words: &str| rune::text::measure(words, &[], look::UI, None).0;
        let dot = wide("·") + 2.0 * BESIDE;
        // the counts of lines are never left out
        let counts = self.parts.iter().flat_map(Part::counts);
        let room = room - counts.map(|(_, count)| BESIDE + wide(&count)).sum::<f32>();
        let all = self.things();
        let (mut used, mut told) = (0.0, 0);
        for (n, part) in self.parts.iter().enumerate() {
            let verb = if part.verb.is_empty() {
                0.0
            } else {
                wide(part.verb) + BESIDE
            };
            let head = verb + if n > 0 { dot } else { 0.0 };
            for (k, thing) in part.things().enumerate() {
                let next = used + if k > 0 { wide(", ") } else { head } + wide(thing);
                let left = all - told - 1;
                let behind = if left > 0 { dot + wide(&format!("+{left}")) } else { 0.0 };
                if next + behind > room {
                    return (told.max(1), told == 0);
                }
                (used, told) = (next, told + 1);
            }
        }
        (all, false)
    }

    fn things(&self) -> usize {
        self.parts.iter().map(|part| part.things().count()).sum()
    }

    /// As much of it as there is `room` for. What is left out is counted.
    pub fn draw(&self, on: &Ground, room: f32) -> El {
        let told = |says: &str, colour| text(says.to_string()).font(look::UI).color(colour);
        let word = |says: &str| told(says, on.mute).group_color(on.ink);
        let dot = || told("·", on.mute).px(BESIDE);
        let (fits, long) = self.fits(room);
        let mut left = fits;
        let mut line = row().items_center().shrink().min_w(0.0);
        for (n, part) in self.parts.iter().enumerate() {
            if left == 0 {
                break;
            }
            line = line.children((n > 0).then(dot));
            if !part.verb.is_empty() {
                line = line.child(word(part.verb).pr(BESIDE));
            }
            let shown = part.things().count().min(left);
            for (k, thing) in part.things().enumerate().take(shown) {
                // the comma belongs to the word before it, also for who has the words read out
                let comma = if k + 1 < shown { ", " } else { "" };
                let thing = word(&format!("{thing}{comma}"));
                // nothing else tells the whole of it, so it is not cut
                let thing = if long {
                    thing.wrap().shrink().min_w(0.0).py(6.0)
                } else {
                    thing
                };
                line = line.child(thing);
            }
            line = line.children(part.counts().map(|(came, count)| {
                let ink = if came { on.good } else { on.bad };
                told(&count, ink).pl(BESIDE)
            }));
            left -= shown;
        }
        let more = self.things() - fits;
        if more > 0 {
            line = line.child(dot()).child(word(&format!("+{more}")));
        }
        line
    }
}

/// A number with a comma between its thousands.
pub(super) fn thousands(n: usize) -> String {
    let digits = n.to_string();
    let mut said = String::with_capacity(digits.len() + digits.len() / 3);
    for (at, digit) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at).is_multiple_of(3) {
            said.push(',');
        }
        said.push(digit);
    }
    said
}

/// The name of what stands at a path.
pub(super) fn file_name(path: &str) -> &str {
    path.trim_end_matches('/').rsplit('/').next().unwrap_or(path)
}

/// What a tool was given, if its text begins with the name of the tool, as `waja` writes it.
fn given<'a>(tool: &str, says: &'a str) -> Option<&'a str> {
    let rest = says.strip_prefix(tool)?.strip_prefix(' ')?.trim();
    (!rest.is_empty()).then_some(rest)
}

/// How often each kind of work was done.
#[derive(Default)]
struct Counts<'a> {
    files: Vec<&'a str>,
    edits: usize,
    /// How many lines came and went.
    lines: (usize, usize),
    /// What was done, where the model said what for. Of that only changed files are counted beside it.
    purposes: Vec<&'a str>,
    commands: usize,
    used: Vec<String>,
    read: Vec<&'a str>,
    searches: usize,
    web_searches: usize,
    pages: usize,
    shells: usize,
    /// Scripts that went wrong, whose calls are counted themselves.
    scripts: usize,
}

/// A step, with what it is for if the model said that.
type Told<'a> = (Option<&'a str>, &'a Item);

impl<'a> Counts<'a> {
    /// `waits` tells of a step whether it still waits for the user.
    fn of(lang: Language, steps: &[Told<'a>], waits: impl Fn(&Item) -> bool) -> Counts<'a> {
        fn add<T: PartialEq>(to: &mut Vec<T>, what: T) {
            if !to.contains(&what) {
                to.push(what);
            }
        }
        let mut n = Counts::default();
        for (purpose, step) in steps.iter().copied().filter(|(_, step)| !poll(step)) {
            let Item::Step {
                tool,
                text,
                state,
                output,
                changes,
                ..
            } = step
            else {
                continue;
            };
            if script::tells_of_its_calls(step) {
                n.scripts += 1;
                continue;
            }
            // nothing of these was done
            if matches!(state, StepState::Blocked | StepState::Skipped) {
                continue;
            }
            let edits = matches!(tool.as_str(), "write" | "edit" | "patch");
            if let Some(purpose) = purpose
                && !waits(step)
            {
                add(&mut n.purposes, purpose);
                let failed = *state == StepState::Failed && changes.is_empty();
                if !edits || failed {
                    continue;
                }
            }
            match tool.as_str() {
                _ if edits => {
                    n.edits += 1;
                    n.lines.0 += changes.iter().map(|change| change.additions()).sum::<usize>();
                    n.lines.1 += changes.iter().map(|change| change.deletions()).sum::<usize>();
                    if let Some(path) = given(tool, text) {
                        add(&mut n.files, path);
                    }
                }
                // it has not begun
                "terminal" if waits(step) => {}
                "terminal" if *state == StepState::Open && !foreground(output) => n.shells += 1,
                "terminal" | "execute" => n.commands += 1,
                "read" => add(&mut n.read, given(tool, text).unwrap_or(text)),
                "glob" | "grep" | "session_search" | script::SEARCH | script::LOAD => n.searches += 1,
                "websearch" => n.web_searches += 1,
                "fetch" => n.pages += 1,
                _ => add(&mut n.used, super::tool_name(lang, tool)),
            }
        }
        n
    }
}

/// So many of a thing, in English by whether there is one.
fn count(lang: Language, n: usize, one: &str, more: &str, thai: [&str; 2]) -> String {
    match (lang.english(), n) {
        (true, 1) => format!("1 {one}"),
        (true, _) => format!("{n} {more}"),
        (false, _) => format!("{}{n} {}", thai[0], thai[1]),
    }
}

/// What stands on the head of a group.
pub(super) fn group(lang: Language, chat: &Chat, steps: Range<usize>) -> Label {
    let shown = steps.filter(|n| !script::is_hidden(&chat.items, *n));
    let steps: Vec<Told> = shown.map(|n| (chat.items.purpose(n), &chat.items[n])).collect();
    of(lang, &steps, |step| waits(chat, step))
}

/// How much a script called.
pub(super) fn calls<'a>(lang: Language, calls: impl Iterator<Item = &'a Item>) -> String {
    let [
        mut all,
        mut reads,
        mut searches,
        mut commands,
        mut models,
        mut agents,
        mut edits,
    ] = [0; 7];
    for call in calls {
        let Item::Step { tool, .. } = call else { continue };
        all += 1;
        match tool.as_str() {
            "read" => reads += 1,
            "glob" | "grep" | script::SEARCH | script::LOAD => searches += 1,
            "terminal" => commands += 1,
            "llm" => models += 1,
            "delegate" | "delegate_many" => agents += 1,
            "write" | "edit" | "patch" | "land" => edits += 1,
            _ => {}
        }
    }
    let told = [
        (reads, "read", "reads", ["อ่าน ", "ครั้ง"]),
        (searches, "search", "searches", ["ค้นหา ", "ครั้ง"]),
        (commands, "command", "commands", ["", "คำสั่ง"]),
        (models, "model call", "model calls", ["เรียกใช้โมเดล ", "ครั้ง"]),
        (agents, "subagent", "subagents", ["เอเจนต์ย่อย ", "ตัว"]),
        (edits, "edited file", "edited files", ["ไฟล์ที่แก้ไข ", "ไฟล์"]),
    ];
    let told: Vec<String> = told
        .into_iter()
        .filter(|(n, ..)| *n > 0)
        .map(|(n, one, more, thai)| count(lang, n, one, more, thai))
        .collect();
    match told.is_empty() {
        true => count(lang, all, "call", "calls", ["เรียก ", "ครั้ง"]),
        false => told.join(", "),
    }
}

fn of(lang: Language, steps: &[Told], waits: impl Fn(&Item) -> bool) -> Label {
    let n = Counts::of(lang, steps, waits);
    let mut parts = Vec::new();
    let mut add = |verb: &str, things: Vec<String>| {
        let verb = match (lang.english(), verb) {
            (true, "edited") => "Edited",
            (true, "ran") => "Ran",
            (true, "used") => "Used",
            (true, "read") => "Read",
            (true, "explored") => "Explored",
            (_, "") => "",
            (true, _) => "Started",
            (false, "edited") => "แก้ไข",
            (false, "ran") => "เรียกใช้",
            (false, "used") => "ใช้",
            (false, "read") => "อ่าน",
            (false, "explored") => "สำรวจ",
            (false, _) => "เริ่มแล้ว",
        };
        parts.push(Part::new(verb, things));
    };
    if n.edits > 0 {
        let files = if n.files.len() > NAMED {
            vec![count(lang, n.files.len(), "file", "files", ["", "ไฟล์"])]
        } else {
            let name = |path: &&str| super::parts::honest(file_name(path));
            n.files.iter().map(name).collect()
        };
        add("edited", files);
    }
    let purposes = n.purposes.len();
    if let Some(last) = n.purposes.last() {
        add("", vec![super::parts::honest(last)]);
        if purposes > 1 {
            add(
                "",
                vec![count(lang, purposes - 1, "more step", "more steps", ["อีก ", "ขั้น"])],
            );
        }
    }
    if n.commands > 0 {
        add("ran", vec![lang.commands(n.commands)]);
    }
    if !n.used.is_empty() {
        add("used", n.used);
    }
    let explored = [
        (n.read.len(), "file", "files", ["", "ไฟล์"]),
        (n.searches, "search", "searches", ["ค้นหา ", "ครั้ง"]),
        (n.web_searches, "web search", "web searches", ["ค้นหาเว็บ ", "ครั้ง"]),
        (n.pages, "page", "pages", ["", "หน้า"]),
    ];
    let explored: Vec<String> = explored
        .into_iter()
        .filter(|(n, ..)| *n > 0)
        .map(|(n, one, more, thai)| count(lang, n, one, more, thai))
        .collect();
    if !explored.is_empty() {
        add(if n.read.is_empty() { "explored" } else { "read" }, explored);
    }
    if n.shells > 0 {
        add(
            "started",
            vec![count(lang, n.shells, "shell", "shells", ["เชลล์ ", "ตัว"])],
        );
    }
    if parts.is_empty() && n.scripts > 0 {
        let things = vec![lang.commands(n.scripts)];
        let verb = if lang.english() {
            "Ran"
        } else {
            "เรียกใช้"
        };
        parts.push(Part::new(verb, things));
    }
    if n.edits > 0
        && let Some(edited) = parts.first_mut()
    {
        edited.lines = n.lines;
    }
    if !parts.is_empty() {
        return Label { parts };
    }
    // Nothing was done that has a verb: the line says what stands below it.
    let of = |only: fn(&Item) -> bool| steps.iter().filter(|(_, step)| only(step)).count();
    if of(|step| matches!(step, Item::Step { .. }) && !poll(step)) == 0 {
        return Label::one(if lang.english() {
            "Shell status"
        } else {
            "สถานะเชลล์"
        });
    }
    // thoughts that came one after the other count as one
    let thought = |step: &Item| matches!(step, Item::Thought { text, .. } if !text.trim().is_empty());
    let first = |n: usize| thought(steps[n].1) && !(n > 0 && thought(steps[n - 1].1));
    match (0..steps.len()).filter(|n| first(*n)).count() {
        0 => Label {
            parts: vec![Part::new(lang.text(words::UPDATES), vec![])],
        },
        n => Label {
            parts: vec![Part::new(
                if lang.english() { "Used" } else { "ใช้" },
                vec![count(lang, n, "Thought", "Thoughts", ["", words::THOUGHT])],
            )],
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step(tool: &str, text: &str, state: StepState) -> Item {
        Item::Step {
            id: 0,
            tool: tool.into(),
            text: text.into(),
            state,
            took: None,
            output: String::new(),
            calls: 0,
            again: false,
            changes: std::sync::Arc::default(),
            turn: None,
            about: None,
            plan: None,
        }
    }

    fn label(lang: Language, steps: &[Item], waits: impl Fn(&Item) -> bool) -> Label {
        of(lang, &steps.iter().map(|step| (None, step)).collect::<Vec<_>>(), waits)
    }

    fn says(lang: Language, steps: &[Item]) -> String {
        label(lang, steps, |_| false).text()
    }

    #[test]
    fn a_script_that_went_wrong_counts_only_when_nothing_else_does() {
        let mut script = step("execute", "execute", StepState::Failed);
        if let Item::Step { calls, .. } = &mut script {
            *calls = 1;
        }
        let read = step("read", "read a.rs", StepState::Ok);
        assert_eq!(says(Language::English, std::slice::from_ref(&script)), "Ran 1 command");
        assert_eq!(says(Language::English, &[script, read]), "Read 1 file");
    }

    #[test]
    fn the_calls_of_a_script_are_counted_by_what_they_are() {
        let steps = [("read", 2), ("grep", 1), ("llm", 1), ("edit", 1), ("mcp", 3)];
        let steps: Vec<Item> = steps
            .into_iter()
            .flat_map(|(tool, times)| vec![step(tool, tool, StepState::Ok); times])
            .collect();
        let told = |lang, steps: &[Item]| calls(lang, steps.iter());
        assert_eq!(
            told(Language::English, &steps),
            "2 reads, 1 search, 1 model call, 1 edited file"
        );
        assert_eq!(told(Language::English, &steps[5..]), "3 calls");
        assert_eq!(told(Language::Thai, &steps[..3]), "อ่าน 2 ครั้ง, ค้นหา 1 ครั้ง");
    }

    #[test]
    fn different_work_has_a_verb_each_in_the_order_that_matters() {
        let steps = [
            step("read", "read a.rs", StepState::Ok),
            step("read", "read a.rs", StepState::Ok),
            step("read", "read src/b.rs", StepState::Ok),
            step("grep", "grep fn main", StepState::Ok),
            step("terminal", "cargo test", StepState::Running),
            step("edit", "edit src/a.rs", StepState::Ok),
            step("write", "write src/a.rs", StepState::Ok),
            step("edit", "edit b.rs", StepState::Ok),
            step("todo", "todo", StepState::Ok),
            step("terminal", "npm start", StepState::Open),
        ];
        assert_eq!(
            says(Language::English, &steps),
            "Edited a.rs, b.rs · Ran 1 command · Used todo · Read 2 files, 1 search · Started 1 shell"
        );
        assert_eq!(
            says(Language::Thai, &steps[..5]),
            "เรียกใช้ 1 คำสั่ง · อ่าน 2 ไฟล์, ค้นหา 1 ครั้ง"
        );
        assert_eq!(says(Language::English, &steps[3..4]), "Explored 1 search");
    }

    #[test]
    fn more_than_two_files_are_counted() {
        let steps = ["a", "b", "c"].map(|name| step("edit", &format!("edit {name}.rs"), StepState::Ok));
        assert_eq!(says(Language::English, &steps), "Edited 3 files");
        assert_eq!(says(Language::Thai, &steps), "แก้ไข 3 ไฟล์");
        assert_eq!(
            says(Language::English, &[step("patch", "patch", StepState::Ok)]),
            "Edited"
        );
    }

    #[test]
    fn a_group_never_repeats_what_a_tool_was_given() {
        let steps = [
            step("write", "notes.txt the secret text", StepState::Ok),
            step("fetch", "https://example.com/?key=secret", StepState::Ok),
            step("terminal", "echo secret", StepState::Ok),
            step("memory", "memory secret", StepState::Ok),
        ];
        for lang in [Language::Thai, Language::English] {
            assert!(!says(lang, &steps).contains("secret"));
        }
    }

    #[test]
    fn what_did_not_run_is_not_told_as_done() {
        let blocked = step("terminal", "rm a", StepState::Blocked);
        let skipped = step("write", "write a.rs", StepState::Skipped);
        let thought = |text: &str| Item::Thought {
            text: text.into(),
            live: false,
            took: None,
        };
        assert_eq!(says(Language::English, std::slice::from_ref(&blocked)), "Updates");
        assert_eq!(says(Language::Thai, &[blocked.clone(), skipped.clone()]), "การอัปเดต");
        let steps = [thought("a"), thought("b"), blocked, thought(" "), skipped];
        assert_eq!(says(Language::English, &steps), "Used 1 Thought");
        assert_eq!(says(Language::Thai, &steps), "ใช้ 1 ความคิด");
    }

    #[test]
    fn a_command_that_waits_for_the_user_has_not_run() {
        let waiting = step("terminal", "rm a", StepState::Running);
        let of = |steps: &[Item]| label(Language::English, steps, |step| *step == waiting).text();
        assert_eq!(of(std::slice::from_ref(&waiting)), "Updates");
        let ran = step("terminal", "ls", StepState::Ok);
        assert_eq!(of(&[ran, waiting.clone()]), "Ran 1 command");
    }

    #[test]
    fn what_has_no_room_is_counted() {
        let steps = [
            step("edit", "edit a.rs", StepState::Ok),
            step("terminal", "ls", StepState::Ok),
            step("read", "read a.rs", StepState::Ok),
        ];
        let label = label(Language::English, &steps, |_| false);
        // however wide the letters are, more room never tells less
        let mut told: Vec<_> = (0..1000).map(|room| label.fits(room as f32)).collect();
        told.dedup();
        assert_eq!(told, [(1, true), (1, false), (2, false), (3, false)]);
    }
}
