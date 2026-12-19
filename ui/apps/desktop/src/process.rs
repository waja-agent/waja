//! The way to `waja` as child programs: one for each open chat, and one for each short command.
//!
//! What a child reads and writes goes over sockets, not pipes. A wait on a socket can have a limit,
//! and ends when the socket is shut, also while something that the child started holds the other end
//! and goes on. So no thread here waits for anything but the child itself.

use std::cell::RefCell;
use std::io::{ErrorKind, Read, Write};
use std::net::Shutdown;
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, OnceLock};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use waja_app::port::{Call, Done, Incoming, Link, Open, Port, Sink};
use waja_app::words;
use waja_protocol::{ToWaja, decode_from, encode_to};

/// What `waja` answers to `pipe --check`: the protocol this app speaks.
const SPEAKS: &str = "waja pipe 2";

/// How long the program of a chat has to end once its input is closed.
const GRACE: Duration = Duration::from_secs(3);
/// How long a short command may take: `query models` waits for the provider.
const CALL: Duration = Duration::from_secs(60);
/// How long `waja` may take to say what it speaks.
const CHECK: Duration = Duration::from_secs(5);

/// How often a program that says nothing is looked at: whether it has ended, or is to be ended.
const GLANCE: Duration = Duration::from_millis(500);
/// How long an ended program may still have something in its output that was not read: none of it is
/// on its way any more, it only has to be taken.
const LEFT: Duration = Duration::from_secs(1);

/// The most bytes of one line of a chat, and of the output of a short command.
const MOST: usize = 64 * 1024 * 1024;
/// The most bytes of a line on stderr that is looked at.
const MOST_SAID: usize = 64 * 1024;

/// Starts `waja` at `program` with the variables of `env` and no others.
#[derive(Clone)]
pub struct Processes {
    pub program: PathBuf,
    pub env: Vec<(String, String)>,
}

impl Port for Processes {
    fn open(&self, open: Open, sink: Sink) -> Result<Box<dyn Link>, String> {
        let mut args = vec!["--isolated"];
        if let Some(id) = &open.chat {
            args.extend(["resume", id]);
        }
        args.extend(["pipe", "2", if open.every { "approve=all" } else { "approve=changes" }]);
        let program = Program::start(&self.program, &args, &self.env, Path::new(&open.cwd))?;
        let (lines, queue) = mpsc::channel();
        let closing = Closing::default();
        let (input, closes) = (program.input.clone(), closing.clone());
        thread::spawn(move || write(&input, queue, &closes));
        let closes = closing.clone();
        thread::spawn(move || read(program, &closes, &sink));
        Ok(Box::new(Chat {
            lines: RefCell::new(Some(lines)),
            closing,
        }))
    }

    fn call(&self, call: Call, cwd: &str, done: Done) {
        let (processes, cwd) = (self.clone(), cwd.to_string());
        thread::spawn(move || done(processes.run(&call, &cwd, CALL)));
    }
}

impl Processes {
    /// Runs a short command in the folder `cwd` and gives what it printed, or why it failed. After
    /// `limit` it is ended.
    pub fn run(&self, call: &Call, cwd: &str, limit: Duration) -> Result<String, String> {
        let until = Instant::now() + limit;
        let (args, input): (Vec<&str>, Option<&str>) = match call {
            Call::Query { what } => (["query"].into_iter().chain(what.split_whitespace()).collect(), None),
            Call::Provider { name, url } if url.is_empty() => (vec!["provider", name], None),
            Call::Provider { name, url } => (vec!["provider", name, url], None),
            Call::Model { id } => (vec!["model", id], None),
            Call::Key { provider, key } => (vec!["key", "set", provider], Some(key.reveal())),
            Call::Trust { folder, on: true } => (vec!["trust", "only", folder], None),
            Call::Trust { folder, on: false } => (vec!["trust", "off", "only", folder], None),
            Call::Rename { chat, title } => (vec!["chat", "rename", chat], Some(title)),
            Call::Delete { chat } => (vec!["chat", "delete", chat], None),
        };
        Program::start(&self.program, &args, &self.env, Path::new(cwd))?.answer(input, until)
    }
}

/// Whether the program is a `waja` that speaks with this app. It is asked in an empty home of its
/// own: the answer is about the program, not about the settings of the user.
pub fn check(program: &Path) -> Result<(), String> {
    let until = Instant::now() + CHECK;
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    let home = std::env::temp_dir().join(format!("waja-check-{}-{}", std::process::id(), now.as_nanos()));
    std::fs::create_dir(&home).map_err(not_started)?;
    let env = [("WAJA_HOME".to_string(), home.display().to_string())];
    let answer =
        Program::start(program, &["pipe", "--check"], &env, &home).and_then(|program| program.answer(None, until));
    let _ = std::fs::remove_dir_all(&home);
    if answer?.lines().last() == Some(SPEAKS) {
        Ok(())
    } else {
        Err(words::WAJA_OTHER_VERSION.into())
    }
}

