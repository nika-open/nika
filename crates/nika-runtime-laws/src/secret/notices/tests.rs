// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The sink on a seat's notices: every assertion that a canary is gone comes before the exact
//! field, so a failing run names what leaked without printing it.

#![allow(clippy::expect_used)] // REASON: test fixtures

use nika_kernel::ai::harness::{HarnessNotice, NoticeSeverity};
use serde_json::{Value, json};

/// A canary long enough to be masked in every field.
const CANARY: &str = "sk-live-7c3a9e1f5b2d";

/// A key block's first two lines: the adapter splits such a text at its first line break.
const SPLIT_CANARY: &str = "-----BEGIN CANARY KEY-----\nMIIEvQIBADANBgkqhkiG9w0BAQEFAASCcanary";

/// A two-line canary with CRLF line ends.
const CRLF_CANARY: &str = "crlf-canary-line-one\r\ncrlf-canary-line-two";

/// A two-line canary whose first line ends with spaces.
const SPACED_CANARY: &str = "spaced-canary-one   \nspaced-canary-two";

/// A three-line canary.
const THREE_LINE_CANARY: &str = "three-canary-one\nthree-canary-two\nthree-canary-three";

/// A canary of words that a text may wrap at a line break.
const WRAPPED_CANARY: &str = "correct horse battery staple";

/// A canary that holds a line break.
const LINE_CANARY: &str = "pem-line-one\npem-line-two";

/// A canary shorter than the bound under which only the payload fields are masked.
const SHORT_CANARY: &str = "zq7K";

/// A file's content: it ends with a line break, which the adapter trims.
const FILE_CANARY: &str = "file-canary-one\nfile-canary-two\n";

/// A one-line file's content, its line break included.
const TOKEN_LINE_CANARY: &str = "token-canary-value\n";

/// A value made of blanks only: folded, it is empty.
const BLANK_CANARY: &str = " \n\t ";

/// A two-line canary, each of whose lines is also another canary in the tests that pair them.
const PAIR_CANARY: &str = "hunter2-key-part1\npart2-xyz-9876";

/// A two-line canary whose first line ends with U+FEFF, which the adapter's `trimEnd` strips.
const FEFF_CANARY: &str = "feff-canary-one\u{FEFF}\nfeff-canary-two";

/// A two-line canary of four words, which a text may break at a blank instead of its line break.
const BROKEN_CANARY: &str = "amber falcon\ncobalt dune";

/// A canary that holds a double quote: JSON text holds it escaped.
const QUOTE_CANARY: &str = "tok\"en-canary-77";

/// A canary of words that holds double quotes.
const QUOTED_WORDS_CANARY: &str = "the \"amber key\" turns";

/// A canary of two words: a description may hold a few bytes of its second.
const TWO_WORD_CANARY: &str = "zebra-canary-head quagga-canary-tail";

/// A canary of two words, the first under 4 bytes.
const SHORT_HEAD_CANARY: &str = "abc defghijk";

/// A canary of `len` ASCII bytes, `mark` then the alphabet over and over.
fn long_canary(mark: &str, len: usize) -> String {
    let letters = b"abcdefghijklmnopqrstuvwxyz";
    let mut canary = String::from(mark);
    while canary.len() < len {
        canary.push(char::from(letters[canary.len() % letters.len()]));
    }
    canary
}

/// One notice row as the runtime records it: its texts through the kernel's byte bounds.
fn row(title: &str, description: Option<&str>) -> Value {
    let mut notice = HarnessNotice::new(NoticeSeverity::Warning, title).expect("a notice");
    if let Some(description) = description {
        notice = notice.with_description(description);
    }
    let mut row = json!({"severity": "warning", "title": notice.title()});
    if let Some(description) = notice.description() {
        row["description"] = Value::from(description);
    }
    row
}

