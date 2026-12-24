//! A world for tests: temporary directories, captured output, scripted input and interrupts.
//! Compiled always, as the tests of the other crates use it.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, VecDeque};
use std::future::Future;
use std::path::PathBuf;
use std::rc::{Rc, Weak};
use std::task::{Poll, Waker};

use futures_util::future::LocalBoxFuture;
use futures_util::stream::{self, LocalBoxStream, StreamExt};
use tokio::sync::Notify;
use waja_util::{Result, TempDir};

use crate::app::{Boot, Sink, Source};

/// One user's machine: a home, a working folder, a terminal. Every [`World::boot`] starts a
/// program on the same directories, buffers, input and interrupter.
pub struct World {
    pub dir: TempDir,
    pub out: Buffer,
    pub err: Buffer,
    pub input: Lines,
    pub interrupt: Interrupter,
    /// Unix seconds. It stands still unless a test sets it.
    pub clock: Rc<Cell<i64>>,
}

impl Default for World {
    fn default() -> Self {
        Self::new()
    }
}

impl World {
    /// Makes `<tmp>/home` (the user's home), `<tmp>/home/.waja` (waja's home) and `<tmp>/work` (cwd).
    pub fn new() -> World {
        let dir = TempDir::new("waja-test").expect("make a temporary directory");
        let world = World {
            dir,
            out: Buffer::default(),
            err: Buffer::default(),
            input: Lines::default(),
            interrupt: Interrupter::default(),
            clock: Rc::new(Cell::new(1_800_000_000)),
        };
        for path in [world.root().join("home/.waja"), world.root().join("work")] {
            std::fs::create_dir_all(&path).expect("make a test directory");
        }
        world
    }

    /// The temporary directory with symlinks resolved, as a process sees its cwd.
    fn root(&self) -> PathBuf {
        std::fs::canonicalize(self.dir.path()).expect("resolve the temporary directory")
    }

    pub fn boot(&self) -> Boot {
        let root = self.root();
        let clock = self.clock.clone();
        Boot {
            home: root.join("home/.waja"),
            user_home: root.join("home"),
            cwd: root.join("work"),
            env: BTreeMap::new(),
            argv: Vec::new(),
            program: root.join("bin/waja"), // never there: a test that reaches exec fails, and runs nothing
            version: "0.0.0-test",
            stdin: Rc::new(self.input.clone()),
            stdout: Rc::new(self.out.clone()),
            stderr: Rc::new(self.err.clone()),
            clock: Rc::new(move || clock.get()),
            interrupts: Some(self.interrupt.stream()),
        }
    }
}

/// Captured output. Clones share the text.
#[derive(Clone, Default)]
pub struct Buffer(Rc<BufferInner>);

#[derive(Default)]
struct BufferInner {
    text: RefCell<String>,
    tty: Cell<bool>,
}

impl Buffer {
    /// All text written so far.
    pub fn text(&self) -> String {
        self.0.text.borrow().clone()
    }

    /// The text written so far, leaving the buffer empty.
    pub fn take(&self) -> String {
        std::mem::take(&mut *self.0.text.borrow_mut())
    }

    pub fn set_tty(&self, tty: bool) {
        self.0.tty.set(tty);
    }
}

impl Sink for Buffer {
    fn write(&self, text: &str) {
        self.0.text.borrow_mut().push_str(text);
    }

    fn is_tty(&self) -> bool {
        self.0.tty.get()
    }
}

/// Scripted input lines. Clones share the lines.
#[derive(Clone, Default)]
pub struct Lines(Rc<LinesInner>);

#[derive(Default)]
struct LinesInner {
    queue: RefCell<VecDeque<String>>,
    closed: Cell<bool>,
    tty: Cell<bool>,
    arrived: Notify,
}

impl Lines {
    pub fn push(&self, line: &str) {
        self.0.queue.borrow_mut().push_back(line.to_string());
        self.0.arrived.notify_waiters();
    }

    /// Ends the input: once the pushed lines are read, `read_line` gives `None`.
    pub fn close(&self) {
        self.0.closed.set(true);
        self.0.arrived.notify_waiters();
    }

    pub fn set_tty(&self, tty: bool) {
        self.0.tty.set(tty);
    }

    /// Opens the input again after [`Lines::close`], as the input of the next process.
    pub fn reopen(&self) {
        self.0.closed.set(false);
    }
}

