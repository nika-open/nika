// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
// This suite executes the real `nika-cli` binary (CARGO_BIN_EXE) — its
// whole job is the binary contract, so it spawns processes (the same
// sanctioned carve-out as resume_e2e.rs / trace_export_e2e.rs).
#![allow(clippy::disallowed_types)]

//! F-P14 (NEP-0017 · « obligation de fin — la dette du run », sous le mot
//! réservé `finally`) at the REAL binary — palier v1, the quarantine:
//!
//! - **(a) the positive** — a FAILED run whose writer tasks settled
//!   Success sees the files it CREATED moved under
//!   `.nika/quarantine/<run-stamp>/`, while a person's own file it only
//!   edited stays in place with its original kept under `originals/`;
//!   both attested on the terminal `run_sealed` line's
//!   `covers["quarantine"]` (the F-P2 teardown's receipt surface — F-P2
//!   proves THAT the end happened, F-P14 says WHAT it must do) and in the
//!   dir's `manifest.json`.
//! - **(b) the clean posture** — a SUCCESSFUL run attests NOTHING: the
//!   `quarantine` key stays OUT of the covers (absent is honest).
//! - **(c) the negative acceptance (v1 semantics)** — a follow-up run
//!   reading the OLD path fails LOUD (`NIKA-BUILTIN-READ-001`): the move
//!   is what keeps a semi-written artifact from re-entering as the next
//!   run's input. (The true check-side cross-run finding — prior
//!   quarantine lists × the next workflow's read paths — is the named
//!   v2 owe.)
//! - **(d) resume** — resuming the failed run puts its moved files back
//!   before the run starts (its cache hits name them as written).
//! - **(e) the failure path** — a writer admitted by `after: failure`
//!   writes the record of the failure: its file stays.
//! - **(f) a refused run** — a run refused because a guarded file changed
//!   (`NIKA-1713`) is not resumed: nothing comes back from its quarantine. The
//!   project file it left is held under the operator's home: no run starts
//!   while it holds that content, and other content lifts the hold; with no
//!   home known, no hold is kept.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

#[path = "support/hostless.rs"]
mod hostless;
#[path = "quarantine_e2e/later_legs.rs"]
mod later_legs;
#[cfg(unix)]
#[path = "quarantine_e2e/made_again.rs"]
mod made_again;

/// A `nika` under a scratch operator's home of this test process, the keychain left alone: no
/// run of this suite reads or writes the operator's own guard folders. A test that needs a home
/// of its own sets it on top ([`scratch_home`]).
fn bin() -> Command {
    static HOME: std::sync::OnceLock<tempfile::TempDir> = std::sync::OnceLock::new();
    let home = HOME.get_or_init(|| tempfile::tempdir().expect("a scratch home"));
    let mut command = hostless::command(env!("CARGO_BIN_EXE_nika"));
    command.envs(scratch_home(home.path()));
    command
}

/// A hermetic run-signing key pair on disk (minisign is a dev-dep): the
/// seal — and with it the quarantine attestation — only lands when a
/// key exists. The `NIKA_RUN_*_FILE` custody path is checked FIRST (the
/// CI door), so the OS keychain is never touched.
fn signing_key(dir: &Path) -> [(String, String); 3] {
    let pair = minisign::KeyPair::generate_unencrypted_keypair().expect("keypair mints");
    let key = dir.join("run-signing.key");
    let pub_ = dir.join("run-signing.pub");
    std::fs::write(&key, pair.sk.to_box(None).expect("sk box").to_string()).expect("write key");
    // A secret key other users can read is refused, as ssh refuses one: the hermetic key is 0600.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(&key, std::fs::Permissions::from_mode(0o600)).expect("key mode");
    }
    std::fs::write(&pub_, pair.pk.to_box().expect("pk box").to_string()).expect("write pub");
    [
        (
            "NIKA_RUN_KEY_FILE".to_owned(),
            key.to_string_lossy().into_owned(),
        ),
        (
            "NIKA_RUN_PUB_FILE".to_owned(),
            pub_.to_string_lossy().into_owned(),
        ),
        // The minted box's password is the empty one — pin it so an
        // ambient operator setting never leaks into the rehearsal.
        ("NIKA_RUN_KEY_PASSWORD".to_owned(), String::new()),
    ]
}

fn nika_run(dir: &Path, wf: &str, envs: &[(String, String)]) -> Output {
    bin()
        .args(["run", wf, "--json", "--color", "never"])
        .current_dir(dir)
        .envs(envs.iter().map(|(k, v)| (k, v)))
        .output()
        .expect("binary runs")
}

/// The run's ONE journal (one invocation wrote exactly one).
fn journal(dir: &Path) -> PathBuf {
    std::fs::read_dir(dir.join(".nika/traces"))
        .expect("traces dir")
        .filter_map(Result::ok)
        .map(|e| e.path())
        .find(|p| p.extension().is_some_and(|x| x == "ndjson"))
        .expect("one journal")
}

/// The terminal `run_sealed` line's parsed `covers` object (the receipt
/// surface the quarantine fold rides).
fn sealed_covers(journal: &Path) -> serde_json::Value {
    let text = std::fs::read_to_string(journal).expect("journal reads");
    let line = text
        .lines()
        .find(|l| l.contains("\"kind\":\"run_sealed\""))
        .expect("the journal sealed (the hermetic key rides)");
    let frame: serde_json::Value = serde_json::from_str(line).expect("one JSON event");
    let covers = frame["fields"]
        .as_array()
        .expect("fields")
        .iter()
        .find(|kv| kv["key"] == "covers")
        .and_then(|kv| kv["value"].as_str())
        .expect("the covers field");
    serde_json::from_str(covers).expect("covers parses")
}

/// The failing workflow: two writers settle Success (`first` writes,
/// `fix` edits a pre-existing note), then `boom` fails the run AFTER
/// them — the semi-written debt of F-P14.
const FAIL_WF: &str = r#"
nika: quarantine-e2e
permits:
  tools: ["nika:write", "nika:edit"]
  fs: { write: ["semi.txt", "note.txt"], read: ["note.txt"] }
  exec: ["false"]
tasks:
  first:
    invoke: { tool: "nika:write", args: { path: "semi.txt", content: "written before the crash" } }
  fix:
    invoke: { tool: "nika:edit", args: { path: "note.txt", find: "draft", replace: "final" } }
  boom:
    after: { first: success, fix: success }
    exec: { command: ["false"] }
"#;

/// Seed the failing rehearsal: the workflow + the note `fix` edits.
fn fail_dir() -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("tmpdir");
    std::fs::write(dir.path().join("w.nika"), FAIL_WF).expect("workflow");
    std::fs::write(dir.path().join("note.txt"), "a draft note").expect("the edit target");
    dir
}

/// (a) The positive: the failed run's semi-written outputs MOVE under
/// `.nika/quarantine/<run-stamp>/` and the fold rides the seal's covers.
#[test]
fn a_failed_run_quarantines_its_semi_written_outputs_and_attests_them() {
    let dir = fail_dir();
    let envs = signing_key(dir.path());
    let run = nika_run(dir.path(), "w.nika", &envs);
    assert_eq!(
        run.status.code(),
        Some(1),
        "the workflow failed · stderr: {}",
        String::from_utf8_lossy(&run.stderr)
    );

    // The MOVE (the substance): the file the run created is gone, its
    // bytes live under the quarantine dir named by the journal's own stamp.
    let covers = sealed_covers(&journal(dir.path()));
    let fold = &covers["quarantine"];
    let qdir = fold["dir"].as_str().expect("the fold names its dir");
    assert!(
        qdir.starts_with(".nika/quarantine/"),
        "the debt rides beside the journals: {qdir}"
    );
    assert!(
        !dir.path().join("semi.txt").exists(),
        "the created file's old path no longer exists"
    );
    let moved = dir.path().join(qdir);
    assert_eq!(
        std::fs::read_to_string(moved.join("semi.txt")).expect("the write moved"),
        "written before the crash"
    );
    // The person's own note never moves: it stays edited where they keep
    // it, and its original waits under `originals/`.
    assert_eq!(
        std::fs::read_to_string(dir.path().join("note.txt")).expect("the note stays"),
        "a final note"
    );
    assert_eq!(
        std::fs::read_to_string(moved.join("originals/note.txt")).expect("the original kept"),
        "a draft note"
    );
    assert!(
        !dir.path()
            .join(".nika/originals")
            .read_dir()
            .is_ok_and(|mut d| d.next().is_some()),
        "the staged originals are released once the run settled"
    );

    // The ATTESTATION: the created file with its target, the kept one
    // with its original, and the same fold in the dir's manifest.
    let outputs = fold["outputs"].as_array().expect("the outputs fold");
    assert_eq!(outputs.len(), 1, "only the created file moved: {fold}");
    assert_eq!(outputs[0]["path"], serde_json::json!("semi.txt"));
    assert_eq!(
        outputs[0]["quarantined_to"],
        serde_json::json!(format!("{qdir}/semi.txt"))
    );
    assert_eq!(fold["kept"][0]["path"], serde_json::json!("note.txt"));
    assert_eq!(
        fold["kept"][0]["original"],
        serde_json::json!(format!("{qdir}/originals/note.txt"))
    );
    let manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(moved.join("manifest.json")).expect("manifest"))
            .expect("manifest parses");
    assert_eq!(manifest["outputs"], fold["outputs"]);
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert!(
        stderr.contains("note.txt stays in place") && stderr.contains("semi.txt"),
        "the person is told where their files are: {stderr}"
    );
}

/// (d) Resuming the failed run puts the file it created back before the
/// run starts: the resumed run's cache hit names it as written. The file
/// is the resumed run's own from then on, so when that run fails too
/// (`boom` fails again), it moves to the resumed run's quarantine with its
/// bytes instead of passing for a whole one.
#[test]
fn resuming_the_failed_run_puts_its_files_back() {
    let dir = fail_dir();
    let envs = signing_key(dir.path());
    let first = nika_run(dir.path(), "w.nika", &envs);
    assert_eq!(first.status.code(), Some(1), "the debt run failed");
    assert!(!dir.path().join("semi.txt").exists(), "quarantined");
    let trace = journal(dir.path());

    let resumed = bin()
        .args(["run", "w.nika", "--json", "--color", "never", "--resume"])
        .arg(&trace)
        .current_dir(dir.path())
        .envs(envs.iter().map(|(k, v)| (k, v)))
        .output()
        .expect("binary runs");
    let stderr = String::from_utf8_lossy(&resumed.stderr);
    assert!(
        stderr.contains("put back semi.txt"),
        "the restore is said: {stderr}"
    );
    assert_eq!(resumed.status.code(), Some(1), "boom fails again: {stderr}");
    let latest = journals(dir.path())
        .into_iter()
        .find(|other| *other != trace)
        .expect("the resumed run keeps its own journal");
    let fold = &sealed_covers(&latest)["quarantine"];
    let moved = fold["outputs"]
        .as_array()
        .and_then(|outputs| outputs.iter().find(|o| o["path"] == "semi.txt"))
        .and_then(|o| o["quarantined_to"].as_str())
        .unwrap_or_else(|| panic!("the file put back moved again: {fold}"));
    assert!(
        moved.contains(&stamp(&latest)),
        "{moved} is the resumed run's own quarantine"
    );
    assert_eq!(
        std::fs::read_to_string(dir.path().join(moved)).expect("its bytes moved with it"),
        "written before the crash"
    );
    assert!(
        !dir.path().join("semi.txt").exists(),
        "nothing passes for a whole file"
    );
}

