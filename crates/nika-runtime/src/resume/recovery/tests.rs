// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! `recover_identity`: two legs that render `recover:` over the same values
//! give the same identity, whatever the clocks and whether a task the render
//! reads ran, was served or was evaluated again. A changed value changes it,
//! and a render that carries a secret has none.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use nika_schema::raw::RawWorkflow;
use nika_types::timestamp::Timestamp;

use super::*;
use crate::record::TaskErrorRecord;

/// `src` runs, `skipped` and `repaired` settle through their `on_error`, and
/// `risky` recovers by reading them.
const WORKFLOW: &str = "nika: t\npermits: { exec: true }\ntasks:\n  src:\n    exec: { command: [\"echo\", \"v\"] }\n  skipped:\n    exec: { command: [\"boom\"] }\n    on_error: { skip: true }\n  repaired:\n    exec: { command: [\"boom\"] }\n    on_error: { recover: \"fallback\" }\n  risky:\n    exec: { command: [\"boom\"] }\n    on_error: { recover: \"${{ tasks.src.output }}\" }\n";

fn workflow() -> RawWorkflow {
    nika_schema::parse(
        WORKFLOW,
        nika_schema::FileId::new(0),
        nika_schema::ParseMode::Strict,
    )
    .expect("fixture parses")
}

fn boom() -> TaskErrorRecord {
    TaskErrorRecord::new("NIKA-EXEC-001", "boom", false)
}

/// `record` as a task that ran at `at` (ms) for 5 ms.
fn clocked(mut record: TaskRecord, at: u64) -> TaskRecord {
    record.started_at = Some(Timestamp::from_unix_ms(at));
    record.ended_at = Some(Timestamp::from_unix_ms(at + 5));
    record.duration_ms = Some(5);
    record
}

/// A first-attempt success that ran at `at` with `output`.
fn ran(output: Value, at: u64) -> TaskRecord {
    let mut record = TaskRecord::unran(TaskStatus::Success, TerminalCause::Normal);
    record.attempts = Some(1);
    record.output = output;
    clocked(record, at)
}

/// A success an `on_error` repaired, as its live settle leaves it: its
/// error is the one it was recovered from.
fn repaired(output: Value, at: u64) -> TaskRecord {
    let mut record = TaskRecord::unran(TaskStatus::Success, TerminalCause::Recovered);
    record.attempts = Some(2);
    record.output = output;
    record.error = Some(boom());
    record.recovered_from = Some(boom());
    clocked(record, at)
}

/// The record a resume serves `output` as, its frame stamped at `at`.
fn served(output: Value, at: u64) -> TaskRecord {
    let trusted = nika_cap::Integrity::trusted();
    let mut record = crate::settle::served_record(output, BTreeMap::new(), &trusted);
    record.ended_at = Some(Timestamp::from_unix_ms(at));
    record
}

/// The identity of `template` over `records`, with `secrets` resolved.
fn identity_with(
    template: &Value,
    records: &BTreeMap<String, TaskRecord>,
    secrets: &BTreeMap<String, Value>,
) -> Option<String> {
    let wf = workflow();
    let (inputs, consts) = (BTreeMap::new(), BTreeMap::new());
    let with = BTreeMap::new();
    let scope = Scope::workflow_with_value_authorities(records, &inputs, &consts, secrets)
        .with_task_context(Some(&with), None, None, None);
    recover_identity(template, &scope, &wf.tasks)
}

fn identity(template: &Value, records: &BTreeMap<String, TaskRecord>) -> Option<String> {
    identity_with(template, records, &BTreeMap::new())
}

/// The value `template` renders to over `records` as they are.
fn live(template: &Value, records: &BTreeMap<String, TaskRecord>) -> Value {
    let (inputs, consts, secrets) = (BTreeMap::new(), BTreeMap::new(), BTreeMap::new());
    let scope = Scope::workflow_with_value_authorities(records, &inputs, &consts, &secrets);
    expr::render_json(template, &scope).expect("renders")
}

