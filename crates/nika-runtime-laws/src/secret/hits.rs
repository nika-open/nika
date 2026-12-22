// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Where the run's secrets stand in one text, and the text with them masked: the rule the sink
//! applies to every text it scrubs, an event's fields and a returned value alike (a seat's
//! notices are folded first, `notices`).
//!
//! One rule, no order: every hit is found before any is masked; the hits are merged where they
//! overlap or touch, and each merged range becomes the marker once. A hit is an occurrence of a
//! secret, as written or JSON-escaped (`serde_json`'s escaping), overlapping ones included,
//! also when line feeds stand between any of its bytes. A line feed is the byte `\n`; where the
//! escaped form is sought it is also the escape `\n` (a backslash then `n`, never the second
//! half of an escaped backslash), as a field that carries JSON text holds a line break. The
//! secret without its own line feeds is sought in the text without its line feeds, so a
//! secret's own line feeds count the same way, and a secret of line feeds only adds no hit
//! there; each hit found so maps back to the original bytes from its first byte to its last,
//! the line feeds inside included.
//!
//! So a secret a seat said across two messages of a turn, which Nika sets on lines of their
//! own, is masked whole in the turn's whole text. The rule does not see a secret split between
//! two texts: the value of a task without `schema:` is the turn's last message, and the tail of
//! a secret begun in an earlier message stands there alone (what a frame records of that value is
//! judged with the turn's whole text, `tails`).
//!
//! A secret of at least eight bytes is also found percent-encoded, in another letter case and in
//! base64, line feeds between those characters included (`encoded`), but in a field that
//! identifies ([`mask_written`]). The rule sees no other rewriting (another encoding, another
//! writer's escapes, any other character between its bytes).
//!
//! The search across line feeds keeps the bound of the field: a secret whose own text without
//! line feeds is shorter than the shortest secret the field may hold is sought only as written,
//! in both its forms, as the bound judges the search as written by the secret's own length (a
//! secret of six line feeds and `ab` never masks `ab` in a field that carries no value).
//!
//! Cost: a text without a line feed is searched once per form, as before, and once more for a
//! form that has line feeds of its own; a text with line feeds is also copied once per view
//! without them (two at most: the plain one, and the one without escapes too), the positions of
//! its line feeds kept, and searched once more per form. Each secret's forms without line feeds
//! are made once, with the scrub set. A run of occurrences that overlap or touch is kept as one
//! range, so a secret that overlaps itself (`0000` in a text of `0`) costs one range per run,
//! not one per byte.

use std::borrow::Cow;
use std::ops::Range;

use super::REDACTED;
use super::encoded::Encoded;

/// The line feed in a text.
pub(super) const LINE_FEED: u8 = b'\n';

/// Hits in one text, as ranges of its bytes.
type Hits = Vec<Range<usize>>;

/// Every occurrence of `form` in `text`, overlapping ones included (each search starts one
/// character after the last occurrence found), as ranges: an occurrence that starts at or before
/// the end of the last range extends it, so their union is the same and a run of occurrences is
/// one range.
pub(super) fn occurrences(text: &str, form: &str) -> Vec<Range<usize>> {
    let mut found: Vec<Range<usize>> = Vec::new();
    let mut from = 0;
    while let Some(at) = text.get(from..).and_then(|rest| rest.find(form)) {
        let start = from + at;
        let end = start + form.len();
        match found.last_mut() {
            Some(last) if start <= last.end => last.end = end,
            _ => found.push(start..end),
        }
        from = start + text[start..].chars().next().map_or(1, char::len_utf8);
    }
    found
}

/// `text` with the union of `hits` masked: sorted, merged where they overlap or touch, and each
/// merged range replaced by [`REDACTED`], once.
pub(super) fn masked(text: &str, mut hits: Vec<Range<usize>>) -> String {
    hits.sort_by_key(|hit| hit.start);
    let mut union: Vec<Range<usize>> = Vec::new();
    for hit in hits {
        match union.last_mut() {
            Some(last) if hit.start <= last.end => last.end = last.end.max(hit.end),
            _ => union.push(hit),
        }
    }
    let mut masked = String::with_capacity(text.len());
    let mut copied = 0;
    for hit in union {
        masked.push_str(&text[copied..hit.start]);
        masked.push_str(REDACTED);
        copied = hit.end;
    }
    masked.push_str(&text[copied..]);
    masked
}

