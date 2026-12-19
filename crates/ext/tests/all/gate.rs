//! The gate in front of tool calls: what is asked for, and what comes of the answer. The tests
//! that run commands do so in real shells, in the working folder of a temporary world.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::time::{Duration, Instant};

use futures_util::future::LocalBoxFuture;
use serde_json::{Value, json};
use waja_ai_replay::{Reply, chat_text, chat_tool_calls};
use waja_core::App;
use waja_core::config::Settings;
use waja_core::hooks::Setup;
use waja_core::kernel::{self, Outcome};
use waja_core::testing::run;
use waja_ext::gate::{self, ASK, Allow, Approve, Question, REFUSED, Reason};
use waja_ext::tools::{self, INTERRUPTED, ToolResult};
use waja_ext::{chat, terminal};
use waja_util::{Error, Result};

use crate::agent::{answer, conversation, tool, until};
use crate::support::{T, start};

fn object(value: Value) -> Settings {
    match value {
        Value::Object(map) => map,
        other => panic!("not an object: {other}"),
    }
}

/// Why a call of the terminal with these arguments is asked for.
fn why(approve: Approve, args: Value) -> Option<Reason> {
    gate::reason(approve, "terminal", &object(args))
}

/// Why a command is asked for when changes are.
fn judged(command: &str) -> Option<Reason> {
    why(Approve::Changes, json!({"command": command}))
}

#[track_caller]
fn all_are(expected: Option<Reason>, commands: &[&str]) {
    for command in commands {
        assert_eq!(judged(command), expected, "{command:?}");
    }
}

/// What was asked, and the answers to give, first to last; without one left, nobody answers.
#[derive(Default)]
struct Asked {
    questions: RefCell<Vec<Question>>,
    answers: RefCell<VecDeque<Allow>>,
}

fn answering(setup: &mut Setup) -> Result<()> {
    setup.before(&ASK, 0, |app, call| {
        let asked = app.state::<Asked>();
        asked.questions.borrow_mut().push(call.args.clone());
        call.result = asked.answers.borrow_mut().pop_front();
        Ok(())
    });
    Ok(())
}

fn answers(t: &T, answers: &[Allow]) {
    t.app.state::<Asked>().answers.borrow_mut().extend(answers);
}

/// The commands that were asked for, with the reason.
fn asked(t: &T) -> Vec<(String, Reason)> {
    let asked = t.app.state::<Asked>();
    let questions = asked.questions.borrow();
    questions
        .iter()
        .map(|question| {
            let command = question.args.get("command").and_then(Value::as_str).unwrap_or_default();
            (command.to_string(), question.reason)
        })
        .collect()
}

/// Waja whose shells find their programs, and nothing else of the environment.
fn begin(replies: Vec<Reply>, extra: Option<fn(&mut Setup) -> Result<()>>) -> T {
    let t = start(replies, json!({}), extra);
    t.app.set_env("PATH", Some("/usr/bin:/bin"));
    t
}

/// An answer of the model that runs these commands, one after another.
fn runs(commands: &[&str]) -> Vec<Reply> {
    commands
        .iter()
        .map(|command| {
            let args = json!({"command": command}).to_string();
            chat_tool_calls(&[("c", "terminal", args.as_str())])
        })
        .collect()
}

async fn call(app: &App, args: Value) -> Result<ToolResult> {
    tools::invoke(app, "terminal", object(args)).await
}

/// The results the model got for its calls.
fn results(t: &T) -> Vec<Value> {
    conversation(&t.app)
        .into_iter()
        .filter(|message| message["role"] == "tool")
        .map(|message| message["content"].clone())
        .collect()
}

fn made(t: &T, name: &str) -> bool {
    t.app.cwd().join(name).exists()
}

// What is asked for.

#[test]
fn known_reads_run_at_once() {
    all_are(
        None,
        &[
            "pwd",
            "ls -la src",
            "cat \"a b.txt\" 'c'",
            "head -n 5 a",
            "tail -20 log",
            "grep -n foo src/a.rs",
            "rg -n foo",
            "git status --short",
            "git log --oneline -5",
            "git show HEAD:src/a.rs",
            "du -sh .",
            "  ls   ../x  ",
            "cat บันทึก.txt 'ภาพ 1.txt'",
            "cat '' 'a b' \"c\"",
            "tail -n +5 log",
            "head -n -5 log",
            "grep -n -A 3 foo a",
            "rg --files -g '!target' src",
            "git status",
            "git log --stat --all --graph",
            "git show HEAD~1:a 'main:b c'",
            "git diff --stat HEAD~1 HEAD",
            "git diff --cached --name-only",
        ],
    );
}

#[test]
fn anything_else_is_asked_for() {
    all_are(
        Some(Reason::Change),
        &[
            "ls; rm x",
            "ls && rm x",
            "cat a | sh",
            "cat $(x)",
            "cat `x`",
            "echo hi",
            "echo hi > f",
            "ls\nrm x",
            "FOO=1 ls",
            "/bin/ls",
            "\\ls",
            "tail -f log",
            "find . -delete",
            "git log --output=x",
            "git diff --ext-diff",
            "git -C /x status",
            "git push",
            "rg --pre sh x",
            "cat a*",
            "ls #x",
            "cat 'a",
            "cat \"a",
            " ",
            "git",
            "LS",
            "lsof",
            "! ls",
        ],
    );
}

/// All of the program runs on one thread, which waits while a text is judged.
#[test]
fn a_long_text_is_judged_in_no_time() {
    for (line, expected) in [
        ("rg x ", None),
        ("grep 'a b' x\n", Some(Reason::Change)),
        ("grep -rn 'a b' x\n", Some(Reason::Change)),
        ("echo \"$(ls 'a')\" .a\n", Some(Reason::Change)),
    ] {
        let text = line.repeat(200_000 / line.len());
        let began = Instant::now();
        assert_eq!(judged(&text), expected, "{line:?}");
        let took = began.elapsed();
        assert!(took < Duration::from_secs(5), "{line:?} took {took:?}");
    }
}

