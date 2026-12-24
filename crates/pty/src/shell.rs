use crate::clean::clean;
use crate::folder::folder;
use crate::process::{Process, children, process};
use regex_lite::Regex;
use rustix::fd::{AsFd, OwnedFd};
use rustix::fs::{Mode, OFlags};
use rustix::io::{Errno, FdFlags};
use rustix::process::{Pid, Signal, kill_process, kill_process_group};
use rustix::pty::OpenptFlags;
use rustix::termios::{LocalModes, OptionalActions, Winsize};
use std::cell::{Cell, RefCell};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::LazyLock;
use std::time::{Duration, Instant};
use waja_util::fs::write_atomic;
use waja_util::id::random_hex;
use waja_util::{Error, Result, TempDir, Utf8Stream};

// Bound each buffer before the tool layer saves the result and selects a preview.
fn bound(text: &mut String) {
    use crate::follow::LIMIT as CAP;
    if text.len() > CAP {
        text.replace_range(
            text.floor_char_boundary(CAP / 2)..text.ceil_char_boundary(text.len() - CAP / 4),
            "\n[Terminal capture limit reached, middle omitted]\n",
        );
    }
}

/// What bash says now and then on a busy Mac when it starts a program, which runs all the same.
static REFUSED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"bash: child setpgid \(\d+ to \d+\): Operation not permitted\r?\n").expect("valid REFUSED")
});

/// Takes the lines of [`REFUSED`] out of what a terminal showed. True when there were any.
fn unsaid(text: &mut String) -> bool {
    let said = cfg!(target_os = "macos") && text.contains("bash: child setpgid (") && REFUSED.is_match(text);
    if said {
        *text = REFUSED.replace_all(text, "").into_owned();
    }
    said
}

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

/// `kill_process` or `kill_process_group`.
type Kill = fn(Pid, Signal) -> rustix::io::Result<()>;

