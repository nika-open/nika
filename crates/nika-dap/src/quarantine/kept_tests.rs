// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A run that refuses its input on purpose still delivers what explains the
//! refusal: a `nika:write` marked `keep_on_failure: true` stays in place, the
//! fold names it among `kept`, and the end of the run can say that the run
//! failed as designed.

#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::collections::BTreeMap;
use std::os::unix::fs::MetadataExt as _;

use nika_runtime::{TaskErrorRecord, TaskRecord};

use super::*;

const STAMP: &str = "2026-12-17T10-00-00Z-ke01";

/// A batch that writes its clean rows, its rejects and its report, then
/// refuses past a threshold. `MARK` is replaced by the rejects' and the
/// report's extra args.
const REFUSING: &str = r#"
nika: refusing
permits:
  tools: ["nika:write", "nika:assert"]
  fs: { write: ["out/**"] }
tasks:
  clean:
    invoke: { tool: "nika:write", args: { path: "out/clean.csv", content: "id\n1\n" } }
  rejects:
    invoke: { tool: "nika:write", args: { path: "out/rejects.csv", content: "id\n2\n"MARK } }
  report:
    invoke: { tool: "nika:write", args: { path: "out/report.md", content: "2 of 10 bad"MARK } }
  threshold:
    after: { clean: success, rejects: success, report: success }
    invoke: { tool: "nika:assert", args: { condition: false, message: "too many bad rows" } }
"#;

fn parsed(yaml: &str) -> RawWorkflow {
    nika_schema::parse(
        yaml,
        nika_schema::FileId::new(0),
        nika_schema::ParseMode::Strict,
    )
    .expect("fixture parses")
}

fn wrote(path: &str) -> TaskRecord {
    let mut record = TaskRecord::unran(TaskStatus::Success, TerminalCause::Normal);
    record.output = serde_json::json!(path);
    record
}

fn failed(code: &str, message: &str) -> TaskRecord {
    let mut record = TaskRecord::unran(TaskStatus::Failure, TerminalCause::VerbError);
    record.error = Some(TaskErrorRecord::new(code, message, false));
    record
}

fn refused() -> TaskRecord {
    failed(
        "NIKA-BUILTIN-ASSERT-001",
        "tool `nika:assert` reported an error: NIKA-BUILTIN-ASSERT-001 · too many bad rows",
    )
}

fn outcome(records: Vec<(&str, TaskRecord)>) -> RunOutcome {
    let records: BTreeMap<String, TaskRecord> = (records.into_iter())
        .map(|(id, record)| (id.to_owned(), record))
        .collect();
    RunOutcome::new(false, records, BTreeMap::new())
}

/// The refusing batch's records: three writes, then the assert refused.
fn refusing_outcome() -> RunOutcome {
    outcome(vec![
        ("clean", wrote("out/clean.csv")),
        ("rejects", wrote("out/rejects.csv")),
        ("report", wrote("out/report.md")),
        ("threshold", refused()),
    ])
}

/// Create `path` under `root` as the run would, and say what the ledger
/// records for it.
fn create(root: &Path, path: &str, body: &str) -> WriteOrigin {
    WriteOrigin::Created {
        file: Some(made(root, path, body)),
    }
}

/// Create `path` under `root` as a write marked `keep_on_failure: true`
/// would: the ledger keeps the digest of the bytes it left.
fn report(root: &Path, path: &str, body: &str) -> WriteOrigin {
    use sha2::Digest as _;
    let digest: [u8; 32] = sha2::Sha256::digest(body.as_bytes()).into();
    WriteOrigin::Created {
        file: Some(made(root, path, body).with_report(digest)),
    }
}

fn made(root: &Path, path: &str, body: &str) -> CreatedFile {
    let file = root.join(path);
    std::fs::create_dir_all(file.parent().expect("parent")).expect("mkdir");
    std::fs::write(&file, body).expect("write");
    let meta = std::fs::symlink_metadata(&file).expect("meta");
    let identity = nika_kernel::fs::FileIdentity::new(meta.dev(), meta.ino(), meta.nlink());
    CreatedFile::new(identity, meta.len())
}

