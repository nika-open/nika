// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
#![cfg(unix)]
// This suite's WHOLE JOB is to execute the real `nika-cli` binary
// (CARGO_BIN_EXE) — the bin_smoke carve-out class.
#![allow(clippy::expect_used, clippy::panic, clippy::disallowed_types)]

//! What a person reads before and after a run, on the shipped binary: the
//! command that opens the run's own trace (#2548), an output with no value
//! and why (#2256, #2557), the count of a fan-out before it runs (#2227), a
//! model the run refuses to start without, a retry that was not made
//! (#1603), tokens that leave out child runs (#2413), the end of what a
//! program printed (#1249), the files a fan-out wrote (#2562), and those a
//! rehearsal replaced (#2573).

use std::io::Write as _;
use std::process::{Command, Output, Stdio};

#[path = "support/hostless.rs"]
mod hostless;

/// A project of its own under a scratch home.
struct Room {
    root: tempfile::TempDir,
}

impl Room {
    /// The room, holding `yaml` as `job.nika`.
    fn new(yaml: &str) -> Self {
        let room = Self {
            root: tempfile::tempdir().expect("a room"),
        };
        std::fs::create_dir_all(room.work()).expect("workspace");
        room.file("job.nika", yaml);
        room
    }

    fn work(&self) -> std::path::PathBuf {
        self.root.path().join("work")
    }

    fn file(&self, name: &str, text: &str) {
        std::fs::write(self.work().join(name), text).expect("fixture");
    }

    /// `command` with this room's own environment: no key, no Keychain, no host program.
    fn at_home(&self, mut command: Command, input: &str) -> Output {
        let bin = std::path::Path::new(env!("CARGO_BIN_EXE_nika"));
        let bin = bin.parent().expect("the binary's folder").display();
        let mut child = command
            .env_clear()
            .env("NIKA_HARNESS_HOSTS", "off")
            .env("NIKA_KEYCHAIN", "off")
            .env("HOME", self.root.path())
            .env("PATH", format!("{bin}:/usr/bin:/bin"))
            .env("NO_COLOR", "1")
            .env("TERM", "dumb")
            .current_dir(self.work())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("the binary starts");
        let mut stdin = child.stdin.take().expect("piped");
        // A run that reads no input closes the pipe first; that is not this suite's subject.
        let _ = stdin.write_all(input.as_bytes());
        drop(stdin);
        child.wait_with_output().expect("the binary ends")
    }

    /// `nika run job.nika <flags>`: its exit code, stdout and stderr.
    fn run(&self, flags: &[&str], input: &str) -> (i32, String, String) {
        let mut command = hostless::command(env!("CARGO_BIN_EXE_nika"));
        command.args(["run", "job.nika"]).args(flags);
        said(&self.at_home(command, input))
    }

    /// `line` pasted in a shell opened in the project.
    fn paste(&self, line: &str) -> (i32, String, String) {
        let mut shell = Command::new("/bin/sh");
        shell.args(["-c", line]);
        said(&self.at_home(shell, ""))
    }
}

fn said(out: &Output) -> (i32, String, String) {
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

/// The one line of `text` that contains `needle`, trimmed.
fn line<'t>(text: &'t str, needle: &str) -> &'t str {
    let found: Vec<&str> = text.lines().filter(|l| l.contains(needle)).collect();
    assert_eq!(found.len(), 1, "one line holds {needle:?} in:\n{text}");
    found[0].trim()
}

const ONE: &str = r#"nika: one
permits:
  tools: ["nika:jq"]
tasks:
  add:
    invoke: { tool: "nika:jq", args: { input: [1, 2], expression: "add" } }
outputs:
  sum: ${{ tasks.add.output }}
"#;

/// #2548 · the closing line is one command, pasted as it is, that reads the run just made: no
/// second run and no file to record first. Without a trace there is nothing to open, and the
/// two-step that records one stays.
#[test]
fn the_explore_line_opens_the_run_that_just_ended() {
    let room = Room::new(ONE);
    let (code, card, err) = room.run(&[], "");
    assert_eq!(code, 0, "{card}{err}");
    let explore = line(&card, "explore: ");
    let command = explore.strip_prefix("explore: ").expect("the line opens");
    assert!(command.starts_with("nika trace outputs "), "{explore}");
    assert!(!command.contains("nika run"), "{explore}");
    let (code, out, err) = room.paste(command);
    assert_eq!(code, 0, "{command}\n{out}{err}");
    assert!(out.contains("add") && out.contains('3'), "{out}");

    let (code, card, err) = room.run(&["--no-trace-file"], "");
    assert_eq!(code, 0, "{card}{err}");
    assert_eq!(
        line(&card, "explore: "),
        "explore: nika run job.nika --json > run.ndjson · nika trace outputs run.ndjson"
    );
}

