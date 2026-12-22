// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! An error's message, masked: the secrets it holds whole, and the part of one that stands beside
//! an ellipsis where a writer cut the text.
//!
//! The writers hold no secret, and each leaves an ellipsis at its cut: a jq error keeps two ends
//! and states the length ([`nika_cap::jq_error_within_bound`]), a failed command and a failed tool
//! keep the end, a schema violation and the label of a seat's ask keep the beginning. So the
//! message's first ellipsis and its last are read as cuts, and the one or two a stated length can
//! count, each on both sides.
//!
//! The longest part a cut leaves of each text a secret is written as is sought next to it, in the
//! forms the whole is found in ([`super::hits`]): as written, JSON-escaped once or twice, in any
//! letter case, in base64, percent-encoded once or twice, line feeds left out. A part of [`LEAST`]
//! characters is masked; a shorter one tells nothing, and most texts hold one.
//!
//! Cost: a message without an ellipsis is searched once for it. With one, a side is read once per
//! form, never past the form's own length nor [`SIDE`], and a message is given [`WORK`] bytes to
//! read: past that, a side is masked whole.

use std::borrow::Cow;
use std::collections::BTreeSet;
use std::convert::identity;
use std::ops::Range;

use super::encoded::{escape, in_any_case, in_base64, in_either_alphabet};
use super::hits::{LINE_FEED, Needle, Needles, find, masked};
use super::{HeldSecrets, WIDE_SCRUB_MIN};

/// What stands at a cut.
const CUT: char = '…';

/// The words after the length a jq error states.
const STATED: &str = " characters in full)";

/// The characters a jq error keeps after its cut.
const TAIL: usize = 40;

/// The most bytes read of one side: twice what a failed command keeps.
const SIDE: usize = 2048;

/// The fewest characters of a secret masked beside a cut.
const LEAST: usize = 3;

/// The most bytes read beside the cuts of one message, each form's reading counted.
const WORK: usize = 1 << 23;

/// What stands before the two digits of an escape: nothing where none is read, `%XX`, and `%25XX`
/// in a text encoded twice.
const MARKS: [&[u8]; 3] = [b"", b"%", b"%25"];

impl HeldSecrets {
    /// `message`, an error's, with every one of them masked as the journal masks a payload, and
    /// the part of one that stands beside a cut.
    #[must_use]
    pub fn mask_message<'m>(&self, message: &'m str) -> Cow<'m, str> {
        mask(message, &self.0, 0)
    }
}

/// [`super::hits::mask`], for a text that can have been cut.
pub(super) fn mask<'t>(text: &'t str, needles: &Needles, shortest: usize) -> Cow<'t, str> {
    let mut hits = find(text, needles, shortest);
    hits.extend(parts(text, needles, shortest));
    if hits.is_empty() {
        Cow::Borrowed(text)
    } else {
        Cow::Owned(masked(text, hits))
    }
}

/// The parts of a secret beside each cut of `text`, as ranges of its bytes.
fn parts(text: &str, needles: &Needles, shortest: usize) -> Vec<Range<usize>> {
    let mut parts = Vec::new();
    let cuts = cuts(text);
    if cuts.is_empty() {
        return parts;
    }
    let sought: Vec<Sought> = (needles.list.iter())
        .filter(|needle| needle.raw.len() >= shortest)
        .flat_map(forms)
        .collect();
    let mut work = WORK;
    for (head, tail) in cuts {
        let reach = part(&text.as_bytes()[head.clone()], true, &sought, &mut work);
        parts.push(head.end - reach..head.end);
        let reach = part(&text.as_bytes()[tail.clone()], false, &sought, &mut work);
        parts.push(tail.start..tail.start + reach);
    }
    parts.retain(|part| !part.is_empty());
    parts
}

/// The two sides of each cut read in `text`, as ranges of its bytes.
fn cuts(text: &str) -> Vec<(Range<usize>, Range<usize>)> {
    // What a jq error kept, before the length it states.
    let kept = text.rfind(STATED).and_then(|stated| {
        let counted = text[..stated].trim_end_matches(|digit: char| digit.is_ascii_digit());
        counted.strip_suffix(" (")
    });
    let counted = kept.map_or_else(Vec::new, |kept| {
        match kept.char_indices().rev().nth(TAIL) {
            Some((at, CUT)) => vec![at],
            // Written in a JSON text, or masked since: longer than it was, or shorter.
            _ => (kept.rmatch_indices(CUT).take(2).map(|(at, _)| at)).collect(),
        }
    });
    let places: BTreeSet<usize> = (text.find(CUT).into_iter())
        .chain(text.rfind(CUT))
        .chain(counted)
        .collect();
    (places.into_iter())
        .map(|at| {
            let after = at + CUT.len_utf8();
            let end = (kept.map(str::len))
                .filter(|&end| after <= end)
                .unwrap_or(text.len());
            let first = text.ceil_char_boundary(at.saturating_sub(SIDE));
            (
                first..at,
                after..text.floor_char_boundary(end.min(after + SIDE)),
            )
        })
        .collect()
}

/// A text a secret is written as.
struct Sought {
    /// What a cut leaves of it before it, and after it.
    ends: [End; 2],
    /// What each of its bytes is read as, and each byte beside a cut.
    fold: fn(u8) -> u8,
    /// Whether it is sought percent-encoded too.
    encoded: bool,
}

impl Sought {
    fn new(text: &[u8], fold: fn(u8) -> u8, encoded: bool) -> Self {
        let end = |last| {
            let bytes = read(text, last, b"", 0).into_iter();
            End::new(bytes.take(SIDE).map(|(byte, _)| fold(byte)).collect())
        };
        Self {
            ends: [end(true), end(false)],
            fold,
            encoded,
        }
    }
}