fn journal() -> PathBuf {
    Path::new(".nika/traces").join(format!("{STAMP}.ndjson"))
}

/// The rejects and the report stay where the person looks for them; the
/// clean rows of a refused batch move, as before; the fold names both.
#[test]
fn a_write_marked_keep_on_failure_stays_and_the_fold_names_it() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = tmp.path();
    let mut ledger = BTreeMap::new();
    ledger.insert(
        "out/clean.csv".to_owned(),
        create(root, "out/clean.csv", "id\n1\n"),
    );
    for (path, body) in [
        ("out/rejects.csv", "id\n2\n"),
        ("out/report.md", "2 of 10 bad"),
    ] {
        ledger.insert(path.to_owned(), report(root, path, body));
    }
    let wf = parsed(&REFUSING.replace("MARK", ", keep_on_failure: true"));

    let fold = attend_origins(root, &wf, &refusing_outcome(), Some(&journal()), &|path| {
        ledger.get(path).cloned()
    })
    .expect("a failed run with writes folds");

    let dir = Path::new(crate::store::QUARANTINE_DIR).join(STAMP);
    assert_eq!(
        fold["outputs"],
        serde_json::json!([{
            "path": "out/clean.csv",
            "quarantined_to": dir.join("clean.csv").to_string_lossy(),
        }])
    );
    assert_eq!(
        fold["kept"],
        serde_json::json!([
            { "path": "out/rejects.csv", "action": "kept_in_place", "reason": KEPT_REPORT },
            { "path": "out/report.md", "action": "kept_in_place", "reason": KEPT_REPORT },
        ])
    );
    assert!(!root.join("out/clean.csv").exists(), "the clean rows moved");
    assert_eq!(
        std::fs::read_to_string(root.join("out/rejects.csv")).expect("in place"),
        "id\n2\n"
    );
    assert_eq!(
        std::fs::read_to_string(root.join("out/report.md")).expect("in place"),
        "2 of 10 bad"
    );
    let manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(root.join(&dir).join(MANIFEST)).expect("manifest"))
            .expect("json");
    assert_eq!(
        manifest["kept"], fold["kept"],
        "the manifest records the fold"
    );
}

/// Unmarked, the same run moves all three files: nothing changes for a
/// workflow that does not ask.
#[test]
fn without_the_mark_every_created_file_still_moves() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = tmp.path();
    let mut ledger = BTreeMap::new();
    for path in ["out/clean.csv", "out/rejects.csv", "out/report.md"] {
        ledger.insert(path.to_owned(), create(root, path, "x"));
    }
    let wf = parsed(&REFUSING.replace("MARK", ""));

    let fold = attend_origins(root, &wf, &refusing_outcome(), Some(&journal()), &|path| {
        ledger.get(path).cloned()
    })
    .expect("folds");

    assert_eq!(fold["outputs"].as_array().map(Vec::len), Some(3));
    assert!(fold.get("kept").is_none(), "nothing kept: {fold}");
}

/// A run whose only write is its report still says what it kept, and opens
/// no quarantine directory for it.
#[test]
fn a_report_alone_is_named_and_nothing_moves() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = tmp.path();
    let made = report(root, "out/report.md", "why");
    let wf = parsed(
        "nika: alone\npermits:\n  tools: [\"nika:write\", \"nika:assert\"]\n  fs: { write: \
         [\"out/**\"] }\ntasks:\n  report:\n    invoke: { tool: \"nika:write\", args: { path: \
         \"out/report.md\", content: \"why\", keep_on_failure: true } }\n  threshold:\n    \
         after: { report: success }\n    invoke: { tool: \"nika:assert\", args: { condition: \
         false } }\n",
    );
    let run = outcome(vec![
        ("report", wrote("out/report.md")),
        ("threshold", refused()),
    ]);

    let fold = attend_origins(root, &wf, &run, Some(&journal()), &|path| {
        (path == "out/report.md").then(|| made.clone())
    })
    .expect("the report is named");

    assert_eq!(fold["outputs"], serde_json::json!([]));
    assert_eq!(fold["kept"][0]["reason"], serde_json::json!(KEPT_REPORT));
    assert!(root.join("out/report.md").is_file(), "in place");
    assert!(!root.join(".nika").exists(), "no move, no directory");
}