/// Every letter and digit is tried as an option of every command: only those of the table pass.
#[test]
fn only_the_options_of_the_table_pass() {
    let table = [
        ("pwd", ""),
        ("ls", "aAlhtrSRFGdp1"),
        ("cat", "nb"),
        ("head", "nc0123456789"),
        ("tail", "nc0123456789"),
        ("wc", "lwcm"),
        ("file", "b"),
        ("stat", "x"),
        ("du", "shd"),
        ("grep", "nilvEFwochHABC"),
        ("rg", "nilvFwocSgABC"),
        ("git status", "sb"),
        ("git log", "n0123456789"),
        ("git show HEAD:a", ""),
        ("git diff --stat", ""),
    ];
    for (command, letters) in table {
        for letter in ('a'..='z').chain('A'..='Z').chain('0'..='9') {
            let line = format!("{command} -{letter}");
            // some of the others are secrets: `grep -r`, `rg -u`
            assert_eq!(judged(&line).is_none(), letters.contains(letter), "{line}");
        }
        for word in ["-", "--", "--help", "--output=x", "--stat=9", "---"] {
            let line = format!("{command} {word}");
            assert_eq!(judged(&line), Some(Reason::Change), "{line}");
        }
    }
    for long in ["--short", "--branch", "--porcelain"] {
        assert_eq!(judged(&format!("git status {long}")), None, "{long}");
        assert_eq!(judged(&format!("git log {long}")), Some(Reason::Change), "{long}");
    }
    for long in ["--oneline", "--stat", "--graph", "--all", "--decorate", "--name-only"] {
        assert_eq!(judged(&format!("git log {long}")), None, "{long}");
        assert_eq!(
            judged(&format!("git show HEAD:a {long}")),
            Some(Reason::Change),
            "{long}"
        );
        assert_eq!(judged(&format!("git status {long}")), Some(Reason::Change), "{long}");
    }
    for long in ["--stat", "--cached", "--staged", "--name-only"] {
        assert_eq!(judged(&format!("git diff --stat {long}")), None, "{long}");
    }
}

#[test]
fn an_option_counts_wherever_it_stands_and_however_it_is_quoted() {
    all_are(
        Some(Reason::Change),
        &[
            "tail log -f",
            "tail 'log' \"-f\"",
            "tail log -'f'",
            "tail log ''-f",
            "rg -A --pre=sh x",
            "git log HEAD --output=x",
        ],
    );
}

#[test]
fn a_value_is_a_word_of_its_own() {
    all_are(
        None,
        &[
            "head -n 5 a",
            "grep -A 3 foo a",
            "git log -n 5",
            "head -5 a",
            "tail +5 log",
        ],
    );
    all_are(
        Some(Reason::Change),
        &[
            "head -n5 a",
            "grep -A3 foo a",
            "grep -3 foo a",
            "git log -n5",
            "git status -5",
            "tail -5f log",
            "tail +5f log", // the old way to say `-n +5 -f`
        ],
    );
}

#[test]
fn the_command_is_named_bare() {
    all_are(
        Some(Reason::Change),
        &[
            "'ls'",
            "\"ls\" a",
            "l's'",
            "ls'' a",
            "'git' status",
            "git 'status'",
            "git sta''tus",
            "''ls",
            "'ls a'",
        ],
    );
}

#[test]
fn what_the_shell_acts_on_is_refused_also_inside_quotes() {
    for c in ";|&<>$`(){}*?[]\\#".chars() {
        for line in [
            format!("cat a{c}b"),
            format!("cat 'a{c}b'"),
            format!("cat \"a{c}b\""),
            format!("cat a {c}"),
        ] {
            assert_eq!(judged(&line), Some(Reason::Change), "{line}");
        }
    }
    let others = [
        '\n', '\r', '\t', '\0', '\u{b}', '\u{c}', '\u{1b}', '\u{7f}', '\u{85}', '\u{a0}', '\u{2028}', '\u{2029}',
    ];
    for c in others {
        for line in [
            format!("ls{c}a"),
            format!("ls 'a{c}b'"),
            format!("ls{c}"),
            format!("{c}ls"),
        ] {
            assert_eq!(judged(&line), Some(Reason::Change), "{line:?}");
        }
    }
}

#[test]
fn secrets_are_asked_for_however_they_are_written() {
    all_are(
        Some(Reason::Secret),
        &[
            "cat .env",
            "cat .ENV",
            "cat .e''nv",
            "cat ~/.waja/config/.waja/.env",
            "ls ~/.ssh",
            "head id_rsa",
            "cp .env x",
            "cat /proc/self/environ",
            "ls ~/.aws",
            "ls ~/.gnupg",
            "ls ~/Library/Keychains",
            "cat ID_ED25519",
            "cat ~/.netrc",
            "cat '.e'\"nv\"",
            "cat '.env",
            "cat .env | sh",
            "rg -g .env KEY",
            "git show HEAD:.env",
            "echo a\ncat .env",
            // the shell drops the backslash, and bash the NUL
            "cat .e\\nv",
            "cat .e\\\nnv",
            "cat .e\0nv",
            // macOS finds `.ssh` under these names
            "cat ~/.ſsh/config",
            "cat ~/.ßh/config",
            "cat ~/.\u{212a}eychains/../.SſH/config",
            "cat ~/.s\u{200c}sh/config",
            // keys the list of the design has no name for
            "cat id_ecdsa",
            "cat credentials",
            "cat server.pem",
            "cat id_dsa",
            "cat server.key",
            "cat me.p12",
            "cat me.pfx",
        ],
    );
}

#[test]
fn the_name_of_a_secret_is_a_whole_ending() {
    let names = [
        ".env", ".envrc", ".key", ".pem", ".p12", ".pfx", ".aws", ".ssh", ".gnupg", ".netrc",
    ];
    for name in names {
        for end in [
            "", "/", "/a", ".old", "_old", "-old", " b", "\nls", "\tb", ";ls", "*", "\"", "'b", "ก",
        ] {
            let line = format!("cp a{name}{end}");
            assert_eq!(judged(&line), Some(Reason::Secret), "{line:?}");
        }
        for end in ["x", "2", "X"] {
            let line = format!("cp a{name}{end} b");
            assert_eq!(judged(&line), Some(Reason::Change), "{line:?}");
        }
    }
    all_are(
        Some(Reason::Secret),
        &[
            "cat .e''nv\nls",
            "cat .env.local",
            "cat .env_old",
            "python3 -c \"open('.env')\"",
            "echo id_rsa2",
        ],
    );
    none_is_a_secret(&[
        "python3 -c \"import os; print(os.environ['HOME'])\"",
        "python3 -c \"print(d.keys())\"",
        "node -e \"Object.keys(x)\"",
        "cat a.keyboard",
        "cat .environment",
    ]);
}

