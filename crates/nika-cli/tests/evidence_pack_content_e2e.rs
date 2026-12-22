// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
#![allow(clippy::expect_used)]
// This suite executes the real `nika` binary: spawning it is its job.
#![allow(clippy::disallowed_types)]

//! The default evidence pack at the binary plane: a run asks a person about an account
//! number, pauses, is resumed with an answer that quotes it, writes a file named after it and
//! fails, so its teardown moves that file aside and its seal covers the move. No file of
//! either pack holds the number, `VERIFY.md` included, and the pack asked for in full keeps
//! the journal as it is.

use std::path::{Path, PathBuf};
use std::process::Output;

use serde_json::Value;

#[path = "support/hostless.rs"]
mod hostless;

/// An account number, made up: no bank holds it.
const IBAN: &str = "GB00TEST12345612345678";

const PAY: &str = r#"nika: pay
inputs:
  iban: { type: string }
permits:
  fs: { write: ["./out/**"] }
  exec: ["false"]
  tools: ["nika:prompt", "nika:write"]
tasks:
  approve:
    invoke:
      tool: "nika:prompt"
      args: { mode: "input", message: "Pay to ${{ inputs.iban }}?" }
  note:
    with: { said: "${{ tasks.approve.output }}" }
    invoke:
      tool: "nika:write"
      args: { path: "./out/${{ inputs.iban }}.md", content: "${{ with.said }}", create_dirs: true }
  close:
    after: { note: success }
    exec: { command: ["false"] }
"#;

/// `nika <args>` in `room`, under its own home, the keychain off.
fn nika(room: &Path, args: &[&str]) -> Output {
    hostless::command(env!("CARGO_BIN_EXE_nika"))
        .current_dir(room)
        .env("HOME", room.join(".home"))
        .env("NIKA_KEYCHAIN", "off")
        .args(args)
        .output()
        .expect("the binary runs")
}

fn said(output: &Output) -> String {
    let (out, err) = (&output.stdout, &output.stderr);
    format!(
        "{}\n{}",
        String::from_utf8_lossy(out),
        String::from_utf8_lossy(err)
    )
}

/// The journals the room holds, the oldest first.
fn journals(room: &Path) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = std::fs::read_dir(room.join(".nika/traces"))
        .expect("traces")
        .map(|entry| entry.expect("an entry").path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "ndjson"))
        .collect();
    found.sort_by_key(|path| {
        let held = std::fs::metadata(path).expect("a journal");
        held.modified().expect("a time")
    });
    found
}

/// The lines of the pack of `journal`, each with its file's name, that hold the number.
fn shown(room: &Path, journal: &Path, out: &str, full: bool) -> Vec<String> {
    let journal = journal.to_string_lossy();
    let mut args = vec!["trace", "evidence", &journal, "--workflow", "pay.nika"];
    args.extend(["--out", out]);
    args.extend(full.then_some("--full"));
    let packed = nika(room, &args);
    assert_eq!(packed.status.code(), Some(0), "{}", said(&packed));
    let mut lines = Vec::new();
    for file in ["VERIFY.md", "journal.ndjson", "pack.json", "receipt.json"] {
        let text = std::fs::read_to_string(room.join(out).join(file)).expect("a pack's file");
        let holding = text.lines().filter(|line| line.contains(IBAN));
        lines.extend(holding.map(|line| format!("{file}: {line}")));
    }
    lines
}

/// The keys of `kind`'s fields in `journal` whose value holds the number.
fn holding(journal: &Path, kind: &str) -> Vec<String> {
    let raw = std::fs::read_to_string(journal).expect("a journal");
    let mut keys = Vec::new();
    for line in raw.lines() {
        let line: Value = serde_json::from_str(line).expect("a JSON line");
        if line["kind"] == kind {
            for field in line["fields"].as_array().into_iter().flatten() {
                if field["value"].to_string().contains(IBAN) {
                    keys.push(field["key"].as_str().unwrap_or_default().to_owned());
                }
            }
        }
    }
    keys.sort();
    keys.dedup();
    keys
}

#[test]
fn no_redacted_pack_holds_what_a_gate_showed_what_was_answered_or_a_files_name() {
    let room = tempfile::tempdir().expect("a room");
    let room = room.path();
    std::fs::create_dir_all(room.join(".home")).expect("a home");
    std::fs::write(room.join("pay.nika"), PAY).expect("the workflow");
    let minted = nika(room, &["key", "init"]);
    assert_eq!(minted.status.code(), Some(0), "{}", said(&minted));

    let given = format!("iban={IBAN}");
    let run = nika(room, &["run", "pay.nika", "--var", &given]);
    assert_eq!(run.status.code(), Some(4), "{}", said(&run));
    let paused = journals(room).pop().expect("the paused journal");
    let answer = format!("approve=yes, pay {IBAN}");
    let first = paused.to_string_lossy();
    let resume = ["run", "pay.nika", "--var", &given, "--resume", &first];
    let resumed = nika(room, &[&resume[..], &["--answer", &answer]].concat());
    assert_eq!(resumed.status.code(), Some(1), "{}", said(&resumed));
    let answered = journals(room).pop().expect("the answered journal");
    assert_ne!(answered, paused);

    // The journals hold it, each where the run put it: the packs below leave it out of these.
    assert_eq!(holding(&paused, "workflow_paused"), ["message", "values"]);
    assert_eq!(
        holding(&answered, "approval_decided"),
        ["answer", "question"]
    );
    assert_eq!(holding(&answered, "permit_checked"), ["gate"]);
    assert_eq!(holding(&answered, "run_sealed"), ["covers"]);

    for (name, journal) in [("paused", &paused), ("answered", &answered)] {
        let left = shown(room, journal, &format!("{name}.pack"), false);
        assert!(left.is_empty(), "{name}:\n{}", left.join("\n"));
        let full = shown(room, journal, &format!("{name}.full"), true);
        assert!(!full.is_empty(), "{name}: a full pack keeps the content");
    }
}