fn records(pairs: [(&str, TaskRecord); 3]) -> BTreeMap<String, TaskRecord> {
    pairs.map(|(id, record)| (id.to_owned(), record)).into()
}

/// A `recover:` that reads every field of the three records, clocks and
/// errors included.
fn reads_everything() -> Value {
    json!({
        "src": "${{ tasks.src }}",
        "skipped": "${{ tasks.skipped }}",
        "repaired": "${{ tasks.repaired }}",
    })
}

#[test]
fn equal_across_two_legs_when_nothing_it_reads_changed() {
    let template = reads_everything();
    let first = records([
        ("src", ran(json!("v"), 10)),
        ("skipped", repaired(json!([null, "b"]), 20)),
        ("repaired", repaired(json!("fallback"), 30)),
    ]);
    let second = records([
        ("src", ran(json!("v"), 1_000)),
        ("skipped", repaired(json!([null, "b"]), 2_000)),
        ("repaired", repaired(json!("fallback"), 3_000)),
    ]);
    assert_ne!(
        live(&template, &first),
        live(&template, &second),
        "the clocks differ between the legs"
    );
    let one = identity(&template, &first).expect("an identity");
    assert_eq!(one.len(), 64, "blake3 hex");
    assert_eq!(identity(&template, &second), Some(one));
}

#[test]
fn differs_when_a_referent_output_changed() {
    let template = json!("${{ tasks.src.output }}");
    let before = records([
        ("src", ran(json!("v"), 10)),
        ("skipped", ran(json!(null), 20)),
        ("repaired", ran(json!(null), 30)),
    ]);
    let mut after = before.clone();
    after.insert("src".to_owned(), ran(json!("w"), 10));
    let (one, other) = (identity(&template, &before), identity(&template, &after));
    assert!(one.is_some() && other.is_some());
    assert_ne!(one, other, "the value it reads changed");
    assert_eq!(
        one,
        super::super::jcs_blake3(&json!("v")),
        "the digest of the render"
    );
}

/// The second leg serves `src` and `skipped` (recovered by a skip) from the
/// journal and evaluates `repaired` again: their live records differ from
/// the first leg's in `cause`, `error` and clocks, and the identity does not.
#[test]
fn equal_when_a_referent_was_served_in_the_second_leg() {
    let template = reads_everything();
    let first = records([
        ("src", ran(json!("v"), 10)),
        ("skipped", repaired(json!([null, "b"]), 20)),
        ("repaired", repaired(json!("fallback"), 30)),
    ]);
    let second = records([
        ("src", served(json!("v"), 500)),
        ("skipped", served(json!([null, "b"]), 600)),
        ("repaired", repaired(json!("fallback"), 700)),
    ]);
    let (before, after) = (live(&template, &first), live(&template, &second));
    assert_ne!(before["skipped"]["cause"], after["skipped"]["cause"]);
    assert_ne!(before["skipped"]["error"], after["skipped"]["error"]);
    assert_ne!(before["src"]["started_at"], after["src"]["started_at"]);
    let one = identity(&template, &first).expect("an identity");
    assert_eq!(identity(&template, &second), Some(one));
}

