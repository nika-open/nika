// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A project a person keeps a standing consent in, on the real binary and a real
//! pseudo-terminal. Everything lives in a scratch folder: its own HOME, its own run key in
//! files, no keychain, no agent-host marker.

use std::path::{Path, PathBuf};
use std::time::Duration;

use expectrl::process::unix::{PtyStream, UnixProcess, WaitStatus};
use expectrl::session::{OsSession, Session};
use expectrl::stream::log::LogStream;
use expectrl::{Eof, Expect, Regex};

#[path = "hostless.rs"]
mod hostless;

pub(crate) type LoggedSession = Session<UnixProcess, LogStream<PtyStream, std::io::Stderr>>;

/// A scratch project with its own HOME and run key, the workflow and one file in its reach.
pub(crate) struct Scratch {
    _dir: tempfile::TempDir,
    pub(crate) root: PathBuf,
    /// The workflow, its gate and the flags every run of it takes.
    file: &'static str,
    gate: &'static str,
    flags: &'static [&'static str],
}

impl Scratch {
    /// A project holding `workflow` at `file`, whose confirm gate is `gate`; every run the
    /// person answers takes `flags`.
    pub(crate) fn new(
        (file, workflow): (&'static str, &str),
        gate: &'static str,
        flags: &'static [&'static str],
    ) -> Self {
        let dir = tempfile::Builder::new()
            .prefix("nika-consent-pty-")
            .tempdir()
            .expect("tmp dir");
        let root = dir.path().canonicalize().expect("canonical root");
        for folder in ["home", "keys", "data"] {
            std::fs::create_dir(root.join(folder)).expect("folder");
        }
        std::fs::write(root.join("data/notes.txt"), b"alpha\n").expect("notes");
        std::fs::write(root.join(file), workflow).expect("workflow");
        let scratch = Self {
            _dir: dir,
            root,
            file,
            gate,
            flags,
        };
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

    pub(crate) fn command(&self, args: &[&str]) -> std::process::Command {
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

    /// Run the workflow and answer its gate yes at the terminal, then keep nothing at the
    /// question the run asks at its end; the trace of the leg that completed.
    pub(crate) fn run_answered(&self) -> PathBuf {
        let (trace, said) = self.run_choosing("");
        assert!(said.contains("nothing kept"), "{said}");
        trace
    }

    /// Run the workflow, answer its gate yes at the terminal, and type `choice` at the card the
    /// run shows at its end (`w`, `k`, or nothing); the trace of the leg that completed, and
    /// what the run said after the choice.
    pub(crate) fn run_choosing(&self, choice: &str) -> (PathBuf, String) {
        let before = self.traces();
        let mut args = vec!["run", self.file, "--no-gc", "--max-cost-usd", "1"];
        args.extend(self.flags);
        let mut p = self.pty(&args);
        p.expect("[y/N]").expect("the gate asks");
        p.send_line("y").expect("the person answers");
        p.expect("keep this yes for later runs of the unchanged workflow?")
            .expect("the completed run asks to keep the yes");
        p.expect("Only a person answers this. An AI agent presses Enter.")
            .expect("the card says who answers it");
        p.expect("Enter  do not keep")
            .expect("the card offers the choice");
        p.send_line(choice).expect("the person chooses");
        let ended = p.expect(Eof).expect("the run ends");
        // What came before the end and the end's own match: expectrl keeps the rest there.
        let mut said = String::from_utf8_lossy(ended.before()).into_owned();
        said.push_str(&String::from_utf8_lossy(ended.get(0).unwrap_or_default()));
        assert_eq!(exit_code(&mut p), 0, "the answered run completes");
        let trace = (self.traces().into_iter())
            .filter(|trace| !before.contains(trace))
            .find(|trace| {
                std::fs::read_to_string(trace).is_ok_and(|body| body.contains("workflow_completed"))
            })
            .expect("the completed leg's trace");
        (trace, said)
    }

    pub(crate) fn traces(&self) -> Vec<PathBuf> {
        let folder = self.root.join(".nika/traces");
        let Ok(entries) = std::fs::read_dir(folder) else {
            return Vec::new();
        };
        (entries.filter_map(Result::ok))
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|x| x == "ndjson"))
            .collect()
    }

    /// Grant the gate from `trace` with `flags`, keeping it for the runs the operator starts
    /// (`w`); the record's id.
    pub(crate) fn grant(&self, trace: &Path, flags: &[&str]) -> String {
        self.grant_choosing(trace, flags, "w")
    }

    /// [`Self::grant`], typing `choice` (`w`, or `k` for agents too) after the card.
    pub(crate) fn grant_choosing(&self, trace: &Path, flags: &[&str], choice: &str) -> String {
        let trace = trace.to_string_lossy().into_owned();
        let mut args = vec!["consent", "grant", "--from", &trace, "--gate", self.gate];
        args.extend(flags);
        let mut p = self.pty(&args);
        p.expect("it asked: ").expect("the card shows the question");
        p.expect("Only a person answers this. An AI agent presses Enter.")
            .expect("the card says who answers it");
        p.expect("Enter  do not keep")
            .expect("the card offers the choice");
        p.send_line(choice).expect("the person keeps it");
        let kept = p.expect(Regex("record ([0-9a-f]{64})")).expect("kept");
        let id = String::from_utf8_lossy(kept.get(1).expect("the id")).into_owned();
        p.expect(Eof).expect("the grant ends");
        assert_eq!(exit_code(&mut p), 0, "kept");
        id
    }
}

pub(crate) fn exit_code(session: &mut LoggedSession) -> i32 {
    match session.get_process_mut().wait().expect("wait") {
        WaitStatus::Exited(_, code) => code,
        other => panic!("process did not exit cleanly: {other:?}"),
    }
}
