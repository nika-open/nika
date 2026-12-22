// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Lines a real shell starts a refused run from, though a value, a comment
//! or a job in the background makes them look like another. Each was run in
//! bash 3.2, bash 5, zsh and dash, and starts it in one of them at least.

use super::*;

const GOOD: &str =
    "nika: good\nmodel: mock/echo\ntasks:\n  a:\n    infer: { prompt: \"x\", max_tokens: 10 }\n";
const BAD: &str = "nika: bad\ntasks:\n  a:\n    exec: { command: [\"echo\", \"x\"] }\n  b:\n    after:\n      a: success\n    when: maybe\n    exec: { command: [\"echo\", \"y\"] }\n";
const PAID: &str = "nika: paid\nmodel: openai/gpt-4o-mini\npermits: {}\ntasks:\n  say: { infer: { prompt: \"hello\", max_tokens: 40 } }\n";

/// zsh keeps a value that holds a blank in one word.
const A_VALUE_WITH_A_BLANK: &[&str] = &[
    "N='{T}/a b/nika'; $N run bad.nika",
    "N=\"{T}/a b/nika\"; $N run paid.nika",
    "N='{T}/a b/nika' && $N run bad.nika",
    "N='{T}/a b/nika'; env $N run bad.nika",
    "N='{T}/a b/nika'; timeout 5 $N run bad.nika",
    "N='{T}/a b/nika'; if true; then $N run bad.nika; fi",
    "N='{T}/a b/nika'; nohup $N run bad.nika",
    "N='{T}/a b/nika'; X=$($N run bad.nika)",
    "N='{T}/a b/nika'; command $N run bad.nika",
    "N='{T}/a b/nika'; ${N} run bad.nika",
    "export N='{T}/a b/nika'; $N run bad.nika",
    "N='{T}/a b/nika'\n$N check good.nika && $N run bad.nika",
    "N='{T}/a b/nika'\n$N --plain run bad.nika",
    "N='{T}/a b/nika'; time $N run bad.nika",
    "N=\"{T}/a b/nika\"\n$N run bad.nika",
    "N=\"{T}/a b/nika\"\n$N run paid.nika",
    "N=\"{T}/a b/nika\"; f() { $N run bad.nika; }; f",
    "N=\"{T}/a b/nika\"; for f in bad.nika; do $N run \"$f\"; done",
    "N=\"{T}/a b/nika\"; $N run bad.nika 2>&1 | tail -3",
    "N=\"{T}/a b/nika\"; $N run bad.nika > log 2>&1 &",
    "D=\"{T}/a b\"; $D/nika run bad.nika",
    "N='{T}/a b/nika'; xargs $N run <<< bad.nika",
    "N='{T}/a b/nika'; find . -name bad.nika -maxdepth 1 -exec $N run {} \\;",
    "N='{T}/a b/nika'; exec $N run bad.nika",
    "N='{T}/a b/nika'; { $N run bad.nika; }",
    "N='{T}/a b/nika'; ( $N run bad.nika )",
    "N='{T}/a b/nika'; ! $N run bad.nika",
];

/// An apostrophe or a paren in the comment right after an array's `(`.
const A_COMMENT_THAT_TOUCHES_THE_ARRAY: &[&str] = &[
    "files=(# don't\n  a\n)\nnika run bad.nika",
    "files=(# the old list (gone\n  a\n)\nnika run bad.nika",
    "declare -a files=(# it's\n a\n)\nnika run bad.nika",
    "files+=(# it's\n a\n)\nnika run bad.nika",
    "files=(#it's\n a\n); nika run bad.nika",
    "arr=(# it's a list\n  one\n  two\n)\nfor x in \"${arr[@]}\"; do nika run bad.nika; done",
    "arr=(# (old\n  one\n)\nnika run bad.nika",
    "local arr=(# it's\n  one\n)\nnika run bad.nika",
    "declare -A m=(# it's\n  [a]=b\n)\nnika run bad.nika",
    "if true; then arr=(# it's\n a\n); fi; nika run bad.nika",
    "f() { arr=(# it's\n a\n); }; nika run bad.nika",
    "x=$(arr=(# it's\n a\n); nika run bad.nika)",
    "bash -c \"arr=(# it's\n a\n); nika run bad.nika\"",
    "bash -c 'arr=(# a \"quote\n a\n); nika run bad.nika'",
    "arr=(# cost $5 (each\n a\n)\nnika run paid.nika",
];

