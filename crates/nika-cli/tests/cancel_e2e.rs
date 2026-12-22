// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
#![allow(clippy::disallowed_types)]
#![cfg(unix)]
//! The operator's signals reach the run (#1438 · the CLI twin of the
//! runtime's `cancel_gate`): the first Ctrl-C (or a SIGTERM) cancels at the
//! wave boundary · in-flight work completes and is counted, the unstarted
//! tasks settle as cancelled by the operator, the run ends with ONE
//! `workflow_cancelled` terminal, the trace seals, the exit is the cancelled
//! class (130) · a second Ctrl-C aborts mid-flight and says so.

use std::process::Command;

use nix::sys::signal::Signal;

#[path = "support/held_run.rs"]
mod held_run;
use held_run::{HeldRun, WORKFLOW};

struct Rig {
    root: std::path::PathBuf,
}

impl Rig {
    fn new(name: &str) -> Self {
        let root = std::env::temp_dir().join(format!("nika-cancel-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for sub in ["home", "work"] {
            std::fs::create_dir_all(root.join(sub)).expect("rig dir");
        }
        std::fs::write(root.join("work").join("wait.nika"), WORKFLOW).expect("workflow");
        Self { root }
    }

    /// The binary on a fresh machine: cleared env, a scratch HOME, the
    /// project as cwd.
    fn command(&self, args: &[&str]) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_nika"));
        cmd.args(args)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", self.root.join("home"))
            .env("TERM", "dumb")
            .env("NIKA_HARNESS_HOSTS", "off")
            .env("NIKA_KEYCHAIN", "off")
            .current_dir(self.root.join("work"));
        cmd
    }

    fn spawn_run(&self) -> HeldRun {
        HeldRun::spawn(
            self.command(&["run", "wait.nika", "--json", "--max-cost-usd", "0.01"]),
            &self.root.join("work"),
        )
    }
}

fn count(haystack: &str, needle: &str) -> usize {
    haystack.matches(needle).count()
}

fn cancels_at_the_boundary(name: &str, sig: Signal) {
    let rig = Rig::new(name);
    let mut child = rig.spawn_run();
    child.signal(sig);
    child.wait_cancelling();
    let (code, stdout, stderr) = child.finish(true);
    assert_eq!(code, 130, "the cancelled class · stderr:\n{stderr}");
    assert_eq!(
        count(&stdout, "\"kind\":\"workflow_cancelled\""),
        1,
        "one cancelled terminal:\n{stdout}"
    );
    assert_eq!(
        count(&stdout, "\"kind\":\"workflow_completed\""),
        0,
        "never completed:\n{stdout}"
    );
    let b_completed = stdout
        .lines()
        .any(|l| l.contains("\"kind\":\"task_completed\"") && l.contains("\"value\":\"b\""));
    assert!(
        b_completed,
        "in-flight work completes and is counted:\n{stdout}"
    );
    let c_cancelled = stdout
        .lines()
        .any(|l| l.contains("\"kind\":\"task_cancelled\"") && l.contains("\"value\":\"c\""));
    assert!(
        c_cancelled,
        "the unstarted task settles as cancelled:\n{stdout}"
    );
    let settled = stdout
        .lines()
        .find(|l| l.contains("\"kind\":\"run_settled\""))
        .expect("the settlement frame");
    assert!(
        settled.contains("\"status\":\"cancelled\""),
        "the settlement says cancelled: {settled}"
    );
    assert!(stderr.contains("cancelling"), "the door says so:\n{stderr}");
    let ls = rig
        .command(&["trace", "ls"])
        .output()
        .expect("trace ls runs");
    let ls = String::from_utf8_lossy(&ls.stdout);
    assert!(
        ls.contains("cancelled"),
        "trace ls names the cancellation:\n{ls}"
    );
    let trace = std::fs::read_dir(rig.root.join("work").join(".nika").join("traces"))
        .expect("the traces dir")
        .flatten()
        .map(|entry| entry.path())
        .find(|path| path.extension().is_some_and(|ext| ext == "ndjson"))
        .expect("one trace on disk");
    let verify = rig
        .command(&["trace", "verify", trace.to_str().expect("utf8 path")])
        .output()
        .expect("trace verify runs");
    assert!(
        verify.status.success(),
        "the trace seals on the cancelled terminal:\n{}{}",
        String::from_utf8_lossy(&verify.stdout),
        String::from_utf8_lossy(&verify.stderr)
    );
}

