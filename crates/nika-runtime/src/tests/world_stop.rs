// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A run held to a standing consent record that a changed world stops (spec 10, standing
//! consent (b) · spec 13 `world_changed` · spec 03 §unwind), on the real builtin plane over a
//! real folder: the task whose read found the change fails `NIKA-SEC-010` whatever its
//! `on_error:` and `retry:`, no later task, queued task or unwind starts, each settles
//! `cancelled` · `world_changed`, the run settles failed · refused with the code, and the
//! embedder's token is never cancelled.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use nika_builtin::{Inventory, StandingWorld};
use nika_kernel_mock::{MockClock, MockProvider, MockShell, MockToolDefinitionProvider};
use nika_types::cancel::CancelCtx;
use nika_verb_agent::AgentVerb;
use nika_verb_exec::ExecVerb;
use nika_verb_infer::InferVerb;
use nika_verb_invoke::InvokeVerb;

use super::*;

const HEAD: &str = "nika: held\npermits:\n  tools: [\"nika:read\", \"nika:write\", \"nika:prompt\"]\n  fs: { read: [\"./data/**\"], write: [\"./out/**\"] }\ntasks:\n";

/// A project whose `data/notes.txt` now reads `beta`, and a record that holds `alpha` there.
fn project(name: &str) -> (PathBuf, StandingWorld) {
    let root = std::env::temp_dir().join(format!("nika-world-stop-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("data")).expect("data");
    std::fs::create_dir_all(root.join("out")).expect("out");
    let root = root.canonicalize().expect("a canonical root");
    std::fs::write(root.join("data/notes.txt"), b"beta\n").expect("notes");
    std::fs::write(root.join("data/other.txt"), b"same\n").expect("other");
    let mut inventory = Inventory::new();
    inventory.insert_bytes("data/notes.txt", b"alpha\n");
    inventory.insert_bytes("data/other.txt", b"same\n");
    let world = StandingWorld::enforce(
        root.clone(),
        &["./data/**".to_owned()],
        inventory,
        Vec::<String>::new(),
    )
    .expect("a reach this build judges");
    (root, world)
}

/// Run `tasks` on the real builtin plane rooted at `root`, held to `world`, with `operator`
/// handed as the embedder's token and the wave capped at `cap`.
async fn run_held(
    root: &Path,
    tasks: &str,
    world: &StandingWorld,
    operator: &CancelCtx,
    cap: Option<usize>,
) -> (RunOutcome, VecSink) {
    run_held_with(
        root,
        tasks,
        (world, operator),
        cap,
        Arc::new(MockProvider::new("mock")),
    )
    .await
}

/// [`run_held`] with the agent's own model.
async fn run_held_with(
    root: &Path,
    tasks: &str,
    (world, operator): (&StandingWorld, &CancelCtx),
    cap: Option<usize>,
    model: Arc<MockProvider>,
) -> (RunOutcome, VecSink) {
    let wf = nika_schema::parse(
        &format!("{HEAD}{tasks}"),
        nika_schema::FileId::new(0),
        nika_schema::ParseMode::Strict,
    )
    .expect("fixture parses");
    let report = nika_check::check(&wf);
    assert!(report.is_clean(), "{:?}", report.findings);
    let plane = Arc::new(
        nika_builtin::BuiltinDispatcher::new(
            Arc::new(nika_fs::AnchoredFs::new(root.to_path_buf())),
            Arc::new(nika_kernel_mock::MockHttp::new()),
            Arc::new(MockClock::new()),
            Arc::new(nika_builtin::NullEmitter::default()),
            Arc::new(nika_builtin::NonInteractive::default()),
            Arc::new(nika_builtin::NoWorkflow::default()),
        )
        .with_fs_boundary(crate::compose::fs_boundary_of(&wf))
        .with_standing_world(world),
    );
    let invoke = Arc::new(InvokeVerb::new(plane));
    let registry = Arc::new(nika_providers::ProviderRegistry::without_http(
        nika_providers::ProvidersConfig::new(),
    ));
    let config =
        RuntimeConfig::new(cap.and_then(NonZeroUsize::new), 7).with_standing_world(world.clone());
    let runtime = Runtime::new(
        ExecVerb::new(Arc::new(MockShell::new())),
        Arc::clone(&invoke),
        InferVerb::new(registry, "mock/echo"),
        AgentVerb::new(
            model,
            invoke,
            Arc::new(MockToolDefinitionProvider::new()),
            "mock/echo",
        ),
        // A real clock: a cleanup races its own 30 s timer, which a mock clock fires at once.
        nika_clock::SystemClock,
        config,
    )
    .with_cancel(operator.clone())
    // A confirm gate asks by pausing, as it does for a person.
    .with_prompt_pause(true);
    let mut sink = VecSink::new();
    let outcome = runtime
        .run(&wf, &report, &mut DeterministicStamper::new(), &mut sink)
        .await
        .expect("the run settles");
    (outcome, sink)
}

const READ_THEN_WRITE: &str = "  first:\n{armor}    invoke: { tool: \"nika:read\", args: { path: \"./data/notes.txt\" } }\n  later:\n    with: { n: \"${{ tasks.first.output }}\" }\n    invoke: { tool: \"nika:write\", args: { path: \"./out/later.txt\", content: \"later\" } }\n  tidy:\n    after: { first: unwind }\n    invoke: { tool: \"nika:write\", args: { path: \"./out/tidy.txt\", content: \"tidy\" } }\n";

#[tokio::test]
async fn a_held_file_changed_after_the_gate_stops_the_run_whatever_the_armor() {
    for (name, armor) in [
        ("bare", ""),
        ("skip", "    on_error: { skip: true }\n"),
        ("retry", "    retry: { max_attempts: 3 }\n"),
    ] {
        let (root, world) = project(name);
        assert!(world.try_pass(), "a gate passed on the record");
        let operator = CancelCtx::new();
        let tasks = READ_THEN_WRITE.replace("{armor}", armor);
        let (outcome, sink) = run_held(&root, &tasks, &world, &operator, None).await;

        let first = &outcome.records["first"];
        assert_eq!(
            (first.status, first.cause),
            (TaskStatus::Failure, TerminalCause::VerbError),
            "{name}: the reading task fails, never skipped or retried"
        );
        let error = first.error.as_ref().expect("the refusal");
        assert_eq!(error.code, "NIKA-SEC-010", "{name}");
        assert!(error.message.contains("approval.world_changed"), "{name}");
        assert!(
            !error.message.contains("beta"),
            "{name}: never a file's content"
        );
        assert_eq!(
            first.attempts,
            Some(1),
            "{name}: no attempt starts after the read"
        );
        for id in ["later", "tidy"] {
            let record = &outcome.records[id];
            assert_eq!(
                (record.status, record.cause),
                (TaskStatus::Cancelled, TerminalCause::WorldChanged),
                "{name}: {id} never started"
            );
        }
        assert!(
            !root.join("out/later.txt").exists(),
            "{name}: no effect after the read"
        );
        assert!(
            !root.join("out/tidy.txt").exists(),
            "{name}: no unwind starts"
        );

        let settled = &outcome.settlement;
        assert_eq!(settled.state, RunState::Failed, "{name}");
        assert_eq!(
            settled.cause,
            nika_event::settlement::RunCause::Refused,
            "{name}"
        );
        let code = settled.error.as_ref().map(|error| error.code.as_str());
        assert_eq!(code, Some("NIKA-SEC-010"), "{name}");
        assert!(
            !outcome.cancelled,
            "{name}: a refusal, not the operator's Stop"
        );
        assert!(
            !operator.is_cancelled(),
            "{name}: the embedder's token is never cancelled"
        );
        assert!(
            sink.events().iter().any(|event| {
                event.kind == EventKind::PermitChecked
                    && event.str_field("plane") == Some("on_finally")
                    && event.str_field("decision") == Some("skipped")
                    && event
                        .str_field("why")
                        .is_some_and(|why| why.contains("cleanup not started"))
            }),
            "{name}: the unwind kept from starting is journaled"
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}

#[tokio::test]
async fn a_task_queued_behind_the_cap_never_starts_once_the_world_changed() {
    let (root, world) = project("queued");
    assert!(world.try_pass());
    let tasks = "  first:\n    invoke: { tool: \"nika:read\", args: { path: \"./data/notes.txt\" } }\n  second:\n    invoke: { tool: \"nika:write\", args: { path: \"./out/second.txt\", content: \"second\" } }\n";
    let (outcome, _) = run_held(&root, tasks, &world, &CancelCtx::new(), Some(1)).await;
    assert_eq!(outcome.records["first"].status, TaskStatus::Failure);
    let second = &outcome.records["second"];
    assert_eq!(
        (second.status, second.cause),
        (TaskStatus::Cancelled, TerminalCause::WorldChanged)
    );
    assert!(second.started_at.is_none());
    assert!(!root.join("out/second.txt").exists());
    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn a_difference_before_any_gate_drops_the_record_and_the_run_goes_on() {
    let (root, world) = project("before");
    let (outcome, _) = run_held(
        &root,
        READ_THEN_WRITE.replace("{armor}", "").as_str(),
        &world,
        &CancelCtx::new(),
        None,
    )
    .await;
    assert!(outcome.ok, "no gate passed on the record: nothing stops");
    assert_eq!(outcome.records["first"].status, TaskStatus::Success);
    assert!(root.join("out/later.txt").exists());
    assert!(
        !world.try_pass(),
        "the record no longer applies: a gate asks"
    );
    assert!(world.changed().is_none());
    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn the_operators_stop_still_reaches_a_held_run() {
    let (root, world) = project("operator");
    std::fs::write(root.join("data/notes.txt"), b"alpha\n").expect("as recorded");
    assert!(world.try_pass());
    let operator = CancelCtx::new();
    operator.cancel();
    let (outcome, _) = run_held(
        &root,
        READ_THEN_WRITE.replace("{armor}", "").as_str(),
        &world,
        &operator,
        None,
    )
    .await;
    assert!(outcome.cancelled, "the operator's Stop, not the record's");
    assert!(world.changed().is_none());
    let _ = std::fs::remove_dir_all(&root);
}

const EARLY_THEN_FIRST: &str = "  early:\n    invoke: { tool: \"nika:read\", args: { path: \"./data/other.txt\" } }\n  early_tidy:\n    after: { early: unwind }\n    invoke: { tool: \"nika:write\", args: { path: \"./out/early_tidy.txt\", content: \"tidy\" } }\n  first:\n    after: { early: success }\n    invoke: { tool: \"nika:read\", args: { path: \"./data/notes.txt\" } }\n  first_tidy:\n    after: { first: unwind }\n    invoke: { tool: \"nika:write\", args: { path: \"./out/first_tidy.txt\", content: \"tidy\" } }\n";

/// Spec 13: a stop settles only what had not started. An unwind that already ran (its
/// producer settled before the stop) keeps no record, as in a run that ends without a stop;
/// the unwind the changed world kept from starting settles `cancelled` · `world_changed`.
#[tokio::test]
async fn a_changed_world_settles_only_the_unwind_it_kept_from_starting() {
    let (root, world) = project("unwinds");
    assert!(world.try_pass());
    let (outcome, sink) = run_held(&root, EARLY_THEN_FIRST, &world, &CancelCtx::new(), None).await;
    assert_eq!(outcome.records["early"].status, TaskStatus::Success);
    assert!(
        root.join("out/early_tidy.txt").exists(),
        "the earlier unwind ran: {:?}",
        cleanup_frames(&sink)
    );
    assert!(
        !outcome.records.contains_key("early_tidy"),
        "an unwind that ran is never reported as not started"
    );
    let kept = &outcome.records["first_tidy"];
    assert_eq!(
        (kept.status, kept.cause),
        (TaskStatus::Cancelled, TerminalCause::WorldChanged)
    );
    assert!(!root.join("out/first_tidy.txt").exists());
    let _ = std::fs::remove_dir_all(&root);
}

/// The operator's Stop settles no unwind either: one that already ran is not reported
/// cancelled, and one whose producer never started has nothing to clean up.
#[tokio::test]
async fn the_operators_stop_never_reports_an_unwind_that_ran_as_cancelled() {
    let (root, world) = project("operator-unwind");
    std::fs::write(root.join("data/notes.txt"), b"alpha\n").expect("as recorded");
    let operator = CancelCtx::new();
    operator.cancel();
    let (outcome, _) = run_held(&root, EARLY_THEN_FIRST, &world, &operator, None).await;
    assert!(outcome.cancelled);
    assert!(
        root.join("out/early_tidy.txt").exists(),
        "the first wave ran its unwind"
    );
    assert!(!outcome.records.contains_key("early_tidy"));
    assert!(!outcome.records.contains_key("first_tidy"));
    let first = &outcome.records["first"];
    assert_eq!(
        (first.status, first.cause),
        (TaskStatus::Cancelled, TerminalCause::Operator)
    );
    let _ = std::fs::remove_dir_all(&root);
}

/// The cleanup lane's frames of a run (its `permit_checked` frames on the `on_finally` plane).
fn cleanup_frames(sink: &VecSink) -> Vec<String> {
    sink.events()
        .iter()
        .filter(|event| event.str_field("plane") == Some("on_finally"))
        .map(|event| {
            format!(
                "{:?} {:?} {:?}",
                event.str_field("task"),
                event.str_field("decision"),
                event.str_field("why")
            )
        })
        .collect()
}

/// A fan-out stops pulling items once one of them found the world changed: the task fails
/// `NIKA-SEC-010`, and the tasks after it never start.
#[tokio::test]
async fn a_fan_out_stops_at_the_item_that_found_the_world_changed() {
    let (root, world) = project("fan-out");
    assert!(world.try_pass());
    let tasks = "  each:\n    for_each: { items: [\"./data/notes.txt\", \"./data/other.txt\"], max_parallel: 1, fail_fast: false }\n    invoke: { tool: \"nika:read\", args: { path: \"${{ item }}\" } }\n  after:\n    with: { n: \"${{ tasks.each.output }}\" }\n    invoke: { tool: \"nika:write\", args: { path: \"./out/after.txt\", content: \"after\" } }\n";
    let (outcome, _) = run_held(&root, tasks, &world, &CancelCtx::new(), None).await;
    let each = &outcome.records["each"];
    assert_eq!(
        (each.status, each.cause),
        (TaskStatus::Failure, TerminalCause::VerbError)
    );
    assert_eq!(
        each.error.as_ref().map(|e| e.code.as_str()),
        Some("NIKA-SEC-010")
    );
    let after = &outcome.records["after"];
    assert_eq!(
        (after.status, after.cause),
        (TaskStatus::Cancelled, TerminalCause::WorldChanged)
    );
    assert!(!root.join("out/after.txt").exists());
    let _ = std::fs::remove_dir_all(&root);
}

/// An agent loop whose builtin read finds the world changed asks its model nothing more: the
/// loop stops on the run's token and the task fails `NIKA-SEC-010`.
#[tokio::test]
async fn an_agent_loop_stops_at_the_read_that_found_the_world_changed() {
    use nika_kernel::{ContentBlock, InferResponse, StopReason, TokenUsage};
    let (root, world) = project("agent");
    assert!(world.try_pass());
    let read = ContentBlock::ToolUse {
        id: "call-1".to_owned(),
        name: "nika:read".to_owned(),
        input: serde_json::json!({ "path": "./data/notes.txt" }),
    };
    let model = Arc::new(
        MockProvider::new("mock")
            .enqueue_response(InferResponse::new(
                vec![read],
                TokenUsage::default(),
                StopReason::ToolUse,
            ))
            .enqueue_response(InferResponse::new(
                vec![ContentBlock::Text {
                    text: "never asked".to_owned(),
                }],
                TokenUsage::default(),
                StopReason::EndTurn,
            )),
    );
    let tasks = "  look:\n    agent: { prompt: \"Read the notes.\", tools: [\"nika:read\"] }\n";
    let operator = CancelCtx::new();
    let (outcome, _) =
        run_held_with(&root, tasks, (&world, &operator), None, Arc::clone(&model)).await;
    let look = &outcome.records["look"];
    assert_eq!(
        (look.status, look.cause),
        (TaskStatus::Failure, TerminalCause::VerbError)
    );
    assert_eq!(
        look.error.as_ref().map(|e| e.code.as_str()),
        Some("NIKA-SEC-010")
    );
    assert_eq!(
        model.captured_requests().len(),
        1,
        "no model turn after the read"
    );
    assert!(!operator.is_cancelled());
    let _ = std::fs::remove_dir_all(&root);
}

/// A retry never goes out once the world changed: a read elsewhere trips the latch while the
/// failing task waits out its backoff, and its next attempt is never dispatched. The clock is
/// paused, so the other reader's 100 ms and the 400 ms backoff are kept in that order however
/// slowly a loaded machine runs the task before them.
#[tokio::test(start_paused = true)]
async fn a_retry_waiting_out_its_backoff_never_goes_out_once_the_world_changed() {
    use nika_kernel::tool_executor::{ToolCall, ToolExecuteDyn as _};
    let (root, world) = project("retry");
    assert!(world.try_pass());
    let tasks = "  flaky:\n    retry: { max_attempts: 3, backoff_ms: 400, backoff_strategy: fixed, jitter: false, on_codes: [NIKA-BUILTIN-READ-001] }\n    invoke: { tool: \"nika:read\", args: { path: \"./data/missing.txt\" } }\n";
    // Another reader of the same record finds the change while the first backoff runs.
    let latch = {
        let (root, world) = (root.clone(), world.clone());
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            let plane = nika_builtin::BuiltinDispatcher::new(
                Arc::new(nika_fs::AnchoredFs::new(root.clone())),
                Arc::new(nika_kernel_mock::MockHttp::new()),
                Arc::new(MockClock::new()),
                Arc::new(nika_builtin::NullEmitter::default()),
                Arc::new(nika_builtin::NonInteractive::default()),
                Arc::new(nika_builtin::NoWorkflow::default()),
            )
            .with_fs_boundary(nika_builtin::FsBoundary::declared(
                vec![format!("{}/data/**", root.display())],
                Vec::new(),
            ))
            .with_standing_world(&world);
            let path = root.join("data/notes.txt").to_string_lossy().into_owned();
            let call = ToolCall::new("t", "nika:read", serde_json::json!({ "path": path }));
            let _ = plane.execute(call).await;
        })
    };
    let (outcome, _) = run_held(&root, tasks, &world, &CancelCtx::new(), None).await;
    latch.await.expect("the other reader ran");
    assert!(
        world.changed().is_some(),
        "the other reader found the change"
    );
    let flaky = &outcome.records["flaky"];
    assert_eq!(flaky.status, TaskStatus::Failure);
    let error = flaky.error.as_ref().expect("the stop");
    assert_eq!(error.code, "NIKA-SEC-010");
    assert!(
        error.message.contains("the run stopped this task"),
        "the retry after the backoff never went out: {}",
        error.message
    );
    assert_eq!(
        flaky.attempts,
        Some(1),
        "the retry that never went out is not counted"
    );
    let _ = std::fs::remove_dir_all(&root);
}

/// A changed world outranks a pause: a run whose second gate paused after the read that
/// found the change stops instead, refused, so no resume carries a decision onto it.
#[tokio::test]
async fn a_changed_world_outranks_a_pause_in_the_same_wave() {
    let (root, world) = project("pause");
    assert!(world.try_pass());
    // The gate is pulled first and pauses; the read after it trips the latch.
    let tasks = "  ask:\n    invoke: { tool: \"nika:prompt\", args: { mode: \"confirm\", message: \"go?\" } }\n  first:\n    invoke: { tool: \"nika:read\", args: { path: \"./data/notes.txt\" } }\n";
    let (outcome, _) = run_held(&root, tasks, &world, &CancelCtx::new(), None).await;
    assert!(outcome.paused.is_none(), "the stop outranks the pause");
    assert_eq!(
        outcome.settlement.cause,
        nika_event::settlement::RunCause::Refused
    );
    let ask = &outcome.records["ask"];
    assert_eq!(
        (ask.status, ask.cause),
        (TaskStatus::Cancelled, TerminalCause::WorldChanged)
    );
    let _ = std::fs::remove_dir_all(&root);
}
