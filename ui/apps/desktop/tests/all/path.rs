use std::time::{Duration, Instant};

use waja_desktop::path::{asked, children, waja};

use crate::{Folder, LIMIT, alive, until};

/// The limit of the app, and the most a shell that does not answer may hold it up.
const SHELL: Duration = Duration::from_secs(3);
const GIVEN_UP: Duration = Duration::from_millis(3500);

/// Runs what the app asks, as a shell does that gets `-l -i -c <text>`, with this `PATH`.
const ASK: &str = r#"PATH='/opt/my tools/bin:/usr/bin:/bin'; eval "$4""#;

/// The `PATH` alone.
fn path(shell: &std::path::Path, limit: Duration) -> Option<String> {
    let all = asked(shell, limit)?;
    all.into_iter().find(|(name, _)| name == "PATH").map(|(_, value)| value)
}

/// Who keeps the settings of Claude Code or Codex in another folder is signed in there alone.
#[test]
fn the_folders_that_the_shell_names_come_with_the_path() {
    let folder = Folder::new();
    let told = |set: &str| asked(&folder.script("shell", &format!("{set}\n{ASK}")), LIMIT).unwrap();
    let path = ("PATH", "/opt/my tools/bin:/usr/bin:/bin");
    assert_eq!(told(""), crate::pairs(&[path]));
    assert_eq!(
        told("export CODEX_HOME='/my codex' SECRET_KEY=x"),
        crate::pairs(&[path, ("CODEX_HOME", "/my codex")])
    );
    assert_eq!(
        told("set -u; export CLAUDE_CONFIG_DIR=/claude"),
        crate::pairs(&[path, ("CLAUDE_CONFIG_DIR", "/claude")]),
        "also in a shell that takes a name without a value for an error"
    );
}

#[test]
fn the_path_is_read_past_what_a_shell_prints() {
    let folder = Folder::new();
    let body = format!(
        r#"
        for arg; do printf '%s\n' "$arg"; done > "$here/args"
        echo 'Welcome back! PATH=/wrong'
        echo 'a complaint' >&2
        {ASK}
        echo
        echo 'Goodbye'"#
    );
    let shell = folder.script("shell", &body);
    assert_eq!(path(&shell, LIMIT).as_deref(), Some("/opt/my tools/bin:/usr/bin:/bin"));
    let args = folder.read("args");
    assert!(args.starts_with("-l\n-i\n-c\n/bin/sh -c '"), "{args}");
    assert!(!alive(&folder.pids()[0]), "the shell was waited for");
}

/// An app that was started from Finder has no language, and without one programs know no Thai letter.
#[test]
fn the_programs_of_the_app_get_a_language_and_no_secret() {
    let given = |all: &[(&str, &str)]| {
        let all: Vec<(String, String)> = crate::pairs(all);
        children(|name| {
            all.iter()
                .find(|(given, _)| given == name)
                .map(|(_, value)| value.clone())
        })
    };
    let language = |all: &[(&str, &str)]| {
        let given = given(all);
        let mut language = given.iter().filter(|(name, _)| name == "LANG");
        let (_, value) = language.next().expect("there is one").clone();
        assert!(language.next().is_none(), "and only one");
        value
    };
    let own = if cfg!(target_os = "macos") {
        "en_US.UTF-8"
    } else {
        "C.UTF-8"
    };
    assert_eq!(language(&[("HOME", "/home/me")]), own);
    assert_eq!(language(&[("LANG", "")]), own);
    assert_eq!(
        language(&[("LANG", "th_TH.UTF-8")]),
        "th_TH.UTF-8",
        "that of the user stays"
    );
    let all = given(&[
        ("HOME", "/home/me"),
        ("SECRET_KEY", "x"),
        ("PATH", "/bin"),
        ("WAJA_HOME", "/w"),
    ]);
    let names: Vec<&str> = all.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names, ["HOME", "LANG", "WAJA_HOME"]);
}

