//! Port of `tests/test_core.py::OutputTest`, plus the Rust-only contracts of `ui`.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};
use std::time::Duration;

use tokio::time::timeout;
use waja_core::testing::{World, run};
use waja_core::ui::{self, CUT, StdIn, Write};
use waja_core::{App, Sink, Source};

/// Every write a stream received, one entry per write.
#[derive(Clone, Default)]
struct Writes(Rc<RefCell<Vec<String>>>);

impl Writes {
    fn take(&self) -> Vec<String> {
        std::mem::take(&mut *self.0.borrow_mut())
    }
}

impl Sink for Writes {
    fn write(&self, text: &str) {
        self.0.borrow_mut().push(text.to_string());
    }

    fn is_tty(&self) -> bool {
        false
    }
}

#[test]
fn compact_counts() {
    for (count, text) in [
        (0, "0"),
        (7, "7"),
        (999, "999"),
        (1000, "1.0K"),
        (1050, "1.1K"),
        (9949, "9.9K"),
        (9950, "10K"),
        (10_500, "11K"),
        (999_499, "999K"),
        (999_500, "1.0M"),
        (3_706_000, "3.7M"),
        (10u64.pow(9), "1.0B"),
        (10u64.pow(12), "1.0T"),
        (10u64.pow(15), "1.0Q"),
        (10u64.pow(18), "1e+18"),
    ] {
        assert_eq!(ui::number(count), text, "{count}");
    }
}

#[test]
fn marks_are_written_only_where_output_is_laid_out_and_marked_text_goes_out_whole() {
    let world = World::new();
    let app = App::new(world.boot());
    let out = Writes::default();
    app.set_stdout(Rc::new(out.clone()));
    let md = |text: &str| Write {
        text: text.to_string(),
        end: "\n".to_string(),
        mark: "md".to_string(),
        ..Write::default()
    };

    ui::write(&app, &format!("row{CUT} 9s")).unwrap();
    ui::write_with(&app, md("**a**\nb")).unwrap();
    assert_eq!(out.take(), ["row 9s\n", "**a**\nb\n"], "nobody lays it out: as it is");

    ui::set_marked(&app, true);
    ui::write_with(
        &app,
        Write {
            text: "half".to_string(),
            ..Write::default()
        },
    )
    .unwrap();
    assert!(ui::midline(&app));
    ui::write_with(&app, md("**a**\nb")).unwrap(); // in one piece, on lines of its own
    ui::write(&app, &format!("row{CUT} 9s")).unwrap();
    let written = out.take();
    assert_eq!(
        written,
        ["half", "\n", "\x1b_md\x1b\\**a**\nb\n", "row\x1b_\x1b\\ 9s\n"]
    );
    assert!(written[2].starts_with("\x1b_md\x1b\\"));
    assert!(!written[3].starts_with("\x1b_"), "a cut is not a mark at the start");
    assert!(!ui::midline(&app));
}

#[test]
fn failures_and_redirected_output_go_to_stderr() {
    let world = World::new();
    let app = App::new(world.boot());
    ui::fail(&app, &waja_util::Error::Lookup("Unknown command: x".into())).unwrap();
    assert_eq!(world.err.take(), "Error: Unknown command: x\n");
    ui::redirect_out(&app, true);
    ui::write(&app, "said").unwrap();
    assert_eq!(
        (world.out.text(), world.err.take()),
        (String::new(), "said\n".to_string())
    );
    ui::redirect_out(&app, false);
    ui::write(&app, "said").unwrap();
    assert_eq!(world.out.take(), "said\n");
}

#[test]
fn paint_is_plain_unless_stdout_is_a_terminal() {
    let world = World::new();
    let app = App::new(world.boot());
    assert_eq!(ui::paint(&app, "x", "error", true), "x");
    world.out.set_tty(true);
    assert_eq!(ui::paint(&app, "x", "error", true), "\x1b[1;38;2;243;139;168mx\x1b[0m");
    assert_eq!(ui::paint(&app, "x", "33", false), "\x1b[33mx\x1b[0m");
}

#[test]
fn read_drops_one_line_break_then_one_carriage_return() {
    let world = World::new();
    let app = App::new(world.boot());
    world.input.push("a\r\n");
    world.input.push("b\r\r");
    world.input.close();
    run(async {
        assert_eq!(ui::read(&app).await.unwrap().as_deref(), Some("a"));
        assert_eq!(ui::read(&app).await.unwrap().as_deref(), Some("b\r"));
        assert_eq!(ui::read(&app).await.unwrap(), None);
    });
}

#[test]
fn a_dropped_read_keeps_its_line() {
    let (send, receive) = mpsc::channel::<Option<Vec<u8>>>();
    let calls = Arc::new(AtomicUsize::new(0));
    let counted = calls.clone();
    let stdin = StdIn::with(
        move || {
            counted.fetch_add(1, Ordering::SeqCst);
            Ok(receive.recv().unwrap_or(None))
        },
        false,
    );
    assert!(!stdin.is_tty());
    run(async {
        let first = timeout(Duration::from_millis(20), stdin.read_line()).await;
        assert!(first.is_err(), "the reader has no line yet");
        send.send(Some("hello\n".as_bytes().to_vec())).unwrap();
        let line = timeout(Duration::from_secs(5), stdin.read_line())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(line.as_deref(), Some("hello"));
        assert_eq!(calls.load(Ordering::SeqCst), 1, "no second blocking read started");
        send.send(Some("สวัสดี".as_bytes().to_vec())).unwrap();
        let line = timeout(Duration::from_secs(5), stdin.read_line())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(line.as_deref(), Some("สวัสดี"));
        send.send(None).unwrap();
        let end = timeout(Duration::from_secs(5), stdin.read_line())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(end, None);
    });
}
