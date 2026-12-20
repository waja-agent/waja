//! Recognize read-only storage checks in the terminal. A match covers the
//! complete command, never a prefix or an arbitrary command that mentions du.
use super::{Word, commands};

pub(super) const GUIDE: &str = "For storage checks run ordinary terminal commands. Start with df -h / ~, then du -sh -- ~/* ~/.[!.]* 2>/dev/null | sort -hr | head -25. Focus on the user's folders and requested locations. Do not enumerate other users' files. Use narrower folders as needed. Run one scan at a time and wait on the same terminal session if still running. Keep scans separate from file reads or changes. Disk checks run in a subshell. A scan may be partial, especially when errors are suppressed. Report only measured sizes. Identify candidates for review, never delete anything on an inspection request.";

fn quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

fn count(s: &str) -> bool {
    !s.is_empty() && s.len() <= 5 && s.bytes().all(|c| c.is_ascii_digit())
}

fn filter(name: &str, args: &[Word]) -> bool {
    match name {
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
    if text == "$HOME" {
        return Some(r#""$HOME""#.into());
    }
    if text.contains('$') || (text.starts_with('~') && text != "~" && !text.starts_with("~/")) {
        return None;
    }
    if word.bare().is_empty() {
        return Some(quote(text));
    }
    let (prefix, rest) = if text == "~" || text.starts_with("~/") {
        ("\"$HOME\"", &text[1..])
    } else {
        ("", text)
    };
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
pub(super) fn read_only(command: &str, home: Option<&str>) -> Option<String> {
    if command.len() > 8192 || !requested(command) || command.contains(['\r', '\0', '`', '\\']) {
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
    let parts = commands(text)?;
    if parts.len() > 32 {
        return None;
    }
    let mut measured = false;
    let mut piped = false;
    let mut script = String::from("shopt -s nullglob; set -o pipefail; ");
    let mut start = 0;
    for part in parts {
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
        let quiet = raw.strip_suffix(" 2>/dev/null");
        if quiet.unwrap_or(raw).contains(['>', '<']) || !matches!(part.end, "" | "&&" | "|" | ";" | "\n") {
            return None;
        }
        let stage = match name {
            "df" | "du" if !piped => {
                measured = true;
                measure(name, args)?
            }
            "cd" if !piped && args.len() == 1 && part.end == "&&" && !args[0].text.contains(['*', '?', '[']) => {
                format!("cd -- {}", path(&args[0])?)
            }
            "pwd" if !piped && args.is_empty() && part.end != "|" => "pwd".into(),
            "echo" if !piped && part.end != "|" => {
                let [label] = args else { return None };
                if !label.text.chars().all(|c| c.is_alphanumeric() || " -_=.:".contains(c)) {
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
        script.push_str(&stage);
        if quiet.is_some() {
            script.push_str(" 2>/dev/null");
        }
        piped = part.end == "|";
        if matches!(part.end, ";" | "\n") {
            script.push_str(" || incomplete=1");
        }
        script.push_str(part.end);
    }
    if !measured {
        return None;
    }
    script.push_str(" || incomplete=1; [ -z \"$incomplete\" ] || { echo '[Disk check incomplete. Some paths may be missing or inaccessible.]'; exit 1; }");
    let home = home.filter(|path| path.starts_with('/'));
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
