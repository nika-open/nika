// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A route that names the ones that take its place, end to end (spec 01 §run · Declared
//! alternatives · 17 §Routes tried): a codex seat with a claude-code alternative, or an API with
//! another API behind it, through the plan, the attempt loop, the verbs and the terminal frame.
//!
//! - The next route takes over when the route before served nothing: refused at launch (no
//!   adapter), refused before its prompt (a model its session does not offer), or, on an API, its
//!   first request refused by an answer typed as a spent quota.
//! - It never takes over once the prompt went out (a turn the seat failed, after output or not),
//!   once a session died, or on an answer only a status says is refused.
//! - The terminal frame carries `routes_tried`, each route reached with why it was left; a task
//!   whose route declares no list carries none.

use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

use nika_kernel::ai::harness::{
    DynAgentBackend, HarnessError, HarnessEvent, HarnessEventStream, HarnessOutcome,
    HarnessRequest, HarnessStop, HarnessStopReason, TurnFailureCategory,
};
use nika_kernel::ai::provider::{ProviderError, ProviderHttpError};
use nika_kernel_mock::{
    MockClock, MockProvider, MockShell, MockToolDefinitionProvider, MockToolExecutor,
};
use nika_providers::probe::{ExecutionLocus, ProviderProbe, ProviderReadiness};
use nika_providers::{ExecutionAccessPlan, ModelNeed, RouteAsk, VerbNeeds};
use nika_types::access::AccessClass;
use nika_types::cancel::CancelCtx;
use nika_verb_agent::AgentVerb;
use nika_verb_exec::ExecVerb;
use nika_verb_infer::InferVerb;
use nika_verb_invoke::InvokeVerb;
use serde_json::{Value, json};

use super::*;

const MODEL: &str = "openai/gpt-6-astra";
const SPARE: &str = "anthropic/claude-sonnet-4-6";

/// How a scripted seat answers each session.
#[derive(Clone, Copy)]
enum Answer {
    Serves,
    /// Its session refuses the selection before any prompt (the engine's own judgment).
    RefusesBeforePrompt,
    /// Its session was sent the model, reported another one back, and was refused before any
    /// prompt, the refusal keeping what was sent and read back.
    RefusesTheReadBack,
    /// The prompt went out, a chunk came back, then the turn failed on a spent quota.
    FailsAfterOutput,
    /// The prompt went out and the turn failed with nothing written.
    FailsTurn,
    /// The session died.
    Dies,
    /// The turn ran and completed, and the agent moved the model the client had applied
    /// during it (a `config_option_update` · its read-back after the turn).
    MovesMidTurn,
    /// The turn ran and completed with this text.
    Says(&'static str),
    /// The prompt went out and the turn failed on a rate limit the seat's own retries did not
    /// outlast, which lifts this many seconds from now (#2458).
    RateLimited(i64),
}

/// A seat that records each session's prompt and model, and answers each session as its script
/// says, the last answer for every later one. A seat that `stops` asks the operator's Stop as it
/// sets each session up, before it answers.
struct Seat {
    script: Vec<Answer>,
    asked: Mutex<Vec<(String, Option<String>)>>,
    stops: Option<CancelCtx>,
}

impl Seat {
    fn new(answer: Answer) -> Arc<Self> {
        Self::script(vec![answer])
    }

    fn script(script: Vec<Answer>) -> Arc<Self> {
        Arc::new(Self {
            script,
            asked: Mutex::new(Vec::new()),
            stops: None,
        })
    }

    fn stopping(operator: &CancelCtx, answer: Answer) -> Arc<Self> {
        Arc::new(Self {
            script: vec![answer],
            asked: Mutex::new(Vec::new()),
            stops: Some(operator.clone()),
        })
    }

    fn asked(&self) -> Vec<(String, Option<String>)> {
        self.asked.lock().expect("asked").clone()
    }
}

/// A turn failed on a rate limit that lifts `seconds` from now, as the Codex seat marks one.
fn rate_limited(seconds: i64) -> HarnessError {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    let now_ms = now.map_or(0, |since| {
        i64::try_from(since.as_millis()).unwrap_or(i64::MAX)
    });
    let at = crate::retry_safety_tests::utc(now_ms + seconds * 1000);
    HarnessError::TurnFailed {
        category: TurnFailureCategory::Limit,
        retry_offered: true,
        reason: "the harness reported a rate limit its own retries did not outlast".to_owned(),
        quota: Some(nika_kernel::ai::harness::SeatQuota::rate_limited(Some((
            at,
            "UTC".to_owned(),
        )))),
    }
}

fn turn_failed() -> HarnessError {
    HarnessError::TurnFailed {
        category: TurnFailureCategory::Limit,
        retry_offered: false,
        reason: "usage limit reached".to_owned(),
        quota: None,
    }
}

impl DynAgentBackend for Seat {
    fn run_agent_boxed(
        &self,
        request: HarnessRequest,
    ) -> Pin<Box<dyn Future<Output = Result<HarnessEventStream, HarnessError>> + Send + '_>> {
        // The task's own text: on a workflow with `permits:`, the boundary the agent is told
        // comes first (`nika_cap::seat_preamble`), then a blank line.
        let prompt = (request.prompt.split_once("\n\n"))
            .filter(|(told, _)| told.starts_with("Nika answers every permission"))
            .map_or(request.prompt.as_str(), |(_, own)| own)
            .to_owned();
        let asked = (prompt, request.requested_model.clone());
        if let Some(operator) = &self.stops {
            operator.cancel();
        }
        let mut seen = self.asked.lock().expect("asked");
        seen.push(asked);
        let answer = (self.script.get(seen.len() - 1).or(self.script.last()))
            .copied()
            .unwrap_or(Answer::Serves);
        drop(seen);
        let completed = |outcome: HarnessOutcome| {
            vec![Ok(HarnessEvent::Completed {
                outcome: Box::new(outcome),
            })]
        };
        Box::pin(async move {
            let events: Vec<Result<HarnessEvent, HarnessError>> = match answer {
                Answer::Serves => completed(HarnessOutcome::new("done")),
                Answer::Says(text) => completed(HarnessOutcome::new(text)),
                Answer::MovesMidTurn => {
                    let mut outcome = HarnessOutcome::new("an answer under another model");
                    outcome.selection.transmitted_model = request.requested_model.clone();
                    outcome.selection.changed_mid_turn = vec!["model=openai/gpt-5-mini".into()];
                    completed(outcome)
                }
                Answer::RefusesBeforePrompt => {
                    return Err(HarnessError::Selection {
                        reason: "the session offers no such model".to_owned(),
                        selection: None,
                    });
                }
                Answer::RefusesTheReadBack => {
                    let mut selection = nika_kernel::ai::harness::HarnessSelection::default();
                    selection.model_option = Some("model".to_owned());
                    selection.transmitted_model = Some("gpt-6-astra".to_owned());
                    selection.configured_model = Some("gpt-5-mini".to_owned());
                    selection.configured_model_source =
                        Some(nika_kernel::ai::harness::ModelProvenance::ConfirmedSelection);
                    return Err(HarnessError::Selection {
                        reason: "the harness did not confirm the requested model".to_owned(),
                        selection: Some(Box::new(selection)),
                    });
                }
                Answer::FailsAfterOutput => vec![
                    Ok(HarnessEvent::MessageChunk {
                        text: "half an answer".to_owned(),
                    }),
                    Err(turn_failed()),
                ],
                Answer::FailsTurn => vec![Err(turn_failed())],
                Answer::RateLimited(seconds) => vec![Err(rate_limited(seconds))],
                Answer::Dies => vec![Err(HarnessError::Session {
                    reason: "the adapter exited".to_owned(),
                })],
            };
            Ok(Box::pin(futures_util::stream::iter(events)) as HarnessEventStream)
        })
    }
}

fn harness(id: &str, serves: &str) -> ProviderProbe {
    let ready = ProviderReadiness::new(
        true,
        true,
        None,
        None,
        false,
        ExecutionLocus::Loopback,
        AccessClass::Harness,
    );
    ProviderProbe::new(id, false, true, "", false, ready, "").with_serves(vec![serves.to_owned()])
}

fn api(id: &str, var: &str) -> ProviderProbe {
    let ready = ProviderReadiness::new(
        true,
        true,
        None,
        None,
        true,
        ExecutionLocus::Cloud,
        AccessClass::Api,
    );
    ProviderProbe::new(
        id,
        true,
        true,
        var,
        false,
        ready,
        "https://api.example.test",
    )
}

fn parse(yaml: &str) -> RawWorkflow {
    let wf = nika_schema::parse(
        yaml,
        nika_schema::FileId::new(0),
        nika_schema::ParseMode::Strict,
    )
    .expect("the fixture parses");
    let report = nika_check::check(&wf);
    assert!(report.is_clean(), "{report:?}");
    wf
}

