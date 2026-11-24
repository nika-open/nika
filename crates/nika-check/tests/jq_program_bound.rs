// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
#![allow(clippy::expect_used)]

//! A jq program is bounded before the recursive jq compiler reads it: past the bound, `check`
//! answers with a finding that says what to do, as the run refuses the same program.

use std::fmt::Write as _;

use nika_schema::{FileId, ParseMode, parse};

const WHAT_TO_DO: &str =
    "split it into several `nika:jq` tasks, and pass literal data through `input:`";

fn jq_task(expression: &str) -> String {
    format!(
        "nika: w\ntasks:\n  t:\n    invoke: {{ tool: \"nika:jq\", args: {{ input: {{ a: 1 }}, \
         expression: '{expression}' }} }}\n"
    )
}

fn extract(program: &str) -> String {
    format!(
        "nika: w\npermits: {{ exec: [\"echo\"] }}\ntasks:\n  t:\n    exec: {{ command: [\"echo\", \
         \"1\"] }}\n    extract:\n      x: '{program}'\n"
    )
}

/// `(code, message)` of every conformance finding.
fn findings(source: &str) -> Vec<(String, String)> {
    let workflow = parse(source, FileId::new(0), ParseMode::Strict).expect("valid YAML");
    nika_check::check(&workflow)
        .conformance
        .into_iter()
        .map(|finding| (finding.code, finding.message))
        .collect()
}

#[test]
fn a_jq_program_past_its_bound_is_a_finding_that_says_what_to_do() {
    for (name, source, says) in [
        (
            "100,000 prefix dashes",
            jq_task(&("-".repeat(100_000) + "1")),
            "the program is 100001 bytes, over the 65536-byte bound",
        ),
        (
            "a deep try",
            jq_task(&("try ".repeat(1_000) + "1")),
            "the program's nesting depth exceeds 256 levels",
        ),
        (
            "a deep extract binding",
            extract(&(". | ".repeat(300) + ".")),
            "`extract:` binding `x` in task `t` · jq program refused",
        ),
    ] {
        let found = findings(&source);
        assert_eq!(found.len(), 1, "{name}: {found:?}");
        let (code, message) = &found[0];
        assert_eq!(code, "NIKA-VAR-005", "{name}: {message}");
        assert!(
            message.contains(says) && message.contains(WHAT_TO_DO),
            "{name}: {message}"
        );
    }
}

#[test]
fn a_long_flat_program_just_under_the_bound_checks_clean() {
    let mut program = String::from("{");
    let mut k = 0;
    while program.len() < nika_cap::MAX_JQ_PROGRAM_BYTES - 64 {
        write!(program, "k{k}: (.a | tostring), ").expect("a String takes the write");
        k += 1;
    }
    program.push_str("last: 1}");
    assert!(program.len() <= nika_cap::MAX_JQ_PROGRAM_BYTES);
    assert_eq!(findings(&jq_task(&program)), Vec::new());
    assert_eq!(findings(&extract(".a // 1")), Vec::new());
}
