use crate::shell::Shell;
use regex_lite::Regex;
use std::sync::LazyLock;
use std::time::Duration;
use tokio::time::Instant;
use waja_util::Cancel;

/// Seconds until control goes back: without any output, without new output, in total, quiet at a question, and
/// as soon as there is something to look at.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Timers {
    pub first: f64,
    pub between: f64,
    pub total: f64,
    pub dialog: f64,
    pub look: f64,
}

/// For a command or input.
pub const RUN: Timers = Timers {
    first: 30.0,
    between: 30.0,
    total: 240.0,
    dialog: 2.0,
    look: 60.0,
};
/// For waiting on what runs.
pub const WAIT: Timers = Timers {
    first: 120.0,
    between: 60.0,
    total: 600.0,
    dialog: 2.0,
    look: 60.0,
};
pub const POLL: Duration = Duration::from_millis(50);
/// Bytes kept in each PTY capture buffer before the tool layer saves and previews output.
pub const LIMIT: usize = 4 * 1024 * 1024;
pub const TIMEOUT_HINT: &str = "Same session, omit command. Wait by default, wait_seconds=540 to stay until it ends, background=true to notify on completion, reset=true to kill session.";

/// What a last line looks like when a program asks.
static DIALOG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)y/n|yes/no|:\s*$|\?\s*$").expect("valid DIALOG"));

/// The text for the model, and how it went: `Some(true)` exit code 0, `Some(false)` another or
/// the shell is gone, `None` still running.
#[derive(Debug, Clone, PartialEq)]
pub struct Followed {
    pub text: String,
    pub ok: Option<bool>,
    /// Output ended in a prompt while the program remained active.
    pub dialog: bool,
}

/// Said when a long wait hands over what was printed early.
pub const LOOK_HINT: &str = "Read what it made so far. Wrong or incomplete: end it now with reset=true and fix it. Right: same session, omit command, wait_seconds=540 to stay until it ends.";

/// Collect output until the command ends or it is time to hand control back. `None` when
/// `cancel` is set; the buffers are then left as they are.
pub async fn follow(shell: &Shell, timers: Timers, cancel: &Cancel) -> Option<Followed> {
    let start = Instant::now();
    let mut last = start;
    let mut got = false;
    loop {
        if cancel.is_cancelled() {
            return None;
        }
        let now = Instant::now();
        if shell.absorb() {
            last = now;
            got = true;
        }
        let since = |from: Instant| now.duration_since(from).as_secs_f64();
        let mut dialog = false;
        let note = if !shell.busy() {
            let status = shell.status();
            if status == "0" {
                String::new()
            } else {
                format!("[exit code {status}]")
            }
        } else if let Some(code) = shell.exited() {
            format!("[The shell exited with code {code}. The next command starts a new one.]")
        } else if since(start) > timers.total {
            format!("[Still running after {}s. {TIMEOUT_HINT}]", timers.total)
        } else if since(start) > timers.look && (got || shell.buffered()) {
            format!("[Still running after {}s. {LOOK_HINT}]", timers.look)
        } else if !got && since(start) > timers.first {
            format!("[No output for {}s. {TIMEOUT_HINT}]", timers.first)
        } else if got && since(last) > timers.between {
            format!("[No new output for {}s. {TIMEOUT_HINT}]", timers.between)
        } else if got && since(last) > timers.dialog && DIALOG.is_match(&shell.last_line()) {
            dialog = true;
            "[It seems to wait for an answer. Type one with `input` alone, \"\\n\" for Enter, or call without arguments to wait if it does not.]".to_string()
        } else {
            tokio::select! {
                () = tokio::time::sleep(POLL) => continue,
                () = cancel.cancelled() => return None,
            }
        };
        let result = shell.take();
        let ok = if !shell.busy() {
            Some(shell.status() == "0")
        } else if shell.exited().is_some() {
            Some(false)
        } else {
            None
        };
        let text = format!("{result}\n{note}").trim().to_string();
        let text = if text.is_empty() {
            "[no output]".to_string()
        } else {
            text
        };
        return Some(Followed { text, ok, dialog });
    }
}
