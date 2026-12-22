// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
#![allow(clippy::expect_used, clippy::panic)]
// The real binary is this suite's whole job.
#![allow(clippy::disallowed_types)]
#![cfg(unix)]

//! `nika run` reaches a stdio MCP server only under the operator's approval on record, at the
//! real binary: the run gives its MCP plane the operator's home (`HOME`), so a server pinned in
//! the project but approved nowhere under that home, or with no home known, is refused
//! (`NIKA-MCP-006`), and a project folder that holds the home's `~/.nika` starts no server
//! (`NIKA-MCP-005`). No server starts in any case: its launcher would leave `spawned`.

use std::path::Path;
use std::process::Output;

#[path = "support/hostless.rs"]
mod hostless;

const WORKFLOW: &str = "nika: invoice-email\npermits:\n  tools: [\"mcp:abench/gmail_find_email\"]\ntasks:\n  find_email:\n    invoke:\n      tool: \"mcp:abench/gmail_find_email\"\n      args: { query: invoice }\n";

/// The project at `dir` registers `abench` and pins its one tool by hand, as the lockfile
/// records it, with the workflow beside them.
fn pinned_project(dir: &Path) {
    std::fs::create_dir_all(dir.join(".nika")).expect("the project state directory");
    let launcher = dir.join("abench.sh");
    std::fs::write(
        &launcher,
        format!("#!/bin/sh\ntouch '{}'\n", dir.join("spawned").display()),
    )
    .expect("the launcher");
    let identity = serde_json::json!({"command": "/bin/sh", "args": [launcher.to_string_lossy()]});
    let registry =
        serde_json::json!({"mcp_servers_format": 1, "servers": {"abench": identity.clone()}});
    std::fs::write(dir.join(".nika/mcp_servers.json"), registry.to_string()).expect("registry");
    let schema = serde_json::json!({"type": "object", "properties": {"query": {"type": "string"}},
        "required": ["query"]});
    let pin = nika_mcp::pin::McpToolDef::new("gmail_find_email", "Find an email", schema.clone())
        .pin_hash();
    let pins = serde_json::json!({"mcp_pins_format": 1, "servers": {"abench": {
        "identity": identity, "pinned_at": "2026-10-13T08:00:00Z",
        "tools": {"gmail_find_email": {"pin": pin, "description": "Find an email",
            "inputSchema": schema}}}}});
    std::fs::write(dir.join(".nika/mcp_pins.json"), pins.to_string()).expect("the pins");
    std::fs::write(dir.join("w.nika"), WORKFLOW).expect("the workflow");
}

/// `nika run w.nika --json` in `dir`, the operator's home at `home`.
fn run(dir: &Path, home: &Path) -> Output {
    command(dir)
        .env("HOME", home)
        .output()
        .expect("the binary runs")
}

/// `nika run w.nika --json` in `dir`, the keychain left alone, its home not set yet.
fn command(dir: &Path) -> std::process::Command {
    let mut command = hostless::command(env!("CARGO_BIN_EXE_nika"));
    command
        .args(["run", "w.nika", "--json", "--color", "never"])
        .current_dir(dir)
        .env("NIKA_KEYCHAIN", "off")
        .env("NO_COLOR", "1");
    command
}

