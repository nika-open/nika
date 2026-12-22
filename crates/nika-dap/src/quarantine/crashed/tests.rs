// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A crashed run's leftovers, settled at the next run's start: only on a
//! lease that reads dead, a created file only while its bytes are the run's.

#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::path::{Path, PathBuf};

use super::*;

/// The crashed run's execution id, and the journal stamp it named.
const UUID: &str = "01a1309c-17d4-7362-90dc-9bd0f733d248";
const STAMP: &str = "2026-10-12T14-54-58Z-d248";

fn sha(text: &str) -> String {
    crate::seal::sha256_hex(text.as_bytes())
}

/// A run's journal under `root`, its first frame naming the execution.
fn journal(root: &Path) -> PathBuf {
    let traces = root.join(crate::store::TRACE_DIR);
    std::fs::create_dir_all(&traces).expect("traces");
    let path = traces.join(format!("{STAMP}.ndjson"));
    let frame = serde_json::json!({ "kind": "workflow_started", "execution": { "uuid": UUID } });
    std::fs::write(&path, format!("{frame}\n")).expect("journal");
    path
}

/// The journal of a run that died: its lease exists and nobody holds it.
fn dead_journal(root: &Path) -> PathBuf {
    let path = journal(root);
    drop(crate::liveness::hold(&path).expect("lease"));
    path
}

/// The crashed run's staging directory, with its copies and records.
fn staging(root: &Path, files: &[(&str, &str)], records: &[serde_json::Value]) -> PathBuf {
    let dir = root
        .join(crate::store::ORIGINALS_DIR)
        .join(format!("exe-{UUID}"));
    std::fs::create_dir_all(&dir).expect("staging");
    for (name, bytes) in files {
        std::fs::write(dir.join(name), bytes).expect("copy");
    }
    for (n, record) in records.iter().enumerate() {
        std::fs::write(dir.join(format!("{}.json", n + 1)), record.to_string()).expect("record");
    }
    dir
}

/// A crashed run's record of a file it created at `path`, as its ledger
/// writes it: the digest of `text` and which file now stands there.
fn created(root: &Path, path: &str, text: &str) -> serde_json::Value {
    use std::os::unix::fs::MetadataExt as _;
    let meta = std::fs::symlink_metadata(root.join(path)).expect("the created file");
    serde_json::json!({
        "path": path,
        "origin": "created",
        "sha256": sha(text),
        "device": meta.dev(),
        "inode": meta.ino(),
        "len": meta.len(),
    })
}

fn read(root: &Path, path: &str) -> String {
    std::fs::read_to_string(root.join(path)).expect(path)
}

/// The crash the witness reproduced: the run edited the person's note,
/// created a report, and died. The report (still the run's bytes) moves to
/// the crashed run's quarantine; the note stays, its original kept beside
/// it; the manifest lets `--resume` of that journal put the report back.
#[cfg(unix)]
#[test]
fn a_dead_runs_own_files_move_and_the_persons_stay() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = tmp.path();
    let journal = dead_journal(root);
    std::fs::write(root.join("notes.md"), "a final note").expect("edited");
    std::fs::write(root.join("report.md"), "the report").expect("created");
    let staged = staging(
        root,
        &[("1-notes.md", "a draft note")],
        &[
            serde_json::json!({ "path": "notes.md", "origin": "existed", "original": "1-notes.md" }),
            created(root, "report.md", "the report"),
        ],
    );

    let folds = settle_crashed(root);

    let dir = format!(".nika/quarantine/{STAMP}");
    assert_eq!(folds.len(), 1, "{folds:?}");
    let fold = &folds[0];
    assert_eq!(fold["crashed"], STAMP);
    assert_eq!(
        fold["outputs"],
        serde_json::json!([{
            "path": "report.md", "quarantined_to": format!("{dir}/report.md"),
            "written_sha256": sha("the report"),
        }])
    );
    assert_eq!(
        fold["kept"],
        serde_json::json!([{
            "path": "notes.md",
            "action": "kept_in_place",
            "original": format!("{dir}/originals/notes.md"),
        }])
    );
    assert!(!root.join("report.md").exists(), "the run's own file moved");
    assert_eq!(read(root, &format!("{dir}/report.md")), "the report");
    assert_eq!(
        read(root, "notes.md"),
        "a final note",
        "the person's file stays"
    );
    assert_eq!(
        read(root, &format!("{dir}/originals/notes.md")),
        "a draft note"
    );
    assert!(
        fold["manifest"].is_string() && fold["manifest_sha256"].is_string(),
        "{fold}"
    );
    assert!(!staged.exists(), "the staging is released once settled");
    assert!(settle_crashed(root).is_empty(), "settled once");

    let restored = super::super::restore_at(root, &journal).expect("the manifest restores");
    assert_eq!(restored["restored"][0]["path"], "report.md");
    assert_eq!(read(root, "report.md"), "the report");
}

