// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
#![cfg(unix)]
#![allow(clippy::expect_used, clippy::panic)]
// Driving the real binary on a pseudo-terminal is this suite's whole job: the grant and the
// gate's ask are both terminal-gated.
#![allow(clippy::disallowed_types)]

//! A standing consent end to end, on the real binary and a real pseudo-terminal: a run whose
//! gate a person answers yes at the terminal, a grant the person keeps by typing `keep`, the
//! record listed, a second grant on the same gate replacing the first, and a revocation.
//! Everything lives in a scratch folder: its own HOME, its own run key in files, no keychain,
//! no agent-host marker.

use std::path::{Path, PathBuf};
use std::time::Duration;

use expectrl::process::unix::{PtyStream, UnixProcess, WaitStatus};
use expectrl::session::{OsSession, Session};
use expectrl::stream::log::LogStream;
use expectrl::{Eof, Expect, Regex};

#[path = "support/hostless.rs"]
mod hostless;

type LoggedSession = Session<UnixProcess, LogStream<PtyStream, std::io::Stderr>>;

const SHIP: &str = "nika: ship\npermits:\n  fs: { read: [\"./data/**\"] }\n  tools: [\"nika:prompt\"]\ntasks:\n  ask:\n    invoke:\n      tool: \"nika:prompt\"\n      args: { mode: confirm, message: \"ship it?\" }\n";

/// A scratch project with its own HOME and run key, the workflow and one file in its reach.
struct Scratch {
    _dir: tempfile::TempDir,
    root: PathBuf,
}

impl Scratch {
    fn new() -> Self {
        let dir = tempfile::Builder::new()
            .prefix("nika-consent-pty-")
            .tempdir()
            .expect("tmp dir");
        let root = dir.path().canonicalize().expect("canonical root");
        for folder in ["home", "keys", "data"] {
            std::fs::create_dir(root.join(folder)).expect("folder");
        }
        std::fs::write(root.join("data/notes.txt"), b"alpha\n").expect("notes");
        std::fs::write(root.join("ship.nika"), SHIP).expect("workflow");
        let scratch = Self { _dir: dir, root };
        let init = scratch
            .command(&["key", "init"])
            .status()
            .expect("key init");
        assert!(init.success(), "a scratch run key");
        scratch
    }

    /// The environment every process of the scenario runs in.
    fn env(&self, cmd: &mut std::process::Command) {
        cmd.current_dir(&self.root)
            .env("HOME", self.root.join("home"))
            .env("NIKA_KEYCHAIN", "off")
            .env("NIKA_RUN_KEY_FILE", self.root.join("keys/run.key"))
            .env("NIKA_RUN_PUB_FILE", self.root.join("keys/run.pub"))
            .env("NIKA_OPERATOR", "tester")
            .env("NO_COLOR", "1")
            .env("TERM", "xterm-256color")
            .env_remove("NIKA_NO_TRACE_FILE");
        for marker in nika_cli_host::agent_host::AGENT_HOST_MARKERS {
            cmd.env_remove(marker);
        }
    }

    fn command(&self, args: &[&str]) -> std::process::Command {
        let mut cmd = hostless::command(env!("CARGO_BIN_EXE_nika"));
        cmd.args(args);
        self.env(&mut cmd);
        cmd
    }

    fn pty(&self, args: &[&str]) -> LoggedSession {
        let cmd = self.command(args);
        let session = OsSession::spawn(cmd).expect("pty spawn");
        let mut session = expectrl::session::log(session, std::io::stderr()).expect("log tee");
        session.set_expect_timeout(Some(Duration::from_secs(60)));
        session
    }

    /// Run the workflow and answer its gate yes at the terminal; the trace of the leg that
    /// completed.
    fn run_answered(&self) -> PathBuf {
        let before = self.traces();
        let mut p = self.pty(&["run", "ship.nika", "--no-gc", "--max-cost-usd", "1"]);
        p.expect("[y/N]").expect("the gate asks");
        p.send_line("y").expect("the person answers");
        p.expect(Eof).expect("the run ends");
        assert_eq!(exit_code(&mut p), 0, "the answered run completes");
        (self.traces().into_iter())
            .filter(|trace| !before.contains(trace))
            .find(|trace| {
                std::fs::read_to_string(trace).is_ok_and(|body| body.contains("workflow_completed"))
            })
            .expect("the completed leg's trace")
    }

