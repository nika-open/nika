// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! What a person changed between two legs is still theirs a leg later: the leg
//! that put a corrected file back may stop before it writes there (a question,
//! Ctrl-C, a kill), and only its journal tells the next one what the run wrote.

#[cfg(unix)]
use std::process::Stdio;

#[cfg(unix)]
use nix::sys::signal::Signal;

use super::*;

/// The run writes `out/draft.md`, passes its gate, stops in `hold`, then `save`
/// changes the draft.
pub(super) const HELD_WF: &str = r#"
nika: held-draft
permits:
  tools: ["nika:write", "nika:edit", "nika:remove_file", "nika:prompt"]
  fs: { read: ["out/draft.md", "go"], write: ["out/draft.md"] }
  exec: ["test", "sleep"]
tasks:
  make:
    invoke: { tool: "nika:write", args: { path: "out/draft.md", content: "a draft", create_dirs: true } }
  gate:
    after: { make: success }
    exec: { command: ["test", "-f", "go"] }
  hold:
    after: { gate: success }
    HOLD
    invoke: SAVE
"#;

/// `hold` asks the person, and `save` runs on their yes.
pub(super) const ASK: &str = r#"invoke: { tool: "nika:prompt", args: { mode: "confirm", message: "go on?" } }
  save:
    with: { go: "${{ tasks.hold.output }}" }
    when: ${{ with.go == true }}"#;

/// `hold` lasts long enough for a signal to find the leg in it.
#[cfg(unix)]
const SLEEP: &str = r#"exec: { command: ["sleep", "3"] }
  save:
    after: { hold: success }"#;

/// The tasks that change the draft, each with what a draft corrected into
/// [`CORRECTED`] holds after it (`None` once removed).
const CHANGES: [(&str, Option<&str>); 3] = [
    (
        r#"{ tool: "nika:write", args: { path: "out/draft.md", content: "final" } }"#,
        Some("final"),
    ),
    (
        r#"{ tool: "nika:edit", args: { path: "out/draft.md", find: "by hand", replace: "x" } }"#,
        Some("corrected x"),
    ),
    (
        r#"{ tool: "nika:remove_file", args: { path: "out/draft.md" } }"#,
        None,
    ),
];

pub(super) const CORRECTED: &str = "corrected by hand";

/// The project whose first leg failed at the gate, now open, its draft corrected
/// by the person inside the quarantine.
fn corrected_draft(hold: &str, save: &str) -> (tempfile::TempDir, PathBuf, Envs) {
    let wf = HELD_WF.replace("HOLD", hold).replace("SAVE", save);
    let (dir, trace, envs) = gated_leg(&wf, &[]);
    let moved = format!(".nika/quarantine/{}/draft.md", stamp(&trace));
    std::fs::write(dir.path().join(moved), CORRECTED).expect("theirs");
    (dir, trace, envs)
}

/// The leg at `trace` stopped at the question, resumed with its answer.
fn answer(dir: &Path, trace: &Path, envs: &Envs) -> Output {
    bin()
        .args(["run", "w.nika", "--json", "--color", "never"])
        .args(["--answer", "hold=true", "--resume"])
        .arg(trace)
        .current_dir(dir)
        .envs(envs.iter().map(|(k, v)| (k, v)))
        .output()
        .expect("binary runs")
}

/// What the draft holds, `None` when it is gone.
pub(super) fn draft(dir: &Path) -> Option<String> {
    std::fs::read_to_string(dir.join("out/draft.md")).ok()
}

/// The leg that put the corrected file back asks a question; the next one, which
/// has the answer, changes the file and keeps the correction first.
#[test]
fn a_correction_outlives_the_leg_that_stopped_at_a_question() {
    for (save, after) in CHANGES {
        let (dir, trace, envs) = corrected_draft(ASK, save);
        let asked = resume(dir.path(), "w.nika", &trace, &[], &envs);
        assert_eq!(asked.status.code(), Some(4), "{save}: the run waits");
        assert_eq!(draft(dir.path()).as_deref(), Some(CORRECTED), "put back");
        let second = new_journal(dir.path(), &[&trace]);

        let third = answer(dir.path(), &second, &envs);

        assert_eq!(third.status.code(), Some(0), "{save}");
        assert_eq!(draft(dir.path()).as_deref(), after, "{save}");
        let latest = new_journal(dir.path(), &[&trace, &second]);
        assert_kept(dir.path(), &third, &latest, ("out/draft.md", CORRECTED));
    }
}