/// A created file the person changed since the crash, or one whose last
/// write left no digest, stays where it is, and the fold says why.
#[cfg(unix)]
#[test]
fn a_file_changed_since_the_crash_stays_in_place() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = tmp.path();
    dead_journal(root);
    std::fs::write(root.join("report.md"), "my own version").expect("the person's edit");
    std::fs::write(root.join("draft.md"), "unproven").expect("no digest");
    staging(
        root,
        &[],
        &[
            serde_json::json!({ "path": "report.md", "origin": "created", "sha256": sha("the report") }),
            serde_json::json!({ "path": "draft.md", "origin": "created" }),
            serde_json::json!({ "path": "gone.md", "origin": "created", "sha256": sha("x") }),
        ],
    );

    let folds = settle_crashed(root);

    assert_eq!(folds[0]["outputs"], serde_json::json!([]));
    assert_eq!(
        folds[0]["kept"],
        serde_json::json!([
            {
                "path": "report.md",
                "action": "kept_in_place",
                "reason": "it differs from what the last run wrote",
            },
            {
                "path": "draft.md",
                "action": "kept_in_place",
                "reason": "its last write left no digest to prove it unchanged",
            },
        ])
    );
    assert_eq!(read(root, "report.md"), "my own version");
    assert_eq!(read(root, "draft.md"), "unproven");
}

/// Dead only on positive evidence: a run whose lease is held, a staging
/// directory with no journal, and a journal without a lease are untouched.
#[cfg(unix)]
#[test]
fn a_live_or_unjudged_run_is_never_touched() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = tmp.path();
    std::fs::write(root.join("report.md"), "the report").expect("created");
    let records = [
        serde_json::json!({ "path": "report.md", "origin": "created", "sha256": sha("the report") }),
    ];
    let staged = staging(root, &[], &records);

    assert!(settle_crashed(root).is_empty(), "no journal: unknown");
    let journal = journal(root);
    assert!(settle_crashed(root).is_empty(), "no lease: unknown");
    let lease = crate::liveness::hold(&journal).expect("lease");
    assert!(settle_crashed(root).is_empty(), "a live run");
    drop(lease);

    assert!(staged.join("1.json").exists(), "the staging is as it was");
    assert_eq!(read(root, "report.md"), "the report");
    assert_eq!(settle_crashed(root).len(), 1, "dead now: settled");
}

/// A run killed during its own teardown already has its quarantine dir, and so
/// has one whose settlement was cut short by a later kill: its staging is left as
/// it is, never half merged, and the fold says so of both, with the dir that
/// holds what had been moved.
#[cfg(unix)]
#[test]
fn a_run_stopped_while_its_files_were_put_away_is_left_as_it_is() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = tmp.path();
    dead_journal(root);
    std::fs::create_dir_all(root.join(format!(".nika/quarantine/{STAMP}"))).expect("begun");
    let staged = staging(
        root,
        &[("1-notes.md", "a draft note")],
        &[serde_json::json!({ "path": "notes.md", "origin": "existed", "original": "1-notes.md" })],
    );

    let folds = settle_crashed(root);

    assert_eq!(
        folds[0]["reason"],
        "a run stopped while it put those files away"
    );
    assert_eq!(folds[0]["dir"], format!(".nika/quarantine/{STAMP}"));
    assert_eq!(
        folds[0]["staging_left"],
        serde_json::json!(format!(".nika/originals/exe-{UUID}"))
    );
    assert_eq!(
        read(root, &staged.join("1-notes.md").to_string_lossy()),
        "a draft note"
    );
}

