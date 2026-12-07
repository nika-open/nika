// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! #2125 · the `codex-project` hint: a run started in a folder would open its Codex seat
//! sessions over ACP there, and a `.codex` entry on that folder's path makes the seat refuse
//! each of them. Each folder is a temporary repository root, so what lies above it does not
//! decide, and each plan is built here, so the seats this machine offers do not decide either.

#![cfg(feature = "access-harness")]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use nika_providers::plan::ExecutionAccessPlan;

use super::{AuditOptions, audit_source, codex_project_hint};

/// An `agent:` task: on a seat, it always opens an ACP session.
const AGENT: &str = "  look:\n    agent:\n      prompt: \"read it\"\n";

/// An `agent:` task with a `tools:` whitelist: native-only, no seat runs it.
const TOOLED: &str =
    "  look:\n    agent:\n      prompt: \"read it\"\n      tools: [\"nika:read\"]\n";

/// An `infer:` task: on the Codex seat it never opens a session in the run's folder.
const INFER: &str = "  say:\n    infer:\n      prompt: hi\n";

/// A one-task workflow whose task is `task`, with `run.access: <access>` when there is one.
fn workflow(access: Option<&str>, task: &str) -> String {
    let run = access.map_or_else(String::new, |access| format!("run:\n  access: {access}\n"));
    format!("nika: w\n{run}tasks:\n{task}")
}

/// A plan that seats nothing: every model rides the provider path.
fn unseated() -> ExecutionAccessPlan {
    ExecutionAccessPlan::new(BTreeMap::new(), None, None, None)
}

/// A plan pinned on the seat `seat` (`--access <seat>`), which serves every model.
fn pinned(seat: &str) -> ExecutionAccessPlan {
    let seat = Some(seat.to_owned());
    ExecutionAccessPlan::new(BTreeMap::new(), seat.clone(), seat, None)
}

/// A repository root in `room`, the way Codex finds one.
fn repository(room: &Path) -> PathBuf {
    let project = room.join("project");
    std::fs::create_dir_all(project.join(".git")).unwrap();
    project
}

/// A repository root holding `.codex/config.toml`; returns the root and that file.
fn project_with_codex(room: &Path) -> (PathBuf, PathBuf) {
    let project = repository(room);
    std::fs::create_dir_all(project.join(".codex")).unwrap();
    let config = project.join(".codex/config.toml");
    std::fs::write(&config, "[mcp_servers.project]\ncommand = \"x\"\n").unwrap();
    (project, config)
}

/// The advice of the hint for `source` under `plan`, for a run started in `launch`.
fn advice(source: &str, plan: &ExecutionAccessPlan, launch: &Path) -> Option<String> {
    let audit = audit_source(source, "w.nika", None, None, AuditOptions::default())
        .expect("the fixture parses");
    codex_project_hint(&audit.wf, &audit.report, plan, launch).map(|hint| {
        assert_eq!(hint.kind, "codex-project");
        assert_eq!(hint.task, "-");
        assert_eq!(hint.code, None);
        hint.advice
    })
}

/// Whether `said` names the entry `config`, as the seat's refusal names it.
fn names(said: &str, config: &Path) -> bool {
    said.contains(&format!(
        "move the Codex project configuration `{}` out of the project",
        config.display()
    ))
}

/// An `agent:` task on the Codex seat, started in a folder that holds `.codex/config.toml`: the
/// hint names the folder and the file, says the run would be refused, and leads the way out
/// with moving the entry.
#[test]
fn an_agent_task_on_the_codex_seat_under_a_codex_config_is_named_before_the_run() {
    let room = tempfile::tempdir().unwrap();
    let (project, config) = project_with_codex(room.path());
    let said = advice(
        &workflow(Some("{ via: codex }"), AGENT),
        &unseated(),
        &project,
    )
    .expect("a hint");
    let opening = format!(
        "a run started here (`{}`) opens its Codex seat sessions in this folder, and each would \
         be refused before its prompt: move the Codex project configuration `{}` out of the \
         project, or start `nika run` in a directory outside this repository, where the \
         session then works: Codex would apply that configuration to this session",
        project.display(),
        config.display()
    );
    assert!(said.starts_with(&opening), "{said}");
    assert!(
        said.ends_with("no session was opened; no fallback"),
        "{said}"
    );
}

/// The same folder without its `.codex` entry: the seat opens there, and nothing is said.
#[test]
fn a_folder_without_a_codex_entry_has_no_hint() {
    let room = tempfile::tempdir().unwrap();
    let project = repository(room.path());
    let codex = workflow(Some("{ via: codex }"), AGENT);
    assert_eq!(advice(&codex, &unseated(), &project), None);
}

/// An `infer:` task never opens a session in the folder a run starts in, whatever its protocol:
/// the native route (`codex exec`) and the ACP one-shot (`protocol: acp`, or a named profile,
/// which holds the run to `acp`) each work in a new folder of their own in the temporary
/// directory. Beside an `agent:` task on the seat, the hint still comes, for the `agent:` task.
#[test]
fn an_infer_task_is_never_concerned_whatever_its_protocol() {
    let room = tempfile::tempdir().unwrap();
    let (project, config) = project_with_codex(room.path());
    for access in [
        "{ via: codex }",
        "{ via: codex, protocol: acp }",
        "{ via: codex, profile: review }",
    ] {
        let infer = workflow(Some(access), INFER);
        assert_eq!(advice(&infer, &unseated(), &project), None, "{access}");
        assert_eq!(advice(&infer, &pinned("codex"), &project), None, "{access}");
    }
    let both = workflow(
        Some("{ via: codex, protocol: acp }"),
        &format!("{INFER}{AGENT}"),
    );
    let said = advice(&both, &unseated(), &project).expect("a hint");
    assert!(names(&said, &config), "{said}");
}

/// The seat the run would use decides, as the run reads it: the plan's seat, else the file's
/// `via:`. A Codex seat the plan picks with no `via:` is concerned; a file on another seat is
/// not, and neither is a `via: codex` file the plan pins on another seat.
#[test]
fn the_plans_seat_decides_before_the_files_via() {
    let room = tempfile::tempdir().unwrap();
    let (project, config) = project_with_codex(room.path());
    let said = advice(&workflow(None, AGENT), &pinned("codex"), &project).expect("a hint");
    assert!(names(&said, &config), "{said}");
    let antigravity = workflow(Some("{ via: antigravity }"), AGENT);
    assert_eq!(advice(&antigravity, &unseated(), &project), None);
    let codex = workflow(Some("{ via: codex }"), AGENT);
    assert_eq!(advice(&codex, &pinned("claude-code"), &project), None);
}

/// An `agent:` task with a `tools:` whitelist is native-only: no seat runs it, so no Codex
/// session would open for it.
#[test]
fn an_agent_task_no_seat_runs_is_not_concerned() {
    let room = tempfile::tempdir().unwrap();
    let (project, _) = project_with_codex(room.path());
    let tooled = workflow(Some("{ via: codex }"), TOOLED);
    assert_eq!(advice(&tooled, &pinned("codex"), &project), None);
}
