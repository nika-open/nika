// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The part of a candidate a rehearsal can run when some of its steps call a model, the network,
//! a process, an MCP server, a person or a nested workflow: the steps that depend on none of them.
//! Real room, real runtime, this binary's isolated jq helper, invented files, no model reached. A
//! failure of the part that is the file's own sends the candidate back with its task, code and
//! message; any other end is told beside the refusal the candidate had before, task by task, and
//! a part that passed is never a pass of the whole.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::disallowed_types)]

use std::sync::Mutex;
use std::time::Duration;

use nika_kernel::ai::provider::{
    ContentBlock, InferRequest, InferResponse, ProviderError, ProviderInferDyn, ResponseFormat,
    StopReason, TokenUsage,
};
use nika_onboard::compile::rehearse::{
    Attempt, Refusal, Rehearsal, RehearsalReport, Rehearse, judged_run, record,
};
use nika_onboard::compile::room::ObservedRoom;
use nika_onboard::compile::{
    AuthoringPolicy, Cognition, CompileOutcome, CompileRequest, CompileStatus, NativeMode,
    compile_with_cognition_rehearsed,
};
use nika_service_execution::JqHelper;
use serde_json::{Value, json};

/// Three invoices: two overdue for one customer, one paid.
const INVOICES: &str = "customer,email,invoice,amount,due,paid_on\n\
    Northwind,billing@northwind.example,A-1,120.50,2020-01-15,\n\
    Contoso,accounts@contoso.example,A-2,80,2020-02-20,2020-02-25\n\
    Northwind,billing@northwind.example,A-3,45,2020-03-10,\n";
const SOURCE: &str = "./in/invoices.csv";

/// The slip of a compiled file that passed every check: `|` hands the rest of the program the
/// day's text, so `.records` is read from a string (it failed at its first run, on that step).
const SLIP: &str = r#".today | split("T")[0] as $today"#;
/// The same line, its binding parenthesized.
const RIGHT: &str = r#"(.today | split("T")[0]) as $today"#;

struct World {
    base: tempfile::TempDir,
}

impl World {
    fn new(files: &[(&str, &str)]) -> Self {
        let base = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(base.path().join("project/in")).unwrap();
        std::fs::create_dir_all(base.path().join("scratch")).unwrap();
        for (path, text) in files {
            let at = base.path().join("project").join(path);
            std::fs::create_dir_all(at.parent().unwrap()).unwrap();
            std::fs::write(at, text).unwrap();
        }
        Self { base }
    }

    fn invoices() -> Self {
        Self::new(&[("in/invoices.csv", INVOICES)])
    }

    fn room(&self) -> ObservedRoom {
        ObservedRoom::new(self.base.path().join("project"))
            .with_scratch_parent(self.base.path().join("scratch"))
            .with_jq_helper(JqHelper::new(env!("CARGO_BIN_EXE_nika")))
    }

    /// The names left under the scratch parent: none, once a room is removed.
    fn left_behind(&self) -> usize {
        std::fs::read_dir(self.base.path().join("scratch"))
            .unwrap()
            .count()
    }
}

/// The report of `candidate` over the observed `inputs`, with the entry a compile records of it.
async fn rehearsed(room: &ObservedRoom, candidate: &str, inputs: &[&str]) -> Seen {
    let inputs: Vec<String> = inputs.iter().map(|&input| input.to_owned()).collect();
    let report = room.rehearse_reading(candidate, &inputs, &[]).await;
    let run = judged_run("observed", &report, &inputs, &[], &[]);
    let entry = record::report(&report, room.bound(), &run, &json!({"kind": "proceed"}));
    Seen { report, entry }
}

struct Seen {
    report: RehearsalReport,
    entry: Value,
}

impl Seen {
    fn partial(&self) -> &Value {
        &self.entry["partial"]
    }

    fn rehearsed(&self) -> Vec<&str> {
        let tasks = self.partial()["rehearsed"].as_array();
        (tasks.into_iter().flatten().filter_map(Value::as_str)).collect()
    }

    fn not_rehearsed(&self) -> Vec<&str> {
        let tasks = self.partial()["not_rehearsed"].as_array();
        (tasks.into_iter().flatten())
            .inspect(|left| {
                assert!(
                    left["reason"].as_str().is_some_and(|why| why.contains(' ')),
                    "{left:#}"
                );
            })
            .filter_map(|left| left["task"].as_str())
            .collect()
    }

    /// Why `task` was not rehearsed.
    #[track_caller]
    fn why(&self, task: &str) -> &str {
        let tasks = self.partial()["not_rehearsed"].as_array();
        let left = (tasks.into_iter().flatten()).find(|left| left["task"] == task);
        let why = left.and_then(|left| left["reason"].as_str());
        assert!(why.is_some(), "{task} is not among them: {:#}", self.entry);
        why.unwrap()
    }

    /// The task and code a failure held against the candidate names, when one is.
    fn held(&self) -> Option<(&str, &str)> {
        match &self.report.outcome {
            Rehearsal::Failed { task, code, .. } => Some((task, code)),
            _ => None,
        }
    }

    /// The sentence that says what stopped the part, when something did.
    fn stopped(&self) -> Option<&str> {
        self.partial()["stopped"].as_str()
    }

    /// Whether the candidate keeps the refusal it had before any part was run: not run, never
    /// attempted, the typed effect in `why`'s words, no output, no room of the whole candidate.
    #[track_caller]
    fn keeps_the_refusal(&self, why: &str) {
        let Self { report, entry } = self;
        assert!(
            matches!(&report.outcome, Rehearsal::NotRun { reason } if reason == why),
            "{entry:#}"
        );
        assert_eq!(report.attempt, Attempt::NeverAttempted, "{entry:#}");
        assert_eq!(report.observation.refusal, Some(Refusal::Effect));
        assert!(!report.room.prepared, "{entry:#}");
        assert_eq!(entry["usage"]["attempts"], 0, "{entry:#}");
        assert_eq!(entry["admitted_digest"], "", "{entry:#}");
        for list in ["read_back", "finals", "copies"] {
            assert_eq!(entry[list], json!([]), "{list}: {entry:#}");
        }
        assert_eq!(entry["ledger"]["written"], json!([]), "{entry:#}");
    }
}

/// Read a CSV, convert it, group its overdue rows (`today` is the line that differs), have a model
/// write one reminder per customer, then lay the reminders out and write them.
fn reminders(today: &str) -> String {
    REMINDERS.replace("@TODAY@", today)
}

const REMINDERS: &str = r#"nika: overdue-reminders
model: mock/echo
const:
  source_path: ./in/invoices.csv
  out_dir: ./out
permits:
  tools: ["nika:read", "nika:convert", "nika:jq", "nika:date", "nika:write"]
  fs:
    read: ["./in/invoices.csv"]
    write: ["./out/**"]
tasks:
  clock:
    invoke: { tool: "nika:date", args: { op: now } }
  drafts:
    with: { customers: "${{ tasks.overdue.output }}" }
    for_each: { items: "${{ with.customers }}", max_parallel: 4 }
    infer:
      max_tokens: 400
      prompt: "Write a short reminder to ${{ item.customer }}, in a ${{ item.tone }} tone, about ${{ item.invoices }}."
  overdue:
    with: { now: "${{ tasks.clock.output }}", records: "${{ tasks.parse_source.output }}" }
    invoke:
      tool: "nika:jq"
      args:
        input: { records: "${{ with.records }}", today: "${{ with.now }}" }
        expression: |
          def epoch: strptime("%Y-%m-%d") | mktime;
          @TODAY@
          | ($today | epoch) as $today_epoch
          | [.records[]
             | select(.paid_on == "" and .due != "")
             | (.due | epoch) as $due_epoch
             | select($due_epoch < $today_epoch)
             | {customer, invoice, due, days: ((($today_epoch - $due_epoch) / 86400) | floor)}]
          | group_by(.customer)
          | map({customer: .[0].customer,
                 tone: (if (map(.days) | max) > 30 then "firm" else "kind" end),
                 invoices: (map({invoice, due, days}) | sort_by(.due))})
  parse_source:
    with: { document: "${{ tasks.read_source.output }}" }
    invoke: { tool: "nika:convert", args: { from: csv, to: json, input: "${{ with.document }}" } }
  plan:
    after: { drafts: success }
    with: { customers: "${{ tasks.overdue.output }}", drafts: "${{ tasks.drafts.output }}" }
    invoke:
      tool: "nika:jq"
      args:
        input: { customers: "${{ with.customers }}", drafts: "${{ with.drafts }}", out_dir: "${{ const.out_dir }}" }
        expression: |
          .out_dir as $dir | .drafts as $drafts
          | [range(0; (.customers | length)) as $i
             | {path: ($dir + "/reminder-" + ($i + 1 | tostring) + ".md"), content: $drafts[$i]}]
  read_source:
    invoke: { tool: "nika:read", args: { path: "${{ const.source_path }}" } }
  write_drafts:
    with: { planned: "${{ tasks.plan.output }}" }
    for_each: { items: "${{ with.planned }}" }
    invoke:
      tool: "nika:write"
      args: { path: "${{ item.path }}", content: "${{ item.content }}", create_dirs: true, overwrite: true }