/// A crashed run settled once whose staging still holds a copy no record names: the next run says
/// why the copy is still there, and claims no teardown that never began.
#[cfg(unix)]
#[test]
fn a_run_settled_before_is_not_said_to_have_begun_its_teardown() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = tmp.path();
    dead_journal(root);
    std::fs::write(root.join("report.md"), "the report").expect("created");
    let staged = staging(
        root,
        &[("7-notes.md", "a draft note")],
        &[created(root, "report.md", "the report")],
    );

    let first = settle_crashed(root);
    let next = settle_crashed(root);

    assert_eq!(first[0]["outputs"].as_array().map(Vec::len), Some(1));
    assert_eq!(first[0].get("reason"), None);
    assert_eq!(
        next[0]["reason"],
        "an earlier run settled it, and the copies there are originals of files it changed"
    );
    assert_eq!(next[0]["dir"], format!(".nika/quarantine/{STAMP}"));
    assert!(staged.join("7-notes.md").exists(), "never deleted");
}

/// A run killed while it wrote a record leaves the file that write was to put in place: it is no
/// copy, so it neither keeps the staging directory nor is said to be somebody's original.
#[cfg(unix)]
#[test]
fn a_record_the_crash_cut_short_keeps_no_staging_directory() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = tmp.path();
    dead_journal(root);
    std::fs::write(root.join("report.md"), "the report").expect("created");
    let staged = staging(
        root,
        &[(".nika-tmp.0123456789abcdef", "{\"path\":")],
        &[created(root, "report.md", "the report")],
    );

    let folds = settle_crashed(root);

    assert_eq!(folds[0]["outputs"].as_array().map(Vec::len), Some(1));
    assert_eq!(folds[0].get("staging_left"), None);
    assert!(!staged.exists(), "released");
}

/// Only a path inside the project is ever moved; a copy the records do
/// not name keeps the staging directory, named in the fold.
#[cfg(unix)]
#[test]
fn an_outside_path_stays_and_an_unrecorded_copy_keeps_the_staging() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = tmp.path();
    dead_journal(root);
    let staged = staging(
        root,
        &[("7-orphan.md", "an original without its record")],
        &[serde_json::json!({ "path": "../outside.md", "origin": "created", "sha256": sha("x") })],
    );

    let folds = settle_crashed(root);

    assert_eq!(
        folds[0]["kept"],
        serde_json::json!([
            { "path": "../outside.md", "action": "kept_in_place", "reason": "outside the project" },
        ])
    );
    assert_eq!(
        folds[0]["staging_left"],
        serde_json::json!(format!(".nika/originals/exe-{UUID}"))
    );
    assert!(staged.join("7-orphan.md").exists(), "never deleted");
}

/// A crashed run's created file moves only while it is the very file the
/// run's last write left: the same bytes in another file (renamed over it)
/// stay, and a record that names no file (an older engine's) moves nothing.
#[cfg(unix)]
#[test]
fn a_dead_runs_file_moves_only_while_it_is_the_same_file() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = tmp.path();
    dead_journal(root);
    std::fs::write(root.join("report.md"), "the report").expect("created");
    std::fs::write(root.join("draft.md"), "the draft").expect("created");
    let report = created(root, "report.md", "the report");
    std::fs::write(root.join("copy.tmp"), "the report").expect("same bytes");
    std::fs::rename(root.join("copy.tmp"), root.join("report.md")).expect("renamed over");
    staging(
        root,
        &[],
        &[
            report,
            serde_json::json!({ "path": "draft.md", "origin": "created", "sha256": sha("the draft") }),
        ],
    );

    let folds = settle_crashed(root);

    assert_eq!(
        folds[0]["outputs"],
        serde_json::json!([
            {
                "path": "report.md",
                "error": "another file stands at the path",
                "action": "left_in_place",
            },
            {
                "path": "draft.md",
                "error": "nothing proves the file is the one the run created",
                "action": "left_in_place",
            },
        ])
    );
    assert_eq!(read(root, "report.md"), "the report");
    assert_eq!(read(root, "draft.md"), "the draft");
}

