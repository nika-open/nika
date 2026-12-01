// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
#![allow(clippy::expect_used, clippy::panic)]
// This suite executes the real `nika` binary (CARGO_BIN_EXE): its whole job
// is the binary contract, so it spawns processes (the same sanctioned
// carve-out as resume_e2e.rs).
#![allow(clippy::disallowed_types)]

//! #1959 · a `--resume` gives again the inputs the paused run was given.
//!
//! The paused run's journal records where each input came from, never its
//! value. A resume that leaves out an input the paused run was given on the
//! command line would run that input on the workflow's default: it refuses
//! before any task and before any trace file, and names the input. Given
//! again, the run continues and does what the person approved.

use std::path::{Path, PathBuf};
use std::process::Output;

#[path = "support/hostless.rs"]
mod hostless;

/// A preview computed from an input, a gate that asks only when the preview
/// has something to do, and the action the gate guards.
const IMPORT: &str = r#"nika: resume-inputs
inputs:
  replace: { type: bool, default: false }
permits:
  tools: ["nika:jq", "nika:prompt"]
tasks:
  preview:
    invoke: { tool: "nika:jq", args: { input: "${{ inputs.replace }}", expression: '{todo: (if . then 2 else 0 end), message: "replace=\(.) · import?"}' } }
  confirmer:
    with: { p: "${{ tasks.preview.output }}" }
    when: ${{ with.p.todo > 0 }}
    invoke: { tool: "nika:prompt", args: { message: "${{ with.p.message }}" } }
  act:
    with: { ok: "${{ tasks.confirmer.output }}" }
    when: ${{ with.ok == true }}
    invoke: { tool: "nika:jq", args: { input: 1, expression: '"acted"' } }
outputs:
  acted: ${{ tasks.act.output }}
"#;

/// The refusal, as `nika run` says it after its own name.
const REFUSAL: &str = "--resume: the paused run was given `replace` (--var); this resume does not \
                       give it, so it would run on the workflow's default — pass the same --var \
                       replace=… again, or start a fresh run (no --resume)";

