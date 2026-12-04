// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A bounded `text/event-stream` reader, for the answers of a remote MCP
//! server (ADR-158 §2 · the SSE format of the HTML standard, « Server-sent
//! events »).
//!
//! It reads only what the MCP transport needs: the `data:` lines of one
//! event are joined with `\n`, a blank line ends the event, a line that
//! starts with `:` is a comment, and the `event`, `id` and `retry` fields are
//! read and ignored (this client never resumes a stream, so an event id and a
//! reconnection delay mean nothing to it). Lines end in LF, CRLF or a lone
//! CR, a CRLF split across two chunks included, and a leading byte-order
//! mark is dropped. An event that the stream ends before its blank line is
//! never dispatched, as the format requires.
//!
//! The reader is bounded: one line, and one event's data, hold at most the
//! bound it is built with (the 8 MiB message ceiling of the stdio pump), and
//! an event's data must be UTF-8. Past either, the stream is refused, never
//! read on.

/// The UTF-8 byte-order mark a stream may open with.
const BOM: &[u8] = b"\xEF\xBB\xBF";

/// The room a line has beyond its value: a field name, its colon and space.
const FIELD_ROOM: usize = 64;

/// Why a stream is refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SseError {
    /// A line, or one event's data, is longer than the bound.
    TooLarge {
        /// The bound, in bytes.
        max: usize,
    },
    /// An event's data is not UTF-8.
    NotUtf8,
}

impl std::fmt::Display for SseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::TooLarge { max } => write!(f, "an event exceeds the {max}-byte ceiling"),
            Self::NotUtf8 => f.write_str("an event's data is not UTF-8"),
        }
    }
}

/// The incremental reader: feed it the body's chunks as they come, take the
/// data of each event it completes.
#[derive(Debug)]
pub(crate) struct SseParser {
    /// The bound on one event's data (and, with [`FIELD_ROOM`], one line).
    max: usize,
    /// The line being read.
    line: Vec<u8>,
    /// The data of the event being read, each `data:` value followed by
    /// `\n` (the format's data buffer).
    data: Vec<u8>,
    /// The last chunk ended in a CR: an LF that opens the next one ends no
    /// second line.
    after_cr: bool,
    /// The first line is still being read (where a byte-order mark sits).
    first_line: bool,
}

impl SseParser {
    /// A reader whose events hold at most `max` bytes of data.
    pub(crate) fn new(max: usize) -> Self {
        Self {
            max,
            line: Vec::new(),
            data: Vec::new(),
            after_cr: false,
            first_line: true,
        }
    }

    /// Read one chunk of the body; answer the data of every event it
    /// completed, in order. An event whose data is empty (a `data:` line with
    /// no value) is answered as the empty string; an event with no `data:`
    /// line at all is not answered.
    ///
    /// # Errors
    ///
    /// [`SseError::TooLarge`] when a line or an event's data passes the
    /// bound · [`SseError::NotUtf8`] when an event's data is not UTF-8.
    pub(crate) fn feed(&mut self, chunk: &[u8]) -> Result<Vec<String>, SseError> {
        let mut events = Vec::new();
        for &byte in chunk {
            if std::mem::take(&mut self.after_cr) && byte == b'\n' {
                continue;
            }
            match byte {
                b'\r' => {
                    self.after_cr = true;
                    self.end_line(&mut events)?;
                }
                b'\n' => self.end_line(&mut events)?,
                _ => {
                    if self.line.len() >= self.max.saturating_add(FIELD_ROOM) {
                        return Err(SseError::TooLarge { max: self.max });
                    }
                    self.line.push(byte);
                }
            }
        }
        Ok(events)
    }

    /// One whole line: a blank one dispatches the event, a comment is
    /// skipped, a `data` field grows the event's data, any other field is
    /// read and ignored.
    fn end_line(&mut self, events: &mut Vec<String>) -> Result<(), SseError> {
        let mut line = std::mem::take(&mut self.line);
        if std::mem::take(&mut self.first_line) && line.starts_with(BOM) {
            line.drain(..BOM.len());
        }
        if line.is_empty() {
            return self.dispatch(events);
        }
        if line.first() == Some(&b':') {
            return Ok(());
        }
        let (field, value) = match line.iter().position(|&b| b == b':') {
            Some(at) => {
                let value = &line[at + 1..];
                (&line[..at], value.strip_prefix(b" ").unwrap_or(value))
            }
            None => (&line[..], &[][..]),
        };
        // `event`, `id`, `retry` and any other field: read and ignored (no
        // resumption · ADR-158 §2).
        if field == b"data" {
            if self.data.len().saturating_add(value.len()) >= self.max.saturating_add(1) {
                return Err(SseError::TooLarge { max: self.max });
            }
            self.data.extend_from_slice(value);
            self.data.push(b'\n');
        }
        Ok(())
    }

