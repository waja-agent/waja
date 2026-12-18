use std::fmt;

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug)]
pub enum Error {
    Io(std::io::Error),
    Json(serde_json::Error),
    /// A name the user gave is not known (Python `LookupError`, `KeyError`).
    Lookup(String),
    /// A message meant for the user (Python `RuntimeError`).
    Runtime(String),
    /// A provider is unavailable; retrying may work.
    Unavailable(String),
    /// The turn was cancelled; carries what was received so far.
    Interrupted {
        partial: Option<serde_json::Value>,
    },
    /// Python `SystemExit(code)`.
    Exit(i32),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Io(e) => e.fmt(f),
            Error::Json(e) => e.fmt(f),
            Error::Lookup(m) | Error::Runtime(m) | Error::Unavailable(m) => f.write_str(m),
            Error::Interrupted { .. } => f.write_str("interrupted"),
            Error::Exit(code) => write!(f, "exit {code}"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Io(e) => Some(e),
            Error::Json(e) => Some(e),
            _ => None,
        }
    }
}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::Io(e)
    }
}

impl From<serde_json::Error> for Error {
    fn from(e: serde_json::Error) -> Self {
        Error::Json(e)
    }
}

impl From<rustix::io::Errno> for Error {
    fn from(e: rustix::io::Errno) -> Self {
        Error::Io(e.into())
    }
}
