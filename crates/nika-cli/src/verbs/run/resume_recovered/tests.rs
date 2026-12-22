// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Each leg runs a workflow over a scripted shell and scripted prompt
//! results; a resumed leg folds the journal of the leg before it with the
//! real fold. The actions a leg ran are read from the shell it ran on.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use std::collections::BTreeMap;
use std::sync::Arc;

use nika_event::stamp::{DeterministicStamper, Stamper};
use nika_event::{Event, EventKind};
use nika_kernel::tool_executor::{ToolCall, ToolErrorMeta, ToolResult};
use nika_kernel_mock::{
    MockClock, MockProvider, MockShell, MockToolDefinitionProvider, MockToolExecutor,
};
use nika_providers::{ProviderRegistry, ProvidersConfig};
use nika_runtime::{RunOutcome, Runtime, RuntimeConfig, TaskStatus, TerminalCause, VecSink};
use nika_types::id::{EventId, ExecutionId};
use nika_types::resource::{KeyValue, Value as FieldValue};
use nika_types::timestamp::Timestamp;
use nika_verb_agent::AgentVerb;
use nika_verb_exec::ExecVerb;
use nika_verb_infer::InferVerb;
use nika_verb_invoke::InvokeVerb;
use serde_json::{Value, json};

/// `risky` fails and recovers with what `src` read; `send` writes that
/// value once `ask` is answered.
const PRIVATE: &str = r#"
nika: recovered-private
permits: { exec: true, tools: ["nika:prompt"] }
tasks:
  src:
    exec: { command: ["cat", "private.txt"] }
  risky:
    after: { src: success }
    exec: { command: ["boom"] }
    on_error:
      recover: ${{ tasks.src.output }}
  ask:
    after: { risky: success }
    invoke: { tool: "nika:prompt", args: { mode: "confirm", message: "send?" } }
  send:
    after: { ask: success }
    with: { value: "${{ tasks.risky.output }}", approved: "${{ tasks.ask.output }}" }
    when: "${{ with.approved == true }}"
    exec: { command: ["send", "${{ with.value }}"] }
"#;

/// The read of `src` in [`PRIVATE`], and the edit that drops it.
const READ: &str = r#"["cat", "private.txt"]"#;
const PUBLIC: &str = r#"["echo", "public"]"#;

/// The `recover:` of [`PRIVATE`], and a constant one.
const RECOVER_READ: &str = "recover: ${{ tasks.src.output }}";
const RECOVER_CONSTANT: &str = "recover: \"fallback\"";

/// Each leg its own identities and clock, each stream deterministic.
struct LegStamper {
    inner: DeterministicStamper,
    leg: u128,
}

impl Stamper for LegStamper {
    fn next(&mut self) -> (EventId, Timestamp) {
        let (id, at) = self.inner.next();
        let offset = i64::try_from(self.leg).expect("fixture leg") * 60_000_000_000;
        (
            EventId::new(uuid::Uuid::from_u128((self.leg << 64) + id.uuid.as_u128())),
            Timestamp::from_unix_ns(offset + at.unix_ns),
        )
    }
}

/// What one leg did.
struct Leg {
    outcome: RunOutcome,
    events: Vec<Event>,
    /// Every command its shell ran, the program first.
    commands: Vec<Vec<String>>,
    /// Every tool call it made.
    calls: Vec<ToolCall>,
}

impl Leg {
    /// How many commands of `program` the leg ran.
    fn ran(&self, program: &str) -> usize {
        let named = |command: &&Vec<String>| command.first().map(String::as_str) == Some(program);
        self.commands.iter().filter(named).count()
    }

    /// The arguments of the one command of `program` the leg ran.
    fn args(&self, program: &str) -> &[String] {
        let mut found = (self.commands.iter())
            .filter(|command| command.first().map(String::as_str) == Some(program));
        let command = found.next().expect("the command ran");
        assert!(found.next().is_none(), "`{program}` ran once");
        &command[1..]
    }

    /// The frames of `kind` for `task`.
    fn frames(&self, kind: EventKind, task: &str) -> Vec<&Event> {
        (self.events.iter())
            .filter(|event| event.kind == kind && event.str_field("task") == Some(task))
            .collect()
    }

    /// The one frame of `kind` for `task`.
    fn frame(&self, kind: EventKind, task: &str) -> &Event {
        let frames = self.frames(kind, task);
        assert_eq!(frames.len(), 1, "one {kind:?} frame for `{task}`");
        frames[0]
    }
}

/// A prompt `task` cannot ask: the leg pauses there, unless its `on_error`
/// recovers it.
fn blocked(task: &str) -> ToolResult {
    let mut blocked = ToolResult::error(task, "non-interactive and no default");
    blocked.error_meta = Some(ToolErrorMeta::new(
        Some("NIKA-BUILTIN-PROMPT-001".to_owned()),
        false,
    ));
    blocked
}

/// The answer a resumed leg binds to its gate: `true`.
fn yes(task: &str) -> ToolResult {
    ToolResult::success(task, "true").with_structured(json!(true))
}

/// Run `source` over `shell` and `prompts` as leg `number`, resumed from
/// `prior` with each gate of `answers` answered `true`.
async fn leg(
    source: &str,
    shell: MockShell,
    prompts: Vec<ToolResult>,
    number: u128,
    prior: Option<&[Event]>,
    answers: &[&str],
) -> Leg {
    leg_with(source, shell, prompts, number, prior, answers, None).await
}

