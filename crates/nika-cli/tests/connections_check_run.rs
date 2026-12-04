// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
#![allow(clippy::expect_used, clippy::panic, clippy::unwrap_used)]
// The real binary is this suite's whole job.
#![allow(clippy::disallowed_types, clippy::disallowed_methods)]

//! `nika check` and `nika run` agree on a connection workflow (ADR-157): both find the project
//! file the same way (the nearest `nika.yaml` from the workflow file's own directory up), so a
//! workflow the check admits is admitted by the run, and one it refuses is refused by the run
//! with the same code. Driven at the real binary; the run is a dry run, so nothing is fetched.

use std::path::{Path, PathBuf};

#[path = "support/hostless.rs"]
mod hostless;

const PROJECT: &str = r#"nika: connections-e2e
connections:
  api:
    base_url: "https://api.example.com/v1"
    credential: { source: env, key: NIKA_E2E_UNSET_TOKEN }
    http: { header: "X-Api-Token" }
"#;

const WORKFLOW: &str = r#"nika: issues
permits:
  net: { http: ["api.example.com"] }
  tools: ["nika:fetch"]
tasks:
  issues:
    invoke:
      tool: "nika:fetch"
      args: { connection: api, path: "/issues", mode: raw }
"#;

/// A fresh folder `flows/` holding the workflow, with the project file one level up when asked.
fn world(name: &str, with_project: bool) -> PathBuf {
    let root = std::env::temp_dir().join(format!("nika-conn-e2e-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("flows")).unwrap();
    std::fs::write(root.join("flows/issues.nika"), WORKFLOW).unwrap();
    if with_project {
        std::fs::write(root.join("nika.yaml"), PROJECT).unwrap();
    }
    root
}

fn nika(cwd: &Path, args: &[&str]) -> std::process::Output {
    hostless::command(env!("CARGO_BIN_EXE_nika"))
        .args(args)
        .current_dir(cwd)
        .env_remove("NIKA_E2E_UNSET_TOKEN")
        .env("NO_COLOR", "1")
        .output()
        .expect("the binary runs")
}

fn text(output: &std::process::Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

#[test]
fn check_and_run_admit_a_connection_workflow_alike() {
    let root = world("admitted", true);
    // From the project root and from the workflow's own folder: the same project governs.
    for (cwd, file) in [
        (root.clone(), "flows/issues.nika"),
        (root.join("flows"), "issues.nika"),
    ] {
        let check = nika(&cwd, &["check", file]);
        assert!(check.status.success(), "check: {}", text(&check));
        let run = nika(&cwd, &["run", file, "--dry-run"]);
        assert!(run.status.success(), "run --dry-run: {}", text(&run));
        assert!(
            !text(&run).contains("NIKA-BUILTIN-FETCH-002"),
            "{}",
            text(&run)
        );
    }
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn check_and_run_refuse_a_connection_workflow_alike() {
    let root = world("refused", false);
    let check = nika(&root, &["check", "flows/issues.nika"]);
    let run = nika(&root, &["run", "flows/issues.nika", "--dry-run"]);
    assert!(!check.status.success(), "check: {}", text(&check));
    assert!(!run.status.success(), "run: {}", text(&run));
    for (what, output) in [("check", &check), ("run", &run)] {
        assert!(
            text(output).contains("NIKA-BUILTIN-FETCH-002"),
            "{what} names the code: {}",
            text(output)
        );
    }
    std::fs::remove_dir_all(&root).unwrap();
}

/// The arm registry of a project whose one beat is the connection workflow, with or without the
/// `connections:` block that declares `api`.
fn armed(name: &str, with_connections: bool) -> PathBuf {
    let root = std::env::temp_dir().join(format!("nika-conn-arm-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("workflows")).unwrap();
    std::fs::write(root.join("workflows/issues.nika"), WORKFLOW).unwrap();
    let mut registry = String::from(
        "nika: proj\narm:\n  - workflow: workflows/issues.nika\n    cadence: \"TZ=UTC 0 3 * * *\"\n    plafond: 0.05\n    manqué: sauter\n",
    );
    if with_connections {
        registry.push_str(PROJECT.trim_start_matches("nika: connections-e2e\n"));
    }
    std::fs::write(root.join("nika.yaml"), registry).unwrap();
    root
}

fn fire(root: &Path) -> std::process::Output {
    hostless::command(env!("CARGO_BIN_EXE_nika"))
        .args(["arm", "fire", "issues", "--now", "2026-08-19T03:02:00Z"])
        .current_dir(root)
        .stdin(std::process::Stdio::null())
        .env("NIKA_KEYCHAIN", "off")
        .env_remove("NIKA_E2E_UNSET_TOKEN")
        .env("NO_COLOR", "1")
        .output()
        .expect("the binary runs")
}

/// A fired beat is admitted under the map its project declares, and refused without one: arm
/// fire composes the same discovery as check and run. The credential's variable is unset, so the
/// admitted run never reaches the network.
#[test]
fn an_armed_connection_workflow_is_admitted_under_its_map_and_refused_without_one() {
    // Admitted: the run starts and leaves its trace (whatever its task then does).
    let admitted = armed("admitted", true);
    let fired = fire(&admitted);
    let line = text(&fired);
    assert!(line.contains("issues · slot "), "{line}");
    assert!(
        line.contains("trace .nika/traces/"),
        "the run started: {line}"
    );
    assert!(!line.contains("admission refused"), "{line}");
    assert!(!line.contains("NIKA-BUILTIN-FETCH-002"), "{line}");
    std::fs::remove_dir_all(&admitted).unwrap();

    // Refused: the admission names the code, and no run starts.
    let refused = armed("refused", false);
    let fired = fire(&refused);
    let line = text(&fired);
    assert!(line.contains("NIKA-BUILTIN-FETCH-002"), "{line}");
    assert!(
        !line.contains("trace .nika/traces/"),
        "no run started: {line}"
    );
    std::fs::remove_dir_all(&refused).unwrap();
}