/// A project of its own, with the workflow in it, and a HOME beside it.
fn project(name: &str) -> PathBuf {
    let root =
        std::env::temp_dir().join(format!("nika-resume-inputs-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let dir = root.join("project");
    std::fs::create_dir_all(&dir).expect("project dir");
    std::fs::create_dir_all(root.join("home")).expect("home dir");
    std::fs::write(dir.join("import.nika"), IMPORT).expect("workflow");
    dir
}

fn nika(dir: &Path, args: &[&str]) -> Output {
    let home = dir.parent().expect("the project's root").join("home");
    hostless::command(env!("CARGO_BIN_EXE_nika"))
        .current_dir(dir)
        .env("HOME", home)
        .args(args)
        .args(["--color", "never"])
        .output()
        .expect("binary runs")
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8(bytes.to_vec()).expect("utf8")
}

/// The journals the project holds, by name.
fn journals(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir.join(".nika").join("traces"))
        .expect("trace dir")
        .flatten()
        .filter_map(|entry| entry.file_name().into_string().ok())
        .collect();
    names.sort();
    names
}

/// Run the workflow with `--var replace=true` until it pauses at its gate,
/// and name the journal it left, relative to the project.
fn paused_with_replace(dir: &Path) -> String {
    let run = nika(dir, &["run", "import.nika", "--var", "replace=true"]);
    assert_eq!(
        run.status.code(),
        Some(4),
        "the run pauses at its gate:\n{}\n{}",
        text(&run.stdout),
        text(&run.stderr)
    );
    let held = journals(dir);
    assert_eq!(held.len(), 1, "one journal: {held:?}");
    format!(".nika/traces/{}", held[0])
}

/// The issue's reproduction. The resume without the `--var` exits 3 with
/// the one refusal line, on stderr and as a typed envelope on both machine
/// faces, and writes no journal: nothing ran.
#[test]
fn a_resume_that_drops_a_var_refuses_before_any_task_and_names_it() {
    let dir = project("dropped");
    let trace = paused_with_replace(&dir);
    let before = journals(&dir);
    let resume = [
        "run",
        "import.nika",
        "--resume",
        &trace,
        "--answer",
        "confirmer=true",
    ];

    let refused = nika(&dir, &resume);
    assert_eq!(refused.status.code(), Some(3), "{}", text(&refused.stderr));
    assert_eq!(text(&refused.stderr), format!("nika run: {REFUSAL}\n"));
    assert_eq!(
        text(&refused.stdout),
        "",
        "no task ran, nothing is rendered"
    );
    assert_eq!(journals(&dir), before, "a refused resume writes no journal");

    let envelope = serde_json::json!({
        "error": { "code": "resume_input_missing", "message": REFUSAL }
    });
    for face in [["--output", "json"].as_slice(), ["--json"].as_slice()] {
        let refused = nika(&dir, &[resume.as_slice(), face].concat());
        assert_eq!(refused.status.code(), Some(3), "{face:?}");
        assert_eq!(
            text(&refused.stdout),
            format!("{envelope}\n"),
            "{face:?}: one typed line, and no frame of a run"
        );
        assert_eq!(text(&refused.stderr), format!("nika run: {REFUSAL}\n"));
        assert_eq!(journals(&dir), before, "{face:?}");
    }
}

/// Given the same `--var` again, the resume serves the preview from the
/// journal, binds the answer at the gate and runs the approved action.
#[test]
fn a_resume_that_gives_the_var_again_runs_what_was_approved() {
    let dir = project("given-again");
    let trace = paused_with_replace(&dir);
    let resumed = nika(
        &dir,
        &[
            "run",
            "import.nika",
            "--var",
            "replace=true",
            "--resume",
            &trace,
            "--answer",
            "confirmer=true",
            "--output",
            "json",
        ],
    );
    assert_eq!(resumed.status.code(), Some(0), "{}", text(&resumed.stderr));
    assert_eq!(text(&resumed.stdout), "{\"acted\":\"acted\"}\n");
    assert!(
        text(&resumed.stderr).contains("resumed · 1 skipped (cache hit) · 2 ran live"),
        "{}",
        text(&resumed.stderr)
    );
    assert_eq!(journals(&dir).len(), 2, "the continuation left its journal");
}

/// What `nika run` says of an answer whose gate did not ask.
const UNUSED: &str =
    "nika run: --answer confirmer was not used: its when: closed, so the gate did not ask\n";

/// An answer given for a gate whose `when:` closed is not used. The run
/// says so on its last stderr line, on the text face and on both machine
/// faces, and its exit code and its outputs are those of the same run
/// without the answer. Its journal's terminal frame names the answer.
#[test]
fn an_answer_whose_gate_did_not_ask_is_said_at_the_end_of_the_run() {
    let dir = project("unused-answer");
    let plain = nika(&dir, &["run", "import.nika", "--output", "json"]);
    assert_eq!(plain.status.code(), Some(0), "{}", text(&plain.stderr));
    assert!(!text(&plain.stderr).contains("was not used"));
    for face in [
        [].as_slice(),
        ["--output", "json"].as_slice(),
        ["--json"].as_slice(),
    ] {
        let run = ["run", "import.nika", "--answer", "confirmer=true"];
        let answered = nika(&dir, &[run.as_slice(), face].concat());
        let said = text(&answered.stderr);
        assert_eq!(answered.status.code(), Some(0), "{face:?}: {said}");
        assert!(said.ends_with(UNUSED), "{face:?}: {said}");
        assert_eq!(said.matches("was not used").count(), 1, "{face:?}: {said}");
        if face == ["--output", "json"] {
            assert_eq!(text(&answered.stdout), text(&plain.stdout));
        }
    }
    // Four runs, four journals: the three given the answer name it on their
    // terminal frame, the one given none does not carry the field.
    let field = r#"{"key":"unused_answers","value":"{\"confirmer\":\"when_closed\"}"}"#;
    let mut named = Vec::new();
    for name in journals(&dir) {
        let journal =
            std::fs::read_to_string(dir.join(".nika/traces").join(&name)).expect("journal");
        let terminal = journal.lines().last().expect("a terminal frame");
        assert!(
            terminal.contains(r#""kind":"workflow_completed""#),
            "{terminal}"
        );
        assert_eq!(
            terminal.contains("unused_answers"),
            terminal.contains(field),
            "{terminal}"
        );
        named.push(terminal.contains(field));
    }
    named.sort_unstable();
    assert_eq!(named, [false, true, true, true]);
}

/// An answer its gate took is not reported: the gate opened, asked, and the
/// approved action ran.
#[test]
fn an_answer_its_gate_took_is_not_reported() {
    let dir = project("used-answer");
    let run = nika(
        &dir,
        &[
            "run",
            "import.nika",
            "--var",
            "replace=true",
            "--answer",
            "confirmer=true",
            "--output",
            "json",
        ],
    );
    assert_eq!(run.status.code(), Some(0), "{}", text(&run.stderr));
    assert_eq!(text(&run.stdout), "{\"acted\":\"acted\"}\n");
    assert!(
        !text(&run.stderr).contains("was not used"),
        "{}",
        text(&run.stderr)
    );
    let held = journals(&dir);
    let journal =
        std::fs::read_to_string(dir.join(".nika/traces").join(&held[0])).expect("journal");
    assert!(!journal.contains("unused_answers"), "{journal}");
}
