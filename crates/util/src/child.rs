//! A supervised line-oriented subprocess. Never inherit a terminal or a different environment.
use crate::{Error, Result};
use rustix::process::{Pid, Signal, WaitId, WaitIdOptions, kill_process, kill_process_group, waitid};
use std::cell::RefCell;
use std::path::Path;
use std::process::Stdio;
use std::rc::Rc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::task::JoinHandle;

/// How long to wait for a line of a [`Pipe`] whose program has ended.
const LAST: Duration = Duration::from_millis(50);

pub struct Pipe {
    child: Child,
    lines: Lines<BufReader<ChildStdout>>,
}

impl Pipe {
    pub fn spawn(program: &Path, cwd: &Path, env: Vec<(String, String)>, args: &[String]) -> Result<Self> {
        let mut child = Command::new(program)
            .args(args)
            .current_dir(cwd)
            .env_clear()
            .envs(env)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()?;
        let lines = BufReader::new(child.stdout.take().expect("piped stdout")).lines();
        Ok(Self { child, lines })
    }

    pub async fn write(&mut self, line: String) -> Result<()> {
        let input = self.child.stdin.as_mut().expect("piped stdin");
        input.write_all(line.as_bytes()).await?;
        input.write_all(b"\n").await?;
        Ok(())
    }

    /// For dedicated JSON-RPC pipes. Discard the pipe after an incomplete or oversized frame.
    pub async fn frame(&mut self, limit: usize) -> Result<String> {
        let mut text = String::new();
        self.lines.get_mut().take(limit as u64 + 1).read_line(&mut text).await?;
        if text.len() > limit || !text.ends_with('\n') {
            return Err(Error::Runtime("Invalid or incomplete subprocess frame".into()));
        }
        Ok(text)
    }

    pub async fn read(&mut self) -> Result<String> {
        self.lines
            .next_line()
            .await?
            .ok_or_else(|| Error::Runtime("Worker exited without completing its task".into()))
    }

    /// EOF interrupts the peer's active turn. Give it time to shut its own tools down. `heard` gets what it still
    /// says meanwhile.
    pub async fn close(mut self, mut heard: impl FnMut(&str)) -> Result<()> {
        drop(self.child.stdin.take());
        let (child, lines) = (&mut self.child, &mut self.lines);
        let ends = async {
            let ended = loop {
                tokio::select! {
                    biased;
                    line = lines.next_line() => match line {
                        Ok(Some(line)) => heard(&line),
                        _ => break child.wait().await,
                    },
                    ended = child.wait() => break ended,
                }
            };
            // what it wrote last may lie there still, and who has its output from it may keep that open
            while let Ok(Ok(Some(line))) = tokio::time::timeout(LAST, lines.next_line()).await {
                heard(&line);
            }
            ended
        };
        if tokio::time::timeout(Duration::from_secs(3), ends).await.is_err() {
            self.child.kill().await?;
        }
        Ok(())
    }
}

/// How long a [`Tended`] program has to end after it was interrupted, and after it was told to end.
const INTERRUPTED: Duration = Duration::from_millis(1500);
const TOLD: Duration = Duration::from_millis(500);
/// How long to wait until it is looked at again.
const LOOK: Duration = Duration::from_millis(10);
/// How much of its standard error is kept.
const COMPLAINT: usize = 600;

/// A program that is talked to line by line and runs others itself. It leads a group of its own, so an
/// interruption of the terminal does not reach it. It is asked to end before it is killed: who starts others in
/// groups of their own has to end them itself.
pub struct Tended {
    child: Child,
    input: Option<ChildStdin>,
    lines: Lines<BufReader<ChildStdout>>,
    errors: Rc<RefCell<Vec<u8>>>,
    /// Reads them.
    hears: JoinHandle<()>,
}

impl Tended {
    /// Must be called inside a `LocalSet`.
    pub fn spawn(program: &Path, args: &[String], env: &[(String, String)], cwd: &Path) -> Result<Tended> {
        let mut child = Command::new(program)
            .args(args)
            .current_dir(cwd)
            .process_group(0)
            .env_clear()
            .envs(env.iter().map(|(name, value)| (name, value)))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        let lines = BufReader::new(child.stdout.take().expect("piped output")).lines();
        let mut stderr = child.stderr.take().expect("piped errors");
        let errors: Rc<RefCell<Vec<u8>>> = Rc::default();
        let kept = errors.clone();
        let hears = tokio::task::spawn_local(async move {
            let mut part = [0; 1024];
            // all of it is read: a program that cannot write its warnings may stop
            while let Ok(n @ 1..) = stderr.read(&mut part).await {
                let mut kept = kept.borrow_mut();
                let room = COMPLAINT.saturating_sub(kept.len());
                kept.extend(&part[..n.min(room)]);
            }
        });
        Ok(Tended {
            input: child.stdin.take(),
            child,
            lines,
            errors,
            hears,
        })
    }

