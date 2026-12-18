//! What must not be told of a provider: the key, and what goes out beside it. The errors of
//! [`llm`](crate::llm) go through here, as a provider may repeat in its answer what it was sent.

use std::collections::BTreeMap;

use waja_core::{App, config};
use waja_util::{Error, Result};

use crate::llm::{Provider, auth, shown_url};

/// A secret shorter than this is not looked for in a text: it would mangle the words it stands in.
const SHORTEST: usize = 8;
/// What stands in a text in place of a secret.
const HIDDEN: &str = "[hidden]";

/// The secrets of a provider.
pub struct Secrets {
    key: String,
    /// The values of headers, whole and the part behind their first blank.
    others: Vec<String>,
}

impl Secrets {
    pub fn of(app: &App, provider: &Provider) -> Result<Secrets> {
        Ok(Secrets::with(app, provider, &auth(app, provider)?))
    }

    /// The secrets of a provider that is sent `headers` beside its own.
    pub(crate) fn with(app: &App, provider: &Provider, headers: &BTreeMap<String, String>) -> Secrets {
        let own = provider.headers.values().map(|value| config::resolve(app, value));
        // a value with a blank is a word and a secret, as `Bearer <key>`: the part behind the first
        // blank is one too, whatever the word before it
        let mut others: Vec<String> = headers
            .values()
            .cloned()
            .chain(own)
            .flat_map(|value| {
                let secret = value.split_once(' ').map(|(_, secret)| secret.to_string());
                std::iter::once(value).chain(secret)
            })
            .collect();
        others.retain(|value| value.len() >= SHORTEST);
        Secrets {
            key: config::resolve(app, &provider.key),
            others,
        }
    }

    /// Whether a part of an address is the key or a long value of a header, as it stands or
    /// percent-decoded.
    pub fn is(&self, part: &str) -> bool {
        std::iter::once(&self.key)
            .chain(&self.others)
            .filter(|secret| !secret.is_empty())
            .any(|secret| secret == part || *secret == decoded(part))
    }

    /// The secrets that are looked for inside a text, the longest first: values that are long enough
    /// not to be a word of the text.
    fn long(&self) -> Vec<&String> {
        let mut found: Vec<&String> = std::iter::once(&self.key)
            .chain(&self.others)
            .filter(|secret| secret.len() >= SHORTEST)
            .collect();
        found.sort_by_key(|secret| std::cmp::Reverse(secret.len()));
        found.dedup();
        found
    }

    /// A text without the secrets.
    fn hide(&self, text: &str) -> String {
        self.long()
            .into_iter()
            .fold(text.to_string(), |text, secret| text.replace(secret.as_str(), HIDDEN))
    }

    /// The end of a text, which a cut may have left in the middle of a secret: when at least
    /// [`SHORTEST`] characters of one stand there, they are replaced.
    fn cut(&self, text: &str) -> String {
        let begun = self
            .long()
            .into_iter()
            .flat_map(|secret| {
                secret
                    .char_indices()
                    .map(|(end, _)| end)
                    .filter(|end| *end >= SHORTEST)
                    .map(|end| &secret[..end])
                    .filter(|start| text.ends_with(start))
                    .map(str::len)
            })
            .max();
        match begun {
            Some(len) => format!("{}{HIDDEN}", &text[..text.len() - len]),
            None => text.to_string(),
        }
    }

    /// What a provider said, as it may be told.
    pub fn told(&self, said: &str) -> String {
        self.cut(&self.hide(said))
    }

    /// An error with a text of the provider, as it may be told.
    pub fn error(&self, error: Error) -> Error {
        match error {
            Error::Runtime(said) => Error::Runtime(self.told(&said)),
            Error::Unavailable(said) => Error::Unavailable(self.told(&said)),
            Error::Lookup(said) => Error::Lookup(self.told(&said)),
            error @ (Error::Io(_) | Error::Json(_) | Error::Interrupted { .. } | Error::Exit(_)) => error,
        }
    }

    /// The address of a provider in an error: as [`shown_url`] gives it, with nothing secret behind
    /// the host. The host is what could not be reached, so it is told whatever the key is.
    pub fn url(&self, url: &str) -> String {
        let shown = shown_url(url);
        let host = shown.find("://").map_or(0, |at| at + 3);
        let end = shown[host..].find(['/', '?', '#']).map_or(shown.len(), |at| host + at);
        let (head, tail) = shown.split_at(end);
        let parts = tail.split_inclusive(['/', '?', '#', '&', '=']).map(|part| {
            let word = part.trim_end_matches(['/', '?', '#', '&', '=']);
            let secret = decoded(word);
            if self.long().contains(&&secret) {
                format!("{HIDDEN}{}", &part[word.len()..])
            } else {
                part.to_string()
            }
        });
        format!("{head}{}", self.hide(&parts.collect::<String>()))
    }
}

/// A text with its `%XX` escapes read.
fn decoded(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let hex = bytes
            .get(at + 1..at + 3)
            .and_then(|pair| std::str::from_utf8(pair).ok());
        match (bytes[at], hex.and_then(|pair| u8::from_str_radix(pair, 16).ok())) {
            (b'%', Some(byte)) => {
                out.push(byte);
                at += 3;
            }
            (byte, _) => {
                out.push(byte);
                at += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}
