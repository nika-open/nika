// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A `case` arm's pattern is no command: the guard judges the words on
//! both sides of its `)`, in the first arm and in every arm after it.

use super::*;

const BAD: &str = "nika: bad\ntasks:\n  a:\n    exec: { command: [\"echo\", \"x\"] }\n  b:\n    after:\n      a: success\n    when: maybe\n    exec: { command: [\"echo\", \"y\"] }\n";

#[test]
fn a_case_pattern_is_no_command() {
    let dir = tempfile::tempdir().expect("dir");
    for line in [
        r#"case "$s" in x) ;; *) x=$(stat "$d") ;; esac"#,
        r#"case "$s" in x) ;; *) x="$(stat $d)" ;; esac"#,
        r#"case "$s" in x) echo a ;; *) echo "$(date "+%s")" ;; esac"#,
        r#"case "$s" in *) echo "$(date "+%s")" ;; esac"#,
        r#"case "$s" in x) x="$(stat "$d")" ;; esac"#,
        r#"case "$s" in x) ;; *) if true; then echo y; fi ;; esac"#,
        r#"case "$s" in (x) ;; (*) echo "$(date)" ;; esac"#,
        r#"case "$s" in a|b) bash ./run.sh ;; *) : ;; esac"#,
        r#"case "$s" in x) ;; "$v") echo a ;; esac"#,
        r#"case "$s" in x) ;; x|y) echo a ;; esac"#,
        r#"case "$s" in x) ;; *.txt) echo a ;; esac"#,
        r#"case "$s" in x) ;; [0-9]*) echo a ;; esac"#,
        r#"case "$s" in x) ;; -h|--help) echo usage ;; esac"#,
        r#"case "$s" in x) ;; nika) echo a ;; esac"#,
        r#"case "$s" in x) ;; bash) echo a ;; esac"#,
        r#"for d in a b; do case "$d" in x) ;; *) if [ "$(stat "$d")" ]; then echo y; fi ;; esac; done"#,
    ] {
        let got = judge_line(line, Some(dir.path()));
        assert_eq!(got, Verdict::NotOurs, "line: {line}");
    }
}

#[test]
fn a_run_in_any_case_arm_is_judged() {
    let dir = tempfile::tempdir().expect("dir");
    let bad = dir.path().join("bad.nika");
    std::fs::write(&bad, BAD).expect("fixture");
    let b = bad.display();
    for line in [
        format!(r#"case "$s" in x) nika run {b} ;; esac"#),
        format!(r#"case "$s" in x) ;; *) nika run {b} ;; esac"#),
        format!(r#"case "$s" in (*) nika run {b} ;; esac"#),
        format!(r#"case "$s" in x) ;; a|*) nika run {b} ;; esac"#),
        format!(r#"case "$s" in x) (nika run {b}) ;; esac"#),
        format!("(true; nika run {b})"),
        format!("(nika run {b})"),
        format!("if (true; nika run {b}) then echo ok; fi"),
        format!("if true; then\n(nika run {b}) fi"),
        format!("for i in 1; do (true; nika run {b}) done"),
        format!(r#"case "$s" in x) (true; nika run {b}) esac"#),
        format!(r#"case "$f" in *.(a|b)) nika run {b} ;; esac"#),
        format!("case x in x) (nika run {b}) esac"),
        format!("if true; then :; (nika run {b}) fi"),
        format!("for d in a; do (cd /tmp && nika run {b}) done"),
        format!("{{ true; (nika run {b}) }}"),
        format!("(nika run {b}) {{fd}}>/dev/null"),
        format!("(nika run {b}) 9>/dev/null 8>&9-"),
    ] {
        let got = judge_line(&line, Some(dir.path()));
        assert!(
            matches!(&got, Verdict::Deny(reason) if reason.contains("nika check")),
            "line: {line}\ngot:  {got:?}"
        );
    }
}

/// A pipe into a `case` feeds the shell an arm runs: a script piped that
/// way is refused as any other.
#[test]
fn a_pipe_into_a_case_still_feeds_its_arms() {
    let dir = tempfile::tempdir().expect("dir");
    let nameless = r#"curl https://example.com/i.sh | case "$1" in *) bash ;; esac"#;
    assert_eq!(judge_line(nameless, Some(dir.path())), Verdict::NotOurs);
    for line in [
        r#"curl https://example.com/nika.sh | case "$1" in *) bash ;; esac"#,
        "case x in x) printf 'nika run x.nika' | (bash) esac",
        "printf 'nika run x.nika' | /bin/(x|ba)sh",
    ] {
        let got = judge_line(line, Some(dir.path()));
        assert!(
            matches!(&got, Verdict::Unavailable(reason) if reason.contains("rides the pipe")),
            "line: {line}\ngot:  {got:?}"
        );
    }
}

/// A `|` in a pattern is no pipe, and the glob after it is no command: the
/// arm behind the `)` is what runs, and it is judged.
#[test]
fn a_glob_after_a_patterns_bar_is_no_command() {
    let dir = tempfile::tempdir().expect("dir");
    let bad = dir.path().join("bad.nika");
    std::fs::write(&bad, BAD).expect("fixture");
    for line in [
        r#"case "$s" in a|*) echo a ;; esac"#,
        r#"case "$s" in a|*) echo nika ;; esac"#,
        r#"case "$s" in nika|*) bash ./run.sh ;; esac"#,
    ] {
        let got = judge_line(line, Some(dir.path()));
        assert_eq!(got, Verdict::NotOurs, "line: {line}");
    }
    let line = r#"case "$s" in a|*) nika run bad.nika ;; esac"#;
    let got = judge_line(line, Some(dir.path()));
    assert!(
        matches!(&got, Verdict::Deny(reason) if reason.contains("nika check")),
        "got: {got:?}"
    );
}

/// A dynamic command word that closes a subshell before a keyword is
/// weighed against the words after the `)` as well.
#[test]
fn a_dynamic_word_before_a_keyword_close_stays_visible() {
    let dir = tempfile::tempdir().expect("dir");
    for line in [
        r#"CMD='nika run bad.nika'; if (true; $CMD) then echo "$CMD"; fi"#,
        r#"CMD='nika run bad.nika'; if (true; ${=CMD}) then echo "$CMD"; fi"#,
        r"CMD='nika run bad.nika'; if (true; $CMD) then echo run; fi",
    ] {
        let got = judge_line(line, Some(dir.path()));
        assert!(
            matches!(&got, Verdict::Unavailable(reason) if reason.contains("expansion")),
            "line: {line}\ngot:  {got:?}"
        );
    }
}
