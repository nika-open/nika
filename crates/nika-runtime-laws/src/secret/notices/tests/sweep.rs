// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! One oracle over many generated rows, one thread a canary. Each canary is drawn from an alphabet
//! the filler never uses; a second canary nested in it, or none, is a run secret beside it, in both
//! orders. The canary is written as given or JSON-escaped, each as is, wrapped at every blank, with
//! a zero-width character or with CRLF line ends. Each way is placed in the title and in the
//! description, before, across and after the shown cut and each byte bound, and split between them
//! at every line break of the way, each title of the split (across the shown cut, or cut by its
//! byte bound) with each description (the part alone, followed by filler, or cut by its byte
//! bound). In the record, every text the row held is still a string, and every character of it is
//! filler, a blank, `*` or the marker, but for fewer than [`HEAD_MIN`] bytes of a canary right
//! before a marker (the shown cut's marker too), and every line holds at most its bound. A split
//! canary's bytes in view, at the end of the title (or right before its marker) and before the
//! description's marker, count together when they start a form, where the sink's split range
//! starts: fewer than [`HEAD_MIN`] in all may stay, as the sink's rule allows; bytes that do not
//! start a form so are judged in their own text, as the rule judges them. Control rows come out as
//! their fold cut to its line, under every run: rows of filler, blanks and invisible characters;
//! two titles the byte bound cut past the shown cut, its marker out of view; and titles and
//! descriptions it cut after six bytes of filler, its marker in view. Near misses of the canary,
//! one byte away from it (its first byte, or the byte before or after one of its line breaks), in a
//! title, in a description and split at each line break, come out so under the canary alone (a
//! nested canary may hold the bytes a near miss keeps). A sink that masks everything, what comes
//! before a marker, or text that only looks like a canary, fails. A failure names its case by
//! indexes (a control row's way is `usize::MAX`).
//!
//! No filter drops a class but one. The ways, the parts and the fillers are deduplicated (an equal
//! string is the same case), an offset that would put a canary longer than the line wholly before
//! the cut is not one, and the bytes kept before a byte bound go up to the way's (or the part's)
//! length and the bound's room, which already put the whole of it before the bound; a split's title
//! cut by its byte bound ends with two zero-width characters after the part, so the bound cuts it
//! even when it keeps the whole part. The class left out: every split's description, cut or not,
//! starts with the part after the line break (filler the fold drops comes first when the byte bound
//! cuts it), as the adapter's trim leaves the rest of a text. A description with visible text
//! before that part is not generated: the sink's split hit looks for the second part at the
//! description's start, so such a secret is outside its promise. That text is a host's label the
//! wire reader left (one of the description's lines lacks it), or any other words.
//!
//! One test runs the canaries side by side, one thread a canary; [`CASES`] pins each one's number
//! of cases and [`TOTAL`] their sum, 64,106, which the test compares with the cases that ran.
//! Measured in debug, three runs each on a 12-core machine other builds were loading: the crate's
//! library tests in 20.7 to 29.0 s under `cargo test`, and this test in 19.9 to 20.2 s under
//! `cargo nextest run --lib`, as the push gate runs the library tests.

use nika_kernel::ai::harness::HarnessNotice;
use nika_kernel::ai::text::one_line;
use serde_json::Value;

use super::super::HEAD_MIN;
use super::{escaped, field_through_the_sink, row};

/// The only character of the filler besides the blank.
const FILLER: char = '~';

/// Each text of a row and the most characters its line shows.
const TEXTS: [(&str, usize); 2] = [
    ("title", HarnessNotice::SHOWN_TITLE_CHARS),
    ("description", HarnessNotice::SHOWN_DESCRIPTION_CHARS),
];

/// What follows the canary in a text: filler that runs every line past its cut.
const AFTER: &str = " ~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~";

/// The bytes of a canary kept before a byte bound's marker, besides its whole length and the
/// bound's whole room.
const KEPT: [usize; 8] = [0, 1, 2, 3, 4, 5, 13, 40];

/// A text of `len` characters cycling over `alphabet`, after `mark`.
fn cycled(mark: &str, alphabet: &[u8], len: usize) -> String {
    let mut text = String::from(mark);
    text.extend((0..len).map(|at| char::from(alphabet[at % alphabet.len()])));
    text
}

