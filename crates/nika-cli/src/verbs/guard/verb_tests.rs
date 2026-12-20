// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Only `run` is gated, and the guard reads it where nika reads its verb.
//! A word the shell computes there may be `run`, or no word at all with
//! `run` behind it: the guard never guesses it, and says so. A verb the
//! line names is read as it always was.
//!
//! `here` holds a clean `wf.nika` and a refused `bad.nika`.

use super::*;

const GOOD: &str =
    "nika: good\nmodel: mock/echo\ntasks:\n  a:\n    infer: { prompt: \"x\", max_tokens: 10 }\n";
const BAD: &str = "nika: bad\ntasks:\n  a:\n    exec: { command: [\"echo\", \"x\"] }\n  b:\n    after:\n      a: success\n    when: maybe\n    exec: { command: [\"echo\", \"y\"] }\n";

fn room() -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("fixtures dir");
    for (name, body) in [("wf.nika", GOOD), ("bad.nika", BAD)] {
        std::fs::write(dir.path().join(name), body).expect("fixture written");
    }
    dir
}

fn judged(dir: &Path, lines: &[&str], meets: impl Fn(&Verdict) -> bool) {
    let wrong: Vec<String> = lines
        .iter()
        .filter_map(|line| {
            let got = judge_line(line, Some(dir));
            (!meets(&got)).then(|| format!("{line}\n  got: {got:?}"))
        })
        .collect();
    assert!(
        wrong.is_empty(),
        "{} of {} lines:\n{}",
        wrong.len(),
        lines.len(),
        wrong.join("\n")
    );
}

/// A variable, a substitution, a list or a glob where the verb stands:
/// the shell may write `run` there, or nothing before a `run`.
#[test]
fn a_computed_verb_is_never_guessed() {
    let dir = room();
    judged(
        dir.path(),
        &[
            "nika $V bad.nika",
            "nika \"$V\" bad.nika",
            "nika ${V:-run} bad.nika",
            "nika $X run bad.nika",
            "nika \"$@\"",
            "nika $(echo run) bad.nika",
            "nika `echo run` bad.nika",
            "nika $(run) bad.nika",
            "nika $(--color) run bad.nika",
            "nika r?n bad.nika",
            "nika [r]un bad.nika",
            "nika --plain $V bad.nika",
            "nika --color never $V bad.nika",
            "env nika $V bad.nika",
            "timeout 5 nika $V bad.nika",
            "sh -c \"nika $(echo run) bad.nika\"",
            "C='run bad.nika'; sh -c \"nika $C\"",
            "n() { nika \"$@\"; }; n run bad.nika",
        ],
        |got| matches!(got, Verdict::Unavailable(reason) if reason.contains("nika's verb rides an expansion")),
    );
    let got = judge_line("nika $V bad.nika", Some(dir.path()));
    assert!(
        matches!(&got, Verdict::Unavailable(reason) if reason.contains("(`$V`)")),
        "{got:?}"
    );
}

/// The verb the line names is read as before, whatever the shell computes
/// around it.
#[test]
fn a_named_verb_is_read_as_before() {
    let dir = room();
    judged(
        dir.path(),
        &[
            "nika run bad.nika",
            "nika \"run\" bad.nika",
            "nika --color $C run bad.nika",
            "nika --color=$C run bad.nika",
            "nika -$F run bad.nika",
        ],
        |got| matches!(got, Verdict::Deny(reason) if reason.contains("bad.nika")),
    );
    judged(
        dir.path(),
        &[
            "nika check \"$FILE\"",
            "nika check $V bad.nika",
            "nika explain $CODE",
            "nika --version",
            "nika --plain",
            "nika --color \"$C\"",
            "nika",
        ],
        |got| *got == Verdict::NotOurs,
    );
}
