// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A task whose recovery awaits a later task holds its dependents (spec 03
//! §admit: a task is admitted once every edge producer settled). The
//! dependent of a parked task used to reach the gate in its own wave with
//! no record for that producer and settle cancelled, while the recovery
//! succeeded afterwards. Here the recover target sits three hops deep
//! (`base` → `mid` → `source`), so it settles in a LATER wave than the
//! dependent's, which is the shape the older await tests never built.

use std::collections::{BTreeMap, BTreeSet};
use std::num::NonZeroUsize;

use nika_kernel::process::{ShellCommand, ShellError, ShellResult};
use nika_kernel::tool_executor::ToolResult;
use nika_kernel_mock::{
    MockClock, MockProvider, MockShell, MockToolDefinitionProvider, MockToolExecutor,
};
use nika_providers::{ProviderRegistry, ProvidersConfig};
use nika_verb_agent::AgentVerb;
use nika_verb_exec::ExecVerb;
use nika_verb_invoke::InvokeVerb;

use super::frame_at;
use crate::*;

/// The recover target three hops deep, the failing task, and a chain of
/// two dependents of it. Waves: {risky, base} · {mid, sink} · {source, tail}.
const HELD: &str = r#"
nika: recover-hold-dependent
permits: { exec: true }
tasks:
  risky:
    exec: { shell: "exit 1" }
    on_error:
      recover: ${{ tasks.source.output }}
  base:
    exec: { command: ["echo", "base"] }
  mid:
    with: { v: "${{ tasks.base.output }}" }
    exec: { command: ["mid", "${{ with.v }}"] }
  source:
    with: { v: "${{ tasks.mid.output }}" }
    exec: { command: ["source", "${{ with.v }}"] }
  sink:
    with: { v: "${{ tasks.risky.output }}" }
    exec: { command: ["use", "${{ with.v }}"] }
  tail:
    with: { v: "${{ tasks.sink.output }}" }
    exec: { command: ["finish", "${{ with.v }}"] }
outputs:
  sink: ${{ tasks.sink.output }}
  tail: ${{ tasks.tail.output }}
"#;

/// A shell that records every call and, once a named program runs, cancels
/// the run as the operator would: the boundary after that wave sees it.
#[derive(Clone)]
struct Shell {
    mock: MockShell,
    stop_at: Option<(&'static str, CancelCtx)>,
}

impl ShellRunDyn for Shell {
    async fn run(&self, command: ShellCommand) -> Result<ShellResult, ShellError> {
        if let Some((program, cancel)) = &self.stop_at
            && command.program == *program
        {
            cancel.cancel();
        }
        self.mock.run(command).await
    }
}

/// What one run is given beside its workflow.
struct Rig {
    shell: MockShell,
    tools: MockToolExecutor,
    cap: Option<usize>,
    stop_at: Option<&'static str>,
    pause: bool,
}

impl Rig {
    fn new(shell: MockShell) -> Self {
        Self {
            shell,
            tools: MockToolExecutor::new(),
            cap: None,
            stop_at: None,
            pause: false,
        }
    }
}

/// The parse → check → run chain over mock seams, with the operator's stop
/// and the prompt pause available.
async fn run_rig(yaml: &str, rig: Rig) -> (RunOutcome, Vec<Event>) {
    let wf = nika_schema::parse(
        yaml,
        nika_schema::FileId::new(0),
        nika_schema::ParseMode::Strict,
    )
    .expect("fixture parses");
    let report = nika_check::check(&wf);
    assert!(report.is_clean(), "fixture passes the ladder: {report:?}");
    let cancel = CancelCtx::new();
    let shell = Shell {
        mock: rig.shell,
        stop_at: rig.stop_at.map(|program| (program, cancel.clone())),
    };
    let registry = Arc::new(ProviderRegistry::without_http(ProvidersConfig::default()));
    let invoke = Arc::new(InvokeVerb::new(Arc::new(rig.tools)));
    let runtime = Runtime::new(
        ExecVerb::new(Arc::new(shell)),
        Arc::clone(&invoke),
        nika_verb_infer::InferVerb::new(registry, "mock/echo"),
        AgentVerb::new(
            Arc::new(MockProvider::new("mock")),
            invoke,
            Arc::new(MockToolDefinitionProvider::new()),
            "mock/echo",
        ),
        MockClock::new(),
        RuntimeConfig::new(rig.cap.and_then(NonZeroUsize::new), 0),
    )
    .with_cancel(cancel)
    .with_prompt_pause(rig.pause);
    let mut stamper = DeterministicStamper::new();
    let mut sink = VecSink::new();
    let outcome = tokio::time::timeout(
        std::time::Duration::from_secs(20),
        runtime.run(&wf, &report, &mut stamper, &mut sink),
    )
    .await
    .expect("the run ends: no wait lasts forever")
    .expect("clean run");
    (outcome, sink.into_events())
}

fn is_task(event: &Event, task: &str) -> bool {
    event
        .fields
        .iter()
        .any(|f| matches!(&f.value, FieldValue::String(s) if f.key == "task" && s == task))
}

fn text<'e>(event: &'e Event, key: &str) -> Option<&'e str> {
    event.fields.iter().find_map(|f| match &f.value {
        FieldValue::String(s) if f.key == key => Some(s.as_str()),
        _ => None,
    })
}

/// Every terminal frame of `task`, in stream order.
fn terminals(events: &[Event], task: &str) -> Vec<EventKind> {
    const TERMINAL: [EventKind; 4] = [
        EventKind::TaskCompleted,
        EventKind::TaskFailed,
        EventKind::TaskCancelled,
        EventKind::TaskSkipped,
    ];
    events
        .iter()
        .filter(|e| TERMINAL.contains(&e.kind) && is_task(e, task))
        .map(|e| e.kind)
        .collect()
}

