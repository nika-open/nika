// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A run under a standing consent record, end to end through the dispatcher on a real
//! directory: a read the record agrees with passes, a changed file before the gate drops the
//! record, after it the call refuses and every later call refuses too, whatever the tool does
//! with the refused read (grep skips an unreadable file; the call refuses anyway). Writes probe
//! their target on the landing fs, so a run that writes the same new file twice is not judged
//! a mismatch.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use nika_fs::TokioFs;
use nika_kernel::io::fs::FsReadDyn;
use nika_kernel::runtime::tool_executor::{ToolCall, ToolExecuteDyn};
use nika_kernel_mock::{MockClock, MockHttp};

use super::standing_reads::{Entry, Mode, StandingReads};
use super::{BuiltinDispatcher, FsBoundary, NoWorkflow, NonInteractive, NullEmitter};

type RealFsDispatcher =
    BuiltinDispatcher<TokioFs, MockHttp, MockClock, NullEmitter, NonInteractive, NoWorkflow>;

static SEQ: AtomicU64 = AtomicU64::new(0);

/// A project with `data/notes.txt` and `data/deep/more.txt`, and an `out/` the run writes.
fn project() -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::Relaxed);
    let root =
        std::env::temp_dir().join(format!("nika-builtin-standing-{}-{n}", std::process::id()));
    project_at(root)
}

/// The project built at `root`, which is removed first. The name carries the process id, and a
/// root an earlier process with the same id left behind keeps its links: a test that links the
/// same name again would fail with `AlreadyExists`.
fn project_at(root: PathBuf) -> PathBuf {
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("data/deep")).unwrap();
    std::fs::create_dir_all(root.join("out")).unwrap();
    std::fs::write(root.join("data/notes.txt"), b"alpha\n").unwrap();
    std::fs::write(root.join("data/deep/more.txt"), b"beta\n").unwrap();
    root
}

fn standing(root: &std::path::Path, mode: Mode) -> Arc<StandingReads> {
    standing_reaching(root, mode, &["data/**"])
}

fn standing_reaching(root: &std::path::Path, mode: Mode, reach: &[&str]) -> Arc<StandingReads> {
    let files = BTreeMap::from([
        ("data/notes.txt".to_owned(), Entry::of(b"alpha\n")),
        ("data/deep/more.txt".to_owned(), Entry::of(b"beta\n")),
    ]);
    Arc::new(
        StandingReads::new(
            root.to_path_buf(),
            &reach
                .iter()
                .map(|glob| (*glob).to_owned())
                .collect::<Vec<_>>(),
            files,
            Vec::<String>::new(),
            mode,
        )
        .unwrap(),
    )
}

fn dispatcher(root: &std::path::Path, reads: &Arc<StandingReads>) -> RealFsDispatcher {
    let boundary = FsBoundary::declared(
        vec![
            format!("{}/data/**", root.display()),
            format!("{}/out/**", root.display()),
        ],
        vec![format!("{}/out/**", root.display())],
    );
    BuiltinDispatcher::new(
        Arc::new(TokioFs),
        Arc::new(MockHttp::new()),
        Arc::new(MockClock::new()),
        Arc::new(NullEmitter),
        Arc::new(NonInteractive),
        Arc::new(NoWorkflow),
    )
    .with_fs_boundary(boundary)
    .with_standing_reads(Some(Arc::clone(reads)))
}

async fn call(d: &RealFsDispatcher, tool: &str, args: serde_json::Value) -> (bool, String) {
    let result = d
        .execute(ToolCall::new("t", tool, args))
        .await
        .expect("dispatches");
    (result.is_error, result.content)
}

fn at(root: &std::path::Path, rel: &str) -> String {
    root.join(rel).to_string_lossy().into_owned()
}

#[tokio::test]
async fn a_read_the_record_agrees_with_passes() {
    let root = project();
    let reads = standing(&root, Mode::Enforce);
    assert!(reads.try_pass());
    let d = dispatcher(&root, &reads);
    let (error, content) = call(
        &d,
        "nika:read",
        serde_json::json!({ "path": at(&root, "data/notes.txt") }),
    )
    .await;
    assert!(!error, "{content}");
    assert!(
        content.contains("alpha"),
        "the bytes the record holds: {content}"
    );
    assert!(reads.halted().is_none());
}

