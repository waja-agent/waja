//! The door of the keeper: the folder and the socket where an app comes, and the proof that it is the app.
//! What it says from then on goes to the main loop as an event.

use std::cell::{Cell, RefCell};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use tokio::io::AsyncWriteExt;
use tokio::net::{UnixListener, UnixStream, unix};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::sync::oneshot;
use tokio::task::{JoinHandle, spawn_local};
use tokio::time::{Instant, timeout_at};
use waja_core::App;
use waja_ext::tools::ipc;
use waja_protocol::FromWaja;
use waja_protocol::keeper::{FromKeeper, ToKeeper, decode_to_keeper, encode_from_keeper};
use waja_util::Result;

use super::lines::{Line, Lines};
use super::wire::{BEFORE_PROOF, Hello, Key, SIGNED, Session, Side};

/// How many connections may have proved nothing yet.
const UNPROVEN: usize = 8;
/// How long what was said last has to reach the app when the keeper ends.
pub(super) const FAREWELL: Duration = Duration::from_secs(1);

/// What happens to the keeper.
pub(super) enum Event {
    /// Somebody who has proved nothing asks how much there is to do.
    Count(oneshot::Sender<(u64, u64)>),
    /// And that all of it stops.
    StopAll(oneshot::Sender<()>),
    Joined(Link, String),
    Said(u64, ToKeeper),
    Left(u64),
    Heard(u64, FromWaja),
    Ended(u64, Option<String>),
}

pub(super) type Events = UnboundedSender<Event>;

/// The folder of the socket. When it is moved or removed nobody finds the keeper any more, and the next app
/// starts another one at the same place.
pub(super) struct Place {
    pub dir: PathBuf,
    /// The device and the number of the folder.
    id: (u64, u64),
    every: Duration,
    pub look: Instant,
    /// Whether it was gone the last time.
    gone: bool,
}

impl Place {
    pub fn new(dir: PathBuf, every: Duration) -> Result<Self> {
        let id = Self::id(&dir)?;
        Ok(Self {
            dir,
            id,
            every,
            look: Instant::now() + every,
            gone: false,
        })
    }

    fn id(dir: &Path) -> Result<(u64, u64)> {
        let folder = std::fs::symlink_metadata(dir)?;
        Ok((folder.dev(), folder.ino()))
    }

    pub fn is_there(&self) -> bool {
        Self::id(&self.dir).is_ok_and(|id| id == self.id)
    }

    /// Looks from time to time. What was moved may come back, so it is lost when it is gone twice.
    pub fn is_lost(&mut self, now: Instant) -> bool {
        if self.look > now {
            return false;
        }
        self.look = now + self.every;
        let gone = !self.is_there();
        std::mem::replace(&mut self.gone, gone) && gone
    }
}

pub(super) struct Door {
    pub key: Key,
    pub version: String,
    pub proof: Duration,
    pub events: Events,
    pub unproven: Rc<Cell<usize>>,
}

/// Counts a connection as long as it has proved nothing.
struct Unproven(Rc<Cell<usize>>);

impl Drop for Unproven {
    fn drop(&mut self) {
        self.0.set(self.0.get() - 1);
    }
}

pub(super) async fn accept(listener: UnixListener, door: Rc<Door>) {
    let mut number = 0;
    loop {
        let Ok((stream, _)) = listener.accept().await else {
            // too many files are open, as a rule; that passes
            tokio::time::sleep(Duration::from_millis(100)).await;
            continue;
        };
        if ipc::peer(&stream).is_err() || door.unproven.get() >= UNPROVEN {
            continue;
        }
        door.unproven.set(door.unproven.get() + 1);
        let counted = Unproven(door.unproven.clone());
        number += 1;
        spawn_local(meet(stream, number, door.clone(), counted));
    }
}

async fn meet(stream: UnixStream, number: u64, door: Rc<Door>, unproven: Unproven) {
    let (from, mut to) = stream.into_split();
    let mut lines = Lines::new(from, BEFORE_PROOF);
    let Some((session, version)) = proved(&mut lines, &mut to, &door).await else {
        return;
    };
    drop(unproven);
    lines.allow(SIGNED);
    let session = Rc::new(RefCell::new(session));
    let (out, queue) = unbounded_channel();
    let waiting = Rc::new(Cell::new(0));
    let (stay, mut left) = oneshot::channel();
    let link = Link {
        number,
        out,
        waiting: waiting.clone(),
        writer: spawn_local(tell(to, queue, session.clone(), waiting)),
        _stay: stay,
    };
    let _ = door.events.send(Event::Joined(link, version));
    loop {
        let line = tokio::select! {
            biased;
            _ = &mut left => return,
            line = lines.next() => line,
        };
        let signed = match &line {
            Ok(Some(Line::Whole(line))) => signed(&session, line),
            _ => None,
        };
        let Some(line) = signed else { break };
        // an app of a later version may say what cannot be read here
        if let Ok(said) = decode_to_keeper(&line) {
            let _ = door.events.send(Event::Said(number, said));
        }
    }
    let _ = door.events.send(Event::Left(number));
}

