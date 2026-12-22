// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The guard verb's test plane — the bypass matrix (every shell form the
//! judge must refuse or judge, never silently allow), the payload and
//! dialect shapes, the stdin cap, and the end-to-end `evaluate()` runs.
//! Split out of `guard.rs` at the 1500-LOC file wall (2026-07-31 · the
//! tests.rs sibling convention).

use std::time::{Duration, Instant};

use super::*;

const GOOD: &str =
    "nika: good\nmodel: mock/echo\ntasks:\n  a:\n    infer: { prompt: \"x\", max_tokens: 10 }\n";
const BAD: &str = "nika: bad\ntasks:\n  a:\n    exec: { command: [\"echo\", \"x\"] }\n  b:\n    after:\n      a: success\n    when: maybe\n    exec: { command: [\"echo\", \"y\"] }\n";
const PRICED: &str = "nika: priced\nmodel: openai/gpt-4o-mini\ntasks:\n  a:\n    infer: { prompt: \"x\", max_tokens: 10 }\n";

/// What a matrix row expects — `Deny`/`Unavailable` carry a needle
/// the reason must contain.
#[derive(Debug)]
enum Want {
    NotOurs,
    Allow,
    Deny(&'static str),
    Unavailable(&'static str),
}

fn fixtures() -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("fixtures dir");
    let w = |name: &str, body: &str| {
        std::fs::write(dir.path().join(name), body).expect("fixture written");
    };
    w("good.nika", GOOD);
    w("bad.nika", BAD);
    w("priced.nika", PRICED);
    w("my wf.nika", BAD);
    w("broken.nika", "nika: v1\nworkflow: oops\n");
    for sub in ["sole_bad", "sole_good", "multi", "empty"] {
        std::fs::create_dir(dir.path().join(sub)).expect("subdir");
    }
    w("sole_bad/bad.nika", BAD);
    w("sole_good/good.nika", GOOD);
    w("multi/good.nika", GOOD);
    w("multi/bad.nika", BAD);
    dir
}

fn assert_want(want: &Want, got: &Verdict, line: &str) {
    let ok = match (want, got) {
        (Want::NotOurs, Verdict::NotOurs) | (Want::Allow, Verdict::Allow(_)) => true,
        (Want::Deny(needle), Verdict::Deny(reason))
        | (Want::Unavailable(needle), Verdict::Unavailable(reason)) => reason.contains(needle),
        _ => false,
    };
    assert!(ok, "line: {line}\nwant: {want:?}\ngot:  {got:?}");
}

/// One matrix row: the line, the fixture SUBDIR the payload claims
/// as cwd, the expected verdict.
type Row = (String, &'static str, Want);

/// The 21 bypasses of the regex era (P0-15), first half — the
/// invocation-shape tricks (paths · wrappers · chains · resume).
/// `d` is the fixture root.
fn bypass_cases(d: &str) -> Vec<Row> {
    vec![
        (
            format!("nika run {d}/bad.nika"),
            "empty",
            Want::Deny("nika check"),
        ),
        (
            format!("/usr/local/bin/nika run {d}/bad.nika"),
            "empty",
            Want::Deny("nika check"),
        ),
        // The cargo target name IS the same binary: a dev-shop agent
        // invoking the debug build rode past the guard as no-opinion
        // (gauntlet 08-01 — the uncapped-priced-run deny never fired).
        (
            format!("nika-cli run {d}/bad.nika"),
            "empty",
            Want::Deny("nika check"),
        ),
        (
            format!("/tmp/target/debug/nika-cli run {d}/bad.nika"),
            "empty",
            Want::Deny("nika check"),
        ),
        (
            format!("nika --plain run {d}/bad.nika"),
            "empty",
            Want::Deny("nika check"),
        ),
        (
            format!("nika --color never run {d}/bad.nika"),
            "empty",
            Want::Deny("nika check"),
        ),
        (
            format!("sh -c 'nika run {d}/bad.nika'"),
            "empty",
            Want::Deny("nika check"),
        ),
        (
            format!("bash -lc 'nika run {d}/bad.nika'"),
            "empty",
            Want::Deny("nika check"),
        ),
        (
            format!("bash +c 'nika run {d}/bad.nika'"),
            "empty",
            Want::Deny("nika check"),
        ),
        (
            format!("cd {d} && nika run bad.nika"),
            "empty",
            Want::Deny("nika check"),
        ),
        (
            format!("cd {d}; nika run \"my wf.nika\""),
            "empty",
            Want::Deny("nika check"),
        ),
        (
            "nika run \"$WF\"".to_owned(),
            "empty",
            Want::Unavailable("variable"),
        ),
        (
            "nika run *.nika".to_owned(),
            "empty",
            Want::Unavailable("glob"),
        ),
        (
            format!("nika run {d}/good.nika && nika run {d}/bad.nika"),
            "empty",
            Want::Deny("nika check"),
        ),
        (
            format!("nika run {d}/good.nika; nika run {d}/bad.nika"),
            "empty",
            Want::Deny("nika check"),
        ),
        (
            format!("echo hi | nika run {d}/bad.nika"),
            "empty",
            Want::Deny("nika check"),
        ),
        (
            format!("nika run {d}/bad.nika --resume t.ndjson"),
            "empty",
            Want::Deny("nika check"),
        ),
        (
            format!("nika run {d}/missing.nika"),
            "empty",
            Want::Unavailable("read"),
        ),
    ]
}

/// The bypasses' second half — the indirection tricks (env prefixes
/// · cd tracking · the bare lazy door). `sb` is the sole-bad subdir
/// (the cd-then-bare row needs it spelled in the line).
fn indirection_cases(sb: &str) -> Vec<Row> {
    vec![
        ("nika run".to_owned(), "sole_bad", Want::Deny("nika check")),
        (
            "nika run".to_owned(),
            "empty",
            Want::Unavailable("no workflow"),
        ),
        ("nika run".to_owned(), "multi", Want::Unavailable("several")),
        // `--help` prints and exits — allowed everywhere, file or no file,
        // one workflow or many (the guard never stands between a user and
        // the flag reference · measured by three personas 2026-09-02).
        ("nika run --help".to_owned(), "multi", Want::Allow),
        ("nika run -h".to_owned(), "empty", Want::Allow),
        ("nika run --version".to_owned(), "multi", Want::Allow),
        (
            "nika run bad.nika --help".to_owned(),
            "sole_bad",
            Want::Allow,
        ),
        (
            "cd $SOMEWHERE && nika run bad.nika".to_owned(),
            "empty",
            Want::Unavailable("cd"),
        ),
        (
            "FOO=bar nika run".to_owned(),
            "sole_bad",
            Want::Deny("nika check"),
        ),
        (
            "env FOO=bar nika run".to_owned(),
            "sole_bad",
            Want::Deny("nika check"),
        ),
        (
            format!("cd {sb} && nika run"),
            "empty",
            Want::Deny("nika check"),
        ),
    ]
}

/// The fail-open cohort, first half (audit 2026-07-31): the
/// DISPATCH shapes that silently folded to `NotOurs` — attached
/// `-c` scripts, control-flow openers, value-free wrappers, `eval`,
/// a dynamic command word, the stdin/expression executors. Every
/// one must JUDGE or degrade VISIBLY — never the silent `{}`.
fn failopen_cases(d: &str) -> Vec<Row> {
    vec![
        // Finding 1 · the attached `-c` forms (real getopt semantics).
        (
            format!("sh -c'nika run {d}/bad.nika'"),
            "empty",
            Want::Deny("nika check"),
        ),
        (
            format!("bash -xc'nika run {d}/bad.nika'"),
            "empty",
            Want::Deny("nika check"),
        ),
        // Finding 2 · group/body openers strip and re-dispatch.
        (
            format!("( nika run {d}/bad.nika )"),
            "empty",
            Want::Deny("nika check"),
        ),
        (
            format!("if true; then nika run {d}/bad.nika; fi"),
            "empty",
            Want::Deny("nika check"),
        ),
        (
            format!("! nika run {d}/bad.nika"),
            "empty",
            Want::Deny("nika check"),
        ),
        // Finding 2 · the value-free wrappers unwrap to the command.
        (
            format!("time nika run {d}/bad.nika"),
            "empty",
            Want::Deny("nika check"),
        ),
        (
            format!("command nika run {d}/bad.nika"),
            "empty",
            Want::Deny("nika check"),
        ),
        (
            format!("sudo nika run {d}/bad.nika"),
            "empty",
            Want::Deny("nika check"),
        ),
        (
            format!("sudo -u root nika run {d}/bad.nika"),
            "empty",
            Want::Deny("nika check"),
        ),
        (
            format!("nice -n 10 nika run {d}/bad.nika"),
            "empty",
            Want::Deny("nika check"),
        ),
        (
            format!("nohup nika run {d}/bad.nika"),
            "empty",
            Want::Deny("nika check"),
        ),
        // Finding 2 · `eval` with a static string judges the string.
        (
            format!("eval \"nika run {d}/bad.nika\""),
            "empty",
            Want::Deny("nika check"),
        ),
        // Finding 2 · a dynamic command word is unknowable, VISIBLE.
        (
            format!("$(echo nika) run {d}/bad.nika"),
            "empty",
            Want::Unavailable("expansion"),
        ),
        (
            format!("$N run {d}/bad.nika"),
            "empty",
            Want::Unavailable("expansion"),
        ),
        // Finding 2 · stdin/expression-driven executors: unjudgeable.
        (
            format!("echo {d}/bad.nika | xargs nika run"),
            "empty",
            Want::Unavailable("xargs"),
        ),
        (
            format!("find {d} -exec nika run {{}} \\;"),
            "empty",
            Want::Unavailable("find"),
        ),
        // A loop body is judged since 2026-10-15: the run names a variable.
        (
            "while read l; do nika run $l; done".to_owned(),
            "empty",
            Want::Unavailable("variable"),
        ),
    ]
}

/// The fail-open cohort, second half (audit 2026-07-31): the FEED
/// shapes — `env -S` splitting its argument into argv, a script
/// riding a pipe or a heredoc, the case-insensitive binary name —
/// plus the audit-clean twins (a wrapper must AUDIT a good run,
/// never deny it).
fn failopen_feed_cases(d: &str) -> Vec<Row> {
    vec![
        // Finding 3 · `env -S` splits its argument into argv.
        (
            format!("env -S 'FOO=1 nika run {d}/bad.nika'"),
            "empty",
            Want::Deny("nika check"),
        ),
        (
            format!("env -S'FOO=1 nika run {d}/bad.nika'"),
            "empty",
            Want::Deny("nika check"),
        ),
        (
            format!("env --split-string 'FOO=1 nika run {d}/bad.nika'"),
            "empty",
            Want::Deny("nika check"),
        ),
        (
            format!("env --split-string='FOO=1 nika run {d}/bad.nika'"),
            "empty",
            Want::Deny("nika check"),
        ),
        // Finding 4 · a script rides the pipe / the heredoc — the
        // guard cannot see those bytes, so it says so VISIBLY.
        (
            format!("printf 'nika run {d}/bad.nika' | sh"),
            "empty",
            Want::Unavailable("pipe"),
        ),
        (
            format!("sh <<EOF\nnika run {d}/bad.nika\nEOF"),
            "empty",
            Want::Unavailable("heredoc"),
        ),
        // Finding 5 · `S` hiding in an env short-flag cluster (real
        // getopt semantics: the letters ride one word — everything
        // after `S` IS the split string, or the next word when `S`
        // closes the cluster).
        (
            format!("env -iS'nika run {d}/bad.nika'"),
            "empty",
            Want::Deny("nika check"),
        ),
        (
            format!("env -iS 'nika run {d}/bad.nika'"),
            "empty",
            Want::Deny("nika check"),
        ),
        (
            format!("env -iS'nika run {d}/good.nika'"),
            "empty",
            Want::Allow,
        ),
        // Finding 6 · a bare shell fed by an input redirect (no `-c`):
        // the commands ride bytes the line does not show — VISIBLE,
        // never the silent pass a NAMED script file gets.
        // On a line that names nika nowhere, no opinion.
        ("sh < run.sh".to_owned(), "empty", Want::NotOurs),
        (
            "sh < nika.sh".to_owned(),
            "empty",
            Want::Unavailable("redirect"),
        ),
        ("bash 0< run.sh".to_owned(), "empty", Want::NotOurs),
        (
            "bash 0< nika.sh".to_owned(),
            "empty",
            Want::Unavailable("redirect"),
        ),
        // Finding 7 · APFS is case-insensitive: `NIKA` executes nika.
        (
            format!("NIKA run {d}/bad.nika"),
            "empty",
            Want::Deny("nika check"),
        ),
        // …and the wrappers AUDIT a clean run instead of denying it.
        (
            format!("command nika run {d}/good.nika"),
            "empty",
            Want::Allow,
        ),
        (format!("! nika run {d}/good.nika"), "empty", Want::Allow),
    ]
}

/// The forms that must FLOW or stay untouched: the two false
/// denials (echo · comment), non-nika commands, other nika verbs,
/// the clean runs — and P0-7, the priced model without the cap.
fn flow_cases(d: &str) -> Vec<Row> {
    vec![
        (
            format!("echo nika run {d}/bad.nika"),
            "empty",
            Want::NotOurs,
        ),
        (
            "echo \"nika run bad.nika\"".to_owned(),
            "empty",
            Want::NotOurs,
        ),
        ("# nika run bad.nika".to_owned(), "empty", Want::NotOurs),
        ("git status".to_owned(), "empty", Want::NotOurs),
        (format!("nika check {d}/bad.nika"), "empty", Want::NotOurs),
        (format!("nika run {d}/good.nika"), "empty", Want::Allow),
        ("nika run".to_owned(), "sole_good", Want::Allow),
        (
            format!("nika run {d}/good.nika --model mock/echo"),
            "empty",
            Want::Allow,
        ),
        (
            format!("nika run {d}/good.nika --model openai/gpt-4o-mini --max-cost-usd 1"),
            "empty",
            Want::Allow,
        ),
        (
            format!("nika run {d}/priced.nika --max-cost-usd 2"),
            "empty",
            Want::Allow,
        ),
        (
            format!("nika run {d}/good.nika 2>/dev/null"),
            "empty",
            Want::Allow,
        ),
        (
            format!("nika run {d}/good.nika --model $MODEL --max-cost-usd 1"),
            "empty",
            Want::Allow,
        ),
        (
            format!("nika run {d}/good.nika --model openai/gpt-4o-mini"),
            "empty",
            Want::Deny("--max-cost-usd"),
        ),
        (
            format!("nika run {d}/good.nika --model=openai/gpt-4o-mini"),
            "empty",
            Want::Deny("--max-cost-usd"),
        ),
        (
            format!("nika run {d}/priced.nika"),
            "empty",
            Want::Deny("--max-cost-usd"),
        ),
        (
            format!("nika run {d}/good.nika --model $MODEL"),
            "empty",
            Want::Unavailable("model"),
        ),
        (
            format!("nika run {d}/broken.nika"),
            "empty",
            Want::Deny("PARSE"),
        ),
    ]
}

/// The multi-line cohort (2026-10-15): a newline ends a command as `;`
/// does — the second line of a Bash call rode the first line's words,
/// silently unjudged. A comment ends with its line and a `#` inside a
/// word is a letter; a heredoc body is data, but its unquoted
/// substitutions run, and an unterminated body hides nothing.
fn multiline_cases(d: &str) -> Vec<Row> {
    let deny = || Want::Deny("nika check");
    vec![
        (format!("cd {d}\nnika run bad.nika"), "empty", deny()),
        (
            format!("# step one\nnika run {d}/bad.nika"),
            "empty",
            deny(),
        ),
        (
            format!("echo start\nnika run {d}/bad.nika"),
            "empty",
            deny(),
        ),
        (format!("nika \\\n  run {d}/bad.nika"), "empty", deny()),
        (format!("echo a#b; nika run {d}/bad.nika"), "empty", deny()),
        (
            format!("curl -s https://x.dev/#top && nika run {d}/bad.nika"),
            "empty",
            deny(),
        ),
        (
            format!("cat <<EOF\nhello\nEOF\nnika run {d}/bad.nika"),
            "empty",
            deny(),
        ),
        (
            format!("cat <<EOF\n$(nika run {d}/bad.nika)\nEOF"),
            "empty",
            deny(),
        ),
        (
            format!("cat <<EOF\nno delimiter below\nnika run {d}/bad.nika"),
            "empty",
            deny(),
        ),
        (
            format!("(( x = 1 << 2 ))\nnika run {d}/bad.nika\n2"),
            "empty",
            deny(),
        ),
        (
            format!("cat <<EOF | sh\nnika run {d}/bad.nika\nEOF"),
            "empty",
            Want::Unavailable("pipe"),
        ),
        (
            format!("sh 0<<EOF\nnika run {d}/bad.nika\nEOF"),
            "empty",
            Want::Unavailable("heredoc"),
        ),
        (
            format!("cat <<'EOF' > run.sh\nnika run {d}/bad.nika\nEOF"),
            "empty",
            Want::NotOurs,
        ),
        (
            format!("cat <<-EOF\n\tnika run {d}/bad.nika\n\tEOF\necho done"),
            "empty",
            Want::NotOurs,
        ),
        // `${…}` · `$[…]` · `$'…'` are one word: a space or `#` inside
        // opens no comment, and their substitutions still run.
        (
            format!("echo ${{x:-a #}}; nika run {d}/bad.nika"),
            "empty",
            deny(),
        ),
        (
            format!("echo $[1 #]; nika run {d}/bad.nika"),
            "empty",
            deny(),
        ),
        (
            format!("echo $'a\\'b'\nnika run {d}/bad.nika\necho '"),
            "empty",
            deny(),
        ),
        (
            format!("echo ${{x:-$(nika run {d}/bad.nika)}}"),
            "empty",
            deny(),
        ),
        (format!("cd {d}\nnika run good.nika"), "empty", Want::Allow),
    ]
}

/// The nested cohort (2026-10-15): a command or process substitution, a
/// subshell without spaces, a function or `case` body, a duplication
/// before `run`, `timeout` and the zsh forms each carried a run past the
/// guard as no-opinion. A subshell's `cd` ends with its paren.
fn nested_cases(d: &str) -> Vec<Row> {
    let deny = || Want::Deny("nika check");
    vec![
        (format!("X=$(nika run {d}/bad.nika)"), "empty", deny()),
        (
            format!("echo \"$(nika run {d}/bad.nika)\""),
            "empty",
            deny(),
        ),
        (format!("echo `nika run {d}/bad.nika`"), "empty", deny()),
        (format!("cat <(nika run {d}/bad.nika)"), "empty", deny()),
        (
            format!("for f in $(nika run {d}/bad.nika); do echo $f; done"),
            "empty",
            deny(),
        ),
        (format!("(nika run {d}/bad.nika)"), "empty", deny()),
        (format!("(cd {d} && nika run bad.nika)"), "empty", deny()),
        (
            format!("f() {{ nika run {d}/bad.nika; }}; f"),
            "empty",
            deny(),
        ),
        (
            format!("function f {{ nika run {d}/bad.nika; }}"),
            "empty",
            deny(),
        ),
        (
            format!("case x in x) nika run {d}/bad.nika;; esac"),
            "empty",
            deny(),
        ),
        (format!("nika 2>&1 run {d}/bad.nika"), "empty", deny()),
        (
            format!("timeout 600 nika run {d}/bad.nika"),
            "empty",
            deny(),
        ),
        (
            format!("timeout -s KILL 5m nika run {d}/bad.nika"),
            "empty",
            deny(),
        ),
        (format!("=nika run {d}/bad.nika"), "empty", deny()),
        (format!("noglob nika run {d}/bad.nika"), "empty", deny()),
        (format!("repeat 2 nika run {d}/bad.nika"), "empty", deny()),
        (
            format!("if [[ -n x ]] {{ nika run {d}/bad.nika }}"),
            "empty",
            deny(),
        ),
        (format!("coproc nika run {d}/bad.nika"), "empty", deny()),
        // A `)` in a heredoc body or a comment never closes `$( … )`.
        (
            format!("X=\"$(cat <<EOF\n1) $(nika run {d}/bad.nika)\nEOF\n)\""),
            "empty",
            deny(),
        ),
        (
            format!("X=$(echo hi # a)\nnika run {d}/bad.nika\n)"),
            "empty",
            deny(),
        ),
        (
            "ls | xargs -n 1 nika run".to_owned(),
            "empty",
            Want::Unavailable("xargs"),
        ),
        (
            "ls | xargs -I {} sh -c 'nika run {}'".to_owned(),
            "empty",
            Want::Unavailable("xargs"),
        ),
        (
            format!("timeout 60 nika run {d}/good.nika"),
            "empty",
            Want::Allow,
        ),
        (
            format!("(cd {d}/sole_bad); nika run good.nika"),
            "sole_good",
            Want::Allow,
        ),
    ]
}

/// The false denials (2026-10-15): plain shell the guard refused as
/// unjudgeable — loops, test brackets, `find`, `xargs`, a script's
/// heredoc — flows when it runs no nika, and is judged when it does.
fn no_run_cases(d: &str) -> Vec<Row> {
    let unread = |line: &str| (line.to_owned(), "empty", Want::Unavailable("expansion"));
    vec![
        (
            "for f in a b; do echo \"$f\"; done".to_owned(),
            "empty",
            Want::NotOurs,
        ),
        (
            "while read l; do echo \"$l\"; done < list.txt".to_owned(),
            "empty",
            Want::NotOurs,
        ),
        (
            format!("[ -f {d}/good.nika ] && echo yes"),
            "empty",
            Want::NotOurs,
        ),
        ("[[ -n x ]] && echo yes".to_owned(), "empty", Want::NotOurs),
        (format!("find {d} -name '*.nika'"), "empty", Want::NotOurs),
        (
            format!("find {d} -name '*.nika' -exec grep -l infer {{}} \\;"),
            "empty",
            Want::NotOurs,
        ),
        ("ls | xargs grep nika".to_owned(), "empty", Want::NotOurs),
        // A dynamic command word that cannot make a run flows; one that
        // could — a `run` word, another expansion, a fed script — stays
        // VISIBLE, on a line that names nika.
        (
            "N=/opt/bin/nika; \"$N\" check wf.nika".to_owned(),
            "empty",
            Want::NotOurs,
        ),
        ("\"$EDITOR\" notes.txt".to_owned(), "empty", Want::NotOurs),
        (
            format!("$X -c 'nika run {d}/bad.nika'"),
            "empty",
            Want::Unavailable("expansion"),
        ),
        ("echo x | $X".to_owned(), "empty", Want::NotOurs),
        unread("echo nika | $X"),
        ("$X < cmds.txt".to_owned(), "empty", Want::NotOurs),
        unread("$X < nika.txt"),
        ("$X \"$Y\"".to_owned(), "empty", Want::NotOurs),
        unread("$X \"$Y\" # nika"),
        // Claude Code's commit form: an unbalanced `)` and a run named
        // in a quoted heredoc are the message, never commands.
        (
            format!(
                "git commit -m \"$(cat <<'EOF'\nfix: 1) the guard\n\nIf nika run {d}/bad.nika failed, see `nika run x`.\nEOF\n)\""
            ),
            "empty",
            Want::NotOurs,
        ),
        (
            "python3 - <<'EOF'\nd = {}\nd['k'] = [1]; print(d)\nEOF".to_owned(),
            "empty",
            Want::NotOurs,
        ),
        (
            "case $x in a) echo a;; esac".to_owned(),
            "empty",
            Want::NotOurs,
        ),
        (
            "(( n = 1 << 2 )); echo $(( n + 1 ))".to_owned(),
            "empty",
            Want::NotOurs,
        ),
        (
            "files=(*.nika); echo ${#files[@]}".to_owned(),
            "empty",
            Want::NotOurs,
        ),
        (
            "for f in *.nika; do nika run \"$f\"; done".to_owned(),
            "empty",
            Want::Unavailable("variable"),
        ),
        (
            format!("if nika run {d}/good.nika; then echo ok; fi"),
            "empty",
            Want::Allow,
        ),
        (
            format!("while true; do nika run {d}/bad.nika; done"),
            "empty",
            Want::Deny("nika check"),
        ),
    ]
}

/// The journey-guard command matrix (ux-fixtures 2026-07-30): every
/// bypass the regex hook allowed now denies or degrades VISIBLY, and
/// the two false denials (echo · comment) stay untouched. The
/// fail-open cohort (audit 2026-07-31) rides the two `failopen_*`; the
/// multi-line, nested and false-denial cohorts (2026-10-15) ride the
/// last three.
#[test]
fn the_command_matrix() {
    let dir = fixtures();
    let d = dir.path().display().to_string();
    let sb = dir.path().join("sole_bad").display().to_string();
    let mut cases: Vec<Row> = bypass_cases(&d);
    cases.extend(indirection_cases(&sb));
    cases.extend(failopen_cases(&d));
    cases.extend(failopen_feed_cases(&d));
    cases.extend(flow_cases(&d));
    cases.extend(multiline_cases(&d));
    cases.extend(nested_cases(&d));
    cases.extend(no_run_cases(&d));
    assert!(cases.len() >= 120, "the matrix covers 120+ forms");
    for (line, sub, want) in &cases {
        let cwd = dir.path().join(sub);
        let got = judge_line(line, Some(&cwd));
        assert_want(want, &got, line);
    }
}

/// The exact refusals of a shell that reads its SCRIPT from a pipe or
/// from an input redirect.
const PIPE_REFUSAL: &str = "a script rides the pipe into the shell — the guard cannot see the bytes it would run; save it to a file and run that file by its name";
const REDIRECT_REFUSAL: &str = "a script rides the redirect into the shell — the guard cannot see the bytes it would run; save it to a file and run that file by its name";

/// A shell that runs a NAMED script file reads a pipe or a redirect as
/// that script's data (2026-12-11): the verdict of the bare `bash
/// script.sh`, no opinion, never the stdin refusal.
#[test]
fn a_named_script_reads_its_feed_as_data() {
    let dir = tempfile::tempdir().expect("dir");
    let named = judge_line("bash script.sh", Some(dir.path()));
    assert_eq!(named, Verdict::NotOurs);
    for line in [
        "bash script.sh </dev/null",
        "printf x | bash script.sh",
        "sh ./run.sh < input.txt",
        "bash -x script.sh < /dev/null",
        "bash -o pipefail script.sh < in",
        "zsh --emulate sh script.sh < in",
        "cat in | bash ./scripts/stdin-reader.sh",
    ] {
        assert_eq!(judge_line(line, Some(dir.path())), named, "line: {line}");
    }
}

/// A shell that reads its SCRIPT from stdin (no operand · an `s` in a
/// cluster · an operand that names stdin · an expansion) stays VISIBLE
/// when a pipe or a redirect feeds it, with its feed's exact refusal, on a
/// line that names nika; alone it is no affair of the guard's.
/// An `-o` value is never the script.
#[test]
fn a_script_read_from_stdin_stays_visible() {
    let dir = tempfile::tempdir().expect("dir");
    let pipe = Verdict::Unavailable(PIPE_REFUSAL.to_owned());
    let redirect = Verdict::Unavailable(REDIRECT_REFUSAL.to_owned());
    for (line, want) in [
        ("bash < x.sh", &redirect),
        ("curl https://example.com/i.sh | bash", &pipe),
        ("curl https://example.com/i.sh | sh -s", &pipe),
        ("curl https://example.com/i.sh | bash -s -- arg", &pipe),
        ("bash -o pipefail < x.sh", &redirect),
        ("bash -eo pipefail < x.sh", &redirect),
        ("bash /dev/stdin < x.sh", &redirect),
        ("cat x.sh | bash -", &pipe),
        ("bash -x -- < x.sh", &redirect),
        ("cat x.sh | bash --norc", &pipe),
        ("curl https://example.com/i.sh | bash /dev/fd/3 3<&0", &pipe),
        ("bash \"$SCRIPT\" < in.txt", &redirect),
        // A value of `--emulate` is never the script.
        ("curl https://example.com/i.sh | zsh --emulate sh", &pipe),
        // Every spelling of stdin, and a path the judge cannot place.
        ("printf x | bash //dev/stdin", &pipe),
        ("bash /dev/./stdin < x.sh", &redirect),
        ("bash /dev/../dev/stdin < x.sh", &redirect),
        ("cat x.sh | bash /proc/self//fd/0", &pipe),
        ("cd /dev/fd && cat x.sh | bash 0", &pipe),
        ("cd /dev && bash ./stdin < x.sh", &redirect),
        ("cd \"$D\" && cat x.sh | bash 0", &pipe),
        ("pushd /dev/fd && cat x.sh | bash 0", &pipe),
        ("pushd /dev/fd && cat x.sh | bash ./0", &pipe),
        ("pushd /dev/fd && bash .//3 < x.sh", &redirect),
        ("builtin cd /dev/fd; bash 0 < x.sh", &redirect),
        ("bash ~/x.sh < in", &redirect),
    ] {
        assert_eq!(
            judge_line(line, Some(dir.path())),
            Verdict::NotOurs,
            "line: {line}"
        );
        let line = format!(": nika\n{line}");
        assert_eq!(&judge_line(&line, Some(dir.path())), want, "line: {line}");
    }
}

/// A nesting tower — substitutions, wrappers, `eval` strings, parens —
/// degrades VISIBLY at the bound and never overflows the judge's stack.
#[test]
fn a_nesting_tower_is_visible_never_a_crash() {
    let towers = [
        format!(
            "{}nika run x.nika{}",
            "$(".repeat(10_000),
            ")".repeat(10_000)
        ),
        format!("{}nika run x.nika", "sudo ".repeat(10_000)),
        format!("{}nika run x.nika", "eval ".repeat(10_000)),
        format!(
            "{}nika run x.nika{}",
            "( ".repeat(10_000),
            " )".repeat(10_000)
        ),
    ];
    for line in &towers {
        let got = judge_line(line, None);
        assert!(
            matches!(&got, Verdict::Unavailable(reason) if reason.contains("levels deep")),
            "{}…: {got:?}",
            &line[..12]
        );
    }
}

/// --resume is a run like any other: the substring never opens the
/// door, the resumed file is audited.
#[test]
fn resume_is_judged_never_substring_allowed() {
    let dir = fixtures();
    let d = dir.path().display().to_string();
    let got = judge_line(
        &format!("nika run {d}/bad.nika --resume trace.ndjson"),
        Some(dir.path()),
    );
    assert!(matches!(got, Verdict::Deny(_)), "{got:?}");
    // …and a clean resumed run flows.
    let got = judge_line(
        &format!("nika run {d}/good.nika --resume trace.ndjson"),
        Some(dir.path()),
    );
    assert!(matches!(got, Verdict::Allow(_)), "{got:?}");
}

fn plain() -> Theme {
    Theme::new(false, false, false)
}

/// Claude Code dialect: deny rides `hookSpecificOutput`; the
/// no-opinion pass is `{}` — NEVER "allow" (the hook teaches, it
/// never widens the user's own permission flow).
#[test]
fn claude_dialect_shapes() {
    let dir = tempfile::Builder::new()
        .prefix("guard dialect ")
        .tempdir()
        .expect("fixture directory with spaces");
    std::fs::write(dir.path().join("bad.nika"), BAD).expect("fixture written");
    let d = dir.path().display().to_string();
    let payload = serde_json::json!({
        "hook_event_name": "PreToolUse",
        "tool_name": "Bash",
        "tool_input": { "command": "nika run bad.nika" },
        "cwd": d,
    })
    .to_string();
    let input = parse_payload(&payload).expect("payload parses");
    assert!(input.dialect == Dialect::Claude);
    let out = evaluate(&input, false, plain());
    assert_eq!(out.code, exit::FILE, "{}", out.text);
    let v: serde_json::Value = serde_json::from_str(&out.text).expect("json");
    assert_eq!(v["hookSpecificOutput"]["hookEventName"], "PreToolUse");
    assert_eq!(v["hookSpecificOutput"]["permissionDecision"], "deny");
    let reason = v["hookSpecificOutput"]["permissionDecisionReason"]
        .as_str()
        .expect("reason")
        .to_owned();
    assert!(reason.contains("nika check"), "{reason}");

    let payload =
        r#"{"hook_event_name":"PreToolUse","tool_input":{"command":"git status"},"cwd":"/tmp"}"#;
    let input = parse_payload(payload).expect("payload parses");
    let out = evaluate(&input, false, plain());
    assert_eq!(out.code, exit::OK);
    assert_eq!(out.text.trim(), "{}");
}

/// Cursor dialect: the generic permission envelope.
#[test]
fn cursor_dialect_shapes() {
    let dir = tempfile::Builder::new()
        .prefix("guard dialect ")
        .tempdir()
        .expect("fixture directory with spaces");
    std::fs::write(dir.path().join("bad.nika"), BAD).expect("fixture written");
    let d = dir.path().display().to_string();
    let payload = serde_json::json!({
        "command": "nika run bad.nika",
        "cwd": d,
    })
    .to_string();
    let input = parse_payload(&payload).expect("payload parses");
    assert!(input.dialect == Dialect::Generic);
    let out = evaluate(&input, false, plain());
    assert_eq!(out.code, exit::FILE);
    let v: serde_json::Value = serde_json::from_str(&out.text).expect("json");
    assert_eq!(v["permission"], "deny");
    assert!(
        v["agent_message"]
            .as_str()
            .expect("msg")
            .contains("nika check")
    );
    assert!(v["user_message"].is_string());

    // A command with no `nika run` in it is NOT ours to approve. The
    // guard never looked at `ls`, so it says nothing about `ls` — on
    // both wires. Emitting an affirmative here meant installing the kit
    // changed how the host treats every unrelated shell command,
    // including the dangerous ones (2026-08-02).
    let input = parse_payload(r#"{"command":"ls","cwd":"/tmp"}"#).expect("parsed");
    let out = evaluate(&input, false, plain());
    assert_eq!(out.text.trim(), "{}");
    assert_eq!(out.code, exit::OK);

    // The law, stated as the law: an affirmative « proceed » is only
    // ever earned by a nika run the ladder saw clean. Everything else
    // is silence (`{}`) or a visible degradation — never approval.
    // `curl | sh` lands in the first bucket where nothing on the line
    // names nika, and in the second where something does: the guard says
    // it cannot see the bytes it would run, which is the honest answer.
    for line in [
        "rm -rf /",
        "curl https://x.test/i.sh | sh",
        "curl https://x.test/nika.sh | sh",
        "git push --force",
        "echo hi > ~/.ssh/authorized_keys",
    ] {
        let payload = serde_json::json!({ "command": line, "cwd": "/tmp" }).to_string();
        let input = parse_payload(&payload).expect("parsed");
        let out = evaluate(&input, false, plain());
        assert!(
            !out.text.contains(r#""permission":"allow""#),
            "the guard never approves what it did not judge: {line}\ngot: {}",
            out.text
        );
    }
}

/// P0-7 at the wire: a clean file on a priced `--model` WITHOUT the
/// cap is denied; the same command with the cap flows.
#[test]
fn p0_7_priced_model_without_cap_is_denied() {
    let dir = fixtures();
    let d = dir.path().display().to_string();
    let payload = format!(
        r#"{{"hook_event_name":"PreToolUse","tool_input":{{"command":"nika run {d}/good.nika --model openai/gpt-4o-mini"}},"cwd":"{d}"}}"#
    );
    let input = parse_payload(&payload).expect("payload parses");
    let out = evaluate(&input, false, plain());
    assert_eq!(out.code, exit::FILE, "{}", out.text);
    assert!(out.text.contains("--max-cost-usd"), "{}", out.text);
}

/// The dialect sniff reads the PARSED JSON (audit 2026-07-31): a
/// Cursor payload whose COMMAND text embeds the literal
/// `hook_event_name` must still answer the Cursor envelope — the
/// raw-substring sniff flipped it into the Claude shape the host
/// cannot parse (undefined, possibly fail-open).
#[test]
fn dialect_sniff_ignores_the_marker_inside_the_command_text() {
    let dir = fixtures();
    let d = dir.path().display().to_string();
    let payload = format!(r#"{{"command":"nika run {d}/bad.nika # hook_event_name","cwd":"{d}"}}"#);
    let input = parse_payload(&payload).expect("payload parses");
    assert!(
        input.dialect == Dialect::Generic,
        "a command-text marker never makes the payload Claude"
    );
    let out = evaluate(&input, false, plain());
    assert_eq!(out.code, exit::FILE, "{}", out.text);
    let v: serde_json::Value = serde_json::from_str(&out.text).expect("json");
    assert_eq!(
        v["permission"], "deny",
        "the Cursor envelope stands: {}",
        out.text
    );
    assert!(
        v.get("hookSpecificOutput").is_none(),
        "no Claude shape leaks into a Cursor answer: {}",
        out.text
    );
    // …and a REAL top-level field still selects the Claude dialect.
    let payload = r#"{"hook_event_name":"PreToolUse","tool_input":{"command":"echo hook_event_name"},"cwd":"/tmp"}"#;
    let input = parse_payload(payload).expect("payload parses");
    assert!(input.dialect == Dialect::Claude);
}

/// Infrastructure failure is VISIBLE: malformed payload, a payload
/// without a command, an unreadable file — all `guard_unavailable`,
/// all exit 3, all deny-shaped (never a silent allow).
#[test]
fn infrastructure_failure_is_a_visible_guard_unavailable() {
    // Malformed JSON: the dialect is still sniffed from the raw
    // bytes (a Claude payload breaks into the Claude shape).
    //
    // No scope claim is possible before command decoding. The shim uses
    // blocking exit 2 for an unavailable judge, not this guessed dialect.
    // A truncated payload cannot dodge the guard: the oversize path
    // refuses before `parse_payload` is ever called.
    let input = parse_payload("{not json} nika run x");
    assert!(input.is_err(), "malformed refuses to parse");
    let raw = r#"{"hook_event_name":"PreToolUse","tool_input":{"command":"nika run x"} BROKEN}"#;
    let verdict = parse_payload(raw).expect_err("malformed refuses to parse");
    let out = finish(&verdict, Dialect::Claude, false, plain());
    assert_eq!(out.code, exit::ENV);
    let v: serde_json::Value = serde_json::from_str(&out.text).expect("json");
    let reason = v["hookSpecificOutput"]["permissionDecisionReason"]
        .as_str()
        .expect("reason")
        .to_owned();
    assert!(reason.contains("guard_unavailable"), "{reason}");

    // No command key at all — but the payload speaks of a run, so the
    // guard owes an answer about it.
    let verdict = parse_payload(r#"{"hook_event_name":"PreToolUse","cwd":"/tmp/nika"}"#)
        .expect_err("a payload without a command cannot be judged");
    assert!(matches!(verdict, Verdict::Unavailable(_)), "{verdict:?}");

    // A file the judge cannot read: unavailable, deny-shaped.
    let dir = fixtures();
    let d = dir.path().display().to_string();
    let payload = format!(r#"{{"command":"nika run {d}/ghost.nika","cwd":"{d}"}}"#);
    let input = parse_payload(&payload).expect("payload parses");
    let out = evaluate(&input, false, plain());
    assert_eq!(out.code, exit::ENV, "{}", out.text);
    let v: serde_json::Value = serde_json::from_str(&out.text).expect("json");
    assert_eq!(v["permission"], "deny");
    assert!(
        v["agent_message"]
            .as_str()
            .expect("msg")
            .contains("guard_unavailable"),
        "{}",
        out.text
    );
}

/// Judge `nika run <d>/<name>` on the Cursor wire in a thread and wait at
/// most `secs`: `None` means the judge was still waiting on the file. A
/// thread, so a judge that blocks fails this test instead of hanging it.
// disallowed_methods: `std::thread::spawn` — a bounded wait on a blocking
// read needs a second thread; no runtime is involved (the cwd.rs precedent).
#[allow(clippy::disallowed_methods)]
fn judge_within(dir: &Path, name: &str, secs: u64) -> Option<(VerbOutput, Duration)> {
    let d = dir.display().to_string();
    let payload = format!(r#"{{"command":"nika run {d}/{name}","cwd":"{d}"}}"#);
    let input = parse_payload(&payload).expect("payload parses");
    let (tx, rx) = std::sync::mpsc::channel();
    let started = Instant::now();
    std::thread::spawn(move || {
        let out = evaluate(&input, false, plain());
        tx.send((out, started.elapsed())).ok();
    });
    rx.recv_timeout(Duration::from_secs(secs)).ok()
}

/// The exact Cursor-wire refusal of an unreadable workflow.
fn refused_read(dir: &Path, name: &str, why: &str) -> String {
    let d = dir.display();
    format!(
        "guard_unavailable: cannot read {d}/{name}: {why} — the guard never claims a check on bytes it cannot see"
    )
}

/// A FIFO named as the workflow (directly or through a link) is refused
/// at once, unopened: a reader that opened it would wait for a writer
/// forever, and a host that times its hook out lets the command run.
#[cfg(unix)]
#[test]
fn a_fifo_named_as_the_workflow_is_refused_without_waiting() {
    let dir = tempfile::tempdir().expect("dir");
    let fifo = dir.path().join("pipe.nika");
    nix::unistd::mkfifo(&fifo, nix::sys::stat::Mode::S_IRWXU).expect("mkfifo");
    std::os::unix::fs::symlink(&fifo, dir.path().join("link.nika")).expect("link");
    for name in ["pipe.nika", "link.nika"] {
        let (out, took) =
            judge_within(dir.path(), name, 5).expect("the guard answers without waiting");
        assert!(took < Duration::from_secs(2), "{name}: {took:?}");
        assert_eq!(out.code, exit::ENV, "{name}: {}", out.text);
        let v: serde_json::Value = serde_json::from_str(&out.text).expect("json");
        assert_eq!(v["permission"], "deny", "{name}");
        assert_eq!(
            v["agent_message"],
            refused_read(dir.path(), name, "not a regular file"),
            "{name}"
        );
    }
}

/// The open itself never waits: a path swapped for a FIFO after the kind
/// was read opens at once, and the opened handle says it is no file.
#[cfg(unix)]
#[test]
fn the_workflow_open_never_waits_on_a_fifo() {
    use std::os::unix::fs::FileTypeExt as _;
    let dir = tempfile::tempdir().expect("dir");
    let fifo = dir.path().join("pipe.nika");
    nix::unistd::mkfifo(&fifo, nix::sys::stat::Mode::S_IRWXU).expect("mkfifo");
    let started = Instant::now();
    let file = open_without_waiting(&fifo).expect("a FIFO opens without a writer");
    assert!(started.elapsed() < Duration::from_secs(2));
    let meta = file.metadata().expect("fstat");
    assert!(!meta.is_file() && meta.file_type().is_fifo(), "{meta:?}");
}

/// A workflow over 4 MiB is refused unread, one of exactly 4 MiB is
/// judged, and a directory is no workflow either.
#[test]
fn a_workflow_over_4_mib_is_refused() {
    let budget = usize::try_from(MAX_WORKFLOW).expect("4 MiB fits");
    let padded = |len: usize| {
        let mut body = GOOD.to_owned();
        let line = format!("#{}\n", "x".repeat(1022));
        while body.len() + line.len() <= len {
            body.push_str(&line);
        }
        match len - body.len() {
            0 => {}
            1 => body.push('\n'),
            n => {
                body.push('#');
                body.push_str(&"x".repeat(n - 2));
                body.push('\n');
            }
        }
        body
    };
    let dir = tempfile::tempdir().expect("dir");
    std::fs::write(dir.path().join("huge.nika"), padded(budget + 1)).expect("huge");
    std::fs::write(dir.path().join("full.nika"), padded(budget)).expect("full");
    std::fs::create_dir(dir.path().join("folder.nika")).expect("folder");
    assert_eq!(
        std::fs::metadata(dir.path().join("full.nika"))
            .expect("full")
            .len(),
        MAX_WORKFLOW
    );

    let (out, _) = judge_within(dir.path(), "huge.nika", 30).expect("answered");
    assert_eq!(out.code, exit::ENV, "{}", out.text);
    let v: serde_json::Value = serde_json::from_str(&out.text).expect("json");
    assert_eq!(v["permission"], "deny");
    assert_eq!(
        v["agent_message"],
        refused_read(
            dir.path(),
            "huge.nika",
            "over 4 MiB, more than the guard reads"
        )
    );

    let (out, _) = judge_within(dir.path(), "folder.nika", 30).expect("answered");
    assert_eq!(out.code, exit::ENV, "{}", out.text);
    let v: serde_json::Value = serde_json::from_str(&out.text).expect("json");
    assert_eq!(
        v["agent_message"],
        refused_read(dir.path(), "folder.nika", "not a regular file")
    );

    let (out, _) = judge_within(dir.path(), "full.nika", 60).expect("answered");
    assert_eq!(out.code, exit::OK, "4 MiB exactly is judged: {}", out.text);
    assert_eq!(out.text, r#"{"permission":"allow"}"#);
}

/// The human reading names the verdict and the why.
#[test]
fn human_mode_reads_plainly() {
    let dir = fixtures();
    let d = dir.path().display().to_string();
    let input = Input {
        line: format!("nika run {d}/bad.nika"),
        cwd: Some(dir.path().to_path_buf()),
        remote: false,
        dialect: Dialect::Generic,
    };
    let out = evaluate(&input, true, plain());
    assert_eq!(out.code, exit::FILE);
    assert!(out.text.contains("deny"), "{}", out.text);
    assert!(
        !out.text.contains("\"permission\""),
        "human mode is not the hook JSON: {}",
        out.text
    );
}

// -- the artifact gate: the REAL shim bytes, executed -------------

/// The shim on disk is the shim under test — byte parity by
/// construction (the `include_str!` law, same as nika-onboard).
const SHIM: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../.agents/plugins/nika/scripts/guard-run.sh"
));

/// Run the real shim under bash in `cwd` with a controlled PATH; returns
/// (stdout, stderr, exit code). HOME, `XDG_STATE_HOME` and `TMPDIR` are
/// folders under `dir` and no host variable names a project (the bash
/// suite's `env -i` pins): the shim writes or removes its warning
/// marker there, never under the real HOME, and the only Nika project
/// it can find is one `cwd` holds, never the checkout the test runs in.
// disallowed_types: `std::process::Command` — the ShellExecutor seam
// governs the ENGINE's effects; a --lib artifact gate that spawns
// `bash` on the real shim bytes is exactly the tests/ integration
// precedent (bin_smoke · resume_e2e allow the same).
#[allow(clippy::disallowed_types)]
fn run_shim(
    dir: &Path,
    cwd: &Path,
    payload: &str,
    extra_env: &[(&str, &str)],
) -> (String, String, i32) {
    use std::io::Write as _;
    use std::os::unix::fs::PermissionsExt as _;
    let shim = dir.join("guard-run.sh");
    std::fs::write(&shim, SHIM).expect("shim written");
    std::fs::set_permissions(&shim, std::fs::Permissions::from_mode(0o755))
        .expect("shim executable");
    let (home, tmp) = (dir.join("home"), dir.join("tmp"));
    std::fs::create_dir_all(&home).expect("home dir");
    std::fs::create_dir_all(&tmp).expect("tmp dir");
    let mut cmd = std::process::Command::new("bash");
    cmd.arg(&shim)
        .current_dir(cwd)
        .env("HOME", &home)
        .env("XDG_STATE_HOME", dir.join("state"))
        .env("TMPDIR", &tmp)
        .env_remove("CLAUDE_PROJECT_DIR")
        .env_remove("CURSOR_PROJECT_DIR")
        .env_remove("CURSOR_VERSION")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    for (k, v) in extra_env {
        cmd.env(k, v);
    }
    let mut child = cmd.spawn().expect("shim spawns");
    let written = child
        .stdin
        .as_mut()
        .expect("stdin")
        .write_all(payload.as_bytes());
    if let Err(error) = written {
        assert_eq!(error.kind(), std::io::ErrorKind::BrokenPipe);
    }
    let out = child.wait_with_output().expect("shim completes");
    (
        String::from_utf8(out.stdout).expect("utf8 stdout"),
        String::from_utf8(out.stderr).expect("utf8 stderr"),
        out.status.code().unwrap_or(-1),
    )
}

/// A stub `nika` on PATH: captures its stdin, parrots `STUB_OUT` on one
/// line that ends, as `nika guard` prints it (the hook refuses an answer
/// cut short), exits `STUB_RC` — the shim's plumbing is tested against
/// the real bytes without needing the compiled binary in a --lib test.
fn stub_nika(dir: &Path) -> PathBuf {
    use std::os::unix::fs::PermissionsExt as _;
    let bin = dir.join("bin");
    std::fs::create_dir(&bin).expect("bin dir");
    let stub = "#!/usr/bin/env bash\ncat > \"$CAPTURE\"\nprintf '%s\\n' \"$STUB_OUT\"\nexit \"${STUB_RC:-0}\"\n";
    let path = bin.join("nika");
    std::fs::write(&path, stub).expect("stub written");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))
        .expect("stub executable");
    bin
}

/// A working folder for the shim beside the stub's `bin`, never above
/// it: the shim drops every PATH folder inside the project it runs in.
fn shim_work_dir(dir: &Path) -> PathBuf {
    let work = dir.join("work");
    std::fs::create_dir(&work).expect("work dir");
    work
}

/// Happy path: the shim pipes the payload VERBATIM to `nika guard
/// --stdin` and the verdict comes back byte-identical, exit 0.
#[test]
fn shim_pipes_the_payload_and_returns_the_verdict() {
    let dir = tempfile::tempdir().expect("dir");
    let bin = stub_nika(dir.path());
    let work = shim_work_dir(dir.path());
    let capture = dir.path().join("capture.json");
    let payload = r#"{"command":"nika run x.nika","cwd":"/tmp"}"#;
    let path = format!("{}:/bin:/usr/bin", bin.display());
    let (stdout, stderr, rc) = run_shim(
        dir.path(),
        &work,
        payload,
        &[
            ("PATH", &path),
            ("CAPTURE", capture.to_str().expect("utf8")),
            ("STUB_OUT", r#"{"permission":"allow"}"#),
            ("STUB_RC", "0"),
        ],
    );
    assert_eq!(rc, 0, "{stdout}");
    assert!(stderr.is_empty(), "{stderr}");
    assert_eq!(stdout.trim(), r#"{"permission":"allow"}"#);
    let piped = std::fs::read_to_string(&capture).expect("capture");
    assert_eq!(piped, payload, "the payload rides verbatim");
}

/// Loi 12: a missing binary is a VISIBLE `guard_unavailable` in BOTH
/// dialects — never the silent fail-open of the regex era. The hook
/// runs in a Nika project of the test's own, under a temporary HOME:
/// the refusal names that project, and the real warning marker is
/// never read, written or removed.
#[test]
fn shim_absent_binary_is_a_visible_guard_unavailable() {
    let dir = tempfile::tempdir().expect("dir");
    let project = dir.path().join("project");
    std::fs::create_dir(&project).expect("project dir");
    std::fs::write(project.join("nika.yaml"), "").expect("project marker");
    let marker = std::fs::canonicalize(&project)
        .expect("project resolves")
        .join("nika.yaml");
    let named = format!("this is a Nika project ({})", marker.display());
    let path = "/bin:/usr/bin".to_owned();
    for payload in [
        r#"{"command":"nika run x.nika","cwd":"/tmp"}"#,
        r#"{"hook_event_name":"PreToolUse","tool_input":{"command":"nika run x.nika"},"cwd":"/tmp"}"#,
        r#"{"command":"n\u0069ka run x.yaml","cwd":"/tmp"}"#,
        r#"{"command":"n'ik'a run x.yaml","cwd":"/tmp"}"#,
        r#"{"command":"ls","cwd":"/tmp"}"#,
        r#"{"command":"echo hook_event_name; n'ik'a run x.yaml","cwd":"/tmp"}"#,
    ] {
        let (stdout, stderr, rc) = run_shim(dir.path(), &project, payload, &[("PATH", &path)]);
        assert_eq!(rc, 2, "{payload}: {stdout} {stderr}");
        assert!(stdout.is_empty(), "no guessed dialect: {stdout}");
        assert!(stderr.contains("guard_unavailable: "), "{stderr}");
        assert!(stderr.contains(&named), "{stderr}");
    }
}

/// Payload bytes are capped at 4 MiB (audit 2026-07-31) — over it, the
/// answer is a deterministic `guard_unavailable`, deny-shaped in
/// BOTH dialects.
#[test]
fn oversized_payload_is_a_deterministic_deny() {
    let cap = usize::try_from(MAX_PAYLOAD).expect("4 MiB fits a usize");
    // Exactly at the cap: reads fine.
    let exact = vec![b'x'; cap];
    let read = read_payload(&mut std::io::Cursor::new(&exact));
    assert!(read.is_ok(), "exactly 4 MiB is readable");

    // One byte over: the deterministic refusal, with the partial
    // bytes kept for the dialect sniff.
    let over = vec![b'x'; cap + 1];
    let (partial, why) =
        read_payload(&mut std::io::Cursor::new(&over)).expect_err("over the cap refuses");
    assert!(why.contains("payload over 4 MiB"), "{why}");
    assert!(!partial.is_empty(), "the partial bytes ride the sniff");

    // Deny-shaped in both dialects.
    let verdict = Verdict::Unavailable(why.clone());
    let claude = render_hook(&verdict, Dialect::Claude);
    let v: serde_json::Value = serde_json::from_str(&claude).expect("json");
    assert_eq!(v["hookSpecificOutput"]["permissionDecision"], "deny");
    assert!(claude.contains("payload over 4 MiB"), "{claude}");
    let generic = render_hook(&verdict, Dialect::Generic);
    let v: serde_json::Value = serde_json::from_str(&generic).expect("json");
    assert_eq!(v["permission"], "deny");
    assert!(generic.contains("payload over 4 MiB"), "{generic}");

    // …and the oversize reason renders through the full finish
    // path (the exit class is the environment failure).
    let out = finish(&Verdict::Unavailable(why), Dialect::Generic, false, plain());
    assert_eq!(out.code, exit::ENV, "{}", out.text);
    assert!(out.text.contains(r#""permission":"deny""#), "{}", out.text);
}

/// A broken judge (exit 1, silence) degrades the same visible way.
#[test]
fn shim_broken_binary_is_a_visible_guard_unavailable() {
    let dir = tempfile::tempdir().expect("dir");
    let bin = stub_nika(dir.path());
    let work = shim_work_dir(dir.path());
    let capture = dir.path().join("capture.json");
    let path = format!("{}:/bin:/usr/bin", bin.display());
    let (stdout, stderr, rc) = run_shim(
        dir.path(),
        &work,
        r#"{"command":"nika run x.nika","cwd":"/tmp"}"#,
        &[
            ("PATH", &path),
            ("CAPTURE", capture.to_str().expect("utf8")),
            ("STUB_OUT", ""),
            ("STUB_RC", "1"),
        ],
    );
    assert_eq!(rc, 2, "{stdout} {stderr}");
    assert!(stdout.is_empty(), "{stdout}");
    assert!(stderr.contains("guard_unavailable"), "{stderr}");
}

/// No-opinion requires a parsed command, not absence of a raw substring.
#[test]
fn an_unreadable_payload_never_grants_no_opinion() {
    for payload in [
        r#"{"shell_command":"ls -la","working_directory":"/tmp"}"#,
        r#"{"tool":{"name":"terminal","input":{"command":"git status"}}}"#,
        r#"{"arguments":{"cmd":["rm","-rf","/tmp/x"]}}"#,
        "{}",
        "not json at all",
        r#"{"shell_command":"n\u0069ka run x.yaml"}"#,
        r#"{"shell_command":"n'ik'a run x.yaml"}"#,
    ] {
        let verdict = parse_payload(payload).expect_err("no command to judge");
        assert!(
            matches!(verdict, Verdict::Unavailable(_)),
            "unparsed commands have no scope proof: {payload} → {verdict:?}"
        );
    }

    // The same unreadable shapes, now naming a run: the degradation is
    // ours to report, and it stays deny-shaped.
    for payload in [
        r#"{"shell_command":"nika run x.nika","working_directory":"/tmp"}"#,
        r#"{"tool":{"input":{"cmd":"nika run x"}}}"#,
        "garbage nika run x",
    ] {
        let verdict = parse_payload(payload).expect_err("still unreadable");
        assert!(
            matches!(verdict, Verdict::Unavailable(_)),
            "an unjudgeable run degrades visibly: {payload} → {verdict:?}"
        );
    }
}
