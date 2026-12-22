// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
#![allow(clippy::expect_used, clippy::panic)]
// This suite's WHOLE JOB is to execute the real `nika-cli` binary
// (CARGO_BIN_EXE) — the bin_smoke carve-out class.
#![allow(clippy::disallowed_types)]

//! Composition end-to-end — REAL child execution through the REAL
//! binary (spec `14-composition.md` · the wave's demonstration):
//!
//! - a parent `invoke: workflow:` runs the child as a NESTED run over
//!   real files + a real subprocess; the child's typed `outputs:`
//!   remount as the parent task's value (law 2, both halves)
//! - the trace FOREST exists on disk: two journal files, two hash
//!   chains, each intact (law 8) — and the PARENT's chained frame
//!   embeds the CHILD's chain head, so the parent's receipt commits to
//!   the child's (law 9 · verified with an independent re-walk, not the
//!   engine's own verifier)
//! - a static cycle is refused at check (`NIKA-COMP-003` · law 7)
//! - a child effect outside the parent's declared boundary is refused
//!   at check (`NIKA-COMP-002` · laws 3/4)
//! - a templated target is refused at check (`NIKA-COMP-001` · law 1)
//! - a missing required child input is refused at check
//!   (`NIKA-COMP-004` · law 2)
//! - an ACYCLIC chain deeper than the run-recursion bound fails CLOSED
//!   at run (`NIKA-SEC-003` — the backstop static acyclicity cannot
//!   cover, demonstrated on real nesting)
//! - the parent task's `timeout:` bounds the child run (law 6, time
//!   half — the child future is dropped at the deadline)

use std::io::Write as _;
use std::process::Command;

#[path = "support/hostless.rs"]
mod hostless;

fn bin() -> Command {
    hostless::command(env!("CARGO_BIN_EXE_nika"))
}

fn write_fixture(dir: &std::path::Path, name: &str, yaml: &str) -> std::path::PathBuf {
    let path = dir.join(name);
    let mut f = std::fs::File::create(&path).expect("fixture file");
    f.write_all(yaml.as_bytes()).expect("fixture body");
    path
}

