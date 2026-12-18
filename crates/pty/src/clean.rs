use regex_lite::Regex;
use std::sync::LazyLock;

/// Escape sequences and control characters, all but tab, line feed and carriage return.
static CODES: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"\x1b\[[0-?]*[ -/]*[@-~]|\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)|\x1b[@-Z\\-_]|[\x00-\x08\x0b-\x0c\x0e-\x1f\x7f]",
    )
    .expect("valid CODES")
});

/// Terminal output as plain text: without control codes, and of a line that was redrawn only its last state.
pub fn clean(text: &str) -> String {
    let plain = CODES.replace_all(text, "");
    plain
        .split('\n')
        .map(|line| {
            let line = line.trim_end_matches('\r');
            line.rsplit('\r').next().unwrap_or(line)
        })
        .collect::<Vec<_>>()
        .join("\n")
}