/// What the identity reads: a success served by a resume reads `normal`
/// with no error, a success recovered by `recover:` reads `recovered` with
/// its original error, and neither reads a clock.
#[test]
fn the_projection_reads_each_record_as_a_resume_rebuilds_it() {
    let wf = workflow();
    let first = records([
        ("src", ran(json!("v"), 10)),
        ("skipped", repaired(json!([null, "b"]), 20)),
        ("repaired", repaired(json!("fallback"), 30)),
    ]);
    let read = projection(&first, &wf.tasks, None);
    let skipped = &read["skipped"];
    assert_eq!(skipped.status, TaskStatus::Success);
    assert_eq!(
        skipped.cause,
        TerminalCause::Normal,
        "served as a plain success"
    );
    assert!(skipped.error.is_none() && skipped.recovered_from.is_none());
    let again = &read["repaired"];
    assert_eq!(again.cause, TerminalCause::Recovered, "evaluated again");
    assert_eq!(again.error, Some(boom()));
    for record in read.values() {
        assert!(record.started_at.is_none() && record.ended_at.is_none());
        assert!(record.duration_ms.is_none());
    }
    let mut failed = TaskRecord::unran(TaskStatus::Failure, TerminalCause::VerbError);
    failed.attempts = Some(1);
    failed.error = Some(boom());
    let kept = rebuilt(&clocked(failed, 40), false);
    assert_eq!(
        (kept.status, kept.cause, kept.error),
        (TaskStatus::Failure, TerminalCause::VerbError, Some(boom())),
        "a failure reads as it settled"
    );
}

/// The projection holds the records the render names, or every record when
/// the render may read any.
#[test]
fn the_projection_holds_the_records_the_render_names() {
    let ids = |template: Value| read_ids(&template).map(|ids| ids.into_iter().collect::<Vec<_>>());
    assert_eq!(ids(json!("fallback")), Some(Vec::new()));
    assert_eq!(
        ids(json!(["${{ tasks.b.output.x }}", {"k": "${{ tasks.a.status }}"}])),
        Some(vec!["a".to_owned(), "b".to_owned()])
    );
    assert_eq!(ids(json!("${{ tasks }}")), None, "the whole namespace");
    let wf = workflow();
    let all = records([
        ("src", ran(json!("v"), 10)),
        ("skipped", ran(json!(null), 20)),
        ("repaired", ran(json!(null), 30)),
    ]);
    let named = BTreeSet::from(["src".to_owned()]);
    let read = projection(&all, &wf.tasks, Some(&named));
    assert_eq!(read.keys().collect::<Vec<_>>(), ["src"]);
    assert_eq!(projection(&all, &wf.tasks, None).len(), 3);
}

#[test]
fn absent_when_a_secret_is_in_the_render() {
    let template = json!({"got": "${{ tasks.src.output }}"});
    let secrets = BTreeMap::from([("token".to_owned(), json!("hunter2-hunter2"))]);
    let leaked = records([
        ("src", ran(json!("the key is hunter2-hunter2"), 10)),
        ("skipped", ran(json!(null), 20)),
        ("repaired", ran(json!(null), 30)),
    ]);
    assert_eq!(identity_with(&template, &leaked, &secrets), None);
    let mut clean = leaked.clone();
    clean.insert("src".to_owned(), ran(json!("no key here"), 10));
    assert!(identity_with(&template, &clean, &secrets).is_some());
}

/// The canonical text escapes a quote; the scan still finds the secret in
/// the value as written.
#[test]
fn absent_when_a_secret_hides_behind_an_escape() {
    let template = json!("${{ tasks.src.output }}");
    let secrets = BTreeMap::from([("token".to_owned(), json!("pa\"ss\"word"))]);
    let leaked = records([
        ("src", ran(json!("pa\"ss\"word"), 10)),
        ("skipped", ran(json!(null), 20)),
        ("repaired", ran(json!(null), 30)),
    ]);
    let text = super::super::jcs_text(&json!("pa\"ss\"word")).expect("canonical text");
    assert!(
        !text.contains("pa\"ss\"word"),
        "the canonical text escapes it"
    );
    assert_eq!(identity_with(&template, &leaked, &secrets), None);
}

#[test]
fn absent_when_the_render_fails() {
    let template = json!("${{ tasks.ghost.output }}");
    let present = records([
        ("src", ran(json!("v"), 10)),
        ("skipped", ran(json!(null), 20)),
        ("repaired", ran(json!(null), 30)),
    ]);
    assert_eq!(identity(&template, &present), None);
}

