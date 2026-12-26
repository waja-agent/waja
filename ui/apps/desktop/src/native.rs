//! What only the signed app may ask of macOS: the key of the keeper, a notification, and to begin when the
//! user logs in. Keeper.m does it, inside the same process. The two talk over pipes, in lines of JSON, as
//! no foreign function is called from here. Other builds, and other systems, have no such pipes.

use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use waja_app::port::Secret;

/// Where Keeper.m says which pipes are its own. It takes these names out of the environment itself, first
/// what was there before it, and its own as soon as it is asked something.
const REQUESTS: &str = "WAJA_KEEPER_FD";
const ANSWERS: &str = "WAJA_KEEPER_REPLY_FD";

/// How long an answer may take. The first one waits until the whole bundle has been checked.
const ANSWER: Duration = Duration::from_secs(30);

/// What the system says of an item that was not made by this app, as it is signed now.
const FOREIGN: i64 = -25293;

/// Why there is no key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Denied {
    /// The Keychain holds one that this app never gets: another program made it, or the app when it was
    /// signed in another way.
    Foreign,
    /// It cannot be told now. It may be a good one, so it stays.
    Now,
}

/// The key of a keeper, and the `waja` that may have it: the one that was looked at. Who starts the app has a
/// say in where the app believes that its own files are.
pub struct Key {
    pub secret: Secret,
    pub waja: PathBuf,
}

pub struct Native(Mutex<Way>);

struct Way {
    to: Box<dyn Write + Send>,
    answers: Receiver<Value>,
    /// The number of the last request.
    last: u64,
}

impl Native {
    /// `None` when this is no bundle, when it is not signed with a certificate, or when something in it was
    /// changed after that.
    pub fn take() -> Option<Native> {
        if !cfg!(target_os = "macos") {
            return None;
        }
        let file = |name: &str| {
            let number: u32 = std::env::var(name).ok()?.parse().ok()?;
            Some(format!("/dev/fd/{number}"))
        };
        let to = OpenOptions::new().write(true).open(file(REQUESTS)?).ok()?;
        let native = Native::over(to, File::open(file(ANSWERS)?).ok()?);
        native.does("hello", json!({})).then_some(native)
    }

    /// Asks whoever is at the other end.
    pub fn over(to: impl Write + Send + 'static, from: impl Read + Send + 'static) -> Native {
        let (sends, answers) = mpsc::channel();
        // Without a thread nothing is answered, which is an answer too.
        let _ = thread::Builder::new().spawn(move || {
            for line in BufReader::new(from).lines().map_while(Result::ok) {
                let answer = serde_json::from_str(&line);
                drop(Secret::new(line)); // it may hold the key
                if answer.is_ok_and(|answer| sends.send(answer).is_err()) {
                    return;
                }
            }
        });
        let to = Box::new(to);
        Native(Mutex::new(Way { to, answers, last: 0 }))
    }

    /// The key of the keeper that serves this home. It is made when there is none, or when a `new` one is
    /// wanted. The user is never asked: a question would make a foreign key look like one of the app.
    pub fn key(&self, home: &str, new: bool) -> Result<Key, Denied> {
        let mut answer = self.ask("key", json!({"home": home, "new": new})).ok_or(Denied::Now)?;
        match answer["key"].take() {
            Value::String(key) => {
                let good = key.len() == 64 && key.bytes().all(|byte| byte.is_ascii_hexdigit());
                let secret = Secret::new(key);
                let waja = answer["program"].as_str().filter(|_| good).ok_or(Denied::Now)?;
                Ok(Key {
                    secret,
                    waja: waja.into(),
                })
            }
            _ if answer["denied"] == FOREIGN => Err(Denied::Foreign),
            _ => Err(Denied::Now),
        }
    }

    /// Shows a notification, when the user has allowed that. False when it was not shown.
    pub fn notify(&self, text: &str) -> bool {
        self.does("notify", json!({"text": text}))
    }

    /// Lets the system ask the user whether Waja may notify. It asks only once.
    pub fn ask_to_notify(&self) {
        self.does("ask_to_notify", json!({}));
    }

    /// Whether the user has said by now if Waja may notify.
    pub fn notify_answered(&self) -> bool {
        self.does("notify_answered", json!({}))
    }

    /// Whether the keeper begins when the user logs in, after that was changed or, with `None`, as it is. The
    /// user can change it in System Settings too.
    pub fn login(&self, on: Option<bool>) -> Result<bool, String> {
        let answer = self.ask("login", json!({"on": on})).unwrap_or_default();
        match (answer["no"].as_str(), answer["on"].as_bool()) {
            (None, Some(on)) => Ok(on),
            (why, _) => Err(why.unwrap_or_default().into()),
        }
    }

    fn does(&self, what: &str, value: Value) -> bool {
        self.ask(what, value).is_some_and(|answer| answer["ok"] == true)
    }

    fn ask(&self, what: &str, value: Value) -> Option<Value> {
        let mut way = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        way.last += 1;
        let number = way.last;
        let request = json!({"n": number, what: value});
        way.to.write_all(format!("{request}\n").as_bytes()).ok()?;
        let until = Instant::now() + ANSWER;
        loop {
            match way
                .answers
                .recv_timeout(until.saturating_duration_since(Instant::now()))
            {
                Ok(answer) if answer["n"] == number => return Some(answer),
                Ok(_) => {} // it comes too late for the one who asked
                Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => return None,
            }
        }
    }
}