/// Every journal of the project, oldest stamp first.
fn journals(dir: &Path) -> Vec<PathBuf> {
    let mut all: Vec<PathBuf> = std::fs::read_dir(dir.join(".nika/traces"))
        .expect("traces dir")
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "ndjson"))
        .collect();
    all.sort();
    all
}

/// The `task` field of every frame of `kind` in a journal, in order.
fn tasks_of(journal: &Path, kind: &str) -> Vec<String> {
    let text = std::fs::read_to_string(journal).expect("journal reads");
    text.lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .filter(|frame| frame["kind"] == kind)
        .filter_map(|frame| {
            frame["fields"]
                .as_array()?
                .iter()
                .find(|kv| kv["key"] == "task")?["value"]
                .as_str()
                .map(str::to_owned)
        })
        .collect()
}

/// The artifact list: every file under the project, relative and sorted,
/// but the journals and the hermetic signing key pair.
fn artifact_list(dir: &Path) -> Vec<String> {
    fn walk(root: &Path, at: &Path, out: &mut Vec<String>) {
        for entry in std::fs::read_dir(at)
            .expect("dir reads")
            .filter_map(Result::ok)
        {
            let path = entry.path();
            if path.is_dir() {
                walk(root, &path, out);
            } else {
                let rel = path.strip_prefix(root).expect("under the root");
                out.push(rel.to_string_lossy().replace('\\', "/"));
            }
        }
    }
    let mut out = Vec::new();
    walk(dir, dir, &mut out);
    out.retain(|p| {
        !p.starts_with(".nika/traces/") && p != "run-signing.key" && p != "run-signing.pub"
    });
    out.sort();
    out
}

/// The stamp a journal gives its quarantine dir: its file stem.
fn stamp(journal: &Path) -> String {
    journal
        .file_stem()
        .expect("a journal file")
        .to_string_lossy()
        .into_owned()
}

/// A run that writes `report.md`, then fails until a `go` file exists. The
/// gate's file is declared: on Linux an exec sees only the paths its workflow
/// declares (the bwrap jail binds nothing else), so an undeclared `go` would
/// fail the gate whether the file exists or not.
const GATE_WF: &str = r#"
nika: quarantine-refused-restore
permits:
  tools: ["nika:write"]
  fs: { read: ["go"], write: ["report.md"] }
  exec: ["test"]
tasks:
  report:
    invoke: { tool: "nika:write", args: { path: "report.md", content: "the run's report" } }
  gate:
    after: { report: success }
    exec: { command: ["test", "-f", "go"] }
"#;

/// (f) A refused restore: the person put their own `report.md` where the
/// failed run's file must go back. The resumed run never counts `report`
/// completed while the run's bytes sit in quarantine: it runs again, says
/// so, and writes the run's report anew. #2509 · before anything writes
/// there, the person's file is copied into the quarantine, and the resume
/// names where each of the two files is: a green run that writes over the
/// path never leaves the person's bytes without a copy.
#[test]
fn a_refused_restore_copies_the_persons_file_then_runs_its_task_again() {
    let dir = tempfile::tempdir().expect("tmpdir");
    std::fs::write(dir.path().join("w.nika"), GATE_WF).expect("workflow");
    let envs = signing_key(dir.path());
    let first = nika_run(dir.path(), "w.nika", &envs);
    assert_eq!(first.status.code(), Some(1), "the gate failed the run");
    let trace = journal(dir.path());
    let qdir = format!(".nika/quarantine/{}", stamp(&trace));
    std::fs::write(dir.path().join("report.md"), "the person's own report").expect("theirs");
    std::fs::write(dir.path().join("go"), "").expect("the cause fixed");

    let resumed = bin()
        .args(["run", "w.nika", "--json", "--color", "never", "--resume"])
        .arg(&trace)
        .current_dir(dir.path())
        .envs(envs.iter().map(|(k, v)| (k, v)))
        .output()
        .expect("binary runs");

    let stderr = String::from_utf8_lossy(&resumed.stderr);
    assert_eq!(
        resumed.status.code(),
        Some(0),
        "the resumed run completes: {stderr}"
    );
    assert!(
        stderr.lines().any(|line| line
            == format!(
                "nika run: --resume: a file stands at report.md, so the run's file stays at \
                 {qdir}/report.md; the file at the path is copied to {qdir}/standing/report.md \
                 before any task writes there"
            ))
            && stderr.contains("report runs again"),
        "the conflict names both files, and the re-run is said: {stderr}"
    );
    assert_eq!(
        std::fs::read_to_string(dir.path().join(&qdir).join("standing/report.md"))
            .expect("the person's file was copied"),
        "the person's own report"
    );
    let all = journals(dir.path());
    let second = all
        .iter()
        .find(|j| **j != trace)
        .expect("the resumed journal");
    assert_eq!(tasks_of(second, "task_cache_hit"), Vec::<String>::new());
    assert_eq!(tasks_of(second, "task_completed"), ["report", "gate"]);
    assert_eq!(
        std::fs::read_to_string(dir.path().join("report.md")).expect("rewritten"),
        "the run's report"
    );
    assert_eq!(
        artifact_list(dir.path()),
        [
            format!("{qdir}/manifest.json"),
            format!("{qdir}/report.md"),
            format!("{qdir}/standing/report.md"),
            "go".to_owned(),
            "report.md".to_owned(),
            "w.nika".to_owned(),
        ],
        "the first run's file stays in its quarantine, the person's beside it; nothing staged \
         is left"
    );
}

/// #2509 · What stands at the path and cannot be copied aside (a directory) stops the resume
/// before any task runs, and says what to do: nothing is written there, nothing is claimed kept.
#[test]
fn a_restore_that_cannot_copy_what_stands_there_refuses_the_resume() {
    let dir = tempfile::tempdir().expect("tmpdir");
    std::fs::write(dir.path().join("w.nika"), GATE_WF).expect("workflow");
    let envs = signing_key(dir.path());
    let first = nika_run(dir.path(), "w.nika", &envs);
    assert_eq!(first.status.code(), Some(1), "the gate failed the run");
    let trace = journal(dir.path());
    std::fs::create_dir(dir.path().join("report.md")).expect("a directory takes the path");
    std::fs::write(dir.path().join("go"), "").expect("the cause fixed");

    let resumed = bin()
        .args(["run", "w.nika", "--json", "--color", "never", "--resume"])
        .arg(&trace)
        .current_dir(dir.path())
        .envs(envs.iter().map(|(k, v)| (k, v)))
        .output()
        .expect("binary runs");

    let stderr = String::from_utf8_lossy(&resumed.stderr);
    assert_eq!(
        resumed.status.code(),
        Some(3),
        "the resume is refused: {stderr}"
    );
    assert!(
        stderr.lines().any(|line| line
            == "nika run: --resume: no copy could be made of what stands at report.md (a \
                directory stands at the path): move it aside, then resume again"),
        "the refusal names the path and why: {stderr}"
    );
    assert!(
        dir.path().join("report.md").is_dir(),
        "nothing was written there"
    );
    assert_eq!(
        journals(dir.path()).len(),
        1,
        "no task of a resumed run ran: {stderr}"
    );
}

/// Three changes to the person's notes, in one run that then fails.
const OVERWRITES_WF: &str = r#"
nika: quarantine-overwrites
permits:
  tools: ["nika:write", "nika:edit"]
  fs: { write: ["notes.md"], read: ["notes.md"] }
  exec: ["false"]
tasks:
  one:
    invoke: { tool: "nika:edit", args: { path: "notes.md", find: "v0", replace: "v1" } }
  two:
    after: { one: success }
    invoke: { tool: "nika:edit", args: { path: "notes.md", find: "v1", replace: "v2" } }
  three:
    after: { two: success }
    invoke: { tool: "nika:write", args: { path: "notes.md", content: "v3 written over" } }
  boom:
    after: { three: success }
    exec: { command: ["false"] }
"#;

/// (g) Several overwrites of one file: the original kept is the person's
/// bytes from BEFORE the first one, never an intermediate state; the file
/// itself stays where they keep it, with the run's last bytes.
#[test]
fn several_overwrites_keep_the_bytes_before_the_first() {
    let dir = tempfile::tempdir().expect("tmpdir");
    std::fs::write(dir.path().join("w.nika"), OVERWRITES_WF).expect("workflow");
    std::fs::write(dir.path().join("notes.md"), "my notes v0").expect("the person's file");
    let envs = signing_key(dir.path());
    let run = nika_run(dir.path(), "w.nika", &envs);
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert_eq!(run.status.code(), Some(1), "the run failed: {stderr}");
    let trace = journal(dir.path());
    let qdir = format!(".nika/quarantine/{}", stamp(&trace));

    assert_eq!(
        artifact_list(dir.path()),
        [
            format!("{qdir}/manifest.json"),
            format!("{qdir}/originals/notes.md"),
            "notes.md".to_owned(),
            "w.nika".to_owned(),
        ]
    );
    assert_eq!(
        std::fs::read_to_string(dir.path().join(&qdir).join("originals/notes.md")).expect("kept"),
        "my notes v0"
    );
    assert_eq!(
        std::fs::read_to_string(dir.path().join("notes.md")).expect("in place"),
        "v3 written over"
    );
    assert_eq!(tasks_of(&trace, "task_completed"), ["one", "two", "three"]);
    let fold = &sealed_covers(&trace)["quarantine"];
    assert_eq!(
        fold["outputs"],
        serde_json::json!([]),
        "nothing the run created"
    );
    assert_eq!(fold["kept"][0]["path"], serde_json::json!("notes.md"));
    assert!(
        stderr.contains(&format!(
            "notes.md stays in place; its original is at {qdir}/originals/notes.md"
        )),
        "{stderr}"
    );
    // Journal before seal: the frame sits inside the chain the seal signs,
    // and its digest is the manifest's bytes.
    let kinds = kinds_of(&trace);
    assert_eq!(
        kinds[kinds.len() - 3..],
        ["workflow_failed", "quarantine_recorded", "run_sealed"]
    );
    let recorded = recorded_frame(&trace);
    assert_eq!(field(&recorded, "moved"), 0);
    assert_eq!(field(&recorded, "kept"), 1);
    assert_eq!(field(&recorded, "missed"), 0);
    assert_eq!(field(&recorded, "dir"), serde_json::json!(qdir));
    assert_eq!(
        field(&recorded, "manifest_sha256"),
        serde_json::json!(sha256_of(&dir.path().join(&qdir).join("manifest.json")))
    );
}

/// Every frame kind of a journal, in order.
fn kinds_of(journal: &Path) -> Vec<String> {
    let text = std::fs::read_to_string(journal).expect("journal reads");
    text.lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .filter_map(|frame| frame["kind"].as_str().map(str::to_owned))
        .collect()
}

/// The journal's one `quarantine_recorded` frame.
fn recorded_frame(journal: &Path) -> serde_json::Value {
    let text = std::fs::read_to_string(journal).expect("journal reads");
    text.lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .find(|frame| frame["kind"] == "quarantine_recorded")
        .expect("the quarantine is journaled")
}

/// A frame's field value by key (`null` when absent).
fn field(frame: &serde_json::Value, key: &str) -> serde_json::Value {
    frame["fields"]
        .as_array()
        .and_then(|fields| fields.iter().find(|kv| kv["key"] == key))
        .map_or(serde_json::Value::Null, |kv| kv["value"].clone())
}

/// The lowercase sha256 hex of a file's bytes.
fn sha256_of(path: &Path) -> String {
    use sha2::Digest as _;
    format!(
        "{:x}",
        sha2::Sha256::digest(std::fs::read(path).expect("file reads"))
    )
}

