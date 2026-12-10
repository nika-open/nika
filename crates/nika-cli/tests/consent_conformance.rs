// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
#![cfg(unix)]
// Driving the real binary on the spec's fixtures is this suite's whole job, and NIKA_SPEC_DIR is
// harness plumbing.
#![allow(
    clippy::expect_used,
    clippy::panic,
    clippy::disallowed_types,
    clippy::disallowed_methods
)]

//! The spec's standing consent cases (`conformance/tests/runtime/approval/008` to `017` and
//! `019` to `024`, contract `standing-consent-v1`) at the real binary. The seed leg runs the
//! granted world, a person answers its gate at a pseudo-terminal and keeps the yes, for agents
//! too where the case says so; the tested leg is a new run with nobody there, started by the
//! operator, an agent or a seat, judged on its own journal against the case's observations.
//!
//! Case 018 changes a file between the gate and the next read of one run: no command of the
//! binary stops a run there, so the runtime's own tests hold it, not this suite.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::Value;

#[path = "support/consent_scratch.rs"]
mod consent_scratch;

use consent_scratch::Scratch;

fn fixture(case: &str) -> PathBuf {
    let spec = std::env::var("NIKA_SPEC_DIR").map_or_else(
        |_| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../spec"),
        PathBuf::from,
    );
    spec.join("conformance/tests/runtime/approval").join(case)
}

/// The journal's frames of `kind`, each as its fields.
fn frames(journal: &[Value], kind: &str) -> Vec<Value> {
    (journal.iter())
        .filter(|event| event["kind"] == kind)
        .map(|event| {
            let fields = event["fields"].as_array().expect("fields");
            (fields.iter())
                .filter_map(|kv| Some((kv["key"].as_str()?.to_owned(), kv["value"].clone())))
                .collect()
        })
        .collect()
}

/// The seed leg: the granted world run, its gate answered yes at the terminal and the yes kept
/// as `given` says (for agents too, with its number of runs), revoked or left to expire.
fn seed(scratch: &Scratch, given: &Value) {
    let expired = given["now_ms"].as_u64() > given["expires_ms"].as_u64();
    let life: &[&str] = if expired {
        &["--expires-in", "1s"]
    } else {
        &[]
    };
    let seed = scratch.run_answered();
    let record = if given["record"] == "standing-agents" {
        let limit = given["runs_limit"]
            .as_u64()
            .expect("runs_limit")
            .to_string();
        scratch.grant_choosing(&seed, &["--runs-per-day", &limit], "k")
    } else {
        scratch.grant(&seed, life)
    };
    if given["record"] == "revoked" {
        let revoked = scratch.command(&["consent", "revoke", &record]).status();
        assert!(revoked.expect("revoke").success());
    }
    if expired {
        std::thread::sleep(Duration::from_secs(2));
    }
}

/// What the tested leg's `journal` shows, in the terms of the case's observations.
fn observe(journal: &[Value], given: &Value, case: &str) -> Value {
    let reused = frames(journal, "consent_reused").len();
    let decided = frames(journal, "approval_decided");
    let fresh = (decided.iter())
        .filter(|d| d["source"] != "standing")
        .count();
    let effects = (frames(journal, "task_completed").iter())
        .filter(|task| task["task"] == "effect")
        .count();
    let paused = (frames(journal, "workflow_paused").iter()).any(|at| at["task"] == "approve");
    let mut observed = serde_json::json!({
        "reuse": if reused > 0 { "applied" } else { "not-applied" },
        "re_prompted": paused,
        "new_decisions": fresh,
        "reuse_attested": reused,
        "gated_effects": effects,
    });
    // Where a case says who starts the tested leg and the record applies, the attestation says
    // it too, and for a record that admits agents its count with this run included.
    if let Some(attested) = frames(journal, "consent_reused").first()
        && given.get("started_by").is_some()
    {
        observed["started_by"] = attested["started_by"].clone();
        if given["record"] == "standing-agents" {
            observed["runs_used"] = attested["runs_used"].clone();
            assert_eq!(attested["runs_limit"], given["runs_limit"], "{case}");
        }
    }
    observed
}

