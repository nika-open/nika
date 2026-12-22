// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A command substitution is a word the shell computes, never the text it
//! would run. The word keeps the marks of its substitution (`$(-u)` ·
//! `` `-h` ``), so every reader of a word sees an expansion where one
//! stands: no option of a wrapper, no setting before a command, no flag of
//! the run. What the substitution runs is judged as a line of its own, as
//! it always was.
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

#[derive(Debug, Clone, Copy)]
enum Want {
    /// The run is read and `nika check` refuses its file.
    Refused,
    /// The run is read, priced, and carries no cap.
    Uncapped,
    /// The run is read and nothing stands against it.
    Clean,
    /// The guard says why it cannot read the line: the reason holds this.
    Unread(&'static str),
    /// No nika runs.
    NotOurs,
}

fn meets(want: Want, got: &Verdict) -> bool {
    match (want, got) {
        (Want::Refused, Verdict::Deny(reason)) => {
            reason.contains("nika check refuses") && reason.contains("bad.nika")
        }
        (Want::Uncapped, Verdict::Deny(reason)) => reason.contains("--max-cost-usd"),
        (Want::Clean, Verdict::Allow(_)) | (Want::NotOurs, Verdict::NotOurs) => true,
        (Want::Unread(needle), Verdict::Unavailable(reason)) => reason.contains(needle),
        _ => false,
    }
}

/// Judge every line from `here` and name each one that misses its verdict.
fn assert_lines(dir: &Path, lines: &[(&str, Want)]) {
    let wrong: Vec<String> = lines
        .iter()
        .filter_map(|(line, want)| {
            let got = judge_line(line, Some(dir));
            (!meets(*want, &got)).then(|| format!("{line}\n  want: {want:?}\n  got:  {got:?}"))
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

/// The word a substitution stands in holds it between its marks, quoted
/// or not, alone or among other letters. What it runs is a line of its
/// own, without them.
#[test]
fn a_substitution_keeps_its_marks_in_the_word() {
    for (line, text, runs) in [
        ("$(echo a)", "$(echo a)", "echo a"),
        ("`echo a`", "`echo a`", "echo a"),
        ("\"$(echo a)\"", "$(echo a)", "echo a"),
        ("\"`echo a`\"", "`echo a`", "echo a"),
        ("-u$(echo a)", "-u$(echo a)", "echo a"),
        ("X=$(echo a)", "X=$(echo a)", "echo a"),
        ("a$(b)c", "a$(b)c", "b"),
        ("a`b`c", "a`b`c", "b"),
        ("$(a $(b))", "$(a $(b))", "a $(b)"),
        ("<(sort f)", "<(sort f)", "sort f"),
        // A substitution the line never closes is one all the same.
        ("$(echo a", "$(echo a)", "echo a"),
        ("`echo a", "`echo a`", "echo a"),
    ] {
        let toks = lex(line, Cases::Read);
        assert_eq!(toks.len(), 1, "{line}: {toks:?}");
        assert_eq!(toks[0].text, text, "{line}");
        assert_eq!(toks[0].subs, [runs], "{line}");
        assert!(toks[0].dynamic, "{line}");
    }
}

/// What a substitution would run is never read as the word the shell
/// writes in its place: an option of a wrapper that takes the next word,
/// a setting before the command, a flag of the run.
#[test]
fn what_a_substitution_runs_is_no_word_of_the_line() {
    let dir = room();
    let rides = Want::Unread("the command word rides an expansion");
    let option = Want::Unread("an option of the wrapper");
    let path = Want::Unread("the workflow path rides");
    assert_lines(
        dir.path(),
        &[
            // No option of a wrapper: the word may be none, and the run
            // behind it starts.
            ("env $(-u) nika run bad.nika", rides),
            ("nice $(-n) nika run bad.nika", rides),
            ("sudo $(-u) nika run bad.nika", rides),
            ("exec $(-a) nika run bad.nika", rides),
            ("time $(-f) nika run bad.nika", rides),
            ("timeout $(-k) 5 nika run bad.nika", Want::Refused),
            ("env -$(a=S; echo $a) 'nika run bad.nika'", option),
            ("env -`a=S; echo $a` 'nika run bad.nika'", option),
            ("env -$(u=S; echo $u) 'nika run bad.nika'", option),
            // No setting before the command.
            ("$(A=1; echo nika) run bad.nika", rides),
            ("`A=1; echo nika` run bad.nika", rides),
            ("\"$(A=1; echo nika)\" run bad.nika", rides),
            ("env $(A=1; echo nika) run bad.nika", rides),
            ("timeout 5 $(A=1; echo nika) run bad.nika", rides),
            // No flag of the run: it prints no help and carries no cap.
            ("nika run $(--help) bad.nika", path),
            ("nika run `-h` bad.nika", path),
            ("nika run bad.nika $(--version)", Want::Refused),
            (
                "nika run wf.nika --model openai/gpt-4o-mini $(--max-cost-usd=5)",
                Want::Uncapped,
            ),
            // No option of a shell or of xargs that takes the next word.
            ("sh $(--rcfile) -c 'nika run bad.nika'", Want::Refused),
            (
                "echo bad.nika | xargs $(-I) nika run",
                Want::Unread("xargs builds the argv"),
            ),
            // No command word of a script.
            ("sh -c \"$(printf '') nika run bad.nika\"", rides),
            // A setting whose value is computed is a setting still, a cap
            // the line writes is one, a file the shell computes is no file
            // the guard reads, and a line that runs no nika is left alone.
            ("X=$(echo a) nika run bad.nika", Want::Refused),
            ("env X=$(echo a) nika run bad.nika", Want::Refused),
            (
                "nika run wf.nika --model openai/gpt-4o-mini --max-cost-usd=5",
                Want::Clean,
            ),
            ("nika run \"$(echo bad.nika)\"", path),
            ("echo \"$(date)\" `date`", Want::NotOurs),
            ("git commit -m \"$(cat msg.txt)\"", Want::NotOurs),
        ],
    );
}

/// The reason names the word as the line writes it, marks included.
#[test]
fn a_refused_substitution_is_named_as_the_line_writes_it() {
    let dir = room();
    for (line, word) in [
        ("$(A=1; echo nika) run bad.nika", "`$(A=1; echo nika)`"),
        ("nika run $(--help) bad.nika", "`$(--help)`"),
    ] {
        let got = judge_line(line, Some(dir.path()));
        assert!(
            matches!(&got, Verdict::Unavailable(reason) if reason.contains(word)),
            "{line}: {got:?}"
        );
    }
}
