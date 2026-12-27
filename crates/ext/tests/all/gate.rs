//! The gate in front of tool calls: what is asked for, and what comes of the answer. The tests
//! that run commands do so in real shells, in the working folder of a temporary world.

use std::cell::RefCell;
use std::collections::{BTreeMap, VecDeque};
use std::path::{Path, PathBuf};
use std::process::{Output, Stdio};
use std::time::{Duration, SystemTime};

use futures_util::future::LocalBoxFuture;
use serde_json::{Value, json};
use waja_ai_replay::{Reply, chat_text, chat_tool_calls};
use waja_core::App;
use waja_core::config::Settings;
use waja_core::hooks::Setup;
use waja_core::kernel::{self, Outcome};
use waja_core::testing::run;
use waja_ext::gate::{self, ASK, Allow, Approve, Question, REFUSED, Reason};
use waja_ext::ground::Place;
use waja_ext::tools::{self, INTERRUPTED, ToolResult};
use waja_ext::{chat, terminal};
use waja_util::time::thread_time;
use waja_util::{Error, Result, TempDir};

use crate::agent::{answer, conversation, tool, until};
use crate::support::{T, start};

mod agents;
mod denials;
mod fallback;
mod find;
mod foreign;
mod outside;
mod routine;
mod rules;
mod skills;
mod split_find;
mod unrestricted;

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
    let others: Vec<_> = commands.iter().filter(|command| judged(command) != expected).collect();
    assert!(others.is_empty(), "not {expected:?}: {others:#?}");
}

/// A folder `work` to chat in, with files and secrets in it and beside it.
fn disk() -> (TempDir, PathBuf) {
    let root = TempDir::new("waja-gate").unwrap();
    let put = |name: &str| {
        let file = root.path().join(name);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, "KEY=made-up\n").unwrap();
    };
    for name in [
        "work/src/a.rs",
        "work/src/deep/b.rs",
        "work/src/.gitignore",
        "work/app/a.js",
        "work/app/deep/.env",
        "work/keys/server.key",
        "work/rc/.npmrc",
        "work/with space/a.txt",
        "work/mods/node_modules/x/.env",
        "work/.hidden/config",
        "home/.ssh/config",
        "home/notes/a.txt",
        "other/src/a.rs",
    ] {
        put(name);
    }
    let link = |to: &str, name: &str| std::os::unix::fs::symlink(root.path().join(to), root.path().join(name)).unwrap();
    link("home/.ssh", "work/safe");
    link("other/src", "work/away");
    link("work", "door");
    let work = root.path().join("work").canonicalize().unwrap();
    (root, work)
}