/// A program that came in front less than this ago may have been started just now.
const YOUNG: Duration = Duration::from_millis(50);
const STEP: Duration = Duration::from_millis(2);
/// How long the shells of a script may do the same without a program that they wait for, and how long one
/// that waited for nothing may take to end once it is interrupted.
const WATCH: Duration = Duration::from_millis(250);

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
    /// The process group that was last seen in front of the terminal, and since when it is there.
    front: Cell<(Pid, Instant)>,
    /// The process group that was in front when the last prompt came: the shell, or one that was
    /// started inside it, such as `bash --norc`, which shows the same prompt.
    asking: Cell<Pid>,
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
            front: Cell::new((pid, Instant::now())),
            asking: Cell::new(pid),
            status: RefCell::new("0".into()),
            code: Cell::new(None),
        })
    }

    /// Write `command` to the session's script file and type one short line that runs it.
    pub fn run(&self, command: &str) -> Result<()> {
        self.run_tracked(command, None)
    }

    /// Temporary assignments are scoped to the sourced command. Do not leak
    /// a previous job's result path into the next interactive command.
    pub fn run_tracked(&self, command: &str, receipt: Option<(&str, &Path)>) -> Result<()> {
        let path = self
            .folder
            .borrow()
            .as_ref()
            .map(|folder| folder.path().join(SCRIPT))
            .ok_or_else(closed)?;
        write_atomic(&path, format!("{command}\n").as_bytes())?;
        let prefix = receipt.map_or_else(String::new, |(id, out)| {
            format!("WAJA_CALL_ID={} WAJA_CALL_RESULT={} ", quote(Path::new(id)), quote(out))
        });
        self.send(&format!("{prefix}. {}\n", quote(&path)))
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

    /// Ctrl+C for what runs, if anything does: for the program in front, and for the shell, which
    /// would go on to the next command otherwise. A script with a trap of its own may go on.
    pub async fn interrupt(&self) -> Result<()> {
        self.absorb();
        if !self.busy() || self.exited().is_some() {
            return Ok(());
        }
        if self.in_front_for(YOUNG) {
            let there = self.script(&[]);
            let mut lives = there.iter().filter(|one| one.lives()).peekable();
            if lives.peek().is_some() && lives.all(|one| !one.copy) {
                return self.ctrl_c(); // the shell waits for a program, as it mostly does
            }
        }
        self.stop().await
    }

    /// Ctrl+C for all that the script runs now, while its shells are held.
    ///
    /// A shell that is interrupted while it starts a program loses the terminal to it: the program runs on,
    /// and the shell may end. And one whose program ends in its own way goes on with the next command. So
    /// the programs hear of it first, and the shell of the script when nothing of what it started is left.
    ///
    /// The shells of subshells, pipelines and substitutions are copies of it. Bash stops there when the
    /// program that it waits for dies of the Ctrl+C, with its own trap if it has one. When the program ends
    /// in another way that shell would go on, so it is ended.
    ///
    /// Programs that take longer than [`GRACE`] are not waited for. The script may go on behind them.
    async fn stop(&self) -> Result<()> {
        let Some(mut held) = self.hold().await else {
            return Ok(());
        };
        self.ctrl_c()?;
        let told = Instant::now();
        let programs = |there: &[Process]| -> Vec<Process> {
            there.iter().filter(|one| !one.copy && one.lives()).copied().collect()
        };
        let known = |one: &Process, by: &[Process]| by.iter().any(|other| other.pid == one.pid);
        let mut heard = programs(&self.script(&[]));
        // the copies of the shell that were let go: those that end, or run their trap, and those that
        // waited for nothing
        let mut left: Vec<Pid> = Vec::new();
        let mut loose: Vec<(Pid, Instant)> = Vec::new();
        while told.elapsed() < GRACE {
            let there = self.script(&left);
            let programs = programs(&there);
            let mut waits = !programs.is_empty();
            for one in &programs {
                if !known(one, &heard) {
                    self.ctrl_c()?; // it took the first one for that of its shell, before it had begun
                    heard.push(*one);
                }
            }
            for pid in there.iter().filter(|one| one.copy && one.lives()).map(|one| one.pid) {
                if left.contains(&pid) {
                    continue;
                }
                let its = || there.iter().filter(|one| one.child_of(pid));
                if its().any(Process::lives) {
                    waits = true;
                } else if let Some((_, since)) = loose.iter().find(|(one, _)| *one == pid) {
                    waits = true;
                    if since.elapsed() >= WATCH {
                        let _ = kill_process(pid, Signal::KILL);
                    }
                } else {
                    // the shell may have taken note of an end just before it was held
                    let gone = heard.iter().any(|one| one.child_of(pid) && !known(one, &there));
                    let goes_on = gone || its().any(Process::ended_well);
                    let _ = kill_process(pid, if goes_on { Signal::TERM } else { Signal::INT });
                    held.let_go(pid);
                    if goes_on || its().next().is_some() {
                        left.push(pid);
                    } else {
                        loose.push((pid, Instant::now()));
                        waits = true;
                    }
                }
            }
            if !waits {
                break;
            }
            tokio::time::sleep(LOOK).await;
            self.absorb();
        }
        Ok(())
    }

    /// Holds the shells of the script at a moment when each waits for a program. `None` when the script has
    /// ended meanwhile.
    ///
    /// Bash puts a Ctrl+C off while it starts a program, and a copy of it that has not begun its program
    /// yet may take it for that of the shell. Nor does such a copy get on by itself: on Linux it waits for its
    /// shell first. So when a shell is found at that, or between two programs, all go on for a moment, and
    /// for longer each time, as on a busy computer it takes a while until they run at all. When nothing has
    /// changed for [`WATCH`] it runs something of its own, such as a loop.
    async fn hold(&self) -> Option<Held> {
        let began = Instant::now();
        let (mut seen, mut since) = (Vec::new(), began);
        let mut pause = STEP;
        let mut held = Held::default();
        while self.busy() && self.exited().is_none() {
            // a shell around another is held first and let go last, or it would take it for a stopped job
            let asking = self.asking();
            for shell in [self.pid, asking] {
                held.hold(shell).await;
            }
            let there = self.script(&[]);
            let now: Vec<Pid> = there.iter().map(|one| one.pid).collect();
            if now != seen {
                (seen, since) = (now, Instant::now());
            }
            let over = since.elapsed() >= WATCH || began.elapsed() >= GRACE;
            // until it has taken note of the end of a program it starts no other
            let waits = |pid: Pid| there.iter().any(|one| one.child_of(pid));
            let copies = || there.iter().filter(|one| one.copy && one.lives()).map(|one| one.pid);
            if let Some(next) = copies().find(|pid| !held.has(*pid) && (over || waits(*pid))) {
                held.hold(next).await;
                continue; // it may have started something meanwhile
            }
            if over || (waits(asking) && copies().all(|pid| held.has(pid) && waits(pid))) {
                return Some(held);
            }
            held = Held::default();
            tokio::time::sleep(pause).await;
            pause = (pause * 2).min(AGAIN);
            self.absorb();
        }
        None
    }

    /// What the script runs now: its programs, and the copies of its shell, with what those run but for the
    /// ones in `without`. What runs in the background is in a process group that is not in front, and so is
    /// for a moment what is on its way there.
    fn script(&self, without: &[Pid]) -> Vec<Process> {
        let shell = self.asking();
        let mut there = Vec::new();
        let mut shells = vec![shell];
        while let Some(next) = shells.pop() {
            let started = children(next);
            // looked up behind them: whatever has begun its program by then had come to the front before
            let front = self.look().0;
            for one in started {
                if [shell, front]
                    .iter()
                    .any(|group| group.as_raw_nonzero().get() == one.group)
                {
                    if one.copy && one.lives() && !without.contains(&one.pid) {
                        shells.push(one.pid);
                    }
                    there.push(one);
                }
            }
        }
        there
    }

    /// Ctrl+C in the terminal, which its front hears, and the same for the process group of the shell
    /// that runs the script: the shell and the shells of its substitutions.
    fn ctrl_c(&self) -> Result<()> {
        self.signal(kill_process_group, Signal::INT);
        self.signal_inner(kill_process_group, Signal::INT);
        self.send("\x03")
    }

    /// The shell that runs the script: the one whose prompt came last, if it is still there. Its
    /// number is surely that of a shell in this terminal while it belongs to the session of ours.
    fn asking(&self) -> Pid {
        let asking = self.asking.get();
        let ours = self.exited().is_none() && rustix::process::getsid(Some(asking)) == Ok(self.pid);
        if ours { asking } else { self.pid }
    }

    /// Signals the shell, or with `kill_process_group` its process group. The number is its own until
    /// its end was taken note of.
    fn signal(&self, kill: Kill, signal: Signal) {
        if self.exited().is_none() {
            let _ = kill(self.pid, signal);
        }
    }

    /// As [`Shell::signal`], for the shell inside this one that runs the script, if there is one.
    fn signal_inner(&self, kill: Kill, signal: Signal) {
        let asking = self.asking();
        if asking != self.pid {
            let _ = kill(asking, signal);
        }
    }

    /// Whether a program is in front of the terminal, the same one for at least this long.
    fn in_front_for(&self, long: Duration) -> bool {
        let (group, since) = self.look();
        group != self.asking() && since.elapsed() >= long
    }

    /// The process group in front of the terminal, and since when it is known to be there: the shell
    /// itself when none is.
    fn look(&self) -> (Pid, Instant) {
        let group = self
            .master
            .borrow()
            .as_ref()
            .and_then(|master| rustix::termios::tcgetpgrp(master).ok())
            .unwrap_or(self.pid);
        let (known, since) = self.front.get();
        if group == known {
            return (known, since);
        }
        self.front.set((group, Instant::now()));
        self.front.get()
    }

    /// Take in what arrived, without waiting: whole lines are kept for the model, the last
    /// unfinished one is checked for the prompt. True when any bytes came, but for what [`REFUSED`]
    /// is about: that is neither output nor a sign of life.
    pub fn absorb(&self) -> bool {
        self.look();
        let (came, got) = self.read();
        if !got && came.is_empty() {
            return false;
        }
        let mut pending = self.pending.borrow_mut();
        let known = pending.len();
        let mut joined = std::mem::take(&mut *pending) + &came;
        let got = got && (!unsaid(&mut joined) || joined.len() > known);
        let mut lines: Vec<&str> = joined.split('\n').collect();
        let last = lines.pop().unwrap_or_default();
        let mut text = self.text.borrow_mut();
        let mut kept = std::mem::take(&mut *text);
        for line in lines {
            kept.push_str(&clean(line));
            kept.push('\n');
        }
        bound(&mut kept);
        *text = kept;
        let tail = clean(last);
        *pending = match self.prompt.captures(&tail) {
            Some(found) => {
                self.busy.set(false);
                self.asking.set(self.look().0);
                *self.status.borrow_mut() = found[1].to_string();
                tail[..found.get(0).map_or(0, |m| m.start())].to_string()
            }
            None => last.to_string(),
        };
        bound(&mut pending);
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
                    // Return control to the event loop even under continuous output.
                    if came.len() >= 256 * 1024 {
                        break;
                    }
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

    /// The folder that what is in front of the terminal is in now, with its links resolved: the shell,
    /// or a program or another shell that it runs. The system tells it, so nothing that was printed
    /// here or set in a shell can change it. `None` when the system does not tell, as for a program of
    /// another user, and when the shell or the folder is gone.
    pub fn folder(&self) -> Option<PathBuf> {
        if self.exited().is_some() {
            return None;
        }
        folder(self.look().0)
    }

    /// End the shell and what runs in front of its terminal, see [`close_all`].
    pub fn close(&self) {
        close_all([self]);
    }
}

impl Drop for Shell {
    fn drop(&mut self) {
        self.close();
    }
}

/// How long a shell, and what runs in front of its terminal, may take to end once told to hang up. So
/// long at most the programs of an interrupted script are waited for.
const GRACE: Duration = Duration::from_secs(1);
/// How long they are waited for at most once they are killed, which no program can ignore.
const KILLED: Duration = Duration::from_secs(1);
/// How often a closing terminal is looked at.
const LOOK: Duration = Duration::from_millis(10);
/// How often a shell is told again: a signal that comes just ahead of its waiting for a command is
/// not seen by it, and one that comes just as that command ends does not stop it.
const AGAIN: Duration = Duration::from_millis(50);

/// Shells that are held, and let go with this, the last one first.
#[derive(Default)]
struct Held(Vec<Pid>);

impl Held {
    fn has(&self, pid: Pid) -> bool {
        self.0.contains(&pid)
    }

    /// Holds this one too, and waits until it has stopped. On a busy machine that takes a while after the
    /// signal, and until then it still notices what happens to a shell inside it.
    async fn hold(&mut self, pid: Pid) {
        if self.has(pid) {
            return;
        }
        self.0.push(pid);
        let _ = kill_process(pid, Signal::STOP);
        let began = Instant::now();
        while process(pid).is_some_and(|one| !one.stopped && one.lives()) && began.elapsed() < GRACE {
            tokio::time::sleep(STEP).await;
        }
    }

    fn let_go(&mut self, pid: Pid) {
        self.0.retain(|it| *it != pid);
        let _ = kill_process(pid, Signal::CONT);
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        for &pid in self.0.iter().rev() {
            let _ = kill_process(pid, Signal::CONT);
        }
    }
}

/// End these shells together, and with each the process group in front of its terminal. All are told
/// to hang up, and what is still there a second later is killed, so it takes little more than that
/// second however many they are. What a command put in the background hears of the hang-up from its
/// shell, and may live on. Then the terminals close and the scripts are removed.
pub fn close_all<'a>(shells: impl IntoIterator<Item = &'a Shell>) {
    let mut closing: Vec<Closing> = shells.into_iter().filter_map(Closing::new).collect();
    let began = Instant::now();
    let mut told = began;
    for one in &mut closing {
        one.hang_up();
    }
    loop {
        closing.retain_mut(|one| !one.over()); // its terminal closes as it goes
        let spent = began.elapsed();
        if closing.is_empty() || spent >= GRACE + KILLED {
            return;
        }
        if spent >= GRACE {
            closing.iter_mut().for_each(Closing::kill);
        } else if told.elapsed() >= AGAIN {
            told = Instant::now();
            closing.iter_mut().for_each(Closing::hang_up);
        }
        std::thread::sleep(LOOK);
    }
}