/// The plan the run door resolves for the one task of `wf`, an `agent:`, over `probes`: its
/// selection and the routes of its list, as `nika_service_execution::access` asks them.
fn plan(wf: &RawWorkflow, probes: &[ProviderProbe]) -> ExecutionAccessPlan {
    plan_for(wf, probes, VerbNeeds::new(false, true))
}

/// [`plan`] for a task of `verbs`.
fn plan_for(wf: &RawWorkflow, probes: &[ProviderProbe], verbs: VerbNeeds) -> ExecutionAccessPlan {
    let task = &wf.tasks[0].value;
    let selection = nika_schema::selection::Selection::of_task(wf, task).expect("a model task");
    let alternatives = (selection.alternatives().into_iter())
        .map(|(route, model)| (route, model.map(str::to_owned)))
        .collect();
    let asked = selection
        .requirement(&std::collections::BTreeMap::new())
        .expect("literal");
    let ask = RouteAsk::new(vec![ModelNeed::new(MODEL, verbs.infer, verbs.agent)], verbs)
        .asking(asked)
        .with_alternatives(alternatives);
    ExecutionAccessPlan::resolve(Some(&ask), &[], probes, None)
}

type Seated = Runtime<
    MockShell,
    MockToolExecutor,
    nika_providers::NoHttp,
    MockProvider,
    MockToolDefinitionProvider,
    MockClock,
>;

fn runtime(root: &std::path::Path, provider: MockProvider) -> Seated {
    let invoke = Arc::new(InvokeVerb::new(Arc::new(MockToolExecutor::new())));
    Runtime::new(
        ExecVerb::new(Arc::new(MockShell::new())),
        Arc::clone(&invoke),
        InferVerb::new(
            Arc::new(nika_providers::ProviderRegistry::without_http(
                nika_providers::ProvidersConfig::new(),
            )),
            "mock/echo",
        ),
        AgentVerb::new(
            Arc::new(provider),
            invoke,
            Arc::new(MockToolDefinitionProvider::new()),
            MODEL,
        ),
        MockClock::new(),
        RuntimeConfig::default().with_sandbox_root(root.to_path_buf()),
    )
}

/// A scratch project, removed on drop.
struct Project(std::path::PathBuf);

impl Project {
    fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("nika-fallback-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("scratch");
        Self(std::fs::canonicalize(&dir).expect("canonical"))
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn text<'a>(event: &'a Event, key: &str) -> Option<&'a str> {
    (event.fields.iter())
        .find(|f| f.key == key)
        .and_then(|f| match &f.value {
            FieldValue::String(text) => Some(text.as_str()),
            _ => None,
        })
}

fn terminal(events: &[Event]) -> &Event {
    (events.iter())
        .find(|e| {
            matches!(
                e.kind,
                EventKind::TaskCompleted | EventKind::TaskFailed | EventKind::TaskCancelled
            )
        })
        .unwrap_or_else(|| panic!("no terminal frame: {events:?}"))
}

fn routes_tried(events: &[Event]) -> Option<Value> {
    let record = text(terminal(events), "routes_tried")?;
    Some(serde_json::from_str(record).expect("one JSON array as text"))
}

fn entry(index: usize, via: &str, model: &str, left: Option<(&str, &str)>) -> Value {
    json!({
        "index": index, "via": via, "protocol": "acp", "model": model,
        "left": left.map(|(class, _)| class), "at": left.map(|(_, at)| at),
    })
}

const SEATS: &str = "nika: listed\nmodel: openai/gpt-6-astra\npermits: {}\nrun:\n  access:\n    \
    via: codex\n    protocol: acp\n    fallback:\n      - { via: claude-code, protocol: acp, \
    model: anthropic/claude-sonnet-4-6 }\ntasks:\n  write:\n    agent: { prompt: \"write the \
    brief\" }\n";

/// One run of [`SEATS`] with the codex seat answering `codex` and claude-code serving, over
/// `probes`: whether it succeeded, the events, and what each seat was asked.
async fn run_seats(
    tag: &str,
    codex: Answer,
    probes: &[ProviderProbe],
) -> (
    bool,
    Vec<Event>,
    Vec<(String, Option<String>)>,
    Vec<(String, Option<String>)>,
) {
    run_listed(tag, SEATS, codex, probes).await
}

/// [`run_seats`] of `yaml`, an `agent:` whose routes are the codex and claude-code seats.
async fn run_listed(
    tag: &str,
    yaml: &str,
    codex: Answer,
    probes: &[ProviderProbe],
) -> (
    bool,
    Vec<Event>,
    Vec<(String, Option<String>)>,
    Vec<(String, Option<String>)>,
) {
    run_with(tag, yaml, (Seat::new(codex), probes), |runtime| runtime).await
}

/// [`run_listed`] with the codex seat `codex`, the runtime as `shaped` leaves it.
async fn run_with(
    tag: &str,
    yaml: &str,
    (codex, probes): (Arc<Seat>, &[ProviderProbe]),
    shaped: impl FnOnce(Seated) -> Seated,
) -> (
    bool,
    Vec<Event>,
    Vec<(String, Option<String>)>,
    Vec<(String, Option<String>)>,
) {
    let project = Project::new(tag);
    let wf = parse(yaml);
    let plan = plan(&wf, probes);
    assert!(plan.is_admitted(), "{:?}", plan.refusal());
    let claude = Seat::new(Answer::Serves);
    let runtime = runtime(&project.0, MockProvider::new("mock"))
        .with_harness_backend(codex.clone(), "codex".into())
        .and_then(|rt| rt.with_harness_backend(claude.clone(), "claude-code".into()))
        .expect("seated")
        .with_access_plan(plan);
    let runtime = shaped(runtime);
    let mut sink = VecSink::new();
    let report = nika_check::check(&wf);
    let outcome = runtime
        .run(&wf, &report, &mut DeterministicStamper::new(), &mut sink)
        .await
        .expect("the run settles");
    (
        outcome.ok,
        sink.into_events(),
        codex.asked(),
        claude.asked(),
    )
}

fn both_seats() -> [ProviderProbe; 2] {
    [
        harness("codex", "openai"),
        harness("claude-code", "anthropic"),
    ]
}

#[tokio::test]
async fn a_session_refused_before_its_prompt_hands_the_task_to_the_alternative() {
    let (ok, events, codex, claude) =
        run_seats("before-prompt", Answer::RefusesBeforePrompt, &both_seats()).await;
    assert!(ok, "{events:?}");
    assert_eq!(codex.len(), 1, "the selection was asked once");
    assert_eq!(
        claude,
        [("write the brief".to_owned(), Some(SPARE.to_owned()))],
        "the alternative asks its own model"
    );
    assert_eq!(text(terminal(&events), "access_id"), Some("claude-code"));
    assert_eq!(
        routes_tried(&events),
        Some(json!([
            entry(0, "codex", MODEL, Some(("not_offered", "session"))),
            entry(1, "claude-code", SPARE, None),
        ]))
    );
}

#[tokio::test]
async fn a_route_refused_at_launch_is_passed_and_never_asked() {
    // This machine has no codex adapter: the launch refuses the selection, not the run.
    let probes = [harness("claude-code", "anthropic")];
    let (ok, events, codex, claude) = run_seats("launch", Answer::Serves, &probes).await;
    assert!(ok, "{events:?}");
    assert!(
        codex.is_empty(),
        "no direct CLI or other path answers in its place"
    );
    assert_eq!(claude.len(), 1);
    assert_eq!(
        routes_tried(&events),
        Some(json!([
            entry(0, "codex", MODEL, Some(("unreachable", "launch"))),
            entry(1, "claude-code", SPARE, None),
        ]))
    );
}

#[tokio::test]
async fn no_failure_once_the_prompt_went_out_ever_hands_over() {
    for (tag, answer) in [
        ("after-output", Answer::FailsAfterOutput),
        ("turn", Answer::FailsTurn),
        ("dies", Answer::Dies),
    ] {
        let (ok, events, codex, claude) = run_seats(tag, answer, &both_seats()).await;
        assert!(!ok, "{tag}: {events:?}");
        assert_eq!(codex.len(), 1, "{tag}");
        assert!(
            claude.is_empty(),
            "{tag}: the same work is never paid twice"
        );
        assert_eq!(terminal(&events).kind, EventKind::TaskFailed, "{tag}");
        assert_eq!(
            routes_tried(&events),
            Some(json!([entry(0, "codex", MODEL, None)])),
            "{tag}"
        );
    }
}

