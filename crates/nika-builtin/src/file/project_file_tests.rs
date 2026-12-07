// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A builtin write never writes a project file, under its own name or under another name the
//! volume opens as one, in every project (ADR-157): `nika:write` and `nika:edit` are judged by
//! name before any write, then on the file a write lands on in its folder's canonical path, by
//! its device and inode, against the project file of that folder, the files a project with
//! connections keeps and the credential files it withholds.
//!
//! Proved over a private scratch directory on the host disk: through a test volume that opens a
//! name ending in dots as the name without them, as some network and removable volumes do, and
//! through the host volume itself for another letter case.
#![allow(clippy::expect_used, clippy::panic)]

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use bytes::Bytes;
use nika_fs::TokioFs;
use nika_kernel::io::fs::{FileMetadata, FsError, FsListDyn, FsMetaDyn, FsReadDyn, FsWriteDyn};
use nika_kernel::runtime::tool_executor::{ToolCall, ToolExecuteDyn};
use nika_kernel_mock::{MockClock, MockHttp};
use serde_json::json;

use crate::judged_fs::JudgedFs;
use crate::permits::AUTH_STORE;
use crate::{Args, FsBoundary, WithheldFile};

static SEQ: AtomicU64 = AtomicU64::new(0);

/// A volume that opens a name ending in dots as the name without them, and [`TWIN`] as the
/// project file of its folder, and keeps the name as written in a canonical path: every
/// operation reaches the host disk under the name it opens.
struct TrailingDots;

/// A name no name rule refuses, that [`TrailingDots`] opens as `nika.yaml`: any other name a
/// volume may open as the project file.
const TWIN: &str = "twin";

/// `path` as [`TrailingDots`] opens it: its last name without trailing dots, and [`TWIN`] as
/// `nika.yaml`.
fn opened(path: &Path) -> PathBuf {
    let name = path.file_name().and_then(|name| name.to_str());
    match name.map(|name| name.trim_end_matches('.')) {
        Some(TWIN) => path.with_file_name("nika.yaml"),
        Some(folded) if !folded.is_empty() => path.with_file_name(folded),
        _ => path.to_path_buf(),
    }
}

impl FsReadDyn for TrailingDots {
    async fn read(&self, path: &Path) -> Result<Bytes, FsError> {
        TokioFs.read(&opened(path)).await
    }

    async fn read_to_string(&self, path: &Path) -> Result<String, FsError> {
        TokioFs.read_to_string(&opened(path)).await
    }

    async fn exists(&self, path: &Path) -> bool {
        TokioFs.exists(&opened(path)).await
    }

    async fn canonicalize(&self, path: &Path) -> Result<PathBuf, FsError> {
        let real = TokioFs.canonicalize(&opened(path)).await?;
        match path.file_name() {
            Some(name) if opened(path) != path => Ok(real.with_file_name(name)),
            _ => Ok(real),
        }
    }
}

impl FsWriteDyn for TrailingDots {
    async fn write(&self, path: &Path, contents: &[u8]) -> Result<(), FsError> {
        TokioFs.write(&opened(path), contents).await
    }

    async fn write_new(&self, path: &Path, contents: &[u8]) -> Result<(), FsError> {
        TokioFs.write_new(&opened(path), contents).await
    }

    async fn create_dir_all(&self, path: &Path) -> Result<(), FsError> {
        TokioFs.create_dir_all(&opened(path)).await
    }

    async fn remove_file(&self, path: &Path) -> Result<(), FsError> {
        TokioFs.remove_file(&opened(path)).await
    }

    async fn remove_regular_file(&self, path: &Path) -> Result<(), FsError> {
        TokioFs.remove_regular_file(&opened(path)).await
    }
}

impl FsMetaDyn for TrailingDots {
    async fn metadata(&self, path: &Path) -> Result<FileMetadata, FsError> {
        TokioFs.metadata(&opened(path)).await
    }
}

impl FsListDyn for TrailingDots {
    async fn list_dir(&self, path: &Path) -> Result<Vec<PathBuf>, FsError> {
        TokioFs.list_dir(path).await
    }