/// One run secret as the rule seeks it: as written and JSON-escaped, and each of those without
/// its line feeds, made once with the scrub set.
pub(super) struct Needle {
    /// The secret as written.
    pub(super) raw: String,
    /// The secret JSON-escaped (`serde_json`'s escaping).
    pub(super) escaped: String,
    /// `escaped` JSON-escaped again, when that is another text: the secret in a JSON text that
    /// another JSON text quotes.
    pub(super) twice: Option<String>,
    /// `raw` without the byte `\n`, and `escaped` without it nor the escape `\n`.
    pub(super) unbroken: [String; 2],
}

impl Needle {
    /// The secret `raw`, and `escaped`, its JSON escape.
    pub(super) fn new(raw: String, escaped: String) -> Self {
        let unbroken = [
            Unbroken::of(&raw, false).text.into_owned(),
            Unbroken::of(&escaped, true).text.into_owned(),
        ];
        let twice = Some(super::json_escaped(&escaped)).filter(|twice| *twice != escaped);
        Self {
            raw,
            escaped,
            twice,
            unbroken,
        }
    }
}

/// The run's secrets as the rule seeks them, made once with the scrub set.
#[derive(Default)]
pub(super) struct Needles {
    /// Each secret once, the longest first.
    pub(super) list: Vec<Needle>,
    /// The same secrets written in another form, off the run's future: its tables are wide.
    pub(super) encoded: Box<Encoded>,
}

impl Needles {
    /// The secrets of `list`.
    pub(super) fn new(list: Vec<Needle>) -> Self {
        let encoded = Box::new(Encoded::of(&list));
        Self { list, encoded }
    }
}

/// `text` with every hit of every needle masked (the module's rule); borrowed when there is
/// none. `shortest` is the shortest secret the field may hold: a shorter one is not sought, and
/// one whose own text without line feeds is shorter is sought only as written, in both its forms.
pub(super) fn mask<'t>(text: &'t str, needles: &Needles, shortest: usize) -> Cow<'t, str> {
    union_masked(text, find(text, needles, shortest))
}

/// [`mask`] for a field that identifies (a workflow, a task, a run, a hash): only the secrets as
/// written, never another form of one, which such a field spells by chance.
pub(super) fn mask_written<'t>(text: &'t str, needles: &Needles, shortest: usize) -> Cow<'t, str> {
    union_masked(text, sorted(text, needles, shortest).0)
}

/// `text` with `hits` masked, borrowed when there is none.
fn union_masked(text: &str, hits: Hits) -> Cow<'_, str> {
    if hits.is_empty() {
        Cow::Borrowed(text)
    } else {
        Cow::Owned(masked(text, hits))
    }
}

/// Every hit of every needle in `text` (the module's rule), as ranges of its bytes, before any
/// is masked: what [`mask`] masks, for a text whose rule adds hits of its own before the union
/// is masked once (a seat's image request, `image_requests`).
pub(super) fn find(text: &str, needles: &Needles, shortest: usize) -> Vec<Range<usize>> {
    let (mut hits, encoded) = sorted(text, needles, shortest);
    hits.extend(encoded);
    hits
}

