//! What a group of steps did, in one line. What was done is muted and what it was done to is not,
//! so the eye finds the things. Different work stands side by side, each with a verb of its own:
//! "Made 2 edits · Ran 2 commands · Read 3 files".
//!
//! Adapted from the labels of opencode's desktop app (MIT, Copyright (c) 2026 Anomaly).

use std::collections::BTreeSet;

use super::activity::poll;
use super::{Chat, El, Ground, Item, StepState, look, waits};
use crate::{language::Language, words};

pub(super) struct Label {
    pub text: String,
    /// Where the words stand that are not muted.
    things: Vec<(usize, usize)>,
}

impl Label {
    fn new(before: &str, thing: &str, after: &str) -> Label {
        let start = before.len();
        Label {
            text: format!("{before}{thing}{after}"),
            things: vec![(start, start + thing.len())],
        }
    }

    /// The number is the thing, with all that follows it.
    pub fn counted(text: String) -> Label {
        let start = text.find(|c: char| c.is_ascii_digit()).unwrap_or(text.len());
        Label {
            things: vec![(start, text.len())],
            text,
        }
    }

    fn and(mut self, next: Label) -> Label {
        self.text.push_str(" · ");
        let start = self.text.len();
        self.text.push_str(&next.text);
        self.things
            .extend(next.things.into_iter().map(|(from, to)| (from + start, to + start)));
        self
    }

    pub fn draw(&self, on: &Ground) -> El {
        let spans = self
            .things
            .iter()
            .filter(|(from, to)| from < to)
            .map(|&(from, to)| rune::Span::new(from, to).color(on.ink))
            .collect();
        rune::rich(self.text.clone(), spans)
            .font(look::SMALL)
            .color(on.mute)
            .shrink()
            .truncate()
    }
}

/// What a tool does, in the order in which it matters to who reads the line.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Work {
    Edit,
    Run,
    Read,
    Search,
    Page,
    Other,
}

impl Work {
    const ALL: [Work; 6] = [Work::Edit, Work::Run, Work::Read, Work::Search, Work::Page, Work::Other];

    fn of(tool: &str) -> Work {
        match tool {
            "write" | "edit" | "patch" => Work::Edit,
            "terminal" => Work::Run,
            "read" => Work::Read,
            "glob" | "grep" | "websearch" | "session_search" => Work::Search,
            "fetch" => Work::Page,
            _ => Work::Other,
        }
    }

    /// `n` is how many files were read, and how many calls there were of everything else: a call does
    /// not tell its file apart from the text for it.
    fn label(self, lang: Language, n: usize, running: bool) -> Label {
        let s = if n == 1 { "" } else { "s" };
        Label::counted(match (self, lang.english(), running) {
            (Work::Edit, true, false) => format!("Made {n} edit{s}"),
            (Work::Edit, true, true) => format!("Making {n} edit{s}"),
            (Work::Edit, false, false) => format!("แก้ไฟล์ {n} ครั้ง"),
            (Work::Edit, false, true) => format!("กำลังแก้ไฟล์ {n} ครั้ง"),
            (Work::Run, _, false) => lang.commands(n),
            (Work::Run, true, true) => format!("Running {n} command{s}"),
            (Work::Run, false, true) => format!("กำลังรัน {n} คำสั่ง"),
            (Work::Read, true, false) => format!("Read {n} file{s}"),
            (Work::Read, true, true) => format!("Reading {n} file{s}"),
            (Work::Read, false, false) => format!("อ่าน {n} ไฟล์"),
            (Work::Read, false, true) => format!("กำลังอ่าน {n} ไฟล์"),
            (Work::Search, true, false) => format!("Searched {n} time{s}"),
            (Work::Search, true, true) => format!("Searching {n} time{s}"),
            (Work::Search, false, false) => format!("ค้นหา {n} ครั้ง"),
            (Work::Search, false, true) => format!("กำลังค้นหา {n} ครั้ง"),
            (Work::Page, true, false) => format!("Opened {n} page{s}"),
            (Work::Page, true, true) => format!("Opening {n} page{s}"),
            (Work::Page, false, false) => format!("เปิดเว็บ {n} หน้า"),
            (Work::Page, false, true) => format!("กำลังเปิดเว็บ {n} หน้า"),
            (Work::Other, true, false) => format!("Used {n} other tool{s}"),
            (Work::Other, true, true) => format!("Using {n} other tool{s}"),
            (Work::Other, false, false) => format!("ใช้เครื่องมืออื่น {n} ครั้ง"),
            (Work::Other, false, true) => format!("กำลังใช้เครื่องมืออื่น {n} ครั้ง"),
        })
    }
}

