// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use serde_json::json;

use super::*;

/// The notice Antigravity 1.5.22 sent for a missing licence, as the turn's one message.
const NO_LICENCE: &str = "\n\u{26a0} You do not have a valid license of this product. Please \
    contact your administrator to request a license. (#3501)\n";

/// A turn of the Antigravity row, its adapter named as measured.
fn ended<'a>(release: Option<&'a str>, result: &'a Value, text: &'a str) -> EndedTurn<'a> {
    EndedTurn {
        seat: Some(SEAT),
        agent: Some(AGENT),
        release,
        result,
        text,
    }
}

fn reason(turn: &EndedTurn<'_>) -> String {
    match unreported_failure(turn) {
        Some(HarnessError::TurnFailed {
            category: TurnFailureCategory::Unknown,
            retry_offered: false,
            reason,
            ..
        }) => reason,
        other => panic!("an unclassified failed turn that offers no retry, got {other:?}"),
    }
}

/// The measured frame: `end_turn`, no `usage`. The notice is quoted on one line.
#[test]
fn a_finished_turn_that_counts_no_token_did_not_run() {
    let result = json!({"stopReason": "end_turn"});
    assert_eq!(
        reason(&ended(Some("1.5.22"), &result, NO_LICENCE)),
        "the harness ended the turn as finished and counted no token for it, where a turn it \
         ran reports its counts, so the turn did not run; its text: \"\u{26a0} You do not have a \
         valid license of this product. Please contact your administrator to request a license. \
         (#3501)\""
    );
    let null = json!({"stopReason": "end_turn", "usage": null});
    assert!(unreported_failure(&ended(Some("1.5.22"), &null, NO_LICENCE)).is_some());
}

/// The text decides nothing: a turn without counts fails whatever it says, and says so when it
/// left none.
#[test]
fn the_text_is_quoted_and_decides_nothing() {
    let result = json!({"stopReason": "end_turn"});
    assert_eq!(
        reason(&ended(Some("1.5.22"), &result, "Here is the audit.")),
        "the harness ended the turn as finished and counted no token for it, where a turn it \
         ran reports its counts, so the turn did not run; its text: \"Here is the audit.\""
    );
    assert_eq!(
        reason(&ended(Some("1.5.22"), &result, " \n")),
        "the harness ended the turn as finished and counted no token for it, where a turn it \
         ran reports its counts, so the turn did not run; it left no text"
    );
    assert_eq!(
        reason(&ended(Some("1.5.22"), &result, &"word ".repeat(300))),
        format!(
            "the harness ended the turn as finished and counted no token for it, where a turn it \
             ran reports its counts, so the turn did not run; its text: \"{}\"",
            "word ".repeat(48).trim_end()
        )
    );
    assert_eq!(
        reason(&ended(
            Some("1.5.22"),
            &result,
            "token sk-ant-abcdefghijklmnopqrstuvwxyz0123 here"
        )),
        "the harness ended the turn as finished and counted no token for it, where a turn it \
         ran reports its counts, so the turn did not run; its text: \"token … here\""
    );
}

/// A turn that reports its counts ran: it is never read as failed, even when its text is the
/// notice itself.
#[test]
fn a_turn_that_counts_its_tokens_is_never_read_as_failed() {
    let result = json!({"stopReason": "end_turn",
        "usage": {"inputTokens": 23_063, "outputTokens": 24, "cachedReadTokens": 0,
                  "cachedWriteTokens": 0, "thoughtTokens": 22, "totalTokens": 23_087}});
    assert!(unreported_failure(&ended(Some("1.5.22"), &result, NO_LICENCE)).is_none());
}

