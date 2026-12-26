//! Lines from a pipe or a socket, none of them longer than the reader wants.

use std::io::Result;
use tokio::io::{AsyncBufReadExt, AsyncRead, BufReader};

#[derive(Debug, PartialEq, Eq)]
pub enum Line {
    /// Without its line feed.
    Whole(Vec<u8>),
    /// It was too long. The next one can be read.
    TooLong,
}

pub struct Lines<R> {
    from: BufReader<R>,
    line: Vec<u8>,
    most: usize,
    dropped: bool,
}

impl<R: AsyncRead + Unpin> Lines<R> {
    pub fn new(from: R, most: usize) -> Self {
        Self {
            from: BufReader::with_capacity(64 * 1024, from),
            line: Vec::new(),
            most,
            dropped: false,
        }
    }

    /// How long a line may be from now on.
    pub fn allow(&mut self, most: usize) {
        self.most = most;
    }

    /// The next line; `None` at the end. What stands there without a line feed was broken off, and is
    /// dropped. When the wait for it is given up, nothing that was read is lost.
    pub async fn next(&mut self) -> Result<Option<Line>> {
        loop {
            let read = self.from.fill_buf().await?;
            if read.is_empty() {
                return Ok(None);
            }
            let end = read.iter().position(|byte| *byte == b'\n');
            let piece = &read[..end.unwrap_or(read.len())];
            self.dropped |= self.line.len() + piece.len() > self.most;
            if self.dropped {
                self.line = Vec::new();
            } else {
                self.line.extend_from_slice(piece);
            }
            let used = piece.len() + usize::from(end.is_some());
            self.from.consume(used);
            if end.is_some() {
                let line = std::mem::take(&mut self.line);
                return Ok(Some(match std::mem::take(&mut self.dropped) {
                    true => Line::TooLong,
                    false => Line::Whole(line),
                }));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_line_that_is_too_long_is_told_and_the_next_one_is_read() {
        let text = "one\n\nฟ้าใส\n0123456789\nlast\nbroken off".as_bytes();
        let mut lines = Lines::new(text, 9);
        let mut told = Vec::new();
        while let Some(line) = lines.next().await.unwrap() {
            told.push(line);
        }
        let whole = |text: &str| Line::Whole(text.as_bytes().to_vec());
        // five letters of three bytes each are longer than nine bytes
        assert_eq!(
            told,
            [whole("one"), whole(""), Line::TooLong, Line::TooLong, whole("last")]
        );
    }

    #[tokio::test]
    async fn a_wait_that_is_given_up_loses_nothing() {
        use tokio::io::AsyncWriteExt;
        let (mut there, here) = tokio::io::duplex(64);
        let mut lines = Lines::new(here, 100);
        there.write_all(b"be").await.unwrap();
        let soon = std::time::Duration::from_millis(20);
        assert!(tokio::time::timeout(soon, lines.next()).await.is_err());
        there.write_all(b"gun\n").await.unwrap();
        assert_eq!(lines.next().await.unwrap(), Some(Line::Whole(b"begun".to_vec())));
    }
}