/// The hits of [`find`] in two parts: the secrets as written, and those in another form.
fn sorted(text: &str, needles: &Needles, shortest: usize) -> (Hits, Hits) {
    let holds_feed = text.as_bytes().contains(&LINE_FEED);
    let holds_escape = text.contains("\\n");
    let mut views: [Option<Unbroken<'_>>; 2] = [None, None];
    let mut hits = Vec::new();
    let sought = (needles.list.iter()).filter(|needle| needle.raw.len() >= shortest);
    for needle in sought {
        let (raw, escaped) = (&needle.raw, &needle.escaped);
        hits.extend(occurrences(text, escaped));
        if raw != escaped {
            hits.extend(occurrences(text, raw));
        }
        if let Some(twice) = &needle.twice {
            hits.extend(occurrences(text, twice));
        }
        // The bound is the secret's own: its text without line feeds, as written.
        let [plain, _] = &needle.unbroken;
        let short = plain.len() < shortest;
        let forms = [(raw, false), (escaped, true)];
        for ((form, of_escaped), whole) in forms.into_iter().zip(&needle.unbroken) {
            // A needle JSON leaves as it is holds no backslash: without the escape in the text,
            // its escaped side is the search its raw side made.
            if of_escaped && raw == escaped && !holds_escape {
                continue;
            }
            let feed = holds_feed || (of_escaped && holds_escape);
            // Shorter than the field's bound, or nothing a search as written did not find (no
            // line feed on either side).
            if whole.is_empty() || short || (!feed && whole == form) {
                continue;
            }
            // Without the escape in the text, the view without it is the plain one.
            let side = usize::from(of_escaped && holds_escape);
            let Some(slot) = views.get_mut(side) else {
                continue;
            };
            let view = slot.get_or_insert_with(|| Unbroken::of(text, side == 1));
            let found = occurrences(&view.text, whole);
            hits.extend(found.iter().map(|hit| view.original(hit)));
        }
    }
    if needles.encoded.is_empty() {
        return (hits, Vec::new());
    }
    // The other forms are sought once, in the text without any of its line feeds.
    let side = usize::from(holds_escape);
    let encoded = match views.get_mut(side).filter(|_| holds_feed || holds_escape) {
        None => needles.encoded.find(text),
        Some(slot) => {
            let view = slot.get_or_insert_with(|| Unbroken::of(text, side == 1));
            let found = needles.encoded.find(&view.text);
            found.iter().map(|hit| view.original(hit)).collect()
        }
    };
    (hits, encoded)
}

/// Where the byte at `offset` of a text some bytes were taken out of stood before. `cuts` holds,
/// for each place bytes were taken out, in order: where the text without them goes on after it,
/// and how many bytes were taken out up to it, it included.
pub(super) fn origin(cuts: &[(usize, usize)], offset: usize) -> usize {
    let before = cuts.partition_point(|&(after, _)| after <= offset);
    let taken = (before.checked_sub(1)).and_then(|cut| cuts.get(cut));
    offset + taken.map_or(0, |&(_, taken)| taken)
}

/// A text without its line feeds, and where they stood.
pub(super) struct Unbroken<'t> {
    /// The text, each line feed taken out.
    pub(super) text: Cow<'t, str>,
    /// Where the line feeds stood, as [`origin`] reads them.
    cuts: Vec<(usize, usize)>,
}

impl<'t> Unbroken<'t> {
    /// `text` without the byte `\n`; with `escaped`, without the escape `\n` either, an escape
    /// pair otherwise kept whole (`\\n` is an escaped backslash, then `n`).
    pub(super) fn of(text: &'t str, escaped: bool) -> Self {
        let bytes = text.as_bytes();
        let (mut kept, mut cuts) = (String::new(), Vec::new());
        let (mut at, mut copied, mut taken) = (0, 0, 0);
        while let Some(&byte) = bytes.get(at) {
            let next = bytes.get(at + 1).copied();
            let width = match byte {
                LINE_FEED => 1,
                b'\\' if escaped && next == Some(b'n') => 2,
                b'\\' if escaped && next.is_some_and(|next| next != LINE_FEED) => {
                    at += 2;
                    continue;
                }
                _ => {
                    at += 1;
                    continue;
                }
            };
            // Each cut is at an ASCII byte, so both sides are character boundaries.
            kept.push_str(text.get(copied..at).unwrap_or_default());
            taken += width;
            cuts.push((kept.len(), taken));
            at += width;
            copied = at;
        }
        if cuts.is_empty() {
            return Self {
                text: Cow::Borrowed(text),
                cuts,
            };
        }
        kept.push_str(text.get(copied..).unwrap_or_default());
        Self {
            text: Cow::Owned(kept),
            cuts,
        }
    }

    /// The original bytes of `hit`, a range of the text without line feeds: from its first
    /// byte to its last, the line feeds between them included.
    pub(super) fn original(&self, hit: &Range<usize>) -> Range<usize> {
        origin(&self.cuts, hit.start)..origin(&self.cuts, hit.end.saturating_sub(1)) + 1
    }
}
