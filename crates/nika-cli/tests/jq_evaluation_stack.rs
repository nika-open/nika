// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
#![allow(clippy::expect_used, clippy::panic)]
// This suite's whole job is the real binary: `Command` is the instrument.
#![allow(clippy::disallowed_types, clippy::disallowed_methods)]

//! A jq program that recurses too deep, at the real binary: the task fails with its code and the
//! run settles, where the process used to end on a signal with no error and no trace of why.
//!
//! Three doors evaluate jq in this binary and each is asked here: the `nika:jq` tool, an
//! `extract:` binding, and the isolated helper a rehearsal starts (`nika __nika-jq-eval`). The
//! programs are short, so the bound on a program's text admits them and `nika check` passes them:
//! what stops them is the stack one evaluation is given.

use std::io::Write as _;
use std::path::Path;
use std::process::{Output, Stdio};

use serde_json::{Value, json};

#[path = "support/hostless.rs"]
mod hostless;

/// A definition that calls itself, not in tail position: it never returns.
const ENDLESS: &str = "def f: 1 + f; f";
/// A recursion as deep as its input, given a million.
const AS_DEEP_AS_ITS_INPUT: &str = "def down: if . == 0 then 0 else (. - 1 | down) + 1 end; down";

/// What a stopped evaluation says, after the door's own prefix.
const STOPPED: &str = "jq evaluation stopped — the program recursed deeper than the 16 MiB of \
                       stack one jq evaluation is given";
const REPAIR_END: &str = "or split the step across tasks";

/// The binary in `dir`, with a home of its own under it and the keychain off: the run reads
/// and writes nothing of the person who runs the suite.
fn nika(dir: &Path, args: &[&str]) -> Output {
    let home = dir.join("home");
    std::fs::create_dir_all(&home).expect("a home");
    hostless::command(env!("CARGO_BIN_EXE_nika"))
        .args(args)
        .env("HOME", home)
        .env("NIKA_KEYCHAIN", "off")
        .current_dir(dir)
        .output()
        .expect("the binary runs")
}

/// Every frame `nika run --json` wrote, in order.
fn frames(output: &Output) -> Vec<Value> {
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| serde_json::from_str(line).unwrap_or_else(|e| panic!("{e}: {line}")))
        .collect()
}

/// The value of `key` among the `fields` of an event frame.
fn field<'a>(frame: &'a Value, key: &str) -> Option<&'a str> {
    frame["fields"]
        .as_array()?
        .iter()
        .find(|field| field["key"] == key)
        .and_then(|field| field["value"].as_str())
}

/// The one frame of `kind` that names `task`.
fn task_frame<'a>(frames: &'a [Value], kind: &str, task: &str) -> &'a Value {
    frames
        .iter()
        .find(|frame| frame["kind"] == kind && field(frame, "task") == Some(task))
        .unwrap_or_else(|| panic!("no {kind} frame for {task} in {frames:#?}"))
}

/// Run `source` and hold what every stopped evaluation shares: the process ended by its own
/// exit, with the code of a failed run, after a `run_settled` frame that names the failed task,
/// and its journal holds the run's own terminal record with `code`. Returns the frames.
fn runs_to_a_failure_of(source: &str, task: &str, code: &str) -> Vec<Value> {
    let dir = tempfile::tempdir().expect("a directory");
    std::fs::write(dir.path().join("deep.nika"), source).expect("the workflow");
    let checked = nika(dir.path(), &["check", "deep.nika"]);
    assert!(
        checked.status.success(),
        "the program is short and compiles: check passes it\n{}{}",
        String::from_utf8_lossy(&checked.stdout),
        String::from_utf8_lossy(&checked.stderr)
    );
    let ran = nika(dir.path(), &["run", "deep.nika", "--json"]);
    let said = format!(
        "{}\n{}",
        String::from_utf8_lossy(&ran.stdout),
        String::from_utf8_lossy(&ran.stderr)
    );
    // A process a signal ended has no exit code at all.
    assert_eq!(
        ran.status.code(),
        Some(1),
        "a failed run, not a signal: {said}"
    );
    let frames = frames(&ran);
    let settled = frames.last().expect("a verdict frame");
    assert_eq!(settled["kind"], "run_settled", "{said}");
    assert_eq!(settled["status"], "failed", "{said}");
    assert_eq!(settled["error"]["task"], task, "{said}");
    // The run closed its journal: the trace on disk holds the run's own terminal record.
    let traces = dir.path().join(".nika").join("traces");
    let journal = std::fs::read_dir(&traces)
        .expect("the run recorded a trace")
        .flatten()
        .map(|entry| entry.path())
        .find(|path| path.extension().is_some_and(|x| x == "ndjson"))
        .expect("one journal");
    let journal = std::fs::read_to_string(journal).expect("the journal reads");
    let records: Vec<Value> = journal
        .lines()
        .map(|line| serde_json::from_str(line).expect("a record"))
        .collect();
    let ended = records
        .iter()
        .find(|record| record["kind"] == "workflow_failed")
        .unwrap_or_else(|| panic!("no terminal record in the journal: {journal}"));
    assert_eq!(field(ended, "status"), Some("failed"), "{ended}");
    assert_eq!(field(ended, "error_task"), Some(task), "{ended}");
    assert_eq!(field(ended, "error_code"), Some(code), "{ended}");
    frames
}