/// `field` as a terminal frame's `seat_notices` through the run's sink, with `resolved` as the
/// run's secrets: the frame's journal line, and its `seat_notices` as the lanes receive it.
fn field_through_the_sink(resolved: &[(&str, &str)], field: String) -> (String, String) {
    use crate::stamp::EventSink as _;
    use nika_types::resource::{KeyValue, Value as Field};
    let resolved = (resolved.iter())
        .map(|(name, value)| ((*name).to_owned(), Value::String((*value).to_owned())))
        .collect();
    let event = nika_event::Event::new(
        nika_types::id::EventId::new(uuid::Uuid::nil()),
        nika_types::timestamp::Timestamp::from_unix_ms(0),
        nika_event::EventKind::TaskCompleted,
    )
    .with_field(KeyValue::new("task", Field::String("ask".to_owned())))
    .with_field(KeyValue::new("seat_notice_count", Field::Int(1)))
    .with_field(KeyValue::new("seat_notices", Field::String(field)));
    let mut inner = crate::VecSink::new();
    super::super::RedactingSink::new(&mut inner, &resolved).emit(event);
    let event = inner.into_events().pop().expect("the frame");
    let shown = event
        .str_field("seat_notices")
        .expect("seat_notices")
        .to_owned();
    (serde_json::to_string(&event).expect("line"), shown)
}

/// `rows` through the run's sink: the frame's journal line, and its `seat_notices` read back.
fn through_the_sink(resolved: &[(&str, &str)], rows: &[Value]) -> (String, Value) {
    let field = Value::Array(rows.to_vec()).to_string();
    let (line, shown) = field_through_the_sink(resolved, field);
    (line, serde_json::from_str(&shown).expect("JSON"))
}

/// `text` as a JSON string holds it, without its quotes.
fn escaped(text: &str) -> String {
    let quoted = serde_json::to_string(text).expect("a JSON string");
    (quoted.strip_prefix('"'))
        .and_then(|inner| inner.strip_suffix('"'))
        .unwrap_or(&quoted)
        .to_owned()
}

/// Whether the journal line holds any line of `canary`, trimmed, as the line would hold it:
/// JSON-escaped twice (the field's JSON text is a string of the line) when the notice held it
/// as written, three times when the notice held it JSON-escaped; and as written or escaped
/// once, which the line would hold too when escaping leaves the part as it is.
fn holds_a_line_of(line: &str, canary: &str) -> bool {
    (canary.lines())
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .any(|part| {
            let mut forms = vec![part.to_owned()];
            for _ in 0..3 {
                let next = escaped(forms.last().expect("a form"));
                forms.push(next);
            }
            forms.iter().any(|form| line.contains(form.as_str()))
        })
}

/// The adapter's shape: the title is the canary's first line, the description the rest.
#[test]
fn a_canary_split_into_a_title_and_a_description_is_masked_in_both() {
    let (head, tail) = SPLIT_CANARY.split_once('\n').expect("two lines");
    let (line, shown) = through_the_sink(&[("pem", SPLIT_CANARY)], &[row(head, Some(tail))]);
    assert!(
        !holds_a_line_of(&line, SPLIT_CANARY),
        "a part of the split canary rides the line"
    );
    assert_eq!(
        shown,
        json!([{"severity": "warning", "title": "***", "description": "***"}])
    );
}

/// Words before the head in the title and after the tail in the description stay.
#[test]
fn a_split_canary_is_masked_between_the_words_around_it() {
    let (head, tail) = SPLIT_CANARY.split_once('\n').expect("two lines");
    let (line, shown) = through_the_sink(
        &[("pem", SPLIT_CANARY)],
        &[row(
            &format!("Hook printed {head}"),
            Some(&format!("{tail} and exited 2")),
        )],
    );
    assert!(
        !holds_a_line_of(&line, SPLIT_CANARY),
        "a part of the split canary rides the line"
    );
    assert_eq!(
        shown,
        json!([{"severity": "warning", "title": "Hook printed ***",
            "description": "*** and exited 2"}])
    );
}

/// CRLF line ends, and a first line that ends with spaces the adapter trimmed.
#[test]
fn a_split_canary_with_crlf_or_trailing_spaces_is_masked() {
    let (line, shown) = through_the_sink(
        &[("crlf", CRLF_CANARY), ("spaced", SPACED_CANARY)],
        &[
            row("crlf-canary-line-one", Some("crlf-canary-line-two")),
            row("Hook: spaced-canary-one", Some("spaced-canary-two")),
        ],
    );
    assert!(
        !holds_a_line_of(&line, CRLF_CANARY),
        "a part of the CRLF canary rides the line"
    );
    assert!(
        !holds_a_line_of(&line, SPACED_CANARY),
        "a part of the spaced canary rides the line"
    );
    assert_eq!(
        shown,
        json!([
            {"severity": "warning", "title": "***", "description": "***"},
            {"severity": "warning", "title": "Hook: ***", "description": "***"}
        ])
    );
}

