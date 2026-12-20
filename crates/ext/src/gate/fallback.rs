//! Resolve tools in the actual terminal, including its current PATH. Only
//! transform a complete, foreground read that already passed the gate.
use super::{commands, modes::literal_char};

pub(super) const GUIDE: &str = concat!(
    "When a tool is missing (command not found, exit 127 or a negative lookup), continue without asking. ",
    "Check availability with a standalone command -v NAME in the same terminal. ",
    "Try an installed alternative in a separate permitted call and verify its result. ",
    "Use grep for literal file searches, find for file discovery, df and du for disk space, shasum -a 256 or 512 for SHA. ",
    "A candidate is not necessarily a drop-in replacement. Respect project wrappers, lockfiles, versions and explicit tool requirements. ",
    "Never install or download a missing tool automatically, retry partial writes or work around denied access. ",
    "If no equivalent exists, finish independent steps and say which operation was unavailable.",
);

// Candidates are hints for the agent, never arguments to an automatic run.
// For example, rustc can compile a standalone source, not a Cargo workspace.
fn candidates(name: &str) -> Option<&'static str> {
    Some(match name {
        "cargo" => "rustc rustup",
        "go" => "gccgo gofmt",
        "dotnet" => "msbuild csc mono",
        "php" => "php8.5 php8.4 php8.3 php8.2 php85 php84 php83 php82",
        "deno" => "node bun",
        "bun" => "node npm deno",
        "pnpm" => "npm yarn bun",
        "docker" => "podman nerdctl",
        "sha256sum" | "sha512sum" => "shasum",
        "shasum" => "sha256sum sha512sum",
        "rg" => "grep",
        "fd" | "fdfind" => "find",
        "ncdu" | "dust" | "gdu" | "duf" => "du df find",
        _ => return None,
    })
}

pub(super) fn prepare(text: &str) -> Option<String> {
    // Leave redirections, quoted programs, flags and compound commands alone.
    if let Some(name) = text.strip_prefix("command -v ") {
        let tools = candidates(name)?;
        // Stick to builtins in the session shell. Spawning a short-lived
        // foreground group just for lookup can race the next call's cwd check.
        // A negative command -v still exits 1, even if a candidate exists.
        let mut script = format!(
            "builtin command -v {name} || {{\nbuiltin printf '%s\\n' '[{name} not found on PATH. Check compatibility before using any candidate listed below.]'\n"
        );
        for tool in tools.split_ascii_whitespace() {
            script.push_str(&format!(
                "if builtin type -P {tool} >/dev/null 2>&1; then builtin printf '%s\\n' 'Available candidate: {tool}'; fi\n"
            ));
        }
        script.push_str("builtin false\n}");
        return Some(script);
    }
    let (program, bits) = if text.starts_with("sha256sum ") {
        ("sha256sum", 256)
    } else if text.starts_with("sha512sum ") {
        ("sha512sum", 512)
    } else {
        return None;
    };
    if text.contains(['>', '<', '\n']) {
        return None;
    }
    let parts = commands(text)?;
    let [part] = parts.as_slice() else { return None };
    let (_, paths) = part.words.split_first()?;
    if paths.is_empty()
        || paths
            .iter()
            .any(|w| w.text.is_empty() || w.text.starts_with('-') || !w.text.chars().all(literal_char))
    {
        return None;
    }
    let args = paths
        .iter()
        .map(|w| format!("'{}'", w.text))
        .collect::<Vec<_>>()
        .join(" ");
    // Only substitute when the program is absent. A read error, missing file
    // or any other real failure from the native tool must reach the caller.
    Some(format!(
        r#"if builtin type -P {program} >/dev/null 2>&1; then
    builtin command {program} {args}
elif [[ -x /usr/bin/shasum ]]; then
    builtin printf '%s\n' '[{program} not found. Using shasum -a {bits}.]'
    /usr/bin/env -i PATH=/usr/bin:/bin /usr/bin/shasum -a {bits} {args}
else
    builtin printf '%s\n' '[{program} and system shasum unavailable.]'
    builtin return 127
fi"#
    ))
}