/// (h) Journal before seal, unsigned: with no run-signing key there is no
/// seal, and the journal still records what the teardown did with the
/// files (before, it said nothing at all). HOME is the scratch dir, so no
/// key of the machine is ever read.
#[test]
fn an_unsigned_failed_run_still_journals_its_quarantine() {
    let dir = fail_dir();
    let home = tempfile::tempdir().expect("scratch home");
    let envs = [
        (
            "HOME".to_owned(),
            home.path().to_string_lossy().into_owned(),
        ),
        ("NIKA_KEYCHAIN".to_owned(), "off".to_owned()),
        (
            "NIKA_RUN_KEY_FILE".to_owned(),
            dir.path().join("absent.key").to_string_lossy().into_owned(),
        ),
    ];
    let run = nika_run(dir.path(), "w.nika", &envs);
    assert_eq!(
        run.status.code(),
        Some(1),
        "the workflow failed · stderr: {}",
        String::from_utf8_lossy(&run.stderr)
    );
    let trace = journal(dir.path());
    let qdir = format!(".nika/quarantine/{}", stamp(&trace));
    let kinds = kinds_of(&trace);
    assert!(!kinds.iter().any(|k| k == "run_sealed"), "no key, no seal");
    assert_eq!(
        kinds.last().map(String::as_str),
        Some("quarantine_recorded")
    );
    let recorded = recorded_frame(&trace);
    assert_eq!(field(&recorded, "moved"), 1);
    assert_eq!(field(&recorded, "kept"), 1);
    assert_eq!(
        field(&recorded, "manifest"),
        serde_json::json!(format!("{qdir}/manifest.json"))
    );
    assert_eq!(
        field(&recorded, "manifest_sha256"),
        serde_json::json!(sha256_of(&dir.path().join(&qdir).join("manifest.json")))
    );
    assert_eq!(
        artifact_list(dir.path()),
        [
            format!("{qdir}/manifest.json"),
            format!("{qdir}/originals/note.txt"),
            format!("{qdir}/semi.txt"),
            "note.txt".to_owned(),
            "w.nika".to_owned(),
        ]
    );
}

/// (e) A writer on the failure path writes the record of the failure: its
/// file is the point, never the debt.
#[test]
fn a_failure_path_writer_keeps_its_file() {
    let dir = tempfile::tempdir().expect("tmpdir");
    std::fs::write(
        dir.path().join("w.nika"),
        r#"
nika: quarantine-failure-path
permits:
  tools: ["nika:write"]
  fs: { write: ["prep.txt", "error.txt"] }
  exec: ["false"]
tasks:
  prep:
    invoke: { tool: "nika:write", args: { path: "prep.txt", content: "half the job" } }
  boom:
    after: { prep: success }
    exec: { command: ["false"] }
  report:
    after: { boom: failure }
    invoke: { tool: "nika:write", args: { path: "error.txt", content: "boom failed" } }
"#,
    )
    .expect("workflow");
    let envs = signing_key(dir.path());
    let run = nika_run(dir.path(), "w.nika", &envs);
    assert_eq!(
        run.status.code(),
        Some(1),
        "the workflow failed · stderr: {}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert!(
        !dir.path().join("prep.txt").exists(),
        "the quarantine ran: the half-done file moved"
    );
    assert_eq!(
        std::fs::read_to_string(dir.path().join("error.txt")).expect("the report stays"),
        "boom failed"
    );
}

/// (b) The clean posture: a SUCCESSFUL run attests NOTHING — the
/// `quarantine` key stays OUT of the covers (absent is honest), and the
/// written output stays exactly where the workflow put it.
#[test]
fn a_successful_run_attests_no_quarantine() {
    let dir = tempfile::tempdir().expect("tmpdir");
    std::fs::write(
        dir.path().join("w.nika"),
        r#"
nika: quarantine-clean
permits:
  tools: ["nika:write"]
  fs: { write: ["keep.txt"] }
tasks:
  first:
    invoke: { tool: "nika:write", args: { path: "keep.txt", content: "all good" } }
"#,
    )
    .expect("workflow");
    let envs = signing_key(dir.path());
    let run = nika_run(dir.path(), "w.nika", &envs);
    assert_eq!(
        run.status.code(),
        Some(0),
        "the run completes · stderr: {}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(
        std::fs::read_to_string(dir.path().join("keep.txt")).expect("untouched"),
        "all good",
        "a clean run's outputs never move"
    );
    assert!(
        !dir.path().join(".nika/quarantine").exists(),
        "no debt, no quarantine dir"
    );
    let covers = sealed_covers(&journal(dir.path()));
    assert!(
        covers.get("quarantine").is_none(),
        "the key stays OUT — a clean run attests nothing: {covers}"
    );
}

/// A run as a person starts it into a pipe: no `--json`, the close on
/// stdout. With `lane`, the extra flags of another lane.
fn nika_run_close(dir: &Path, wf: &str, lane: &[&str], envs: &[(String, String)]) -> Output {
    bin()
        .args(["run", wf, "--color", "never"])
        .args(lane)
        .current_dir(dir)
        .envs(envs.iter().map(|(k, v)| (k, v)))
        .output()
        .expect("binary runs")
}

/// The lines of a run's close that say what it wrote, as printed.
fn wrote_lines(text: &str) -> Vec<&str> {
    text.lines()
        .filter(|line| line.trim_start().starts_with("wrote "))
        .collect()
}

/// A run that writes one file and succeeds.
const GREEN_WF: &str = r#"
nika: quarantine-green
permits:
  tools: ["nika:write"]
  fs: { write: ["keep.txt"] }
tasks:
  first:
    invoke: { tool: "nika:write", args: { path: "keep.txt", content: "all good" } }
"#;

/// A run's close names what THAT run wrote. After one failed run the
/// project keeps a `.nika/quarantine` folder, and every later successful
/// run said `wrote .nika/quarantine` because the folder existed; a
/// `.nika/inference-choice.json` in the folder (the home, when a run
/// starts there) was claimed the same way, and no run writes that file.
/// The failed run says where its files went on stderr, from the teardown
/// that moved them: its close prints before the move and cannot.
#[test]
fn a_runs_close_names_only_what_that_run_wrote() {
    let dir = fail_dir();
    let envs = signing_key(dir.path());

    let failed = nika_run_close(dir.path(), "w.nika", &[], &envs);
    let stderr = String::from_utf8_lossy(&failed.stderr);
    assert_eq!(failed.status.code(), Some(1), "the run failed: {stderr}");
    let qdir = format!(".nika/quarantine/{}", stamp(&journal(dir.path())));
    let said: Vec<&str> = stderr
        .lines()
        .filter(|line| line.contains(".nika/quarantine"))
        .collect();
    assert_eq!(
        said,
        [
            format!("nika run: the failed run's own files moved to {qdir}: semi.txt"),
            format!(
                "nika run: note.txt stays in place; its original is at {qdir}/originals/note.txt"
            ),
        ],
        "the teardown says what it moved and what it kept"
    );
    let stdout = String::from_utf8_lossy(&failed.stdout);
    assert_eq!(
        wrote_lines(&stdout),
        ["    wrote semi.txt (24B)", "    wrote .nika/traces"],
        "the failed run's close prints before the move: {stdout}"
    );

    // The project now holds an earlier run's quarantine, and a file by the
    // name the old close also looked for.
    assert!(dir.path().join(&qdir).is_dir(), "the earlier quarantine");
    std::fs::write(dir.path().join(".nika/inference-choice.json"), "{}").expect("a kept choice");
    std::fs::write(dir.path().join("green.nika"), GREEN_WF).expect("workflow");

    let green = nika_run_close(dir.path(), "green.nika", &[], &envs);
    let stdout = String::from_utf8_lossy(&green.stdout);
    assert_eq!(green.status.code(), Some(0), "the run succeeds: {stdout}");
    assert_eq!(
        wrote_lines(&stdout),
        ["    wrote keep.txt (8B)", "    wrote .nika/traces"],
        "a successful run moved nothing to quarantine: {stdout}"
    );

    // The machine-result lane prints the same close on stderr.
    let machine = nika_run_close(dir.path(), "green.nika", &["--output", "json"], &envs);
    let stderr = String::from_utf8_lossy(&machine.stderr);
    assert_eq!(machine.status.code(), Some(0), "the run succeeds: {stderr}");
    assert_eq!(
        wrote_lines(&stderr),
        ["    wrote keep.txt (8B)", "    wrote .nika/traces"],
        "{stderr}"
    );
}

/// A batch that refuses its input on purpose (#2480): it writes its clean
/// rows, its rejects and the report that says why, then an assert refuses
/// past the threshold. The rejects and the report are marked
/// `keep_on_failure: true`.
const REFUSING_WF: &str = r#"
nika: quarantine-refusing
permits:
  tools: ["nika:write", "nika:assert"]
  fs: { write: ["out/**"] }
tasks:
  clean:
    invoke: { tool: "nika:write", args: { path: "out/clean.csv", content: "id\n1\n", create_dirs: true } }
  rejects:
    invoke: { tool: "nika:write", args: { path: "out/rejects.csv", content: "id\n2\n", create_dirs: true, keep_on_failure: true } }
  report:
    invoke: { tool: "nika:write", args: { path: "out/report.md", content: "2 of 10 rows rejected", create_dirs: true, keep_on_failure: true } }
  threshold:
    after: { clean: success, rejects: success, report: success }
    invoke: { tool: "nika:assert", args: { condition: false, message: "more than 10% of the rows are bad" } }
"#;

/// #2480 · A run that fails as designed delivers what explains the refusal:
/// the marked files stay where the person looks for them, the rest moves as
/// before, the end says which is which, and the seal attests both.
#[test]
fn a_run_that_fails_as_designed_keeps_its_marked_report() {
    let dir = tempfile::tempdir().expect("tmpdir");
    std::fs::write(dir.path().join("w.nika"), REFUSING_WF).expect("workflow");
    let envs = signing_key(dir.path());

    let run = nika_run_close(dir.path(), "w.nika", &[], &envs);
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert_eq!(run.status.code(), Some(1), "the run refused: {stderr}");
    let qdir = format!(".nika/quarantine/{}", stamp(&journal(dir.path())));
    assert!(
        stderr.lines().any(|line| line
            == format!(
                "nika run: failed as designed: more than 10% of the rows are bad · kept: \
                 out/rejects.csv, out/report.md · quarantined: out/clean.csv in {qdir}"
            )),
        "the end says what was kept and what moved: {stderr}"
    );
    assert_eq!(
        std::fs::read_to_string(dir.path().join("out/report.md")).expect("the report stays"),
        "2 of 10 rows rejected"
    );
    assert_eq!(
        std::fs::read_to_string(dir.path().join("out/rejects.csv")).expect("the rejects stay"),
        "id\n2\n"
    );
    assert!(
        !dir.path().join("out/clean.csv").exists(),
        "the clean rows moved"
    );
    assert!(dir.path().join(&qdir).join("clean.csv").is_file());

    let covers = sealed_covers(&journal(dir.path()));
    let fold = &covers["quarantine"];
    assert_eq!(
        fold["kept"],
        serde_json::json!([
            { "path": "out/rejects.csv", "action": "kept_in_place", "reason": "keep_on_failure" },
            { "path": "out/report.md", "action": "kept_in_place", "reason": "keep_on_failure" },
        ]),
        "the seal names the kept report: {fold}"
    );
}

/// A marked report another task rewrites afterwards, through a path only the run knows: the
/// static judge cannot see the second writer.
const REWRITTEN_WF: &str = r#"
nika: quarantine-rewritten
permits:
  tools: ["nika:write", "nika:jq", "nika:assert"]
  fs: { write: ["out/**"] }
