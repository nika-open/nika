// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The permission bits of a file a builtin writes, through the real dispatcher route and a
//! real filesystem: a rewritten file keeps its own, a new file gets what the process umask
//! leaves, and a set-id bit is never carried onto new bytes.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use nika_fs::AnchoredFs;
use nika_kernel::runtime::tool_executor::{ToolCall, ToolExecuteDyn};
use nika_kernel_mock::{MockClock, MockHttp};

use super::{BuiltinDispatcher, FsBoundary, NoWorkflow, NonInteractive, NullEmitter};

static SEQ: AtomicU64 = AtomicU64::new(0);

/// Every mode a rewritten file is seeded with, and the bits it must end with.
const KEPT: [(u32, u32); 7] = [
    (0o600, 0o600),
    (0o640, 0o640),
    (0o644, 0o644),
    (0o666, 0o666),
    (0o755, 0o755),
    (0o444, 0o444),
    (0o4755, 0o755),
];

struct Project(PathBuf);

impl Project {
    fn new() -> Self {
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let root =
            std::env::temp_dir().join(format!("nika-builtin-rights-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        Self(std::fs::canonicalize(root).unwrap())
    }

    fn seed(&self, name: &str, body: &str, mode: u32) -> PathBuf {
        let path = self.0.join(name);
        std::fs::write(&path, body).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();
        assert_eq!(mode_of(&path), mode, "the seed holds its mode");
        path
    }

    async fn call(&self, tool: &str, args: serde_json::Value) {
        let dispatcher = BuiltinDispatcher::new(
            Arc::new(AnchoredFs::new(self.0.clone())),
            Arc::new(MockHttp::new()),
            Arc::new(MockClock::new()),
            Arc::new(NullEmitter),
            Arc::new(NonInteractive),
            Arc::new(NoWorkflow),
        )
        .with_fs_boundary(FsBoundary::declared(
            vec!["./**".to_owned()],
            vec!["./**".to_owned()],
        ));
        let result = dispatcher
            .execute(ToolCall::new("t", tool, args))
            .await
            .expect("dispatches");
        assert!(!result.is_error, "{tool}: {result:?}");
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn mode_of(path: &Path) -> u32 {
    std::fs::metadata(path).unwrap().permissions().mode() & 0o7777
}

#[tokio::test]
async fn a_file_write_rewrites_keeps_its_permission_bits() {
    let project = Project::new();
    for (seeded, kept) in KEPT {
        let path = project.seed("kept.txt", "old", seeded);
        project
            .call(
                "nika:write",
                serde_json::json!({ "path": "./kept.txt", "content": "new", "overwrite": true }),
            )
            .await;
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "new", "{seeded:o}");
        assert_eq!(mode_of(&path), kept, "seeded {seeded:o}");
        std::fs::remove_file(&path).unwrap();
    }
}

#[tokio::test]
async fn a_file_edit_rewrites_keeps_its_permission_bits() {
    let project = Project::new();
    for (seeded, kept) in KEPT {
        let path = project.seed("kept.txt", "old line", seeded);
        project
            .call(
                "nika:edit",
                serde_json::json!({ "path": "./kept.txt", "find": "old", "replace": "new" }),
            )
            .await;
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "new line",
            "{seeded:o}"
        );
        assert_eq!(mode_of(&path), kept, "seeded {seeded:o}");
        std::fs::remove_file(&path).unwrap();
    }
}

#[tokio::test]
async fn a_chart_drawn_over_a_file_keeps_its_permission_bits() {
    let project = Project::new();
    let path = project.seed("chart.svg", "old", 0o600);
    project
        .call(
            "nika:chart",
            serde_json::json!({
                "data": [{ "step": "fetch", "ms": 141.0 }, { "step": "jq", "ms": 6.0 }],
                "semantics": { "step": "category", "ms": "duration_ms" },
                "chart": { "type": "bar", "x": "step", "y": "ms" },
                "out": "./chart.svg",
            }),
        )
        .await;
    let drawn = std::fs::read_to_string(&path).unwrap();
    assert!(drawn.contains("<svg"), "{drawn}");
    assert_eq!(mode_of(&path), 0o600);
}

#[tokio::test]
async fn a_new_file_gets_the_mode_the_umask_leaves() {
    let project = Project::new();
    let reference = project.0.join("reference");
    std::fs::write(&reference, "x").unwrap();
    for overwrite in [true, false] {
        let name = format!("./new-{overwrite}.txt");
        project
            .call(
                "nika:write",
                serde_json::json!({ "path": name, "content": "new", "overwrite": overwrite }),
            )
            .await;
        assert_eq!(
            mode_of(&project.0.join(&name)),
            mode_of(&reference),
            "overwrite: {overwrite}"
        );
    }
}