/// A seat's rate limit on a route that names an alternative (#2458 with spec 01 §run, Declared
/// alternatives): the retry waits on the route in force until the limit lifts, and the chain
/// never moves on, since the prompt went out there. A limit that lifts past the retry's longest
/// wait is not retried, says why, and does not hand over either.
#[tokio::test]
async fn a_rate_limited_route_waits_within_the_route_before_the_chain_moves_on() {
    let yaml = SEATS.replace(
        "  write:\n",
        "  write:\n    retry: { max_attempts: 2, backoff_ms: 1000, backoff_max_ms: 60000 }\n",
    );
    let codex = Seat::script(vec![Answer::RateLimited(30), Answer::Serves]);
    let (ok, events, asked, claude) =
        run_with("rate-within", &yaml, (codex, &both_seats()), |rt| rt).await;
    assert!(ok, "{events:?}");
    assert_eq!(asked.len(), 2, "retried on the route in force");
    assert!(claude.is_empty(), "the alternative is never asked");
    let retried: Vec<&Event> = (events.iter())
        .filter(|e| e.kind == EventKind::TaskRetrying)
        .collect();
    assert_eq!(retried.len(), 1);
    let delay = (retried[0].fields.iter())
        .find_map(|f| match (&*f.key, &f.value) {
            ("delay_ms", FieldValue::Int(ms)) => Some(*ms),
            _ => None,
        })
        .expect("a delay");
    // The run's clock was read when the runtime was built, the reset a moment later.
    assert!(
        (25_000..=35_000).contains(&delay),
        "the retry waits until the limit lifts, not the backoff: {delay}"
    );
    assert_eq!(text(terminal(&events), "access_id"), Some("codex"));
    assert_eq!(
        routes_tried(&events),
        Some(json!([entry(0, "codex", MODEL, None)]))
    );
    let codex = Seat::new(Answer::RateLimited(6 * 86_400));
    let (ok, events, asked, claude) =
        run_with("rate-beyond", &yaml, (codex, &both_seats()), |rt| rt).await;
    assert!(!ok, "{events:?}");
    assert_eq!(asked.len(), 1, "not retried");
    assert!(claude.is_empty(), "the alternative is never asked");
    let message = text(terminal(&events), "detail").unwrap_or_default();
    assert!(
        message.contains("not retried: the seat's limit lifts at")
            && message.contains("(backoff_max_ms 60000)"),
        "{message}"
    );
    assert_eq!(
        routes_tried(&events),
        Some(json!([entry(0, "codex", MODEL, None)]))
    );
}

/// A seat whose turn ran and whose agent moved the applied model during it fails the task on
/// that route: its refusal came after the prompt, so the alternative is never asked, and the
/// record leaves the route with no class (spec 01 §run, When none does: a turn that emitted
/// anything).
#[tokio::test]
async fn an_agent_whose_seat_moved_its_selection_during_the_turn_never_hands_over() {
    let (ok, events, codex, claude) = run_seats("moved", Answer::MovesMidTurn, &both_seats()).await;
    assert!(!ok, "{events:?}");
    assert_eq!(codex.len(), 1, "the selection's turn ran once");
    assert!(claude.is_empty(), "the alternative is never asked");
    assert_eq!(terminal(&events).kind, EventKind::TaskFailed);
    assert_eq!(
        routes_tried(&events),
        Some(json!([entry(0, "codex", MODEL, None)]))
    );
}

/// The operator's Stop, asked while the codex session is set up, ends the task on that route
/// though its session then refuses the selection before any prompt: a Stop that comes before
/// the refusal hands nothing over, so the claude-code alternative never gets a prompt, and the
/// record leaves codex with no class (spec 01 §run · When none does: a cancel).
#[tokio::test]
async fn a_stop_while_the_session_is_set_up_never_hands_over() {
    let operator = CancelCtx::new();
    let codex = Seat::stopping(&operator, Answer::RefusesBeforePrompt);
    let (ok, events, codex, claude) = run_with("stop", SEATS, (codex, &both_seats()), |rt| {
        rt.with_cancel(operator.clone())
    })
    .await;
    assert!(!ok, "{events:?}");
    assert!(operator.is_cancelled());
    assert_eq!(codex.len(), 1, "the selection's session was set up once");
    assert!(
        claude.is_empty(),
        "no prompt reaches the alternative after a Stop"
    );
    assert_eq!(
        routes_tried(&events),
        Some(json!([entry(0, "codex", MODEL, None)]))
    );
}

/// The terminal frame of task `id`.
fn terminal_of<'e>(events: &'e [Event], id: &str) -> &'e Event {
    (events.iter())
        .filter(|e| matches!(e.kind, EventKind::TaskCompleted | EventKind::TaskFailed))
        .find(|e| text(e, "task") == Some(id))
        .unwrap_or_else(|| panic!("no terminal frame for {id}: {events:?}"))
}

/// A seat whose session refuses the selection before any prompt only once the run's standing
/// world changed: a read of its wave found the change while this session was set up.
struct HeldSeat {
    world: nika_builtin::StandingWorld,
    asked: Mutex<usize>,
}

impl DynAgentBackend for HeldSeat {
    fn run_agent_boxed(
        &self,
        _request: HarnessRequest,
    ) -> Pin<Box<dyn Future<Output = Result<HarnessEventStream, HarnessError>> + Send + '_>> {
        *self.asked.lock().expect("asked") += 1;
        Box::pin(async move {
            for _ in 0..10_000 {
                if self.world.has_changed() {
                    break;
                }
                tokio::task::yield_now().await;
            }
            assert!(self.world.has_changed(), "the read beside it ran");
            Err(HarnessError::Selection {
                reason: "the session offers no such model".to_owned(),
                selection: None,
            })
        })
    }
}

/// `write` on the codex and claude-code seats beside `look`, a read of a file a standing record
/// holds, in one wave.
const HELD: &str = "nika: held-list\nmodel: openai/gpt-6-astra\npermits:\n  tools: [\"nika:read\"]\n  \
    fs: { read: [\"./data/**\"] }\nrun:\n  access:\n    via: codex\n    protocol: acp\n    \
    fallback:\n      - { via: claude-code, protocol: acp, model: anthropic/claude-sonnet-4-6 }\n\
    tasks:\n  write:\n    agent: { prompt: \"write the brief\" }\n  look:\n    invoke: { tool: \
    \"nika:read\", args: { path: \"./data/notes.txt\" } }\n";

/// A run held to a standing consent record whose world a read beside the task found changed
/// while its route's session was set up: that session's refusal before the prompt hands nothing
/// over, since a changed world stops the run (spec 13 `world_changed`), and the record leaves
/// codex with no class. No operator token is handed: the record alone stops the run.
#[tokio::test]
async fn a_changed_world_keeps_the_task_on_the_route_in_force() {
    let project = Project::new("world");
    let root = project.0.clone();
    std::fs::create_dir_all(root.join("data")).expect("data");
    std::fs::write(root.join("data/notes.txt"), b"beta\n").expect("notes");
    let mut inventory = nika_builtin::Inventory::new();
    inventory.insert_bytes("data/notes.txt", b"alpha\n");
    let reach = ["./data/**".to_owned()];
    let world = nika_builtin::StandingWorld::enforce(root.clone(), &reach, inventory, [])
        .expect("a reach this build judges");
    assert!(world.try_pass(), "a gate passed on the record");
    let wf = parse(HELD);
    let plane = nika_builtin::BuiltinDispatcher::new(
        Arc::new(nika_fs::AnchoredFs::new(root.clone())),
        Arc::new(nika_kernel_mock::MockHttp::new()),
        Arc::new(MockClock::new()),
        Arc::new(nika_builtin::NullEmitter::default()),
        Arc::new(nika_builtin::NonInteractive::default()),
        Arc::new(nika_builtin::NoWorkflow::default()),
    )
    .with_fs_boundary(crate::compose::fs_boundary_of(&wf))
    .with_standing_world(&world);
    let invoke = Arc::new(InvokeVerb::new(Arc::new(plane)));
    let codex = Arc::new(HeldSeat {
        world: world.clone(),
        asked: Mutex::new(0),
    });
    let claude = Seat::new(Answer::Serves);
    let registry =
        nika_providers::ProviderRegistry::without_http(nika_providers::ProvidersConfig::new());
    let config = RuntimeConfig::default()
        .with_sandbox_root(root.clone())
        .with_standing_world(world.clone());
    let runtime = Runtime::new(
        ExecVerb::new(Arc::new(MockShell::new())),
        Arc::clone(&invoke),
        InferVerb::new(Arc::new(registry), "mock/echo"),
        AgentVerb::new(
            Arc::new(MockProvider::new("mock")),
            invoke,
            Arc::new(MockToolDefinitionProvider::new()),
            MODEL,
        ),
        MockClock::new(),
        config,
    )
    .with_harness_backend(codex.clone(), "codex".into())
    .and_then(|rt| rt.with_harness_backend(claude.clone(), "claude-code".into()))
    .expect("seated")
    .with_access_plan(plan(&wf, &both_seats()));
    let mut sink = VecSink::new();
    let report = nika_check::check(&wf);
    let outcome = runtime
        .run(&wf, &report, &mut DeterministicStamper::new(), &mut sink)
        .await
        .expect("the run settles");
    let events = sink.into_events();
    assert!(world.has_changed());
    assert_eq!(
        outcome.records["look"]
            .error
            .as_ref()
            .map(|e| e.code.as_str()),
        Some("NIKA-SEC-010"),
        "the read found the world changed"
    );
    assert_eq!(*codex.asked.lock().expect("asked"), 1);
    assert!(claude.asked().is_empty(), "the alternative is never asked");
    let write = terminal_of(&events, "write");
    let record = text(write, "routes_tried").expect("a list records");
    assert_eq!(
        serde_json::from_str::<Value>(record).expect("JSON text"),
        json!([entry(0, "codex", MODEL, None)])
    );
}

