// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The capability object, and a `notice` update read as claude-agent-acp 0.81.1 and codex-acp
//! 1.13.1 send it, then as a broken or hostile peer could.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use nika_kernel::ai::harness::{HarnessNotice, NoticeSeverity};
use serde_json::{Value, json};

use super::{is_notice, notice};

fn read(update: &Value) -> HarnessNotice {
    notice(update).expect("a notice")
}

/// A prompt session keeps its Air extension byte for byte and says it reads notices. Keys
/// serialize sorted (no `preserve_order`), and the object names neither `fs` nor `terminal`.
#[test]
fn a_prompt_session_says_it_reads_notices() {
    let prompt = super::super::client_capabilities();
    assert_eq!(
        prompt.to_string(),
        concat!(
            r#"{"_meta":{"jetbrains":{"air":{"capabilities":["sessionFailure"],"version":1}}},"#,
            r#""session":{"notices":{}}}"#
        )
    );
    assert_eq!(
        prompt["_meta"],
        json!({"jetbrains": {"air": {"version": 1, "capabilities": ["sessionFailure"]}}})
    );
}

/// The live-measured Claude Code notice, sent apart: its three fields exactly.
#[test]
fn the_auto_mode_notice_reads_as_its_severity_title_and_description() {
    let read = read(&json!({"sessionUpdate": "notice", "severity": "warning",
        "title": "Auto mode unavailable",
        "description": "The selected model does not support Auto mode; using Accept edits instead.",
        "_meta": {"claudeCode": {"kind": "mode"}}}));
    assert_eq!(read.severity(), NoticeSeverity::Warning);
    assert_eq!(read.title(), "Auto mode unavailable");
    assert_eq!(
        read.description(),
        Some("The selected model does not support Auto mode; using Accept edits instead.")
    );
}

/// codex-acp's reroute and compaction notices are `info`; a warning without details has no
/// description.
#[test]
fn codex_notices_read_as_sent() {
    let rerouted = read(&json!({"sessionUpdate": "notice", "severity": "info",
        "title": "Model rerouted",
        "description": "Switched from gpt-5.5 to gpt-5.5-mini (capacity)."}));
    assert_eq!(rerouted.severity(), NoticeSeverity::Info);
    assert_eq!(
        rerouted.description(),
        Some("Switched from gpt-5.5 to gpt-5.5-mini (capacity).")
    );
    let warning = read(&json!({"sessionUpdate": "notice", "severity": "warning",
        "title": "Codex warning"}));
    assert_eq!(
        (warning.title(), warning.description()),
        ("Codex warning", None)
    );
}

/// An extension word, a reserved word and a missing or mis-typed severity all read as other.
#[test]
fn a_severity_outside_the_three_words_reads_as_other() {
    for severity in [json!("_custom"), json!("critical"), json!(3), Value::Null] {
        let mut update = json!({"sessionUpdate": "notice", "title": "Heads up"});
        update["severity"] = severity.clone();
        assert_eq!(
            read(&update).severity(),
            NoticeSeverity::Other,
            "{severity}"
        );
    }
    let bare = read(&json!({"sessionUpdate": "notice", "title": "Heads up"}));
    assert_eq!(bare.severity().as_str(), "other");
    let error = read(&json!({"sessionUpdate": "notice", "severity": "error", "title": "Hook"}));
    assert_eq!(error.severity(), NoticeSeverity::Error);
}

/// A newline, a tab, an escape sequence and a direction override are kept as received: the
/// run, not the wire, folds them onto a line, then masks its secrets, then cuts the line.
#[test]
fn a_title_with_control_characters_is_kept_as_received() {
    let title = "Fast mode\nturned\toff\u{1b}[31m now\u{202e}";
    let description = "line one\r\nline two\u{1b}]0;title\u{7}";
    let read = read(&json!({"sessionUpdate": "notice", "severity": "warning",
        "title": title, "description": description}));
    assert_eq!(
        (read.title(), read.description()),
        (title, Some(description))
    );
}