    async fn glob(&self, root: &Path, pattern: &str) -> Result<Vec<PathBuf>, FsError> {
        TokioFs.glob(root, pattern).await
    }
}

/// A private scratch folder holding a project file at its root and an empty `sub/`, removed on
/// drop.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let name = format!("nika-project-file-{}-{n}", std::process::id());
        let root = std::env::temp_dir().join(name);
        // Created exclusively and owned from here: only a root this test made is removed.
        let made = std::fs::create_dir(&root); // seam-bypass-ok: test scratch.
        made.expect("HARNESS_INVALID: the scratch root is not ours");
        let scratch = Self(root);
        scratch.put("nika.yaml", b"nika: root\n");
        scratch.dir("sub");
        scratch
    }

    fn at(&self, rel: &str) -> PathBuf {
        self.0.join(rel)
    }

    fn dir(&self, rel: &str) {
        let made = std::fs::create_dir(self.at(rel)); // seam-bypass-ok: test scratch.
        made.expect("HARNESS_INVALID: a scratch folder");
    }

    /// Write `bytes` at `rel`, as the operator would.
    fn put(&self, rel: &str, bytes: &[u8]) {
        let put = std::fs::write(self.at(rel), bytes); // seam-bypass-ok: test scratch.
        put.expect("HARNESS_INVALID: a scratch file");
    }

    /// The bytes at `rel`, read beside the tool under test.
    fn bytes(&self, rel: &str) -> Vec<u8> {
        let read = std::fs::read(self.at(rel)); // seam-bypass-ok: test observation.
        read.expect("a scratch file")
    }

    /// The names the folder `rel` holds, sorted.
    fn names(&self, rel: &str) -> Vec<String> {
        let listed = std::fs::read_dir(self.at(rel)); // seam-bypass-ok: test observation.
        let mut names: Vec<String> = listed
            .expect("a scratch folder")
            .map(|entry| entry.expect("an entry").file_name())
            .map(|name| name.to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0); // seam-bypass-ok: test scratch.
    }
}

/// The boundary of a project that declares connections (its project file at the scratch root is
/// kept) or of one that declares none.
fn boundary(scratch: &Scratch, connections: bool) -> FsBoundary {
    let open = FsBoundary::unbounded();
    if connections {
        open.keeping(vec![WithheldFile::of(&scratch.at("nika.yaml"))])
    } else {
        open
    }
}

fn args(value: serde_json::Value) -> Args {
    match value {
        serde_json::Value::Object(map) => map,
        other => panic!("an object literal, got {other}"),
    }
}

/// A name the volume opens as the project file of its folder (trailing dots or spaces, another
/// letter case) is refused by its name before the write, in every project, by both write forms,
/// and nothing is created; a name the volume opens as another file is written.
#[tokio::test]
async fn a_name_the_volume_opens_as_the_project_file_is_refused_before_the_write() {
    for connections in [true, false] {
        let scratch = Scratch::new();
        let fence = boundary(&scratch, connections);
        let judged = JudgedFs::new(&TrailingDots, &fence);
        for name in ["sub/nika.yaml.", "sub/nika.yaml ", "sub/NIKA.YAML. ."] {
            for overwrite in [true, false] {
                let path = scratch.at(name);
                let call = json!({ "path": path, "content": "x", "overwrite": overwrite });
                let refused = super::write(&judged, &args(call)).await;
                assert!(
                    matches!(&refused, Err(failure) if failure.code == AUTH_STORE
                        && failure.message.contains("is a project file")),
                    "{name:?} (connections {connections}, overwrite {overwrite}): {refused:?}"
                );
                assert_eq!(
                    scratch.names("sub"),
                    Vec::<String>::new(),
                    "{name:?}: nothing is created"
                );
            }
        }
        let call = json!({ "path": scratch.at("sub/notes.md."), "content": "x" });
        let written = super::write(&judged, &args(call)).await;
        assert!(written.is_ok(), "connections {connections}: {written:?}");
        assert_eq!(scratch.names("sub"), ["notes.md"]);
        assert_eq!(scratch.bytes("sub/notes.md"), b"x");
    }
}

