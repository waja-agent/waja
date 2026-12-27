//! Inspect each shell operation before the read fast path or a model decision.
//! This is a conservative check of visible commands, not process isolation.
use super::{
    Permissions, Reason, Word, commands, known_read,
    modes::local_edit,
    own,
    rules::text::{self, like},
    secret,
};
use std::path::{Component, Path, PathBuf};
use waja_protocol::{ActionRule, PermissionEffect as Effect};

#[derive(Debug, Default, PartialEq)]
pub(super) enum Check {
    #[default]
    Normal,
    Allow,
    Ask(Reason),
    /// A user-defined shell rule requires a one-time decision, even in Auto.
    Require(Reason),
    Deny,
}

/// Whether the resource of a rule stands for a command. A blank and `*` at its end stand for nothing too.
pub(super) fn matches(resource: &str, command: &str) -> bool {
    glob(resource, command) || resource.strip_suffix(" *").is_some_and(|prefix| glob(prefix, command))
}

/// `*` is any text and `?` one character.
fn glob(pattern: &str, text: &str) -> bool {
    like(pattern, text, true)
}

fn about_shell(rule: &ActionRule) -> bool {
    glob(&rule.action, "shell")
}

fn rule(p: &Permissions, command: &str) -> Option<Effect> {
    p.rules
        .iter()
        .rev()
        .find(|r| about_shell(r) && matches(&r.resource, command))
        .map(|r| r.effect)
}

// With deny rules we must not run an operation whose subcommands cannot be checked.
fn opaque(p: &Permissions, command: &str, required: bool) -> Check {
    if p.rules.iter().any(|r| about_shell(r) && r.effect == Effect::Deny) {
        Check::Deny
    } else if required || rule(p, command.trim()) == Some(Effect::Ask) {
        Check::Require(Reason::Review)
    } else {
        Check::Ask(Reason::Review)
    }
}

// Resolve the existing ancestor even when the last part is about to be created.
// Reject dangling links and cycles rather than treating them as new local files.
pub(super) fn resolve(path: &Path) -> Option<PathBuf> {
    let mut parent = path;
    loop {
        match parent.canonicalize() {
            Ok(real) if parent == path => return Some(real), // to join nothing would leave a slash behind it
            Ok(real) => return Some(real.join(path.strip_prefix(parent).ok()?)),
            Err(e)
                if e.kind() == std::io::ErrorKind::NotFound
                    && !parent.symlink_metadata().is_ok_and(|m| m.is_symlink()) =>
            {
                parent = parent.parent()?
            }
            _ => return None,
        }
    }
}

/// Why a file tool has to ask for these files outside the project, by the one that weighs most. `None`
/// when they all are in the further working folders.
pub(super) fn beyond(p: &Permissions, paths: &[PathBuf]) -> Option<Reason> {
    let roots = p.directories.iter().map(Path::new).filter(|dir| dir.is_absolute());
    let roots: Vec<_> = roots.filter_map(|dir| dir.canonicalize().ok()).collect();
    let reasons = paths
        .iter()
        .filter_map(|path| path_check(&roots, Path::new("/"), &path.to_string_lossy()));
    reasons.max_by_key(|reason| match reason {
        Reason::Secret => 3,
        Reason::Critical => 2,
        Reason::Review => 1,
        _ => 0,
    })
}

fn path_check(roots: &[PathBuf], cwd: &Path, arg: &str) -> Option<Reason> {
    let arg = if arg.starts_with('-') {
        arg.split_once('=').map_or(arg, |(_, value)| value)
    } else {
        arg
    };
    if arg.is_empty() || arg == "/dev/null" || arg.starts_with("https://") || arg.starts_with("http://") {
        return None;
    }
    // Outside the folders of the work the names tell the same: what holds keys or steers a program.
    if arg.starts_with('~') || arg.starts_with("$HOME") || arg.starts_with("${HOME}") {
        return protected(arg).or(Some(Reason::External));
    }
    let path = cwd.join(arg);
    let Some(real) = resolve(&path) else {
        return Some(Reason::Review);
    };
    let Some(relative) = roots.iter().find_map(|root| real.strip_prefix(root).ok()) else {
        return protected(&real.to_string_lossy()).or(Some(Reason::External));
    };
    if relative.components().any(|c| c == Component::ParentDir) {
        return Some(Reason::External);
    }
    protected(&relative.to_string_lossy())
}

