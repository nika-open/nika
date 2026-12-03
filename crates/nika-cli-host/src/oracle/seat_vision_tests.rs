// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Spec 02 §Reference images through the one door: an agent's `vision:` rides a seat, in its
//! `source: file` entries. When the route resolves at launch, `check` judges the route it
//! resolves: no seat, or a `source: url` entry on one, is not RUN READY (`NIKA-INFER-006`);
//! a file entry on a seat is.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use super::*;

fn audit(source: &str) -> Audit {
    audit_source(source, "w.nika", None, None, AuditOptions::default()).expect("the fixture parses")
}

fn seat_blockers(audit: &Audit) -> Vec<&str> {
    (audit.verdict.layers.blockers.iter())
        .filter(|b| b.starts_with("seat · "))
        .map(String::as_str)
        .collect()
}

/// One agent task `look` under `head` (its route lines), its `vision:` entry `entry`.
fn look(head: &str, entry: &str) -> String {
    format!(
        "nika: seat-vision\n{head}permits:\n  fs:\n    read: [\"./refs/**\"]\ntasks:\n  look:\n    \
         agent:\n      prompt: \"describe it\"\n      vision:\n        - {entry}\n"
    )
}

const FILE: &str = "{ source: file, path: \"./refs/style.png\" }";
const URL: &str = "{ source: url, url: \"https://example.com/style.png\" }";

#[test]
fn a_file_entry_on_a_seat_is_run_ready() {
    let judged = audit(&look(
        "model: openai/gpt-6-luna\nrun:\n  access:\n    via: codex\n    protocol: acp\n",
        FILE,
    ));
    assert!(judged.report.is_clean(), "{:?}", judged.report.findings);
    assert!(
        seat_blockers(&judged).is_empty(),
        "{:?}",
        judged.verdict.layers.blockers
    );
    assert!(judged.verdict.seated.contains("look"));
}

#[test]
fn an_agent_vision_that_no_seat_serves_is_not_run_ready() {
    let judged = audit(&look("model: mock/echo\n", FILE));
    let blockers = seat_blockers(&judged);
    assert_eq!(blockers.len(), 1, "{blockers:?}");
    assert!(
        blockers[0].contains("`look` declares `vision:`")
            && blockers[0].contains("engine's own loop")
            && blockers[0].contains("NIKA-INFER-006"),
        "{}",
        blockers[0]
    );
}

#[test]
fn a_url_entry_on_a_seat_the_launch_resolves_is_not_run_ready() {
    let judged = audit(&look(
        "model: openai/gpt-6-luna\nrun:\n  access:\n    via: codex\n",
        URL,
    ));
    let blockers = seat_blockers(&judged);
    assert_eq!(blockers.len(), 1, "{blockers:?}");
    assert!(
        blockers[0].contains("`source: url`")
            && blockers[0].contains("never fetches")
            && blockers[0].contains("NIKA-INFER-006"),
        "{}",
        blockers[0]
    );
}
