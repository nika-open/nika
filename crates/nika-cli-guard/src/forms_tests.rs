// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The shells' own ways to run a text: a `trap`, a `${ …; }`, a `-c` whose
//! script rides a variable, a block a pipe feeds, a brace list, a command
//! word the line assigned. Shown on the line, the run is judged; shown and
//! unreadable, it is refused; an ordinary line in the same shape is no
//! affair of the guard's.

use super::*;

const GOOD: &str =
    "nika: good\nmodel: mock/echo\ntasks:\n  a:\n    infer: { prompt: \"x\", max_tokens: 10 }\n";
const BAD: &str = "nika: bad\ntasks:\n  a:\n    exec: { command: [\"echo\", \"x\"] }\n  b:\n    after:\n      a: success\n    when: maybe\n    exec: { command: [\"echo\", \"y\"] }\n";

/// The rows whose verdict is not the one wanted, in a folder that holds
/// `good.nika` and `bad.nika`; `{T}` is read as that folder.
fn wrong(rows: &[&str], wanted: impl Fn(&Verdict) -> bool) -> Vec<String> {
    let dir = tempfile::tempdir().expect("fixtures dir");
    for (name, body) in [("good.nika", GOOD), ("bad.nika", BAD)] {
        std::fs::write(dir.path().join(name), body).expect("fixture written");
    }
    let folder = dir.path().display().to_string();
    rows.iter()
        .filter_map(|row| {
            let line = row.replace("{T}", &folder);
            let got = judge_line(&line, Some(dir.path()));
            (!wanted(&got)).then(|| format!("{row}\n    got {got:?}"))
        })
        .collect()
}