/// What is in a line that the app signed; `None` for any other line.
fn signed(session: &RefCell<Session>, line: &[u8]) -> Option<String> {
    let line = str::from_utf8(line).ok()?;
    Some(session.borrow_mut().open(line).ok()?.to_string())
}

/// Talks with somebody until it has proved that it has the key, which gives the version of its app.
/// `None` when it did not, or wanted something else.
async fn proved(
    lines: &mut Lines<unix::OwnedReadHalf>,
    to: &mut unix::OwnedWriteHalf,
    door: &Door,
) -> Option<(Session, String)> {
    let until = Instant::now() + door.proof;
    let mut begun: Option<(Session, String)> = None;
    loop {
        let line = match timeout_at(until, lines.next()).await {
            Ok(Ok(Some(Line::Whole(line)))) => line,
            _ => return None,
        };
        let answer = match decode_to_keeper(str::from_utf8(&line).ok()?).ok()? {
            ToKeeper::Status {} => {
                let (working, waiting) = count(door).await?;
                FromKeeper::Status {
                    version: door.version.clone(),
                    working,
                    waiting,
                }
            }
            ToKeeper::StopAll {} => {
                let (stopped, done) = oneshot::channel();
                door.events.send(Event::StopAll(stopped)).ok()?;
                done.await.ok()?; // as long as it takes
                say(to, &FromKeeper::Stopped {}, Instant::now() + FAREWELL).await;
                return None;
            }
            ToKeeper::Hello { version, nonce } if begun.is_none() => {
                let theirs = Hello { version, nonce };
                if !theirs.sound() {
                    return None;
                }
                let mine = Hello::new(&door.version);
                let session = Session::new(&door.key, &theirs, &mine, Side::Keeper);
                let mac = session.proof();
                begun = Some((session, theirs.version));
                FromKeeper::Hello {
                    version: mine.version,
                    nonce: mine.nonce,
                    mac,
                }
            }
            ToKeeper::Proof { mac } => {
                let (session, version) = begun.take()?;
                if session.proves(&mac) {
                    return Some((session, version));
                }
                let (working, waiting) = count(door).await?;
                let refused = FromKeeper::Refused {
                    version: door.version.clone(),
                    working,
                    waiting,
                };
                say(to, &refused, until).await;
                return None;
            }
            _ => return None,
        };
        say(to, &answer, until).await?;
    }
}

async fn count(door: &Door) -> Option<(u64, u64)> {
    let (asked, told) = oneshot::channel();
    door.events.send(Event::Count(asked)).ok()?;
    told.await.ok()
}

/// `None` when it was not taken by then: who proves nothing may also be one who does not listen.
async fn say(to: &mut unix::OwnedWriteHalf, line: &FromKeeper, until: Instant) -> Option<()> {
    let line = encode_from_keeper(line) + "\n";
    timeout_at(until, to.write_all(line.as_bytes())).await.ok()?.ok()
}

/// Signs the lines in their order and sends them, until there are no more.
async fn tell(
    mut to: unix::OwnedWriteHalf,
    mut queue: UnboundedReceiver<String>,
    session: Rc<RefCell<Session>>,
    waiting: Rc<Cell<usize>>,
) {
    while let Some(line) = queue.recv().await {
        let sealed = session.borrow_mut().seal(&line) + "\n";
        if to.write_all(sealed.as_bytes()).await.is_err() {
            break; // the reader sees it too
        }
        waiting.set(waiting.get() - line.len());
    }
}

/// The app that is there. When it is dropped nothing more is read of it, and what waits for it is still
/// sent.
pub(super) struct Link {
    pub number: u64,
    out: UnboundedSender<String>,
    /// The bytes that wait.
    pub waiting: Rc<Cell<usize>>,
    pub writer: JoinHandle<()>,
    _stay: oneshot::Sender<()>,
}

impl Link {
    /// The one to an app that has started this process, over its output.
    pub fn plain(app: &App, number: u64) -> Self {
        let (out, mut queue) = unbounded_channel::<String>();
        let waiting = Rc::new(Cell::new(0));
        let (app, waits) = (app.rc(), waiting.clone());
        let writer = spawn_local(async move {
            while let Some(line) = queue.recv().await {
                waits.set(waits.get() - line.len());
                app.terminal().write(&(line + "\n"));
            }
        });
        Self {
            number,
            out,
            waiting,
            writer,
            _stay: oneshot::channel().0,
        }
    }

    pub fn say(&self, line: &FromKeeper) {
        let line = encode_from_keeper(line);
        self.waiting.set(self.waiting.get() + line.len());
        let _ = self.out.send(line);
    }
}