/// The project file of a folder keeps its bytes: `nika:write` and `nika:edit` are refused before
/// the write, under its own name, under a name the volume opens as it and under another name of
/// the same file (a hard link), in every project.
#[tokio::test]
async fn the_project_file_of_a_folder_keeps_its_bytes_under_every_name() {
    for connections in [true, false] {
        let scratch = Scratch::new();
        scratch.put("sub/nika.yaml", b"nika: nested\n");
        let linked = std::fs::hard_link(scratch.at("sub/nika.yaml"), scratch.at("sub/alias")); // seam-bypass-ok: test scratch.
        linked.expect("HARNESS_INVALID: a second name of the project file");
        let fence = boundary(&scratch, connections);
        let judged = JudgedFs::new(&TrailingDots, &fence);
        for (name, said) in [
            ("sub/nika.yaml.", "is a project file"),
            ("sub/nika.yaml", "is a project file"),
            ("sub/alias", "opens the same file as"),
        ] {
            let path = scratch.at(name);
            let write = json!({ "path": path, "content": "x" });
            let edit = json!({ "path": path, "find": "nested", "replace": "other" });
            for outcome in [
                super::write(&judged, &args(write)).await,
                super::edit(&judged, &args(edit)).await,
            ] {
                assert!(
                    matches!(&outcome, Err(failure) if failure.code == AUTH_STORE
                        && failure.message.contains(said)),
                    "{name} (connections {connections}): {outcome:?}"
                );
            }
            assert_eq!(scratch.bytes("sub/nika.yaml"), b"nika: nested\n", "{name}");
        }
        assert_eq!(scratch.names("sub"), ["alias", "nika.yaml"]);
    }
}

/// End to end, with and without connections: the dispatcher answers `nika:write` of the project
/// file, under its own name or another name the volume opens as it, with `NIKA-AUTH-012`, and
/// leaves nothing behind.
#[tokio::test]
async fn the_dispatcher_refuses_the_project_file_in_every_project() {
    for connections in [true, false] {
        let scratch = Scratch::new();
        let dispatcher = crate::BuiltinDispatcher::new(
            Arc::new(TrailingDots),
            Arc::new(MockHttp::new()),
            Arc::new(MockClock::new()),
            Arc::new(crate::NullEmitter),
            Arc::new(crate::NonInteractive),
            Arc::new(crate::NoWorkflow),
        )
        .with_fs_boundary(boundary(&scratch, connections));
        for name in ["sub/nika.yaml.", "sub/nika.yaml ", "sub/nika.yaml"] {
            let call = json!({ "path": scratch.at(name), "content": "x" });
            let answered = dispatcher
                .execute(ToolCall::new("write", "nika:write", call))
                .await
                .expect("the call is routed");
            assert!(
                answered.is_error && answered.content.starts_with("NIKA-AUTH-012 · "),
                "{name:?} (connections {connections}): {}",
                answered.content
            );
            assert_eq!(scratch.names("sub"), Vec::<String>::new(), "{name:?}");
        }
    }
}

/// A project-file name in another letter case, Unicode included, is refused by its name on every
/// volume, in a project without connections, and nothing is left.
#[tokio::test]
async fn another_letter_case_is_refused_by_its_name_on_every_volume() {
    for name in ["NIKA.YAML", "Nika.Yaml", "ni\u{212A}a.yaml"] {
        let scratch = Scratch::new();
        let fence = FsBoundary::unbounded();
        let call = json!({ "path": scratch.at(&format!("sub/{name}")), "content": "x" });
        let written = super::write(&JudgedFs::new(&TokioFs, &fence), &args(call)).await;
        assert!(
            matches!(&written, Err(failure) if failure.code == AUTH_STORE
                && failure.message.contains("is a project file")),
            "{name}: {written:?}"
        );
        assert_eq!(scratch.names("sub"), Vec::<String>::new(), "{name}");
    }
}