/// [`leg`] under the compatibility `compat` declares, when it declares one.
async fn leg_with(
    source: &str,
    shell: MockShell,
    prompts: Vec<ToolResult>,
    number: u128,
    prior: Option<&[Event]>,
    answers: &[&str],
    compat: Option<&str>,
) -> Leg {
    let wf = nika_schema::parse(
        source,
        nika_schema::FileId::new(0),
        nika_schema::ParseMode::Strict,
    )
    .expect("fixture parses");
    let report = nika_check::check(&wf);
    assert!(report.is_clean(), "fixture checks: {report:?}");
    let tools = (prompts.into_iter()).fold(MockToolExecutor::new(), MockToolExecutor::enqueue_ok);
    let tools = Arc::new(tools);
    let invoke = Arc::new(InvokeVerb::new(Arc::clone(&tools)));
    let registry = Arc::new(ProviderRegistry::without_http(ProvidersConfig::default()));
    let mut runtime = Runtime::new(
        ExecVerb::new(Arc::new(shell.clone())),
        Arc::clone(&invoke),
        InferVerb::new(registry, "mock/echo"),
        AgentVerb::new(
            Arc::new(MockProvider::new("mock")),
            invoke,
            Arc::new(MockToolDefinitionProvider::new()),
            "mock/echo",
        ),
        MockClock::new(),
        RuntimeConfig::default().with_approval_operator("fixture".to_owned()),
    )
    .with_prompt_pause(true);
    if let Some(prior) = prior {
        let fold = nika_dap::resume::fold_plan(prior);
        let answers: BTreeMap<String, Value> = (answers.iter())
            .map(|task| ((*task).to_owned(), json!(true)))
            .collect();
        runtime = runtime
            .with_resume_plan(fold.plan)
            .with_paused_approval(fold.paused)
            .with_prompt_answers(answers)
            .with_resumed_from(nika_dap::resume::trace_run_id(prior))
            .with_resume_compat(compat.map(str::to_owned));
    }
    let mut stamp = LegStamper {
        inner: DeterministicStamper::new(),
        leg: number,
    };
    let mut sink = VecSink::new();
    let outcome = runtime
        .run(&wf, &report, &mut stamp, &mut sink)
        .await
        .expect("run settles");
    // Every frame names the leg's execution, as the journal a later leg folds.
    let execution = ExecutionId::new(uuid::Uuid::from_u128(0xE0 + number));
    let events = (sink.events().iter().cloned())
        .map(|event| event.with_execution(execution))
        .collect();
    let commands = (shell.executed_commands().into_iter())
        .map(|command| {
            std::iter::once(command.program)
                .chain(command.args)
                .collect()
        })
        .collect();
    Leg {
        outcome,
        events,
        commands,
        calls: tools.captured_calls(),
    }
}

/// Whether `event` says its recovery was evaluated again.
fn reevaluated(event: &Event) -> bool {
    (event.fields.iter())
        .any(|field| field.key == "reevaluated" && matches!(field.value, FieldValue::Bool(true)))
}

/// Whether no field of `event` is `output`, nor any key at any depth inside
/// a field that holds JSON text.
fn holds_no_output(event: &Event) -> bool {
    (event.fields.iter()).all(|field| {
        field.key != "output"
            && match &field.value {
                FieldValue::String(text) => (serde_json::from_str::<Value>(text).ok())
                    .is_none_or(|value| no_output_key(&value)),
                _ => true,
            }
    })
}

/// Whether no object inside `value` has an `output` key.
fn no_output_key(value: &Value) -> bool {
    match value {
        Value::Object(map) => {
            (map.iter()).all(|(key, inner)| key != "output" && no_output_key(inner))
        }
        Value::Array(items) => items.iter().all(no_output_key),
        _ => true,
    }
}

/// The integer field `key` of `event`.
fn int(event: &Event, key: &str) -> Option<i64> {
    (event.fields.iter()).find_map(|field| match field.value {
        FieldValue::Int(value) if field.key == key => Some(value),
        _ => None,
    })
}

/// The first leg of [`PRIVATE`]: `src` reads the private value, `risky`
/// fails and recovers with it, the run waits at `ask`.
async fn private_first_leg() -> Leg {
    let shell = MockShell::new()
        .enqueue_ok("PRIVATE\n")
        .enqueue_fail(1, "boom");
    let first = leg(PRIVATE, shell, vec![blocked("ask")], 1, None, &[]).await;
    assert!(
        first.outcome.paused.is_some(),
        "the first leg waits at `ask`"
    );
    assert_eq!(first.ran("boom"), 1);
    let risky = &first.outcome.records["risky"];
    assert_eq!(risky.cause, TerminalCause::Recovered);
    first
}

/// The resumed leg of an edit that no longer reads the private value: the
/// recovered task is evaluated again and never brings that value back, and
/// its action never runs again. The answer given while the run waited was given
/// over the old value, so it sends nothing; asked again, the gate decides over
/// the new one.
#[tokio::test]
async fn an_edited_referent_reevaluates_the_recovery() {
    let first = private_first_leg().await;
    let public = PRIVATE.replace(READ, PUBLIC);
    let shell = MockShell::new().enqueue_ok("public\n");
    let prior = Some(first.events.as_slice());
    let refused = leg(&public, shell, vec![], 2, prior, &["ask"]).await;
    let error = refused.outcome.records["ask"].error.as_ref();
    let message = &error.expect("the answer is refused").message;
    assert!(
        message.contains("the output of task `risky` has changed since the question was asked"),
        "{message}"
    );
    assert_eq!(refused.ran("send"), 0);

    let shell = MockShell::new().enqueue_ok("public\n").enqueue_ok("sent\n");
    let second = leg(&public, shell, vec![yes("ask")], 2, prior, &[]).await;

    assert!(second.outcome.ok, "the resumed leg settles");
    assert_eq!(
        second.ran("boom"),
        0,
        "the recovered action never runs again"
    );
    let sent = second.args("send");
    assert!(
        sent.iter().all(|arg| !arg.contains("PRIVATE")),
        "the old value is never written: {sent:?}"
    );
    assert!(sent.iter().any(|arg| arg.contains("public")), "{sent:?}");
    let risky = &second.outcome.records["risky"];
    assert_eq!(risky.status, TaskStatus::Success);
    assert_eq!(risky.cause, TerminalCause::Recovered);
    assert!(second.frames(EventKind::TaskStarted, "risky").is_empty());
    assert!(second.frames(EventKind::TaskCacheHit, "risky").is_empty());
    assert!(reevaluated(second.frame(EventKind::TaskRecovered, "risky")));
    let completed = second.frame(EventKind::TaskCompleted, "risky");
    assert_eq!(int(completed, "duration_ms"), Some(0));
    for key in ["tokens", "cost_usd", "stopped_call"] {
        assert!(
            completed.fields.iter().all(|field| field.key != key),
            "a frame evaluated again carries no `{key}`"
        );
    }
    let before = first.frame(EventKind::TaskCompleted, "risky");
    assert_ne!(
        completed.str_field("recover_identity"),
        before.str_field("recover_identity"),
        "the render read a changed value"
    );
}

