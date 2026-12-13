// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The unsealed line: a journal kept unsealed says why and what seals the
//! next run, on the line after the trace note, in the lane the trace note
//! takes (stdout for a person, stderr behind `nika run: ` for a machine
//! lane, nothing in Quiet). A sealed journal adds no line.
#![allow(clippy::expect_used)]

use nika_cli_host::doctor::unsealed::{UnsealedNote, unsealed_note};
use nika_dap::journal::SealOutcome;
use nika_dap::seal::{Custody, KeyMiss, KeychainUse};

use super::*;

/// What one lane writes on (stdout, stderr) for the note.
fn said(lane: TraceNote, unsealed: Option<&UnsealedNote>) -> (String, String) {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    write_trace_note(
        lane,
        &mut out,
        &mut err,
        std::path::Path::new(".nika/traces/exact.ndjson"),
        "trace: exact",
        unsealed,
        false,
        None,
    )
    .expect("the note writes");
    (
        String::from_utf8(out).expect("UTF-8"),
        String::from_utf8(err).expect("UTF-8"),
    )
}

#[test]
fn a_journal_kept_unsealed_says_why_after_the_trace_line_in_its_lane() {
    // No key handed over, and a keychain known to hold none: the reason
    // and fix a keyless machine reads.
    let keyless = unsealed_note(SealOutcome::NoKey(KeyMiss::Absent), || {
        Custody::new(None, KeychainUse::NoTerminal, None).with_keys(None, Some(false), None, None)
    })
    .expect("an unsealed note");
    let line = "unsealed · no run key on this machine · nika key init";
    assert_eq!(
        said(TraceNote::Stdout, Some(&keyless)),
        (format!("    trace: exact\n    {line}\n"), String::new())
    );
    assert_eq!(
        said(TraceNote::Stderr, Some(&keyless)),
        (
            String::new(),
            format!("nika run: trace: exact\nnika run: {line}\n")
        )
    );
    assert_eq!(
        said(TraceNote::Silent, Some(&keyless)),
        (String::new(), String::new()),
        "Quiet keeps the compact card"
    );
    // A sealed journal: the trace line alone.
    assert_eq!(
        said(TraceNote::Stdout, None),
        ("    trace: exact\n".to_owned(), String::new())
    );
}