/// The `TaskCancelled` frame of `task`: its note and the producer it names.
fn cancelled(events: &[Event], task: &str) -> (String, Option<String>) {
    let frame = &events[frame_at(events, EventKind::TaskCancelled, task)];
    (
        text(frame, "note").unwrap_or_default().to_owned(),
        text(frame, "blocked_by").map(str::to_owned),
    )
}

/// The program and arguments of every shell call, in call order.
fn calls(shell: &MockShell) -> Vec<Vec<String>> {
    shell
        .executed_commands()
        .into_iter()
        .map(|c| std::iter::once(c.program).chain(c.args).collect())
        .collect()
}

/// The repro: the dependent runs once the recovery settled, with the
/// recovered value, and its own dependent after it. Nothing is cancelled,
/// the outputs carry real values, and the stream is the same for any cap.
#[tokio::test]
async fn a_dependent_of_a_parked_task_runs_with_the_recovered_value() {
    let mut streams: Vec<Vec<Event>> = Vec::new();
    for cap in [Some(1), Some(2), None] {
        let shell = MockShell::new()
            .enqueue_fail(1, "boom")
            .enqueue_ok("base\n")
            .enqueue_ok("mid\n")
            .enqueue_ok("42\n")
            .enqueue_ok("used\n")
            .enqueue_ok("tailed\n");
        let mut rig = Rig::new(shell.clone());
        rig.cap = cap;
        let (outcome, events) = run_rig(HELD, rig).await;

        assert!(outcome.ok, "the recovery repaired the run (cap {cap:?})");
        let record = |id: &str| &outcome.records[id];
        assert_eq!(record("risky").status, TaskStatus::Success);
        assert_eq!(record("risky").cause, TerminalCause::Recovered);
        assert_eq!(record("risky").output, Value::String("42".into()));
        for id in ["base", "mid", "source", "sink", "tail"] {
            assert_eq!(
                record(id).status,
                TaskStatus::Success,
                "`{id}` (cap {cap:?})"
            );
            assert_eq!(
                record(id).cause,
                TerminalCause::Normal,
                "`{id}` (cap {cap:?})"
            );
        }
        assert_eq!(outcome.outputs["sink"], Value::String("used".into()));
        assert_eq!(outcome.outputs["tail"], Value::String("tailed".into()));
        let calls = calls(&shell);
        assert_eq!(
            calls[4..],
            [
                vec!["use".to_owned(), "42".to_owned()],
                vec!["finish".to_owned(), "used".to_owned()]
            ],
            "the dependent received the recovered value (cap {cap:?}): {calls:?}"
        );
        assert!(
            !events.iter().any(|e| e.kind == EventKind::TaskCancelled),
            "no task is cancelled (cap {cap:?})"
        );
        for id in ["risky", "base", "mid", "source", "sink", "tail"] {
            assert_eq!(
                terminals(&events, id),
                [EventKind::TaskCompleted],
                "one terminal frame for `{id}` (cap {cap:?})"
            );
        }
        let order = [
            frame_at(&events, EventKind::TaskCompleted, "source"),
            frame_at(&events, EventKind::TaskRecovered, "risky"),
            frame_at(&events, EventKind::TaskCompleted, "risky"),
            frame_at(&events, EventKind::TaskStarted, "sink"),
            frame_at(&events, EventKind::TaskCompleted, "sink"),
            frame_at(&events, EventKind::TaskStarted, "tail"),
            frame_at(&events, EventKind::TaskCompleted, "tail"),
        ];
        assert!(
            order.windows(2).all(|w| w[0] < w[1]),
            "source settles, the recovery settles, then the dependents run: {order:?}"
        );
        let settlement = outcome.settlement.tasks.expect("the tally");
        assert_eq!(
            (settlement.total, settlement.ok, settlement.recovered),
            (6, 6, 1)
        );
        streams.push(events);
    }
    assert!(
        streams.windows(2).all(|w| w[0] == w[1]),
        "the cap never leaks into the stream (ordered-settlement law)"
    );
}

/// A recovery that fails once its target settled fails the task, and its
/// dependents are cancelled AFTER that failure, naming it: the gate judges
/// the final state, never the missing record of a task still waiting.
#[tokio::test]
async fn a_dependent_of_a_failed_recovery_is_cancelled_after_it_settles() {
    let yaml = HELD.replace("tasks.source.output }}", "tasks.source.output.missing }}");
    let shell = MockShell::new()
        .enqueue_fail(1, "boom")
        .enqueue_ok("base\n")
        .enqueue_ok("mid\n")
        .enqueue_ok("42\n");
    let (outcome, events) = run_rig(&yaml, Rig::new(shell.clone())).await;

    assert!(!outcome.ok, "the recovery failed, so the task failed");
    assert_eq!(outcome.records["risky"].status, TaskStatus::Failure);
    let code = &outcome.records["risky"].error.as_ref().expect("error").code;
    assert!(code.starts_with("NIKA-VAR-"), "the render failure: {code}");
    for (id, producer) in [("sink", "risky"), ("tail", "sink")] {
        assert_eq!(outcome.records[id].status, TaskStatus::Cancelled, "`{id}`");
        assert_eq!(outcome.records[id].cause, TerminalCause::Upstream, "`{id}`");
        assert_eq!(terminals(&events, id), [EventKind::TaskCancelled], "`{id}`");
        let (note, blocked_by) = cancelled(&events, id);
        assert_eq!(note, "gate: an edge did not admit", "`{id}`");
        assert_eq!(blocked_by.as_deref(), Some(producer), "`{id}`");
    }
    assert_eq!(terminals(&events, "risky"), [EventKind::TaskFailed]);
    let failed = frame_at(&events, EventKind::TaskFailed, "risky");
    let sink = frame_at(&events, EventKind::TaskCancelled, "sink");
    let tail = frame_at(&events, EventKind::TaskCancelled, "tail");
    assert!(
        frame_at(&events, EventKind::TaskCompleted, "source") < failed && failed < sink,
        "the dependent is judged after the recovery settled"
    );
    assert!(sink < tail, "the cascade follows the graph");
    assert_eq!(calls(&shell).len(), 4, "neither dependent ran");
}