/// A recovery that reads a referent's clock and another recovery's error
/// gives the same identity on every leg: the journaled value is served, and
/// the counted effect downstream of it stays at one.
#[tokio::test]
async fn reading_a_clock_or_an_error_keeps_a_counted_effect_at_one() {
    const WORKFLOW: &str = r#"
nika: recovered-reads
permits: { exec: true, tools: ["nika:prompt"] }
tasks:
  base:
    exec: { command: ["echo", "base"] }
  flaky:
    after: { base: success }
    exec: { command: ["flaky"] }
    on_error:
      recover: "fallback"
  risky:
    after: { flaky: success }
    exec: { command: ["boom"] }
    on_error:
      recover: "${{ tasks.base.ended_at }} ${{ tasks.flaky.error.message }}"
  count:
    with: { value: "${{ tasks.risky.output }}" }
    exec: { command: ["count", "${{ with.value }}"] }
  ask:
    after: { count: success }
    invoke: { tool: "nika:prompt", args: { mode: "confirm", message: "go on?" } }
  tail:
    after: { ask: success }
    with: { approved: "${{ tasks.ask.output }}" }
    when: "${{ with.approved == true }}"
    exec: { command: ["echo", "done"] }
"#;
    let shell = MockShell::new()
        .enqueue_ok("base\n")
        .enqueue_fail(1, "flaky failed")
        .enqueue_fail(1, "boom")
        .enqueue_ok("counted\n");
    let first = leg(WORKFLOW, shell, vec![blocked("ask")], 1, None, &[]).await;
    assert!(first.outcome.paused.is_some());
    assert_eq!(first.ran("count"), 1);

    let shell = MockShell::new().enqueue_ok("done\n");
    let second = leg(
        WORKFLOW,
        shell,
        vec![yes("ask")],
        2,
        Some(&first.events),
        &["ask"],
    )
    .await;
    assert!(second.outcome.ok);
    assert_eq!(second.ran("count"), 0, "the counted effect stays at one");
    assert_eq!((second.ran("boom"), second.ran("flaky")), (0, 0));
    assert_eq!(
        second.outcome.records["risky"].output, first.outcome.records["risky"].output,
        "the journaled value is served"
    );
    let base = second.outcome.records["base"].ended_at;
    assert_ne!(
        base, first.outcome.records["base"].ended_at,
        "the clock moved"
    );
    for task in ["flaky", "risky"] {
        assert!(reevaluated(second.frame(EventKind::TaskRecovered, task)));
        let (now, then) = (
            second.frame(EventKind::TaskCompleted, task),
            first.frame(EventKind::TaskCompleted, task),
        );
        assert!(now.str_field("recover_identity").is_some(), "`{task}`");
        assert_eq!(
            now.str_field("recover_identity"),
            then.str_field("recover_identity"),
            "`{task}`"
        );
    }
}

/// With its `on_error` removed, a recovered task is a changed task: it runs
/// again.
#[tokio::test]
async fn a_task_whose_on_error_is_removed_runs_again() {
    const WORKFLOW: &str = r#"
nika: recovered-removed
permits: { exec: true, tools: ["nika:prompt"] }
tasks:
  risky:
    exec: { command: ["boom"] }
    on_error:
      recover: "fallback"
  ask:
    after: { risky: success }
    invoke: { tool: "nika:prompt", args: { mode: "confirm", message: "go on?" } }
"#;
    let first = leg(
        WORKFLOW,
        MockShell::new().enqueue_fail(1, "boom"),
        vec![blocked("ask")],
        1,
        None,
        &[],
    )
    .await;
    assert!(first.outcome.paused.is_some());
    let removed = WORKFLOW.replace("    on_error:\n      recover: \"fallback\"\n", "");
    assert_ne!(removed, WORKFLOW);
    let shell = MockShell::new().enqueue_ok("ran\n");
    let second = leg(
        &removed,
        shell,
        vec![yes("ask")],
        2,
        Some(&first.events),
        &["ask"],
    )
    .await;
    assert!(second.outcome.ok);
    assert_eq!(second.ran("boom"), 1, "the changed task runs again");
    let risky = &second.outcome.records["risky"];
    assert_eq!(risky.cause, TerminalCause::Normal);
    assert!(second.frames(EventKind::TaskRecovered, "risky").is_empty());
    assert_eq!(second.frames(EventKind::TaskStarted, "risky").len(), 1);
}

/// A recovered `nika:prompt` gate holds no approval on resume: evaluated
/// again, it is refused, and nothing behind it starts.
#[tokio::test]
async fn a_recovered_prompt_gate_stays_refused() {
    const WORKFLOW: &str = r#"
nika: recovered-gate
permits: { exec: true, tools: ["nika:prompt"] }
tasks:
  gate:
    invoke: { tool: "nika:prompt", args: { mode: "confirm", message: "deploy?" } }
    on_error:
      recover: true
  deploy:
    after: { gate: success }
    with: { approved: "${{ tasks.gate.output }}" }
    when: "${{ with.approved == true }}"
    exec: { command: ["deploy"] }
  ask:
    after: { deploy: success }
    invoke: { tool: "nika:prompt", args: { mode: "confirm", message: "go on?" } }
"#;
    let first = leg(
        WORKFLOW,
        MockShell::new().enqueue_ok("deployed\n"),
        vec![blocked("gate"), blocked("ask")],
        1,
        None,
        &[],
    )
    .await;
    assert_eq!(
        first.outcome.paused.as_ref().map(|p| p.task.as_str()),
        Some("ask")
    );
    assert_eq!(
        first.outcome.records["gate"].cause,
        TerminalCause::Recovered
    );

    let second = leg(
        WORKFLOW,
        MockShell::new(),
        vec![yes("ask")],
        2,
        Some(&first.events),
        &["ask"],
    )
    .await;
    assert!(!second.outcome.ok);
    let gate = &second.outcome.records["gate"];
    assert_eq!(gate.status, TaskStatus::Failure);
    assert_eq!(gate.error.as_ref().expect("a refusal").code, "NIKA-SEC-010");
    assert!(second.frames(EventKind::TaskStarted, "gate").is_empty());
    assert_eq!(second.ran("deploy"), 0, "nothing behind the gate starts");
    assert!(
        second.calls.is_empty(),
        "no prompt is asked: {:?}",
        second.calls
    );
    assert_eq!(
        second.outcome.records["deploy"].status,
        TaskStatus::Cancelled
    );
}

