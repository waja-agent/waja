//! User interface: the only way text comes in and goes out. Core is plain stdin and stdout.

use std::cell::{Cell, RefCell};
use std::future::poll_fn;
use std::io::Write as _;
use std::pin::Pin;
use std::sync::{Arc, Mutex, PoisonError};
use std::task::Poll;

use futures_util::future::LocalBoxFuture;
use tokio::task::JoinHandle;
use waja_util::{Error, Result, posix};

use crate::app::{App, Sink, Source};
use crate::hooks::{AsyncPoint, Point};

/// One piece of output. `end: ""` continues the line, for text that arrives in pieces. `mark`
/// names how the whole text is laid out, as `md` for markdown.
#[derive(Clone, Default)]
pub struct Write {
    pub text: String,
    pub error: bool,
    pub end: String,
    pub mark: String,
}

pub const WRITE: Point<Write, ()> = Point::new("core.ui.write");
pub const READ: AsyncPoint<(), Option<String>> = AsyncPoint::new("core.ui.read");
pub const CLEAR: Point<(), ()> = Point::new("core.ui.clear");

/// The mark without a name, inside a line: what is before it is cut to the window, what is behind
/// it is kept.
pub const CUT: &str = "\x1b_\x1b\\";

/// SGR codes by role, shared by all modules.
const COLORS: &[(&str, &str)] = &[
    ("primary", "39"), // main text
    ("highlight", "38;2;180;190;254"),
    ("muted", "2"),                  // secondary text
    ("success", "38;2;166;227;161"), // the green of the palette
    ("error", "38;2;243;139;168"),   // its red
    ("warning", "33"),               // what the user should look at, and nothing has failed
    ("red", "38;2;243;139;168"),     // a palette of pastels, for telling parts apart
    ("orange", "38;2;250;179;135"),
    ("yellow", "38;2;249;226;175"),
    ("green", "38;2;166;227;161"),
    ("blue", "38;2;137;180;250"),
    ("purple", "38;2;203;166;247"),
    ("rule", "38;2;88;91;112"),  // a line: a gray of its own
    ("userbg", "48;2;52;57;70"), // background of what the user types, a blue gray
    ("bar", "48;5;243"),         // a cell filled with a muted gray
];

#[derive(Default)]
struct State {
    /// Whether whoever takes the output lays it out: marks are written only then.
    marked: Cell<bool>,
    /// Whether the output ends inside a line.
    midline: Cell<bool>,
    /// Whether output that is not an error goes to stderr.
    to_err: Cell<bool>,
}

/// A count in at most three places before the suffix, rounded half up.
pub fn number(count: u64) -> String {
    if count < 1000 {
        return count.to_string();
    }
    let count = u128::from(count);
    let mut scale: u128 = 1;
    for unit in ['K', 'M', 'B', 'T', 'Q'] {
        scale *= 1000;
        let whole = (count + scale / 2) / scale;
        let tenths = (10 * count + scale / 2) / scale;
        if tenths < 100 {
            return format!("{}.{}{unit}", tenths / 10, tenths % 10);
        }
        if whole < 1000 {
            return format!("{whole}{unit}");
        }
    }
    // As Python's `{:.0e}`: one digit, a signed exponent of at least two digits.
    let text = format!("{:.0e}", count as f64);
    let (digit, exponent) = text.split_once('e').unwrap_or((&text, "0"));
    format!("{digit}e+{exponent:0>2}")
}

/// Text in a color of [`COLORS`], or in the SGR codes given in place of a name; plain when stdout
/// is not a terminal.
pub fn paint(app: &App, text: &str, color: &str, bold: bool) -> String {
    if !app.stdout().is_tty() {
        return text.to_string();
    }
    let code = COLORS
        .iter()
        .find(|(name, _)| *name == color)
        .map_or(color, |(_, code)| code);
    let bold = if bold { "1;" } else { "" };
    format!("\x1b[{bold}{code}m{text}\x1b[0m")
}

/// Show a line of text to the user.
pub fn write(app: &App, text: &str) -> Result<()> {
    write_with(
        app,
        Write {
            text: text.to_string(),
            end: "\n".to_string(),
            ..Write::default()
        },
    )
}

/// Show text to the user. Marked text goes out in one piece and on lines of its own. Where nobody
/// lays output out, the text is written as it is, without marks.
pub fn write_with(app: &App, write: Write) -> Result<()> {
    WRITE.call(app, write, |app, write| {
        let state = app.state::<State>();
        let stream = if write.error || state.to_err.get() {
            app.stderr()
        } else {
            app.stdout()
        };
        let (text, mark) = if state.marked.get() {
            (write.text, write.mark)
        } else {
            (unmarked(&write.text), String::new())
        };
        if !mark.is_empty() && state.midline.get() {
            stream.write("\n");
        }
        let prefix = if mark.is_empty() {
            String::new()
        } else {
            format!("\x1b_{mark}\x1b\\")
        };
        let whole = format!("{text}{}", write.end);
        stream.write(&format!("{prefix}{whole}"));
        state.midline.set(!whole.ends_with('\n'));
        Ok(())
    })
}