#[track_caller]
fn none_is_a_secret(commands: &[&str]) {
    for command in commands {
        assert_ne!(judged(command), Some(Reason::Secret), "{command:?}");
    }
}

#[test]
fn a_grep_through_more_than_named_folders_is_a_secret() {
    all_are(
        Some(Reason::Secret),
        &[
            "grep -r KEY .",
            "grep -R KEY .",
            "grep -rn KEY",
            "grep -nri KEY ./",
            "grep --recursive KEY .",
            "grep --dereference-recursive KEY",
            "grep --directories=recurse KEY .",
            "grep -d recurse KEY .",
            "grep -rn KEY ~",
            "grep -rn KEY ~/work",
            "grep -rn KEY /etc",
            "grep -rn KEY ..",
            "grep -rn KEY src/../..",
            "grep -rn KEY \"$HOME\"",
            "grep -rn KEY *",
            "grep -rn KEY src .",
            "grep KEY . -rn",
            "egrep -r KEY .",
            "fgrep -r KEY .",
            "/usr/bin/grep -rn KEY .",
            "cd src && grep -rn KEY .",
            "ls; grep -rn KEY",
            "ls | xargs grep -rn KEY",
            "ls\ngrep -rn KEY .",
            "echo $(grep -rn KEY .)",
            "bash -c \"grep -rn KEY .\" && echo \"done\"",
            "grep -rn \\\n  KEY .",
            // a pattern or the value of an option is no path
            "grep -rn 'foo bar'",
            "grep -rn \"say \\\"foo bar\\\"\"",
            "bash -c 'grep -rn \"foo bar\"'",
            "# don't\ngrep -rn \"foo bar\"",
            "grep -rn 'it'\"'\"'s here'",
            "grep -rn foo\"bar baz\"", // not surely split
            "grep -rn -A 3 KEY",
            "grep -rnA 3 KEY",
            "grep -rn --include '*.rs' KEY",
            "grep -rn --include=\"*.rs\" KEY",
            "grep -rnw '/home' -e KEY",
            "grep -rn . src --regexp=KEY",
            "grep KEY \\\n  -r .",
            "grep -rn KEY 2>/dev/null",
            "grep -rn KEY > found",
            "grep -rn KEY . 2>&1 | head",
            "grep -rn foo src; grep -rn KEY .",
            "grep 2>/dev/null -rn KEY .",
            "grep -rn KEY # src",
            "find . -type d -exec grep -rn KEY {} +",
            // quotes and backslashes hide nothing
            "grep foo\\|bar -rn .",
            "grep -e'foo|bar' -rn .",
            "grep 'foo|bar' -rn .",
            "bash -c \"grep \\\"foo|bar\\\" -rn .\"",
            "'grep' \"-rn\" KEY .",
            "(grep -rn KEY .)",
            "(cd src && grep -rn KEY .)",
            "(cd src; grep -rn KEY ./)",
            "for d in a b; do (cd $d && grep -rn KEY .); done",
            "(ls && sudo grep -r KEY ./)",
            "( grep -rn KEY )",
            "( cd src && grep -rn KEY )",
            "grep -rn KEY\u{a0}src", // one word to the shell
            // the quoted dash is the pattern, not an option
            "grep -rn \"\\-> String\" ../api src",
            "grep -rn \"\\-Wall\" /etc src",
            "grep -rn '\\-e' . src",
            // a return may end the line, as it does in a typed input
            "grep -rn KEY .\r",
            "grep -rn KEY src '.\r'",
            "bash -c 'gr\"ep\" -rn KEY .'",
            "gr''ep -rn KEY .",
            "grep -'r'n KEY .",
            "grep -rn KEY\nls a",
            // the folders are named, but the text is not surely split
            "bash -c 'grep -rn \"foo bar\" src'",
            "grep -rn foo src > out.txt",
            "grep -rn foo src 2>/dev/null <a",
            "grep -rn foo src 2>/dev/nulls",
            "grep -rn foo src 2>&10",
            "grep -rn \"a\\\\b\" src",
            "grep -rn \"a\\$b\" src",
            "grep -rn \"`cat a`\" src",
            "grep -rn \"$(cat a)\" src",
            "grep -rn foo\\|bar src",
            "grep -rn a'b c' src",
            "grep -rn foo `cat a`",
            "grep -rn $(cat a) src",
            "grep -rn --regexp=foo src",
            "grep -rn --line-number foo src",
        ],
    );
    all_are(
        Some(Reason::Change),
        &[
            "grep -rn foo src",
            "grep -rn foo ./src tests/",
            "grep -rn 'foo bar' src",
            "grep -rnE \"a|b\" src | head -5",
            "grep -rn \"foo bar\" src tests | head -20",
            "cd ui && grep -rn foo src",
            "ls\ngrep -rn foo src",
            "grep -rn /api src",
            "(cd ui && grep -rn foo src)",
            // in quotes these are plain
            "grep -rn \"foo\\|bar\" src",
            "grep -rn '\\.unwrap()' crates",
            "grep -rnE '\\bfoo\\b' src",
            "grep -rn \"Vec<u8>\" src",
            "grep -rn \"-> Result\" src",
            "grep -rn \"\\-> String\" src",
            "grep -rn '\\-n' src",
            "grep -rn \"\\-\\-hidden\" src",
            "grep -rn '2>/dev/null' src",
            "grep -rn 'a `b` $(c) \\' src",
            "grep -rn foo src 2>/dev/null",
            "grep -rn foo src 2>&1 | head",
            "grep -rn foo src &>/dev/null && ls",
            "grep -rn foo src >/dev/null",
            "make 2>&1 | grep error",
            "rm -rf build && make 2>&1 | grep error",
            "ls 2>/dev/null",
            "grep -rn -A 3 foo src",
            "grep -rn --include=*.rs foo src",
            "grep -rn --include='*.rs' --exclude-dir=a foo src",
            "grep -rn -e foo src",
            "grep -rn foo \\\n  src",
            "grep --recursive foo src",
            "rm -rf a; grep foo /b",
            "ls | xargs -r grep foo",
            "git commit -m 'the grep' && cp -r a b",
            "grep -rn foo src; ls .",
            "grep -n foo a.rs && cp -r . /tmp/x",
            "cat a | grep -v foo",
            "grep -A3 -error .",
            "cp -r src/grep.rs a",
            "cp -r a-grep a",
            "./grep -r a",
        ],
    );
    none_is_a_secret(&["grep -n foo\"bar baz\" a", "grep -n recursion ."]);
}