/// `after:` entries on a task whose recovery awaits a later task are judged
/// on its FINAL state: it recovered, so `success` and `terminal` run and
/// `failure` is cancelled, after the recovery settled.
#[tokio::test]
async fn after_edges_on_a_parked_task_judge_its_final_state() {
    let yaml = r#"
nika: recover-hold-after
permits: { exec: true }
tasks:
  risky:
    exec: { shell: "exit 1" }
    on_error:
      recover: ${{ tasks.source.output }}
  base:
    exec: { command: ["echo", "base"] }
  mid:
    after: { base: success }
    exec: { command: ["mid"] }
  source:
    after: { mid: success }
    exec: { command: ["source"] }
  on_ok:
    after: { risky: success }
    exec: { command: ["ok"] }
  on_fail:
    after: { risky: failure }
    exec: { command: ["fail"] }
  on_any:
    after: { risky: terminal }
    exec: { command: ["any"] }
"#;
    for cap in [Some(1), None] {
        let shell = MockShell::new()
            .enqueue_fail(1, "boom")
            .enqueue_ok("base\n")
            .enqueue_ok("mid\n")
            .enqueue_ok("42\n")
            .enqueue_ok("ok\n")
            .enqueue_ok("any\n");
        let mut rig = Rig::new(shell.clone());
        rig.cap = cap;
        let (outcome, events) = run_rig(yaml, rig).await;

        assert!(outcome.ok, "cap {cap:?}");
        assert_eq!(outcome.records["risky"].cause, TerminalCause::Recovered);
        assert_eq!(outcome.records["on_ok"].status, TaskStatus::Success);
        assert_eq!(outcome.records["on_any"].status, TaskStatus::Success);
        assert_eq!(outcome.records["on_fail"].status, TaskStatus::Cancelled);
        let (note, blocked_by) = cancelled(&events, "on_fail");
        assert_eq!(note, "gate: an edge did not admit");
        assert_eq!(blocked_by.as_deref(), Some("risky"));
        let settled = frame_at(&events, EventKind::TaskCompleted, "risky");
        assert!(settled < frame_at(&events, EventKind::TaskStarted, "on_ok"));
        assert!(settled < frame_at(&events, EventKind::TaskCancelled, "on_fail"));
        assert!(settled < frame_at(&events, EventKind::TaskStarted, "on_any"));
        let programs: Vec<String> = calls(&shell).into_iter().map(|c| c[0].clone()).collect();
        assert_eq!(programs[4..], ["ok", "any"], "cap {cap:?}");
    }
}

/// Two parked producers, one of them parked on the other (a chain), and a
/// fan-out downstream: the dependent waits for BOTH recoveries, the
/// fan-out (one task, held as a whole) waits for the dependent, and each
/// runs with the recovered values.
#[tokio::test]
async fn a_dependent_waits_for_every_parked_producer() {
    let yaml = r#"
nika: recover-hold-several
permits: { exec: true }
tasks:
  r1:
    exec: { shell: "exit 1" }
    on_error:
      recover: ${{ tasks.r2.output }}
  r2:
    exec: { shell: "exit 2" }
    on_error:
      recover: ${{ tasks.source.output }}
  base:
    exec: { command: ["echo", "base"] }
  mid:
    after: { base: success }
    exec: { command: ["mid"] }
  source:
    after: { mid: success }
    exec: { command: ["source"] }
  both:
    with: { a: "${{ tasks.r1.output }}", b: "${{ tasks.r2.output }}" }
    exec: { command: ["both", "${{ with.a }}", "${{ with.b }}"] }
  fan:
    with: { v: "${{ tasks.both.output }}" }
    for_each: { items: ["i", "j"] }
    exec: { command: ["each", "${{ item }}", "${{ with.v }}"] }
"#;
    for cap in [Some(1), None] {
        let shell = MockShell::new()
            .enqueue_fail(1, "r1 boom")
            .enqueue_fail(2, "r2 boom")
            .enqueue_ok("base\n")
            .enqueue_ok("mid\n")
            .enqueue_ok("42\n")
            .enqueue_ok("joined\n")
            .enqueue_ok("each\n")
            .enqueue_ok("each\n");
        let mut rig = Rig::new(shell.clone());
        rig.cap = cap;
        let (outcome, events) = run_rig(yaml, rig).await;

        assert!(outcome.ok, "cap {cap:?}");
        for id in ["r1", "r2"] {
            assert_eq!(
                outcome.records[id].cause,
                TerminalCause::Recovered,
                "`{id}`"
            );
            assert_eq!(
                outcome.records[id].output,
                Value::String("42".into()),
                "`{id}`"
            );
        }
        assert_eq!(outcome.records["both"].status, TaskStatus::Success);
        assert_eq!(outcome.records["fan"].status, TaskStatus::Success);
        assert_eq!(
            outcome.records["fan"].output,
            serde_json::json!(["each", "each"])
        );
        let calls = calls(&shell);
        assert!(
            calls.contains(&vec!["both".into(), "42".into(), "42".into()]),
            "the dependent read both recovered values (cap {cap:?}): {calls:?}"
        );
        let each: Vec<&Vec<String>> = calls.iter().filter(|c| c[0] == "each").collect();
        assert_eq!(each.len(), 2, "every item ran (cap {cap:?})");
        assert!(each.iter().all(|c| c[2] == "joined"), "{each:?}");
        let order = [
            frame_at(&events, EventKind::TaskCompleted, "r2"),
            frame_at(&events, EventKind::TaskCompleted, "r1"),
            frame_at(&events, EventKind::TaskStarted, "both"),
            frame_at(&events, EventKind::TaskCompleted, "both"),
            frame_at(&events, EventKind::TaskStarted, "fan"),
        ];
        assert!(
            order.windows(2).all(|w| w[0] < w[1]),
            "cap {cap:?}: {order:?}"
        );
        assert!(!events.iter().any(|e| e.kind == EventKind::TaskCancelled));
    }
}