const SKIPPED: &str = r#"nika: skipped-output
inputs:
  go: { type: bool, required: true }
permits:
  tools: ["nika:jq"]
tasks:
  gate:
    with: { go: "${{ inputs.go }}" }
    when: ${{ with.go == true }}
    invoke: { tool: "nika:jq", args: { input: 1, expression: "." } }
  middle:
    after: { gate: success }
    invoke: { tool: "nika:jq", args: { input: 2, expression: "." } }
  result:
    with: { value: "${{ tasks.middle.output }}" }
    invoke: { tool: "nika:jq", args: { input: "${{ with.value }}", expression: "{value: .}" } }
outputs:
  first: ${{ tasks.gate.output }}
  result: ${{ tasks.result.output }}
"#;

/// #2256 · an output whose task was skipped, or never ran because of that skip, is said to be, on
/// the card and on stderr beside the object; the object keeps its shape, and a run that made the
/// output says nothing more.
#[test]
fn a_skipped_output_is_said_to_be_skipped() {
    let room = Room::new(SKIPPED);
    let (code, card, err) = room.run(&["--var", "go=false"], "");
    assert_eq!(code, 0, "{card}{err}");
    for row in [
        "first   none · task gate was skipped",
        "result  none · task result did not run",
    ] {
        assert!(card.contains(row), "{row} in:\n{card}");
    }
    let (code, out, err) = room.run(&["--var", "go=false", "--output", "json"], "");
    let nulls = "{\"first\":null,\"result\":null}\n";
    assert_eq!((code, out.as_str()), (0, nulls), "{err}");
    assert_eq!(
        line(&err, "output `first`"),
        "nika run: output `first` has no value: its task `gate` was skipped"
    );
    assert_eq!(
        line(&err, "output `result`"),
        "nika run: output `result` has no value: its task `result` did not run"
    );
    let (code, out, err) = room.run(&["--var", "go=true", "--output", "json"], "");
    assert_eq!(
        (code, out.as_str()),
        (0, "{\"first\":1,\"result\":{\"value\":2}}\n"),
        "{err}"
    );
    assert!(!err.contains("output `"), "{err}");
}

const TYPO: &str = r#"nika: output-typo
permits:
  tools: ["nika:jq"]
tasks:
  stats:
    invoke: { tool: "nika:jq", args: { input: { total: 79 }, expression: "." } }
outputs:
  total: ${{ tasks.stats.output.totl }}   # typo
  ok: ${{ tasks.stats.output.total }}
"#;

/// #2557 · a declared output whose reference names a missing key is said to be missing, with the
/// reference and the keys that exist: on the card, and on stderr for a program. The exit code
/// and stdout stay as they are.
#[test]
fn an_output_that_does_not_resolve_is_said_to_be_missing() {
    let room = Room::new(TYPO);
    let (code, card, err) = room.run(&[], "");
    assert_eq!(code, 0, "{card}{err}");
    assert!(
        card.contains("total  missing · tasks.stats.output.totl"),
        "{card}"
    );
    assert!(card.contains("the answer of `stats` has: total"), "{card}");
    assert!(card.contains("ok     79"), "{card}");
    let why = "nika run: output `total` is missing: `tasks.stats.output.totl` does not resolve: \
               the answer of `stats` has: total";
    let (code, out, err) = room.run(&["--output", "json"], "");
    assert_eq!((code, out.as_str()), (0, "{\"ok\":79}\n"), "{err}");
    assert_eq!(line(&err, "output `total`"), why);
    // The journal stream is read by programs: the words are on stderr, no frame carries them.
    let (code, out, err) = room.run(&["--json"], "");
    assert_eq!(code, 0, "{err}");
    assert_eq!(line(&err, "output `total`"), why);
    assert!(!out.contains("does not resolve"), "{out}");
    let (code, _, err) = room.run(&["--quiet"], "");
    assert_eq!(code, 0, "{err}");
    assert_eq!(line(&err, "output `total`"), why);
}

