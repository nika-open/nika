// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The run's secrets written in another form: percent-encoded (`%XX` in either hex case, `+` for a
//! space, once or twice), in any ASCII letter case, and in base64 (the standard and the URL
//! alphabets) wherever the secret starts in the bytes encoded. One rule with [`super::hits`],
//! which adds these hits to the ones it finds as written before any is masked.
//!
//! Only a secret of at least [`WIDE_SCRUB_MIN`] bytes is sought here: a shorter one, in any letter
//! case, stands inside ordinary words. Each of its two texts, as written and JSON-escaped, is
//! sought in these forms.
//!
//! In base64 three bytes make four characters, so the characters a secret gives depend on where it
//! starts among them: three texts, each the characters whose six bits are all the secret's. The
//! character before and the one after, which hold some of its bits beside others', are masked with
//! them.
//!
//! Cost: the search reads four bytes every five of the text, whatever the number of secrets: a
//! form is at least eight bytes long, so each of its occurrences holds one of these reads whole. A
//! text with a `%XX` escape is copied once with its escapes decoded, and searched again.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD_NO_PAD;

use super::WIDE_SCRUB_MIN;
use super::hits::{LINE_FEED, Needle, origin};

/// How many bytes one read of a text holds.
const READ: usize = 4;

/// The distance between two reads: any run of [`WIDE_SCRUB_MIN`] bytes holds one of them whole.
const STEP: usize = WIDE_SCRUB_MIN - READ + 1;

/// How many bits [`Finder::seen`] holds, a power of two.
const SEEN: usize = 1 << 16;

/// The secrets in the forms of this module, made once with the scrub set.
pub(super) struct Encoded {
    /// Percent-encoded and in any letter case, both sought in the decoded text.
    letters: Finder,
    /// In base64.
    base64: Finder,
}

impl Default for Encoded {
    fn default() -> Self {
        Self::of(&[])
    }
}

impl Encoded {
    /// The forms of the `needles` of at least [`WIDE_SCRUB_MIN`] bytes.
    pub(super) fn of(needles: &[Needle]) -> Self {
        let letters = (needles.iter().map(|needle| &needle.unbroken))
            .filter(|[plain, _]| plain.len() >= WIDE_SCRUB_MIN)
            .flatten()
            .map(|form| Form::whole(form.as_bytes()));
        let base64 = (needles.iter())
            .filter(|needle| needle.raw.len() >= WIDE_SCRUB_MIN)
            .flat_map(|needle| [&needle.raw, &needle.escaped])
            .flat_map(|form| in_base64(form.as_bytes()));
        Self {
            letters: Finder::new(letters, in_any_case),
            base64: Finder::new(base64, in_either_alphabet),
        }
    }

    /// Whether no secret is sought in these forms.
    pub(super) fn is_empty(&self) -> bool {
        self.letters.forms.is_empty() && self.base64.forms.is_empty()
    }

    /// Every hit in `text`, a text without line feeds, as ranges of its bytes.
    pub(super) fn find(&self, text: &str) -> Vec<Range<usize>> {
        let text = text.as_bytes();
        let mut hits = Vec::new();
        if self.is_empty() {
            return hits;
        }
        self.search(text, |hit| hits.push(hit));
        let Some(once) = Decoded::of(text) else {
            return hits;
        };
        self.search(&once.bytes, |hit| hits.push(once.original(text, &hit)));
        if let Some(twice) = Decoded::of(&once.bytes) {
            self.search(&twice.bytes, |hit| {
                hits.push(once.original(text, &twice.original(&once.bytes, &hit)));
            });
        }
        hits
    }

    /// Hand `each` the hits in `text` as it stands.
    fn search(&self, text: &[u8], mut each: impl FnMut(Range<usize>)) {
        for finder in [&self.letters, &self.base64] {
            finder.find(text).into_iter().for_each(&mut each);
        }
    }
}

/// One text sought, and whether the character before it and the one after hold bits of the secret.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Form {
    bytes: Vec<u8>,
    before: bool,
    after: bool,
}