/// One frame of a journal, as the engine writes it.
fn frame(kind: &str, fields: &[(&str, serde_json::Value)]) -> String {
    let fields: Vec<_> = (fields.iter())
        .map(|(key, value)| serde_json::json!({ "key": key, "value": value }))
        .collect();
    serde_json::json!({
        "kind": kind,
        "execution": { "uuid": UUID },
        "id": { "uuid": "01a1309c-17d4-7362-90dc-9bd0f733d249" },
        "timestamp": 1,
        "run": null,
        "correlation": null,
        "fields": fields,
    })
    .to_string()
}

/// The frames of `task` that settled, `kind` telling a write from one served, its `tool` having
/// answered `output`: what each call was allowed, then the task's end. A list is a fan-out's, whose
/// note names no tool.
fn settled(kind: &str, task: &str, tool: &str, output: &serde_json::Value) -> String {
    let rows = output.as_array().map_or(1, Vec::len);
    let note = match (kind, output) {
        ("task_cache_hit", _) => "cache hit".to_owned(),
        (_, serde_json::Value::Array(_)) => format!("for_each · {rows} items"),
        _ => format!("invoke · {tool}"),
    };
    let access = if tool == "nika:read" { "read" } else { "write" };
    let paths = (output.as_array()).map_or_else(|| vec![output], |rows| rows.iter().collect());
    let mut frames = Vec::new();
    for path in paths.iter().filter(|_| kind != "task_cache_hit") {
        let path = path.as_str().expect("a path");
        for (plane, gate) in [
            ("tool", tool.to_owned()),
            ("fs", format!("permits.fs.{access} {path}")),
        ] {
            let fields = [
                ("task", task.into()),
                ("plane", plane.into()),
                ("gate", gate.into()),
                ("decision", "allow".into()),
                ("why", "the permit covers it".into()),
            ];
            frames.push(frame("permit_checked", &fields));
        }
    }
    frames.push(frame(
        kind,
        &[
            ("task", task.into()),
            ("note", note.into()),
            ("def_hash", "d".into()),
            ("input_hash", "i".into()),
            ("output", output.to_string().into()),
        ],
    ));
    frames.join("\n")
}

/// A dead run's journal that holds `frames` after its first one.
fn dead_journal_of(root: &Path, frames: &[String]) -> PathBuf {
    let path = dead_journal(root);
    let mut lines = vec![frame("workflow_started", &[("workflow", "w".into())])];
    lines.extend_from_slice(frames);
    std::fs::write(&path, lines.join("\n") + "\n").expect("journal");
    path
}

