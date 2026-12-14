// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
#![allow(clippy::expect_used, clippy::panic, clippy::disallowed_types)]

//! #2273 · #2275: a fan spaces the starts of its items (`for_each.min_interval`)
//! and bounds itself in time (`for_each.deadline`), on the real binary and the
//! system clock. No provider, credentials or shell.

use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

fn command(room: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_nika"));
    command
        .current_dir(room)
        .env_clear()
        .env("HOME", room.join("home"))
        .env("PATH", "/usr/bin:/bin")
        .env("NIKA_KEYCHAIN", "off")
        .env("NO_COLOR", "1");
    command
}

fn room(name: &str, workflow: &str) -> PathBuf {
    let room = std::env::temp_dir().join(format!("nika-fan-pace-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&room);
    std::fs::create_dir_all(room.join("home")).expect("room");
    std::fs::write(room.join(format!("{name}.nika")), workflow).expect("workflow");
    room
}

fn run(room: &Path, name: &str) -> (std::process::Output, Duration) {
    let started = Instant::now();
    let output = command(room)
        .args(["run", &format!("{name}.nika"), "--output", "json"])
        .output()
        .expect("nika run");
    (output, started.elapsed())
}

/// Milliseconds since the epoch of an RFC 3339 instant `nika:date` printed.
fn millis(stamp: &Value) -> i64 {
    let text = stamp.as_str().expect("a stamp");
    let parsed = text
        .parse::<jiff::Timestamp>()
        .unwrap_or_else(|e| panic!("{text}: {e}"));
    parsed.as_millisecond()
}

#[test]
fn min_interval_spaces_the_starts_of_the_items() {
    let workflow = "nika: paced\nrun: { clock: system }\npermits: { tools: [\"nika:date\"] }\ntasks:\n  stamps:\n    for_each: { items: [\"a\", \"b\", \"c\"], max_parallel: 3, min_interval: \"300ms\" }\n    invoke: { tool: \"nika:date\", args: { op: now } }\noutputs:\n  stamps: ${{ tasks.stamps.output }}\n";
    let room = room("paced", workflow);
    let (output, _) = run(&room, "paced");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let outputs: Value = serde_json::from_slice(&output.stdout).expect("outputs");
    let mut stamps: Vec<i64> = outputs["stamps"]
        .as_array()
        .expect("three stamps")
        .iter()
        .map(millis)
        .collect();
    stamps.sort_unstable();
    assert_eq!(stamps.len(), 3);
    for pair in stamps.windows(2) {
        assert!(
            pair[1] - pair[0] >= 250,
            "three parallel items start 300ms apart: {stamps:?}"
        );
    }
    let _ = std::fs::remove_dir_all(room);
}

#[test]
fn the_deadline_bounds_the_whole_fan() {
    let workflow = "nika: bounded\nrun: { clock: system }\npermits: { tools: [\"nika:wait\"] }\ntasks:\n  each:\n    for_each: { items: [\"a\", \"b\", \"c\"], max_parallel: 1, deadline: \"1500ms\" }\n    timeout: \"5s\"\n    invoke: { tool: \"nika:wait\", args: { duration: \"1s\" } }\n";
    let room = room("bounded", workflow);
    let (output, elapsed) = run(&room, "bounded");
    assert!(!output.status.success(), "the fan does not finish in time");
    assert!(
        elapsed < Duration::from_millis(2800),
        "three waits of 1s would take 3s; the deadline stops at 1.5s: {elapsed:?}"
    );
    let envelope: Value = serde_json::from_slice(&output.stdout).expect("envelope");
    assert_eq!(envelope["error"]["code"], "NIKA-TIMEOUT-001", "{envelope}");
    let message = envelope["error"]["message"].as_str().unwrap_or_default();
    assert!(
        message.contains("deadline of 1500 ms") && message.contains("1 of 3 items settled"),
        "{message}"
    );

    let traces: Vec<PathBuf> = std::fs::read_dir(room.join(".nika/traces"))
        .expect("trace dir")
        .filter_map(Result::ok)
        .map(|file| file.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "ndjson"))
        .collect();
    assert_eq!(traces.len(), 1, "one run, one journal");
    let read = command(&room)
        .args(["trace", "outputs", "--json"])
        .arg(&traces[0])
        .output()
        .expect("trace outputs");
    let document: Value = serde_json::from_slice(&read.stdout).expect("outputs json");
    let statuses: Vec<&str> = document["tasks"][0]["items"]
        .as_array()
        .expect("the item table")
        .iter()
        .map(|row| row["status"].as_str().unwrap_or_default())
        .collect();
    assert_eq!(statuses, ["ok", "cancelled", "never_started"]);
    let _ = std::fs::remove_dir_all(room);
}
