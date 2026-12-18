//! A world for tests: temporary directories, captured output, scripted input and interrupts.
//! Compiled always, as the tests of the other crates use it.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, VecDeque};
use std::future::Future;
use std::path::PathBuf;
use std::rc::Rc;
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
        Boot {
            home: root.join("home/.waja"),
            user_home: root.join("home"),
            cwd: root.join("work"),
            env: BTreeMap::new(),
            argv: Vec::new(),
            program: PathBuf::from("/usr/local/bin/waja"),
            version: "0.0.0-test",
            stdin: Rc::new(self.input.clone()),
            stdout: Rc::new(self.out.clone()),
            stderr: Rc::new(self.err.clone()),
            clock: Rc::new(|| 1_800_000_000),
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

/// The user's Ctrl+C. Clones share the interrupts.
#[derive(Clone, Default)]
pub struct Interrupter(Rc<InterrupterInner>);

#[derive(Default)]
struct InterrupterInner {
    pending: Cell<usize>,
    waker: RefCell<Option<Waker>>,
}

impl Interrupter {
    /// Makes the interrupt stream of the booted program yield one `()`.
    pub fn fire(&self) {
        self.0.pending.set(self.0.pending.get() + 1);
        if let Some(waker) = self.0.waker.borrow_mut().take() {
            waker.wake();
        }
    }

    /// A stream of the interrupts fired from now on. Streams of one interrupter share them:
    /// each interrupt goes to one stream.
    fn stream(&self) -> LocalBoxStream<'static, ()> {
        let inner = self.0.clone();
        stream::poll_fn(move |cx| {
            if inner.pending.get() > 0 {
                inner.pending.set(inner.pending.get() - 1);
                Poll::Ready(Some(()))
            } else {
                *inner.waker.borrow_mut() = Some(cx.waker().clone());
                Poll::Pending
            }
        })
        .boxed_local()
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
