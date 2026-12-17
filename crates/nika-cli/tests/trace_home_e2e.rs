// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
// This suite executes the real `nika-cli` binary (CARGO_BIN_EXE): its whole
// job is the binary contract, the sanctioned carve-out of bin_smoke.rs.
#![allow(clippy::disallowed_types)]
#![cfg(unix)]

//! #2383 at the REAL binary: a workflow named by an absolute path keeps its
//! trace in its own project, whatever folder the run was started from. The
//! readers of that folder find it there (`trace ls`, `trace verify`), the
//! run's own line names it, its resume lands beside it, and a crashed run's
//! files, left in the folder it was started from, are still settled there.

use std::path::{Path, PathBuf};
use std::process::Output;

#[path = "support/hostless.rs"]
mod hostless;

/// A project with a `nika.yaml` and two workflows under `jobs/`, beside the
/// folder a shell happens to be in.
struct Rig {
    _held: tempfile::TempDir,
    root: PathBuf,
}

const JOB: &str = "nika: job
permits: { tools: [\"nika:jq\"] }
tasks:
  one:
    invoke: { tool: \"nika:jq\", args: { input: 1, expression: \".\" } }
";

const ASK: &str = "nika: ask
permits: { tools: [\"nika:prompt\"] }
tasks:
  gate:
    invoke: { tool: \"nika:prompt\", args: { mode: confirm, message: \"Go on?\" } }
";

impl Rig {
    fn new() -> Self {
        let held = tempfile::tempdir().expect("tempdir");
        // The real path: macOS reaches its temporary folder through a link.
        let root = std::fs::canonicalize(held.path()).expect("real path");
        for dir in ["home", "shell", "project/jobs", "project/.nika/traces"] {
            std::fs::create_dir_all(root.join(dir)).expect("mkdir");
        }
        // Whatever the umask: a project's folders open to their owner alone for writing, as a
        // trace kept elsewhere than where the run started requires.
        for dir in [
            "project",
            "project/jobs",
            "project/.nika",
            "project/.nika/traces",
        ] {
            let mode = std::os::unix::fs::PermissionsExt::from_mode(0o755);
            std::fs::set_permissions(root.join(dir), mode).expect("chmod");
        }
        for (file, text) in [
            ("project/nika.yaml", "nika: project\n"),
            ("project/jobs/job.nika", JOB),
            ("project/jobs/ask.nika", ASK),
        ] {
            std::fs::write(root.join(file), text).expect("write");
        }
        Self { _held: held, root }
    }

    fn at(&self, path: &str) -> PathBuf {
        self.root.join(path)
    }

    /// `nika <args>` started from `cwd`.
    fn nika(&self, cwd: &str, args: &[&str]) -> Output {
        hostless::command(env!("CARGO_BIN_EXE_nika"))
            .args(args)
            .env("HOME", self.at("home"))
            .env("NIKA_KEYCHAIN", "off")
            .env("NIKA_RUN_KEY_FILE", self.at("home/absent.key"))
            .env("NIKA_RUN_PUB_FILE", self.at("home/absent.pub"))
            .current_dir(self.at(cwd))
            .output()
            .expect("the binary runs")
    }
}

fn traces(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir.join(".nika/traces")) else {
        return Vec::new();
    };
    let mut found: Vec<PathBuf> = entries
        .map(|entry| entry.expect("entry").path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "ndjson"))
        .collect();
    found.sort();
    found
}

/// The last line of a `--json` run.
fn settled(out: &Output) -> serde_json::Value {
    let stdout = String::from_utf8_lossy(&out.stdout);
    let last = stdout.lines().last().unwrap_or_default();
    serde_json::from_str(last)
        .unwrap_or_else(|e| panic!("{e}: {stdout}\n{}", String::from_utf8_lossy(&out.stderr)))
}

#[test]
fn an_absolute_path_writes_its_trace_in_its_own_project() {
    let rig = Rig::new();
    let job = rig.at("project/jobs/job.nika");
    let job = job.to_str().expect("utf-8");
    let out = rig.nika("shell", &["run", job, "--json"]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert!(
        !rig.at("shell/.nika/traces").exists(),
        "nothing in the caller's folder"
    );
    let written = traces(&rig.at("project"));
    assert_eq!(written.len(), 1, "{written:?}");
    let envelope = settled(&out);
    assert_eq!(
        envelope["receipt"]["trace_path"],
        written[0].to_str().expect("utf-8")
    );
    assert_eq!(
        envelope["trace_gc"]["dir"],
        rig.at("project/.nika/traces").to_str().expect("utf-8")
    );
    // The project's own readers find it, and the path the run gave works from anywhere.
    let listed = rig.nika("project", &["trace", "ls", "--json"]);
    let name = written[0]
        .file_name()
        .expect("name")
        .to_string_lossy()
        .into_owned();
    let listing = String::from_utf8_lossy(&listed.stdout).into_owned();
    assert!(listing.contains(&name), "{listing}");
    let path = written[0].to_str().expect("utf-8");
    let verified = rig.nika("shell", &["trace", "verify", path]);
    assert_eq!(verified.status.code(), Some(0), "{verified:?}");
    // The close of a run a person watches names the folder, and where its zero-arg verb reads it.
    let watched = rig.nika("shell", &["run", job, "--color", "never"]);
    let shown = String::from_utf8_lossy(&watched.stdout).into_owned();
    let folder = rig.at("project/.nika/traces");
    assert!(
        shown.contains(&format!("wrote {}", folder.display())),
        "{shown}"
    );
    assert!(
        shown.contains("from that project, verify it: nika trace verify"),
        "{shown}"
    );
}

#[test]
fn a_relative_path_and_a_run_from_the_project_keep_their_folder() {
    let rig = Rig::new();
    let job = rig.at("project/jobs/job.nika");
    let relative = rig.nika("shell", &["run", "../project/jobs/job.nika", "--json"]);
    assert_eq!(relative.status.code(), Some(0), "{relative:?}");
    assert_eq!(traces(&rig.at("shell")).len(), 1);
    assert!(traces(&rig.at("project")).is_empty());
    let inside = rig.nika("project", &["run", job.to_str().expect("utf-8"), "--json"]);
    let receipt = settled(&inside)["receipt"]["trace_path"].clone();
    let shown = receipt.as_str().expect("a path").to_owned();
    assert!(
        shown.starts_with(".nika/traces/"),
        "its short name stays: {shown}"
    );
    assert_eq!(traces(&rig.at("project")).len(), 1);
}

#[test]
fn a_paused_run_resumes_beside_its_trace() {
    let rig = Rig::new();
    let ask = rig.at("project/jobs/ask.nika");
    let ask = ask.to_str().expect("utf-8");
    let paused = rig.nika("shell", &["run", ask, "--json"]);
    assert_eq!(paused.status.code(), Some(4), "{paused:?}");
    let first = traces(&rig.at("project"));
    assert_eq!(first.len(), 1, "{first:?}");
    let trace = first[0].to_str().expect("utf-8");
    // The line the run teaches works from the folder it was started from.
    let taught = String::from_utf8_lossy(&paused.stderr).into_owned();
    assert!(taught.contains(&format!("--resume {trace}")), "{taught}");
    let args = [
        "run",
        ask,
        "--json",
        "--resume",
        trace,
        "--answer",
        "gate=true",
    ];
    let resumed = rig.nika("shell", &args);
    assert_eq!(resumed.status.code(), Some(0), "{resumed:?}");
    assert_eq!(
        traces(&rig.at("project")).len(),
        2,
        "the next leg lands beside it"
    );
    assert!(!rig.at("shell/.nika/traces").exists());
}

/// A run killed before its teardown leaves the file it created in the folder it was started from,
/// and its journal in its project: the next run from there still proves it dead and settles it.
#[test]
fn a_crashed_runs_files_settle_though_its_trace_is_elsewhere() {
    const CRASH: &str = "nika: crash
permits:
  tools: [\"nika:write\"]
  fs: { write: [\"report.md\"] }
  exec: [\"sleep\"]
tasks:
  report:
    invoke: { tool: \"nika:write\", args: { path: \"report.md\", content: \"the report\" } }
  wait:
    after: { report: success }
    exec: { command: [\"sleep\", \"20\"] }
";
    let rig = Rig::new();
    let crash = rig.at("project/jobs/crash.nika");
    std::fs::write(&crash, CRASH).expect("workflow");
    let mut child = hostless::command(env!("CARGO_BIN_EXE_nika"))
        .args(["run", crash.to_str().expect("utf-8"), "--json"])
        .env("HOME", rig.at("home"))
        .env("NIKA_KEYCHAIN", "off")
        .current_dir(rig.at("shell"))
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .expect("the binary spawns");
    let reported = || {
        traces(&rig.at("project")).first().is_some_and(|journal| {
            let text = std::fs::read_to_string(journal).unwrap_or_default();
            text.lines().any(|line| {
                line.contains("\"kind\":\"task_completed\"") && line.contains("\"report\"")
            })
        })
    };
    let mut tries = 0;
    while !reported() {
        assert!(tries < 1200, "the report never completed");
        tries += 1;
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    child.kill().expect("SIGKILL");
    let _ = child.wait();
    assert!(
        rig.at("shell/report.md").is_file(),
        "left where the run wrote it"
    );
    let job = rig.at("project/jobs/job.nika");
    let next = rig.nika("shell", &["run", job.to_str().expect("utf-8"), "--json"]);
    let said = String::from_utf8_lossy(&next.stderr).into_owned();
    assert!(
        said.contains("left report.md: moved to .nika/quarantine/"),
        "{said}"
    );
    assert!(!rig.at("shell/report.md").exists());
}
