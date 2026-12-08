// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Pictures on a terminal that draws them (#2164): the images a run wrote, as a strip of
//! thumbnails under its card, and beside a question that chooses among them.
//!
//! Pure, like the rest of this crate: the caller reads the files and decides to print. Two
//! protocols cover the terminals that draw an image they are sent: the kitty graphics protocol
//! (kitty, Ghostty), which takes PNG, and the `iTerm2` inline images (`iTerm2`, `WezTerm`),
//! which take PNG, JPEG and `WebP`. The CLI door picks one from the terminal's own variables
//! ([`choose`]); a sober register (a pipe, `TERM=dumb`, `--ascii`, a multiplexer) gets none,
//! and the card keeps its text lines byte for byte.

use std::fmt::Write as _;

/// How the terminal is sent a picture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pictures {
    /// The kitty graphics protocol (`ESC _ G … ESC \`): PNG only, sent in 4096-byte chunks,
    /// with every reply suppressed so nothing comes back on the input.
    Kitty,
    /// The `iTerm2` inline images (`ESC ] 1337 ; … BEL`): PNG, JPEG and `WebP`, in parts when
    /// large.
    Iterm2,
}

/// The variable that overrides the door's choice: `off`, `kitty` or `iterm2`.
pub const PICTURES_ENV: &str = "NIKA_IMAGES";

/// The protocol the CLI door picks for this terminal, from its own variables, read through
/// `var` (the door's one environment seam): none off a terminal, under `TERM=dumb` or
/// `--ascii`, behind a multiplexer that drops what it does not pass through (tmux, screen,
/// zellij), or over ssh, where megabytes of image text would hold the screen. [`PICTURES_ENV`]
/// decides first: `off` turns the pictures off anywhere, `kitty` or `iterm2` names the
/// protocol of a terminal the variables do not tell, ssh included. `TERM` is read before
/// `TERM_PROGRAM`, which a terminal started from another one inherits, and `KITTY_WINDOW_ID`
/// only when no `TERM_PROGRAM` names another terminal.
#[must_use]
pub fn choose(
    var: &dyn Fn(&str) -> Option<String>,
    tty: bool,
    term_dumb: bool,
    ascii: bool,
) -> Option<Pictures> {
    if !tty || term_dumb || ascii {
        return None;
    }
    let set = |name: &str| var(name).is_some_and(|value| !value.is_empty());
    let named = var(PICTURES_ENV).map(|value| value.trim().to_ascii_lowercase());
    match named.as_deref() {
        Some("off" | "0" | "false" | "no") => return None,
        Some("kitty") => return Some(Pictures::Kitty),
        Some("iterm2") => return Some(Pictures::Iterm2),
        _ => {}
    }
    let between = ["TMUX", "STY", "ZELLIJ", "SSH_CONNECTION", "SSH_TTY"];
    if between.into_iter().any(set) {
        return None;
    }
    if matches!(
        var("TERM").as_deref(),
        Some("xterm-kitty" | "xterm-ghostty")
    ) {
        return Some(Pictures::Kitty);
    }
    match var("TERM_PROGRAM").as_deref() {
        Some("iTerm.app" | "WezTerm") => Some(Pictures::Iterm2),
        Some("ghostty") => Some(Pictures::Kitty),
        None if set("KITTY_WINDOW_ID") => Some(Pictures::Kitty),
        _ => None,
    }
}

/// An image's format, read from its first bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    /// PNG.
    Png,
    /// JPEG.
    Jpeg,
    /// `WebP`.
    Webp,
}

/// An image's format and size in pixels, read from its header alone (nothing is decoded).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Header {
    /// The format its magic bytes name.
    pub format: Format,
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
}

/// The longest side a picture may have, in pixels, and the most pixels it may hold: a header
/// past either is not drawn (a terminal decodes what it is sent).
pub const MAX_SIDE: u32 = 16_384;
/// See [`MAX_SIDE`].
pub const MAX_PIXELS: u64 = 40_000_000;

