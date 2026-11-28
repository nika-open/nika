// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A seat's notices on a terminal frame (`seat_notices`, the words its harness sent apart from
//! its answer): a JSON array of rows `{attempt, [iteration], severity, title, [description]}`
//! whose texts reach the sink as the wire reader read them, line breaks included, each bounded in
//! bytes by the kernel. The reader keeps them as received but for one thing: when every line of the
//! description that is not blank starts with the title's label, `<name> says: `, the name 1 to 80
//! UTF-16 units without a colon (or with the description's first line's when the title has none,
//! that line keeping it), also a line that is only the label without its blank (an empty last line
//! the adapter trimmed), the label comes off those lines, whatever seat sent the notice. Claude
//! Code puts such a label before every line of a hook's message, so a secret on several lines of a
//! hook's message is seen as written. The sink writes back only rows it understands: a row with
//! another key, or with one of these of another shape, withholds the field whole.
//!
//! The sink masks every run secret, as written or JSON-escaped (`serde_json`'s escaping), wherever
//! it appears in a notice's words once they are put on one line, whole, also when one secret holds
//! or overlaps another; a secret split between the title and the description at one of its blanks
//! or line breaks (claude-agent-acp puts a text's first line in the title and the rest in the
//! description, each trimmed); and the head, from [`HEAD_MIN`] bytes, of a secret the byte bound
//! cut. A text the byte bound cut is a folded text that ends with the marker `…`, so a text the
//! seat ended with its own `…` counts as cut. It does not see a shorter head at that cut, a secret
//! an adapter rewrote (encoded, its markdown markers removed as claude-agent-acp's plain-text pass
//! does, wrapped inside a word), a secret another writer escaped (`\u00e9` for `é`, an escaped `<`,
//! `>`, `&` or `/`), a secret escaped twice, a secret whose own lines each start with such a label
//! (from any seat), or a secret spread over two notices.
//!
//! One rule makes a row's lines: fold, find every hit, mask their union once, cut.
//!
//! 1. Each text is folded onto one line ([`one_line`]), whole, before anything else.
//! 2. The hits, byte ranges of the folded texts, are all found before any is masked. A form is a
//!    secret folded, as written and JSON-escaped (the shape a JSON text inside a notice holds it
//!    in). A secret that occurs in the received text occurs folded in the folded text, so a form
//!    as written before the fold is not needed. The hits are:
//!    - every occurrence of every form, overlapping ones included;
//!    - before the marker of a text the byte bound cut, the longest tail that is a head of a
//!      form, from [`HEAD_MIN`] bytes;
//!    - in a row with both texts, a form split at one of its blanks (a line break of the secret
//!      is a blank once folded): the title, without its marker when the byte bound cut it, ends
//!      with the part before the blank (or the byte bound cut the title, whose true end is then
//!      unknown), and the description starts with the part after it (or the byte bound cut the
//!      description inside that part, with [`HEAD_MIN`] bytes of the form or more in view).
//! 3. The hits are sorted and merged where they overlap or touch; each merged range becomes `***`,
//!    once.
//! 4. The masked text is cut to its line's characters ([`HarnessNotice::shown`]). A cut of a
//!    masked text shows nothing the text did not, so nothing is masked after it, and no line
//!    runs past its bound.
//!
//! The forms are folded once, when the sink is built. A row costs, for each form, its
//! occurrences in each text and the scan before a marker (at worst a text's bytes times the
//! form's, the texts bounded by the kernel: 16 KiB a description), and for each of its blanks
//! one comparison on the title's side and up to two on the description's, each bounded by the
//! text.

use std::ops::Range;

use nika_kernel::ai::harness::{HarnessNotice, NoticeSeverity};
use nika_kernel::ai::text::one_line;
use serde_json::{Map, Value};

use super::{REDACTED, RedactingSink};

/// The fewest bytes of a secret's head that the end of a cut text is masked for.
pub(super) const HEAD_MIN: usize = 4;

/// Each text of a notice row and the most characters its line shows.
const LINES: [(&str, usize); 2] = [
    ("title", HarnessNotice::SHOWN_TITLE_CHARS),
    ("description", HarnessNotice::SHOWN_DESCRIPTION_CHARS),
];

/// The folded forms of the run's secrets, each as written and JSON-escaped: never empty (a
/// secret of blanks only folds to nothing), each once.
pub(super) fn forms_of(needles: &[(String, String)]) -> Vec<String> {
    let mut forms: Vec<String> = Vec::new();
    for (raw, escaped) in needles {
        for form in [one_line(raw), one_line(escaped)] {
            if !form.is_empty() && !forms.contains(&form) {
                forms.push(form);
            }
        }
    }
    forms
}

/// Whether a row may hold `key` with `value`: its texts as strings, its severity as one of the
/// kernel's words, its attempt and its item's index as unsigned numbers.
fn understood(key: &str, value: &Value) -> bool {
    match key {
        "title" | "description" => value.is_string(),
        "severity" => {
            (value.as_str()).is_some_and(|word| NoticeSeverity::parse(word).as_str() == word)
        }
        "attempt" | "iteration" => value.is_u64(),
        _ => false,
    }
}

/// Every occurrence of `form` in `text`, overlapping ones included: each search starts one
/// character after the last occurrence found.
fn occurrences(text: &str, form: &str) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    let mut from = 0;
    while let Some(at) = text.get(from..).and_then(|rest| rest.find(form)) {
        let start = from + at;
        found.push(start..start + form.len());
        from = start + text[start..].chars().next().map_or(1, char::len_utf8);
    }
    found
}