/// Run `case` and compare what its tested leg did with what the case expects.
fn holds(case: &str) {
    let dir = fixture(case);
    let text = |name: &str| std::fs::read_to_string(dir.join(name)).expect(name);
    let contract: Value = serde_json::from_str(&text("expected-consent.json")).expect("contract");
    let (given, tested) = (&contract["given"], &contract["given"]["tested"]);
    let granted = text("input.nika");
    let scratch = Scratch::new(
        ("input.nika", &granted),
        "approve",
        &["--var", "subject=alpha"],
    );
    seed(&scratch, given);
    // The edited workflow runs under the granted one's name: its bytes differ, not its path.
    let workflow = text(tested["workflow"].as_str().expect("workflow"));
    std::fs::write(scratch.root.join("input.nika"), workflow).expect("workflow");
    let notes = tested["notes"].as_str().expect("notes");
    std::fs::write(scratch.root.join("data/notes.txt"), notes).expect("notes");

    // The runs counted before the tested leg: each an agent's, each passing on the record.
    for _ in 0..given["runs_counted"].as_u64().unwrap_or(0) {
        let mut counted = unattended(&scratch, "subject=alpha");
        counted.env(AGENT_MARKER, "1");
        let out = counted.output().expect("a counted run");
        assert_eq!(out.status.code(), Some(0), "{case}: a counted run passes");
    }

    let before = scratch.traces();
    let subject = tested["subject"].as_str().expect("subject");
    let mut run = unattended(&scratch, &format!("subject={subject}"));
    match given["started_by"].as_str() {
        Some("agent") => {
            run.env(AGENT_MARKER, "1");
        }
        Some("seat") => {
            run.env(SEAT_MARKER, "1").env(AGENT_MARKER, "1");
        }
        _ => {}
    }
    let model = tested["model"].as_str().expect("model");
    if model != "mock/echo" {
        run.args(["--model", model]);
    }
    if given["answer"] == "denied" {
        run.args(["--answer", "approve=false"]);
    }
    if given["operator_store"] == "other" {
        let other = scratch.root.join("other-home");
        std::fs::create_dir(&other).expect("another operator's home");
        run.env("HOME", other);
    }
    let out = run.output().expect("the tested leg");
    let trace = (scratch.traces().into_iter()).find(|trace| !before.contains(trace));
    let journal: Vec<Value> = std::fs::read_to_string(trace.expect("the tested leg's journal"))
        .expect("journal")
        .lines()
        .map(|line| serde_json::from_str(line).expect("a frame"))
        .collect();

    let observed = observe(&journal, given, case);
    assert_eq!(
        observed,
        contract["observations"],
        "{case}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        out.status.code(),
        Some(if observed["re_prompted"] == true {
            4
        } else {
            0
        }),
        "{case}"
    );
}

/// The declaration an agent host makes in the commands it runs, as this suite starts an agent.
const AGENT_MARKER: &str = "CLAUDECODE";

/// The declaration Nika makes in a seat's environment.
const SEAT_MARKER: &str = "NIKA_SEAT";

/// A run of the granted workflow with nobody at the terminal, under a cost cap, given `subject`.
fn unattended(scratch: &Scratch, subject: &str) -> std::process::Command {
    let mut run = scratch.command(&["run", "input.nika", "--no-gc", "--max-cost-usd", "1"]);
    run.args(["--var", subject])
        .stdin(std::process::Stdio::null());
    run
}

#[test]
fn an_unchanged_world_reuses() {
    holds("008-standing-unchanged-world-reuses");
}

#[test]
fn a_changed_workflow_asks() {
    holds("009-standing-workflow-change-re-prompts");
}

#[test]
fn changed_permits_ask() {
    holds("010-standing-permits-change-re-prompts");
}

#[test]
fn a_changed_model_asks() {
    holds("011-standing-model-change-re-prompts");
}

#[test]
fn a_changed_input_asks() {
    holds("012-standing-input-change-re-prompts");
}

#[test]
fn a_changed_file_asks() {
    holds("013-standing-read-file-change-re-prompts");
}

#[test]
fn an_expired_record_asks() {
    holds("014-standing-expired-record-re-prompts");
}

#[test]
fn a_project_copy_alone_asks() {
    holds("015-standing-project-copy-without-twin-re-prompts");
}

#[test]
fn a_refusal_wins() {
    holds("016-standing-explicit-refusal-wins");
}

#[test]
fn a_revoked_record_asks() {
    holds("017-standing-revoked-record-re-prompts");
}

#[test]
fn an_agents_start_reuses_a_record_that_admits_agents() {
    holds("019-standing-agents-agent-start-reuses");
}

#[test]
fn an_agents_start_asks_on_a_record_for_the_operator_alone() {
    holds("020-standing-operator-only-agent-start-re-prompts");
}

#[test]
fn a_seats_start_asks_whatever_host_it_declares() {
    holds("021-standing-agents-seat-start-re-prompts");
}

#[test]
fn a_full_count_asks() {
    holds("022-standing-agents-limit-reached-re-prompts");
}

#[test]
fn an_operators_start_on_a_record_that_admits_agents_is_counted() {
    holds("023-standing-agents-operator-start-counted");
}

#[test]
fn a_wide_read_reach_reuses_an_unchanged_world() {
    holds("024-standing-wide-read-reach-reuses");
}