/// The dispatcher's write probes its target on the landing fs and writes through the judged view:
/// a project file under another name is still refused, and nothing is left.
#[tokio::test]
async fn a_write_probed_on_the_landing_fs_still_refuses_a_project_file() {
    for name in ["NIKA.YAML", "Nika.Yaml"] {
        let scratch = Scratch::new();
        let fence = FsBoundary::unbounded();
        let call = json!({ "path": scratch.at(&format!("sub/{name}")), "content": "x" });
        let written =
            super::write_probed(&JudgedFs::new(&TokioFs, &fence), &TokioFs, &args(call)).await;
        assert!(
            matches!(&written, Err(failure) if failure.code == AUTH_STORE
                && failure.message.contains("is a project file")),
            "{name}: {written:?}"
        );
        assert_eq!(scratch.names("sub"), Vec::<String>::new(), "{name}");
    }
}

/// A project's MCP files are refused by their name in every project, under a name the volume
/// opens as one too, and nothing is created. While a project keeps a file, the file is refused by
/// its folder and name the same way; with nothing kept, the same write is an ordinary file's.
#[tokio::test]
async fn a_kept_file_is_not_created_under_another_name() {
    let scratch = Scratch::new();
    scratch.dir(".nika");
    for fence in [FsBoundary::unbounded(), boundary(&scratch, true)] {
        let judged = JudgedFs::new(&TrailingDots, &fence);
        for name in [
            ".nika/mcp_pins.json",
            ".nika/MCP_PINS.JSON.",
            ".nika/mcp_servers.json ",
        ] {
            let call = json!({ "path": scratch.at(name), "content": "{}" });
            let refused = super::write(&judged, &args(call)).await;
            assert!(
                matches!(&refused, Err(failure) if failure.code == AUTH_STORE
                    && failure.message.contains("is named as `.nika/mcp_")),
                "{name:?}: {refused:?}"
            );
        }
    }
    assert_eq!(
        scratch.names(".nika"),
        Vec::<String>::new(),
        "nothing is created"
    );
    let kept = vec![WithheldFile::of(&scratch.at(".nika/state.json"))];
    let fence = FsBoundary::unbounded().keeping(kept);
    let call = json!({ "path": scratch.at(".nika/STATE.JSON."), "content": "{}" });
    let refused = super::write(&JudgedFs::new(&TrailingDots, &fence), &args(call.clone())).await;
    assert!(
        matches!(&refused, Err(failure) if failure.code == AUTH_STORE
            && failure.message.contains("is named as")),
        "{refused:?}"
    );
    assert_eq!(scratch.names(".nika"), Vec::<String>::new());
    let open = FsBoundary::unbounded();
    let written = super::write(&JudgedFs::new(&TrailingDots, &open), &args(call)).await;
    assert!(written.is_ok(), "{written:?}");
    assert_eq!(scratch.names(".nika"), ["STATE.JSON"]);
}

/// A name no name rule refuses, that the volume opens as the project file of its folder, is
/// judged on the file the write created: the project file so created is removed, in every
/// project.
#[tokio::test]
async fn a_project_file_created_under_another_name_is_removed() {
    for connections in [true, false] {
        let scratch = Scratch::new();
        let fence = boundary(&scratch, connections);
        let call = json!({ "path": scratch.at(&format!("sub/{TWIN}")), "content": "x" });
        let refused = super::write(&JudgedFs::new(&TrailingDots, &fence), &args(call)).await;
        assert!(
            matches!(&refused, Err(failure) if failure.code == AUTH_STORE
                && failure.message.contains("created the same file as")
                && failure.message.contains("sub/nika.yaml")
                && failure.message.contains("the created file was removed")),
            "connections {connections}: {refused:?}"
        );
        assert_eq!(
            scratch.names("sub"),
            Vec::<String>::new(),
            "nothing is left"
        );
    }
}

/// A file named as an MCP file outside a `.nika` folder is an ordinary file's, in every project.
#[tokio::test]
async fn an_mcp_file_name_outside_its_folder_is_written() {
    for connections in [true, false] {
        let scratch = Scratch::new();
        let fence = boundary(&scratch, connections);
        let call = json!({ "path": scratch.at("sub/mcp_pins.json"), "content": "{}" });
        let written = super::write(&JudgedFs::new(&TokioFs, &fence), &args(call)).await;
        assert!(written.is_ok(), "connections {connections}: {written:?}");
        assert_eq!(scratch.bytes("sub/mcp_pins.json"), b"{}");
    }
}