/// A third leg folds the journal of the second, where the recovery was
/// evaluated again: the mark survives, the action never runs again and the
/// value written once is never written a second time.
#[tokio::test]
async fn a_third_leg_keeps_the_recovered_mark() {
    let twice = format!(
        "{PRIVATE}  again:\n    after: {{ send: success }}\n    invoke: {{ tool: \"nika:prompt\", args: {{ mode: \"confirm\", message: \"finish?\" }} }}\n  done:\n    after: {{ again: success }}\n    with: {{ approved: \"${{{{ tasks.again.output }}}}\" }}\n    when: \"${{{{ with.approved == true }}}}\"\n    exec: {{ command: [\"done\"] }}\n"
    );
    let shell = MockShell::new()
        .enqueue_ok("PRIVATE\n")
        .enqueue_fail(1, "boom");
    let first = leg(&twice, shell, vec![blocked("ask")], 1, None, &[]).await;
    assert!(first.outcome.paused.is_some());

    let shell = MockShell::new().enqueue_ok("sent\n");
    let prompts = vec![yes("ask"), blocked("again")];
    let second = leg(&twice, shell, prompts, 2, Some(&first.events), &["ask"]).await;
    assert_eq!(
        second.outcome.paused.as_ref().map(|p| p.task.as_str()),
        Some("again")
    );
    assert_eq!(second.ran("send"), 1);
    let mark = nika_dap::resume::fold_plan(&second.events).plan["risky"]
        .recovery
        .clone()
        .expect("the second leg journals the mark");
    let recorded = first.outcome.records["risky"].recovered_from.clone();
    assert_eq!(Some(mark.recovered_from), recorded);
    assert_eq!(Some(mark.attempts), first.outcome.records["risky"].attempts);

    let shell = MockShell::new().enqueue_ok("done\n");
    let third = leg(
        &twice,
        shell,
        vec![yes("again")],
        3,
        Some(&second.events),
        &["again"],
    )
    .await;
    assert!(third.outcome.ok);
    assert_eq!(
        (third.ran("boom"), third.ran("send")),
        (0, 0),
        "never twice"
    );
    assert_eq!(third.ran("done"), 1);
    assert!(reevaluated(third.frame(EventKind::TaskRecovered, "risky")));
    assert_eq!(
        third.outcome.records["risky"].output,
        first.outcome.records["risky"].output
    );
    let completed = third.frame(EventKind::TaskCompleted, "risky");
    for key in [
        "def_hash",
        "def_hash_core",
        "input_hash",
        "recover_identity",
    ] {
        assert!(completed.str_field(key).is_some(), "the mark keeps `{key}`");
    }
}

/// A recovered value the journal holds only by its length and digest is
/// never served: the task settles with the value evaluated again, and its
/// action still runs once.
#[tokio::test]
async fn a_withheld_recovered_value_settles_with_the_evaluated_value() {
    const WORKFLOW: &str = r#"
nika: recovered-bytes
permits: { exec: true }
tasks:
  risky:
    exec: { command: ["boom"] }
    on_error:
      recover: { bytes_base64: "AP9oaQ==", len: 4 }
  use:
    with: { len: "${{ tasks.risky.output.len }}" }
    exec: { command: ["use", "${{ with.len }}"] }
"#;
    let shell = MockShell::new()
        .enqueue_fail(1, "boom")
        .enqueue_ok("used\n");
    let first = leg(WORKFLOW, shell, Vec::new(), 1, None, &[]).await;
    assert!(first.outcome.ok);
    let fold = nika_dap::resume::fold_plan(&first.events);
    let mark = fold.plan["risky"].recovery.clone().expect("a mark");
    assert!(
        !mark.output_held,
        "the journal keeps the bytes' measure only"
    );

    let second = leg(
        WORKFLOW,
        MockShell::new(),
        Vec::new(),
        2,
        Some(&first.events),
        &[],
    )
    .await;
    assert!(second.outcome.ok);
    assert_eq!(
        second.ran("boom"),
        0,
        "the action ran once, in the first leg"
    );
    assert_eq!(second.ran("use"), 0, "its dependent is served");
    assert_eq!(
        second.outcome.records["risky"].output,
        json!({"bytes_base64": "AP9oaQ==", "len": 4}),
        "the value evaluated again, whole"
    );
    assert!(reevaluated(second.frame(EventKind::TaskRecovered, "risky")));
}

/// A constant `recover:` is evaluated again too: unchanged, its identity is
/// the journal's and the journaled value is served; changed from a read to
/// a constant, the task settles with the constant and never with the value
/// it read, and its action never runs again.
#[tokio::test]
async fn a_constant_recover_is_served_when_equal_and_settles_when_changed() {
    let constant = PRIVATE.replace(RECOVER_READ, RECOVER_CONSTANT);
    assert_ne!(constant, PRIVATE);
    let shell = MockShell::new()
        .enqueue_ok("PRIVATE\n")
        .enqueue_fail(1, "boom");
    let first = leg(&constant, shell, vec![blocked("ask")], 1, None, &[]).await;
    let shell = MockShell::new().enqueue_ok("sent\n");
    let second = leg(
        &constant,
        shell,
        vec![yes("ask")],
        2,
        Some(&first.events),
        &["ask"],
    )
    .await;
    assert!(second.outcome.ok);
    assert_eq!(second.ran("boom"), 0);
    assert_eq!(second.outcome.records["risky"].output, json!("fallback"));
    let (now, then) = (
        second.frame(EventKind::TaskCompleted, "risky"),
        first.frame(EventKind::TaskCompleted, "risky"),
    );
    assert!(now.str_field("recover_identity").is_some());
    assert_eq!(
        now.str_field("recover_identity"),
        then.str_field("recover_identity"),
        "equal: the journaled value is served"
    );

    // Another value reaches the gated task: its gate asks again.
    let first = private_first_leg().await;
    let shell = MockShell::new().enqueue_ok("sent\n");
    let prior = Some(first.events.as_slice());
    let second = leg(&constant, shell, vec![yes("ask")], 2, prior, &[]).await;
    assert!(second.outcome.ok);
    assert_eq!(
        second.ran("boom"),
        0,
        "an edit of `recover:` alone runs nothing"
    );
    assert_eq!(second.outcome.records["risky"].output, json!("fallback"));
    let sent = second.args("send");
    assert!(sent.iter().all(|arg| !arg.contains("PRIVATE")), "{sent:?}");
    assert!(sent.iter().any(|arg| arg.contains("fallback")), "{sent:?}");
    assert_ne!(
        second
            .frame(EventKind::TaskCompleted, "risky")
            .str_field("recover_identity"),
        first
            .frame(EventKind::TaskCompleted, "risky")
            .str_field("recover_identity"),
        "changed: the task settles with the new value"
    );
}

