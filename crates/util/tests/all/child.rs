//! A program that is tended: talked to line by line, and ended with all it has started.

use std::path::Path;
use std::time::{Duration, Instant};

use waja_util::child::Tended;

const LONG: Duration = Duration::from_secs(20);

fn on(work: impl Future<Output = ()>) {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let set = tokio::task::LocalSet::new();
    runtime.block_on(set.run_until(async { tokio::time::timeout(LONG, work).await.expect("in time") }));
}

fn shell(script: &str) -> Tended {
    let env = [("PATH".to_string(), "/usr/bin:/bin".to_string())];
    Tended::spawn(
        Path::new("/bin/sh"),
        &["-c".into(), script.into()],
        &env,
        Path::new("/"),
    )
    .unwrap()
}

async fn line(child: &mut Tended) -> String {
    child.read().await.unwrap().expect("a line")
}

/// Whether a process is there, but for one that only waits to be reaped.
fn lives(pid: &str) -> bool {
    let told = std::process::Command::new("/bin/ps")
        .args(["-o", "stat=", "-p", pid])
        .output()
        .unwrap();
    let state = String::from_utf8(told.stdout).unwrap();
    !state.trim().is_empty() && !state.trim().starts_with('Z')
}

async fn ends(pid: &str) {
    while lives(pid) {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[test]
fn it_answers_line_by_line_and_tells_how_it_ended() {
    on(async {
        let mut child = shell(r#"while read -r said; do echo "got $said"; done; echo oh no >&2; exit 3"#);
        for said in ["one", "two"] {
            child.write(said).await.unwrap();
            assert_eq!(line(&mut child).await, format!("got {said}"));
        }
        let mut quits = shell("echo oh no >&2; exit 3");
        assert_eq!(quits.read().await.unwrap(), None);
        assert_eq!(quits.ended().await, "exit status: 3: oh no");
        child.stop().await;
    });
}

#[test]
fn it_has_just_the_environment_that_it_is_given() {
    on(async {
        let env = [("ONLY".to_string(), "this".to_string())];
        let mut child = Tended::spawn(Path::new("/usr/bin/env"), &[], &env, Path::new("/")).unwrap();
        assert_eq!(line(&mut child).await, "ONLY=this");
        assert_eq!(child.read().await.unwrap(), None);
    });
}

#[test]
fn it_may_end_by_itself_when_it_is_stopped() {
    on(async {
        // no shell: one that was started in the background cannot heed an interruption
        let script = r#"$| = 1; $SIG{INT} = sub { exit 0 }; print "$$\n"; select undef, undef, undef, 0.02 while 1;"#;
        let args = ["-e".to_string(), script.to_string()];
        let mut child = Tended::spawn(Path::new("/usr/bin/perl"), &args, &[], Path::new("/")).unwrap();
        let pid = line(&mut child).await;
        let begun = Instant::now();
        child.stop().await;
        assert!(begun.elapsed() < Duration::from_millis(1400), "{:?}", begun.elapsed());
        ends(&pid).await;
    });
}

/// With what it has started, within two seconds: a worker has three.
#[test]
fn it_is_killed_when_it_does_not_heed_a_stop() {
    on(async {
        let mut child = shell(r#"trap '' INT TERM; sleep 60 & echo "$$ $!"; while :; do sleep 0.05; done"#);
        let pids = line(&mut child).await;
        let begun = Instant::now();
        child.stop().await;
        assert!(begun.elapsed() < Duration::from_millis(2500), "{:?}", begun.elapsed());
        for pid in pids.split(' ') {
            ends(pid).await;
        }
    });
}

#[test]
fn it_is_told_to_end_when_nobody_holds_it() {
    on(async {
        let mut child = shell("echo $$; while :; do sleep 0.05; done");
        let pid = line(&mut child).await;
        drop(child);
        ends(&pid).await;
    });
}

/// Also when it heeds the stop itself and leaves others behind.
#[test]
fn what_it_leaves_behind_is_killed() {
    on(async {
        let leaves = r#"$| = 1; if (my $pid = fork) { $SIG{INT} = sub { exit 0 }; print "$pid\n"; } else { $SIG{INT} = $SIG{TERM} = "IGNORE"; } select undef, undef, undef, 0.02 while 1;"#;
        let args = ["-e".to_string(), leaves.to_string()];
        let mut child = Tended::spawn(Path::new("/usr/bin/perl"), &args, &[], Path::new("/")).unwrap();
        let pid = line(&mut child).await;
        child.stop().await;
        ends(&pid).await;

        let quits = r#"$| = 1; if (my $pid = fork) { print "$pid\n"; exit 4 } close STDOUT; close STDERR; $SIG{TERM} = "IGNORE"; select undef, undef, undef, 0.02 while 1;"#;
        let args = ["-e".to_string(), quits.to_string()];
        let mut child = Tended::spawn(Path::new("/usr/bin/perl"), &args, &[], Path::new("/")).unwrap();
        let pid = line(&mut child).await;
        assert_eq!(child.read().await.unwrap(), None);
        assert_eq!(child.ended().await, "exit status: 4");
        ends(&pid).await;
    });
}