tasks:
  where:
    invoke: { tool: "nika:jq", args: { expression: '"out/report.csv"', input: {} } }
  report:
    with: { p: "${{ tasks.where.output }}" }
    invoke: { tool: "nika:write", args: { path: "${{ with.p }}", content: "the bad rows", create_dirs: true, keep_on_failure: true } }
  clean:
    after: { report: success }
    with: { p: "${{ tasks.where.output }}" }
    invoke: { tool: "nika:write", args: { path: "${{ with.p }}", content: "every row, the bad ones too", create_dirs: true } }
  threshold:
    after: { clean: success }
    invoke: { tool: "nika:assert", args: { condition: false, message: "too many bad rows" } }
"#;

/// #2480 · A kept file holds the bytes its marked write left, or it is no report: rewritten by
/// a later task, it moves with the rest, and the end says why.
#[test]
fn a_marked_report_rewritten_by_a_later_task_is_quarantined() {
    let dir = tempfile::tempdir().expect("tmpdir");
    std::fs::write(dir.path().join("w.nika"), REWRITTEN_WF).expect("workflow");
    let envs = signing_key(dir.path());

    let run = nika_run_close(dir.path(), "w.nika", &[], &envs);
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert_eq!(run.status.code(), Some(1), "the run refused: {stderr}");
    let qdir = format!(".nika/quarantine/{}", stamp(&journal(dir.path())));
    assert!(
        stderr.lines().any(|line| line
            == format!(
                "nika run: failed as designed: too many bad rows · kept: nothing · quarantined: \
                 out/report.csv (not the bytes its marked write left) in {qdir}"
            )),
        "the end says the file is no longer the report: {stderr}"
    );
    assert!(
        !dir.path().join("out/report.csv").exists(),
        "the withheld rows are not delivered"
    );
    assert_eq!(
        std::fs::read_to_string(dir.path().join(&qdir).join("report.csv")).expect("moved"),
        "every row, the bad ones too"
    );
}

/// (c) The negative acceptance, v1 semantics: after the quarantine, a
/// follow-up run whose reader names the OLD path fails LOUD
/// (`NIKA-BUILTIN-READ-001`) — the semi-written artifact cannot
/// re-enter as the next run's input.
#[test]
fn the_next_run_reading_the_old_path_fails_loud() {
    let dir = fail_dir();
    let envs = signing_key(dir.path());
    let first = nika_run(dir.path(), "w.nika", &envs);
    assert_eq!(first.status.code(), Some(1), "the debt run failed");
    assert!(
        !dir.path().join("semi.txt").exists(),
        "quarantined — the old path is gone"
    );

    std::fs::write(
        dir.path().join("reader.nika"),
        r#"
nika: quarantine-reader
permits:
  tools: ["nika:read"]
  fs: { read: ["semi.txt"] }
tasks:
  consume:
    invoke: { tool: "nika:read", args: { path: "semi.txt" } }
"#,
    )
    .expect("reader workflow");
    let second = nika_run(dir.path(), "reader.nika", &envs);
    let stdout = String::from_utf8(second.stdout).expect("utf8");
    assert_eq!(
        second.status.code(),
        Some(1),
        "the reader run fails, never silently consumes: {stdout}"
    );
    assert!(
        stdout.contains("NIKA-BUILTIN-READ-001"),
        "file not found, said LOUD: {stdout}"
    );
}

/// The run a crash interrupts: it edits the person's note, creates the
/// report, then sleeps (the kill lands there) and fails unless `go` exists
/// (declared, so the gate sees it in the Linux jail too: see `GATE_WF`).
#[cfg(unix)]
const CRASH_WF: &str = r#"
nika: quarantine-crash
permits:
  tools: ["nika:write", "nika:edit"]
  fs: { write: ["note.txt", "report.md"], read: ["note.txt", "go"] }
  exec: ["sleep", "test"]
tasks:
  fix:
    invoke: { tool: "nika:edit", args: { path: "note.txt", find: "draft", replace: "final" } }
  report:
    after: { fix: success }
    invoke: { tool: "nika:write", args: { path: "report.md", content: "the report" } }
  wait:
    after: { report: success }
    exec: { command: ["sleep", "5"] }
  gate:
    after: { wait: success }
    exec: { command: ["test", "-f", "go"] }
"#;

/// Any other run in the same project, which settles the crash at its start.
#[cfg(unix)]
const NEXT_WF: &str = r#"
nika: quarantine-next
permits:
  exec: ["true"]
tasks:
  noop:
    exec: { command: ["true"] }
"#;

/// Seed the crash rehearsal: both workflows and the person's note.
#[cfg(unix)]
fn crash_dir() -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("tmpdir");
    std::fs::write(dir.path().join("w.nika"), CRASH_WF).expect("workflow");
    std::fs::write(dir.path().join("next.nika"), NEXT_WF).expect("next workflow");
    std::fs::write(dir.path().join("note.txt"), "a draft note").expect("the person's note");
    dir
}

/// Run `w.nika` and SIGKILL it while `wait` sleeps: the run dies before its
/// teardown, as a machine that went down would leave it. The journal's
/// `task_completed` for `report` marks the moment (one flushed line each).
#[cfg(unix)]
fn run_killed_in_its_sleep(dir: &Path, envs: &[(String, String)]) {
    let mut child = bin()
        .args(["run", "w.nika", "--json", "--color", "never"])
        .current_dir(dir)
        .envs(envs.iter().map(|(k, v)| (k, v)))
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .expect("binary spawns");
    let started = std::time::Instant::now();
    let reported = || {
        dir.join(".nika/traces").is_dir()
            && journals(dir).first().is_some_and(|journal| {
                tasks_of(journal, "task_completed").contains(&"report".to_owned())
            })
    };
    while !reported() {
        assert!(
            started.elapsed() < std::time::Duration::from_secs(60),
            "the report never completed"
        );
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    // Inside the five-second sleep that follows the report.
    std::thread::sleep(std::time::Duration::from_millis(300));
    child.kill().expect("SIGKILL");
    let _ = child.wait();
}

/// The crash's leftovers: the staging records and the note's original.
#[cfg(unix)]
fn staged_leftovers(dir: &Path) -> Vec<String> {
    artifact_list(dir)
        .into_iter()
        .filter(|p| p.starts_with(".nika/originals/"))
        .map(|p| p.rsplit('/').next().unwrap_or_default().to_owned())
        .collect()
}

/// (i) SIGKILL mid-run, then any next run: the crashed run's report (still
/// its bytes) moves to its quarantine and the person's note stays, its
/// original kept beside it; each action is one stderr line and the
/// staging is released. On the old engine the original was nowhere.
#[cfg(unix)]
#[test]
fn a_crashed_runs_leftovers_settle_at_the_next_run() {
    let dir = crash_dir();
    let envs = signing_key(dir.path());
    run_killed_in_its_sleep(dir.path(), &envs);
    assert_eq!(
        staged_leftovers(dir.path()),
        ["1-note.txt", "1.json", "2.json"]
    );
    let crashed = journals(dir.path()).remove(0);
    let qdir = format!(".nika/quarantine/{}", stamp(&crashed));

    let next = nika_run(dir.path(), "next.nika", &envs);

    let stderr = String::from_utf8_lossy(&next.stderr);
    assert_eq!(next.status.code(), Some(0), "{stderr}");
    let run = format!("a crashed run ({})", stamp(&crashed));
    assert!(
        stderr.contains(&format!("{run} left report.md: moved to {qdir}/report.md"))
            && stderr.contains(&format!(
                "{run} changed note.txt: it stays in place; its original is at {qdir}/originals/note.txt"
            )),
        "one line per action: {stderr}"
    );
    assert_eq!(
        artifact_list(dir.path()),
        [
            format!("{qdir}/manifest.json"),
            format!("{qdir}/originals/note.txt"),
            format!("{qdir}/report.md"),
            "next.nika".to_owned(),
            "note.txt".to_owned(),
            "w.nika".to_owned(),
        ]
    );
    let read = |p: &str| std::fs::read_to_string(dir.path().join(p)).expect(p);
    assert_eq!(read("note.txt"), "a final note");
    assert_eq!(read(&format!("{qdir}/originals/note.txt")), "a draft note");
    assert_eq!(read(&format!("{qdir}/report.md")), "the report");
}

/// (ii) A report the person changed after the crash is theirs now: it
/// stays where it is, said, and only the note's original is settled.
#[cfg(unix)]
#[test]
fn a_file_changed_after_the_crash_stays_in_place() {
    let dir = crash_dir();
    let envs = signing_key(dir.path());
    run_killed_in_its_sleep(dir.path(), &envs);
    std::fs::write(dir.path().join("report.md"), "my own version").expect("the person's edit");
    let crashed = journals(dir.path()).remove(0);
    let qdir = format!(".nika/quarantine/{}", stamp(&crashed));

    let next = nika_run(dir.path(), "next.nika", &envs);

    let stderr = String::from_utf8_lossy(&next.stderr);
    assert!(
        stderr.contains(&format!(
            "a crashed run ({}) wrote report.md, which was not moved aside: it differs from what \
             the last run wrote",
            stamp(&crashed)
        )),
        "{stderr}"
    );
    assert_eq!(
        std::fs::read_to_string(dir.path().join("report.md")).expect("theirs"),
        "my own version"
    );
    assert_eq!(
        artifact_list(dir.path()),
        [
            format!("{qdir}/manifest.json"),
            format!("{qdir}/originals/note.txt"),
            "next.nika".to_owned(),
            "note.txt".to_owned(),
            "report.md".to_owned(),
            "w.nika".to_owned(),
        ]
    );
}

/// (iii) SIGKILL mid-run, then `--resume` of that journal: the settlement
/// moves the report aside and the restore puts it back at once, so the
/// resumed run counts `fix` and `report` as done and finishes the rest.
#[cfg(unix)]
#[test]
fn resuming_a_crashed_run_settles_then_puts_its_files_back() {
    let dir = crash_dir();
    let envs = signing_key(dir.path());
    run_killed_in_its_sleep(dir.path(), &envs);
    let crashed = journals(dir.path()).remove(0);
    let qdir = format!(".nika/quarantine/{}", stamp(&crashed));
    std::fs::write(dir.path().join("go"), "").expect("the cause fixed");

    let resumed = bin()
        .args(["run", "w.nika", "--json", "--color", "never", "--resume"])
        .arg(&crashed)
        .current_dir(dir.path())
        .envs(envs.iter().map(|(k, v)| (k, v)))
        .output()
        .expect("binary runs");

    let stderr = String::from_utf8_lossy(&resumed.stderr);
    assert_eq!(resumed.status.code(), Some(0), "{stderr}");
    assert!(stderr.contains("put back report.md"), "{stderr}");
    let second = journals(dir.path())
        .into_iter()
        .find(|j| *j != crashed)
        .expect("the resumed journal");
    assert_eq!(tasks_of(&second, "task_cache_hit"), ["fix", "report"]);
    assert_eq!(tasks_of(&second, "task_completed"), ["wait", "gate"]);
    assert_eq!(
        std::fs::read_to_string(dir.path().join("report.md")).expect("back"),
        "the report"
    );
    assert_eq!(
        std::fs::read_to_string(dir.path().join(&qdir).join("originals/note.txt")).expect("kept"),
        "a draft note"
    );
    assert!(
        staged_leftovers(dir.path()).is_empty(),
        "nothing staged is left"
    );
}

/// A run that writes `semi.txt`, then creates a project file in its own
/// folder (`flows/`), below the run root its `**` grant binds, where no jail
/// holds one (an `exec:`: a builtin write refuses a project file's name),
/// then pauses at a gate: the gate finds the guarded file changed, so the run
/// is refused (`NIKA-1713`) instead of paused, and the file its builtin wrote
/// moves to quarantine.
const GUARDED_WF: &str = r#"
nika: guarded-resume-e2e
permits:
  tools: ["nika:write", "nika:prompt"]
  fs: { write: ["semi.txt", "**"] }
  exec: ["touch"]
tasks:
  first:
    invoke: { tool: "nika:write", args: { path: "semi.txt", content: "written before the gate" } }
  pin:
    after: { first: success }
    exec: { command: ["touch", "flows/nika.yaml"] }
  ask:
    after: { pin: success }
    invoke: { tool: "nika:prompt", args: { mode: "input", message: "go on?" } }
"#;

/// A run refused because a guarded file changed is not resumed: `--resume`
/// with an `--answer` exits 3 with the rule, before anything comes back from
/// quarantine and before any run starts.
#[test]
fn a_run_refused_for_a_changed_guarded_file_is_not_resumed() {
    let dir = tempfile::tempdir().expect("tmpdir");
    std::fs::create_dir_all(dir.path().join("flows")).expect("flows");
    std::fs::write(dir.path().join("flows/w.nika"), GUARDED_WF).expect("workflow");
    // The hold this refusal records lands in a home of the test's own.
    let home = tempfile::tempdir().expect("home");
    let first = nika_run(dir.path(), "flows/w.nika", &scratch_home(home.path()));
    let stderr = String::from_utf8_lossy(&first.stderr);
    assert_eq!(first.status.code(), Some(3), "the refused run: {stderr}");
    let trace = journal(dir.path());
    assert!(kinds_of(&trace).contains(&"workflow_failed".to_owned()));
    assert!(!kinds_of(&trace).contains(&"workflow_paused".to_owned()));
    let quarantine = recorded_frame(&trace);
    let qdir = field(&quarantine, "dir");
    let qdir = qdir.as_str().expect("the quarantine names its dir");
    assert_eq!(
        std::fs::read_to_string(dir.path().join(qdir).join("semi.txt")).expect("moved"),
        "written before the gate"
    );
    assert!(!dir.path().join("semi.txt").exists(), "quarantined");
    assert!(
        dir.path().join("flows/nika.yaml").exists(),
        "the exec's file"
    );
    let before = artifact_list(dir.path());

    let resumed = bin()
        .args([
            "run",
            "flows/w.nika",
            "--json",
            "--color",
            "never",
            "--resume",
        ])
        .arg(&trace)
        .args(["--answer", "ask=yes"])
        .current_dir(dir.path())
        .envs(scratch_home(home.path()))
        .output()
        .expect("binary runs");
    let stderr = String::from_utf8_lossy(&resumed.stderr);
    assert_eq!(resumed.status.code(), Some(3), "{stderr}");
    assert!(
        stderr.contains(
            "this run was refused because a guarded file changed · review the change, then \
             start a new run"
        ),
        "{stderr}"
    );
    assert!(!stderr.contains("put back"), "{stderr}");
    assert!(!dir.path().join("semi.txt").exists(), "nothing is restored");
    assert_eq!(artifact_list(dir.path()), before, "nothing moved");
    assert_eq!(journals(dir.path()), [trace], "no run started");
}

/// The environment of a run whose operator's home is `home`, the keychain left alone.
fn scratch_home(home: &Path) -> [(String, String); 2] {
    [
        ("HOME".to_owned(), home.to_string_lossy().into_owned()),
        ("NIKA_KEYCHAIN".to_owned(), "off".to_owned()),
    ]
}

/// A run that only creates a project file in its own folder (`flows/`), below the run root its
/// `**` grant binds, where no jail holds one.
const PINNING_WF: &str = r#"
nika: guarded-hold-e2e
permits:
  fs: { write: ["**"] }
  exec: ["touch"]
tasks:
  pin:
    exec: { command: ["touch", "flows/nika.yaml"] }
"#;

/// A run from the same folder, which guards that project file.
const NOTE_WF: &str = r#"
nika: guarded-note-e2e
permits:
  tools: ["nika:write"]
  fs: { write: ["out/**"] }
tasks:
  note:
    invoke: { tool: "nika:write", args: { path: "out/a.txt", content: "a" } }
"#;

/// `nika run` keeps its holds under the operator's home (`HOME`): a run refused because it
/// created a project file holds it in the guard folder of that file's folder, the next run that
/// would guard it is refused before it starts while the file is unchanged, and once the file
/// holds other content that run completes.
#[test]
fn a_refused_run_holds_the_project_file_until_it_holds_other_content() {
    let dir = tempfile::tempdir().expect("tmpdir");
    std::fs::create_dir_all(dir.path().join("flows")).expect("flows");
    std::fs::write(dir.path().join("flows/pin.nika"), PINNING_WF).expect("workflow");
    std::fs::write(dir.path().join("flows/note.nika"), NOTE_WF).expect("workflow");
    std::fs::create_dir_all(dir.path().join("out")).expect("out");
    let home = tempfile::tempdir().expect("home");
    let env = scratch_home(home.path());
    let said = |out: &Output| {
        format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        )
    };

    let refused = nika_run(dir.path(), "flows/pin.nika", &env);
    assert_eq!(refused.status.code(), Some(3), "{}", said(&refused));
    let flows = std::fs::canonicalize(dir.path().join("flows")).expect("canonical flows");
    let key = nika_event::source_id::sha256_hex(flows.as_os_str().as_encoded_bytes());
    let home_dir = std::fs::canonicalize(home.path()).expect("canonical home");
    let record = home_dir.join(".nika/guard").join(key).join("held.json");
    let record: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&record).expect("the hold")).expect("JSON");
    assert_eq!(record["root"], flows.display().to_string());
    assert_eq!(record["held"]["nika.yaml"]["kind"], "file");
    assert_eq!(record["held"]["nika.yaml"]["size"], 0);

    let held = nika_run(dir.path(), "flows/note.nika", &env);
    assert_eq!(held.status.code(), Some(3), "{}", said(&held));
    assert!(
        said(&held).contains("nika.yaml` is as it was when a run was refused because it changed"),
        "{}",
        said(&held)
    );
    assert!(!dir.path().join("out/a.txt").exists(), "no task ran");

    std::fs::write(dir.path().join("flows/nika.yaml"), "# reviewed\n").expect("reviewed");
    let ran = nika_run(dir.path(), "flows/note.nika", &env);
    assert_eq!(ran.status.code(), Some(0), "{}", said(&ran));
    assert_eq!(
        std::fs::read_to_string(dir.path().join("out/a.txt")).expect("written"),
        "a"
    );
}

