// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A child run's jails leave out the state folder of every root the engine keeps a state record
//! for, as its parent's do, and a listing that cannot be read whole starts none of its programs.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::{Path, PathBuf};

use nika_fs::OwnedDir;
use nika_runtime::guard_ledger::GuardHome;

use super::ServiceExecutionDriver;

const ROOT: &str =
    "nika: root\npermits:\n  exec: [\"true\"]\ntasks:\n  one:\n    exec: { command: [\"true\"] }\n";

/// A driver of a one-task project, its operator home at `home`.
fn driver(project: &Path, home: &Path) -> ServiceExecutionDriver {
    std::fs::write(project.join("root.nika"), ROOT).unwrap();
    let owned = OwnedDir::open(project).unwrap();
    let service = nika_execution::ExecutionService::default();
    let admitted = service
        .admit_with_model_override(&owned, Path::new("root.nika"), None)
        .unwrap();
    let session = service.begin(admitted);
    ServiceExecutionDriver::new(session.context(), project)
        .expect("an admitted root")
        .with_guard_home(GuardHome::at(home))
}

/// The guard folder of the project rooted at `root`, under `home`.
fn guard(home: &Path, root: &Path) -> nika_runtime::guard_ledger::GuardFolder {
    let guard = GuardHome::at(home).expect("an absolute home");
    guard.open(root).unwrap()
}

fn canonical(dir: &tempfile::TempDir) -> PathBuf {
    std::fs::canonicalize(dir.path()).unwrap()
}

#[test]
fn a_child_carries_every_recorded_root() {
    let (project, home, other) = (
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
        { tempfile::tempdir().unwrap() },
    );
    let (home_at, other_at) = (canonical(&home), canonical(&other));
    let digest = "ab".repeat(32);
    let body = serde_json::json!({ "files": { ".nika/state/me/c.json": digest } });
    guard(&home_at, &other_at)
        .write_state_writes(&body)
        .unwrap();
    let config = driver(&canonical(&project), &home_at)
        .child_config(None, None)
        .expect("a child under an operator home holds a config");
    assert_eq!(config.state_roots, vec![other_at]);
    assert!(config.state_roots_refused.is_none());
}

#[test]
fn a_listing_that_does_not_read_whole_refuses_a_childs_programs() {
    let (project, home, other) = (
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
        { tempfile::tempdir().unwrap() },
    );
    let home_at = canonical(&home);
    let folder = guard(&home_at, &canonical(&other));
    std::fs::write(folder.path().join("state-writes.json"), b"{ not json").unwrap();
    let config = driver(&canonical(&project), &home_at)
        .child_config(None, None)
        .expect("a child under an operator home holds a config");
    let refused = config.state_roots_refused.expect("the listing refuses");
    assert!(refused.contains("state-writes.json"), "{refused}");
}

#[test]
fn a_child_of_a_refused_parent_stays_refused_and_keeps_its_roots() {
    let (project, home) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mut runner = driver(&canonical(&project), &canonical(&home));
    let kept = PathBuf::from("/parent/root");
    runner.parent_state_roots = (vec![kept.clone()], Some("unreadable".to_owned()));
    let config = runner
        .child_config(None, None)
        .expect("a child under an operator home holds a config");
    assert_eq!(
        config.state_roots,
        vec![kept],
        "the child's own listing reads clean"
    );
    assert_eq!(config.state_roots_refused.as_deref(), Some("unreadable"));
}
