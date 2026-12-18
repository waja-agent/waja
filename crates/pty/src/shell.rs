use crate::clean::clean;
use crate::follow::LIMIT;
use regex_lite::Regex;
use rustix::fd::{AsFd, OwnedFd};
use rustix::fs::{Mode, OFlags};
use rustix::io::{Errno, FdFlags};
use rustix::process::{Pid, Signal};
use rustix::pty::OpenptFlags;
use rustix::termios::{LocalModes, OptionalActions, Winsize};
use std::cell::{Cell, RefCell};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;
use waja_util::fs::write_atomic;
use waja_util::id::random_hex;
use waja_util::text::shorten;
use waja_util::{Error, Result, TempDir, Utf8Stream};

/// What a session runs: the program and its arguments, its whole environment and where it starts.
#[derive(Clone)]
pub struct Spawn {
    pub argv: Vec<String>,
    pub env: Vec<(String, String)>,
    pub cwd: PathBuf,
}

/// The environment shows its variable names only: its values may be secrets.
impl std::fmt::Debug for Spawn {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let names: Vec<&str> = self.env.iter().map(|(name, _)| name.as_str()).collect();
        f.debug_struct("Spawn")
            .field("argv", &self.argv)
            .field("env", &names)
            .field("cwd", &self.cwd)
            .finish()
    }
}

/// The start of a prompt no output can hold: the shell prints it, the exit code and `]`.
pub fn marker() -> String {
    format!("[waja:{}:", random_hex(4))
}

const SCRIPT: &str = "waja-script.sh";

/// A bash in a pseudo-terminal. It is busy from a command until its prompt comes back.
pub struct Shell {
    prompt: Regex,
    child: RefCell<Child>,
    pid: Pid,
    master: RefCell<Option<OwnedFd>>,
    folder: RefCell<Option<TempDir>>,
    decoder: RefCell<Utf8Stream>,
    /// The unfinished last line, as it came.
    pending: RefCell<String>,
    /// Whole lines, cleaned, for the model.
    text: RefCell<String>,
    busy: Cell<bool>,
    status: RefCell<String>,
    code: Cell<Option<i32>>,
}

impl Shell {
    /// Start `spawn` in a new pseudo-terminal of 25 rows and 80 columns without echo, with exactly
    /// `spawn.env` and the prompt and pager variables. It is busy until its first prompt.
    pub fn spawn(spawn: Spawn, marker: &str) -> Result<Shell> {
        let (program, args) = spawn
            .argv
            .split_first()
            .ok_or_else(|| Error::Runtime("A shell needs a program to run".into()))?;
        let prompt = Regex::new(&format!(r"{}(\d+)\]$", regex_lite::escape(marker)))
            .map_err(|e| Error::Runtime(e.to_string()))?;
        let (master, slave) = terminal()?;
        let folder = TempDir::new("waja-pty")?;
        std::fs::set_permissions(folder.path(), std::fs::Permissions::from_mode(0o700))?;

        let mut command = Command::new(program);
        command.args(args).current_dir(&spawn.cwd).env_clear();
        command.envs(spawn.env.iter().map(|(k, v)| (k, v)));
        let ps1 = format!("{marker}$?]");
        command.envs([
            ("PS1", ps1.as_str()),
            ("PS2", ""),
            ("HISTFILE", "/dev/null"),
            ("PAGER", "cat"),
            ("GIT_PAGER", "cat"),
        ]);
        command
            .stdin(Stdio::from(slave.try_clone()?))
            .stdout(Stdio::from(slave.try_clone()?))
            .stderr(Stdio::from(slave));
        controlling(&mut command);
        let child = command.spawn()?;
        drop(command); // the parent keeps no end of the terminal but the master
        let pid = Pid::from_child(&child);

        Ok(Shell {
            prompt,
            child: RefCell::new(child),
            pid,
            master: RefCell::new(Some(master)),
            folder: RefCell::new(Some(folder)),
            decoder: RefCell::new(Utf8Stream::new()),
            pending: RefCell::new(String::new()),
            text: RefCell::new(String::new()),
            busy: Cell::new(true),
            status: RefCell::new("0".into()),
            code: Cell::new(None),
        })
    }