/// Another stop reason keeps its own reading. So does another seat whose adapter names itself
/// otherwise or not at all, and a session no spawner opened, whatever its case of the name.
#[test]
fn another_stop_reason_and_another_seat_are_not_read() {
    for stop in ["cancelled", "max_tokens", "max_turn_requests", "refusal"] {
        let result = json!({ "stopReason": stop });
        assert!(
            unreported_failure(&ended(Some("1.5.22"), &result, NO_LICENCE)).is_none(),
            "{stop}"
        );
    }
    let result = json!({"stopReason": "end_turn"});
    for seat in [None, Some("gemini-cli")] {
        for agent in [None, Some("gemini-cli"), Some("antigravity acp server")] {
            let turn = EndedTurn {
                seat,
                agent,
                release: Some("1.5.22"),
                result: &result,
                text: NO_LICENCE,
            };
            assert!(unreported_failure(&turn).is_none(), "{seat:?} {agent:?}");
        }
    }
}

/// The reading follows the seat that was started, never the name its adapter reports: a
/// release that renames the server, changes the case of its name or names nothing is still
/// read, where the name alone would let its notice through as an answer. A turn that counts
/// its tokens stays an answer there too.
#[test]
fn the_started_seat_is_read_whatever_its_adapter_names_itself() {
    let unrun = json!({"stopReason": "end_turn"});
    let ran = json!({"stopReason": "end_turn", "usage": {"totalTokens": 23_087}});
    for agent in [
        None,
        Some(""),
        Some("Antigravity Agent Server"),
        Some("antigravity acp server"),
    ] {
        let turn = |result| EndedTurn {
            seat: Some(SEAT),
            agent,
            release: Some("1.5.22"),
            result,
            text: NO_LICENCE,
        };
        assert!(
            reason(&turn(&unrun)).contains("so the turn did not run"),
            "{agent:?}"
        );
        assert!(unreported_failure(&turn(&ran)).is_none(), "{agent:?}");
    }
}

/// The measured name brings the reading where no spawner named the seat, and under a row
/// declared with another id: an Antigravity reached another way is read the same.
#[test]
fn the_measured_name_is_read_on_any_seat() {
    let result = json!({"stopReason": "end_turn"});
    for seat in [None, Some("a-declared-row")] {
        let turn = EndedTurn {
            seat,
            agent: Some(AGENT),
            release: Some("1.5.22"),
            result: &result,
            text: NO_LICENCE,
        };
        assert!(
            reason(&turn).contains("so the turn did not run"),
            "{seat:?}"
        );
    }
}

/// The seat the reading is keyed on is a row of the table, and that row answers by the
/// measured name.
#[test]
fn the_seat_read_is_the_antigravity_row() {
    let rows = crate::registry::registry_with(&|_| None).expect("the table loads");
    let row = (rows.iter().find(|row| row.adapter.id == SEAT)).expect("the seat is a row");
    assert!(row.adapter.answers_as(AGENT));
}

/// On a release the reading was not measured on, the reason names both releases; a release of
/// several lines or of any length stays one bounded line.
#[test]
fn another_release_says_what_was_measured() {
    let result = json!({"stopReason": "end_turn"});
    let told = reason(&ended(Some("1.6.0"), &result, ""));
    assert!(
        told.ends_with(
            "it left no text (this reading was measured on Antigravity 1.5.22; the adapter \
             reports 1.6.0)"
        ),
        "{told}"
    );
    for absent in [None, Some(""), Some(" \n")] {
        let told = reason(&ended(absent, &result, ""));
        assert!(
            told.ends_with(
                "(this reading was measured on Antigravity 1.5.22; the adapter reports no \
                 release)"
            ),
            "{told}"
        );
    }
    let long = format!("9.9\n{}", "z".repeat(200));
    let told = reason(&ended(Some(&long), &result, ""));
    assert!(
        told.ends_with(
            "(this reading was measured on Antigravity 1.5.22; the adapter reports 9.9 …)"
        ),
        "{told}"
    );
    // A text or a release that is a path alone quotes to nothing, and is said as none.
    let told = reason(&ended(
        Some("/opt/agy/bin"),
        &result,
        "/Users/someone/notes.md",
    ));
    assert_eq!(
        told,
        "the harness ended the turn as finished and counted no token for it, where a turn it \
         ran reports its counts, so the turn did not run; it left no text (this reading was \
         measured on Antigravity 1.5.22; the adapter reports no release)"
    );
}