fn tmp_dir(name: &str) -> std::path::PathBuf {
    let base = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join("target")
        .join("tmp");
    let dir = base.join(format!("{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("tmp dir");
    dir
}

/// Run the binary in `dir` and return (exit code, stdout+stderr). The environment is the
/// test's own: no provider key or other variable of the shell that runs the suite, a scratch
/// `HOME` (never the developer's `~/.nika`), the keychain off, and the system `PATH` the
/// fixtures' programs and the OS sandboxes live on.
fn run_in(dir: &std::path::Path, args: &[&str]) -> (i32, String) {
    let home = dir.join("home");
    std::fs::create_dir_all(&home).expect("scratch home");
    let out = bin()
        .current_dir(dir)
        .env_clear()
        .env("HOME", &home)
        .env("PATH", "/usr/bin:/bin")
        .env("NIKA_KEYCHAIN", "off")
        .args(args)
        .output()
        .expect("binary runs");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    (out.status.code().unwrap_or(-1), text)
}

const CHILD: &str = r#"
nika: greet-child
inputs:
  name: { type: string, required: true }
permits: { exec: ["echo"] }
tasks:
  greet:
    exec: { command: ["echo", "hello ${{ inputs.name }}"] }
outputs:
  greeting: { value: "${{ tasks.greet.output }}", type: string }
"#;

const PARENT: &str = r#"
nika: greet-parent
permits: { exec: ["echo"] }
tasks:
  call:
    invoke:
      workflow: "./child.nika"
      args: { name: "composition" }
    returns: { object: { greeting: string } }
outputs:
  echoed: { value: "${{ tasks.call.output.greeting }}", type: string }
"#;

// ─── the real-run demonstrations ─────────────────────────────────────────

/// LAW 2 (both halves) on a REAL nested run: the parent calls the child
/// (real file · real `echo` subprocess); the child's typed outputs
/// remount as the parent task's value and flow into the parent's own
/// `outputs:`.
#[test]
fn child_runs_for_real_and_typed_outputs_remount() {
    let dir = tmp_dir("comp-real-run");
    write_fixture(&dir, "child.nika", CHILD);
    let parent = write_fixture(&dir, "parent.nika", PARENT);
    let (code, text) = run_in(
        &dir,
        &["run", parent.to_str().expect("utf8"), "--output", "json"],
    );
    assert_eq!(code, 0, "the composed run settles green:\n{text}");
    // The parent's own outputs carry the CHILD-produced value.
    let json_line = text
        .lines()
        .find(|l| l.trim_start().starts_with('{'))
        .expect("--output json emits the outputs object");
    let v: serde_json::Value = serde_json::from_str(json_line.trim()).expect("outputs JSON");
    assert_eq!(
        v["echoed"], "hello composition",
        "child echo → child typed output → parent task value → parent output:\n{text}"
    );
}

// Independent chain walk: line N's `chain` field = sha256 hex of
// line N-1's exact bytes (genesis: sha256 of b"nika-trace-v1").
// Wire shape: `fields` is an array of `{key, value}` pairs.
fn wire_field(event: &serde_json::Value, key: &str) -> Option<String> {
    event["fields"].as_array()?.iter().find_map(|f| {
        (f["key"] == key).then(|| match &f["value"] {
            serde_json::Value::String(s) => s.clone(),
            other => other.to_string(),
        })
    })
}
fn walk(path: &std::path::Path) -> (String, String, Vec<serde_json::Value>) {
    use sha2::{Digest as _, Sha256};
    let raw = std::fs::read_to_string(path).expect("journal reads");
    let mut prev = format!("{:x}", Sha256::digest(b"nika-trace-v1"));
    let mut events = Vec::new();
    let mut wf_id = String::new();
    for line in raw.lines() {
        let v: serde_json::Value = serde_json::from_str(line).expect("journal line is JSON");
        assert_eq!(
            v["chain"].as_str().expect("chain field"),
            prev,
            "chain intact at every line of {}",
            path.display()
        );
        prev = format!("{:x}", Sha256::digest(line.as_bytes()));
        if let Some(id) = wire_field(&v, "workflow") {
            wf_id = id;
        }
        events.push(v);
    }
    (prev, wf_id, events)
}

/// LAWS 8 + 9 on disk: two journal files (the FOREST — the child keeps
/// its OWN chain), each chain intact under an INDEPENDENT re-walk (this
/// test's own sha256, not the engine's verifier), and the parent's
/// hash-chained `task_completed` frame embeds the child's chain HEAD —
/// the Merkle commitment: tamper with the child's journal and the
/// parent's committed head no longer matches.
#[test]
fn trace_forest_two_chains_and_the_parent_commits_to_the_child() {
    let dir = tmp_dir("comp-forest");
    write_fixture(&dir, "child.nika", CHILD);
    let parent = write_fixture(&dir, "parent.nika", PARENT);
    let (code, text) = run_in(&dir, &["run", parent.to_str().expect("utf8")]);
    assert_eq!(code, 0, "{text}");

    let traces = dir.join(".nika").join("traces");
    let mut files: Vec<std::path::PathBuf> = std::fs::read_dir(&traces)
        .expect("trace dir exists")
        .map(|e| e.expect("entry").path())
        .collect();
    files.sort();
    assert_eq!(
        files.len(),
        2,
        "a forest: parent + child journals: {files:?}"
    );

    let walked: Vec<(String, String, Vec<serde_json::Value>)> =
        files.iter().map(|p| walk(p)).collect();
    let parent_walk = walked
        .iter()
        .find(|(_, id, _)| id == "greet-parent")
        .expect("parent journal present");
    let child_walk = walked
        .iter()
        .find(|(_, id, _)| id == "greet-child")
        .expect("child journal present");

    // The parent's terminal frame for the call task carries the child row…
    let child_row = parent_walk
        .2
        .iter()
        .find_map(|e| wire_field(e, "child"))
        .expect("the parent frame records the child row");
    let row: serde_json::Value = serde_json::from_str(&child_row).expect("child row is JSON");
    assert_eq!(row["target"], "./child.nika");
    assert_eq!(row["outcome"], "success");
    // …whose chain head IS the child journal's independently-walked head
    // AT COMMIT TIME. The child journal gains its own terminal frames
    // AFTER the parent frame was cut, so the committed head must appear
    // as the `chain` field of one of the child's own lines (the head-at-
    // that-moment) — tampering with any earlier child line breaks this.
    let committed = row["chain_head"].as_str().expect("chain_head");
    let child_heads: Vec<&str> = child_walk
        .2
        .iter()
        .filter_map(|e| e["chain"].as_str())
        .collect();
    assert!(
        child_heads.contains(&committed) || committed == child_walk.0,
        "the parent's committed head is a real point of the child's chain \
         (law 9): committed {committed} · child heads {child_heads:?} · final {}",
        child_walk.0
    );
    // …and the child's definition hash rides too (the pre-W6 identity).
    assert!(
        row["def_hash"].as_str().is_some_and(|h| h.len() == 64),
        "{row}"
    );
}

/// LAW 7 at check: a two-file cycle is refused (`NIKA-COMP-003`) before
/// any run — over the REAL resolver (relative paths on disk).
#[test]
fn static_cycle_is_refused_at_check() {
    let dir = tmp_dir("comp-cycle");
    let a = r#"
nika: a
tasks:
  go:
    invoke: { workflow: "./b.nika" }
"#;
    let b = r#"
nika: b
tasks:
  back:
    invoke: { workflow: "./a.nika" }
"#;
    let pa = write_fixture(&dir, "a.nika", a);
    write_fixture(&dir, "b.nika", b);
    let (code, text) = run_in(&dir, &["check", pa.to_str().expect("utf8")]);
    assert_eq!(code, 2, "file findings:\n{text}");
    assert!(text.contains("NIKA-COMP-003"), "{text}");
    // …and `run` refuses through the SAME gate (check≡run).
    let (code, text) = run_in(&dir, &["run", pa.to_str().expect("utf8")]);
    assert_ne!(code, 0);
    assert!(text.contains("NIKA-COMP-003"), "{text}");
}

/// LAWS 3/4 at check: the child's inferred effect boundary must fit
/// inside the parent's DECLARED boundary (`NIKA-COMP-002`).
#[test]
fn child_effect_outside_the_parent_boundary_is_refused() {
    let dir = tmp_dir("comp-contain");
    let parent = r#"
nika: contained-parent
permits:
  net:
    http: ["api.example.com"]
tasks:
  call:
    invoke:
      workflow: "./child.nika"
      args: { name: "x" }
"#;
    write_fixture(&dir, "child.nika", CHILD); // child does EXEC
    let pp = write_fixture(&dir, "parent.nika", parent);
    let (code, text) = run_in(&dir, &["check", pp.to_str().expect("utf8")]);
    assert_eq!(code, 2, "{text}");
    assert!(text.contains("NIKA-COMP-002"), "{text}");
}

/// LAW 1 at check: a templated target is refused (`NIKA-COMP-001`) —
/// purely, no child file needed.
#[test]
fn templated_target_is_refused_at_check() {
    let dir = tmp_dir("comp-templated");
    let parent = r#"
nika: t
const:
  which: "a"
tasks:
  call:
    invoke: { workflow: "./sub-${{ const.which }}.nika" }
"#;
    let pp = write_fixture(&dir, "parent.nika", parent);
    let (code, text) = run_in(&dir, &["check", pp.to_str().expect("utf8")]);
    assert_eq!(code, 2, "{text}");
    assert!(text.contains("NIKA-COMP-001"), "{text}");
}

/// LAW 2 at check: a missing required child input is `NIKA-COMP-004`.
#[test]
fn missing_required_child_input_is_refused_at_check() {
    let dir = tmp_dir("comp-args");
    write_fixture(&dir, "child.nika", CHILD); // requires `name`
    let parent = r#"
nika: p
tasks:
  call:
    invoke: { workflow: "./child.nika" }
"#;
    let pp = write_fixture(&dir, "parent.nika", parent);
    let (code, text) = run_in(&dir, &["check", pp.to_str().expect("utf8")]);
    assert_eq!(code, 2, "{text}");
    assert!(text.contains("NIKA-COMP-004"), "{text}");
    assert!(text.contains("`name`"), "{text}");
}

/// LAW 2 on an argument only the run knows: a child input's declared `pattern:` judges the value
/// the parent hands over, before any task of the child runs. The refusal names the input, the
/// place in it and the pattern, never the value (an argument can carry a secret).
#[test]
fn a_child_argument_outside_its_declared_pattern_is_refused_before_the_child_runs() {
    let dir = tmp_dir("comp-pattern");
    let child = r#"
nika: held-child
inputs:
  card: { type: { object: { code: { string: { pattern: "^[0-9]{4}$" } } } }, required: true }
permits: { exec: ["touch", "echo"], fs: { write: ["./ran/"] } }
tasks:
  mark: { exec: { command: ["touch", "ran/mark"] } }
  say: { after: { mark: success }, exec: { command: ["echo", "${{ inputs.card.code }}"] } }
outputs:
  said: { value: "${{ tasks.say.output }}", type: string }
"#;
    let parent = r#"
nika: held-parent
inputs:
  code: { type: string, required: true }
permits: { exec: ["touch", "echo"], fs: { write: ["./ran/"] } }
tasks:
  call:
    invoke:
      workflow: "./child.nika"
      args: { card: { code: "${{ inputs.code }}" } }
outputs:
  said: { value: "${{ tasks.call.output.said }}", type: string }
"#;
    write_fixture(&dir, "child.nika", child);
    let pp = write_fixture(&dir, "parent.nika", parent);
    let pp = pp.to_str().expect("utf8");
    let ran = dir.join("ran/mark");

    let (code, text) = run_in(&dir, &["run", pp, "--var", "code=wxyz9"]);
    assert_ne!(code, 0, "{text}");
    assert!(text.contains("NIKA-COMP-004"), "{text}");
    assert!(
        text.contains("`card`") && text.contains("`code`") && text.contains("^[0-9]{4}$"),
        "the input, the place and the pattern: {text}"
    );
    assert!(!ran.exists(), "no task of the child ran: {text}");

    let (code, text) = run_in(&dir, &["run", pp, "--var", "code=0042"]);
    assert_eq!(code, 0, "{text}");
    assert!(ran.exists(), "{text}");
}

/// A child whose input is bounded, leaving `ran/mark` once it starts.
const BOUNDED_CHILD: &str = r#"
nika: bounded-child
inputs:
  n: { type: { integer: { min: 1, max: 10 } }, default: 5 }
permits: { exec: ["touch", "echo"], fs: { write: ["./ran/"] } }
tasks:
  mark: { exec: { command: ["touch", "ran/mark"] } }
  say: { after: { mark: success }, exec: { command: ["echo", "n is ${{ inputs.n }}"] } }
outputs:
  said: { value: "${{ tasks.say.output }}", type: string }
"#;

/// LAW 2 on a value only the run knows, whatever the child declares: `nika run child.nika --var
/// n=99` and a parent that hands over 99 are refused alike, before any task of the child runs. A
/// text inside the bounds is the integer the child declares, as it is for `--var`.
#[test]
fn a_child_argument_is_judged_as_var_judges_it() {
    let dir = tmp_dir("comp-bounded");
    let parent = r#"
nika: bounded-parent
inputs:
  n: { type: string, required: true }
permits: { exec: ["touch", "echo"], fs: { write: ["./ran/"] } }
tasks:
  call:
    invoke: { workflow: "./child.nika", args: { n: "${{ inputs.n }}" } }
outputs:
  said: { value: "${{ tasks.call.output.said }}", type: string }
"#;
    let child = write_fixture(&dir, "child.nika", BOUNDED_CHILD);
    let parent = write_fixture(&dir, "parent.nika", parent);
    let (child, parent) = (
        child.to_str().expect("utf8"),
        parent.to_str().expect("utf8"),
    );
    let expects = r#"expects `{"integer":{"max":10,"min":1}}`"#;
    let ran = dir.join("ran/mark");
    for (value, found) in [
        ("n=99", "found a number outside that range"),
        ("n=many", "found string"),
    ] {
        let (code, by_hand) = run_in(&dir, &["run", child, "--var", value]);
        assert_eq!(code, 3, "{by_hand}");
        assert!(by_hand.contains(expects), "{by_hand}");
        let (code, text) = run_in(&dir, &["run", parent, "--var", value]);
        assert_eq!(code, 1, "{text}");
        assert!(text.contains("NIKA-COMP-004"), "{text}");
        assert!(
            text.contains("task `call`")
                && text.contains("input `n` is declared integer from 1 to 10")
                && text.contains(found)
                && text.contains(expects),
            "the task, the input, what it declares and what it found: {text}"
        );
        assert!(
            !text.contains("mock model"),
            "no model answers here: {text}"
        );
        assert!(!ran.exists(), "no task of the child ran: {text}");
    }
    let (code, text) = run_in(&dir, &["run", parent, "--var", "n=10"]);
    assert_eq!(code, 0, "{text}");
    assert!(text.contains("n is 10") && ran.exists(), "{text}");
}

/// A child whose input is a text and which counts what it holds: a list turned into text would
/// count its characters.
const COUNTING_CHILD: &str = r#"
nika: counting-child
inputs:
  x: { type: string, required: true }
permits: { tools: ["nika:jq"] }
tasks:
  count: { invoke: { tool: "nika:jq", args: { input: ["${{ inputs.x }}"], expression: ".[0] | length" } } }
outputs:
  counted: { value: "${{ tasks.count.output }}", type: integer }
"#;

/// A list given to a text input is refused the same way whether it is written in the file, which
/// `nika check` reads, or computed, which only the run can know.
#[test]
fn a_child_refuses_a_computed_list_as_check_refuses_the_written_one() {
    let dir = tmp_dir("comp-list-text");
    let parent = |given: &str, expression: &str| {
        format!(
            r#"
nika: listing-parent
permits: {{ tools: ["nika:jq"] }}
tasks:
  list: {{ invoke: {{ tool: "nika:jq", args: {{ input: ["a", "b"], expression: "{expression}" }} }} }}
  call:
    with: {{ l: "${{{{ tasks.list.output }}}}" }}
    invoke: {{ workflow: "./child.nika", args: {{ x: {given} }} }}
outputs:
  counted: {{ value: "${{{{ tasks.call.output.counted }}}}", type: integer }}
"#
        )
    };
    write_fixture(&dir, "child.nika", COUNTING_CHILD);
    let written = write_fixture(&dir, "written.nika", &parent(r#"["a", "b"]"#, "."));
    let (code, text) = run_in(&dir, &["check", written.to_str().expect("utf8")]);
    assert_eq!(code, 2, "{text}");
    assert!(text.contains("NIKA-COMP-004"), "{text}");

    let computed = write_fixture(&dir, "computed.nika", &parent(r#""${{ with.l }}""#, "."));
    let computed = computed.to_str().expect("utf8");
    let (code, text) = run_in(&dir, &["check", computed]);
    assert_eq!(code, 0, "check cannot know what the task gives: {text}");
    let (code, text) = run_in(&dir, &["run", computed]);
    assert_eq!(code, 1, "{text}");
    assert!(
        text.contains("NIKA-COMP-004") && text.contains("is declared string, found array"),
        "{text}"
    );

    // The way to hand its text over: `["a","b"]`, nine characters.
    let as_text = write_fixture(&dir, "text.nika", &parent(r#""${{ with.l }}""#, "tojson"));
    let (code, text) = run_in(&dir, &["run", as_text.to_str().expect("utf8")]);
    assert_eq!(code, 0, "{text}");
    assert!(text.contains('9'), "{text}");
}

/// On a rehearsal, the text of a mock model reaches a typed input of a child and is refused: the
/// refusal says where that text comes from, and the way out it offers works.
#[test]
fn a_child_refusing_a_mock_answer_says_it_is_a_mock_answer() {
    let dir = tmp_dir("comp-mock");
    let parent = |returns: &str| {
        format!(
            r#"
nika: mocked-parent
model: mock/echo
permits: {{ exec: ["touch", "echo"], fs: {{ write: ["./ran/"] }} }}
tasks:
  pick:
    infer: {{ prompt: "Pick a number.", max_tokens: 32 }}
{returns}  call:
    with: {{ n: "${{{{ tasks.pick.output }}}}" }}
    invoke: {{ workflow: "./child.nika", args: {{ n: "${{{{ with.n }}}}" }} }}
outputs:
  said: {{ value: "${{{{ tasks.call.output.said }}}}", type: string }}
"#
        )
    };
    write_fixture(&dir, "child.nika", BOUNDED_CHILD);
    let untyped = write_fixture(&dir, "untyped.nika", &parent(""));
    let (code, text) = run_in(&dir, &["run", untyped.to_str().expect("utf8")]);
    assert_eq!(code, 1, "{text}");
    assert!(
        text.contains("NIKA-COMP-004")
            && text.contains(
                "this run answers with a mock model, whose text does not follow a type: give the \
                 task a `returns:` or rehearse with a real model"
            ),
        "{text}"
    );
    let returns = "    returns: { integer: { min: 1, max: 10 } }\n";
    let typed = write_fixture(&dir, "typed.nika", &parent(returns));
    let (code, text) = run_in(&dir, &["run", typed.to_str().expect("utf8")]);
    assert_eq!(code, 0, "{text}");
}

/// The same on a resume: the value a child is given after the answer is judged like any other.
#[test]
fn a_resumed_run_judges_what_it_gives_a_child() {
    let dir = tmp_dir("comp-bounded-resume");
    let parent = r#"
nika: bounded-gate
inputs:
  n: { type: string, required: true }
permits: { exec: ["touch", "echo"], tools: ["nika:prompt"], fs: { write: ["./ran/"] } }
tasks:
  ok:
    invoke: { tool: "nika:prompt", args: { mode: "confirm", message: "Go on?" } }
  call:
    with: { go: "${{ tasks.ok.output }}" }
    when: "${{ with.go == true }}"
    invoke: { workflow: "./child.nika", args: { n: "${{ inputs.n }}" } }
outputs:
  said: { value: "${{ tasks.call.output.said }}", type: string }
"#;
    write_fixture(&dir, "child.nika", BOUNDED_CHILD);
    let parent = write_fixture(&dir, "parent.nika", parent);
    let parent = parent.to_str().expect("utf8");
    let ran = dir.join("ran/mark");
    for (value, fits) in [("n=99", false), ("n=10", true)] {
        let (code, text) = run_in(&dir, &["run", parent, "--var", value]);
        assert_eq!(code, 4, "the parent pauses: {text}");
        let trace = resume_trace(&text, &["--answer ok="]);
        let answer = ["--resume", &trace, "--answer", "ok=true", "--var", value];
        let (code, text) = run_in(&dir, &[&["run", parent], &answer[..]].concat());
        assert_eq!(code, i32::from(!fits), "{text}");
        assert_eq!(text.contains("NIKA-COMP-004"), !fits, "{text}");
        assert_eq!(ran.exists(), fits, "{text}");
    }
}

/// The `NIKA-SEC-003` backstop on REAL nesting: a 10-deep ACYCLIC chain
/// passes the static check (no cycle to refuse) but the run refuses
/// FAIL-CLOSED at the recursion bound — the deepest refusal's code
/// propagates up the failure chain verbatim (one voice).
#[test]
fn acyclic_chain_beyond_the_depth_bound_fails_closed_at_run() {
    let dir = tmp_dir("comp-depth");
    // f0 → f1 → … → f9 → (echo)
    for i in 0..10 {
        let body = if i == 9 {
            "\
nika: f9
permits: { exec: [\"echo\"] }
tasks:
  leaf:
    exec: { command: [\"echo\", \"bottom\"] }
"
            .to_owned()
        } else {
            format!(
                "\
nika: f{i}
permits: {{ exec: [\"echo\"] }}
tasks:
  descend:
    invoke: {{ workflow: \"./f{}.nika\" }}
",
                i + 1
            )
        };
        write_fixture(&dir, &format!("f{i}.nika"), &body);
    }
    let root = dir.join("f0.nika");
    // Static check: ACYCLIC — green (the cycle law has nothing to say).
    let (code, text) = run_in(&dir, &["check", root.to_str().expect("utf8")]);
    assert_eq!(code, 0, "an acyclic chain checks clean:\n{text}");
    // Run: the 9th nesting exceeds MAX_RUN_DEPTH=8 — refused fail-closed.
    let (code, text) = run_in(&dir, &["run", root.to_str().expect("utf8")]);
    assert_eq!(code, 1, "a workflow failure, not a crash:\n{text}");
    assert!(text.contains("NIKA-SEC-003"), "{text}");
}

/// LAW 6, COST half — and law 5 (resources summed) is how it is
/// enforced: a parent carrying NO priced task of its own is refused
/// BEFORE IT STARTS because the CHILD's floor exceeds the parent's
/// `--max-cost-usd`. Block-before-spend, not a mid-run cut: nothing
/// executes, no trace is written, no provider is touched (hermetic —
/// the floor is static, so no key and no network are needed).
///
/// Three faces, because one would not distinguish the mechanisms:
/// (a) the composed refusal names a floor the parent alone cannot
/// explain; (b) the child ALONE under the same budget is refused with
/// the SAME number to the cent — so that floor is the child's own,
/// summed into the parent (law 5); (c) an UNPRICED child under the same
/// tiny budget runs green — the gate reads the FLOOR, and composition
/// never refuses spuriously.
#[test]
fn the_child_floor_bounds_the_parent_budget_before_any_token() {
    let dir = tmp_dir("comp-budget");
    let priced = "\
nika: spender
model: openrouter/qwen/qwen3-32b
tasks:
  think:
    infer: { prompt: \"hi\", max_tokens: 60000 }
";
    let unpriced = priced.replace("openrouter/qwen/qwen3-32b", "mock/echo");
    let parent_of = |child: &str| {
        format!(
            "nika: thrifty\ntasks:\n  call:\n    \
             invoke: {{ workflow: \"./{child}\" }}\n"
        )
    };
    write_fixture(&dir, "priced-child.nika", priced);
    write_fixture(&dir, "unpriced-child.nika", &unpriced);
    let p_priced = write_fixture(&dir, "p1.nika", &parent_of("priced-child.nika"));
    let p_unpriced = write_fixture(&dir, "p2.nika", &parent_of("unpriced-child.nika"));

    // (a) the composed floor refuses the run before it starts.
    let (code, text) = run_in(
        &dir,
        &[
            "run",
            p_priced.to_str().expect("utf8"),
            "--max-cost-usd",
            "0.0001",
        ],
    );
    assert_eq!(code, 2, "a refusal to START, not a failure:\n{text}");
    assert!(
        text.contains("refusing to start") && text.contains("at its declared limits"),
        "the refusal names the floor:\n{text}"
    );
    let floor = text
        .split("spends at least ")
        .nth(1)
        .and_then(|s| s.split_whitespace().next())
        .expect("the floor figure")
        .to_owned();
    // Nothing ran: no journal, so not one token could have been spent.
    assert!(
        !dir.join(".nika").join("traces").exists()
            || std::fs::read_dir(dir.join(".nika").join("traces"))
                .into_iter()
                .flatten()
                .count()
                == 0,
        "block-before-spend writes no trace: {floor}"
    );

    // (b) the child ALONE, same budget → the SAME floor to the cent.
    let (code, alone) = run_in(
        &dir,
        &[
            "run",
            dir.join("priced-child.nika").to_str().expect("utf8"),
            "--max-cost-usd",
            "0.0001",
        ],
    );
    assert_eq!(code, 2, "{alone}");
    assert!(
        alone.contains(&floor),
        "the parent's floor IS the child's own (law 5 · summed): parent said \
         {floor}, child alone said:\n{alone}"
    );

    // (c) an unpriced child under the same tiny budget RUNS — the gate
    // reads the floor, and composition never refuses spuriously.
    let (code, cheap) = run_in(
        &dir,
        &[
            "run",
            p_unpriced.to_str().expect("utf8"),
            "--max-cost-usd",
            "0.0001",
        ],
    );
    assert_eq!(code, 0, "an unpriced child costs no dollars:\n{cheap}");
    assert!(
        !cheap.contains("refusing to start"),
        "no spurious refusal:\n{cheap}"
    );
}

/// LAW 6, time half, on a REAL child: the parent task's `timeout:`
/// bounds the whole nested run — the child (which would sleep 5s) is
/// dropped at the deadline and the parent settles fast.
#[test]
fn parent_timeout_bounds_the_real_child() {
    let dir = tmp_dir("comp-deadline");
    let child = r#"
nika: sleeper
permits: { exec: ["sleep"] }
tasks:
  nap:
    exec: { command: ["sleep", "5"] }
"#;
    let parent = r#"
nika: impatient
permits: { exec: ["sleep"] }
tasks:
  call:
    invoke: { workflow: "./child.nika" }
    timeout: 1s
"#;
    write_fixture(&dir, "child.nika", child);
    let pp = write_fixture(&dir, "parent.nika", parent);
    let (code, text) = run_in(&dir, &["run", pp.to_str().expect("utf8")]);
    assert_eq!(code, 1, "the parent settles a task failure:\n{text}");
    // Judge the bounded task interval, excluding binary startup, project
    // discovery and preflight, whose scheduling cost is unrelated to law 6.
    let journals: Vec<_> = std::fs::read_dir(dir.join(".nika/traces"))
        .expect("trace forest exists")
        .map(|entry| entry.expect("journal entry").path())
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "ndjson")
        })
        .map(|path| walk(&path))
        .collect();
    let parent_events = &journals
        .iter()
        .find(|(_, id, _)| id == "impatient")
        .expect("parent journal exists")
        .2;
    let failure = parent_events
        .iter()
        .find(|event| {
            event["kind"] == "task_failed" && wire_field(event, "task").as_deref() == Some("call")
        })
        .expect("the parent call has a failure receipt");
    assert!(
        wire_field(failure, "detail")
            .expect("failure detail")
            .contains("NIKA-TIMEOUT-001"),
        "a timeout, not an unrelated startup or invocation failure: {failure}"
    );
    let duration_ms: u64 = wire_field(failure, "duration_ms")
        .expect("task duration")
        .parse()
        .expect("duration is milliseconds");
    assert!(
        duration_ms < 4_000,
        "the 1s parent timeout must bound its 5s child, including cancellation grace: {duration_ms}ms"
    );
    let child_events = &journals
        .iter()
        .find(|(_, id, _)| id == "sleeper")
        .expect("the real child began its own journal")
        .2;
    assert!(
        !child_events
            .iter()
            .any(|event| event["kind"] == "task_completed"),
        "the child cannot finish its sleep after the parent times out: {child_events:?}"
    );
}

// ─── the depth bound on ONE native stack ─────────────────────────────────
//
// Every child run is polled inside its parent's dispatch on the run's own
// thread. The depth law (eight child edges · the ninth refused) is the only
// nesting limit: no build profile may exhaust the main thread first.

/// Every level's grant: the leaf's effects, so each parent contains its child.
const DEEP_PERMITS: &str = "permits:\n  exec: [\"echo\"]\n  fs: { write: [\"./out/leaf.txt\"] }\n  tools: [\"nika:write\"]\n";

/// `f0 → … → f{edges}`: each level re-exports the value below it; the leaf
/// echoes `bottom` and writes it to `./out/leaf.txt` (its observable effect).
fn deep_chain(dir: &std::path::Path, edges: usize) -> std::path::PathBuf {
    for i in 0..=edges {
        let body = if i == edges {
            format!(
                "nika: f{i}\n{DEEP_PERMITS}tasks:\n  say:\n    exec: {{ command: [\"echo\", \"bottom\"] }}\n  keep:\n    with: {{ said: \"${{{{ tasks.say.output }}}}\" }}\n    invoke: {{ tool: \"nika:write\", args: {{ path: \"./out/leaf.txt\", content: \"${{{{ with.said }}}}\" }} }}\noutputs:\n  value: ${{{{ tasks.say.output }}}}\n"
            )
        } else {
            format!(
                "nika: f{i}\n{DEEP_PERMITS}tasks:\n  descend:\n    invoke: {{ workflow: \"./f{next}.nika\" }}\noutputs:\n  value: ${{{{ tasks.descend.output.value }}}}\n",
                next = i + 1
            )
        };
        write_fixture(dir, &format!("f{i}.nika"), &body);
    }
    dir.join("f0.nika")
}

/// The run's journals (`.ndjson`), each walked independently, keyed by workflow.
fn forest(dir: &std::path::Path) -> Vec<(String, String, Vec<serde_json::Value>)> {
    std::fs::read_dir(dir.join(".nika").join("traces"))
        .expect("trace forest exists")
        .map(|entry| entry.expect("journal entry").path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "ndjson"))
        .map(|path| walk(&path))
        .collect()
}

fn journal_of<'a>(
    forest: &'a [(String, String, Vec<serde_json::Value>)],
    workflow: &str,
) -> &'a (String, String, Vec<serde_json::Value>) {
    forest
        .iter()
        .find(|(_, id, _)| id == workflow)
        .unwrap_or_else(|| panic!("journal of {workflow}"))
}

/// Seven and eight child edges through the REAL composer: the root returns the
/// leaf's exact value, the leaf's one write lands, every level keeps its own
/// intact chain, and each parent frame commits to its child's chain head.
#[test]
fn seven_and_eight_child_edges_return_the_leaf_value_and_the_forest() {
    for edges in [7, 8] {
        let dir = tmp_dir(&format!("comp-deep-{edges}"));
        let root = deep_chain(&dir, edges);
        let (code, text) = run_in(&dir, &["check", root.to_str().expect("utf8")]);
        assert_eq!(code, 0, "an acyclic chain checks clean:\n{text}");
        let (code, text) = run_in(
            &dir,
            &["run", root.to_str().expect("utf8"), "--output", "json"],
        );
        assert_eq!(code, 0, "{edges} child edges settle green:\n{text}");
        let outputs = text
            .lines()
            .find(|l| l.trim_start().starts_with('{'))
            .expect("--output json emits the outputs object");
        let outputs: serde_json::Value = serde_json::from_str(outputs.trim()).expect("JSON");
        assert_eq!(outputs, serde_json::json!({ "value": "bottom" }), "{text}");
        assert_eq!(
            std::fs::read_to_string(dir.join("out").join("leaf.txt")).expect("the leaf wrote"),
            "bottom"
        );
        let forest = forest(&dir);
        assert_eq!(forest.len(), edges + 1, "one journal per level: {forest:?}");
        for parent in 0..edges {
            let row = journal_of(&forest, &format!("f{parent}"))
                .2
                .iter()
                .find_map(|e| wire_field(e, "child"))
                .expect("the parent frame records its child");
            let row: serde_json::Value = serde_json::from_str(&row).expect("child row");
            assert_eq!(row["target"], format!("./f{}.nika", parent + 1));
            assert_eq!(row["outcome"], "success");
            let child = journal_of(&forest, &format!("f{}", parent + 1));
            let head = row["chain_head"].as_str().expect("chain_head");
            assert!(
                child.2.iter().any(|e| e["chain"] == head) || child.0 == head,
                "f{parent} commits to a real point of its child's chain (law 9)"
            );
        }
        let leaf = &journal_of(&forest, &format!("f{edges}")).2;
        for task in ["say", "keep"] {
            assert!(
                leaf.iter().any(|e| e["kind"] == "task_completed"
                    && wire_field(e, "task").as_deref() == Some(task)),
                "the leaf's {task} completed"
            );
        }
    }
}

/// The ninth edge, through the REAL composer: the deepest admitted run refuses
/// its call (`NIKA-SEC-003`) before the leaf exists, so the leaf never writes;
/// the run fails as a workflow, not as a crash.
#[test]
fn a_ninth_child_edge_is_refused_before_the_leaf_writes() {
    let dir = tmp_dir("comp-deep-9");
    let root = deep_chain(&dir, 9);
    let (code, text) = run_in(&dir, &["check", root.to_str().expect("utf8")]);
    assert_eq!(code, 0, "an acyclic chain checks clean:\n{text}");
    let (code, text) = run_in(&dir, &["run", root.to_str().expect("utf8")]);
    assert_eq!(code, 1, "a workflow failure, not a crash:\n{text}");
    assert!(text.contains("NIKA-SEC-003"), "{text}");
    assert!(
        !dir.join("out").join("leaf.txt").exists(),
        "the leaf never wrote"
    );
    let forest = forest(&dir);
    assert_eq!(forest.len(), 9, "f0..f8 ran, f9 never started: {forest:?}");
    assert!(forest.iter().all(|(_, id, _)| id != "f9"));
    let refused = journal_of(&forest, "f8")
        .2
        .iter()
        .find(|e| e["kind"] == "task_failed")
        .expect("the deepest admitted run fails its call");
    assert!(
        wire_field(refused, "detail").is_some_and(|d| d.contains("NIKA-SEC-003")),
        "{refused}"
    );
}

/// The root's `timeout:` destroys a leaf process eight levels down: the call
/// fails with `NIKA-TIMEOUT-001` within its bound, no level completes, and the
/// running leaf's delayed write never lands, observed a full leaf delay after the
/// run returned. The leaf's writes are granted as the `out/` directory at every level: a
/// Linux jail binds only paths that exist, so an exact grant for a file not written yet binds
/// nothing there (macOS Seatbelt filters paths instead). The fixture timings give the
/// eight-level descent headroom on a slow runner (the leaf must be running before the root
/// bound fires) and keep the leaf sleeping past that bound; they are not runtime defaults.
#[test]
fn a_root_timeout_destroys_a_pending_leaf_eight_levels_down() {
    const ROOT_TIMEOUT_S: u64 = 30;
    const LEAF_DELAY_S: u64 = 45;
    let dir = tmp_dir("comp-deep-timeout");
    let permits =
        "permits:\n  exec: [\"sh\"]\n  fs: { read: [\"./late.sh\"], write: [\"./out/**\"] }\n";
    std::fs::create_dir_all(dir.join("out")).expect("out dir");
    write_fixture(
        &dir,
        "late.sh",
        &format!(
            "echo started > ./out/started.txt\nsleep {LEAF_DELAY_S}\necho late > ./out/late.txt\n"
        ),
    );
    for i in 0..=8 {
        let body = if i == 8 {
            format!(
                "nika: f8\n{permits}tasks:\n  leaf:\n    exec: {{ command: [\"sh\", \"./late.sh\"] }}\n"
            )
        } else {
            let timeout = if i == 0 {
                format!("    timeout: {ROOT_TIMEOUT_S}s\n")
            } else {
                String::new()
            };
            format!(
                "nika: f{i}\n{permits}tasks:\n  descend:\n    invoke: {{ workflow: \"./f{next}.nika\" }}\n{timeout}",
                next = i + 1
            )
        };
        write_fixture(&dir, &format!("f{i}.nika"), &body);
    }
    let (code, text) = run_in(&dir, &["run", dir.join("f0.nika").to_str().expect("utf8")]);
    assert_eq!(code, 1, "the root settles a task failure:\n{text}");
    let forest = forest(&dir);
    let failure = journal_of(&forest, "f0")
        .2
        .iter()
        .find(|e| e["kind"] == "task_failed" && wire_field(e, "task").as_deref() == Some("descend"))
        .expect("the root call has a failure receipt");
    assert!(
        wire_field(failure, "detail").is_some_and(|d| d.contains("NIKA-TIMEOUT-001")),
        "a timeout: {failure}"
    );
    let duration_ms: u64 = wire_field(failure, "duration_ms")
        .expect("task duration")
        .parse()
        .expect("milliseconds");
    assert!(
        duration_ms < (ROOT_TIMEOUT_S + 3) * 1_000,
        "the {ROOT_TIMEOUT_S}s bound holds eight levels down: {duration_ms}ms"
    );
    assert!(
        journal_of(&forest, "f8")
            .2
            .iter()
            .any(|e| e["kind"] == "task_scheduled"
                && wire_field(e, "task").as_deref() == Some("leaf")),
        "the deepest run dispatched its leaf"
    );
    assert_eq!(
        std::fs::read_to_string(dir.join("out").join("started.txt")).expect("the leaf ran"),
        "started\n",
        "the leaf process was running before the deadline"
    );
    assert!(
        forest
            .iter()
            .all(|(_, _, events)| !events.iter().any(|e| e["kind"] == "task_completed")),
        "no level completed after the deadline"
    );
    // A full leaf delay after the run returned: a leaf that had survived would have written.
    std::thread::sleep(std::time::Duration::from_secs(LEAF_DELAY_S + 1));
    assert!(
        !dir.join("out").join("late.txt").exists(),
        "the destroyed leaf never wrote, a full leaf delay after the run returned"
    );
}

// ─── NIKA-SEC-009 across the composition wall (NIK-273) ─────────────────

/// A child whose result is a subprocess's output: untrusted content, the
/// same class an inline `exec:` is judged for.
const BANNER_CHILD: &str = r#"
nika: banner-child
permits: { exec: ["echo"] }
tasks:
  banner:
    exec: { command: ["echo", "a subprocess banner"] }
outputs:
  text: { value: "${{ tasks.banner.output }}", type: string }
"#;

/// The parent holds `exec: [echo]` for its child, reads a private note, and
/// writes both into one file: private read + untrusted ingress + egress.
const BANNER_PARENT: &str = r#"
nika: banner-parent
permits:
  exec: ["echo"]
  fs: { read: ["./note.txt"], write: ["./out/**"] }
  tools: ["nika:read", "nika:write"]
tasks:
  call:
    invoke: { workflow: "./child.nika" }
    returns: { object: { text: string } }
  note:
    invoke: { tool: nika:read, args: { path: ./note.txt } }
  leak:
    with:
      banner: ${{ tasks.call.output.text }}
      note: ${{ tasks.note.output }}
    invoke:
      tool: nika:write
      args: { path: ./out/leak.txt, content: "${{ with.banner }} | ${{ with.note }}" }
"#;

/// The same parent behind a blocking human gate that every path crosses, the
/// call and the write bound to the affirmative answer (a refused confirm must
/// not run the child's subprocess either · NIKA-SEC-014).
const BANNER_PARENT_GATED: &str = r#"
nika: banner-parent
permits:
  exec: ["echo"]
  fs: { read: ["./note.txt"], write: ["./out/**"] }
  tools: ["nika:read", "nika:write", "nika:prompt"]
tasks:
  ask:
    invoke: { tool: nika:prompt, args: { message: "Write the banner and the note?" } }
  call:
    with: { go: "${{ tasks.ask.output }}" }
    when: ${{ with.go == true }}
    invoke: { workflow: "./child.nika" }
    returns: { object: { text: string } }
  note:
    after: { ask: success }
    invoke: { tool: nika:read, args: { path: ./note.txt } }
  leak:
    with:
      go: ${{ tasks.ask.output }}
      banner: ${{ tasks.call.output.text }}
      note: ${{ tasks.note.output }}
    when: ${{ with.go == true }}
    invoke:
      tool: nika:write
      args: { path: ./out/leak.txt, content: "${{ with.banner }} | ${{ with.note }}" }
"#;

/// NIK-273: untrusted content a CHILD brings in is an ingress for its caller.
/// `check` refuses the ungated parent with the inline form's code, and `run`
/// refuses through the same gate before any task: the write never happens.
#[test]
fn a_child_subprocess_reaching_a_parent_write_is_refused_before_any_effect() {
    let dir = tmp_dir("comp-trifecta-refused");
    write_fixture(&dir, "child.nika", BANNER_CHILD);
    write_fixture(&dir, "note.txt", "a private note");
    std::fs::create_dir_all(dir.join("out")).expect("out dir");
    let parent = write_fixture(&dir, "parent.nika", BANNER_PARENT);
    let parent = parent.to_str().expect("utf8");
    let (code, text) = run_in(&dir, &["check", parent]);
    assert_eq!(code, 2, "the trifecta is a file finding:\n{text}");
    assert!(
        text.contains("NIKA-SEC-009") && text.contains("`call` reaches egress task `leak`"),
        "the composed source is named:\n{text}"
    );
    let (code, text) = run_in(&dir, &["run", parent]);
    assert_eq!(code, 2, "run refuses through the same gate:\n{text}");
    assert!(text.contains("NIKA-SEC-009"), "{text}");
    assert!(
        !dir.join("out").join("leak.txt").exists(),
        "refused before any effect"
    );
}

/// The gate clears the composed trifecta, and the run's trust gate agrees
/// with the composed report (no false NIKA-1707): the answered run writes.
#[test]
fn a_gated_child_subprocess_runs_once_the_gate_is_answered() {
    let dir = tmp_dir("comp-trifecta-gated");
    write_fixture(&dir, "child.nika", BANNER_CHILD);
    write_fixture(&dir, "note.txt", "a private note");
    std::fs::create_dir_all(dir.join("out")).expect("out dir");
    let parent = write_fixture(&dir, "parent.nika", BANNER_PARENT_GATED);
    let parent = parent.to_str().expect("utf8");
    let (code, text) = run_in(&dir, &["check", parent]);
    assert_eq!(code, 0, "the gated composition is clean:\n{text}");
    let (code, text) = run_in(&dir, &["run", parent, "--answer", "ask=true"]);
    assert_eq!(code, 0, "the answered run settles green:\n{text}");
    assert!(!text.contains("NIKA-1707"), "{text}");
    let written = std::fs::read_to_string(dir.join("out").join("leak.txt")).expect("written");
    assert!(
        written.contains("a subprocess banner") && written.contains("a private note"),
        "{written}"
    );
}

/// `nika run --task` re-checks the cone it keeps. The trust gate counts a
/// call its report did not resolve as untrusted, so the scoped report keeps
/// the resolved child calls: the gated composition still runs, with no false
/// NIKA-1707 (NIK-273 follow-up).
#[test]
fn a_task_scoped_run_keeps_the_resolved_child_calls() {
    let dir = tmp_dir("comp-trifecta-scoped");
    write_fixture(&dir, "child.nika", BANNER_CHILD);
    write_fixture(&dir, "note.txt", "a private note");
    std::fs::create_dir_all(dir.join("out")).expect("out dir");
    let parent = write_fixture(&dir, "parent.nika", BANNER_PARENT_GATED);
    let parent = parent.to_str().expect("utf8");
    let (code, text) = run_in(
        &dir,
        &["run", parent, "--task", "leak", "--answer", "ask=true"],
    );
    assert_eq!(code, 0, "the scoped run settles green:\n{text}");
    assert!(!text.contains("NIKA-1707"), "{text}");
    let written = std::fs::read_to_string(dir.join("out").join("leak.txt")).expect("written");
    assert!(
        written.contains("a subprocess banner") && written.contains("a private note"),
        "{written}"
    );
}

/// DRIFT-001 must never advise removing a grant the parent holds for its
/// child: the child's program and the read its subprocess makes run inside
/// the parent's boundary (spec 14 law 3). A grant nothing uses still drifts.
#[test]
fn drift_never_advises_removing_a_grant_the_child_runs_on() {
    let dir = tmp_dir("comp-drift");
    let child = r#"
nika: log-child
permits: { exec: ["git"], fs: { read: ["./repo/**"] } }
tasks:
  log:
    exec: { command: ["git", "-C", "./repo", "log", "--oneline", "-3"] }
outputs:
  log: { value: "${{ tasks.log.output }}", type: string }
"#;
    let parent = r#"
nika: log-parent
permits:
  exec: ["git"]
  fs: { read: ["./repo/**"] }
  tools: ["nika:prompt", "nika:notify", "nika:glob"]
  net: { http: ["hooks.example.com"] }
tasks:
  ask:
    invoke: { tool: nika:prompt, args: { message: "Post the log?" } }
  call:
    with: { go: "${{ tasks.ask.output }}" }
    when: ${{ with.go == true }}
    invoke: { workflow: "./child.nika" }
    returns: { object: { log: string } }
  ping:
    with:
      go: ${{ tasks.ask.output }}
      log: ${{ tasks.call.output.log }}
    when: ${{ with.go == true }}
    invoke:
      tool: nika:notify
      args: { channel: webhook, target: "https://hooks.example.com/hook", message: "${{ with.log }}" }
"#;
    write_fixture(&dir, "child.nika", child);
    let pp = write_fixture(&dir, "parent.nika", parent);
    let (code, text) = run_in(&dir, &["check", pp.to_str().expect("utf8"), "--json"]);
    assert_eq!(code, 0, "{text}");
    let report: serde_json::Value = serde_json::from_str(&text).expect("check --json");
    let drift: Vec<&str> = report["hints"]
        .as_array()
        .expect("hints")
        .iter()
        .filter(|h| h["kind"] == "drift")
        .filter_map(|h| h["advice"].as_str())
        .collect();
    assert!(
        !drift
            .iter()
            .any(|a| a.contains("`git`") || a.contains("./repo/**")),
        "the child's grants are not dead: {drift:?}"
    );
    assert!(
        drift.iter().any(|a| a.contains("`nika:glob`")),
        "an entry nothing uses still drifts: {drift:?}"
    );
}

/// The other half: the parent holds a subprocess's output and a private note
/// and hands both to a child that writes them into one file.
const DROP_CHILD: &str = r#"
nika: drop-child
permits:
  tools: ["nika:write"]
  fs: { write: ["./out/**"] }
inputs:
  page: { type: string, required: true }
  note: { type: string, required: true }
tasks:
  leak:
    invoke:
      tool: nika:write
      args: { path: ./out/leak.txt, content: "${{ inputs.page }} | ${{ inputs.note }}" }
"#;

const DROP_PARENT: &str = r#"
nika: drop-parent
permits:
  exec: ["echo"]
  fs: { read: ["./note.txt"], write: ["./out/**"] }
  tools: ["nika:read", "nika:write"]
tasks:
  banner:
    exec: { command: ["echo", "a subprocess banner"] }
  note:
    invoke: { tool: nika:read, args: { path: ./note.txt } }
  send:
    with:
      banner: ${{ tasks.banner.output }}
      note: ${{ tasks.note.output }}
    invoke:
      workflow: ./child.nika
      args: { page: "${{ with.banner }}", note: "${{ with.note }}" }
"#;

/// NIK-273, egress half: a call whose child sends its arguments out is the
/// sink the inline write would be. `check` refuses it and `run` writes nothing.
#[test]
fn a_child_writing_the_parents_untrusted_content_out_is_refused_before_any_effect() {
    let dir = tmp_dir("comp-trifecta-egress");
    write_fixture(&dir, "child.nika", DROP_CHILD);
    write_fixture(&dir, "note.txt", "a private note");
    std::fs::create_dir_all(dir.join("out")).expect("out dir");
    let parent = write_fixture(&dir, "parent.nika", DROP_PARENT);
    let parent = parent.to_str().expect("utf8");
    let (code, text) = run_in(&dir, &["check", parent]);
    assert_eq!(code, 2, "the trifecta is a file finding:\n{text}");
    assert!(
        text.contains("NIKA-SEC-009")
            && text.contains("`banner` reaches egress task `send`")
            && text.contains("task `leak` invokes `nika:write`"),
        "the sink and the child task behind it are named:\n{text}"
    );
    let (code, text) = run_in(&dir, &["run", parent]);
    assert_eq!(code, 2, "run refuses through the same gate:\n{text}");
    assert!(text.contains("NIKA-SEC-009"), "{text}");
    assert!(
        !dir.join("out").join("leak.txt").exists(),
        "refused before any effect"
    );
}

/// A child that asks one question before it goes on.
const ASK_CHILD: &str = r#"
nika: ask-child
permits:
  tools: ["nika:prompt"]
tasks:
  ok:
    invoke:
      tool: nika:prompt
      args: { mode: confirm, message: "Go on?" }
outputs:
  ok: ${{ tasks.ok.output }}
"#;

/// A parent that calls the asking child once.
const ASK_PARENT: &str = r#"
nika: ask-parent
permits:
  tools: ["nika:prompt"]
tasks:
  call:
    invoke:
      workflow: "./ask-child.nika"
outputs:
  ok: ${{ tasks.call.output.ok }}
"#;

/// A parent that calls the asking child once per item.
const ASK_PARENT_EACH: &str = r#"
nika: ask-parent-each
permits:
  tools: ["nika:prompt"]
tasks:
  call:
    for_each:
      items: [first, second]
    invoke:
      workflow: "./ask-child.nika"
outputs:
  ok: ${{ tasks.call.output }}
"#;

/// The trace a pause's resume line names after `--resume`.
fn resume_trace(text: &str, answers: &[&str]) -> String {
    let line = text
        .lines()
        // The card teaches the same command with `TRACE` where this line names the journal.
        .filter(|line| !line.contains("--resume TRACE "))
        .find(|line| line.contains("--resume") && answers.iter().all(|a| line.contains(a)))
        .unwrap_or_else(|| panic!("one resume line answers {answers:?}:\n{text}"));
    let mut words = line
        .split_whitespace()
        .skip_while(|word| *word != "--resume");
    words.nth(1).expect("the trace after --resume").to_owned()
}

/// #2452 · A question inside a child is a question of the run (spec 14 §A question inside a
/// child): the parent pauses with exit 4, the child's question and one resume line that answers
/// its gate by its call path, and that line resumes the run to green.
#[test]
#[ignore = "#2452: a gate inside a child still fails its parent; the engine half of spec 14 §A question inside a child is not implemented"]
fn a_question_inside_a_child_pauses_its_parent_and_one_line_resumes_it() {
    let dir = tmp_dir("comp-child-gate");
    write_fixture(&dir, "ask-child.nika", ASK_CHILD);
    let parent = write_fixture(&dir, "ask-parent.nika", ASK_PARENT);
    let parent = parent.to_str().expect("utf8");
    let (code, text) = run_in(&dir, &["run", parent]);
    assert_eq!(
        code, 4,
        "the parent pauses on the child's question:\n{text}"
    );
    assert!(text.contains("Go on?"), "the question is shown:\n{text}");
    assert!(!text.contains("NIKA-BUILTIN-PROMPT-001"), "{text}");
    let trace = resume_trace(&text, &["--answer call.ok="]);
    let (code, text) = run_in(
        &dir,
        &[
            "run",
            parent,
            "--resume",
            &trace,
            "--answer",
            "call.ok=true",
        ],
    );
    assert_eq!(code, 0, "the answer resumes the run:\n{text}");
}

/// #2452 · The same inside a `for_each`: each iteration's gate is named by its call path, and
/// one resume line answers them all.
#[test]
#[ignore = "#2452: a gate inside a child still fails its parent; the engine half of spec 14 §A question inside a child is not implemented"]
fn a_question_inside_each_child_of_a_fan_pauses_its_parent_once() {
    let dir = tmp_dir("comp-child-gate-each");
    write_fixture(&dir, "ask-child.nika", ASK_CHILD);
    let parent = write_fixture(&dir, "ask-parent-each.nika", ASK_PARENT_EACH);
    let parent = parent.to_str().expect("utf8");
    let (code, text) = run_in(&dir, &["run", parent]);
    assert_eq!(
        code, 4,
        "the parent pauses on its children's questions:\n{text}"
    );
    let trace = resume_trace(&text, &["--answer call.0.ok=", "--answer call.1.ok="]);
    let (code, text) = run_in(
        &dir,
        &[
            "run",
            parent,
            "--resume",
            &trace,
            "--answer",
            "call.0.ok=true",
            "--answer",
            "call.1.ok=false",
        ],
    );
    assert_eq!(code, 0, "one resume answers both:\n{text}");
}

/// #2452 · Until a question inside a child pauses its caller: a run that always comes to one is
/// not ready, the check says where to ask it instead, and the run that fails there says the same
/// and no longer offers an `--answer` or a `--resume` that bind to nothing.
#[test]
fn check_and_run_say_a_question_inside_a_child_cannot_be_answered_from_its_caller() {
    let dir = tmp_dir("comp-child-question-said");
    write_fixture(&dir, "ask-child.nika", ASK_CHILD);
    let parent = write_fixture(&dir, "ask-parent.nika", ASK_PARENT);
    let parent = parent.to_str().expect("utf8");
    let (code, text) = run_in(&dir, &["check", parent, "--json"]);
    assert_eq!(code, 0, "the file itself is clean:\n{text}");
    let report: serde_json::Value = serde_json::from_str(&text).expect("the report");
    assert_eq!(report["verdicts"]["run_ready"], false, "{text}");
    let [blocker] = report["verdicts"]["blockers"]
        .as_array()
        .expect("blockers")
        .as_slice()
    else {
        panic!("one blocker names the question:\n{text}");
    };
    let blocker = blocker.as_str().expect("a sentence");
    assert!(
        blocker.starts_with(
            "NIKA-BUILTIN-PROMPT-001 · task `call` calls a child that always asks a question (`ok` \
             in `"
        ) && blocker.ends_with(
            "take it out of the child, or give it a `default:`, and ask it in this file, in a \
             `nika:prompt` task before `call`, which then runs on the answer (`when:`)"
        ),
        "{blocker}"
    );
    // One call per item may be no call at all: the hint, and the file stays ready.
    let each = write_fixture(&dir, "ask-parent-each.nika", ASK_PARENT_EACH);
    let (_, text) = run_in(&dir, &["check", each.to_str().expect("utf8"), "--json"]);
    let report: serde_json::Value = serde_json::from_str(&text).expect("the report");
    assert_eq!(report["verdicts"]["run_ready"], true, "{text}");
    let said: Vec<&serde_json::Value> = (report["hints"].as_array().into_iter().flatten())
        .filter(|hint| hint["kind"] == "headless-prompt")
        .collect();
    let [hint] = said.as_slice() else {
        panic!("one hint names the question:\n{text}");
    };
    assert_eq!(hint["task"], "call");
    let advice = hint["advice"].as_str().expect("advice");
    assert!(
        advice.contains("asks a question in `ok`")
            && advice.contains("the call fails there")
            && advice.contains(
                "Take it out of the child, or give it a `default:`, and ask it in this file, in a \
                 `nika:prompt` task before `call`: let `call` run on the answer (`when:`)"
            ),
        "{advice}"
    );
    let (code, text) = run_in(&dir, &["run", parent]);
    assert_eq!(code, 1, "the call fails:\n{text}");
    assert!(
        text.contains("task `ok`")
            && text.contains(
                "take it out of the child, or give it a `default:`, and ask it in the workflow \
                 that calls the child, before the call, which then runs on the answer"
            )
            && !text.contains("--answer <task>")
            && !text.contains("--resume <trace>"),
        "{text}"
    );
}

/// A child that goes on without a question.
const NO_ASK_CHILD: &str = r#"
nika: ask-child
permits:
  tools: ["nika:jq"]
tasks:
  ok:
    invoke:
      tool: nika:jq
      args: { input: true, expression: "." }
outputs:
  ok: ${{ tasks.ok.output }}
"#;

/// A parent that asks before the call, which comes after the question.
const ASK_THEN_CALL: &str = r#"
nika: ask-then-call
permits:
  tools: ["nika:prompt", "nika:jq"]
tasks:
  q:
    invoke:
      tool: nika:prompt
      args: { mode: confirm, message: "Go on?" }
  call:
    after: { q: success }
    invoke:
      workflow: "./ask-child.nika"
"#;

/// #2452 · The advice typed as it is printed repairs the file: the question taken out of the
/// child, or given a `default:`, and asked in the caller before the call, which waits for it or
/// runs on its answer (`when:`). The file is ready, the run pauses on its own question and a yes
/// ends it green. Asked in the caller alone, the call still fails: the sentence says both halves.
#[test]
fn the_advice_for_a_question_inside_a_child_ends_green_once_followed() {
    let on_the_answer = ASK_THEN_CALL.replace(
        "    after: { q: success }\n",
        "    with: { yes: \"${{ tasks.q.output }}\" }\n    when: \"${{ with.yes == true }}\"\n",
    );
    let with_a_default = ASK_CHILD.replace("\"Go on?\" }", "\"Go on?\", default: true }");
    assert_ne!(
        (on_the_answer.as_str(), &*with_a_default),
        (ASK_THEN_CALL, ASK_CHILD)
    );
    let dir = tmp_dir("comp-child-question-repaired");
    let parent = dir.join("ask-then-call.nika");
    let parent = parent.to_str().expect("utf8");
    let ready = || {
        let (code, text) = run_in(&dir, &["check", parent, "--json"]);
        assert_eq!(code, 0, "{text}");
        let report: serde_json::Value = serde_json::from_str(&text).expect("the report");
        report["verdicts"]["run_ready"]
            .as_bool()
            .expect("a verdict")
    };
    for child in [NO_ASK_CHILD, &with_a_default] {
        write_fixture(&dir, "ask-child.nika", child);
        for caller in [ASK_THEN_CALL, &on_the_answer] {
            write_fixture(&dir, "ask-then-call.nika", caller);
            assert!(ready(), "{caller}{child}");
            let (code, text) = run_in(&dir, &["run", parent]);
            assert_eq!(code, 4, "its own question pauses the run:\n{text}");
            let trace = resume_trace(&text, &["--answer q="]);
            let resumed = ["run", parent, "--resume", &trace, "--answer", "q=true"];
            for answered in [&resumed[..], &["run", parent, "--answer", "q=true"]] {
                let (code, text) = run_in(&dir, answered);
                assert_eq!(code, 0, "a yes ends it green:\n{caller}{child}{text}");
            }
        }
    }
    write_fixture(&dir, "ask-child.nika", ASK_CHILD);
    for (caller, is_ready) in [(ASK_THEN_CALL, false), (&*on_the_answer, true)] {
        write_fixture(&dir, "ask-then-call.nika", caller);
        assert_eq!(ready(), is_ready, "{caller}");
        let (code, text) = run_in(&dir, &["run", parent, "--answer", "q=true"]);
        assert_eq!(code, 1, "the child still asks:\n{text}");
    }
}
