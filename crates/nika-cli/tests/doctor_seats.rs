// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
#![cfg(unix)]
#![allow(clippy::expect_used, clippy::panic)]
// This test's job is to execute the real binary under a PATH it builds, the
// carve-out class of bin_smoke.rs.
#![allow(clippy::disallowed_types)]

//! `nika doctor --seats` (#2018) end to end and hermetic: the built binary
//! with an empty environment, `NIKA_HARNESS_HOSTS=off`, a scratch home and a
//! PATH holding only stub host programs, each of which leaves a mark when it
//! is started. With the switch off no seat is ready, so the command reads no
//! seat, opens no session and starts none of the stubs.

use std::path::PathBuf;
use std::process::{Command, Output};

/// A scratch machine: a home, and a `bin/` of host stubs that mark `started`.
struct Machine {
    root: tempfile::TempDir,
}

impl Machine {
    fn new() -> Self {
        use std::os::unix::fs::PermissionsExt as _;
        let root = tempfile::tempdir().expect("scratch");
        std::fs::create_dir(root.path().join("home")).expect("home");
        let bin = root.path().join("bin");
        std::fs::create_dir(&bin).expect("bin");
        let marker = root.path().join("started");
        let mark = format!("echo \"$0 $*\" >> '{}'", marker.display());
        for name in host_programs() {
            let file = bin.join(name);
            let stub = format!("#!/bin/sh\n{mark}\nexit 1\n");
            std::fs::write(&file, stub).expect("stub");
            let mode = std::fs::Permissions::from_mode(0o755);
            std::fs::set_permissions(&file, mode).expect("chmod");
        }
        Self { root }
    }

    fn dir(&self, name: &str) -> PathBuf {
        self.root.path().join(name)
    }

    /// The built binary with `args`, nothing inherited from the suite.
    fn run(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_nika"))
            .args(args)
            .env_clear()
            .env("NIKA_HARNESS_HOSTS", "off")
            .env("HOME", self.dir("home"))
            .env("PATH", self.dir("bin"))
            .env("NIKA_KEYCHAIN", "off")
            .env("NO_COLOR", "1")
            .current_dir(self.dir("home"))
            .output()
            .expect("the built binary runs")
    }

    /// No stub host program was started.
    fn assert_nothing_started(&self) {
        let marker = self.dir("started");
        let started = std::fs::read_to_string(&marker).unwrap_or_default();
        assert!(!marker.exists(), "a host program was started: {started}");
    }
}

/// Every program a seat is detected or spoken to through, plus the launchers
/// an adapter could be started with.
fn host_programs() -> Vec<&'static str> {
    let mut names: Vec<&'static str> = nika_types::access::HarnessRuntime::ALL
        .iter()
        .flat_map(|runtime| [runtime.detect_bin, runtime.acp_bin])
        .collect();
    names.extend(["npx", "node", "bunx", "uvx"]);
    names.sort_unstable();
    names.dedup();
    names
}

fn code(out: &Output) -> Option<i32> {
    out.status.code()
}

fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

/// The whole of stdout as one JSON object.
fn json(out: &Output) -> serde_json::Value {
    let text = stdout(out);
    match serde_json::from_str(text.trim()) {
        Ok(value) => value,
        Err(error) => panic!("stdout is not one JSON object ({error}): {text}"),
    }
}

#[cfg(feature = "access-harness")]
#[test]
fn with_no_ready_seat_a_bare_seats_reads_nothing_and_starts_nothing() {
    let machine = Machine::new();
    let out = machine.run(&["doctor", "--seats"]);
    assert_eq!(code(&out), Some(0), "{}", stderr(&out));
    let text = stdout(&out);
    let none = "no detected, signed-in seat to read";
    assert!(text.contains(none), "{text}");
    assert!(!text.contains("one session per seat"), "{text}");
    let out = machine.run(&["doctor", "--seats", "--json"]);
    assert_eq!(code(&out), Some(0), "{}", stderr(&out));
    assert_eq!(
        json(&out),
        serde_json::json!({ "schema": "nika/seat-offers@1", "seats": [] })
    );
    machine.assert_nothing_started();
}

#[cfg(feature = "access-harness")]
#[test]
fn an_unknown_seat_exits_3_in_words_on_stderr_or_as_one_json_object() {
    let machine = Machine::new();
    let out = machine.run(&["doctor", "--seats", "nope"]);
    assert_eq!(code(&out), Some(3));
    let text = stdout(&out);
    assert!(text.is_empty(), "words go to stderr: {text}");
    let err = stderr(&out);
    let refused = "nika: no seat `nope` · the seats this binary knows: ";
    assert!(err.contains(refused), "{err}");
    assert!(err.contains("codex"), "the known seats are named: {err}");
    let out = machine.run(&["doctor", "--seats", "nope", "--json"]);
    assert_eq!(code(&out), Some(3));
    let value = json(&out);
    assert_eq!(value["schema"], "nika/seat-offers@1");
    assert_eq!(value["error"]["code"], "NIKA-1802");
    let reason = value["error"]["reason"].as_str().expect("a reason");
    assert!(reason.starts_with("no seat `nope`"), "{reason}");
    assert!(value.get("seats").is_none(), "{value}");
    machine.assert_nothing_started();
}

#[cfg(feature = "access-harness")]
#[test]
fn a_named_seat_that_is_not_ready_exits_3_and_starts_nothing() {
    let machine = Machine::new();
    let out = machine.run(&["doctor", "--seats", "codex"]);
    assert_eq!(code(&out), Some(3));
    let err = stderr(&out);
    assert!(err.contains("seat `codex` is not ready"), "{err}");
    let out = machine.run(&["doctor", "--seats", "codex", "--json"]);
    assert_eq!(code(&out), Some(3));
    let value = json(&out);
    assert_eq!(value["error"]["code"], "NIKA-1803");
    machine.assert_nothing_started();
}

#[cfg(not(feature = "access-harness"))]
#[test]
fn a_build_without_agent_seats_refuses_seats_instead_of_running_the_doctor() {
    let machine = Machine::new();
    let out = machine.run(&["doctor", "--seats"]);
    assert_eq!(code(&out), Some(3));
    let err = stderr(&out);
    let refused = "nika: this build of nika has no agent seats";
    assert!(err.contains(refused), "{err}");
    let out = machine.run(&["doctor", "--seats", "codex", "--json"]);
    assert_eq!(code(&out), Some(3));
    let value = json(&out);
    assert_eq!(value["schema"], "nika/seat-offers@1");
    assert_eq!(value["error"]["code"], "NIKA-1803");
    machine.assert_nothing_started();
}

#[test]
fn seats_refuses_ping_and_verbose_at_the_parse() {
    let machine = Machine::new();
    for args in [
        ["doctor", "--seats", "--ping"],
        ["doctor", "--seats", "--verbose"],
    ] {
        let out = machine.run(&args);
        assert_eq!(code(&out), Some(2), "{args:?}: {}", stderr(&out));
        let err = stderr(&out);
        assert!(err.contains("cannot be used with"), "{args:?}: {err}");
    }
    machine.assert_nothing_started();
}
