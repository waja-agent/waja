//! Recognize read-only storage checks in the terminal. A match covers the
//! complete command, never a prefix or an arbitrary command that mentions du.
use super::{Word, parse_commands};
use std::path::Path;

mod find;

pub(super) const GUIDE: &str = concat!(
    "For disk space and cleanup inspections, use only df, du and find in the terminal, even in Full access. ",
    "Start with df -h / ~ for volume totals. Then run du -sh -- ~/* ~/.[!.]* 2>/dev/null | sort -hr | head -25. ",
    "Treat ~ as the current home, regardless of size. Never enumerate accounts or infer a different home from /Users or /home. ",
    "For general checks, use df for the whole machine and scan within ~. Inspect other locations only when requested. ",
    "For follow-ups, use exact paths returned by the scan or supplied by the user. Do not guess paths or shorten their prefixes. ",
    "Do not target credential stores or protected settings such as .ssh, .aws, .docker, .claude, .waja or Keychains. ",
    "Protected totals are unavailable for further inspection. If a directory is denied, leave it out of subsequent calls. Continue with unrelated folders and report the gap. ",
    "To list entries use find ~ -mindepth 1 -maxdepth 2 -type d 2>/dev/null | head -20. ",
    "For large files use find ~ -type f -size +100M 2>/dev/null | head -20. ",
    "Before running find, map each requested condition to ALL its roots and depth limits. Send one read-only terminal call per independent search. ",
    "For identical conditions on multiple roots, put all roots before the tests in one find. Waja searches them separately. ",
    "Keep alternatives sharing -prune or a result limit together. Verify coverage of every root and condition before answering. ",
    r"For example, find . -maxdepth 5 -type d \( -name dist -o -name build -o -name .next \) -prune 2>/dev/null | head -20. ",
    "Use literal search roots and quoted name patterns. For a folder breakdown use du -sh -- ~/Downloads/* 2>/dev/null | sort -hr | head -10. ",
    "Do not use ls, loops, scripts, substitutions, xargs, -exec, file reads or writes. Inspect find results before measuring a few exact matches with du -sh --. ",
    "Run one scan at a time in the foreground and wait on the same session until it finishes. ",
    "A Partial disk check has usable rows. It already skipped inaccessible or missing paths. ",
    "Do not retry these paths or ask for more access. Use the measured rows to finish the task, ",
    "report the limitation, and use a separate narrower scan only if needed. Do not restart the full scan. ",
    "For general cleanup advice, finish as soon as the largest folders and a few actionable candidates are measured. Do not inventory every project. Report only measured sizes and distinguish volume totals from inspected folders. ",
    "Suggest candidates for review and never delete anything on an inspection request.",
);

fn quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

fn count(s: &str) -> bool {
    !s.is_empty() && s.len() <= 5 && s.bytes().all(|c| c.is_ascii_digit())
}

fn filter(name: &str, args: &[Word]) -> bool {
    match name {
        "wc" => matches!(args, [flag] if flag.text == "-l"),
        "sort" => args.iter().all(|a| {
            a.text
                .strip_prefix('-')
                .is_some_and(|s| !s.is_empty() && s.chars().all(|c| "hrnfgu".contains(c)))
        }),
        "head" | "tail" => match args {
            [] => true,
            [n] => n
                .text
                .strip_prefix('-')
                .is_some_and(|s| count(s) || s.strip_prefix('n').is_some_and(count)),
            [flag, n] => flag.text == "-n" && count(&n.text),
            _ => false,
        },
        _ => false,
    }
}