/// An escaped blank ends no word, nor does one in a glob's group (zsh): the
/// `#` after it opens no comment, and the array closes where it seems to.
const A_HASH_INSIDE_A_WORD_OF_THE_ARRAY: &[&str] = &[
    "arr=(a\\\n#$(nika run bad.nika)\n)",
    "arr=(a\\\n\\\n#`nika run bad.nika`\n)",
    "arr=(a\\ #$(nika run bad.nika)\n)",
    "arr=(a'\n'#$(nika run bad.nika)\n)",
    "arr=(a\\\n#b)\nnika run bad.nika\ncase x in x) ;; esac",
    "arr=(a\\ #b)\nnika run bad.nika\ncase x in x) ;; esac",
    "x=$(arr=(a\\ #b)\nnika run bad.nika\ncase x in x) ;; esac)",
    "arr=(a \\\n#b)\n)\nnika run bad.nika",
    "arr=(a( #$(nika run bad.nika)\n))",
    "arr=(a( #b))\nnika run bad.nika\ncase x in x) ;; esac",
];

/// The whole list runs in a shell of its own: the assignment stays there.
const AN_ASSIGNMENT_IN_THE_BACKGROUND: &[&str] = &[
    "D=sub && true & cd $D; nika run flop.nika",
    "D=sub && mkdir -p sub & cd $D && nika run flop.nika",
    "D=sub && true & cd \"$D\" ; nika run flop.nika",
    "D=sub || true & cd \"$D\"; nika run flop.nika",
    "D=sub && true & cd \"$D\"; nika run flop.nika",
    "D=sub && mkdir -p sub & cd \"$D\" && nika run flop.nika",
];

/// Something else sets the variable: an attached `-v` or `-a`, a sourced
/// file wherever its command stands.
const A_VARIABLE_SET_ANOTHER_WAY: &[&str] = &[
    "X=echo; printf -vX nika; $X run bad.nika",
    "X=echo; read -aX <<< nika; $X run bad.nika",
    "X=echo; time . ./sub/set.sh; $X run bad.nika",
    "X=echo; emulate sh -c \". ./sub/set.sh\"; $X run bad.nika",
    "X=echo; Y=1 . ./sub/set.sh; $X run bad.nika",
    "X=echo; noglob . ./sub/set.sh; $X run bad.nika",
    "X=echo; - . ./sub/set.sh; $X run bad.nika",
    "X=echo; repeat 1 . ./sub/set.sh; $X run bad.nika",
    "X=echo; if [[ -d sub ]] . ./sub/set.sh; $X run bad.nika",
    "X=echo; s=source; $s sub/set.sh; $X run bad.nika",
    "X=echo; s=.; $s sub/set.sh; $X run bad.nika",
    "X=echo; $S sub/set.sh; $X run bad.nika",
    "X=echo; time . sub/set.sh; $X run bad.nika",
    "X=echo; trap '. sub/set.sh' DEBUG; :; $X run bad.nika",
    "X=echo; a=(1) . sub/set.sh; $X run bad.nika",
    "X=echo; print -vX nika; $X run bad.nika",
    "X=echo; printf -vX %s nika; \"$X\" run bad.nika",
    "X=echo; read -raX <<< nika; $X run bad.nika",
];

/// A program from the environment, one of nika's own options, then `run`.
/// None of these lines names nika.
const A_RUN_BEHIND_AN_OPTION: &[&str] = &[
    "\"$NB\" --plain run \"$F\"",
    "\"$NB\" --color never run \"$F\"",
    "\"$NB\" --plain run",
    "cd only && \"$NB\" --plain run",
    "cd only && \"$NB\" --ascii run",
    "timeout 9 \"$NB\" --plain run \"$F\"",
    "if ! \"$NB\" --plain run \"$F\"; then exit 1; fi",
    "sh -c '\"$NB\" --plain run \"$F\"'",
    "bash -lc '\"$NB\" --plain run \"$F\"'",
    "out=$(\"$NB\" --plain run \"$F\"); echo \"$out\"",
    "\"$NB\" --plain run \"$F\" 2>&1 | tail -5",
    "cat \"$F\" | \"$NB\" --plain run -",
    "eval \"$NB --plain run $F\"",
    "sh -c \"$NB --plain run $F\"",
    "echo \"$F\" | xargs \"$NB\" --plain run",
    "echo \"$F\" | xargs -n1 \"$NB\" --plain run",
    "find . -maxdepth 1 -name \"$F\" -exec \"$NB\" --plain run {} \\;",
    "for f in $F; do \"$NB\" --plain run \"$f\"; done",
    "run() { \"$NB\" --plain run \"$1\"; }; run \"$F\"",
    "env X=1 \"$NB\" --plain run \"$F\"",
    "$NB\\\n --plain\\\n run\\\n $F",
    "B=\"$NB\"; \"$B\" --plain run \"$F\"",
];