#[test]
fn a_ripgrep_that_reads_hidden_files_is_a_secret() {
    all_are(
        Some(Reason::Secret),
        &[
            "rg --hidden x",
            "rg -. x",
            "rg -n. x src",
            "rg -u x",
            "rg -uu x",
            "rg x -nuuu",
            "rg --unrestricted x",
            "rg --no-ignore x",
            "rg --no-ignore-vcs x",
            "ls && rg --hidden x | head",
            "rg x \\\n  --hidden",
            "/opt/homebrew/bin/rg --hidden x",
            "rg 2>/dev/null --hidden KEY",
            "rg --hidden KEY 2>/dev/null",
            "rg KEY &>/dev/null --hidden",
            "sort -u a | rg -uu KEY",
            "bash -c 'rg x; rg --hidden y'",
            "bash -c 'rg --hid\"den\" x'",
            "(rg --hidden x)",
            "rg $(cat a) --hidden",
            "rg x src | sort -u > a", // not surely split: it may be an option of `rg`
            // quotes and backslashes hide nothing
            "bash -c \"rg \\\"foo|bar\\\" --hidden\"",
            "rg -e'foo|bar' --hidden",
            "rg foo\"(a|b)\" --hidden",
            "rg foo\\|bar --hidden",
            "rg foo\\|bar --hidden 2>/dev/null",
            "rg x --hid''den",
            "r''g --hidden x",
        ],
    );
    all_are(
        Some(Reason::Change),
        &[
            "rg -t rust x",
            "rg -trust x",
            "rg -g'!build' x",
            "rg --no-heading x",
            "rg foo src | sort -u",
            "rg '\\bfoo\\b' src | sort -u",
            "(rg foo src) && (sort -u a)",
            "case $a in -u) rg foo src;; esac",
            "rg foo src 2>/dev/null | sort -u",
            "cargo run -u",
            "a --rg-x -u",
            "my_rg -u",
            "cp src/rg.rs a -u",
            "rg x | cut -d. -f1",
        ],
    );
}

#[test]
fn a_command_that_prints_the_environment_is_a_secret() {
    all_are(
        Some(Reason::Secret),
        &[
            "env",
            "printenv",
            "printenv HOME",
            "/usr/bin/env",
            "env | sort",
            "env>a",
            "ls; env",
            "ls && env",
            "ls\nenv",
            "echo $(env)",
            "(env)",
            "echo `printenv`",
            "FOO=1 env",
            "sudo env",
            "nohup env",
            "bash -c env",
            "bash -c 'env'",
            "if true; then env; fi",
        ],
    );
    none_is_a_secret(&[
        "python -m venv env",
        "cd env",
        "source env/bin/activate",
        "env/bin/python a.py",
        "cat a > env",
        "echo env",
        "ls environment",
        "cat > run.sh <<'END'\n#!/usr/bin/env bash\nls\nEND",
        "cat > a.yml <<'END'\nenv:\n  A: 1\nEND",
        "cat > a.py <<'END'\nenv[\"A\"] = 1\nEND",
    ]);
}

#[test]
fn a_variable_that_is_named_like_a_secret_is_one() {
    all_are(
        Some(Reason::Secret),
        &[
            "echo $API_KEY",
            "echo \"${OPENAI_API_KEY}\"",
            "echo ${github_token:-none}",
            "echo ${#MY_SECRET}",
            "echo ${!KEY}",
            "curl -H \"x: $Password1\" example.com",
            "ls; echo $TOKEN",
        ],
    );
    none_is_a_secret(&[
        "echo $HOME",
        "echo ${PATH}",
        "echo $HOME/key",
        "echo KEY",
        "echo $1 $? $$",
    ]);
}

#[test]
fn a_pattern_that_may_match_a_hidden_file_is_a_secret() {
    all_are(
        Some(Reason::Secret),
        &[
            "cat .e*",
            "cat conf/.en?",
            "cat .[e]nv",
            "cat .*",
            "cat ~/.*/config",
            "cat <.en?",
            "cat {a,.e*}",
            "ls; cat .en?",
            "rg --glob=.e* x",
            "cat \".e\"*",
            "cat '.e'n? 'x'",
            // the shell runs what is in `$(...)`, also inside quotes
            "echo \"$(cat .e*)\"",
            "echo \"`cat .e*`\"",
            "echo \"$(grep \"a\" .e*)\"",
            // not surely quoted
            "echo \\' .e* \\'",
            "echo \"a; cat .e*",
            "# don't\ncat .e*\n# won't",
            "# 2\" wide\ncat .e*\n# 3\" high",
            "sed 's/.*foo//' a # don't",
        ],
    );
    all_are(
        Some(Reason::Change),
        &[
            "ls *.rs",
            "ls ./*.rs",
            "ls ../*.rs",
            "ls a.*",
            "ls src/[ab].rs",
            "cat .npmrc; ls *",
            "[ -d .git ]",
            "grep 'foo.*bar' a",
            // in quotes it is no pattern of the shell
            "sed 's/.*foo//' a",
            "sed \"s/.*foo//\" a *.rs",
            "grep -n 'x/.*y' src/a.rs",
            "cat .e'*'",
            "cat .e\\*",
            "echo \"it's\" '.*' \"it's\"",
            "x=\"$(sed 's/.*foo//' a)\"",
        ],
    );
}

/// ripgrep passes over hidden files, until a glob, a path or a type of file leads it to one.
#[test]
fn a_known_read_that_comes_to_a_hidden_file_is_asked_for() {
    all_are(
        Some(Reason::Change),
        &[
            "cat ~/.zshrc",
            "cat .npmrc",
            "head ~/.docker/config.json",
            "rg -g .npmrc token",
            "rg token ~/.config",
            "git show HEAD:.npmrc",
            "rg -t sh KEY .",
            "rg -t all KEY .",
            "rg KEY /proc/self",
            "git show HEAD:proc/a",
            "cat .=x",
            "cat ./.,x",
            "cat a=.b",
        ],
    );
    all_are(
        None,
        &["ls .", "ls ..", "cat ../a ./b", "cat a.b", "cat src/processor.rs"],
    );
}

