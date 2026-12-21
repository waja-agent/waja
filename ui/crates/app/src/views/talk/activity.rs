//! Activity stays in transcript order. A disclosure never replaces the underlying
//! command or its output, and a status comes from tool events, not model prose.
use super::{Chat, El, Ground, Item, Screen, Slot, StepState, el, icons, look, row, small, text, waits};
use crate::{chat::Items, language::Language, words};

// A terminal can return control to the model many times during one command.
// Only recognise the terminal's own titles and trailers. This affects the
// summary, never the recorded result or the details of a call.
fn poll(item: &Item) -> bool {
    matches!(item, Item::Step { tool, text, output, .. }
        if tool == "terminal" && (text.strip_prefix("Waiting for session ").is_some_and(|id| id.parse::<i64>().is_ok())
            || output.ends_with("\n[Waited for the previous command. It was not started again.]")))
}

pub(super) fn foreground(output: &str) -> bool {
    output.lines().next_back().is_some_and(|last| {
        last.strip_prefix("[To wait without restarting this command, call terminal with {\"session\":")
            .and_then(|s| s.strip_suffix("} only.]"))
            .is_some_and(|id| id.parse::<i64>().is_ok())
    })
}

/// Leave the introduction and final answer in the chat. Fold an update only
/// once another tool actually follows it, never while an answer is streaming.
/// On long jobs let the next real update after a batch stand on its own.
pub(super) fn group_end(items: &Items, start: usize, limit: usize) -> usize {
    const BATCH: usize = 8;
    let mut n = start;
    let mut commands = 0;
    while n < limit {
        if n != start && items.activity(items.number(n)).is_some() {
            break;
        }
        match &items[n] {
            Item::Step { .. } => commands += usize::from(!poll(&items[n])),
            Item::Assistant { whole: true, .. }
                if n + 1 < limit
                    && matches!(items[n + 1], Item::Step { .. })
                    && !items.usage.contains_key(&items.number(n))
                    && items.activity(items.number(n + 1)).is_none()
                    && (commands < BATCH || poll(&items[n + 1])) => {}
            _ => break,
        }
        n += 1;
    }
    n
}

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
        (StepState::Partial, words::STEP_PARTIAL, on.partial()),
        (StepState::Skipped, words::STEP_SKIPPED, on.mute),
        (StepState::Blocked, words::STEP_BLOCKED, on.blocked()),
        (StepState::Stopped, words::STEP_STOPPED, on.mute),
    ] {
        let n = count(state);
        if n != 0 {
            button = button.child(small(format!("{} {n}", on.lang.text(word)), colour));
        }
    }
    let failed = count(StepState::Failed);
    let background = items
        .iter()
        .filter(|item| {
            matches!(item, Item::Step { state: StepState::Open, tool, output, .. }
            if tool != "terminal" || (!foreground(output) && !poll(item)))
        })
        .count();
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
    let tools = steps.iter().filter_map(|item| match item {
        Item::Step { tool, .. } => Some(tool.as_str()),
        _ => None,
    });
    let browser = tools.clone().all(|tool| tool == "browser");
    let shell = tools.clone().all(|tool| tool == "terminal");
    let team = tools.clone().all(|tool| matches!(tool, "delegate" | "delegate_many"));
    let count = tools.count() - steps.iter().filter(|item| poll(item)).count();
    let unconfirmed = steps.iter().any(|step| {
        matches!(
            step,
            Item::Step {
                state: StepState::Skipped | StepState::Blocked | StepState::Stopped | StepState::Unknown,
                ..
            }
        )
    });
    let label = if waiting {
        lang.text(words::STEP_WAITS).into()
    } else if count == 0 {
        match (lang.english(), running) {
            (true, true) => "Waiting for shell",
            (true, false) => "Shell status",
            (false, true) => "รอผลจาก Shell",
            (false, false) => "สถานะ Shell",
        }
        .into()
    } else if browser {
        // A browser call can finish in a single frame. Keep its title until
        // the next activity arrives, without relabelling historical groups.
        let title = steps.iter().rev().find_map(|step| match step {
            Item::Step {
                text,
                state: StepState::Running,
                ..
            } if !text.is_empty() => Some(text),
            Item::Step {
                text,
                state: StepState::Ok,
                ..
            } if chat.works() && !text.is_empty() && chat.items.last().is_some_and(|last| std::ptr::eq(last, step)) => {
                Some(text)
            }
            _ => None,
        });
        if let Some(title) = title {
            format!("{} · {title}", lang.text("เบราว์เซอร์"))
        } else {
            format!("{} · {}", lang.text("เบราว์เซอร์"), lang.steps(count))
        }
    } else if team {
        match (lang.english(), running) {
            (true, true) => "Delegating to agents",
            (true, false) => "Agent tasks",
            (false, true) => "กำลังมอบงานให้ทีม",
            (false, false) => "งานของทีมเอเจนต์",
        }
        .into()
    } else if shell {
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
        format!("{count} ขั้นตอน")
    } else {
        lang.steps(count)
    };
    let icon = if waiting {
        &icons::SHIELD
    } else if browser {
        &icons::WORLD
    } else if team {
        &icons::BOT
    } else if shell {
        &icons::RUN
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
        .child(
            rune::icon(if open { &icons::UNFOLDED } else { &icons::FOLD }, 12.)
                .color(on.mute)
                .a11y_hidden(),
        );
    el().w_full().items_start().child(outcomes(button, on, steps, open))
}