/// A fold over a group with a member whose recovery awaits a later task
/// waits for that recovery too (a fold is one fan-in edge per member): it
/// folds the recovered record, not a missing one.
#[tokio::test]
async fn a_fold_over_a_parked_member_waits_for_its_recovery() {
    let yaml = r#"
nika: recover-hold-fold
permits: { exec: true }
tasks:
  risky:
    group: legs
    exec: { shell: "exit 1" }
    on_error:
      recover: ${{ tasks.source.output }}
  calm:
    group: legs
    exec: { command: ["echo", "calm"] }
  base:
    exec: { command: ["echo", "base"] }
  mid:
    after: { base: success }
    exec: { command: ["mid"] }
  source:
    after: { mid: success }
    exec: { command: ["source"] }
  fold:
    with: { legs: "${{ group.legs }}" }
    exec: { command: ["fold", "${{ with.legs }}"] }
"#;
    let shell = MockShell::new()
        .enqueue_fail(1, "boom")
        .enqueue_ok("calm\n")
        .enqueue_ok("base\n")
        .enqueue_ok("mid\n")
        .enqueue_ok("42\n")
        .enqueue_ok("folded\n");
    let (outcome, events) = run_rig(yaml, Rig::new(shell.clone())).await;

    assert!(outcome.ok, "the fold ran over both members");
    assert_eq!(outcome.records["fold"].status, TaskStatus::Success);
    let calls = calls(&shell);
    let fold = calls.last().expect("the fold ran");
    assert_eq!(fold[0], "fold");
    let legs: Value = serde_json::from_str(&fold[1]).expect("the fold renders as JSON");
    let ids: Vec<&str> = legs
        .as_array()
        .expect("one array of member records")
        .iter()
        .filter_map(|m| m["id"].as_str())
        .collect();
    assert_eq!(ids, ["risky", "calm"], "declaration order");
    assert_eq!(legs[0]["status"], "success");
    assert_eq!(legs[0]["output"], "42", "the recovered value");
    assert!(
        frame_at(&events, EventKind::TaskCompleted, "risky")
            < frame_at(&events, EventKind::TaskStarted, "fold")
    );
}

/// A cycle through waiting tasks (`f` awaits `x`, `x` needs `g`, `g` awaits
/// `y`, `y` needs `f`) cannot progress: the run resolves the recoveries by
/// the workflow-end rule (a recover target that never ran is unresolved),
/// then judges the waiting tasks. It ends, and every task gets exactly one
/// terminal frame.
#[tokio::test]
async fn a_hold_inside_a_recovery_cycle_still_settles_every_task() {
    let yaml = r#"
nika: recover-hold-cycle
permits: { exec: true }
tasks:
  f:
    exec: { shell: "exit 1" }
    on_error:
      recover: ${{ tasks.x.output }}
  g:
    exec: { shell: "exit 2" }
    on_error:
      recover: ${{ tasks.y.output }}
  x:
    with: { v: "${{ tasks.g.output }}" }
    exec: { command: ["x", "${{ with.v }}"] }
  y:
    with: { v: "${{ tasks.f.output }}" }
    exec: { command: ["y", "${{ with.v }}"] }
"#;
    let shell = MockShell::new()
        .enqueue_fail(1, "f boom")
        .enqueue_fail(2, "g boom");
    let (outcome, events) = run_rig(yaml, Rig::new(shell.clone())).await;

    assert!(!outcome.ok, "neither recovery had a value to recover with");
    for id in ["f", "g"] {
        assert_eq!(outcome.records[id].status, TaskStatus::Failure, "`{id}`");
        let code = &outcome.records[id].error.as_ref().expect("error").code;
        assert_eq!(code, "NIKA-VAR-001", "`{id}`: the target never ran");
        assert_eq!(terminals(&events, id), [EventKind::TaskFailed], "`{id}`");
    }
    for (id, producer) in [("x", "g"), ("y", "f")] {
        assert_eq!(outcome.records[id].status, TaskStatus::Cancelled, "`{id}`");
        assert_eq!(terminals(&events, id), [EventKind::TaskCancelled], "`{id}`");
        assert_eq!(
            cancelled(&events, id).1.as_deref(),
            Some(producer),
            "`{id}`"
        );
    }
    assert_eq!(calls(&shell).len(), 2, "only the two failing tasks ran");
}