    /// The blank line: the event's data, its last `\n` removed, when it has
    /// any `data:` line.
    fn dispatch(&mut self, events: &mut Vec<String>) -> Result<(), SseError> {
        let mut data = std::mem::take(&mut self.data);
        if data.is_empty() {
            return Ok(());
        }
        if data.last() == Some(&b'\n') {
            data.pop();
        }
        let text = String::from_utf8(data).map_err(|_| SseError::NotUtf8)?;
        events.push(text);
        Ok(())
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
mod tests {
    use super::*;

    /// Every event `chunks` completes, fed in order to one reader.
    fn read(chunks: &[&str]) -> Result<Vec<String>, SseError> {
        let mut parser = SseParser::new(1024);
        let mut events = Vec::new();
        for chunk in chunks {
            events.extend(parser.feed(chunk.as_bytes())?);
        }
        Ok(events)
    }

    #[test]
    fn data_lines_join_and_every_line_ending_ends_a_line() {
        for (ending, stream) in [
            ("lf", "data: one\ndata: two\n\ndata: three\n\n"),
            ("crlf", "data: one\r\ndata: two\r\n\r\ndata: three\r\n\r\n"),
            ("cr", "data: one\rdata: two\r\rdata: three\r\r"),
        ] {
            assert_eq!(
                read(&[stream]).expect(ending),
                ["one\ntwo", "three"],
                "{ending}"
            );
        }
    }

    /// A CRLF whose CR ends one chunk and whose LF opens the next ends one
    /// line, not two: the event is not cut short by a phantom blank line.
    #[test]
    fn a_crlf_split_across_chunks_ends_one_line() {
        let events = read(&["data: a\r", "\ndata: b\r\n\r\n"]).expect("split");
        assert_eq!(events, ["a\nb"]);
        let events = read(&["data: {\"x\"", ": 1}\n", "\n"]).expect("an event in pieces");
        assert_eq!(events, ["{\"x\": 1}"]);
    }

    /// Comments, `event`, `id`, `retry` and unknown fields are read and
    /// ignored; a field with no colon is a field with an empty value; only
    /// one space after the colon is dropped.
    #[test]
    fn comments_and_other_fields_are_ignored() {
        let stream = concat!(
            ": keep-alive\n",
            "event: message\n",
            "id: 41\n",
            "retry: 10\n",
            "other: x\n",
            "data\n",
            "data:  two spaces\n",
            "\n",
        );
        assert_eq!(read(&[stream]).expect("read"), ["\n two spaces"]);
        assert_eq!(read(&["data:tight\n\n"]).expect("read"), ["tight"]);
    }

    /// The priming event a server may open with (an id and an empty `data:`)
    /// is answered as the empty string; an event with no `data:` line, or
    /// one the stream ends before its blank line, is not answered at all.
    #[test]
    fn an_empty_event_and_an_unfinished_one() {
        assert_eq!(read(&["id: 0\ndata:\n\n"]).expect("priming"), [""]);
        assert!(read(&["id: 7\n\n"]).expect("no data").is_empty());
        assert!(read(&["data: cut\n"]).expect("unfinished").is_empty());
    }

    #[test]
    fn a_leading_byte_order_mark_is_dropped_even_split() {
        assert_eq!(read(&["\u{FEFF}data: x\n\n"]).expect("bom"), ["x"]);
        let mut parser = SseParser::new(64);
        assert!(parser.feed(b"\xEF\xBB").expect("half a mark").is_empty());
        assert_eq!(parser.feed(b"\xBFdata: y\n\n").expect("its end"), ["y"]);
    }

    /// A line longer than the bound, an event whose data lines add up past
    /// it, and data that is not UTF-8 are refused; data of exactly the bound
    /// is read.
    #[test]
    fn the_bounds_and_utf8_are_enforced() {
        let too_large = Err(SseError::TooLarge { max: 16 });
        let mut parser = SseParser::new(16);
        let endless = vec![b'a'; 16 + FIELD_ROOM + 1];
        assert_eq!(parser.feed(&endless), too_large);

        let mut parser = SseParser::new(16);
        assert_eq!(
            parser.feed(b"data: 0123456789\ndata: 0123456789\n\n"),
            too_large,
            "two lines that add up past the bound"
        );

        let mut parser = SseParser::new(16);
        assert_eq!(parser.feed(b"data: 0123456789abcdefg\n\n"), too_large);
        let mut parser = SseParser::new(16);
        assert_eq!(
            parser.feed(b"data: 0123456789abcdef\n\n"),
            Ok(vec!["0123456789abcdef".to_owned()]),
            "data of exactly the bound"
        );

        let mut parser = SseParser::new(16);
        assert_eq!(parser.feed(b"data: \xFF\xFE\n\n"), Err(SseError::NotUtf8));
        assert_eq!(
            SseError::TooLarge { max: 16 }.to_string(),
            "an event exceeds the 16-byte ceiling"
        );
    }
}