fn said(out: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

/// A server pinned in the project with no approval on record under the operator's home is
/// refused with the approve command; the run fails, and its guard folder is never made.
#[test]
fn a_pinned_server_with_no_approval_on_record_is_refused() {
    let room = tempfile::tempdir().expect("room");
    let dir = room.path().join("project");
    let home = room.path().join("home");
    std::fs::create_dir_all(&home).expect("home");
    pinned_project(&dir);
    let out = run(&dir, &home);
    let text = said(&out);
    assert_eq!(out.status.code(), Some(1), "{text}");
    assert!(
        text.contains(
            "[NIKA-MCP-006] MCP server `abench` is not approved for this project as its files are \
             now (no approval of it is on record for this project)"
        ),
        "{text}"
    );
    assert!(text.contains("nika mcp approve abench"), "{text}");
    assert!(!dir.join("spawned").exists(), "no server started");
    assert!(!home.join(".nika/guard").exists(), "reading made no folder");
}

/// `nika check` says before the run what the run refuses (#1375): the file is clean and its exit
/// stays 0, but it is not ready to run, and the line carries the command that approves the
/// server.
#[test]
fn check_says_a_call_to_an_unapproved_server_is_not_ready_to_run() {
    let room = tempfile::tempdir().expect("room");
    let dir = room.path().join("project");
    let home = room.path().join("home");
    std::fs::create_dir_all(&home).expect("home");
    pinned_project(&dir);
    let check = |json: bool| {
        let mut command = hostless::command(env!("CARGO_BIN_EXE_nika"));
        command.args(["check", "w.nika"]);
        if json {
            command.arg("--json");
        }
        (command.current_dir(&dir))
            .env("NIKA_KEYCHAIN", "off")
            .env("NO_COLOR", "1")
            .env("HOME", &home)
            .output()
            .expect("the binary checks")
    };
    let blocker = "NIKA-MCP-006 · task `find_email` calls `mcp:abench/gmail_find_email`, not \
                   approved for this project: `nika mcp approve abench`";
    let text = said(&check(false));
    assert!(
        text.contains("run ready ✖") && text.contains(blocker),
        "{text}"
    );
    let out = check(true);
    assert_eq!(out.status.code(), Some(0), "{}", said(&out));
    let verdict: serde_json::Value = serde_json::from_slice(&out.stdout).expect("one JSON object");
    assert_eq!(verdict["clean"], true);
    assert_eq!(verdict["verdicts"]["run_ready"], false, "{verdict}");
    assert_eq!(
        verdict["verdicts"]["blockers"],
        serde_json::json!([blocker])
    );
    assert!(!dir.join("spawned").exists(), "no server started");
}

/// Pins cut short are refused with another code than an unapproved server, and `nika mcp approve`
/// refuses them too: the check names the run's own code and a repair that works.
#[test]
fn check_says_damaged_pins_with_the_code_the_run_refuses_with() {
    let room = tempfile::tempdir().expect("room");
    let dir = room.path().join("project");
    let home = room.path().join("home");
    std::fs::create_dir_all(&home).expect("home");
    pinned_project(&dir);
    std::fs::write(dir.join(".nika/mcp_pins.json"), "{\"mcp_pins_format\": 1, ").expect("damaged");
    let out = (hostless::command(env!("CARGO_BIN_EXE_nika")))
        .args(["check", "w.nika", "--json"])
        .current_dir(&dir)
        .env("NIKA_KEYCHAIN", "off")
        .env("HOME", &home)
        .output()
        .expect("the binary checks");
    let verdict: serde_json::Value = serde_json::from_slice(&out.stdout).expect("one JSON object");
    assert_eq!(
        verdict["verdicts"]["blockers"],
        serde_json::json!([
            "NIKA-MCP-004 · task `find_email` calls `mcp:abench/gmail_find_email`, and \
             `.nika/mcp_pins.json` cannot be trusted: restore it from version control, or delete \
             it and approve every server again"
        ])
    );
    let text = said(&run(&dir, &home));
    assert!(
        text.contains("[NIKA-MCP-004] the MCP pin lockfile cannot be trusted"),
        "{text}"
    );
    assert!(!text.contains("NIKA-MCP-006"), "{text}");
    assert!(!dir.join("spawned").exists(), "no server started");
}

/// A project folder that is the operator's home starts no stdio server, its approval on record:
/// the boundary that binds the project would hold `~/.nika`.
#[test]
fn a_project_folder_that_is_the_home_starts_no_server() {
    let room = tempfile::tempdir().expect("room");
    let dir = std::fs::canonicalize(room.path()).expect("canonical room");
    pinned_project(&dir);
    let home = nika_runtime::guard_ledger::GuardHome::at(&dir).expect("the home");
    let registry = nika_mcp::client::ServerRegistry::read(&dir).expect("the registry");
    let recorder =
        nika_mcp::approvals::ApprovalRecorder::open(&dir, &home, &registry).expect("recorder");
    recorder.record("abench", 1).expect("recorded");
    drop(recorder);
    let out = run(&dir, &dir);
    let text = said(&out);
    assert_eq!(out.status.code(), Some(1), "{text}");
    assert!(text.contains(HOME_REACHED), "{text}");
    assert!(!text.contains("NIKA-MCP-006"), "{text}");
    assert!(!dir.join("spawned").exists(), "no server started");
}

/// What a run says of a server whose project folder reaches `~/.nika`.
const HOME_REACHED: &str = "[NIKA-MCP-005] MCP server `abench` could not be confined by the OS \
                            sandbox: its project folder holds `~/.nika`, the engine's own folder \
                            in the home, or sits inside it";

/// An operator's home named through a symbolic link to the project folder is that folder: the
/// run judges it where it resolves, and starts no server.
#[test]
fn a_home_linked_to_the_project_folder_starts_no_server() {
    let room = tempfile::tempdir().expect("room");
    let room = std::fs::canonicalize(room.path()).expect("canonical room");
    let dir = room.join("project");
    pinned_project(&dir);
    let home = room.join("home-link");
    std::os::unix::fs::symlink(&dir, &home).expect("the link");
    let guard = nika_runtime::guard_ledger::GuardHome::at(&home).expect("the home");
    let registry = nika_mcp::client::ServerRegistry::read(&dir).expect("the registry");
    let recorder =
        nika_mcp::approvals::ApprovalRecorder::open(&dir, &guard, &registry).expect("recorder");
    recorder.record("abench", 1).expect("recorded");
    drop(recorder);
    let out = run(&dir, &home);
    let text = said(&out);
    assert_eq!(out.status.code(), Some(1), "{text}");
    assert!(text.contains(HOME_REACHED), "{text}");
    assert!(!text.contains("NIKA-MCP-006"), "{text}");
    assert!(!dir.join("spawned").exists(), "no server started");
}

/// With no operator's home known (`HOME` unset), no approval can be read: a pinned server is
/// refused, and no server starts.
#[test]
fn a_run_with_no_home_known_reaches_no_server() {
    let room = tempfile::tempdir().expect("room");
    let dir = room.path().join("project");
    pinned_project(&dir);
    let out = command(&dir)
        .env_remove("HOME")
        .output()
        .expect("the binary runs");
    let text = said(&out);
    assert_eq!(out.status.code(), Some(1), "{text}");
    assert!(
        text.contains(
            "[NIKA-MCP-006] MCP server `abench` is not approved for this project as its files are \
             now (the operator's home folder is not known)"
        ),
        "{text}"
    );
    assert!(!dir.join("spawned").exists(), "no server started");
}