/// A stall resolves only the recoveries on its cycle. `a` and `b` recover
/// from each other (a cycle no settle breaks), `z` waits on `a`, and `h`
/// recovers from `z`: `h` is not on the cycle, it only waits behind it.
/// The cycle resolves by the workflow-end rule, `z` then runs, and `h`
/// recovers with `z`'s real output once `z` settled.
#[tokio::test]
async fn a_stall_resolves_only_the_recoveries_on_its_cycle() {
    let yaml = r#"
nika: recover-hold-stall-scope
permits: { exec: true }
tasks:
  a:
    exec: { shell: "exit 1" }
    on_error:
      recover: ${{ tasks.b.status }}
  b:
    exec: { shell: "exit 2" }
    on_error:
      recover: ${{ tasks.a.status }}
  z:
    after: { a: success }
    exec: { command: ["echo", "z"] }
  h:
    exec: { shell: "exit 3" }
    on_error:
      recover: ${{ tasks.z.output }}
"#;
    for cap in [Some(1), None] {
        let shell = MockShell::new()
            .enqueue_fail(1, "a boom")
            .enqueue_fail(2, "b boom")
            .enqueue_fail(3, "h boom")
            .enqueue_ok("z\n");
        let mut rig = Rig::new(shell);
        rig.cap = cap;
        let (outcome, events) = run_rig(yaml, rig).await;

        assert!(
            outcome.ok,
            "every recovery had a value (cap {cap:?}): h = {:?} {:?} {:?}",
            outcome.records["h"].status, outcome.records["h"].cause, outcome.records["h"].error,
        );
        for id in ["a", "b"] {
            assert_eq!(
                outcome.records[id].cause,
                TerminalCause::Recovered,
                "`{id}`"
            );
            assert_eq!(
                outcome.records[id].output,
                Value::String("failure".into()),
                "`{id}` reads the other's pre-recovery failure (the cycle rule)"
            );
        }
        assert_eq!(outcome.records["z"].status, TaskStatus::Success);
        assert_eq!(outcome.records["h"].cause, TerminalCause::Recovered);
        assert_eq!(
            outcome.records["h"].output,
            Value::String("z".into()),
            "`h` awaited `z` and recovered with its output (cap {cap:?})"
        );
        for id in ["a", "b", "z", "h"] {
            assert_eq!(terminals(&events, id), [EventKind::TaskCompleted], "`{id}`");
        }
        let order = [
            frame_at(&events, EventKind::TaskCompleted, "a"),
            frame_at(&events, EventKind::TaskStarted, "z"),
            frame_at(&events, EventKind::TaskCompleted, "z"),
            frame_at(&events, EventKind::TaskStarted, "h"),
            frame_at(&events, EventKind::TaskRecovered, "h"),
        ];
        assert!(
            order.windows(2).all(|w| w[0] < w[1]),
            "cap {cap:?}: {order:?}"
        );
    }
}

/// A recovery that awaits a member of a cycle is not on the cycle: once
/// the stall forced `a` and `b`, `h` resolves with `a`'s RECOVERED record
/// (not its pre-recovery failure), and `z`, held behind `h`, then runs.
#[tokio::test]
async fn a_recovery_behind_a_cycle_reads_the_cycle_s_recovered_value() {
    let yaml = r#"
nika: recover-hold-stall-behind
permits: { exec: true }
tasks:
  a:
    exec: { shell: "exit 1" }
    on_error:
      recover: ${{ tasks.b.status }}
  b:
    exec: { shell: "exit 2" }
    on_error:
      recover: ${{ tasks.a.status }}
  h:
    exec: { shell: "exit 3" }
    on_error:
      recover: ${{ tasks.a.output }}
  z:
    after: { h: success }
    exec: { command: ["echo", "z"] }
"#;
    let shell = MockShell::new()
        .enqueue_fail(1, "a boom")
        .enqueue_fail(2, "b boom")
        .enqueue_fail(3, "h boom")
        .enqueue_ok("z\n");
    let (outcome, events) = run_rig(yaml, Rig::new(shell)).await;

    assert!(outcome.ok, "every recovery had a value");
    assert_eq!(outcome.records["h"].cause, TerminalCause::Recovered);
    assert_eq!(
        outcome.records["h"].output,
        Value::String("failure".into()),
        "`h` read `a` once recovered"
    );
    assert_eq!(outcome.records["z"].status, TaskStatus::Success);
    for id in ["a", "b", "h", "z"] {
        assert_eq!(terminals(&events, id), [EventKind::TaskCompleted], "`{id}`");
    }
    assert!(
        frame_at(&events, EventKind::TaskCompleted, "h")
            < frame_at(&events, EventKind::TaskStarted, "z")
    );
}

/// The same reader with NOTHING held behind it: the end of the run applies
/// the stall's rule (force the cycle, then drain the rest), so `h` reads
/// `a` as recovered here too, whether or not a task waits behind `h`.
#[tokio::test]
async fn a_recovery_behind_a_cycle_reads_the_same_value_with_no_hold() {
    let yaml = r#"
nika: recover-hold-end-behind
permits: { exec: true }
tasks:
  a:
    exec: { shell: "exit 1" }
    on_error:
      recover: ${{ tasks.b.status }}
  b:
    exec: { shell: "exit 2" }
    on_error:
      recover: ${{ tasks.a.status }}
  h:
    exec: { shell: "exit 3" }
    on_error:
      recover: ${{ tasks.a.output }}
"#;
    for cap in [Some(1), None] {
        let shell = MockShell::new()
            .enqueue_fail(1, "a boom")
            .enqueue_fail(2, "b boom")
            .enqueue_fail(3, "h boom");
        let mut rig = Rig::new(shell);
        rig.cap = cap;
        let (outcome, events) = run_rig(yaml, rig).await;

        assert!(outcome.ok, "every recovery had a value (cap {cap:?})");
        for id in ["a", "b"] {
            assert_eq!(
                outcome.records[id].output,
                Value::String("failure".into()),
                "`{id}` still reads the other's pre-recovery failure"
            );
        }
        assert_eq!(outcome.records["h"].cause, TerminalCause::Recovered);
        assert_eq!(
            outcome.records["h"].output,
            Value::String("failure".into()),
            "`h` read `a` once recovered (cap {cap:?})"
        );
        for id in ["a", "b", "h"] {
            assert_eq!(terminals(&events, id), [EventKind::TaskCompleted], "`{id}`");
        }
        assert!(
            frame_at(&events, EventKind::TaskCompleted, "a")
                < frame_at(&events, EventKind::TaskStarted, "h"),
            "`h` settles after the cycle it reads (cap {cap:?})"
        );
    }
}

