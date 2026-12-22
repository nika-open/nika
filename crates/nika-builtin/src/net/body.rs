// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! What the bytes of an answer are, before a mode reads them.
//!
//! A PDF, an image or an archive has nothing a page mode can read: it is a
//! refusal that names what it is, never a success that shows its bytes as
//! characters ([`reading`]). The content type and the first bytes both count;
//! the address never does.

use std::borrow::Cow;

use encoding_rs::Encoding;

/// How many of the first bytes tell text from binary.
const SNIFFED: usize = 4096;
/// A body shorter than this is judged as if it had as many bytes: in a few of them, one control
/// byte is a share that says nothing.
const SHORT: usize = 200;

/// What a body that is no text leaves the author: the two calls that keep the
/// answer's status and its redirect hops, and the way to the file itself.
pub(super) const KEEPS_THE_ANSWER: &str = "to keep the answer's status and its redirect hops, ask \
    with `mode: metadata` or `method: HEAD`; to read the file, save it with a program (`exec:`)";

/// How the page modes read a body that is text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Reading {
    /// A page to clean.
    Page,
    /// Text that is no page: it comes back as served.
    Text,
}

/// What a file starts with, and what it then is. A signature made of letters
/// alone is completed with the control bytes that follow it, so a text that
/// starts with the same word stays a text.
const SIGNATURES: &[(&[u8], &str)] = &[
    (b"%PDF-", "a PDF document"),
    (
        b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1",
        "an Office document in the older binary format",
    ),
    (
        b"PK\x03\x04",
        "a ZIP archive (an Office or EPUB document is one)",
    ),
    (b"\x89PNG\r\n\x1a\n", "a PNG image"),
    (b"GIF87a", "a GIF image"),
    (b"GIF89a", "a GIF image"),
    (b"\xff\xd8\xff", "a JPEG image"),
    (b"\x1f\x8b", "a gzip archive"),
    (b"\x28\xb5\x2f\xfd", "a Zstandard archive"),
];

/// How a page mode reads `body`: as served when its content type names text
/// ([`super::served_as_text`]), or names neither a page nor a text while the
/// bytes are text and open no markup; as a page otherwise.
///
/// # Errors
///
/// What the body is, and what it was served as, when it is no text.
pub(crate) fn reading(body: &[u8], content_type: Option<&str>) -> Result<Reading, String> {
    let essence = content_type.map(essence).unwrap_or_default();
    let refused = |what: &str| {
        Err(match shown(&essence) {
            Some(kind) => format!("{what}, served as `{kind}`"),
            None => format!("{what}, served with no content type"),
        })
    };
    if let Some((_, what)) = SIGNATURES.iter().find(|(magic, _)| body.starts_with(magic)) {
        return refused(what);
    }
    if content_type.is_some_and(super::served_as_text) {
        return Ok(Reading::Text);
    }
    let as_page = essence.is_empty() || is_page(content_type);
    if wide(body, content_type).is_none() {
        let head = &body[..body.len().min(SNIFFED)];
        let controls = head.iter().filter(|b| is_control(**b)).count();
        // A few control bytes make no binary of a page, which was read with them and still is, nor
        // of UTF-8 text, which its separators may be. A share of them no text has does, and under
        // a type that names no text a zero does, or one of them in a few bytes that are no UTF-8.
        let few = as_page || std::str::from_utf8(head).is_ok();
        let among = head.len().max(if few { SHORT } else { 0 });
        if controls * 20 > among || (!as_page && head.contains(&0)) {
            return refused("binary data");
        }
    }
    if as_page || body.is_empty() || opens_markup(body, content_type) {
        return Ok(Reading::Page);
    }
    // `application/octet-stream`, `binary/octet-stream`, a spreadsheet's type or a server's own
    // on a CSV or a JSONL.
    Ok(Reading::Text)
}

/// Whether `body` opens with a `<`, past its byte order mark and its blanks.
fn opens_markup(body: &[u8], content_type: Option<&str>) -> bool {
    let mark = Encoding::for_bom(body).map_or(0, |(_, length)| length);
    let written = &body[mark..];
    let Some(encoding) = wide(body, content_type) else {
        return written.trim_ascii_start().first() == Some(&b'<');
    };
    let unit = |pair: &[u8]| match *pair {
        [low, high] if encoding == encoding_rs::UTF_16LE => u16::from_le_bytes([low, high]),
        [high, low] => u16::from_be_bytes([high, low]),
        _ => 0,
    };
    let blank = |unit: &u16| u8::try_from(*unit).is_ok_and(|byte| byte.is_ascii_whitespace());
    written.chunks_exact(2).map(unit).find(|unit| !blank(unit)) == Some(u16::from(b'<'))
}