fn not_started(error: std::io::Error) -> String {
    format!("{}: {error}", words::WAJA_NOT_STARTED)
}

// ---- an open chat ----

/// When the chat was told to end, by the app or by itself. Its program has [`GRACE`] from then on.
type Closing = Arc<OnceLock<Instant>>;

struct Chat {
    /// The way to the thread that writes; its end is the end of the input.
    lines: RefCell<Option<Sender<String>>>,
    closing: Closing,
}

impl Link for Chat {
    fn send(&self, message: &ToWaja) {
        if let Some(lines) = &*self.lines.borrow() {
            let _ = lines.send(encode_to(message) + "\n"); // nobody takes it once the program is gone
        }
    }

    fn close(&self) {
        self.closing.get_or_init(Instant::now);
        self.lines.take();
    }
}

impl Drop for Chat {
    fn drop(&mut self) {
        self.close();
    }
}

/// Writes the lines of a chat and then closes its input. A program that does not take them any more
/// cannot be talked to, so it is to end.
fn write(mut input: &UnixStream, lines: Receiver<String>, closing: &Closing) {
    for line in lines {
        if input.write_all(line.as_bytes()).is_err() {
            closing.get_or_init(Instant::now);
            break;
        }
    }
    let _ = input.shutdown(Shutdown::Write);
}

/// Hands on what a chat says until its program is gone, and then why.
fn read(mut program: Program, closing: &Closing, sink: &Sink) {
    let message = |line: &[u8]| {
        let line = str::from_utf8(line).ok();
        if let Some(message) = line.and_then(|line| decode_from(line).ok()) {
            sink(Incoming::Message(message));
        }
    };
    let mut lines = Lines::new(MOST);
    program.listen(
        || closing.get().map(|since| *since + GRACE),
        |bytes| lines.take(bytes, message),
    );
    lines.end(message);
    // Nothing can come from it any more, so it is to end also when nobody closed it.
    let since = *closing.get_or_init(Instant::now);
    let _ = program.input.shutdown(Shutdown::Both); // and nobody waits to write to it
    program.end(since + GRACE);
    let said = program.said();
    sink(Incoming::Gone { said });
}

// ---- a program ----

/// A child, and the ends of its streams that are on this side.
struct Program {
    child: Child,
    input: Arc<UnixStream>,
    output: UnixStream,
    errors: Arc<UnixStream>,
    /// Gives the reason on stderr, once that has ended.
    reason: Receiver<Option<String>>,
    /// Whether its time was over before it ended.
    late: bool,
}

/// A stream of a child: this side, and the one the child gets.
pub(crate) fn stream() -> std::io::Result<(UnixStream, Stdio)> {
    let (here, there) = UnixStream::pair()?;
    Ok((here, OwnedFd::from(there).into()))
}

impl Program {
    fn start(program: &Path, args: &[&str], env: &[(String, String)], cwd: &Path) -> Result<Program, String> {
        let (input, stdin) = stream().map_err(not_started)?;
        let (output, stdout) = stream().map_err(not_started)?;
        let (errors, stderr) = stream().map_err(not_started)?;
        let child = Command::new(program)
            .args(args)
            .env_clear()
            .envs(env.iter().map(|(name, value)| (name, value)))
            .current_dir(cwd)
            .stdin(stdin)
            .stdout(stdout)
            .stderr(stderr)
            .spawn()
            .map_err(|error| match cwd.is_dir() {
                true => not_started(error),
                false => words::FOLDER_NOT_THERE.to_string(),
            })?;
        let errors = Arc::new(errors);
        let (sent, reason) = mpsc::channel();
        let from = errors.clone();
        thread::spawn(move || sent.send(last_error(&from)));
        Ok(Program {
            child,
            input: Arc::new(input),
            output,
            errors,
            reason,
            late: false,
        })
    }

    /// Hands on the output until it ends, or the program has ended and all that it wrote is read.
    /// When the time that `until` gives is over, the program is ended.
    fn listen(&mut self, until: impl Fn() -> Option<Instant>, mut heard: impl FnMut(&[u8])) {
        let mut buffer = vec![0; 64 * 1024];
        let mut ended = None;
        loop {
            if ended.is_none() && !matches!(self.child.try_wait(), Ok(None)) {
                ended = Some(Instant::now());
            }
            let wait = match (ended, until().map(left)) {
                (Some(ended), _) if ended.elapsed() > LEFT => return,
                (Some(_), _) => Duration::ZERO,
                (None, Some(left)) if left.is_zero() => {
                    self.kill();
                    left
                }
                (None, left) => left.map_or(GLANCE, |left| left.min(GLANCE)),
            };
            // This fails only when the other end is closed, and then no read waits.
            let _ = self.output.set_read_timeout(Some(wait.max(Duration::from_millis(1))));
            match self.output.read(&mut buffer) {
                Ok(0) => return,
                Ok(count) => heard(&buffer[..count]),
                Err(error) if error.kind() == ErrorKind::Interrupted => {}
                Err(error) if waited(&error) && ended.is_none() => {}
                Err(_) => return,
            }
        }
    }