/// The texts one secret is written as.
fn forms(needle: &Needle) -> Vec<Sought> {
    let [plain, _] = &needle.unbroken;
    let wide = plain.len() >= WIDE_SCRUB_MIN;
    let fold: fn(u8) -> u8 = if wide { in_any_case } else { identity };
    let written = BTreeSet::from([&needle.raw, &needle.escaped]);
    let mut forms: Vec<_> = (written.iter())
        .map(|text| Sought::new(text.as_bytes(), fold, wide))
        .collect();
    forms.extend((needle.twice.iter()).map(|text| Sought::new(text.as_bytes(), identity, false)));
    if needle.raw.len() >= WIDE_SCRUB_MIN {
        let texts = (written.iter()).flat_map(|text| in_base64(text.as_bytes()));
        forms.extend(texts.map(|text| Sought::new(&text.bytes(), in_either_alphabet, true)));
    }
    forms
}

/// How many bytes of `side`, next to its cut, are a part of one of `sought`: every one of them once
/// `work` is spent. `last`: the side stands before its cut.
fn part(side: &[u8], last: bool, sought: &[Sought], work: &mut usize) -> usize {
    // Without an escape, a text reads the same whatever begins one.
    let marks = MARKS.map(|mark| {
        let whole = (mark.is_empty() || side.contains(&b'%')).then_some(0);
        let halves = whole.into_iter().chain(halves(side, last, mark));
        halves
            .map(|half| read(side, last, mark, half))
            .collect::<Vec<_>>()
    });
    let mut most = 0;
    for form in sought {
        let end = &form.ends[usize::from(!last)];
        let marks = if form.encoded {
            &marks[..]
        } else {
            &marks[..1]
        };
        for reading in marks.iter().flatten() {
            let near = &reading[reading.len().saturating_sub(end.text.len())..];
            let Some(rest) = work.checked_sub(near.len()) else {
                return side.len();
            };
            *work = rest;
            let met = (near.iter()).fold(0, |met, &(byte, _)| end.step(met, (form.fold)(byte)));
            let part = &near[near.len() - met..];
            // A byte that goes on with a character counts for none.
            let characters = part.iter().filter(|(byte, _)| byte & 0xC0 != 0x80).count();
            if let Some(&(_, reach)) = part.first().filter(|_| characters >= LEAST) {
                most = most.max(reach);
            }
        }
    }
    most
}

/// How many bytes of `side`, next to its cut, can be one half of an escape the cut went through:
/// a line feed's in a JSON text, or the one `mark` begins.
fn halves(side: &[u8], last: bool, mark: &'static [u8]) -> impl Iterator<Item = usize> {
    let whole = mark.len() + 2;
    (1..whole.min(side.len() + 1)).filter(move |&length| {
        if mark.is_empty() {
            return if last {
                side.ends_with(b"\\")
            } else {
                side.starts_with(b"n")
            };
        }
        let (half, first) = if last {
            (&side[side.len() - length..], 0)
        } else {
            (&side[..length], whole - length)
        };
        (half.iter().enumerate()).all(|(at, byte)| match mark.get(first + at) {
            Some(marked) => byte == marked,
            None => byte.is_ascii_hexdigit(),
        })
    })
}

/// `text` without its line feeds and without the `half` of an escape next to its cut, from the
/// byte farthest from the cut to the nearest: each byte, the one an escape stands for when `mark`
/// begins it, and how many bytes of `text` go from it to the cut.
fn read(text: &[u8], last: bool, mark: &[u8], half: usize) -> Vec<(u8, usize)> {
    let (mut at, end) = if last {
        (0, text.len() - half)
    } else {
        (half, text.len())
    };
    let mut bytes = Vec::with_capacity(end - at);
    while at < end {
        let rest = &text[at..end];
        // A line feed in a JSON text is an escape of its own.
        let (byte, width) = if rest.starts_with(b"\\n") {
            (LINE_FEED, 2)
        } else {
            encoded(rest, mark).map_or((rest[0], 1), |byte| (byte, mark.len() + 2))
        };
        if byte != LINE_FEED {
            let reach = if last { text.len() - at } else { at + width };
            bytes.push((byte, reach));
        }
        at += width;
    }
    if !last {
        bytes.reverse();
    }
    bytes
}

/// The byte the escape that begins `text` with `mark` stands for.
fn encoded(text: &[u8], mark: &[u8]) -> Option<u8> {
    match text.strip_prefix(mark)? {
        &[high, low, ..] if !mark.is_empty() => escape(&[b'%', high, low], 0),
        _ => None,
    }
}

/// What a cut can leave of a text on one side: its bytes from the one farthest from the cut on.
struct End {
    text: Vec<u8>,
    /// For each length of `text`'s beginning, less one, the longest shorter one it ends with.
    borders: Vec<usize>,
}

impl End {
    fn new(text: Vec<u8>) -> Self {
        let borders = Vec::with_capacity(text.len());
        let mut end = Self { text, borders };
        for at in 0..end.text.len() {
            let met = match end.borders.last() {
                Some(&met) => end.step(met, end.text[at]),
                None => 0,
            };
            end.borders.push(met);
        }
        end
    }

    /// How much of the text's beginning the bytes read end with, once `byte` follows `met` of it.
    fn step(&self, mut met: usize, byte: u8) -> usize {
        while self.text.get(met) != Some(&byte) {
            let Some(shorter) = met.checked_sub(1) else {
                return 0;
            };
            met = self.borders[shorter];
        }
        met + 1
    }
}

#[cfg(test)]
mod tests;