/// Different work side by side. `None` if none of it is known by its tool.
fn mixed(lang: Language, steps: &[Item]) -> Option<Label> {
    let calls = || {
        steps.iter().filter(|step| !poll(step)).filter_map(|step| match step {
            Item::Step { tool, text, state, .. } => Some((Work::of(tool), text, *state == StepState::Running)),
            _ => None,
        })
    };
    if calls().all(|(work, ..)| work == Work::Other) {
        return None;
    }
    Work::ALL
        .into_iter()
        .filter_map(|which| {
            let own = || calls().filter(|(work, ..)| *work == which);
            let n = if which == Work::Read {
                own().map(|(_, text, _)| text).collect::<BTreeSet<_>>().len()
            } else {
                own().count()
            };
            let running = own().any(|(.., running)| running);
            (n > 0).then(|| which.label(lang, n, running))
        })
        .reduce(Label::and)
}

// Describe only a simple, recognisable command. Do not echo arbitrary shell
// text, flags, secrets or tool output into the collapsed timeline.
fn operation(command: &str, lang: Language, running: bool) -> Option<Label> {
    if command.len() > 512 || command.contains(['|', '&', ';', '\n', '>', '<', '$', '`']) {
        return None;
    }
    let mut parts = command.split_whitespace();
    let program = parts.next()?.rsplit('/').next()?;
    let second = parts.next().unwrap_or_default();
    let ([active, finished, thing], thai) = match (program, second) {
        ("cat" | "head" | "tail" | "less", _) => (["Reading", "Read", "files"], ["อ่าน", "ไฟล์"]),
        ("rg" | "grep" | "find" | "fd", _) => (["Searching", "Searched", "files"], ["ค้นหา", "ไฟล์"]),
        ("pwd" | "ls" | "tree", _) => (["Inspecting", "Inspected", "folder"], ["ตรวจ", "โฟลเดอร์"]),
        ("git", "status") => (["Checking", "Checked", "Git status"], ["ตรวจ", "สถานะ Git"]),
        ("git", "diff") => (["Reviewing", "Reviewed", "changes"], ["ตรวจ", "การเปลี่ยนแปลง"]),
        ("cargo" | "npm" | "pnpm" | "go" | "yarn", "test") | ("pytest", _) => {
            (["Running", "Ran", "tests"], ["ทดสอบ", ""])
        }
        ("cargo" | "go" | "yarn" | "pnpm", "build") | ("make" | "xcodebuild", _) => {
            (["Building", "Built", "project"], ["บิลด์", "โปรเจกต์"])
        }
        ("cargo", "check" | "clippy" | "fmt") => (["Checking", "Checked", "Rust project"], ["ตรวจ", "โปรเจกต์ Rust"]),
        _ => return None,
    };
    let named = matches!(program, "cat" | "head" | "tail")
        && parts.next().is_none()
        && second.len() <= 80
        && second.starts_with(char::is_alphanumeric)
        && second.chars().all(|c| c.is_alphanumeric() || "._-".contains(c));
    let done = if running { "" } else { "แล้ว" };
    let begins = if running { "กำลัง" } else { "" };
    Some(if lang.english() {
        let verb = if running { active } else { finished };
        Label::new(&format!("{verb} "), if named { second } else { thing }, "")
    } else if named {
        let done = if running { "" } else { " แล้ว" };
        Label::new(&format!("{begins}อ่าน "), second, done)
    } else {
        Label::new(&format!("{begins}{}", thai[0]), thai[1], done)
    })
}