    /// Waits for the program to end, until its time is over; then it is ended.
    fn end(&mut self, until: Instant) -> Option<ExitStatus> {
        loop {
            match self.child.try_wait() {
                Ok(None) if !left(until).is_zero() => thread::sleep(Duration::from_millis(5)),
                Ok(None) => {
                    self.kill();
                    return self.child.wait().ok();
                }
                Ok(status) => return status,
                Err(_) => return None,
            }
        }
    }

    fn kill(&mut self) {
        self.late = true;
        let _ = self.child.kill();
    }

    /// The last error the program told, once it has ended.
    fn said(&self) -> Option<String> {
        self.reason.recv_timeout(LEFT).unwrap_or_else(|_| {
            // Something that it started still holds its stderr.
            let _ = self.errors.shutdown(Shutdown::Both);
            self.reason.recv().ok().flatten()
        })
    }

    /// Gives the program a line of input, if there is one, and takes its answer.
    fn answer(mut self, input: Option<&str>, until: Instant) -> Result<String, String> {
        if let Some(line) = input {
            let mut stdin = &*self.input;
            let _ = stdin.set_write_timeout(Some(left(until).max(Duration::from_millis(1))));
            // A program that does not take it says why, or is late.
            let _ = stdin.write_all(line.as_bytes()).and_then(|()| stdin.write_all(b"\n"));
        }
        let _ = self.input.shutdown(Shutdown::Both);
        let mut output = Vec::new();
        self.listen(
            || Some(until),
            |bytes| {
                if output.len() <= MOST {
                    output.extend_from_slice(bytes);
                }
            },
        );
        let status = self.end(until);
        let said = self.said();
        if self.late {
            Err(words::WAJA_TOO_SLOW.into())
        } else if status.is_some_and(|status| status.success()) && output.len() <= MOST {
            let text = String::from_utf8_lossy(&output);
            Ok(text.strip_suffix('\n').unwrap_or(&text).to_string())
        } else {
            Err(said.unwrap_or_else(|| words::WAJA_SAID_NOTHING.into()))
        }
    }
}

/// A program that nobody looks after any more does not stay, also when a thread here breaks off.
impl Drop for Program {
    fn drop(&mut self) {
        self.kill();
        let _ = self.child.wait();
        let _ = self.errors.shutdown(Shutdown::Both);
    }
}

/// The time up to `until`; none when it is over.
fn left(until: Instant) -> Duration {
    until.saturating_duration_since(Instant::now())
}

/// Whether a read ended because its time was over.
fn waited(error: &std::io::Error) -> bool {
    matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut)
}

/// Reads stderr until its end and gives the last line that begins with `Error: `, without that. The
/// other lines are for nobody.
fn last_error(mut errors: &UnixStream) -> Option<String> {
    let mut said = None;
    let mut line = |line: &[u8]| {
        if let Some(text) = line.strip_prefix(b"Error: ") {
            said = Some(String::from_utf8_lossy(text).into_owned());
        }
    };
    let mut lines = Lines::new(MOST_SAID);
    let mut buffer = vec![0; 16 * 1024];
    loop {
        match errors.read(&mut buffer) {
            Ok(count) if count > 0 => lines.take(&buffer[..count], &mut line),
            Err(error) if error.kind() == ErrorKind::Interrupted => {}
            _ => break,
        }
    }
    lines.end(&mut line);
    said.filter(|said| !said.is_empty())
}

/// Puts lines together from what is read piece by piece. One that is longer than `most` is dropped.
struct Lines {
    line: Vec<u8>,
    most: usize,
    dropped: bool,
}

impl Lines {
    fn new(most: usize) -> Lines {
        Lines {
            line: Vec::new(),
            most,
            dropped: false,
        }
    }

    /// Takes the next piece and gives each line that is whole with it, without its line feed.
    fn take(&mut self, bytes: &[u8], mut whole: impl FnMut(&[u8])) {
        for piece in bytes.split_inclusive(|byte| *byte == b'\n') {
            let (text, ends) = match piece.strip_suffix(b"\n") {
                Some(text) => (text, true),
                None => (piece, false),
            };
            self.dropped |= self.line.len() + text.len() > self.most;
            if self.dropped {
                self.line = Vec::new();
            } else {
                self.line.extend_from_slice(text);
            }
            if ends {
                self.end(&mut whole);
            }
        }
    }

    /// Gives the line that has no line feed behind it.
    fn end(&mut self, mut whole: impl FnMut(&[u8])) {
        if !self.dropped {
            whole(&self.line);
        }
        self.line.clear();
        self.dropped = false;
    }
}
