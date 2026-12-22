// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! What a teardown owes beyond the files its own tasks wrote: those its
//! resume put back, those its child workflows left, and the bytes it replaced
//! although the read its journal answered never saw them.

#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::collections::BTreeMap;
use std::os::unix::fs::MetadataExt as _;

use nika_event::settlement::{RunCause, RunSettlement};
use nika_runtime::TaskRecord;

use super::*;

const STAMP: &str = "2026-12-21T10-00-00Z-re01";

const STAGED: &str = ".nika/originals/run/1-file.txt";

/// A child call and a gate that refused.
const CALLING: &str = r#"
nika: calling
permits:
  tools: ["nika:assert"]
tasks:
  call:
    invoke: { workflow: "./child.nika" }
  gate:
    after: { call: success }
    invoke: { tool: "nika:assert", args: { condition: false, message: "no" } }
"#;

fn parsed(yaml: &str) -> RawWorkflow {
    nika_schema::parse(
        yaml,
        nika_schema::FileId::new(0),
        nika_schema::ParseMode::Strict,
    )
    .expect("fixture parses")
}

fn put(root: &Path, path: &str, body: &str) -> PathBuf {
    let file = root.join(path);
    std::fs::create_dir_all(file.parent().expect("parent")).expect("mkdir");
    std::fs::write(&file, body).expect("write");
    file
}

fn created(root: &Path, path: &str) -> WriteOrigin {
    let meta = std::fs::symlink_metadata(root.join(path)).expect("meta");
    let identity = nika_kernel::fs::FileIdentity::new(meta.dev(), meta.ino(), meta.nlink());
    WriteOrigin::Created {
        file: Some(CreatedFile::new(identity, meta.len())),
    }
}

/// A run in `state` whose call settled, served from its journal or not.
fn outcome(state: RunState, cause: RunCause, served: bool) -> RunOutcome {
    let mut call = TaskRecord::unran(TaskStatus::Success, TerminalCause::Normal);
    call.output = serde_json::json!({});
    let records = BTreeMap::from([("call".to_owned(), call)]);
    let mut outcome = RunOutcome::new(false, records, BTreeMap::new())
        .with_settlement(RunSettlement::new(state, cause));
    if served {
        outcome.cache_hits = vec!["call".to_owned()];
    }
    outcome
}

fn field(event: &Event, key: &str) -> Option<String> {
    (event.fields.iter())
        .find(|field| field.key == key)
        .map(|field| match &field.value {
            FieldValue::String(text) => text.clone(),
            FieldValue::Int(count) => count.to_string(),
            other => panic!("{key}: {other:?}"),
        })
}

/// A failed run attends to what its resume put back and still stands, whoever
/// wrote it, and names its children's files, which stay where they are.
#[test]
fn a_failed_run_moves_what_was_put_back_and_names_its_childrens_files() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = tmp.path();
    put(root, "out/back.txt", "put back");
    put(root, "out/child.txt", "the child's");
    let back = created(root, "out/back.txt");
    let origin_of = |path: &str| (path == "out/back.txt").then(|| back.clone());
    let ledger = Ledger {
        origin_of: &origin_of,
        adopted: vec!["out/back.txt".to_owned(), "out/gone.txt".to_owned()],
        children: vec!["out/child.txt".to_owned(), "out/undone.txt".to_owned()],
        unseen: Vec::new(),
    };
    let wf = parsed(CALLING);
    let failed = outcome(RunState::Failed, RunCause::TaskFailed, false);

    let debt = Debt::of_failure(root, &wf, &failed, &ledger);
    let fold = quarantine(root, &debt, STAMP, &origin_of);

    let dir = Path::new(crate::store::QUARANTINE_DIR).join(STAMP);
    assert!(!root.join("out/back.txt").exists());
    assert_eq!(
        std::fs::read_to_string(root.join(&dir).join("back.txt")).expect("moved"),
        "put back"
    );
    assert_eq!(fold["outputs"].as_array().map(Vec::len), Some(1));
    assert_eq!(fold["outputs"][0]["path"], "out/back.txt");
    assert!(root.join("out/child.txt").exists(), "a child's file stays");
    assert_eq!(
        fold["kept"],
        serde_json::json!([{
            "path": "out/child.txt", "action": "kept_in_place", "reason": "child_workflow",
        }])
    );
    assert!(fold.get("earlier_children").is_none());
    let event = recorded_event(&fold);
    assert_eq!(field(&event, "moved").as_deref(), Some("1"));
    assert_eq!(field(&event, "kept").as_deref(), Some("1"));
    assert_eq!(
        field(&event, "child_files").as_deref(),
        Some(r#"["out/child.txt"]"#)
    );
    assert_eq!(field(&event, "changed_since_read"), None);
}

