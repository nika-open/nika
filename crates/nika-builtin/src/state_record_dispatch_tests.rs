// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The state folder record's refusal through the real dispatcher route: a read, a write and an
//! edit of a state folder keep `NIKA-AUTH-013`, never an op's own I/O code, so a boundary stop
//! downstream (an agent's loop) sees the security refusal it is.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use nika_fs::AnchoredFs;
use nika_kernel::runtime::tool_executor::{ToolCall, ToolExecuteDyn};
use nika_kernel_mock::{MockClock, MockHttp};

use super::{BuiltinDispatcher, FsBoundary, NoWorkflow, NonInteractive, NullEmitter};
use crate::permits::{StateFiles, StateRecord, StateWrites};

static SEQ: AtomicU64 = AtomicU64::new(0);

/// A project root holding `.nika/state/me/cursor.json`, a file no closed run recorded.
fn project() -> std::path::PathBuf {
    let n = SEQ.fetch_add(1, Ordering::Relaxed);
    let root = std::env::temp_dir().join(format!("nika-builtin-state-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join(".nika/state/me")).unwrap();
    std::fs::write(root.join(".nika/state/me/cursor.json"), b"{\"seen\":1}").unwrap();
    std::fs::canonicalize(root).unwrap()
}

/// The dispatcher of the closed workflow `me` over `root`, its state judged against `record`.
fn dispatcher(
    root: &std::path::Path,
    record: StateRecord,
) -> BuiltinDispatcher<AnchoredFs, MockHttp, MockClock, NullEmitter, NonInteractive, NoWorkflow> {
    let own = "./.nika/state/me/**".to_owned();
    BuiltinDispatcher::new(
        Arc::new(AnchoredFs::new(root.to_path_buf())),
        Arc::new(MockHttp::new()),
        Arc::new(MockClock::new()),
        Arc::new(NullEmitter),
        Arc::new(NonInteractive),
        Arc::new(NoWorkflow),
    )
    .with_fs_boundary(FsBoundary::declared(vec![own.clone()], vec![own]))
    .with_state_record(Some(Arc::new(record)))
}

async fn call(
    d: &BuiltinDispatcher<AnchoredFs, MockHttp, MockClock, NullEmitter, NonInteractive, NoWorkflow>,
    tool: &str,
    args: serde_json::Value,
) -> nika_kernel::runtime::tool_executor::ToolResult {
    d.execute(ToolCall::new("t", tool, args))
        .await
        .expect("dispatches")
}

#[tokio::test]
async fn a_read_and_an_edit_of_an_unrecorded_state_file_keep_the_state_code() {
    let root = project();
    let d = dispatcher(
        &root,
        StateRecord::new(StateFiles::new(), StateWrites::Recorded, None),
    );
    let path = "./.nika/state/me/cursor.json";
    let read = call(&d, "nika:read", serde_json::json!({ "path": path })).await;
    assert!(
        read.is_error && read.content.starts_with("NIKA-AUTH-013"),
        "{read:?}"
    );
    let binary = call(
        &d,
        "nika:read",
        serde_json::json!({ "path": path, "binary": true }),
    )
    .await;
    assert!(
        binary.is_error && binary.content.starts_with("NIKA-AUTH-013"),
        "{binary:?}"
    );
    let edit = call(
        &d,
        "nika:edit",
        serde_json::json!({ "path": path, "find": "1", "replace": "2" }),
    )
    .await;
    assert!(
        edit.is_error && edit.content.starts_with("NIKA-AUTH-013"),
        "{edit:?}"
    );
    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn a_resumed_runs_write_into_a_state_folder_keeps_the_state_code() {
    let root = project();
    let record = StateRecord::new(StateFiles::new(), StateWrites::Recorded, None);
    record.refuse_writes();
    let d = dispatcher(&root, record);
    let write = call(
        &d,
        "nika:write",
        serde_json::json!({ "path": "./.nika/state/me/next.json", "content": "{}" }),
    )
    .await;
    assert!(
        write.is_error && write.content.starts_with("NIKA-AUTH-013"),
        "{write:?}"
    );
    assert!(
        !root.join(".nika/state/me/next.json").exists(),
        "nothing landed"
    );
    let _ = std::fs::remove_dir_all(&root);
}

/// A workflow with no `permits:` reaches no state folder (`NIKA-AUTH-013`), and no boundary,
/// declared or not, reaches the engine's own folder (`NIKA-AUTH-012`): nothing lands in either.
#[tokio::test]
async fn an_undeclared_boundary_reaches_no_state_folder_and_none_the_engine_folder() {
    let root = project();
    let engine = root.join("home/.nika");
    std::fs::create_dir_all(engine.join("guard/k")).unwrap();
    std::fs::write(engine.join("guard/k/state-writes.json"), b"{}").unwrap();
    let d = BuiltinDispatcher::new(
        Arc::new(AnchoredFs::new(root.clone())),
        Arc::new(MockHttp::new()),
        Arc::new(MockClock::new()),
        Arc::new(NullEmitter),
        Arc::new(NonInteractive),
        Arc::new(NoWorkflow),
    )
    .with_fs_boundary(FsBoundary::unbounded().reserving(vec![engine.clone()]));
    let state = call(
        &d,
        "nika:write",
        serde_json::json!({ "path": "./.nika/state/keeper/cursor.json", "content": "{}", "create_dirs": true }),
    )
    .await;
    assert!(
        state.is_error && state.content.starts_with("NIKA-AUTH-013"),
        "{state:?}"
    );
    assert!(!root.join(".nika/state/keeper").exists(), "nothing landed");
    let record = engine.join("guard/k/state-writes.json");
    let read = call(
        &d,
        "nika:read",
        serde_json::json!({ "path": record.to_string_lossy() }),
    )
    .await;
    assert!(
        read.is_error && read.content.starts_with("NIKA-AUTH-012"),
        "{read:?}"
    );
    let write = call(
        &d,
        "nika:write",
        serde_json::json!({ "path": record.to_string_lossy(), "content": "{\"planted\":1}", "overwrite": true }),
    )
    .await;
    assert!(
        write.is_error && write.content.starts_with("NIKA-AUTH-012"),
        "{write:?}"
    );
    assert_eq!(
        std::fs::read(&record).unwrap(),
        b"{}",
        "the record is unchanged"
    );
    let _ = std::fs::remove_dir_all(&root);
}

/// A closed run's write in its own folder replaces a hard link planted at the name: the file it
/// led to, outside the folder, keeps its bytes, and the record holds the new ones.
#[cfg(unix)]
#[tokio::test]
async fn a_hard_link_planted_in_the_own_folder_is_replaced_never_written_through() {
    let root = project();
    let outside = root.join("outside.json");
    std::fs::write(&outside, b"kept").unwrap();
    std::fs::hard_link(&outside, root.join(".nika/state/me/out.json")).unwrap();
    let d = dispatcher(
        &root,
        StateRecord::new(StateFiles::new(), StateWrites::Recorded, None),
    );
    let path = "./.nika/state/me/out.json";
    let write = call(
        &d,
        "nika:write",
        serde_json::json!({ "path": path, "content": "{\"seen\":2}", "overwrite": true }),
    )
    .await;
    assert!(!write.is_error, "{write:?}");
    assert_eq!(
        std::fs::read(&outside).unwrap(),
        b"kept",
        "the outside file is untouched"
    );
    assert_eq!(
        std::fs::read(root.join(".nika/state/me/out.json")).unwrap(),
        b"{\"seen\":2}"
    );
    let read = call(&d, "nika:read", serde_json::json!({ "path": path })).await;
    assert!(!read.is_error, "the recorded bytes are served: {read:?}");
    let _ = std::fs::remove_dir_all(&root);
}

/// A walk under a boundary that declares no grant leaves every state folder out, as a declared
/// one does, and searches the rest; a direct read of a state file is still refused.
#[tokio::test]
async fn an_undeclared_walk_leaves_every_state_folder_out() {
    let root = project();
    std::fs::write(root.join("notes.txt"), b"seen here\n").unwrap();
    std::fs::create_dir_all(root.join("sub/.nika/state/other")).unwrap();
    std::fs::write(root.join("sub/.nika/state/other/c.json"), b"seen there\n").unwrap();
    let d = BuiltinDispatcher::new(
        Arc::new(AnchoredFs::new(root.clone())),
        Arc::new(MockHttp::new()),
        Arc::new(MockClock::new()),
        Arc::new(NullEmitter),
        Arc::new(NonInteractive),
        Arc::new(NoWorkflow),
    )
    .with_fs_boundary(FsBoundary::unbounded());
    let grep = call(
        &d,
        "nika:grep",
        serde_json::json!({ "pattern": "seen", "path": "." }),
    )
    .await;
    assert!(!grep.is_error, "{grep:?}");
    assert!(grep.content.contains("notes.txt"), "{grep:?}");
    assert!(!grep.content.contains(".nika/state"), "{grep:?}");
    let glob = call(&d, "nika:glob", serde_json::json!({ "pattern": "**/*" })).await;
    assert!(
        !glob.is_error && !glob.content.contains(".nika/state"),
        "{glob:?}"
    );
    let read = call(
        &d,
        "nika:read",
        serde_json::json!({ "path": "./sub/.nika/state/other/c.json" }),
    )
    .await;
    assert!(
        read.is_error && read.content.starts_with("NIKA-AUTH-013"),
        "{read:?}"
    );
    let _ = std::fs::remove_dir_all(&root);
}

/// The engine's folder is reserved in any letter case: on a file system that folds case,
/// `~/.NIKA` is `~/.nika`, so a write there is refused and makes nothing, `~/.nika` absent or not.
#[tokio::test]
async fn the_engine_folder_is_reserved_in_any_letter_case() {
    let root = project();
    let engine = root.join("home/.nika");
    std::fs::create_dir_all(root.join("home")).unwrap();
    let d = BuiltinDispatcher::new(
        Arc::new(AnchoredFs::new(root.clone())),
        Arc::new(MockHttp::new()),
        Arc::new(MockClock::new()),
        Arc::new(NullEmitter),
        Arc::new(NonInteractive),
        Arc::new(NoWorkflow),
    )
    .with_fs_boundary(FsBoundary::unbounded().reserving(vec![engine.clone()]));
    let write = call(
        &d,
        "nika:write",
        serde_json::json!({
            "path": "./home/.NIKA/guard/k/state-writes.json",
            "content": "{}",
            "create_dirs": true
        }),
    )
    .await;
    assert!(
        write.is_error && write.content.starts_with("NIKA-AUTH-012"),
        "{write:?}"
    );
    assert!(
        !root.join("home/.NIKA").exists() && !engine.exists(),
        "nothing was made"
    );
    let _ = std::fs::remove_dir_all(&root);
}

/// A chart, an image or speech never lands in a state folder, the workflow's own included: each
/// media builtin refuses such an output before any work, and nothing is made there.
#[tokio::test]
async fn no_media_output_lands_in_a_state_folder() {
    let root = project();
    let d = dispatcher(
        &root,
        StateRecord::new(StateFiles::new(), StateWrites::Recorded, None),
    );
    let own = "./.nika/state/me";
    let calls = [
        (
            "nika:chart",
            serde_json::json!({ "out": format!("{own}/p.svg") }),
        ),
        (
            "nika:image_fx",
            serde_json::json!({ "input": "a.png", "out": format!("{own}/b.png"), "ops": [] }),
        ),
        (
            "nika:image_compose",
            serde_json::json!({ "inputs": [], "out": format!("{own}/c.png") }),
        ),
        (
            "nika:image_generate",
            serde_json::json!({ "provider": "mock", "prompt": "x", "output_dir": own }),
        ),
        (
            "nika:tts_generate",
            serde_json::json!({ "provider": "openai", "text": "x", "output_dir": own }),
        ),
    ];
    for (tool, args) in calls {
        let result = call(&d, tool, args).await;
        assert!(
            result.is_error && result.content.starts_with("NIKA-AUTH-013"),
            "{tool}: {result:?}"
        );
    }
    let names: Vec<_> = std::fs::read_dir(root.join(".nika/state/me"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(
        names,
        vec![std::ffi::OsString::from("cursor.json")],
        "nothing was made"
    );
    let _ = std::fs::remove_dir_all(&root);
}

/// A project whose `.nika/state` was swapped for a link to an empty `elsewhere`, both canonical.
#[cfg(unix)]
fn swapped() -> (std::path::PathBuf, std::path::PathBuf) {
    let n = SEQ.fetch_add(1, Ordering::Relaxed);
    let root = std::env::temp_dir().join(format!("nika-builtin-swap-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join(".nika")).unwrap();
    std::fs::create_dir_all(root.join("elsewhere")).unwrap();
    let root = std::fs::canonicalize(root).unwrap();
    std::os::unix::fs::symlink(root.join("elsewhere"), root.join(".nika/state")).unwrap();
    (root.clone(), root.join("elsewhere"))
}

/// No folder of a state folder is made by path before its write is judged again: with
/// `.nika/state` swapped for a link after the first judgment, neither the parent a declared write
/// tree makes nor `create_dirs:` makes anything where the link leads.
#[cfg(unix)]
#[tokio::test]
async fn a_swapped_state_folder_gets_no_folder_made_where_it_leads() {
    let (root, elsewhere) = swapped();
    let fs = AnchoredFs::new(root.clone());
    let own = "./.nika/state/me/**".to_owned();
    let boundary = FsBoundary::declared(vec![own.clone()], vec![own]);
    let path = "./.nika/state/me/out.json";
    boundary.ensure_write_parent(&fs, path).await;
    let judged = crate::judged_fs::JudgedFs::new(&fs, &boundary);
    let args = serde_json::json!({ "path": path, "content": "{}", "create_dirs": true });
    let written = crate::file::write_probed(&judged, &fs, args.as_object().unwrap()).await;
    assert!(written.is_err(), "{written:?}");
    assert_eq!(
        std::fs::read_dir(&elsewhere).unwrap().count(),
        0,
        "nothing was made where the link leads"
    );
    let _ = std::fs::remove_dir_all(&root);
}

/// A file of a state folder is written only where its path names it: a path that reaches a state
/// folder through a link, or through a `..` after one, is refused with `NIKA-AUTH-013`, and
/// nothing lands where it names or where it resolves.
#[cfg(unix)]
#[tokio::test]
async fn a_state_write_through_a_link_or_a_dotdot_after_one_is_refused() {
    let root = project();
    std::fs::create_dir_all(root.join(".nika/state/me/sub")).unwrap();
    std::fs::create_dir_all(root.join(".nika/state/other")).unwrap();
    std::fs::create_dir_all(root.join("scripts")).unwrap();
    std::fs::write(root.join("scripts/build.sh"), b"orig").unwrap();
    let sub = root.join(".nika/state/me/sub");
    std::os::unix::fs::symlink(&sub, root.join(".nika/state/other/lnk")).unwrap();
    std::os::unix::fs::symlink(&sub, root.join("scripts/lnk")).unwrap();
    std::os::unix::fs::symlink(root.join(".nika/state/me"), root.join("alias")).unwrap();
    let d = dispatcher(
        &root,
        StateRecord::new(StateFiles::new(), StateWrites::Recorded, None),
    );
    for path in [
        "./.nika/state/other/lnk/../x.json",
        "./scripts/lnk/../build.sh",
        "./alias/y.json",
    ] {
        let write = call(
            &d,
            "nika:write",
            serde_json::json!({ "path": path, "content": "planted", "overwrite": true }),
        )
        .await;
        assert!(
            write.is_error && write.content.starts_with("NIKA-AUTH-013"),
            "{path}: {write:?}"
        );
    }
    assert_eq!(
        std::fs::read(root.join("scripts/build.sh")).unwrap(),
        b"orig"
    );
    for absent in [
        ".nika/state/other/x.json",
        ".nika/state/me/x.json",
        ".nika/state/me/build.sh",
        ".nika/state/me/y.json",
    ] {
        assert!(!root.join(absent).exists(), "{absent}");
    }
    let _ = std::fs::remove_dir_all(&root);
}