/// The run's cost cap crossed while a route is in force keeps the task there: a failure that
/// served nothing hands the task to the next route only while the ledger has not tripped (spec 01
/// §run · When none does: a cost cap). The mock models price no turn, so the ledger is crossed
/// by hand, as a sibling's debit would cross it.
#[test]
fn a_crossed_cost_cap_keeps_the_task_on_the_route_in_force() {
    use nika_types::access::{RouteLeft, RouteLeftAt};
    let project = Project::new("tripped");
    let wf = parse(SEATS);
    let plan = plan(&wf, &both_seats());
    let task = &wf.tasks[0].value;
    let runtime = runtime(&project.0, MockProvider::new("mock")).with_access_plan(plan.clone());
    let failed = || crate::dispatch::FailedDispatch {
        record: nika_dataflow::TaskErrorRecord::new(
            "NIKA-INFER-001",
            "harness refused: the session offers no such model",
            false,
        ),
        operator_cancelled: false,
        retry_forbidden: false,
        cost_usd: None,
        cost_source: None,
        cost_unpriced: None,
        unpriced_inner_calls: 0,
        evidence: None,
        access: None,
        usage: None,
        access_refused: None,
        child: None,
        served_nothing: Some((RouteLeft::NotOffered, RouteLeftAt::Session)),
    };
    for (spent, hands_over) in [(0.004, true), (0.02, false)] {
        let ledger = crate::ledger::RunLedger::new(Some(0.01));
        ledger.debit(Some("sibling"), Some(spent), false);
        assert_eq!(ledger.tripped(), !hands_over, "${spent}");
        let walk = Mutex::new(nika_providers::RouteWalk::of(
            Some(&plan),
            "write",
            Some(MODEL),
        ));
        let (mut cost, mut unpriced, mut calls) = (None, None, Vec::new());
        let settled = runtime.after_failed_attempt(
            (task, &walk, 1, "write"),
            failed(),
            &ledger,
            (&mut cost, &mut unpriced, &mut calls),
        );
        let walk = walk.into_inner().expect("walk");
        if hands_over {
            assert!(matches!(settled, Ok(None)), "${spent}: hands over");
            assert_eq!(walk.route(), 1);
        } else {
            let Err(failed) = settled else {
                panic!("${spent}: the task fails on codex");
            };
            assert_eq!(failed.record.code, "NIKA-INFER-001", "the route's own code");
            assert_eq!(walk.route(), 0);
            let record: Value =
                serde_json::from_str(&walk.record().expect("a list records")).expect("JSON");
            assert_eq!(record, json!([entry(0, "codex", MODEL, None)]));
        }
    }
}

const INFER_SEATS: &str = "nika: listed-infer\nmodel: openai/gpt-6-astra\npermits: {}\nrun:\n  \
    access:\n    via: codex\n    protocol: acp\n    fallback:\n      - { via: claude-code, \
    protocol: acp, model: anthropic/claude-sonnet-4-6 }\ntasks:\n  write:\n    infer:\n      \
    prompt: \"write the brief\"\n";

/// One run of `yaml`, an `infer:` over the ACP one-shot of a codex seat with a claude-code
/// alternative, every session answered by `seat` (one lent transport serves both routes, so the
/// model of each request says which route it was): whether it succeeded, the events, and what
/// each session was asked.
async fn run_infer_seats(
    tag: &str,
    yaml: &str,
    seat: Arc<Seat>,
) -> (bool, Vec<Event>, Vec<(String, Option<String>)>) {
    let project = Project::new(tag);
    let wf = parse(yaml);
    let plan = plan_for(&wf, &both_seats(), VerbNeeds::new(true, false));
    assert!(plan.is_admitted(), "{:?}", plan.refusal());
    let invoke = Arc::new(InvokeVerb::new(Arc::new(MockToolExecutor::new())));
    let infer = InferVerb::new(
        Arc::new(nika_providers::ProviderRegistry::without_http(
            nika_providers::ProvidersConfig::new(),
        )),
        MODEL,
    )
    .with_acp_transport(seat.clone() as Arc<dyn DynAgentBackend>);
    let runtime: Seated = Runtime::new(
        ExecVerb::new(Arc::new(MockShell::new())),
        Arc::clone(&invoke),
        infer,
        AgentVerb::new(
            Arc::new(MockProvider::new("mock")),
            invoke,
            Arc::new(MockToolDefinitionProvider::new()),
            MODEL,
        ),
        MockClock::new(),
        RuntimeConfig::default().with_sandbox_root(project.0.clone()),
    )
    .with_access_plan(plan);
    let mut sink = VecSink::new();
    let report = nika_check::check(&wf);
    let outcome = runtime
        .run(&wf, &report, &mut DeterministicStamper::new(), &mut sink)
        .await
        .expect("the run settles");
    (outcome.ok, sink.into_events(), seat.asked())
}

/// An ACP `infer:` whose one-shot turn ran and whose agent moved the applied model during it
/// never hands over: the claude-code alternative's model is never asked.
#[tokio::test]
async fn an_acp_infer_whose_turn_moved_its_selection_never_hands_over() {
    let seat = Seat::new(Answer::MovesMidTurn);
    let (ok, events, asked) = run_infer_seats("infer-moved", INFER_SEATS, seat).await;
    assert!(!ok, "{events:?}");
    let models: Vec<Option<String>> = asked.into_iter().map(|(_, model)| model).collect();
    let detail = text(terminal(&events), "detail");
    assert_eq!(
        models,
        [Some(MODEL.to_owned())],
        "one turn, on codex: {detail:?}"
    );
    assert_eq!(
        routes_tried(&events),
        Some(json!([entry(0, "codex", MODEL, None)]))
    );
}

/// A `schema:` re-ask is a fresh one-shot session on the same route: a selection that session
/// refuses before its own prompt comes after the task's first prompt was answered there, so it
/// never hands over either.
#[tokio::test]
async fn an_acp_infer_whose_schema_re_ask_meets_a_refused_selection_never_hands_over() {
    let yaml = INFER_SEATS.replace(
        "prompt: \"write the brief\"\n",
        "prompt: \"write the brief\"\n      schema: { type: object, required: [a], properties: \
         { a: { type: string } } }\n",
    );
    let seat = Seat::script(vec![
        Answer::Says("not an object"),
        Answer::RefusesBeforePrompt,
        Answer::Says("{\"a\": \"from the alternative\"}"),
    ]);
    let (ok, events, asked) = run_infer_seats("infer-reask", &yaml, seat).await;
    assert!(!ok, "{events:?}");
    let models: Vec<Option<String>> = asked.into_iter().map(|(_, model)| model).collect();
    assert_eq!(
        models,
        [Some(MODEL.to_owned()), Some(MODEL.to_owned())],
        "the answer and its re-ask, on codex alone"
    );
    assert_eq!(
        routes_tried(&events),
        Some(json!([entry(0, "codex", MODEL, None)]))
    );
}

/// The receipts the terminal frame keeps for the routes the task left (`route_receipts`).
fn receipts(events: &[Event]) -> Option<Value> {
    let text = text(terminal(events), "route_receipts")?;
    Some(serde_json::from_str(text).expect("one JSON array as text"))
}