/// A three-line canary split at its first break: the description still holds a break.
#[test]
fn a_three_line_canary_split_at_its_first_break_is_masked() {
    let (head, tail) = THREE_LINE_CANARY.split_once('\n').expect("three lines");
    let (line, shown) = through_the_sink(&[("pem", THREE_LINE_CANARY)], &[row(head, Some(tail))]);
    assert!(
        !holds_a_line_of(&line, THREE_LINE_CANARY),
        "a line of the canary rides the line"
    );
    assert_eq!(
        shown,
        json!([{"severity": "warning", "title": "***", "description": "***"}])
    );
}

/// A title that ends with the head while the description does not start with the rest: nothing
/// is masked.
#[test]
fn a_title_and_a_description_that_only_look_split_are_kept() {
    let (head, _) = SPLIT_CANARY.split_once('\n').expect("two lines");
    let title = format!("Hook printed {head}");
    let (_, shown) = through_the_sink(
        &[("pem", SPLIT_CANARY)],
        &[row(&title, Some("nothing else was printed"))],
    );
    assert_eq!(
        shown,
        json!([{"severity": "warning", "title": title,
            "description": "nothing else was printed"}])
    );
}

/// A zero-width character inside a canary: the fold drops it, and the folded canary is masked.
#[test]
fn a_canary_the_fold_rebuilds_from_a_zero_width_split_is_masked() {
    let (line, shown) = through_the_sink(
        &[("tok", CANARY)],
        &[row("token sk-live-\u{200B}7c3a9e1f5b2d end", None)],
    );
    assert!(
        !line.contains("7c3a9e1f5b2d"),
        "the rebuilt canary rides the line"
    );
    assert_eq!(
        shown,
        json!([{"severity": "warning", "title": "token *** end"}])
    );
}

/// A canary of words wrapped on two lines: folded, the words are the canary.
#[test]
fn a_wrapped_canary_is_masked_once_folded() {
    let (line, shown) = through_the_sink(
        &[("phrase", WRAPPED_CANARY)],
        &[row(
            "Hook failed",
            Some("the phrase correct horse\nbattery staple was typed"),
        )],
    );
    assert!(
        !line.contains("battery staple"),
        "the rebuilt canary rides the line"
    );
    assert_eq!(
        shown,
        json!([{"severity": "warning", "title": "Hook failed",
            "description": "the phrase *** was typed"}])
    );
}

/// A canary whose line break the adapter already turned into a space: its folded form masks it.
#[test]
fn a_canary_whose_break_became_a_space_is_masked() {
    let (line, shown) = through_the_sink(
        &[("pem", LINE_CANARY)],
        &[row("Key read", Some("read pem-line-one pem-line-two then"))],
    );
    assert!(!line.contains("pem-line-two"), "the canary rides the line");
    assert_eq!(
        shown,
        json!([{"severity": "warning", "title": "Key read", "description": "read *** then"}])
    );
}

/// A canary that ends with a line break, whole in a description and alone in a title the
/// adapter trimmed: the canary as written misses it, its folded form masks it.
#[test]
fn a_canary_ending_with_a_line_break_is_masked_once_trimmed() {
    let (line, shown) = through_the_sink(
        &[("file", FILE_CANARY), ("token", TOKEN_LINE_CANARY)],
        &[
            row("Hook output", Some(FILE_CANARY.trim())),
            row(TOKEN_LINE_CANARY.trim(), None),
        ],
    );
    assert!(
        !line.contains("file-canary-two"),
        "the file canary rides the line"
    );
    assert!(
        !line.contains("token-canary-value"),
        "the token canary rides the line"
    );
    assert_eq!(
        shown,
        json!([
            {"severity": "warning", "title": "Hook output", "description": "***"},
            {"severity": "warning", "title": "***"}
        ])
    );
}

/// A run secret of blanks only, folded, is empty: it masks nothing more, and the real canary
/// beside it is still masked.
#[test]
fn a_blank_canary_destroys_nothing_and_the_real_one_is_masked() {
    let (line, shown) = through_the_sink(
        &[("blank", BLANK_CANARY), ("tok", CANARY)],
        &[row(
            &format!("Key read {CANARY}"),
            Some("two  words\tand\nmore"),
        )],
    );
    assert!(!line.contains(CANARY), "the canary rides the line");
    assert_eq!(
        shown,
        json!([{"severity": "warning", "title": "Key read ***",
            "description": "two words and more"}])
    );
}