const LONG: &str = r#"nika: long-names
permits:
  tools: ["nika:jq"]
tasks:
  summarize_the_week:
    when: false
    invoke: { tool: "nika:jq", args: { input: 1, expression: "." } }
  fetch_all_invoices:
    invoke:
      tool: "nika:jq"
      args: { input: { items: [{ total: 3 }], currency: "EUR" }, expression: "." }
outputs:
  weekly_summary: ${{ tasks.summarize_the_week.output }}
  invoice_total: ${{ tasks.fetch_all_invoices.output.items[0].totall }}
"#;

/// #2256, #2557 · a long name takes more rows and hides nothing: what became of the task, and the
/// whole reference to correct, stay on the card.
#[test]
fn a_long_name_hides_neither_the_state_nor_the_reference() {
    let room = Room::new(LONG);
    let (code, card, err) = room.run(&[], "");
    assert_eq!(code, 0, "{card}{err}");
    let rows: Vec<&str> = card.lines().map(str::trim).collect();
    let under = |head: &str, count: usize| {
        let at = (rows.iter())
            .position(|row| *row == head)
            .unwrap_or_else(|| panic!("{head}:\n{card}"));
        rows[at + 1..=at + count].to_vec()
    };
    assert_eq!(
        under("weekly_summary  none", 1),
        ["task summarize_the_week was skipped"]
    );
    assert_eq!(
        under("invoice_total   missing", 2),
        [
            "tasks.fetch_all_invoices.output.items[0].totall",
            "`tasks.fetch_all_invoices.output.items[0]` has:"
        ],
        "{card}"
    );
    assert_eq!(
        under("`tasks.fetch_all_invoices.output.items[0]` has:", 1),
        ["total"]
    );
}

const EITHER: &str = r#"nika: either
permits:
  tools: ["nika:jq"]
tasks:
  a:
    when: false
    invoke: { tool: "nika:jq", args: { input: 1, expression: "." } }
  b:
    invoke: { tool: "nika:jq", args: { input: 1, expression: "null" } }
outputs:
  picked: "${{ tasks.a.status == 'success' ? tasks.a.output : tasks.b.output }}"
  skipped: "${{ tasks.a.status == 'success' ? tasks.a.output : null }}"
"#;

/// #2256 · a null that another task answered is not blamed on the skipped one.
#[test]
fn a_null_another_task_answered_is_not_blamed_on_a_skip() {
    let room = Room::new(EITHER);
    let (code, card, err) = room.run(&[], "");
    assert_eq!(code, 0, "{card}{err}");
    assert!(card.contains("picked   null"), "{card}");
    assert!(
        card.contains("skipped  none · task a was skipped"),
        "{card}"
    );
}

const FAILED_TYPO: &str = r#"nika: failed-typo
permits:
  exec: ["false"]
  tools: ["nika:jq"]
tasks:
  stats:
    invoke: { tool: "nika:jq", args: { input: { total: 79 }, expression: "." } }
  after_it:
    after: { stats: success }
    exec: { command: ["false"] }
outputs:
  total: ${{ tasks.stats.output.totl }}
"#;

/// #2557 · a run that failed left outputs out for that reason: none is said to be missing.
#[test]
fn a_failed_run_names_no_missing_output() {
    let room = Room::new(FAILED_TYPO);
    for flags in [&[][..], &["--output", "json"], &["--quiet"]] {
        let (code, out, err) = room.run(flags, "");
        assert_eq!(code, 1, "{out}{err}");
        assert!(!format!("{out}{err}").contains("missing"), "{out}{err}");
    }
}

const NO_MODEL: &str = r#"nika: no-model
permits: {}
tasks:
  greet:
    infer: { prompt: "hi", max_tokens: 300 }
"#;