#[test]
fn a_fan_out_identity_pairs_its_recovered_rows_in_index_order() {
    let (a, b) = (Some("a".repeat(64)), Some("b".repeat(64)));
    let ordered = fan_out_identity(&[(0, a.clone()), (2, b.clone())]).expect("an identity");
    assert_eq!(ordered.len(), 64, "blake3 hex");
    assert_eq!(
        fan_out_identity(&[(2, b.clone()), (0, a.clone())]),
        Some(ordered.clone()),
        "index order, whatever the order the rows arrive in"
    );
    assert_ne!(
        fan_out_identity(&[(1, a.clone()), (2, b.clone())]),
        Some(ordered.clone())
    );
    assert_ne!(
        fan_out_identity(&[(0, b.clone()), (2, a.clone())]),
        Some(ordered)
    );
    assert_eq!(
        fan_out_identity(&[(0, a), (2, None)]),
        None,
        "a row without one"
    );
    assert_eq!(fan_out_identity(&[]), None, "no recovered row");
    assert_eq!(fan_out_identity(&[(0, b)]).map(|hex| hex.len()), Some(64));
}

/// A real run journals the identity on the recovered `task_completed`, as
/// the digest of the value `recover:` gave, whether the recovery rendered at
/// once or waited for its referent on the settle spine; a task that ran
/// without a recovery journals none.
mod journaled {
    use std::sync::Arc;

    use nika_event::{Event, EventKind};
    use nika_kernel_mock::{
        MockClock, MockProvider, MockShell, MockToolDefinitionProvider, MockToolExecutor,
    };
    use nika_providers::{ProviderRegistry, ProvidersConfig};
    use nika_verb_agent::AgentVerb;
    use nika_verb_exec::ExecVerb;
    use nika_verb_infer::InferVerb;
    use nika_verb_invoke::InvokeVerb;
    use serde_json::json;

    use crate::resume::fields;
    use crate::{DeterministicStamper, Runtime, RuntimeConfig, VecSink};

    async fn run(yaml: &str, shell: MockShell) -> Vec<Event> {
        let (outcome, events) = run_with(yaml, shell, None).await;
        assert!(outcome.ok, "the recovery repaired the run");
        events
    }

    /// Run `yaml` over `shell`, resuming `plan` when there is one.
    async fn run_with(
        yaml: &str,
        shell: MockShell,
        plan: Option<crate::resume::ResumePlan>,
    ) -> (crate::RunOutcome, Vec<Event>) {
        let wf = nika_schema::parse(
            yaml,
            nika_schema::FileId::new(0),
            nika_schema::ParseMode::Strict,
        )
        .expect("fixture parses");
        let report = nika_check::check(&wf);
        assert!(report.is_clean(), "fixture passes the ladder: {report:?}");
        let registry = Arc::new(ProviderRegistry::without_http(ProvidersConfig::default()));
        let invoke = Arc::new(InvokeVerb::new(Arc::new(MockToolExecutor::new())));
        let mut runtime = Runtime::new(
            ExecVerb::new(Arc::new(shell)),
            Arc::clone(&invoke),
            InferVerb::new(registry, "mock/echo"),
            AgentVerb::new(
                Arc::new(MockProvider::new("mock")),
                invoke,
                Arc::new(MockToolDefinitionProvider::new()),
                "mock/echo",
            ),
            MockClock::new(),
            RuntimeConfig::default(),
        );
        if let Some(plan) = plan {
            runtime = runtime.with_resume_plan(plan);
        }
        let mut stamper = DeterministicStamper::new();
        let mut sink = VecSink::new();
        let outcome = runtime
            .run(&wf, &report, &mut stamper, &mut sink)
            .await
            .expect("clean run");
        (outcome, sink.into_events())
    }