/// A loop is forced only once everything it reads outside itself has
/// settled. `a` and `b` read each other, and `a` also reads `q`, which
/// reads `c` from a second loop (`c` and `d`) and does not depend on `a`.
/// The second loop goes first (it reads nothing outside itself), `q` then
/// drains with `c` recovered, and only then is the first loop forced:
/// `a` reads `b` as failed (they read each other) and `q` as it ended.
#[tokio::test]
async fn a_loop_is_forced_after_the_recoveries_it_reads_outside_it() {
    let yaml = r#"
nika: recover-hold-two-loops
permits: { exec: true }
tasks:
  a:
    exec: { shell: "exit 1" }
    on_error:
      recover: "${{ tasks.b.status }}/${{ tasks.q.status }}"
  b:
    exec: { shell: "exit 2" }
    on_error:
      recover: ${{ tasks.a.status }}
  q:
    exec: { shell: "exit 3" }
    on_error:
      recover: ${{ tasks.c.status }}
  c:
    exec: { shell: "exit 4" }
    on_error:
      recover: ${{ tasks.d.status }}
  d:
    exec: { shell: "exit 5" }
    on_error:
      recover: ${{ tasks.c.status }}
"#;
    let shell = MockShell::new()
        .enqueue_fail(1, "a boom")
        .enqueue_fail(2, "b boom")
        .enqueue_fail(3, "q boom")
        .enqueue_fail(4, "c boom")
        .enqueue_fail(5, "d boom");
    let (outcome, events) = run_rig(yaml, Rig::new(shell)).await;

    let read = |id: &str| {
        (
            outcome.records[id].cause,
            outcome.records[id].output.clone(),
        )
    };
    let recovered = |text: &str| (TerminalCause::Recovered, Value::String(text.into()));
    assert!(
        outcome.ok,
        "a = {:?} {:?}",
        read("a"),
        outcome.records["a"].error
    );
    assert_eq!(
        read("a"),
        recovered("failure/success"),
        "`a` read `q` as it ended"
    );
    for id in ["b", "c", "d"] {
        assert_eq!(
            read(id),
            recovered("failure"),
            "`{id}` reads its pair as failed"
        );
    }
    assert_eq!(read("q"), recovered("success"), "`q` read `c` recovered");
    for id in ["a", "b", "q", "c", "d"] {
        assert_eq!(terminals(&events, id), [EventKind::TaskCompleted], "`{id}`");
    }
    let done = |id: &str| frame_at(&events, EventKind::TaskCompleted, id);
    let started = |id: &str| frame_at(&events, EventKind::TaskStarted, id);
    let order = [done("c"), done("d"), started("q"), done("q"), started("a")];
    assert!(order.windows(2).all(|w| w[0] < w[1]), "{order:?}");
    assert!(done("a") < started("b"), "task-id order within a round");
}

/// Two loops that read nothing of each other are both sinks: they are
/// forced in the same round, in task-id order, each member reading its
/// pair as failed, as they always were.
#[tokio::test]
async fn disjoint_loops_are_forced_together_as_before() {
    let yaml = r#"
nika: recover-hold-disjoint-loops
permits: { exec: true }
tasks:
  a:
    exec: { shell: "exit 1" }
    on_error:
      recover: ${{ tasks.b.status }}
  b:
    exec: { shell: "exit 2" }
    on_error:
      recover: ${{ tasks.a.status }}
  c:
    exec: { shell: "exit 3" }
    on_error:
      recover: ${{ tasks.d.status }}
  d:
    exec: { shell: "exit 4" }
    on_error:
      recover: ${{ tasks.c.status }}
"#;
    for cap in [Some(1), None] {
        let shell = MockShell::new()
            .enqueue_fail(1, "a boom")
            .enqueue_fail(2, "b boom")
            .enqueue_fail(3, "c boom")
            .enqueue_fail(4, "d boom");
        let mut rig = Rig::new(shell);
        rig.cap = cap;
        let (outcome, events) = run_rig(yaml, rig).await;

        assert!(outcome.ok, "cap {cap:?}");
        for id in ["a", "b", "c", "d"] {
            assert_eq!(
                outcome.records[id].cause,
                TerminalCause::Recovered,
                "`{id}`"
            );
            assert_eq!(
                outcome.records[id].output,
                Value::String("failure".into()),
                "`{id}` (cap {cap:?})"
            );
        }
        let order = ["a", "b", "c", "d"].map(|id| frame_at(&events, EventKind::TaskCompleted, id));
        assert!(
            order.windows(2).all(|w| w[0] < w[1]),
            "cap {cap:?}: {order:?}"
        );
    }
}

/// At the operator's stop every pending recovery is forced at once, as it
/// always was: `h`, which reads `a` from outside the loop, reads it as
/// failed here (the rounds of the end of a run do not apply).
#[tokio::test]
async fn an_operator_stop_forces_every_pending_recovery_at_once() {
    let yaml = r#"
nika: recover-hold-stop-forces-all
permits: { exec: true }
tasks:
  a:
    exec: { shell: "exit 1" }
    on_error:
      recover: ${{ tasks.b.status }}
  b:
    exec: { shell: "exit 2" }
    on_error:
      recover: ${{ tasks.a.status }}
  h:
    exec: { shell: "exit 3" }
    on_error:
      recover: ${{ tasks.a.status }}
  s:
    exec: { command: ["stopper"] }
"#;
    let shell = MockShell::new()
        .enqueue_fail(1, "a boom")
        .enqueue_fail(2, "b boom")
        .enqueue_fail(3, "h boom")
        .enqueue_ok("stopped\n");
    let mut rig = Rig::new(shell);
    rig.cap = Some(1);
    rig.stop_at = Some("stopper");
    let (outcome, events) = run_rig(yaml, rig).await;

    assert_eq!(
        outcome.settlement.state,
        nika_event::settlement::RunState::Cancelled
    );
    for id in ["a", "b", "h"] {
        assert_eq!(
            outcome.records[id].cause,
            TerminalCause::Recovered,
            "`{id}`"
        );
        assert_eq!(
            outcome.records[id].output,
            Value::String("failure".into()),
            "`{id}` reads its target as failed at the stop"
        );
        assert_eq!(terminals(&events, id), [EventKind::TaskCompleted], "`{id}`");
    }
}

