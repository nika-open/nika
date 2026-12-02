// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
#![allow(clippy::expect_used, clippy::panic)]
// This suite executes the real `nika` binary (CARGO_BIN_EXE): its whole job
// is the binary contract, so it spawns processes (the same sanctioned
// carve-out as resume_e2e.rs).
#![allow(clippy::disallowed_types)]

//! #1968 · chains of pauses on the real binary.
//!
//! A run that pauses twice leaves two journals: the first pause, answered,
//! and the run that continued it and waits at the second gate. `rm --all`
//! removes the answered pause and keeps the one that waits. This suite
//! establishes what the kept journal is worth alone: it resumes, and the
//! tasks the removed journal had settled are served from the kept one.
//!
//! A resume that fails before the gate passes the pause on: the run resumed
//! from that failed one answers the pause in its place.

use std::path::{Path, PathBuf};
use std::process::Output;

#[path = "support/hostless.rs"]
mod hostless;

/// Two gates in a row, a task before each, and the action the second
/// guards.
const TWO_GATES: &str = r#"nika: two-gates
permits:
  tools: ["nika:jq", "nika:prompt"]
tasks:
  before:
    invoke: { tool: "nika:jq", args: { input: 1, expression: '"before"' } }
  first:
    after: { before: success }
    invoke: { tool: "nika:prompt", args: { message: "First?" } }
  between:
    after: { first: success }
    invoke: { tool: "nika:jq", args: { input: 2, expression: '"between"' } }
  second:
    after: { between: success }
    invoke: { tool: "nika:prompt", args: { message: "Second?" } }
  act:
    with: { ok: "${{ tasks.second.output }}" }
    when: ${{ with.ok == true }}
    invoke: { tool: "nika:jq", args: { input: 3, expression: '"acted"' } }
outputs:
  acted: ${{ tasks.act.output }}
"#;