/// The journals of the project, each with its frames, in name order.
fn journals(rig: &Rig) -> Vec<(std::path::PathBuf, Vec<serde_json::Value>)> {
    let traces = rig.root.join("work").join(".nika").join("traces");
    let mut paths: Vec<_> = (std::fs::read_dir(traces).into_iter().flatten().flatten())
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "ndjson"))
        .collect();
    paths.sort();
    let frames = |path: &std::path::Path| {
        let text = std::fs::read_to_string(path).expect("a journal");
        // A line still being written is not a frame yet.
        (text.lines())
            .filter_map(|line| serde_json::from_str(line).ok())
            .collect()
    };
    (paths.into_iter())
        .map(|path| {
            let read = frames(&path);
            (path, read)
        })
        .collect()
}

/// The text of `key` on the frame, when it carries it.
fn text<'a>(frame: &'a serde_json::Value, key: &str) -> Option<&'a str> {
    (frame["fields"].as_array()?.iter()).find(|field| field["key"] == key)?["value"].as_str()
}

/// The one frame of `kind` that names `task`.
fn frame<'a>(
    frames: &'a [serde_json::Value],
    kind: &str,
    task: &str,
) -> Option<&'a serde_json::Value> {
    frames
        .iter()
        .find(|frame| frame["kind"] == kind && text(frame, "task") == Some(task))
}

/// The frames of the journal of the workflow `name`.
fn journal_of<'a>(
    all: &'a [(std::path::PathBuf, Vec<serde_json::Value>)],
    name: &str,
) -> &'a (std::path::PathBuf, Vec<serde_json::Value>) {
    let named =
        |frames: &[serde_json::Value]| frames.iter().any(|f| text(f, "workflow") == Some(name));
    (all.iter().find(|(_, frames)| named(frames))).expect("the journal of the workflow")
}

/// Every journal of the project passes `nika trace verify`.
fn every_journal_verifies(rig: &Rig, expected: usize) {
    let all = journals(rig);
    assert_eq!(
        all.len(),
        expected,
        "{:?}",
        all.iter().map(|(p, _)| p).collect::<Vec<_>>()
    );
    for (path, _) in all {
        let verify = rig
            .command(&["trace", "verify", path.to_str().expect("utf8 path")])
            .output()
            .expect("trace verify runs");
        assert!(
            verify.status.success(),
            "{}:\n{}{}",
            path.display(),
            String::from_utf8_lossy(&verify.stdout),
            String::from_utf8_lossy(&verify.stderr)
        );
    }
}

/// A child that either waits for its retry or works, held on the FIFO.
const TWO_KIDS: &str = r#"nika: kid
inputs:
  role: { type: string, required: true }
permits:
  exec: ["cat", "false"]
  fs: { read: ["./gate/**"] }
tasks:
  waits:
    when: "${{ inputs.role == 'waits' }}"
    exec: { command: ["false"] }
    retry: { max_attempts: 3, backoff_ms: 60000, backoff_strategy: fixed, jitter: false, on_codes: [NIKA-EXEC-001] }
  works:
    when: "${{ inputs.role == 'works' }}"
    exec: { command: ["cat", "./gate/release"] }
"#;