impl Form {
    /// The text sought.
    pub(super) fn bytes(self) -> Vec<u8> {
        self.bytes
    }

    /// A form that is the secret whole.
    fn whole(bytes: &[u8]) -> Self {
        Self {
            bytes: bytes.to_vec(),
            before: false,
            after: false,
        }
    }
}

/// The three texts `secret` gives in base64, after zero, one and two other bytes.
pub(super) fn in_base64(secret: &[u8]) -> impl Iterator<Item = Form> + use<> {
    let encoded = [0, 1, 2].map(|others| {
        let mut bytes = vec![0; others];
        bytes.extend_from_slice(secret);
        let text = STANDARD_NO_PAD.encode(&bytes);
        let (first, last) = ((others * 8).div_ceil(6), bytes.len() * 8 / 6);
        Form {
            bytes: (text.as_bytes().get(first..last))
                .unwrap_or_default()
                .to_vec(),
            before: others != 0,
            after: bytes.len() % 3 != 0,
        }
    });
    encoded.into_iter()
}

/// A character of a text in any letter case, a `+` read as the space it encodes.
pub(super) fn in_any_case(byte: u8) -> u8 {
    match byte {
        b'+' => b' ',
        byte => byte.to_ascii_lowercase(),
    }
}

/// A base64 character in the standard alphabet.
pub(super) fn in_either_alphabet(byte: u8) -> u8 {
    match byte {
        b'-' => b'+',
        b'_' => b'/',
        byte => byte,
    }
}

/// Whether `byte` is a character of either base64 alphabet.
fn is_base64(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'/' | b'-' | b'_')
}

/// Several texts sought at once, each byte read through one fold.
struct Finder {
    /// What each byte reads as.
    fold: [u8; 256],
    /// The texts sought, folded, each once and none shorter than [`WIDE_SCRUB_MIN`] bytes.
    forms: Vec<Form>,
    /// The forms (by their place in `forms`) that hold these bytes, and where in them, for each
    /// place a read can meet first.
    reads: BTreeMap<[u8; READ], Vec<(usize, usize)>>,
    /// One bit per hash of a key of `reads`: a read whose bit is unset is none of them.
    seen: Vec<u64>,
}

impl Finder {
    fn new(forms: impl Iterator<Item = Form>, fold: fn(u8) -> u8) -> Self {
        let mut table = [0; 256];
        for (byte, folded) in (0..=u8::MAX).zip(&mut table) {
            *folded = fold(byte);
        }
        let forms: BTreeSet<Form> = forms
            .filter(|form| form.bytes.len() >= WIDE_SCRUB_MIN)
            .map(|mut form| {
                for byte in &mut form.bytes {
                    *byte = fold(*byte);
                }
                form
            })
            .collect();
        let mut finder = Self {
            fold: table,
            forms: forms.into_iter().collect(),
            reads: BTreeMap::new(),
            seen: vec![0; SEEN / 64],
        };
        for (which, form) in finder.forms.iter().enumerate() {
            for (at, read) in form.bytes.windows(READ).take(STEP).enumerate() {
                let &[a, b, c, d] = read else { continue };
                let (word, bit) = slot([a, b, c, d]);
                if let Some(word) = finder.seen.get_mut(word) {
                    *word |= bit;
                }
                let held = finder.reads.entry([a, b, c, d]).or_default();
                held.push((which, at));
            }
        }
        finder
    }

    /// Every occurrence of every form in `text`, overlapping ones included, a run of them that
    /// overlap as one range. Two that only touch stay two: line feeds may have stood between them.
    fn find(&self, text: &[u8]) -> Vec<Range<usize>> {
        let mut found: Vec<Range<usize>> = Vec::new();
        if self.forms.is_empty() {
            return found;
        }
        for (nth, read) in text.windows(READ).step_by(STEP).enumerate() {
            let &[a, b, c, d] = read else { continue };
            let read = [a, b, c, d].map(|byte| self.folded(byte));
            let (word, bit) = slot(read);
            if self.seen.get(word).is_none_or(|seen| seen & bit == 0) {
                continue;
            }
            for &(which, at) in self.reads.get(&read).into_iter().flatten() {
                let start = (nth * STEP).checked_sub(at);
                let Some(hit) = start.and_then(|start| self.hit(text, start, which)) else {
                    continue;
                };
                match found.last_mut() {
                    Some(last) if hit.start < last.end && last.start < hit.end => {
                        *last = last.start.min(hit.start)..last.end.max(hit.end);
                    }
                    _ => found.push(hit),
                }
            }
        }
        found
    }

