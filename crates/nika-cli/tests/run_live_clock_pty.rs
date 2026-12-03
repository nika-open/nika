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
//! and draws the task the runtime dispatched first with its own timer.
//! Once the operator presses Ctrl-C the clock stops redrawing, so the
//! listener's cancel notice stays on screen.

use std::time::Duration;

use expectrl::process::unix::{PtyStream, Signal, UnixProcess, WaitStatus};
use expectrl::session::{OsSession, Session};
use expectrl::stream::log::LogStream;
use expectrl::{Eof, Expect, Regex};

#[path = "support/hostless.rs"]
mod hostless;

type LoggedSession = Session<UnixProcess, LogStream<PtyStream, std::io::Stderr>>;

/// `slow` and `quick` dispatch together; `slow` comes first in plan
/// order, so its frames are the ones the stream waits for four seconds.
const SLOW: &str = "nika: live-clock\npermits:\n  tools: [\"nika:wait\", \"nika:jq\"]\ntasks:\n  slow:\n    invoke: { tool: \"nika:wait\", args: { duration: \"4s\" } }\n  quick:\n    invoke: { tool: \"nika:jq\", args: { input: 1, expression: \".\" } }\n";

/// `slow` waits alone for six seconds and `next` waits for it: a cancel
/// asked meanwhile lets `slow` settle and cancels `next` unstarted. Asked
/// at a readout under 4 s, it leaves `slow` more than 2 s to run, so no
/// event redraws the frame in the 1.2 s the test watches.
const CANCELLED: &str = "nika: live-clock-cancel\npermits:\n  tools: [\"nika:wait\", \"nika:jq\"]\ntasks:\n  slow:\n    invoke: { tool: \"nika:wait\", args: { duration: \"6s\" } }\n  next:\n    after: { slow: success }\n    invoke: { tool: \"nika:jq\", args: { input: 1, expression: \".\" } }\n";

/// How often the live view redraws on its own, pinned per test whatever
/// the runner's environment says.
#[derive(Clone, Copy)]
enum Motion {
    /// `NIKA_REDUCED_MOTION=1`: the clock redraws once a second.
    Reduced,
    /// The spinner turns: the clock redraws ten times a second.
    Animated,
}

fn spawn_run(dir: &std::path::Path, fixture: &str, motion: Motion) -> LoggedSession {
    std::fs::write(dir.join("live.nika"), fixture).expect("fixture written");
    let home = dir.join("home");
    std::fs::create_dir(&home).expect("isolated home");
    let mut cmd = hostless::command(env!("CARGO_BIN_EXE_nika"));
    cmd.args(["run", "live.nika", "--no-gc"]).current_dir(dir);
    cmd.env_remove("CLICOLOR")
        .env_remove("CLICOLOR_FORCE")
        .env_remove("FORCE_COLOR");
    cmd.env("TERM", "xterm-256color");
    cmd.env("NO_COLOR", "1");
    cmd.env("HOME", home);
    match motion {
        Motion::Reduced => {
            cmd.env("NIKA_REDUCED_MOTION", "1");
        }
        Motion::Animated => {
            cmd.env_remove("NIKA_REDUCED_MOTION");
        }
    }
    let session = OsSession::spawn(cmd).expect("pty spawn");
    let mut session = expectrl::session::log(session, std::io::stderr()).expect("log tee");
    session.set_expect_timeout(Some(Duration::from_secs(30)));
    session
}

fn tempdir() -> tempfile::TempDir {
    tempfile::Builder::new()
        .prefix("nika-live-clock-pty-")
        .tempdir()
        .expect("tmp dir")
}

/// Whether `line` shows a timer in seconds (`N.Ns`), the clock's format from one second on.
fn shows_seconds(line: &str) -> bool {
    line.as_bytes()
        .windows(4)
        .any(|w| matches!(w, [a, b'.', c, b's'] if a.is_ascii_digit() && c.is_ascii_digit()))
}

#[test]
fn the_live_view_keeps_time_while_a_task_runs() {
    let dir = tempdir();
    let mut p = spawn_run(dir.path(), SLOW, Motion::Reduced);
    let mut seen = Vec::new();

    // The run lasts at least 4 s, so a readout between 1 and 3 s can only
    // be painted while `slow` still runs, by the clock, never by a settle.
    let caps = p
        .expect(Regex(r"slow[^\r\n]*[1-3]\.[0-9]s"))
        .expect("the running task wears its own timer before it settles");
    seen.extend_from_slice(caps.as_bytes());
    let caps = p
        .expect(Regex(r"elapsed [1-3]\.[0-9]s"))
        .expect("the elapsed readout moves before the task settles");
    seen.extend_from_slice(caps.as_bytes());

    // `quick` may be done long before `slow` settles, its frames held
    // behind it: the clock never draws it running. Until `slow` settles
    // its row has no time of its own (its frames come after `slow`'s), so
    // a seconds timer on it there could only be the clock's.
    let transcript = String::from_utf8_lossy(&seen);
    let timed: Vec<&str> = transcript
        .lines()
        .filter(|line| line.contains("quick") && shows_seconds(line))
        .collect();
    assert!(timed.is_empty(), "quick never wears the clock: {timed:?}");

    p.expect("2/2 done").expect("the run settles");
    p.expect(Eof).expect("the run ends");
    match p.get_process_mut().wait().expect("wait") {
        WaitStatus::Exited(_, code) => assert_eq!(code, 0, "the run completes"),
        other => panic!("process did not exit cleanly: {other:?}"),
    }
}

#[test]
fn a_cancel_keeps_its_notice_on_screen() {
    let dir = tempdir();
    let mut p = spawn_run(dir.path(), CANCELLED, Motion::Animated);
    p.expect(Regex(r"elapsed [1-3]\.[0-9]s"))
        .expect("the clock runs while `slow` waits");
    p.get_process_mut()
        .kill(Signal::SIGINT)
        .expect("the operator's Ctrl-C");
    p.expect("unstarted tasks are cancelled · Ctrl-C again to abort")
        .expect("the listener's notice");

    // The listener prints below the frame; a timer redraw climbs the
    // frame's own height from one line lower and clears the notice. Ten
    // redraws a second used to erase it within 100 ms. `slow` still waits
    // for more than 2 s, so nothing may redraw the frame for at least 1 s.
    p.set_expect_timeout(Some(Duration::from_millis(1_200)));
    let redraw = p.expect("\x1b[?2026h");
    assert!(
        matches!(redraw, Err(expectrl::Error::ExpectTimeout)),
        "a timer redraw cleared the notice: {redraw:?}"
    );
    p.set_expect_timeout(Some(Duration::from_secs(30)));

    // `slow` settles and its event redraws the frame, which now ends on
    // the cancelling line until the run's own cancelled card.
    p.expect("cancelling · Ctrl-C again to abort")
        .expect("the frame says the run is cancelling");
    p.expect(Eof).expect("the run ends");
    match p.get_process_mut().wait().expect("wait") {
        WaitStatus::Exited(_, code) => assert_eq!(code, 130, "the cancelled class"),
        other => panic!("process did not exit cleanly: {other:?}"),
    }
}