/// A loop through a held task forces the fewest recoveries: `f` reads
/// `x`, `x` needs `g`, and `g` reads `f`. Only `g` reads a recovery (`f`,
/// as failed, as recoveries that read each other do); `f` reads a task
/// that has not run. Forcing `g` alone lets `x` run, and `f` then
/// recovers with `x`'s real output.
#[tokio::test]
async fn a_loop_through_a_held_task_forces_the_recovery_that_reads_a_recovery() {
    let yaml = r#"
nika: recover-hold-fewest
permits: { exec: true }
tasks:
  f:
    exec: { shell: "exit 1" }
    on_error:
      recover: ${{ tasks.x.output }}
  g:
    exec: { shell: "exit 2" }
    on_error:
      recover: ${{ tasks.f.status }}
  x:
    with: { v: "${{ tasks.g.output }}" }
    exec: { command: ["x", "${{ with.v }}"] }
"#;
    for cap in [Some(1), None] {
        let shell = MockShell::new()
            .enqueue_fail(1, "f boom")
            .enqueue_fail(2, "g boom")
            .enqueue_ok("xv\n");
        let mut rig = Rig::new(shell.clone());
        rig.cap = cap;
        let (outcome, events) = run_rig(yaml, rig).await;

        assert!(
            outcome.ok,
            "cap {cap:?}: f = {:?} {:?}",
            outcome.records["f"].status, outcome.records["f"].error
        );
        let read = |id: &str| {
            (
                outcome.records[id].cause,
                outcome.records[id].output.clone(),
            )
        };
        let recovered = |text: &str| (TerminalCause::Recovered, Value::String(text.into()));
        assert_eq!(read("g"), recovered("failure"), "`g` reads `f` as failed");
        assert_eq!(
            read("x"),
            (TerminalCause::Normal, Value::String("xv".into()))
        );
        assert_eq!(read("f"), recovered("xv"), "`f` recovers with `x`'s output");
        assert_eq!(
            calls(&shell)[2],
            vec!["x".to_owned(), "failure".to_owned()],
            "`x` ran on `g`'s recovered value"
        );
        for id in ["f", "g", "x"] {
            assert_eq!(terminals(&events, id), [EventKind::TaskCompleted], "`{id}`");
        }
        let order = [
            frame_at(&events, EventKind::TaskCompleted, "g"),
            frame_at(&events, EventKind::TaskStarted, "x"),
            frame_at(&events, EventKind::TaskCompleted, "x"),
            frame_at(&events, EventKind::TaskStarted, "f"),
        ];
        assert!(
            order.windows(2).all(|w| w[0] < w[1]),
            "cap {cap:?}: {order:?}"
        );
    }
}

/// The work of one forced round is linear. A loop `a`↔`b` with a chain of
/// 5000 recoveries behind it (`t1` reads `a`, each `t<k>` reads the one
/// before) has one sink, `a` and `b`, found in exactly V+E steps (a node
/// entered or an edge followed), where a search per node would take
/// about N²/2.
#[test]
fn a_round_finds_the_sink_loop_in_linear_steps() {
    const CHAIN: usize = 5000;
    let names: Vec<String> = (1..=CHAIN).map(|k| format!("t{k}")).collect();
    let mut next: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    next.insert("a", vec!["b"]);
    next.insert("b", vec!["a"]);
    for (k, name) in names.iter().enumerate() {
        let before = if k == 0 { "a" } else { names[k - 1].as_str() };
        next.insert(name.as_str(), vec![before]);
    }
    let edges: usize = next.values().map(Vec::len).sum();
    let (sinks, steps) = crate::recover::hold::sink_loops(&next);

    assert_eq!(sinks.keys().copied().collect::<Vec<_>>(), ["a", "b"]);
    assert_eq!(sinks["a"], sinks["b"], "one loop");
    assert_eq!(steps, next.len() + edges, "each node and edge once");
    assert_eq!(steps, 2 * (CHAIN + 2));
}

/// The search is iterative: a single loop of 100 000 waits (deeper than a
/// recursive search's stack could follow) is found whole, still in V+E
/// steps.
#[test]
fn a_very_long_loop_is_found_without_recursion() {
    const LENGTH: usize = 100_000;
    let names: Vec<String> = (0..LENGTH).map(|k| format!("c{k:06}")).collect();
    let next: BTreeMap<&str, Vec<&str>> = names
        .iter()
        .enumerate()
        .map(|(k, name)| (name.as_str(), vec![names[(k + 1) % LENGTH].as_str()]))
        .collect();
    let (sinks, steps) = crate::recover::hold::sink_loops(&next);

    assert_eq!(sinks.len(), LENGTH, "every node is on the loop");
    assert_eq!(
        sinks.values().collect::<BTreeSet<_>>().len(),
        1,
        "a single loop"
    );
    assert_eq!(steps, 2 * LENGTH);
}

/// The empty-pass fallback of the admission: no held task is free and no
/// park is left, so the pass releases every held task (in the order they
/// were held) and the gate cancels them, rather than loop. A CHECKED
/// workflow cannot get there (each held task would wait on another held
/// one: a precedence cycle, NIKA-DAG-004), so the state is built by hand
/// over an unchecked cyclic workflow.
#[test]
fn an_empty_pass_with_nothing_free_releases_every_held_task() {
    let yaml = r#"
nika: recover-hold-fallback
tasks:
  p:
    after: { q: success }
    exec: { command: ["p"] }
  q:
    after: { p: success }
    exec: { command: ["q"] }
"#;
    let wf = nika_schema::parse(
        yaml,
        nika_schema::FileId::new(0),
        nika_schema::ParseMode::Strict,
    )
    .expect("fixture parses");
    let mut parked = crate::recover::ParkedRecoveries::new();
    parked.held = vec![1, 0];
    assert!(!parked.stalled(&wf), "no park is left: not a stall");
    assert_eq!(parked.admit(&[], &wf), [1, 0], "every held task, in order");
    assert!(!parked.holds(), "nothing stays held");
}