/// Where the longest tail of `body` that is a head of `form` starts, from [`HEAD_MIN`] bytes.
fn head_start(body: &str, form: &str) -> Option<usize> {
    let first = form.as_bytes().first()?;
    let last = body.len().checked_sub(HEAD_MIN)?;
    let from = body.len().saturating_sub(form.len());
    (from..=last)
        .filter(|&at| body.as_bytes().get(at) == Some(first) && body.is_char_boundary(at))
        .find(|&at| form.starts_with(&body[at..]))
}

/// `text` with the union of `hits` masked: sorted, merged where they overlap or touch, and each
/// merged range replaced by [`REDACTED`], once.
fn masked(text: &str, mut hits: Vec<Range<usize>>) -> String {
    hits.sort_by_key(|hit| hit.start);
    let mut union: Vec<Range<usize>> = Vec::with_capacity(hits.len());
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

impl RedactingSink<'_> {
    /// `seat_notices` with every title and description made the line it shows, masked, or `None`
    /// when every line already is; a field of another shape, or a row the sink does not
    /// understand, is withheld whole.
    pub(super) fn seat_notices(&self, text: &str) -> Option<String> {
        let withheld = || Some(REDACTED.to_owned());
        let Ok(mut rows) = serde_json::from_str::<Vec<Value>>(text) else {
            return withheld();
        };
        let mut changed = false;
        for row in &mut rows {
            let Some(row) = (row.as_object_mut())
                .filter(|row| row.iter().all(|(key, value)| understood(key, value)))
            else {
                return withheld();
            };
            changed |= self.notice_lines(row);
        }
        if changed {
            serde_json::to_string(&rows).ok().or_else(withheld)
        } else {
            None
        }
    }

    /// One row's texts folded, masked at the union of their hits and cut to their lines; whether
    /// a line differs from the text received.
    fn notice_lines(&self, row: &mut Map<String, Value>) -> bool {
        let folded = LINES.map(|(key, _)| row.get(key).and_then(Value::as_str).map(one_line));
        let mut hits: [Vec<Range<usize>>; 2] = Default::default();
        for (hits, text) in hits.iter_mut().zip(&folded) {
            if let Some(text) = text {
                hits.extend(self.whole_hits(text));
                hits.extend(self.cut_head_hit(text));
            }
        }
        if let [Some(title), Some(description)] = &folded {
            let (in_title, in_description) = self.split_hits(title, description);
            hits[0].extend(in_title);
            hits[1].extend(in_description);
        }
        let mut changed = false;
        for ((text, hits), (key, max)) in folded.into_iter().zip(hits).zip(LINES) {
            let Some(text) = text else { continue };
            let line = HarnessNotice::shown(&masked(&text, hits), max);
            if row.get(key).and_then(Value::as_str) != Some(line.as_str()) {
                row.insert(key.to_owned(), Value::String(line));
                changed = true;
            }
        }
        changed
    }

    /// Every occurrence of every form in a folded text.
    fn whole_hits(&self, text: &str) -> Vec<Range<usize>> {
        (self.forms.iter())
            .flat_map(|form| occurrences(text, form))
            .collect()
    }

    /// Before the marker of a folded text a cut ended, the longest tail that is a head of a
    /// form, from [`HEAD_MIN`] bytes.
    fn cut_head_hit(&self, text: &str) -> Option<Range<usize>> {
        let body = text.strip_suffix(HarnessNotice::MARKER)?;
        let start = (self.forms.iter())
            .filter_map(|form| head_start(body, form))
            .min()?;
        Some(start..body.len())
    }

    /// The hits of each form split between the folded title and the folded description at one
    /// of its blanks. The title side holds when the title, without its marker when the byte
    /// bound cut it, ends with the part before the blank (that range is a hit), or when the
    /// byte bound cut the title (its true end is unknown); the description side holds when the
    /// description starts with the part after it, or when the byte bound cut the description,
    /// its whole body is a head of that part, and the form's bytes in view (the body's, and the
    /// title's part when the title ends with it) are [`HEAD_MIN`] or more. When both hold, the
    /// parts found are hits; an empty one is none.
    fn split_hits(&self, title: &str, description: &str) -> (Vec<Range<usize>>, Vec<Range<usize>>) {
        let title_body = title.strip_suffix(HarnessNotice::MARKER);
        let title_cut = title_body.is_some();
        let title_body = title_body.unwrap_or(title);
        let cut_body = description.strip_suffix(HarnessNotice::MARKER);
        let mut hits = (Vec::new(), Vec::new());
        for form in &self.forms {
            // A form never starts or ends with a blank and never holds two in a row: both
            // parts of a split at one of its blanks hold something.
            for (at, _) in form.match_indices(' ') {
                let (head, tail) = (&form[..at], &form[at + 1..]);
                let in_title = (title_body.ends_with(head))
                    .then(|| title_body.len() - head.len()..title_body.len());
                if in_title.is_none() && !title_cut {
                    continue;
                }
                let in_view = |body: &str| body.len() + in_title.as_ref().map_or(0, |_| head.len());
                let in_description = if description.starts_with(tail) {
                    Some(0..tail.len())
                } else {
                    (cut_body.filter(|body| tail.starts_with(body) && in_view(body) >= HEAD_MIN))
                        .map(|body| 0..body.len())
                };
                if let Some(range) = in_description {
                    hits.0.extend(in_title);
                    hits.1.extend(Some(range).filter(|range| !range.is_empty()));
                }
            }
        }
        hits
    }
}

#[cfg(test)]
mod tests;
