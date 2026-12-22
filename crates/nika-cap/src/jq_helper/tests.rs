// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

use super::*;

/// Every way an evaluation gets no answer from its helper reads as the one same message, but the
/// one that says how long it was given.
#[test]
fn every_way_without_an_answer_reads_as_one_message() {
    let ways = [
        JqNoAnswer::NotStarted,
        JqNoAnswer::Closed,
        JqNoAnswer::Unreadable,
        JqNoAnswer::Cancelled,
        JqNoAnswer::CancelledWaiting,
    ];
    for way in ways {
        assert_eq!(way.to_string(), "jq helper: no answer came back", "{way:?}");
    }
    let carried: &dyn std::error::Error = &JqNoAnswer::NotStarted;
    assert!(carried.source().is_none());
}

/// An evaluation stopped at its time opens with the same words, then says the time it was given
/// and where a longer program goes.
#[test]
fn an_evaluation_stopped_at_its_time_says_how_long_it_was_given() {
    assert_eq!(
        JqNoAnswer::TimedOut { seconds: 300 }.to_string(),
        "jq helper: no answer came back within 300 s, so the evaluation was stopped: a program \
         that needs longer is a `nika:jq` task with its own `timeout:`"
    );
}