/// #2529 · two children run when the signal comes: one waits for its retry, the other is at
/// work. The first ends at once, the second finishes and is counted, and the parent's journal and
/// both of theirs verify.
fn the_working_child_finishes(name: &str, sig: Signal) {
    let rig = Rig::new(name);
    let work = rig.root.join("work");
    std::fs::write(work.join("kid.nika"), TWO_KIDS).expect("child");
    std::fs::write(
        work.join("parent.nika"),
        r#"nika: parent
permits:
  exec: ["cat", "false"]
  fs: { read: ["./gate/**"] }
tasks:
  each:
    for_each: { items: ["waits", "works"], max_parallel: 2 }
    invoke: { workflow: "./kid.nika", args: { role: "${{ item }}" } }
"#,
    )
    .expect("parent");
    let run = ["run", "parent.nika", "--json", "--max-cost-usd", "0.01"];
    let mut child = HeldRun::spawn(rig.command(&run), &work);
    child.signal(sig);
    child.wait_cancelling();
    // The waiting child settles first: whatever it does to its sibling is done by then.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
    let settled = |rig: &Rig| {
        (journals(rig).iter()).any(|(_, frames)| {
            frames.iter().any(|f| f["kind"] == "workflow_cancelled")
                && frame(frames, "task_cancelled", "waits").is_some()
        })
    };
    while !settled(&rig) {
        assert!(
            std::time::Instant::now() < deadline,
            "the waiting child never settled"
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let (code, stdout, stderr) = child.finish(true);
    assert_eq!(code, 130, "{stderr}\n{stdout}");

    let all = journals(&rig);
    let (_, parent) = journal_of(&all, "parent");
    let each = frame(parent, "task_cancelled", "each").expect("the fan-out is cancelled");
    let rows: serde_json::Value =
        serde_json::from_str(text(each, "items").expect("items")).expect("rows");
    let statuses: Vec<_> = (rows.as_array().expect("rows").iter())
        .map(|row| row["status"].as_str().expect("status"))
        .collect();
    assert_eq!(statuses, ["cancelled", "cancelled"], "{rows}");
    assert!(
        (all.iter()).any(|(_, frames)| frame(frames, "task_completed", "works").is_some()),
        "the work at hand finished: {stdout}"
    );
    every_journal_verifies(&rig, 3);
}

#[test]
fn a_ctrl_c_lets_the_child_at_work_finish() {
    the_working_child_finishes("child-int", Signal::SIGINT);
}

#[test]
fn a_sigterm_lets_the_child_at_work_finish() {
    the_working_child_finishes("child-term", Signal::SIGTERM);
}

/// #2529 · a child the stop ended is cancelled, whatever its caller's `on_error:`: no fallback
/// stands in for it, and a resume runs it again. A child whose own task had failed when the
/// stop came keeps that failure, by its name.
#[test]
fn a_stopped_child_is_resumed_and_a_failed_one_keeps_its_failure() {
    let kid = |task: &str| {
        format!(
            "nika: kid\npermits:\n  exec: [\"cat\", \"false\"]\n  fs: {{ read: [\"./gate/**\"] }}\ntasks:\n{task}outputs:\n  said: {{ value: \"${{{{ tasks.held.output }}}}\", type: string }}\n"
        )
    };
    let parent = |on_error: &str| {
        format!(
            "nika: parent\npermits:\n  exec: [\"cat\", \"false\"]\n  fs: {{ read: [\"./gate/**\"] }}\ntasks:\n  call:\n    invoke: {{ workflow: \"./kid.nika\" }}\n{on_error}"
        )
    };
    let run = ["run", "parent.nika", "--json", "--max-cost-usd", "0.01"];
    let stopped = |name: &str, kid: String, parent: String| {
        let rig = Rig::new(name);
        let work = rig.root.join("work");
        std::fs::write(work.join("kid.nika"), kid).expect("child");
        std::fs::write(work.join("parent.nika"), parent).expect("parent");
        let mut child = HeldRun::spawn(rig.command(&run), &work);
        child.signal(Signal::SIGINT);
        child.wait_cancelling();
        let (code, stdout, stderr) = child.finish(true);
        assert_eq!(code, 130, "{stderr}\n{stdout}");
        every_journal_verifies(&rig, 2);
        rig
    };

    let held = "  held:\n    exec: { command: [\"cat\", \"./gate/release\"] }\n  next:\n    after: { held: success }\n    exec: { command: [\"cat\", \"./gate/release\"] }\n";
    let recover = "    on_error: { recover: \"fallback\" }\n";
    let rig = stopped("child-recover", kid(held), parent(recover));
    let all = journals(&rig);
    let (trace, frames) = journal_of(&all, "parent");
    let call = frame(frames, "task_cancelled", "call").expect("the call is cancelled");
    assert!(text(call, "child").is_some(), "{call}");
    assert!(frame(frames, "task_completed", "call").is_none());
    let gate = rig.root.join("work").join("gate").join("release");
    std::fs::remove_file(&gate).expect("the FIFO");
    std::fs::write(&gate, "released\n").expect("a plain file");
    let resumed = |trace: &std::path::Path| {
        let mut resume = run.to_vec();
        resume.extend(["--resume", trace.to_str().expect("utf8 path")]);
        let again = rig.command(&resume).output().expect("the resume runs");
        let said = String::from_utf8_lossy(&again.stdout).into_owned();
        let stderr = String::from_utf8_lossy(&again.stderr).into_owned();
        assert!(again.status.success(), "{said}{stderr}");
        (said, stderr)
    };
    let (said, stderr) = resumed(trace);
    assert_eq!(count(&said, "\"kind\":\"task_cache_hit\""), 0, "{said}");
    assert!(
        said.contains("released") && !said.contains("fallback"),
        "{said}"
    );
    // The child starts over, and the resume names it before it runs.
    let line = "nika run: --resume: call runs ./kid.nika again from its first task, the finished \
                ones included: what they did happens again";
    assert_eq!(count(&stderr, line), 1, "{stderr}");
    // Once the child has completed, a resume serves its call and says nothing of it.
    let all = journals(&rig);
    let done = |(_, frames): &&(_, Vec<_>)| frame(frames, "task_completed", "call").is_some();
    let (trace, _) = all.iter().find(done).expect("the journal of the resume");
    let (said, stderr) = resumed(trace);
    assert_eq!(count(&said, "\"kind\":\"task_cache_hit\""), 1, "{said}");
    assert!(!stderr.contains("again from its first task"), "{stderr}");

    let failed = "  bad:\n    exec: { command: [\"false\"] }\n  held:\n    after: { bad: failure }\n    exec: { command: [\"cat\", \"./gate/release\"] }\n";
    let rig = stopped("child-failed", kid(failed), parent(""));
    let all = journals(&rig);
    let (_, frames) = journal_of(&all, "parent");
    let call = frame(frames, "task_failed", "call").expect("the call failed");
    let outcome = text(call, "outcome").expect("the outcome");
    for said in ["NIKA-EXEC-001", "task `bad`"] {
        assert!(outcome.contains(said), "{said}: {call}");
    }
}

#[test]
fn a_first_ctrl_c_cancels_at_the_wave_boundary_with_a_sealed_terminal() {
    cancels_at_the_boundary("int", Signal::SIGINT);
}

#[test]
fn a_sigterm_cancels_like_the_first_ctrl_c() {
    cancels_at_the_boundary("term", Signal::SIGTERM);
}

#[test]
fn a_second_ctrl_c_aborts_mid_flight_and_says_so() {
    let rig = Rig::new("abort");
    let mut child = rig.spawn_run();
    child.signal(Signal::SIGINT);
    child.wait_cancelling();
    child.signal(Signal::SIGINT);
    let (code, stdout, stderr) = child.finish(false);
    assert_eq!(code, 130, "the cancelled class · stderr:\n{stderr}");
    assert_eq!(
        count(&stdout, "\"kind\":\"workflow_cancelled\""),
        0,
        "the run was cut before its terminal:\n{stdout}"
    );
    assert!(
        stderr.contains("cancelling"),
        "the first signal spoke:\n{stderr}"
    );
    assert!(
        stderr.contains("aborted"),
        "the second signal spoke:\n{stderr}"
    );
}

// This is a synthetic regression fixture, not a qualification corpus case.
const WRITE_WORKFLOW: &str = r#"
nika: cancelled-write-checkpoint
permits:
  tools: ["nika:write"]
  exec: ["cat"]
  fs: { read: ["./gate/**"], write: ["a.txt", "b.txt"] }
tasks:
  write_a:
    invoke: { tool: "nika:write", args: { path: "a.txt", content: "A\n" } }
  b:
    after: { write_a: success }
    exec: { command: ["cat", "./gate/release"] }
  write_b:
    after: { b: success }
    invoke: { tool: "nika:write", args: { path: "b.txt", content: "A\n" } }
"#;

#[test]
fn a_cancelled_run_retains_its_confirmed_write_for_resume() {
    use std::os::unix::fs::MetadataExt as _;
    let dir = tempfile::tempdir().expect("fixture directory");
    let work = dir.path().join("work");
    let home = dir.path().join("home");
    std::fs::create_dir(&work).expect("work");
    std::fs::create_dir(&home).expect("home");
    std::fs::write(work.join("nika.yaml"), "nika: cancellation-fixture\n").expect("project");
    std::fs::write(work.join("wait.nika"), WRITE_WORKFLOW).expect("workflow");
    let mut command = Command::new(env!("CARGO_BIN_EXE_nika"));
    command
        .args([
            "run",
            "wait.nika",
            "--json",
            "--access",
            "local",
            "--max-cost-usd",
            "0",
        ])
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", &home)
        .env("NIKA_KEYCHAIN", "off")
        .current_dir(&work);
    // Returning proves the downstream cat opened its FIFO: write_a is already
    // complete and write_b cannot start until the acknowledged cancel is set.
    let mut child = HeldRun::spawn(command, &work);
    let first = work.join("a.txt");
    assert_eq!(std::fs::read(&first).expect("confirmed write"), b"A\n");
    let before = std::fs::metadata(&first).expect("first identity");
    assert!(!work.join("b.txt").exists());
    child.signal(Signal::SIGINT);
    child.wait_cancelling();
    let (code, stdout, stderr) = child.finish(true);
    assert_eq!(code, 130, "{stderr}\n{stdout}");
    let frames: Vec<serde_json::Value> = stdout
        .lines()
        .map(|line| serde_json::from_str(line).expect("native event"))
        .collect();
    let settlements: Vec<_> = frames
        .iter()
        .filter(|e| e["kind"] == "run_settled")
        .collect();
    assert_eq!(settlements.len(), 1);
    assert_eq!(settlements[0]["status"], "cancelled");
    assert_eq!(settlements[0]["tasks"]["ok"], 2);
    assert_eq!(settlements[0]["tasks"]["cancelled"], 1);
    assert_eq!(
        std::fs::read(&first).expect("confirmed effect survives teardown"),
        b"A\n"
    );
    let after = std::fs::metadata(&first).expect("retained identity");
    assert_eq!((before.dev(), before.ino()), (after.dev(), after.ino()));
    assert_eq!(
        (before.mtime(), before.mtime_nsec()),
        (after.mtime(), after.mtime_nsec())
    );
    assert_eq!(
        (before.ctime(), before.ctime_nsec()),
        (after.ctime(), after.ctime_nsec())
    );
    assert!(
        !work.join("b.txt").exists(),
        "the unstarted writer stays unstarted"
    );
    assert!(
        !work.join(".nika/quarantine").exists(),
        "cancellation is not failed-run debt"
    );
}