/// A long s (U+017F) in an MCP file name is read as `s`, as APFS opens it: refused by its name
/// before the write, in every project, and nothing is created.
#[tokio::test]
async fn a_long_s_in_an_mcp_file_name_is_read_as_s() {
    for connections in [true, false] {
        let scratch = Scratch::new();
        scratch.dir(".nika");
        let fence = boundary(&scratch, connections);
        for name in [".nika/mcp_pin\u{17F}.json", ".nika/mcp_\u{17F}ervers.json"] {
            let call = json!({ "path": scratch.at(name), "content": "{}" });
            let refused = super::write(&JudgedFs::new(&TokioFs, &fence), &args(call)).await;
            assert!(
                matches!(&refused, Err(failure) if failure.code == AUTH_STORE
                    && failure.message.contains("is named as `.nika/mcp_")),
                "{name:?} (connections {connections}): {refused:?}"
            );
        }
        assert_eq!(
            scratch.names(".nika"),
            Vec::<String>::new(),
            "nothing is created"
        );
    }
}

/// An MCP file of a `.nika` folder keeps its bytes under another name of the same file (a hard
/// link), in every project: refused before the write.
#[tokio::test]
async fn an_mcp_file_keeps_its_bytes_under_another_name() {
    let scratch = Scratch::new();
    scratch.dir(".nika");
    scratch.put(".nika/mcp_pins.json", b"{\"pins\":{}}");
    let linked = std::fs::hard_link(scratch.at(".nika/mcp_pins.json"), scratch.at(".nika/alias")); // seam-bypass-ok: test scratch.
    linked.expect("HARNESS_INVALID: a second name of the MCP file");
    let fence = FsBoundary::unbounded();
    let call = json!({ "path": scratch.at(".nika/alias"), "content": "{}" });
    let refused = super::write(&JudgedFs::new(&TokioFs, &fence), &args(call)).await;
    assert!(
        matches!(&refused, Err(failure) if failure.code == AUTH_STORE
            && failure.message.contains("opens the same file as")
            && failure.message.contains(".nika/mcp_pins.json")),
        "{refused:?}"
    );
    assert_eq!(scratch.bytes(".nika/mcp_pins.json"), b"{\"pins\":{}}");
}

/// A folder reached through a link is judged in its canonical path: a credential file the
/// boundary withholds is not written under a name the volume opens as it. A missing one, created
/// by the write, is removed at the path the write landed on; an existing one is refused before
/// the write and keeps its bytes.
#[cfg(unix)]
#[tokio::test]
async fn a_folder_reached_through_a_link_is_judged_the_same() {
    let scratch = Scratch::new();
    let linked = scratch.at("linked");
    let made = std::os::unix::fs::symlink(scratch.at("sub"), &linked);
    made.expect("HARNESS_INVALID: a linked folder");
    let withheld = vec![WithheldFile::of(&scratch.at("sub/token"))];
    let fence = FsBoundary::unbounded().withholding(withheld, false);
    let judged = JudgedFs::new(&TrailingDots, &fence);
    let call = json!({ "path": linked.join("token."), "content": "x" });
    let refused = super::write(&judged, &args(call.clone())).await;
    assert!(
        matches!(&refused, Err(failure) if failure.code == AUTH_STORE
            && failure.message.contains("created the credential file")
            && failure.message.contains("the created file was removed")),
        "{refused:?}"
    );
    assert_eq!(scratch.names("sub"), Vec::<String>::new());
    scratch.put("sub/token", b"operator");
    let refused = super::write(&judged, &args(call)).await;
    assert!(
        matches!(&refused, Err(failure) if failure.code == AUTH_STORE
            && failure.message.contains("opens the credential file")),
        "{refused:?}"
    );
    assert_eq!(scratch.bytes("sub/token"), b"operator");
}