/// Folders whose files start programs by themselves, or hold the permissions of Waja's own app.
const STEERS: [&str; 3] = ["application support/waja", ".config/autostart", ".config/systemd"];

pub(super) fn protected(path: &str) -> Option<Reason> {
    let relative = path.to_lowercase();
    if secret(&relative)
        || relative.split('/').any(|name| {
            matches!(
                name,
                ".npmrc" | ".pypirc" | ".kube" | ".docker" | ".git-credentials" | ".password-store"
            )
        })
    {
        return Some(Reason::Secret);
    }
    if relative.split('/').any(|name| {
        matches!(
            name,
            ".git"
                | ".waja"
                | ".claude"
                | ".opencode"
                | ".zshrc"
                | ".zshenv"
                | ".zprofile"
                | ".zlogin"
                | ".bashrc"
                | ".bash_profile"
                | ".bash_login"
                | ".profile"
                | "launchagents"
                | "launchdaemons"
        )
    }) || STEERS.iter().any(|part| relative.contains(part))
    {
        return Some(Reason::Critical);
    }
    None
}

fn critical(name: &str, args: &[Word]) -> bool {
    let has = |options: &[&str]| args.iter().any(|word| options.contains(&word.text.as_str()));
    match name {
        "rm" | "rmdir" | "unlink" | "shred" | "trash" | "mkfs" | "diskutil" | "dd" | "sudo" | "su" | "doas"
        | "chown" | "chgrp" | "chmod" | "shutdown" | "reboot" | "launchctl" | "systemctl" | "security" | "tccutil"
        | "defaults" | "osascript" | "kill" | "killall" | "pkill" => true,
        "git" => {
            has(&[
                "push",
                "clean",
                "reset",
                "restore",
                "checkout",
                "rebase",
                "config",
                "rm",
                "filter-branch",
                "update-ref",
            ]) || has(&["branch", "tag", "stash", "worktree", "remote"])
                && has(&[
                    "-d", "-D", "-f", "--force", "--delete", "drop", "clear", "remove", "set-url",
                ])
        }
        "gh" => has(&["delete", "merge", "release", "publish", "secret", "auth"]),
        "npm" | "pnpm" | "yarn" | "bun" | "cargo" | "gem" | "twine" => has(&["publish", "unpublish", "upload", "yank"]),
        "docker" | "podman" | "kubectl" | "terraform" | "helm" => has(&[
            "prune",
            "push",
            "rm",
            "rmi",
            "down",
            "apply",
            "destroy",
            "delete",
            "uninstall",
        ]),
        "waja" => !own::reads(args.iter().map(|word| word.text.as_str())),
        "find" => has(&["-delete"]),
        "rsync" => {
            let gone = |word: &Word| word.text.starts_with("--del") || word.text.starts_with("--remove");
            args.iter().any(gone)
        }
        _ => false,
    }
}

// Wrappers can invoke programs whose names do not occur at a command boundary.
// A deny list is only meaningful if we can check every command.
#[rustfmt::skip]
pub(super) const WRAPPERS: &[&str] = &[
    "eval", "exec", "source", ".", "sh", "zsh", "bash", "dash", "fish", "env", "time", "xargs", "nohup", "builtin",
    "if", "then", "do", "else", "while", "for", "!", "{", "pushd", "popd", "nice", "timeout", "watch", "parallel",
];
/// The options of `find` that run a command for each file.
pub(super) const RUNS_EACH: &[&str] = &["-exec", "-execdir", "-ok", "-okdir"];

fn dynamic(name: &str, args: &[Word]) -> bool {
    let has = |flags: &[&str]| args.iter().any(|arg| flags.contains(&arg.text.as_str()));
    WRAPPERS.contains(&name)
        || match name {
            "command" => !args.first().is_some_and(|arg| arg.text == "-v"),
            "find" => has(RUNS_EACH),
            "python" | "python3" | "ruby" | "perl" | "node" | "php" | "deno" | "bun" => {
                has(&["-c", "-e", "-r", "--eval", "eval"])
            }
            "git" => has(&["-c", "--config-env"]),
            _ => false,
        }
}

