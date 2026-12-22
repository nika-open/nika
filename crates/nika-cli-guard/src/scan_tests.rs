// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The words after `run` are read as the run reads them: an option that
//! takes a value never leaves it where the workflow stands, and a lone
//! `--` ends the options, so every word after it is the workflow or an
//! argument, whatever it starts with.
//!
//! `here` holds a clean `wf.nika`, a refused `bad.nika` and a refused
//! `--odd/bad.nika`.

use super::*;

const GOOD: &str =
    "nika: good\nmodel: mock/echo\ntasks:\n  a:\n    infer: { prompt: \"x\", max_tokens: 10 }\n";
const BAD: &str = "nika: bad\ntasks:\n  a:\n    exec: { command: [\"echo\", \"x\"] }\n  b:\n    after:\n      a: success\n    when: maybe\n    exec: { command: [\"echo\", \"y\"] }\n";

fn room() -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("fixtures dir");
    std::fs::create_dir(dir.path().join("--odd")).expect("subdir");
    for (name, body) in [
        ("wf.nika", GOOD),
        ("bad.nika", BAD),
        ("--odd/bad.nika", BAD),
    ] {
        std::fs::write(dir.path().join(name), body).expect("fixture written");
    }
    dir
}

fn refused(got: &Verdict) -> bool {
    matches!(got, Verdict::Deny(reason) if reason.contains("nika check refuses")
        && reason.contains("bad.nika"))
}

/// A run's option that takes a value is never the workflow: the file is
/// the word after the value.
#[test]
fn a_runs_option_value_is_never_the_workflow() {
    let dir = room();
    for line in [
        "nika run --access codex bad.nika",
        "nika run --inputs-json - bad.nika",
        "nika run --color never bad.nika",
        "nika run --hyperlink never bad.nika",
        "nika run --expect-source abc bad.nika",
        "nika run --expect-world abc bad.nika",
        "nika run --json --access codex --max-cost-usd 1 bad.nika",
        "nika run --access=codex bad.nika",
        "nika run bad.nika --access codex",
    ] {
        let got = judge_line(line, Some(dir.path()));
        assert!(refused(&got), "line: {line}\ngot:  {got:?}");
    }
    for line in [
        "nika run --access codex wf.nika",
        "nika run --color never wf.nika",
        "nika run wf.nika --access codex",
        "nika run --access=codex wf.nika",
    ] {
        let got = judge_line(line, Some(dir.path()));
        assert!(
            matches!(got, Verdict::Allow(_)),
            "line: {line}\ngot:  {got:?}"
        );
    }
}

/// After a lone `--` a word is the workflow even when it starts like an
/// option: the guard judges that file, never another one and never none.
#[test]
fn a_double_dash_ends_the_runs_options() {
    let dir = room();
    for line in [
        "nika run -- bad.nika",
        "nika run --json -- bad.nika",
        "nika run -- --odd/bad.nika",
        "nika run --access codex -- --odd/bad.nika --json",
        "nika run -- bad.nika --help",
    ] {
        let got = judge_line(line, Some(dir.path()));
        assert!(refused(&got), "line: {line}\ngot:  {got:?}");
    }
    let got = judge_line("nika run -- wf.nika", Some(dir.path()));
    assert!(matches!(got, Verdict::Allow(_)), "got: {got:?}");
    // The word is a file's name there: nothing prints and exits.
    for line in [
        "nika run -- --help",
        "nika run -- -h",
        "nika run -- --model",
    ] {
        let got = judge_line(line, Some(dir.path()));
        assert!(
            matches!(&got, Verdict::Unavailable(reason) if reason.contains("cannot read")),
            "line: {line}\ngot:  {got:?}"
        );
    }
    // Before it, the help still prints and exits.
    let got = judge_line("nika run --help -- bad.nika", Some(dir.path()));
    assert!(matches!(got, Verdict::Allow(_)), "got: {got:?}");
}