/// A 256-byte canary sixteen times and one more character in a title. The byte bound keeps
/// fifteen whole and the head of the sixteenth: one run of hits, masked once.
#[test]
fn the_head_of_a_canary_the_byte_bound_cut_is_masked() {
    let canary = long_canary("repeat-canary-", 256);
    let title = format!("{}x", canary.repeat(16));
    let (line, shown) = through_the_sink(&[("long", canary.as_str())], &[row(&title, None)]);
    assert!(
        !line.contains("repeat-canary"),
        "a head of the long canary rides the line"
    );
    assert_eq!(
        shown,
        json!([{"severity": "warning", "title": "***\u{2026}"}])
    );
}

/// A canary longer than the byte bound at the head of a title, then of a description.
#[test]
fn a_canary_longer_than_the_byte_bound_shows_none_of_its_head() {
    let title_canary = long_canary("title-canary-", 5_000);
    let description_canary = long_canary("description-canary-", 20_000);
    let (line, shown) = through_the_sink(
        &[
            ("title", title_canary.as_str()),
            ("description", description_canary.as_str()),
        ],
        &[row(
            &format!("{title_canary} tail"),
            Some(&format!("lead {description_canary}")),
        )],
    );
    assert!(
        !line.contains("-canary-"),
        "a head of a long canary rides the line"
    );
    assert_eq!(
        shown,
        json!([{"severity": "warning", "title": "***\u{2026}",
            "description": "lead ***\u{2026}"}])
    );
}

/// A canary that begins a longer one the byte bound cut: the shorter whole and the longer's head
/// are both hits, found before either is masked, and masked as one.
#[test]
fn a_canary_that_begins_a_longer_cut_one_leaves_none_of_it() {
    let shorter = long_canary("nested-canary-", 5_000);
    let longer = long_canary("nested-canary-", 20_000);
    let (line, shown) = through_the_sink(
        &[("short", shorter.as_str()), ("long", longer.as_str())],
        &[row("Hook printed a key", Some(&format!("lead {longer}")))],
    );
    assert!(
        !line.contains(&longer[5_000..5_100]),
        "a part of the longer canary rides the line"
    );
    assert_eq!(
        shown,
        json!([{"severity": "warning", "title": "Hook printed a key",
            "description": "lead ***\u{2026}"}])
    );
}

/// A wrapped canary across the shown line's cut: folded first, it is whole, masked before the
/// cut, and the masked title fits its bound.
#[test]
fn a_wrapped_canary_across_the_shown_cut_is_masked_whole() {
    let title = format!("{}correct horse\nbattery staple", "a".repeat(240));
    let (line, shown) = through_the_sink(&[("phrase", WRAPPED_CANARY)], &[row(&title, None)]);
    assert!(
        !line.contains("correct horse"),
        "the head of the canary rides the line"
    );
    assert_eq!(
        shown,
        json!([{"severity": "warning", "title": format!("{}***", "a".repeat(240))}])
    );
}

/// A canary that crosses character 256 of a title: masked whole first, then the title is cut to
/// 255 characters and the marker. A cut first would keep a head of it.
#[test]
fn the_sink_masks_a_notice_title_before_it_cuts_it() {
    let title = format!("{}{CANARY} tail", "a".repeat(250));
    let (line, shown) = through_the_sink(&[("tok", CANARY)], &[row(&title, None)]);
    assert!(
        !line.contains(&CANARY[..4]),
        "a head of the canary rides the line"
    );
    assert_eq!(
        shown,
        json!([{"severity": "warning", "title": format!("{}*** t\u{2026}", "a".repeat(250))}])
    );
}

/// A canary that crosses character 1,000 of a description: masked whole first, then cut to 999
/// characters, folded (its trailing space trimmed) and the marker.
#[test]
fn the_sink_masks_a_notice_description_before_it_cuts_it() {
    let description = format!("{}{CANARY} end", "d".repeat(995));
    let (line, shown) = through_the_sink(
        &[("tok", CANARY)],
        &[row("Hook failed", Some(&description))],
    );
    assert!(
        !line.contains(&CANARY[..4]),
        "a head of the canary rides the line"
    );
    assert_eq!(
        shown,
        json!([{"severity": "warning", "title": "Hook failed",
            "description": format!("{}***\u{2026}", "d".repeat(995))}])
    );
}