/// A marked write over a person's own file keeps their original aside, as
/// any write over it does: the file stays theirs, never named a report.
#[test]
fn a_report_over_a_persons_file_keeps_their_original() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = tmp.path();
    std::fs::create_dir_all(root.join("out")).expect("mkdir");
    std::fs::write(root.join("out/report.md"), "this run's report").expect("write");
    let staged = Path::new(crate::store::ORIGINALS_DIR)
        .join("run-1")
        .join("1-report.md");
    std::fs::create_dir_all(root.join(staged.parent().expect("parent"))).expect("mkdir");
    std::fs::write(root.join(&staged), "last week's report").expect("stage");

    let fold = quarantine_paths(root, &[], &["out/report.md".to_owned()], STAMP, &|_| {
        Some(WriteOrigin::Existed {
            original: Ok(staged.clone()),
        })
    });

    let original = Path::new(crate::store::QUARANTINE_DIR)
        .join(STAMP)
        .join("originals/report.md");
    assert_eq!(
        fold["kept"],
        serde_json::json!([{
            "path": "out/report.md",
            "action": "kept_in_place",
            "original": original.to_string_lossy(),
        }]),
        "a person's file follows its own law: it is no report"
    );
    assert_eq!(
        std::fs::read_to_string(root.join(&original)).expect("original kept"),
        "last week's report"
    );
}

/// Only a literal `true` on a `nika:write` marks a report.
#[test]
fn only_a_literal_true_on_a_write_marks_a_report() {
    let marked = |args: &str, tool: &str| {
        let wf = parsed(&format!(
            "nika: m\npermits:\n  tools: [\"{tool}\"]\n  fs: {{ write: [\"**\"] }}\ntasks:\n  \
             w:\n    invoke: {{ tool: \"{tool}\", args: {{ path: \"a.txt\"{args} }} }}\n"
        ));
        keeps_on_failure(&wf.tasks[0].value)
    };
    assert!(marked(", content: x, keep_on_failure: true", "nika:write"));
    assert!(!marked(
        ", content: x, keep_on_failure: false",
        "nika:write"
    ));
    assert!(!marked(", content: x", "nika:write"));
    assert!(!marked(
        ", content: x, keep_on_failure: \"true\"",
        "nika:write"
    ));
    assert!(!marked(
        ", find: a, replace: b, keep_on_failure: true",
        "nika:edit"
    ));
}

/// A run that failed only because its asserts refused failed as designed,
/// in their own words; any other failure is not a design.
#[test]
fn a_refusing_assert_is_the_designed_failure_and_nothing_else_is() {
    let wf = parsed(&REFUSING.replace("MARK", ""));
    assert_eq!(
        designed_refusal(&wf, &refusing_outcome()).as_deref(),
        Some("too many bad rows")
    );

    let crashed = outcome(vec![
        ("clean", failed("NIKA-BUILTIN-WRITE-001", "disk full")),
        ("threshold", refused()),
    ]);
    assert_eq!(designed_refusal(&wf, &crashed), None, "a crash beside it");

    let not_an_assert = outcome(vec![("clean", failed("NIKA-BUILTIN-ASSERT-001", "no"))]);
    assert_eq!(
        designed_refusal(&wf, &not_an_assert),
        None,
        "the code alone"
    );

    let green = RunOutcome::new(true, BTreeMap::new(), BTreeMap::new());
    assert_eq!(designed_refusal(&wf, &green), None, "a green run");
}