/// With no operator's home known (`HOME` unset), `nika run` keeps no hold: the run that created
/// a project file is refused as ever, and the next one starts.
#[test]
fn a_run_with_no_home_known_keeps_no_hold() {
    let dir = tempfile::tempdir().expect("tmpdir");
    std::fs::create_dir_all(dir.path().join("flows")).expect("flows");
    std::fs::write(dir.path().join("flows/pin.nika"), PINNING_WF).expect("workflow");
    std::fs::write(dir.path().join("flows/note.nika"), NOTE_WF).expect("workflow");
    std::fs::create_dir_all(dir.path().join("out")).expect("out");
    let unhomed = |wf: &str| {
        let out = bin()
            .args(["run", wf, "--json", "--color", "never"])
            .current_dir(dir.path())
            .env_remove("HOME")
            .output()
            .expect("binary runs");
        let said = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        (out.status.code(), said)
    };
    let (code, said) = unhomed("flows/pin.nika");
    assert_eq!(code, Some(3), "{said}");
    assert!(
        said.contains("`flows/nika.yaml` was created · review the change, then run again"),
        "{said}"
    );
    assert!(
        !said.contains("the hold on"),
        "no hold was attempted: {said}"
    );
    let (code, said) = unhomed("flows/note.nika");
    assert_eq!(code, Some(0), "no hold refuses the next run: {said}");
    assert_eq!(
        std::fs::read_to_string(dir.path().join("out/a.txt")).expect("written"),
        "a"
    );
}

/// `wf` run again from `trace`, each of `vars` given as `--var`.
fn resume(dir: &Path, wf: &str, trace: &Path, vars: &[&str], envs: &[(String, String)]) -> Output {
    let mut command = bin();
    command.args(["run", wf, "--json", "--color", "never"]);
    for var in vars {
        command.args(["--var", var]);
    }
    command
        .arg("--resume")
        .arg(trace)
        .current_dir(dir)
        .envs(envs.iter().map(|(k, v)| (k, v)))
        .output()
        .expect("binary runs")
}

/// The one journal of the project that is not among `known`.
fn new_journal(dir: &Path, known: &[&Path]) -> PathBuf {
    journals(dir)
        .into_iter()
        .find(|path| !known.contains(&path.as_path()))
        .expect("the resumed run keeps its own journal")
}

/// The journal `run` says it wrote: its own, whatever its child workflows left
/// beside it.
fn journal_said(dir: &Path, run: &std::process::Output) -> PathBuf {
    let stderr = String::from_utf8_lossy(&run.stderr);
    let said = (stderr.lines())
        .find_map(|line| line.strip_prefix("nika run: trace: "))
        .and_then(|line| line.split(" · ").next());
    dir.join(said.expect("the run names its journal"))
}

/// The resumed leg stops before the writer of the file its resume put back.
const STOPPED_BEFORE_WF: &str = r#"
nika: stopped-before
inputs:
  n: { type: integer, default: 3 }
permits:
  tools: ["nika:jq", "nika:write", "nika:assert"]
  fs: { write: ["out/**"] }
tasks:
  src:
    invoke: { tool: "nika:jq", args: { expression: 'if . > 5 then error("too many") else "clean rows: \(.)" end', input: "${{ inputs.n }}" } }
  w:
    with: { s: "${{ tasks.src.output }}" }
    invoke: { tool: "nika:write", args: { path: "out/clean.txt", content: "${{ with.s }}", create_dirs: true } }
  chk:
    after: { w: success }
    invoke: { tool: "nika:assert", args: { condition: false, message: "refused" } }
"#;

/// The writer runs in the resumed leg and is refused: the file stands there.
const REFUSED_WRITER_WF: &str = r#"
nika: refused-writer
inputs:
  n: { type: integer, default: 3 }
permits:
  tools: ["nika:write", "nika:assert"]
  fs: { write: ["out/**"] }
tasks:
  w:
    invoke: { tool: "nika:write", args: { path: "out/clean.txt", content: "clean rows: ${{ inputs.n }}", create_dirs: true, overwrite: false } }
  chk:
    after: { w: success }
    invoke: { tool: "nika:assert", args: { condition: false, message: "refused" } }
"#;

/// The writer's `when:` closes in the resumed leg.
const CLOSED_WRITER_WF: &str = r#"
nika: closed-writer
inputs:
  deliver: { type: bool, default: true }
permits:
  tools: ["nika:write", "nika:assert"]
  fs: { write: ["out/**"] }
tasks:
  w:
    when: "${{ inputs.deliver == true }}"
    invoke: { tool: "nika:write", args: { path: "out/clean.txt", content: "clean rows: 3", create_dirs: true } }
  chk:
    after: { w: terminal }
    invoke: { tool: "nika:assert", args: { condition: false, message: "refused" } }
"#;

/// The writer is closed in the resumed leg, and another task writes its path.
const OTHER_WRITER_WF: &str = r#"
nika: other-writer
inputs:
  first: { type: bool, default: true }
  second: { type: bool, default: false }
permits:
  tools: ["nika:write", "nika:assert"]
  fs: { write: ["out/clean.txt"] }
tasks:
  w1:
    when: "${{ inputs.first == true }}"
    invoke: { tool: "nika:write", args: { path: "out/clean.txt", content: "from the first", create_dirs: true } }
  w2:
    after: { w1: terminal }
    when: "${{ inputs.second == true }}"
    invoke: { tool: "nika:write", args: { path: "out/clean.txt", content: "from the second", create_dirs: true } }
  chk:
    after: { w2: terminal }
    invoke: { tool: "nika:assert", args: { condition: false, message: "refused" } }