fn assert_none(wrong: &[String]) {
    assert!(
        wrong.is_empty(),
        "{} rows:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}

fn refused(got: &Verdict) -> bool {
    matches!(got, Verdict::Deny(_) | Verdict::Unavailable(_))
}

/// Judged, and refused for what the workflow holds.
fn denied(got: &Verdict) -> bool {
    matches!(got, Verdict::Deny(reason) if reason.contains("nika check"))
}

#[test]
fn a_text_the_shells_run_is_judged() {
    assert_none(&wrong(
        &[
            // A trap, wherever the shell is when it runs.
            "trap 'nika run {T}/bad.nika' EXIT",
            "trap -- 'nika run {T}/bad.nika' INT TERM",
            "trap 'nika run {T}/bad.nika' DEBUG; echo a",
            "trap \"nika run {T}/bad.nika\" ERR",
            "X='nika run {T}/bad.nika'; trap \"$X\" EXIT",
            // A substitution in the shell itself.
            "echo ${ nika run {T}/bad.nika; }",
            "echo \"${ nika run {T}/bad.nika; }\"",
            "echo ${| nika run {T}/bad.nika; }",
            "x=${ true; nika run {T}/bad.nika; }; echo \"$x\"",
            // The Korn shells.
            "ksh -c 'nika run bad.nika'",
            "mksh -c 'nika run bad.nika'",
            "/bin/ksh93 -c 'nika run bad.nika'",
            // A name before a coprocess, a body after a test.
            "coproc NOM ( nika run bad.nika ); wait",
            "coproc NOM { nika run bad.nika; }; wait",
            "coproc nika run bad.nika",
            // A setting before the command, under each of its spellings.
            "X+=1 nika run bad.nika",
            "a[0]=1 nika run bad.nika",
            "i=0; a[$i]+=1 nika run bad.nika",
            "if [[ -n a ]] nika run bad.nika",
            "if [[ -n a ]] { nika run bad.nika }",
            "i=0; while (( i++ < 1 )) nika run bad.nika",
            // A script in a variable of the line.
            "X='nika run bad.nika'; bash -c \"$X\"",
            "X='nika run bad.nika'; bash -c $X",
            "X='nika run bad.nika'; bash -lc \"set -e; $X\"",
            "X='true; nika run bad.nika'; bash -c \"$X\"",
            "X='nika run bad.nika'; ksh -c \"$X\"",
            "X='nika run bad.nika'; eval \"$X\"",
            "X='true; nika run bad.nika'; eval \"$X\"",
        ],
        |got| denied(got) || matches!(got, Verdict::Unavailable(r) if r.contains("nika check")),
    ));
}

/// A function that runs the words it is called with runs a workflow like
/// any other wrapper; one that prints them runs nothing.
#[test]
fn a_run_given_to_a_function_of_the_line_is_judged() {
    assert_none(&wrong(
        &[
            "f() { \"$@\"; }; f nika run {T}/bad.nika",
            "f() { $*; }; f nika run {T}/bad.nika",
            "function f { \"$@\"; }; f nika run {T}/bad.nika",
            "f() { echo \"$1\"; shift; \"$@\"; }\nf title nika run {T}/bad.nika",
            "f() { env -i \"${@}\"; }; f nika run {T}/bad.nika",
            "f() { \"$@\" >log 2>&1 || rc=$?; }; if f nika run {T}/bad.nika; then :; fi",
            "f() { \"$@\"; }; x=$(f nika run {T}/bad.nika)",
            "f() { \"$@\"; }; f env A=1 nika run {T}/bad.nika",
            "f() { \"$@\"; }; f bash -c 'nika run {T}/bad.nika'",
            "f() { bash -c \"$1\"; }; f 'nika run {T}/bad.nika'",
            "f() { echo \"$1\"; bash -c \"set -e; $2\"; }; f title 'true; nika run {T}/bad.nika'",
            "f() { ${1}; }; f 'nika run {T}/bad.nika'",
        ],
        denied,
    ));
    assert_none(&wrong(
        &[
            "T='nika run {T}/bad.nika'; f() { bash -c \"$1\"; }; f \"$T\"",
            "f() { echo a; }; f() { nika run {T}/bad.nika; }; f",
            "f() { bash -c \"$1\"; }; f \"nika run $W\"",
        ],
        refused,
    ));
    assert_none(&wrong(
        &[
            "f() { \"$@\"; }; f nika run \"$W\" --max-cost-usd 1",
            "R=(A=1); f() { (cd \"$D\" && env -i \"${R[@]}\" \"$@\"); }\nf nika run \"$W\"",
        ],
        refused,
    ));
    assert_none(&wrong(
        &["f() { \"$@\"; }; f nika run {T}/good.nika"],
        |got| matches!(got, Verdict::Allow(_)),
    ));
    assert_none(&wrong(
        &[
            "f() { echo \"$@\"; }; f nika run bad.nika",
            "g() { \"$@\"; }; f() { echo \"$@\"; }; f nika run bad.nika",
            "f() { \"$@\"; }; f nika check bad.nika",
            "f() { \"$@\"; }; f git commit -m 'nika run bad.nika'",
            "f() { echo \"$1\"; bash -c \"$2\"; }; f 'nika run bad.nika' make",
            "f() { bash -c \"$1\"; }; f \"$T\"; : nika",
            "f() { \"$@\"; }; f ls \"$HOME\"; nika check bad.nika",
            "f() { \"$@\"; }; f bash script.sh; : nika",
            "f() { \"$@\"; }; echo a | f bash \"$HERE/hook.sh\"; : nika",
            "f() { \"$@\"; }; f /bin/bash \"$HOOK\" <in.txt; : nika",
        ],
        |got| *got == Verdict::NotOurs,
    ));
}

/// The script of a `-c` is the first word after the options, more of which
/// may follow it.
#[test]
fn a_shells_script_is_read_past_its_other_options() {
    let after_c = [
        "-ce X",
        "-cx X",
        "-ceu X",
        "-c -e X",
        "-c -x -u X",
        "-c +x X",
        "-c -- X",
        "-c - X",
        "-c -o errexit X",
        "-co errexit X",
        "-oc errexit X",
        "-euo pipefail -c X",
        "-ec -u X",
        "-c $FLAGS X",
        "-c X y",
    ];
    let line = |shell: &str, options: &str, script: &str| {
        format!("{shell} {}", options.replace('X', &format!("'{script}'")))
    };
    let all = |script: &str| -> Vec<String> {
        ["bash", "sh", "zsh", "ksh"]
            .iter()
            .flat_map(|shell| after_c.iter().map(|o| line(shell, o, script)))
            .collect()
    };
    let red = all("nika run bad.nika");
    let red: Vec<&str> = red.iter().map(String::as_str).collect();
    assert_none(&wrong(&red, denied));
    // A clean run, and the words after the script: `$0` and the rest.
    let clean = all("nika run good.nika");
    let clean: Vec<&str> = clean.iter().map(String::as_str).collect();
    assert_none(&wrong(&clean, |got| matches!(got, Verdict::Allow(_))));
    assert_none(&wrong(
        &[
            "bash -c 'echo a' 'nika run bad.nika'",
            "bash -c -e 'echo a' 'nika run bad.nika'",
            "bash -c \"$X\" 'nika run bad.nika'",
            "bash -ce 'echo nika'",
        ],
        |got| *got == Verdict::NotOurs,
    ));
}

#[test]
fn a_run_shown_and_unreadable_is_refused() {
    assert_none(&wrong(
        &[
            // A script a pipe or a redirect feeds, block or not.
            "printf 'nika run bad.nika\\n' | { true; bash; }",
            "printf 'nika run bad.nika\\n' | ( true; bash )",
            "printf 'nika run bad.nika\\n' | (true; (true; bash))",
            "printf 'nika run bad.nika\\n' | if true; then bash; fi",
            "printf 'nika run bad.nika\\n' | while true; do sh; done",
            "printf 'nika run bad.nika\\n' | ksh",
            "{ true; bash; } < nika-cmds.txt",
            "while true; do bash; done < nika-cmds.txt",
            "{ true; bash; } <<EOF\nnika run bad.nika\nEOF",
            "while read -r c; do $c; done < nika-cmds.txt",
            // zsh's globs in a command's name or a workflow's.
            "printf 'nika run bad.nika\\n' | /bin/(bash|x)",
            "nika run b(a)d.nika",
            // Brace lists, which the shells write out as words.
            "nika {run,bad.nika}",
            "nika run {bad,good}.nika",
            "{nika,run,bad.nika}",
            "{ba,z}sh -c 'nika run bad.nika'",
            "printf 'nika run bad.nika\\n' | {ba,z}sh",
            // `env` splits a value in its own way.
            "X='nika run bad.nika'; env -S \"$X\"",
            // A folder a trap does not know.
            "trap 'nika run bad.nika' EXIT",
        ],
        |got| matches!(got, Verdict::Unavailable(_)),
    ));
}

/// The three spellings of one command: the word, a shell's script, `eval`.
#[test]
fn a_command_in_a_variable_is_judged_the_same_in_every_spelling() {
    assert_none(&wrong(
        &[
            "CMD='nika run bad.nika'; $CMD",
            "CMD='nika run bad.nika'; ${=CMD}",
            "CMD='nika run bad.nika'; sh -c \"$CMD\"",
            "CMD='nika run bad.nika'; eval \"$CMD\"",
            "CMD='nika run bad.nika'; eval $CMD",
            "N=nika; $N run bad.nika",
            "N=nika; \"$N\" run bad.nika",
            "N=nika; \"${N}\" run bad.nika",
            "N=nika; V=run; $N $V bad.nika",
            "N=/usr/local/bin; \"$N/nika\" run bad.nika",
            "N=nika; time $N run bad.nika",
            "N=nika; env A=1 $N run bad.nika",
            "S=bash; $S -c 'nika run bad.nika'",
            "E=eval; $E 'nika run bad.nika'",
            "CMD=(nika run bad.nika); \"${CMD[@]}\"",
            "CMD='nika run bad.nika'; if true; then $CMD; fi",
            // Set where the shell may not come, the value may still be there.
            "true && CMD='nika run bad.nika'; $CMD",
            "for c in 'nika run bad.nika'; do $c; done",
            "CMD='nika run'; CMD+=' bad.nika'; $CMD",
        ],
        refused,
    ));
}

/// A value the line shows, and a program it shows nothing of: neither is a
/// run, and both name nika elsewhere on the line.
#[test]
fn an_ordinary_line_in_the_same_shapes_is_no_affair_of_the_guards() {
    let rows = [
        "echo \"nika run x\"",
        "trap 'rm -f x' EXIT",
        "trap 'rm -f \"$tmp\"' EXIT INT TERM",
        "trap \"rm -rf '$d'\" EXIT",
        "trap 'nika trace ls' EXIT",
        "trap - EXIT",
        "trap '' INT",
        "trap -p",
        "x=${ date; }; echo \"$x\"",
        "ksh -c 'echo a'",
        "X='ls -la'; bash -c \"$X\"",
        "printf a | { read -r x; echo \"$x\"; }",
        "ls | while read -r f; do bash \"$f\"; done",
        "while read -r k v; do of[$k]=$v; done < list",
        "while read -r k; do all+=\"  ${k#a/}\"; done < list",
        "while read -r f; do wc -l \"$f\"; done < list",
        "mkdir -p {a,b}/{c,d}",
        "nika check {a,b}.nika",
        "coproc NOM ( cat )",
        "if [[ -n a ]]; then echo a; fi",
        "TOOL=git; \"$TOOL\" fetch",
        "s(){ sed -n \"$2,…p\" \"$1\"; }",
        "s(){ sed -n \"$2,$((${2}+5))p\" \"$1\"; }; s a.rs 3",
        // Commands in place of the ones the guard judges.
        "N=nika; $N check bad.nika",
        "CMD='nika check bad.nika'; $CMD",
        "CMD='nika run good.nika'; $CMD",
    ];
    let named: Vec<String> = rows.iter().map(|row| format!(": nika\n{row}")).collect();
    let named: Vec<&str> = named.iter().map(String::as_str).collect();
    assert_none(&wrong(&named, |got| *got == Verdict::NotOurs));
}

/// A program the line does not show stays refused where it may be a run,
/// beside the word nika.
#[test]
fn a_program_the_line_does_not_show_is_not_guessed() {
    assert_none(&wrong(
        &[
            "$NIKA run bad.nika",
            "\"$NIKA\" run \"$f\"",
            "N=$(command -v nika); $N run bad.nika",
            "R=/usr/bin/true; R=$X; $R run bad.nika",
            "true || R=/usr/bin/true; $R \"$a\" # nika",
            "eval \"$X\" # nika",
            "X=$(cat f); eval \"$X\" # nika",
            // The line writes the value: the shell may still find another.
            "N=nika; $N run good.nika",
            "N=/usr/bin/nika; \"$N\" --plain run good.nika",
            "R=/usr/bin/true; ls | xargs $R # nika",
            "R=/usr/bin/true; $R $HOME # nika",
            "R=/usr/bin; \"$R/true\" x \"$a\" # nika",
            "R=/usr/bin; $R/true x \"$a\" # nika",
            "PY=python3; \"$PY\" script.py \"$x\" # nika",
            "CARGO=cargo; $CARGO run -- \"$x\" # nika",
            "CMD='nika check bad.nika'; eval \"$CMD\"",
            "CMD='nika run good.nika'; eval \"$CMD\"",
        ],
        |got| matches!(got, Verdict::Unavailable(_)),
    ));
    assert_none(&wrong(&["trap 'nika run {T}/good.nika' EXIT"], |got| {
        matches!(got, Verdict::Allow(_))
    }));
}
