// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! #2031 · `nika check` reads the project of the file it names and prints the `agent-profile`
//! hint for a declared Antigravity profile no definition there carries.

use super::*;

const WORKFLOW: &str = "nika: w\nrun:\n  access: { via: antigravity, profile: draw }\ntasks:\n  \
                        draw:\n    agent:\n      prompt: \"a crane\"\n";

/// The `agent-profile` rows of `nika check --json <file>`.
fn profile_rows(file: &std::path::Path) -> Vec<serde_json::Value> {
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
    (hints.iter())
        .filter(|hint| hint["kind"] == "agent-profile")
        .cloned()
        .collect()
}

/// The file is passed by its absolute path, so its folder is the project; a definition there
/// that carries the name silences the hint.
#[test]
fn the_check_door_names_a_profile_the_project_does_not_define() {
    let room = tempfile::tempdir().expect("room");
    let _cwd = crate::cwd::enter(room.path()).expect("cwd lease");
    let file = room.path().join("draw.nika");
    std::fs::write(&file, WORKFLOW).expect("workflow");

    let rows = profile_rows(&file);
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0]["task"], "-", "{rows:?}");
    assert!(rows[0].get("code").is_none(), "{rows:?}");
    assert!(
        rows[0]["advice"]
            .as_str()
            .is_some_and(|advice| advice.starts_with(
                "`run.access.profile: draw` names no agent definition in this project: it has no \
             `.agents/agents/` folder"
            )),
        "{rows:?}"
    );

    let agents = room.path().join(".agents/agents");
    std::fs::create_dir_all(&agents).expect("definitions folder");
    std::fs::write(
        agents.join("draw.md"),
        "---\nname: draw\ndescription: one image\n---\nDraw it.\n",
    )
    .expect("definition");
    assert_eq!(profile_rows(&file), Vec::<serde_json::Value>::new());
}
