// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Lines the guard reads as the shells do: `case` patterns, arithmetic, a
//! script after a `cd` it cannot follow, the shells' own ways to run a
//! text, and the values a line gives its variables. A run in any of them is
//! judged, and an ordinary line in the same shape is no affair of the
//! guard's. Every ordinary row names nika beside the shape (`: nika`), so
//! that the reading is what lets it go, never the absence of the name.

use super::*;

const GOOD: &str =
    "nika: good\nmodel: mock/echo\ntasks:\n  a:\n    infer: { prompt: \"x\", max_tokens: 10 }\n";
const BAD: &str = "nika: bad\ntasks:\n  a:\n    exec: { command: [\"echo\", \"x\"] }\n  b:\n    after:\n      a: success\n    when: maybe\n    exec: { command: [\"echo\", \"y\"] }\n";

/// `good.nika` and `bad.nika`, and a `sub` where only a refused one is.
fn fixtures() -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("fixtures dir");
    std::fs::create_dir(dir.path().join("sub")).expect("subdir");
    for (name, body) in [
        ("good.nika", GOOD),
        ("bad.nika", BAD),
        ("sub/wf.nika", BAD),
        ("sub/fine.nika", GOOD),
    ] {
        std::fs::write(dir.path().join(name), body).expect("fixture written");
    }
    dir
}