/// A title over its byte bound keeps its head on a character boundary and the marker, a
/// description too, both in a multi-byte script; neither is ever longer than its bound.
#[test]
fn a_title_and_a_description_over_their_bounds_are_cut_with_the_marker() {
    let read = read(&json!({"sessionUpdate": "notice", "severity": "info",
        "title": "\u{e9}".repeat(3_000), "description": "\u{3042}".repeat(6_000)}));
    // 4 093 bytes before the three-byte marker: 2 046 two-byte characters.
    assert_eq!(read.title(), format!("{}\u{2026}", "\u{e9}".repeat(2_046)));
    assert!(read.title().len() <= HarnessNotice::MAX_TITLE_BYTES);
    // 16 381 bytes before the marker: 5 460 three-byte characters.
    assert_eq!(
        read.description(),
        Some(format!("{}\u{2026}", "\u{3042}".repeat(5_460)).as_str())
    );
}

/// A notice without a title, with a title that is not text or would show nothing, is no
/// notice and is not counted; a description that is not text, or blank, is none. Another kind
/// is never a notice.
#[test]
fn a_notice_without_a_title_is_passed_over() {
    let blank = [json!(""), json!(" \n\t"), json!("\u{200b}\u{1b}"), json!(7)];
    for title in std::iter::once(None).chain(blank.into_iter().map(Some)) {
        let mut update = json!({"sessionUpdate": "notice", "severity": "warning"});
        if let Some(title) = title {
            update["title"] = title;
        }
        assert_eq!(notice(&update), None, "{update}");
        assert!(!is_notice(&update), "{update}");
    }
    assert!(is_notice(
        &json!({"sessionUpdate": "notice", "title": "Heads up"})
    ));
    for description in [json!(12), json!("\n"), Value::Null] {
        let update = json!({"sessionUpdate": "notice", "title": "Heads up",
            "description": description});
        assert_eq!(read(&update).description(), None, "{update}");
    }
    let chunk = json!({"sessionUpdate": "agent_message_chunk", "title": "Heads up",
        "content": {"type": "text", "text": "**Auto mode unavailable:** the selected model"}});
    assert_eq!(notice(&chunk), None);
    assert!(!is_notice(&chunk));
}

/// The title and the description `notice` reads from a `warning` with `title` and
/// `description`.
fn read_texts(title: &str, description: &str) -> (String, Option<String>) {
    let read = read(&json!({"sessionUpdate": "notice", "severity": "warning",
        "title": title, "description": description}));
    (
        read.title().to_owned(),
        read.description().map(str::to_owned),
    )
}

/// Claude Code's label on every line of a hook's message, which claude-agent-acp splits into
/// a title and a description: the label leaves the description's lines, the title keeps it.
#[test]
fn the_host_label_on_every_line_leaves_the_description() {
    assert_eq!(
        read_texts(
            "Stop says: Login failed",
            "Stop says: line two\nStop says: line three"
        ),
        (
            "Stop says: Login failed".to_owned(),
            Some("line two\nline three".to_owned())
        )
    );
}

/// The description stays as received when one of its lines lacks the title's label or holds
/// another one.
#[test]
fn a_description_line_without_the_label_keeps_the_description_as_received() {
    for description in [
        "Stop says: line two\nline three",
        "line two\nStop says: line three",
        "Stop says: line two\nSubagentStop says: line three",
    ] {
        let (title, read) = read_texts("Stop says: Login failed", description);
        assert_eq!(
            (title.as_str(), read.as_deref()),
            ("Stop says: Login failed", Some(description))
        );
    }
}