/// The canaries: three lines; a passphrase wrapped on two lines; a token longer than a title's
/// byte bound; a value whose first characters are not ASCII; words holding double quotes; and
/// two words, the first longer than a title's byte bound and the second longer than a
/// description's; and two words, the first under [`HEAD_MIN`] bytes. `nika-harness`'
/// `wire/notice/tests/labelled.rs` lists the same (the crates share no test code): a canary
/// added here is added there, and its number of cases to [`CASES`].
fn canaries() -> Vec<String> {
    let letters = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ";
    let digits = b"0123456789";
    vec![
        "KEYA-LINE-ONE\nKEYB-LINE-TWO\nKEYC-LINE-333".to_owned(),
        "CORRECT HORSE\nBATTERY STAPLE".to_owned(),
        cycled("TOK-", b"ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789", 5_000),
        "\u{c9}\u{3a9}\u{416}\u{6771}\u{4eac}-PASS-7788".to_owned(),
        "QUOTED \"CANARY\" VALUE-55".to_owned(),
        format!(
            "{} {}",
            cycled("BIGHEAD-", letters, 4_200),
            cycled("BIGTAIL-", digits, 17_000)
        ),
        "ABC DEFGHIJK-4455".to_owned(),
    ]
}

/// The byte ranges of the words of `text`, split at blanks.
fn words(text: &str) -> Vec<(usize, usize)> {
    let mut words = Vec::new();
    let mut start = None;
    for (at, c) in text.char_indices() {
        match (c.is_whitespace(), start) {
            (true, Some(from)) => {
                words.push((from, at));
                start = None;
            }
            (false, None) => start = Some(at),
            _ => {}
        }
    }
    words.extend(start.map(|from| (from, text.len())));
    words
}

/// Each string of `all` once, in order.
fn once(all: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut unique: Vec<String> = Vec::new();
    for one in all {
        if !unique.contains(&one) {
            unique.push(one);
        }
    }
    unique
}

/// The canaries nested in `marked`: its first line, its last line, its first two words, its
/// last two words and its first 12 bytes; each once, none of them `marked` itself.
fn nested_in(marked: &str) -> Vec<String> {
    let words = words(marked);
    let mut parts: Vec<&str> = (marked.lines().next().into_iter())
        .chain(marked.lines().last())
        .collect();
    if let [first, second, ..] = words[..] {
        parts.push(&marked[first.0..second.1]);
    }
    if let [.., last_but_one, last] = words[..] {
        parts.push(&marked[last_but_one.0..last.1]);
    }
    let mut end = marked.len().min(12);
    while !marked.is_char_boundary(end) {
        end -= 1;
    }
    parts.push(&marked[..end]);
    let parts = parts.into_iter().filter(|part| *part != marked);
    once(parts.map(str::to_owned))
}

/// `text` with a zero-width character after its character at `after`.
fn with_zero_width(text: &str, after: usize) -> String {
    let mut way = String::new();
    for (at, c) in text.chars().enumerate() {
        way.push(c);
        if at == after {
            way.push('\u{200B}');
        }
    }
    way
}

/// How `marked` is written in a text, each once: as given and JSON-escaped, each as is, each
/// blank a line break, a zero-width character after its first, its middle and its last
/// character, CRLF line ends.
fn written(marked: &str) -> Vec<String> {
    let mut ways = Vec::new();
    for base in [marked.to_owned(), escaped(marked)] {
        let count = base.chars().count();
        ways.push(base.clone());
        ways.push(base.replace(' ', "\n"));
        for after in [0, count / 2, count - 1] {
            ways.push(with_zero_width(&base, after));
        }
        ways.push(base.replace('\n', "\r\n"));
    }
    once(ways)
}

/// The filler lengths ahead of a folded part of `len` characters in a line of `max`: wholly
/// before the cut, across it and after it.
fn offsets(max: usize, len: usize) -> Vec<usize> {
    let mut offsets = vec![0, max / 2, max - 2, max - 1, max, max + 1, max + 2];
    if let Some(before) = max.checked_sub(len) {
        offsets.extend([before.saturating_sub(2), before.saturating_sub(1), before]);
        offsets.extend([before + 1, before + len / 2]);
    }
    offsets.sort_unstable();
    offsets.dedup();
    offsets
}