/// What stands on the head of a group.
pub(super) fn group(lang: Language, chat: &Chat, steps: &[Item]) -> Label {
    if steps.iter().any(|step| waits(chat, step)) {
        return Label::new("", lang.text(words::STEP_WAITS), "");
    }
    let running = steps.iter().any(|step| {
        matches!(
            step,
            Item::Step {
                state: StepState::Running,
                ..
            }
        )
    });
    let tools = steps.iter().filter_map(|item| match item {
        Item::Step { tool, .. } => Some(tool.as_str()),
        _ => None,
    });
    let count = tools.clone().count() - steps.iter().filter(|item| poll(item)).count();
    let all = |which: &[&str]| tools.clone().all(|tool| which.contains(&tool));
    let unconfirmed = steps.iter().any(|step| {
        matches!(
            step,
            Item::Step {
                state: StepState::Skipped | StepState::Blocked | StepState::Stopped | StepState::Unknown,
                ..
            }
        )
    });
    if count == 0 {
        let status = match (lang.english(), running) {
            (true, true) => "Waiting for shell",
            (true, false) => "Shell status",
            (false, true) => "รอผลจาก Shell",
            (false, false) => "สถานะ Shell",
        };
        return Label::new(status, "", "");
    }
    if all(&["browser"]) {
        // A browser call can finish in a single frame. Keep its title until
        // the next activity arrives, without relabelling historical groups.
        let title = steps.iter().rev().find_map(|step| match step {
            Item::Step {
                text,
                state: StepState::Running,
                ..
            } if !text.is_empty() => Some(text.clone()),
            Item::Step {
                text,
                state: StepState::Ok,
                ..
            } if chat.works() && !text.is_empty() && chat.items.last().is_some_and(|last| std::ptr::eq(last, step)) => {
                Some(text.clone())
            }
            _ => None,
        });
        let thing = title.unwrap_or_else(|| lang.steps(count));
        return Label::new(&format!("{} · ", lang.text("เบราว์เซอร์")), &thing, "");
    }
    if all(&["delegate", "delegate_many"]) {
        return match (lang.english(), running) {
            (true, true) => Label::new("Delegating to ", "agents", ""),
            (true, false) => Label::new("", "Agent", " tasks"),
            (false, true) => Label::new("กำลังมอบงานให้", "ทีม", ""),
            (false, false) => Label::new("งานของ", "ทีมเอเจนต์", ""),
        };
    }
    if all(&["terminal"]) {
        if let [
            Item::Step {
                text,
                state: StepState::Running | StepState::Ok,
                ..
            },
        ] = steps
            && let Some(label) = operation(text, lang, running)
        {
            return label;
        }
        if unconfirmed {
            return Label::counted(match (lang.english(), count) {
                (true, 1) => "1 command".into(),
                (true, _) => format!("{count} commands"),
                (false, _) => format!("{count} คำสั่ง"),
            });
        }
        return Work::Run.label(lang, count, running);
    }
    if unconfirmed {
        return Label::counted(if lang.english() {
            lang.steps(count)
        } else {
            format!("{count} ขั้นตอน")
        });
    }
    mixed(lang, steps).unwrap_or_else(|| Label::counted(lang.steps(count)))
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
        }
    }

    fn things(label: &Label) -> Vec<&str> {
        label.things.iter().map(|&(from, to)| &label.text[from..to]).collect()
    }

    #[test]
    fn different_work_has_a_verb_each_in_the_order_that_matters() {
        let steps = [
            step("read", "a.rs", StepState::Ok),
            step("read", "a.rs", StepState::Ok),
            step("read", "b.rs", StepState::Ok),
            step("grep", "fn main", StepState::Ok),
            step("terminal", "cargo test", StepState::Running),
            step("edit", "a.rs old new", StepState::Ok),
            step("todo", "", StepState::Ok),
        ];
        let english = mixed(Language::English, &steps).unwrap();
        assert_eq!(
            english.text,
            "Made 1 edit · Running 1 command · Read 2 files · Searched 1 time · Used 1 other tool"
        );
        assert_eq!(
            things(&english),
            ["1 edit", "1 command", "2 files", "1 time", "1 other tool"]
        );
        let thai = mixed(Language::Thai, &steps[..4]).unwrap();
        assert_eq!(thai.text, "อ่าน 2 ไฟล์ · ค้นหา 1 ครั้ง");
        assert_eq!(things(&thai), ["2 ไฟล์", "1 ครั้ง"]);
    }

    #[test]
    fn a_group_never_repeats_what_a_tool_was_given() {
        let steps = [
            step("write", "notes.txt the secret text", StepState::Ok),
            step("fetch", "https://example.com/?key=secret", StepState::Ok),
        ];
        for lang in [Language::Thai, Language::English] {
            assert!(!mixed(lang, &steps).unwrap().text.contains("secret"));
        }
    }

    #[test]
    fn tools_that_are_not_known_are_only_counted() {
        assert!(mixed(Language::English, &[step("abacus", "1 1", StepState::Ok)]).is_none());
    }

    #[test]
    fn a_simple_command_is_told_by_what_it_did_to_what() {
        let label = |command, lang, running| {
            let label = operation(command, lang, running).unwrap();
            let thing = things(&label).join("");
            (label.text, thing)
        };
        let both = |text: &str, thing: &str| (text.to_string(), thing.to_string());
        assert_eq!(
            label("cat a.txt", Language::English, false),
            both("Read a.txt", "a.txt")
        );
        assert_eq!(
            label("cat a.txt", Language::Thai, false),
            both("อ่าน a.txt แล้ว", "a.txt")
        );
        assert_eq!(
            label("ls src", Language::Thai, true),
            both("กำลังตรวจโฟลเดอร์", "โฟลเดอร์")
        );
        assert_eq!(
            label("git status", Language::English, true),
            both("Checking Git status", "Git status")
        );
        assert!(operation("cat a | sh", Language::English, false).is_none());
    }
}
