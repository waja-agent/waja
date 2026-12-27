//! Additional project reports for Auto and Full access. The caller first
//! checks every stage, policy, working directory, link and secret guard.
//! No interpreters, installers, build scripts, remote operations or writes.
use super::{ANY, Contents, Names, Place, Read, Word, ground, known_read, known_read_in, pipeline, read};

const SEARCH: &[&str] = &[
    "--line-number",
    "--fixed-strings",
    "--ignore-case",
    "--invert-match",
    "--word-regexp",
    "--count",
    "--files-with-matches",
    "--only-matching",
    "--no-filename",
    "--with-filename",
    "--color=never",
];

const REPORTS: &[Read] = &[
    read("ls", "aAlhtrSRFGdp1inmCxU", &[], ANY, Names),
    read("wc", "lwcmL", &[], ANY, Names),
    read("grep", "nilvEFwochHsqIA:B:C:e:m:", SEARCH, ANY, Contents),
    read(
        "rg",
        "nilvFwocSg:A:B:C:m:",
        &[
            "--files",
            "--smart-case",
            "--no-heading",
            "--heading",
            "--stats",
            "--count-matches",
            "--files-without-match",
            "--no-filename",
            "--color=never",
            "--line-number",
            "--fixed-strings",
            "--ignore-case",
            "--invert-match",
            "--word-regexp",
            "--count",
            "--files-with-matches",
            "--only-matching",
            "--with-filename",
        ],
        ANY,
        Contents,
    ),
];

pub(super) fn reads(text: &str, place: &Place) -> bool {
    pipeline(text, |words| known_read(words) || report(words)) && ground(text, place).is_none()
}

fn report(words: &[Word]) -> bool {
    let Some((first, args)) = words.split_first() else {
        return false;
    };
    if first.bare() != first.text {
        return false;
    }
    if known_read_in(words, REPORTS) {
        return true;
    }
    // Match literal argv, never a program prefix. Keep spelling and Unicode
    // intact; the user's natural language has no bearing on the decision.
    if args.iter().any(|a| {
        a.text.is_empty() || a.text.contains('\n') || a.bare().contains(['~', '*', '?', '[', ']', '{', '}', '#'])
    }) {
        return false;
    }
    let args: Vec<_> = args.iter().map(|w| w.text.as_str()).collect();
    let files = |names: &[&str]| !names.is_empty() && names.iter().all(|s| !s.starts_with('-') && !super::hidden(s));
    match (first.text.as_str(), args.as_slice()) {
        ("git", args) => git(args.strip_prefix(&["--no-pager"]).unwrap_or(args)),
        ("arch" | "nproc" | "uptime" | "groups", []) => true,
        ("pwd", ["-P" | "-L"]) | ("locale", ["charmap" | "-a"]) => true,
        ("getconf", ["ARG_MAX" | "PAGESIZE" | "PAGE_SIZE" | "LONG_BIT" | "_NPROCESSORS_ONLN"]) => true,
        ("test", ["-e" | "-f" | "-d" | "-s" | "-r" | "-w" | "-x" | "-L", path]) => files(&[path]),
        ("cksum" | "sha256sum" | "sha512sum", paths) => files(paths),
        ("shasum", ["-a", "256" | "512", paths @ ..]) => files(paths),
        ("cat" | "ls" | "wc" | "head" | "tail", ["--", paths @ ..]) => files(paths),
        ("rg" | "jq", ["--version"]) => true,
        _ => false,
    }
}

fn git(args: &[&str]) -> bool {
    match args {
        ["--version" | "version" | "branch" | "tag" | "remote"] => true,
        [
            "branch",
            "--show-current" | "--list" | "-l" | "-a" | "-r" | "--all" | "--remotes",
        ] => true,
        ["tag", "--list" | "-l"] | ["stash", "list"] | ["worktree", "list"] | ["worktree", "list", "--porcelain"] => {
            true
        }
        ["symbolic-ref", "--short", "HEAD"] | ["rev-list", "--count", "HEAD"] => true,
        [
            "rev-parse",
            "--is-inside-work-tree"
            | "--is-bare-repository"
            | "--show-toplevel"
            | "--show-prefix"
            | "--git-dir"
            | "HEAD",
        ] => true,
        ["rev-parse", "--abbrev-ref" | "--short", "HEAD"] => true,
        ["status", options @ ..] => options.iter().all(|s| {
            matches!(
                *s,
                "--short"
                    | "--porcelain"
                    | "--porcelain=v1"
                    | "--porcelain=v2"
                    | "--branch"
                    | "--untracked-files=no"
                    | "-uno"
                    | "-s"
                    | "-sb"
                    | "-b"
            )
        }),
        ["ls-files", options @ ..] => options.iter().all(|s| {
            matches!(
                *s,
                "--cached"
                    | "--modified"
                    | "--deleted"
                    | "--others"
                    | "--exclude-standard"
                    | "--stage"
                    | "-s"
                    | "-m"
                    | "-d"
                    | "-o"
            )
        }),
        ["ls-tree", "--name-only", "HEAD"] | ["ls-tree", "-r", "--name-only", "HEAD"] => true,
        ["show", "-s" | "--no-patch", "--oneline", "HEAD"] => true,
        ["diff", options @ ..] => {
            let mut summary = false;
            for s in options {
                match *s {
                    "--name-only" | "--name-status" | "--summary" | "--numstat" | "--stat" | "--shortstat" => {
                        summary = true
                    }
                    "--cached" | "--staged" | "--no-ext-diff" | "--no-textconv" | "HEAD" => (),
                    _ => return false,
                }
            }
            summary
        }
        ["log", options @ ..] => options.iter().all(|s| {
            matches!(
                *s,
                "--oneline"
                    | "--graph"
                    | "--decorate"
                    | "--all"
                    | "--no-merges"
                    | "--first-parent"
                    | "--name-only"
                    | "--name-status"
                    | "HEAD"
            ) || s
                .strip_prefix("--max-count=")
                .or_else(|| s.strip_prefix('-'))
                .is_some_and(|n| !n.is_empty() && n.len() <= 5 && n.bytes().all(|b| b.is_ascii_digit()))
        }),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gate::{Approve, Permissions, Reason, judge, shell};
    use serde_json::json;
    use waja_util::TempDir;

    #[test]
    fn documented_examples_pass_every_project_read_check() {
        let root = TempDir::new("waja-catalog").unwrap();
        let cwd = root.path().canonicalize().unwrap();
        let place = Place::new(&cwd, Some(cwd.clone()), None);
        let mut count = 0;
        let mut failures = Vec::new();
        for block in include_str!("../../../../docs/command-catalog.md")
            .split("~~~sh\n")
            .skip(1)
        {
            for cmd in block.split_once("~~~").unwrap().0.lines() {
                let args = json!({"command":cmd});
                let result = judge(Approve::Changes, "terminal", args.as_object().unwrap(), &place);
                let check = shell::inspect(&Permissions::default(), &cwd, &cwd, cmd, false, None, &|_| false);
                if check != shell::Check::Normal
                    || !(result.is_none() || result == Some(Reason::Change) && reads(cmd, &place))
                {
                    failures.push((cmd, check, result));
                }
                count += 1;
            }
        }
        assert!(failures.is_empty(), "{failures:?}");
        assert!(count >= 170);
    }
}