/// A power failure may take a record the run did not wait for: missing, empty, torn, or naming no
/// path. The file it named is the run's by the journal alone, so it is never moved, the fold names
/// it with its task, and the resume finds nothing of it to put back. The other files settle as ever.
#[cfg(unix)]
#[test]
fn a_file_whose_record_is_missing_or_torn_is_named_and_never_moved() {
    for torn in [
        None,
        Some(""),
        Some(r#"{"path":"lost.md","origin":"crea"#),
        Some(r#"{"path":null,"origin":"created"}"#),
    ] {
        for stands in [true, false] {
            let case = format!("{torn:?} {stands}");
            let tmp = tempfile::tempdir().expect("tempdir");
            let root = tmp.path();
            let write = |task: &str, path: &str| {
                settled("task_completed", task, "nika:write", &path.into())
            };
            let journal =
                dead_journal_of(root, &[write("one", "known.md"), write("two", "lost.md")]);
            std::fs::write(root.join("known.md"), "the run's").expect("created");
            if stands {
                std::fs::write(root.join("lost.md"), "whose?").expect("created");
            }
            let staged = staging(root, &[], &[created(root, "known.md", "the run's")]);
            if let Some(torn) = torn {
                std::fs::write(staged.join("2.json"), torn).expect("torn");
            }

            let folds = settle_crashed(root);

            assert_eq!(folds.len(), 1, "{case}");
            assert_eq!(
                folds[0]["unrecorded"],
                serde_json::json!([{ "path": "lost.md", "task": "two", "stands": stands }]),
                "{case}"
            );
            assert_eq!(
                folds[0].get("torn_records"),
                torn.map(|_| serde_json::json!(1)).as_ref(),
                "{case}"
            );
            let outputs = folds[0]["outputs"].as_array().expect("outputs");
            assert_eq!(outputs.len(), 1, "{case}: only the recorded file moves");
            assert_eq!(outputs[0]["path"], "known.md", "{case}");
            assert_eq!(root.join("lost.md").exists(), stands, "{case}");
            assert_eq!(folds[0].get("kept"), None, "{case}");
            assert_eq!(folds[0].get("unfinished"), None, "{case}: every task ended");

            let restored = super::super::restore_at(root, &journal).expect("the manifest");
            assert_eq!(
                restored["restored"].as_array().map(Vec::len),
                Some(1),
                "{case}: nothing is put back in its name"
            );
            assert_eq!(restored["restored"][0]["path"], "known.md", "{case}");
            assert_eq!(root.join("lost.md").exists(), stands, "{case}");
        }
    }
}

/// The file a child workflow changed is recorded with its caller's, while what the child was
/// allowed is in the child's own journal: once every task ended, such a record does not say that
/// the run stopped inside one. The same record without the mark does.
#[cfg(unix)]
#[test]
fn the_record_of_a_childs_file_says_nothing_of_a_task_cut_short() {
    for (child, unfinished) in [(true, None), (false, Some(true))] {
        let tmp = tempfile::tempdir().expect("tempdir");
        let root = tmp.path();
        dead_journal_of(
            root,
            &[settled(
                "task_completed",
                "one",
                "nika:write",
                &"own.md".into(),
            )],
        );
        std::fs::write(root.join("own.md"), "own").expect("the run's");
        std::fs::write(root.join("childs.md"), "the child's").expect("changed");
        staging(
            root,
            &[("2-childs.md", "a person's")],
            &[
                created(root, "own.md", "own"),
                serde_json::json!({
                    "path": "childs.md", "origin": "existed", "original": "2-childs.md",
                    "child": child,
                }),
            ],
        );

        let folds = settle_crashed(root);

        let said = unfinished.map(serde_json::Value::from);
        assert_eq!(folds[0].get("unfinished"), said.as_ref(), "{child}");
        assert_eq!(folds[0]["kept"][0]["path"], "childs.md", "{child}");
        assert_eq!(
            read(
                root,
                &format!(".nika/quarantine/{STAMP}/originals/childs.md")
            ),
            "a person's",
            "{child}"
        );
    }
}

/// Only what this run wrote is named: each row of a fan-out, never the value a recovery gave, a
/// file an earlier leg wrote and this one was served, or another tool's answer. A record that
/// names the path settles it; one no task that ended was allowed to write says that the run
/// stopped inside a task, of which the journal holds nothing.
#[test]
fn only_a_file_the_dead_run_wrote_itself_is_named_for_want_of_a_record() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = tmp.path();
    let recovered = serde_json::json!({
        "class": "success", "cause": "recovered",
        "payload": { "attempts": 1, "recovered_from": { "code": "NIKA-X-001", "message": "m" } },
    });
    let fallback = settled(
        "task_completed",
        "fallback",
        "nika:write",
        &"mine.md".into(),
    );
    let (allowed, end) = fallback.rsplit_once('\n').expect("its calls, then its end");
    let mut fallback: serde_json::Value = serde_json::from_str(end).expect("a frame");
    let outcome = serde_json::json!({ "key": "outcome", "value": recovered.to_string() });
    (fallback["fields"].as_array_mut().expect("fields")).push(outcome);
    let rows = serde_json::json!(["out/a.md", "out/b.md"]);
    dead_journal_of(
        root,
        &[
            settled("task_cache_hit", "served", "nika:write", &"old.md".into()),
            settled("task_completed", "rows", "nika:write", &rows),
            settled("task_completed", "edits", "nika:edit", &"note.md".into()),
            settled("task_completed", "reads", "nika:read", &"read.md".into()),
            allowed.to_owned(),
            fallback.to_string(),
        ],
    );
    staging(
        root,
        &[],
        &[
            serde_json::json!({ "path": "out/a.md", "origin": "created" }),
            serde_json::json!({ "path": "gone.md", "origin": "created" }),
        ],
    );

    let folds = settle_crashed(root);

    assert_eq!(
        folds[0]["unrecorded"],
        serde_json::json!([
            { "path": "out/b.md", "task": "rows", "stands": false },
            { "path": "note.md", "task": "edits", "stands": false },
        ])
    );
    assert_eq!(
        folds[0]["unfinished"], true,
        "no task that ended wrote gone.md"
    );
}