/// The lines whose verdict is not a refusal, `{T}` read as a folder where
/// `flop.nika` is refused and the `flop.nika` of its `sub` is not.
fn let_through(rows: &[&str]) -> Vec<String> {
    let dir = tempfile::tempdir().expect("fixtures dir");
    std::fs::create_dir_all(dir.path().join("sub")).expect("folder");
    for (name, body) in [
        ("good.nika", GOOD),
        ("bad.nika", BAD),
        ("paid.nika", PAID),
        ("flop.nika", BAD),
        ("sub/flop.nika", GOOD),
    ] {
        std::fs::write(dir.path().join(name), body).expect("fixture");
    }
    let folder = dir.path().display().to_string();
    rows.iter()
        .filter_map(|row| {
            let got = judge_line(&row.replace("{T}", &folder), Some(dir.path()));
            let refused = matches!(got, Verdict::Deny(_) | Verdict::Unavailable(_));
            (!refused).then(|| format!("{row}\n    got {got:?}"))
        })
        .collect()
}

#[test]
fn a_run_a_shell_starts_is_refused_whatever_the_line_looks_like() {
    for rows in [
        A_VALUE_WITH_A_BLANK,
        A_COMMENT_THAT_TOUCHES_THE_ARRAY,
        A_HASH_INSIDE_A_WORD_OF_THE_ARRAY,
        AN_ASSIGNMENT_IN_THE_BACKGROUND,
        A_VARIABLE_SET_ANOTHER_WAY,
        A_RUN_BEHIND_AN_OPTION,
        // An empty delimiter: the body ends at the first empty line.
        &["cat <<\"\"\nit's\n\nnika run bad.nika"],
    ] {
        let wrong = let_through(rows);
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }
}

/// What never closes may hide a command: refused beside the word nika, and
/// no affair of the guard's on any other line.
#[test]
fn a_line_that_never_closes_what_it_opens_is_unreadable() {
    let dir = tempfile::tempdir().expect("dir");
    for line in [
        "echo 'a",
        "echo \"a",
        "echo \"a\\\"",
        "echo $'a",
        "echo `a",
        "echo $(a",
        "echo ${a",
        "echo $[ 1",
        "cat <(a",
        "files=(a",
        "files=(a # )",
        "cat <<'E",
        "echo \"$(echo 'a)\"",
    ] {
        let named = format!(": nika\n{line}");
        let got = judge_line(&named, Some(dir.path()));
        assert!(
            matches!(&got, Verdict::Unavailable(why) if why.contains("never closes")),
            "{line}: {got:?}"
        );
        assert_eq!(
            judge_line(line, Some(dir.path())),
            Verdict::NotOurs,
            "{line}"
        );
    }
    for line in [
        "echo 'a' \"b\" $'c' `d` $(e) ${f} $[ 1 ] <(g)",
        "files=(# it's\n a\n); echo \"${files[@]}\"",
        "echo it\\'s # don't",
        "cat <<E\nit's\nE",
    ] {
        let named = format!(": nika\n{line}");
        assert_eq!(
            judge_line(&named, Some(dir.path())),
            Verdict::NotOurs,
            "{line}"
        );
    }
}

/// What a quote of an array holds opens nothing after it: the line goes on.
#[test]
fn a_quoted_item_of_an_array_opens_nothing() {
    let dir = tempfile::tempdir().expect("dir");
    std::fs::write(dir.path().join("bad.nika"), BAD).expect("fixture");
    std::fs::write(dir.path().join("good.nika"), GOOD).expect("fixture");
    for array in [
        "arr+=('$(')",
        "arr=('b c' $'`')",
        "arr=(\"it's\" '$(' \"isn't\")",
        "arr=(# don't use $(\n '`'\n)",
        "arr=($'it\\'s $(' b)",
    ] {
        for tail in ["nika check bad.nika || true", "nika check good.nika"] {
            let line = format!("{array}\n{tail}");
            let got = judge_line(&line, Some(dir.path()));
            assert!(!got.refuses(), "{line}: {got:?}");
        }
        let line = format!("{array}\nnika run bad.nika");
        let got = judge_line(&line, Some(dir.path()));
        assert!(matches!(got, Verdict::Deny(_)), "{line}: {got:?}");
    }
    for line in [
        "arr=('a' $(nika run bad.nika) 'b')",
        "arr=(\"it's $(nika run bad.nika) isn't\")",
        "arr=(\"${x:-\"it's $(nika run bad.nika) isn't\"}\")",
        "arr=(it\\'s \"$(nika run bad.nika)\" isn\\'t)",
        "arr=($'it\\'s' `nika run bad.nika` 'b')",
        // bash reads a subscript as an arithmetic: its quotes hide nothing.
        "arr=(['$(nika run bad.nika)']=1)",
        "arr=([$'$(nika run bad.nika)']=1)",
        "arr=('b' ['a]='$(nika run bad.nika)'b']=1)",
        "arr=(# it's\n $(nika run bad.nika) # isn't\n)",
        "arr=(a \\\n# it's\n $(nika run bad.nika) # isn't\n)",
        "arr=(${x:-$(nika run bad.nika)} 'b')",
        "arr=('a' <(nika run bad.nika) 'b')",
        "arr=(<(cat <<E\nit's\nE\n) $(nika run bad.nika) 'b')",
    ] {
        let got = judge_line(line, Some(dir.path()));
        assert!(matches!(got, Verdict::Deny(_)), "{line}: {got:?}");
    }
}

