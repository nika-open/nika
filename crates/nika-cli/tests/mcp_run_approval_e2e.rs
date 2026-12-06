// SPDX-License-Identifier: AGPL-3.0-or-later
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