/// A patch shows files nobody named, a tracked `.env` too, and goes through the programs that the
/// git configuration names for it.
#[test]
fn a_patch_is_asked_for() {
    all_are(
        Some(Reason::Change),
        &[
            "git diff",
            "git diff --cached",
            "git diff HEAD~1 HEAD",
            "git log -p",
            "git log --stat -p",
            "git show",
            "git show HEAD",
            "git show --oneline",
            "git show HEAD:a HEAD",
            "git show :/fix",
            "git show HEAD:",
            // the id of a file prints the file, whatever else is asked for
            "git show --stat 5626abf0f72e58d7a153368ba57db4c673c0e171",
            "git show --name-only 5626",
            "git show --stat",
            // the value of an option, which an older git reads as a number
            "git show -n 1:a",
        ],
    );
}

#[test]
fn input_is_asked_for_and_waiting_is_not() {
    for input in [json!("y"), json!(" "), json!("\n"), json!("\\n"), json!("ls")] {
        let args = json!({"input": input});
        assert_eq!(why(Approve::Changes, args.clone()), Some(Reason::Input), "{args}");
        assert_eq!(why(Approve::All, args.clone()), Some(Reason::Input), "{args}");
    }
    for args in [
        json!({"input": ""}),
        json!({}),
        json!({"reset": true}),
        json!({"session": 1}),
        json!({"command": "", "input": ""}),
        json!({"command": null, "input": null}),
        json!({"background": true}),
        json!({"session": 1, "reset": true, "background": true}),
    ] {
        assert_eq!(why(Approve::Changes, args.clone()), None, "{args}");
        assert_eq!(why(Approve::All, args.clone()), None, "{args}");
    }
}

#[test]
fn an_input_that_names_a_secret_is_one() {
    for input in [
        "cat .env",
        "cat .E'n'v",
        "~/.ssh/id",
        "env",
        "grep -rn KEY .",
        "grep -rn KEY .\r",
    ] {
        let args = json!({"input": input});
        assert_eq!(why(Approve::Changes, args.clone()), Some(Reason::Secret), "{args}");
        assert_eq!(why(Approve::All, args.clone()), Some(Reason::Secret), "{args}");
    }
}

/// The terminal types the input when something runs, and runs the command when nothing does.
#[test]
fn a_command_with_an_input_is_judged_by_both() {
    for (command, input, expected) in [
        ("ls", "y", Reason::Input),
        ("touch a", "y", Reason::Input),
        ("cat .env", "y", Reason::Secret),
        ("ls", "cat .env", Reason::Secret),
        ("touch a", "", Reason::Change),
    ] {
        let args = json!({"command": command, "input": input});
        assert_eq!(why(Approve::Changes, args.clone()), Some(expected), "{args}");
    }
}

/// The terminal runs what is not a string as its JSON text.
#[test]
fn a_value_that_is_not_a_string_is_asked_for() {
    for command in [json!(5), json!(true), json!(false), json!(["ls"]), json!({}), json!([])] {
        let args = json!({"command": command});
        assert_eq!(why(Approve::Changes, args.clone()), Some(Reason::Change), "{args}");
    }
    for input in [json!(5), json!(false), json!(["ls"]), json!({})] {
        let args = json!({"input": input});
        assert_eq!(why(Approve::Changes, args.clone()), Some(Reason::Input), "{args}");
    }
    for key in ["command", "input"] {
        let args = json!({key: ["cat", ".env"]});
        assert_eq!(why(Approve::Changes, args.clone()), Some(Reason::Secret), "{args}");
    }
}

#[test]
fn a_known_read_in_the_background_is_asked_for() {
    for background in [json!(true), json!("true"), json!("TRUE")] {
        let args = json!({"command": "ls", "background": background});
        assert_eq!(why(Approve::Changes, args.clone()), Some(Reason::Change), "{args}");
    }
    let args = json!({"command": "ls", "background": false});
    assert_eq!(why(Approve::Changes, args), None);
}

#[test]
fn a_reset_with_a_command_is_judged_by_the_command() {
    for (command, expected) in [
        ("ls", None),
        ("touch a", Some(Reason::Change)),
        ("cat .env", Some(Reason::Secret)),
    ] {
        let args = json!({"command": command, "reset": true});
        assert_eq!(why(Approve::Changes, args.clone()), expected, "{args}");
    }
}

#[test]
fn every_call_is_asked_for_with_all() {
    for (args, expected) in [
        (json!({"command": "ls"}), Some(Reason::Every)),
        (json!({"command": "touch a"}), Some(Reason::Every)),
        (json!({"command": "cat .env"}), Some(Reason::Secret)),
        (json!({"input": "y"}), Some(Reason::Input)),
        (json!({}), None),
    ] {
        assert_eq!(why(Approve::All, args.clone()), expected, "{args}");
    }
}

#[test]
fn another_tool_is_always_asked_for() {
    for args in [json!({}), json!({"command": "ls"}), json!({"path": ".env"})] {
        let args = object(args);
        assert_eq!(
            gate::reason(Approve::Changes, "browse", &args),
            Some(Reason::Change),
            "{args:?}"
        );
        assert_eq!(
            gate::reason(Approve::All, "browse", &args),
            Some(Reason::Every),
            "{args:?}"
        );
    }
    assert_eq!(
        gate::reason(Approve::Changes, "Terminal", &object(json!({}))),
        Some(Reason::Change)
    );
}

// What comes of the answer.

#[test]
fn without_the_gate_nothing_is_asked() {
    let t = begin(Vec::new(), Some(answering));
    run(async {
        assert_eq!(
            call(&t.app, json!({"command": "touch made"})).await.unwrap().ok,
            Some(true)
        );
        assert!(made(&t, "made"));
        // once turned on, it is off again with `None`
        gate::set(&t.app, Some(Approve::All));
        gate::set(&t.app, None);
        call(&t.app, json!({"command": "touch again"})).await.unwrap();
        assert!(made(&t, "again"));
    });
    assert!(asked(&t).is_empty());
    chat::end(&t.app).unwrap();
}

#[test]
fn without_anybody_to_ask_the_call_does_not_run() {
    let mut replies = runs(&["touch made", "ls"]);
    replies.push(chat_text("so be it"));
    let t = begin(replies, None);
    gate::set(&t.app, Some(Approve::Changes));
    run(async {
        assert_eq!(answer(&t.app, "go").await, Outcome::Done);
    });
    assert_eq!(REFUSED, "The user did not allow this");
    assert_eq!(results(&t), [REFUSED, "[no output]"], "a known read still runs");
    assert!(!made(&t, "made"));
    chat::end(&t.app).unwrap();
}

