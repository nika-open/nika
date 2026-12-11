// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The directory the guard follows through a line: the same `wf.nika`
//! name sits in `here`, the payload's directory, as a clean workflow, and
//! in `there` as one `nika check` refuses. A line the shell ends in
//! `there` denies, one that leaves it in `here` allows, and one whose
//! directory no single answer fits is a visible `guard_unavailable`.

use super::*;

const GOOD: &str =
    "nika: good\nmodel: mock/echo\ntasks:\n  a:\n    infer: { prompt: \"x\", max_tokens: 10 }\n";
const BAD: &str = "nika: bad\ntasks:\n  a:\n    exec: { command: [\"echo\", \"x\"] }\n  b:\n    after:\n      a: success\n    when: maybe\n    exec: { command: [\"echo\", \"y\"] }\n";

/// Where a line leaves the shell, as the verdict on `wf.nika` shows it.
#[derive(Debug, Clone, Copy)]
enum Lands {
    /// In `there`: the refused workflow is judged.
    There,
    /// Still in `here`: the clean workflow is judged.
    Here,
    /// Nowhere the guard can name.
    Unknown,
}

fn lands_as(lands: Lands, got: &Verdict) -> bool {
    match (lands, got) {
        (Lands::There, Verdict::Deny(reason)) => reason.contains("nika check"),
        (Lands::Here, Verdict::Allow(_)) => true,
        (Lands::Unknown, Verdict::Unavailable(reason)) => reason.contains("cwd is unknown"),
        _ => false,
    }
}

/// Each row: a line with `{T}` for the `there` directory, and where it
/// leaves the shell.
fn rows() -> Vec<(&'static str, Lands)> {
    use Lands::{Here, There, Unknown};
    vec![
        // The shell's own directory builtins, read as every shell reads them.
        ("cd {T} && nika run wf.nika", There),
        ("cd -P {T}; nika run wf.nika", There),
        ("cd -- {T}; nika run wf.nika", There),
        ("cd {T} &> /dev/null; nika run wf.nika", There),
        ("pushd {T}; nika run wf.nika", There),
        ("pushd -- {T} && nika run wf.nika", There),
        ("builtin cd {T}; nika run wf.nika", There),
        ("builtin pushd {T}; nika run wf.nika", There),
        ("time cd {T}; nika run wf.nika", There),
        ("eval cd {T}; nika run wf.nika", There),
        ("eval 'cd {T}'; nika run wf.nika", There),
        ("test -d {T} && cd {T} && nika run wf.nika", There),
        ("{ cd {T}; }; nika run wf.nika", There),
        // A subshell, a background job or another program: the shell stays.
        ("cd {T} & nika run wf.nika", Here),
        ("true && cd {T} & nika run wf.nika", Here),
        ("cd {T} | cat; nika run wf.nika", Here),
        ("eval 'cd {T} | cat'; nika run wf.nika", Here),
        ("env cd {T}; nika run wf.nika", Here),
        ("nice cd {T}; nika run wf.nika", Here),
        ("nohup cd {T}; nika run wf.nika", Here),
        ("sudo cd {T}; nika run wf.nika", Here),
        ("timeout 5 cd {T}; nika run wf.nika", Here),
        ("coproc cd {T}; nika run wf.nika", Here),
        ("(cd {T}); nika run wf.nika", Here),
        // A stack or a history the line does not show.
        ("popd; nika run wf.nika", Unknown),
        ("pushd {T}; popd; nika run wf.nika", Unknown),
        ("pushd; nika run wf.nika", Unknown),
        ("pushd +1; nika run wf.nika", Unknown),
        ("cd -; nika run wf.nika", Unknown),
        ("cd; nika run wf.nika", Unknown),
        // Forms one shell reads differently from another.
        ("cd {T} x; nika run wf.nika", Unknown),
        ("cd -e {T}; nika run wf.nika", Unknown),
        ("pushd -n {T}; nika run wf.nika", Unknown),
        ("chdir {T}; nika run wf.nika", Unknown),
        ("command cd {T}; nika run wf.nika", Unknown),
        ("noglob cd {T}; nika run wf.nika", Unknown),
        ("sh -c 'pushd {T}; nika run wf.nika'", Unknown),
        ("sh -c 'builtin cd {T}; nika run wf.nika'", Unknown),
        ("sh -c 'time cd {T}; nika run wf.nika'", Unknown),
        // A file the shell runs, and a lookup path the line sets.
        (". ./x.sh; nika run wf.nika", Unknown),
        ("source x.sh; nika run wf.nika", Unknown),
        ("CDPATH=.. cd there; nika run wf.nika", Unknown),
        // A directory change that may not have run.
        ("false && cd {T}; nika run wf.nika", Unknown),
        ("true || cd {T}; nika run wf.nika", Unknown),
        ("true && cd {T} || nika run wf.nika", Unknown),
        ("if true; then cd {T}; fi; nika run wf.nika", Unknown),
        ("if true\nthen cd {T}\nfi\nnika run wf.nika", Unknown),
        ("for d in x; do cd {T}; done; nika run wf.nika", Unknown),
        ("f() {\ncd {T}\n}\nnika run wf.nika", Unknown),
    ]
}

#[test]
fn the_guard_follows_the_directory_the_shell_is_in() {
    let dir = tempfile::tempdir().expect("fixtures dir");
    for (sub, body) in [("here", GOOD), ("there", BAD)] {
        std::fs::create_dir(dir.path().join(sub)).expect("subdir");
        std::fs::write(dir.path().join(sub).join("wf.nika"), body).expect("fixture written");
    }
    let start = dir.path().join("here");
    let target = dir.path().join("there").display().to_string();
    let wrong: Vec<String> = rows()
        .into_iter()
        .filter_map(|(row, lands)| {
            let line = row.replace("{T}", &target);
            let got = judge_line(&line, Some(&start));
            (!lands_as(lands, &got)).then(|| format!("{row:?}: want {lands:?}, got {got:?}"))
        })
        .collect();
    assert!(
        wrong.is_empty(),
        "{} rows:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}

/// `|&` pipes stderr with stdout: the shell after it reads a pipe.
#[test]
fn a_pipe_with_stderr_feeds_the_shell_after_it() {
    let dir = tempfile::tempdir().expect("dir");
    let got = judge_line("cat x.sh |& bash", Some(dir.path()));
    assert!(
        matches!(&got, Verdict::Unavailable(reason) if reason.contains("rides the pipe")),
        "got: {got:?}"
    );
}
