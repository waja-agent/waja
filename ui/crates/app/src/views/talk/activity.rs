//! Activity stays in transcript order. A disclosure never replaces the underlying
//! command or its output, and a status comes from tool events, not model prose.
use super::{Chat, El, Ground, Item, Screen, Slot, StepState, el, icons, look, row, small, text, waits};
use crate::{language::Language, words};

fn disclosure(on: &Ground, label: String, open: bool) -> El {
    row()
        .role("button")
        .expanded(open)
        .focusable(true)
        .min_h(32.)
        .max_w_full()
        .items_center()
        .gap(7.)
        .radius(look::radius::ROW)
        .hover_fill(on.touched(on.paper))
        .press_fill(on.pressed(on.paper))
        .child(text(label).font(look::TEXT).color(on.mute).shrink().truncate())
        .child(
            rune::icon(if open { &icons::UNFOLDED } else { &icons::FOLD }, 12.)
                .color(on.mute)
                .a11y_hidden(),
        )
}

pub(super) fn summary(on: &Ground, id: (Slot, u64), items: &[Item], seconds: Option<f64>, open: bool) -> El {
    let lang = on.lang;
    let label = match (lang.english(), seconds) {
        (true, Some(s)) => format!("Worked for {}", lang.took(s)),
        (false, Some(s)) => format!("ใช้เวลา {}", lang.took(s)),
        (true, None) => "Work details".into(),
        (false, None) => "รายละเอียดการทำงาน".into(),
    };
    let button = disclosure(on, label, open)
        .key(format!("work-{}", id.1))
        .on_press(move |s: &mut Screen| {
            if !s.open_activity.remove(&id) {
                s.open_activity.insert(id);
            }
        });
    el().w_full().items_start().child(outcomes(button, on, items, open))
}

// Show counts only on the folded level. When expanded, the children explain
// their own outcomes, so a single blocked call never looks like three.
fn outcomes(mut button: El, on: &Ground, items: &[Item], open: bool) -> El {
    if open {
        return button;
    }
    let count = |which| {
        items
            .iter()
            .filter(|item| matches!(item, Item::Step {state, ..} if *state == which))
            .count()
    };
    button = button.flex_wrap();
    for (state, word, colour) in [
        (StepState::Skipped, words::STEP_SKIPPED, on.mute),
        (StepState::Blocked, words::STEP_BLOCKED, on.blocked()),
    ] {
        let n = count(state);
        if n != 0 {
            button = button.child(small(format!("{} {n}", on.lang.text(word)), colour));
        }
    }
    let failed = count(StepState::Failed);
    let background = count(StepState::Open);
    if failed != 0 {
        button = button.child(small(on.lang.steps_failed(failed), on.bad));
    }
    if background != 0 {
        button = button.child(small(on.lang.steps_open(background), on.mute));
    }
    button
}

// Describe only a simple, recognisable command. Do not echo arbitrary shell
// text, flags, secrets or tool output into the collapsed timeline.
fn operation(command: &str, lang: Language, running: bool) -> Option<String> {
    if command.len() > 512 || command.contains(['|', '&', ';', '\n', '>', '<', '$', '`']) {
        return None;
    }
    let mut parts = command.split_whitespace();
    let program = parts.next()?.rsplit('/').next()?;
    let second = parts.next().unwrap_or_default();
    let (active, finished, thai) = match (program, second) {
        ("cat" | "head" | "tail" | "less", _) => ("Reading files", "Read files", "อ่านไฟล์"),
        ("rg" | "grep" | "find" | "fd", _) => ("Searching files", "Searched files", "ค้นหาไฟล์"),
        ("pwd" | "ls" | "tree", _) => ("Inspecting folder", "Inspected folder", "ตรวจโฟลเดอร์"),
        ("git", "status") => ("Checking Git status", "Checked Git status", "ตรวจสถานะ Git"),
        ("git", "diff") => ("Reviewing changes", "Reviewed changes", "ตรวจการเปลี่ยนแปลง"),
        ("cargo" | "npm" | "pnpm" | "go" | "yarn", "test") | ("pytest", _) => ("Running tests", "Ran tests", "ทดสอบ"),
        ("cargo" | "go" | "yarn" | "pnpm", "build") | ("make" | "xcodebuild", _) => {
            ("Building project", "Built project", "บิลด์โปรเจกต์")
        }
        ("cargo", "check" | "clippy" | "fmt") => ("Checking Rust project", "Checked Rust project", "ตรวจโปรเจกต์ Rust"),
        _ => return None,
    };
    let label = match (lang.english(), running) {
        (true, true) => active.to_owned(),
        (true, false) => finished.to_owned(),
        (false, true) => format!("กำลัง{thai}"),
        (false, false) => format!("{thai}แล้ว"),
    };
    if matches!(program, "cat" | "head" | "tail")
        && parts.next().is_none()
        && second.len() <= 80
        && second.starts_with(char::is_alphanumeric)
        && second.chars().all(|c| c.is_alphanumeric() || "._-".contains(c))
    {
        return Some(match (lang.english(), running) {
            (true, true) => format!("Reading {second}"),
            (true, false) => format!("Read {second}"),
            (false, true) => format!("กำลังอ่าน {second}"),
            (false, false) => format!("อ่าน {second} แล้ว"),
        });
    }
    Some(label)
}