#[test]
fn a_shell_gets_its_names_and_nothing_else() {
    let folder = Folder::new();
    // The names, and only the values that are no secret.
    let body = format!(
        r#"
        awk 'BEGIN {{ for (name in ENVIRON) print name }}' > "$here/names"
        echo "$TERM $SHELL" > "$here/values"
        if read -r line; then echo "$line" > "$here/input"; fi
        ps -o pgid= -p $$ > "$here/group"
        {ASK}"#
    );
    let shell = folder.script("shell", &body);
    assert!(path(&shell, LIMIT).is_some());
    let names = folder.read("names");
    let allowed = [
        "HOME", "USER", "LOGNAME", "SHELL", "TERM", "PWD", "OLDPWD", "SHLVL", "_", "PATH",
    ];
    let more: Vec<&str> = names.lines().filter(|name| !allowed.contains(name)).collect();
    assert!(more.is_empty(), "{more:?}");
    for name in ["HOME", "SHELL", "TERM"] {
        assert!(names.lines().any(|given| given == name), "{name} in {names:?}");
    }
    assert_eq!(folder.read("values"), format!("dumb {}\n", shell.display()));
    assert!(!folder.file("input").exists(), "there is no input");
    assert_eq!(folder.read("group").trim(), folder.pids()[0], "a group of its own");
}

#[test]
fn only_one_whole_line_between_the_marks_counts() {
    let folder = Folder::new();
    let answers = |body: &str| path(&folder.script("shell", body), LIMIT);
    for body in [
        "",
        "exit 1",
        "echo /usr/bin:/bin",
        r"printf '\036\036'",
        r"printf '\036/usr/bin\n/bin\036'",
        r"printf '\036/usr/bin:/bin'",
        r"printf '\036/usr/bin\377\036'",
    ] {
        assert_eq!(answers(body), None, "{body:?}");
    }
    let pieces = r"printf '\036/usr/'; sleep 0.05; printf 'bin:/bin\036'";
    assert_eq!(answers(pieces).as_deref(), Some("/usr/bin:/bin"));
    assert_eq!(path(&folder.file("nothing"), LIMIT), None, "a shell that is not there");
}

#[test]
fn a_shell_that_hangs_is_given_up() {
    let bodies = [
        // it hangs itself; what it started does, and would not be told by a hang-up; it left
        // something that holds its output open; it never stops talking
        "exec sleep 60",
        "trap '' HUP INT TERM; sleep 60 & echo $! >> \"$here/pids\"; wait",
        "sleep 60 & echo $! >> \"$here/pids\"",
        "exec yes Welcome",
    ];
    std::thread::scope(|scope| {
        for body in bodies {
            scope.spawn(move || {
                let folder = Folder::new();
                let shell = folder.script("shell", body);
                let start = Instant::now();
                assert_eq!(path(&shell, SHELL), None, "{body}");
                let took = start.elapsed();
                assert!(took >= SHELL && took < GIVEN_UP, "{body}: {took:?}");
                until(&format!("everything of it is gone: {body}"), || {
                    !folder.pids().iter().any(|pid| alive(pid))
                });
            });
        }
    });
}

#[test]
fn an_answer_does_not_wait_for_what_a_shell_left_behind() {
    let folder = Folder::new();
    let body = format!("sleep 60 & echo $! >> \"$here/pids\"\n{ASK}");
    let shell = folder.script("shell", &body);
    let start = Instant::now();
    assert!(path(&shell, LIMIT).is_some());
    assert!(start.elapsed() < Duration::from_secs(10), "{:?}", start.elapsed());
    let pids = folder.pids();
    assert!(
        !alive(&pids[0]) && alive(&pids[1]),
        "it is not for the app to end what the user starts"
    );
}

#[test]
fn a_shell_that_answers_and_stays_is_ended() {
    let folder = Folder::new();
    let shell = folder.script("shell", &format!("{ASK}\nexec sleep 60"));
    let start = Instant::now();
    // the limit has to pass, and a busy machine may need more than a second to start the shell
    let limit = Duration::from_secs(6);
    assert!(path(&shell, limit).is_some());
    assert!(start.elapsed() < limit * 2, "{:?}", start.elapsed());
    assert!(!alive(&folder.pids()[0]));
}

#[test]
fn the_waja_of_the_bundle_is_taken_and_else_the_one_that_was_built() {
    let folder = Folder::new();
    let file = |path: &str| {
        let path = folder.file(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "").unwrap();
        path
    };
    let app = file("Waja.app/Contents/MacOS/Waja");
    let helper = folder.file("Waja.app/Contents/Helpers/waja");
    assert_eq!(waja(&app), helper, "also when it is missing: then that is told");
    let app = file("repo/ui/target/debug/Waja");
    let built = file("repo/target/debug/waja");
    assert_eq!(waja(&app), built);
    let helper = file("repo/ui/target/Helpers/waja");
    assert_eq!(waja(&app), helper, "the bundle goes first");
}
