// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A task the next leg makes again, instead of taking it from the journal: a
//! `for_each:` that stopped half way or failed on a later row, a task `--from`
//! names, one whose text the person changed. Its first try left files, and what
//! a person made of them since has a copy before the task writes there. After a
//! crash, the journal of such a loop names none of its files, and the next run
//! says that much.

use std::process::Stdio;

use nix::sys::signal::Signal;

use super::later_legs::{ASK, CORRECTED, HELD_WF, draft, stopped_while_held};
use super::*;

/// A loop long enough for a signal to find it half way.
const ROWS: usize = 1000;

/// The project whose `for_each:` over `out/0.md` and the rest was stopped by
/// `signal` half way, the first `theirs` of its files there before it.
fn stopped_half_way(signal: Signal, theirs: usize) -> (tempfile::TempDir, PathBuf, Envs) {
    let items: Vec<String> = (0..ROWS).map(|row| format!("\"{row}\"")).collect();
    let wf = format!(
        r#"
nika: rows
permits:
  tools: ["nika:write"]
  fs: {{ write: ["out/**"] }}
tasks:
  rows:
    for_each: {{ items: [{}], max_parallel: 1 }}
    invoke: {{ tool: "nika:write", args: {{ path: "out/${{{{ item }}}}.md", content: "row ${{{{ item }}}}", create_dirs: true }} }}
"#,
        items.join(", ")
    );
    let dir = tempfile::tempdir().expect("tmpdir");
    std::fs::write(dir.path().join("w.nika"), wf).expect("workflow");
    std::fs::write(dir.path().join("next.nika"), NEXT_WF).expect("next workflow");
    std::fs::create_dir(dir.path().join("out")).expect("folder");
    for row in 0..theirs {
        let file = dir.path().join(format!("out/{row}.md"));
        std::fs::write(file, "an older text").expect("theirs");
    }
    let envs = signing_key(dir.path());
    let mut child = bin()
        .args(["run", "w.nika", "--json", "--color", "never"])
        .current_dir(dir.path())
        .envs(envs.iter().map(|(k, v)| (k, v)))
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("binary spawns");
    let started = std::time::Instant::now();
    while !dir.path().join("out/40.md").exists() {
        assert!(
            started.elapsed() < std::time::Duration::from_secs(60),
            "the loop never reached its row 40"
        );
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    let pid = nix::unistd::Pid::from_raw(i32::try_from(child.id()).expect("a pid"));
    nix::sys::signal::kill(pid, signal).expect("the leg is signalled");
    let status = child.wait().expect("the leg ends");
    assert!(!status.success(), "{signal}: the leg was stopped");
    assert!(
        !dir.path().join(format!("out/{}.md", ROWS - 1)).exists(),
        "{signal}: half way"
    );
    let trace = journal(dir.path());
    (dir, trace, envs)
}

/// The file of `row` in the loop's folder.
fn row(dir: &Path, row: &str) -> String {
    std::fs::read_to_string(dir.join(format!("out/{row}.md"))).expect("the row's file")
}

/// The loop makes every row again, the finished ones too. A finished row the
/// person corrected is theirs: copied, named, then written over; the rows nobody
/// touched are written again without a word. No line calls the file left in
/// place, since the same command then writes there.
#[test]
fn a_row_corrected_after_its_loop_stopped_half_way_is_kept() {
    for (signal, theirs) in [
        (Signal::SIGKILL, 0),
        (Signal::SIGINT, 0),
        (Signal::SIGKILL, 3),
        (Signal::SIGINT, 3),
    ] {
        let case = format!("{signal}, {theirs} of their files");
        let (dir, trace, envs) = stopped_half_way(signal, theirs);
        assert_eq!(row(dir.path(), "1"), "row 1", "{case}: a finished row");
        std::fs::write(dir.path().join("out/1.md"), CORRECTED).expect("theirs");

        let resumed = resume(dir.path(), "w.nika", &trace, &[], &envs);

        let stderr = String::from_utf8_lossy(&resumed.stderr);
        assert_eq!(resumed.status.code(), Some(0), "{case} · {stderr}");
        assert_eq!(row(dir.path(), "1"), "row 1", "{case}: made again");
        let latest = new_journal(dir.path(), &[&trace]);
        assert_kept(dir.path(), &resumed, &latest, ("out/1.md", CORRECTED));
        assert!(!stderr.contains("out/1.md in place"), "{case} · {stderr}");
        let differs = format!(
            "nika run: a crashed run ({}) wrote out/1.md, which was not moved aside: it differs \
             from what the last run wrote\n",
            stamp(&trace)
        );
        let settled = signal == Signal::SIGKILL && theirs == 0;
        assert_eq!(stderr.contains(&differs), settled, "{case} · {stderr}");
    }
}

/// A loop that failed on its last row had written over the person's files, which
/// no task read: the one they corrected since is kept, the other is not named.
#[test]
fn a_file_corrected_after_a_later_row_failed_is_kept() {
    const FAILING_WF: &str = r#"
nika: failing-rows
permits:
  tools: ["nika:write"]
  fs: { write: ["out/**"] }
tasks:
  rows:
    for_each: { items: ["a", "b", "c"], max_parallel: 1 }
    invoke: { tool: "nika:write", args: { path: "out/${{ item }}.md", content: "row ${{ item }}" } }
"#;
    let dir = tempfile::tempdir().expect("tmpdir");
    std::fs::write(dir.path().join("w.nika"), FAILING_WF).expect("workflow");
    let blocked = dir.path().join("out/c.md");
    std::fs::create_dir_all(&blocked).expect("a folder at the last row's path");
    for name in ["out/a.md", "out/b.md"] {
        std::fs::write(dir.path().join(name), "an older text").expect("theirs");
    }
    let envs = signing_key(dir.path());
    let first = nika_run(dir.path(), "w.nika", &envs);
    assert_eq!(first.status.code(), Some(1), "the last row fails");
    let trace = journal(dir.path());
    assert_eq!(row(dir.path(), "a"), "row a");
    std::fs::write(dir.path().join("out/a.md"), CORRECTED).expect("theirs");
    std::fs::remove_dir(&blocked).expect("the cause fixed");

    let resumed = resume(dir.path(), "w.nika", &trace, &[], &envs);

    let stderr = String::from_utf8_lossy(&resumed.stderr);
    assert_eq!(resumed.status.code(), Some(0), "{stderr}");
    let latest = new_journal(dir.path(), &[&trace]);
    assert_kept(dir.path(), &resumed, &latest, ("out/a.md", CORRECTED));
}

/// The person corrects the draft while the run waits, then has the task that
/// made it run again, by `--from` or by changing its text in the workflow: their
/// version is kept. With nothing corrected, `--from` writes the same words again
/// and there is nothing to say.
#[test]
fn a_correction_is_kept_when_the_task_that_made_the_file_runs_again() {
    let save = r#"{ tool: "nika:write", args: { path: "out/draft.md", content: "final" } }"#;
    let wf = HELD_WF.replace("HOLD", ASK).replace("SAVE", save);
    let from: &[&str] = &["--from", "make"];
    for (again, text, corrected) in [
        (from, "a draft", true),
        (&[], "another draft", true),
        (from, "a draft", false),
    ] {
        let case = format!("{again:?} {text} {corrected}");
        let dir = tempfile::tempdir().expect("tmpdir");
        std::fs::write(dir.path().join("w.nika"), &wf).expect("workflow");
        std::fs::write(dir.path().join("go"), "").expect("the gate is open");
        let envs = signing_key(dir.path());
        let asked = nika_run(dir.path(), "w.nika", &envs);
        assert_eq!(asked.status.code(), Some(4), "{case}: the run waits");
        let trace = journal(dir.path());
        if corrected {
            std::fs::write(dir.path().join("out/draft.md"), CORRECTED).expect("theirs");
        }
        let changed = wf.replace("\"a draft\"", &format!("\"{text}\""));
        std::fs::write(dir.path().join("w.nika"), changed).expect("the person's workflow");

        let resumed = bin()
            .args(["run", "w.nika", "--json", "--color", "never"])
            .args(["--answer", "hold=true"])
            .args(again)
            .arg("--resume")
            .arg(&trace)
            .current_dir(dir.path())
            .envs(envs.iter().map(|(k, v)| (k, v)))
            .output()
            .expect("binary runs");

        let stderr = String::from_utf8_lossy(&resumed.stderr);
        assert_eq!(resumed.status.code(), Some(0), "{case} · {stderr}");
        assert_eq!(draft(dir.path()).as_deref(), Some("final"), "{case}");
        let latest = new_journal(dir.path(), &[&trace]);
        assert!(tasks_of(&latest, "task_completed").contains(&"make".to_owned()));
        if corrected {
            assert_kept(dir.path(), &resumed, &latest, ("out/draft.md", CORRECTED));
        } else {
            assert!(!stderr.contains("is kept at"), "{case} · {stderr}");
            assert!(!dir.path().join(".nika/quarantine").exists(), "{case}");
        }
    }
}

/// The end of `run` says once that the file at `path` was written over with no
/// copy of what stood there, and why.
fn assert_said_lost(run: &Output, path: &str) {
    let stderr = String::from_utf8_lossy(&run.stderr);
    let said = format!(
        "nika run: `{path}` was written over and no copy of what stood there could be made: "
    );
    let causes: Vec<&str> = (stderr.lines())
        .filter_map(|line| line.strip_prefix(&said))
        .collect();
    let [cause] = causes[..] else {
        panic!("said once: {stderr}");
    };
    // `block_copies` puts a file where the folder of the copies goes.
    assert!(cause.contains("Not a directory"), "{cause}");
    assert!(!stderr.contains("is kept at"), "{stderr}");
}

/// The run made these files, and no journal it reads says so: a task `--from`
/// names, a loop that stopped half way. Where their copies cannot be made it goes
/// on, as it does over any file it knows nothing of, and says what was lost.
#[test]
fn a_correction_written_over_with_no_copy_is_said() {
    let save = r#"{ tool: "nika:write", args: { path: "out/draft.md", content: "final" } }"#;
    let wf = HELD_WF.replace("HOLD", ASK).replace("SAVE", save);
    let dir = tempfile::tempdir().expect("tmpdir");
    std::fs::write(dir.path().join("w.nika"), wf).expect("workflow");
    std::fs::write(dir.path().join("go"), "").expect("the gate is open");
    let envs = signing_key(dir.path());
    let asked = nika_run(dir.path(), "w.nika", &envs);
    assert_eq!(asked.status.code(), Some(4), "the run waits");
    let trace = journal(dir.path());
    std::fs::write(dir.path().join("out/draft.md"), CORRECTED).expect("theirs");
    block_copies(dir.path());

    let resumed = bin()
        .args(["run", "w.nika", "--json", "--color", "never"])
        .args(["--answer", "hold=true", "--from", "make", "--resume"])
        .arg(&trace)
        .current_dir(dir.path())
        .envs(envs.iter().map(|(k, v)| (k, v)))
        .output()
        .expect("binary runs");

    assert_eq!(resumed.status.code(), Some(0));
    assert_eq!(draft(dir.path()).as_deref(), Some("final"));
    assert_said_lost(&resumed, "out/draft.md");

    let (dir, trace, envs) = stopped_half_way(Signal::SIGINT, 0);
    std::fs::write(dir.path().join("out/1.md"), CORRECTED).expect("theirs");
    block_copies(dir.path());

    let resumed = resume(dir.path(), "w.nika", &trace, &[], &envs);

    assert_eq!(resumed.status.code(), Some(0));
    assert_eq!(row(dir.path(), "1"), "row 1", "made again");
    assert_said_lost(&resumed, "out/1.md");
}

/// A crash whose files were being put away when a run stopped, its own teardown
/// or the run that settled it, leaves some copies moved and some not: the next
/// run names both folders. So it does once a settlement ended and left a copy no
/// record names.
#[test]
fn the_folder_of_the_copies_already_moved_is_named() {
    for ended in [false, true] {
        let dir = crash_dir();
        let envs = signing_key(dir.path());
        run_killed_in_its_sleep(dir.path(), &envs);
        let crashed = stamp(&journals(dir.path())[0]);
        let copy = (artifact_list(dir.path()).into_iter())
            .find(|at| at.starts_with(".nika/originals/") && at.ends_with("-note.txt"))
            .expect("the note's copy");
        let staging = copy.rsplit_once('/').expect("a folder").0;
        let moved = format!(".nika/quarantine/{crashed}");
        let why = if ended {
            std::fs::write(dir.path().join(staging).join("9-other.txt"), "a copy").expect("extra");
            let settles = nika_run(dir.path(), "next.nika", &envs);
            assert_eq!(settles.status.code(), Some(0));
            "an earlier run settled it, and the copies there are originals of files it changed"
        } else {
            let originals = dir.path().join(&moved).join("originals");
            std::fs::create_dir_all(&originals).expect("begun");
            std::fs::rename(dir.path().join(&copy), originals.join("note.txt")).expect("moved");
            "a run stopped while it put those files away"
        };

        let next = nika_run(dir.path(), "next.nika", &envs);

        let stderr = String::from_utf8_lossy(&next.stderr);
        assert_eq!(next.status.code(), Some(0), "{stderr}");
        let line = format!(
            "nika run: a crashed run ({crashed}) left {staging} as it is: {why}; what had been \
             moved is in {moved}"
        );
        assert_eq!(
            stderr.lines().filter(|said| *said == line).count(),
            1,
            "{stderr}"
        );
        assert!(!stderr.contains("teardown"), "{stderr}");
        let note = dir.path().join(&moved).join("originals/note.txt");
        assert!(note.exists(), "the copy is where the line says");
    }
}

/// A child workflow replaced the person's file and ended; its caller is killed
/// later, in another task. The next run says where the original is, and does not
/// say that the crash cut a task that writes files short.
#[test]
fn a_file_a_finished_child_changed_is_no_task_cut_short() {
    const CALLING_WF: &str = r#"
nika: calling
permits:
  tools: ["nika:write"]
  fs: { read: ["go"], write: ["out/**"] }
  exec: ["test", "sleep"]
tasks:
  open:
    exec: { command: ["test", "-f", "go"] }
  call:
    after: { open: success }
    invoke: { workflow: "./child.nika" }
  gate:
    after: { call: success }
    exec: { command: ["test", "-f", "go"] }
  hold:
    after: { gate: success }
    exec: { command: ["sleep", "3"] }
"#;
    let (dir, trace, envs) = gated_leg(
        CALLING_WF,
        &[
            ("child.nika", CHILD_WF),
            ("next.nika", NEXT_WF),
            ("out/child.txt", "a person's"),
        ],
    );
    let crashed = stopped_while_held(dir.path(), &trace, &envs, Signal::SIGKILL);

    let next = nika_run(dir.path(), "next.nika", &envs);

    let stderr = String::from_utf8_lossy(&next.stderr);
    assert_eq!(next.status.code(), Some(0), "{stderr}");
    let kept = format!(".nika/quarantine/{}/originals/child.txt", stamp(&crashed));
    assert!(
        stderr.contains(&format!(
            "nika run: a crashed run ({}) changed out/child.txt: it stays in place; its original \
             is at {kept}\n",
            stamp(&crashed)
        )),
        "{stderr}"
    );
    assert_eq!(
        std::fs::read_to_string(dir.path().join(kept)).expect("its copy"),
        "a person's"
    );
    assert!(!stderr.contains("stopped inside a task"), "{stderr}");
}

/// A resumed leg that reads a file itself, then writes over it, saw what it
/// replaces: a workflow that waits for a person and then rewrites their files
/// leaves no copy of each.
#[test]
fn a_file_the_leg_itself_read_is_written_over_in_silence() {
    const REWRITE_WF: &str = r#"
nika: rewrite
permits:
  tools: ["nika:read", "nika:write"]
  fs: { read: ["target/file.txt", "go"], write: ["target/file.txt"] }
  exec: ["test"]
tasks:
  gate:
    exec: { command: ["test", "-f", "go"] }
  now:
    after: { gate: success }
    invoke: { tool: "nika:read", args: { path: "target/file.txt" } }
  save:
    with: { text: "${{ tasks.now.output }}" }
    invoke: { tool: "nika:write", args: { path: "target/file.txt", content: "${{ with.text }} and more" } }
"#;
    let (dir, trace, envs) = gated_leg(REWRITE_WF, &[("target/file.txt", "a text")]);

    let resumed = resume(dir.path(), "w.nika", &trace, &[], &envs);

    let stderr = String::from_utf8_lossy(&resumed.stderr);
    assert_eq!(resumed.status.code(), Some(0), "{stderr}");
    assert_eq!(
        std::fs::read_to_string(dir.path().join("target/file.txt")).expect("written"),
        "a text and more"
    );
    assert!(!stderr.contains("is kept at"), "{stderr}");
    assert!(!dir.path().join(".nika/quarantine").exists());
}

/// The staged record that names `path`.
fn record_of(dir: &Path, path: &str) -> PathBuf {
    let names = |at: &String| {
        let text = std::fs::read_to_string(dir.join(at)).expect("a record");
        serde_json::from_str::<serde_json::Value>(&text).expect("JSON")["path"] == path
    };
    let record = (artifact_list(dir).into_iter())
        .filter(|at| at.starts_with(".nika/originals/"))
        .filter(|at| Path::new(at).extension().is_some_and(|ext| ext == "json"))
        .find(names)
        .expect("the file's record");
    dir.join(record)
}

/// A crash inside the loop, and the record of a finished row lost with it: the
/// journal holds nothing of a loop that did not end, so the next run cannot name
/// the file. It says once what stands for any such file, and the file stays.
#[test]
fn a_lost_record_of_a_loop_that_did_not_end_is_said_in_one_line() {
    for (torn, said) in [
        (None, "stopped inside a task that writes files"),
        (Some("{"), "left 1 torn record(s)"),
    ] {
        let (dir, trace, envs) = stopped_half_way(Signal::SIGKILL, 0);
        let record = record_of(dir.path(), "out/1.md");
        match torn {
            None => std::fs::remove_file(record).expect("missing"),
            Some(text) => std::fs::write(record, text).expect("torn"),
        }

        let next = nika_run(dir.path(), "next.nika", &envs);

        let stderr = String::from_utf8_lossy(&next.stderr);
        assert_eq!(next.status.code(), Some(0), "{stderr}");
        let line = format!(
            "nika run: a crashed run ({}) {said}: any file it wrote that no line above names \
             stays as it is, and a resume cannot put it back",
            stamp(&trace)
        );
        let mut lines = (stderr.lines().rev()).filter(|text| text.contains("a crashed run"));
        assert_eq!(lines.next(), Some(line.as_str()), "{stderr}");
        assert_eq!(stderr.matches("no line above names").count(), 1, "{stderr}");
        assert!(!stderr.contains("out/1.md"), "{stderr}");
        assert_eq!(row(dir.path(), "1"), "row 1", "it stays");
    }
}

/// A loop that ended, then a crash in the next task: the journal names the file
/// of each row, though its note names no tool. The row whose record and file are
/// lost is said, with the `--from` that writes it again. The row a recovery
/// answered for wrote nothing, so nothing is said of the file that stood there;
/// its copy, whose record is lost too, is said to be the original it is.
#[test]
fn a_lost_record_of_a_loop_that_ended_is_named() {
    const LOST_ROWS_WF: &str = r#"
nika: lost-rows
permits:
  tools: ["nika:write"]
  fs: { write: ["out/**"] }
  exec: ["sleep"]
tasks:
  report:
    for_each: { items: ["a", "b", "theirs"] }
    invoke: { tool: "nika:write", args: { path: "out/${{ item }}.md", content: "row ${{ item }}", overwrite: false } }
    on_error: { recover: "out/theirs.md" }
  wait:
    after: { report: success }
    exec: { command: ["sleep", "3"] }
"#;
    let dir = tempfile::tempdir().expect("tmpdir");
    std::fs::write(dir.path().join("w.nika"), LOST_ROWS_WF).expect("workflow");
    std::fs::create_dir(dir.path().join("out")).expect("folder");
    std::fs::write(dir.path().join("out/theirs.md"), "theirs").expect("the taken path");
    let envs = signing_key(dir.path());
    run_killed_in_its_sleep(dir.path(), &envs);
    let crashed = journals(dir.path()).remove(0);
    for path in ["out/b.md", "out/theirs.md"] {
        std::fs::remove_file(record_of(dir.path(), path)).expect("the record is lost");
    }
    std::fs::remove_file(dir.path().join("out/b.md")).expect("the file is lost too");

    let resumed = resume(dir.path(), "w.nika", &crashed, &[], &envs);

    let stderr = String::from_utf8_lossy(&resumed.stderr);
    assert_eq!(resumed.status.code(), Some(0), "{stderr}");
    let run = format!("nika run: a crashed run ({})", stamp(&crashed));
    assert!(
        stderr.contains(&format!(
            "{run} wrote out/b.md, but its record is missing or torn and no file stands there: a \
             resume cannot put it back; to write it again, resume with --from report\n"
        )),
        "{stderr}"
    );
    assert!(!stderr.contains("wrote out/theirs.md"), "{stderr}");
    assert!(!stderr.contains("no line above names"), "{stderr}");
    assert_eq!(row(dir.path(), "a"), "row a", "moved, then put back");
    let copy = (artifact_list(dir.path()).into_iter())
        .find(|at| at.starts_with(".nika/originals/") && at.ends_with("-theirs.md"))
        .expect("the copy stays");
    let staging = copy.rsplit_once('/').expect("a folder").0;
    assert!(
        stderr.contains(&format!(
            "{run} left copies in {staging}, originals of files it changed: they stay as they are\n"
        )),
        "{stderr}"
    );
}