    fn traces(&self) -> Vec<PathBuf> {
        let folder = self.root.join(".nika/traces");
        let Ok(entries) = std::fs::read_dir(folder) else {
            return Vec::new();
        };
        (entries.filter_map(Result::ok))
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|x| x == "ndjson"))
            .collect()
    }

    /// Grant the gate from `trace`, typing `keep`; the record's id.
    fn grant(&self, trace: &Path) -> String {
        let trace = trace.to_string_lossy().into_owned();
        let mut p = self.pty(&["consent", "grant", "--from", &trace, "--gate", "ask"]);
        p.expect("it asked: ship it?")
            .expect("the card shows the question");
        p.expect("type `keep`").expect("the card asks for the word");
        p.send_line("keep").expect("the person keeps it");
        let kept = p.expect(Regex("record ([0-9a-f]{64})")).expect("kept");
        let id = String::from_utf8_lossy(kept.get(1).expect("the id")).into_owned();
        p.expect(Eof).expect("the grant ends");
        assert_eq!(exit_code(&mut p), 0, "kept");
        id
    }

    fn list(&self) -> String {
        let out = self.command(&["consent", "list"]).output().expect("list");
        assert!(out.status.success());
        String::from_utf8(out.stdout).expect("utf-8")
    }
}

fn exit_code(session: &mut LoggedSession) -> i32 {
    match session.get_process_mut().wait().expect("wait") {
        WaitStatus::Exited(_, code) => code,
        other => panic!("process did not exit cleanly: {other:?}"),
    }
}

#[test]
fn a_standing_consent_is_kept_listed_replaced_and_revoked() {
    let scratch = Scratch::new();
    // Two runs a person answered, before any record lets the gate through.
    let (one, two) = (scratch.run_answered(), scratch.run_answered());
    let first = scratch.grant(&one);
    let listed = scratch.list();
    let lines: Vec<&str> = listed
        .lines()
        .filter(|line| line.contains(" · gate "))
        .collect();
    assert_eq!(lines.len(), 1, "{listed}");
    let line = lines[0];
    assert!(line.starts_with(&first), "{line}");
    for part in [
        "ship.nika",
        "gate `ask`",
        "by tester",
        "sends out",
        "expires 20",
        "· live",
    ] {
        assert!(line.contains(part), "{part:?} in {line}");
    }

    let second = scratch.grant(&two);
    assert_ne!(second, first);
    let listed = scratch.list();
    assert!(listed.contains(&second), "{listed}");
    assert!(
        !listed.contains(&first),
        "the second grant replaced the first:\n{listed}"
    );

    let out = scratch
        .command(&["consent", "revoke", &second])
        .output()
        .expect("revoke");
    assert!(out.status.success());
    assert!(String::from_utf8_lossy(&out.stdout).contains(&format!("revoked · record {second}")));
    assert!(scratch.list().contains("no standing consent record"));
}

/// A run of the workflow with no terminal, and what its journal holds.
fn unattended(scratch: &Scratch, args: &[&str], marker: Option<&str>) -> (Option<i32>, String) {
    let before = scratch.traces();
    let mut run = scratch.command(&["run", "ship.nika", "--no-gc"]);
    run.args(args).stdin(std::process::Stdio::null());
    if let Some(marker) = marker {
        run.env(marker, "1");
    }
    let out = run.output().expect("run");
    let journal = (scratch.traces().into_iter())
        .find(|trace| !before.contains(trace))
        .map(|trace| std::fs::read_to_string(trace).expect("journal"))
        .expect("a journal");
    (out.status.code(), journal)
}