    pub async fn write(&mut self, line: &str) -> Result<()> {
        let input = self.input.as_mut().expect("the input is open until it is dropped");
        input.write_all(line.as_bytes()).await?;
        input.write_all(b"\n").await?;
        Ok(())
    }

    /// The next line; `None` when the program has closed its output. Nothing is lost when the caller stops
    /// waiting.
    pub async fn read(&mut self) -> Result<Option<String>> {
        Ok(self.lines.next_line().await?)
    }

    /// How it ended, once its output is closed, with the beginning of what it complained of. What it has
    /// started ends with it.
    pub async fn ended(&mut self) -> String {
        let mut status = "its output is closed".to_string();
        if self.ends_within(TOLD).await {
            self.signal_all(Signal::KILL);
            if let Ok(ended) = self.child.wait().await {
                status = ended.to_string();
            }
        }
        let _ = tokio::time::timeout(TOLD, &mut self.hears).await; // its last words may still be on their way
        let errors = String::from_utf8_lossy(&self.errors.borrow()).trim().to_string();
        if errors.is_empty() {
            status
        } else {
            format!("{status}: {errors}")
        }
    }

    /// Ends it and all that it has started, within two seconds.
    pub async fn stop(mut self) {
        self.signal(Signal::INT);
        if !self.ends_within(INTERRUPTED).await {
            self.signal(Signal::TERM);
            self.ends_within(TOLD).await;
        }
        self.signal_all(Signal::KILL);
        let _ = self.child.wait().await;
    }

    /// Whether it ends in this time. It is not reaped, so its number stays its own and that of its group.
    async fn ends_within(&self, time: Duration) -> bool {
        let until = Instant::now() + time;
        while let Some(pid) = self.pid() {
            let looks = WaitIdOptions::EXITED | WaitIdOptions::NOWAIT | WaitIdOptions::NOHANG;
            if !matches!(waitid(WaitId::Pid(pid), looks), Ok(None)) {
                break;
            }
            if Instant::now() >= until {
                return false;
            }
            tokio::time::sleep(LOOK).await;
        }
        true
    }

    /// Tells the program itself, as long as it runs.
    fn signal(&self, signal: Signal) {
        if let Some(pid) = self.pid() {
            let _ = kill_process(pid, signal);
        }
    }

    /// Tells it and all that it has started, but for what has a group of its own.
    fn signal_all(&self, signal: Signal) {
        if let Some(pid) = self.pid() {
            let _ = kill_process_group(pid, signal);
        }
    }

    /// `None` once it was waited for: the number may be that of another program by then.
    fn pid(&self) -> Option<Pid> {
        Pid::from_raw(i32::try_from(self.child.id()?).ok()?)
    }
}

impl Drop for Tended {
    fn drop(&mut self) {
        self.signal_all(Signal::TERM); // nobody can wait for it any more
    }
}

/// A program that is talked to over all three of its streams. It is killed when nobody holds it.
pub fn piped(program: &Path, args: &[String], env: &[(String, String)], cwd: &Path) -> Result<Child> {
    let child = Command::new(program)
        .args(args)
        .current_dir(cwd)
        .env_clear()
        .envs(env.iter().map(|(name, value)| (name, value)))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()?;
    Ok(child)
}

/// What became of a [`filter`].
pub struct Filtered {
    pub ok: bool,
    /// How it ended, in words.
    pub status: String,
    pub text: Vec<u8>,
    /// The beginning of what it wrote to its standard error.
    pub errors: String,
}