/// A recovery evaluated again whose render reads a task of its own wave
/// waits for that task as a live recovery does, and takes its label from
/// what it read: an untrusted read gives an untrusted label.
#[tokio::test]
async fn a_referent_in_the_same_wave_gives_an_untrusted_label() {
    const WORKFLOW: &str = r#"
nika: recovered-label
permits: { exec: true, tools: ["nika:jq", "nika:prompt"] }
tasks:
  dl:
    exec: { command: ["echo", "page"] }
  risky:
    invoke: { tool: "nika:jq", args: { expression: ".", input: "authored" } }
    on_error:
      recover: ${{ tasks.dl.output }}
  ask:
    after: { risky: success }
    invoke: { tool: "nika:prompt", args: { mode: "confirm", message: "go on?" } }
"#;
    let label = |leg: &Leg| {
        let completed = leg.frame(EventKind::TaskCompleted, "risky");
        let field = |key: &str| completed.str_field(key).map(str::to_owned);
        (field("integrity"), field("integrity_source"))
    };
    let prompts = vec![
        ToolResult::error("risky", "the tool failed"),
        blocked("ask"),
    ];
    let shell = MockShell::new().enqueue_ok("page\n");
    let first = leg(WORKFLOW, shell, prompts, 1, None, &[]).await;
    assert!(first.outcome.paused.is_some());
    assert_eq!(
        first.outcome.records["risky"].cause,
        TerminalCause::Recovered
    );
    let (marked, source) = label(&first);
    assert!(
        marked.is_some(),
        "a live recovery reads its label from what it read"
    );
    assert_eq!(source.as_deref(), Some("dl"));

    let second = leg(
        WORKFLOW,
        MockShell::new(),
        vec![yes("ask")],
        2,
        Some(&first.events),
        &["ask"],
    )
    .await;
    assert!(second.outcome.ok);
    assert!(reevaluated(second.frame(EventKind::TaskRecovered, "risky")));
    assert_eq!(label(&second), label(&first), "the same label on resume");
    assert!(
        second.calls.iter().all(|call| call.name != "nika:jq"),
        "the action never runs again"
    );
    let at = |kind: EventKind, task: &str| {
        (second.events.iter())
            .position(|event| event.kind == kind && event.str_field("task") == Some(task))
            .expect("a frame")
    };
    assert!(
        at(EventKind::TaskCacheHit, "dl") < at(EventKind::TaskRecovered, "risky"),
        "the recovery settles once the task it read has"
    );
}

/// A recovered fan-out evaluates each recovered row again with its own
/// `item`, `index` and `with:`; the rows its action gave keep their
/// journaled values, and its frame carries the recorded rows.
#[tokio::test]
async fn a_fan_out_evaluates_each_recovered_row_again() {
    const WORKFLOW: &str = r#"
nika: recovered-rows
permits: { exec: true, tools: ["nika:prompt"] }
tasks:
  src:
    exec: { command: ["cat", "private.txt"] }
  fan:
    after: { src: success }
    for_each: { items: ["a", "b", "c"], max_parallel: 1 }
    with: { tag: "${{ item }}-${{ index }}" }
    exec: { command: ["work", "${{ item }}"] }
    on_error:
      recover: "${{ with.tag }}:${{ tasks.src.output }}"
  ask:
    after: { fan: success }
    invoke: { tool: "nika:prompt", args: { mode: "confirm", message: "go on?" } }
"#;
    let shell = MockShell::new()
        .enqueue_ok("PRIVATE\n")
        .enqueue_ok("A\n")
        .enqueue_fail(1, "boom")
        .enqueue_fail(1, "boom");
    let first = leg(WORKFLOW, shell, vec![blocked("ask")], 1, None, &[]).await;
    assert!(first.outcome.paused.is_some());
    assert_eq!(first.ran("work"), 3);
    let before = first.outcome.records["fan"].output.clone();

    let public = WORKFLOW.replace(READ, PUBLIC);
    let shell = MockShell::new().enqueue_ok("public\n");
    let second = leg(
        &public,
        shell,
        vec![yes("ask")],
        2,
        Some(&first.events),
        &["ask"],
    )
    .await;
    assert!(second.outcome.ok);
    assert_eq!(second.ran("work"), 0, "no item runs again");
    let fan = &second.outcome.records["fan"];
    assert_eq!(fan.cause, TerminalCause::Recovered);
    let rows = fan.output.as_array().expect("one value per item");
    assert_eq!(rows.len(), 3);
    assert_eq!(
        rows[0], before[0],
        "the row the action gave is the journal's"
    );
    for (index, tag) in [(1, "b-1:"), (2, "c-2:")] {
        let text = rows[index].as_str().expect("a text");
        assert!(
            text.starts_with(tag),
            "its own item, index and with: {text}"
        );
        assert!(
            text.contains("public") && !text.contains("PRIVATE"),
            "{text}"
        );
    }
    assert!(reevaluated(second.frame(EventKind::TaskRecovered, "fan")));
    let (now, then) = (
        second.frame(EventKind::TaskCompleted, "fan"),
        first.frame(EventKind::TaskCompleted, "fan"),
    );
    let rows_of = |event: &Event| -> Value {
        serde_json::from_str(event.str_field("items").expect("rows")).expect("JSON")
    };
    assert_eq!(rows_of(now), rows_of(then), "the recorded rows");
    assert!(now.str_field("recover_identity").is_some());
    assert_ne!(
        now.str_field("recover_identity"),
        then.str_field("recover_identity")
    );
}