/// A canary shorter than eight bytes is masked in a notice too: `seat_notices` is a payload
/// field. Masked as a value, it never rewrites a key or a severity, even when it is one.
#[test]
fn the_sink_masks_a_short_canary_in_a_notice() {
    let (line, shown) = through_the_sink(
        &[("otp", SHORT_CANARY), ("word", "title")],
        &[row(
            "Notice title",
            Some(&format!("the code {SHORT_CANARY} was printed")),
        )],
    );
    assert!(
        !line.contains(SHORT_CANARY),
        "the short canary rides the line"
    );
    assert_eq!(
        shown,
        json!([{"severity": "warning", "title": "Notice ***",
            "description": "the code *** was printed"}])
    );
}

/// A canary that holds a line break, among control characters: the words and the canary are
/// folded alike, and the folded canary is found in the folded words.
#[test]
fn the_sink_masks_a_canary_with_a_line_break_once_folded() {
    let description = format!("read {LINE_CANARY}\r\nthen\u{1b}[2J stopped");
    let (line, shown) = through_the_sink(
        &[("pem", LINE_CANARY)],
        &[row("Key\nloaded", Some(&description))],
    );
    assert!(
        !holds_a_line_of(&line, LINE_CANARY),
        "a line of the canary rides the line"
    );
    assert_eq!(
        shown,
        json!([{"severity": "warning", "title": "Key loaded",
            "description": "read *** then [2J stopped"}])
    );
}

/// On a run without secrets the lines are folded and cut all the same, a field already made of
/// its lines keeps its bytes, and a field of another shape is withheld whole.
#[test]
fn the_sink_folds_notices_on_a_run_without_secrets() {
    let (_, shown) = through_the_sink(
        &[],
        &[
            json!({"severity": "other", "title": "Fast mode\nturned\toff\u{202e}",
            "description": "x".repeat(1_200)}),
        ],
    );
    assert_eq!(
        shown,
        json!([{"severity": "other", "title": "Fast mode turned off",
            "description": format!("{}\u{2026}", "x".repeat(999))}])
    );
    let clean = r#"[{"severity":"info","title":"Context compacted"}]"#;
    assert_eq!(field_through_the_sink(&[], clean.to_owned()).1, clean);
    for malformed in ["not json", r#"{"title":"x"}"#, "[7]", r#"[{"title":7}]"#] {
        assert_eq!(
            field_through_the_sink(&[], malformed.to_owned()).1,
            "***",
            "{malformed}"
        );
    }
}

/// The bound of the head the byte bound's cut leaves: invisible characters fill the bytes
/// before a canary, so that four of its bytes, then three, end the title before the marker. Four
/// are masked, three stay in view (what the docs say remains).
#[test]
fn a_head_of_four_bytes_is_masked_and_one_of_three_stays() {
    let invisible = "\u{200B}".repeat(1_363);
    let rows = [
        row(&format!("{invisible}{CANARY}"), None),
        row(&format!("a{invisible}{CANARY}"), None),
    ];
    let (_, shown) = through_the_sink(&[("tok", CANARY)], &rows);
    assert_eq!(
        shown,
        json!([
            {"severity": "warning", "title": "***\u{2026}"},
            {"severity": "warning", "title": format!("a{}\u{2026}", &CANARY[..3])}
        ])
    );
}

/// A split canary whose first line, then whose second line, is another canary.
/// Each hit is found before any is masked, so masking the shorter cannot hide the split.
#[test]
fn a_split_canary_whose_line_is_another_canary_is_masked_in_both() {
    for line_canary in ["hunter2-key-part1", "part2-xyz-9876"] {
        let (line, shown) = through_the_sink(
            &[("pair", PAIR_CANARY), ("line", line_canary)],
            &[row("hunter2-key-part1", Some("part2-xyz-9876 exit 2"))],
        );
        assert!(
            !holds_a_line_of(&line, PAIR_CANARY),
            "a line of the paired canary rides the line"
        );
        assert_eq!(
            shown,
            json!([{"severity": "warning", "title": "***", "description": "*** exit 2"}])
        );
    }
}

/// A phrase rebuilt by the fold across the shown cut, beside a canary that is
/// its head.
#[test]
fn a_phrase_and_its_head_across_the_shown_cut_are_masked() {
    let title = format!("{}correct\nhorse battery staple", "a".repeat(230));
    let (line, shown) = through_the_sink(
        &[("phrase", WRAPPED_CANARY), ("head", "correct horse")],
        &[row(&title, None)],
    );
    assert!(
        !line.contains("battery"),
        "a part of the phrase rides the line"
    );
    assert_eq!(
        shown,
        json!([{"severity": "warning", "title": format!("{}***", "a".repeat(230))}])
    );
}