/// Whether the answer is served as a page.
pub(crate) fn is_page(content_type: Option<&str>) -> bool {
    let essence = content_type.map(essence).unwrap_or_default();
    matches!(&*essence, "text/html" | "application/xhtml+xml")
}

/// The media type of a `Content-Type`, lowercase, its parameters dropped;
/// empty for a value that is no media type, which says nothing.
fn essence(content_type: &str) -> String {
    let essence = content_type.split(';').next().unwrap_or_default().trim();
    if essence.contains('/') {
        essence.to_ascii_lowercase()
    } else {
        String::new()
    }
}

/// The media type as a message shows it: the server wrote it, so only the
/// characters a media type is made of, and a bounded number of them.
fn shown(essence: &str) -> Option<String> {
    let shown: String = essence
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || "/+-._".contains(*c))
        .take(100)
        .collect();
    (!shown.is_empty()).then_some(shown)
}

/// A byte no text holds: the WHATWG « binary data byte », the controls
/// without tab, line feed, form feed, carriage return and escape.
const fn is_control(byte: u8) -> bool {
    matches!(byte, 0x00..=0x08 | 0x0b | 0x0e..=0x1a | 0x1c..=0x1f)
}

/// The encoding of a body written in 16-bit units, by its mark or its declared
/// charset: half its bytes are zero and it is text all the same.
fn wide(body: &[u8], content_type: Option<&str>) -> Option<&'static Encoding> {
    Encoding::for_bom(body)
        .map(|(encoding, _)| encoding)
        .or_else(|| declared_charset(content_type))
        .filter(|e| *e == encoding_rs::UTF_16LE || *e == encoding_rs::UTF_16BE)
}

/// The charset of a page that declares none: UTF-8 when its bytes are, else
/// windows-1252, the standard's fallback and what a browser shows. A page
/// that is UTF-8 but for a few broken bytes stays UTF-8: read as
/// windows-1252, every accent of it would break.
pub(super) fn undeclared(body: &[u8]) -> &'static Encoding {
    let (mut multibyte, mut broken) = (0usize, 0usize);
    for chunk in body.utf8_chunks() {
        multibyte += chunk.valid().chars().filter(|c| !c.is_ascii()).count();
        broken += usize::from(!chunk.invalid().is_empty());
    }
    if multibyte >= broken {
        encoding_rs::UTF_8
    } else {
        encoding_rs::WINDOWS_1252
    }
}

/// The bytes of a feed as its parser reads them. The parser reads the mark and
/// the prolog itself and takes the rest as UTF-8, so the body goes as it is
/// unless the answer's `Content-Type` is the only one to know its charset: a
/// feed in Latin-1 whose prolog names nothing lost every title with an accent.
pub(super) fn feed_bytes<'a>(body: &'a [u8], content_type: Option<&str>) -> Cow<'a, [u8]> {
    let Some(announced) = declared_charset(content_type) else {
        return Cow::Borrowed(body);
    };
    // Many servers announce one charset for every file: bytes that are UTF-8, or a document that
    // names its own charset, are read as before.
    if std::str::from_utf8(body).is_ok()
        || Encoding::for_bom(body).is_some()
        || prolog_names_a_charset(body)
    {
        return Cow::Borrowed(body);
    }
    Cow::Owned(announced.decode(body).0.into_owned().into_bytes())
}

/// Whether an XML prolog names an `encoding` (`<?xml version="1.0" encoding="…"?>`).
fn prolog_names_a_charset(body: &[u8]) -> bool {
    let head = body.trim_ascii_start();
    let head = &head[..head.len().min(super::META_PRESCAN_LEN)];
    head.starts_with(b"<?xml")
        && super::find_subslice(head, b"?>")
            .is_some_and(|end| super::find_subslice(&head[..end], b"encoding").is_some())
}

/// The charset a `Content-Type` declares, when it is one known here.
fn declared_charset(content_type: Option<&str>) -> Option<&'static Encoding> {
    content_type
        .and_then(super::charset_label)
        .and_then(|label| Encoding::for_label(label.as_bytes()))
}
