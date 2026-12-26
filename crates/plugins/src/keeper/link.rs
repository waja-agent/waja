//! The way of the app to the keeper: a child of the app that starts the keeper when there is none, proves
//! the key, and passes on what the two say. The app itself sees plain lines, and no key goes back to it.
//! When the input ends the app has hung up, and the work goes on.

use std::collections::BTreeSet;
use std::path::Path;
use std::time::Duration;

use tokio::io::AsyncWriteExt;
use tokio::net::{UnixStream, unix};
use tokio::process::Child;
use tokio::time::{Instant, sleep, timeout};
use waja_core::{App, ui};
use waja_ext::tools::ipc;
use waja_protocol::keeper::{
    FromKeeper, ToKeeper, decode_from_keeper, decode_to_keeper, encode_from_keeper, encode_to_keeper,
};
use waja_util::{Error, Result, child};

use super::boot::Boot;
use super::lines::{Line, Lines};
use super::wire::{self, BEFORE_PROOF, Hello, Key, SIGNED, Session, Side};

/// How long a keeper has to be there once it was started. A busy Mac takes its time with a new program.
const START: Duration = Duration::from_secs(15);
/// How long one that is there has to answer before the proof.
const ANSWER: Duration = Duration::from_secs(5);
/// How long it has to stop everything.
const STOP: Duration = Duration::from_secs(30);
/// How often one after another may retire before that is taken for a fault.
const RETIRED: usize = 3;
const GONE: &str = "The keeper is gone";

/// A connection to the keeper, before or after the proof.
struct Way {
    lines: Lines<unix::OwnedReadHalf>,
    to: unix::OwnedWriteHalf,
}

impl Way {
    /// `None` when nobody listens.
    async fn new(home: &Path) -> Result<Option<Way>> {
        let dir = wire::folder(home)?;
        if ipc::found(ipc::check(&dir))?.is_none() {
            return Ok(None);
        }
        // a socket that nobody listens at was left by a keeper that was killed
        let Ok(stream) = UnixStream::connect(dir.join(wire::SOCKET)).await else {
            return Ok(None);
        };
        ipc::peer(&stream)?;
        let (from, to) = stream.into_split();
        Ok(Some(Way {
            lines: Lines::new(from, BEFORE_PROOF),
            to,
        }))
    }

    async fn write(&mut self, line: &str) -> Result<()> {
        self.to.write_all(format!("{line}\n").as_bytes()).await?;
        Ok(())
    }

    /// The next line; `None` when the keeper has closed the connection.
    async fn line(&mut self) -> Option<String> {
        match self.lines.next().await {
            Ok(Some(Line::Whole(line))) => String::from_utf8(line).ok(),
            _ => None,
        }
    }

    /// Asks something that needs no proof.
    async fn ask(&mut self, line: &ToKeeper) -> Result<FromKeeper> {
        self.write(&encode_to_keeper(line)).await?;
        let answer = self.line().await.ok_or_else(gone)?;
        decode_from_keeper(&answer).map_err(Error::Runtime)
    }
}

fn gone() -> Error {
    Error::Runtime(GONE.into())
}

fn silent() -> Error {
    Error::Runtime("The keeper does not answer".into())
}

/// Asks the keeper of a home something that needs no key; `None` when there is none.
pub async fn ask(home: &Path, line: &ToKeeper) -> Result<Option<FromKeeper>> {
    let Some(mut way) = Way::new(home).await? else {
        return Ok(None);
    };
    let limit = match line {
        ToKeeper::StopAll {} => STOP,
        _ => ANSWER,
    };
    let answer = timeout(limit, way.ask(line)).await;
    match answer.unwrap_or_else(|_| Err(silent())) {
        Ok(answer) => Ok(Some(answer)),
        Err(_) if Way::new(home).await?.is_none() => Ok(None), // it ended at that moment
        Err(error) => Err(error),
    }
}

/// A keeper that has the key too, with what it said first; `None` for one that has another key.
type Met = Option<(Way, Session, FromKeeper)>;

/// Both prove that they have the key, the keeper first.
async fn meet(mut way: Way, key: &Key, boot: &Boot) -> Result<Met> {
    let mine = Hello::new(&boot.version);
    let hello = ToKeeper::Hello {
        version: mine.version.clone(),
        nonce: mine.nonce.clone(),
    };
    let FromKeeper::Hello { version, nonce, mac } = way.ask(&hello).await? else {
        return Err(Error::Runtime("The keeper does not say hello".into()));
    };
    let theirs = Hello { version, nonce };
    if !theirs.sound() {
        return Err(Error::Runtime("The keeper's hello is not sound".into()));
    }
    let mut session = Session::new(key, &mine, &theirs, Side::App);
    if !session.proves(&mac) {
        return Ok(None);
    }
    if boot.only_start {
        // it is there. With a proof this would be the app, and the one that is connected would lose it.
        let status = way.ask(&ToKeeper::Status {}).await?;
        return Ok(Some((way, session, status)));
    }
    way.lines.allow(SIGNED);
    let proof = ToKeeper::Proof { mac: session.proof() };
    way.write(&encode_to_keeper(&proof)).await?;
    let first = way.line().await.ok_or_else(gone)?;
    if let Ok(FromKeeper::Refused { .. }) = decode_from_keeper(&first) {
        return Ok(None);
    }
    let first = decode_from_keeper(session.open(&first)?).map_err(Error::Runtime)?;
    Ok(Some((way, session, first)))
}