/// The bytes of a part of `len` bytes kept before the marker of a text bounded to `max_bytes`:
/// [`KEPT`], the whole part and the bound's whole room, never more than either.
fn kept_of(len: usize, max_bytes: usize) -> Vec<usize> {
    let room = max_bytes - HarnessNotice::MARKER.len_utf8();
    let mut kept: Vec<usize> = KEPT.into_iter().chain([len, room]).collect();
    kept.retain(|&kept| kept <= len.min(room));
    kept.sort_unstable();
    kept.dedup();
    kept
}

/// Filler ahead of a part so that `kept` bytes of it stay before the marker of a text bounded
/// to `max_bytes`, each once: invisible characters then up to two filler bytes, which the fold
/// keeps right before the part, and [`dropped_ahead`].
fn aheads_of_the_byte_bound(max_bytes: usize, kept: usize) -> Vec<String> {
    let ahead = max_bytes - HarnessNotice::MARKER.len_utf8() - kept;
    let visible = format!("{}{}", "\u{200B}".repeat(ahead / 3), "~".repeat(ahead % 3));
    once([visible, dropped_ahead(max_bytes, kept)])
}

/// Filler ahead of a part so that `kept` bytes of it stay before the marker of a text bounded
/// to `max_bytes`, all of it characters the fold drops, so that the folded text starts with the
/// part (U+200B takes three bytes, U+00AD two, and a control character one, dropped at the
/// start).
fn dropped_ahead(max_bytes: usize, kept: usize) -> String {
    let ahead = max_bytes - HarnessNotice::MARKER.len_utf8() - kept;
    let soft = match ahead % 3 {
        1 if ahead >= 4 => 2,
        2 => 1,
        _ => 0,
    };
    let zero_width = (ahead - 2 * soft) / 3;
    let control = ahead - 2 * soft - 3 * zero_width;
    format!(
        "{}{}{}",
        "\u{1}".repeat(control),
        "\u{AD}".repeat(soft),
        "\u{200B}".repeat(zero_width)
    )
}

/// The rows of `way` split at its line break `at`, as the adapter splits a text (the title
/// trimmed at its end, the description at both): every title (the part at every offset, and cut
/// by its byte bound after some bytes of it, or right after it) with every description (the
/// part alone, the part and filler, and cut by its byte bound after some bytes of the part,
/// with only filler the fold drops ahead of it, since the description starts with the part).
fn split_rows(way: &str, at: usize) -> Vec<Value> {
    let (head, tail) = (way[..at].trim_end(), way[at + 1..].trim_start());
    let head_len = one_line(head).chars().count();
    let shown = (offsets(HarnessNotice::SHOWN_TITLE_CHARS, head_len).into_iter())
        .map(|offset| format!("{}{head}", "~".repeat(offset)));
    // Two zero-width characters after the part put the title past its bound even when it keeps
    // the whole part: the bound then cuts it right after the part.
    let cut = (kept_of(head.len(), HarnessNotice::MAX_TITLE_BYTES).into_iter())
        .flat_map(|kept| aheads_of_the_byte_bound(HarnessNotice::MAX_TITLE_BYTES, kept))
        .map(|ahead| format!("{ahead}{head}\u{200B}\u{200B}"));
    let titles = shown.chain(cut);
    let cut = kept_of(tail.len(), HarnessNotice::MAX_DESCRIPTION_BYTES);
    let descriptions: Vec<String> = [tail.to_owned(), format!("{tail}{AFTER}")]
        .into_iter()
        .chain(cut.into_iter().map(|kept| {
            let ahead = dropped_ahead(HarnessNotice::MAX_DESCRIPTION_BYTES, kept);
            format!("{ahead}{tail}{AFTER}")
        }))
        .collect();
    titles
        .flat_map(|title| {
            (descriptions.iter()).map(move |description| row(&title, Some(description)))
        })
        .collect()
}