/// The header of `bytes` when they start like a PNG, a JPEG or a `WebP` image whose sides are
/// between 1 and [`MAX_SIDE`] pixels and whose area is at most [`MAX_PIXELS`]; `None` for
/// anything else.
#[must_use]
pub fn header(bytes: &[u8]) -> Option<Header> {
    let found = png(bytes).or_else(|| jpeg(bytes)).or_else(|| webp(bytes))?;
    let fits = |side: u32| (1..=MAX_SIDE).contains(&side);
    let area = u64::from(found.width) * u64::from(found.height);
    (fits(found.width) && fits(found.height) && area <= MAX_PIXELS).then_some(found)
}

fn be32(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

fn be16(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from(u16::from_be_bytes(
        bytes.get(at..at + 2)?.try_into().ok()?,
    )))
}

fn le16(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from(u16::from_le_bytes(
        bytes.get(at..at + 2)?.try_into().ok()?,
    )))
}

fn le24(bytes: &[u8], at: usize) -> Option<u32> {
    let &[a, b, c] = bytes.get(at..at + 3)? else {
        return None;
    };
    Some(u32::from_le_bytes([a, b, c, 0]))
}

fn png(bytes: &[u8]) -> Option<Header> {
    let signed = bytes.get(..8)? == b"\x89PNG\r\n\x1a\n" && bytes.get(12..16)? == b"IHDR";
    signed.then_some(())?;
    Some(Header {
        format: Format::Png,
        width: be32(bytes, 16)?,
        height: be32(bytes, 20)?,
    })
}

/// A JPEG's size is in its first frame header (`SOF0` to `SOF15`, less the table and coding
/// markers that share the range); every other segment is skipped by its own length.
fn jpeg(bytes: &[u8]) -> Option<Header> {
    if bytes.get(..2)? != [0xFF, 0xD8] {
        return None;
    }
    let mut at = 2_usize;
    loop {
        while *bytes.get(at)? == 0xFF && *bytes.get(at + 1)? == 0xFF {
            at += 1;
        }
        if *bytes.get(at)? != 0xFF {
            return None;
        }
        let marker = *bytes.get(at + 1)?;
        match marker {
            0x01 | 0xD0..=0xD9 => at += 2,
            0xC0..=0xCF if !matches!(marker, 0xC4 | 0xC8 | 0xCC) => {
                return Some(Header {
                    format: Format::Jpeg,
                    height: be16(bytes, at + 5)?,
                    width: be16(bytes, at + 7)?,
                });
            }
            _ => at = at.checked_add(2 + usize::try_from(be16(bytes, at + 2)?).ok()?)?,
        }
    }
}

fn webp(bytes: &[u8]) -> Option<Header> {
    if bytes.get(..4)? != b"RIFF" || bytes.get(8..12)? != b"WEBP" {
        return None;
    }
    let (width, height) = match bytes.get(12..16)? {
        b"VP8 " => (le16(bytes, 26)? & 0x3FFF, le16(bytes, 28)? & 0x3FFF),
        b"VP8L" => {
            let bits = u32::from_le_bytes(bytes.get(21..25)?.try_into().ok()?);
            ((bits & 0x3FFF) + 1, ((bits >> 14) & 0x3FFF) + 1)
        }
        b"VP8X" => (le24(bytes, 24)? + 1, le24(bytes, 27)? + 1),
        _ => return None,
    };
    Some(Header {
        format: Format::Webp,
        width,
        height,
    })
}

/// Whether `protocol` draws `format`: kitty takes PNG only.
#[must_use]
pub const fn draws(protocol: Pictures, format: Format) -> bool {
    matches!(
        (protocol, format),
        (Pictures::Iterm2, _) | (Pictures::Kitty, Format::Png)
    )
}

/// One picture to draw: the label printed under it (already escaped by the caller) and its
/// bytes, whose header was read.
#[derive(Debug, Clone, Copy)]
pub struct Picture<'a> {
    /// The words under the picture.
    pub label: &'a str,
    /// The image's bytes, sent as they are.
    pub bytes: &'a [u8],
    /// What [`header`] read from them.
    pub header: Header,
}

/// The rows a thumbnail takes at most.
pub const ROWS: u16 = 8;
/// The columns before the first picture of a line, and between two slots.
const INDENT: u16 = 2;
const GAP: u16 = 2;
/// The widest a thumbnail may be, in columns, and the narrowest slot (its label's room).
const MAX_COLUMNS: u16 = 40;
const MIN_SLOT: u16 = 8;
/// The largest base64 text one `iTerm2` sequence carries before it is sent in parts.
const ITERM2_ONE: usize = 900_000;
/// The base64 text of one `iTerm2` part.
const ITERM2_PART: usize = 262_144;
/// The base64 text of one kitty chunk.
const KITTY_CHUNK: usize = 4096;