/// Whether a command may run another one, or a script among its words, that nobody has looked at. A rule that allows
/// its text does not answer for that.
fn hides(name: &str, args: &[&str]) -> bool {
    let (inner, unknown) = text::inner(name, args);
    let hidden = |words: &[&str]| {
        let name = words[0].rsplit('/').next().unwrap_or_default().to_ascii_lowercase();
        let bare = |word: &&str| Word {
            text: (*word).to_owned(),
            quoted: 0,
            single_quoted: false,
        };
        let args: Vec<Word> = words[1..].iter().map(bare).collect();
        critical(&name, &args) || dynamic(&name, &args) || hides(&name, &words[1..])
    };
    if unknown || inner.into_iter().any(hidden) {
        return true;
    }
    // an option of letters, also `-pe`, and a long one, also when it is cut short or has its value behind `=`
    let letters = |ends: &str, any: &str| {
        args.iter().any(|word| {
            let letters = word.strip_prefix('-').filter(|rest| !rest.starts_with('-'));
            let letters = letters.and_then(|letters| letters.split(|c| ends.contains(c)).next());
            letters.is_some_and(|letters| letters.contains(|c| any.contains(c)))
        })
    };
    let long = |options: &[&str]| {
        args.iter().any(|word| {
            let name = word.split('=').next().unwrap_or_default();
            name.len() > 3 && options.iter().any(|option| option.starts_with(name))
        })
    };
    let follows = |first: &str, next: &str| args.windows(2).any(|words| words == [first, next]);
    let version = |c: char| c.is_ascii_digit() || c == '.';
    match name.trim_end_matches(version) {
        "python" | "pypy" => letters("mWX", "c"),
        "perl" | "ruby" | "lua" | "luajit" => letters("I", "eErM"),
        "node" | "bun" | "deno" | "tsx" => {
            letters("C", "epr")
                || long(&["--eval", "--print", "--require", "--import", "--loader"])
                || args.contains(&"eval")
        }
        "php" => letters("dc", "rBRE") || long(&["--run", "--process-begin", "--process-code", "--process-end"]),
        "awk" | "gawk" | "mawk" | "nawk" => args
            .iter()
            .any(|word| word.contains(['|', '>']) || word.contains("system")),
        "git" => {
            letters("", "Ox")
                || follows("bisect", "run")
                || args.contains(&"foreach")
                || long(&[
                    "--exec",
                    "--exec-path",
                    "--ext-diff",
                    "--extcmd",
                    "--open-files-in-pager",
                    "--receive-pack",
                    "--template",
                    "--textconv",
                    "--upload-pack",
                ])
                || args.contains(&"clone") && letters("", "u")
        }
        "rsync" => letters("fBT", "e") || long(&["--rsh", "--rsync-path"]),
        "scp" | "sftp" => letters("cFiJlP", "oSD"),
        "tar" | "bsdtar" | "gtar" => {
            letters("fC", "IF")
                || long(&[
                    "--checkpoint-action",
                    "--info-script",
                    "--new-volume-script",
                    "--to-command",
                    "--use-compress-program",
                ])
        }
        "rg" => long(&["--pre", "--hostname-bin"]) || args.contains(&"--pre"),
        "fd" | "fdfind" => letters("", "xX") || long(&["--exec", "--exec-batch"]),
        "ed" | "emacs" | "ex" | "nvim" | "vi" | "view" | "vim" => true,
        _ => false,
    }
}

/// What the text of a command says to the policy. `steers` tells that it, or what is typed beside it, works
/// on what is Waja's own, see [`own::Own::steers`]: the user decides about that alone, unless a rule denies it.
/// `skill` is given for a command that works on a skill, see [`own::Own::runs_skill`]: what it names of the home
/// lies outside the project and is nothing more than that. `grants` tells which plain commands the rules in files
/// allow, while the shell is in the project.
pub(super) fn inspect(
    p: &Permissions,
    root: &Path,
    cwd: &Path,
    command: &str,
    steers: bool,
    skill: Option<&own::Own>,
    grants: &dyn Fn(&str) -> bool,
) -> Check {
    match operations(p, root, cwd, command, skill, grants) {
        Check::Deny => Check::Deny,
        Check::Require(_) if steers => Check::Require(Reason::Critical),
        _ if steers => Check::Ask(Reason::Critical),
        found => found,
    }
}