/// A route whose session was sent the model and refused the selection before the prompt keeps
/// what it was sent and what it reported back, on its own receipt, apart from the route that
/// served (spec 01 §run · « Four facts », kept for each route tried; 17 §Routes tried), for an
/// `agent:` and an `infer:` alike.
#[tokio::test]
async fn a_route_left_keeps_what_its_session_was_sent_and_reported() {
    let codex_model = json!({
        "requested": MODEL, "option": "model", "transmitted": "gpt-6-astra",
        "configured": "gpt-5-mini", "configured_source": "confirmed_selection",
    });
    let (ok, events, _, claude) =
        run_seats("read-back", Answer::RefusesTheReadBack, &both_seats()).await;
    assert!(ok, "{events:?}");
    assert_eq!(claude.len(), 1, "the alternative served");
    let left = receipts(&events).expect("the route left keeps its receipt");
    let [codex] = left.as_array().expect("an array").as_slice() else {
        panic!("one route left: {left}");
    };
    assert_eq!(
        (&codex["index"], &codex["access_id"]),
        (&json!(0), &json!("codex"))
    );
    assert_eq!(codex["access_selection"]["model"], codex_model, "{codex}");
    let own: Value = serde_json::from_str(
        text(terminal(&events), "access_selection").expect("the serving route's own receipt"),
    )
    .expect("JSON");
    assert_eq!(
        own["model"]["requested"], SPARE,
        "never codex's facts: {own}"
    );
    assert_eq!(own["model"]["transmitted"], Value::Null, "{own}");
    // The same on an `infer:` over the ACP one-shot: one lent transport serves both routes.
    let seat = Seat::script(vec![Answer::RefusesTheReadBack, Answer::Says("the brief")]);
    let (ok, events, asked) = run_infer_seats("infer-read-back", INFER_SEATS, seat).await;
    assert!(ok, "{events:?}");
    assert_eq!(asked.len(), 2, "codex refused, claude-code served");
    let left = receipts(&events).expect("the route left keeps its receipt");
    assert_eq!(left[0]["access_selection"]["model"], codex_model, "{left}");
}

/// A model only a render decides (the output of the task before it) is named on the record of
/// the route that served it on its first attempt (spec 17 §Routes tried, `model`: the model
/// asked of it), never `null`.
#[tokio::test]
async fn a_first_answer_records_the_model_its_render_decided() {
    let project = Project::new("decided");
    let wf = parse(
        "nika: decided\npermits: { exec: [\"true\"] }\nrun:\n  access:\n    via: codex\n    \
         protocol: acp\n    fallback:\n      - { via: claude-code, protocol: acp, model: \
         anthropic/claude-sonnet-4-6 }\ntasks:\n  pick:\n    exec: { command: [\"true\"] }\n  \
         write:\n    with: { m: \"${{ tasks.pick.output }}\" }\n    agent: { prompt: \"write \
         the brief\", model: \"${{ with.m }}\" }\n",
    );
    let task = &wf.tasks[1].value;
    let selection = nika_schema::selection::Selection::of_task(&wf, task).expect("a model task");
    let alternatives = (selection.alternatives().into_iter())
        .map(|(route, model)| (route, model.map(str::to_owned)))
        .collect();
    let asked = (selection.requirement(&std::collections::BTreeMap::new())).expect("literal");
    let ask = RouteAsk::new(Vec::new(), VerbNeeds::new(false, true))
        .asking(asked)
        .with_alternatives(alternatives);
    let plan = ExecutionAccessPlan::resolve(Some(&ask), &[], &both_seats(), None);
    assert!(plan.is_admitted(), "{:?}", plan.refusal());
    let invoke = Arc::new(InvokeVerb::new(Arc::new(MockToolExecutor::new())));
    let registry =
        nika_providers::ProviderRegistry::without_http(nika_providers::ProvidersConfig::new());
    let codex = Seat::new(Answer::Serves);
    let runtime: Seated = Runtime::new(
        ExecVerb::new(Arc::new(MockShell::new().enqueue_ok(MODEL))),
        Arc::clone(&invoke),
        InferVerb::new(Arc::new(registry), "mock/echo"),
        AgentVerb::new(
            Arc::new(MockProvider::new("mock")),
            invoke,
            Arc::new(MockToolDefinitionProvider::new()),
            MODEL,
        ),
        MockClock::new(),
        RuntimeConfig::default().with_sandbox_root(project.0.clone()),
    );
    let runtime = (runtime.with_harness_backend(codex.clone(), "codex".into()))
        .expect("seated")
        .with_access_plan(plan);
    let mut sink = VecSink::new();
    let report = nika_check::check(&wf);
    let outcome = runtime
        .run(&wf, &report, &mut DeterministicStamper::new(), &mut sink)
        .await
        .expect("the run settles");
    let events = sink.into_events();
    assert!(outcome.ok, "{events:?}");
    assert_eq!(codex.asked().len(), 1, "codex served on its first attempt");
    let write = terminal_of(&events, "write");
    let record: Value =
        serde_json::from_str(text(write, "routes_tried").expect("a list records")).expect("JSON");
    assert_eq!(record, json!([entry(0, "codex", MODEL, None)]));
}

#[tokio::test]
async fn a_list_with_no_admissible_route_refuses_the_run() {
    let wf = parse(SEATS);
    let plan = plan(&wf, &[]);
    assert!(!plan.is_admitted(), "no route of the list can be admitted");
    // Every adapter is absent: the list is refused as its selection alone is (NIKA-1803).
    let Some(nika_providers::PlanRefusal::Pin(nika_providers::PinRefusal::Unavailable { message })) =
        plan.refusal()
    else {
        panic!("one refusal for the list: {:?}", plan.refusal());
    };
    for named in [
        "no route of the `fallback:` list",
        "the selection:",
        "fallback[0]:",
    ] {
        assert!(message.contains(named), "{named}: {message}");
    }
}

#[tokio::test]
async fn a_task_without_a_list_records_no_routes() {
    let project = Project::new("bare");
    let wf = parse(
        "nika: bare\nmodel: openai/gpt-6-astra\npermits: {}\nrun:\n  access: { via: codex, \
         protocol: acp }\ntasks:\n  write:\n    agent: { prompt: \"write the brief\" }\n",
    );
    let codex = Seat::new(Answer::RefusesBeforePrompt);
    let runtime = runtime(&project.0, MockProvider::new("mock"))
        .with_harness_backend(codex.clone(), "codex".into())
        .expect("seated")
        .with_access_plan(plan(&wf, &both_seats()));
    let mut sink = VecSink::new();
    let report = nika_check::check(&wf);
    let outcome = runtime
        .run(&wf, &report, &mut DeterministicStamper::new(), &mut sink)
        .await
        .expect("the run settles");
    let events = sink.into_events();
    assert!(!outcome.ok, "fallback: none never substitutes");
    assert_eq!(routes_tried(&events), None);
}

const APIS: &str = "nika: listed-api\nmodel: openai/gpt-6-astra\npermits: {}\ntasks:\n  write:\n    \
    agent:\n      prompt: \"write the brief\"\n      access:\n        via: openai\n        \
    protocol: api\n        fallback:\n          - { via: openrouter, protocol: api, model: \
    openrouter/openai/gpt-6-astra }\n";

/// One run of [`APIS`] whose first request meets `first`, the next one answered.
async fn run_apis(tag: &str, first: ProviderError) -> (bool, Vec<Event>, Vec<String>) {
    let project = Project::new(tag);
    let wf = parse(APIS);
    let plan = api_plan(&wf);
    let provider = MockProvider::new("mock")
        .enqueue_error(first)
        .enqueue_text("done");
    let runtime = runtime(&project.0, provider.clone()).with_access_plan(plan);
    let mut sink = VecSink::new();
    let report = nika_check::check(&wf);
    let outcome = runtime
        .run(&wf, &report, &mut DeterministicStamper::new(), &mut sink)
        .await
        .expect("the run settles");
    let models = (provider.captured_requests().into_iter())
        .map(|request| request.model)
        .collect();
    (outcome.ok, sink.into_events(), models)
}

/// The plan of `wf`'s one task `write` on its own API route, `openai`, with its `openrouter`
/// alternative, both keys set.
fn api_plan(wf: &RawWorkflow) -> ExecutionAccessPlan {
    let probes = [
        api("openai", "OPENAI_API_KEY"),
        api("openrouter", "OPENROUTER_API_KEY"),
    ];
    let task = &wf.tasks[0].value;
    let selection = nika_schema::selection::Selection::of_task(wf, task).expect("a model task");
    let alternatives = (selection.alternatives().into_iter())
        .map(|(route, model)| (route, model.map(str::to_owned)))
        .collect();
    let asked = selection
        .requirement(&std::collections::BTreeMap::new())
        .expect("literal");
    let ask = RouteAsk::new(
        vec![ModelNeed::new(MODEL, false, true)],
        VerbNeeds::new(false, true),
    )
    .asking(asked)
    .with_alternatives(alternatives);
    let plan = ExecutionAccessPlan::resolve(None, &[("write".to_owned(), ask)], &probes, None);
    assert!(plan.is_admitted(), "{:?}", plan.refusal());
    plan
}

fn refused(status: u16, code: Option<&str>) -> ProviderError {
    ProviderError::HttpResponse {
        details: ProviderHttpError::new(status, code, None, None),
    }
}