/// A call served from an earlier leg's journal is named beside what this leg
/// attends to, and alone it makes nothing to attest.
#[test]
fn a_served_child_call_is_named_only_beside_a_debt() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = tmp.path();
    put(root, "out/back.txt", "put back");
    let back = created(root, "out/back.txt");
    let origin_of = |path: &str| (path == "out/back.txt").then(|| back.clone());
    let wf = parsed(CALLING);
    let failed = outcome(RunState::Failed, RunCause::TaskFailed, true);
    let ledger = |adopted: &[&str]| Ledger {
        origin_of: &origin_of,
        adopted: adopted.iter().map(|path| (*path).to_owned()).collect(),
        children: Vec::new(),
        unseen: Vec::new(),
    };

    assert!(Debt::of_failure(root, &wf, &failed, &ledger(&[])).is_empty());

    let debt = Debt::of_failure(root, &wf, &failed, &ledger(&["out/back.txt"]));
    let fold = quarantine(root, &debt, STAMP, &origin_of);
    assert_eq!(fold["earlier_children"], serde_json::json!(["call"]));
    assert_eq!(
        field(&recorded_event(&fold), "earlier_children").as_deref(),
        Some(r#"["call"]"#)
    );
}

/// Bytes a served read never saw are kept however the run ended, and nothing
/// else of a run that did not fail is touched.
#[test]
fn bytes_a_served_read_never_saw_are_kept_at_any_end() {
    let wf = parsed(CALLING);
    for (state, cause) in [
        (RunState::Succeeded, RunCause::Normal),
        (RunState::Paused, RunCause::HumanGate),
        (RunState::Cancelled, RunCause::Operator),
        (RunState::Failed, RunCause::TaskFailed),
    ] {
        let tmp = tempfile::tempdir().expect("tempdir");
        let root = tmp.path();
        put(root, "file.txt", "the run's");
        put(root, STAGED, "a person's");
        let origin_of = |path: &str| {
            (path == "file.txt").then(|| WriteOrigin::Existed {
                original: Ok(STAGED.into()),
            })
        };
        let ledger = Ledger {
            origin_of: &origin_of,
            adopted: Vec::new(),
            children: Vec::new(),
            unseen: vec![("file.txt".to_owned(), Ok(STAGED.into()))],
        };
        let debt = if state == RunState::Failed {
            Debt::of_failure(root, &wf, &outcome(state, cause, false), &ledger)
        } else {
            Debt::unseen_only(&ledger)
        };

        let fold = quarantine(root, &debt, STAMP, &origin_of);
        release_staging(&root.join(".nika/originals/run"), Some(&fold));

        let kept = Path::new(crate::store::QUARANTINE_DIR)
            .join(STAMP)
            .join("originals/file.txt");
        assert_eq!(
            std::fs::read_to_string(root.join(&kept)).expect("kept"),
            "a person's",
            "{state:?}"
        );
        assert_eq!(
            fold["kept"],
            serde_json::json!([{
                "path": "file.txt",
                "action": "kept_in_place",
                "original": kept,
                "reason": "changed_since_read",
            }]),
            "{state:?}"
        );
        assert_eq!(fold["outputs"], serde_json::json!([]), "{state:?}");
        assert_eq!(
            std::fs::read_to_string(root.join("file.txt")).expect("in place"),
            "the run's"
        );
        assert!(!root.join(".nika/originals/run").exists(), "{state:?}");
        assert_eq!(
            field(&recorded_event(&fold), "changed_since_read").as_deref(),
            Some(r#"["file.txt"]"#)
        );
    }
}

/// Bytes written over with no copy of them are stated once, with the cause,
/// however the run ended: also when it failed and owes the file itself. They
/// open no quarantine and hold no staging.
#[test]
fn bytes_written_over_with_no_copy_are_stated_once() {
    const WHY: &str = "no room left";
    let origin_of = |_: &str| {
        Some(WriteOrigin::Existed {
            original: Err(WHY.to_owned()),
        })
    };
    for paths in [vec![], vec!["file.txt".to_owned()]] {
        let tmp = tempfile::tempdir().expect("tempdir");
        let root = tmp.path();
        put(root, "file.txt", "the run's");
        put(root, ".nika/originals/run/1.json", "{}");
        let case = format!("owed: {paths:?}");
        let debt = Debt {
            paths,
            unseen: vec![("file.txt".to_owned(), Err(WHY.to_owned()))],
            ..Debt::default()
        };
        assert!(!debt.is_empty(), "{case}");

        let fold = quarantine(root, &debt, STAMP, &origin_of);
        release_staging(&root.join(".nika/originals/run"), Some(&fold));

        assert_eq!(
            fold["kept"],
            serde_json::json!([{
                "path": "file.txt",
                "action": "kept_in_place",
                "original_error": WHY,
                "reason": "changed_since_read",
            }]),
            "{case}"
        );
        assert!(!root.join(".nika/quarantine").exists(), "{case}");
        assert!(!root.join(".nika/originals/run").exists(), "{case}");
    }
}

/// The copy cannot move beside the quarantine: it stays where it was staged,
/// and the fold names that place and says why.
#[test]
fn a_copy_that_cannot_move_stays_where_it_was_staged() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = tmp.path();
    put(root, STAGED, "a person's");
    put(
        root,
        crate::store::QUARANTINE_DIR,
        "no folder can stand here",
    );
    let debt = Debt {
        unseen: vec![("file.txt".to_owned(), Ok(STAGED.into()))],
        ..Debt::default()
    };

    let fold = quarantine(root, &debt, STAMP, &|_| None);
    release_staging(&root.join(".nika/originals/run"), Some(&fold));

    assert_eq!(fold["kept"][0]["original"], STAGED);
    assert_eq!(fold["kept"][0]["reason"], "changed_since_read");
    assert!(fold["kept"][0]["original_error"].is_string(), "{fold}");
    assert_eq!(
        std::fs::read_to_string(root.join(STAGED)).expect("still staged"),
        "a person's"
    );

    release_staging(&root.join(".nika/originals/run"), None);
    assert!(
        !root.join(".nika/originals/run").exists(),
        "a staging nothing speaks for is released"
    );
}

/// A run its host stopped keeps what it replaced unseen, and a run with
/// nothing to say folds nothing and releases its staging.
#[test]
fn a_stopped_run_with_nothing_unseen_folds_nothing() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = tmp.path();
    put(root, STAGED, "a copy nobody needs");
    put(root, "put-back.txt", "x");
    let origins = WriteOrigins::new(".nika/originals/run".into());
    origins.adopt("put-back.txt", None);

    assert_eq!(attend_interrupted(root, None, &origins), None);

    assert!(
        root.join("put-back.txt").exists(),
        "a stopped run moves nothing"
    );
    assert!(!root.join(".nika/originals/run").exists());
}
