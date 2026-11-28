// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Every way the masking sweep of the run's sink (`nika-runtime-laws`,
//! `secret/notices/tests/sweep.rs`) writes a canary, inside a hook's text of two lines or more
//! that Claude Code labels line by line, its empty first and last lines too, and
//! claude-agent-acp trims and splits into a title and a description. `notice` gives the words
//! back as the hook wrote them: the label leaves every line but the title (or the description's
//! first line, under the adapter's fallback title or under a title that is only the label, from
//! a first line that held only a blank), also a line that is only the label without its blank,
//! as the trim leaves the last line, so the canary's parts are contiguous again, or whole in one
//! text. The byte bound may cut the description; the words before its marker are then the head
//! of the hook's text.

use nika_kernel::ai::harness::HarnessNotice;
use nika_kernel::ai::text::one_line;
use serde_json::json;

use super::read;

/// The label Claude Code puts before each line of a Stop hook's message.
const LABEL: &str = "Stop says: ";

/// claude-agent-acp's title for a warning whose first line is too long to be one.
const FALLBACK: &str = "Claude reported a warning";

/// A text of `len` characters cycling over `alphabet`, after `mark`.
fn cycled(mark: &str, alphabet: &[u8], len: usize) -> String {
    let mut text = String::from(mark);
    text.extend((0..len).map(|at| char::from(alphabet[at % alphabet.len()])));
    text
}

/// The sweep's canaries, as `canaries` in `nika-runtime-laws`' `secret/notices/tests/sweep.rs`
/// lists them (the crates share no test code): a canary added there is added here.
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

/// `text` as a JSON string holds it, without its quotes.
fn escaped(text: &str) -> String {
    let quoted = serde_json::to_string(text).expect("a JSON string");
    quoted[1..quoted.len() - 1].to_owned()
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

/// The sweep's ways of writing `marked`, each once: as given and JSON-escaped, each as is,
/// each blank a line break, a zero-width character after its first, middle and last character,
/// CRLF line ends.
fn written(marked: &str) -> Vec<String> {
    let mut ways: Vec<String> = Vec::new();
    for base in [marked.to_owned(), escaped(marked)] {
        let count = base.chars().count();
        let mut all = vec![base.clone(), base.replace(' ', "\n")];
        all.extend([0, count / 2, count - 1].map(|after| with_zero_width(&base, after)));
        all.push(base.replace('\n', "\r\n"));
        for way in all {
            if !ways.contains(&way) {
                ways.push(way);
            }
        }
    }
    ways
}

/// Whether JavaScript's `trim` removes `c`: white space and line ends, but U+0085, and U+FEFF.
fn trimmed_by_javascript(c: char) -> bool {
    (c.is_whitespace() && c != '\u{85}') || c == '\u{FEFF}'
}

/// claude-agent-acp's `splitNoticeText` of `text` (its markdown pass changes nothing here: no
/// canary holds a marker): the first line, trimmed at its end, is the title when it holds at
/// most 256 UTF-16 units, and the rest, trimmed, the description; otherwise the whole text,
/// trimmed, is the description under the fallback title.
fn split(text: &str) -> (String, Option<String>) {
    let trimmed = text.trim_matches(trimmed_by_javascript);
    let at = (trimmed.find('\n')).map_or(trimmed.len(), |at| {
        at - usize::from(trimmed[..at].ends_with('\r'))
    });
    let first = trimmed[..at].trim_end_matches(trimmed_by_javascript);
    if first.encode_utf16().count() > 256 {
        return (FALLBACK.to_owned(), Some(trimmed.to_owned()));
    }
    let rest = trimmed[at..].trim_matches(trimmed_by_javascript);
    (
        first.to_owned(),
        (!rest.is_empty()).then(|| rest.to_owned()),
    )
}

/// `text` as Claude Code shows a hook's message: each of its lines after the label.
fn labelled(text: &str) -> String {
    let lines: Vec<String> = (text.split('\n'))
        .map(|line| format!("{LABEL}{line}"))
        .collect();
    lines.join("\n")
}

/// Every way, in a hook's text whose first line holds its head, in one whose second line starts
/// it, in one that ends with a line break, in one whose last line holds only blanks and in one
/// whose first line holds only a blank, comes out of `notice` with the title unchanged and the
/// words of the hook's text as written once the label is off.
#[test]
fn every_canary_way_comes_back_contiguous_from_a_labelled_hook_text() {
    let mut cases = 0_usize;
    for marked in canaries() {
        for way in written(&marked) {
            for text in [
                format!("Login failed for {way}\nexit status 2"),
                format!("Key loaded:\n{way} exit 2"),
                format!("Login failed for {way}\n"),
                format!("Key loaded:\n{way}\n \t "),
                format!(" \n{way} exit 2"),
            ] {
                cases += 1;
                let (title, description) = split(&labelled(&text));
                let mut update = json!({"sessionUpdate": "notice", "severity": "warning",
                    "title": title});
                if let Some(description) = description {
                    update["description"] = json!(description);
                }
                let read = read(&update);
                assert!(read.title() == title, "the title changed, case {cases}");
                let description = read.description().unwrap_or_default();
                let words = if title == FALLBACK || title == LABEL.trim_end() {
                    description.strip_prefix(LABEL).map(str::to_owned)
                } else {
                    (title.strip_prefix(LABEL)).map(|head| format!("{head}\n{description}"))
                };
                let words = one_line(&words.expect("the label leads the words"));
                let hook = one_line(&text);
                if description.ends_with(HarnessNotice::MARKER) {
                    let body = words
                        .strip_suffix(HarnessNotice::MARKER)
                        .expect("the marker");
                    assert!(hook.starts_with(body), "a cut text, case {cases}");
                } else {
                    assert!(words == hook, "the words differ, case {cases}");
                }
            }
        }
    }
    assert_eq!(cases, 240, "the cases");
}