// Quote every literal, leaving only home and ordinary filename globs live.
// In particular, Bash on macOS expands .* to include the parent directory.
fn path(word: &Word, roots: &mut Vec<String>) -> Option<String> {
    let text = word.text.as_str();
    if text.is_empty() || text.starts_with('-') || super::shell::protected(text).is_some() {
        return None;
    }
    let (prefix, rest) = if let Some(rest) = text.strip_prefix("$HOME").or_else(|| text.strip_prefix("${HOME}")) {
        if word.single_quoted || !(rest.is_empty() || rest.starts_with('/')) {
            return None;
        }
        (r#""$HOME""#, rest)
    } else if text.starts_with('~') && !word.bare().is_empty() {
        if text != "~" && !text.starts_with("~/") {
            return None;
        }
        (r#""$HOME""#, &text[1..])
    } else {
        ("", text)
    };
    if rest.contains('$') {
        return None;
    }
    if word.bare().is_empty() {
        return Some(format!("{prefix}{}", quote(rest)));
    }
    let (base, glob) = match rest.rsplit_once('/') {
        Some((base, leaf)) => (&rest[..=base.len()], leaf),
        None => ("", rest),
    };
    if base.contains(['*', '?', '[']) {
        return None;
    }
    let stem = format!("{prefix}{}", if base.is_empty() { String::new() } else { quote(base) });
    if glob.contains('*') {
        let root = if stem.is_empty() { "." } else { &stem };
        if !roots.iter().any(|seen| seen == root) {
            roots.push(root.to_owned());
        }
    }
    Some(match glob {
        "*" | ".[!.]*" | "..?*" => format!("{stem}{glob}"),
        ".*" => format!("{stem}.[!.]* {stem}..?*"),
        _ if !glob.contains(['*', '?', '[']) => format!("{stem}{}", quote(glob)),
        _ => return None,
    })
}

fn measure(program: &str, args: &[Word]) -> Option<(String, &'static str)> {
    let mut kind = if program == "df" { "df" } else { "du" };
    let mut cmd = program.to_owned();
    let mut operands = vec![];
    let mut roots = Vec::new();
    let mut flags = true;
    let mut args = args.iter();
    while let Some(word) = args.next() {
        let arg = word.text.as_str();
        if flags && arg == "--" {
            flags = false;
        } else if flags && arg.starts_with('-') {
            let letters = if program == "du" { "shkmgcxP" } else { "ahHiklPm" };
            if program == "du" && arg == "-d" {
                let n = &args.next()?.text;
                if !count(n) {
                    return None;
                }
                cmd.push_str(&format!(" -d {n}"));
            } else if arg.len() > 1 && arg[1..].chars().all(|c| letters.contains(c)) {
                if program == "du" && arg.contains('c') {
                    kind = "du_total";
                }
                cmd.push(' ');
                cmd.push_str(arg);
            } else {
                return None;
            }
        } else {
            flags = false;
            operands.push(path(word, &mut roots)?);
        }
    }
    if operands.is_empty() {
        return Some((cmd, kind));
    }
    if program == "du" {
        cmd.replace_range(..program.len(), "sizes");
    }
    // Do not let a filename become a flag, or let an empty glob cause
    // du to fall back to scanning the working directory.
    let paths = operands.join(" ");
    let command = if roots.is_empty() {
        format!("{cmd} -- {paths}")
    } else {
        let roots = roots.join(" ");
        format!(
            r#"(check_roots {roots}; checked=$?; set -- {paths}; [ "$#" -gt 0 ] && {cmd} -- "$@" && exit "$checked")"#
        )
    };
    Some((command, kind))
}

fn checked_redirect(text: &str, part: &super::Command<'_>, start: &mut usize) -> Option<&'static str> {
    let end = if part.end.is_empty() {
        text.len()
    } else {
        part.behind - part.end.len()
    };
    let raw = text[*start..end].trim();
    *start = part.behind;
    let redirect = [" 2>/dev/null", " 2>&1"]
        .into_iter()
        .find(|suffix| raw.ends_with(suffix))
        .unwrap_or("");
    if raw[..raw.len() - redirect.len()].contains(['>', '<']) || !matches!(part.end, "" | "&&" | "|" | ";" | "\n") {
        return None;
    }
    Some(redirect)
}

/// Keep the regular terminal, timers, output, cancellation and session lock.
/// Rebuild the accepted pipeline in a clean child shell so cd, inherited
/// functions, PATH and shell variables cannot change its meaning or leak out.
pub(super) fn read_only(command: &str, home: Option<&str>, cwd: &Path, review: bool) -> Option<String> {
    if command.len() > 8192 || command.contains(['\r', '\0', '`']) {
        return None;
    }
    let storage = requested(command);
    if !storage && !command.contains("find") {
        return None;
    }
    let text = command.trim();
    // Models sometimes wrap a whole pipeline in a subshell. We already run
    // in one. Any remaining group delimiters still fail the stage checks.
    let text = text
        .strip_prefix('(')
        .and_then(|s| s.strip_suffix(')'))
        .unwrap_or(text)
        .trim();
    let parts = parse_commands(text, true)?;
    const MAX_STAGES: usize = 32;
    if parts.len() > MAX_STAGES {
        return None;
    }
    let home = home.filter(|path| path.starts_with('/'));
    let mut cwd = cwd.to_path_buf();
    let mut measured = false;
    let mut searches = 0;
    let mut grouped = false;
    let mut piped = false;
    let mut script = String::from(include_str!("disk/scan.sh"));
    let mut report = None;
    let mut start = 0;
    let mut parts = parts.iter().peekable();
    while let Some(mut part) = parts.next() {
        if part.words.iter().any(|word| word.text.contains('\\')) {
            return None;
        }
        let (program, args) = part.words.split_first()?;
        let name = program
            .text
            .strip_prefix("/usr/bin/")
            .or_else(|| program.text.strip_prefix("/bin/"))
            .unwrap_or(&program.text);
        let redirect = checked_redirect(text, part, &mut start)?;
        let stage = match name {
            "find" if !piped => {
                measured = true;
                report = Some("find");
                let search = find::plan(args, &cwd, home)?;
                grouped |= search.grouped;
                searches += search.roots.len();
                if searches > MAX_STAGES {
                    return None;
                }
                // Treat exactly this size query as two fixed operations. Never
                // dispatch xargs or use whitespace-delimited paths as arguments.
                let size_matches = part.end == "|" && parts.peek().is_some_and(|next| {
                    matches!(next.words.as_slice(), [x, du, flags] if x.text == "xargs" && du.text == "du" && matches!(flags.text.as_str(), "-sh" | "-hs"))
                });
                if size_matches {
                    part = parts.next()?;
                    checked_redirect(text, part, &mut start)?;
                    report = Some("du");
                }
                search.render(size_matches)?
            }
            "df" | "du" if !piped => {
                measured = true;
                let (command, kind) = measure(name, args)?;
                report = Some(kind);
                command
            }
            "cd" if !piped && args.len() == 1 && part.end == "&&" && !args[0].text.contains(['*', '?', '[']) => {
                let (destination, real) = find::literal_path(&args[0], &cwd, home)?;
                cwd = real;
                format!("cd -P -- {destination}")
            }
            "pwd" if !piped && args.is_empty() && part.end != "|" => "pwd".into(),
            "echo" if !piped && part.end != "|" => {
                let [label] = args else { return None };
                if !label.text.chars().all(|c| c.is_alphanumeric() || " -_=.:/".contains(c)) {
                    return None;
                }
                format!("echo {}", quote(&label.text))
            }
            _ if piped && filter(name, args) => std::iter::once(name)
                .chain(args.iter().map(|a| a.text.as_str()))
                .collect::<Vec<_>>()
                .join(" "),
            _ => return None,
        };
        // head can close its input early. Only its immediate producer may
        // exit with SIGPIPE. Keep pipefail for every other error.
        let capped = part.end == "|"
            && parts
                .peek()
                .and_then(|next| next.words.first())
                .is_some_and(|w| w.text.rsplit('/').next() == Some("head"));
        let producer = matches!(name, "df" | "du" | "find");
        if producer {
            script.push_str("{ ");
        } else if name == "wc" {
            report = Some(match report {
                Some("du_total" | "df") => "count_with_summary",
                _ => "count",
            });
        }
        if capped {
            script.push_str("( ");
        }
        if producer {
            // fd 3 carries only data. Discard the original redirection after
            // validation and count access errors without exposing pathnames.
            script.push_str("{ { ");
            script.push_str(&stage);
            script.push_str("; } 2>&1 >&3 | diagnostics >&2; } 3>&1");
        } else {
            script.push_str(&stage);
            script.push_str(redirect);
        }
        if capped {
            script.push_str(r#"; status=$?; [ "$status" -eq 141 ] || exit "$status" )"#);
        }
        piped = part.end == "|";
        if !piped && let Some(kind) = report.take() {
            script.push_str(" | rows ");
            script.push_str(kind);
            script.push_str(r#"; record "${PIPESTATUS[@]}"; }"#);
        }
        if matches!(part.end, ";" | "\n") {
            script.push_str(" || incomplete=1");
        }
        // Only use the checked cwd. A failed cd must stop even across a semicolon.
        script.push_str(if name == "cd" { " || exit 1; " } else { part.end });
    }
    // Leave ordinary single-root project searches to the normal read path.
    if !measured || (!storage && !review && searches < 2 && !grouped) {
        return None;
    }
    script.push_str(r#" || incomplete=1
if ((incomplete)); then
    if ((measured)); then
        echo '[Disk check incomplete. Partial results returned. Skip unavailable paths and continue with these measurements.]'
        exit 79
    fi
    echo '[Disk check incomplete. No usable measurements returned.]'
    exit 1
fi"#);
    if script.contains("$HOME") && home.is_none() {
        return None;
    }
    // BSD du substitutes '?' for non-ASCII filenames in the C locale.
    // Keep diagnostics in English and change only character handling.
    let encoding = if cfg!(target_os = "macos") {
        "LC_CTYPE=UTF-8 "
    } else {
        ""
    };
    Some(format!(
        "/usr/bin/env -i PATH=/usr/bin:/bin {encoding}HOME={} /bin/bash --noprofile --norc -c {}",
        quote(home.unwrap_or("/")),
        quote(&script)
    ))
}

pub(super) fn requested(command: &str) -> bool {
    command
        .split(|c: char| c.is_whitespace() || ";|&()".contains(c))
        .any(|word| matches!(word.rsplit('/').next(), Some("du" | "df")))
}

/// A broad du may report a credential directory among the largest entries.
/// Keep its size, but don't offer the agent a protected follow-up path.
pub(crate) fn hide_protected_totals(text: &mut String) {
    let mut end = text.len();
    while end > 0 {
        let start = text[..end].rfind('\n').map_or(0, |i| i + 1);
        if let Some((size, path)) = text[start..end].split_once('\t')
            && size.trim_start().starts_with(|c: char| c.is_ascii_digit())
            && super::shell::protected(path).is_some()
        {
            text.replace_range(start + size.len() + 1..end, "[protected directory, total only]");
        }
        end = start.saturating_sub(1);
    }
}

/// On macOS an invalid du before a successful sort/head would be reported as success.
pub(super) fn incompatible(command: &str) -> bool {
    cfg!(target_os = "macos")
        && requested(command)
        && super::commands(command).is_some_and(|commands| {
            commands.iter().any(|part| {
                let Some((program, args)) = part.words.split_first() else {
                    return false;
                };
                if program.text.rsplit('/').next() != Some("du") {
                    return false;
                }
                let mut incompatible = false;
                let mut depth = false;
                for arg in args.iter().take_while(|a| a.text != "--") {
                    if let Some(flags) = arg.text.strip_prefix('-').filter(|s| !s.starts_with('-')) {
                        incompatible |= flags.contains(['a', 's']);
                        depth |= flags.contains('d');
                    }
                }
                incompatible && depth
            })
        })
}

#[cfg(test)]
mod tests {
    use super::read_only;
    use waja_util::TempDir;

    #[test]
    fn local_find_distinguishes_a_group_from_a_literal_filename() {
        let cwd = TempDir::new("waja-local-find").unwrap();
        let plan = |command| read_only(command, None, cwd.path(), false);
        assert!(plan("find . -name 'report (1).txt'").is_none());
        assert!(plan("find . -name '('").is_none());
        assert!(plan(r"find . \( -name 'report (1).txt' -o -name notes \)").is_some());
        assert!(plan("find . '(' -name notes ')'").is_some());
    }
}