/// A project of its own, with the workflow in it, and a HOME beside it.
fn project(name: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("nika-rm-chain-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let dir = root.join("project");
    std::fs::create_dir_all(&dir).expect("project dir");
    std::fs::create_dir_all(root.join("home")).expect("home dir");
    std::fs::write(dir.join("two.nika"), TWO_GATES).expect("workflow");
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

/// The journals the project holds, by name (none before its first run).
fn journals(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir.join(".nika").join("traces"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| name.ends_with(".ndjson"))
        .collect();
    names.sort();
    names
}

/// What `trace ls --json` says of each journal: its name, and whether it
/// awaits its answer.
fn awaiting(dir: &Path) -> Vec<(String, bool)> {
    let listed = nika(dir, &["trace", "ls", "--json"]);
    let doc: serde_json::Value = serde_json::from_slice(&listed.stdout).expect("json");
    let mut rows: Vec<(String, bool)> = doc["traces"]
        .as_array()
        .expect("the rows")
        .iter()
        .map(|row| {
            let name = row["name"].as_str().expect("a name").to_owned();
            (name, row["awaits_answer"].as_bool().expect("the answer"))
        })
        .collect();
    rows.sort();
    rows
}

/// The chain: the first run pauses at `first`; resumed with its answer, the
/// run pauses again at `second`. Returns the two journals, in that order.
fn paused_twice(dir: &Path) -> (String, String) {
    let run = nika(dir, &["run", "two.nika", "--no-gc"]);
    assert_eq!(run.status.code(), Some(4), "{}", text(&run.stderr));
    let first = journals(dir).pop().expect("the first pause's journal");
    let from = format!(".nika/traces/{first}");
    let again = nika(
        dir,
        &[
            "run",
            "two.nika",
            "--no-gc",
            "--resume",
            &from,
            "--answer",
            "first=true",
        ],
    );
    assert_eq!(again.status.code(), Some(4), "{}", text(&again.stderr));
    let second = (journals(dir).into_iter())
        .find(|name| *name != first)
        .expect("the second pause's journal");
    (first, second)
}

/// `rm --all` removes the answered pause and keeps, out loud, the pause
/// that waits. Resumed alone, the kept journal completes the run: the
/// three tasks settled before the second gate are cache hits, and only the
/// gate and the action it guards run.
#[test]
fn a_waiting_pause_resumes_after_rm_all_removed_the_pause_it_answered() {
    let dir = project("resumes");
    let (first, second) = paused_twice(&dir);
    let mut listed = vec![(first.clone(), false), (second.clone(), true)];
    listed.sort();
    assert_eq!(awaiting(&dir), listed);

    let removed = nika(&dir, &["trace", "rm", "--all"]);
    let said = text(&removed.stdout) + &text(&removed.stderr);
    assert!(said.contains("removed 1 trace(s)"), "{said}");
    assert!(
        said.contains(&format!(
            "{second}: this trace carries an unanswered prompt for task `second`"
        )),
        "{said}"
    );
    assert_eq!(journals(&dir), std::slice::from_ref(&second));

    let from = format!(".nika/traces/{second}");
    let resumed = nika(
        &dir,
        &[
            "run",
            "two.nika",
            "--no-gc",
            "--resume",
            &from,
            "--answer",
            "second=true",
            "--output",
            "json",
        ],
    );
    let said = text(&resumed.stderr);
    assert_eq!(resumed.status.code(), Some(0), "{said}");
    assert_eq!(text(&resumed.stdout), "{\"acted\":\"acted\"}\n");
    assert!(
        said.contains("resumed · 3 skipped (cache hit) · 2 ran live"),
        "{said}"
    );
}

/// A gate after a task that fails when the input `ok` is false, and the
/// action the gate guards.
const PASS_ON: &str = r#"nika: pass-on
inputs:
  ok: { type: bool, default: true }
permits:
  tools: ["nika:jq", "nika:prompt"]
tasks:
  before:
    invoke: { tool: "nika:jq", args: { input: "${{ inputs.ok }}", expression: 'if . then "before" else error("not ok") end' } }
  gate:
    after: { before: success }
    invoke: { tool: "nika:prompt", args: { message: "Go?" } }
  act:
    with: { ok: "${{ tasks.gate.output }}" }
    when: ${{ with.ok == true }}
    invoke: { tool: "nika:jq", args: { input: 3, expression: '"acted"' } }
outputs:
  acted: ${{ tasks.act.output }}
"#;

/// Run `nika run pass.nika --no-gc` with `args` and the exit code it must
/// end with; returns the journal the run added.
fn leg(dir: &Path, args: &[&str], code: i32) -> String {
    let before = journals(dir);
    let run = nika(dir, &[&["run", "pass.nika", "--no-gc"][..], args].concat());
    assert_eq!(run.status.code(), Some(code), "{}", text(&run.stderr));
    (journals(dir).into_iter())
        .find(|name| !before.contains(name))
        .expect("the run's journal")
}

/// The pause at `gate`, then its resume with `ok=false`, which fails at the
/// task before the gate. Returns the two journals, in that order.
fn passed_on(dir: &Path) -> (String, String) {
    std::fs::write(dir.join("pass.nika"), PASS_ON).expect("workflow");
    let pause = leg(dir, &[], 4);
    let from = format!(".nika/traces/{pause}");
    let resumed = [
        "--resume",
        &from,
        "--var",
        "ok=false",
        "--answer",
        "gate=true",
    ];
    let cut = leg(dir, &resumed, 1);
    let mut listed = vec![(pause.clone(), true), (cut.clone(), false)];
    listed.sort();
    assert_eq!(awaiting(dir), listed, "the failed run answered nothing");
    (pause, cut)
}

/// The run resumed from a resume that failed before the gate answers the
/// pause in its place. Resumed without the answer, it asks again and only
/// it waits; resumed in turn with the answer, the run completes, nothing
/// waits, and `trace rm --all` removes the whole chain.
#[test]
fn a_pause_is_passed_on_through_a_resume_that_failed_before_its_gate() {
    let dir = project("passed-on");
    let (pause, cut) = passed_on(&dir);
    let from = format!(".nika/traces/{cut}");
    let again = leg(&dir, &["--resume", &from, "--var", "ok=true"], 4);
    let mut listed = vec![
        (pause.clone(), false),
        (cut.clone(), false),
        (again.clone(), true),
    ];
    listed.sort();
    assert_eq!(
        awaiting(&dir),
        listed,
        "only the run that asked again waits"
    );

    let from = format!(".nika/traces/{again}");
    let answer = [
        "--resume",
        &from,
        "--var",
        "ok=true",
        "--answer",
        "gate=true",
    ];
    let done = leg(&dir, &answer, 0);
    let mut listed = vec![(pause, false), (cut, false), (again, false), (done, false)];
    listed.sort();
    assert_eq!(awaiting(&dir), listed, "nothing waits");

    let removed = nika(&dir, &["trace", "rm", "--all"]);
    let said = text(&removed.stdout) + &text(&removed.stderr);
    assert!(said.contains("removed 4 trace(s)"), "{said}");
    assert_eq!(journals(&dir), Vec::<String>::new());
}

/// The run resumed from a resume that failed before the gate, given the
/// answer, settles the gate and completes: the pause reads answered.
#[test]
fn a_pause_is_answered_by_a_run_resumed_from_a_failed_resume() {
    let dir = project("answered-through");
    let (pause, cut) = passed_on(&dir);
    let from = format!(".nika/traces/{cut}");
    let answer = [
        "--resume",
        &from,
        "--var",
        "ok=true",
        "--answer",
        "gate=true",
    ];
    let done = leg(&dir, &answer, 0);
    let mut listed = vec![(pause, false), (cut, false), (done, false)];
    listed.sort();
    assert_eq!(awaiting(&dir), listed, "nothing waits");
}

/// Turn the file time of the journal `name` back by `days`.
fn age(dir: &Path, name: &str, days: u64) {
    let path = dir.join(".nika").join("traces").join(name);
    let then = std::time::SystemTime::now() - std::time::Duration::from_secs(days * 86_400);
    (std::fs::File::options().write(true).open(&path))
        .and_then(|file| file.set_modified(then))
        .expect("the journal's file time");
}

/// The collection at the start of a run never removes the trace that run
/// resumes, though it is a failed run past the age cap: the collection runs
/// before the resumed run writes its journal, so nothing else on disk names
/// that trace yet. Resumed with the answer, the run completes and answers
/// the pause through it.
#[test]
fn the_collection_at_a_resumes_start_keeps_the_trace_it_resumes() {
    let dir = project("collected-at-start");
    let (pause, cut) = passed_on(&dir);
    let from = format!(".nika/traces/{pause}");
    let refail = ["--resume", &from, "--var", "ok=false"];
    let newer = leg(&dir, &refail, 1);
    age(&dir, &pause, 40);
    age(&dir, &cut, 40);
    let from = format!(".nika/traces/{cut}");
    let before = journals(&dir);
    let resumed = nika(
        &dir,
        &[
            "run",
            "pass.nika",
            "--resume",
            &from,
            "--var",
            "ok=true",
            "--answer",
            "gate=true",
        ],
    );
    assert_eq!(resumed.status.code(), Some(0), "{}", text(&resumed.stderr));
    let done = (journals(&dir).into_iter())
        .find(|name| !before.contains(name))
        .expect("the run's journal");
    let mut listed = vec![(pause, false), (cut, false), (newer, false), (done, false)];
    listed.sort();
    assert_eq!(
        awaiting(&dir),
        listed,
        "the pause is answered through the kept leg"
    );
}

/// `trace rm <leg>` of a run that passed a pause on to the run that
/// answered it refuses without `--force` (exit 3), naming the pause; with
/// `--force` it goes, and the pause waits again.
#[test]
fn trace_rm_refuses_a_run_that_links_an_answered_pause() {
    let dir = project("rm-carried");
    let (pause, cut) = passed_on(&dir);
    let from = format!(".nika/traces/{cut}");
    let answer = [
        "--resume",
        &from,
        "--var",
        "ok=true",
        "--answer",
        "gate=true",
    ];
    leg(&dir, &answer, 0);
    let before = journals(&dir);
    let refused = nika(&dir, &["trace", "rm", &cut]);
    let said = text(&refused.stdout) + &text(&refused.stderr);
    assert_eq!(refused.status.code(), Some(3), "{said}");
    assert_eq!(
        said.trim_end(),
        format!(
            "nika: {cut}: this trace links the pause {pause} to the run that answered its prompt for \
             task `gate`; without it that pause waits again — --force removes it anyway"
        )
    );
    assert_eq!(journals(&dir), before);
    let forced = nika(&dir, &["trace", "rm", &cut, "--force"]);
    assert_eq!(forced.status.code(), Some(0), "{}", text(&forced.stderr));
    let waits = (awaiting(&dir).into_iter()).find(|(name, _)| *name == pause);
    assert_eq!(waits, Some((pause, true)), "the pause waits again");
}