#[tokio::test]
async fn an_alias_through_a_symlinked_folder_is_judged_and_refused() {
    let root = project();
    std::os::unix::fs::symlink(root.join("data"), root.join("docs")).unwrap();
    let reads = standing(&root, Mode::Enforce);
    assert!(reads.try_pass());
    let d = dispatcher(&root, &reads);
    let (error, content) = call(
        &d,
        "nika:read",
        serde_json::json!({ "path": at(&root, "docs/notes.txt") }),
    )
    .await;
    assert!(
        error && content.contains("approval.world_changed"),
        "the record holds no file by that name: {content}"
    );
}

#[tokio::test]
async fn a_latched_judged_view_refuses_even_a_read_that_agrees() {
    let root = project();
    let reads = standing(&root, Mode::Enforce);
    assert!(reads.try_pass());
    std::fs::write(root.join("data/notes.txt"), b"changed\n").unwrap();
    let boundary = FsBoundary::declared(vec![format!("{}/data/**", root.display())], vec![]);
    let judged = super::judged_fs::JudgedFs::new(&TokioFs, &boundary).with_standing(Some(&reads));
    assert!(judged.read(&root.join("data/notes.txt")).await.is_err());
    let matching = judged.read(&root.join("data/deep/more.txt")).await;
    let error = matching.expect_err("refused once latched");
    assert!(
        super::standing_reads::world_changed_refusal(&error).is_some(),
        "{error}"
    );
}