#[tokio::test]
async fn a_first_request_refused_as_a_spent_quota_hands_over_to_the_next_api() {
    let (ok, events, models) = run_apis("quota", refused(429, Some("insufficient_quota"))).await;
    assert!(ok, "{events:?}");
    assert_eq!(models.len(), 2, "one request per route: {models:?}");
    assert_ne!(models[0], models[1], "the alternative asks its own model");
    let record = routes_tried(&events).expect("a list records");
    assert_eq!(record[0]["left"], "quota");
    assert_eq!(record[0]["at"], "first_request");
    assert_eq!(record[0]["via"], "openai");
    assert_eq!(record[1]["via"], "openrouter");
    assert_eq!(record[1]["model"], "openrouter/openai/gpt-6-astra");
    assert_eq!(record[1]["left"], Value::Null);
    assert_eq!(record.as_array().map(Vec::len), Some(2));
    // The route left keeps its own receipt, apart; the terminal's own stamps are the one that
    // served (spec 01 §run · Four facts, kept apart).
    assert_eq!(text(terminal(&events), "access_id"), Some("openrouter"));
    let receipts: Value = text(terminal(&events), "route_receipts")
        .map(|text| serde_json::from_str(text).expect("one JSON array as text"))
        .expect("the route left keeps its receipt");
    let [left] = receipts.as_array().expect("an array").as_slice() else {
        panic!("one route left: {receipts}");
    };
    assert_eq!(
        (&left["index"], &left["access_id"], &left["access"]),
        (&json!(0), &json!("openai"), &json!("api")),
        "{left}"
    );
}

/// Each `for_each` iteration walks the list from its first route and its row carries its own
/// `routes_tried`; the receipts of the routes any iteration left ride the task's own frame, each
/// naming its iteration, and never a row (spec 17 §Per-item evidence lists `routes_tried` alone
/// for a row; §Routes tried: the terminal carries no `routes_tried` inside a `for_each`).
#[tokio::test]
async fn each_for_each_row_names_its_routes_and_the_frame_keeps_the_receipts() {
    let project = Project::new("fan");
    let wf = parse(
        &APIS
            .replace(
                "  write:\n",
                "  write:\n    for_each: { items: [\"a\", \"b\"], max_parallel: 1 }\n",
            )
            .replace("write the brief", "write ${{ item }}"),
    );
    let provider = MockProvider::new("mock")
        .enqueue_error(refused(429, Some("insufficient_quota")))
        .enqueue_text("first")
        .enqueue_text("second");
    let runtime = runtime(&project.0, provider.clone()).with_access_plan(api_plan(&wf));
    let mut sink = VecSink::new();
    let report = nika_check::check(&wf);
    let outcome = runtime
        .run(&wf, &report, &mut DeterministicStamper::new(), &mut sink)
        .await
        .expect("the run settles");
    let events = sink.into_events();
    assert!(outcome.ok, "{events:?}");
    assert_eq!(
        provider.captured_requests().len(),
        3,
        "a: two routes, b: one"
    );
    let frame = terminal(&events);
    let rows: Value = serde_json::from_str(text(frame, "items").expect("the rows")).expect("JSON");
    let api = |index: usize, via: &str, model: &str, left: Option<(&str, &str)>| {
        json!({
            "index": index, "via": via, "protocol": "api", "model": model,
            "left": left.map(|(class, _)| class), "at": left.map(|(_, at)| at),
        })
    };
    assert_eq!(
        rows[0]["routes_tried"],
        json!([
            api(0, "openai", MODEL, Some(("quota", "first_request"))),
            api(1, "openrouter", "openrouter/openai/gpt-6-astra", None),
        ]),
        "{rows}"
    );
    assert_eq!(
        rows[1]["routes_tried"],
        json!([api(0, "openai", MODEL, None)]),
        "the next item starts on the first route again: {rows}"
    );
    for row in rows.as_array().expect("rows") {
        assert!(row.get("route_receipts").is_none(), "never on a row: {row}");
    }
    assert_eq!(text(frame, "routes_tried"), None, "the frame carries none");
    let left: Value =
        serde_json::from_str(text(frame, "route_receipts").expect("on the frame")).expect("JSON");
    let [receipt] = left.as_array().expect("an array").as_slice() else {
        panic!("one route left, by item a: {left}");
    };
    assert_eq!(
        (
            &receipt["iteration"],
            &receipt["index"],
            &receipt["access_id"]
        ),
        (&json!(0), &json!(0), &json!("openai")),
        "{receipt}"
    );
}

#[tokio::test]
async fn a_refusal_only_its_status_names_never_hands_over() {
    let (ok, events, models) = run_apis("untyped", refused(403, None)).await;
    assert!(!ok, "{events:?}");
    assert_eq!(
        models.len(),
        1,
        "the alternative is never asked: {models:?}"
    );
    let record = routes_tried(&events).expect("a list records");
    assert_eq!(record.as_array().map(Vec::len), Some(1));
    assert_eq!(record[0]["left"], Value::Null);
}

/// Within a list, a route that does not offer what the file asks (a route id no one knows here,
/// a protocol that can never reach it, a tier it binds no control for) served nothing: the
/// launch reports it and the task starts on the next route (spec 01 §run · Declared
/// alternatives, « At launch »; 17 §Routes tried, `unreachable`, `not_offered`). The same
/// selection without a list is refused as it always was, and so is an operator's `--access`
/// that names another route than the file's.
#[tokio::test]
async fn a_route_that_does_not_offer_what_the_file_asks_is_passed_at_launch() {
    let tiered = "nika: tiered\nmodel: openai/gpt-6-astra\npermits: {}\nrun:\n  access:\n    \
        via: claude-code\n    protocol: acp\n    service_tier: fast\n    fallback:\n      - { \
        via: codex, protocol: acp }\ntasks:\n  write:\n    agent: { prompt: \"write the brief\" \
        }\n";
    let cases = [
        (
            SEATS.replace("via: codex", "via: nosuch-route"),
            "nosuch-route",
            "unreachable",
            "claude-code",
            SPARE,
        ),
        (
            SEATS.replace("via: codex", "via: openai"),
            "openai",
            "not_offered",
            "claude-code",
            SPARE,
        ),
        (
            tiered.to_owned(),
            "claude-code",
            "not_offered",
            "codex",
            MODEL,
        ),
    ];
    for (yaml, left, class, served, model) in cases {
        let (ok, events, codex, claude) =
            run_listed(left, &yaml, Answer::Serves, &both_seats()).await;
        assert!(ok, "{left}: {events:?}");
        let asked = if served == "codex" { codex } else { claude };
        assert_eq!(asked.len(), 1, "{left}: the next route serves");
        assert_eq!(text(terminal(&events), "access_id"), Some(served), "{left}");
        assert_eq!(
            routes_tried(&events),
            Some(json!([
                entry(0, left, MODEL, Some((class, "launch"))),
                entry(1, served, model, None),
            ])),
            "{left}"
        );
    }
    for selection in ["via: nosuch-route", "via: openai"] {
        let bare = format!(
            "nika: bare\nmodel: openai/gpt-6-astra\npermits: {{}}\nrun:\n  access: {{ {selection}, \
             protocol: acp }}\ntasks:\n  write:\n    agent: {{ prompt: \"write the brief\" }}\n"
        );
        let plan = plan(&parse(&bare), &both_seats());
        assert!(
            !plan.is_admitted(),
            "{selection}: a single route keeps its refusal"
        );
    }
    let wf = parse(SEATS);
    let task = &wf.tasks[0].value;
    let selection = nika_schema::selection::Selection::of_task(&wf, task).expect("a model task");
    let alternatives = (selection.alternatives().into_iter())
        .map(|(route, model)| (route, model.map(str::to_owned)))
        .collect();
    let asked = (selection.requirement(&std::collections::BTreeMap::new())).expect("literal");
    let ask = RouteAsk::new(
        vec![ModelNeed::new(MODEL, false, true)],
        VerbNeeds::new(false, true),
    )
    .asking(asked)
    .with_alternatives(alternatives);
    let pinned = ExecutionAccessPlan::resolve(Some(&ask), &[], &both_seats(), Some("claude-code"));
    assert!(
        matches!(
            pinned.refusal(),
            Some(nika_providers::PlanRefusal::Pin(
                nika_providers::PinRefusal::PinUnsatisfied { .. }
            ))
        ),
        "an --access naming an alternative is the operator's contradiction: {:?}",
        pinned.refusal()
    );
}

const CHEAP: &str = "anthropic/claude-haiku-4-5-20251001";
const DEAR: &str = "openai/gpt-daybreak-red-latest";

/// A cheap API selection with a dear API alternative behind it, every call bounded.
fn priced_list() -> RawWorkflow {
    parse(&format!(
        "nika: priced\nmodel: {CHEAP}\npermits: {{}}\ntasks:\n  write:\n    agent:\n      \
         prompt: \"write the brief\"\n      max_tokens_total: 1000\n      access:\n        via: \
         anthropic\n        protocol: api\n        fallback:\n          - {{ via: openai, \
         protocol: api, model: {DEAR} }}\n"
    ))
}