/// `nika:jq` beside an ordinary step: the deep task fails with `NIKA-BUILTIN-JQ-001` and the
/// repair, the ordinary one completes in the same process, and the run settles failed.
#[test]
fn a_jq_task_that_recurses_too_deep_fails_its_task_and_the_run_settles() {
    for (program, input) in [(ENDLESS, "null"), (AS_DEEP_AS_ITS_INPUT, "1000000")] {
        let source = format!(
            "nika: deep-jq-task\n\
             permits:\n  tools: [\"nika:jq\"]\n\
             tasks:\n  \
               plain:\n    \
                 invoke:\n      \
                   tool: \"nika:jq\"\n      \
                   args: {{ input: [1, 2], expression: 'map(. + 1)' }}\n  \
               deep:\n    \
                 with: {{ rows: \"${{{{ tasks.plain.output }}}}\" }}\n    \
                 invoke:\n      \
                   tool: \"nika:jq\"\n      \
                   args: {{ input: {input}, expression: '{program}' }}\n"
        );
        let frames = runs_to_a_failure_of(&source, "deep", "NIKA-BUILTIN-JQ-001");
        task_frame(&frames, "task_completed", "plain");
        let failed = task_frame(&frames, "task_failed", "deep").to_string();
        assert!(
            failed.contains("NIKA-BUILTIN-JQ-001")
                && failed.contains(STOPPED)
                && failed.contains(REPAIR_END),
            "{program}: {failed}"
        );
    }
}

/// An `extract:` binding over a task that succeeded: the binding's program recurses too deep,
/// the task fails with `NIKA-VAR-004`, the binding's name and the repair, and the run settles.
#[test]
fn a_binding_that_recurses_too_deep_fails_its_task_and_the_run_settles() {
    for program in [ENDLESS, AS_DEEP_AS_ITS_INPUT] {
        let source = format!(
            "nika: deep-binding\n\
             permits:\n  tools: [\"nika:jq\"]\n\
             tasks:\n  \
               count:\n    \
                 invoke:\n      \
                   tool: \"nika:jq\"\n      \
                   args: {{ input: null, expression: '1000000' }}\n    \
                 extract:\n      \
                   total: '{program}'\n"
        );
        let frames = runs_to_a_failure_of(&source, "count", "NIKA-VAR-004");
        let failed = task_frame(&frames, "task_failed", "count").to_string();
        assert!(
            failed.contains("NIKA-VAR-004")
                && failed.contains(&format!("output binding `total` · {STOPPED}"))
                && failed.contains(REPAIR_END),
            "{program}: {failed}"
        );
    }
}

/// The isolated helper, started as a rehearsal starts it and given one framed request: it
/// answers the builtin's own failure in one frame and exits 0. A helper this program ended
/// answered nothing, and its rehearsal reported a bound where the program was at fault.
#[test]
fn the_isolated_helper_answers_a_deep_recursion_and_exits_zero() {
    for (program, input) in [
        (ENDLESS, json!(null)),
        (AS_DEEP_AS_ITS_INPUT, json!(1_000_000)),
    ] {
        let call = json!({ "input": input, "expression": program });
        let request = nika_builtin::data::jq_frame(&nika_builtin::data::jq_request_bytes(&call, 0));
        let home = tempfile::tempdir().expect("a home");
        let mut helper = hostless::command(env!("CARGO_BIN_EXE_nika"))
            .arg(nika_builtin::data::JQ_HELPER_WORD)
            .env("HOME", home.path())
            .env("NIKA_KEYCHAIN", "off")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("the helper starts");
        helper
            .stdin
            .take()
            .expect("its stdin")
            .write_all(&request)
            .expect("the request is written");
        let ended = helper.wait_with_output().expect("the helper ends");
        let said = String::from_utf8_lossy(&ended.stderr);
        assert_eq!(ended.status.code(), Some(0), "{program}: {said}");
        assert!(
            said.is_empty(),
            "{program}: the stop prints nothing: {said}"
        );
        let answer: Value = serde_json::from_slice(
            nika_builtin::data::jq_unframe(&ended.stdout).expect("exactly one frame"),
        )
        .expect("an answer");
        assert_eq!(answer["code"], "NIKA-BUILTIN-JQ-001", "{answer}");
        assert_eq!(answer["transient"], false, "{answer}");
        let message = answer["message"].as_str().expect("a message");
        assert!(
            message.starts_with(STOPPED) && message.ends_with(REPAIR_END),
            "{program}: {message}"
        );
    }
}