"#;

/// #2505 · A file the resume put back is the resumed leg's to attend when that
/// leg fails, whatever became of the task that wrote it: it never ran, it was
/// refused, its `when:` closed, or another task wrote the path. The file moves
/// to the resumed leg's own quarantine and its journal says so.
#[test]
fn a_put_back_file_is_attended_whatever_became_of_its_writer() {
    for (wf, vars, bytes) in [
        (STOPPED_BEFORE_WF, &["n=9"][..], "clean rows: 3"),
        (REFUSED_WRITER_WF, &["n=4"], "clean rows: 3"),
        (CLOSED_WRITER_WF, &["deliver=false"], "clean rows: 3"),
        (
            OTHER_WRITER_WF,
            &["first=false", "second=true"],
            "from the second",
        ),
    ] {
        let name = wf.lines().nth(1).expect("the workflow's name");
        let dir = tempfile::tempdir().expect("tmpdir");
        std::fs::write(dir.path().join("w.nika"), wf).expect("workflow");
        let envs = signing_key(dir.path());
        let first = nika_run(dir.path(), "w.nika", &envs);
        assert_eq!(first.status.code(), Some(1), "{name} · the first leg fails");
        let trace = journal(dir.path());
        assert!(
            !dir.path().join("out/clean.txt").exists(),
            "{name} · its file moved"
        );

        let resumed = resume(dir.path(), "w.nika", &trace, vars, &envs);

        let stderr = String::from_utf8_lossy(&resumed.stderr);
        assert_eq!(resumed.status.code(), Some(1), "{name} · {stderr}");
        assert!(
            stderr.contains("put back out/clean.txt"),
            "{name} · {stderr}"
        );
        assert!(
            !dir.path().join("out/clean.txt").exists(),
            "{name} · a failed leg leaves the put-back file in place: {stderr}"
        );
        let latest = new_journal(dir.path(), &[&trace]);
        let qdir = format!(".nika/quarantine/{}", stamp(&latest));
        assert_eq!(
            std::fs::read_to_string(dir.path().join(&qdir).join("clean.txt"))
                .expect("it is in the resumed leg's quarantine"),
            bytes,
            "{name}"
        );
        assert_eq!(field(&recorded_frame(&latest), "moved"), 1, "{name}");
        assert_eq!(
            sealed_covers(&latest)["quarantine"]["outputs"],
            serde_json::json!([{
                "path": "out/clean.txt", "quarantined_to": format!("{qdir}/clean.txt"),
                "written_sha256": nika_event::source_id::sha256_hex(bytes.as_bytes()),
            }]),
            "{name}"
        );
        assert!(
            stderr
                .lines()
                .any(|line| line.contains("out/clean.txt") && line.contains(&qdir)),
            "{name} · the end of the leg names the file and where it is: {stderr}"
        );
    }
}

/// A child workflow that writes one file.
const CHILD_WF: &str = r#"
nika: child
permits:
  tools: ["nika:write"]
  fs: { write: ["out/**"] }
tasks:
  save:
    invoke: { tool: "nika:write", args: { path: "out/child.txt", content: "written by the child", create_dirs: true } }
outputs:
  path: ${{ tasks.save.output }}
"#;

/// A parent that calls [`CHILD_WF`], writes a file of its own, then refuses.
const PARENT_WF: &str = r#"
nika: parent
permits:
  tools: ["nika:write", "nika:assert"]
  fs: { write: ["out/**"] }
tasks:
  call:
    invoke: { workflow: "./child.nika" }
  mine:
    invoke: { tool: "nika:write", args: { path: "out/parent.txt", content: "written by the parent", create_dirs: true } }
  refuse:
    after: { call: success, mine: success }
    invoke: { tool: "nika:assert", args: { condition: false, message: "refused on purpose" } }
"#;