    /// The hit of the form `which` at `start`, with the characters around it that hold some of
    /// its bits, or `None` when it does not stand there.
    fn hit(&self, text: &[u8], start: usize, which: usize) -> Option<Range<usize>> {
        let form = self.forms.get(which)?;
        let end = start + form.bytes.len();
        let there = text.get(start..end)?;
        if !(there.iter().zip(&form.bytes)).all(|(&byte, &sought)| self.folded(byte) == sought) {
            return None;
        }
        // A letter after a backslash is an escape's, in a JSON text.
        let before = match text.get(..start)? {
            [.., b'\\', _] | [] => false,
            [.., byte] => is_base64(*byte),
        };
        let after = text.get(end).is_some_and(|&byte| is_base64(byte));
        let (before, after) = (form.before && before, form.after && after);
        Some(start - usize::from(before)..end + usize::from(after))
    }

    /// What `byte` reads as.
    fn folded(&self, byte: u8) -> u8 {
        self.fold.get(usize::from(byte)).copied().unwrap_or(byte)
    }
}

/// The word of [`Finder::seen`] and the bit in it that stand for `read` (a multiplicative hash).
fn slot(read: [u8; READ]) -> (usize, u64) {
    let hash = u32::from_le_bytes(read).wrapping_mul(0x9E37_79B1) >> 16;
    let hash = usize::try_from(hash).unwrap_or(0) % SEEN;
    (hash / 64, 1 << (hash % 64))
}

/// A text with its `%XX` escapes decoded, a line feed's taken out, and where they stood.
struct Decoded {
    bytes: Vec<u8>,
    /// As [`super::hits::Unbroken`] keeps its line feeds.
    cuts: Vec<(usize, usize)>,
}

impl Decoded {
    /// `source` decoded once, or `None` when it holds no escape.
    fn of(source: &[u8]) -> Option<Self> {
        let (mut bytes, mut cuts) = (Vec::new(), Vec::new());
        let (mut at, mut copied, mut taken) = (0, 0, 0);
        while let Some(next) =
            (source.get(at..)).and_then(|rest| rest.iter().position(|&byte| byte == b'%'))
        {
            at += next;
            let Some(value) = escape(source, at) else {
                at += 1;
                continue;
            };
            bytes.extend_from_slice(source.get(copied..at).unwrap_or_default());
            if value == LINE_FEED {
                taken += ESCAPE;
            } else {
                bytes.push(value);
                taken += ESCAPE - 1;
            }
            cuts.push((bytes.len(), taken));
            at += ESCAPE;
            copied = at;
        }
        if cuts.is_empty() {
            return None;
        }
        bytes.extend_from_slice(source.get(copied..).unwrap_or_default());
        Some(Self { bytes, cuts })
    }

    /// The bytes of `source`, the text this one decodes, that `hit` stands for: a byte an escape
    /// gave is that whole escape.
    fn original(&self, source: &[u8], hit: &Range<usize>) -> Range<usize> {
        let last = origin(&self.cuts, hit.end.saturating_sub(1));
        let width = escape(source, last).map_or(1, |_| ESCAPE);
        origin(&self.cuts, hit.start)..last + width
    }
}

/// The length of an escape.
const ESCAPE: usize = "%XX".len();

/// The byte the `%XX` escape at `at` stands for, or `None` when none stands there.
pub(super) fn escape(bytes: &[u8], at: usize) -> Option<u8> {
    let &[b'%', high, low] = bytes.get(at..at + ESCAPE)? else {
        return None;
    };
    let digit = |digit: u8| char::from(digit).to_digit(16);
    u8::try_from(digit(high)? * 16 + digit(low)?).ok()
}
