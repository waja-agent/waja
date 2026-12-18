//! Server-sent events: the payload of every `data:` line of a body that arrives in chunks.

/// Cuts a byte stream into lines and yields the payloads of `data:` lines.
///
/// A chunk may end anywhere, even inside a multi-byte character, so bytes are kept
/// until the line is whole and only then decoded.
#[derive(Debug, Default)]
pub struct SseLines {
    pending: Vec<u8>,
    seen_data: bool,
}

impl SseLines {
    pub fn new() -> Self {
        Self::default()
    }

    /// Takes the next chunk; returns the payloads of the lines it completed.
    pub fn push(&mut self, bytes: &[u8]) -> Vec<String> {
        self.pending.extend_from_slice(bytes);
        let mut out = Vec::new();
        let mut start = 0;
        while let Some(at) = self.pending[start..].iter().position(|&b| b == b'\n') {
            let end = start + at;
            out.extend(self.line(start, end));
            start = end + 1;
        }
        self.pending.drain(..start);
        out
    }

    /// The payload of a last line that had no line break.
    pub fn finish(&mut self) -> Vec<String> {
        let end = self.pending.len();
        let found = self.line(0, end);
        self.pending.clear();
        found.into_iter().collect()
    }

    /// Whether any `data:` line was seen, `[DONE]` included.
    pub fn seen_data(&self) -> bool {
        self.seen_data
    }

    fn line(&mut self, start: usize, end: usize) -> Option<String> {
        let line = &self.pending[start..end];
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        let rest = line.strip_prefix(b"data:")?;
        self.seen_data = true;
        let text = String::from_utf8_lossy(rest);
        let text = text.trim();
        (text != "[DONE]").then(|| text.to_string())
    }
}