/// The plan of [`priced_list`] over `probes`, its selection and its alternative.
fn priced_plan(wf: &RawWorkflow, probes: &[ProviderProbe]) -> ExecutionAccessPlan {
    let task = &wf.tasks[0].value;
    let selection = nika_schema::selection::Selection::of_task(wf, task).expect("a model task");
    let alternatives = (selection.alternatives().into_iter())
        .map(|(route, model)| (route, model.map(str::to_owned)))
        .collect();
    let asked = selection
        .requirement(&std::collections::BTreeMap::new())
        .expect("literal");
    let ask = RouteAsk::new(
        vec![ModelNeed::new(CHEAP, false, true)],
        VerbNeeds::new(false, true),
    )
    .asking(asked)
    .with_alternatives(alternatives);
    ExecutionAccessPlan::resolve(None, &[("write".to_owned(), ask)], probes, None)
}

/// An API whose key is not set on this machine.
fn keyless(id: &str, var: &str) -> ProviderProbe {
    let ready = ProviderReadiness::new(
        true,
        false,
        None,
        None,
        true,
        ExecutionLocus::Cloud,
        AccessClass::Api,
    );
    ProviderProbe::new(
        id,
        true,
        false,
        var,
        false,
        ready,
        "https://api.example.test",
    )
}

/// The launch floor prices the route the frozen plan starts the task on: the selection when
/// the launch admits it, the alternative when the selection is refused at launch. Without the
/// plan, the floor is the dearest route the list can start on.
#[test]
fn the_launch_floor_is_the_route_the_plan_starts_on() {
    let wf = priced_list();
    let report = nika_check::check(&wf);
    let none = std::collections::BTreeMap::new();
    let settled = std::collections::BTreeSet::new();
    let floor = |probes: &[ProviderProbe], planned: bool| {
        let plan = priced_plan(&wf, probes);
        assert!(plan.is_admitted(), "{:?}", plan.refusal());
        let plan = planned.then_some(&plan);
        crate::budget_floor_refusal_remaining(
            &wf,
            &report,
            Some(0.01),
            (None, &none),
            (false, plan),
            probes,
            &settled,
        )
    };
    let both = [
        api("anthropic", "ANTHROPIC_API_KEY"),
        api("openai", "OPENAI_API_KEY"),
    ];
    assert!(
        floor(&both, true).is_none(),
        "the selection's floor fits $0.01"
    );
    assert!(
        floor(&both, false).is_some(),
        "without the plan, the dearest route's"
    );
    let signed_out = [
        keyless("anthropic", "ANTHROPIC_API_KEY"),
        api("openai", "OPENAI_API_KEY"),
    ];
    let refused = floor(&signed_out, true).expect("the run starts on the dear route");
    assert!(
        (refused.to_string()).contains("task `write`: 1,000 tokens (max_tokens_total) = "),
        "{refused}"
    );
}

/// Before a route takes the place of another, its floor per call is judged against what the
/// cap leaves: a dear alternative the cap cannot pay is never asked, and the task fails on the
/// route in force, with that route's code.
#[tokio::test]
async fn a_handover_the_cap_cannot_pay_is_refused_before_the_next_route_is_asked() {
    let project = Project::new("cap");
    let wf = priced_list();
    let probes = [
        api("anthropic", "ANTHROPIC_API_KEY"),
        api("openai", "OPENAI_API_KEY"),
    ];
    let plan = priced_plan(&wf, &probes);
    let provider = MockProvider::new("mock")
        .enqueue_error(refused(429, Some("insufficient_quota")))
        .enqueue_text("done");
    let runtime = Runtime::new(
        ExecVerb::new(Arc::new(MockShell::new())),
        Arc::new(InvokeVerb::new(Arc::new(MockToolExecutor::new()))),
        InferVerb::new(
            Arc::new(nika_providers::ProviderRegistry::without_http(
                nika_providers::ProvidersConfig::new(),
            )),
            "mock/echo",
        ),
        AgentVerb::new(
            Arc::new(provider.clone()),
            Arc::new(InvokeVerb::new(Arc::new(MockToolExecutor::new()))),
            Arc::new(MockToolDefinitionProvider::new()),
            CHEAP,
        ),
        MockClock::new(),
        RuntimeConfig::default()
            .with_sandbox_root(project.0.clone())
            .with_max_cost_usd(Some(0.01)),
    )
    .with_access_plan(plan);
    let mut sink = VecSink::new();
    let report = nika_check::check(&wf);
    let outcome = runtime
        .run(&wf, &report, &mut DeterministicStamper::new(), &mut sink)
        .await
        .expect("the run settles");
    let events = sink.into_events();
    assert!(!outcome.ok, "{events:?}");
    assert_eq!(
        provider.captured_requests().len(),
        1,
        "the dear route is never asked"
    );
    // The task fails on the route in force with that route's code, never the cap's (spec 01
    // §run · When none does: a cost cap), and its record leaves the route with no class.
    let failed = terminal(&events);
    let detail = text(failed, "detail").unwrap_or_default();
    assert!(
        detail.starts_with("NIKA-INFER-001 · ") && detail.ends_with("so it was not tried"),
        "{detail}"
    );
    let record: Value =
        serde_json::from_str(text(failed, "outcome").expect("the outcome")).expect("JSON");
    assert_eq!(
        record["payload"]["error"]["code"], "NIKA-INFER-001",
        "the code of the route in force, a refused first request: {record}"
    );
    let record = routes_tried(&events).expect("a list records");
    assert_eq!(record.as_array().map(Vec::len), Some(1));
    assert_eq!(record[0]["left"], Value::Null);
    assert_eq!(text(failed, "route_receipts"), None, "no route was left");
}

/// The spec checkout the conformance suites read: `$NIKA_SPEC_DIR`, else the sibling checkout.
#[allow(
    clippy::disallowed_methods,
    reason = "harness plumbing, as the conformance suites read it: no secret is read"
)]
fn spec_dir() -> std::path::PathBuf {
    std::env::var_os("NIKA_SPEC_DIR").map_or_else(
        || std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../spec"),
        std::path::PathBuf::from,
    )
}

/// A seat staged from one route of a fixture's `access_routes` (spec conformance,
/// `runtime/access-harness/README.md`): the models its session advertises and how it answers the
/// first prompt. A model it does not advertise is refused before any prompt.
struct WorldSeat {
    models: Vec<String>,
    prompt: String,
    prompts: Mutex<usize>,
}

impl DynAgentBackend for WorldSeat {
    fn run_agent_boxed(
        &self,
        request: HarnessRequest,
    ) -> Pin<Box<dyn Future<Output = Result<HarnessEventStream, HarnessError>> + Send + '_>> {
        let offered = (request.requested_model.as_ref()).is_none_or(|m| self.models.contains(m));
        if offered {
            *self.prompts.lock().expect("prompts") += 1;
        }
        let prompt = self.prompt.clone();
        let stop = request.stop.clone();
        let serving = stop.as_ref().map(HarnessStop::serve);
        Box::pin(async move {
            if !offered {
                return Err(HarnessError::Selection {
                    reason: "the session does not advertise the model".to_owned(),
                    selection: None,
                });
            }
            let quota = || HarnessError::TurnFailed {
                category: TurnFailureCategory::Limit,
                retry_offered: false,
                reason: "usage quota spent".to_owned(),
                quota: Some(nika_kernel::ai::harness::SeatQuota::unread()),
            };
            let chunk = || {
                Ok(HarnessEvent::MessageChunk {
                    text: "a first update".to_owned(),
                })
            };
            let events: Vec<Result<HarnessEvent, HarnessError>> = match prompt.as_str() {
                "session_dies" => vec![Err(HarnessError::Session {
                    reason: "the session ended after the prompt".to_owned(),
                })],
                "quota_spent" => vec![Err(quota())],
                "quota_after_update" => vec![chunk(), Err(quota())],
                // It never answers: only a stop the task's timeout asks ends the turn, handed
                // back cancelled, as an adapter that honours the stop does.
                "no_answer" => {
                    let Some(stop) = stop else {
                        return Ok(Box::pin(futures_util::stream::pending()) as HarnessEventStream);
                    };
                    let turn = async move {
                        let _serving = serving;
                        stop.requested().await;
                        let mut outcome = HarnessOutcome::new("");
                        outcome.stop_reason = Some(HarnessStopReason::Cancelled);
                        Ok(HarnessEvent::Completed {
                            outcome: Box::new(outcome),
                        })
                    };
                    return Ok(Box::pin(futures_util::stream::once(turn)) as HarnessEventStream);
                }
                _ => vec![Ok(HarnessEvent::Completed {
                    outcome: Box::new(HarnessOutcome::new("one sentence")),
                })],
            };
            Ok(Box::pin(futures_util::stream::iter(events)) as HarnessEventStream)
        })
    }
}