/// The rows of every placement of `way`: a title, a description, each at every offset and cut
/// by its byte bound after some bytes of the way, then a split at each of its line breaks.
fn rows_of(way: &str) -> Vec<Value> {
    let folded = one_line(way).chars().count();
    let mut rows = Vec::new();
    for offset in offsets(HarnessNotice::SHOWN_TITLE_CHARS, folded) {
        rows.push(row(&format!("{}{way}{AFTER}", "~".repeat(offset)), None));
    }
    for offset in offsets(HarnessNotice::SHOWN_DESCRIPTION_CHARS, folded) {
        let description = format!("{}{way}{AFTER}", "~".repeat(offset));
        rows.push(row("~~~~", Some(&description)));
    }
    for kept in kept_of(way.len(), HarnessNotice::MAX_TITLE_BYTES) {
        for ahead in aheads_of_the_byte_bound(HarnessNotice::MAX_TITLE_BYTES, kept) {
            rows.push(row(&format!("{ahead}{way}{AFTER}"), None));
        }
    }
    for kept in kept_of(way.len(), HarnessNotice::MAX_DESCRIPTION_BYTES) {
        for ahead in aheads_of_the_byte_bound(HarnessNotice::MAX_DESCRIPTION_BYTES, kept) {
            rows.push(row("~~~~", Some(&format!("{ahead}{way}{AFTER}"))));
        }
    }
    for (at, _) in way.match_indices('\n') {
        rows.extend(split_rows(way, at));
    }
    rows
}

/// A line as the oracle reads it: `None` when it shows more of a canary than allowed (a run
/// of canary bytes followed by filler, a blank or `*`, or a run of [`HEAD_MIN`] bytes or more
/// before a marker) or runs past its bound; else the canary run right before its last marker
/// and the run at its end.
fn runs(line: &str, max: usize) -> Option<(&str, &str)> {
    let (mut start, mut before_marker) = (0, "");
    for (at, c) in line.char_indices() {
        if c == HarnessNotice::MARKER {
            before_marker = &line[start..at];
            if before_marker.len() >= HEAD_MIN {
                return None;
            }
            start = at + c.len_utf8();
        } else if matches!(c, FILLER | ' ' | '*') {
            if start < at {
                return None;
            }
            start = at + c.len_utf8();
        }
    }
    (line.chars().count() <= max).then(|| (before_marker, &line[start..]))
}

/// The canary run a line starts with, when its first marker comes right after it.
fn lead(line: &str) -> Option<&str> {
    let lead = &line[..line.find(HarnessNotice::MARKER)?];
    (!lead.contains([FILLER, ' ', '*'])).then_some(lead)
}

/// Whether a title, read by [`runs`], shows too much of a canary with the description after
/// it. The title may end with canary bytes only as the first part of a split whose second part
/// the description shows before its marker (`part`, a blank and `lead` at the start of a form,
/// where the sink's split range always starts), fewer than [`HEAD_MIN`] of them in all; a
/// title cut right after such a part counts the same way. Bytes that do not start a form so
/// are judged in their own text.
fn shows_too_much(
    (title, (cut, end)): (&str, (&str, &str)),
    description: Option<&str>,
    forms: &[String],
) -> bool {
    let part = if end.is_empty() && title.ends_with(HarnessNotice::MARKER) {
        cut
    } else {
        end
    };
    let contiguous = |lead: &&str| {
        let joined = format!("{part} {lead}");
        !part.is_empty() && (forms.iter()).any(|form| form.starts_with(&joined))
    };
    match description.and_then(lead).filter(contiguous) {
        Some(lead) => part.len() + lead.len() >= HEAD_MIN,
        None => !end.is_empty(),
    }
}