/// Resume `trace` and send `signal` while `hold` sleeps, the draft back at its
/// path: the leg's journal once it ended, never a child workflow's. Its
/// `task_completed` for `gate` marks the moment, as in
/// [`run_killed_in_its_sleep`].
#[cfg(unix)]
pub(super) fn stopped_while_held(dir: &Path, trace: &Path, envs: &Envs, signal: Signal) -> PathBuf {
    let mut child = bin()
        .args(["run", "w.nika", "--json", "--color", "never", "--resume"])
        .arg(trace)
        .current_dir(dir)
        .envs(envs.iter().map(|(k, v)| (k, v)))
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("binary spawns");
    let started = std::time::Instant::now();
    let held = || {
        (journals(dir).into_iter()).find(|journal| {
            journal != trace && tasks_of(journal, "task_completed").contains(&"gate".to_owned())
        })
    };
    let leg = loop {
        if let Some(leg) = held() {
            break leg;
        }
        assert!(
            started.elapsed() < std::time::Duration::from_secs(60),
            "the leg never passed its gate"
        );
        std::thread::sleep(std::time::Duration::from_millis(25));
    };
    std::thread::sleep(std::time::Duration::from_millis(300));
    let pid = nix::unistd::Pid::from_raw(i32::try_from(child.id()).expect("a pid"));
    nix::sys::signal::kill(pid, signal).expect("the leg is signalled");
    let status = child.wait().expect("the leg ends");
    assert!(!status.success(), "{signal}: the leg was stopped");
    leg
}

/// The leg that put the corrected file back is stopped by `signal`: resumed
/// from it, or from the leg before it, the run keeps the correction.
#[cfg(unix)]
fn a_correction_outlives(signal: Signal) {
    for from_the_first in [false, true] {
        let case = format!("{signal} from the first: {from_the_first}");
        let (dir, trace, envs) = corrected_draft(SLEEP, CHANGES[0].0);
        let second = stopped_while_held(dir.path(), &trace, &envs, signal);
        assert_eq!(draft(dir.path()).as_deref(), Some(CORRECTED), "{case}");
        let from = if from_the_first { &trace } else { &second };

        let third = resume(dir.path(), "w.nika", from, &[], &envs);

        assert_eq!(third.status.code(), Some(0), "{case}");
        assert_eq!(draft(dir.path()).as_deref(), Some("final"), "{case}");
        let latest = new_journal(dir.path(), &[&trace, &second]);
        assert_kept(dir.path(), &third, &latest, ("out/draft.md", CORRECTED));
    }
}

#[cfg(unix)]
#[test]
fn a_correction_outlives_the_leg_that_ctrl_c_stopped() {
    a_correction_outlives(Signal::SIGINT);
}

#[cfg(unix)]
#[test]
fn a_correction_outlives_the_leg_that_was_killed() {
    a_correction_outlives(Signal::SIGKILL);
}

/// A draft the run wrote and nobody read, corrected while the run waits for its
/// answer: the correction has a copy before the run changes the file. A draft
/// nobody touched is changed without a word, and nothing is kept.
#[test]
fn a_file_corrected_while_the_run_waits_is_kept_with_no_read_of_it() {
    for (save, after) in CHANGES {
        for corrected in [true, false] {
            // An edit has something to find in the run's own draft too.
            let save = if corrected {
                save.to_owned()
            } else {
                save.replace("by hand", "a ")
            };
            let wf = HELD_WF.replace("HOLD", ASK).replace("SAVE", &save);
            let dir = tempfile::tempdir().expect("tmpdir");
            std::fs::write(dir.path().join("w.nika"), wf).expect("workflow");
            std::fs::write(dir.path().join("go"), "").expect("the gate is open");
            let envs = signing_key(dir.path());
            let asked = nika_run(dir.path(), "w.nika", &envs);
            assert_eq!(asked.status.code(), Some(4), "{save}: the run waits");
            let trace = journal(dir.path());
            if corrected {
                std::fs::write(dir.path().join("out/draft.md"), CORRECTED).expect("theirs");
            }

            let resumed = answer(dir.path(), &trace, &envs);

            assert_eq!(resumed.status.code(), Some(0), "{save}");
            let latest = new_journal(dir.path(), &[&trace]);
            if corrected {
                assert_eq!(draft(dir.path()).as_deref(), after, "{save}");
                assert_kept(dir.path(), &resumed, &latest, ("out/draft.md", CORRECTED));
            } else {
                let stderr = String::from_utf8_lossy(&resumed.stderr);
                assert!(!stderr.contains("is kept at"), "{save} · {stderr}");
                assert!(
                    !kinds_of(&latest).contains(&"quarantine_recorded".to_owned()),
                    "{save}"
                );
                assert!(!dir.path().join(".nika/quarantine").exists(), "{save}");
            }
        }
    }
}