/// A label is 1 to 80 UTF-16 units without a colon, counted as the adapter counts it: 80
/// two-byte characters or 40 characters outside the basic plane are one; 81 units, 41 such
/// characters, a colon or no name are not.
#[test]
fn a_label_is_one_to_eighty_units_without_a_colon() {
    for name in ["A".repeat(80), "\u{e9}".repeat(80), "\u{1d11e}".repeat(40)] {
        let label = format!("{name} says: ");
        let read = read_texts(&format!("{label}one"), &format!("{label}two\n{label}three"));
        assert_eq!(read, (format!("{label}one"), Some("two\nthree".to_owned())));
    }
    for name in [
        "A".repeat(81),
        "\u{1d11e}".repeat(41),
        "Hook: Stop".to_owned(),
        String::new(),
    ] {
        let label = format!("{name} says: ");
        let description = format!("{label}two\n{label}three");
        let read = read_texts(&format!("{label}one"), &description);
        assert_eq!(read.1, Some(description));
    }
}

/// A line ends at `\n` or `\r\n` and keeps its line end; a blank line holds no label and stays.
#[test]
fn crlf_lines_and_blank_lines_lose_the_label_and_keep_their_breaks() {
    let read = read_texts("Stop says: one", "Stop says: two\r\nStop says: three");
    assert_eq!(read.1.as_deref(), Some("two\r\nthree"));
    let read = read_texts("Stop says: one", "Stop says: two\n\n \t\nStop says: three");
    assert_eq!(read.1.as_deref(), Some("two\n\n \t\nthree"));
}

/// Under claude-agent-acp's fallback title (a first line over 256 units puts the whole text in
/// the description), the description's first line keeps its label; the other lines lose it.
#[test]
fn under_the_fallback_title_the_first_line_keeps_its_label() {
    let first = format!("Stop says: {}end", "word ".repeat(60));
    let description = format!("{first}\nStop says: the rest\nStop says: the end");
    assert_eq!(
        read_texts("Claude reported a warning", &description),
        (
            "Claude reported a warning".to_owned(),
            Some(format!("{first}\nthe rest\nthe end"))
        )
    );
}

/// claude-agent-acp trims the text after Claude Code labelled it, so a last line that held
/// nothing reaches the reader as the label without its blank (`Stop says:`): with its end
/// trimmed it equals that, so it counts as labelled, loses the label and keeps what follows it,
/// blanks the adapter did not trim and its line end. A line of the label without its blank
/// followed by words is neither, and the description stays as received.
#[test]
fn a_line_trimmed_to_the_label_without_its_blank_loses_the_label() {
    let title = "Stop says: Login failed for correct horse";
    for (description, unlabelled) in [
        ("Stop says: battery staple\nStop says:", "battery staple\n"),
        (
            "Stop says: battery staple\nStop says:\r",
            "battery staple\n\r",
        ),
        (
            "Stop says: battery staple\nStop says:\t ",
            "battery staple\n\t ",
        ),
        ("Stop says: one\r\nStop says:", "one\r\n"),
        ("Stop says: one\nStop says:\nStop says: two", "one\n\ntwo"),
    ] {
        let read = read_texts(title, description);
        assert_eq!(read, (title.to_owned(), Some(unlabelled.to_owned())));
    }
    assert_eq!(read_texts(title, "Stop says:"), (title.to_owned(), None));
    let kept = "Stop says: one\nStop says:two";
    assert_eq!(read_texts(title, kept).1.as_deref(), Some(kept));
}

/// A hook's text whose second line is empty gives a description whose first line is only the
/// label: it loses it like any other. One whose first line is empty gives the title
/// `Stop says:`, which holds no label (no blank after its colon): the description's own first
/// line then names the label and keeps it, as under the fallback title.
#[test]
fn a_first_line_that_is_only_the_label_under_a_title_of_its_own() {
    assert_eq!(
        read_texts("Stop says: Login failed", "Stop says: \nStop says: two"),
        (
            "Stop says: Login failed".to_owned(),
            Some("\ntwo".to_owned())
        )
    );
    assert_eq!(
        read_texts("Stop says:", "Stop says: two\nStop says: three"),
        (
            "Stop says:".to_owned(),
            Some("Stop says: two\nthree".to_owned())
        )
    );
}

mod labelled;