    /// Write `command` to the session's script file and type one short line that runs it.
    pub fn run(&self, command: &str) -> Result<()> {
        let path = self
            .folder
            .borrow()
            .as_ref()
            .map(|folder| folder.path().join(SCRIPT))
            .ok_or_else(closed)?;
        write_atomic(&path, format!("{command}\n").as_bytes())?;
        self.send(&format!(". {}\n", quote(&path)))
    }

    /// Type `text` into the terminal.
    pub fn send(&self, text: &str) -> Result<()> {
        let master = self.master.borrow();
        let master = master.as_ref().ok_or_else(closed)?;
        let mut rest = text.as_bytes();
        while !rest.is_empty() {
            match rustix::io::write(master, rest) {
                Ok(0) => return Err(Error::Runtime("The terminal took no input".into())),
                Ok(n) => rest = &rest[n..],
                Err(Errno::INTR) => {}
                Err(e) => return Err(e.into()),
            }
        }
        Ok(())
    }

    /// Take in what arrived, without waiting: whole lines are kept for the model, the last
    /// unfinished one is checked for the prompt. True when any bytes came.
    pub fn absorb(&self) -> bool {
        let (came, got) = self.read();
        let mut pending = self.pending.borrow_mut();
        let joined = std::mem::take(&mut *pending) + &came;
        let mut lines: Vec<&str> = joined.split('\n').collect();
        let last = lines.pop().unwrap_or_default();
        let mut text = self.text.borrow_mut();
        let mut kept = std::mem::take(&mut *text);
        for line in lines {
            kept.push_str(&clean(line));
            kept.push('\n');
        }
        *text = shorten(&kept, LIMIT);
        let tail = clean(last);
        *pending = match self.prompt.captures(&tail) {
            Some(found) => {
                self.busy.set(false);
                *self.status.borrow_mut() = found[1].to_string();
                tail[..found.get(0).map_or(0, |m| m.start())].to_string()
            }
            None => last.to_string(),
        };
        if pending.chars().count() > LIMIT {
            *pending = shorten(&pending, LIMIT); // keep the tail, where a prompt may have begun
        }
        got
    }

    /// Everything the master has now, decoded; and whether any bytes came.
    fn read(&self) -> (String, bool) {
        let master = self.master.borrow();
        let Some(master) = master.as_ref() else {
            return (String::new(), false);
        };
        let mut decoder = self.decoder.borrow_mut();
        let mut came = String::new();
        let mut got = false;
        let mut buf = vec![0u8; 65536];
        loop {
            match rustix::io::read(master, &mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    got = true;
                    came.push_str(&decoder.push(&buf[..n]));
                }
                Err(Errno::INTR) => {}
                Err(_) => break, // EAGAIN: nothing more now; EIO: the terminal's other end is gone
            }
        }
        (came, got)
    }

    pub fn busy(&self) -> bool {
        self.busy.get()
    }

    pub fn set_busy(&self) {
        self.busy.set(true);
    }

    /// The exit code the last prompt showed.
    pub fn status(&self) -> String {
        self.status.borrow().clone()
    }

    /// Whether the kept text or the unfinished line holds anything but white space.
    pub fn buffered(&self) -> bool {
        !self.text.borrow().trim().is_empty() || !self.pending.borrow().trim().is_empty()
    }

    /// What is buffered for the model, kept text and the cleaned unfinished line, without leading
    /// and trailing line breaks; both are emptied.
    pub fn take(&self) -> String {
        let text = std::mem::take(&mut *self.text.borrow_mut());
        let pending = std::mem::take(&mut *self.pending.borrow_mut());
        (text + &clean(&pending)).trim_matches('\n').to_string()
    }

    /// The last line of output: the unfinished one, or else the last kept line.
    pub(crate) fn last_line(&self) -> String {
        let tail = clean(&self.pending.borrow());
        let tail = tail.trim();
        if !tail.is_empty() {
            return tail.to_string();
        }
        let text = self.text.borrow();
        text.trim().rsplit('\n').next().unwrap_or_default().to_string()
    }

    /// The exit code of the shell once it is gone; a signal that ended it as its negative number.
    pub fn exited(&self) -> Option<i32> {
        if self.code.get().is_none()
            && let Ok(Some(status)) = self.child.borrow_mut().try_wait()
        {
            self.code.set(status.code().or_else(|| status.signal().map(|s| -s)));
        }
        self.code.get()
    }

    /// End the shell: it is asked to hang up, which it passes on to what it started, then killed.
    /// A shell that waits for a command ends without telling it, so what runs in the foreground
    /// is told here, once the shell is gone. Then the terminal closes and the script is removed.
    pub fn close(&self) {
        let Some(master) = self.master.borrow_mut().take() else {
            return;
        };
        let job = rustix::termios::tcgetpgrp(&master).ok();
        for signal in [Signal::HUP, Signal::KILL] {
            for _ in 0..20 {
                if self.exited().is_some() {
                    break;
                }
                let _ = rustix::process::kill_process(self.pid, signal);
                std::thread::sleep(Duration::from_millis(50));
            }
        }
        if let Some(job) = job {
            let _ = rustix::process::kill_process_group(job, Signal::HUP);
        }
        drop(master);
        self.folder.borrow_mut().take();
    }
}

