use std::future::Future;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use waja_pty::{Followed, RUN, Shell, Spawn, TIMEOUT_HINT, Timers, clean, close_all, follow, marker};
use waja_util::{Cancel, TempDir};

/// Real bash needs real time: a current-thread runtime, no paused clock.
fn block_on<F: Future>(future: F) -> F::Output {
    tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .expect("runtime")
        .block_on(future)
}

/// A bash with an environment of the test's own: a fixed PATH, HOME and working directory in `home`.
fn start(home: &Path) -> Shell {
    let spawn = Spawn {
        argv: ["bash", "--noprofile", "--norc", "--noediting"]
            .map(String::from)
            .to_vec(),
        env: vec![
            ("PATH".into(), "/usr/bin:/bin:/usr/sbin:/sbin".into()),
            ("HOME".into(), home.display().to_string()),
            // macOS's bash 3.2 otherwise greets an interactive shell with a note about zsh.
            ("BASH_SILENCE_DEPRECATION_WARNING".into(), "1".into()),
        ],
        cwd: home.to_path_buf(),
    };
    Shell::spawn(spawn, &marker()).expect("spawn bash")
}

/// Started and its first prompt seen.
async fn ready(home: &Path) -> Shell {
    let shell = start(home);
    let first = follow(&shell, RUN, &Cancel::new()).await.expect("not cancelled");
    assert_eq!((first.text.as_str(), first.ok), ("[no output]", Some(true)));
    shell
}

async fn run(shell: &Shell, command: &str, timers: Timers) -> Followed {
    shell.run(command).expect("run");
    shell.set_busy();
    follow(shell, timers, &Cancel::new()).await.expect("not cancelled")
}