/// The text without its marks: a name of word characters in an application command,
/// `ESC _ name ESC \`.
pub fn unmarked(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("\x1b_") {
        out.push_str(&rest[..at]);
        let after = &rest[at + 2..];
        let name = after
            .find(|c: char| !(c.is_alphanumeric() || c == '_'))
            .unwrap_or(after.len());
        if after[name..].starts_with("\x1b\\") {
            rest = &after[name + 2..];
        } else {
            out.push_str("\x1b_");
            rest = after;
        }
    }
    out.push_str(rest);
    out
}

/// Tell the user that what they asked for failed: `Error: <message>`.
pub fn fail(app: &App, error: &Error) -> Result<()> {
    write_with(
        app,
        Write {
            text: format!("Error: {error}"),
            error: true,
            end: "\n".to_string(),
            mark: String::new(),
        },
    )
}

/// Clear the screen and its scrollback.
pub fn clear(app: &App) -> Result<()> {
    CLEAR.call(app, (), |app, ()| {
        app.terminal().write("\x1b[2J\x1b[3J\x1b[H");
        Ok(())
    })
}

/// Next user input, `None` at the end of input.
pub async fn read(app: &App) -> Result<Option<String>> {
    READ.call(app, (), |app, ()| Box::pin(read_line(app))).await
}

/// The main function of [`READ`]: a line of the app's input without one `\n`, then one `\r`.
pub async fn read_line(app: &App) -> Result<Option<String>> {
    let line = app.stdin().read_line().await?;
    Ok(line.map(|line| {
        let line = line.strip_suffix('\n').unwrap_or(&line);
        line.strip_suffix('\r').unwrap_or(line).to_string()
    }))
}

/// Whether the output ends inside a line.
pub fn midline(app: &App) -> bool {
    app.state::<State>().midline.get()
}

/// Whether whoever takes the output lays it out, so marks are written.
pub fn set_marked(app: &App, on: bool) {
    app.state::<State>().marked.set(on);
}

/// With `true`, output that is not an error goes to stderr.
pub fn redirect_out(app: &App, to_err: bool) {
    app.state::<State>().to_err.set(to_err);
}

/// The process's stdout.
pub struct StdOut;

/// The process's stderr.
pub struct StdErr;

impl Sink for StdOut {
    fn write(&self, text: &str) {
        let mut out = std::io::stdout().lock();
        let _ = out.write_all(text.as_bytes()).and_then(|()| out.flush()); // nowhere left to report it
    }

    fn is_tty(&self) -> bool {
        posix::stdout_is_tty()
    }
}

impl Sink for StdErr {
    fn write(&self, text: &str) {
        let mut err = std::io::stderr().lock();
        let _ = err.write_all(text.as_bytes()).and_then(|()| err.flush()); // nowhere left to report it
    }

    fn is_tty(&self) -> bool {
        posix::stderr_is_tty()
    }
}

type Reader = Box<dyn FnMut() -> std::io::Result<Option<Vec<u8>>> + Send>;
type Read = JoinHandle<std::io::Result<Option<Vec<u8>>>>;

/// The process's stdin. Each read blocks on a thread of its own. A read in flight belongs to the
/// `StdIn`: when the future that started it is dropped, the next `read_line` takes it over, so no
/// line is lost and no second read starts.
pub struct StdIn {
    reader: Arc<Mutex<Reader>>,
    pending: RefCell<Option<Read>>,
    tty: bool,
}

impl Default for StdIn {
    fn default() -> Self {
        Self::new()
    }
}

impl StdIn {
    pub fn new() -> StdIn {
        StdIn::with(posix::read_stdin_line, posix::stdin_is_tty())
    }

    /// A `StdIn` that reads lines with `reader`: `None` at the end of input.
    pub fn with(reader: impl FnMut() -> std::io::Result<Option<Vec<u8>>> + Send + 'static, tty: bool) -> StdIn {
        StdIn {
            reader: Arc::new(Mutex::new(Box::new(reader))),
            pending: RefCell::new(None),
            tty,
        }
    }

    fn start(&self) -> Read {
        let reader = self.reader.clone();
        tokio::task::spawn_blocking(move || {
            let mut reader = reader.lock().unwrap_or_else(PoisonError::into_inner);
            reader()
        })
    }
}

impl Source for StdIn {
    fn read_line(&self) -> LocalBoxFuture<'_, Result<Option<String>>> {
        Box::pin(async move {
            let done = poll_fn(|cx| {
                let mut pending = self.pending.borrow_mut();
                let read = pending.get_or_insert_with(|| self.start());
                match Pin::new(read).poll(cx) {
                    Poll::Ready(done) => {
                        *pending = None;
                        Poll::Ready(done)
                    }
                    Poll::Pending => Poll::Pending,
                }
            })
            .await;
            let line = done.map_err(|error| Error::Io(std::io::Error::other(error)))??;
            Ok(line.map(|mut bytes| {
                if bytes.last() == Some(&b'\n') {
                    bytes.pop();
                }
                String::from_utf8_lossy(&bytes).into_owned()
            }))
        })
    }

    fn is_tty(&self) -> bool {
        self.tty
    }
}
