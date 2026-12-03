// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

use super::*;

/// Every way an evaluation gets no answer from its helper reads as the one same message.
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
