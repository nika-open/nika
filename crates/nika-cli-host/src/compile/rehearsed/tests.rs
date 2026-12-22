// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
#![allow(clippy::expect_used)]

//! The line over recorded reports, as the core writes them: pure, no compile door is asked.

use nika_onboard::compile::{CompileOutcome, CompileRequest, CompileStatus, compile};
use serde_json::{Value, json};

use super::line;

/// An outcome whose last rehearsal is `report`, `refused` by it or READY.
fn outcome(report: &Value, refused: bool) -> CompileOutcome {
    let request = CompileRequest::create("Read ./a.md and do something clever with it.");
    let mut out = compile(&request).expect("compiles");
    out.status = if refused {
        CompileStatus::Incomplete
    } else {
        CompileStatus::Ready
    };
    for finding in &mut out.diagnostics {
        "rehearsal".clone_into(&mut finding.target);
    }
    assert!(
        !out.diagnostics.is_empty(),
        "a finding to carry the refusal"
    );
    let earlier = json!({"outcome": {"kind": "failed", "task": "earlier"},
        "decision": {"kind": "repair"}, "partial": {"stopped": "an earlier round"}});
    out.provenance.decision = Some(json!({"rehearsal": {"reports": [earlier, report]}}));
    out
}

const STOPPED: &str =
    "on line 3 of ./in/orders.csv, task total stops: cannot parse \"N/A\" as JSON";

#[test]
fn a_refused_part_gives_its_cause_and_a_ready_file_what_it_met() {
    let part =
        |decision: &str| json!({"decision": {"kind": decision}, "partial": {"stopped": STOPPED}});
    assert_eq!(
        line(&outcome(&part("repair"), true)),
        Some(format!("cause · rehearsal · {STOPPED}\n"))
    );
    assert_eq!(
        line(&outcome(&part("proceed"), false)),
        Some(format!(
            "told · rehearsal · {STOPPED} · the workflow is ready: this is not held against it\n"
        ))
    );
}

#[test]
fn a_refused_whole_rehearsal_gives_its_cause_from_its_outcome() {
    let message = "tool `nika:jq` reported an error: NIKA-BUILTIN-JQ-001 · jq runtime error: cannot index\n [1] with \"id\"";
    for (report, said) in [
        (
            json!({"kind": "failed", "task": "ids", "code": "NIKA-BUILTIN-JQ-001", "message": message}),
            "task ids stops: cannot index [1] with \"id\"",
        ),
        (
            json!({"kind": "missing", "outputs": ["./out/a.txt", "./out/b.txt"]}),
            "the run did not write ./out/a.txt, ./out/b.txt",
        ),
        (
            json!({"kind": "not_run", "reason": "the run passed its time bound of 10000 ms and was stopped"}),
            "the run passed its time bound of 10000 ms and was stopped",
        ),
    ] {
        let report = json!({"outcome": report, "decision": {"kind": "repair"}});
        assert_eq!(
            line(&outcome(&report, true)),
            Some(format!("cause · rehearsal · {said}\n"))
        );
    }
}

/// A name of the person's file that would set the window's title, clear the screen or turn the
/// line around is written out, for a part as for a whole candidate, and stays on one line.
#[test]
fn what_drives_a_terminal_in_a_file_is_written_out() {
    let name = "red\u{1b}]0;owned\u{7}\u{9b}2J\u{202e}gpj\n.\u{2028}end";
    let shown = r"red\u{1b}]0;owned\u{7}\u{9b}2J\u{202e}gpj . end";
    let part = json!({"decision": {"kind": "proceed"}, "partial": {"stopped": name}});
    let told = line(&outcome(&part, false)).expect("a line");
    assert!(
        told.starts_with(&format!("told · rehearsal · {shown} · ")),
        "{told:?}"
    );
    // The text jq quotes holds the sequence escaped; the line decodes it, then writes it out.
    let code = "NIKA-BUILTIN-JQ-001";
    let quoted = json!(name).to_string();
    let whole = json!({"decision": {"kind": "repair"}, "outcome": {"kind": "failed",
        "task": "ids", "code": code, "message": format!("{code} · jq runtime error: {quoted}")}});
    let cause = line(&outcome(&whole, true)).expect("a line");
    assert_eq!(
        cause,
        format!("cause · rehearsal · task ids stops: {shown}\n")
    );
}

/// Nothing stopped, or something else than the rehearsal refused the candidate: no line.
#[test]
fn a_rehearsal_that_is_not_the_reason_gives_no_line() {
    let passed = json!({"outcome": {"kind": "not_run", "reason": "task ask needs a provider"},
        "decision": {"kind": "proceed"}, "partial": {"rehearsed": ["read"], "not_rehearsed": []}});
    assert_eq!(line(&outcome(&passed, false)), None);
    assert_eq!(line(&outcome(&passed, true)), None);
    let failed = json!({"outcome": {"kind": "failed", "task": "ids", "code": "", "message": "x"},
        "decision": {"kind": "repair"}});
    let mut elsewhere = outcome(&failed, true);
    for finding in &mut elsewhere.diagnostics {
        "intent".clone_into(&mut finding.target);
    }
    assert_eq!(line(&elsewhere), None);
    elsewhere.provenance.decision = None;
    assert_eq!(line(&elsewhere), None);
}