/// A `for_each:` one of whose rows was recovered: the files its other rows
/// wrote are the run's all the same, and a correction of one is kept.
#[test]
fn a_row_written_beside_a_recovered_one_is_known_too() {
    const ROWS_WF: &str = r#"
nika: rows
permits:
  tools: ["nika:write", "nika:prompt"]
  fs: { write: ["out/**"] }
tasks:
  make:
    for_each: { items: ["draft", "theirs"] }
    invoke: { tool: "nika:write", args: { path: "out/${{ item }}.md", content: "a draft", overwrite: false } }
    on_error: { recover: "it stood there" }
  hold:
    after: { make: success }
    HOLD
    invoke: { tool: "nika:write", args: { path: "out/draft.md", content: "final" } }
"#;
    let dir = tempfile::tempdir().expect("tmpdir");
    std::fs::write(dir.path().join("w.nika"), ROWS_WF.replace("HOLD", ASK)).expect("workflow");
    std::fs::create_dir(dir.path().join("out")).expect("folder");
    std::fs::write(dir.path().join("out/theirs.md"), "theirs").expect("the taken path");
    let envs = signing_key(dir.path());
    let asked = nika_run(dir.path(), "w.nika", &envs);
    assert_eq!(asked.status.code(), Some(4), "the run waits");
    let trace = journal(dir.path());
    assert_eq!(draft(dir.path()).as_deref(), Some("a draft"));
    std::fs::write(dir.path().join("out/draft.md"), CORRECTED).expect("theirs");

    let resumed = answer(dir.path(), &trace, &envs);

    assert_eq!(resumed.status.code(), Some(0));
    assert_eq!(draft(dir.path()).as_deref(), Some("final"));
    let latest = new_journal(dir.path(), &[&trace]);
    assert_kept(dir.path(), &resumed, &latest, ("out/draft.md", CORRECTED));
}

/// The row a recovery answered for wrote nothing, so the run answers for no file
/// there: the person's own is removed as the workflow asks, and no copy of what
/// they agreed to remove is left behind.
#[test]
fn a_recovered_row_answers_for_no_file() {
    const REMOVED_WF: &str = r#"
nika: removed-row
permits:
  tools: ["nika:write", "nika:remove_file", "nika:prompt"]
  fs: { write: ["out/**"] }
tasks:
  make:
    for_each: { items: ["draft", "theirs"] }
    invoke: { tool: "nika:write", args: { path: "out/${{ item }}.md", content: "a draft", overwrite: false } }
    on_error: { recover: "it stood there" }
  hold:
    after: { make: success }
    HOLD
    invoke: { tool: "nika:remove_file", args: { path: "out/theirs.md" } }
"#;
    let dir = tempfile::tempdir().expect("tmpdir");
    let theirs = dir.path().join("out/theirs.md");
    std::fs::write(dir.path().join("w.nika"), REMOVED_WF.replace("HOLD", ASK)).expect("workflow");
    std::fs::create_dir(dir.path().join("out")).expect("folder");
    std::fs::write(&theirs, "theirs").expect("the taken path");
    let envs = signing_key(dir.path());
    let asked = nika_run(dir.path(), "w.nika", &envs);
    assert_eq!(asked.status.code(), Some(4), "the run waits");
    let trace = journal(dir.path());

    let resumed = answer(dir.path(), &trace, &envs);

    let stderr = String::from_utf8_lossy(&resumed.stderr);
    assert_eq!(resumed.status.code(), Some(0), "{stderr}");
    assert!(!theirs.exists(), "removed");
    assert!(!stderr.contains("is kept at"), "{stderr}");
    assert!(!dir.path().join(".nika/quarantine").exists(), "no copy");
}