/// The operator's stop while a dependent waits: at the boundary the
/// recovery resolves against what ran (its target never did: it fails),
/// then every unstarted task, the waiting one included, is cancelled by
/// the operator. One terminal frame each, the waiting one after the
/// failure it waited on.
#[tokio::test]
async fn an_operator_stop_cancels_a_waiting_task_once() {
    let shell = MockShell::new()
        .enqueue_fail(1, "boom")
        .enqueue_ok("base\n")
        .enqueue_ok("mid\n");
    let mut rig = Rig::new(shell.clone());
    rig.stop_at = Some("mid");
    let (outcome, events) = run_rig(HELD, rig).await;

    assert!(!outcome.ok);
    assert_eq!(
        outcome.settlement.state,
        nika_event::settlement::RunState::Cancelled
    );
    assert_eq!(outcome.records["risky"].status, TaskStatus::Failure);
    assert_eq!(terminals(&events, "risky"), [EventKind::TaskFailed]);
    for id in ["sink", "source", "tail"] {
        assert_eq!(outcome.records[id].status, TaskStatus::Cancelled, "`{id}`");
        assert_eq!(outcome.records[id].cause, TerminalCause::Operator, "`{id}`");
        assert_eq!(terminals(&events, id), [EventKind::TaskCancelled], "`{id}`");
        assert_eq!(
            cancelled(&events, id).0,
            "cancelled by the operator",
            "`{id}`"
        );
    }
    assert!(
        frame_at(&events, EventKind::TaskFailed, "risky")
            < frame_at(&events, EventKind::TaskCancelled, "sink")
    );
    assert_eq!(calls(&shell).len(), 3, "nothing ran after the stop");
}

/// A pause while a recovery waits: the recovery journals what it ran before
/// the pause frame, and the pause frame names it in its `parked` rows with
/// its error, attempts and hashes, never its rendered `with:`. It has no
/// terminal frame and no record in that leg. The dependent that waits on it
/// has not happened yet: it gets no frame and no record, and runs on
/// `--resume`; the siblings that ran keep theirs.
#[tokio::test]
async fn a_pause_journals_a_waiting_recovery_and_leaves_its_dependent_unemitted() {
    let yaml = r#"
nika: recover-hold-pause
permits: { exec: true, tools: ["nika:prompt"] }
tasks:
  risky:
    exec: { shell: "exit 1" }
    on_error:
      recover: ${{ tasks.source.output }}
  base:
    exec: { command: ["echo", "base"] }
  mid:
    after: { base: success }
    exec: { command: ["mid"] }
  source:
    after: { mid: success }
    exec: { command: ["source"] }
  sink:
    with: { v: "${{ tasks.risky.output }}" }
    exec: { command: ["use", "${{ with.v }}"] }
  ask:
    after: { base: success }
    invoke: { tool: "nika:prompt", args: { mode: "confirm", message: "go?" } }
"#;
    let shell = MockShell::new()
        .enqueue_fail(1, "boom")
        .enqueue_ok("base\n")
        .enqueue_ok("mid\n");
    let mut blocked = ToolResult::error("ask", "non-interactive and no `default:`");
    blocked.error_meta = Some(nika_kernel::tool_executor::ToolErrorMeta::new(
        Some("NIKA-BUILTIN-PROMPT-001".to_owned()),
        false,
    ));
    let mut rig = Rig::new(shell.clone());
    rig.tools = MockToolExecutor::new().enqueue_ok(blocked);
    rig.pause = true;
    let (outcome, events) = run_rig(yaml, rig).await;

    assert_eq!(
        outcome.paused.as_ref().map(|p| p.task.as_str()),
        Some("ask")
    );
    assert_eq!(
        events
            .iter()
            .filter(|e| e.kind == EventKind::WorkflowPaused)
            .count(),
        1
    );
    for id in ["base", "mid"] {
        assert_eq!(terminals(&events, id), [EventKind::TaskCompleted], "`{id}`");
    }
    for id in ["risky", "sink", "source", "ask"] {
        assert!(
            terminals(&events, id).is_empty(),
            "`{id}` has no terminal frame"
        );
        assert!(
            !outcome.records.contains_key(id),
            "`{id}` has no record yet"
        );
    }
    let paused_at = (events.iter())
        .position(|e| e.kind == EventKind::WorkflowPaused)
        .expect("the pause frame");
    assert!(
        frame_at(&events, EventKind::TaskStarted, "risky") < paused_at,
        "the waiting recovery journals its start before the pause"
    );
    // A task scheduled in a wave but never started has not happened: no start, no terminal.
    for id in ["sink", "source"] {
        let named: Vec<EventKind> = (events.iter())
            .filter(|e| e.str_field("task") == Some(id) && e.kind != EventKind::TaskScheduled)
            .map(|e| e.kind)
            .collect();
        assert!(named.is_empty(), "`{id}` has not happened: {named:?}");
    }
    let parked = events[paused_at]
        .str_field("parked")
        .expect("the parked rows");
    let rows: serde_json::Value = serde_json::from_str(parked).expect("one JSON text");
    let rows = rows.as_array().expect("an array");
    assert_eq!(rows.len(), 1, "one row per waiting recovery");
    let row = &rows[0];
    assert_eq!(row["task"], "risky");
    assert!(
        row["code"]
            .as_str()
            .is_some_and(|code| code.starts_with("NIKA-"))
    );
    assert_eq!(row["attempts"], 1);
    assert_eq!(row["transient"], false);
    for key in ["def_hash", "def_hash_core", "input_hash"] {
        assert!(row[key].as_str().is_some_and(|h| h.len() == 64), "`{key}`");
    }
    assert!(row.get("with").is_none(), "never the rendered `with:`");
    assert!(
        row.get("cost_usd").is_none(),
        "an unpriced task states no spend"
    );
}