impl Drop for Shell {
    fn drop(&mut self) {
        self.close();
    }
}

fn closed() -> Error {
    Error::Runtime("The shell is closed".into())
}

/// `path` in single quotes for bash, a `'` inside written as `'\''`.
fn quote(path: &Path) -> String {
    format!("'{}'", path.to_string_lossy().replace('\'', r"'\''"))
}

/// A new pseudo-terminal: the master, non-blocking and closed on exec, and the slave, 25 by 80
/// without echo.
fn terminal() -> Result<(OwnedFd, OwnedFd)> {
    let master = rustix::pty::openpt(OpenptFlags::RDWR | OpenptFlags::NOCTTY)?;
    rustix::io::fcntl_setfd(&master, FdFlags::CLOEXEC)?;
    rustix::pty::grantpt(&master)?;
    rustix::pty::unlockpt(&master)?;
    let name = rustix::pty::ptsname(&master, Vec::new())?;
    let slave = rustix::fs::open(
        name.as_c_str(),
        OFlags::RDWR | OFlags::NOCTTY | OFlags::CLOEXEC,
        Mode::empty(),
    )?;
    let mut mode = rustix::termios::tcgetattr(&slave)?;
    mode.local_modes.remove(LocalModes::ECHO);
    rustix::termios::tcsetattr(&slave, OptionalActions::Now, &mode)?;
    let size = Winsize {
        ws_row: 25,
        ws_col: 80,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    rustix::termios::tcsetwinsize(&slave, size)?;
    let flags = rustix::fs::fcntl_getfl(master.as_fd())?;
    rustix::fs::fcntl_setfl(&master, flags | OFlags::NONBLOCK)?;
    Ok((master, slave))
}

/// Make the child a session leader with its standard input, the terminal, as its controlling
/// terminal. The pinned toolchain has no safe way: `CommandExt::setsid` is unstable.
#[allow(unsafe_code)]
fn controlling(command: &mut Command) {
    // SAFETY: the closure runs in the forked child between fork and exec, after its standard
    // streams are the terminal. It only calls `setsid` and `ioctl(0, TIOCSCTTY)` through rustix,
    // which are single system calls and async-signal-safe; it allocates nothing, takes no lock,
    // and an error becomes an `io::Error` from its raw errno, which allocates nothing either.
    unsafe {
        command.pre_exec(|| {
            rustix::process::setsid()?;
            rustix::process::ioctl_tiocsctty(rustix::stdio::stdin())?;
            Ok(())
        });
    }
}