fn operations(
    p: &Permissions,
    root: &Path,
    cwd: &Path,
    command: &str,
    skill: Option<&own::Own>,
    grants: &dyn Fn(&str) -> bool,
) -> Check {
    let path_check = |roots: &[PathBuf], cwd: &Path, arg: &str| {
        let ours = skill.is_some_and(|own| own.reached(cwd, Path::new(arg)));
        if ours {
            Some(Reason::External)
        } else {
            path_check(roots, cwd, arg)
        }
    };
    if command.is_empty() {
        return Check::Normal;
    }
    let mut required = false;
    if command.len() > 65536 || cwd.as_os_str().is_empty() {
        return opaque(p, command, required);
    }
    let roots: Vec<_> = std::iter::once(root)
        .chain(p.directories.iter().map(Path::new))
        .filter(|r| r.is_absolute())
        .filter_map(|r| r.canonicalize().ok())
        .collect();
    let Ok(mut cwd) = cwd.canonicalize() else {
        return opaque(p, command, required);
    };
    let mut review = path_check(&roots, &cwd, ".");
    let Some(parts) = commands(command) else {
        // The edit parser handles a single literal redirect, including its destination.
        if p.rules.is_empty() && review.is_none() && local_edit(command, &cwd, root, p) {
            return Check::Normal;
        }
        return opaque(p, command, required);
    };
    if parts.len() > 128 || parts.iter().map(|part| part.words.len()).sum::<usize>() > 1024 {
        return opaque(p, command, required);
    }
    let mut granted = true;
    // the same by the rules in files: each part but for known reads, and each without exception
    let (mut filed, mut each, mut any) = (review.is_none(), true, false);
    let mut seen = false;
    for part in &parts {
        let Some((program, args)) = part.words.split_first() else {
            continue;
        };
        seen = true;
        let name = program.text.rsplit('/').next().unwrap_or_default().to_ascii_lowercase();
        let resource = part.words.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" ");
        let effect = rule(p, &resource);
        // A full executable path must not sidestep a restriction on the program.
        let base = format!("{name}{}", &resource[program.text.len()..]);
        let restriction = (base != resource).then(|| rule(p, &base)).flatten();
        if effect == Some(Effect::Deny) || restriction == Some(Effect::Deny) {
            return Check::Deny;
        }
        if effect == Some(Effect::Ask) || restriction == Some(Effect::Ask) {
            required = true;
            review.get_or_insert(Reason::Review);
        }
        if program.text.contains('=')
            || name.is_empty()
            || program.bare().contains(['*', '?', '[', '~'])
            || matches!(part.end, "&" | "(" | ")")
            || dynamic(&name, args)
            || part
                .words
                .iter()
                .any(|w| w.text.contains(['$', '`']) || w.bare().contains(['{', '}']))
        {
            return opaque(p, command, required);
        }
        let plain = !part
            .words
            .iter()
            .any(|w| w.text.contains(char::is_whitespace) || w.text.is_empty() || w.bare().contains(['*', '?', '[']));
        granted &= effect == Some(Effect::Allow) && plain;
        let words: Vec<&str> = args.iter().map(|word| word.text.as_str()).collect();
        let covered = plain && !hides(&name, &words) && grants(&resource);
        each &= covered;
        any |= covered;
        filed &= covered || known_read(&part.words);
        if critical(&name, args) || (name == "git" && args.iter().any(|a| a.text.starts_with("--config-env="))) {
            review = Some(Reason::Critical);
        }
        if program.text.contains('/')
            && !matches!(
                Path::new(&program.text).parent().and_then(Path::to_str),
                Some("/usr/bin" | "/bin")
            )
        {
            review = review.or_else(|| path_check(&roots, &cwd, &program.text));
        }
        for word in args {
            // That one path lies outside does not end the look at the others: a key weighs more.
            if matches!(review, None | Some(Reason::External)) {
                review = path_check(&roots, &cwd, &word.text).or(review);
                // Outside, a pattern for a folder may come upon a link to where keys are.
                let bare = word.bare();
                let within = if review.is_none() {
                    bare.contains('/').then_some(bare)
                } else {
                    bare.rsplit_once('/').map(|(at, _)| at)
                };
                if within.is_some_and(|text| text.contains(['*', '?', '['])) {
                    review = Some(Reason::Review);
                }
            }
        }
        if name == "cd" {
            let [to] = args else {
                return opaque(p, command, required);
            };
            let Ok(next) = cwd.join(&to.text).canonicalize() else {
                return opaque(p, command, required);
            };
            if !matches!(part.end, "" | "&&") || to.text == "-" {
                return opaque(p, command, required);
            }
            cwd = next;
        }
    }
    if required {
        Check::Require(review.unwrap_or(Reason::Review))
    } else if any && filed && (review.is_none() || review == Some(Reason::External) && each) {
        Check::Allow
    } else if let Some(reason) = review {
        Check::Ask(reason)
    } else if seen && granted {
        Check::Allow
    } else {
        Check::Normal
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn high_impact_commands_are_checked_by_operation_not_by_filename() {
        for command in [
            "git push origin main",
            "git -C . clean -f",
            "git branch -D gone",
            "git stash clear",
            "npm publish",
            "terraform destroy",
            "docker system prune",
            "find . -delete",
            "rsync --delete a b",
            "/bin/rm a",
            "chmod +x a",
            "echo ok | sudo cat",
            "echo ok && 'rm' test",
            "echo ok; \"rm\" test",
            "waja agent save",
            "waja app set notion",
            "waja app connect",
            "/usr/local/bin/waja resume a schedule",
            "waja --isolated query agents",
            "waja keeper stop",
        ] {
            let parts = commands(command).unwrap();
            assert!(
                parts.iter().any(|part| {
                    let (name, args) = part.words.split_first().unwrap();
                    critical(name.text.rsplit('/').next().unwrap(), args)
                }),
                "{command}"
            );
        }
        for command in [
            "cat delete.txt",
            "echo rm",
            "git status",
            "git log --oneline",
            "cargo test",
            "docker ps",
            "waja query agents",
            "waja keeper status",
        ] {
            let parts = commands(command).unwrap();
            let (name, args) = parts[0].words.split_first().unwrap();
            assert!(!critical(&name.text, args), "{command}");
        }
    }

    #[test]
    fn an_allowed_command_runs_no_other() {
        let hides = |command: &str| {
            let words: Vec<&str> = command.split(' ').collect();
            hides(words[0], &words[1..])
        };
        for command in [
            "caffeinate ls",
            "xcrun rm a",
            "npx rm a",
            "uv run rm a",
            "uv run python -c a",
            "python3.12 -Ic a",
            "perl -ne a",
            "ruby -e a",
            "node -pe a",
            "node --eval=a",
            "bun --prin a",
            "php -r a",
            "awk BEGIN{system(a)}",
            "git --exec-path=a b",
            "git grep -Oa b",
            "git grep --open-files=a b",
            "git bisect run a",
            "git submodule foreach a",
            "git clone --upload-p=a b",
            "git rebase -x a",
            "rsync -ave a b c",
            "tar --use-compress=a -xf b",
            "rg --pre a b",
            "fd -x rm",
            "vim -c a",
        ] {
            assert!(hides(command), "{command}");
        }
        for command in [
            "npm run build",
            "npx prettier --write src",
            "uv run pytest -x tests",
            "poetry run pytest",
            "python3 -m pytest -q",
            "python3 -W error manage.py test",
            "node server.js --port 80",
            "git status --short",
            "git log --oneline --exclude=a",
            "git commit -m x",
            "git diff --stat --cached",
            "rsync -av a b",
            "tar -xzf a.tgz",
            "awk {print$1} a",
            "cargo test --all",
        ] {
            assert!(!hides(command), "{command}");
        }
    }

    #[test]
    fn shell_rules_end_on_word_boundaries() {
        assert!(matches("git status *", "git status"));
        assert!(matches("git status *", "git status --short"));
        assert!(!matches("git status *", "git statusother"));
        assert!(!matches("pwd", "pwd -P"));
        for (resource, command, does) in [
            ("*", "", true),
            ("*", "rm -rf x", true),
            ("git * --force", "git push --force", true),
            ("git * --force", "git push --force origin", false),
            ("git * --force *", "git push --force", true),
            ("git * --force *", "git push --force origin", true),
            ("*rm*", "xargs rm -f", true),
            ("rm -?f *", "rm -rf x", true),
            ("rm -?f *", "rm -f x", false),
            ("ก? *", "กข ค", true),
            ("git", "git ", false),
        ] {
            assert_eq!(matches(resource, command), does, "{resource} for {command:?}");
        }
        let long = "a".repeat(20_000);
        assert!(!matches(&"a*".repeat(40), &format!("b{long}")));
        assert!(!matches(&format!("{}b", "a*".repeat(40)), &long), "in no time");
        assert!(dynamic(
            "python3",
            &commands("python3 -c 'print(1)'").unwrap()[0].words[1..]
        ));
    }
}