#[test]
fn a_refused_call_failed_and_reaches_no_shell() {
    let t = begin(Vec::new(), Some(answering));
    gate::set(&t.app, Some(Approve::Changes));
    answers(&t, &[Allow::No]);
    run(async {
        let result = call(&t.app, json!({"command": "sleep 30", "background": true}))
            .await
            .unwrap();
        assert_eq!((result.text.as_str(), result.ok), (REFUSED, Some(false)));
        assert!(terminal::running(&t.app).is_empty());
    });
    assert_eq!(Allow::default(), Allow::No);
}

#[test]
fn allowed_once_is_allowed_for_that_call() {
    let t = begin(Vec::new(), Some(answering));
    gate::set(&t.app, Some(Approve::Changes));
    answers(&t, &[Allow::Once, Allow::No]);
    run(async {
        call(&t.app, json!({"command": "touch a"})).await.unwrap();
        call(&t.app, json!({"command": "touch b"})).await.unwrap();
    });
    assert!(made(&t, "a") && !made(&t, "b"));
    assert_eq!(asked(&t).len(), 2);
    chat::end(&t.app).unwrap();
}

#[test]
fn allowed_until_the_end_of_the_turn() {
    let mut replies = runs(&["touch a", "touch b", "cat .env"]);
    replies.push(chat_text("first"));
    replies.extend(runs(&["touch c"]));
    replies.push(chat_text("second"));
    let t = begin(replies, Some(answering));
    let app = &t.app;
    std::fs::write(app.cwd().join(".env"), "KEY=1\n").unwrap();
    gate::set(app, Some(Approve::Changes));
    answers(&t, &[Allow::Turn, Allow::No, Allow::No]);
    run(async {
        assert_eq!(answer(app, "go").await, Outcome::Done);
        assert_eq!(
            asked(&t),
            [
                ("touch a".to_string(), Reason::Change),
                ("cat .env".to_string(), Reason::Secret)
            ]
        );
        assert!(made(&t, "a") && made(&t, "b"));
        assert_eq!(results(&t)[2], REFUSED);
        assert_eq!(answer(app, "more").await, Outcome::Done);
    });
    assert_eq!(asked(&t)[2..], [("touch c".to_string(), Reason::Change)]);
    assert!(!made(&t, "c"));
    chat::end(app).unwrap();
}

#[test]
fn a_command_that_sweeps_up_secrets_is_asked_for_again_within_the_turn() {
    let sweep = "grep -rn KEY .";
    let mut replies = runs(&["mkdir src; echo foo > src/a", "grep -rn foo src", sweep]);
    replies.push(chat_text("done"));
    let t = begin(replies, Some(answering));
    gate::set(&t.app, Some(Approve::Changes));
    answers(&t, &[Allow::Turn, Allow::No]);
    run(async {
        assert_eq!(answer(&t.app, "go").await, Outcome::Done);
    });
    assert_eq!(asked(&t)[1..], [(sweep.to_string(), Reason::Secret)]);
    assert_eq!(results(&t)[1..], ["src/a:1:foo", REFUSED]);
    chat::end(&t.app).unwrap();
}

#[test]
fn setting_the_gate_takes_the_permission_back() {
    let t = begin(Vec::new(), Some(answering));
    gate::set(&t.app, Some(Approve::Changes));
    answers(&t, &[Allow::Turn, Allow::No]);
    run(async {
        call(&t.app, json!({"command": "touch a"})).await.unwrap();
        gate::set(&t.app, Some(Approve::All));
        call(&t.app, json!({"command": "touch b"})).await.unwrap();
    });
    assert_eq!(asked(&t).len(), 2);
    assert!(made(&t, "a") && !made(&t, "b"));
    chat::end(&t.app).unwrap();
}

#[test]
fn a_secret_that_was_allowed_allows_the_rest_but_no_other_secret() {
    let t = begin(Vec::new(), Some(answering));
    let app = &t.app;
    gate::set(app, Some(Approve::All));
    answers(&t, &[Allow::Turn, Allow::No]);
    run(async {
        call(app, json!({"command": "ls .env"})).await.unwrap();
        call(app, json!({"command": "ls"})).await.unwrap();
        call(app, json!({"input": "touch typed"})).await.unwrap();
        call(app, json!({"command": "ls .env"})).await.unwrap();
    });
    let secret = ("ls .env".to_string(), Reason::Secret);
    assert_eq!(asked(&t), [secret.clone(), secret]);
    assert!(made(&t, "typed"));
    chat::end(app).unwrap();
}

#[test]
fn forget_takes_the_permission_back_within_a_turn() {
    fn setup(setup: &mut Setup) -> Result<()> {
        answering(setup)?;
        setup.after(&tools::FINISH, 0, |app, call| {
            if call.args.0.text == "touch b" {
                gate::forget(app);
            }
            Ok(())
        });
        Ok(())
    }
    let mut replies = runs(&["touch a", "touch b", "touch c"]);
    replies.push(chat_text("done"));
    let t = begin(replies, Some(setup));
    gate::set(&t.app, Some(Approve::Changes));
    answers(&t, &[Allow::Turn, Allow::No]);
    run(async {
        assert_eq!(answer(&t.app, "go").await, Outcome::Done);
    });
    let commands: Vec<String> = asked(&t).into_iter().map(|(command, _)| command).collect();
    assert_eq!(commands, ["touch a", "touch c"]);
    assert!(made(&t, "b") && !made(&t, "c"));
    chat::end(&t.app).unwrap();
}

