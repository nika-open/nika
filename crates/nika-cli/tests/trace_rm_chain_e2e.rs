// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
#![allow(clippy::expect_used, clippy::panic)]
// This suite executes the real `nika` binary (CARGO_BIN_EXE): its whole job
// is the binary contract, so it spawns processes (the same sanctioned
// carve-out as resume_e2e.rs).
#![allow(clippy::disallowed_types)]

//! #1968 · `nika trace rm --all` on a chain of pauses.
//!
//! A run that pauses twice leaves two journals: the first pause, answered,
//! and the run that continued it and waits at the second gate. `rm --all`
//! removes the answered pause and keeps the one that waits. This suite
//! establishes what the kept journal is worth alone: it resumes, and the
//! tasks the removed journal had settled are served from the kept one.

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

/// The journals the project holds, by name.
fn journals(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir.join(".nika").join("traces"))
        .expect("trace dir")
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