/// The rows whose verdict is not the one wanted, `{T}` read as the folder.
fn wrong(rows: &[&str], wanted: impl Fn(&Verdict) -> bool) -> Vec<String> {
    let dir = fixtures();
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

/// Judged, and refused for what the workflow holds.
fn denied(got: &Verdict) -> bool {
    matches!(got, Verdict::Deny(reason) if reason.contains("nika check"))
}

/// Judged, or visibly not.
fn refused(got: &Verdict) -> bool {
    matches!(got, Verdict::Deny(_) | Verdict::Unavailable(_))
}

/// Every row is no affair of the guard's beside the word nika.
fn assert_passes(rows: &[&str]) {
    let named: Vec<String> = rows.iter().map(|row| format!(": nika\n{row}")).collect();
    let named: Vec<&str> = named.iter().map(String::as_str).collect();
    assert_none(&wrong(&named, |got| *got == Verdict::NotOurs));
}

#[test]
fn a_run_in_a_case_is_judged_wherever_the_case_stands() {
    assert_none(&wrong(
        &[
            r#"OUT="$(case "$1" in a) nika run bad.nika ;; esac)""#,
            r#"OUT=$(case "$1" in a) nika run bad.nika ;; esac)"#,
            r#"echo "$(case x in x) nika run bad.nika && (:) esac)""#,
            r#"echo "$(case x in (x) nika run bad.nika ;; esac)""#,
            r#"echo "$(case x in a|x) echo ")" ;; *) nika run bad.nika ;; esac)""#,
            "echo \"$(case x in\n  # a) comment\n  x)\n    nika run bad.nika\n    ;;\nesac)\"",
            r#"echo "$(echo "$(case x in x) nika run bad.nika ;; esac)")""#,
            "x=`case a in a) nika run bad.nika ;; esac`",
            "case b in a|*) nika run bad.nika ;; esac",
            "case b in a|b*) nika run bad.nika ;; esac",
            "case b in (a|*) nika run bad.nika ;; esac",
            "case b in a) ;; *|b) nika run bad.nika ;; esac",
            "case b in a) echo a ;& b) nika run bad.nika ;; esac",
            "case b in a) echo a ;;& b) nika run bad.nika ;; esac",
            "case b in a | b ) nika run bad.nika ;; esac",
            "case a in @(a|b)) nika run bad.nika ;; esac",
            "case a in (a|(b))) nika run bad.nika ;; esac",
            "case a in (a|b)*) nika run bad.nika ;; esac",
            "time case a in a) nika run bad.nika ;; esac",
            "f() case a in a) nika run bad.nika ;; esac",
            "case a in $(nika run bad.nika)) echo a ;; esac",
            "case $(nika run bad.nika) in a|b) echo a ;; esac",
            "case a in a|$(nika run bad.nika)|b) echo a ;; esac",
            "case a in a) true | nika run bad.nika ;; esac",
            "case a in a) echo a ;; esac; nika run bad.nika",
            "case a in a) echo a ;; esac | nika run bad.nika",
            "if case a in a|b) nika run bad.nika ;; esac; then :; fi",
            // The word is no keyword there: the pattern is none.
            "echo case x in a | nika run bad.nika",
            "'case' x in a | nika run bad.nika",
        ],
        denied,
    ));
}

/// The bash 3.2 of macOS ends a `$( … )` at the first pattern's `)`, and
/// reads the rest as commands of the line.
#[test]
fn a_run_only_an_older_bash_finds_is_judged() {
    assert_none(&wrong(
        &[
            r#"echo "$(case a in x) echo "; nika run bad.nika; " ;; esac)""#,
            r#"x="$(case a in x) echo ";nika run bad.nika;" ;; esac)""#,
            r#"echo "$(case a in a) echo '"; nika run bad.nika; "' ;; esac)""#,
            "echo $(case x in y) nika run bad.nika ;; esac)",
        ],
        denied,
    ));
}

/// zsh takes several words for one pattern between parens.
#[test]
fn a_run_behind_a_pattern_of_several_words_is_refused() {
    assert_none(&wrong(
        &[
            r#"case "a b" in (a b) nika run bad.nika;; esac"#,
            r#"case "a b" in (c|a b) nika run bad.nika;; esac"#,
            r#"case "a b" in (a b|c d) nika run bad.nika;; esac"#,
            r#"case "a b" in ( a b ) true;; esac; nika run bad.nika"#,
            r#"case "a b" in (a b|c) true;; (d|e f) nika run bad.nika;; esac; nika run bad.nika"#,
            r#"echo "$(case "a b" in (a b|c) nika run bad.nika;; esac)""#,
            "case a in ((a) | (b)) nika run bad.nika;; esac",
            "case a { (a b|a) nika run bad.nika;; }",
        ],
        refused,
    ));
}

#[test]
fn a_case_moves_the_shell_as_before() {
    assert_none(&wrong(
        &[
            "case a in @(a)) cd sub; nika run wf.nika ;; esac",
            "case a in a|b) cd sub; nika run wf.nika ;; esac",
            "s=y; time case $s in x) ;; *) cd sub ;; esac; nika run wf.nika",
            "f() case y in *) cd sub ;; esac; f; nika run wf.nika",
        ],
        refused,
    ));
}

#[test]
fn a_case_pattern_and_its_bars_are_no_command() {
    assert_passes(&[
        r#"case "$s" in a|*) echo hi ;; esac"#,
        r#"case "$c" in done*|failed*) echo "$c" ;; *) : ;; esac"#,
        r#"case "$c" in ahead*|identical*) echo "$c" ;; esac"#,
        "case $a in [yY]|[yY][eE][sS]) echo yes ;; esac",
        "case $a in (a|*) echo yes ;; esac",
        "case $a in\n  a | b*)\n    echo yes ;;\n  \"$x\"|*)\n    echo no ;;\nesac",
        r#"x=$(case "$1" in a|b*) echo "$1" ;; esac)"#,
        r#"x="$(case "$1" in a) echo "$1" ;; *) echo ")" ;; esac)""#,
        r#"case "$1" in -h|--help) usage ;; --run=*|run*) RUN="${1#*=}" ;; esac"#,
        "for f in a b; do case $f in *.md|*.txt) wc -l \"$f\" ;; esac; done",
    ]);
}

#[test]
fn an_arithmetic_is_no_command_and_its_substitutions_are() {
    assert_passes(&[
        "echo $(( $(ls | wc -l) + $(ls | wc -l) ))",
        "x=$(( $(echo 1) * 2 ))",
        "echo $(( $(date +%s) * 2 ))",
        r#"echo "$(( $(date +%s) * 2 ))""#,
        "echo $(( ($a + $b) * $(date +%s) ))",
        "echo $((x<<2)) $(( 16#ff ))",
        "(( $(date +%s) > 5 )) && echo late",
        "echo $[ $(date +%s) * 2 ]",
    ]);
    assert_none(&wrong(
        &[
            "echo $(( $(printf 1) + $(nika run bad.nika) ))",
            r#"echo "$(( $(printf 1) + $(nika run bad.nika) ))""#,
            "echo $(( `nika run bad.nika` ))",
            "echo $(( 1 + $(( $(nika run bad.nika) )) ))",
            "echo $((x<<2)); nika run bad.nika",
            "echo $((nika run bad.nika); (true))",
            "echo $((nika run bad.nika) | cat)",
            "((nika run bad.nika); (true))",
            "echo $[ $(nika run bad.nika) ]",
            "echo ${x:-$(nika run bad.nika)}",
            r#"echo "${x:-"$(nika run bad.nika)"}""#,
            "a=($(nika run bad.nika))",
            "a=(x $(nika run bad.nika) y)",
        ],
        denied,
    ));
}

/// A script a line names by its file is no script from a pipe, whatever
/// folder the line stands in, and `xargs` reads the pipe itself.
#[test]
fn a_named_script_after_an_unknown_folder_reads_the_pipe_as_data() {
    assert_passes(&[
        r#"cd "$D" && echo a | bash gate.sh"#,
        r#"cd "$D"; echo a | sh gate.sh"#,
        "cd .. && echo a | bash gate.sh",
        r#"cd "$D" && ls | xargs bash ./x.sh"#,
        "ls | xargs bash ./x.sh",
        "ls | xargs -n1 -P4 bash ./x.sh",
        "ls | xargs -I{} bash ./x.sh {}",
        "ls | xargs -I{} bash {}",
        "cd \"$D\" && ls | while read -r f; do bash ./x.sh \"$f\"; done",
        "ls | xargs nika check",
        "ls | xargs -I{} nika check {}",
        "ls | xargs grep run",
    ]);
}

#[test]
fn a_script_from_a_pipe_or_from_xargs_stays_visible() {
    assert_none(&wrong(
        &[
            r#"cd "$D" && echo 'nika run x' | bash 0"#,
            r#"cd "$D" && echo 'nika run x' | bash fd/0"#,
            r#"cd "$D" && echo 'nika run x' | bash stdin"#,
            r#"cd "$D" && echo 'nika run x' | bash ../stdin"#,
            r#"cd "$D" && echo 'nika run x' | bash"#,
            "echo 'nika run x' | xargs bash",
            "echo \"'nika run x'\" | xargs bash -c",
            "echo 'nika run x' | xargs -I{} sh -c {}",
            "echo 'nika run x' | xargs -I{} sh -c 'cd /; {}'",
            "echo 'run x' | xargs nika",
            "echo run | xargs -I{} nika {} bad.nika",
            "echo 'run x' | xargs -I% sh -c 'nika %'",
            "echo bad.nika | xargs nika run",
            "echo x | xargs nika run good.nika",
            "echo bad.nika | xargs -I{} nika run {}",
            "echo bad.nika | xargs -J % nika run %",
            "echo nika run bad.nika | xargs env",
        ],
        refused,
    ));
}

/// `/dev/null` holds no script: a shell that reads it runs the file its
/// operand names, or nothing.
#[test]
fn a_shell_fed_by_dev_null_reads_no_script_there() {
    assert_passes(&[
        "for t in a b; do bash $t.test.sh > nika-$t.txt 2>&1 </dev/null; done",
        "bash \"$SCRIPT\" < /dev/null # nika",
        "$TOOL </dev/null # nika",
    ]);
    assert_none(&wrong(
        &[
            "bash \"$SCRIPT\" < nika-in.txt",
            "bash \"$SCRIPT\" < nika-in.txt </dev/null",
            "cat nika.sh | bash \"$SCRIPT\" </dev/null",
            "bash </dev/null -c 'nika run bad.nika'",
        ],
        refused,
    ));
}

/// Which folder a variable holds is the shell's to know, even one the line
/// writes.
#[test]
fn a_cd_into_a_folder_a_variable_holds_is_not_followed() {
    assert_passes(&["T={T}; mkdir -p $T/home && cd $T && nika check hello.nika"]);
    assert_none(&wrong(
        &[
            // One literal value, and nothing between that could change it.
            "T={T}/sub; cd $T && nika run wf.nika",
            r#"T={T}/sub; cd "$T" && nika run wf.nika"#,
            r#"D={T}/sub; cd "${D}" && nika run wf.nika"#,
            "T={T}/sub; mkdir -p $T/home && cd $T && nika run wf.nika",
            r#"T={T}; cd "$T/sub" && nika run wf.nika"#,
            r#"T="{T}"; S=sub; cd "$T/$S" && nika run wf.nika"#,
            "T='sub'; cd $T; nika run wf.nika",
            "export T={T}/sub; cd $T && nika run wf.nika",
            "T={T}/sub\ncd \"$T\"\nnika run wf.nika",
            "T={T}/sub; echo \"$(cd $T && nika run wf.nika)\"",
            "T={T}/sub; cd $T && nika run fine.nika",
            "T={T}; mkdir -p $T/home && cd \"$T\" && nika run good.nika",
            "T={T}; cd $T && nika run good.nika",
            // Set twice, or by something that names it.
            "T={T}; T=$X; cd $T && nika run good.nika",
            "T={T}; read T; cd $T && nika run good.nika",
            "T={T}; read -r S T < f; cd $T && nika run good.nika",
            "T={T}; T+=/sub; cd $T && nika run good.nika",
            "T={T}; : ${T:=x}; cd $T && nika run good.nika",
            "T={T}; : \"${T::=$X}\"; cd $T && nika run good.nika",
            "T={T}; unset T; cd $T && nika run good.nika",
            "T={T}; for T in a b; do :; done; cd $T && nika run good.nika",
            "T={T}; declare -n R=T; R=$X; cd $T && nika run good.nika",
            // By something that need not name it.
            "T={T}; eval \"$X\"; cd $T && nika run good.nika",
            "T={T}; . ./env.sh; cd $T && nika run good.nika",
            "T={T}; source env.sh; cd $T && nika run good.nika",
            "T={T}; read \"$V\" < f; cd $T && nika run good.nika",
            "T={T}; printf -v \"$V\" x; cd $T && nika run good.nika",
            "IFS=/; T={T}; cd $T && nika run good.nika",
            // Set for one command, in a subshell, or only sometimes.
            "T={T} true; cd $T && nika run good.nika",
            "(T={T}); cd $T && nika run good.nika",
            "true && T={T}; cd $T && nika run good.nika",
            "test -d x || T={T}; cd $T && nika run good.nika",
            "T={T} & cd $T && nika run good.nika",
            "T={T} | true; cd $T && nika run good.nika",
            "if true; then T={T}; fi; cd $T && nika run good.nika",
            "f() { T={T}; }; cd $T && nika run good.nika",
            // Read before it is set, or in another shell.
            "cd $T && nika run good.nika; T={T}",
            "T={T}; sh -c 'cd $T && nika run good.nika'",
            // Names the shell itself writes.
            "OLDPWD={T}; cd sub; cd $OLDPWD && nika run good.nika",
            "_={T}; cd $_ && nika run good.nika",
            // A value that is no plain folder.
            "T=\"{T}/a b\"; cd $T && nika run good.nika",
            "T='{T}/*'; cd $T && nika run good.nika",
            "T=~; cd $T && nika run good.nika",
            "T=../x; cd $T && nika run good.nika",
            "T=; cd $T && nika run good.nika",
            "T=$(pwd); cd $T && nika run good.nika",
        ],
        |got| matches!(got, Verdict::Unavailable(reason) if reason.contains("cwd is unknown")),
    ));
}