/// The provider a seat of the fixtures serves, as its probe row lists it.
fn serves(route: &str) -> &'static str {
    match route {
        "codex" => "openai",
        "claude-code" => "anthropic",
        _ => "gemini",
    }
}

/// The probe rows and the seats a fixture's route world stages: a route whose ACP adapter is
/// absent has neither, so its direct CLI never answers in its place.
fn staged(world: &Value) -> (Vec<ProviderProbe>, Vec<(String, Arc<WorldSeat>)>) {
    let routes = world["access_routes"].as_object().expect("a route world");
    let mut probes = Vec::new();
    let mut seats = Vec::new();
    for (route, staged) in routes {
        if staged["acp"]["available"] != true {
            continue;
        }
        probes.push(harness(route, serves(route)));
        let models = (staged["acp"]["models"].as_object().into_iter().flatten())
            .map(|(model, _)| model.clone())
            .collect();
        let prompt = staged["acp"]["prompt"].as_str().unwrap_or("completes");
        let seat = Arc::new(WorldSeat {
            models,
            prompt: prompt.to_owned(),
            prompts: Mutex::new(0),
        });
        seats.push((route.clone(), seat));
    }
    (probes, seats)
}

/// The plan of `wf`'s one `agent:` task on `model` over `probes`, its route read with `inputs`.
fn fixture_plan(
    wf: &RawWorkflow,
    model: &str,
    probes: &[ProviderProbe],
    inputs: &std::collections::BTreeMap<String, Value>,
) -> ExecutionAccessPlan {
    let task = &wf.tasks[0].value;
    let selection = nika_schema::selection::Selection::of_task(wf, task).expect("a model task");
    let alternatives = (selection.alternatives().into_iter())
        .map(|(route, model)| (route, model.map(str::to_owned)))
        .collect();
    let asked = selection.requirement(inputs).expect("rendered");
    let ask = RouteAsk::new(
        vec![ModelNeed::new(model, false, true)],
        VerbNeeds::new(false, true),
    )
    .asking(asked)
    .with_alternatives(alternatives);
    ExecutionAccessPlan::resolve(Some(&ask), &[], probes, None)
}

/// A refusal `expected` names (its code and the words it contains) held by `plan`'s.
fn refused_as(plan: &ExecutionAccessPlan, admission: &Value) -> Result<(), String> {
    let Some(nika_providers::PlanRefusal::Pin(refusal)) = plan.refusal() else {
        return Err(format!(
            "admitted, or refused by no pin: {:?}",
            plan.refusal()
        ));
    };
    let refused = crate::admit::map_pin_refusal(refusal.clone());
    let code = nika_error::traits::NikaErrorCode::nika_code(&refused).to_string();
    let words = refused.to_string();
    let named = (admission["witness_contains"]
        .as_array()
        .into_iter()
        .flatten())
    .filter_map(Value::as_str)
    .all(|word| words.contains(word));
    (admission["error_code"] == code.as_str() && named)
        .then_some(())
        .ok_or_else(|| format!("refused {code}: {words}"))
}

/// The run's events judged as `expected` says, with `prompts` the prompts that went out.
fn judged(expected: &Value, ok: bool, events: &[Event], prompts: usize) -> Result<(), String> {
    let last = terminal(events);
    let state = if ok { "success" } else { "failure" };
    let status = if last.kind == EventKind::TaskCompleted {
        "success"
    } else {
        "failure"
    };
    let detail = text(last, "detail").unwrap_or_default();
    let (_, task) = (expected["tasks"].as_object().into_iter().flatten())
        .next()
        .expect("one task");
    let code = task["error_code"].as_str();
    let receipt = &expected["receipt"];
    let checks = [
        ("workflow_state", expected["workflow_state"] == state),
        ("task_status", task["status"] == status),
        (
            "error_code",
            code.is_none_or(|code| detail.starts_with(code)),
        ),
        (
            "access_via",
            text(last, "access_id") == receipt["access_via"].as_str(),
        ),
        (
            "routes_tried",
            routes_tried(events).as_ref() == Some(&receipt["routes_tried"]),
        ),
        (
            "acp_prompts",
            expected["observed"]["acp_prompts"] == prompts,
        ),
    ];
    let failed: Vec<&str> = (checks.iter())
        .filter(|(_, held)| !held)
        .map(|(what, _)| *what)
        .collect();
    failed.is_empty().then_some(()).ok_or_else(|| {
        format!(
            "{failed:?} · {state} · {detail} · via {:?} · routes {:?} · prompts {prompts}",
            text(last, "access_id"),
            routes_tried(events)
        )
    })
}

/// One fixture of `runtime/access-harness` 040-047 run through the plan, the walk and a seat
/// per route its world stages, judged as its `expected-run.json` says: the admission (and the
/// refusal's code and words), the run's and the task's state and code, the route that served,
/// `routes_tried`, and how many prompts went out in all. The four facts of a receipt need the
/// ACP client itself, which these seats stand in for: they are the client's own suites'.
async fn fixture_holds(dir: &std::path::Path) -> Result<(), String> {
    let read = |name: &str| std::fs::read_to_string(dir.join(name)).expect("fixture file");
    let wf = parse(&read("input.nika"));
    let world: Value = serde_json::from_str(&read("run.json")).expect("run.json");
    let expected: Value = serde_json::from_str(&read("expected-run.json")).expect("expected");
    let inputs: std::collections::BTreeMap<String, Value> = (world["inputs"].as_object())
        .map(|m| m.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
        .unwrap_or_default();
    let (probes, seats) = staged(&world);
    let model = wf.model.as_ref().expect("an envelope model").value.clone();
    let plan = fixture_plan(&wf, &model, &probes, &inputs);
    if expected["admission"]["accepted"] == false {
        return refused_as(&plan, &expected["admission"]);
    }
    if !plan.is_admitted() {
        return Err(format!("refused: {:?}", plan.refusal()));
    }
    let project = Project::new(
        dir.file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("fixture"),
    );
    let invoke = Arc::new(InvokeVerb::new(Arc::new(MockToolExecutor::new())));
    let registry =
        nika_providers::ProviderRegistry::without_http(nika_providers::ProvidersConfig::new());
    let mut runtime: Seated = Runtime::new(
        ExecVerb::new(Arc::new(MockShell::new())),
        Arc::clone(&invoke),
        InferVerb::new(Arc::new(registry), &model),
        AgentVerb::new(
            Arc::new(MockProvider::new("mock")),
            invoke,
            Arc::new(MockToolDefinitionProvider::new()),
            &model,
        ),
        MockClock::new(),
        RuntimeConfig::default().with_sandbox_root(project.0.clone()),
    );
    for (route, seat) in &seats {
        let backend = Arc::clone(seat) as Arc<dyn DynAgentBackend>;
        runtime = (runtime.with_harness_backend(backend, route.clone())).expect("seated");
    }
    let runtime = (runtime.with_access_plan(plan)).with_var_overrides(inputs);
    let mut sink = VecSink::new();
    let report = nika_check::check(&wf);
    let outcome = runtime
        .run(&wf, &report, &mut DeterministicStamper::new(), &mut sink)
        .await
        .expect("the run settles");
    let prompts: usize = (seats.iter())
        .map(|(_, seat)| *seat.prompts.lock().expect("prompts"))
        .sum();
    judged(&expected, outcome.ok, &sink.into_events(), prompts)
}

/// The runtime fixtures of a `fallback:` list (spec 01 §run · Declared alternatives), named one
/// by one so a pin without one fails here: each runs through the plan, the walk and the seats
/// its route world stages.
#[tokio::test]
async fn the_fallback_fixtures_of_the_pinned_spec_hold() {
    const FIXTURES: [&str; 8] = [
        "040-file-fallback-unreachable-at-launch-second-serves",
        "041-file-fallback-model-not-offered-second-serves",
        "042-file-fallback-seat-quota-after-prompt-never-tries-second",
        "043-file-fallback-timeout-never-tries-second",
        "044-file-fallback-session-death-never-tries-second",
        "045-file-fallback-no-route-admissible-refused",
        "046-file-fallback-rendered-selection-not-tried-twice",
        "047-file-fallback-quota-after-update-never-tries-second",
    ];
    let root = spec_dir().join("conformance/tests/runtime/access-harness");
    assert!(
        root.is_dir(),
        "access-harness tier missing: {} — set NIKA_SPEC_DIR",
        root.display()
    );
    let mut failures = Vec::new();
    for name in FIXTURES {
        let dir = root.join(name);
        assert!(
            dir.is_dir(),
            "the pinned spec lacks {name} — set NIKA_SPEC_DIR"
        );
        if let Err(why) = fixture_holds(&dir).await {
            failures.push(format!("{name} · {why}"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
