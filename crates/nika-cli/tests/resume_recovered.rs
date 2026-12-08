// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
#![allow(clippy::expect_used, clippy::disallowed_types)] // drives the real binary

//! On resume, a task recovered from another task's output runs again; one recovered from a
//! constant or from its own bindings is served from the journal.

use std::path::{Path, PathBuf};

#[path = "support/hostless.rs"]
mod hostless;

fn run(root: &Path, args: &[&str]) -> String {
    let out = hostless::command(env!("CARGO_BIN_EXE_nika"))
        .args(["run", "w.nika", "--no-gc"])
        .args(args)
        .current_dir(root)
        .env("HOME", root.join("home"))
        .env("NIKA_KEYCHAIN", "off")
        .env_remove("NIKA_NO_TRACE_FILE")
        .stdin(std::process::Stdio::null())
        .output()
        .expect("nika runs");
    let said = String::from_utf8_lossy(&out.stderr).into_owned();
    assert!(out.status.success(), "{said}");
    said
}

fn traces(root: &Path) -> Vec<PathBuf> {
    (std::fs::read_dir(root.join(".nika/traces")).expect("traces"))
        .filter_map(|entry| Some(entry.ok()?.path()))
        .filter(|path| path.extension().is_some_and(|ext| ext == "ndjson"))
        .collect()
}

/// Two tasks: a `seed` that yields `value`, and a `page` that always fails and recovers.
fn workflow(value: &str, recover: &str, saves: bool) -> String {
    let save = if saves {
        "  save:\n    with: { page: \"${{ tasks.page.output }}\" }\n    invoke:\n      tool: \"nika:write\"\n      args: { path: \"./out/x\", content: \"${{ with.page }}\" }\n"
    } else {
        ""
    };
    format!(
        "nika: w\npermits: {{ tools: [\"nika:jq\", \"nika:write\"], fs: {{ write: [\"./out/**\"] }} }}\ntasks:\n  seed:\n    invoke:\n      tool: \"nika:jq\"\n      args: {{ expression: \".v\", input: {{ v: \"{value}\" }} }}\n  page:\n    invoke:\n      tool: \"nika:jq\"\n      args: {{ expression: \"error(\\\"x\\\")\", input: {{}} }}\n    with: {{ own: \"bound\" }}\n    on_error: {{ recover: \"{recover}\" }}\n{save}"
    )
}

/// Run the first version, edit its `seed` and resume; what was saved, and the resumed journal.
fn edited_and_resumed(recover: &str) -> (String, String) {
    let dir = tempfile::tempdir().expect("tmp");
    let root = dir.path().canonicalize().expect("root");
    std::fs::create_dir(root.join("home")).expect("home");
    std::fs::write(root.join("w.nika"), workflow("first", recover, false)).expect("workflow");
    run(&root, &[]);
    let first = traces(&root).pop().expect("a trace");
    std::fs::write(root.join("w.nika"), workflow("second", recover, true)).expect("workflow");
    run(&root, &["--resume", &first.to_string_lossy()]);
    let resumed = (traces(&root).into_iter())
        .find(|trace| *trace != first)
        .expect("the resumed run's trace");
    (
        std::fs::read_to_string(root.join("out/x")).expect("saved"),
        std::fs::read_to_string(resumed).expect("journal"),
    )
}

#[test]
fn a_task_recovered_from_an_expression_runs_again() {
    let (saved, journal) = edited_and_resumed("${{ tasks.seed.output }}");
    assert_eq!(saved, "second", "the source of the recovery changed");
    assert!(!journal.contains("task_cache_hit"), "{journal}");
}

#[test]
fn a_task_recovered_from_a_constant_or_its_own_bindings_is_served() {
    for (recover, value) in [("kept", "kept"), ("${{ with.own }}", "bound")] {
        served(recover, value);
    }
}

fn served(recover: &str, value: &str) {
    let (saved, journal) = edited_and_resumed(recover);
    assert_eq!(saved, value);
    assert_eq!(
        journal.matches("\"task_cache_hit\"").count(),
        1,
        "{journal}"
    );
}