outputs:
  drafted_paths: "${{ tasks.write_drafts.output }}"
  customers: "${{ tasks.overdue.output }}"
"#;

const DRAFTS_REFUSED: &str = "task drafts needs a provider: a rehearsal calls no model";

#[tokio::test]
async fn a_local_step_that_fails_before_the_model_step_fails_the_rehearsal() {
    let world = World::invoices();
    let seen = rehearsed(&world.room(), &reminders(SLIP), &[SOURCE]).await;
    let Seen { report, entry } = &seen;
    assert!(
        matches!(
            &report.outcome,
            Rehearsal::Failed { code, task, message }
                if task == "overdue"
                    && code == "NIKA-BUILTIN-JQ-001"
                    && message.contains("cannot index")
        ),
        "{entry:#}"
    );
    assert!(
        matches!(report.attempt, Attempt::Completed { .. }),
        "{entry:#}"
    );
    assert_eq!(entry["failure"]["cause"], "verb_error", "{entry:#}");
    // The day's text is in no line of the file: the sentence names the file alone.
    let sentence = "on ./in/invoices.csv as it is now, task overdue stops: cannot index \"";
    let stopped = seen.stopped().unwrap();
    assert!(stopped.starts_with(sentence), "{stopped}");
    assert!(report.effects.is_none(), "{entry:#}");
    assert!(
        report.room.cleaned && report.observation.ledger.drained,
        "{entry:#}"
    );
    assert_eq!(
        seen.rehearsed(),
        ["clock", "overdue", "parse_source", "read_source"]
    );
    assert_eq!(seen.not_rehearsed(), ["drafts", "plan", "write_drafts"]);
    assert_eq!(world.left_behind(), 0, "the room is removed");
}

#[tokio::test]
async fn a_part_that_passes_keeps_the_refusal_and_says_what_it_ran() {
    let world = World::invoices();
    let seen = rehearsed(&world.room(), &reminders(RIGHT), &[SOURCE]).await;
    seen.keeps_the_refusal(DRAFTS_REFUSED);
    assert_eq!(
        seen.partial(),
        &json!({
            "rehearsed": ["clock", "overdue", "parse_source", "read_source"],
            "not_rehearsed": [
                {"task": "drafts", "reason": DRAFTS_REFUSED},
                {"task": "plan", "reason": "task plan depends on drafts, which is not rehearsed"},
                {"task": "write_drafts", "reason": "task write_drafts depends on drafts, which is not rehearsed"},
            ],
        })
    );
    assert_eq!(world.left_behind(), 0, "the room is removed");
}

/// A CSV read, filtered by `expression`, written: no step needs a denied effect.
fn local(expression: &str) -> String {
    format!(
        r#"nika: paid
permits:
  tools: ["nika:read", "nika:convert", "nika:jq", "nika:write"]
  fs: {{ read: ["{SOURCE}"], write: ["./out/paid.json"] }}
tasks:
  read_source:
    invoke: {{ tool: "nika:read", args: {{ path: "{SOURCE}" }} }}
  rows:
    with: {{ document: "${{{{ tasks.read_source.output }}}}" }}
    invoke: {{ tool: "nika:convert", args: {{ from: csv, to: json, input: "${{{{ with.document }}}}" }} }}
  paid:
    with: {{ rows: "${{{{ tasks.rows.output }}}}" }}
    invoke: {{ tool: "nika:jq", args: {{ input: "${{{{ with.rows }}}}", expression: '{expression}' }} }}
  save:
    with: {{ paid: "${{{{ tasks.paid.output }}}}" }}
    invoke: {{ tool: "nika:write", args: {{ path: "./out/paid.json", content: "${{{{ with.paid }}}}", create_dirs: true }} }}
"#
    )
}

