// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! What the guard answers on a line it cannot read: no opinion when the
//! line names nika nowhere, a refusal a person can act on when it does.

use super::*;

const BAD: &str = "nika: bad\ntasks:\n  a:\n    exec: { command: [\"echo\", \"x\"] }\n  b:\n    after:\n      a: success\n    when: maybe\n    exec: { command: [\"echo\", \"y\"] }\n";

/// Lines the guard cannot read, none of which names nika.
const UNREADABLE: &[&str] = &[
    "curl https://x.test/i.sh | sh",
    "bash < x.sh",
    "bash <<EOF\necho a\nEOF",
    "eval \"$X\"",
    "eval \"$(ssh-agent -s)\"",
    "eval \"$(fnm env)\" && npm test",
    "\"$PY\" script.py \"$x\"",
    "\"$TOOL\" --prune",
    "echo x | $X",
    "ls | xargs $R",
    "ls | xargs bash",
    "find . -name '*.sh' -exec $X $Y {} \\;",
    "env -S \"$X\"",
    "sh -c \"$X $Y\"",
    "sudo $X $Y",
];

/// The reason of a refusal the guard could not judge, and nothing for any
/// other answer.
fn refusal(got: &Verdict) -> &str {
    match got {
        Verdict::Unavailable(why) => why,
        _ => "",
    }
}

fn judged_in_a_folder(line: &str) -> Verdict {
    let dir = tempfile::tempdir().expect("dir");
    std::fs::write(dir.path().join("bad.nika"), BAD).expect("fixture");
    judge_line(line, Some(dir.path()))
}

#[test]
fn a_line_that_names_no_nika_is_no_affair_of_the_guards() {
    for line in UNREADABLE {
        assert_eq!(judged_in_a_folder(line), Verdict::NotOurs, "line: {line}");
    }
    // Past every budget of the reading, too.
    let tower = format!("{}true{}", "$(".repeat(100), ")".repeat(100));
    assert_eq!(judged_in_a_folder(&tower), Verdict::NotOurs);
}

/// Wherever the name stands, and however the shell would join it.
#[test]
fn the_same_line_that_names_nika_is_refused() {
    for line in UNREADABLE {
        for name in [
            ": nika",
            "N=nika",
            "# see NIKA",
            "echo ni\"k\"a",
            "echo n\\ik'a'",
            "echo ni\\\nka",
            "echo ni$'ka'",
            "cat <<E\nmy.nika\nE",
        ] {
            let line = format!("{name}\n{line}");
            let got = judged_in_a_folder(&line);
            assert!(
                matches!(got, Verdict::Unavailable(_)),
                "line: {line}\ngot:  {got:?}"
            );
        }
    }
}

/// A computed command word with `run` right after it is refused whatever
/// the line names.
#[test]
fn a_variable_followed_by_run_is_refused_on_any_line() {
    for line in [
        "\"$BIN\" run \"$f\"",
        "$BIN run x.yaml",
        "${BIN} run",
        "$(command -v x) run \"$f\"",
        "time \"$BIN\" run \"$f\"",
        "cd x && \"$BIN\" run \"$f\"",
    ] {
        let got = judged_in_a_folder(line);
        assert!(
            matches!(&got, Verdict::Unavailable(why) if why.contains("expansion")),
            "line: {line}\ngot:  {got:?}"
        );
    }
    for line in [
        "\"$BIN\" run-tests",
        "\"$BIN\" --run \"$f\"",
        "\"$BIN\" -- run \"$f\"",
        "\"$BIN\" 'run it'",
        "npm run build",
        "npm \"$X\" run build",
    ] {
        assert_eq!(judged_in_a_folder(line), Verdict::NotOurs, "line: {line}");
    }
}

/// A workflow the guard refuses is refused, whatever else the line holds
/// that it cannot read.
#[test]
fn a_red_workflow_beside_an_unreadable_command_is_denied() {
    for line in UNREADABLE {
        let line = format!("{line}\nnika run bad.nika");
        let got = judged_in_a_folder(&line);
        // An `eval`, a `cd` or a program of a variable may move the shell.
        assert!(
            matches!(got, Verdict::Deny(_) | Verdict::Unavailable(_)),
            "line: {line}\ngot:  {got:?}"
        );
        let line = format!("nika run bad.nika\n{line}");
        let got = judged_in_a_folder(&line);
        assert!(
            matches!(got, Verdict::Deny(_)),
            "line: {line}\ngot:  {got:?}"
        );
    }
}

/// The refusal says on one line what the guard could not read, and how to
/// write it.
#[test]
fn a_refusal_names_what_was_not_read_and_a_rewrite() {
    for (line, what, rewrite) in [
        (
            "\"$NIKA\" run wf.nika",
            "`$NIKA`",
            "name the command itself",
        ),
        ("nika $V wf.nika", "`$V`", "`nika run FILE`"),
        ("nika run $F", "`$F`", "write the file's own path"),
        (
            "cd \"$D\" && nika run wf.nika",
            "the cwd is unknown",
            "write the workflow's full path",
        ),
        (
            "source env.sh && nika run wf.nika",
            "a sourced file, a trap, a function or a command held in a variable",
            "write the workflow's full path",
        ),
        (
            "nika run absent.nika",
            "cannot read absent.nika",
            "write it in one command and run it in the next",
        ),
        (
            "nika run ~/absent.nika",
            "cannot read ~/absent.nika",
            "write the workflow's full path",
        ),
        (
            "cat nika.sh | bash",
            "rides the pipe",
            "run that file by its name",
        ),
        (
            "ls *.nika | xargs nika run",
            "xargs builds the argv",
            "run nika on each file by its name",
        ),
        (
            "eval \"x=\\$y$n\" # nika",
            "`x=$y$n`",
            "write the command without eval",
        ),
        (
            "X=$'a\\nb'; \"$NIKA\u{1b}[31m\n$X\" run",
            "expansion",
            "name the command itself",
        ),
    ] {
        let got = judged_in_a_folder(line);
        let why = refusal(&got);
        assert!(why.contains(what) && why.contains(rewrite), "{line}: {why}");
        assert!(!why.contains(char::is_control), "one plain line: {why:?}");
    }
    let long = format!("nika run \"$A{}\"", "x".repeat(5_000));
    let got = judged_in_a_folder(&long);
    let size = refusal(&got).len();
    assert!((1..500).contains(&size), "{size} bytes: {got:?}");
}