/// A task that names no model, with no seat pinned, is refused by the run: its preview says the
/// same, with the run's exit, on both faces, and under a cap never says that it is admitted.
#[test]
fn a_dry_run_refuses_a_missing_model_as_the_run_does() {
    let room = Room::new(NO_MODEL);
    let (exit, _, err) = room.run(&[], "");
    assert_eq!(exit, 3, "{err}");
    let why = line(&err, "NIKA-1800").strip_prefix("nika run: ");
    let why = why.expect("the run's own refusal");
    for cap in [&[][..], &["--max-cost-usd", "1"]] {
        let (code, out, err) = room.run(&[&["--dry-run", "--json"][..], cap].concat(), "");
        assert_eq!(code, exit, "{out}{err}");
        let refusal: serde_json::Value = serde_json::from_str(&out).expect("one JSON object");
        assert_eq!(refusal["error"]["code"], "NIKA-1800", "{out}");
        assert_eq!(refusal["error"]["message"], why, "{out}");
        assert!(refusal.get("budget").is_none(), "{out}");
        let (code, out, err) = room.run(&[&["--dry-run"][..], cap].concat(), "");
        assert_eq!(code, exit, "{out}{err}");
        assert!(line(&out, "access: REFUSED").contains(why), "{out}");
        assert!(!out.contains("admitted"), "{out}");
    }
}

const EACH: &str = r#"nika: each
inputs:
  words:
    type: { array: string }
    required: true
permits:
  tools: ["nika:jq"]
tasks:
  shout:
    for_each:
      items: ${{ inputs.words }}
    with:
      word: ${{ item }}
    invoke:
      tool: "nika:jq"
      args: { input: "${{ with.word }}", expression: "ascii_upcase" }
  again:
    with: { all: "${{ tasks.shout.output }}" }
    for_each:
      items: ${{ with.all }}
    invoke:
      tool: "nika:jq"
      args: { input: "${{ item }}", expression: "ascii_downcase" }
outputs:
  shouted: ${{ tasks.again.output }}
"#;

/// #2227 · the preview counts the items of a list this invocation gave, on both faces; a list
/// only the run can produce stays unknown.
#[test]
fn a_dry_run_counts_the_list_it_was_given() {
    let room = Room::new(EACH);
    let words = r#"{"words": ["one", "two", "three"]}"#;
    let (code, plan, err) = room.run(&["--dry-run", "--inputs-json", "-"], words);
    assert_eq!(code, 0, "{plan}{err}");
    assert!(line(&plan, "◆ shout").ends_with("for_each ×3"), "{plan}");
    assert!(line(&plan, "◆ again").ends_with("for_each ×?"), "{plan}");
    let flags = ["--dry-run", "--json", "--inputs-json", "-"];
    let (code, plan, err) = room.run(&flags, words);
    assert_eq!(code, 0, "{plan}{err}");
    let plan: serde_json::Value = serde_json::from_str(&plan).expect("a JSON plan");
    assert_eq!(
        plan["tasks"],
        serde_json::json!([
            { "id": "shout", "verb": "invoke", "fan_out": { "count": 3 } },
            { "id": "again", "verb": "invoke", "fan_out": { "count": null } },
        ])
    );
}

const RETRY: &str = r#"nika: no-retry
permits:
  exec: ["false"]
tasks:
  fetch:
    exec: { command: ["false"] }
    retry: { max_attempts: 3 }
    on_error: { recover: "fallback" }
outputs:
  got: ${{ tasks.fetch.output }}
"#;

/// #1603 · a declared retry that a permanent failure never gets is said beside the count.
#[test]
fn a_retry_that_was_not_made_is_said_on_the_card() {
    let room = Room::new(RETRY);
    let (code, card, err) = room.run(&[], "");
    assert_eq!(code, 0, "{card}{err}");
    let rows: Vec<&str> = card.lines().map(str::trim).collect();
    let counts = (rows.iter())
        .position(|row| row.contains("0 retries"))
        .unwrap_or_else(|| panic!("the counts:\n{card}"));
    // The pipe's meter line sits between the counts and the notes.
    assert_eq!(
        rows[counts + 2],
        "fetch not tried again: the error is not temporary",
        "{card}"
    );
}

const LIMIT: &str = r#"nika: own-limit
permits:
  exec: ["sleep"]
tasks:
  fetch_invoice_lines:
    exec: { command: ["sleep", "5"] }
    timeout: 300ms
    retry: { max_attempts: 3 }
    on_error: { recover: "fallback" }
"#;