/// Meets the keeper, and starts it when there is none.
async fn reach(app: &App, key: &Key, boot: &Boot) -> Result<Met> {
    let until = Instant::now() + START;
    let mut started: Option<Child> = None;
    loop {
        let last = match Way::new(app.home()).await? {
            Some(way) => match timeout(ANSWER, meet(way, key, boot)).await {
                Ok(Ok(met)) => return Ok(met),
                Ok(Err(error)) => error, // it ended at that moment, as a rule
                Err(_) => silent(),
            },
            None => {
                // One that was started and ended found another one at the door, which may end by now.
                let ended = |child: &mut Child| !matches!(child.try_wait(), Ok(None));
                if started.as_mut().is_none_or(ended) {
                    started = Some(start(app, boot).await?);
                }
                Error::Runtime("The keeper does not start".into())
            }
        };
        if Instant::now() > until {
            return Err(last);
        }
        sleep(Duration::from_millis(20)).await;
    }
}

async fn start(app: &App, boot: &Boot) -> Result<Child> {
    let folder = wire::folder(app.home())?;
    let name = folder.file_name().unwrap_or_default().to_string_lossy();
    let scope = name.rsplit('-').next().unwrap_or_default();
    // in the home, so that it holds no other folder
    let home = app.home();
    child::terminal_service(app.program(), home, home, "--keeper", scope, boot.line().as_bytes()).await
}

fn tell(app: &App, line: &FromKeeper) {
    app.terminal().write(&(encode_from_keeper(line) + "\n"));
}

fn all_gone(app: &App, numbers: &mut BTreeSet<u64>) {
    for number in std::mem::take(numbers) {
        tell(app, &FromKeeper::Gone { number, said: None });
    }
}

/// Serves the app on the input and output of this process.
pub async fn serve(app: &App) -> Result<()> {
    let (key, boot) = Boot::read(app).await?;
    let mut numbers = BTreeSet::new();
    match pass(app, &key, &boot, &mut numbers).await {
        Ok(()) => Ok(()),
        Err(error) => {
            all_gone(app, &mut numbers);
            tell(
                app,
                &FromKeeper::Failed {
                    text: error.to_string(),
                },
            );
            Ok(())
        }
    }
}

/// Passes on what the two say until one of them is gone. `numbers` are the chats that the app has.
async fn pass(app: &App, key: &Key, boot: &Boot, numbers: &mut BTreeSet<u64>) -> Result<()> {
    let input = app.stdin(); // the one reader of the input
    let mut said = input.read_line(); // one wait for all of them: a line that was begun is not lost
    for _ in 0..RETIRED {
        let Some((mut way, mut session, first)) = reach(app, key, boot).await? else {
            return refused(app).await;
        };
        if matches!(first, FromKeeper::Retired {}) {
            continue; // the app has heard nothing of it
        }
        tell(app, &first);
        if boot.only_start {
            return Ok(());
        }
        loop {
            tokio::select! {
                line = way.line() => {
                    let line = line.ok_or_else(gone)?;
                    let line = decode_from_keeper(session.open(&line)?).map_err(Error::Runtime)?;
                    match &line {
                        FromKeeper::Gone { number, .. } => _ = numbers.remove(number),
                        // it had no chat any more, and did not hear of those that were opened since
                        FromKeeper::Retired {} => all_gone(app, numbers),
                        _ => {}
                    }
                    tell(app, &line);
                    match line {
                        FromKeeper::Replaced {} | FromKeeper::Stopped {} => return Ok(()),
                        FromKeeper::Retired {} => break,
                        _ => {}
                    }
                }
                line = &mut said => {
                    let Some(line) = line? else {
                        let _ = way.write(&session.seal(&encode_to_keeper(&ToKeeper::Detach {}))).await;
                        return Ok(());
                    };
                    said = input.read_line();
                    // what cannot be read is not sent; the app writes only what can
                    let Ok(what) = decode_to_keeper(&line) else { continue };
                    if let ToKeeper::Open(waja_protocol::keeper::OpenChat { number, .. })
                    | ToKeeper::Attach { number, .. } = &what
                    {
                        numbers.insert(*number);
                    }
                    // when it has hung up, why is among the lines that it said
                    let _ = way.write(&session.seal(&line)).await;
                }
            }
        }
    }
    Err(Error::Runtime("The keeper retires again and again".into()))
}

/// The keeper has another key: the app may ask how much there is to do, and stop it all.
async fn refused(app: &App) -> Result<()> {
    let status = |asked| async move {
        match asked {
            Some(FromKeeper::Status {
                version,
                working,
                waiting,
            }) => Ok((version, working, waiting)),
            _ => Err(gone()),
        }
    };
    let (version, working, waiting) = status(ask(app.home(), &ToKeeper::Status {}).await?).await?;
    tell(
        app,
        &FromKeeper::Refused {
            version,
            working,
            waiting,
        },
    );
    while let Some(line) = ui::read_line(app).await? {
        let answer = match decode_to_keeper(&line) {
            Ok(what @ (ToKeeper::Status {} | ToKeeper::StopAll {})) => ask(app.home(), &what).await?,
            _ => continue,
        };
        // when it has ended by itself there is nothing left to stop
        tell(app, &answer.unwrap_or(FromKeeper::Stopped {}));
        if ask(app.home(), &ToKeeper::Status {}).await?.is_none() {
            return Ok(());
        }
    }
    Ok(())
}
