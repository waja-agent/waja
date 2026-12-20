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
    "For follow-ups, inspect only relevant measured directories, one per call. Prefer short, focused checks. ",
    "Do not target credential stores or protected settings such as .ssh, .aws, .docker, .claude, .waja or Keychains. ",
    "If a directory is denied, leave it out of subsequent calls. Continue with unrelated folders and report the gap. ",
    "To list entries use find ~ -mindepth 1 -maxdepth 2 -type d 2>/dev/null | head -20. ",
    "For large files use find ~ -type f -size +100M 2>/dev/null | head -20. ",
    "Use literal search roots and quoted name patterns. For a folder breakdown use du -sh -- ~/Downloads/* 2>/dev/null | sort -hr | head -10. ",
    "Do not use ls, loops, scripts, substitutions, -exec, file reads or writes for these checks. ",
    "Run one scan at a time in the foreground and wait on the same session until it finishes. ",
    "Scans may omit protected or inaccessible paths. If a disk check is incomplete, keep its measured rows, ",
    "report the limitation, and use a separate narrower scan only if needed. Do not restart the full scan. ",
    "Report only measured sizes and distinguish volume totals from inspected folders. ",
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
fn path(word: &Word) -> Option<String> {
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
    Some(match glob {
        "*" | ".[!.]*" | "..?*" => format!("{stem}{glob}"),
        ".*" => format!("{stem}.[!.]* {stem}..?*"),
        _ if !glob.contains(['*', '?', '[']) => format!("{stem}{}", quote(glob)),
        _ => return None,
    })
}

fn measure(program: &str, args: &[Word]) -> Option<String> {
    let mut cmd = program.to_owned();
    let mut operands = vec![];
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
                cmd.push(' ');
                cmd.push_str(arg);
            } else {
                return None;
            }
        } else {
            flags = false;
            operands.push(path(word)?);
        }
    }
    if operands.is_empty() {
        return Some(cmd);
    }
    // Do not let a filename become a flag, or let an empty glob cause
    // du to fall back to scanning the working directory.
    let paths = operands.join(" ");
    if paths.contains(['*', '?']) {
        Some(format!(r#"(set -- {paths}; [ "$#" -gt 0 ] && {cmd} -- "$@")"#))
    } else {
        Some(format!("{cmd} -- {paths}"))
    }
}

/// Keep the regular terminal, timers, output, cancellation and session lock.
/// Rebuild the accepted pipeline in a clean child shell so cd, inherited
/// functions, PATH and shell variables cannot change its meaning or leak out.
pub(super) fn read_only(command: &str, home: Option<&str>, cwd: &Path, review: bool) -> Option<String> {
    if command.len() > 8192
        || !(requested(command) || review && command.contains("find"))
        || command.contains(['\r', '\0', '`'])
    {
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
    if parts.len() > 32 {
        return None;
    }
    let home = home.filter(|path| path.starts_with('/'));
    let mut cwd = cwd.to_path_buf();
    let mut measured = false;
    let mut piped = false;
    let mut script = String::from("shopt -s nullglob; set -o pipefail; ");
    let mut start = 0;
    for (index, part) in parts.iter().enumerate() {
        if part.words.iter().any(|word| word.text.contains('\\')) {
            return None;
        }
        let (program, args) = part.words.split_first()?;
        let name = program
            .text
            .strip_prefix("/usr/bin/")
            .or_else(|| program.text.strip_prefix("/bin/"))
            .unwrap_or(&program.text);
        let end = if part.end.is_empty() {
            text.len()
        } else {
            part.behind - part.end.len()
        };
        let raw = text[start..end].trim();
        start = part.behind;
        let redirect = [" 2>/dev/null", " 2>&1"]
            .into_iter()
            .find(|suffix| raw.ends_with(suffix))
            .unwrap_or("");
        if raw[..raw.len() - redirect.len()].contains(['>', '<']) || !matches!(part.end, "" | "&&" | "|" | ";" | "\n") {
            return None;
        }
        let stage = match name {
            "find" if !piped => {
                measured = true;
                find::render(args, &cwd, home)?
            }
            "df" | "du" if !piped => {
                measured = true;
                measure(name, args)?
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
                .get(index + 1)
                .and_then(|next| next.words.first())
                .is_some_and(|w| w.text.rsplit('/').next() == Some("head"));
        if capped {
            script.push_str("( ");
        }
        script.push_str(&stage);
        script.push_str(redirect);
        if capped {
            script.push_str(r#"; status=$?; [ "$status" -eq 141 ] || exit "$status" )"#);
        }
        piped = part.end == "|";
        if matches!(part.end, ";" | "\n") {
            script.push_str(" || incomplete=1");
        }
        // Only use the checked cwd. A failed cd must stop even across a semicolon.
        script.push_str(if name == "cd" { " || exit 1; " } else { part.end });
    }
    if !measured {
        return None;
    }
    script.push_str(" || incomplete=1; [ -z \"$incomplete\" ] || { echo '[Disk check incomplete. Some paths may be missing or inaccessible.]'; exit 1; }");
    if script.contains("$HOME") && home.is_none() {
        return None;
    }
    Some(format!(
        "/usr/bin/env -i PATH=/usr/bin:/bin HOME={} /bin/bash --noprofile --norc -c {}",
        quote(home.unwrap_or("/")),
        quote(&script)
    ))
}

pub(super) fn requested(command: &str) -> bool {
    command
        .split(|c: char| c.is_whitespace() || ";|&()".contains(c))
        .any(|word| matches!(word.rsplit('/').next(), Some("du" | "df")))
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