/// A root left behind with the link a test makes does not break the next project built there.
#[test]
fn a_root_left_behind_is_removed_before_the_project_is_built() {
    let n = SEQ.fetch_add(1, Ordering::Relaxed);
    let root = std::env::temp_dir().join(format!(
        "nika-builtin-standing-left-{}-{n}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("data")).unwrap();
    std::os::unix::fs::symlink(root.join("outside/rows.json"), root.join("data/rows.json"))
        .unwrap();

    let root = project_at(root);
    assert_eq!(
        std::fs::symlink_metadata(root.join("data/rows.json"))
            .map_err(|error| error.kind())
            .err(),
        Some(std::io::ErrorKind::NotFound),
        "the link left behind is gone"
    );
    assert_eq!(
        std::fs::read(root.join("data/notes.txt")).unwrap(),
        b"alpha\n"
    );
    std::os::unix::fs::symlink(root.join("outside/rows.json"), root.join("data/rows.json"))
        .expect("the same link can be made again");
    let _ = std::fs::remove_dir_all(&root);
}

/// The moved doors map a refusal their judged read met back to its code. Called directly with
/// no early guard (an unbounded raw boundary) and a strict judged view, so the judged read is
/// the one that refuses.
#[tokio::test]
async fn a_moved_door_keeps_the_code_of_its_judged_refusal() {
    let root = project();
    std::fs::create_dir_all(root.join("outside")).unwrap();
    std::fs::write(
        root.join("outside/rows.json"),
        br#"[{"team":"A","count":1}]"#,
    )
    .unwrap();
    std::os::unix::fs::symlink(root.join("outside/rows.json"), root.join("data/rows.json"))
        .unwrap();
    let strict = FsBoundary::declared(vec![format!("{}/data/**", root.display())], vec![]);
    let judged = super::judged_fs::JudgedFs::new(&TokioFs, &strict);
    let chart_args = serde_json::json!({
        "data": { "path": at(&root, "data/rows.json") },
        "chart": { "type": "bar", "x": "team", "y": "count" },
        "out": at(&root, "out/chart.svg"),
    });
    let charted =
        super::chart::render((&TokioFs, &judged), chart_args.as_object().expect("args")).await;
    assert!(
        matches!(&charted, Err(f) if f.code == "NIKA-SEC-004"),
        "{charted:?}"
    );
    let fx_args = serde_json::json!({
        "input": at(&root, "data/rows.json"),
        "out": at(&root, "out/styled.png"),
        "ops": [ { "grayscale": {} } ],
    });
    let styled = super::image_fx::run(
        (&TokioFs, &judged),
        &NullEmitter,
        &FsBoundary::unbounded(),
        fx_args.as_object().expect("args"),
    )
    .await;
    assert!(
        matches!(&styled, Err(f) if f.code == "NIKA-SEC-004"),
        "{styled:?}"
    );
}

#[tokio::test]
async fn a_withheld_credential_store_keeps_its_code_through_chart() {
    let root = project();
    std::fs::write(root.join("data/rows.json"), br#"[{"team":"A","count":1}]"#).unwrap();
    let strict = FsBoundary::declared(vec![format!("{}/data/**", root.display())], vec![])
        .withholding(
            vec![super::permits::WithheldFile::of(
                &root.join("data/rows.json"),
            )],
            false,
        );
    let judged = super::judged_fs::JudgedFs::new(&TokioFs, &strict);
    let args = serde_json::json!({
        "data": { "path": at(&root, "data/rows.json") },
        "chart": { "type": "bar", "x": "team", "y": "count" },
        "out": at(&root, "out/chart.svg"),
    });
    let charted = super::chart::render((&TokioFs, &judged), args.as_object().expect("args")).await;
    assert!(
        matches!(&charted, Err(f) if f.code == "NIKA-AUTH-012"),
        "{charted:?}"
    );
}

#[tokio::test]
async fn a_held_file_deleted_after_the_gate_latches_the_run() {
    let root = project();
    let reads = standing(&root, Mode::Enforce);
    assert!(reads.try_pass());
    let d = dispatcher(&root, &reads);
    std::fs::remove_file(root.join("data/notes.txt")).unwrap();
    let (error, content) = call(
        &d,
        "nika:read",
        serde_json::json!({ "path": at(&root, "data/notes.txt") }),
    )
    .await;
    assert!(
        error && content.contains("approval.world_changed"),
        "{content}"
    );
    assert!(
        reads
            .halted()
            .is_some_and(|why| why.ends_with("a file or folder the record holds cannot be read"))
    );
}

#[tokio::test]
async fn a_held_file_deleted_before_the_gate_drops_the_record() {
    let root = project();
    let reads = standing(&root, Mode::Enforce);
    let d = dispatcher(&root, &reads);
    std::fs::remove_file(root.join("data/notes.txt")).unwrap();
    let (error, _) = call(
        &d,
        "nika:read",
        serde_json::json!({ "path": at(&root, "data/notes.txt") }),
    )
    .await;
    assert!(error, "the read itself fails, not found");
    assert!(reads.is_broken());
    assert!(!reads.try_pass());
}

#[tokio::test]
async fn a_held_file_replaced_by_a_link_out_of_the_boundary_latches_the_run() {
    let root = project();
    std::fs::create_dir_all(root.join("outside")).unwrap();
    std::fs::write(root.join("outside/secret.txt"), b"elsewhere").unwrap();
    let reads = standing(&root, Mode::Enforce);
    assert!(reads.try_pass());
    let d = dispatcher(&root, &reads);
    std::fs::remove_file(root.join("data/notes.txt")).unwrap();
    std::os::unix::fs::symlink(root.join("outside/secret.txt"), root.join("data/notes.txt"))
        .unwrap();
    let (error, content) = call(
        &d,
        "nika:read",
        serde_json::json!({ "path": at(&root, "data/notes.txt") }),
    )
    .await;
    assert!(
        error && content.contains("approval.world_changed"),
        "{content}"
    );
}

#[tokio::test]
async fn a_held_file_walked_by_grep_replaced_by_a_link_out_of_the_boundary_latches_the_run() {
    let root = project();
    std::fs::create_dir_all(root.join("outside")).unwrap();
    std::fs::write(root.join("outside/secret.txt"), b"alpha elsewhere").unwrap();
    let reads = standing(&root, Mode::Enforce);
    assert!(reads.try_pass());
    let d = dispatcher(&root, &reads);
    std::fs::remove_file(root.join("data/deep/more.txt")).unwrap();
    std::os::unix::fs::symlink(
        root.join("outside/secret.txt"),
        root.join("data/deep/more.txt"),
    )
    .unwrap();
    let (error, content) = call(
        &d,
        "nika:grep",
        serde_json::json!({ "pattern": "alpha", "path": at(&root, "data") }),
    )
    .await;
    assert!(
        error && content.starts_with("NIKA-SEC-010") && content.contains("approval.world_changed"),
        "the walk's refusal latches the run: {content}"
    );
    assert!(reads.halted().is_some());
}

/// Every read guard judges a held path it refuses, whichever builtin asked: here `nika:chart`'s
/// `data.path`, a held file replaced after the gate by a link out of the boundary.
#[tokio::test]
async fn a_held_chart_source_replaced_by_a_link_out_of_the_boundary_latches_the_run() {
    let root = project();
    let rows = br#"[{"team":"A","count":1}]"#;
    std::fs::write(root.join("data/rows.json"), rows).unwrap();
    std::fs::create_dir_all(root.join("outside")).unwrap();
    std::fs::write(root.join("outside/rows.json"), rows).unwrap();
    let files = BTreeMap::from([
        ("data/notes.txt".to_owned(), Entry::of(b"alpha\n")),
        ("data/deep/more.txt".to_owned(), Entry::of(b"beta\n")),
        ("data/rows.json".to_owned(), Entry::of(rows)),
    ]);
    let reads = Arc::new(
        StandingReads::new(
            root.clone(),
            &["data/**".to_owned()],
            files,
            Vec::<String>::new(),
            Mode::Enforce,
        )
        .unwrap(),
    );
    assert!(reads.try_pass());
    let d = dispatcher(&root, &reads);
    std::fs::remove_file(root.join("data/rows.json")).unwrap();
    std::os::unix::fs::symlink(root.join("outside/rows.json"), root.join("data/rows.json"))
        .unwrap();
    let (error, content) = call(
        &d,
        "nika:chart",
        serde_json::json!({
            "data": { "path": at(&root, "data/rows.json") },
            "chart": { "type": "bar", "x": "team", "y": "count" },
            "out": at(&root, "out/chart.svg"),
        }),
    )
    .await;
    assert!(
        error && content.starts_with("NIKA-SEC-010") && content.contains("approval.world_changed"),
        "{content}"
    );
    assert!(
        reads
            .halted()
            .is_some_and(|why| why.ends_with("a file or folder the record holds cannot be read"))
    );
}

/// The boundary itself judges a held path it refuses to read: a held folder replaced by a link
/// out of the boundary, refused at a walk's root, latches the run.
#[tokio::test]
async fn a_held_folder_refused_by_the_boundary_latches_the_run() {
    let root = project();
    std::fs::create_dir_all(root.join("outside/deep")).unwrap();
    let reads = standing(&root, Mode::Enforce);
    assert!(reads.try_pass());
    std::fs::remove_dir_all(root.join("data/deep")).unwrap();
    std::os::unix::fs::symlink(root.join("outside/deep"), root.join("data/deep")).unwrap();
    let boundary = FsBoundary::declared(vec![format!("{}/data/**", root.display())], vec![])
        .with_standing(Some(Arc::clone(&reads)));
    let refused = boundary
        .enforce(
            &TokioFs,
            &at(&root, "data/deep"),
            super::permits::FsAccess::Read,
        )
        .await;
    assert!(
        refused.is_err(),
        "the folder now resolves out of the boundary"
    );
    assert!(
        reads
            .halted()
            .is_some_and(|why| why.ends_with("a file or folder the record holds cannot be read"))
    );
}

#[tokio::test]
async fn a_changed_file_after_the_gate_refuses_and_every_later_call_refuses() {
    let root = project();
    let reads = standing(&root, Mode::Enforce);
    assert!(reads.try_pass());
    let d = dispatcher(&root, &reads);
    std::fs::write(root.join("data/notes.txt"), b"changed\n").unwrap();
    let (error, content) = call(
        &d,
        "nika:read",
        serde_json::json!({ "path": at(&root, "data/notes.txt") }),
    )
    .await;
    assert!(error, "refused: {content}");
    assert!(
        content.starts_with("NIKA-SEC-010") && content.contains("approval.world_changed"),
        "{content}"
    );
    // The run is latched: any tool refuses now.
    let (error, content) = call(&d, "nika:log", serde_json::json!({ "message": "x" })).await;
    assert!(
        error && content.contains("approval.world_changed"),
        "{content}"
    );
}

#[tokio::test]
async fn a_changed_file_before_the_gate_drops_the_record() {
    let root = project();
    let reads = standing(&root, Mode::Enforce);
    let d = dispatcher(&root, &reads);
    std::fs::write(root.join("data/notes.txt"), b"changed\n").unwrap();
    let (error, content) = call(
        &d,
        "nika:read",
        serde_json::json!({ "path": at(&root, "data/notes.txt") }),
    )
    .await;
    assert!(!error, "the read itself is served: {content}");
    assert!(reads.is_broken());
    assert!(!reads.try_pass(), "the gate asks");
}

#[tokio::test]
async fn a_grep_that_skips_a_changed_file_still_refuses() {
    let root = project();
    let reads = standing(&root, Mode::Enforce);
    assert!(reads.try_pass());
    let d = dispatcher(&root, &reads);
    std::fs::write(root.join("data/deep/more.txt"), b"changed\n").unwrap();
    let (error, content) = call(
        &d,
        "nika:grep",
        serde_json::json!({ "pattern": "alpha", "path": at(&root, "data") }),
    )
    .await;
    assert!(
        error && content.contains("approval.world_changed"),
        "{content}"
    );
}

#[tokio::test]
async fn a_glob_that_finds_a_new_file_refuses() {
    let root = project();
    let reads = standing(&root, Mode::Enforce);
    assert!(reads.try_pass());
    let d = dispatcher(&root, &reads);
    std::fs::write(root.join("data/new.txt"), b"new\n").unwrap();
    let (error, content) = call(
        &d,
        "nika:glob",
        serde_json::json!({ "pattern": format!("{}/data/**/*.txt", root.display()) }),
    )
    .await;
    assert!(
        error && content.contains("approval.world_changed"),
        "{content}"
    );
}

#[tokio::test]
async fn a_run_that_writes_the_same_new_file_twice_is_not_judged() {
    // `out/` is inside the read reach: a probe of the target on the judged view would find the
    // second write's file the record does not hold.
    let root = project();
    let reads = standing_reaching(&root, Mode::Enforce, &["data/**", "out/**"]);
    assert!(reads.try_pass());
    let d = dispatcher(&root, &reads);
    for _ in 0..2 {
        let (error, content) = call(
            &d,
            "nika:write",
            serde_json::json!({ "path": at(&root, "out/report.md"), "content": "# report" }),
        )
        .await;
        assert!(!error, "{content}");
    }
    assert!(reads.halted().is_none());
}

#[tokio::test]
async fn witness_mode_serves_every_read_and_records_the_mismatch() {
    let root = project();
    let reads = standing(&root, Mode::Witness);
    let d = dispatcher(&root, &reads);
    std::fs::write(root.join("data/notes.txt"), b"changed\n").unwrap();
    let (error, content) = call(
        &d,
        "nika:read",
        serde_json::json!({ "path": at(&root, "data/notes.txt") }),
    )
    .await;
    assert!(!error, "{content}");
    assert!(!reads.reads_matched());
    assert!(reads.halted().is_none());
}

#[test]
fn a_coded_refusal_carried_inside_an_io_error_keeps_its_code() {
    use nika_kernel::io::fs::FsError;
    for (code, reason) in [
        ("NIKA-SEC-004", "NIKA-SEC-004 · outside the boundary"),
        ("NIKA-AUTH-012", "NIKA-AUTH-012 · a credential store"),
        (
            "NIKA-SEC-010",
            "NIKA-SEC-010 · approval.world_changed · `x`: its bytes differ",
        ),
    ] {
        let failure = super::judged_fs::judged_refusal(&FsError::Io {
            reason: reason.to_owned(),
        })
        .expect("read back");
        assert_eq!(failure.code, code);
    }
    assert!(
        super::judged_fs::judged_refusal(&FsError::Io {
            reason: "disk full".to_owned()
        })
        .is_none()
    );
}

/// A backend with no pinned read (a virtual fs, an embedder's own) cannot serve the moved doors
/// under a declared boundary, as `nika:read` already could not: the read names why.
#[tokio::test]
async fn a_pinless_backend_refuses_a_moved_door_under_a_declared_boundary() {
    use nika_kernel_mock::MockFs;
    let rows = serde_json::json!([{ "team": "A", "count": 1 }]).to_string();
    let d = BuiltinDispatcher::new(
        Arc::new(MockFs::new().with_file("rows.json", rows)),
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
    let result = d
        .execute(ToolCall::new(
            "t",
            "nika:chart",
            serde_json::json!({
                "data": { "path": "rows.json" },
                "chart": { "type": "bar", "x": "team", "y": "count" },
                "out": "chart.svg",
            }),
        ))
        .await
        .expect("dispatches");
    assert!(
        result.is_error && result.content.contains("pinned read unavailable"),
        "{}",
        result.content
    );
}
