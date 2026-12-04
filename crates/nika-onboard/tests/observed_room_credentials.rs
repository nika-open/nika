// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
//! A rehearsal room never copies in a project connection's credential file (ADR-157): an observed
//! folder that holds one is refused before any room runs, and the key appears in no receipt.
#![allow(clippy::unwrap_used, clippy::expect_used)]
mod room_support;
use nika_onboard::compile::rehearse::Refusal;
use room_support::{World, not_run_because, rehearsed};

/// The candidate reads a note beside the credential; the request names the whole folder.
fn reader(world: &World) -> String {
    let (folder, note) = (world.path(""), world.path("notes.txt"));
    format!(
        r#"nika: reader
permits:
  tools: ["nika:read"]
  fs: {{ read: ["{folder}**"] }}
tasks:
  note:
    invoke: {{ tool: "nika:read", args: {{ path: "{note}" }} }}
"#
    )
}

#[tokio::test]
async fn an_observed_folder_holding_a_credential_file_is_refused() {
    const TEST: &str = concat!(
        module_path!(),
        "::an_observed_folder_holding_a_credential_file"
    );
    let world = World::new(&[
        ("keys/api", "OPERATOR-ROOM-KEY-0123"),
        ("notes.txt", "a note\n"),
    ]);
    let credential = world.path("keys/api");
    let credential = credential.trim_start_matches("./");
    std::fs::write(
        world.project().join("nika.yaml"),
        format!(
            "nika: p\nconnections:\n  files:\n    base_url: \"https://files.example.com\"\n    credential: {{ source: file, path: \"{credential}\" }}\n    http: {{ header: \"X-T\" }}\n"
        ),
    )
    .unwrap();
    let candidate = reader(&world);
    let inputs = [world.path("")];
    let report = rehearsed(TEST, "credential", &world.room(), &candidate, &inputs, &[]).await;
    assert!(not_run_because(&report, "credential"), "{report:?}");
    assert_eq!(
        report.observation.refusal,
        Some(Refusal::CopyIn),
        "{report:?}"
    );
    assert!(
        !format!("{report:?}").contains("OPERATOR-ROOM-KEY"),
        "the key is never held in a receipt"
    );
}

/// A hard link to the credential file inside the observed folder is the same file: refused by
/// file identity, though its path names no credential.
#[cfg(unix)]
#[tokio::test]
async fn a_hard_link_to_the_credential_in_an_observed_folder_is_refused() {
    const TEST: &str = concat!(module_path!(), "::a_hard_link_to_the_credential");
    let world = World::new(&[
        ("keys/api", "OPERATOR-ROOM-KEY-4567"),
        ("docs/notes.txt", "a note\n"),
    ]);
    std::fs::hard_link(
        world.project_path("keys/api"),
        world.project_path("docs/copy"),
    )
    .unwrap();
    let credential = world.path("keys/api");
    let credential = credential.trim_start_matches("./");
    std::fs::write(
        world.project().join("nika.yaml"),
        format!(
            "nika: p\nconnections:\n  files:\n    base_url: \"https://files.example.com\"\n    credential: {{ source: file, path: \"{credential}\" }}\n    http: {{ header: \"X-T\" }}\n"
        ),
    )
    .unwrap();
    let (folder, note) = (world.path("docs/"), world.path("docs/notes.txt"));
    let candidate = format!(
        "nika: reader\npermits:\n  tools: [\"nika:read\"]\n  fs: {{ read: [\"{folder}**\"] }}\ntasks:\n  note:\n    invoke: {{ tool: \"nika:read\", args: {{ path: \"{note}\" }} }}\n"
    );
    let inputs = [world.path("docs/")];
    let report = rehearsed(TEST, "hard-link", &world.room(), &candidate, &inputs, &[]).await;
    assert!(not_run_because(&report, "credential"), "{report:?}");
    assert_eq!(
        report.observation.refusal,
        Some(Refusal::CopyIn),
        "{report:?}"
    );
    assert!(!format!("{report:?}").contains("OPERATOR-ROOM-KEY"));
}

/// A project file above the observed project that cannot be parsed leaves the stores unknown: the
/// room copies nothing and refuses, naming the file, rather than copying a credential it could not
/// see.
#[tokio::test]
async fn an_unreadable_project_file_above_the_room_refuses_the_copy() {
    const TEST: &str = concat!(module_path!(), "::an_unreadable_project_file_above");
    let world = World::new(&[
        ("keys/api", "OPERATOR-ROOM-KEY-8901"),
        ("notes.txt", "a note\n"),
    ]);
    std::fs::write(world.project().join("nika.yaml"), "connections: [ mid-edit").unwrap();
    let candidate = reader(&world);
    let inputs = [world.path("")];
    let report = rehearsed(TEST, "unread", &world.room(), &candidate, &inputs, &[]).await;
    assert!(not_run_because(&report, "cannot be read"), "{report:?}");
    assert_eq!(
        report.observation.refusal,
        Some(Refusal::CopyIn),
        "{report:?}"
    );
    assert!(!format!("{report:?}").contains("OPERATOR-ROOM-KEY"));
}