/// #1603 · a task that its own `timeout:` stopped and that was recovered says so, under its whole
/// name, and is not said to have failed for good. Its fallback value is not what it printed.
#[test]
fn a_task_stopped_at_its_own_limit_is_said_to_be() {
    let room = Room::new(LIMIT);
    let (code, card, err) = room.run(&[], "");
    assert_eq!(code, 0, "{card}{err}");
    let rows: Vec<&str> = card.lines().map(str::trim).collect();
    let head = (rows.iter())
        .position(|row| *row == "fetch_invoice_lines not tried again:")
        .unwrap_or_else(|| panic!("the note:\n{card}"));
    assert_eq!(rows[head + 1], "stopped at its own 300ms limit", "{card}");
    assert!(!card.contains("not temporary"), "{card}");
    assert!(!card.contains("printed"), "{card}");
}

const MIXED: &str = r#"nika: mixed-retries
permits:
  exec: ["false"]
tasks:
  again:
    exec: { command: ["false"] }
    retry: { max_attempts: 2, on_codes: [NIKA-EXEC-001] }
    on_error: { recover: null }
  left:
    exec: { command: ["false"] }
    retry: { max_attempts: 2 }
    on_error: { skip: true }
"#;

/// #1603 · a skipped task keeps no count of its tries, so once the run made a retry nobody can
/// say that this one was not tried again: the card stays silent.
#[test]
fn a_skip_is_not_judged_once_the_run_made_a_retry() {
    let room = Room::new(MIXED);
    let (code, card, err) = room.run(&[], "");
    assert_eq!(code, 0, "{card}{err}");
    assert!(
        card.contains("1 retry"),
        "the first task was retried:\n{card}"
    );
    assert!(!card.contains("not tried again"), "{card}");
}

const PARENT: &str = r#"nika: parent
model: mock/echo
permits: {}
tasks:
  think:
    infer: { prompt: "say a few words", max_tokens: 64 }
  call:
    invoke: { workflow: "./child.nika" }
outputs:
  both: "${{ tasks.think.output }} ${{ tasks.call.output.word }}"
"#;

const CHILD: &str = r#"nika: child
model: mock/echo
permits: {}
tasks:
  think:
    infer: { prompt: "say more words than the parent does", max_tokens: 64 }
outputs:
  word: ${{ tasks.think.output }}
"#;

/// #2413 · the token count is the run's own; a run that called a child workflow says so, and a
/// run that called none does not.
#[test]
fn a_token_count_that_leaves_out_child_runs_says_so() {
    const NOTE: &str = "tokens of this run only, child runs not counted";
    let room = Room::new(PARENT);
    room.file("child.nika", CHILD);
    let (code, card, err) = room.run(&[], "");
    assert_eq!(code, 0, "{card}{err}");
    assert!(card.contains(" tok"), "the run reports tokens:\n{card}");
    assert_eq!(line(&card, "child runs"), NOTE);
    let alone = Room::new(CHILD);
    let (code, card, err) = alone.run(&[], "");
    assert_eq!(code, 0, "{card}{err}");
    assert!(!card.contains("child runs"), "{card}");
}

/// #1249 · a program's last lines are on the card of a run with no `outputs:` to show, under the
/// name of the task that ran it and each marked as printed; a run that declares its outputs, or a
/// `--task` that shows its task's own result, already shows its answer.
#[test]
fn the_end_of_what_a_program_printed_is_on_the_card() {
    let greet = r#"nika: greet
permits:
  exec: ["printf"]
tasks:
  greet:
    exec: { command: ["printf", "one\ntwo\nthree\nhello\n"] }
"#;
    let room = Room::new(greet);
    let (code, card, err) = room.run(&[], "");
    assert_eq!(code, 0, "{card}{err}");
    let rows: Vec<&str> = card.lines().map(str::trim).collect();
    let head = (rows.iter())
        .position(|row| *row == "greet printed, last 3 of 4 lines:")
        .unwrap_or_else(|| panic!("the printed lines:\n{card}"));
    assert_eq!(
        rows[head + 1..head + 5],
        [
            "│ two",
            "│ three",
            "│ hello",
            "see it whole: nika trace outputs"
        ]
    );
    let (code, card, err) = room.run(&["--task", "greet"], "");
    assert_eq!(code, 0, "{card}{err}");
    assert!(!card.contains("printed"), "{card}");
    assert!(card.contains("greet  \"one two"), "{card}");
    let declared = Room::new(&format!(
        "{greet}outputs:\n  said: ${{{{ tasks.greet.output }}}}\n"
    ));
    let (code, card, err) = declared.run(&[], "");
    assert_eq!(code, 0, "{card}{err}");
    assert!(!card.contains("printed"), "{card}");
}

