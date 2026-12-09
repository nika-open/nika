// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
#![cfg(unix)]
#![allow(clippy::expect_used, clippy::panic)]
// Driving the real binary on a pseudo-terminal is this suite's whole job: the grant and the
// gate's ask are both terminal-gated.
#![allow(clippy::disallowed_types)]

//! A standing consent end to end, on the real binary and a real pseudo-terminal: a run whose
//! gate a person answers yes at the terminal, a grant the person keeps by typing `w`, the
//! record listed, a second grant on the same gate replacing the first, and a revocation.
//! Everything lives in a scratch folder: its own HOME, its own run key in files, no keychain,
//! no agent-host marker.

use std::path::Path;
use std::time::Duration;

use expectrl::session::OsSession;
use expectrl::{Eof, Expect};

#[path = "support/consent_scratch.rs"]
mod consent_scratch;

use consent_scratch::{Scratch, exit_code};

const SHIP: &str = "nika: ship\npermits:\n  fs: { read: [\"./data/**\"] }\n  tools: [\"nika:prompt\"]\ntasks:\n  ask:\n    invoke:\n      tool: \"nika:prompt\"\n      args: { mode: confirm, message: \"ship it?\" }\n";

/// The gated workflow in its scratch project.
fn ship() -> Scratch {
    Scratch::new(("ship.nika", SHIP), "ask", &[])
}

/// What `nika consent list` says.
fn list(scratch: &Scratch) -> String {
    let out = scratch
        .command(&["consent", "list"])
        .output()
        .expect("list");
    assert!(out.status.success());
    String::from_utf8(out.stdout).expect("utf-8")
}

#[test]
fn a_standing_consent_is_kept_listed_replaced_and_revoked() {
    let scratch = ship();
    // Two runs a person answered, before any record lets the gate through.
    let (one, two) = (scratch.run_answered(), scratch.run_answered());
    let first = scratch.grant(&one, &[]);
    let listed = list(&scratch);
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
        "agents: no",
        "· live",
    ] {
        assert!(line.contains(part), "{part:?} in {line}");
    }

    let second = scratch.grant(&two, &[]);
    assert_ne!(second, first);
    let listed = list(&scratch);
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
    assert!(list(&scratch).contains("no standing consent record"));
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
    let scratch = ship();
    let asked = unattended(&scratch, &[], None);
    assert_eq!(asked.0, PAUSED, "no record: the gate asks");
    let id = scratch.grant(&scratch.run_answered(), &[]);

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

/// The question a completed run asks at its end keeps the yes typed at its gate, as the grant
/// command does: a later run with nobody at the terminal passes on it.
#[test]
fn a_yes_kept_at_the_end_of_the_run_lets_later_runs_through() {
    let scratch = ship();
    let (_, said) = scratch.run_choosing("w");
    let kept = said
        .split("kept · record ")
        .nth(1)
        .expect("kept at the end of the run");
    let id: String = kept.chars().take_while(char::is_ascii_hexdigit).collect();
    assert_eq!(id.len(), 64, "{said}");
    let listed = list(&scratch);
    assert!(
        listed.contains(&id) && listed.contains("agents: no"),
        "{listed}"
    );
    let (code, journal) = unattended(&scratch, &[], None);
    assert_eq!(code, Some(0), "{journal}");
    assert!(journal.contains(&id), "the journal names the record");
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
    let scratch = ship();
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
