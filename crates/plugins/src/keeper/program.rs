//! The program of one chat: `waja pipe 2`, held by its input. It ends when the input is closed, so all
//! chats end by themselves when the keeper does, however that happens.

use std::path::Path;
use std::time::Duration;

use tokio::io::AsyncWriteExt;
use tokio::process::{ChildStderr, ChildStdin};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::sync::oneshot;
use tokio::task::spawn_local;
use tokio::time::{Instant, sleep_until, timeout};
use waja_util::{Result, child};

use super::lines::{Line, Lines};
use super::wire::LINE;

/// How long it has to end once its input is closed.
const GRACE: Duration = Duration::from_secs(3);
/// How long its output is still read once it has ended. What it wrote is there already; something that it
/// started may hold the other end for much longer.
const LEFT: Duration = Duration::from_millis(250);
/// The most bytes of a line on stderr that is looked at.
const MOST_SAID: usize = 64 * 1024;

/// What becomes of it.
pub enum Said {
    Line(Vec<u8>),
    /// The last it says, with the last error that it wrote to stderr.
    Ended(Option<String>),
}

pub struct Program {
    input: UnboundedSender<String>,
    /// Ends it when it is dropped or used.
    close: Option<oneshot::Sender<()>>,
}

impl Program {
    pub fn start(
        program: &Path,
        args: &[String],
        env: &[(String, String)],
        cwd: &Path,
        hear: impl Fn(Said) + 'static,
    ) -> Result<Self> {
        let mut child = child::piped(program, args, env, cwd)?;
        let (input, lines) = unbounded_channel();
        let (close, mut closed) = oneshot::channel();
        spawn_local(write(child.stdin.take().expect("piped input"), lines));
        let mut output = Lines::new(child.stdout.take().expect("piped output"), LINE);
        let errors = spawn_local(last_error(child.stderr.take().expect("piped errors")));
        spawn_local(async move {
            let (mut closing, mut kill, mut end) = (false, None, None);
            loop {
                tokio::select! {
                    biased;
                    () = at(end) => break,
                    () = at(kill) => {
                        let _ = child.start_kill();
                        kill = None;
                    }
                    _ = &mut closed, if !closing => {
                        closing = true;
                        kill = Some(Instant::now() + GRACE);
                    }
                    _ = child.wait(), if end.is_none() => {
                        kill = None;
                        end = Some(Instant::now() + LEFT);
                    }
                    line = output.next() => match line {
                        Ok(Some(Line::Whole(line))) => hear(Said::Line(line)),
                        Ok(Some(Line::TooLong)) => {}
                        Ok(None) | Err(_) => break,
                    },
                }
            }
            // nothing can come from it any more, so it is to end also when nobody closed it
            let until = kill.unwrap_or_else(|| Instant::now() + GRACE);
            if tokio::time::timeout_at(until, child.wait()).await.is_err() {
                let _ = child.kill().await;
            }
            let said = timeout(LEFT, errors).await;
            hear(Said::Ended(said.ok().and_then(std::result::Result::ok).flatten()));
        });
        Ok(Self {
            input,
            close: Some(close),
        })
    }

    pub fn send(&self, line: String) {
        let _ = self.input.send(line); // it may have ended a moment ago, which it says itself
    }

    /// Closes its input behind what was sent. [`Said::Ended`] tells when it is done.
    pub fn close(&mut self) {
        self.close = None;
        self.input = unbounded_channel().0;
    }
}

async fn at(time: Option<Instant>) {
    match time {
        Some(time) => sleep_until(time).await,
        None => std::future::pending().await,
    }
}

async fn write(mut input: ChildStdin, mut lines: UnboundedReceiver<String>) {
    while let Some(line) = lines.recv().await {
        if input.write_all(format!("{line}\n").as_bytes()).await.is_err() {
            break;
        }
    }
}

/// The last line that begins with `Error: `, without that. The other lines are for nobody.
async fn last_error(errors: ChildStderr) -> Option<String> {
    let mut lines = Lines::new(errors, MOST_SAID);
    let mut said = None;
    while let Ok(Some(line)) = lines.next().await {
        if let Line::Whole(line) = line
            && let Some(text) = line.strip_prefix(b"Error: ")
            && !text.is_empty()
        {
            said = Some(String::from_utf8_lossy(text).into_owned());
        }
    }
    said
}