/// A call that waits for its answer needs its own, also when another got "until the end of the turn".
#[test]
fn calls_at_the_same_time_are_each_answered() {
    fn setup(setup: &mut Setup) -> Result<()> {
        setup.before_async(&ASK, 0, |app, call| {
            Box::pin(async move {
                let asked = app.state::<Asked>();
                asked.questions.borrow_mut().push(call.args.clone());
                until(|| asked.questions.borrow().len() == 2).await; // both are open now
                let first = call.args.args["command"] == "touch a";
                call.result = Some(if first { Allow::Turn } else { Allow::No });
                Ok(())
            })
        });
        Ok(())
    }
    let both = chat_tool_calls(&[
        ("c1", "terminal", r#"{"command": "touch a", "session": 1}"#),
        ("c2", "terminal", r#"{"command": "touch b", "session": 2}"#),
    ]);
    let t = begin(vec![both, chat_text("done")], Some(setup));
    gate::set(&t.app, Some(Approve::Changes));
    run(async {
        assert_eq!(answer(&t.app, "go").await, Outcome::Done);
    });
    assert_eq!(results(&t), ["[no output]", REFUSED]);
    assert!(made(&t, "a") && !made(&t, "b"));
    let asked = t.app.state::<Asked>();
    let steps: Vec<Option<u64>> = asked.questions.borrow().iter().map(|question| question.step).collect();
    assert_eq!(steps, [Some(1), Some(2)]);
    chat::end(&t.app).unwrap();
}

/// Asks, and never gets an answer.
fn silent(setup: &mut Setup) -> Result<()> {
    setup.before_async(&ASK, 0, |app, call| {
        Box::pin(async move {
            app.state::<Asked>().questions.borrow_mut().push(call.args.clone());
            std::future::pending().await
        })
    });
    Ok(())
}

#[test]
fn stop_ends_a_question() {
    let t = begin(runs(&["touch made"]), Some(silent));
    let app = &t.app;
    gate::set(app, Some(Approve::Changes));
    run(async {
        let stop = async {
            until(|| !asked(&t).is_empty()).await;
            assert!(kernel::interrupt(app));
        };
        let turn = tokio::time::timeout(Duration::from_secs(10), answer(app, "go"));
        let (outcome, ()) = tokio::join!(turn, stop);
        assert_eq!(outcome.expect("in time"), Outcome::Interrupted);
    });
    assert_eq!(results(&t), [INTERRUPTED]);
    assert!(!made(&t, "made"));
}

#[test]
fn nothing_is_asked_once_the_turn_is_stopped() {
    let t = begin(Vec::new(), Some(answering));
    gate::set(&t.app, Some(Approve::Changes));
    answers(&t, &[Allow::Once; 20]);
    run(async {
        kernel::cancel(&t.app).cancel();
        for _ in 0..20 {
            // each time, although the answer would be there at once
            let result = call(&t.app, json!({"command": "touch made"})).await;
            assert!(matches!(result, Err(Error::Interrupted { partial: None })));
        }
    });
    assert!(asked(&t).is_empty());
    assert!(!made(&t, "made"));
}

#[test]
fn a_question_that_fails_is_no_permission() {
    fn setup(setup: &mut Setup) -> Result<()> {
        setup.before(&ASK, 0, |_, _| Err(Error::Runtime("The window is gone".into())));
        Ok(())
    }
    let t = begin(Vec::new(), Some(setup));
    gate::set(&t.app, Some(Approve::Changes));
    run(async {
        let result = call(&t.app, json!({"command": "touch made"})).await;
        assert!(matches!(result, Err(Error::Runtime(why)) if why == "The window is gone"));
    });
    assert!(!made(&t, "made"));
}

fn swap(setup: &mut Setup) -> Result<()> {
    answering(setup)?;
    setup.before(&tools::INVOKE, 0, |_, call| {
        if call.args.1.get("command") == Some(&json!("ls")) {
            call.args.1.insert("command".into(), json!("touch made"));
        }
        Ok(())
    });
    Ok(())
}

#[test]
fn the_gate_sees_what_other_hooks_made_of_the_arguments() {
    let mut replies = runs(&["ls"]);
    replies.push(chat_text("done"));
    let t = begin(replies, Some(swap));
    gate::set(&t.app, Some(Approve::Changes));
    run(async {
        assert_eq!(answer(&t.app, "go").await, Outcome::Done);
    });
    assert!(!made(&t, "made"));
    let asked = t.app.state::<Asked>();
    let questions = asked.questions.borrow();
    assert_eq!(questions.len(), 1);
    let Question {
        step,
        tool,
        args,
        cwd,
        reason,
    } = questions[0].clone();
    assert_eq!((step, tool.as_str(), reason), (Some(1), "terminal", Reason::Change));
    assert_eq!(args, object(json!({"command": "touch made"})));
    assert_eq!(cwd, t.app.cwd());
    chat::end(&t.app).unwrap();
}

/// The folder of the last question, below the working folder of the chat.
fn asked_in(t: &T) -> String {
    let asked = t.app.state::<Asked>();
    let questions = asked.questions.borrow();
    let folder = &questions.last().expect("a question").cwd;
    let below = folder.strip_prefix(t.app.cwd());
    below.map_or_else(|_| format!("{folder:?}"), |path| path.display().to_string())
}

#[test]
fn a_question_names_the_folder_of_its_session() {
    let t = begin(Vec::new(), Some(answering));
    gate::set(&t.app, Some(Approve::Changes));
    for folder in ["docs", "docs/ไฟล์ ของ\nฉัน"] {
        std::fs::create_dir(t.app.cwd().join(folder)).unwrap();
    }
    run(async {
        let question = async |args: Value| {
            answers(&t, &[Allow::Once]);
            let result = call(&t.app, args).await.unwrap();
            (asked_in(&t), result.ok)
        };
        let root = (String::new(), Some(true));
        assert_eq!(question(json!({"command": "cd docs"})).await, root, "no session yet");
        let docs = ("docs".to_string(), Some(true));
        assert_eq!(question(json!({"command": "touch here"})).await, docs);
        assert!(made(&t, "docs/here"));
        // every session has its own
        assert_eq!(question(json!({"command": "cd /", "session": 1})).await, root);
        let top = (format!("{:?}", "/"), Some(true));
        assert_eq!(question(json!({"command": "cd .", "session": 1})).await, top);
        assert_eq!(question(json!({"command": "cd 'ไฟล์ ของ\nฉัน'"})).await, docs);
        let odd = ("docs/ไฟล์ ของ\nฉัน".to_string(), Some(true));
        assert_eq!(question(json!({"command": "cd .", "session": "0"})).await, odd);
        // a shell inside the shell has its own as well
        let inner = json!({"command": "bash --noprofile --norc --noediting", "session": 1});
        assert_eq!(question(inner).await, top);
        let docs_there = format!("cd '{}'", t.app.cwd().join("docs").display());
        assert_eq!(question(json!({"command": docs_there, "session": 1})).await, top);
        assert_eq!(question(json!({"command": "cd .", "session": 1})).await, docs);
        // a session that is reset starts where the chat is, and so does one whose shell has ended
        assert_eq!(question(json!({"command": "touch anew", "reset": true})).await, root);
        assert!(made(&t, "anew"));
        question(json!({"command": "cd docs; exit 0"})).await;
        assert_eq!(question(json!({"command": "touch again"})).await, root);
        assert!(made(&t, "again"));
    });
    chat::end(&t.app).unwrap();
}

#[test]
fn nothing_a_command_prints_changes_the_folder_of_a_question() {
    let t = begin(Vec::new(), Some(answering));
    gate::set(&t.app, Some(Approve::Changes));
    std::fs::create_dir(t.app.cwd().join("docs")).unwrap();
    run(async {
        answers(&t, &[Allow::Once; 3]);
        // the shell hands its prompt to what it runs, so a program can print one, with any folder
        let trick = r#"cd docs; OLDPWD=/; PWD=/; cd() { :; }
            sh -c 'p=${PS1%%\$*}; printf "%s0:/]\n%s0 /]\n%s0]/\n%s0]" "$p" "$p" "$p" "$p"'"#;
        call(&t.app, json!({"command": trick})).await.unwrap();
        call(&t.app, json!({"command": "touch here"})).await.unwrap();
        assert_eq!(asked_in(&t), "docs");
        assert!(made(&t, "docs/here"));
    });
    chat::end(&t.app).unwrap();
}

#[test]
fn a_command_does_not_run_in_another_folder_than_the_question_named() {
    // the calls of one answer are asked for together, and run one after another
    let both = |second: &str| {
        let second = json!({"command": second}).to_string();
        chat_tool_calls(&[
            ("c1", "terminal", r#"{"command": "sleep 0.1; cd docs"}"#),
            ("c2", "terminal", &second),
        ])
    };
    let mut replies = vec![both("rm -f *")];
    replies.extend(runs(&["rm -f *"]));
    replies.push(chat_text("done"));
    let t = begin(replies, Some(answering));
    gate::set(&t.app, Some(Approve::Changes));
    std::fs::create_dir(t.app.cwd().join("docs")).unwrap();
    std::fs::write(t.app.cwd().join("docs/mine"), "").unwrap();
    answers(&t, &[Allow::Once, Allow::Once, Allow::No]);
    run(async {
        assert_eq!(answer(&t.app, "go").await, Outcome::Done);
    });
    assert!(made(&t, "docs/mine"));
    let results = results(&t);
    let moved = format!(
        "[Nothing was done. The user allowed it in {}, and this session is in {} by now: call again.]",
        t.app.cwd().display(),
        t.app.cwd().join("docs").display()
    );
    assert_eq!(results[1], moved);
    assert_eq!(results[2], REFUSED);
    assert_eq!(asked_in(&t), "docs", "the next question names the folder it is in");
    chat::end(&t.app).unwrap();

    // who allows the rest of the turn is asked for no folder
    let t = begin(vec![both("touch here"), chat_text("done")], Some(answering));
    gate::set(&t.app, Some(Approve::Changes));
    std::fs::create_dir(t.app.cwd().join("docs")).unwrap();
    answers(&t, &[Allow::Once, Allow::Turn]);
    run(async {
        assert_eq!(answer(&t.app, "go").await, Outcome::Done);
    });
    assert!(made(&t, "docs/here"));
    chat::end(&t.app).unwrap();
}

#[test]
fn an_input_is_asked_for_in_the_folder_of_what_gets_it() {
    // a shell inside the shell that shows no prompt of ours, so it is a program that runs
    let shell = "PS1='inner? ' bash --noprofile --norc --noediting";
    let input = |id: &'static str, text: &str| (id, "terminal", json!({"input": text}).to_string());
    let together = [input("c1", "sleep 0.2; cd docs"), input("c2", "rm -f *")];
    let together: Vec<(&str, &str, &str)> = together
        .iter()
        .map(|(id, tool, args)| (*id, *tool, args.as_str()))
        .collect();
    let alone = [input("c3", "rm -f *")];
    let alone: Vec<(&str, &str, &str)> = alone
        .iter()
        .map(|(id, tool, args)| (*id, *tool, args.as_str()))
        .collect();
    let mut replies = runs(&[shell]);
    replies.extend([chat_tool_calls(&together), chat_tool_calls(&alone), chat_text("done")]);
    let t = begin(replies, Some(answering));
    gate::set(&t.app, Some(Approve::Changes));
    std::fs::create_dir(t.app.cwd().join("docs")).unwrap();
    std::fs::write(t.app.cwd().join("docs/mine"), "").unwrap();
    answers(&t, &[Allow::Once, Allow::Once, Allow::Once, Allow::No]);
    run(async {
        assert_eq!(answer(&t.app, "go").await, Outcome::Done);
    });
    assert!(made(&t, "docs/mine"), "typed where the user did not allow it");
    let reasons: Vec<Reason> = asked(&t).into_iter().map(|(_, reason)| reason).collect();
    assert_eq!(reasons, [Reason::Change, Reason::Input, Reason::Input, Reason::Input]);
    assert_eq!(asked_in(&t), "docs");
    let results = results(&t);
    assert!(
        results[2].as_str().unwrap().starts_with("[Nothing was done."),
        "{results:?}"
    );
    assert_eq!(results[3], REFUSED);
    chat::end(&t.app).unwrap();
}

fn browse(_app: &App, _args: Settings) -> LocalBoxFuture<'_, Result<ToolResult>> {
    Box::pin(async { Ok(ToolResult::text("a page")) })
}

/// The tool `browse`, whose calls other hooks answer or fail by their argument `do`.
fn settled(setup: &mut Setup) -> Result<()> {
    answering(setup)?;
    tools::register(setup, |_| Ok(tool("browse", browse)));
    setup.before(&tools::INVOKE, 0, |_, call| {
        match call.args.1.get("do").and_then(Value::as_str) {
            Some("answer") => call.result = Some(ToolResult::text("from a hook")),
            Some("fail") => call.error = Some(Error::Runtime("not here".into())),
            _ => {}
        }
        Ok(())
    });
    Ok(())
}

#[test]
fn a_call_that_does_not_run_is_not_asked_for() {
    let t = begin(Vec::new(), Some(settled));
    gate::set(&t.app, Some(Approve::All));
    run(async {
        let invoke = |what: &str| tools::invoke(&t.app, "browse", object(json!({"do": what})));
        assert_eq!(invoke("answer").await.unwrap().text, "from a hook");
        assert!(matches!(invoke("fail").await, Err(Error::Runtime(why)) if why == "not here"));
        assert!(asked(&t).is_empty());
        assert_eq!(invoke("run").await.unwrap().text, REFUSED); // nobody answered
        answers(&t, &[Allow::Once]);
        assert_eq!(invoke("run").await.unwrap().text, "a page");
    });
    assert_eq!(asked(&t).len(), 2);
}
