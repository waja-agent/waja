const MARKER: &str = "\n[... output shortened ...]\n";
const REPLACEMENT: char = '\u{fffd}';

/// Keep the first and last `limit / 2` characters when `text` has more than `limit`.
pub fn shorten(text: &str, limit: usize) -> String {
    let count = text.chars().count();
    if count <= limit {
        return text.to_string();
    }
    let half = limit / 2;
    let head: String = text.chars().take(half).collect();
    let tail: String = text.chars().skip(count - half).collect();
    format!("{head}{MARKER}{tail}")
}

/// Incremental UTF-8 decoder that holds back an incomplete trailing character.
#[derive(Debug, Default)]
pub struct Utf8Stream {
    pending: Vec<u8>,
}

impl Utf8Stream {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&mut self, bytes: &[u8]) -> String {
        self.pending.extend_from_slice(bytes);
        let data = std::mem::take(&mut self.pending);
        let mut out = String::new();
        let mut rest: &[u8] = &data;
        loop {
            match std::str::from_utf8(rest) {
                Ok(s) => {
                    out.push_str(s);
                    break;
                }
                Err(e) => {
                    let (good, bad) = rest.split_at(e.valid_up_to());
                    out.push_str(std::str::from_utf8(good).unwrap_or_default());
                    match e.error_len() {
                        None => {
                            self.pending = bad.to_vec();
                            break;
                        }
                        Some(n) => {
                            out.push(REPLACEMENT);
                            rest = &bad[n..];
                        }
                    }
                }
            }
        }
        out
    }

    /// Flush: a dangling partial character becomes U+FFFD.
    pub fn finish(&mut self) -> String {
        if self.pending.is_empty() {
            String::new()
        } else {
            self.pending.clear();
            REPLACEMENT.to_string()
        }
    }
}

/// A JSON text with a sign in the place of each half of a character. JavaScript writes a text that was cut in the
/// middle of an emoji with `\ud83d` in it, and nobody else reads that.
pub fn whole(json: &str) -> String {
    let code = |at: usize| {
        let digits = json.get(at..at + 6)?.strip_prefix("\\u")?;
        u32::from_str_radix(digits, 16).ok()
    };
    let mut whole = String::with_capacity(json.len());
    let (mut done, mut at) = (0, 0);
    while let Some(found) = json[at..].find('\\') {
        at += found;
        at += match code(at) {
            Some(0xD800..0xDC00) if matches!(code(at + 6), Some(0xDC00..0xE000)) => 12,
            Some(0xD800..0xE000) => {
                whole.push_str(&json[done..at]);
                whole.push_str("\\ufffd");
                done = at + 6;
                6
            }
            Some(_) => 6,
            // the character behind it is taken as it is
            None => 1 + json[at + 1..].chars().next().map_or(0, char::len_utf8),
        };
    }
    whole.push_str(&json[done..]);
    whole
}