/// A zero-width character inside a canary that holds a shorter canary.
#[test]
fn a_zero_width_split_canary_holding_another_is_masked() {
    let title = format!("{} sk-\u{200B}live-7c3a9e1f5b2d4c6e", "w".repeat(233));
    let (line, shown) = through_the_sink(
        &[
            ("long", "sk-live-7c3a9e1f5b2d4c6e"),
            ("short", "sk-live-7c3a"),
        ],
        &[row(&title, None)],
    );
    assert!(
        !line.contains("9e1f5b2d"),
        "a part of the canary rides the line"
    );
    assert_eq!(
        shown,
        json!([{"severity": "warning", "title": format!("{} ***", "w".repeat(233))}])
    );
}

/// A canary equal to the marker beside a phrase the shown cut would split
/// (invisible characters ahead of it keep the folded line short of its bound). The phrase is
/// masked whole before the cut; the cut's own marker is the format, not a hit.
#[test]
fn a_canary_equal_to_the_marker_hides_no_other_hit() {
    let title = format!(
        "{}{}correct\nhorse battery staple{}",
        "\u{200B}".repeat(10),
        "a".repeat(230),
        "b".repeat(40)
    );
    let (line, shown) = through_the_sink(
        &[("marker", "\u{2026}"), ("phrase", WRAPPED_CANARY)],
        &[row(&title, None)],
    );
    assert!(
        !line.contains("horse"),
        "a part of the phrase rides the line"
    );
    assert_eq!(
        shown,
        json!([{"severity": "warning",
            "title": format!("{}***{}\u{2026}", "a".repeat(230), "b".repeat(22))}])
    );
}

/// A canary that is the tail of a phrase the fold rebuilds; the phrase is masked
/// whole, not cut down to its head by the shorter.
#[test]
fn a_phrase_rebuilt_by_the_fold_hides_no_head_behind_its_tail() {
    let (line, shown) = through_the_sink(
        &[("phrase", WRAPPED_CANARY), ("tail", "battery staple")],
        &[row(
            "Hook failed",
            Some("the phrase correct horse\nbattery staple was typed"),
        )],
    );
    assert!(
        !line.contains("correct"),
        "a part of the phrase rides the line"
    );
    assert_eq!(
        shown,
        json!([{"severity": "warning", "title": "Hook failed",
            "description": "the phrase *** was typed"}])
    );
}

/// A canary of wide characters behind a zero-width character at the
/// end of a title. Masked before the cut, the title holds at most its bound and none of it.
#[test]
fn a_masked_title_never_runs_past_its_bound() {
    let title = format!("{}\u{6771}\u{4eac}\u{200B}tower-pass-77", "a".repeat(253));
    let (line, shown) = through_the_sink(
        &[("pass", "\u{6771}\u{4eac}tower-pass-77")],
        &[row(&title, None)],
    );
    assert!(
        !line.contains("tower-pass") && !line.contains("\u{6771}\u{4eac}"),
        "a part of the canary rides the line"
    );
    assert_eq!(
        shown,
        json!([{"severity": "warning", "title": format!("{}***", "a".repeat(253))}])
    );
}

/// A split canary whose first line ends with U+FEFF: the adapter's `trimEnd` strips it, and so
/// does the fold.
#[test]
fn a_split_canary_with_a_feff_line_end_is_masked() {
    let (line, shown) = through_the_sink(
        &[("feff", FEFF_CANARY)],
        &[row("feff-canary-one", Some("feff-canary-two"))],
    );
    assert!(
        !line.contains("feff-canary"),
        "a line of the canary rides the line"
    );
    assert_eq!(
        shown,
        json!([{"severity": "warning", "title": "***", "description": "***"}])
    );
}

/// A title the byte bound cut inside the first line of a split canary: the title's true end is
/// unknown, so the description that starts with the canary's second line is masked.
#[test]
fn a_cut_title_and_a_split_canary_tail_are_masked() {
    let canary = "bound-canary-first-line\nbound-canary-second-line";
    let title = format!("{}Hook bound-canary-first-line", "\u{200B}".repeat(1_360));
    let (line, shown) = through_the_sink(
        &[("split", canary)],
        &[row(&title, Some("bound-canary-second-line exit 2"))],
    );
    assert!(
        !line.contains("bound-canary"),
        "a line of the canary rides the line"
    );
    assert_eq!(
        shown,
        json!([{"severity": "warning", "title": "Hook ***\u{2026}",
            "description": "*** exit 2"}])
    );
}

