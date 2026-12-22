// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The decoded views the echo scan reads (ADR-157 · stdlib §`nika:fetch` · Connections).
//!
//! A server may echo the credential partly encoded: a percent-encoder that keeps `/`, a JSON
//! writer that escapes only some characters, an HTML page that writes some characters as
//! entities, or two of these at once. So the scan decodes the response, one view at a time,
//! over the whole text: percent (a `+` read as a space and as written), percent twice (double
//! encoding), JSON, percent of the JSON-decoded text and JSON of the percent-decoded one, and
//! HTML entities (numeric and named). A credential of hex digits is looked for in each view in
//! either case, since its server reads both alike. A raw, hex or base64 echo wrapped across
//! lines is found once the line breaks are dropped, from the text and from its JSON-decoded
//! form (where a break is written `\n`). Each decoded byte keeps the offset in the original text
//! of the escape it came from, as a `u32` (the body cap is far below 4 GiB), so a hit masks
//! exactly the span it was decoded from. At most two views live at once (a view and the view
//! decoded from it), five bytes per text byte each, and every search is linear ([`Needle`]).

use std::collections::BTreeMap;

/// What the views found: original start → (original end, form).
pub type Hits = BTreeMap<usize, (usize, &'static str)>;

/// Every span of `text` where `raw` sits (in either case when it is all hex digits) once one
/// escape family, or two, is decoded. Spans never overlap; a span a view finds over a span
/// already found is left to the first.
#[must_use]
pub fn decoded_hits(text: &[u8], raw: &[u8]) -> Hits {
    scan(text, raw, &mut Footprint::default())
}

/// The bytes the live views hold, and the most they held at once: the scan's own measure of its
/// memory, since a view is its only allocation proportional to the text.
#[derive(Debug, Default)]
#[non_exhaustive]
pub struct Footprint {
    live: usize,
    /// The most bytes the views held at once.
    pub peak: usize,
}

impl Footprint {
    fn hold(&mut self, view: &View) -> usize {
        let bytes = view.bytes.capacity() + view.starts.capacity() * std::mem::size_of::<u32>();
        self.live += bytes;
        self.peak = self.peak.max(self.live);
        bytes
    }

    fn release(&mut self, bytes: usize) {
        self.live = self.live.saturating_sub(bytes);
    }
}

/// [`decoded_hits`], measuring the views it builds into `footprint`.
pub fn scan(text: &[u8], raw: &[u8], footprint: &mut Footprint) -> Hits {
    scan_within(text, raw, footprint, u32::MAX as usize)
}

/// [`scan`] over a text at most `limit` bytes long. A longer text cannot tie its bytes to `u32`
/// offsets, so it is not scanned: it FAILS CLOSED, the whole text one hit (unreachable under the
/// 64 MiB body cap).
pub fn scan_within(text: &[u8], raw: &[u8], footprint: &mut Footprint, limit: usize) -> Hits {
    let mut hits = Hits::new();
    if raw.is_empty() {
        return hits;
    }
    if text.len() > limit {
        hits.insert(0, (text.len(), "unscanned"));
        return hits;
    }
    let spellings = spellings(raw);
    let needles: Vec<Needle<'_>> = spellings
        .iter()
        .map(|spelling| Needle::new(spelling))
        .collect();
    let found = |view: &View, name, hits: &mut Hits| {
        for needle in &needles {
            record(view, (needle, text.len()), name, hits);
        }
    };
    let source = Text(text);
    if let Some(view) = View::percent(&source, true) {
        let held = footprint.hold(&view);
        found(&view, "percent", &mut hits);
        footprint.release(held);
    }
    if let Some(view) = View::percent(&source, false) {
        let held = footprint.hold(&view);
        found(&view, "percent", &mut hits);
        if let Some(twice) = View::percent(&view, false) {
            let inner_held = footprint.hold(&twice);
            found(&twice, "percent", &mut hits);
            footprint.release(inner_held);
        }
        if let Some(json) = View::json(&view) {
            let inner_held = footprint.hold(&json);
            found(&json, "json", &mut hits);
            footprint.release(inner_held);
        }
        footprint.release(held);
    }
    if let Some(view) = View::json(&source) {
        let held = footprint.hold(&view);
        found(&view, "json", &mut hits);
        if let Some(percent) = View::percent(&view, false) {
            let inner_held = footprint.hold(&percent);
            found(&percent, "percent", &mut hits);
            footprint.release(inner_held);
        }
        footprint.release(held);
    }
    if let Some(view) = View::html(&source) {
        let held = footprint.hold(&view);
        found(&view, "html", &mut hits);
        footprint.release(held);
    }
    hits
}

/// The spellings of `raw` the views look for: `raw` itself and, when it is all ASCII hex digits,
/// its lower-case and upper-case spellings too, each once.
fn spellings(raw: &[u8]) -> Vec<Vec<u8>> {
    let mut out = vec![raw.to_vec()];
    if raw.iter().all(u8::is_ascii_hexdigit) {
        for folded in [raw.to_ascii_lowercase(), raw.to_ascii_uppercase()] {
            if !out.contains(&folded) {
                out.push(folded);
            }
        }
    }
    out
}

/// Every span of `text` where one of `forms` (each with its name) sits once the line breaks
/// inside it are dropped: a base64 encoder wraps its output at 76 columns (MIME) or 64 (PEM),
/// and a raw or hex credential can be hard-wrapped too. A JSON string writes such a break as
/// `\n`, so the breaks are dropped from the JSON-decoded text as well, and the forms are also
/// searched in the JSON-decoded text itself (a base64 written with `\/` and no line break).
#[must_use]
pub fn unwrapped_hits(text: &[u8], forms: &[(&[u8], &'static str)]) -> Hits {
    unwrapped_scan(text, forms, &mut Footprint::default())
}

/// [`unwrapped_hits`], measuring the views it builds into `footprint`: the unwrapped text alone,
/// then the JSON view and the view unwrapped from it.
pub fn unwrapped_scan(
    text: &[u8],
    forms: &[(&[u8], &'static str)],
    footprint: &mut Footprint,
) -> Hits {
    let mut hits = Hits::new();
    if u32::try_from(text.len()).is_err() {
        return hits;
    }
    let needles: Vec<(Needle<'_>, &'static str)> = (forms.iter())
        .map(|(form, name)| (Needle::new(form), *name))
        .collect();
    let found = |view: &View, hits: &mut Hits| {
        for (needle, name) in &needles {
            record(view, (needle, text.len()), name, hits);
        }
    };
    let source = Text(text);
    if let Some(view) = View::unwrapped(&source) {
        let held = footprint.hold(&view);
        found(&view, &mut hits);
        footprint.release(held);
    }
    if let Some(json) = View::json(&source) {
        let held = footprint.hold(&json);
        // A form behind JSON escapes alone (base64 written with `\/`), no line break needed.
        found(&json, &mut hits);
        if let Some(view) = View::unwrapped(&json) {
            let inner_held = footprint.hold(&view);
            found(&view, &mut hits);
            footprint.release(inner_held);
        }
        footprint.release(held);
    }
    hits
}

/// Add the spans of `more` to `hits`, each unless it overlaps one already there.
pub fn merge(hits: &mut Hits, more: Hits) {
    for (start, (end, name)) in more {
        let before = hits.range(..end).next_back();
        if before.is_some_and(|(_, (known_end, _))| *known_end > start) {
            continue;
        }
        hits.insert(start, (end, name));
    }
}

/// Add each span `view` holds `needle` at, unless it overlaps one already found.
fn record(view: &View, (needle, len): (&Needle<'_>, usize), name: &'static str, hits: &mut Hits) {
    for (start, end) in view.spans(needle, len) {
        let before = hits.range(..end).next_back();
        if before.is_some_and(|(_, (known_end, _))| *known_end > start) {
            continue;
        }
        hits.insert(start, (end, name));
    }
}

/// A needle with its KMP failure table: a search over `n` bytes takes `O(n)`, whatever the
/// needle.
#[derive(Debug)]
pub struct Needle<'a> {
    bytes: &'a [u8],
    fail: Vec<usize>,
}

impl<'a> Needle<'a> {
    /// The needle `bytes`, its table built once.
    #[must_use]
    pub fn new(bytes: &'a [u8]) -> Self {
        let mut fail = vec![0; bytes.len()];
        let mut k = 0;
        for i in 1..bytes.len() {
            while k > 0 && bytes[i] != bytes[k] {
                k = fail[k - 1];
            }
            if bytes[i] == bytes[k] {
                k += 1;
            }
            fail[i] = k;
        }
        Self { bytes, fail }
    }

    fn len(&self) -> usize {
        self.bytes.len()
    }

    /// The start of every non-overlapping occurrence in `hay`, left to right.
    #[must_use]
    pub fn find_all(&self, hay: &[u8]) -> Vec<usize> {
        let mut found = Vec::new();
        if self.bytes.is_empty() {
            return found;
        }
        let mut k = 0;
        for (i, &byte) in hay.iter().enumerate() {
            while k > 0 && byte != self.bytes[k] {
                k = self.fail[k - 1];
            }
            if byte == self.bytes[k] {
                k += 1;
            }
            if k == self.bytes.len() {
                found.push(i + 1 - k);
                k = 0;
            }
        }
        found
    }
}

/// What a decoder reads: bytes, and where each came from in the original text.
trait Source {
    fn bytes(&self) -> &[u8];
    fn origin(&self, at: usize) -> u32;
}

/// The original text: each byte is its own origin.
struct Text<'a>(&'a [u8]);

impl Source for Text<'_> {
    fn bytes(&self) -> &[u8] {
        self.0
    }

    fn origin(&self, at: usize) -> u32 {
        u32::try_from(at).unwrap_or(u32::MAX)
    }
}

/// A text with one escape family decoded, each decoded byte tied to where its escape starts in
/// the ORIGINAL text (bytes of one escape share it).
struct View {
    bytes: Vec<u8>,
    starts: Vec<u32>,
}

impl Source for View {
    fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    fn origin(&self, at: usize) -> u32 {
        self.starts.get(at).copied().unwrap_or(u32::MAX)
    }
}

impl View {
    fn sized(len: usize) -> Self {
        Self {
            bytes: Vec::with_capacity(len),
            starts: Vec::with_capacity(len),
        }
    }

    fn push(&mut self, decoded: &[u8], origin: u32) {
        self.bytes.extend_from_slice(decoded);
        self.starts
            .extend(std::iter::repeat_n(origin, decoded.len()));
    }

    /// The original spans where `needle` sits in this view: from the first byte's escape to
    /// where the escape after the last byte's starts (or the end of a text `len` long).
    fn spans(&self, needle: &Needle<'_>, len: usize) -> Vec<(usize, usize)> {
        let width = needle.len();
        (needle.find_all(&self.bytes).into_iter())
            .map(|first| {
                let last = first + width - 1;
                let start = self.origin(first) as usize;
                let last_start = self.origin(last);
                let end = (self.starts.get(last + 1..).unwrap_or_default().iter())
                    .find(|&&next| next != last_start)
                    .map_or(len, |&next| next as usize);
                (start, end)
            })
            .collect()
    }

    /// `source` with every line break (CR and LF) dropped, each byte kept with its origin; `None`
    /// when there is no line break.
    fn unwrapped<S: Source>(source: &S) -> Option<Self> {
        let bytes = source.bytes();
        if !bytes.iter().any(|b| matches!(b, b'\r' | b'\n')) {
            return None;
        }
        let mut view = Self::sized(bytes.len());
        for (at, &byte) in bytes.iter().enumerate() {
            if !matches!(byte, b'\r' | b'\n') {
                view.push(&[byte], source.origin(at));
            }
        }
        Some(view)
    }

    /// `source` with every `%XX` decoded, `+` read as a space when `plus_is_space`; `None` when
    /// nothing would change.
    fn percent<S: Source>(source: &S, plus_is_space: bool) -> Option<Self> {
        let bytes = source.bytes();
        if !(bytes.contains(&b'%') || (plus_is_space && bytes.contains(&b'+'))) {
            return None;
        }
        let mut view = Self::sized(bytes.len());
        let mut at = 0;
        while let Some(&byte) = bytes.get(at) {
            let escaped = (byte == b'%')
                .then(|| bytes.get(at + 1..at + 3).and_then(hex_byte))
                .flatten();
            let (decoded, width) = match (escaped, byte) {
                (Some(decoded), _) => (decoded, 3),
                (None, b'+') if plus_is_space => (b' ', 1),
                (None, _) => (byte, 1),
            };
            view.push(&[decoded], source.origin(at));
            at += width;
        }
        Some(view)
    }

    /// `source` with every JSON string escape decoded (`\"` `\\` `\/` `\b` `\f` `\n` `\r` `\t` and
    /// `\uXXXX`, a surrogate pair as one character); `None` when there is no escape.
    fn json<S: Source>(source: &S) -> Option<Self> {
        let bytes = source.bytes();
        if !bytes.contains(&b'\\') {
            return None;
        }
        let mut view = Self::sized(bytes.len());
        let mut at = 0;
        while let Some(&byte) = bytes.get(at) {
            let (decoded, width) = if byte == b'\\' {
                json_escape(bytes, at)
            } else {
                (None, 1)
            };
            push_char(&mut view, decoded, byte, source.origin(at));
            at += width;
        }
        Some(view)
    }

    /// `source` with every HTML character reference decoded: `&#NN;`, `&#xHH;` and the named
    /// references of [`NAMED_ENTITIES`]; `None` when there is no `&`.
    fn html<S: Source>(source: &S) -> Option<Self> {
        let bytes = source.bytes();
        if !bytes.contains(&b'&') {
            return None;
        }
        let mut view = Self::sized(bytes.len());
        let mut at = 0;
        while let Some(&byte) = bytes.get(at) {
            let (decoded, width) = if byte == b'&' {
                html_reference(bytes, at)
            } else {
                (None, 1)
            };
            push_char(&mut view, decoded, byte, source.origin(at));
            at += width;
        }
        Some(view)
    }
}

/// Push `decoded` as UTF-8, or `byte` itself when no escape started here.
fn push_char(view: &mut View, decoded: Option<char>, byte: u8, origin: u32) {
    match decoded {
        Some(character) => {
            let mut utf8 = [0u8; 4];
            view.push(character.encode_utf8(&mut utf8).as_bytes(), origin);
        }
        None => view.push(&[byte], origin),
    }
}

/// The byte two hex digits spell.
fn hex_byte(digits: &[u8]) -> Option<u8> {
    let text = std::str::from_utf8(digits).ok()?;
    u8::from_str_radix(text, 16).ok()
}

/// The character the JSON escape at `at` spells and how many bytes it takes; `(None, 1)` for a
/// backslash that starts no escape, which then stands for itself.
fn json_escape(text: &[u8], at: usize) -> (Option<char>, usize) {
    let unit = |from: usize| {
        let digits = std::str::from_utf8(text.get(from..from + 4)?).ok()?;
        u32::from_str_radix(digits, 16).ok()
    };
    match text.get(at + 1) {
        Some(b'"') => (Some('"'), 2),
        Some(b'\\') => (Some('\\'), 2),
        Some(b'/') => (Some('/'), 2),
        Some(b'b') => (Some('\u{8}'), 2),
        Some(b'f') => (Some('\u{c}'), 2),
        Some(b'n') => (Some('\n'), 2),
        Some(b'r') => (Some('\r'), 2),
        Some(b't') => (Some('\t'), 2),
        Some(b'u') => match unit(at + 2) {
            Some(high @ 0xD800..=0xDBFF) if text.get(at + 6..at + 8) == Some(b"\\u") => {
                match unit(at + 8) {
                    Some(low @ 0xDC00..=0xDFFF) => {
                        let code = 0x10000 + ((high - 0xD800) << 10) + (low - 0xDC00);
                        (char::from_u32(code), 12)
                    }
                    _ => (None, 1),
                }
            }
            Some(code) => match char::from_u32(code) {
                Some(character) => (Some(character), 6),
                None => (None, 1),
            },
            None => (None, 1),
        },
        _ => (None, 1),
    }
}

/// The named HTML references a credential's characters take (the ones an escaper writes for
/// punctuation; a letter or digit is never escaped by name).
const NAMED_ENTITIES: &[(&str, char)] = &[
    ("amp", '&'),
    ("lt", '<'),
    ("gt", '>'),
    ("quot", '"'),
    ("apos", '\''),
    ("plus", '+'),
    ("sol", '/'),
    ("bsol", '\\'),
    ("equals", '='),
    ("percnt", '%'),
    ("num", '#'),
    ("colon", ':'),
    ("semi", ';'),
    ("comma", ','),
    ("period", '.'),
    ("lowbar", '_'),
    ("excl", '!'),
    ("quest", '?'),
    ("commat", '@'),
    ("dollar", '$'),
    ("ast", '*'),
    ("Hat", '^'),
    ("grave", '`'),
    ("verbar", '|'),
    ("tilde", '~'),
    ("lsqb", '['),
    ("rsqb", ']'),
    ("lcub", '{'),
    ("rcub", '}'),
    ("lpar", '('),
    ("rpar", ')'),
    ("hyphen", '-'),
    ("dash", '-'),
];

/// The character the HTML reference at `at` spells and how many bytes it takes; `(None, 1)` for
/// an `&` that starts no reference.
fn html_reference(text: &[u8], at: usize) -> (Option<char>, usize) {
    let Some(end) = (text.get(at + 1..).unwrap_or_default().iter())
        .take(12)
        .position(|&b| b == b';')
    else {
        return (None, 1);
    };
    let Some(Ok(name)) = text.get(at + 1..at + 1 + end).map(std::str::from_utf8) else {
        return (None, 1);
    };
    let width = end + 2;
    let code = if let Some(hex) = name.strip_prefix("#x").or_else(|| name.strip_prefix("#X")) {
        u32::from_str_radix(hex, 16).ok()
    } else if let Some(decimal) = name.strip_prefix('#') {
        decimal.parse::<u32>().ok()
    } else {
        let named = NAMED_ENTITIES.iter().find(|(entity, _)| *entity == name);
        return named.map_or((None, 1), |(_, character)| (Some(*character), width));
    };
    match code.and_then(char::from_u32) {
        Some(character) => (Some(character), width),
        None => (None, 1),
    }
}
