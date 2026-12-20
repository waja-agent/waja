//! Opt-in test of Rune's real controls and the bundled CLI. The caller supplies
//! a temporary WAJA_HOME with provider configuration and a fresh sibling work folder.
use super::{Effect, Event, FromWaja, Incoming, ToWaja, WIDE, Window, decode_from, words};
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};
use std::{env, fs, sync::mpsc, thread};
use waja_protocol::{PermissionMode, StepState, encode_to};

struct Pipe(Child);

impl Drop for Pipe {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
#[ignore = "requires WAJA_LIVE=1, a prepared temporary WAJA_HOME, WAJA_TEST_PROJECT and WAJA_TEST_CLI"]
fn auto_to_full_access_live() {
    assert_eq!(env::var("WAJA_LIVE").as_deref(), Ok("1"));
    let home = PathBuf::from(env::var_os("WAJA_HOME").unwrap()).canonicalize().unwrap();
    let root = home.parent().unwrap();
    assert!([env::temp_dir(), PathBuf::from("/tmp")].iter().any(|dir| {
        dir.canonicalize()
            .is_ok_and(|temp| root != temp && root.starts_with(temp))
    }));
    let project = PathBuf::from(env::var_os("WAJA_TEST_PROJECT").unwrap());
    assert_eq!(project.parent().unwrap().canonicalize().unwrap(), root);
    fs::create_dir(&project).unwrap();
    let code = format!("IRIS-{}", std::process::id());
    fs::write(project.join("input.txt"), &code).unwrap();

    let mut w = Window::new(WIDE, vec![]);
    w.button("gpt-5 · เปลี่ยนโมเดล");
    w.models(Ok(r#"{"models":["gpt-5","agilis-1"]}"#));
    w.press("menuitemcheckbox", "Agilis 1");
    w.types(
        "ใช้ terminal ในโฟลเดอร์นี้เท่านั้น ห้ามใช้เครือข่าย เรียกทีละคำสั่งแยก 4 ครั้ง ห้ามรวมคำสั่ง รอผลก่อนทำขั้นต่อไป\n\
         1. cat input.txt\n2. cp input.txt proof.txt\n3. touch done.txt\n4. cat proof.txt\nตอบรหัสที่อ่านได้",
    );
    w.button(words::SEND);
    let slot = w.shown();
    let start = w.did();
    let policy = start
        .iter()
        .find_map(|e| match e {
            Effect::Open { open, .. } if !open.every => Some(open.permissions.argument()),
            _ => None,
        })
        .unwrap();
    assert_eq!(policy, "approve=auto");
    let mut pipe = Pipe(
        Command::new(env::var_os("WAJA_TEST_CLI").unwrap())
            .args(["--isolated", "pipe", "2", &policy])
            .env_clear()
            .env("HOME", root)
            .env("WAJA_HOME", home.as_os_str())
            .env("WAJA_LIVE", "1")
            .env("PATH", "/usr/bin:/bin:/opt/homebrew/bin")
            .env("LANG", "en_US.UTF-8")
            .current_dir(&project)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let output = pipe.0.stdout.take().unwrap();
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        for line in BufReader::new(output).lines().map_while(Result::ok) {
            if tx.send(line).is_err() {
                break;
            }
        }
    });
    let deadline = Instant::now() + Duration::from_secs(150);
    let mut effects = start;
    let mut grant = None;
    let mut accepted = false;
    let mut ran = 0;
    let mut completed = 0;
    let mut model_used = false;
    let mut answered = false;
    loop {
        for effect in effects {
            if let Effect::Send { message, .. } = effect {
                match message {
                    ToWaja::TurnAccess { id, enabled: true, .. } => assert!(grant.replace(id).is_none()),
                    ToWaja::Message { .. } if grant.is_none() => {}
                    _ => panic!("Unexpected action from the chat"),
                }
                writeln!(pipe.0.stdin.as_mut().unwrap(), "{}", encode_to(&message)).unwrap();
            }
        }
        let line = rx
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .unwrap();
        let event = decode_from(&line).unwrap();
        let running = matches!(&event, FromWaja::Step(s) if s.state == StepState::Running);
        let done = matches!(event, FromWaja::Done {});
        match &event {
            FromWaja::Ask(_) | FromWaja::Choice { .. } => panic!("Paused for another answer"),
            FromWaja::Bad { .. } | FromWaja::Error { .. } => panic!("The live turn failed"),
            FromWaja::Assistant { text } => answered = text.contains(&code),
            FromWaja::Usage(usage) => {
                let sample = &usage["waja"];
                model_used |= sample["kind"] == "chat" && sample["model"] == "agilis-1";
                assert!(!accepted || sample["kind"] != "approval");
            }
            FromWaja::Step(s) => {
                assert!(!matches!(
                    s.state,
                    StepState::Failed | StepState::Blocked | StepState::Skipped
                ));
                if s.state == StepState::Ok {
                    completed += 1;
                    if accepted {
                        ran += 1;
                    }
                }
            }
            FromWaja::Reply { id, code, .. } => {
                assert_eq!(grant, Some(*id));
                assert_eq!(*code, 0);
                accepted = true;
            }
            _ => {}
        }
        w.on(Event::Incoming {
            slot,
            what: Incoming::Message(event),
        });
        if done {
            break;
        }
        if running && grant.is_none() {
            assert_eq!(w.chat().active_permission(), Some((PermissionMode::Auto, false)));
            w.button("Auto");
            w.button("Full access");
            w.wait(0.5);
            w.button("ยืนยัน");
            assert!(w.chat().turn_access_pending());
        }
        if accepted {
            assert_eq!(w.chat().active_permission(), Some((PermissionMode::Bypass, false)));
        }
        effects = w.did();
    }
    w.settle();
    assert!(model_used);
    assert!(completed >= 4, "expected separate tool calls, completed {completed}");
    assert!(accepted && ran >= 2);
    assert!(answered);
    assert_eq!(fs::read_to_string(project.join("proof.txt")).unwrap(), code);
    assert!(project.join("done.txt").is_file());
    assert!(w.says_it(&code) && w.has_button("Full access"));
    assert!(!w.chat().works() && !w.has_button("ยืนยัน"));
}