/// The whole entry of a candidate no step of which needs a denied effect, its one measure aside:
/// nothing is added to it, whether its run passes or fails.
#[tokio::test]
async fn a_candidate_with_no_denied_step_is_reported_exactly_as_before() {
    let world = World::invoices();
    let keys =
        |entry: &Value| -> Vec<String> { entry.as_object().unwrap().keys().cloned().collect() };
    let expected = [
        "admitted_digest",
        "attempt",
        "bounds",
        "candidate_sha256",
        "copies",
        "decision",
        "effects",
        "elapsed_ms",
        "failure",
        "finals",
        "ledger",
        "outcome",
        "read_back",
        "refusal",
        "room",
        "runtime_bound_ms",
        "usage",
    ];
    let passed = rehearsed(
        &world.room(),
        &local(r#"map(select(.paid_on != "")) | length"#),
        &[SOURCE],
    )
    .await;
    assert_eq!(
        passed.entry["outcome"],
        json!({"kind": "passed", "outputs": ["./out/paid.json"]})
    );
    assert_eq!(passed.entry["read_back"][0]["text"], "1");
    let failed = rehearsed(&world.room(), &local(".rows | length | .[0]"), &[SOURCE]).await;
    assert_eq!(failed.entry["outcome"]["kind"], "failed");
    assert_eq!(failed.entry["outcome"]["task"], "paid");
    for seen in [&passed, &failed] {
        let mut found = keys(&seen.entry);
        found.sort();
        assert_eq!(found, expected, "{:#}", seen.entry);
    }
}

#[tokio::test]
async fn a_candidate_whose_first_step_is_the_model_has_nothing_to_rehearse() {
    let world = World::invoices();
    let candidate = r#"nika: haiku
model: mock/echo
permits: { tools: ["nika:write"], fs: { write: ["./out/haiku.txt"] } }
tasks:
  compose:
    infer: { prompt: "Write a haiku about invoices.", max_tokens: 100 }
  save:
    with: { text: "${{ tasks.compose.output }}" }
    invoke: { tool: "nika:write", args: { path: "./out/haiku.txt", content: "${{ with.text }}", create_dirs: true } }
"#;
    let seen = rehearsed(&world.room(), candidate, &[]).await;
    seen.keeps_the_refusal("task compose needs a provider: a rehearsal calls no model");
    assert!(seen.rehearsed().is_empty());
    assert_eq!(seen.not_rehearsed(), ["compose", "save"]);
}

// ─── what must never be held against a candidate ───────────────────────────────────────────

/// `body` after a read and a convert of the invoices, before a model step `ask` over the rows.
fn around(tools: &str, body: &str) -> String {
    format!(
        r#"nika: around
model: mock/echo
permits:
  tools: ["nika:read", "nika:convert", "nika:jq", {tools}]
  fs: {{ read: ["./in/**"], write: ["./out/**"] }}
tasks:
  read_source:
    invoke: {{ tool: "nika:read", args: {{ path: "{SOURCE}" }} }}
  rows:
    with: {{ document: "${{{{ tasks.read_source.output }}}}" }}
    invoke: {{ tool: "nika:convert", args: {{ from: csv, to: json, input: "${{{{ with.document }}}}" }} }}
  ask:
    with: {{ rows: "${{{{ tasks.rows.output }}}}" }}
    infer: {{ prompt: "Sum up ${{{{ with.rows }}}}.", max_tokens: 100 }}
{body}"#
    )
}

const ASK_REFUSED: &str = "task ask needs a provider: a rehearsal calls no model";

/// A `nika:jq` step `id` that evaluates `expression` over the rows.
fn over_rows(id: &str, expression: &str) -> String {
    format!(
        r#"  {id}:
    with: {{ rows: "${{{{ tasks.rows.output }}}}" }}
    invoke:
      tool: "nika:jq"
      args:
        input: "${{{{ with.rows }}}}"
        expression: |-
          {expression}
"#
    )
}

/// The candidate keeps its refusal, and its part settled exactly `ran`.
#[track_caller]
fn passes_over(seen: &Seen, ran: &[&str]) {
    seen.keeps_the_refusal(ASK_REFUSED);
    assert_eq!(seen.rehearsed(), ran, "{:#}", seen.partial());
}

/// The candidate keeps its refusal, and its part says in `why`'s words what stopped `task`.
#[track_caller]
fn holds_nothing(seen: &Seen, task: &str, why: &str) {
    seen.keeps_the_refusal(ASK_REFUSED);
    let told = seen.why(task);
    assert!(told.contains(why), "{told}");
}

/// An `after:`, a `with:`, a recovery and an output that point at the model step go with it.
#[tokio::test]
async fn what_points_at_a_step_left_out_is_left_out_with_it() {
    let world = World::invoices();
    let candidate = around(
        r#""nika:log""#,
        r#"  ordered:
    after: { ask: terminal }
    invoke: { tool: "nika:log", args: { message: "asked" } }
  observed:
    with: { state: "${{ tasks.ask.status }}" }
    invoke: { tool: "nika:log", args: { message: "${{ with.state }}" } }
  recovered:
    with: { rows: "${{ tasks.rows.output }}" }
    invoke: { tool: "nika:jq", args: { input: "${{ with.rows }}", expression: ".missing" } }
    on_error: { recover: "${{ tasks.ask.output }}" }
  count:
    with: { rows: "${{ tasks.rows.output }}" }
    invoke: { tool: "nika:jq", args: { input: "${{ with.rows }}", expression: "length" } }
outputs:
  summary: "${{ tasks.ask.output }}"
  count: "${{ tasks.count.output }}"
"#,
    );
    let seen = rehearsed(&world.room(), &candidate, &[SOURCE]).await;
    passes_over(&seen, &["read_source", "rows", "count"]);
    assert_eq!(
        seen.not_rehearsed(),
        ["ask", "ordered", "observed", "recovered"]
    );
}

/// A `for_each` over the model step's answer has no items to run on.
#[tokio::test]
async fn a_loop_over_a_missing_value_is_left_out() {
    let world = World::invoices();
    let candidate = around(
        r#""nika:write""#,
        r#"  each:
    with: { lines: "${{ tasks.ask.output }}" }
    for_each: { items: "${{ with.lines }}" }
    invoke: { tool: "nika:write", args: { path: "./out/${{ item }}.txt", content: "${{ item }}", create_dirs: true } }
"#,
    );
    let seen = rehearsed(&world.room(), &candidate, &[SOURCE]).await;
    passes_over(&seen, &["read_source", "rows"]);
    assert_eq!(seen.not_rehearsed(), ["ask", "each"]);
}

/// A cleanup of the model step goes with it; a cleanup of a local step runs, and the run keeps no
/// record of it; one that needs the network leaves its step in the part.
#[tokio::test]
async fn cleanups_follow_the_step_they_clean_up() {
    let world = World::invoices();
    let candidate = around(
        r#""nika:log", "nika:notify""#,
        r#"  after_ask:
    after: { ask: unwind }
    invoke: { tool: "nika:log", args: { message: "asked" } }
  after_rows:
    after: { rows: unwind }
    invoke: { tool: "nika:log", args: { message: "converted" } }
  told:
    after: { read_source: unwind }
    invoke: { tool: "nika:notify", args: { target: "https://hooks.example.com/x", message: "read" } }
"#,
    )
    .replace(
        "  fs: { read",
        "  net: { http: [\"hooks.example.com\"] }\n  fs: { read",
    );
    let seen = rehearsed(&world.room(), &candidate, &[SOURCE]).await;
    seen.keeps_the_refusal(ASK_REFUSED);
    assert_eq!(seen.rehearsed(), ["read_source", "rows"]);
    assert_eq!(
        seen.not_rehearsed(),
        ["ask", "after_ask", "after_rows", "told"]
    );
    let why = "task after_rows left no record, as a cleanup leaves none";
    assert_eq!(seen.why("after_rows"), why);
}

/// A gate the observed rows close skips its step, which is then not among the rehearsed ones, and
/// what reads the skipped value runs on its null; a gate that reads the model step's answer is
/// left out.
#[tokio::test]
async fn a_gate_is_read_where_its_values_are_and_left_out_where_they_are_not() {
    let world = World::invoices();
    let candidate = around(
        r#""nika:log""#,
        r#"  count:
    with: { rows: "${{ tasks.rows.output }}" }
    invoke: { tool: "nika:jq", args: { input: "${{ with.rows }}", expression: "length" } }
  many:
    with: { count: "${{ tasks.count.output }}", rows: "${{ tasks.rows.output }}" }
    when: "${{ with.count > 100 }}"
    invoke: { tool: "nika:jq", args: { input: "${{ with.rows }}", expression: ".[100].customer" } }
  first:
    with: { many: "${{ tasks.many.output }}" }
    invoke: { tool: "nika:jq", args: { input: "${{ with.many }}", expression: ". // \"none\"" } }
  told:
    with: { answer: "${{ tasks.ask.output }}" }
    when: "${{ with.answer != '' }}"
    invoke: { tool: "nika:log", args: { message: "answered" } }
"#,
    );
    let seen = rehearsed(&world.room(), &candidate, &[SOURCE]).await;
    passes_over(&seen, &["read_source", "rows", "count", "first"]);
    assert_eq!(seen.not_rehearsed(), ["ask", "many", "told"]);
    let why = "task many was skipped on the observed files";
    assert_eq!(seen.why("many"), why);
}

/// A row names a file the request never named: the room does not hold it, the project does. What
/// a step makes of its absence, repaired or not, is no fault of the file.
#[tokio::test]
async fn a_file_the_observed_inputs_do_not_hold_is_never_held_against_the_candidate() {
    let world = World::new(&[
        ("in/invoices.csv", INVOICES),
        ("in/Northwind.txt", "net 30 days\n"),
        ("in/Contoso.txt", "net 45 days\n"),
    ]);
    for (repair, read, days) in [
        ("", "failed", "was not reached"),
        (
            "    on_error: { recover: \"\" }\n",
            "",
            "NIKA-BUILTIN-JQ-001",
        ),
        ("    on_error: { skip: true }\n", "", "NIKA-BUILTIN-JQ-001"),
    ] {
        let body = r#"  terms:
    with: { rows: "${{ tasks.rows.output }}" }
    for_each: { items: "${{ with.rows }}", fail_fast: false }
    invoke: { tool: "nika:read", args: { path: "./in/${{ item.customer }}.txt" } }
@REPAIR@  days:
    with: { texts: "${{ tasks.terms.output }}" }
    invoke: { tool: "nika:jq", args: { input: "${{ with.texts }}", expression: 'map(split(" ")[1] | tonumber)' } }
"#
        .replace("@REPAIR@", repair);
        let seen = rehearsed(&world.room(), &around(r#""nika:log""#, &body), &[SOURCE]).await;
        holds_nothing(&seen, "days", days);
        if !read.is_empty() {
            holds_nothing(&seen, "terms", "NIKA-BUILTIN-READ-001");
        }
    }

    // A listing the room may hold less of than the project.
    let listed = around(
        r#""nika:glob""#,
        r#"  names:
    invoke: { tool: "nika:glob", args: { pattern: "./in/${{ const.customer }}*.txt" } }
  newest:
    with: { names: "${{ tasks.names.output }}" }
    invoke: { tool: "nika:jq", args: { input: "${{ with.names }}", expression: "last | ltrimstr(\"./in/\") | split(\".\")" } }
"#,
    )
    .replace("permits:\n", "const: { customer: Northwind }\npermits:\n");
    let seen = rehearsed(&world.room(), &listed, &[SOURCE]).await;
    holds_nothing(&seen, "newest", "NIKA-BUILTIN-JQ-001");
}

/// A step needs a value nobody gave yet, or one a run may be given in the place of its default.
#[tokio::test]
async fn an_input_nobody_answered_yet_is_never_held_against_the_candidate() {
    let world = World::invoices();
    let candidate = |declared: &str| {
        around(
            r#""nika:log""#,
            r#"  since:
    with: { rows: "${{ tasks.rows.output }}" }
    invoke:
      tool: "nika:jq"
      args: { input: { rows: "${{ with.rows }}", day: "${{ inputs.day }}" }, expression: "(.day | strptime(\"%Y-%m-%d\") | mktime) as $day | .rows | length" }
"#,
        )
        .replace("permits:\n", &format!("inputs: {{ day: {{ type: string, {declared} }} }}\npermits:\n"))
    };
    let seen = rehearsed(&world.room(), &candidate("required: true"), &[SOURCE]).await;
    holds_nothing(&seen, "since", "NIKA-1708");
    assert!(seen.rehearsed().is_empty(), "{:#}", seen.partial());
    let seen = rehearsed(&world.room(), &candidate("default: \"\""), &[SOURCE]).await;
    holds_nothing(&seen, "since", "NIKA-BUILTIN-JQ-001");
    assert_eq!(seen.rehearsed(), ["read_source", "rows"]);
}

/// The room's own bounds stop a part as they stop a whole candidate: no failure of the program.
#[tokio::test]
async fn a_part_past_its_bounds_is_never_held_against_the_candidate() {
    let world = World::invoices();
    let runaway = r#"  long:
    with: { rows: "${{ tasks.rows.output }}" }
    invoke: { tool: "nika:jq", args: { input: "${{ with.rows }}", expression: "[range(1e12)] | length" } }
"#;
    let waits = r#"  long:
    invoke: { tool: "nika:wait", args: { duration: "60s" } }
"#;
    for (body, why) in [
        (runaway, "stopped by its bound"),
        (waits, "passed its time bound"),
    ] {
        let room = world.room().with_bound(Duration::from_secs(4));
        let seen = rehearsed(&room, &around(r#""nika:wait""#, body), &[SOURCE]).await;
        holds_nothing(&seen, "long", why);
        assert_eq!(world.left_behind(), 0, "the room is removed");
    }
}

/// The limits a file sets on its own time are for its runs: in the room each jq evaluation is a
/// process of its own, one at a time, so a step can pass its limit there and never in a run.
#[tokio::test]
async fn a_time_limit_of_the_file_is_never_held_against_the_candidate() {
    let world = World::invoices();
    let one = r#"  slow:
    timeout: "5ms"
    with: { rows: "${{ tasks.rows.output }}" }
    invoke: { tool: "nika:jq", args: { input: "${{ with.rows }}", expression: "length" } }
"#;
    let fan = r#"  many:
    with: { rows: "${{ tasks.rows.output }}" }
    invoke: { tool: "nika:jq", args: { input: "${{ with.rows }}", expression: "[range(150)]" } }
  slow:
    with: { many: "${{ tasks.many.output }}" }
    for_each: { items: "${{ with.many }}", max_parallel: 8, deadline: "50ms" }
    invoke: { tool: "nika:jq", args: { input: "${{ item }}", expression: ". + 1" } }
"#;
    for body in [one, fan] {
        let seen = rehearsed(&world.room(), &around(r#""nika:log""#, body), &[SOURCE]).await;
        holds_nothing(&seen, "slow", "NIKA-TIMEOUT-001");
        assert!(seen.rehearsed().contains(&"rows"), "{:#}", seen.partial());
    }
}

/// A guard that stops on today's data is the file working: an assert, or a jq program that calls
/// `error`, whatever stopped it.
#[tokio::test]
async fn a_guard_that_stops_todays_data_is_never_held_against_the_candidate() {
    let world = World::invoices();
    let assert = r#"  paid:
    with: { rows: "${{ tasks.rows.output }}" }
    invoke: { tool: "nika:jq", args: { input: "${{ with.rows }}", expression: "all(.[]; .paid_on != \"\")" } }
  guard:
    with: { ok: "${{ tasks.paid.output }}" }
    invoke: { tool: "nika:assert", args: { condition: "${{ with.ok }}", message: "An invoice is unpaid: nothing is written." } }
  after:
    after: { guard: success }
    invoke: { tool: "nika:log", args: { message: "all paid" } }
"#;
    let seen = rehearsed(
        &world.room(),
        &around(r#""nika:assert", "nika:log""#, assert),
        &[SOURCE],
    )
    .await;
    passes_over(&seen, &["read_source", "rows", "paid"]);
    let why = "task guard was stopped by its own guard: tool `nika:assert` reported an error: NIKA-BUILTIN-ASSERT-001 · An invoice is unpaid: nothing is written.";
    assert_eq!(seen.why("guard"), why);
    let why = "task after was not reached by the run of the part";
    assert_eq!(seen.why("after"), why);

    let jq = r#"  guard:
    with: { rows: "${{ tasks.rows.output }}" }
    invoke: { tool: "nika:jq", args: { input: "${{ with.rows }}", expression: "if all(.[]; .paid_on != \"\") then . else error(\"an invoice is unpaid: stopping\") end" } }
"#;
    let seen = rehearsed(&world.room(), &around(r#""nika:log""#, jq), &[SOURCE]).await;
    passes_over(&seen, &["read_source", "rows"]);
    let why = "task guard was stopped maybe by its own guard: tool `nika:jq` reported an error: NIKA-BUILTIN-JQ-001 · jq runtime error: \"an invoice is unpaid: stopping\"";
    assert_eq!(seen.why("guard"), why);
}

/// A program that calls `error` for one thing and is wrong on another: the stop it wrote is told,
/// and what jq cannot do is held, so a stop added beside a bug does not hide the bug.
#[tokio::test]
async fn a_stop_of_its_own_does_not_excuse_what_jq_cannot_do() {
    let world = World::invoices();
    let stop =
        r#"map(if .@FIELD@ == "" then error("invoice \(.invoice) has no @FIELD@") else . end)"#;
    let bug = ".[0].due as $due | @STOP@ | .due | select(. == $due)";
    for (field, held) in [("email", true), ("paid_on", false)] {
        let program = bug.replace("@STOP@", &stop.replace("@FIELD@", field));
        let body = over_rows("late", &program);
        let seen = rehearsed(&world.room(), &around(r#""nika:log""#, &body), &[SOURCE]).await;
        if held {
            assert_eq!(
                seen.held(),
                Some(("late", "NIKA-BUILTIN-JQ-001")),
                "{:#}",
                seen.entry
            );
            let sentence = "on ./in/invoices.csv as it is now, task late stops: cannot index [{";
            assert!(
                seen.stopped().unwrap().starts_with(sentence),
                "{:#}",
                seen.partial()
            );
        } else {
            holds_nothing(&seen, "late", "stopped maybe by its own guard: ");
            let sentence =
                "on ./in/invoices.csv as it is now, task late stops: invoice A-1 has no paid_on";
            assert_eq!(seen.stopped(), Some(sentence));
        }
    }
    // Over a file that holds nothing yet, such a program is told like any other.
    let world = World::new(&[("in/invoices.csv", "")]);
    let program = r#"if length > 9 then error("too many") else .[0].due | split("-") end"#;
    let body = over_rows("late", program);
    let seen = rehearsed(&world.room(), &around(r#""nika:log""#, &body), &[SOURCE]).await;
    seen.keeps_the_refusal(ASK_REFUSED);
    let place = "on ./in/invoices.csv, which holds no data yet, task late stops: ";
    assert!(
        seen.stopped().unwrap().starts_with(place),
        "{:#}",
        seen.partial()
    );
}

/// What the file gets wrong over the very files it reads is held against it: a program, a
/// reference, a type, an argument.
#[tokio::test]
async fn a_fault_of_the_file_over_its_own_data_is_held_against_the_candidate() {
    let world = World::new(&[
        ("in/invoices.csv", INVOICES),
        ("in/notes/a.txt", "one\n"),
        ("in/notes/b.txt", "two\n"),
    ]);
    let log = |message: &str| {
        format!("invoke: {{ tool: \"nika:log\", args: {{ message: \"{message}\" }} }}")
    };
    let steps = [
        ("NIKA-BUILTIN-JQ-001", r#"invoke: { tool: "nika:jq", args: { input: "${{ with.rows }}", expression: "map(.amount + 1)" } }"#.to_owned()),
        ("NIKA-VAR-001", log("${{ with.rows[0].total }}")),
        ("NIKA-VAR-006", format!("when: \"${{{{ with.rows[0].amount > 100 }}}}\"\n    {}", log("large"))),
        ("NIKA-BUILTIN-DATE-001", r#"invoke: { tool: "nika:date", args: { op: parse, input: "${{ with.rows[0].due }}", format: "%d/%m/%Y" } }"#.to_owned()),
        ("NIKA-BUILTIN-CONVERT-001", r#"invoke: { tool: "nika:convert", args: { from: json, to: toml, input: "${{ with.rows }}" } }"#.to_owned()),
        ("NIKA-BUILTIN-HASH-001", r#"invoke: { tool: "nika:hash", args: { content: x, algo: "${{ with.rows[0].customer }}" } }"#.to_owned()),
        ("NIKA-BUILTIN-VALIDATE-001", r#"invoke: { tool: "nika:validate", args: { data: x, schema: "${{ with.rows }}" } }"#.to_owned()),
    ];
    let mut found = Vec::new();
    let mut wanted = Vec::new();
    let ran = ["read_source", "rows", "wrong"];
    for (code, step) in &steps {
        let body = format!(
            "  wrong:\n    with: {{ rows: \"${{{{ tasks.rows.output }}}}\" }}\n    {step}\n"
        );
        let tools = r#""nika:log", "nika:date", "nika:hash", "nika:validate""#;
        let seen = rehearsed(&world.room(), &around(tools, &body), &[SOURCE]).await;
        let stopped = seen.stopped().unwrap();
        // jq names the amount it could not add to, which one line of the file holds.
        let place = if *code == "NIKA-BUILTIN-JQ-001" {
            "on line 2 of ./in/invoices.csv, task wrong stops: cannot calculate"
        } else {
            "on ./in/invoices.csv as it is now, task wrong stops: "
        };
        assert!(stopped.starts_with(place), "{code}: {stopped}");
        assert!(!stopped.contains(code), "{code}: {stopped}");
        found.push(format!("{:?} {:?}", seen.held(), seen.rehearsed()));
        assert_eq!(seen.why("ask"), ASK_REFUSED);
        wanted.push(format!("{:?} {ran:?}", Some(("wrong", *code))));
    }
    assert_eq!(found, wanted, "{found:#?}");

    // Every file of a folder the request named, listed then read.
    let folder = r#"  names:
    invoke: { tool: "nika:glob", args: { pattern: "./in/notes/*.txt" } }
  notes:
    with: { names: "${{ tasks.names.output }}" }
    for_each: { items: "${{ with.names }}" }
    invoke: { tool: "nika:read", args: { path: "${{ item }}" } }
  wrong:
    with: { notes: "${{ tasks.notes.output }}" }
    invoke: { tool: "nika:jq", args: { input: "${{ with.notes }}", expression: "map(.text)" } }
"#;
    let candidate = around(r#""nika:glob""#, folder);
    let seen = rehearsed(&world.room(), &candidate, &[SOURCE, "./in/notes/*.txt"]).await;
    let held = Some(("wrong", "NIKA-BUILTIN-JQ-001"));
    assert_eq!(seen.held(), held, "{:#}", seen.entry);
    // The same folder, still empty: its files are yet to come.
    std::fs::remove_dir_all(world.base.path().join("project/in/notes")).unwrap();
    std::fs::create_dir_all(world.base.path().join("project/in/notes")).unwrap();
    let last = candidate.replace("map(.text)", "last | .[0]");
    let seen = rehearsed(&world.room(), &last, &[SOURCE, "./in/notes/*.txt"]).await;
    assert_eq!(seen.held(), None, "{:#}", seen.entry);
}

/// A file that is empty, holds its header alone or an empty list is a day with nothing in it yet:
/// a program that is right on rows is told, and never held.
#[tokio::test]
async fn a_file_that_holds_nothing_yet_is_never_held_against_the_candidate() {
    let by_hand = r#"  work:
    with: { text: "${{ tasks.read_source.output }}" }
    invoke: { tool: "nika:jq", args: { input: "${{ with.text }}", expression: "split(\"\n\")[1] | split(\",\")[3] | tonumber" } }
"#;
    // The last line of a table that holds its header alone is that header.
    let last = by_hand.replace("[1]", "|map(select(. != \\\"\\\"))|last");
    let first = r#"  work:
    with: { rows: "${{ tasks.rows.output }}" }
    invoke: { tool: "nika:log", args: { message: "${{ with.rows[0].customer }}" } }
"#;
    let right = [
        over_rows("work", "(map(.amount | tonumber) | add) / length"),
        over_rows("work", r#"sort_by(.due) | .[0].due | split("-")[0]"#),
        over_rows("work", r#".[] | select(.invoice == "A-2")"#),
        first.to_owned(),
        by_hand.to_owned(),
        last,
    ];
    let header = INVOICES.lines().next().unwrap();
    for text in [INVOICES, "", "\n", header, &format!("{header}\n\n")] {
        let world = World::new(&[("in/invoices.csv", text)]);
        for body in &right {
            let seen = rehearsed(&world.room(), &around(r#""nika:log""#, body), &[SOURCE]).await;
            if text == INVOICES {
                passes_over(&seen, &["read_source", "rows", "work"]);
                assert_eq!(seen.stopped(), None, "{body}");
                continue;
            }
            seen.keeps_the_refusal(ASK_REFUSED);
            let stopped = seen.stopped().unwrap();
            let place = "on ./in/invoices.csv, which holds no data yet, task work stops: ";
            assert!(stopped.starts_with(place), "{text:?} {body}: {stopped}");
        }
    }

    // A list the project keeps for itself, and one empty file among those of a folder.
    let kept = r#"  kept:
    invoke: { tool: "nika:read", args: { path: "./in/kept.json" } }
  work:
    with: { kept: "${{ tasks.kept.output }}" }
    invoke: { tool: "nika:jq", args: { input: "${{ with.kept }}", expression: "fromjson | .orders[0].id | split(\"-\")" } }
"#;
    let folder = r#"  names:
    invoke: { tool: "nika:glob", args: { pattern: "./in/notes/*.txt" } }
  notes:
    with: { names: "${{ tasks.names.output }}" }
    for_each: { items: "${{ with.names }}" }
    invoke: { tool: "nika:read", args: { path: "${{ item }}" } }
  work:
    with: { notes: "${{ tasks.notes.output }}" }
    invoke: { tool: "nika:jq", args: { input: "${{ with.notes }}", expression: "(. // []) | map(split(\" \")[1] | tonumber)" } }
"#;
    for (body, input, file, empty, filled) in [
        (
            kept,
            "./in/kept.json",
            "in/kept.json",
            "",
            r#"{"orders": [{"id": "A-1"}]}"#,
        ),
        (
            kept,
            "./in/kept.json",
            "in/kept.json",
            r#"{"orders": []}"#,
            r#"{"orders": [{"id": "A-1"}]}"#,
        ),
        (folder, "./in/notes/*.txt", "in/notes/b.txt", "", "net 45"),
    ] {
        for (text, stops) in [(empty, true), (filled, false)] {
            let files = [
                ("in/invoices.csv", INVOICES),
                ("in/notes/a.txt", "net 30"),
                (file, text),
            ];
            let world = World::new(&files);
            let candidate = around(r#""nika:glob""#, body);
            let seen = rehearsed(&world.room(), &candidate, &[SOURCE, input]).await;
            seen.keeps_the_refusal(ASK_REFUSED);
            assert_eq!(
                seen.stopped().is_some(),
                stops,
                "{text:?}: {:#}",
                seen.partial()
            );
        }
    }
}

/// What a project has seen is an empty list on its first day, beside a full file. A program wrong
/// on the full one is held, and the sentence names that file; one that needs a first entry of the
/// empty one is told, and the sentence names the empty one.
#[tokio::test]
async fn an_empty_file_does_not_excuse_a_failure_on_a_full_one() {
    let order = |id: usize| format!(r#"{{"id": "A-{id}", "status": "late"}}"#);
    let few = format!("[{}]", order(1));
    let many = format!("[{}]", (1..40).map(order).collect::<Vec<_>>().join(", "));
    let body = |program: &str| {
        let read = |name: &str| {
            format!(
                "  {name}:\n    invoke: {{ tool: \"nika:read\", args: {{ path: \"./in/{name}.json\" }} }}\n"
            )
        };
        let late = r#"  late:
    with: { orders: "${{ tasks.orders.output }}", seen: "${{ tasks.seen.output }}" }
    invoke:
      tool: "nika:jq"
      args:
        input: { orders: "${{ with.orders }}", seen: "${{ with.seen }}" }
        expression: |-
          (.seen | fromjson) as $seen | .orders | fromjson | @PROGRAM@
"#;
        let read = [read("orders"), read("seen")].concat();
        around(
            r#""nika:log""#,
            &(read + &late.replace("@PROGRAM@", program)),
        )
    };
    let inputs = [SOURCE, "./in/orders.json", "./in/seen.json"];
    let wrong = r#".status as $s | map(select($s == "late"))"#;
    let first = r#"($seen[0].id | split("-")) as $last | map(.id + $last[0])"#;
    let right = "map(select(.id | IN($seen[]) | not))";
    for orders in [&few, &many] {
        let files = [
            ("in/invoices.csv", INVOICES),
            ("in/orders.json", orders),
            ("in/seen.json", "[]"),
        ];
        let world = World::new(&files);
        let seen = rehearsed(&world.room(), &body(wrong), &inputs).await;
        assert_eq!(
            seen.held(),
            Some(("late", "NIKA-BUILTIN-JQ-001")),
            "{:#}",
            seen.entry
        );
        let sentence = "on ./in/orders.json as it is now, task late stops: cannot index [{";
        assert!(
            seen.stopped().unwrap().starts_with(sentence),
            "{:#}",
            seen.partial()
        );

        let seen = rehearsed(&world.room(), &body(first), &inputs).await;
        seen.keeps_the_refusal(ASK_REFUSED);
        let sentence = "on ./in/seen.json, which holds no data yet, task late stops: ";
        assert!(
            seen.stopped().unwrap().starts_with(sentence),
            "{:#}",
            seen.partial()
        );

        let seen = rehearsed(&world.room(), &body(right), &inputs).await;
        seen.keeps_the_refusal(ASK_REFUSED);
        assert_eq!(seen.stopped(), None, "{:#}", seen.partial());
    }
}

/// A step behind a `when:` gives a list and the next one joins it: the engine proves that the
/// filter breaks the day the gate is closed, whatever closes it, and the file is held for it.
#[tokio::test]
async fn a_filter_proved_to_break_on_a_skipped_step_is_held_against_the_candidate() {
    let world = World::invoices();
    let gated = |gate: &str, join: &str| {
        let many = over_rows("many", "map(.customer)");
        let many = many.replace(
            "    invoke:\n",
            &format!("    when: \"{gate}\"\n    invoke:\n"),
        );
        let lines = r#"  lines:
    with: { many: "${{ tasks.many.output }}" }
    invoke: { tool: "nika:jq", args: { input: "${{ with.many }}", expression: '@JOIN@' } }
"#;
        around(
            r#""nika:log""#,
            &format!("{many}{}", lines.replace("@JOIN@", join)),
        )
        .replace(
            "permits:\n",
            "inputs: { least: { type: integer, default: 2 } }\npermits:\n",
        )
    };
    for gate in [
        "${{ size(with.rows) > 2 }}",
        "${{ size(with.rows) > inputs.least }}",
    ] {
        let seen = rehearsed(&world.room(), &gated(gate, r#"join(", ")"#), &[SOURCE]).await;
        let held = Some(("lines", "NIKA-REHEARSAL-SKIPPED"));
        assert_eq!(seen.held(), held, "{gate}: {:#}", seen.entry);
        let stopped = seen.stopped().unwrap();
        let proof = "lines fails the day many is skipped (";
        assert!(stopped.starts_with(proof), "{stopped}");
        // The same filter with a default for that day.
        let seen = rehearsed(
            &world.room(),
            &gated(gate, r#"(. // []) | join(", ")"#),
            &[SOURCE],
        )
        .await;
        passes_over(&seen, &["read_source", "rows", "many", "lines"]);
    }
}

/// Two steps of one part fail, a wrong program and one that is only told: the program is held
/// with its own code and cause, whichever is written first.
#[tokio::test]
async fn the_order_of_two_failures_does_not_change_the_answer() {
    let world = World::invoices();
    let wrong = over_rows("work", ".[0] | .due as $due | $due.customer");
    let assert = r#"  told:
    after: { rows: success }
    invoke: { tool: "nika:assert", args: { condition: "${{ 1 > 2 }}", message: "An invoice is unpaid." } }
"#;
    let absent = r#"  told:
    with: { rows: "${{ tasks.rows.output }}" }
    invoke: { tool: "nika:read", args: { path: "./in/${{ with.rows[0].customer }}.txt" } }
"#;
    let guard = over_rows("told", r#"error("an invoice is unpaid")"#);
    let late =
        over_rows("told", "length").replace("    invoke:\n", "    timeout: \"5ms\"\n    invoke:\n");
    for told in [assert, absent, &guard, &late] {
        let mut answers = Vec::new();
        for body in [format!("{told}{wrong}"), format!("{wrong}{told}")] {
            let seen =
                rehearsed(&world.room(), &around(r#""nika:assert""#, &body), &[SOURCE]).await;
            let Seen { report, entry } = &seen;
            assert_eq!(
                seen.held(),
                Some(("work", "NIKA-BUILTIN-JQ-001")),
                "{entry:#}"
            );
            assert!(
                matches!(&report.outcome, Rehearsal::Failed { message, .. } if message.contains("cannot index")),
                "{entry:#}"
            );
            let failure =
                json!({"task": "work", "code": "NIKA-BUILTIN-JQ-001", "cause": "verb_error"});
            assert_eq!(entry["failure"], failure);
            assert!(!seen.why("told").is_empty());
            answers.push((entry["outcome"].clone(), seen.stopped().map(str::to_owned)));
        }
        assert_eq!(answers[0], answers[1]);
    }
}

/// An input the person may answer otherwise is the same input by a field or by brackets; a
/// sentence that says the word reads none.
#[tokio::test]
async fn an_input_is_the_same_however_it_is_read() {
    let world = World::invoices();
    for read in [
        r#""${{ inputs.day }}""#,
        r#""${{ inputs['day'] }}""#,
        r#"'${{ inputs["day"] }}'"#,
    ] {
        let body = r#"  since:
    invoke:
      tool: "nika:jq"
      args: { input: @READ@, expression: "strptime(\"%Y-%m-%d\") | mktime" }
"#
        .replace("@READ@", read);
        let candidate = around(r#""nika:log""#, &body).replace(
            "permits:\n",
            "inputs: { day: { type: string, default: \"\" } }\npermits:\n",
        );
        let seen = rehearsed(&world.room(), &candidate, &[SOURCE]).await;
        holds_nothing(&seen, "since", "NIKA-BUILTIN-JQ-001");
    }
    let said = r#"  said:
    invoke: { tool: "nika:log", args: { message: "Reading the inputs. Please wait." } }
"#;
    let work = over_rows("work", "map(.due.customer)")
        .replace("    with:", "    after: { said: success }\n    with:");
    let seen = rehearsed(
        &world.room(),
        &around(r#""nika:log""#, &format!("{said}{work}")),
        &[SOURCE],
    )
    .await;
    assert_eq!(
        seen.held(),
        Some(("work", "NIKA-BUILTIN-JQ-001")),
        "{:#}",
        seen.entry
    );
}

/// A file that only a step left out writes is not there for the step that reads it.
#[tokio::test]
async fn a_read_of_what_a_step_left_out_writes_is_never_held_against_the_candidate() {
    let world = World::invoices();
    let candidate = around(
        r#""nika:write""#,
        r#"  save:
    with: { text: "${{ tasks.ask.output }}" }
    invoke: { tool: "nika:write", args: { path: "./out/summary.txt", content: "${{ with.text }}", create_dirs: true } }
  again:
    invoke: { tool: "nika:read", args: { path: "./out/summary.txt" } }
"#,
    )
    .replace("read: [\"./in/**\"]", "read: [\"./in/**\", \"./out/summary.txt\"]");
    let seen = rehearsed(&world.room(), &candidate, &[SOURCE]).await;
    holds_nothing(&seen, "again", "NIKA-BUILTIN-READ-001");
}

/// Paths made at run time, absolute or climbing, under permits that allow them: the part reads,
/// writes, lists and removes nothing outside its room, and holds none of it against the file.
#[tokio::test]
async fn a_part_reaches_nothing_outside_its_room() {
    const KEPT: &str = "kept-text-7731";
    let world = World::invoices();
    let base = world.base.path().display().to_string();
    let (kept, made) = (
        world.base.path().join("kept.txt"),
        world.base.path().join("made.txt"),
    );
    std::fs::write(&kept, KEPT).unwrap();
    let steps = [
        ("nika:read", "path", "kept"),
        ("nika:read", "path", "climbs"),
        ("nika:write", "content: x, path", "made"),
        ("nika:write", "content: x, path", "climbs"),
        ("nika:remove_file", "path", "kept"),
        ("nika:remove_file", "path", "climbs"),
        ("nika:glob", "pattern", "kept"),
    ];
    for (tool, args, place) in steps {
        let body = format!(
            r#"  places:
    with: {{ rows: "${{{{ tasks.rows.output }}}}" }}
    invoke: {{ tool: "nika:jq", args: {{ input: "${{{{ with.rows }}}}", expression: '{{kept: "{base}/kept.txt", made: "{base}/made.txt", climbs: "../kept.txt"}}' }} }}
  reach:
    with: {{ at: "${{{{ tasks.places.output }}}}" }}
    invoke: {{ tool: "{tool}", args: {{ {args}: "${{{{ with.at.{place} }}}}" }} }}
"#
        );
        let candidate = around(r#""nika:write", "nika:remove_file", "nika:glob""#, &body).replace(
            r#"read: ["./in/**"], write: ["./out/**"]"#,
            &format!(r#"read: ["./in/**", "{base}/**", "../**"], write: ["./out/**", "{base}/**", "../**"]"#),
        );
        let seen = rehearsed(&world.room(), &candidate, &[SOURCE]).await;
        seen.keeps_the_refusal(ASK_REFUSED);
        assert_eq!(
            std::fs::read_to_string(&kept).unwrap(),
            KEPT,
            "{tool} {place}"
        );
        assert!(!made.exists(), "{tool} {place}");
        assert!(!seen.entry.to_string().contains(KEPT), "{:#}", seen.entry);
        assert_eq!(world.left_behind(), 0, "{tool} {place}");
    }
}

/// Each denied effect cuts its own step and leaves the local ones to rehearse: the slip is found
/// whatever step it stands beside. An MCP server and a nested workflow are the exceptions: the
/// room admits the candidate from its bytes alone, without the project's servers or the child, so
/// nothing of it is run.
#[tokio::test]
async fn every_denied_effect_leaves_the_local_steps_to_rehearse() {
    let world = World::invoices();
    let steps = [
        (
            "exec",
            "exec: { command: [\"true\"] }",
            "exec: [\"true\"]",
            "",
        ),
        (
            "the network",
            "invoke: { tool: \"nika:fetch\", args: { url: \"https://example.com/rates\" } }",
            "net: { http: [\"example.com\"] }",
            ", \"nika:fetch\"",
        ),
        (
            "a person",
            "invoke: { tool: \"nika:prompt\", args: { message: \"Send them?\" } }",
            "",
            ", \"nika:prompt\"",
        ),
        (
            "an mcp server",
            "invoke: { tool: \"mcp:desk/send\", args: {} }",
            "",
            ", \"mcp:desk/send\"",
        ),
        (
            "a nested workflow",
            "invoke: { workflow: \"./child.nika\" }",
            "",
            "",
        ),
    ];
    let mut found = Vec::new();
    for (what, action, grant, tool) in steps {
        let candidate = |today: &str| {
            let step = |id: &str| {
                let from = REMINDERS.find(&format!("\n  {id}:\n")).unwrap() + 1;
                let rest = &REMINDERS[from..];
                let end = (rest.match_indices("\n  "))
                    .find(|(at, _)| !rest[at + 3..].starts_with(' '))
                    .map_or(rest.len(), |(at, _)| at + 1);
                &rest[..end]
            };
            let local: String = ["clock", "overdue", "parse_source", "read_source"]
                .map(step)
                .concat();
            format!(
                "nika: beside\npermits:\n  tools: [\"nika:read\", \"nika:convert\", \"nika:jq\", \"nika:date\"{tool}]\n  {grant}\n  fs: {{ read: [\"./in/invoices.csv\"] }}\nconst: {{ source_path: ./in/invoices.csv }}\ntasks:\n{local}  beside:\n    after: {{ overdue: success }}\n    {action}\n"
            )
            .replace("@TODAY@", today)
        };
        let slipped = rehearsed(&world.room(), &candidate(SLIP), &[SOURCE]).await;
        let failed = match &slipped.report.outcome {
            Rehearsal::Failed { task, .. } => task.clone(),
            _ => slipped.why("overdue").to_owned(),
        };
        let right = rehearsed(&world.room(), &candidate(RIGHT), &[SOURCE]).await;
        assert!(
            matches!(&right.report.outcome, Rehearsal::NotRun { reason } if reason.starts_with(&format!("task beside needs {what}: "))),
            "{what}: {:#}",
            right.entry
        );
        found.push((what, failed, right.rehearsed().len()));
    }
    for (what, failed, ran) in &found {
        if ["an mcp server", "a nested workflow"].contains(what) {
            assert!(failed.contains("the admission door refused"), "{found:#?}");
            assert_eq!(*ran, 0, "{found:#?}");
        } else {
            assert_eq!((failed.as_str(), *ran), ("overdue", 4), "{found:#?}");
        }
    }
}

/// Another reason not to rehearse, before the model step or after it, keeps the whole refusal:
/// no part is run, none is recorded.
#[tokio::test]
async fn any_other_refusal_keeps_the_whole_refusal() {
    let world = World::invoices();
    let outside = around(
        r#""nika:write""#,
        "  away:\n    invoke: { tool: \"nika:write\", args: { path: \"/tmp/away.txt\", content: x } }\n",
    );
    let unobserved = around(
        r#""nika:log""#,
        "  other:\n    invoke: { tool: \"nika:read\", args: { path: \"./in/other.csv\" } }\n",
    );
    for candidate in [&outside, &unobserved] {
        let seen = rehearsed(&world.room(), candidate, &[SOURCE]).await;
        seen.keeps_the_refusal(ASK_REFUSED);
        assert!(seen.entry.get("partial").is_none(), "{:#}", seen.entry);
    }
    let secret = around(r#""nika:log""#, "").replace(
        "permits:\n",
        "secrets: { token: { source: env, key: DESK_TOKEN } }\npermits:\n",
    );
    let seen = rehearsed(&world.room(), &secret, &[SOURCE]).await;
    seen.keeps_the_refusal("the candidate declares a secret, and a rehearsal resolves none");
    assert!(seen.entry.get("partial").is_none(), "{:#}", seen.entry);
    // A host that evaluates no jq refuses the step that needs one, as before.
    let mute = ObservedRoom::new(world.base.path().join("project"));
    let seen = rehearsed(&mute, &reminders(SLIP), &[SOURCE]).await;
    seen.keeps_the_refusal(DRAFTS_REFUSED);
    assert!(seen.entry.get("partial").is_none(), "{:#}", seen.entry);
}

// ─── the repair, through the compile entry ─────────────────────────────────────────────────

const INTENT: &str = "read ./in/orders.json, keep the orders whose status is late, have a model write one short apology that names them, save it to ./out/apology.md";
const ORDERS: &str = r#"[{"id":1,"customer":"Northwind","status":"late"},{"id":2,"customer":"Contoso","status":"sent"}]"#;

/// A SCRIPTED author (a provider double, no model): its fills in order, the last one repeated,
/// and an approving judge. It keeps every request that asked it for fills.
struct Author {
    fills: Mutex<Vec<String>>,
    asked: Mutex<Vec<String>>,
}

impl ProviderInferDyn for Author {
    async fn infer(&self, request: InferRequest) -> Result<InferResponse, ProviderError> {
        let schema = match &request.response_format {
            ResponseFormat::JsonSchema(schema) => schema.clone(),
            _ => Value::Null,
        };
        let properties = &schema["properties"];
        let said = |request: &InferRequest| -> String {
            (request.messages.iter().flat_map(|message| &message.content))
                .filter_map(|block| match block {
                    ContentBlock::Text { text } => Some(text.as_str()),
                    _ => None,
                })
                .collect()
        };
        let text = if let Some(keys) = properties["choice"]["enum"].as_array() {
            let approve = ["faithful", "carried"]
                .into_iter()
                .find(|key| keys.iter().any(|value| value == *key))
                .unwrap_or("none");
            let mut judged = json!({"choice": approve});
            if properties["model_parts"].is_object() {
                judged["model_parts"] = json!([1]);
            }
            judged.to_string()
        } else if properties.get("fills").is_some() {
            self.asked.lock().unwrap().push(said(&request));
            let mut queued = self.fills.lock().unwrap();
            if queued.len() > 1 {
                queued.remove(0)
            } else {
                queued[0].clone()
            }
        } else {
            sketch()
        };
        Ok(InferResponse::new(
            vec![ContentBlock::Text { text }],
            TokenUsage::new(1, 1),
            StopReason::EndTurn,
        ))
    }
}

/// Read, keep the late orders, have a model write, save.
fn sketch() -> String {
    json!({"name": "late-apology", "tasks": [
        {"id": "read_orders", "verb": "invoke", "tool": "nika:read", "purpose": "the orders",
         "reads": ["./in/orders.json"]},
        {"id": "late", "verb": "invoke", "tool": "nika:jq", "purpose": "the late orders",
         "with": [{"name": "orders", "from": "read_orders"}]},
        {"id": "apology", "verb": "infer", "purpose": "one short apology that names them",
         "with": [{"name": "late", "from": "late"}]},
        {"id": "save", "verb": "invoke", "tool": "nika:write", "purpose": "the apology",
         "writes": ["./out/apology.md"], "with": [{"name": "text", "from": "apology"}]},
    ], "questions": [], "gaps": [], "notes": "read, filter, write, save"})
    .to_string()
}

fn fills(late: &str) -> String {
    json!({"fills": [
        {"task": "late", "field": "expression", "value": late},
        {"task": "apology", "field": "prompt",
         "value": "Write one short apology that names these late orders: ${{ with.late }}"},
    ], "notes": "two holes"})
    .to_string()
}

impl Author {
    fn new(fills: Vec<String>) -> Self {
        let (fills, asked) = (Mutex::new(fills), Mutex::new(Vec::new()));
        Self { fills, asked }
    }
}

async fn compiled(world: &World, author: &Author, repairs: u32) -> CompileOutcome {
    let request = CompileRequest::create(INTENT)
        .answer("model", r#""mock/echo""#)
        .with_authoring_policy(
            AuthoringPolicy::new("mock/author", 4096, Duration::from_secs(2))
                .with_native(NativeMode::Sketch)
                .with_repairs(repairs),
        );
    let cognition = Cognition {
        provider: Some(author),
        seat: None,
    };
    compile_with_cognition_rehearsed(&request, cognition, Some(&world.room()))
        .await
        .unwrap()
}

fn reports(out: &CompileOutcome) -> Vec<Value> {
    let decision = out.provenance.decision.as_ref().unwrap();
    decision["rehearsal"]["reports"].as_array().unwrap().clone()
}

/// The filter that reads a field of the whole list: it fails on every list.
const BROKEN_FILTER: &str = r#"fromjson | .status as $s | map(select($s == "late"))"#;
const LATE_FILTER: &str = r#"fromjson | map(select(.status == "late"))"#;

#[tokio::test]
async fn a_failure_of_the_part_goes_back_to_the_author_and_its_repair_is_ready() {
    let world = World::new(&[("in/orders.json", ORDERS)]);
    let author = Author::new(vec![fills(BROKEN_FILTER), fills(LATE_FILTER)]);
    let out = compiled(&world, &author, 2).await;
    let reports = reports(&out);
    assert_eq!(out.status, CompileStatus::Ready, "{:#?}", out.diagnostics);
    assert!(out.candidate.as_deref().unwrap().contains("select(.status"));
    assert_eq!(reports.len(), 2, "{reports:#?}");
    assert_eq!(reports[0]["outcome"]["kind"], "failed", "{reports:#?}");
    assert_eq!(reports[0]["outcome"]["task"], "late", "{reports:#?}");
    assert_eq!(reports[0]["decision"]["kind"], "repair", "{reports:#?}");
    assert_eq!(reports[0]["decision"]["code"], "rehearsal_failed");
    // The last word is the candidate's own refusal, and the part beside it.
    assert_eq!(reports[1]["outcome"]["kind"], "not_run", "{reports:#?}");
    assert_eq!(reports[1]["decision"]["kind"], "proceed");
    assert_eq!(
        reports[1]["partial"]["rehearsed"],
        json!(["late", "read_orders"])
    );
    // The author was shown the failing task, its code and its message.
    let asked = author.asked.lock().unwrap();
    let repair = asked.last().unwrap();
    for part in ["run_failure", "NIKA-BUILTIN-JQ-001", "cannot index"] {
        assert!(repair.contains(part), "{part}: {repair}");
    }
}

#[tokio::test]
async fn a_part_that_still_fails_at_the_repair_limit_is_not_ready() {
    let world = World::new(&[("in/orders.json", ORDERS)]);
    let author = Author::new(vec![fills(BROKEN_FILTER)]);
    let out = compiled(&world, &author, 1).await;
    assert_ne!(out.status, CompileStatus::Ready, "{out:#?}");
    assert!(out.candidate.is_none(), "{out:#?}");
    let reports = reports(&out);
    assert!(
        reports
            .iter()
            .all(|report| report["decision"]["kind"] == "repair"),
        "{reports:#?}"
    );
}

/// One order's amount is no number: its author is told where, and asked to keep that line
/// visible. A repair that stops on it by name is ready, with that stop in the file.
#[tokio::test]
async fn an_odd_line_goes_back_to_the_author_who_keeps_it_visible() {
    let orders = r#"[
  {"customer": "Northwind", "status": "late", "amount": "120.50"},
  {"customer": "Contoso", "status": "late", "amount": "N/A"}
]"#;
    let world = World::new(&[("in/orders.json", orders)]);
    let amounts =
        r#"fromjson | map(select(.status == "late") | {customer, amount: (.amount | tonumber)})"#;
    let named = r#"fromjson | map(select(.status == "late") | . as $order | {customer, amount: (.amount | tonumber? // error("the amount of \($order.customer) is no number"))})"#;
    let author = Author::new(vec![fills(amounts), fills(named)]);
    let out = compiled(&world, &author, 2).await;
    assert_eq!(out.status, CompileStatus::Ready, "{:#?}", out.diagnostics);
    assert!(out.candidate.as_deref().unwrap().contains("is no number"));
    let asked = author.asked.lock().unwrap();
    assert_eq!(asked.len(), 2);
    for part in ["N/A", "keep that line visible", "never replace it by 0"] {
        assert!(asked[1].contains(part), "{part}: {}", asked[1]);
    }
    let stopped: Vec<String> = (reports(&out).iter())
        .map(|report| report["partial"]["stopped"].as_str().unwrap().to_owned())
        .collect();
    let odd = r#"on line 3 of ./in/orders.json, task late stops: cannot parse "N/A" as JSON"#;
    assert!(stopped[0].starts_with(odd), "{stopped:#?}");
    let kept =
        "on ./in/orders.json as it is now, task late stops: the amount of Contoso is no number";
    assert_eq!(stopped[1..], [kept], "{stopped:#?}");
}

/// The orders of the day are not there yet: the filter is right, and its author is asked once.
#[tokio::test]
async fn a_right_file_over_an_empty_one_is_ready_and_its_author_is_asked_once() {
    for orders in ["", "[]"] {
        let world = World::new(&[("in/orders.json", orders)]);
        let author = Author::new(vec![fills(LATE_FILTER)]);
        let out = compiled(&world, &author, 2).await;
        assert_eq!(out.status, CompileStatus::Ready, "{:#?}", out.diagnostics);
        assert_eq!(author.asked.lock().unwrap().len(), 1, "{orders:?}");
        let stopped = &reports(&out)[0]["partial"]["stopped"];
        assert_eq!(stopped.is_null(), !orders.is_empty(), "{stopped}");
    }
}

/// A guard the author wrote stops on today's orders: the file is ready as written, its guard in
/// it, and the author is asked once. A repair would have paid for a file without its guard.
#[tokio::test]
async fn a_file_whose_guard_stops_todays_data_is_ready_with_its_guard() {
    let unnamed = ORDERS.replace("Northwind", "");
    let world = World::new(&[("in/orders.json", &unnamed)]);
    let guarded = r#"fromjson | if any(.[]; .customer == "") then error("an order has no customer: nothing is sent") else map(select(.status == "late")) end"#;
    let author = Author::new(vec![fills(guarded), fills(LATE_FILTER)]);
    let out = compiled(&world, &author, 2).await;
    assert_eq!(out.status, CompileStatus::Ready, "{:#?}", out.diagnostics);
    assert_eq!(author.asked.lock().unwrap().len(), 1);
    let candidate = out.candidate.as_deref().unwrap();
    assert!(candidate.contains("nothing is sent"), "{candidate}");
    let reports = reports(&out);
    assert_eq!(reports.len(), 1, "{reports:#?}");
    assert_eq!(reports[0]["decision"]["kind"], "proceed", "{reports:#?}");
    let partial = &reports[0]["partial"];
    assert_eq!(partial["rehearsed"], json!(["read_orders"]), "{partial:#}");
    let told = partial.to_string();
    for part in [
        "task late was stopped maybe by its own guard: ",
        "an order has no customer: nothing is sent",
    ] {
        assert!(told.contains(part), "{partial:#}");
    }
}

/// The compiler's own guard, no author at all: the ticket is not in the file yet, or it is.
#[tokio::test]
async fn a_lookup_whose_record_is_not_there_yet_is_ready() {
    let intent = "Look up ticket T-4471 in ./data/tickets.json and write a short summary of it to ./out/summary.md";
    for (id, guarded) in [("T-1", true), ("T-4471", false)] {
        let tickets =
            format!(r#"[{{"id":"{id}","subject":"printer"}},{{"id":"T-2","subject":"badge"}}]"#);
        let world = World::new(&[("data/tickets.json", &tickets)]);
        let request = CompileRequest::create(intent)
            .answer("model", r#""mock/echo""#)
            .answer("const.ticket_id_field", r#""id""#);
        let cognition: Cognition<'_, Author> = Cognition {
            provider: None,
            seat: None,
        };
        let out = compile_with_cognition_rehearsed(&request, cognition, Some(&world.room()))
            .await
            .unwrap();
        assert_eq!(
            out.status,
            CompileStatus::Ready,
            "{id}: {:#?}",
            out.diagnostics
        );
        let candidate = out.candidate.as_deref().unwrap();
        assert!(candidate.contains("nika:assert"), "{candidate}");
        let partial = reports(&out).pop().unwrap()["partial"].clone();
        let rehearsed = partial["rehearsed"].as_array().unwrap();
        assert!(!rehearsed.is_empty(), "{partial:#}");
        let stopped = "task lookup_admit was stopped by its own guard: ";
        assert_eq!(
            partial.to_string().contains(stopped),
            guarded,
            "{partial:#}"
        );
    }
}