    fn completed<'e>(events: &'e [Event], task: &str) -> &'e Event {
        (events.iter())
            .find(|e| e.kind == EventKind::TaskCompleted && e.str_field("task") == Some(task))
            .expect("a task_completed frame")
    }

    /// `risky` recovers with what `src` printed, after it or in its wave.
    fn workflow(after: bool) -> String {
        let risky = format!(
            "  risky:\n{}    exec: {{ command: [\"boom\"] }}\n    on_error: {{ recover: \"${{{{ tasks.src.output }}}}\" }}\n",
            if after {
                "    after:\n      src: success\n"
            } else {
                ""
            }
        );
        let src = "  src:\n    exec: { command: [\"echo\", \"v\"] }\n";
        let tasks = if after {
            format!("{src}{risky}")
        } else {
            format!("{risky}{src}")
        };
        format!("nika: t\npermits: {{ exec: true }}\ntasks:\n{tasks}")
    }

    #[tokio::test]
    async fn a_recovered_completion_journals_its_identity_beside_its_core() {
        let expected = crate::resume::jcs_blake3(&json!("v"));
        assert!(expected.is_some());
        // At once: `src` settled in the wave before.
        let shell = MockShell::new().enqueue_ok("v\n").enqueue_fail(1, "boom");
        let at_once = run(&workflow(true), shell).await;
        // On the spine: `risky` fails first in the wave and waits for `src`.
        let shell = MockShell::new().enqueue_fail(1, "boom").enqueue_ok("v\n");
        let waited = run(&workflow(false), shell).await;
        for events in [&at_once, &waited] {
            let risky = completed(events, "risky");
            assert_eq!(
                risky.str_field(fields::RECOVER_IDENTITY).map(str::to_owned),
                expected
            );
            let core = risky.str_field(fields::DEF_HASH_CORE).expect("a core");
            assert_eq!(core.len(), 64, "blake3 hex");
            let src = completed(events, "src");
            assert_eq!(src.str_field(fields::RECOVER_IDENTITY), None);
            assert_eq!(src.str_field(fields::DEF_HASH_CORE), None);
            assert!(src.str_field(fields::DEF_HASH).is_some());
        }
    }

    /// A recovered record whose value the journal withholds is never served,
    /// even where both hashes match: the task runs. The same record holding
    /// its value is served as any settled task.
    #[tokio::test]
    async fn a_withheld_recovered_prior_is_never_served() {
        const ONE: &str = "nika: t\npermits: { exec: true }\ntasks:\n  a:\n    exec: { command: [\"echo\", \"one\"] }\n";
        let (first, events) = run_with(ONE, MockShell::new().enqueue_ok("one\n"), None).await;
        assert!(first.ok);
        let a = completed(&events, "a");
        let text = |key: &str| a.str_field(key).expect("a resume field").to_owned();
        let output = serde_json::from_str(&text(fields::OUTPUT)).expect("output parses");
        let prior = crate::resume::PriorSuccess::new(
            text(fields::DEF_HASH),
            text(fields::INPUT_HASH),
            output,
        );
        let mark = crate::resume::PriorRecovery::new(
            crate::record::TaskErrorRecord::new("NIKA-EXEC-001", "boom", false),
            1,
        );
        let plan = |held: bool| {
            let marked = prior
                .clone()
                .with_recovery(Some(mark.clone().with_output_held(held)));
            Some(crate::resume::ResumePlan::from([("a".to_owned(), marked)]))
        };

        let shell = MockShell::new().enqueue_ok("one\n");
        let (withheld, events) = run_with(ONE, shell, plan(false)).await;
        assert!(withheld.ok);
        assert!(withheld.cache_hits.is_empty(), "never served");
        assert!(
            (events.iter())
                .any(|e| e.kind == EventKind::TaskStarted && e.str_field("task") == Some("a")),
            "the task ran"
        );

        let (held, _) = run_with(ONE, MockShell::new(), plan(true)).await;
        assert!(held.ok);
        assert_eq!(
            held.cache_hits,
            vec!["a".to_owned()],
            "served from the journal"
        );
    }
}