/// A recovered row whose render would wait for a task not settled yet fails
/// at once, as a live iteration does: the task fails with that render's
/// error, and no item runs again.
#[tokio::test]
async fn a_recovered_row_that_would_wait_fails_at_once() {
    const WORKFLOW: &str = r#"
nika: recovered-row-waits
permits: { exec: true }
tasks:
  base:
    exec: { command: ["echo", "base"] }
  src:
    exec: { command: ["echo", "v1"] }
  fan:
    after: { base: success }
    for_each: { items: ["a", "b"], max_parallel: 1 }
    exec: { command: ["work", "${{ item }}"] }
    on_error:
      recover: "${{ tasks.src.output }}-${{ index }}"
"#;
    let shell = MockShell::new()
        .enqueue_ok("base\n")
        .enqueue_ok("v1\n")
        .enqueue_fail(1, "boom")
        .enqueue_fail(1, "boom");
    let first = leg(WORKFLOW, shell, Vec::new(), 1, None, &[]).await;
    assert!(first.outcome.ok);
    assert_eq!(first.outcome.records["fan"].cause, TerminalCause::Recovered);

    // `src` now settles in the wave of `fan`, after it.
    let later = WORKFLOW.replace(
        "  src:\n    exec:",
        "  src:\n    after: { base: success }\n    exec:",
    );
    assert_ne!(later, WORKFLOW);
    let shell = MockShell::new().enqueue_ok("v1\n");
    let second = leg(&later, shell, Vec::new(), 2, Some(&first.events), &[]).await;
    assert!(!second.outcome.ok);
    let fan = &second.outcome.records["fan"];
    assert_eq!(fan.status, TaskStatus::Failure);
    assert_eq!(second.ran("work"), 0, "no item runs again");
    assert!(second.frames(EventKind::TaskStarted, "fan").is_empty());
    let failed = second.frame(EventKind::TaskFailed, "fan");
    assert!(failed.fields.iter().all(|field| field.key != "cost_usd"));
    assert_eq!(fan.attempts, first.outcome.records["fan"].attempts);
}

/// A recovery a pause leaves waiting journals what it ran at that pause and
/// a row of the pause frame's `parked` array; the next legs evaluate it
/// again. Around two gates, its action runs once and the counted effect
/// downstream of it runs once.
#[tokio::test]
async fn two_gates_around_a_parked_recovery_keep_a_counted_effect_at_one() {
    const WORKFLOW: &str = r#"
nika: recovered-parked
permits: { exec: true, tools: ["nika:prompt"] }
tasks:
  risky:
    exec: { command: ["boom"] }
    on_error:
      recover: ${{ tasks.source.output }}
  ask:
    invoke: { tool: "nika:prompt", args: { mode: "confirm", message: "first?" } }
  source:
    after: { ask: success }
    with: { approved: "${{ tasks.ask.output }}" }
    when: "${{ with.approved == true }}"
    exec: { command: ["echo", "src"] }
  count:
    with: { value: "${{ tasks.risky.output }}" }
    exec: { command: ["count", "${{ with.value }}"] }
  again:
    after: { count: success }
    invoke: { tool: "nika:prompt", args: { mode: "confirm", message: "second?" } }
  done:
    after: { again: success }
    with: { approved: "${{ tasks.again.output }}" }
    when: "${{ with.approved == true }}"
    exec: { command: ["done"] }
"#;
    let paused_at = |leg: &Leg| leg.outcome.paused.as_ref().map(|p| p.task.clone());
    let shell = MockShell::new().enqueue_fail(1, "boom");
    let first = leg(WORKFLOW, shell, vec![blocked("ask")], 1, None, &[]).await;
    assert_eq!(paused_at(&first).as_deref(), Some("ask"));
    assert_eq!(first.frames(EventKind::TaskStarted, "risky").len(), 1);
    assert!(first.frames(EventKind::TaskCompleted, "risky").is_empty());
    let paused = first.frame(EventKind::WorkflowPaused, "ask");
    let rows: Value =
        serde_json::from_str(paused.str_field("parked").expect("rows")).expect("JSON");
    assert_eq!(rows[0]["task"], "risky");
    let code = rows[0]["code"]
        .as_str()
        .expect("the error's code")
        .to_owned();

    let shell = MockShell::new().enqueue_ok("src\n").enqueue_ok("counted\n");
    let prompts = vec![yes("ask"), blocked("again")];
    let second = leg(WORKFLOW, shell, prompts, 2, Some(&first.events), &["ask"]).await;
    assert_eq!(paused_at(&second).as_deref(), Some("again"));
    assert_eq!((second.ran("boom"), second.ran("count")), (0, 1));
    assert!(second.frames(EventKind::TaskStarted, "risky").is_empty());
    assert!(reevaluated(second.frame(EventKind::TaskRecovered, "risky")));
    let completed = second.frame(EventKind::TaskCompleted, "risky");
    assert!(
        completed.fields.iter().all(|field| field.key != "cost_usd"),
        "no spend"
    );
    let risky = &second.outcome.records["risky"];
    let recovered_from = risky.recovered_from.as_ref().expect("recovered");
    assert_eq!(recovered_from.code, code, "built from the parked row");

    let shell = MockShell::new().enqueue_ok("done\n");
    let third = leg(
        WORKFLOW,
        shell,
        vec![yes("again")],
        3,
        Some(&second.events),
        &["again"],
    )
    .await;
    assert!(third.outcome.ok);
    assert_eq!(
        (third.ran("boom"), third.ran("count")),
        (0, 0),
        "each ran once"
    );
    assert_eq!(third.ran("done"), 1);
    assert!(reevaluated(third.frame(EventKind::TaskRecovered, "risky")));
    assert_eq!(third.outcome.records["risky"].output, risky.output);
}

/// A recovery evaluated again that waits again, behind a later gate, ran
/// nothing in that leg: it journals only its `parked` row, with the
/// recorded error and attempts and no spend, and no start.
#[tokio::test]
async fn a_recovery_that_waits_again_journals_only_its_row() {
    const WORKFLOW: &str = r#"
nika: recovered-parked-twice
permits: { exec: true, tools: ["nika:prompt"] }
tasks:
  risky:
    exec: { command: ["boom"] }
    on_error:
      recover: ${{ tasks.source.output }}
  ask:
    invoke: { tool: "nika:prompt", args: { mode: "confirm", message: "first?" } }
  again:
    after: { ask: success }
    invoke: { tool: "nika:prompt", args: { mode: "confirm", message: "second?" } }
  source:
    after: { again: success }
    with: { approved: "${{ tasks.again.output }}" }
    when: "${{ with.approved == true }}"
    exec: { command: ["echo", "src"] }
  count:
    with: { value: "${{ tasks.risky.output }}" }
    exec: { command: ["count", "${{ with.value }}"] }
"#;
    let parked_row = |leg: &Leg, gate: &str| -> Value {
        let paused = leg.frame(EventKind::WorkflowPaused, gate);
        let rows: Value =
            serde_json::from_str(paused.str_field("parked").expect("rows")).expect("JSON");
        assert_eq!(rows.as_array().map(Vec::len), Some(1));
        rows[0].clone()
    };
    let shell = MockShell::new().enqueue_fail(1, "boom");
    let first = leg(WORKFLOW, shell, vec![blocked("ask")], 1, None, &[]).await;
    let ran = parked_row(&first, "ask");
    assert_eq!(first.frames(EventKind::TaskStarted, "risky").len(), 1);

    let prompts = vec![yes("ask"), blocked("again")];
    let second = leg(
        WORKFLOW,
        MockShell::new(),
        prompts,
        2,
        Some(&first.events),
        &["ask"],
    )
    .await;
    let again = parked_row(&second, "again");
    assert!(
        second.frames(EventKind::TaskStarted, "risky").is_empty(),
        "nothing ran"
    );
    assert_eq!(second.ran("boom"), 0);
    for key in [
        "task",
        "code",
        "message",
        "transient",
        "attempts",
        "def_hash",
        "input_hash",
    ] {
        assert_eq!(again[key], ran[key], "the recorded `{key}`");
    }
    assert!(again["def_hash_core"].is_string());
    assert!(
        again.get("cost_usd").is_none(),
        "no spend in a leg that ran nothing"
    );

    let shell = MockShell::new().enqueue_ok("src\n").enqueue_ok("counted\n");
    let third = leg(
        WORKFLOW,
        shell,
        vec![yes("again")],
        3,
        Some(&second.events),
        &["again"],
    )
    .await;
    assert!(third.outcome.ok);
    assert_eq!((third.ran("boom"), third.ran("count")), (0, 1));
    assert!(reevaluated(third.frame(EventKind::TaskRecovered, "risky")));
}