/// A description the byte bound cut inside the second line of a split canary: its whole body is
/// a head of that line, and is masked with the title.
#[test]
fn a_description_cut_inside_a_split_canary_tail_is_masked() {
    let tail = long_canary("cut-canary-tail-", 17_000);
    let canary = format!("cut-canary-head\n{tail}");
    let (line, shown) = through_the_sink(
        &[("split", canary.as_str())],
        &[row("cut-canary-head", Some(&tail))],
    );
    assert!(
        !line.contains("cut-canary"),
        "a part of the canary rides the line"
    );
    assert_eq!(
        shown,
        json!([{"severity": "warning", "title": "***", "description": "***\u{2026}"}])
    );
}

/// Overlapping occurrences of one canary are each a hit: their union is masked.
#[test]
fn overlapping_occurrences_of_a_canary_are_masked_together() {
    let (line, shown) = through_the_sink(&[("rep", "zqzqzq")], &[row("a zqzqzqzq b", None)]);
    assert!(!line.contains("zq"), "a part of the canary rides the line");
    assert_eq!(shown, json!([{"severity": "warning", "title": "a *** b"}]));
}

/// Two canaries side by side are one masked run.
#[test]
fn touching_canaries_are_masked_as_one_run() {
    let (_, shown) = through_the_sink(
        &[("first", "AAAA-canary"), ("second", "BBBB-canary")],
        &[row("x AAAA-canaryBBBB-canary y", None)],
    );
    assert_eq!(shown, json!([{"severity": "warning", "title": "x *** y"}]));
}

/// The sink writes back only rows it understands: a known key of another shape, or an unknown
/// key, withholds the field whole; a row of the runtime's own keys passes.
#[test]
fn a_row_the_sink_does_not_understand_is_withheld() {
    let known = r#"[{"attempt":2,"description":"d","iteration":0,"severity":"other","title":"t"}]"#;
    assert_eq!(field_through_the_sink(&[], known.to_owned()).1, known);
    for (index, malformed) in [
        r#"[{"title":"t","extra":"x"}]"#,
        r#"[{"title":"t","severity":"fatal"}]"#,
        r#"[{"title":"t","severity":7}]"#,
        r#"[{"title":"t","attempt":"1"}]"#,
        r#"[{"title":"t","attempt":1.5}]"#,
        r#"[{"title":"t","iteration":-1}]"#,
        r#"[{"title":"t","description":["d"]}]"#,
    ]
    .into_iter()
    .enumerate()
    {
        assert_eq!(
            field_through_the_sink(&[], malformed.to_owned()).1,
            "***",
            "row {index}"
        );
    }
}

/// A one-line canary of four words that the text breaks at a blank: the title ends with its
/// first words, the description holds the rest. Split at each of its blanks, it is masked in
/// both.
#[test]
fn a_canary_the_text_breaks_at_a_blank_is_masked_in_both() {
    for (title, description) in [
        ("Login failed for correct horse", "battery staple"),
        ("Login failed for correct", "horse battery staple"),
        ("Login failed for correct horse battery", "staple"),
    ] {
        let (line, shown) = through_the_sink(
            &[("phrase", WRAPPED_CANARY)],
            &[row(title, Some(description))],
        );
        assert!(
            !holds_a_line_of(&line, &WRAPPED_CANARY.replace(' ', "\n")),
            "a word of the phrase rides the line"
        );
        assert_eq!(
            shown,
            json!([{"severity": "warning", "title": "Login failed for ***", "description": "***"}])
        );
    }
}

/// A canary with a line break and blanks, which the text breaks at a blank: its line break
/// left in the description, or turned into a blank in the title.
#[test]
fn a_canary_broken_at_a_blank_that_is_not_its_line_break_is_masked() {
    let (line, shown) = through_the_sink(
        &[("broken", BROKEN_CANARY)],
        &[
            row("Hook amber", Some("falcon\ncobalt dune exit 2")),
            row("Hook amber falcon cobalt", Some("dune exit 2")),
        ],
    );
    assert!(
        !holds_a_line_of(&line, &BROKEN_CANARY.replace(' ', "\n")),
        "a word of the canary rides the line"
    );
    assert_eq!(
        shown,
        json!([
            {"severity": "warning", "title": "Hook ***", "description": "*** exit 2"},
            {"severity": "warning", "title": "Hook ***", "description": "*** exit 2"}
        ])
    );
}