/// #2501 · A file a child workflow wrote stays in place when the run fails, and
/// the run says so: the end line names it among what is kept, never "nothing",
/// and so do the journal and the seal. A resumed leg serves the call from the
/// journal: it says that what the child wrote before stays.
#[test]
fn a_failed_run_names_the_files_its_child_workflows_left_in_place() {
    let dir = tempfile::tempdir().expect("tmpdir");
    std::fs::write(dir.path().join("child.nika"), CHILD_WF).expect("child");
    std::fs::write(dir.path().join("w.nika"), PARENT_WF).expect("workflow");
    let envs = signing_key(dir.path());

    let run = nika_run(dir.path(), "w.nika", &envs);

    let stderr = String::from_utf8_lossy(&run.stderr);
    assert_eq!(run.status.code(), Some(1), "{stderr}");
    let trace = journal_said(dir.path(), &run);
    let qdir = format!(".nika/quarantine/{}", stamp(&trace));
    assert_eq!(
        stderr
            .lines()
            .filter(|line| line.contains("kept:"))
            .collect::<Vec<_>>(),
        [format!(
            "nika run: failed as designed: refused on purpose · kept: out/child.txt (written by \
             a child workflow) · quarantined: out/parent.txt in {qdir}"
        )],
        "{stderr}"
    );
    assert_eq!(
        std::fs::read_to_string(dir.path().join("out/child.txt")).expect("it stays in place"),
        "written by the child"
    );
    let recorded = recorded_frame(&trace);
    assert_eq!(field(&recorded, "moved"), 1);
    assert_eq!(field(&recorded, "kept"), 1);
    assert_eq!(field(&recorded, "child_files"), r#"["out/child.txt"]"#);
    assert_eq!(
        sealed_covers(&trace)["quarantine"]["kept"],
        serde_json::json!([
            { "path": "out/child.txt", "action": "kept_in_place", "reason": "child_workflow" }
        ])
    );

    let resumed = resume(dir.path(), "w.nika", &trace, &[], &envs);

    let stderr = String::from_utf8_lossy(&resumed.stderr);
    assert_eq!(resumed.status.code(), Some(1), "{stderr}");
    let latest = journal_said(dir.path(), &resumed);
    assert_eq!(tasks_of(&latest, "task_cache_hit"), ["call", "mine"]);
    let qdir = format!(".nika/quarantine/{}", stamp(&latest));
    assert_eq!(
        stderr
            .lines()
            .filter(|line| line.contains("kept:"))
            .collect::<Vec<_>>(),
        [format!(
            "nika run: failed as designed: refused on purpose · kept: anything the child \
             workflow of `call` wrote in an earlier leg · quarantined: out/parent.txt in {qdir}"
        )],
        "{stderr}"
    );
}

/// #2501 · The child itself fails after its write: the parent had nothing to
/// attend, and still names the child's file.
#[test]
fn a_run_its_child_failed_names_the_childs_file() {
    let dir = tempfile::tempdir().expect("tmpdir");
    std::fs::write(
        dir.path().join("child.nika"),
        r#"
nika: child
permits:
  tools: ["nika:write", "nika:assert"]
  fs: { write: ["out/**"] }
tasks:
  save:
    invoke: { tool: "nika:write", args: { path: "out/child.txt", content: "written by the child", create_dirs: true } }
  refuse:
    after: { save: success }
    invoke: { tool: "nika:assert", args: { condition: false, message: "refused below" } }
"#,
    )
    .expect("child");
    std::fs::write(
        dir.path().join("w.nika"),
        r#"
nika: parent
permits:
  tools: ["nika:write", "nika:assert"]
  fs: { write: ["out/**"] }
tasks:
  call:
    invoke: { workflow: "./child.nika" }
"#,
    )
    .expect("workflow");
    let envs = signing_key(dir.path());

    let run = nika_run(dir.path(), "w.nika", &envs);

    let stderr = String::from_utf8_lossy(&run.stderr);
    assert_eq!(run.status.code(), Some(1), "{stderr}");
    assert!(
        stderr.lines().any(|line| line
            == "nika run: failed · kept: out/child.txt (written by a child workflow) · \
                quarantined: nothing"),
        "{stderr}"
    );
    let trace = journal_said(dir.path(), &run);
    let recorded = recorded_frame(&trace);
    assert_eq!(field(&recorded, "moved"), 0);
    assert_eq!(field(&recorded, "child_files"), r#"["out/child.txt"]"#);
    assert_eq!(
        artifact_list(dir.path()),
        ["child.nika", "out/child.txt", "w.nika"],
        "nothing moved, nothing staged is left"
    );
}

/// A run that reads a file, waits for a `go` file, then changes the file it
/// read: `save` is the task that changes it.
fn stale_read_wf(save: &str) -> String {
    format!(
        r#"
nika: stale-read
permits:
  tools: ["nika:read", "nika:write", "nika:edit", "nika:remove_file"]
  fs: {{ read: ["target/file.txt", "go"], write: ["target/file.txt"] }}
  exec: ["test"]
tasks:
  now:
    invoke: {{ tool: "nika:read", args: {{ path: "./target/file.txt" }} }}
  gate:
    after: {{ now: success }}
    exec: {{ command: ["test", "-f", "go"] }}
  save:
    after: {{ gate: success }}
    invoke: {save}
outputs:
  read: ${{{{ tasks.now.output }}}}
"#
    )
}

/// A first leg of [`stale_read_wf`] stopped at its gate, which now opens: its
/// project, its journal and the signing key of its runs.
fn stale_read_leg(save: &str) -> (tempfile::TempDir, PathBuf, [(String, String); 3]) {
    let dir = tempfile::tempdir().expect("tmpdir");
    std::fs::write(dir.path().join("w.nika"), stale_read_wf(save)).expect("workflow");
    std::fs::create_dir(dir.path().join("target")).expect("target");
    std::fs::write(dir.path().join("target/file.txt"), "text as read").expect("the file");
    let envs = signing_key(dir.path());
    let first = nika_run(dir.path(), "w.nika", &envs);
    assert_eq!(first.status.code(), Some(1), "the gate stops the first leg");
    let trace = journal(dir.path());
    std::fs::write(dir.path().join("go"), "").expect("the gate opens");
    (dir, trace, envs)
}

/// The write and the edit that change the file [`stale_read_wf`] read.
const SAVES: [(&str, &str); 2] = [
    (
        r#"{ tool: "nika:write", args: { path: "target/file.txt", content: "new text" } }"#,
        "new text",
    ),
    (
        r#"{ tool: "nika:edit", args: { path: "target/file.txt", find: "text", replace: "words" } }"#,
        "words of a person",
    ),
];

/// A resumed run serves its read from the journal, so a file changed between
/// the legs holds bytes no task of the run saw. Before the run writes there,
/// they are copied aside; the run goes on, and its end and its journal say
/// where the copy is.
#[test]
fn a_resumed_write_keeps_the_bytes_its_served_read_never_saw() {
    for (save, after) in SAVES {
        let (dir, trace, envs) = stale_read_leg(save);
        std::fs::write(dir.path().join("target/file.txt"), "text of a person").expect("theirs");

        let resumed = resume(dir.path(), "w.nika", &trace, &[], &envs);

        let stderr = String::from_utf8_lossy(&resumed.stderr);
        assert_eq!(resumed.status.code(), Some(0), "{save} · {stderr}");
        assert_eq!(
            std::fs::read_to_string(dir.path().join("target/file.txt")).expect("written"),
            after
        );
        let latest = new_journal(dir.path(), &[&trace]);
        assert_eq!(tasks_of(&latest, "task_cache_hit"), ["now"]);
        let kept = format!(".nika/quarantine/{}/originals/file.txt", stamp(&latest));
        assert_eq!(
            std::fs::read_to_string(dir.path().join(&kept)).expect("the bytes have a copy"),
            "text of a person",
            "{save}"
        );
        assert!(
            (stderr.lines()).any(|line| line == kept_line("target/file.txt", &kept)),
            "{save} · {stderr}"
        );
        let recorded = recorded_frame(&latest);
        assert_eq!(field(&recorded, "moved"), 0);
        assert_eq!(field(&recorded, "kept"), 1);
        assert_eq!(
            field(&recorded, "changed_since_read"),
            r#"["target/file.txt"]"#
        );
        assert_eq!(
            sealed_covers(&latest)["quarantine"]["kept"],
            serde_json::json!([{
                "path": "target/file.txt",
                "action": "kept_in_place",
                "original": kept,
                "reason": "changed_since_read",
            }])
        );
        assert!(
            !artifact_list(dir.path())
                .iter()
                .any(|path| path.starts_with(".nika/originals/")),
            "nothing staged is left"
        );
    }
}

/// The file still holds what the served read answered: the resumed run writes
/// it as any run does, and there is nothing to keep or to say.
#[test]
fn a_resumed_write_over_the_bytes_it_read_keeps_nothing() {
    let (dir, trace, envs) = stale_read_leg(SAVES[0].0);

    let resumed = resume(dir.path(), "w.nika", &trace, &[], &envs);

    let stderr = String::from_utf8_lossy(&resumed.stderr);
    assert_eq!(resumed.status.code(), Some(0), "{stderr}");
    let latest = new_journal(dir.path(), &[&trace]);
    assert_eq!(tasks_of(&latest, "task_cache_hit"), ["now"]);
    assert!(
        !kinds_of(&latest).iter().any(|k| k == "quarantine_recorded"),
        "{:?}",
        kinds_of(&latest)
    );
    assert!(!stderr.contains("target/file.txt"), "{stderr}");
    assert_eq!(
        artifact_list(dir.path()),
        ["go", "target/file.txt", "w.nika"]
    );
}

/// Two files read, then written, one item at a time, with a gate between.
const FANNED_WF: &str = r#"
nika: stale-fan
permits:
  tools: ["nika:read", "nika:write"]
  fs: { read: ["a.txt", "b.txt", "go"], write: ["a.txt", "b.txt"] }
  exec: ["test"]
tasks:
  now:
    for_each: { items: ["a.txt", "b.txt"] }
    invoke: { tool: "nika:read", args: { path: "${{ item }}" } }
  gate:
    after: { now: success }
    exec: { command: ["test", "-f", "go"] }
  save:
    after: { gate: success }
    for_each: { items: ["a.txt", "b.txt"] }
    invoke: { tool: "nika:write", args: { path: "${{ item }}", content: "new text" } }
outputs:
  read: ${{ tasks.now.output }}
"#;

/// Each item of a served fan-out answered for its own file: only the one that
/// changed since has bytes to keep.
#[test]
fn a_served_fan_out_answers_for_each_of_its_files() {
    let dir = tempfile::tempdir().expect("tmpdir");
    std::fs::write(dir.path().join("w.nika"), FANNED_WF).expect("workflow");
    for name in ["a.txt", "b.txt"] {
        std::fs::write(dir.path().join(name), "text as read").expect("the file");
    }
    let envs = signing_key(dir.path());
    let first = nika_run(dir.path(), "w.nika", &envs);
    assert_eq!(first.status.code(), Some(1), "the gate stops the first leg");
    let trace = journal(dir.path());
    std::fs::write(dir.path().join("go"), "").expect("the gate opens");
    std::fs::write(dir.path().join("b.txt"), "text of a person").expect("theirs");

    let resumed = resume(dir.path(), "w.nika", &trace, &[], &envs);

    let stderr = String::from_utf8_lossy(&resumed.stderr);
    assert_eq!(resumed.status.code(), Some(0), "{stderr}");
    let latest = new_journal(dir.path(), &[&trace]);
    assert_eq!(
        field(&recorded_frame(&latest), "changed_since_read"),
        r#"["b.txt"]"#
    );
    let kept = format!(".nika/quarantine/{}/originals/b.txt", stamp(&latest));
    assert_eq!(
        std::fs::read_to_string(dir.path().join(kept)).expect("the bytes have a copy"),
        "text of a person"
    );
}

/// What the end of a resumed leg says of bytes the run did not know.
fn kept_line(path: &str, kept: &str) -> String {
    format!(
        "nika run: `{path}` held something this run did not recognise: a copy of it is kept at \
         {kept}"
    )
}

/// `wf` stopped at its gate, which then opens; `seed` is written beforehand.
fn gated_leg(wf: &str, seed: &[(&str, &str)]) -> (tempfile::TempDir, PathBuf, Envs) {
    let dir = tempfile::tempdir().expect("tmpdir");
    std::fs::write(dir.path().join("w.nika"), wf).expect("workflow");
    for (path, text) in seed {
        let at = dir.path().join(path);
        std::fs::create_dir_all(at.parent().expect("a folder")).expect("folder");
        std::fs::write(at, text).expect("the file");
    }
    let envs = signing_key(dir.path());
    let first = nika_run(dir.path(), "w.nika", &envs);
    assert_eq!(first.status.code(), Some(1), "the gate stops the first leg");
    let trace = journal(dir.path());
    std::fs::write(dir.path().join("go"), "").expect("the gate opens");
    (dir, trace, envs)
}

/// The environment of [`signing_key`].
type Envs = [(String, String); 3];

/// The resumed leg at `latest` kept `text`, which stood at `path`, and its end
/// and its journal say so.
fn assert_kept(dir: &Path, run: &Output, latest: &Path, (path, text): (&str, &str)) {
    let stderr = String::from_utf8_lossy(&run.stderr);
    let name = Path::new(path).file_name().expect("a name");
    let kept = format!(
        ".nika/quarantine/{}/originals/{}",
        stamp(latest),
        name.to_string_lossy()
    );
    assert_eq!(
        std::fs::read_to_string(dir.join(&kept)).ok().as_deref(),
        Some(text),
        "{path} · {stderr}"
    );
    let line = kept_line(path, &kept);
    assert_eq!(
        stderr.lines().filter(|said| *said == line).count(),
        1,
        "{stderr}"
    );
    assert_eq!(
        field(&recorded_frame(latest), "changed_since_read"),
        serde_json::json!([path]).to_string()
    );
}

/// Make the copies impossible: a file stands where their folder goes.
fn block_copies(dir: &Path) {
    let _ = std::fs::remove_dir_all(dir.join(".nika/originals"));
    std::fs::write(dir.join(".nika/originals"), "").expect("no folder can stand there");
}

/// A path is one file whatever its spelling: a first task that changes nothing
/// there, then a write that names the file otherwise, and the bytes that stood
/// there still have a copy.
#[test]
fn a_second_spelling_of_a_path_is_the_same_file() {
    for spelling in ["target/file.txt", "./target/file.txt", "target//file.txt"] {
        let wf = r#"
nika: two-spellings
permits:
  tools: ["nika:read", "nika:write", "nika:edit"]
  fs: { read: ["target/file.txt", "go"], write: ["target/file.txt"] }
  exec: ["test"]
tasks:
  now:
    invoke: { tool: "nika:read", args: { path: "target/file.txt" } }
  gate:
    after: { now: success }
    exec: { command: ["test", "-f", "go"] }
  patch:
    after: { gate: success }
    invoke: { tool: "nika:edit", args: { path: "target/file.txt", find: "as read", replace: "x" } }
    on_error: { recover: "no match" }
  save:
    after: { patch: success }
    invoke: { tool: "nika:write", args: { path: "SPELLED", content: "new text" } }
"#
        .replace("SPELLED", spelling);
        let (dir, trace, envs) = gated_leg(&wf, &[("target/file.txt", "text as read")]);
        std::fs::write(dir.path().join("target/file.txt"), "text of a person").expect("theirs");

        let resumed = resume(dir.path(), "w.nika", &trace, &[], &envs);

        assert_eq!(resumed.status.code(), Some(0), "{spelling}");
        let latest = new_journal(dir.path(), &[&trace]);
        assert_kept(
            dir.path(),
            &resumed,
            &latest,
            (spelling, "text of a person"),
        );
    }
}

/// A run that creates `out/draft.md`, then writes it again behind a gate.
/// `READ` is a task that reads it in between, or nothing.
const DRAFT_WF: &str = r#"
nika: draft
inputs:
  n: { type: integer, default: 1 }
permits:
  tools: ["nika:read", "nika:write"]
  fs: { read: ["out/draft.md", "go"], write: ["out/draft.md"] }
  exec: ["test"]
tasks:
  make:
    invoke: { tool: "nika:write", args: { path: "out/draft.md", content: "draft ${{ inputs.n }}", create_dirs: true } }
READ  gate:
    after: { make: success }
    exec: { command: ["test", "-f", "go"] }
  save:
    after: { gate: success }
    invoke: { tool: "nika:write", args: { path: "out/draft.md", content: "final" } }
"#;

const DRAFT_READ: &str = r#"  now:
    after: { make: success }
    invoke: { tool: "nika:read", args: { path: "out/draft.md" } }
"#;

/// The file a failed run left in its quarantine is the person's once they
/// correct it there: the resume puts it back, and it has a copy before any task
/// writes over it, whether a read of it was served, none was, or the task that
/// made it runs again.
#[test]
fn a_file_corrected_in_the_quarantine_is_kept_before_a_write() {
    for (read, vars) in [(DRAFT_READ, &[][..]), ("", &[]), ("", &["n=2"])] {
        let (dir, trace, envs) = gated_leg(&DRAFT_WF.replace("READ", read), &[]);
        let moved = format!(".nika/quarantine/{}/draft.md", stamp(&trace));
        std::fs::write(dir.path().join(moved), "corrected by hand").expect("theirs");

        let resumed = resume(dir.path(), "w.nika", &trace, vars, &envs);

        let case = format!("{} {vars:?}", read.len());
        assert_eq!(resumed.status.code(), Some(0), "{case}");
        assert_eq!(
            std::fs::read_to_string(dir.path().join("out/draft.md")).expect("written"),
            "final"
        );
        let latest = new_journal(dir.path(), &[&trace]);
        assert_kept(
            dir.path(),
            &resumed,
            &latest,
            ("out/draft.md", "corrected by hand"),
        );
    }
}

/// A put-back file nobody touched is the run's own: nothing is kept apart, and
/// nothing is said of it.
#[test]
fn a_put_back_file_nobody_touched_is_written_over_in_silence() {
    for (read, vars) in [(DRAFT_READ, &[][..]), ("", &[]), ("", &["n=2"])] {
        let (dir, trace, envs) = gated_leg(&DRAFT_WF.replace("READ", read), &[]);

        let resumed = resume(dir.path(), "w.nika", &trace, vars, &envs);

        let stderr = String::from_utf8_lossy(&resumed.stderr);
        assert_eq!(resumed.status.code(), Some(0), "{stderr}");
        assert!(!stderr.contains("is kept at"), "{stderr}");
        let latest = new_journal(dir.path(), &[&trace]);
        assert!(!kinds_of(&latest).contains(&"quarantine_recorded".to_owned()));
    }
}

/// The corrected file goes through a leg that never writes it: it returns to the
/// quarantine, and the leg after still knows it for the person's.
#[test]
fn a_corrected_file_stays_the_persons_through_a_leg_that_fails_before_it() {
    let (dir, trace, envs) = gated_leg(&DRAFT_WF.replace("READ", ""), &[]);
    let moved = format!(".nika/quarantine/{}/draft.md", stamp(&trace));
    std::fs::write(dir.path().join(moved), "corrected by hand").expect("theirs");
    std::fs::remove_file(dir.path().join("go")).expect("the gate closes again");
    let second = resume(dir.path(), "w.nika", &trace, &[], &envs);
    assert_eq!(second.status.code(), Some(1), "the gate stops it again");
    let again = new_journal(dir.path(), &[&trace]);
    std::fs::write(dir.path().join("go"), "").expect("the gate opens");

    let third = resume(dir.path(), "w.nika", &again, &[], &envs);

    assert_eq!(third.status.code(), Some(0));
    let latest = new_journal(dir.path(), &[&trace, &again]);
    assert_kept(
        dir.path(),
        &third,
        &latest,
        ("out/draft.md", "corrected by hand"),
    );
}

/// The tasks that change a file no copy of can be made, each with whether moving
/// the file aside lets the run go on.
const REFUSED: [(&str, bool); 3] = [
    (SAVES[0].0, true),
    (SAVES[1].0, false),
    (
        r#"{ tool: "nika:remove_file", args: { path: "target/file.txt" } }"#,
        false,
    ),
];

/// What a refusal tells the person to do works when they do it: making the copy
/// possible, for each tool, and moving the file aside where the refusal says so.
#[test]
fn the_way_out_a_refusal_names_lets_the_run_go_on() {
    for (save, movable) in REFUSED {
        let (dir, trace, envs) = stale_read_leg(save);
        let file = dir.path().join("target/file.txt");
        std::fs::write(&file, "text of a person").expect("theirs");
        block_copies(dir.path());

        let refused = resume(dir.path(), "w.nika", &trace, &[], &envs);

        let said = String::from_utf8_lossy(&refused.stdout).into_owned();
        assert_eq!(refused.status.code(), Some(1), "{save} · {said}");
        assert_eq!(
            std::fs::read_to_string(&file).expect("untouched"),
            "text of a person"
        );
        let way = if movable {
            "Fix what stopped the copy, or move `target/file.txt` somewhere else, then resume the run"
        } else {
            "Fix what stopped the copy, then resume the run"
        };
        for part in [
            "`target/file.txt` was left as it is: it holds something this run does not recognise, \
             which may be your own work",
            "no copy of it could be kept in `.nika/originals`",
            way,
        ] {
            assert!(said.contains(part), "{save} · {part} · {said}");
        }
        assert_eq!(said.contains("somewhere else"), movable, "{save}");

        let second = new_journal(dir.path(), &[&trace]);
        if movable {
            std::fs::rename(&file, dir.path().join("aside.txt")).expect("moved aside");
        } else {
            std::fs::remove_file(dir.path().join(".nika/originals")).expect("the copy can land");
        }
        let third = resume(dir.path(), "w.nika", &second, &[], &envs);
        let said = String::from_utf8_lossy(&third.stdout);
        assert_eq!(third.status.code(), Some(0), "{save} · {said}");
        if !movable {
            let latest = new_journal(dir.path(), &[&trace, &second]);
            assert_kept(
                dir.path(),
                &third,
                &latest,
                ("target/file.txt", "text of a person"),
            );
        }
    }
}

/// A put-back file returns to the quarantine of the leg that was refused, so its
/// refusal does not say to move it aside: the copy made possible is the way out,
/// and the correction is kept.
#[test]
fn the_way_out_of_a_put_back_file_is_the_copy() {
    let (dir, trace, envs) = gated_leg(&DRAFT_WF.replace("READ", ""), &[]);
    let moved = format!(".nika/quarantine/{}/draft.md", stamp(&trace));
    std::fs::write(dir.path().join(moved), "corrected by hand").expect("theirs");
    block_copies(dir.path());

    let refused = resume(dir.path(), "w.nika", &trace, &[], &envs);

    let said = String::from_utf8_lossy(&refused.stdout);
    assert_eq!(refused.status.code(), Some(1), "{said}");
    assert!(
        said.contains("). Fix what stopped the copy, then resume the run"),
        "{said}"
    );
    let second = new_journal(dir.path(), &[&trace]);
    std::fs::remove_file(dir.path().join(".nika/originals")).expect("the copy can land");
    let third = resume(dir.path(), "w.nika", &second, &[], &envs);
    assert_eq!(third.status.code(), Some(0));
    let latest = new_journal(dir.path(), &[&trace, &second]);
    assert_kept(
        dir.path(),
        &third,
        &latest,
        ("out/draft.md", "corrected by hand"),
    );
}

/// The earlier leg read the file, then edited it itself: the resumed leg knows
/// those bytes. It keeps no copy, says nothing of the file, and is not refused
/// where no copy could be made.
#[test]
fn the_runs_own_edit_is_nobody_elses_change() {
    let wf = r#"
nika: own-edit
permits:
  tools: ["nika:read", "nika:write", "nika:edit"]
  fs: { read: ["note.txt", "go"], write: ["note.txt"] }
  exec: ["test"]
tasks:
  now:
    invoke: { tool: "nika:read", args: { path: "note.txt" } }
  one:
    after: { now: success }
    invoke: { tool: "nika:edit", args: { path: "note.txt", find: "a one", replace: "the one", count: 1 } }
  two:
    after: { one: success }
    invoke: { tool: "nika:edit", args: { path: "./note.txt", find: "a two", replace: "the two" } }
  gate:
    after: { two: success }
    exec: { command: ["test", "-f", "go"] }
  save:
    after: { gate: success }
    invoke: { tool: "nika:write", args: { path: "note.txt", content: "final" } }
"#;
    for blocked in [false, true] {
        let (dir, trace, envs) = gated_leg(wf, &[("note.txt", "a one, a two, a one")]);
        assert_eq!(
            std::fs::read_to_string(dir.path().join("note.txt")).expect("edited"),
            "the one, the two, a one"
        );
        if blocked {
            block_copies(dir.path());
        }

        let resumed = resume(dir.path(), "w.nika", &trace, &[], &envs);

        let stderr = String::from_utf8_lossy(&resumed.stderr);
        assert_eq!(resumed.status.code(), Some(0), "{blocked} · {stderr}");
        assert!(!stderr.contains("note.txt"), "{blocked} · {stderr}");
        assert_eq!(
            std::fs::read_to_string(dir.path().join("note.txt")).expect("written"),
            "final"
        );
    }
}

/// An inbox emptied by the resumed leg: the file it removes has a copy when it
/// changed since its served read, and goes in silence when it did not.
#[test]
fn a_removed_file_that_changed_since_its_read_is_kept() {
    let wf = r#"
nika: inbox
permits:
  tools: ["nika:read", "nika:write", "nika:remove_file"]
  fs: { read: ["inbox/a.txt", "go"], write: ["inbox/a.txt", "done/a.txt"] }
  exec: ["test"]
tasks:
  now:
    invoke: { tool: "nika:read", args: { path: "inbox/a.txt" } }
  gate:
    after: { now: success }
    exec: { command: ["test", "-f", "go"] }
  save:
    after: { gate: success }
    with: { t: "${{ tasks.now.output }}" }
    invoke: { tool: "nika:write", args: { path: "done/a.txt", content: "${{ with.t }}", create_dirs: true } }
  drop:
    after: { save: success }
    invoke: { tool: "nika:remove_file", args: { path: "./inbox/a.txt" } }
"#;
    for text in ["text of a person", "as read"] {
        let (dir, trace, envs) = gated_leg(wf, &[("inbox/a.txt", "as read")]);
        std::fs::write(dir.path().join("inbox/a.txt"), text).expect("the inbox");

        let resumed = resume(dir.path(), "w.nika", &trace, &[], &envs);

        let stderr = String::from_utf8_lossy(&resumed.stderr);
        assert_eq!(resumed.status.code(), Some(0), "{stderr}");
        assert!(!dir.path().join("inbox/a.txt").exists(), "{stderr}");
        let latest = new_journal(dir.path(), &[&trace]);
        if text == "as read" {
            assert!(!stderr.contains("inbox/a.txt"), "{stderr}");
        } else {
            assert_kept(dir.path(), &resumed, &latest, ("./inbox/a.txt", text));
        }
    }
}

/// Many files written by child workflows: the end line names five and says where
/// the rest are, and the journal names them all.
#[test]
fn the_end_line_names_five_of_the_childrens_files() {
    let dir = tempfile::tempdir().expect("tmpdir");
    std::fs::write(
        dir.path().join("child.nika"),
        r#"
nika: child
inputs:
  n: { type: string }
permits:
  tools: ["nika:write"]
  fs: { write: ["out/**"] }
tasks:
  save:
    invoke: { tool: "nika:write", args: { path: "out/${{ inputs.n }}.md", content: "x", create_dirs: true } }
"#,
    )
    .expect("child");
    std::fs::write(
        dir.path().join("w.nika"),
        r#"
nika: parent
permits:
  tools: ["nika:write", "nika:assert"]
  fs: { write: ["out/**"] }
tasks:
  call:
    for_each: { items: ["1", "2", "3", "4", "5", "6", "7"] }
    invoke: { workflow: "./child.nika", args: { n: "${{ item }}" } }
  refuse:
    after: { call: success }
    invoke: { tool: "nika:assert", args: { condition: false, message: "no" } }
"#,
    )
    .expect("workflow");
    let envs = signing_key(dir.path());

    let run = nika_run(dir.path(), "w.nika", &envs);

    let stderr = String::from_utf8_lossy(&run.stderr);
    let trace = journal_said(dir.path(), &run);
    let named: Vec<String> = (1..=5)
        .map(|n| format!("out/{n}.md (written by a child workflow)"))
        .collect();
    let line = format!(
        "nika run: failed as designed: no · kept: {} and 2 more: `child_files` in \
         .nika/traces/{}.ndjson · quarantined: nothing",
        named.join(", "),
        stamp(&trace)
    );
    assert!(stderr.lines().any(|said| said == line), "{line}\n{stderr}");
    let all: Vec<String> = (1..=7).map(|n| format!("out/{n}.md")).collect();
    assert_eq!(
        field(&recorded_frame(&trace), "child_files"),
        serde_json::json!(all).to_string()
    );
}

/// The copy holds a file's content, maybe one kept out of git: the end of the run
/// says once that git does not ignore the copies' folder, and what to add. It
/// says nothing where git ignores it, nor outside a repository.
#[test]
fn the_end_says_once_that_git_does_not_ignore_a_kept_copy() {
    let hint = "nika run: git does not ignore .nika/quarantine/: add that line to .gitignore to \
                keep these copies out of your commits";
    for (repository, ignored, said) in [
        (true, "target/\n", 1),
        (true, "target/\n.nika/quarantine/\n", 0),
        (false, "", 0),
    ] {
        let (dir, trace, envs) = stale_read_leg(SAVES[0].0);
        let root = dir.path();
        if repository {
            let mut init = Command::new("git");
            init.args(["init", "-q"]).current_dir(root);
            for (key, _) in std::env::vars_os() {
                if key.to_string_lossy().starts_with("GIT_") {
                    init.env_remove(&key);
                }
            }
            assert!(init.status().expect("git is on PATH").success());
            std::fs::write(root.join(".gitignore"), ignored).expect("rules");
        }
        std::fs::write(root.join("target/file.txt"), "text of a person").expect("theirs");

        let resumed = resume(root, "w.nika", &trace, &[], &envs);

        let stderr = String::from_utf8_lossy(&resumed.stderr);
        assert_eq!(resumed.status.code(), Some(0), "{stderr}");
        assert!(stderr.contains("is kept at"), "{stderr}");
        assert_eq!(
            stderr.lines().filter(|line| *line == hint).count(),
            said,
            "{repository} {ignored:?} · {stderr}"
        );
        assert_eq!(stderr.contains("does not ignore"), said == 1, "{stderr}");
    }
}