/// A later run of the unchanged workflow passes the gate on the kept yes, with nobody at the
/// terminal, under the record's ceiling; a refusal wins, and an agent host, a
/// changed file and a revocation each leave the gate to a person.
#[test]
fn a_kept_yes_lets_later_runs_of_the_unchanged_workflow_through() {
    const PAUSED: Option<i32> = Some(4);
    let scratch = Scratch::new();
    let asked = unattended(&scratch, &[], None);
    assert_eq!(asked.0, PAUSED, "no record: the gate asks");
    let id = scratch.grant(&scratch.run_answered());

    let (code, journal) = unattended(&scratch, &["--max-cost-usd", "5"], None);
    assert_eq!(code, Some(0), "{journal}");
    assert_eq!(journal.matches("\"consent_reused\"").count(), 1);
    assert!(journal.contains(&id), "the journal names the record");
    assert!(
        journal.contains("max_cost_usd\\\":1.0"),
        "the record's ceiling, below the one given: {journal}"
    );
    assert!(
        !journal.contains("reads_matched"),
        "no record from this run"
    );

    let (code, journal) = unattended(&scratch, &["--answer", "ask=false"], None);
    assert_eq!(code, Some(0), "a refusal settles the gate false");
    assert!(!journal.contains("consent_reused"), "a refusal wins");

    let (code, journal) = unattended(&scratch, &[], Some("CLAUDECODE"));
    assert_eq!(code, PAUSED, "an agent host started it");
    assert!(!journal.contains("consent_reused"));

    let notes = scratch.root.join("data/notes.txt");
    std::fs::write(&notes, b"beta\n").expect("notes");
    assert_eq!(unattended(&scratch, &[], None).0, PAUSED, "a file changed");
    std::fs::write(&notes, b"alpha\n").expect("notes");
    assert_eq!(unattended(&scratch, &[], None).0, Some(0), "as it was");

    let revoked = scratch.command(&["consent", "revoke", &id]).status();
    assert!(revoked.expect("revoke").success());
    assert_eq!(unattended(&scratch, &[], None).0, PAUSED, "revoked");
}

/// Everything a finished command said, on either stream.
fn said(out: &std::process::Output) -> String {
    let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(&out.stderr));
    text
}

/// Whether `folder` holds nothing at all.
fn empty(folder: &Path) -> bool {
    std::fs::read_dir(folder).expect("folder").next().is_none()
}

/// No terminal, or an agent host on one: the grant is refused before it reads or makes
/// anything; `list` and `revoke` on a home with no record make nothing either.
#[test]
fn a_grant_without_a_person_is_refused_and_nothing_is_made() {
    let scratch = Scratch::new();
    let fresh = scratch.root.join("fresh-home");
    std::fs::create_dir(&fresh).expect("fresh home");
    let grant = ["consent", "grant", "--from", "t.ndjson", "--gate", "ask"];

    let mut piped = scratch.command(&grant);
    piped.env("HOME", &fresh).stdin(std::process::Stdio::null());
    let out = piped.output().expect("grant");
    assert_eq!(out.status.code(), Some(2), "no terminal");
    assert!(said(&out).contains("only at a terminal"));
    assert!(empty(&fresh));

    let mut marked = scratch.command(&grant);
    marked.env("HOME", &fresh).env("GEMINI_CLI", "1");
    let session = OsSession::spawn(marked).expect("pty spawn");
    let mut p = expectrl::session::log(session, std::io::stderr()).expect("log tee");
    p.set_expect_timeout(Some(Duration::from_secs(30)));
    p.expect("agent host").expect("refused on the marker");
    p.expect(Eof).expect("ends");
    assert_eq!(exit_code(&mut p), 2, "an agent host");
    assert!(empty(&fresh));

    let mut list = scratch.command(&["consent", "list"]);
    list.env("HOME", &fresh);
    let out = list.output().expect("list");
    assert!(out.status.success());
    assert!(String::from_utf8_lossy(&out.stdout).contains("no standing consent record"));
    assert!(empty(&fresh), "list made nothing");
    let mut revoke = scratch.command(&["consent", "revoke", "abc"]);
    revoke.env("HOME", &fresh);
    let out = revoke.output().expect("revoke");
    assert_eq!(out.status.code(), Some(2));
    assert!(said(&out).contains("no record abc"));
    assert!(empty(&fresh), "revoke made nothing");
}