const FAILED: &str = r#"nika: second-fails
permits:
  exec: ["printf", "false"]
tasks:
  first:
    exec: { command: ["printf", "first was fine"] }
  second:
    after: { first: success }
    exec: { command: ["false"] }
"#;

/// #1249 · on a run that failed, the lines of a task that went well would read as the words of
/// the one that failed: the card shows none.
#[test]
fn a_failed_run_shows_no_printed_line_of_another_task() {
    let room = Room::new(FAILED);
    let (code, card, err) = room.run(&[], "");
    assert_eq!(code, 1, "{card}{err}");
    assert!(card.contains("second"), "{card}");
    assert!(!card.contains("first was fine"), "{card}");
}

const FAN: &str = r#"nika: fan-writes
permits:
  tools: ["nika:write"]
  fs: { write: ["./out/**"] }
tasks:
  save:
    for_each: { items: ["a.txt", "taken", "c.txt", "d.txt"] }
    invoke:
      tool: "nika:write"
      args: { path: "./out/${{ item }}", content: "hello" }
    on_error: { recover: "not written" }
  one:
    invoke: { tool: "nika:write", args: { path: "./out/single.txt", content: "hello" } }
"#;

/// #2562 · the files a `for_each` wrote are named under `wrote` like the others, on one line;
/// the item whose write failed, a folder standing at its path, is not among them. The recorded
/// run reads the same.
#[test]
fn the_files_of_a_fan_out_are_named_on_the_card() {
    let room = Room::new(FAN);
    std::fs::create_dir_all(room.work().join("out/taken")).expect("a folder in the way");
    let (code, card, err) = room.run(&[], "");
    assert_eq!(code, 0, "{card}{err}");
    let wrote = |text: &str| -> Vec<String> {
        (text.lines())
            .filter_map(|line| line.find("wrote ").map(|at| line[at..].to_owned()))
            .map(|line| line.trim_end_matches([' ', '│', '|']).to_owned())
            .collect()
    };
    let fan = "wrote 3 files in ./out/ (a.txt, c.txt, d.txt)";
    assert_eq!(
        wrote(&card),
        [fan, "wrote ./out/single.txt (5B)", "wrote .nika/traces"],
        "{card}"
    );
    let (code, shown, err) = room.paste("nika trace show");
    assert_eq!(code, 0, "{shown}{err}");
    assert_eq!(wrote(&shown), [fan, "wrote ./out/single.txt"], "{shown}");
}

const PAGE: &str = r#"nika: rehearsal-page
model: mock/echo
permits:
  tools: ["nika:write"]
  fs: { write: ["./out/**"] }
tasks:
  summary:
    infer: { max_tokens: 300, prompt: "One sentence about tides." }
  save:
    with: { s: "${{ tasks.summary.output }}" }
    invoke:
      tool: "nika:write"
      args: { path: "./out/page.md", content: "${{ with.s }}", create_dirs: true, overwrite: true }
"#;

/// #2573 · a rehearsal over a finished page says that it replaced it and what the page holds
/// now. The first rehearsal replaced nothing and keeps its card.
#[test]
fn a_rehearsal_says_that_it_replaced_a_file() {
    let room = Room::new(PAGE);
    let holds = "the replaced file now holds this rehearsal's output";
    let (code, card, err) = room.run(&[], "");
    assert_eq!(code, 0, "{card}{err}");
    assert!(card.contains("wrote ./out/page.md ("), "{card}");
    assert!(!card.contains("replaced"), "{card}");

    let page = room.work().join("out/page.md");
    std::fs::write(&page, "The page of the month, finished.").expect("a real page");
    let (code, card, err) = room.run(&[], "");
    assert_eq!(code, 0, "{card}{err}");
    assert!(card.contains("replaced ./out/page.md ("), "{card}");
    assert!(card.contains(holds), "{card}");
    assert!(!card.contains("wrote ./out/page.md"), "{card}");
    // What the run does is unchanged: the page is the echo.
    let now = std::fs::read_to_string(&page).expect("the page");
    assert!(now.contains("One sentence about tides."), "{now}");
}