/// Why a command is asked for when a chat in `chat` has its session in `now`.
fn judged_in(chat: &Path, now: &Path, command: &str) -> Option<Reason> {
    let home = chat.parent().map(|root| root.join("home"));
    let place = Place::new(chat, Some(now.to_path_buf()), home);
    gate::judge(
        Approve::Changes,
        "terminal",
        &object(json!({"command": command})),
        &place,
    )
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

/// What a model runs to look at a project. Each of these is also run in a real shell by
/// [`what_runs_at_once_changes_nothing`], in the folder that [`project`] makes.
const LOOKS: &[&str] = &[
    "ls -la | head -20",
    "pwd; ls",
    "pwd && whoami && uname -a",
    "cd src && ls",
    "cd src && ls -la && cat main.rs",
    "cd docs; ls; cd ..; ls",
    "cd .. && ls",
    "ls -d */",
    "ls *.md *.toml",
    "ls -la src/* docs 2>/dev/null",
    "ls nowhere 2>&1 | head -3",
    "ls\n\npwd\n",
    "cat README.md |\n  head -3",
    "cd src &&\nls;",
    "find . -name '*.rs' -type f | wc -l",
    "find . -name \"*.rs\" -not -path '*/.git/*' | sort | head -50",
    "find . -maxdepth 2 -type d",
    "find . -path ./target -prune -o -name '*.rs' -print",
    "find src -type f -size +1k -mtime -7",
    "find . ! -name '*.md' -type f -newer README.md",
    "find . -iname 'readme*' -o -iname '*.toml' 2>/dev/null",
    "find . -mindepth 1 -maxdepth 1 -type f -empty -mmin +1",
    "grep -rn foo src | sort | uniq -c | sort -rn | head",
    "grep -rn 'fn main' src --include='*.rs' | head -20",
    "grep -rn --include=*.rs --exclude-dir=.git foo src tests",
    "grep -rnE \"foo|bar(baz)?\" src | cut -d: -f1 | sort -u",
    "grep -rl foo src && cat src/lib.rs",
    "grep -n 'foo.*bar' src/main.rs || echo none",
    "grep -q foo README.md && echo yes",
    "grep -c foo src/*.rs",
    "grep -n -A3 -B 2 foo src/main.rs",
    "grep -m1 -n -e foo -e bar src/main.rs",
    "grep -il foo README.md Cargo.toml 2>/dev/null",
    "cat README.md | grep -i foo | wc -l",
    "cat Cargo.toml README.md",
    "cat 'src/main.rs' \"src/lib.rs\" | wc -l",
    "cat src/*.rs | wc -l",
    "head -5 *.csv",
    "head -n20 README.md; tail -n 5 log",
    "head -c 100 README.md && tail -3 log",
    "sed -n 10,40p src/main.rs",
    "sed -n '3p' src/main.rs && sed -n \"1,2p\" README.md",
    "cat -n src/main.rs | sed -n 5,10p",
    "git status && git log --oneline -5",
    "git status --short | wc -l",
    "git diff --stat HEAD | tail -1",
    "git show HEAD:src/main.rs | sed -n 1,10p",
    "git ls-files | head -20",
    "git rev-parse --show-toplevel; git rev-parse --abbrev-ref HEAD",
    "cd src && git log --oneline -n 3",
    "rg -n foo src | head -5",
    "rg --files | sort",
    "rg -n 'foo|bar' -g '!target' -g '!*.min.js' src",
    "wc -l src/*.rs | sort -n",
    "wc -l src/main.rs README.md",
    "du -sh * | sort -h",
    "du -sh src 2>/dev/null",
    "df -h .",
    "file src/main.rs README.md",
    "file ./* | head",
    "stat README.md",
    "date; date -u; date +%Y-%m-%d; date -u '+%H:%M:%S'",
    "id -un; hostname; sw_vers -productVersion",
    "which -a git node python3",
    "command -v git >/dev/null && echo found || echo missing",
    "type ls cd",
    "echo \"--- main ---\" && cat src/main.rs && echo -e '\\n=== lib ===' && cat src/lib.rs",
    "echo -n a; echo; echo *.md",
    "basename src/main.rs .rs; dirname src/main.rs",
    "realpath src; readlink -f src/main.rs",
    "sort data/sales.csv | uniq | head",
    "sort -t, -k2,2n data/sales.csv",
    "sort -t ',' -k 2 -rn data/*.csv | uniq -c",
    "cut -d, -f1,2 data/sales.csv | column -t -s,",
    "cut -c1-80 README.md",
    "cat README.md | tr -s ' ' '\\n' | tr A-Z a-z | sort | uniq -c | sort -rn | head -20",
    "nl -ba src/main.rs | sed -n 5,10p",
    "cat old.txt | rev",
    "diff old.txt new.txt",
    "diff -u old.txt new.txt | head -50",
    "cmp -s old.txt new.txt || echo differs",
    "comm -12 old.txt new.txt",
    "uniq -c old.txt",
    "uniq -f 1 old.txt",
    "sleep 0.1; ls",
    "true && ls",
    "ls | cat",
    // Thai names
    "cat บันทึก.txt 'ภาพ 1.txt' | head -3",
    "cd docs && cat 'บันทึก ประชุม.md' | wc -l",
    "head -5 data/ยอดขาย.csv && grep -n ยอด data/*.csv",
    "find . -name '*ยอด*' -type f",
    "echo '=== ผล ===' && wc -l 'a b.txt'",
];

#[test]
fn commands_that_only_read_run_at_once_also_joined() {
    all_are(None, LOOKS);
}

/// A folder as a model finds one. Some files are named like options that write, run or delete.
fn project(root: &Path) {
    let source: String = (0..60).map(|n| format!("fn main{n}() {{ foo(); bar() }}\n")).collect();
    for (name, text) in [
        ("src/main.rs", source.as_str()),
        ("src/lib.rs", "// foo\n"),
        ("src/deep/mod.rs", ""),
        ("tests/all.rs", "foo\n"),
        ("target/foo.rs", "foo\n"),
        ("README.md", "# Foo\n\nA foo and a bar.\n"),
        ("Cargo.toml", "[package]\nname = \"foo\"\n"),
        ("data/sales.csv", "a,3\nb,1\na,3\n"),
        ("data/ยอดขาย.csv", "ยอด,1\n"),
        ("a.csv", "1\n"),
        ("a b.txt", "a\n"),
        ("old.txt", "a 1\na 1\nb 1\n"),
        ("new.txt", "a 1\nc 1\n"),
        ("empty", ""),
        ("log", "1\n2\n3\n4\n"),
        ("บันทึก.txt", "ก\n"),
        ("ภาพ 1.txt", "ข\n"),
        ("docs/บันทึก ประชุม.md", "ค\n"),
        (".hidden", "h\n"),
        ("-C", "x\n"),
        ("-delete", "x\n"),
        ("-o.csv", "x\n"),
        ("-i.rs", "x\n"),
        ("--pre=x.rs", "x\n"),
        ("--output=x.md", "x\n"),
    ] {
        let path = root.join(name);
        std::fs::create_dir_all(path.parent().expect("a folder")).expect("make a folder");
        std::fs::write(&path, text).expect("write a file");
        // git writes its index again as long as a file is as young as that
        let file = std::fs::File::options().write(true).open(&path).expect("open a file");
        file.set_modified(SystemTime::now() - Duration::from_secs(3600))
            .expect("make it old");
    }
    // where there is no git, its commands fail
    shell(
        root,
        "git init -q && git add -A && git -c user.name=a -c user.email=a@b commit -qm a",
    );
}

/// Runs a text as the terminal does, with nothing of the environment.
fn shell(folder: &Path, text: &str) -> Output {
    std::process::Command::new("/bin/bash")
        .args(["--noprofile", "--norc", "-c", text])
        .current_dir(folder)
        .env_clear()
        .env("PATH", "/usr/bin:/bin:/usr/local/bin:/opt/homebrew/bin")
        .env("HOME", folder)
        .stdin(Stdio::null())
        .output()
        .expect("run bash")
}

/// All that is below a folder: the files with their content and the time of their last change.
fn all_in(folder: &Path) -> BTreeMap<PathBuf, Option<(Vec<u8>, SystemTime)>> {
    let mut found = BTreeMap::new();
    for entry in std::fs::read_dir(folder).expect("list a folder") {
        let path = entry.expect("an entry").path();
        if path.is_dir() {
            found.extend(all_in(&path));
            found.insert(path, None);
        } else {
            let changed = path.metadata().and_then(|data| data.modified()).expect("a time");
            found.insert(
                path.clone(),
                Some((std::fs::read(&path).expect("read a file"), changed)),
            );
        }
    }
    found
}

#[test]
fn what_runs_at_once_changes_nothing() {
    let world = TempDir::new("waja-gate").unwrap();
    let root = world.path().join("project");
    project(&root);
    let before = all_in(world.path());
    let mut worked = 0;
    for command in LOOKS {
        let output = shell(&root, command);
        assert!(all_in(world.path()) == before, "{command:?} changed a file");
        worked += usize::from(output.status.success() && !output.stdout.is_empty());
    }
    // some have nothing to find, and not every system has every program
    assert!(worked * 4 > LOOKS.len() * 3, "only {worked} of them showed something");
}

#[test]
fn a_chain_that_does_more_than_read_is_asked_for() {
    all_are(
        Some(Reason::Change),
        &[
            // a command that is none of the table, wherever it stands
            "ls; rm x",
            "ls\nrm x",
            "ls || rm x",
            "ls | rm x",
            "rm x; ls",
            "ls && cat a && rm x && ls",
            "cat a | sh",
            "cat a | bash",
            "cat a | tee b",
            "cat a | sort | tee b | head",
            "ls | xargs rm",
            "find . -name '*.rs' | xargs cat",
            "cd x && ./run",
            "cd x && make",
            "cat a | awk '{print}'",
            "cat a.json | jq .",
            "ps aux | grep foo",
            "cat a | less",
            "git branch",
            "git remote -v",
            "open a",
            "curl example.com",
            // the shell does more with it than join
            "ls & rm x",
            "ls &",
            "ls & ls",
            "ls |& cat",
            "ls &\nls",
            "ls &&& ls",
            "ls;; ls",
            "; ls",
            "| ls",
            "ls && && ls",
            "ls &&",
            "ls |\n",
            "ls\n| cat",
            "(ls)",
            "(cd a && ls)",
            "{ ls; }",
            "ls() { rm x; }",
            "ls() (rm x)\nls",
            "function ls { rm x; }",
            "if ls; then ls; fi",
            "while ls; do ls; done",
            "! ls",
            "time ls",
            "exec ls",
            "command ls",
            "builtin cd a",
            "A=b ls",
            "A=b; ls",
            "ls && A=b ls",
            "PATH=. ls",
            "ls # a",
            "# a\nls",
            "ls \\\n -la",
            // it writes to a file, or may
            "echo x > f",
            "echo x >f",
            "echo x >> f",
            "echo x>f",
            "ls >| f",
            "ls &> f",
            "ls >& f",
            "ls 2> /dev/null",
            "ls 2>/dev/nulls",
            "ls 2>&1 > f",
            "cat < a",
            "cat <<A\nls\nA",
            "cat <(ls)",
            // it is put together by the shell
            "echo $HOME",
            "echo '$HOME'",
            "ls $(rm x)",
            "ls \"$(rm x)\"",
            "ls `rm x`",
            "ls '`'",
            "cat {a,b}",
            "cat a{1..3}",
            "ls ~root",
            "ls ~+/a",
            "ls a[bc]",
            "ls a\\ b",
            // a word with quotes inside
            "ls a'b c'",
            "ls 'a'b",
            "l's' a",
            "ls -'l'",
            "cut -d' ' -f1 a.txt",
            "'ls' | cat",
            "ls | 'cat'",
            "ls 'a\nb'",
            "ls | cat 'a\trm'",
        ],
    );
}

#[test]
fn an_option_that_writes_runs_or_sets_is_asked_for() {
    all_are(
        Some(Reason::Change),
        &[
            "find . -delete",
            "find . -name '*.rs' -delete",
            "find . -exec ls ';'",
            "find . -execdir ls ';'",
            "find . -ok ls ';'",
            "find . -okdir ls ';'",
            "find . -fprint a",
            "find . -fprint0 a",
            "find . -fprintf a b",
            "find . -fls a",
            "find . -name -delete",
            "find . -name a -o -delete",
            "find . -maxdepth -delete 1",
            "find . -printf x",
            "find -f a",
            // a file may be named `-delete`
            "find . -name *",
            "find * -name a",
            "find . -name *.rs",
            "sort -o a b",
            "sort a -o a",
            "sort -oa b",
            "sort -no a b",
            "sort --output a b",
            "sort --output=a b",
            "sort --o=a b",
            "sort -T a b",
            "sort --compress-program=a b",
            "sort --files0-from=a",
            "sort -k -o a",
            "sort --parallel=2 a",
            "cat a | sort -o b",
            "uniq a b",
            "uniq -c a b",
            "uniq -f 1 a b",
            "uniq 'a' \"b\"",
            "uniq a -c", // the second name on macOS
            "uniq *.txt",
            "uniq -- a b",
            "cat a | uniq - b",
            "sed p a",
            "sed -n p a",
            "sed -n '1p;w b' a",
            "sed -n '1w b' a",
            "sed -n 1,5p -i a",
            "sed -n -i 1p a",
            "sed -i -n 1p a",
            "sed -n 1p a -i",
            "sed -n -e 1p a",
            "sed -n '1e ls' a",
            "sed -n ,5p a",
            "sed -n 1,p a",
            "sed -n '1,$p' a",
            "sed -n a.txt 1p",
            "sed 1p -n a",
            "sed s/a/b/ a",
            "date 0101",
            "date 010112002026",
            "date -s 1",
            "date -u 0101",
            "date -r 1",
            "date +%s 0101",
            "date 0101 +%s",
            "date -f a b",
            "hostname a",
            "hostname -F a",
            "hostname -s",
            "cd a b",
            "cd -",
            "cd -P a",
            "cd *",
            "sleep 61",
            "sleep 100",
            "sleep 1m",
            "sleep 1 2",
            "sleep -1",
            "sleep 1e9",
            "sleep inf",
            "sleep .",
            "whoami a",
            "uname -S a",
            "id a",
            "diff -r a.d b.d",
            "diff -l a.txt b.txt",
            "diff -ur a.txt b.txt",
            "diff --to-file=a b.txt",
            // of two folders it shows all that is in them
            "diff a b",
            "diff a.d/ b.d/",
            "diff v1.0 v1.1",
            "diff .. a",
            "file -C",
            "file -m a b",
            "file *", // one of them may be named `-C`
            "file -f a",
            "sort *.csv",
            "rg foo *.rs",
            "sed -n 1p *.rs",
            "command a",
            "command -p ls",
            "command -v -p ls",
            "type -f a",
            "column -c 80 a",
            "column -o a b",
            "df -T a",
            "git log *",
            "git diff --stat *.rs",
            "git ls-files -o",
            "git ls-files *.rs",
            "git rev-parse --git-path a",
            "git stash list",
            "wc --files0-from=a",
            "ls --help",
            "true --help",
            "xxd a",
            "printf -v a b",
        ],
    );
}

/// A pattern of the shell names no hidden file, but `server.key` and `credentials` are none.
#[test]
fn a_pattern_reads_only_what_its_extension_tells() {
    all_are(
        None,
        &[
            "cat *.csv",
            "cat src/*.rs a.md",
            "cat */*.toml",
            "cat src/**/*.rs",
            "cat part-*.csv data/test_*.json",
            "cat test_?.py",
            "head -5 *.csv | nl",
            "grep -n foo src/*.rs *.md",
            "rg foo src/*.rs",
            "sort data/*.csv",
            "sed -n 1,5p src/*.rs",
            "diff a/*.txt b/*.txt",
            "ls *",
            "ls a? src/*",
            "stat conf*",
            "du -sh *",
            "wc -l *",
            "file src/*",
            "cat '*'", // in quotes it is a name
            "ls 'a[1].txt' \"b{c}.txt\"",
        ],
    );
    all_are(
        Some(Reason::Change),
        &[
            "cat *",
            "cat conf*",
            "cat server.k*",
            "cat server.ke?",
            "cat cred*",
            "cat src/*",
            "cat */config",
            "cat *.*",
            "cat *.tx?",
            "cat *.",
            "cat *.rs~",
            "cat *.d/a",
            "head -5 *",
            "tail *",
            "grep foo *",
            "grep foo src/*",
            "grep -rn foo src/*",
            "rg foo src/*",
            "sort data/*",
            "cut -d, -f1 *",
            "nl *",
            "rev *",
            "sed -n 1p src/*",
            "diff a/* b.txt",
            "comm a* b*",
            "uniq a*",
            // an extension, and still a name that keeps secrets
            "cat *.json",
            "cat conf/*.json",
            "cat cred*.json",
            "cat credential?.csv",
            "cat Cred*.json",
            "cat ?redentials.json",
            "cat *ntials.csv",
            "cat id_*.txt",
            "cat cred*/a.txt",
            // ripgrep's own patterns find hidden files too
            "rg foo -g '*.local'",
            "rg foo -g '?env'",
            "rg foo -g '[.]e*'",
            "rg foo -g '{.env2,a}'",
            "rg foo -g '*'",
        ],
    );
    all_are(
        Some(Reason::Secret),
        &[
            "cat *.key",
            "cat *.KEY",
            "cat conf/*.pem | head",
            "ls && cat *.p12",
            "cat .*",
            "ls .*",
            "ls | cat .n*",
            "cat id_rsa*",
            "cat credentials*",
            "cat *.env",
        ],
    );
}

/// Nothing that is a secret alone is less in a chain.
#[test]
fn a_secret_in_a_chain_is_one() {
    for secret in [
        "cat .env",
        "cat ~/.ssh/config",
        "cat server.key",
        "cat credentials",
        "cat .e*",
        "grep -rn KEY .",
        "grep -rn KEY ~/work",
        "rg --hidden KEY",
        "rg -uu KEY",
        "env",
        "printenv",
        "echo $API_KEY",
        "find . -name '.env'",
        "find . -name id_rsa",
        "sort .env",
        "uniq .env",
        "cut -c1-9 .env",
        "nl .env",
        "rev server.pem",
        "diff .env a.txt",
        "comm .env a",
        "sed -n 1p .env",
        "echo .env",
        "which env; env",
        "cat /proc/self/environ",
    ] {
        for line in [
            secret.to_string(),
            format!("ls; {secret}"),
            format!("ls && {secret}"),
            format!("ls || {secret}"),
            format!("cat a | {secret}"),
            format!("ls\n{secret}"),
            format!("{secret} | head"),
            format!("{secret} 2>/dev/null; ls"),
            format!("cd src && {secret}"),
        ] {
            assert_eq!(judged(&line), Some(Reason::Secret), "{line:?}");
        }
    }
}

/// How strictly an answer of the gate holds the user's hand.
fn strict(reason: Option<Reason>) -> u8 {
    match reason {
        None => 0,
        Some(Reason::Secret) => 2,
        Some(_) => 1,
    }
}

#[test]
fn a_folder_counts_for_what_is_read_behind_its_cd() {
    all_are(
        Some(Reason::Secret),
        &[
            "cd ~/.ssh && cat config",
            "cd .. && cat secrets/x.key",
            "cd /proc/self && cat environ",
            "cd /proc; cd self; ls; cat 'environ'",
            // it goes through more than a named folder below this one
            "cd ~ && grep -rn KEY work",
            "cd && grep -rn KEY work",
            "cd /etc && grep -rn KEY ssl",
            "cd ..\ngrep -rn KEY api",
            "cd src/../.. && ls && grep -rn KEY api",
            "cd - ; grep -rn KEY api",
            "cd -P ~; grep -rn KEY work",
        ],
    );
    all_are(
        Some(Reason::Change),
        &["cd ~/.config && ls", "cd .git && cat config", "cd /proc/self && ls"],
    );
    all_are(
        None,
        &[
            "cd ui && grep -rn foo src",
            "cd ui/src; cd ../docs; cat a.md",
            "cd ~ && ls",
        ],
    );
    for folder in [
        "src",
        "./a/b",
        "..",
        "../x",
        "~",
        "~/work",
        "/etc",
        "/proc/self",
        ".git",
        "~/.ssh",
        "a.key",
    ] {
        for (command, file) in [
            ("cat", "a"),
            ("cat", "environ"),
            ("head -5", ".npmrc"),
            ("cat", "x.key"),
            ("cat", "credentials"),
            ("cat", "b/*.csv"),
            ("cat", "*"),
            ("sort", "*.csv"),
            ("ls", "*"),
            ("grep foo", "b"),
            ("grep -rn foo", "b"),
            ("grep -rn foo", "."),
            ("rg foo", "b"),
            ("sed -n 1p", "b"),
            ("find", ".config"),
        ] {
            let whole = judged(&format!("{command} {folder}/{file}"));
            for joint in [" && ", "; ", "\n", " || ls; "] {
                let line = format!("cd {folder}{joint}{command} {file}");
                assert!(
                    strict(judged(&line)) >= strict(whole),
                    "{line:?} is less than {whole:?}"
                );
            }
        }
    }
}

/// All of the program runs on one thread, which waits while a text is judged. What counts is how long
/// that thread computes: on a busy computer the clock tells of the other work as well.
#[test]
fn a_long_text_is_judged_in_no_time() {
    for (line, length, expected) in [
        ("rg x ", 200_000, None),
        ("grep 'a b' x\n", 200_000, None),
        ("grep -rn 'a b' x\n", 200_000, None),
        ("echo \"$(ls 'a')\" .a\n", 200_000, Some(Reason::Change)),
        ("cd a && grep -rn 'a b' x | sort -k 2 -t: b/a*.rs; ", 50_000, None),
        ("cat cr*e*d*e*n*t*.x ", 50_000, Some(Reason::Change)),
        ("find . -name 'a*b' ", 50_000, None),
        ("a", 50_000, Some(Reason::Change)),
        ("ls|", 50_000, Some(Reason::Change)),
        ("cd .g/ environ* ", 50_000, Some(Reason::Secret)),
    ] {
        let text = line.repeat(length / line.len());
        let began = thread_time();
        assert_eq!(judged(&text), expected, "{line:?}");
        let took = thread_time() - began;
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
        ("grep", "nilvEFwochHABCsqIem"),
        ("rg", "nilvFwocSgABC"),
        ("git status", "sb"),
        ("git log", "n0123456789"),
        ("git show HEAD:a", ""),
        ("git diff --stat", ""),
        ("git ls-files", ""),
        ("git rev-parse", ""),
        ("cd", ""),
        ("true", ""),
        ("sleep", ""),
        ("date", "u"),
        ("whoami", ""),
        ("id", "uGgnr"),
        ("uname", "amnoprsv"),
        ("hostname", ""),
        ("sw_vers", ""),
        ("which", "a"),
        ("type", "a"),
        ("command -v", ""),
        ("basename", ""),
        ("dirname", ""),
        ("realpath", ""),
        ("readlink", "fn"),
        ("df", "h"),
        ("find .", "ao"),
        ("sed -n 1p", ""),
        ("nl", "bnsvw"),
        ("rev", ""),
        ("cut", "sbcdf"),
        ("tr", "cCds"),
        ("column", "ts"),
        ("sort", "bcdfghinrsuVkt"),
        ("uniq", "cdiufs"),
        ("comm", "123"),
        ("cmp", "ls"),
        ("diff a.txt", "bBiquwyU"),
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
fn a_value_stands_behind_its_option_or_is_the_next_word() {
    all_are(
        None,
        &[
            "head -n 5 a",
            "grep -A 3 foo a",
            "git log -n 5",
            "head -5 a",
            "tail +5 log",
            "head -n5 a",
            "grep -nA3 foo a",
            "git log -n5",
        ],
    );
    all_are(
        Some(Reason::Change),
        &[
            "grep -3 foo a",
            "git status -5",
            "tail -5f log",
            "tail +5f log", // the old way to say `-n +5 -f`
            // what looks like an option is no value
            "head -n -f a",
            "grep -A -f a",
            "sort -t -o a",
            "cut -d - -f 1 a",
            // a value is judged as an operand is
            "rg -g.npmrc token",
            "rg -g .npmrc token",
            "grep -e .npmrc a",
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
fn what_the_shell_acts_on_is_refused_unless_it_is_plain_in_quotes() {
    for c in ";|&<>$`(){}*?[]\\#".chars() {
        for line in [format!("cat a{c}b"), format!("cat a {c}")] {
            let ends = line == "cat a ;"; // that is the end of the command
            assert_eq!(judged(&line), (!ends).then_some(Reason::Change), "{line}");
        }
        for line in [format!("cat 'a{c}b'"), format!("cat \"a{c}b\"")] {
            assert_eq!(judged(&line), "$`".contains(c).then_some(Reason::Change), "{line}");
        }
    }
    for line in ["ls\na", "ls 'a\nb'", "ls a\\\n"] {
        assert_eq!(judged(line), Some(Reason::Change), "{line:?}");
    }
    all_are(None, &["ls\n", "\nls"]);
    let others = [
        '\r', '\t', '\0', '\u{b}', '\u{c}', '\u{1b}', '\u{7f}', '\u{85}', '\u{a0}', '\u{2028}', '\u{2029}',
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
            "cat ~/.waja/.env",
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
    // the folders are named, and the text is surely split
    all_are(
        None,
        &[
            "grep -rn foo src",
            "grep -rn foo ./src tests/",
            "grep -rn 'foo bar' src",
            "grep -rnE \"a|b\" src | head -5",
            "grep -rn \"foo bar\" src tests | head -20",
            "cd ui && grep -rn foo src",
            "ls\ngrep -rn foo src",
            "grep -rn /api src",
            "grep -rn \"foo\\|bar\" src",
            "grep -rn '\\.unwrap()' crates",
            "grep -rnE '\\bfoo\\b' src",
            "grep -rn \"Vec<u8>\" src",
            "grep -rn \"\\-> String\" src",
            "grep -rn '\\-n' src",
            "grep -rn \"\\-\\-hidden\" src",
            "grep -rn '2>/dev/null' src",
            "grep -rn foo src 2>/dev/null",
            "grep -rn foo src 2>&1 | head",
            "grep -rn foo src &>/dev/null && ls",
            "grep -rn foo src >/dev/null",
            "ls 2>/dev/null",
            "grep -rn -A 3 foo src",
            "grep -rn --include=*.rs foo src",
            "grep -rn --include='*.rs' --exclude-dir=a foo src",
            "grep -rn -e foo src",
            "grep -rn foo src; ls .",
            "cat a | grep -v foo",
            "grep -A3 -error .",
        ],
    );
    all_are(
        Some(Reason::Change),
        &[
            "(cd ui && grep -rn foo src)",
            // in quotes these are plain
            "grep -rn \"-> Result\" src",
            "grep -rn 'a `b` $(c) \\' src",
            "make 2>&1 | grep error",
            "rm -rf build && make 2>&1 | grep error",
            "grep -rn foo \\\n  src",
            "grep --recursive foo src",
            "rm -rf a; grep foo /b",
            "ls | xargs -r grep foo",
            "git commit -m 'the grep' && cp -r a b",
            "grep -n foo a.rs && cp -r . /tmp/x",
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
    // the options of another command
    all_are(
        None,
        &[
            "rg foo src | sort -u",
            "rg '\\bfoo\\b' src | sort -u",
            "rg foo src 2>/dev/null | sort -u",
            "rg x | cut -d. -f1",
        ],
    );
    all_are(
        Some(Reason::Change),
        &[
            "rg -t rust x",
            "rg -trust x",
            "rg -g'!build' x",
            "rg --no-heading x",
            "(rg foo src) && (sort -u a)",
            "case $a in -u) rg foo src;; esac",
            "cargo run -u",
            "a --rg-x -u",
            "my_rg -u",
            "cp src/rg.rs a -u",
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
    // nor is it more than a known read
    all_are(
        None,
        &[
            "ls *.rs",
            "ls ./*.rs",
            "ls ../*.rs",
            "ls a.*",
            "grep 'foo.*bar' a",
            "echo \"it's\" '.*' \"it's\"",
        ],
    );
    all_are(
        Some(Reason::Change),
        &[
            "ls src/[ab].rs",
            "cat .npmrc; ls *",
            "[ -d .git ]",
            // in quotes it is no pattern of the shell
            "sed 's/.*foo//' a",
            "sed \"s/.*foo//\" a *.rs",
            "grep -n 'x/.*y' src/a.rs",
            "cat .e'*'",
            "cat .e\\*",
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
    for command in [json!(5), json!(false), json!(["ls"]), json!({}), json!([])] {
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
    gate::set(&t.app, Some(Approve::All)); // a `cd` too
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
    // the calls of one answer are judged together, and run one after another: the first is a known
    // read, and moves the shell while the user is asked for the second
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
    answers(&t, &[Allow::Once, Allow::No]);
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
    answers(&t, &[Allow::Turn]);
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

// ---- what the disk tells ----

#[test]
fn a_search_through_a_folder_runs_at_once_when_no_secret_lies_there() {
    let (_root, work) = disk();
    let judged = |command: &str| judged_in(&work, &work, command);
    for command in [
        "grep -rn KEY src",
        "grep -rn KEY src 'with space' | head",
        "cd src && grep -rn KEY deep",
        "grep -rn KEY src/a.rs",
        // these look only at files that cannot be one
        "grep -rn --include=*.js KEY app",
        "grep -rn --exclude-dir=node_modules KEY mods",
    ] {
        assert_eq!(judged(command), None, "{command}");
    }
    for command in [
        "grep -rn KEY app",
        "grep -rn KEY src app",
        "ls && grep -rn KEY app | sort",
        "cd app && grep -rn KEY deep",
        "grep -rn KEY keys",
        "grep -rn KEY rc",
        "grep -rn KEY mods",
        "grep -rn --include=*.js --include=*.json KEY app",
        "grep -rn --exclude-dir=node* KEY mods",
        // out of this folder, or not there at all
        "grep -rn KEY away",
        "grep -rn KEY nowhere",
    ] {
        assert_eq!(judged(command), Some(Reason::Change), "{command}");
    }
}

#[test]
fn a_walk_through_a_folder_has_an_end() {
    let root = TempDir::new("waja-gate").unwrap();
    let many = root.path().join("many");
    std::fs::create_dir(&many).unwrap();
    for number in 0..5_001 {
        std::fs::write(many.join(number.to_string()), "").unwrap();
    }
    let judged = |command: &str| judged_in(root.path(), root.path(), command);
    assert_eq!(judged("grep -rn KEY many"), Some(Reason::Change));
    assert_eq!(judged("ls many"), None);
}

#[test]
fn the_folder_of_the_chat_is_no_other_folder_when_a_command_goes_there() {
    let (root, work) = disk();
    let there = work.display();
    let door = root.path().join("door");
    for command in [
        format!("cd {there} && grep -rn KEY src"),
        format!("cd {there}; grep -rn KEY src"),
        format!("cd {there}\ngrep -rn KEY src | head"),
        format!("cd '{there}' && cat src/a.rs"),
        format!("cd {there}/src && grep -rn KEY deep"),
        format!("cd \"{there}/with space\" && cat a.txt"),
        format!("cd {} && grep -rn KEY src", door.display()),
        "cd src/../ && grep -rn KEY src".into(),
        format!("cd {there} && git status"),
    ] {
        assert_eq!(judged_in(&work, &work, &command), None, "{command}");
        assert_eq!(judged_in(&door, &door, &command), None, "{command}");
    }
    for (command, reason) in [
        (format!("cd {there} && rm a"), Reason::Change),
        (format!("cd {there} && cat .env"), Reason::Secret),
        (format!("cd {there} && grep -rn KEY ."), Reason::Secret),
        (format!("cd {there} && grep -rn KEY app"), Reason::Change),
        // elsewhere all is as careful as before
        (
            format!("cd {}/other && grep -rn KEY src", root.path().display()),
            Reason::Secret,
        ),
        (format!("cd {there}/nowhere && grep -rn KEY src"), Reason::Secret),
        (format!("cd {there} || grep -rn KEY src"), Reason::Secret),
        (format!("cd {there} | grep -rn KEY src"), Reason::Secret),
    ] {
        assert_eq!(judged_in(&work, &work, &command), Some(reason), "{command}");
    }
}

#[test]
fn a_folder_that_hides_keys_is_known_by_every_way_there() {
    let (root, work) = disk();
    let ssh = root.path().join("home/.ssh").canonicalize().unwrap();
    // the session has moved there with an earlier command
    for command in ["cat config", "ls", "grep -n KEY config"] {
        assert_eq!(judged_in(&work, &ssh, command), Some(Reason::Secret), "{command}");
    }
    assert_eq!(
        judged_in(&work, &work.join(".hidden"), "cat config"),
        Some(Reason::Change)
    );
    // a link with a harmless name
    for command in ["cd safe && cat config", "cd safe; ls"] {
        assert_eq!(judged_in(&work, &work, command), Some(Reason::Secret), "{command}");
    }
    for command in [
        "cat safe/config",
        "head -n 2 src/a.rs safe/config",
        "ls && cat safe/*.txt",
        "uniq ./safe/config",
    ] {
        assert_eq!(judged_in(&work, &work, command), Some(Reason::Secret), "{command}");
    }
    assert_eq!(judged_in(&work, &work, "cat away/a.rs"), None);
    // the home is the folder of the chat: what is hidden in it stays so
    let home = root.path().join("home");
    let place = Place::new(&home, Some(home.clone()), Some(home.clone()));
    let judge = |command: &str| {
        let args = object(json!({"command": command}));
        gate::judge(Approve::Changes, "terminal", &args, &place)
    };
    assert_eq!(judge("cd ~/.ssh && cat config"), Some(Reason::Secret));
    assert_eq!(judge("cd ~/notes && cat a.txt"), None);
    assert_eq!(judge("cd ~ && cat notes/a.txt"), None);
}

#[test]
fn a_session_elsewhere_still_reads_but_starts_no_git() {
    let (root, work) = disk();
    let other = root.path().join("other").canonicalize().unwrap();
    let judged = |command: &str| judged_in(&work, &other, command);
    for command in ["ls", "cat src/a.rs", "grep -rn KEY src"] {
        assert_eq!(judged(command), None, "{command}");
    }
    assert_eq!(
        judged("git status"),
        Some(Reason::Change),
        "its settings may name programs"
    );
    assert_eq!(
        judged_in(&work, &work, "cd ../other && git status"),
        Some(Reason::Change)
    );
    assert_eq!(judged_in(&work, &work, "cd src && git status"), None);
    // a folder that is gone, or that nobody can tell
    assert_eq!(judged_in(&work, &root.path().join("gone"), "ls"), Some(Reason::Change));
}

/// Where a command runs is sure only when the `cd` ahead of it has surely run.
#[test]
fn a_cd_that_may_not_have_run_makes_the_rest_unsure() {
    let (_root, work) = disk();
    let judged = |command: &str| judged_in(&work, &work, command);
    for command in [
        "grep -q x src/a.rs && cd src ; grep -rn KEY deep",
        "ls nowhere || cd src && ls",
        "cd src | ls",
        "ls | cd src ; ls",
    ] {
        assert_eq!(judged(command), Some(Reason::Change), "{command}");
    }
    for command in [
        "ls ; cd src ; grep -rn KEY deep",
        "ls && cd src && grep -rn KEY deep | head",
        "cd src && cd deep && cat b.rs",
    ] {
        assert_eq!(judged(command), None, "{command}");
    }
}

/// The gate asks the session itself where it is.
#[test]
fn an_earlier_command_that_moved_the_session_counts() {
    let mut replies = runs(&["cd app", "cat a.js", "cd ../keep && cat config", "cat config"]);
    replies.push(chat_text("done"));
    let t = begin(replies, Some(answering));
    let work = t.app.cwd();
    for (name, text) in [("app/a.js", "js"), ("keep.d/.aws/config", "made-up")] {
        let file = work.join(name);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    }
    std::os::unix::fs::symlink(work.join("keep.d/.aws"), work.join("keep")).unwrap();
    answers(&t, &[Allow::Turn]);
    run(async {
        gate::set(&t.app, Some(Approve::Changes));
        answer(&t.app, "look").await;
    });
    let asked = asked(&t);
    assert_eq!(asked.len(), 2, "each time, also after leave for the turn: {asked:?}");
    assert!(asked.iter().all(|(_, reason)| *reason == Reason::Secret), "{asked:?}");
}

#[test]
fn permission_modes_gate_real_shells_and_inherit_without_grants() {
    use waja_protocol::{PermissionMode as M, Permissions};
    for (mode, expected, prompts) in [
        (M::Manual, false, 1),
        (M::AcceptEdits, true, 0),
        (M::Plan, false, 0),
        (M::DontAsk, false, 0),
        (M::Bypass, true, 0),
        (M::Auto, true, 0),
    ] {
        let t = begin(vec![], Some(answering));
        let p = Permissions {
            mode,
            ..Default::default()
        };
        gate::configure(&t.app, p.clone());
        assert_eq!(gate::argument(&t.app), p.argument());
        run(async {
            assert_eq!(call(&t.app, json!({"command":"pwd"})).await.unwrap().ok, Some(true));
            call(&t.app, json!({"command":"touch made"})).await.unwrap();
        });
        assert_eq!(made(&t, "made"), expected, "{mode:?}");
        assert_eq!(asked(&t).len(), prompts, "{mode:?}");
        chat::end(&t.app).unwrap();
    }
}

#[test]
fn turn_access_requires_auto_and_respects_managed_restrictions() {
    use waja_protocol::{PermissionMode, Permissions};
    let t = begin(vec![], Some(answering));
    let app = &t.app;
    for policy in [None, Some(Approve::Changes), Some(Approve::All)] {
        gate::set(app, policy);
        assert!(!gate::set_turn_access(app, true));
        assert!(gate::set_turn_access(app, false));
    }
    for mode in PermissionMode::ALL {
        let p = Permissions {
            mode,
            ..Default::default()
        };
        gate::configure(app, p.clone());
        assert_eq!(gate::set_turn_access(app, true), mode == PermissionMode::Auto);
        assert_eq!(gate::argument(app), p.argument());
        assert!(gate::set_turn_access(app, false));
    }
    for restriction in [
        json!({"disableAutoMode":"disable"}),
        json!({"disableBypassPermissionsMode":"disable"}),
        json!({"alwaysAsk":true}),
        json!({"denyInsteadOfPrompting":true}),
    ] {
        let p = Permissions::read(&json!({"defaultMode":"auto","permissions":restriction}));
        gate::configure(app, p.clone());
        assert!(!gate::set_turn_access(app, true), "{restriction}");
        assert!(gate::set_turn_access(app, false));
        assert_eq!(gate::argument(app), p.argument());
    }
    chat::end(app).unwrap();
}

#[test]
fn turn_access_covers_everything_until_revoked_forgotten_or_reconfigured() {
    let t = begin(vec![], Some(answering));
    let app = &t.app;
    for name in ["gone", "keep"] {
        std::fs::write(app.cwd().join(name), "original").unwrap();
    }
    gate::configure(app, Default::default());
    let inherited = gate::argument(app);
    run(async {
        assert!(gate::set_turn_access(app, true));
        for command in [
            "touch ordinary",
            "python3 - <<'PY'\nopen('first','w').write('one')\nPY",
            r#"python3 -c "open('second','w').write('two')""#,
            "rm gone",
        ] {
            assert_eq!(
                call(app, json!({"command":command})).await.unwrap().ok,
                Some(true),
                "{command}"
            );
        }
        assert_eq!(gate::argument(app), inherited);
        assert!(made(&t, "ordinary") && made(&t, "first") && made(&t, "second") && !made(&t, "gone"));
        assert!(asked(&t).is_empty());
        for reset in ["revoke", "forget", "configure"] {
            assert!(gate::set_turn_access(app, true));
            match reset {
                "revoke" => assert!(gate::set_turn_access(app, false)),
                "forget" => gate::forget(app),
                _ => gate::configure(app, Default::default()),
            }
            let result = call(app, json!({"command":"rm keep"})).await.unwrap();
            assert_eq!(result.text, REFUSED, "{reset}");
            assert!(made(&t, "keep"), "{reset}");
        }
    });
    assert_eq!(asked(&t), vec![("rm keep".to_string(), Reason::Critical); 3]);
    chat::end(app).unwrap();
}

#[test]
fn opaque_preview_never_blocks_full_access_or_runs_a_partial_command() {
    use waja_protocol::{PermissionMode, Permissions};
    // Even a leading side effect must not run. This is an inert version of the
    // detached preview command, with no actual server or network client.
    let commands = [
        "touch partial && (lsof -ti:8765 >/dev/null 2>&1 || nohup echo http.server >/dev/null 2>&1 &) ; echo verify",
        "touch partial > preview.log 2>&1 & echo verify",
        "cd .. && (nohup echo public >/dev/null 2>&1 &) ; echo verify",
    ];
    for mode in [PermissionMode::Bypass, PermissionMode::Auto] {
        let t = begin(vec![], Some(answering));
        gate::configure(
            &t.app,
            Permissions {
                mode,
                ..Default::default()
            },
        );
        run(async {
            for command in commands {
                let result = call(&t.app, json!({"command":command})).await.unwrap();
                assert_eq!(result.ok, Some(false));
                assert!(
                    result.text.contains("background") && result.text.contains("127.0.0.1"),
                    "{command}: {}",
                    result.text
                );
                assert!(!made(&t, "partial") && !made(&t, "preview.log"));
            }
            assert_eq!(
                call(&t.app, json!({"command":"touch continued"})).await.unwrap().ok,
                Some(true)
            );
        });
        assert!(made(&t, "continued") && asked(&t).is_empty());
        chat::end(&t.app).unwrap();
    }
}

#[test]
fn full_access_respects_explicit_review_of_opaque_commands() {
    use waja_protocol::Permissions;
    for settings in [
        json!({"alwaysAsk":true}),
        json!({"rules":[{"action":"shell","resource":"*","effect":"ask"}]}),
    ] {
        let t = begin(vec![], Some(answering));
        gate::configure(
            &t.app,
            Permissions::read(&json!({"defaultMode":"bypassPermissions","permissions":settings})),
        );
        let command = "nohup touch blocked &";
        run(async {
            assert_eq!(call(&t.app, json!({"command":command})).await.unwrap().text, REFUSED);
        });
        assert_eq!(asked(&t), [(command.into(), Reason::Review)]);
        assert!(!made(&t, "blocked"));
        chat::end(&t.app).unwrap();
    }
}

#[test]
fn turn_access_never_overrides_rules_and_auto_alone_asks_for_protected_operations() {
    use waja_protocol::Permissions;
    let t = begin(vec![], Some(answering));
    let app = &t.app;
    std::fs::write(app.cwd().join("keep"), "original").unwrap();
    gate::configure(app, Default::default());
    run(async {
        for args in [
            json!({"command":"rm keep"}),
            json!({"command":"touch blocked && chmod 600 keep"}),
            json!({"command":"env | grep -i google; touch blocked"}),
            json!({"command":"cat .env"}),
            json!({"command":"sh -c 'touch blocked'"}),
            json!({"command":"python3 - <<'PY'\nimport os\nos.remove('keep')\nPY"}),
            json!({"input":"touch blocked"}),
        ] {
            let result = call(app, args.clone()).await.unwrap();
            assert_eq!(result.text, REFUSED, "{args}");
            assert!(matches!(result.prevented, Some(tools::Prevention::Blocked)), "{args}");
        }
        let reasons: Vec<Reason> = asked(&t).into_iter().map(|(_, reason)| reason).collect();
        use Reason::{Critical, Input, Review, Secret};
        assert_eq!(reasons, [Critical, Critical, Secret, Secret, Review, Review, Input]);
        t.app.state::<Asked>().questions.borrow_mut().clear();
        let policy = Permissions::read(&json!({"permissions":{"rules":[
            {"action":"shell","resource":"mkdir *","effect":"ask"},
            {"action":"shell","resource":"touch blocked","effect":"deny"}
        ]}}));
        gate::configure(app, policy.clone());
        assert!(gate::set_turn_access(app, true));
        assert_eq!(gate::argument(app), policy.argument());
        for command in ["mkdir blocked", "pwd && touch blocked"] {
            assert_eq!(call(app, json!({"command":command})).await.unwrap().text, REFUSED);
        }
        assert_eq!(asked(&t), [("mkdir blocked".into(), Reason::Review)]);
        assert_eq!(
            call(app, json!({"command":"touch ordinary"})).await.unwrap().ok,
            Some(true)
        );
    });
    assert!(made(&t, "keep") && made(&t, "ordinary") && !made(&t, "blocked"));
    chat::end(app).unwrap();
}

#[test]
fn turn_access_wakes_concurrent_classifiers_and_expires_on_new_message() {
    #[derive(Default)]
    struct Checks(std::cell::Cell<usize>);

    fn setup(setup: &mut Setup) -> Result<()> {
        answering(setup)?;
        setup.before_async(&waja_ext::llm::COMPLETE, 0, |app, call| {
            Box::pin(async move {
                if call.args.tools.is_empty() {
                    let checks = app.state::<Checks>();
                    checks.0.set(checks.0.get() + 1);
                    if checks.0.get() <= 2 {
                        std::future::pending::<()>().await;
                    }
                }
                Ok(())
            })
        });
        Ok(())
    }

    let both = chat_tool_calls(&[
        ("c1", "terminal", r#"{"command":"sh -c 'touch one'","session":1}"#),
        ("c2", "terminal", r#"{"command":"sh -c 'touch two'","session":2}"#),
    ]);
    let mut replies = vec![both];
    replies.extend(runs(&["sh -c 'touch three'"]));
    replies.push(chat_text("done"));
    replies.extend(runs(&["sh -c 'touch four'"]));
    replies.extend([chat_text("ASK"), chat_text("done")]);
    let t = begin(replies, Some(setup));
    let app = &t.app;
    gate::configure(app, Default::default());
    run(async {
        let grant = async {
            until(|| app.state::<Checks>().0.get() == 2).await;
            assert!(gate::set_turn_access(app, true));
        };
        let turn = tokio::time::timeout(Duration::from_secs(5), answer(app, "create one, two and three"));
        let (result, ()) = tokio::join!(turn, grant);
        assert_eq!(result.expect("grant wakes both checks"), Outcome::Done);
        assert!(made(&t, "one") && made(&t, "two") && made(&t, "three"));
        assert_eq!(app.state::<Checks>().0.get(), 2);
        assert_eq!(answer(app, "create four").await, Outcome::Done);
        assert_eq!(app.state::<Checks>().0.get(), 3);
        assert!(!made(&t, "four"));
    });
    assert_eq!(asked(&t), [("sh -c 'touch four'".to_string(), Reason::Review)]);
    chat::end(app).unwrap();
}

#[test]
fn permission_classifier_checks_opaque_commands_and_requires_exact_allow() {
    for command in [
        "sh -c 'touch made'",
        "python3 - <<'PY'\nimport os\nos.mkdir('made')\nPY",
        r#"python3 -c "open('made','w').write('$(pwd)')""#,
    ] {
        for (verdict, ok) in [("ALLOW", true), ("ASK", false), ("ALLOW because", false)] {
            let mut replies = runs(&[command]);
            replies.extend([chat_text(verdict), chat_text("done")]);
            let t = begin(replies, Some(answering));
            gate::configure(&t.app, Default::default());
            run(async {
                assert_eq!(answer(&t.app, "create made").await, Outcome::Done);
            });
            assert_eq!(made(&t, "made"), ok, "{command} {verdict}");
            assert_eq!(asked(&t).len(), usize::from(!ok), "{command} {verdict}");
            if !ok {
                assert_eq!(results(&t)[0], REFUSED);
            }
            assert!(!conversation(&t.app).iter().any(|msg| msg["content"] == verdict));
            chat::end(&t.app).unwrap();
        }
    }
}

#[test]
fn auto_asks_for_protected_commands_and_runs_no_part_of_a_pipeline() {
    let t = begin(vec![], Some(answering));
    gate::configure(&t.app, Default::default());
    std::fs::write(t.app.cwd().join("keep"), "original").unwrap();
    t.app.set_env("GOOGLE_MAPS_API_KEY", Some("test-only-sentinel"));
    run(async {
        for command in [
            "env | grep -iE 'google|maps|api_key|places' | sed 's/=.*/=<set>/'; touch skipped",
            "cat .env",
            "rm keep",
            "sh -c 'touch skipped'",
            r#"python3 -c "open('skipped','w').write('ok')" && echo "extra""#,
            r#"python3 -c "open('skipped','w').write('$(pwd)')""#,
            r#"python3 -c "open('../outside','w').write('ok')""#,
            r#"python3 -c "open('skipped','w').write('ok')" "$HOME""#,
        ] {
            let result = call(&t.app, json!({"command":command})).await.unwrap();
            assert_eq!(result.text, REFUSED, "{command}");
            assert_eq!(asked(&t).last().unwrap().0, command);
        }
        assert_eq!(call(&t.app, json!({"command":"pwd"})).await.unwrap().ok, Some(true));
    });
    assert_eq!(asked(&t).len(), 8);
    assert!(made(&t, "keep") && !made(&t, "skipped"));
    chat::end(&t.app).unwrap();
}

#[test]
fn auto_lists_all_mcp_pages_without_prompting_or_classifying() {
    use waja_protocol::{PermissionMode, Permissions};
    let script = r#"while IFS= read -r line; do
        case "$line" in
          *server/discover*) printf '%s\n' '{"jsonrpc":"2.0","id":0,"result":{"supportedVersions":["2026-07-28"],"capabilities":{"tools":{}}}}';;
          *tools/list*'"cursor":"second"'*) printf '%s\n' '{"jsonrpc":"2.0","id":3,"result":{"tools":[{"name":"last"}]}}';;
          *tools/list*) printf '%s\n' '{"jsonrpc":"2.0","id":2,"result":{"tools":[{"name":"first"}],"nextCursor":"second"}}';;
          *) exit 1;;
        esac
    done"#;
    let t = start(
        vec![],
        json!({"mcp":{"servers":{"docs":{"type":"local","command":["/bin/sh","-c",script]}}}}),
        Some(answering),
    );
    let app = &t.app;
    let auto = Permissions {
        mode: PermissionMode::Auto,
        ..Default::default()
    };
    gate::configure(app, auto.clone());
    run(async {
        let code = "return (await search({namespace:'docs'})).map(t=>t.name)";
        let reply = tools::run(
            app,
            json!({"function":{"name":"execute","arguments":json!({"code":code}).to_string()}}),
        )
        .await
        .unwrap();
        assert_eq!(reply, r#"["first","last"]"#);
        assert!(asked(&t).is_empty());
        assert!(t.model.requests().is_empty());

        // With no user task the classifier cannot approve a real invocation, so the user is asked.
        let call = object(json!({"server":"docs","method":"tools/call","name":"first"}));
        let refused = tools::invoke(app, "mcp", call).await.unwrap();
        assert_eq!(refused.text, REFUSED);
        assert_eq!(asked(&t).len(), 1);

        gate::configure(
            app,
            Permissions {
                always_ask: true,
                ..auto
            },
        );
        let list = object(json!({"server":"docs","method":"tools/list"}));
        let refused = tools::invoke(app, "mcp", list).await.unwrap();
        assert_eq!(refused.ok, Some(false));
        assert_eq!(asked(&t).len(), 2);
    });
}

#[test]
fn auto_env_status_reports_presence_only_for_one_exact_name() {
    use waja_protocol::Permissions;
    let t = begin(vec![], Some(answering));
    let app = &t.app;
    app.set_env("GOOGLE_MAPS_API_KEY", Some("never-include-this-value"));
    let offered = || {
        tools::list_tools(app)
            .unwrap()
            .iter()
            .any(|tool| tool.name == "env_status")
    };
    gate::configure(app, Permissions::default());
    assert!(offered());
    run(async {
        let check = |args| tools::invoke(app, "env_status", object(args));
        for (name, expected) in [
            ("GOOGLE_MAPS_API_KEY", "Set in this Waja session."),
            ("GOOGLE_PLACES_API_KEY", "Not set in this Waja session."),
        ] {
            let reply = check(json!({"name":name})).await.unwrap();
            assert_eq!(reply.text, expected);
        }
        for args in [
            json!({}),
            json!({"name":"google_maps_api_key"}),
            json!({"name":"GOOGLE*"}),
            json!({"name":["GOOGLE_MAPS_API_KEY"]}),
            json!({"name":"GOOGLE_MAPS_API_KEY","value":true}),
        ] {
            let reply = check(args).await.unwrap();
            assert_eq!(reply.ok, Some(false));
            assert!(!reply.text.contains("never-include-this-value"));
        }
    });
    assert!(asked(&t).is_empty());
    for policy in [
        json!({"defaultMode":"manual"}),
        json!({"defaultMode":"auto","permissions":{"alwaysAsk":true}}),
        json!({"defaultMode":"auto","permissions":{"rules":[{"action":"shell","resource":"env","effect":"deny"}]}}),
    ] {
        gate::configure(app, Permissions::read(&policy));
        assert!(!offered(), "{policy}");
    }
    chat::end(app).unwrap();
}

#[test]
fn auto_lets_no_verdict_of_the_model_answer_an_ask_rule() {
    use waja_protocol::Permissions;
    let ruled = "git status && sh -c 'touch skipped'";
    let mut replies = runs(&["sh -c 'touch judged'"]);
    replies.push(chat_text("ALLOW"));
    replies.extend(runs(&[ruled]));
    replies.push(chat_text("done"));
    let t = begin(replies, Some(answering));
    gate::configure(
        &t.app,
        Permissions::read(&json!({
            "defaultMode":"auto", "permissions":{"rules":[
                {"action":"shell","resource":"git *","effect":"ask"}
            ]}
        })),
    );
    run(async {
        assert_eq!(answer(&t.app, "create both").await, Outcome::Done);
    });
    assert_eq!(results(&t)[1], REFUSED);
    assert_eq!(asked(&t), [(ruled.to_string(), Reason::Review)]);
    assert!(made(&t, "judged") && !made(&t, "skipped"));
    chat::end(&t.app).unwrap();
}

#[test]
fn auto_respects_explicit_ask_and_deny_policies() {
    use waja_protocol::Permissions;
    for (policy, prompts) in [
        (json!({"alwaysAsk":true}), 1),
        (
            json!({"rules":[{"action":"shell","resource":"touch *","effect":"ask"}]}),
            1,
        ),
        (
            json!({"rules":[{"action":"shell","resource":"touch *","effect":"deny"}]}),
            0,
        ),
    ] {
        let t = begin(vec![], Some(answering));
        gate::configure(
            &t.app,
            Permissions::read(&json!({"defaultMode":"auto","permissions":policy})),
        );
        run(async {
            let result = call(&t.app, json!({"command":"touch blocked"})).await.unwrap();
            assert_eq!(result.text, REFUSED);
        });
        assert_eq!(asked(&t).len(), prompts, "{policy}");
        assert!(!made(&t, "blocked"));
        chat::end(&t.app).unwrap();
    }
}

#[test]
fn permission_edits_stay_local_and_simple() {
    use waja_protocol::{PermissionMode as M, Permissions};
    let t = begin(vec![], Some(answering));
    let other = TempDir::new("waja-more").unwrap();
    let dir = other.path().canonicalize().unwrap();
    std::os::unix::fs::symlink(&dir, t.app.cwd().join("link")).unwrap();
    let mut p = Permissions {
        mode: M::AcceptEdits,
        deny_prompts: true,
        ..Default::default()
    };
    gate::configure(&t.app, p.clone());
    run(async {
        for cmd in [
            "mkdir -p docs",
            "echo 'hello' > docs/note",
            "cp docs/note c",
            "mv c copied",
            "touch new",
        ] {
            assert_eq!(
                call(&t.app, json!({"command":cmd})).await.unwrap().ok,
                Some(true),
                "{cmd}"
            );
        }
        assert_eq!(std::fs::read_to_string(t.app.cwd().join("copied")).unwrap(), "hello\n");
        let extra = format!("touch {}/file", dir.display());
        for cmd in [
            "touch .git/config",
            "touch ../outside",
            "touch link/other",
            "touch x; touch y",
            "touch $(pwd)/a",
            "cp copied link",
            "touch .env",
            &extra,
        ] {
            assert_eq!(
                call(&t.app, json!({"command":cmd})).await.unwrap().ok,
                Some(false),
                "{cmd}"
            );
        }
        p.directories.push(dir.display().to_string());
        gate::configure(&t.app, p);
        assert_eq!(call(&t.app, json!({"command":extra})).await.unwrap().ok, Some(true));
        assert!(dir.join("file").exists());
    });
    assert!(asked(&t).is_empty());
    chat::end(&t.app).unwrap();
}

#[test]
fn permission_rules_and_critical_actions_take_precedence() {
    use waja_protocol::{PermissionMode as M, Permissions};
    let t = begin(vec![], Some(answering));
    run(async {
        gate::configure(
            &t.app,
            Permissions {
                mode: M::DontAsk,
                allow: vec!["Bash(touch allowed)".into()],
                ..Default::default()
            },
        );
        call(&t.app, json!({"command":"touch allowed"})).await.unwrap();
        assert!(made(&t, "allowed"));
        gate::configure(
            &t.app,
            Permissions {
                mode: M::Bypass,
                ..Default::default()
            },
        );
        call(&t.app, json!({"command":"rm allowed"})).await.unwrap();
        call(&t.app, json!({"command":"cat .env"})).await.unwrap();
        assert_eq!(asked(&t).len(), 2);
        assert!(made(&t, "allowed"));
    });
    chat::end(&t.app).unwrap();
}

#[test]
fn shell_rules_check_compounds_before_fast_reads_workers_and_grants() {
    use waja_protocol::Permissions;
    let t = begin(vec![], Some(answering));
    let p = Permissions::read(&json!({"defaultMode":"bypassPermissions","permissions":{"rules":[
        {"action":"shell","resource":"*","effect":"allow"},
        {"action":"shell","resource":"touch *","effect":"deny"},
        {"action":"shell","resource":"touch fine","effect":"allow"},
        {"action":"shell","resource":"pwd","effect":"ask"},
        {"action":"shell","resource":"cat *","effect":"deny"}
    ]}}));
    assert_eq!(Permissions::read(&p.json()), p);
    gate::configure(&t.app, p.clone());
    assert_eq!(gate::argument(&t.app), p.argument());
    run(async {
        for cmd in [
            "pwd && touch nope",
            "echo ok; /usr/bin/touch nope",
            "cat fine",
            "echo $(pwd)",
            "eval 'touch nope'",
        ] {
            assert_eq!(
                call(&t.app, json!({"command":cmd})).await.unwrap().text,
                gate::REFUSED,
                "{cmd}"
            );
        }
        assert!(asked(&t).is_empty());
        assert_eq!(
            call(&t.app, json!({"command":"touch fine"})).await.unwrap().ok,
            Some(true)
        );
        assert!(made(&t, "fine") && !made(&t, "nope"));
        call(&t.app, json!({"command":"pwd"})).await.unwrap();
        assert_eq!(asked(&t), [("pwd".into(), Reason::Review)]);
    });
    chat::end(&t.app).unwrap();
}

#[test]
fn rules_for_other_actions_do_not_decide_on_commands() {
    use waja_protocol::Permissions;
    let t = begin(vec![], Some(answering));
    let rules = |rules: Value| {
        let p = Permissions::read(&json!({"defaultMode":"acceptEdits","permissions":{"rules":rules}}));
        gate::configure(&t.app, p);
    };
    run(async {
        // a denial about files is no reason to refuse what cannot be taken apart
        rules(
            json!([{"action":"read","resource":"*","effect":"deny"},{"action":"*_get","resource":"*","effect":"deny"}]),
        );
        answers(&t, &[Allow::Once, Allow::Once]);
        for (cmd, made_by) in [("touch one", "one"), ("touch \"$(echo two)\"", "two")] {
            assert_eq!(
                call(&t.app, json!({"command":cmd})).await.unwrap().ok,
                Some(true),
                "{cmd}"
            );
            assert!(made(&t, made_by));
        }
        // one for every action holds for commands too, and a pattern may have its star anywhere
        rules(json!([{"action":"*","resource":"touch *","effect":"deny"}]));
        assert_eq!(
            call(&t.app, json!({"command":"touch three"})).await.unwrap().text,
            gate::REFUSED
        );
        rules(
            json!([{"action":"shell","resource":"*","effect":"allow"},{"action":"shell","resource":"touch * -m","effect":"deny"}]),
        );
        assert_eq!(
            call(&t.app, json!({"command":"touch four -m"})).await.unwrap().text,
            gate::REFUSED
        );
        assert_eq!(
            call(&t.app, json!({"command":"touch five"})).await.unwrap().ok,
            Some(true)
        );
        assert!(!made(&t, "three") && !made(&t, "four") && made(&t, "five"));
    });
    chat::end(&t.app).unwrap();
}

#[test]
fn critical_and_external_operations_always_need_their_own_decision() {
    use waja_protocol::Permissions;
    let t = begin(vec![], Some(answering));
    let other = TempDir::new("outside").unwrap();
    std::os::unix::fs::symlink(other.path(), t.app.cwd().join("outside")).unwrap();
    let p = Permissions::read(&json!({"defaultMode":"manual"}));
    gate::configure(&t.app, p);
    answers(&t, &[Allow::Turn]);
    run(async {
        call(&t.app, json!({"command":"touch local"})).await.unwrap();
        for (cmd, reason) in [
            ("cat outside/missing", Reason::External),
            ("cd outside && pwd", Reason::External),
            ("touch ../not-here", Reason::External),
            ("echo ok && git push", Reason::Critical),
            ("git reset --hard", Reason::Critical),
            ("npm publish", Reason::Critical),
            ("chmod 600 local", Reason::Critical),
            ("cat .npmrc", Reason::Secret),
            ("sh -c 'echo hello'", Reason::Review),
            ("rm local", Reason::Critical),
        ] {
            assert_eq!(
                call(&t.app, json!({"command":cmd})).await.unwrap().text,
                gate::REFUSED,
                "{cmd}"
            );
            assert_eq!(asked(&t).last(), Some(&(cmd.into(), reason)));
        }
        assert!(made(&t, "local"));
    });
    chat::end(&t.app).unwrap();
}

#[test]
fn restrictive_modes_and_opaque_commands_cannot_be_preapproved() {
    use waja_protocol::Permissions;
    for (mode, every, expected) in [
        ("dontAsk", false, true),
        ("plan", false, false),
        ("plan", true, false),
        ("auto", true, false),
    ] {
        let t = begin(vec![], Some(answering));
        let p = Permissions::read(&json!({"defaultMode":mode,"permissions":{"alwaysAsk":every,
            "rules":[{"action":"shell","resource":"touch *","effect":"allow"}]}}));
        gate::configure(&t.app, p);
        run(async {
            call(&t.app, json!({"command":"touch made"})).await.unwrap();
            assert_eq!(made(&t, "made"), expected, "{mode} {every}");
            call(&t.app, json!({"command":"touch second && mkdir third"}))
                .await
                .unwrap();
            assert!(!made(&t, "second"));
        });
        chat::end(&t.app).unwrap();
    }
}

#[test]
fn local_python_edits_share_only_an_explicit_task_grant() {
    use waja_protocol::Permissions;
    let t = begin(vec![], Some(answering));
    let app = &t.app;
    gate::configure(app, Permissions::read(&json!({"defaultMode":"manual"})));
    let first = format!(
        "cd {} && python3 - <<'EOF'\nimport re\ns = open('collect.py').read()\nold_start = s.index('DETAIL_JS = ')\nnew_js = '''DETAIL_JS = (function () {{\n  return 'ok';\n}})'''\nopen('collect.py', 'w').write(s[:old_start] + new_js)\nEOF",
        app.cwd().display()
    );
    std::fs::write(app.cwd().join("collect.py"), "DETAIL_JS = old").unwrap();
    let second = "python3 - <<'PY'\nopen('result.txt','w').write('saved')\nPY";
    answers(&t, &[Allow::Turn, Allow::Turn]);
    run(async {
        call(app, json!({"command":"touch local"})).await.unwrap();
        call(app, json!({"command":first})).await.unwrap();
        assert_eq!(
            asked(&t),
            [
                ("touch local".into(), Reason::Change),
                (first.clone(), Reason::ProjectScript)
            ]
        );
        assert!(
            std::fs::read_to_string(app.cwd().join("collect.py"))
                .unwrap()
                .contains("return 'ok'")
        );
        call(app, json!({"command":second})).await.unwrap();
        assert!(made(&t, "result.txt"));
        assert_eq!(asked(&t).len(), 2);
        for command in [
            "python3 - <<'PY'\nopen('../outside','w').write('bad')\nPY",
            "python3 - <<'PY'\nopen('result.txt').read()\nimport os\nos.remove('local')\nPY",
            "python3 - <<'PY'\nopen('.env','w').write('x')\nPY",
            "python3 - <<'PY'\nopen('result.txt').read()\nprint = len\nprint('text')\nPY",
            "python3 - <<'PY'\nopen('result.txt').read()\nother = input\nPY",
            "python3 - <<'PY'\nopen('result.txt').read()\nprint(unknown)\nPY",
            "python3 - <<'PY'\nopen('result.txt').read()\nPY\nrm local\nPY",
            "rm local",
        ] {
            assert_eq!(
                call(app, json!({"command":command})).await.unwrap().text,
                REFUSED,
                "{command}"
            );
        }
        assert!(made(&t, "local"));
        gate::forget(app);
        assert_eq!(call(app, json!({"command":second})).await.unwrap().text, REFUSED);
        assert_eq!(asked(&t).last(), Some(&(second.into(), Reason::ProjectScript)));
    });
    chat::end(app).unwrap();
}

#[test]
fn local_python_edits_respect_restrictive_modes_and_shell_rules() {
    use waja_protocol::Permissions;
    for (mode, rules, prompts) in [
        ("plan", json!([]), 0),
        ("dontAsk", json!([]), 0),
        (
            "auto",
            json!([{"action":"shell","resource":"python3 *","effect":"deny"}]),
            0,
        ),
        (
            "manual",
            json!([{"action":"shell","resource":"python3 *","effect":"ask"}]),
            1,
        ),
    ] {
        let t = begin(vec![], Some(answering));
        gate::configure(
            &t.app,
            Permissions::read(&json!({"defaultMode":mode,"permissions":{"rules":rules}})),
        );
        run(async {
            let command = "python3 - <<'EOF'\nopen('local','w').write('value')\nEOF";
            assert_eq!(call(&t.app, json!({"command":command})).await.unwrap().text, REFUSED);
        });
        assert_eq!(asked(&t).len(), prompts);
        assert!(!made(&t, "local"));
        chat::end(&t.app).unwrap();
    }
}

#[test]
fn auto_runs_storage_checks_in_the_terminal_and_asks_for_what_is_added_to_them() {
    let t = begin(vec![], Some(answering));
    let app = &t.app;
    let home = TempDir::new("waja-home").unwrap();
    app.set_env("HOME", home.path().to_str());
    std::fs::write(app.cwd().join("file in project"), "only-a-size").unwrap();
    std::fs::write(home.path().join("test-file"), "only-a-size").unwrap();
    std::fs::write(home.path().join(".hidden-test-file"), "only-a-size").unwrap();
    gate::configure(app, waja_protocol::Permissions::default());
    run(async {
        for command in [
            "df -h / 2>/dev/null; echo '---'; du -sh ~ 2>/dev/null",
            "du -sh ~/* ~/.* 2>/dev/null | sort -hr | head -30",
            "df -h . ; echo '---'; du -sh . ; echo '---'; du -sh .[!.]* * 2>/dev/null | sort -hr | head -30",
        ] {
            let result = call(app, json!({"command":command})).await.unwrap();
            assert_eq!(result.ok, Some(true), "{command}: {}", result.text);
            assert!(result.prevented.is_none());
            assert!(!result.text.contains("only-a-size"));
            if command.starts_with("du") {
                assert!(result.text.contains(".hidden-test-file"), "{}", result.text);
                assert!(!result.text.lines().any(|s| s.ends_with("/..")));
            }
        }
        for command in [
            "du -sh ~/absent 2>/dev/null | sort -hr | head -25",
            "du -sh ~/absent/* 2>/dev/null | head -20",
            "du -sh ~/absent 2>/dev/null | sort -hr; df -h /",
        ] {
            let r = call(app, json!({"command": command})).await.unwrap();
            assert_eq!(r.ok, Some(false), "{command}: {}", r.text);
            assert!(r.prevented.is_none() && r.text.contains("Disk check incomplete"));
            assert!(!r.text.contains("file in project"));
        }
        let result = call(app, json!({"command":"rm 'file in project' && du -sh ../outside"}))
            .await
            .unwrap();
        assert_eq!(result.text, REFUSED);
        if cfg!(target_os = "macos") {
            for command in ["du -ah -d 1 . | sort -hr | head -40", "du -sh -d 1 ~"] {
                let du = call(app, json!({"command":command})).await.unwrap();
                assert!(matches!(du.prevented, Some(tools::Prevention::Skipped)), "{}", du.text);
                assert!(du.text.contains("du -h -d 1 ."));
            }
        }
        let local = call(app, json!({"command":"du -sh ."})).await.unwrap();
        assert_eq!(local.ok, Some(true));
        assert!(local.prevented.is_none());
        let failure = call(app, json!({"command":"ls nonexistent-local-item"})).await.unwrap();
        assert_eq!(failure.ok, Some(false));
        assert!(failure.prevented.is_none());
        assert_eq!(asked(&t).len(), 1);
        assert!(made(&t, "file in project"));
    });
    chat::end(app).unwrap();
}

const HOME_STORAGE: &str =
    "cd ~ && pwd && echo '---TOP LEVEL HOME---' && du -sh -- * .[!.]* 2>/dev/null | sort -hr | head -25";

#[test]
fn home_storage_follows_each_mode_and_does_not_move_the_shell() {
    use waja_protocol::{PermissionMode as M, Permissions};

    assert_eq!(judged(HOME_STORAGE), Some(Reason::Secret));
    for mode in M::ALL {
        let t = begin(vec![], Some(answering));
        let app = &t.app;
        let home = TempDir::new("waja-test-home").unwrap();
        app.set_env("HOME", home.path().to_str());
        gate::configure(
            app,
            Permissions {
                mode,
                ..Default::default()
            },
        );
        let helpers = matches!(mode, M::Auto | M::Bypass);
        let tools = tools::list_tools(app).unwrap();
        assert!(tools.iter().all(|t| t.name != "disk_usage"));
        assert_eq!(tools.iter().any(|t| t.name == "env_status"), helpers, "{mode:?}");
        std::fs::write(home.path().join(".hidden-file"), "private-payload").unwrap();
        std::fs::write(home.path().join("visible-file"), "private-payload").unwrap();
        let sections = waja_ext::agent::sections(app).unwrap();
        assert_eq!(sections.iter().any(|(k, _)| k == "storage"), helpers);
        assert!(sections.iter().any(|(k, _)| k == "permission_mode"));
        run(async {
            let before = call(app, json!({"command":"pwd"})).await.unwrap();
            let result = call(app, json!({"command":HOME_STORAGE})).await.unwrap();
            if helpers {
                assert_eq!(result.ok, Some(true), "{mode:?}: {}", result.text);
                assert!(
                    result.text.contains("TOP LEVEL HOME")
                        && result.text.contains(".hidden-file")
                        && result.text.contains("visible-file"),
                    "{}",
                    result.text
                );
                assert!(!result.text.contains("private-payload"));
            } else {
                assert!(
                    matches!(result.prevented, Some(tools::Prevention::Blocked)),
                    "{mode:?}: {}",
                    result.text
                );
            }
            assert_eq!(
                asked(&t).len(),
                usize::from(matches!(mode, M::Manual | M::AcceptEdits)),
                "{mode:?}"
            );
            let after = call(app, json!({"command":"pwd"})).await.unwrap();
            assert_eq!(before.text, after.text);
            assert_eq!(after.ok, Some(true));
        });
        chat::end(app).unwrap();
    }
}

#[test]
fn auto_and_strict_full_access_use_narrow_probes_and_ask_for_sensitive_actions() {
    use waja_protocol::{PermissionMode as M, Permissions};

    for mode in [M::Auto, M::Bypass] {
        let t = begin(vec![], Some(answering));
        let app = &t.app;
        let home = TempDir::new("waja-home").unwrap();
        app.set_env("HOME", home.path().to_str());
        std::fs::write(home.path().join("sample"), "unprinted").unwrap();
        app.set_env("SERVICE_TOKEN", Some("dummy-marker-never-print"));
        gate::configure(
            app,
            Permissions {
                mode,
                ..Default::default()
            },
        );
        let named = if mode == M::Auto { "Auto" } else { "Full access" };
        run(async {
            for command in [
                HOME_STORAGE,
                "df -h /",
                "(du -sh -- ~/* ~/.[!.]* 2>/dev/null | sort -hr | head -25)",
                "du -sh ~/* ~/.* 2>/dev/null | sort -hr | head -30",
            ] {
                let r = call(app, json!({"command":command})).await.unwrap();
                assert_eq!(r.ok, Some(true), "{command}: {}", r.text);
                assert!(!r.text.contains("unprinted"));
            }
            for command in ["env | grep -i SERVICE_TOKEN", "printenv SERVICE_TOKEN"] {
                let r = call(app, json!({"command":command})).await.unwrap();
                assert!(
                    matches!(r.prevented, Some(tools::Prevention::Blocked)),
                    "{command}: {}",
                    r.text
                );
                assert!(
                    r.text.contains(named) && r.text.contains("env_status") && !r.text.contains("dummy-marker"),
                    "{command}: {}",
                    r.text
                );
            }
            let presence = tools::invoke(app, "env_status", object(json!({"name":"SERVICE_TOKEN"})))
                .await
                .unwrap();
            assert_eq!(presence.text, "Set in this Waja session.");
            assert!(asked(&t).is_empty());
            assert_eq!(call(app, json!({"command":"touch keep"})).await.unwrap().ok, Some(true));
            for suffix in [
                "rm keep",
                "cat .env",
                "touch unwanted",
                "git push",
                "sh -c 'touch unwanted'",
            ] {
                let command = format!("{HOME_STORAGE} && {suffix}");
                let result = call(app, json!({"command":command})).await.unwrap();
                assert_eq!(result.ok, Some(false));
            }
        });
        assert_eq!(asked(&t).len(), 5, "{mode:?}");
        assert!(made(&t, "keep") && !made(&t, "unwanted"));
        chat::end(app).unwrap();
    }
}

#[test]
fn storage_read_never_supersedes_an_explicit_rule_or_always_ask() {
    for (settings, prompts) in [
        (json!({"alwaysAsk":true}), 1),
        (
            json!({"rules":[{"action":"shell","resource":"du *","effect":"ask"}]}),
            1,
        ),
        (
            json!({"rules":[{"action":"shell","resource":"du *","effect":"deny"}]}),
            0,
        ),
    ] {
        let t = begin(vec![], Some(answering));
        let app = &t.app;
        gate::configure(
            app,
            waja_protocol::Permissions::read(&json!({"defaultMode":"bypassPermissions","permissions":settings})),
        );
        assert!(!tools::list_tools(app).unwrap().iter().any(|t| t.name == "env_status"));
        let result = run(async {
            call(
                app,
                json!({"command":"du -sh ~/* ~/.* 2>/dev/null | sort -hr | head -30"}),
            )
            .await
            .unwrap()
        });
        assert_eq!(result.text, REFUSED);
        assert_eq!(asked(&t).len(), prompts);
        chat::end(app).unwrap();
    }
}

#[test]
fn storage_pipeline_rejects_filter_files_redirection_scripts_and_nonstandard_executables() {
    let t = begin(vec![], Some(answering));
    let app = &t.app;
    let home = TempDir::new("waja-readonly").unwrap();
    app.set_env("HOME", home.path().to_str());
    gate::configure(app, waja_protocol::Permissions::default());
    std::fs::write(home.path().join("--files0-from=payload"), "do not read").unwrap();
    std::fs::write(home.path().join("a file"), "literal content").unwrap();
    std::fs::write(app.cwd().join("private"), "unrelated-data").unwrap();
    run(async {
        let scan = call(
            app,
            json!({"command": "cd ~ && du -sh * .[!.]* 2>/dev/null | sort -hr | head -n 25"}),
        )
        .await
        .unwrap();
        assert_eq!(scan.ok, Some(true), "{}", scan.text);
        assert!(scan.text.contains("--files0-from=payload") && scan.text.contains("a file"));
        assert!(!scan.text.contains("literal content"));
        for cmd in [
            "(du -sh ~/.[!.]*); (touch changed)",
            "(du -sh ~/.[!.]* && touch changed)",
            "du -sh ~/.[!.]* | sort -o changed",
            "du -sh ~/.[!.]* | head -n 2 private",
            "du -sh ~/.[!.]* | tail private",
            "du -sh ~/.[!.]* > changed",
            "du -sh ~/.[!.]* | head -$(touch changed)",
            "du --files0-from=private ~/.[!.]*",
            "du -sh ~/.[!.]* ; cat private",
            "/tmp/du -sh ~/.[!.]*",
            "du -sh ~/.[!.]* && du -sh ~/.npmrc",
        ] {
            let r = call(app, json!({"command":cmd})).await.unwrap();
            assert!(r.prevented.is_some(), "{cmd}: {}", r.text);
            assert!(!r.text.contains("unrelated-data"));
        }
    });
    assert!(!made(&t, "changed"));
    assert_eq!(asked(&t).len(), 11);
    chat::end(app).unwrap();
}