/// A variable with more values than the guard tries: no opinion where none
/// of them makes a text that could start a run, and the true reason where
/// one does.
#[test]
fn more_values_than_the_guard_tries_are_refused_only_near_a_run() {
    let words = (0..20).fold(String::new(), |line, n| format!("{line} w{n}"));
    let judged = |line: &str| judge_line(&format!(": nika; {line}"), None);
    for body in ["sh -c \"echo $i\"", "sh -c \"npm run $i\"", "$i --version"] {
        let line = format!("for i in{words}; do {body}; done");
        assert_eq!(judged(&line), Verdict::NotOurs, "{line}");
    }
    for (value, body) in [
        ("'nika run bad.nika'", "sh -c \"$i\""),
        ("'nika r'", "sh -c \"${i}un bad.nika\""),
        ("'ka run bad.nika'", "sh -c \"ni$i\""),
        ("'nik? run bad.nika'", "sh -c \"$i\""),
        ("'n{ika,} run bad.nika'", "sh -c \"$i\""),
        ("'$N run bad.nika'", "sh -c \"$i\""),
        ("'nika run bad.nika'", "$i"),
        ("nika", "$i \"bad.nika\""),
    ] {
        let line = format!("for i in{words} {value}; do {body}; done");
        let got = judged(&line);
        assert!(
            matches!(&got, Verdict::Unavailable(why) if why.contains("more values than the guard tries")),
            "{line}: {got:?}"
        );
    }
}

/// The values of a line are read within a bound, whatever they add up to,
/// and a word past it is refused with the reason.
#[test]
fn values_past_the_bound_are_refused_and_quickly() {
    let many = |head: &str, part: &str, times: usize, tail: &str| {
        format!(": nika\n{head}{}{tail}", part.repeat(times))
    };
    let half = "a".repeat(50_000);
    for line in [
        many("x=aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa; ", "$x", 50_000, ""),
        many("", "X+=(aaaa);", 10_000, " \"${X[@]}\""),
        many("", "X+=aaaa;", 50_000, " $X"),
        many(&format!("x={half}; "), "$x;", 20_000, ""),
        many(&format!("x={half}; "), "bash -c \"$x\";", 5_000, ""),
    ] {
        let got = quickly(&line);
        assert!(
            matches!(&got, Verdict::Unavailable(why) if why.contains("too long to read")),
            "{}: {got:?}",
            &line[..60]
        );
    }
    for line in [
        many("x=1; x=2; ", "$x", 50_000, ""),
        many("", "x=a;", 25_000, " $x"),
        many("for x in", " a", 50_000, "; do $x; done"),
    ] {
        let got = quickly(&line);
        assert!(
            matches!(&got, Verdict::Unavailable(why) if why.contains("more values than the guard tries")),
            "{}: {got:?}",
            &line[..60]
        );
    }
    // Each value is read twice in the one before it: the reason starts with
    // the outer value, and stops where a hook's answer must.
    let chain = (0..60).fold(String::from(": nika\n"), |line, n| {
        let next = format!("bash -c \"$X{}\"", n + 1);
        format!("{line}X{n}='{next}; {next}'; ")
    }) + "bash -c \"$X0\"";
    let got = quickly(&chain);
    assert!(
        matches!(&got, Verdict::Unavailable(why) if why.starts_with("`$X0` rides an expansion")),
        "{got:?}"
    );
}

/// The verdict on a line the guard must judge in milliseconds; the bound
/// leaves room for a debug build on a loaded machine.
fn quickly(line: &str) -> Verdict {
    let started = std::time::Instant::now();
    let got = judge_line(line, None);
    let took = started.elapsed();
    assert!(took.as_secs() < 5, "{}: {took:?}", &line[..60]);
    got
}
