// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
#![cfg(unix)]
#![allow(clippy::expect_used, clippy::panic)]
// Same carve-out as ask_pty: the live run view is TTY-gated by
// construction, so only a real pseudo-terminal reaches it.
#![allow(clippy::disallowed_types)]

//! PTY e2e — the live run view keeps time while a task runs (#2010).
//! A task's frames reach the view only when it settles, so a 4 s
//! `nika:wait` used to leave the screen at `elapsed 0.0s` with the task
//! drawn pending until the very end. The live clock moves the readout
//! and draws the task certainly running with its own timer.

use std::time::Duration;

use expectrl::process::unix::{PtyStream, UnixProcess, WaitStatus};
use expectrl::session::{OsSession, Session};
use expectrl::stream::log::LogStream;
use expectrl::{Eof, Expect, Regex};

#[path = "support/hostless.rs"]
mod hostless;

type LoggedSession = Session<UnixProcess, LogStream<PtyStream, std::io::Stderr>>;

/// `slow` and `quick` dispatch together; `slow` settles first in plan
/// order, so it is the task certainly running for four seconds.
const SLOW: &str = "nika: live-clock\npermits:\n  tools: [\"nika:wait\", \"nika:jq\"]\ntasks:\n  slow:\n    invoke: { tool: \"nika:wait\", args: { duration: \"4s\" } }\n  quick:\n    invoke: { tool: \"nika:jq\", args: { input: 1, expression: \".\" } }\n";

fn spawn_run(dir: &std::path::Path) -> LoggedSession {
    std::fs::write(dir.join("slow.nika"), SLOW).expect("fixture written");
    let home = dir.join("home");
    std::fs::create_dir(&home).expect("isolated home");
    let mut cmd = hostless::command(env!("CARGO_BIN_EXE_nika"));
    cmd.args(["run", "slow.nika", "--no-gc"]).current_dir(dir);
    cmd.env_remove("CLICOLOR")
        .env_remove("CLICOLOR_FORCE")
        .env_remove("FORCE_COLOR");
    cmd.env("TERM", "xterm-256color");
    cmd.env("NO_COLOR", "1");
    cmd.env("HOME", home);
    let session = OsSession::spawn(cmd).expect("pty spawn");
    let mut session = expectrl::session::log(session, std::io::stderr()).expect("log tee");
    session.set_expect_timeout(Some(Duration::from_secs(30)));
    session
}

#[test]
fn the_live_view_keeps_time_while_a_task_runs() {
    let dir = tempfile::Builder::new()
        .prefix("nika-live-clock-pty-")
        .tempdir()
        .expect("tmp dir");
    let mut p = spawn_run(dir.path());

    // The run lasts at least 4 s, so a readout between 1 and 3 s can only
    // be painted while `slow` still runs, by the clock, never by a settle.
    p.expect(Regex(r"slow[^\r\n]*[1-3]\.[0-9]s"))
        .expect("the running task wears its own timer before it settles");
    p.expect(Regex(r"elapsed [1-3]\.[0-9]s"))
        .expect("the elapsed readout moves before the task settles");
    p.expect("2/2 done").expect("the run settles");
    p.expect(Eof).expect("the run ends");
    match p.get_process_mut().wait().expect("wait") {
        WaitStatus::Exited(_, code) => assert_eq!(code, 0, "the run completes"),
        other => panic!("process did not exit cleanly: {other:?}"),
    }
}