/// Rows that hold no canary byte: filler and blanks, line breaks, a tab, a zero-width
/// character, texts past their shown cut, a title the byte bound cut past its shown cut (its
/// marker out of view), alone and with a description, and titles and descriptions the byte
/// bound cut after six bytes of filler, invisible characters (and up to two filler bytes)
/// ahead, so that its marker shows in the line: a sink that masks what comes before a marker
/// without a form's head there fails.
fn controls() -> Vec<Value> {
    let in_view = |max_bytes| aheads_of_the_byte_bound(max_bytes, 6).into_iter();
    let titles = in_view(HarnessNotice::MAX_TITLE_BYTES).map(|ahead| (ahead, false));
    let descriptions = in_view(HarnessNotice::MAX_DESCRIPTION_BYTES).map(|ahead| (ahead, true));
    let cut_in_view = titles.chain(descriptions).map(|(ahead, in_description)| {
        let text = format!("{ahead}~~~~~~{AFTER}");
        if in_description {
            row("~~~~", Some(&text))
        } else {
            row(&text, None)
        }
    });
    let mut rows = vec![
        row("~~~~", None),
        row("~ ~~ ~~~", Some("~~ ~")),
        row("~\u{200B}~\n~\t~", Some("~\r\n~ ~")),
        row(&"~".repeat(300), Some(&"~ ".repeat(700))),
        row(&"~".repeat(5_000), None),
        row(&"~".repeat(5_000), Some("~~ ~")),
    ];
    rows.extend(cut_in_view);
    rows
}

/// `text` with one byte changed: the character at byte `at` with the lowest bit of its code
/// point flipped, which changes the last byte of its UTF-8 form alone.
fn missed_at(text: &str, at: usize) -> String {
    let c = text[at..].chars().next().expect("a character");
    let near = char::from_u32(u32::from(c) ^ 1).expect("a character");
    format!("{}{near}{}", &text[..at], &text[at + c.len_utf8()..])
}

/// Near misses of `marked`, which no hit may touch under a run of `marked` alone: `marked` with
/// its first byte changed in a title and in a description, and split at each of its line breaks
/// with its first byte changed, the last byte before that break (the end of the title's part)
/// or the first byte after it.
fn near_misses(marked: &str) -> Vec<Value> {
    let first = missed_at(marked, 0);
    let mut rows = vec![
        row(&format!("{first}{AFTER}"), None),
        row("~~~~", Some(&format!("{first}{AFTER}"))),
    ];
    for (at, _) in marked.match_indices('\n') {
        let before = (marked[..at].char_indices().next_back()).map_or(0, |(char_at, _)| char_at);
        for near in [
            first.clone(),
            missed_at(marked, before),
            missed_at(marked, at + 1),
        ] {
            rows.push(row(
                near[..at].trim_end(),
                Some(near[at + 1..].trim_start()),
            ));
        }
    }
    rows
}

/// Whether the masked field differs from `placed` with each text folded and cut to its line.
fn differs_from_its_fold(field: &str, placed: &Value) -> bool {
    let mut expected = placed.clone();
    for (key, max) in TEXTS {
        if let Some(text) = placed.get(key).and_then(Value::as_str) {
            expected[key] = Value::String(HarnessNotice::shown(&one_line(text), max));
        }
    }
    serde_json::from_str::<Value>(field).ok() != Some(Value::Array(vec![expected]))
}

/// Whether the masked field fails the oracle for `placed`, the run's secrets folded into
/// `forms`: not a list of one row, a text the row held missing or not a string, a text that
/// shows a canary or runs past its bound, or a title that shows too much of a split canary with
/// its description ([`shows_too_much`]).
fn fails(field: &str, placed: &Value, forms: &[String]) -> bool {
    let Ok(Value::Array(rows)) = serde_json::from_str::<Value>(field) else {
        return true;
    };
    let [Value::Object(masked)] = &rows[..] else {
        return true;
    };
    let mut lines: [Option<(&str, (&str, &str))>; 2] = [None, None];
    for (slot, (key, max)) in lines.iter_mut().zip(TEXTS) {
        match (placed.get(key), masked.get(key)) {
            (None, None) => {}
            (Some(_), Some(Value::String(line))) => match runs(line, max) {
                Some(read) => *slot = Some((line.as_str(), read)),
                None => return true,
            },
            _ => return true,
        }
    }
    let [title, description] = lines;
    if description.is_some_and(|(_, (_, end))| !end.is_empty()) {
        return true;
    }
    title.is_some_and(|title| shows_too_much(title, description.map(|(line, _)| line), forms))
}

/// Each secret of `resolved` folded, as written and JSON-escaped.
fn forms_of(resolved: &[(&str, &str)]) -> Vec<String> {
    (resolved.iter())
        .flat_map(|(_, value)| [one_line(value), one_line(&escaped(value))])
        .collect()
}

/// The cases of each canary's sweep, in the order of [`canaries`], and their total.
const CASES: [usize; 7] = [30_467, 19_892, 524, 608, 10_082, 1_292, 1_241];