/// Gives a program a text on its standard input and takes what it makes of it, up to one byte
/// more than `limit`. The program is killed when the caller stops waiting.
pub async fn filter(
    command: &[String],
    cwd: &Path,
    env: Vec<(String, String)>,
    input: &str,
    limit: usize,
) -> Result<Filtered> {
    let (program, args) = command.split_first().expect("a program");
    let mut child = Command::new(program)
        .args(args)
        .current_dir(cwd)
        .env_clear()
        .envs(env)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()?;
    let mut stdin = child.stdin.take().expect("piped stdin");
    let stdout = child.stdout.take().expect("piped stdout");
    let stderr = child.stderr.take().expect("piped stderr");
    // each block owns its pipe and closes it at its end; a program may stop reading early
    let feed = async move {
        let _ = stdin.write_all(input.as_bytes()).await;
    };
    let take = async move {
        let mut text = Vec::new();
        stdout.take(limit as u64 + 1).read_to_end(&mut text).await.map(|_| text)
    };
    let complain = async move {
        let mut text = Vec::new();
        let mut stderr = stderr;
        let _ = (&mut stderr).take(600).read_to_end(&mut text).await;
        // the rest is read as well: a program that cannot write its warnings fails
        let _ = tokio::io::copy(&mut stderr, &mut tokio::io::sink()).await;
        String::from_utf8_lossy(&text).into_owned()
    };
    let ((), text, errors) = tokio::join!(feed, take, complain);
    let status = child.wait().await?;
    Ok(Filtered {
        ok: status.success(),
        status: status.to_string(),
        text: text?,
        errors,
    })
}

/// Start a home-scoped service independently of this terminal and its signals.
/// Reap it if this client outlives it. No client credentials are inherited.
pub fn start_mcp_host(program: &Path, home: &Path) -> Result<()> {
    start_service(program, home, home, &["--mcp-pool-host"])
}

/// A monitor and the PTY process have separate lifetimes. Send bootstrap
/// information through a private pipe, never environment or argv.
pub async fn terminal_service(
    program: &Path,
    home: &Path,
    cwd: &Path,
    role: &str,
    scope: &str,
    data: &[u8],
) -> Result<Child> {
    let mut child = Command::new(program)
        .args([role, scope])
        .current_dir(cwd)
        .process_group(0)
        .env_clear()
        .env("WAJA_HOME", home)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(false)
        .spawn()?;
    let mut input = child.stdin.take().expect("piped input");
    input.write_all(data).await?;
    input.write_all(b"\n").await?;
    Ok(child)
}

fn start_service(program: &Path, home: &Path, cwd: &Path, args: &[&str]) -> Result<()> {
    let mut child = Command::new(program)
        .args(args)
        .current_dir(cwd)
        .process_group(0)
        .env_clear()
        .env("WAJA_HOME", home)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    tokio::task::spawn_local(async move {
        let _ = child.wait().await;
    });
    Ok(())
}

/// Keeps a computer on mains power from sleeping as long as the answer is held, and no longer than this
/// process lives. `None` where the system has no program for it.
pub fn awake() -> Option<Child> {
    Command::new("/usr/bin/caffeinate")
        .args(["-s", "-w", &std::process::id().to_string()])
        .env_clear()
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .ok()
}

/// Has the app tell the user how much waits and how much is done. It ends by itself.
pub fn notify(program: &Path, env: &[(String, String)], waiting: u64, done: u64) -> Result<()> {
    let mut child = Command::new(program)
        .arg("--notify")
        .args([format!("waiting={waiting}"), format!("done={done}")])
        .env_clear()
        .envs(env.iter().map(|(name, value)| (name, value)))
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    tokio::task::spawn_local(async move {
        let _ = child.wait().await;
    });
    Ok(())
}

/// The request is delivered over an inherited pipe, never argv or a file.
/// Closing the CLI does not signal the worker. Its lifetime is bounded by
/// its job receipt, and an explicit cancellation removes that receipt.
pub async fn run_job(program: &Path, home: &Path, cwd: &Path, request: &[u8]) -> Result<()> {
    let mut child = Command::new(program)
        .arg("--job-call")
        .process_group(0)
        .current_dir(cwd)
        .env_clear()
        .env("WAJA_HOME", home)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    let mut input = child.stdin.take().expect("piped input");
    let reaper = tokio::task::spawn_local(async move { child.wait().await });
    input.write_all(request).await?;
    drop(input);
    let status = reaper
        .await
        .map_err(|_| Error::Runtime("Job worker stopped".into()))??;
    if !status.success() {
        return Err(Error::Runtime("Job worker stopped before delivering a result".into()));
    }
    Ok(())
}