/// The failure path's files are counted among what the run kept.
#[test]
fn the_failure_paths_files_are_named() {
    let wf = parsed(
        "nika: fp\npermits:\n  tools: [\"nika:write\", \"nika:assert\"]\n  fs: { write: \
         [\"**\"] }\ntasks:\n  threshold:\n    invoke: { tool: \"nika:assert\", args: { \
         condition: false } }\n  why:\n    after: { threshold: failure }\n    invoke: { tool: \
         \"nika:write\", args: { path: \"why.md\", content: \"x\" } }\n",
    );
    let run = outcome(vec![("threshold", refused()), ("why", wrote("why.md"))]);
    assert_eq!(failure_path_outputs(&wf, &run), ["why.md"]);
    let green = RunOutcome::new(true, BTreeMap::new(), BTreeMap::new());
    assert!(failure_path_outputs(&wf, &green).is_empty());
}

/// #2480 · A marked file another task rewrote after it holds bytes the
/// refusal withholds: it is no longer the report, and it moves with the
/// rest, its reason named.
#[test]
fn a_marked_file_rewritten_after_its_report_is_quarantined() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = tmp.path();
    // `report` wrote its digest, then `clean` wrote the same path: the
    // ledger's last write was unmarked.
    let rewritten = create(root, "out/report.csv", "every row, the bad ones too");
    let wf = parsed(
        "nika: rewritten\npermits:\n  tools: [\"nika:write\", \"nika:assert\"]\n  fs: { write: \
         [\"out/**\"] }\ntasks:\n  report:\n    invoke: { tool: \"nika:write\", args: { path: \
         \"out/report.csv\", content: \"bad rows\", keep_on_failure: true } }\n  clean:\n    \
         after: { report: success }\n    invoke: { tool: \"nika:write\", args: { path: \
         \"out/report.csv\", content: \"every row\" } }\n  threshold:\n    after: { clean: \
         success }\n    invoke: { tool: \"nika:assert\", args: { condition: false } }\n",
    );
    let run = outcome(vec![
        ("report", wrote("out/report.csv")),
        ("clean", wrote("out/report.csv")),
        ("threshold", refused()),
    ]);

    let fold = attend_origins(root, &wf, &run, Some(&journal()), &|path| {
        (path == "out/report.csv").then(|| rewritten.clone())
    })
    .expect("folds");

    let dir = Path::new(crate::store::QUARANTINE_DIR).join(STAMP);
    assert_eq!(
        fold["outputs"],
        serde_json::json!([{
            "path": "out/report.csv",
            "quarantined_to": dir.join("report.csv").to_string_lossy(),
            "reason": NOT_THE_REPORT,
            "why": "a later write replaced the bytes its marked write left",
        }])
    );
    assert!(fold.get("kept").is_none(), "nothing kept: {fold}");
    assert!(
        !root.join("out/report.csv").exists(),
        "the withheld rows moved"
    );
}

/// #2480 · Bytes changed after the marked write, the same file and the same
/// size: the digest tells, and the file moves.
#[test]
fn a_marked_file_whose_bytes_changed_is_quarantined() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = tmp.path();
    let marked = report(root, "out/report.md", "AAAA");
    std::fs::write(root.join("out/report.md"), "BBBB").expect("rewrite in place");
    let wf = parsed(&REFUSING.replace("MARK", ", keep_on_failure: true"));
    let run = outcome(vec![
        ("report", wrote("out/report.md")),
        ("threshold", refused()),
    ]);

    let fold = attend_origins(root, &wf, &run, Some(&journal()), &|path| {
        (path == "out/report.md").then(|| marked.clone())
    })
    .expect("folds");

    assert_eq!(fold["outputs"][0]["path"], "out/report.md");
    assert_eq!(fold["outputs"][0]["reason"], NOT_THE_REPORT);
    assert_eq!(
        fold["outputs"][0]["why"],
        "its bytes changed after its marked write"
    );
    assert!(fold["outputs"][0].get("quarantined_to").is_some(), "{fold}");
}
