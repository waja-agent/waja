//! Server-sent events: the payload of every `data:` line of a body that arrives in chunks.

/// Cuts a byte stream into lines and yields the payloads of `data:` lines.
///
/// A chunk may end anywhere, even inside a multi-byte character, so bytes are kept
/// until the line is whole and only then decoded.
#[derive(Debug, Default)]
pub struct SseLines {
    pending: Vec<u8>,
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
            out.extend(payload(&self.pending[start..end]));
            start = end + 1;
        }
        self.pending.drain(..start);
        out
    }

    /// The payload of a last line that had no line break.
    pub fn finish(&mut self) -> Vec<String> {
        let line = std::mem::take(&mut self.pending);
        payload(&line).into_iter().collect()
    }
}

fn payload(line: &[u8]) -> Option<String> {
    let line = line.strip_suffix(b"\r").unwrap_or(line);
    let rest = line.strip_prefix(b"data:")?;
    let text = String::from_utf8_lossy(rest);
    let text = text.trim();
    (text != "[DONE]").then(|| text.to_string())
}