/// A canary written JSON-escaped inside JSON text in a description: a double quote as `\"`, a
/// line break as the two characters `\n`. Its escaped form masks it.
#[test]
fn a_canary_written_json_escaped_is_masked() {
    let (line, shown) = through_the_sink(
        &[("quote", QUOTE_CANARY), ("pem", LINE_CANARY)],
        &[
            row(
                "MCP server failed to start",
                Some(r#"invalid config {"token":"tok\"en-canary-77"}"#),
            ),
            row(
                "Config read",
                Some(r#"config {"key":"pem-line-one\npem-line-two"}"#),
            ),
        ],
    );
    assert!(
        !line.contains("en-canary-77") && !line.contains("pem-line"),
        "an escaped canary rides the line"
    );
    assert_eq!(
        shown,
        json!([
            {"severity": "warning", "title": "MCP server failed to start",
                "description": r#"invalid config {"token":"***"}"#},
            {"severity": "warning", "title": "Config read",
                "description": r#"config {"key":"***"}"#}
        ])
    );
}

/// A canary written JSON-escaped and broken at one of its blanks between the title and the
/// description: its escaped form, split there, masks both parts.
#[test]
fn an_escaped_canary_broken_at_a_blank_is_masked_in_both() {
    let (line, shown) = through_the_sink(
        &[("quoted", QUOTED_WORDS_CANARY)],
        &[row(r#"config: the \"amber"#, Some(r#"key\" turns now"#))],
    );
    assert!(
        !line.contains("amber") && !line.contains("turns"),
        "a word of the canary rides the line"
    );
    assert_eq!(
        shown,
        json!([{"severity": "warning", "title": "config: ***", "description": "*** now"}])
    );
}

/// A title that ends with a canary's first word and a description the byte bound cut after 1 to
/// 3 bytes of its second: the bytes in view are the title's part and the body, 4 or more, and
/// both are masked.
#[test]
fn a_description_cut_after_a_few_bytes_of_a_split_canary_is_masked_with_the_title() {
    let invisible = "\u{200B}".repeat(5_462);
    for few in ["q", "qu", "qua"] {
        let (line, shown) = through_the_sink(
            &[("words", TWO_WORD_CANARY)],
            &[row(
                "Hook zebra-canary-head",
                Some(&format!("{few}{invisible}")),
            )],
        );
        assert!(
            !line.contains("zebra"),
            "the first word of the canary rides the line"
        );
        assert_eq!(
            shown,
            json!([{"severity": "warning", "title": "Hook ***", "description": "***\u{2026}"}])
        );
    }
}

/// The same description under a title its byte bound cut: only the body, under 4 bytes, speaks
/// for the canary, and nothing is masked.
#[test]
fn a_few_bytes_of_a_canary_under_a_cut_title_are_kept() {
    let (_, shown) = through_the_sink(
        &[("words", TWO_WORD_CANARY)],
        &[row(
            &format!("Hook printed{}", "\u{200B}".repeat(1_400)),
            Some(&format!("qu{}", "\u{200B}".repeat(5_462))),
        )],
    );
    assert_eq!(
        shown,
        json!([{"severity": "warning", "title": "Hook printed\u{2026}",
            "description": "qu\u{2026}"}])
    );
}

/// A canary whose first word is under 4 bytes, split between a title and a description that
/// the byte bound both cut right after their part: the title's part is found on the title
/// without its marker, so both parts are masked.
#[test]
fn a_split_canary_cut_right_after_both_parts_is_masked_in_both() {
    let title = format!("Hook abc{}", "\u{200B}".repeat(1_400));
    let description = format!("def{}", "\u{200B}".repeat(5_462));
    let (line, shown) = through_the_sink(
        &[("short", SHORT_HEAD_CANARY)],
        &[row(&title, Some(&description))],
    );
    assert!(
        !line.contains("abc") && !line.contains("def"),
        "a part of the canary rides the line"
    );
    assert_eq!(
        shown,
        json!([{"severity": "warning", "title": "Hook ***\u{2026}", "description": "***\u{2026}"}])
    );
}

mod sweep;
