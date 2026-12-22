// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! What a run asks beside its workflow: `--dry-run` shows a plan and sends
//! nothing, so it needs no cap, and the command a refusal prints is the
//! person's own command with the cap added, every other word kept.

use super::*;

const GOOD: &str =
    "nika: good\nmodel: mock/echo\ntasks:\n  a:\n    infer: { prompt: \"x\", max_tokens: 10 }\n";
const PRICED: &str = "nika: priced\nmodel: openai/gpt-4o-mini\ntasks:\n  a:\n    infer: { prompt: \"x\", max_tokens: 10 }\n";
const BAD: &str = "nika: bad\ntasks:\n  a:\n    exec: { command: [\"echo\", \"x\"] }\n  b:\n    after:\n      a: success\n    when: maybe\n    exec: { command: [\"echo\", \"y\"] }\n";

fn room() -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("fixtures dir");
    std::fs::create_dir(dir.path().join("alone")).expect("subdir");
    std::fs::create_dir(dir.path().join("red")).expect("subdir");
    for (name, body) in [
        ("good.nika", GOOD),
        ("priced.nika", PRICED),
        ("a b.nika", PRICED),
        ("bad.nika", BAD),
        ("alone/only.nika", PRICED),
        ("red/only.nika", BAD),
    ] {
        std::fs::write(dir.path().join(name), body).expect("fixture written");
    }
    dir
}

/// A plan sends nothing: no cap is asked, whatever the model and wherever
/// the flag stands.
#[test]
fn a_dry_run_needs_no_cap() {
    let dir = room();
    for line in [
        "nika run priced.nika --dry-run",
        "nika run --dry-run priced.nika",
        "nika run --json --dry-run --var a=b priced.nika",
        "nika run --dry-run -- priced.nika",
        "nika run good.nika --model openai/gpt-4o-mini --dry-run",
        "nika run good.nika --model \"$M\" --dry-run",
        "cd alone && nika run --dry-run",
    ] {
        let got = judge_line(line, Some(dir.path()));
        assert!(
            matches!(got, Verdict::Allow(_)),
            "line: {line}\ngot:  {got:?}"
        );
    }
}

/// A plan of a red file stays refused, and so does one of a file the line
/// does not show.
#[test]
fn a_dry_run_of_a_red_or_unread_file_stays_refused() {
    let dir = room();
    for line in [
        "nika run bad.nika --dry-run",
        "nika run --dry-run bad.nika --max-cost-usd 1",
        "cd red && nika run --dry-run",
        "nika run priced.nika --dry-run; nika run bad.nika --dry-run",
    ] {
        let got = judge_line(line, Some(dir.path()));
        assert!(
            matches!(&got, Verdict::Deny(why) if why.contains("nika check refuses")),
            "line: {line}\ngot:  {got:?}"
        );
    }
    for line in [
        "nika run \"$WF\" --dry-run",
        "nika run *.nika --dry-run",
        "nika run none.nika --dry-run",
        "nika run --dry-run",
        "cd \"$D\" && nika run priced.nika --dry-run",
    ] {
        let got = judge_line(line, Some(dir.path()));
        assert!(
            matches!(got, Verdict::Unavailable(_)),
            "line: {line}\ngot:  {got:?}"
        );
    }
}

/// Only the flag itself makes a plan: another word that holds it, or
/// another run of the line, spends as before.
#[test]
fn what_is_no_dry_run_still_needs_a_cap() {
    let dir = room();
    for line in [
        "nika run priced.nika",
        "nika run priced.nika -- --dry-run",
        "nika run priced.nika --answer --dry-run",
        "nika run priced.nika --dry-run=false",
        "nika run priced.nika --dry-ru\"$N\"",
        "nika run priced.nika {--dry-run,--json}",
        "nika run priced.nika --dry-run; nika run priced.nika",
        "nika run priced.nika # --dry-run",
        "NIKA=--dry-run nika run priced.nika",
    ] {
        let got = judge_line(line, Some(dir.path()));
        assert!(
            matches!(&got, Verdict::Deny(why) if why.contains("--max-cost-usd")),
            "line: {line}\ngot:  {got:?}"
        );
    }
}

/// A bare run is judged with its own words: its cap, its plan, its model.
#[test]
fn a_bare_run_is_judged_with_its_own_words() {
    let dir = room();
    let got = judge_line("cd alone && nika run --max-cost-usd 1", Some(dir.path()));
    assert!(matches!(got, Verdict::Allow(_)), "got: {got:?}");
    let got = judge_line("cd alone && nika run --json", Some(dir.path()));
    assert!(
        matches!(&got, Verdict::Deny(why) if why.contains("/only.nika --max-cost-usd <usd>")),
        "got: {got:?}"
    );
    let got = judge_line("cd alone && nika run --model \"$M\"", Some(dir.path()));
    assert!(
        matches!(&got, Verdict::Unavailable(why) if why.contains("--model")),
        "got: {got:?}"
    );
}

/// The printed command is the refused one with the cap added: following it
/// changes nothing else.
#[test]
fn the_printed_command_keeps_every_word() {
    let dir = room();
    for (line, fix) in [
        (
            "nika run priced.nika",
            "nika run priced.nika --max-cost-usd <usd>",
        ),
        (
            "nika --plain run priced.nika --json --var 'who=a b' --output out/r.json",
            "nika --plain run priced.nika --json --var 'who=a b' --output out/r.json --max-cost-usd <usd>",
        ),
        (
            "/opt/bin/nika run good.nika --model=openai/gpt-4o-mini --resume t.ndjson",
            "/opt/bin/nika run good.nika --model=openai/gpt-4o-mini --resume t.ndjson --max-cost-usd <usd>",
        ),
        (
            "nika run --json -- 'a b.nika'",
            "nika run --json --max-cost-usd <usd> -- 'a b.nika'",
        ),
        (
            "nika run priced.nika --output \"$OUT/r.json\" --from $STEP",
            "nika run priced.nika --output \"$OUT/r.json\" --from $STEP --max-cost-usd <usd>",
        ),
        (
            "X=1 nika run priced.nika --var it=\"don't\" > log.txt 2>&1",
            "nika run priced.nika --var 'it=don'\\''t' --max-cost-usd <usd>",
        ),
    ] {
        let got = judge_line(line, Some(dir.path()));
        assert!(
            matches!(&got, Verdict::Deny(why) if why.ends_with(&format!("\nfix: {fix}"))),
            "line: {line}\nwant: {fix}\ngot:  {got:?}"
        );
    }
    let folder = dir.path().join("alone");
    let got = judge_line("nika run --json", Some(&folder));
    let fix = format!(
        "\nfix: nika run --json {}/only.nika --max-cost-usd <usd>",
        folder.display()
    );
    assert!(
        matches!(&got, Verdict::Deny(why) if why.ends_with(&fix)),
        "want: {fix}\ngot:  {got:?}"
    );
}