/// All the cases of the sweep: the sum of [`CASES`].
const TOTAL: usize = 64_106;

const _: () = {
    let (mut at, mut sum) = (0, 0);
    while at < CASES.len() {
        sum += CASES[at];
        at += 1;
    }
    assert!(sum == TOTAL, "the sweep's size");
};

/// The runs of `marked`: alone, then beside each canary nested in it, in both orders.
fn runs_of<'a>(marked: &'a str, nested: &'a [String]) -> Vec<Vec<(&'a str, &'a str)>> {
    let mut runs = vec![vec![("a", marked)]];
    for part in nested {
        runs.push(vec![("a", marked), ("b", part.as_str())]);
        runs.push(vec![("a", part.as_str()), ("b", marked)]);
    }
    runs
}

/// Every case of the sweep of the canary at `canary_i` holds the oracle: each way in every
/// placement under each run, the control rows under each run, and the near misses under the
/// canary alone. Their number, which it returns, is the canary's in [`CASES`].
fn sweep(canary_i: usize) -> usize {
    let marked = &canaries()[canary_i];
    let nested = nested_in(marked);
    let runs = runs_of(marked, &nested);
    let forms: Vec<Vec<String>> = runs.iter().map(|run| forms_of(run)).collect();
    let through = |resolved: &[(&str, &str)], placed: &Value| {
        field_through_the_sink(resolved, Value::Array(vec![placed.clone()]).to_string()).1
    };
    let mut cases = 0_usize;
    let mut failed: Vec<(usize, usize, usize, usize)> = Vec::new();
    for (way_i, way) in written(marked).iter().enumerate() {
        for (row_i, placed) in rows_of(way).iter().enumerate() {
            for (run_i, resolved) in runs.iter().enumerate() {
                cases += 1;
                if fails(&through(resolved, placed), placed, &forms[run_i]) {
                    failed.push((run_i, way_i, row_i, cases));
                }
            }
        }
    }
    let alone = &runs[..1];
    let controls = (controls().into_iter().map(|row| (row, &runs[..])))
        .chain(near_misses(marked).into_iter().map(|row| (row, alone)));
    for (row_i, (placed, runs)) in controls.enumerate() {
        for (run_i, resolved) in runs.iter().enumerate() {
            cases += 1;
            if differs_from_its_fold(&through(resolved, &placed), &placed) {
                failed.push((run_i, usize::MAX, row_i, cases));
            }
        }
    }
    assert!(
        failed.is_empty(),
        "{} of {cases} cases fail; the first (run, way, row, case): {:?}",
        failed.len(),
        failed.first()
    );
    assert_eq!(cases, CASES[canary_i], "the canary's cases");
    cases
}

/// Every canary's sweep holds the oracle, one thread a canary, and together they run
/// [`TOTAL`] cases: a canary added to [`canaries`] without its number in [`CASES`], or a
/// sweep that does not run, fails here. A failing sweep is named by its canary's index (its
/// thread's name), its own message printed by its thread.
#[test]
fn the_sweep_holds_for_every_canary() {
    assert_eq!(
        canaries().len(),
        CASES.len(),
        "a number in CASES for each canary"
    );
    let ran: Vec<(usize, Option<usize>)> = std::thread::scope(|scope| {
        let threads: Vec<_> = (0..CASES.len())
            .map(|canary_i| {
                let thread = std::thread::Builder::new().name(format!("canary {canary_i}"));
                let sweeping = thread.spawn_scoped(scope, move || sweep(canary_i));
                (canary_i, sweeping.expect("a thread"))
            })
            .collect();
        (threads.into_iter())
            .map(|(canary_i, sweeping)| (canary_i, sweeping.join().ok()))
            .collect()
    });
    let failed: Vec<usize> = (ran.iter())
        .filter(|(_, cases)| cases.is_none())
        .map(|(canary_i, _)| *canary_i)
        .collect();
    assert!(
        failed.is_empty(),
        "the sweep fails for the canaries {failed:?}"
    );
    let cases: usize = ran.iter().filter_map(|(_, cases)| *cases).sum();
    assert_eq!(cases, TOTAL, "the cases that ran");
}
