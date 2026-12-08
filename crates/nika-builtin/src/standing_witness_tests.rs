// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A witness run's landed writes (spec 10, standing consent (b)): only a write that landed is
//! the run's own state, its bytes are checksummed the way the inventory a journal holds is,
//! and a later read of it is never a difference.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use nika_fs::TokioFs;
use nika_kernel::runtime::tool_executor::{ToolCall, ToolExecuteDyn};
use nika_kernel_mock::{MockClock, MockHttp};

use super::{
    BuiltinDispatcher, FsBoundary, Inventory, InventoryBounds, LeftOut, NoWorkflow, NonInteractive,
    NullEmitter, StandingWorld,
};

type RealFsDispatcher =
    BuiltinDispatcher<TokioFs, MockHttp, MockClock, NullEmitter, NonInteractive, NoWorkflow>;

static SEQ: AtomicU64 = AtomicU64::new(0);

/// A stand-in for the standing key: any fixed function of the checksum will do, so long as the
/// sidecar and the witness are handed the same one.
fn key(checksum: &[u8; 32]) -> [u8; 32] {
    let mut keyed = *checksum;
    for byte in &mut keyed {
        *byte = byte.rotate_left(3) ^ 0xa5;
    }
    keyed
}

/// A project with `data/notes.txt`, its inventory keyed as a sidecar holds it, and a witness
/// over `data/**` handed the same key.
fn witnessed() -> (PathBuf, Inventory, StandingWorld) {
    let n = SEQ.fetch_add(1, Ordering::Relaxed);
    let root = std::env::temp_dir().join(format!("nika-witness-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("data")).unwrap();
    std::fs::write(root.join("data/notes.txt"), b"alpha\n").unwrap();
    let reach = ["data/**".to_owned()];
    let inventory = Inventory::walk(
        &root,
        &reach,
        LeftOut::default(),
        InventoryBounds::default(),
    )
    .unwrap();
    let sidecar = inventory.keyed(key);
    let world = StandingWorld::witness(root.clone(), &reach, inventory, key).unwrap();
    (root, sidecar, world)
}

fn dispatcher(root: &Path, world: &StandingWorld) -> RealFsDispatcher {
    let data = format!("{}/data/**", root.display());
    BuiltinDispatcher::new(
        Arc::new(TokioFs),
        Arc::new(MockHttp::new()),
        Arc::new(MockClock::new()),
        Arc::new(NullEmitter),
        Arc::new(NonInteractive),
        Arc::new(NoWorkflow),
    )
    .with_fs_boundary(FsBoundary::declared(vec![data.clone()], vec![data]))
    .with_standing_world(world)
}

async fn call(d: &RealFsDispatcher, tool: &str, args: serde_json::Value) -> bool {
    !d.execute(ToolCall::new("t", tool, args))
        .await
        .expect("dispatches")
        .is_error
}

fn at(root: &Path, rel: &str) -> String {
    root.join(rel).to_string_lossy().into_owned()
}

/// The checksum a sidecar holds for `path`.
fn held(sidecar: &Inventory, path: &str) -> Option<String> {
    (sidecar.files())
        .find(|(held, _, _)| *held == path)
        .map(|(_, _, sum)| sum)
}

/// Whether the witness holds `path` as landed, and the checksum it holds for it.
fn landed(world: &StandingWorld, path: &str) -> (bool, Option<String>) {
    (world.written().into_iter())
        .find(|(landed, _)| landed == path)
        .map_or((false, None), |(_, sum)| (true, sum))
}

/// A file written back with its admission bytes has the checksum the sidecar holds; other
/// bytes, another one; an edit back to the admission bytes after that, no checksum at all.
#[tokio::test]
async fn a_landed_write_is_checksummed_as_the_sidecar_is() {
    let (root, sidecar, world) = witnessed();
    let d = dispatcher(&root, &world);
    let notes = at(&root, "data/notes.txt");
    let admission = held(&sidecar, "data/notes.txt").expect("held");
    assert!(
        call(
            &d,
            "nika:write",
            serde_json::json!({ "path": notes, "content": "alpha\n" })
        )
        .await
    );
    assert_eq!(
        landed(&world, "data/notes.txt"),
        (true, Some(admission.clone()))
    );
    assert!(
        call(
            &d,
            "nika:write",
            serde_json::json!({ "path": notes, "content": "other\n" })
        )
        .await
    );
    let other = landed(&world, "data/notes.txt").1.expect("judged");
    assert_ne!(other, admission, "other bytes, another checksum");
    let edit = serde_json::json!({ "path": notes, "find": "other", "replace": "alpha" });
    assert!(call(&d, "nika:edit", edit).await);
    assert_eq!(
        landed(&world, "data/notes.txt"),
        (true, None),
        "back on the admission bytes after being state: unjudged"
    );
    let _ = std::fs::remove_dir_all(&root);
}

/// Only a landed write is the run's state: a refused one is not written, and a later read of
/// a landed file, or a listing of its new folder, is never a difference.
#[tokio::test]
async fn only_a_landed_write_is_the_runs_state() {
    let (root, _, world) = witnessed();
    let d = dispatcher(&root, &world);
    let notes = at(&root, "data/notes.txt");
    let refused = serde_json::json!({ "path": notes, "content": "x", "overwrite": false });
    assert!(
        !call(&d, "nika:write", refused).await,
        "an existing file is not overwritten"
    );
    assert!(
        world.written().is_empty(),
        "a refused write is not the run's"
    );
    let fresh = at(&root, "data/out/report.md");
    let write = serde_json::json!({ "path": fresh, "content": "done\n", "create_dirs": true });
    assert!(call(&d, "nika:write", write).await);
    assert!(call(&d, "nika:read", serde_json::json!({ "path": fresh })).await);
    assert!(call(&d, "nika:read", serde_json::json!({ "path": notes })).await);
    let glob = serde_json::json!({ "pattern": format!("{}/data/**/*", root.display()) });
    assert!(call(&d, "nika:glob", glob).await);
    assert!(world.reads_matched(), "the run's own writes never differ");
    let paths: Vec<String> = world.written().into_iter().map(|(path, _)| path).collect();
    assert_eq!(paths, ["data/out/report.md"]);
    let _ = std::fs::remove_dir_all(&root);
}