impl Source for Lines {
    /// Waits until a line is pushed or the input is closed.
    fn read_line(&self) -> LocalBoxFuture<'_, Result<Option<String>>> {
        Box::pin(async move {
            loop {
                let arrived = self.0.arrived.notified();
                tokio::pin!(arrived);
                arrived.as_mut().enable();
                if let Some(line) = self.0.queue.borrow_mut().pop_front() {
                    return Ok(Some(line));
                }
                if self.0.closed.get() {
                    return Ok(None);
                }
                arrived.await;
            }
        })
    }

    fn is_tty(&self) -> bool {
        self.0.tty.get()
    }
}

/// The user's Ctrl+C, as a signal sent to the process. Clones share the streams.
#[derive(Clone, Default)]
pub struct Interrupter(Rc<RefCell<Vec<Weak<Listener>>>>);

/// The state of one interrupt stream.
#[derive(Default)]
struct Listener {
    pending: Cell<usize>,
    waker: RefCell<Option<Waker>>,
}

impl Interrupter {
    /// Makes every live interrupt stream handed out by [`World::boot`] yield one `()`.
    pub fn fire(&self) {
        let listeners: Vec<Rc<Listener>> = {
            let mut all = self.0.borrow_mut();
            all.retain(|listener| listener.strong_count() > 0); // dropped streams are forgotten
            all.iter().filter_map(Weak::upgrade).collect()
        };
        for listener in listeners {
            listener.pending.set(listener.pending.get() + 1);
            let waker = listener.waker.borrow_mut().take();
            if let Some(waker) = waker {
                waker.wake();
            }
        }
    }

    /// A stream of the interrupts fired from now on.
    fn stream(&self) -> LocalBoxStream<'static, ()> {
        let listener = Rc::new(Listener::default());
        self.0.borrow_mut().push(Rc::downgrade(&listener));
        stream::poll_fn(move |cx| {
            if listener.pending.get() > 0 {
                listener.pending.set(listener.pending.get() - 1);
                Poll::Ready(Some(()))
            } else {
                *listener.waker.borrow_mut() = Some(cx.waker().clone());
                Poll::Pending
            }
        })
        .boxed_local()
    }
}

/// The output of a terminal without the lines `bash: child setpgid (7 to 7): Operation not permitted`.
/// On a busy Mac bash now and then prints one when it starts a program, which runs all the same. A test
/// that compares a whole output takes it from here.
pub fn without_setpgid(text: &str) -> String {
    const START: &str = "bash: child setpgid (";
    const END: &str = "): Operation not permitted";
    let numbers = |text: &str| text.chars().all(|c| c.is_ascii_digit() || " to".contains(c));
    let (mut kept, mut rest, mut dropped) = (String::new(), text, false);
    while let Some((before, line)) = rest.split_once(START) {
        kept.push_str(before);
        match line.split_once(END) {
            Some((between, after)) if numbers(between) => {
                rest = after.strip_prefix('\n').unwrap_or(after);
                dropped = true;
            }
            _ => {
                kept.push_str(START);
                rest = line;
            }
        }
    }
    kept.push_str(rest);
    // what is left, as the terminal would have told it
    match (dropped, kept.trim()) {
        (false, _) => kept,
        (true, "") => "[no output]".into(),
        (true, left) => left.into(),
    }
}

/// Runs `future` to its end on a single-threaded runtime with a `LocalSet`, as the program runs.
pub fn run<F: Future>(future: F) -> F::Output {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("build a tokio runtime");
    tokio::task::LocalSet::new().block_on(&runtime, future)
}

#[cfg(test)]
mod tests {
    use super::without_setpgid;

    #[test]
    fn only_the_line_of_bash_is_dropped_from_an_output() {
        let line = "bash: child setpgid (60808 to 60808): Operation not permitted";
        for (text, left) in [
            (line.to_string(), "[no output]"),
            (format!("{line}\none\n{line}\ntwo"), "one\ntwo"),
            (format!("one{line}"), "one"),
            (format!("{line}\n[exit code 8]"), "[exit code 8]"),
            (" as it\nwas \n".to_string(), " as it\nwas \n"),
            (String::new(), ""),
            (
                "bash: child setpgid (x): Operation not permitted".into(),
                "bash: child setpgid (x): Operation not permitted",
            ),
            ("bash: rg: command not found".into(), "bash: rg: command not found"),
        ] {
            assert_eq!(without_setpgid(&text), left, "{text:?}");
        }
    }
}