/// Wait until `condition` holds, checking every 25 ms, for at most 5 seconds.
async fn until(mut condition: impl FnMut() -> bool, what: &str) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !condition() {
        assert!(Instant::now() < deadline, "not within 5 seconds: {what}");
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

fn quick(first: f64) -> Timers {
    Timers { first, ..RUN }
}

#[test]
fn clean_keeps_the_last_redraw_and_drops_codes() {
    assert_eq!(clean("10%\r50%\r100%\n\x1b[31mred\x1b[0m\n"), "100%\nred\n");
}

#[test]
fn clean_keeps_tabs_and_drops_title_sequences() {
    assert_eq!(clean("a\tb\x1b]0;title\x07c\x07\x08\r\n"), "a\tbc\n");
}

#[test]
fn state_stays_between_commands() {
    let home = TempDir::new("waja-pty-test").unwrap();
    block_on(async {
        let shell = ready(home.path()).await;
        let set = run(&shell, "cd /tmp && X=5", RUN).await;
        assert_eq!((set.text.as_str(), set.ok), ("[no output]", Some(true)));
        let got = run(&shell, "echo $PWD $X", RUN).await;
        assert!(got.text.ends_with("tmp 5"), "{}", got.text);
        assert_eq!(got.ok, Some(true));
        shell.close();
    });
}

#[test]
fn the_environment_is_only_what_was_given() {
    let home = TempDir::new("waja-pty-test").unwrap();
    block_on(async {
        let shell = ready(home.path()).await;
        // CARGO is set for this test process; the shell must not see it.
        let got = run(&shell, "echo \"${CARGO-unset}|$PAGER|$GIT_PAGER|$HISTFILE|$HOME\"", RUN).await;
        assert_eq!(got.text, format!("unset|cat|cat|/dev/null|{}", home.path().display()));
        shell.close();
    });
}

#[test]
fn a_spawn_shows_variable_names_but_no_values() {
    let spawn = Spawn {
        argv: vec!["bash".into()],
        env: vec![("TOKEN".into(), "s3cret-value".into())],
        cwd: "/tmp".into(),
    };
    let shown = format!("{spawn:?}");
    assert!(shown.contains("TOKEN"), "{shown}");
    assert!(shown.contains("bash") && shown.contains("/tmp"), "{shown}");
    assert!(!shown.contains("s3cret-value"), "a value of the environment was shown");
}

#[test]
fn a_program_that_cannot_start_is_an_error() {
    let home = TempDir::new("waja-pty-test").unwrap();
    let spawn = Spawn {
        argv: vec!["waja-no-such-program".into()],
        env: vec![("PATH".into(), "/usr/bin:/bin".into())],
        cwd: home.path().to_path_buf(),
    };
    assert!(Shell::spawn(spawn, &marker()).is_err());
}

#[test]
fn the_exit_code_is_reported() {
    let home = TempDir::new("waja-pty-test").unwrap();
    block_on(async {
        let shell = ready(home.path()).await;
        let got = run(&shell, "false", RUN).await;
        assert_eq!((got.text.as_str(), got.ok), ("[exit code 1]", Some(false)));
        shell.close();
    });
}

#[test]
fn a_command_without_output_says_so() {
    let home = TempDir::new("waja-pty-test").unwrap();
    block_on(async {
        let shell = ready(home.path()).await;
        let got = run(&shell, "true", RUN).await;
        assert_eq!((got.text.as_str(), got.ok), ("[no output]", Some(true)));
        shell.close();
    });
}

#[test]
fn a_long_script_runs_whole() {
    let home = TempDir::new("waja-pty-test").unwrap();
    let line = "a".repeat(49);
    let body = vec![line.as_str(); 1000].join("\n");
    let script = format!("cat <<'EOF' | wc -l\n{body}\nEOF\necho \"it's 'all' here\"");
    assert!(script.chars().count() > 50_000);
    block_on(async {
        let shell = ready(home.path()).await;
        let got = run(&shell, &script, RUN).await;
        let lines: Vec<&str> = got.text.lines().map(str::trim).collect();
        assert_eq!(lines, ["1000", "it's 'all' here"]);
        assert_eq!(got.ok, Some(true));
        shell.close();
    });
}

#[test]
fn silence_hands_control_back() {
    let home = TempDir::new("waja-pty-test").unwrap();
    block_on(async {
        let shell = ready(home.path()).await;
        let silent = run(&shell, "sleep 5", quick(0.3)).await;
        assert_eq!(silent.text, format!("[No output for 0.3s. {TIMEOUT_HINT}]"));
        assert_eq!(silent.ok, None);
        let wait = Timers {
            first: 20.0,
            between: 20.0,
            total: 20.0,
            dialog: 2.0,
        };
        let ended = follow(&shell, wait, &Cancel::new()).await.expect("not cancelled");
        assert_eq!((ended.text.as_str(), ended.ok), ("[no output]", Some(true)));
        shell.close();
    });
}

#[test]
fn a_question_on_the_last_line_hands_control_back() {
    let home = TempDir::new("waja-pty-test").unwrap();
    block_on(async {
        let shell = ready(home.path()).await;
        let asked = run(
            &shell,
            "read -p 'Continue? ' x; echo got $x",
            Timers { dialog: 0.2, ..RUN },
        )
        .await;
        assert!(
            asked.text.starts_with("Continue? \n[It seems to wait for an answer"),
            "{}",
            asked.text
        );
        assert_eq!(asked.ok, None);
        shell.send("y\n").unwrap();
        let got = follow(&shell, RUN, &Cancel::new()).await.expect("not cancelled");
        assert_eq!((got.text.as_str(), got.ok), ("got y", Some(true)));
        shell.close();
    });
}

#[test]
fn an_interrupt_stops_the_command_and_the_shell_lives_on() {
    let home = TempDir::new("waja-pty-test").unwrap();
    block_on(async {
        let shell = ready(home.path()).await;
        let running = run(&shell, "sleep 30", quick(0.3)).await;
        assert_eq!(running.ok, None);
        shell.send("\x03").unwrap();
        let stopped = follow(&shell, RUN, &Cancel::new()).await.expect("not cancelled");
        assert!(stopped.text.contains("[exit code 130]"), "{}", stopped.text);
        assert_eq!(stopped.ok, Some(false));
        let after = run(&shell, "echo ok", RUN).await;
        assert_eq!((after.text.as_str(), after.ok), ("ok", Some(true)));
        shell.close();
    });
}

#[test]
fn thai_output_arrives_whole() {
    let home = TempDir::new("waja-pty-test").unwrap();
    block_on(async {
        let shell = ready(home.path()).await;
        let got = run(&shell, "printf 'สวัสดี%.0s' {1..2000}; echo", RUN).await;
        assert!(!got.text.contains('\u{fffd}'));
        assert_eq!(got.text, "สวัสดี".repeat(2000));
        shell.close();
    });
}

#[test]
fn a_shell_that_exits_is_reported() {
    let home = TempDir::new("waja-pty-test").unwrap();
    block_on(async {
        let shell = ready(home.path()).await;
        let got = run(&shell, "exit 3", RUN).await;
        assert_eq!(
            (got.text.as_str(), got.ok),
            (
                "[The shell exited with code 3. The next command starts a new one.]",
                Some(false)
            )
        );
        assert_eq!(shell.exited(), Some(3));
        shell.close();
    });
}

#[test]
fn close_hangs_up_the_foreground_job() {
    let home = TempDir::new("waja-pty-test").unwrap();
    block_on(async {
        let shell = ready(home.path()).await;
        let command = "sh -c 'trap \"touch hung; exit\" HUP; sleep 5 & wait'";
        let running = run(&shell, command, quick(0.3)).await;
        assert_eq!(running.ok, None);
        shell.close();
        assert!(shell.exited().is_some());
        let hung = home.path().join("hung");
        until(|| hung.exists(), "the foreground job was told to hang up").await;
    });
}

#[test]
fn a_shell_tells_the_folder_it_is_in_whatever_it_is_called() {
    let home = TempDir::new("waja-pty-test").unwrap();
    let home = std::fs::canonicalize(home.path()).map(|path| (path, home)).unwrap();
    block_on(async {
        let shell = ready(&home.0).await;
        assert_eq!(shell.folder().as_ref(), Some(&home.0));
        for name in [
            "with blanks ",
            "it's \"quoted\" `so` $HOME \\n",
            "โฟลเดอร์ ที่หนึ่ง",
            "two\nlines\n",
            "\u{1b}[31mred\u{7}\r\t",
            "[waja:00000000:0]",
        ] {
            let folder = home.0.join(name);
            std::fs::create_dir(&folder).unwrap();
            let quoted = format!("'{}'", folder.to_str().unwrap().replace('\'', r"'\''"));
            let moved = run(&shell, &format!("cd {quoted}"), RUN).await;
            assert_eq!(moved.ok, Some(true), "{name:?}: {}", moved.text);
            assert_eq!(shell.folder(), Some(folder), "{name:?}");
        }
        // a folder that is gone has no name any more
        run(&shell, "mkdir ../gone && cd ../gone && rmdir ../gone", RUN).await;
        assert_eq!(shell.folder(), None);
        run(&shell, "cd \"$HOME\"", RUN).await;
        assert_eq!(shell.folder().as_ref(), Some(&home.0));
        shell.close();
        assert_eq!(shell.folder(), None);
    });
}

/// A program of a test, which writes its process id into a file when it runs. It is killed at the end
/// of the test, however that comes.
struct Program {
    file: PathBuf,
}

impl Program {
    fn new(home: &Path, name: &str) -> Program {
        Program { file: home.join(name) }
    }

    /// A command that runs it: thirty seconds of sleep, after `first`.
    fn command(&self, first: &str) -> String {
        format!("sh -c '{first}; echo $$ > {}; exec sleep 30'", self.file.display())
    }

    fn pid(&self) -> Option<String> {
        let text = std::fs::read_to_string(&self.file).ok()?;
        text.strip_suffix('\n').map(str::to_string)
    }

    /// Sends it a signal; whether there was a process to take it.
    fn signal(&self, signal: &str) -> bool {
        self.pid().is_some_and(|pid| {
            let mut kill = Command::new("/bin/kill");
            let kill = kill.env_clear().args([signal, &pid]).stderr(Stdio::null());
            kill.status().expect("run kill").success()
        })
    }

    fn alive(&self) -> bool {
        self.signal("-0")
    }
}

impl Drop for Program {
    fn drop(&mut self) {
        self.signal("-KILL");
    }
}

/// Runs `command` in a shell of its own, and waits until `program` runs.
async fn running(home: &Path, command: &str, program: &Program) -> Shell {
    let shell = ready(home).await;
    shell.run(command).expect("run");
    shell.set_busy();
    until(|| program.pid().is_some(), "the program runs").await;
    shell
}

/// Puts the command of a program into another one.
type Wrap = fn(String) -> String;

/// Ignores all that a closing terminal may send.
const DEAF: &str = "trap \"\" INT HUP TERM";

#[test]
fn a_shell_closes_at_once_whatever_it_did_last() {
    let home = TempDir::new("waja-pty-test").unwrap();
    block_on(async {
        for (what, interrupt) in [("it runs a command", false), ("a command was interrupted", true)] {
            let shell = ready(home.path()).await;
            run(&shell, "sleep 30", quick(0.2)).await;
            if interrupt {
                shell.send("\x03").unwrap();
                // nobody reads the prompt that comes now
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
            let began = Instant::now();
            shell.close();
            let took = began.elapsed();
            assert!(took < Duration::from_secs(1), "{what}: {took:?}");
            assert!(shell.exited().is_some(), "{what}");
        }
    });
}

#[test]
fn shells_that_ignore_the_hang_up_end_together() {
    let home = TempDir::new("waja-pty-test").unwrap();
    block_on(async {
        let programs = ["a", "b", "c", "d", "e", "f"].map(|name| Program::new(home.path(), name));
        let mut shells = Vec::new();
        for program in &programs {
            let command = format!("{DEAF}; {}", program.command("true"));
            shells.push(running(home.path(), &command, program).await);
        }
        let began = Instant::now();
        close_all(&shells);
        let took = began.elapsed();
        assert!(took >= Duration::from_secs(1), "they had a second to end: {took:?}");
        assert!(
            took < Duration::from_secs(5),
            "one after another, a second each: {took:?}"
        );
        for (shell, program) in shells.iter().zip(&programs) {
            assert!(shell.exited().is_some());
            until(|| !program.alive(), "the program is gone").await;
        }
    });
}

#[test]
fn a_program_in_front_that_ignores_the_hang_up_is_ended() {
    let home = TempDir::new("waja-pty-test").unwrap();
    block_on(async {
        let wrappers: [(&str, Wrap); 3] = [
            ("alone", |program| program),
            ("behind a pipe", |program| format!("true | {program}")),
            // it runs in the process group of the shell itself
            ("in a substitution", |program| format!("x=$({program})")),
        ];
        for (at, (what, wrapped)) in wrappers.into_iter().enumerate() {
            let program = Program::new(home.path(), &format!("pid{at}"));
            let shell = running(home.path(), &wrapped(program.command(DEAF)), &program).await;
            shell.close();
            assert!(shell.exited().is_some(), "{what}");
            until(|| !program.alive(), what).await;
        }
    });
}

#[test]
fn a_program_has_a_second_to_end_well() {
    let home = TempDir::new("waja-pty-test").unwrap();
    block_on(async {
        let shell = ready(home.path()).await;
        let command = "sh -c 'trap \"sleep 0.1; echo well >> ended; exit\" HUP; touch up; while :; do sleep 0.1; done'; touch next";
        shell.run(command).unwrap();
        shell.set_busy();
        until(|| home.path().join("up").exists(), "the program runs").await;
        shell.close();
        let ended = std::fs::read_to_string(home.path().join("ended")).expect("it ended before the close did");
        assert_eq!(ended, "well\n");
        assert!(!home.path().join("next").exists(), "the shell does not go on");
    });
}

#[test]
fn what_was_put_in_the_background_may_live_on() {
    let home = TempDir::new("waja-pty-test").unwrap();
    block_on(async {
        let wrappers: [Wrap; 2] = [
            |program| format!("nohup {program} >/dev/null 2>&1 &"),
            |program| format!("x=$(nohup {program} >/dev/null 2>&1 & echo $!)"),
        ];
        for (at, wrapped) in wrappers.into_iter().enumerate() {
            let program = Program::new(home.path(), &format!("pid{at}"));
            let shell = ready(home.path()).await;
            let ran = run(&shell, &wrapped(program.command("true")), RUN).await;
            assert_eq!(ran.ok, Some(true), "{}", ran.text);
            until(|| program.pid().is_some(), "the program runs").await;
            let began = Instant::now();
            shell.close();
            let took = began.elapsed();
            assert!(took < Duration::from_secs(1), "nobody waits for it: {took:?}");
            assert!(program.alive(), "{}", wrapped("x".into()));
        }
    });
}

#[test]
fn a_program_is_not_told_to_hang_up_again_and_again() {
    let home = TempDir::new("waja-pty-test").unwrap();
    block_on(async {
        // the shell does not end when it is told, so it is told again and again
        let wrappers: [Wrap; 2] = [
            |program| format!("trap : HUP; {program}"),
            |program| format!("trap : HUP; x=$({program} >/dev/null 2>&1 & echo $!)"),
        ];
        for (at, wrapped) in wrappers.into_iter().enumerate() {
            let program = Program::new(home.path(), &format!("pid{at}"));
            let counts = format!(
                "sh -c 'trap \"echo told >> told{at}\" HUP; echo $$ > {}; while :; do sleep 0.05; done'",
                program.file.display()
            );
            let shell = running(home.path(), &wrapped(counts), &program).await;
            if at == 1 {
                let ran = follow(&shell, RUN, &Cancel::new()).await.expect("not cancelled");
                assert_eq!(ran.ok, Some(true), "{}", ran.text);
            }
            shell.close();
            let told = std::fs::read_to_string(home.path().join(format!("told{at}"))).expect("it was told");
            // the system tells the group in front once more when the shell is gone
            assert!(told.lines().count() <= 2, "{at}: {told:?}");
        }
    });
}

#[test]
fn a_second_close_is_harmless() {
    let home = TempDir::new("waja-pty-test").unwrap();
    block_on(async {
        let shell = ready(home.path()).await;
        shell.close();
        let code = shell.exited();
        assert!(code.is_some());
        shell.close();
        assert_eq!(shell.exited(), code);
        assert!(shell.run("true").is_err());
    });
}

#[test]
fn follow_ends_when_cancelled() {
    let home = TempDir::new("waja-pty-test").unwrap();
    block_on(async {
        let shell = ready(home.path()).await;
        shell.run("sleep 30").unwrap();
        shell.set_busy();
        let cancel = Cancel::new();
        let began = Instant::now();
        let (followed, ()) = tokio::join!(follow(&shell, RUN, &cancel), async {
            tokio::time::sleep(Duration::from_millis(100)).await;
            cancel.cancel();
        });
        assert!(followed.is_none());
        assert!(began.elapsed() < Duration::from_secs(1), "{:?}", began.elapsed());
        assert!(shell.busy());
        shell.close();
    });
}

#[test]
fn take_returns_what_is_buffered_and_empties_it() {
    let home = TempDir::new("waja-pty-test").unwrap();
    block_on(async {
        let shell = ready(home.path()).await;
        assert!(!shell.buffered());
        // One write, so once any of it is buffered all of it has arrived.
        shell.run("printf 'one\\ntwo\\r\\x1b[1mthree'; sleep 30").unwrap();
        shell.set_busy();
        let cancel = Cancel::new();
        let (followed, ()) = tokio::join!(follow(&shell, RUN, &cancel), async {
            until(|| shell.buffered(), "the output was buffered").await;
            cancel.cancel();
        });
        assert!(followed.is_none());
        while shell.absorb() {}
        assert!(shell.buffered());
        assert_eq!(shell.take(), "one\nthree");
        assert!(!shell.buffered());
        assert_eq!(shell.take(), "");
        shell.close();
    });
}
