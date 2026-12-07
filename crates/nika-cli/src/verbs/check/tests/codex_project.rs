// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! #2125 · `nika check` judges the folder it is started in, where `nika run` would open its
//! Codex seat sessions, and prints the `codex-project` hint when a `.codex` entry on that
//! folder's path makes the seat refuse them. The hint is advisory: the exit and `clean` hold.

#![cfg(feature = "access-harness")]

use std::path::{Path, PathBuf};

use super::*;

const WORKFLOW: &str = "nika: w\nrun:\n  access: { via: codex }\ntasks:\n  look:\n    agent:\n      \
                        prompt: \"read it\"\n";

/// `nika check --json <file>`, started in the current folder: its exit, its `clean` and its
/// `codex-project` rows.
fn checked(file: &Path) -> (u8, serde_json::Value, Vec<serde_json::Value>) {
    let out = run_with_profile(
        file.to_str().expect("a UTF-8 path"),
        true,
        false,
        Profile::Advisory,
        (None, None),
        Theme::new(false, true, false),
    );
    let payload: serde_json::Value =
        serde_json::from_str(&out.text).expect("the check report is JSON");
    let hints = payload["hints"].as_array().expect("a hints array");
    let rows = (hints.iter())
        .filter(|hint| hint["kind"] == "codex-project")
        .cloned()
        .collect();
    (out.code, payload["clean"].clone(), rows)
}

/// A repository root named `folder` in `room`, the way Codex finds one.
fn repository(room: &Path, folder: &str) -> PathBuf {
    let repo = room.join(folder);
    std::fs::create_dir_all(repo.join(".git")).expect("repository root");
    repo
}

/// `.codex/config.toml` in `root`; returns that file as a run started in `root` names it.
fn codex_config(root: &Path) -> PathBuf {
    std::fs::create_dir_all(root.join(".codex")).expect("codex folder");
    let config = root.join(".codex/config.toml");
    std::fs::write(&config, "model = \"x\"\n").expect("config");
    std::fs::canonicalize(&config).expect("a canonical path")
}

/// The advice of the one `codex-project` row in `rows`.
fn the_advice(rows: &[serde_json::Value]) -> &str {
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0]["task"], "-", "{rows:?}");
    rows[0]["advice"].as_str().expect("advice")
}

/// Started in a repository root that holds `.codex/config.toml`, the check names that file
/// before any run; without the entry nothing is said, and the exit and `clean` are the same
/// either way.
#[test]
fn the_check_door_names_a_codex_entry_the_seat_would_refuse() {
    let room = tempfile::tempdir().expect("room");
    let project = repository(room.path(), "project");
    let _cwd = crate::cwd::enter(&project).expect("cwd lease");
    let file = project.join("look.nika");
    std::fs::write(&file, WORKFLOW).expect("workflow");
    let (code, clean, rows) = checked(&file);
    assert_eq!(rows, Vec::<serde_json::Value>::new());

    let config = codex_config(&project);
    let (named_code, named_clean, rows) = checked(&file);
    assert_eq!((named_code, named_clean), (code, clean));
    let advice = the_advice(&rows);
    assert!(
        advice.starts_with("a run started here (`")
            && advice.contains(&format!("`{}`", config.display())),
        "{advice}"
    );
}

/// The folder the check is started in decides, not the file's own: a file kept in another
/// repository is judged on the folder a run started here would use, both ways.
#[test]
fn a_file_outside_the_launch_folder_is_judged_on_the_launch_folder() {
    let room = tempfile::tempdir().expect("room");
    let launch = repository(room.path(), "launch");
    let config = codex_config(&launch);
    let elsewhere = repository(room.path(), "elsewhere");
    let file = elsewhere.join("look.nika");
    std::fs::write(&file, WORKFLOW).expect("workflow");
    {
        let _cwd = crate::cwd::enter(&launch).expect("cwd lease");
        let (_, _, rows) = checked(&file);
        let advice = the_advice(&rows);
        assert!(
            advice.contains(&format!("`{}`", config.display())),
            "{advice}"
        );
    }

    codex_config(&elsewhere);
    let clean = repository(room.path(), "clean");
    let _cwd = crate::cwd::enter(&clean).expect("cwd lease");
    let (_, _, rows) = checked(&file);
    assert_eq!(rows, Vec::<serde_json::Value>::new());
}