/// A shell that is being closed. Its terminal is read until the end: on macOS a shell cannot finish
/// exiting while what it printed last is still unread.
struct Closing<'a> {
    shell: &'a Shell,
    master: OwnedFd,
    /// Goes with the terminal.
    _folder: Option<TempDir>,
    /// The process groups seen in front of this terminal.
    seen: Vec<Pid>,
    /// Those of them that have to end with it. One that is gone is taken out at the next look: its
    /// number may come to belong to somebody else.
    front: Vec<Pid>,
    /// Whether the shell itself is at its prompt. What is in its own process group then was put in
    /// the background, as by `x=$(nohup program &)`.
    idle: bool,
}

impl<'a> Closing<'a> {
    /// `None` for a shell that is closed already.
    fn new(shell: &'a Shell) -> Option<Closing<'a>> {
        shell.absorb(); // its prompt may have come since it was last looked at
        Some(Closing {
            shell,
            master: shell.master.borrow_mut().take()?,
            _folder: shell.folder.borrow_mut().take(),
            seen: Vec::new(),
            front: Vec::new(),
            idle: !shell.busy(),
        })
    }

    /// The process group in front of the terminal. Only while the shell lives, which leads the
    /// session of the terminal, does the number surely name a group of this terminal.
    fn in_front(&self) -> Option<Pid> {
        let group = rustix::termios::tcgetpgrp(&self.master).ok()?;
        self.shell.exited().is_none().then_some(group)
    }

    /// Takes in the group that is in front now, and gives it when it is a new one.
    fn look(&mut self) -> Option<Pid> {
        let group = self.in_front().filter(|group| !self.seen.contains(group))?;
        self.seen.push(group);
        if group != self.shell.pid || !self.idle {
            self.front.push(group);
        }
        Some(group)
    }

    /// Tells the shell to hang up, and once every group that comes in front. The shell comes first:
    /// with its program gone, it would go on to the next command.
    fn hang_up(&mut self) {
        let new = self.look();
        self.shell.signal(kill_process, Signal::HUP);
        if let Some(group) = new {
            let _ = kill_process_group(group, Signal::HUP);
        }
    }

    fn kill(&mut self) {
        self.look();
        self.shell.signal(kill_process, Signal::KILL);
        for group in &self.front {
            let _ = kill_process_group(*group, Signal::KILL);
        }
    }

    /// Whether the shell and all that was in front have ended. What they still print is dropped.
    fn over(&mut self) -> bool {
        let mut buf = [0u8; 4096];
        // at most so much at one look: a program may print faster than this reads
        for _ in 0..64 {
            match rustix::io::read(&self.master, &mut buf) {
                Ok(0) | Err(Errno::AGAIN) | Err(Errno::IO) => break,
                _ => {}
            }
        }
        self.front
            .retain(|group| rustix::process::test_kill_process_group(*group).is_ok());
        self.shell.exited().is_some() && self.front.is_empty()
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

/// The signals that a terminal, or whoever closes it, sends to the programs in it.
const HEARD: [Signal; 7] = [
    Signal::HUP,
    Signal::INT,
    Signal::QUIT,
    Signal::TERM,
    Signal::TSTP,
    Signal::TTIN,
    Signal::TTOU,
];

/// Make the child a session leader with its standard input, the terminal, as its controlling
/// terminal. The pinned toolchain has no safe way: `CommandExt::setsid` is unstable.
///
/// It hears the signals of a terminal again. Whoever started this program may have made it ignore
/// some, as a script does with Ctrl+C for what it runs in the background. A program hands that on to
/// all that it starts, and a shell cannot undo it for its commands.
#[allow(unsafe_code)]
fn controlling(command: &mut Command) {
    use std::ffi::c_int;

    /// `SIG_DFL`, on every platform of Waja.
    const DEFAULT: usize = 0;
    unsafe extern "C" {
        fn signal(number: c_int, handler: usize) -> usize;
    }

    // SAFETY: the closure runs in the forked child between fork and exec, after its standard
    // streams are the terminal. It calls `setsid` and `ioctl(0, TIOCSCTTY)` through rustix, which
    // are single system calls, and `signal` with numbers of the system and its default handler, so
    // no code of ours is run by a signal. All are async-signal-safe; it allocates nothing, takes no
    // lock, and an error becomes an `io::Error` from its raw errno, which allocates nothing either.
    unsafe {
        command.pre_exec(|| {
            for heard in HEARD {
                signal(heard.as_raw(), DEFAULT);
            }
            rustix::process::setsid()?;
            rustix::process::ioctl_tiocsctty(rustix::stdio::stdin())?;
            Ok(())
        });
    }
}
