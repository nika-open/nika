// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The directory the guard follows through a line: the same `wf.nika`
//! name sits in `here`, the payload's directory, as a clean workflow, and
//! in `there` as one `nika check` refuses. A line the guard follows into
//! `there` denies, one that keeps `here` allows, and one whose directory
//! the guard does not follow is a visible `guard_unavailable`.

use super::*;

const GOOD: &str =
    "nika: good\nmodel: mock/echo\ntasks:\n  a:\n    infer: { prompt: \"x\", max_tokens: 10 }\n";
const BAD: &str = "nika: bad\ntasks:\n  a:\n    exec: { command: [\"echo\", \"x\"] }\n  b:\n    after:\n      a: success\n    when: maybe\n    exec: { command: [\"echo\", \"y\"] }\n";

/// Where the guard places the line's shell, as the verdict on `wf.nika`
/// shows it.
#[derive(Debug, Clone, Copy)]
enum Lands {
    /// In `there`: the refused workflow is judged.
    There,
    /// Still in `here`: the clean workflow is judged.
    Here,
    /// Nowhere the guard names.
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

/// The two directories (and a `here/in` that holds a refused one), a
/// `there/sub`, and the payload's directory.
fn fixtures() -> (tempfile::TempDir, PathBuf, String) {
    let dir = tempfile::tempdir().expect("fixtures dir");
    for (sub, body) in [("here", GOOD), ("there", BAD), ("here/in", BAD)] {
        std::fs::create_dir(dir.path().join(sub)).expect("subdir");
        std::fs::write(dir.path().join(sub).join("wf.nika"), body).expect("fixture written");
    }
    std::fs::create_dir(dir.path().join("there").join("sub")).expect("subdir");
    let start = dir.path().join("here");
    let target = dir.path().join("there").display().to_string();
    (dir, start, target)
}

/// Every row whose verdict is not the one it names, `{T}` read as `there`.
fn wrong_rows(rows: &[(&str, Lands)], start: &Path, target: &str) -> Vec<String> {
    rows.iter()
        .filter_map(|&(row, lands)| {
            let line = row.replace("{T}", target);
            let got = judge_line(&line, Some(start));
            (!lands_as(lands, &got)).then(|| format!("{row:?}: want {lands:?}, got {got:?}"))
        })
        .collect()
}

/// `cd` and `pushd` with one plain target, as commands of a flat list or
/// of a leading subshell: the guard follows them.
const FOLLOWED: &[(&str, Lands)] = &[
    ("cd {T} && nika run wf.nika", Lands::There),
    ("cd -- {T}; nika run wf.nika", Lands::There),
    ("cd -L {T}; nika run wf.nika", Lands::There),
    ("cd in && nika run wf.nika", Lands::There),
    ("cd ./in; nika run wf.nika", Lands::There),
    ("cd {T} &> /dev/null; nika run wf.nika", Lands::There),
    ("cd {T} >| /dev/null; nika run wf.nika", Lands::There),
    ("cd {T} 2>&1 && nika run wf.nika", Lands::There),
    ("pushd {T}; nika run wf.nika", Lands::There),
    ("pushd -- {T} && nika run wf.nika", Lands::There),
    ("builtin cd {T}; nika run wf.nika", Lands::There),
    ("builtin pushd {T}; nika run wf.nika", Lands::There),
    ("test -d {T} && cd {T} && nika run wf.nika", Lands::There),
    ("(cd {T} && nika run wf.nika)", Lands::There),
    ("true\ncd {T}\nnika run wf.nika", Lands::There),
    (
        "set -euo pipefail; cd {T} && nika run wf.nika",
        Lands::There,
    ),
    (
        "set -Eeuo pipefail; cd {T} && nika run wf.nika",
        Lands::There,
    ),
    ("cd {T} && exec nika run wf.nika", Lands::There),
    // No command that may move the shell: the start directory holds,
    // whatever the line's shape.
    ("(cd {T}); nika run wf.nika", Lands::Here),
    ("(cd {T} && true); nika run wf.nika", Lands::Here),
    ("ls | head; nika run wf.nika", Lands::Here),
    ("true & nika run wf.nika", Lands::Here),
    ("for f in a; do :; done; nika run wf.nika", Lands::Here),
    ("echo if; nika run wf.nika", Lands::Here),
    ("time nika run wf.nika", Lands::Here),
    ("time -p nika run wf.nika", Lands::Here),
    ("'(' cd {T}; nika run wf.nika", Lands::Here),
    ("cd\u{a0}{T}; nika run wf.nika", Lands::Here),
];

/// A pipeline, a background list, a wrapper, another spelling, a stack,
/// an option, a redirect that can fail, or a target outside the plain
/// shape: the directory is unknown.
const SHAPES: &[(&str, Lands)] = &[
    ("cd {T} | cat; nika run wf.nika", Lands::Unknown),
    ("true | cd {T}; nika run wf.nika", Lands::Unknown),
    (
        "shopt -s lastpipe; true | cd {T}; nika run wf.nika",
        Lands::Unknown,
    ),
    ("cd {T} & nika run wf.nika", Lands::Unknown),
    ("true && cd {T} & nika run wf.nika", Lands::Unknown),
    ("cd {T} &&\ntrue &\nnika run wf.nika", Lands::Unknown),
    ("env cd {T}; nika run wf.nika", Lands::Unknown),
    ("nice cd {T}; nika run wf.nika", Lands::Unknown),
    ("nohup cd {T}; nika run wf.nika", Lands::Unknown),
    ("sudo cd {T}; nika run wf.nika", Lands::Unknown),
    ("timeout 5 cd {T}; nika run wf.nika", Lands::Unknown),
    ("coproc cd {T}; nika run wf.nika", Lands::Unknown),
    ("command cd {T}; nika run wf.nika", Lands::Unknown),
    ("noglob cd {T}; nika run wf.nika", Lands::Unknown),
    ("exec cd {T}; nika run wf.nika", Lands::Unknown),
    ("time cd {T}; nika run wf.nika", Lands::Unknown),
    ("time -p cd {T}; nika run wf.nika", Lands::Unknown),
    ("builtin time cd {T}; nika run wf.nika", Lands::Unknown),
    ("! cd {T}; nika run wf.nika", Lands::Unknown),
    ("'!' cd {T}; nika run wf.nika", Lands::Unknown),
    ("X=1 cd {T}; nika run wf.nika", Lands::Unknown),
    ("CD {T}; nika run wf.nika", Lands::Unknown),
    ("/usr/bin/cd {T}; nika run wf.nika", Lands::Unknown),
    ("=cd {T}; nika run wf.nika", Lands::Unknown),
    ("BUILTIN cd {T}; nika run wf.nika", Lands::Unknown),
    ("builtin CD {T}; nika run wf.nika", Lands::Unknown),
    ("chdir {T}; nika run wf.nika", Lands::Unknown),
    ("popd; nika run wf.nika", Lands::Unknown),
    ("pushd {T}; popd; nika run wf.nika", Lands::Unknown),
    ("pushd; nika run wf.nika", Lands::Unknown),
    ("pushd +1; nika run wf.nika", Lands::Unknown),
    ("pushd -n {T}; nika run wf.nika", Lands::Unknown),
    ("cd -; nika run wf.nika", Lands::Unknown),
    ("cd; nika run wf.nika", Lands::Unknown),
    ("cd ~; nika run wf.nika", Lands::Unknown),
    ("cd ..; nika run wf.nika", Lands::Unknown),
    ("cd ../there; nika run wf.nika", Lands::Unknown),
    ("cd {T}/sub/..; nika run wf.nika", Lands::Unknown),
    ("cd -P {T}; nika run wf.nika", Lands::Unknown),
    ("cd -e {T}; nika run wf.nika", Lands::Unknown),
    ("cd {T} x; nika run wf.nika", Lands::Unknown),
    ("cd \"{T} x\"; nika run wf.nika", Lands::Unknown),
    ("cd {clean,}; nika run wf.nika", Lands::Unknown),
    ("cd {T}\r\nnika run wf.nika", Lands::Unknown),
    ("cd {T} > out.txt; nika run wf.nika", Lands::Unknown),
    ("cd {T} < missing; nika run wf.nika", Lands::Unknown),
    ("cd {T} >&9; nika run wf.nika", Lands::Unknown),
    ("exec >&-; cd {T} 2>&1; nika run wf.nika", Lands::Unknown),
    (
        "cd {T} # into the project\nnika run wf.nika",
        Lands::Unknown,
    ),
    ("CDPATH=.. cd there; nika run wf.nika", Lands::Unknown),
    (
        "v=C; export \"${v}DPATH=/x\"; cd in; nika run wf.nika",
        Lands::Unknown,
    ),
    (
        "declare -n r=\"CD$p\"; r=/x; cd in; nika run wf.nika",
        Lands::Unknown,
    ),
    ("sh -c 'pushd {T}; nika run wf.nika'", Lands::Unknown),
    ("sh -c 'builtin cd {T}; nika run wf.nika'", Lands::Unknown),
    (
        "dash -c 'cd {T} &>/dev/null; nika run wf.nika'",
        Lands::Unknown,
    ),
    (
        "sh -c 'cd {T} && true &>/dev/null; nika run wf.nika'",
        Lands::Unknown,
    ),
];

/// A command that may move the shell, or change what later commands do,
/// or a directory change that may not have run: the directory is
/// unknown to the end of the line.
const UNKNOWN: &[(&str, Lands)] = &[
    ("eval cd {T}; nika run wf.nika", Lands::Unknown),
    ("eval 'cd {T}'; nika run wf.nika", Lands::Unknown),
    (
        "eval 'c=CD; export \"${c}PATH=/x\"'; cd in; nika run wf.nika",
        Lands::Unknown,
    ),
    (". ./x.sh; nika run wf.nika", Lands::Unknown),
    ("source x.sh; nika run wf.nika", Lands::Unknown),
    ("x=cd; $x {T}; nika run wf.nika", Lands::Unknown),
    (": ${ cd {T}; }; nika run wf.nika", Lands::Unknown),
    ("f() { :; }; nika run wf.nika", Lands::Unknown),
    ("() cd {T}; nika run wf.nika", Lands::Unknown),
    ("f() { cd {T}; }; f; nika run wf.nika", Lands::Unknown),
    ("f() {\ncd {T}\n}\nnika run wf.nika", Lands::Unknown),
    ("f()\n{ cd {T}; }\nnika run wf.nika", Lands::Unknown),
    ("cd() { :; }; cd {T}; nika run wf.nika", Lands::Unknown),
    ("enable -n cd; cd {T}; nika run wf.nika", Lands::Unknown),
    ("disable cd; cd {T}; nika run wf.nika", Lands::Unknown),
    ("trap 'cd {T}' DEBUG; nika run wf.nika", Lands::Unknown),
    (
        "builtin -- trap 'cd {T}' DEBUG; nika run wf.nika",
        Lands::Unknown,
    ),
    (
        "command -p trap 'cd {T}' DEBUG; nika run wf.nika",
        Lands::Unknown,
    ),
    (
        "time -p trap 'cd {T}' DEBUG; nika run wf.nika",
        Lands::Unknown,
    ),
    (
        "case x in x) trap 'cd {T}' DEBUG;; esac; nika run wf.nika",
        Lands::Unknown,
    ),
    ("alias c='cd {T}'; nika run wf.nika", Lands::Unknown),
    ("setopt autocd; nika run wf.nika", Lands::Unknown),
    ("set -o autocd; nika run wf.nika", Lands::Unknown),
    ("set -eP; cd {T}; nika run wf.nika", Lands::Unknown),
    ("set -r; cd {T}; nika run wf.nika", Lands::Unknown),
    ("set -w; nika run wf.nika", Lands::Unknown),
    ("false && cd {T}; nika run wf.nika", Lands::Unknown),
    ("true || cd {T}; nika run wf.nika", Lands::Unknown),
    ("true && cd {T} || nika run wf.nika", Lands::Unknown),
    ("cd {T} || nika run wf.nika", Lands::Unknown),
    ("false &&\ncd {T}\nnika run wf.nika", Lands::Unknown),
    ("if true; then cd {T}; fi; nika run wf.nika", Lands::Unknown),
    ("if true\nthen cd {T}\nfi\nnika run wf.nika", Lands::Unknown),
    (
        "if false; then :; \"fi\"; cd {T}; fi; nika run wf.nika",
        Lands::Unknown,
    ),
    (
        "time if false; then cd {T}; fi; nika run wf.nika",
        Lands::Unknown,
    ),
    (
        "for d in x; do cd {T}; done; nika run wf.nika",
        Lands::Unknown,
    ),
    (
        "case x in (x) cd {T};; esac; nika run wf.nika",
        Lands::Unknown,
    ),
    (
        "case x in y) ;; x) cd {T};; esac; nika run wf.nika",
        Lands::Unknown,
    ),
    ("{ cd {T}; }; nika run wf.nika", Lands::Unknown),
    ("{ cd {T}; } | cat; nika run wf.nika", Lands::Unknown),
    (
        "false && { true; cd {T}; }; nika run wf.nika",
        Lands::Unknown,
    ),
    (
        "cd {T}; for f in a; do :; done; nika run wf.nika",
        Lands::Unknown,
    ),
    (
        "cd {T}; x=cd; $x /; cd {T}; nika run wf.nika",
        Lands::Unknown,
    ),
];

#[test]
fn the_guard_follows_cd_and_pushd_with_a_plain_target() {
    let (_dir, start, target) = fixtures();
    let wrong = wrong_rows(FOLLOWED, &start, &target);
    assert!(
        wrong.is_empty(),
        "{} rows:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}

#[test]
fn a_change_in_another_shape_leaves_the_directory_unknown() {
    let (_dir, start, target) = fixtures();
    let wrong = wrong_rows(SHAPES, &start, &target);
    assert!(
        wrong.is_empty(),
        "{} rows:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}

#[test]
fn a_command_that_may_move_the_shell_leaves_it_unknown() {
    let (_dir, start, target) = fixtures();
    let wrong = wrong_rows(UNKNOWN, &start, &target);
    assert!(
        wrong.is_empty(),
        "{} rows:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}

/// With no directory in the payload, an absolute `cd` places the shell,
/// and a command that may move it keeps the directory unknown after it.
#[test]
fn a_line_with_no_start_directory_keeps_a_loss() {
    let (_dir, _start, target) = fixtures();
    for (row, lands) in [
        ("cd {T} && nika run wf.nika", Lands::There),
        (
            "eval \"trap 'cd /' DEBUG\"; cd {T}; nika run wf.nika",
            Lands::Unknown,
        ),
        ("source x.sh; cd {T}; nika run wf.nika", Lands::Unknown),
        ("x=cd; $x /; cd {T}; nika run wf.nika", Lands::Unknown),
    ] {
        let line = row.replace("{T}", &target);
        let got = judge_line(&line, None);
        assert!(
            lands_as(lands, &got),
            "{row:?}: want {lands:?}, got {got:?}"
        );
    }
}

/// A climb after a link, or a physical `cd`, is a target the guard does
/// not place: the directory is unknown.
#[cfg(unix)]
#[test]
fn a_climb_after_a_link_leaves_the_directory_unknown() {
    let (dir, start, target) = fixtures();
    std::os::unix::fs::symlink(dir.path().join("there").join("sub"), start.join("link"))
        .expect("link");
    let rows = [
        ("cd link/.. && nika run wf.nika", Lands::Unknown),
        ("cd -P link && cd .. && nika run wf.nika", Lands::Unknown),
    ];
    let wrong = wrong_rows(&rows, &start, &target);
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
    let nameless = "cat x.sh |& bash";
    assert_eq!(judge_line(nameless, Some(dir.path())), Verdict::NotOurs);
    let got = judge_line("cat nika.sh |& bash", Some(dir.path()));
    assert!(
        matches!(&got, Verdict::Unavailable(reason) if reason.contains("rides the pipe")),
        "got: {got:?}"
    );
}
