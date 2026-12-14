// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! #2287: a refusal `nika run --output json` prints before any task starts
//! carries a typed code in `error.code`, never `null`, and `nika explain`
//! teaches that code. Each case runs the real binary in its own room, on a
//! workflow of one `nika:jq` task: nothing leaves the machine.

#![allow(clippy::expect_used, clippy::panic, clippy::disallowed_types)]

use std::path::Path;
use std::process::{Command, Output};

use serde_json::Value;

const HELLO: &str = "nika: hello\n\npermits:\n  tools: [\"nika:jq\"]\n\ntasks:\n  count:\n    invoke:\n      tool: \"nika:jq\"\n      args:\n        input: [1, 2, 3]\n        expression: length\n\noutputs:\n  count: ${{ tasks.count.output }}\n";

fn nika(room: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_nika"))
        .args(args)
        .env_clear()
        .env("HOME", room)
        .env("TERM", "dumb")
        .env("NIKA_KEYCHAIN", "off")
        .env("NIKA_HARNESS_HOSTS", "off")
        .current_dir(room)
        .output()
        .expect("the binary runs")
}

/// The `error.code` of the one JSON line a refusal prints on stdout.
fn code_of(output: &Output) -> String {
    let stdout = String::from_utf8_lossy(&output.stdout);
    let line = stdout.trim();
    let value: Value =
        serde_json::from_str(line).unwrap_or_else(|e| panic!("one JSON line ({e}): {line}"));
    value["error"]["code"]
        .as_str()
        .unwrap_or_else(|| panic!("a typed code, never null: {line}"))
        .to_owned()
}

fn room() -> tempfile::TempDir {
    let room = tempfile::tempdir().expect("a room");
    std::fs::write(room.path().join("hello.nika"), HELLO).expect("the workflow");
    room
}

fn assert_refused(room: &Path, args: &[&str], (code, exit): (&str, i32)) {
    let output = nika(room, args);
    assert_eq!(
        (code_of(&output).as_str(), output.status.code()),
        (code, Some(exit)),
        "{args:?}\nstderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let taught = nika(room, &["explain", code]);
    let page = String::from_utf8_lossy(&taught.stdout);
    assert!(
        taught.status.success() && page.starts_with(code) && page.contains("fix:"),
        "`nika explain {code}` teaches it:\n{page}"
    );
}

#[test]
fn a_refusal_before_any_task_carries_a_code_explain_teaches() {
    let room = room();
    let at = room.path();
    std::fs::write(at.join("not-a-journal.ndjson"), "hello\n").expect("a stray file");
    let run = |extra: &[&str]| {
        let mut args = vec!["run", "hello.nika", "--output", "json"];
        args.extend_from_slice(extra);
        nika(at, &args)
    };
    let refused = |extra: &[&str], code: &str| {
        let mut args = vec!["run", "hello.nika", "--output", "json"];
        args.extend_from_slice(extra);
        assert_refused(at, &args, (code, 3));
    };

    assert_refused(
        at,
        &["run", "absent.nika", "--output", "json"],
        ("workflow_unreadable", 3),
    );
    refused(&["--resume", "absent.ndjson"], "resume_unreadable");
    let mut stray = vec!["run", "hello.nika", "--output", "json"];
    stray.extend_from_slice(&["--resume", "not-a-journal.ndjson"]);
    assert_refused(at, &stray, ("resume_chain_broken", 2));
    refused(&["--answer", "no-equals-sign"], "answer_refused");
    let unsigned = run(&["--require-signature"]);
    let code = code_of(&unsigned);
    assert!(
        ["signature_missing", "signature_key_unknown"].contains(&code.as_str())
            && unsigned.status.code() == Some(2),
        "an unsigned file under --require-signature: {code} {:?}",
        unsigned.status
    );
}

/// The issue's first case: a journal resumed from a copy of the project that
/// wrote it is refused as another project's, under its own code.
#[test]
fn a_journal_from_another_project_is_refused_under_its_code() {
    let first = room();
    let ran = nika(first.path(), &["run", "hello.nika", "--output", "json"]);
    assert!(
        ran.status.success(),
        "the first run: {}",
        String::from_utf8_lossy(&ran.stderr)
    );
    let traces = first.path().join(".nika/traces");
    let journal = std::fs::read_dir(&traces)
        .expect("the trace store")
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .find(|path| path.extension().is_some_and(|ext| ext == "ndjson"))
        .expect("a journal");
    let name = journal.file_name().expect("a name").to_owned();

    let second = room();
    let copied = second.path().join(".nika/traces");
    std::fs::create_dir_all(&copied).expect("the copy's store");
    std::fs::copy(&journal, copied.join(&name)).expect("the journal copied");
    let resumed = format!(".nika/traces/{}", name.to_string_lossy());
    assert_refused(
        second.path(),
        &[
            "run",
            "hello.nika",
            "--output",
            "json",
            "--resume",
            &resumed,
        ],
        ("resume_foreign_project", 3),
    );
}
