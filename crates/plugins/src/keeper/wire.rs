//! How the app and the keeper know each other. Both are programs of the same user, and so is what an
//! agent runs: that the other side of a socket has the right owner says nothing. Each side proves
//! that it has the key, on numbers that both have chosen, and from then on signs every line with its
//! place in the row. Who stands between the two can pass the proofs on, but not a line of its own.
//!
//! The key itself is never sent, printed or written into an error.

use std::fmt;
use std::path::{Path, PathBuf};
use waja_util::hash::{from_hex, hex, hmac_sha256, same, sha256_hex};
use waja_util::id::random_hex;
use waja_util::{Error, Result};

/// The most bytes of a line before the proof.
pub const BEFORE_PROOF: usize = 4096;
/// The most bytes of a line of a chat, as many as the app takes of one.
pub const LINE: usize = 64 * 1024 * 1024;
/// The most bytes of a line after the proof: one of a chat, with what is around it and the signature.
pub const SIGNED: usize = LINE + 1024;
/// The name of the socket in its folder.
pub const SOCKET: &str = "keeper";

/// What the app keeps in the keychain and gives the keeper when it starts it.
#[derive(Clone)]
pub struct Key([u8; 32]);

impl Key {
    /// From 64 hex digits.
    pub fn from_hex(digits: &str) -> Option<Self> {
        from_hex(digits).map(Self)
    }
}

impl fmt::Debug for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Key(..)")
    }
}

/// The folder of the socket of a home. The name of the home is hashed, since the path of a socket
/// has room for about a hundred bytes.
pub fn folder(home: &Path) -> Result<PathBuf> {
    let home = home.canonicalize()?;
    let name = sha256_hex(home.as_os_str().as_encoded_bytes());
    Ok(Path::new("/tmp").join(format!("waja-keeper-{}", &name[..32])))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    App,
    Keeper,
}

/// What a side says first.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hello {
    pub version: String,
    /// 32 random bytes in hex, new for every connection.
    pub nonce: String,
}

impl Hello {
    pub fn new(version: &str) -> Self {
        Self {
            version: version.into(),
            nonce: random_hex(32),
        }
    }

    /// Whether it can be signed. The parts of what is signed are lines, so none of them may hold one.
    pub fn sound(&self) -> bool {
        (1..=64).contains(&self.version.len())
            && !self.version.contains(char::is_control)
            && from_hex(&self.nonce).is_some()
    }
}

/// One way of a connection: its key, and how many lines have gone.
struct Way {
    key: [u8; 32],
    lines: u64,
}

impl Way {
    fn new(key: &Key, side: Side, text: &str) -> Self {
        let name = match side {
            Side::App => "app",
            Side::Keeper => "keeper",
        };
        Self {
            key: hmac_sha256(&key.0, format!("{name}\n{text}").as_bytes()),
            lines: 0,
        }
    }

    fn proof(&self) -> String {
        hex(&hmac_sha256(&self.key, b"proof"))
    }

    /// The signature of the next line.
    fn next(&mut self, line: &str) -> String {
        let signed = [&self.lines.to_be_bytes()[..], line.as_bytes()].concat();
        self.lines += 1;
        hex(&hmac_sha256(&self.key, &signed))
    }
}

/// One connection, as one of its sides sees it.
pub struct Session {
    out: Way,
    /// `None` once a line did not fit.
    back: Option<Way>,
    /// What proves that the other side has the key.
    wanted: String,
}

impl fmt::Debug for Session {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Session(..)")
    }
}

impl Session {
    pub fn new(key: &Key, app: &Hello, keeper: &Hello, side: Side) -> Self {
        let text = format!(
            "waja keeper 1\n{}\n{}\n{}\n{}",
            app.version, app.nonce, keeper.version, keeper.nonce
        );
        let way = |side| Way::new(key, side, &text);
        let (out, back) = match side {
            Side::App => (way(Side::App), way(Side::Keeper)),
            Side::Keeper => (way(Side::Keeper), way(Side::App)),
        };
        Self {
            wanted: back.proof(),
            back: Some(back),
            out,
        }
    }

    /// That this side has the key.
    pub fn proof(&self) -> String {
        self.out.proof()
    }

    /// Whether `mac` proves that the other side has it.
    pub fn proves(&self, mac: &str) -> bool {
        same(self.wanted.as_bytes(), mac.as_bytes())
    }

    /// The line with its signature, to be sent next.
    pub fn seal(&mut self, line: &str) -> String {
        format!("{} {line}", self.out.next(line))
    }

    /// The line in `sealed`, when the other side signed it to be the next one. After one that was not,
    /// nothing is taken any more: a line was lost, or somebody else is there.
    pub fn open<'a>(&mut self, sealed: &'a str) -> Result<&'a str> {
        let refused = || Error::Runtime("A line of the keeper's connection is not signed as it should be".into());
        let mut way = self.back.take().ok_or_else(refused)?;
        let (mac, line) = sealed.split_once(' ').ok_or_else(refused)?;
        if !same(way.next(line).as_bytes(), mac.as_bytes()) {
            return Err(refused());
        }
        self.back = Some(way);
        Ok(line)
    }
}