/// Under a declared compatibility whose key recipe differs from the
/// journal's, a recovered task is judged without its hashes: where its
/// `on_error` still recovers the recorded code, its `recover:` is evaluated
/// again; otherwise it settles `failure` with the recorded error. Its action
/// never runs again. Without a declared compatibility, or with a journal of
/// this engine's recipe, the hashes decide as before.
#[tokio::test]
async fn a_declared_compatibility_judges_a_recovery_without_its_hashes() {
    const WORKFLOW: &str = r#"
nika: recovered-compat
permits: { exec: true }
tasks:
  risky:
    exec: { command: ["boom"] }
    on_error: { recover: "fallback", on_codes: ["NIKA-EXEC-001"] }
"#;
    let shell = MockShell::new().enqueue_fail(1, "boom");
    let first = leg(WORKFLOW, shell, Vec::new(), 1, None, &[]).await;
    let recorded = first.outcome.records["risky"].recovered_from.clone();
    assert_eq!(
        recorded.as_ref().map(|error| error.code.as_str()),
        Some("NIKA-EXEC-001")
    );
    let mut forged = first.events.clone();
    let boot = (forged.iter_mut())
        .find(|event| event.kind == EventKind::WorkflowStarted)
        .expect("the boot frame");
    boot.fields
        .push(KeyValue::new("resume_key_version", FieldValue::Int(2)));
    let mark = nika_dap::resume::fold_plan(&forged).plan["risky"]
        .recovery
        .clone()
        .expect("a mark");
    assert_eq!(mark.recipe, 2, "the forged recipe");

    let declared = Some("0.0.0");
    let edited = WORKFLOW.replace(r#"["boom"]"#, r#"["boom", "again"]"#);
    let narrowed = WORKFLOW.replace(r#"["NIKA-EXEC-001"]"#, r#"["NIKA-OTHER-001"]"#);
    assert!(edited != WORKFLOW && narrowed != WORKFLOW);

    let again = leg_with(
        &edited,
        MockShell::new(),
        Vec::new(),
        2,
        Some(&forged),
        &[],
        declared,
    )
    .await;
    assert!(again.outcome.ok);
    assert_eq!(again.ran("boom"), 0, "its action never runs again");
    assert!(reevaluated(again.frame(EventKind::TaskRecovered, "risky")));
    assert_eq!(again.outcome.records["risky"].output, json!("fallback"));

    let refused = leg_with(
        &narrowed,
        MockShell::new(),
        Vec::new(),
        2,
        Some(&forged),
        &[],
        declared,
    )
    .await;
    assert!(!refused.outcome.ok);
    assert_eq!(refused.ran("boom"), 0, "its action never runs again");
    let risky = &refused.outcome.records["risky"];
    assert_eq!(risky.status, TaskStatus::Failure);
    assert_eq!(risky.error, recorded, "the recorded error");
    assert!(refused.frames(EventKind::TaskStarted, "risky").is_empty());
    let failed = refused.frame(EventKind::TaskFailed, "risky");
    assert!(failed.fields.iter().all(|field| field.key != "cost_usd"));

    for (journal, compat) in [(&forged[..], None), (&first.events[..], declared)] {
        let shell = MockShell::new().enqueue_ok("ran\n");
        let judged = leg_with(&edited, shell, Vec::new(), 2, Some(journal), &[], compat).await;
        assert_eq!(
            judged.ran("boom"),
            1,
            "the hashes decide: the edited task runs"
        );
    }
}

/// A recovered fan-out whose evaluation failed keeps its mark on that
/// frame, with no value: the leg after it evaluates the rows again, runs no
/// item and serves every upstream.
#[tokio::test]
async fn a_failed_evaluation_keeps_the_mark_for_the_next_leg() {
    const WORKFLOW: &str = r#"
nika: failed-evaluation-keeps-its-mark
permits: { exec: true }
tasks:
  base:
    exec: { command: ["echo", "base"] }
  src:
    exec: { command: ["echo", "v1"] }
  fan:
    after: { base: success }
    for_each: { items: ["a", "b"], max_parallel: 1 }
    exec: { command: ["work", "${{ item }}"] }
    on_error:
      recover: "${{ tasks.src.output }}-${{ index }}"
"#;
    let shell = MockShell::new()
        .enqueue_ok("base\n")
        .enqueue_ok("v1\n")
        .enqueue_fail(1, "boom")
        .enqueue_fail(1, "boom");
    let first = leg(WORKFLOW, shell, Vec::new(), 1, None, &[]).await;
    assert_eq!(first.outcome.records["fan"].cause, TerminalCause::Recovered);

    // `src` now settles in the wave of `fan`, after it: each row would wait.
    let later = WORKFLOW.replace(
        "  src:\n    exec:",
        "  src:\n    after: { base: success }\n    exec:",
    );
    let shell = MockShell::new().enqueue_ok("v1\n");
    let second = leg(&later, shell, Vec::new(), 2, Some(&first.events), &[]).await;
    assert_eq!(second.outcome.records["fan"].status, TaskStatus::Failure);
    assert!(second.frames(EventKind::TaskRecovered, "fan").is_empty());
    let failed = second.frame(EventKind::TaskFailed, "fan");
    assert!(reevaluated(failed));
    let repaired: Value =
        serde_json::from_str(failed.str_field("recovered_from").expect("the mark")).expect("JSON");
    assert_eq!(repaired["code"], "NIKA-EXEC-001");
    assert!(failed.str_field("def_hash_core").is_some());
    assert!(failed.str_field("input_hash").is_some());
    assert!(failed.str_field("items").is_some(), "the recorded rows");
    assert!(holds_no_output(failed), "the failed frame holds no value");

    let third = leg(
        &later,
        MockShell::new(),
        Vec::new(),
        3,
        Some(&second.events),
        &[],
    )
    .await;
    assert!(!third.outcome.ok);
    assert_eq!(third.ran("work"), 0, "no item runs again");
    assert_eq!(third.ran("echo"), 0, "every upstream is served");
    assert!(third.frames(EventKind::TaskStarted, "fan").is_empty());
    let again = third.frame(EventKind::TaskFailed, "fan");
    assert!(reevaluated(again));
    assert!(holds_no_output(again));
    assert_eq!(
        third.outcome.records["fan"].attempts,
        first.outcome.records["fan"].attempts
    );
}

/// A recovery a declared compatibility refused stays refused: the leg after
/// it, with no compatibility declared, settles it `failure` again with the
/// recorded error, evaluates no `recover:` and runs nothing. So does one
/// whose `on_error` was removed under that compatibility.
#[tokio::test]
async fn a_refused_recovery_stays_failed_on_the_next_leg() {
    const WORKFLOW: &str = r#"
nika: refused-recovery
permits: { exec: true }
tasks:
  risky:
    exec: { command: ["boom"] }
    on_error: { recover: "fallback", on_codes: ["NIKA-EXEC-001"] }
"#;
    let shell = MockShell::new().enqueue_fail(1, "boom");
    let first = leg(WORKFLOW, shell, Vec::new(), 1, None, &[]).await;
    let recorded = (first.outcome.records["risky"].recovered_from.clone()).expect("recovered");
    let mut forged = first.events.clone();
    let boot = (forged.iter_mut())
        .find(|event| event.kind == EventKind::WorkflowStarted)
        .expect("the boot frame");
    boot.fields
        .push(KeyValue::new("resume_key_version", FieldValue::Int(2)));

    let narrowed = WORKFLOW.replace(r#"["NIKA-EXEC-001"]"#, r#"["NIKA-OTHER-001"]"#);
    let removed = WORKFLOW.replace(
        "    on_error: { recover: \"fallback\", on_codes: [\"NIKA-EXEC-001\"] }\n",
        "",
    );
    assert!(narrowed != WORKFLOW && removed != WORKFLOW);
    for (edited, what) in [
        (narrowed, "on_codes narrowed"),
        (removed, "on_error removed"),
    ] {
        let refused = leg_with(
            &edited,
            MockShell::new(),
            Vec::new(),
            2,
            Some(&forged),
            &[],
            Some("0.0.0"),
        )
        .await;
        assert!(!refused.outcome.ok, "{what}");
        assert_eq!(
            refused.ran("boom"),
            0,
            "{what}: its action never runs again"
        );
        assert!(refused.frames(EventKind::TaskRecovered, "risky").is_empty());
        let frame = refused.frame(EventKind::TaskFailed, "risky");
        assert!(!reevaluated(frame), "{what}: no `recover:` was evaluated");
        assert!(frame.str_field("recovered_from").is_some(), "{what}");
        assert!(holds_no_output(frame), "{what}");

        let next = leg(
            &edited,
            MockShell::new(),
            Vec::new(),
            3,
            Some(&refused.events),
            &[],
        )
        .await;
        assert!(!next.outcome.ok, "{what}");
        assert_eq!(next.ran("boom"), 0, "{what}: its action never runs again");
        assert!(
            next.frames(EventKind::TaskRecovered, "risky").is_empty(),
            "{what}: no `recover:` is evaluated"
        );
        let risky = &next.outcome.records["risky"];
        assert_eq!(risky.status, TaskStatus::Failure, "{what}");
        let error = risky.error.as_ref().expect("the recorded error");
        assert_eq!(
            (&error.code, &error.message),
            (&recorded.code, &recorded.message)
        );
    }
}

/// An unchanged recovery is evaluated again whatever its recorded code
/// reads: a code a short secret masked, or the empty code of an older
/// journal, never settles it `failure` while its `on_codes` are unchanged.
#[tokio::test]
async fn an_unchanged_recovery_is_evaluated_whatever_its_recorded_code_reads() {
    const WORKFLOW: &str = r#"
nika: recovered-code-masked
permits: { exec: true }
tasks:
  risky:
    exec: { command: ["boom"] }
    on_error: { recover: "fallback", on_codes: ["NIKA-EXEC-001"] }
"#;
    let shell = MockShell::new().enqueue_fail(1, "boom");
    let first = leg(WORKFLOW, shell, Vec::new(), 1, None, &[]).await;
    assert_eq!(
        first.outcome.records["risky"].cause,
        TerminalCause::Recovered
    );
    for code in ["NIKA-EXEC-***", ""] {
        let mut journal = first.events.clone();
        let completed = (journal.iter_mut())
            .find(|event| {
                event.kind == EventKind::TaskCompleted && event.str_field("task") == Some("risky")
            })
            .expect("the recovered completion");
        let field = (completed.fields.iter_mut())
            .find(|field| field.key == "outcome")
            .expect("its outcome");
        let FieldValue::String(text) = &field.value else {
            panic!("an outcome text");
        };
        let mut outcome: Value = serde_json::from_str(text).expect("JSON");
        outcome["payload"]["recovered_from"]["code"] = json!(code);
        field.value = FieldValue::String(outcome.to_string());

        let again = leg(
            WORKFLOW,
            MockShell::new(),
            Vec::new(),
            2,
            Some(&journal),
            &[],
        )
        .await;
        assert!(again.outcome.ok, "{code:?}");
        assert_eq!(
            again.ran("boom"),
            0,
            "{code:?}: its action never runs again"
        );
        assert!(
            reevaluated(again.frame(EventKind::TaskRecovered, "risky")),
            "{code:?}"
        );
        assert_eq!(again.outcome.records["risky"].output, json!("fallback"));
    }
}