/// The cells a picture takes, columns then rows, keeping its aspect (a terminal cell is about
/// twice as tall as it is wide): [`ROWS`] rows unless that is wider than `widest` columns, in
/// which case `widest` columns and the rows that keep the aspect. Both are sent, so neither
/// protocol stretches it.
fn cells(header: Header, widest: u16) -> (u16, u16) {
    let (width, height) = (u64::from(header.width), u64::from(header.height.max(1)));
    let (rows, widest) = (u64::from(ROWS), u64::from(widest.clamp(1, MAX_COLUMNS)));
    let wide = (width * rows * 2).div_ceil(height).max(1);
    if wide <= widest {
        return (u16::try_from(wide).unwrap_or(1), ROWS);
    }
    let tall = (widest * height).div_ceil(width * 2).clamp(1, rows);
    (
        u16::try_from(widest).unwrap_or(MAX_COLUMNS),
        u16::try_from(tall).unwrap_or(ROWS),
    )
}

/// The strip: the pictures `protocol` draws, side by side, [`ROWS`] rows tall and each
/// labelled under it, wrapped to lines of at most `width` columns. The text that draws it ends
/// on a new line; it is empty when no picture can be drawn.
#[must_use]
pub fn strip(pictures: &[Picture<'_>], protocol: Pictures, width: u16, ascii: bool) -> String {
    let mut out = String::new();
    let mut line: Vec<(&Picture<'_>, (u16, u16))> = Vec::new();
    let mut used = INDENT;
    let room = width.saturating_sub(INDENT + GAP);
    for picture in pictures.iter().filter(|p| draws(protocol, p.header.format)) {
        let size = cells(picture.header, room);
        let slot = size.0.max(MIN_SLOT);
        if !line.is_empty() && used + slot + GAP > width {
            line_of(&mut out, &line, protocol, ascii);
            line.clear();
            used = INDENT;
        }
        used += slot + GAP;
        line.push((picture, size));
    }
    if !line.is_empty() {
        line_of(&mut out, &line, protocol, ascii);
    }
    out
}

/// One line of the strip. Room is made first (the rows and the label line, which scrolls the
/// screen when the card ends at its bottom); then each picture is drawn from the top of that
/// room, the cursor saved before and restored after it (`ESC 7` · `ESC 8`) whatever the
/// terminal does with it; then each label is placed at its picture's own column on the last
/// line, so a wide character in one label never moves the next.
fn line_of(out: &mut String, line: &[(&Picture<'_>, (u16, u16))], protocol: Pictures, ascii: bool) {
    for _ in 0..=ROWS {
        out.push('\n');
    }
    let _ = write!(out, "\x1b[{}A", ROWS + 1);
    let mut at = INDENT;
    for (picture, (cols, rows)) in line {
        let _ = write!(out, "\r\x1b[{at}C\x1b7");
        out.push_str(&draw(picture, protocol, *cols, *rows));
        out.push_str("\x1b8");
        at += (*cols).max(MIN_SLOT) + GAP;
    }
    let _ = write!(out, "\r\x1b[{ROWS}B");
    let mut at = INDENT;
    for (picture, (cols, _)) in line {
        let slot = (*cols).max(MIN_SLOT);
        let _ = write!(
            out,
            "\r\x1b[{at}C{}",
            fit(picture.label, usize::from(slot), ascii)
        );
        at += slot + GAP;
    }
    out.push('\n');
}

/// The terminal cells a character takes, counted high: one for ASCII, two for anything else,
/// so a label never runs past its slot.
fn cells_of(c: char) -> usize {
    if c.is_ascii() { 1 } else { 2 }
}

/// `label` (escaped by the caller) cut to fit `room` cells, an escape `\u{..}` kept whole or
/// not at all ([`crate::render::clip_escaped`]), its end marked when cut.
fn fit(label: &str, room: usize, ascii: bool) -> String {
    let width: usize = label.chars().map(cells_of).sum();
    if width <= room {
        return label.to_owned();
    }
    let mut used = 0;
    let kept = (label.chars())
        .take_while(|c| {
            used += cells_of(*c);
            used < room
        })
        .count();
    let mut cut = crate::render::clip_escaped(label, kept).to_owned();
    cut.push(if ascii { '~' } else { '…' });
    cut
}

/// The sequence that draws one picture `cols` columns by `rows` rows at the cursor.
fn draw(picture: &Picture<'_>, protocol: Pictures, cols: u16, rows: u16) -> String {
    let data = base64(picture.bytes);
    match protocol {
        Pictures::Kitty => {
            let parts = pieces(&data, KITTY_CHUNK);
            let mut out = String::with_capacity(data.len() + parts.len() * 24 + 64);
            for (n, part) in parts.iter().enumerate() {
                let more = u8::from(n + 1 < parts.len());
                if n == 0 {
                    let _ = write!(
                        out,
                        "\x1b_Ga=T,f=100,t=d,q=2,C=1,c={cols},r={rows},m={more};{part}\x1b\\"
                    );
                } else {
                    let _ = write!(out, "\x1b_Gm={more};{part}\x1b\\");
                }
            }
            out
        }
        Pictures::Iterm2 => {
            let keys = format!(
                "name={};size={};inline=1;width={cols};height={rows};preserveAspectRatio=1;\
                 doNotMoveCursor=1",
                base64(picture.label.as_bytes()),
                picture.bytes.len()
            );
            if data.len() <= ITERM2_ONE {
                return format!("\x1b]1337;File={keys}:{data}\x07");
            }
            let mut out = format!("\x1b]1337;MultipartFile={keys}\x07");
            for part in pieces(&data, ITERM2_PART) {
                let _ = write!(out, "\x1b]1337;FilePart={part}\x07");
            }
            out.push_str("\x1b]1337;FileEnd\x07");
            out
        }
    }
}

/// `text` (base64, so ASCII) in pieces of at most `size` bytes.
fn pieces(text: &str, size: usize) -> Vec<&str> {
    (text.as_bytes().chunks(size))
        .map(|chunk| std::str::from_utf8(chunk).unwrap_or_default())
        .collect()
}

/// RFC 4648 base64, standard alphabet, padded.
fn base64(data: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let at = |n: u32| {
        let index = usize::try_from(n & 63).unwrap_or_default();
        char::from(ALPHABET.get(index).copied().unwrap_or(b'A'))
    };
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let [a, b, c] = [0, 1, 2].map(|i| u32::from(chunk.get(i).copied().unwrap_or(0)));
        let n = (a << 16) | (b << 8) | c;
        out.push(at(n >> 18));
        out.push(at(n >> 12));
        out.push(if chunk.len() > 1 { at(n >> 6) } else { '=' });
        out.push(if chunk.len() > 2 { at(n) } else { '=' });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png_of(width: u32, height: u32) -> Vec<u8> {
        let mut bytes = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
        bytes.extend_from_slice(&width.to_be_bytes());
        bytes.extend_from_slice(&height.to_be_bytes());
        bytes.extend_from_slice(&[8, 6, 0, 0, 0]);
        bytes
    }

    fn pic<'a>(label: &'a str, bytes: &'a [u8]) -> Picture<'a> {
        Picture {
            label,
            bytes,
            header: header(bytes).unwrap(),
        }
    }

    #[test]
    fn base64_follows_rfc_4648() {
        for (plain, coded) in [
            ("", ""),
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foo", "Zm9v"),
            ("foob", "Zm9vYg=="),
            ("fooba", "Zm9vYmE="),
            ("foobar", "Zm9vYmFy"),
        ] {
            assert_eq!(base64(plain.as_bytes()), coded, "{plain}");
        }
    }

    /// The header gives the format and the size of a PNG, a JPEG (past an APP0 segment) and
    /// each `WebP` form; anything else, or a side past the bound, gives nothing.
    #[test]
    fn the_header_reads_the_size_of_each_format() {
        assert_eq!(
            header(&png_of(1536, 1024)),
            Some(Header {
                format: Format::Png,
                width: 1536,
                height: 1024
            })
        );
        let mut jpeg = vec![0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x04, 0x00, 0x00];
        jpeg.extend_from_slice(&[0xFF, 0xC0, 0x00, 0x11, 0x08, 0x02, 0x00, 0x03, 0x00]);
        assert_eq!(
            header(&jpeg),
            Some(Header {
                format: Format::Jpeg,
                width: 768,
                height: 512
            })
        );
        let mut lossy = b"RIFF\0\0\0\0WEBPVP8 ".to_vec();
        lossy.resize(26, 0);
        lossy.extend_from_slice(&640_u16.to_le_bytes());
        lossy.extend_from_slice(&480_u16.to_le_bytes());
        assert_eq!(
            header(&lossy),
            Some(Header {
                format: Format::Webp,
                width: 640,
                height: 480
            })
        );
        let mut extended = b"RIFF\0\0\0\0WEBPVP8X".to_vec();
        extended.resize(24, 0);
        extended.extend_from_slice(&[0xFF, 0x03, 0x00, 0xFF, 0x01, 0x00]);
        assert_eq!(
            header(&extended),
            Some(Header {
                format: Format::Webp,
                width: 1024,
                height: 512
            })
        );
        assert_eq!(header(b"not an image at all, only words"), None);
        assert_eq!(header(&png_of(MAX_SIDE + 1, 10)), None);
        assert_eq!(header(&png_of(10, 0)), None);
        assert_eq!(header(&png_of(10_000, 10_000)), None, "past the pixel cap");
        assert_eq!(
            header(&png_of(1, 1)[..20]),
            None,
            "a cut header reads as nothing"
        );
    }

    /// The door picks from the terminal's own variables; a sober register and a multiplexer
    /// get none, and the override decides first.
    #[test]
    fn the_door_picks_the_protocol_from_the_terminal() {
        let with = |pairs: &'static [(&'static str, &'static str)]| {
            move |name: &str| {
                (pairs.iter())
                    .find(|(key, _)| *key == name)
                    .map(|(_, value)| (*value).to_owned())
            }
        };
        let pick = |pairs: &'static [(&'static str, &'static str)]| {
            choose(&with(pairs), true, false, false)
        };
        assert_eq!(
            pick(&[("TERM_PROGRAM", "iTerm.app")]),
            Some(Pictures::Iterm2)
        );
        assert_eq!(pick(&[("TERM_PROGRAM", "WezTerm")]), Some(Pictures::Iterm2));
        assert_eq!(pick(&[("TERM_PROGRAM", "ghostty")]), Some(Pictures::Kitty));
        assert_eq!(pick(&[("TERM", "xterm-kitty")]), Some(Pictures::Kitty));
        assert_eq!(pick(&[("KITTY_WINDOW_ID", "1")]), Some(Pictures::Kitty));
        assert_eq!(pick(&[("TERM_PROGRAM", "Apple_Terminal")]), None);
        assert_eq!(pick(&[("TERM_PROGRAM", "vscode")]), None);
        assert_eq!(
            pick(&[("TERM_PROGRAM", "iTerm.app"), ("TMUX", "/tmp/t,1,0")]),
            None
        );
        assert_eq!(
            pick(&[("TERM_PROGRAM", "iTerm.app"), (PICTURES_ENV, "OFF")]),
            None
        );
        let forced = pick(&[("TERM_PROGRAM", "vscode"), (PICTURES_ENV, "kitty")]);
        assert_eq!(forced, Some(Pictures::Kitty), "the override names it");
        assert_eq!(
            pick(&[("TERM_PROGRAM", "iTerm.app"), ("SSH_TTY", "/dev/ttys1")]),
            None
        );
        let over_ssh = pick(&[("SSH_CONNECTION", "a b c d"), (PICTURES_ENV, "iterm2")]);
        assert_eq!(over_ssh, Some(Pictures::Iterm2), "over ssh only when named");
        let kitty_from_iterm = pick(&[("TERM", "xterm-kitty"), ("TERM_PROGRAM", "iTerm.app")]);
        assert_eq!(
            kitty_from_iterm,
            Some(Pictures::Kitty),
            "TERM before TERM_PROGRAM"
        );
        let code_from_kitty = pick(&[("TERM_PROGRAM", "vscode"), ("KITTY_WINDOW_ID", "3")]);
        assert_eq!(
            code_from_kitty, None,
            "an inherited kitty window id names no kitty"
        );
        let iterm = with(&[("TERM_PROGRAM", "iTerm.app")]);
        assert_eq!(choose(&iterm, false, false, false), None, "not a terminal");
        assert_eq!(choose(&iterm, true, true, false), None, "TERM=dumb");
        assert_eq!(choose(&iterm, true, false, true), None, "--ascii");
    }

    /// A kitty strip makes its room, draws each PNG at its place without moving the cursor and
    /// with replies off, skips what kitty cannot draw, and labels each picture under it.
    #[test]
    fn a_kitty_strip_draws_each_png_in_place_and_labels_it() {
        let wide = png_of(1536, 1024);
        let tall = png_of(512, 1024);
        let jpeg = [
            0xFF, 0xD8, 0xFF, 0xC0, 0x00, 0x11, 0x08, 0x02, 0x00, 0x02, 0x00,
        ];
        let pictures = [
            pic("1 · lighthouse-v1.png", &wide),
            pic("2 · v2.jpg", &jpeg),
            pic("3 · v3.png", &tall),
        ];
        let out = strip(&pictures, Pictures::Kitty, 100, false);
        assert!(
            out.starts_with(&format!("{}\x1b[{}A", "\n".repeat(9), 9)),
            "{out:?}"
        );
        assert_eq!(
            out.matches("\x1b_Ga=T,f=100,t=d,q=2,C=1,").count(),
            2,
            "{out:?}"
        );
        assert!(out.contains("c=24,r=8,"), "1536x1024 at 8 rows: {out:?}");
        assert!(out.contains("c=8,r=8,"), "512x1024 at 8 rows: {out:?}");
        assert!(out.contains("\r\x1b[2C\x1b7\x1b_G"), "{out:?}");
        assert!(out.contains("\r\x1b[28C\x1b7\x1b_G"), "{out:?}");
        assert_eq!(
            out.matches("\x1b\\\x1b8").count(),
            2,
            "the cursor restored after each"
        );
        let labels = "\r\x1b[8B\r\x1b[2C1 · lighthouse-v1.png\r\x1b[28C3 · v3…\n";
        assert!(
            out.ends_with(labels),
            "each label at its picture's column: {out:?}"
        );
        assert_eq!(
            strip(&pictures[1..2], Pictures::Kitty, 100, false),
            "",
            "a JPEG alone"
        );
    }

    /// A picture keeps its aspect within its cells: a wide one takes the widest slot and fewer
    /// rows, a tall one fewer columns; a label is cut by cells, an escape kept whole.
    #[test]
    fn cells_keep_the_aspect_and_labels_fit_their_slot() {
        let shape = |width, height| Header {
            format: Format::Png,
            width,
            height,
        };
        assert_eq!(cells(shape(1536, 1024), 100), (24, 8));
        assert_eq!(cells(shape(4000, 500), 100), (40, 3));
        assert_eq!(cells(shape(100, 1000), 100), (2, 8));
        assert_eq!(
            cells(shape(1536, 1024), 12),
            (12, 4),
            "a narrow terminal shrinks both"
        );
        assert_eq!(fit("short", 8, false), "short");
        assert_eq!(fit("ab\\u{1b}cdef", 5, false), "ab…");
        assert_eq!(fit("日本語の名前", 6, true), "日本~");
    }

    /// `iTerm2` takes every format, sends a large picture in parts, and a narrow terminal
    /// puts the next picture on a new line.
    #[test]
    fn an_iterm2_strip_sends_large_pictures_in_parts_and_wraps() {
        let small = png_of(1024, 1024);
        let mut large = png_of(1024, 1024);
        large.resize(800_000, 7);
        let pictures = [pic("1 · a.png", &small), pic("2 · b.png", &large)];
        let out = strip(&pictures, Pictures::Iterm2, 30, false);
        assert_eq!(
            out.matches("\x1b]1337;File=").count(),
            1,
            "the small one whole"
        );
        assert_eq!(
            out.matches("\x1b]1337;MultipartFile=").count(),
            1,
            "the large one in parts"
        );
        assert!(out.contains("doNotMoveCursor=1") && out.contains("width=16;height=8;"));
        assert!(out.contains("\x1b]1337;FileEnd\x07"));
        assert_eq!(
            out.matches("\x1b[9A").count(),
            2,
            "30 columns hold one picture a line"
        );
    }
}