/// A quarantine that states no digest of the file it holds, one an earlier
/// release made or a file over the copy bound: the journal still says what the
/// run wrote, so the correction is told from it.
#[test]
fn a_quarantine_without_a_digest_still_tells_a_correction() {
    for corrected in [true, false] {
        let (dir, trace, envs) = gated_leg(&DRAFT_WF.replace("READ", ""), &[]);
        let quarantine = format!(".nika/quarantine/{}", stamp(&trace));
        let manifest = dir.path().join(&quarantine).join("manifest.json");
        let text = std::fs::read_to_string(&manifest).expect("a manifest");
        let mut said: serde_json::Value = serde_json::from_str(&text).expect("JSON");
        let stated = (said["outputs"][0].as_object_mut()).expect("the draft");
        assert!(stated.remove("written_sha256").is_some(), "{text}");
        std::fs::write(&manifest, said.to_string()).expect("the older form");
        if corrected {
            let moved = dir.path().join(&quarantine).join("draft.md");
            std::fs::write(moved, CORRECTED).expect("theirs");
        }

        let resumed = resume(dir.path(), "w.nika", &trace, &[], &envs);

        assert_eq!(resumed.status.code(), Some(0));
        assert_eq!(draft(dir.path()).as_deref(), Some("final"));
        let latest = new_journal(dir.path(), &[&trace]);
        if corrected {
            assert_kept(dir.path(), &resumed, &latest, ("out/draft.md", CORRECTED));
        } else {
            let stderr = String::from_utf8_lossy(&resumed.stderr);
            assert!(!stderr.contains("is kept at"), "{stderr}");
        }
    }
}

/// A run killed as a machine that lost its power leaves it: the record of the
/// report is missing, empty or torn. Resumed, the run says that nothing can be
/// put back for it and never takes the file for its own: the report stays as it
/// stands, and nothing of it moves.
#[cfg(unix)]
#[test]
fn a_file_whose_record_was_lost_is_said_and_never_guessed() {
    for (torn, standing) in [
        (None, Some("the report")),
        (Some(""), Some("mine since")),
        (Some(r#"{"path":"report.md","ori"#), None),
    ] {
        let case = format!("{torn:?} {standing:?}");
        let dir = crash_dir();
        let envs = signing_key(dir.path());
        run_killed_in_its_sleep(dir.path(), &envs);
        let crashed = journals(dir.path()).remove(0);
        let at = (artifact_list(dir.path()).into_iter())
            .find(|path| path.starts_with(".nika/originals/") && path.ends_with("/2.json"))
            .expect("the report's record");
        let record = dir.path().join(at);
        match torn {
            None => std::fs::remove_file(record).expect("missing"),
            Some(text) => std::fs::write(record, text).expect("torn"),
        }
        let report = dir.path().join("report.md");
        match standing {
            None => std::fs::remove_file(&report).expect("lost too"),
            Some(text) => std::fs::write(&report, text).expect("as it stands"),
        }
        std::fs::write(dir.path().join("go"), "").expect("the cause fixed");

        let resumed = resume(dir.path(), "w.nika", &crashed, &[], &envs);

        let stderr = String::from_utf8_lossy(&resumed.stderr);
        assert_eq!(resumed.status.code(), Some(0), "{case} · {stderr}");
        let wrote = format!(
            "nika run: a crashed run ({}) wrote report.md, but its record is missing or torn",
            stamp(&crashed)
        );
        let line = if standing.is_some() {
            format!("{wrote}: the file stays as it is, and a resume cannot put it back\n")
        } else {
            format!(
                "{wrote} and no file stands there: a resume cannot put it back; to write it \
                     again, resume with --from report\n"
            )
        };
        assert!(stderr.contains(&line), "{case} · {stderr}");
        assert!(!stderr.contains("put back report.md"), "{case} · {stderr}");
        assert_eq!(
            std::fs::read_to_string(&report).ok().as_deref(),
            standing,
            "{case}"
        );
        assert!(
            !(artifact_list(dir.path()).iter())
                .any(|path| path.starts_with(".nika/quarantine/") && path.ends_with("/report.md")),
            "{case}: nothing of the report moved"
        );
    }
}