pub(super) fn fold(on: &Ground, chat: &Chat, first: u64, steps: &[Item], open: bool) -> El {
    let lang = on.lang;
    let id = (chat.slot, first);
    let waiting = steps.iter().any(|step| waits(chat, step));
    let running = steps.iter().any(|step| {
        matches!(
            step,
            Item::Step {
                state: StepState::Running,
                ..
            }
        ) && !waits(chat, step)
    });
    let shell = steps
        .iter()
        .all(|item| matches!(item, Item::Step { tool, .. } if tool == "terminal"));
    let team = steps
        .iter()
        .all(|item| matches!(item, Item::Step {tool, ..} if matches!(tool.as_str(), "delegate" | "delegate_many")));
    let disk = steps
        .iter()
        .all(|item| matches!(item, Item::Step {tool, ..} if tool == "disk_usage"));
    let unconfirmed = steps.iter().any(|step| {
        matches!(
            step,
            Item::Step {
                state: StepState::Skipped | StepState::Blocked | StepState::Unknown,
                ..
            }
        )
    });
    let label = if waiting {
        lang.text(words::STEP_WAITS).into()
    } else if disk {
        lang.text(if running {
            words::CHECKING_DISK_USAGE
        } else {
            words::DISK_USAGE
        })
        .into()
    } else if team {
        match (lang.english(), running) {
            (true, true) => "Delegating to agents",
            (true, false) => "Agent tasks",
            (false, true) => "กำลังมอบงานให้ทีม",
            (false, false) => "งานของทีมเอเจนต์",
        }
        .into()
    } else if shell {
        let count = steps.len();
        let detail = match steps {
            [
                Item::Step {
                    text,
                    state: StepState::Running | StepState::Ok,
                    ..
                },
            ] => operation(text, lang, running),
            _ => None,
        };
        detail.unwrap_or_else(|| match (lang.english(), running) {
            (true, _) if unconfirmed && count == 1 => "1 command".into(),
            (true, _) if unconfirmed => format!("{count} commands"),
            (false, _) if unconfirmed => format!("{count} คำสั่ง"),
            (true, true) if count == 1 => "Running 1 command".into(),
            (true, true) => format!("Running {count} commands"),
            (false, true) => format!("กำลังรัน {count} คำสั่ง"),
            _ => lang.commands(count),
        })
    } else if unconfirmed && !lang.english() {
        format!("{} ขั้นตอน", steps.len())
    } else {
        lang.steps(steps.len())
    };
    let icon = if waiting {
        &icons::SHIELD
    } else if team {
        &icons::BOT
    } else if shell {
        &icons::RUN
    } else if disk {
        &icons::METER
    } else {
        &icons::GRID
    };
    let button = row()
        .key(format!("tools-{first}"))
        .role("button")
        .expanded(open)
        .focusable(true)
        .min_h(32.)
        .max_w_full()
        .items_center()
        .gap(8.)
        .radius(look::radius::ROW)
        .hover_fill(on.touched(on.paper))
        .press_fill(on.pressed(on.paper))
        .on_press(move |s: &mut Screen| {
            if !s.unfolded.remove(&id) {
                s.unfolded.insert(id);
            }
        })
        .child(rune::icon(icon, 16.).color(on.mute).a11y_hidden())
        .child(
            text(label)
                .font(look::TEXT)
                .color(if waiting { on.ink } else { on.mute })
                .shrink()
                .truncate(),
        )
        .children((waiting && running).then(|| small(lang.text(words::STEP_RUNS), on.mute)))
        .children(open.then(|| rune::icon(&icons::UNFOLDED, 12.).color(on.mute).a11y_hidden()));
    el().w_full().items_start().child(outcomes(button, on, steps, open))
}
