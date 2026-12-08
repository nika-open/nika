// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
#![allow(clippy::expect_used, clippy::panic)]
// This suite executes the real `nika` binary (CARGO_BIN_EXE): its whole job
// is the binary contract, so it spawns processes (the same sanctioned
// carve-out as resume_e2e.rs).
#![allow(clippy::disallowed_types)]

//! a case file beside a workflow gives `nika test` a sample answer
//! per model step. Samples exist only under `nika test`: `nika run` beside
//! the same case file asks its model. `nika test` writes no journal, and the
//! second line of its verdict says what was simulated.

use std::path::{Path, PathBuf};
use std::process::Output;

use serde_json::{Value, json};

#[path = "support/hostless.rs"]
mod hostless;

/// A ticket the mock default always labels `routine`; only `urgent` opens
/// the escalation.
const TRIAGE: &str = r#"nika: triage
model: mock/echo
tasks:
  classify:
    infer:
      prompt: "Is this ticket urgent? The printer is on fire."
      schema:
        type: object
        properties:
          label: { type: string, enum: [routine, urgent] }
        required: [label]
        additionalProperties: false
  escalate:
    with: { label: "${{ tasks.classify.output.label }}" }
    when: ${{ with.label == 'urgent' }}
    infer: { prompt: "Write the escalation note." }
outputs:
  label: ${{ tasks.classify.output.label }}
  escalation: ${{ tasks.escalate.output }}
"#;

const URGENT: &str =
    r#"{"nika_case": 1, "samples": {"classify": {"answer": {"label": "urgent"}}}}"#;

/// A project of its own with the workflow and its case file in it, and a
/// HOME beside it.
fn project(name: &str) -> PathBuf {
    let root =
        std::env::temp_dir().join(format!("nika-case-samples-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let dir = root.join("project");
    std::fs::create_dir_all(&dir).expect("project dir");
    std::fs::create_dir_all(root.join("home")).expect("home dir");
    std::fs::write(dir.join("triage.nika"), TRIAGE).expect("workflow");
    std::fs::write(dir.join("triage.nika.case.json"), URGENT).expect("case file");
    dir
}

fn nika(dir: &Path, args: &[&str]) -> Output {
    let home = dir.parent().expect("the project's root").join("home");
    hostless::command(env!("CARGO_BIN_EXE_nika"))
        .current_dir(dir)
        .env("HOME", home)
        .env("NIKA_KEYCHAIN", "off")
        .env("NO_COLOR", "1")
        .args(args)
        .args(["--color", "never"])
        .output()
        .expect("binary runs")
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8(bytes.to_vec()).expect("utf8")
}

fn transcript(out: &Output) -> String {
    format!(
        "exit {:?}\nstdout:\n{}\nstderr:\n{}",
        out.status.code(),
        text(&out.stdout),
        text(&out.stderr)
    )
}

/// What the run simulated: one step a sample answered, one the mock default.
const SIMULATED: &str = "  simulated · 1 of 2 model steps answered from samples · 1 by the mock \
                         default · no model was called · not judged: what a real model answers";

/// `nika test` serves the sample: the golden pins the branch the mock default
/// never takes, the second line of each verdict counts one step answered from
/// a sample and one by the mock default, and no journal is written: the
/// project holds no `.nika/traces/`.
#[test]
fn nika_test_serves_the_sample_says_so_and_writes_no_journal() {
    let dir = project("test");
    let pinned = nika(&dir, &["test", "triage.nika", "--update"]);
    assert_eq!(pinned.status.code(), Some(0), "{}", transcript(&pinned));
    let stdout = text(&pinned.stdout);
    let lines: Vec<&str> = stdout.lines().collect();
    assert!(lines[0].contains("golden written"), "{stdout}");
    assert_eq!(lines[1], SIMULATED, "{stdout}");
    let golden: Value = serde_json::from_str(
        &std::fs::read_to_string(dir.join("triage.nika.golden.json")).expect("golden"),
    )
    .expect("golden is JSON");
    assert_eq!(golden["label"], json!("urgent"), "{golden}");

    let judged = nika(&dir, &["test", "triage.nika"]);
    assert_eq!(judged.status.code(), Some(0), "{}", transcript(&judged));
    let stdout = text(&judged.stdout);
    let lines: Vec<&str> = stdout.lines().collect();
    assert!(lines[0].contains("golden match"), "{stdout}");
    assert_eq!(lines[1], SIMULATED, "{stdout}");

    assert!(
        !dir.join(".nika").join("traces").exists(),
        "`nika test` writes no journal"
    );
}

/// The case file stays `nika test`'s: `nika run` beside it asks its model at
/// every step, so the mock default labels the ticket and the escalation
/// stays closed.
#[test]
fn nika_run_never_serves_a_sample() {
    let dir = project("run");
    let out = nika(&dir, &["run", "triage.nika", "--output", "json"]);
    assert_eq!(out.status.code(), Some(0), "{}", transcript(&out));
    let outputs: Value = serde_json::from_slice(&out.stdout).expect("the outputs as JSON");
    assert_eq!(outputs["label"], json!("routine"), "{}", transcript(&out));
    assert!(outputs["escalation"].is_null(), "{}", transcript(&out));
}
