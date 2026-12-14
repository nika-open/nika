// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
#![allow(clippy::expect_used)]
#![allow(clippy::disallowed_types)]

//! #2285 · a run's `run_settled` envelope names the traces its start removed.

use std::path::Path;

#[path = "support/hostless.rs"]
mod hostless;

const WORKFLOW: &str = r#"
nika: gc-settled
permits:
  tools: ["nika:jq"]
tasks:
  said:
    invoke:
      tool: "nika:jq"
      args: { input: 1, expression: "." }
outputs:
  said: ${{ tasks.said.output }}
"#;

/// One `nika run --json` with a keep window of one; its last line, parsed.
fn settled(dir: &Path, extra: &[&str]) -> serde_json::Value {
    let home = dir.join("home");
    std::fs::create_dir_all(&home).expect("isolated home");
    let out = hostless::command(env!("CARGO_BIN_EXE_nika"))
        .env("HOME", &home)
        .env("NIKA_TRACE_KEEP", "1")
        .args(["run", "gc.nika", "--json", "--color", "never"])
        .args(extra)
        .current_dir(dir)
        .output()
        .expect("binary runs");
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8(out.stdout).expect("utf8");
    let first: serde_json::Value =
        serde_json::from_str(stdout.lines().next().expect("a first line")).expect("json");
    assert_ne!(
        first["kind"], "trace_gc",
        "the stream stays the journal: {first}"
    );
    let last: serde_json::Value =
        serde_json::from_str(stdout.lines().last().expect("a last line")).expect("json");
    assert_eq!(last["kind"], "run_settled", "{last}");
    last
}

fn traces(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir.join(".nika/traces"))
        .expect("trace dir")
        .filter_map(Result::ok)
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.ends_with(".ndjson"))
        .collect();
    names.sort();
    names
}

#[test]
fn the_settlement_names_the_traces_the_start_removed() {
    let dir = tempfile::Builder::new()
        .prefix("nika-trace-gc-settled-")
        .tempdir()
        .expect("run dir");
    std::fs::write(dir.path().join("gc.nika"), WORKFLOW).expect("workflow");

    let first = settled(dir.path(), &[]);
    assert_eq!(
        first["trace_gc"],
        serde_json::json!({"ran": false, "dir": ".nika/traces", "removed": []}),
        "no trace folder yet, so no collection ran: {first}"
    );
    let second = settled(dir.path(), &[]);
    assert_eq!(second["trace_gc"]["ran"], true, "{second}");
    assert_eq!(
        second["trace_gc"]["removed"],
        serde_json::json!([]),
        "{second}"
    );

    let before = traces(dir.path());
    assert!(before.len() >= 2, "two runs kept two traces: {before:?}");
    let third = settled(dir.path(), &[]);
    let after = traces(dir.path());
    let removed: Vec<String> = third["trace_gc"]["removed"]
        .as_array()
        .expect("a list")
        .iter()
        .map(|name| name.as_str().expect("a name").to_owned())
        .collect();
    assert!(!removed.is_empty(), "{third}");
    for name in &removed {
        assert!(
            before.contains(name),
            "a removed name was a trace: {name} · {before:?}"
        );
        assert!(
            !after.contains(name),
            "a removed name is gone: {name} · {after:?}"
        );
    }

    let skipped = settled(dir.path(), &["--no-gc"]);
    assert_eq!(
        skipped["trace_gc"],
        serde_json::json!({"ran": false, "dir": ".nika/traces", "removed": []}),
        "--no-gc collects nothing and says so: {skipped}"
    );
}
