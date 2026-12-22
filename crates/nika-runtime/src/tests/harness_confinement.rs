// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! NIK-266 · a seated harness agent is held to the workflow's permits through the WHOLE
//! runtime: the session is rooted at the admitted project (never the host process's own
//! directory), it requires the confinement its permits project, and the session mode plus
//! every bridged permission are journaled as `permit_checked` frames on the run's stream.
//! Disposable directories only, no network, no provider.

use std::pin::Pin;
use std::sync::{Arc, Mutex};

use nika_kernel::ai::harness::{
    DynAgentBackend, HarnessConfinement, HarnessError, HarnessEscalation, HarnessEvent,
    HarnessEventStream, HarnessOutcome, HarnessRequest, PermissionDecision, PermissionReply,
};
use nika_kernel_mock::{
    MockClock, MockProvider, MockShell, MockToolDefinitionProvider, MockToolExecutor,
};
use nika_verb_agent::AgentVerb;
use nika_verb_exec::ExecVerb;
use nika_verb_infer::InferVerb;
use nika_verb_invoke::InvokeVerb;

use super::*;

mod gate_calls;

/// What the tape's one ask is about, for a `location` of this value: one of the harness's own
/// MCP tool calls (server `docs`, tool `search`), the one ask a person answers.
const MCP_APPROVAL: &str = "the harness's own MCP tool call";

/// One of the harness's own MCP tool approvals (server `docs`, tool `search`), its verdict kept in `verdicts`.
fn mcp_approval(verdicts: Arc<Mutex<Vec<PermissionDecision>>>) -> HarnessEvent {
    mcp_approval_of("server `docs`, tool `search`", verdicts)
}

/// The approval of the MCP call `call` names, its verdict kept in `verdicts`.
fn mcp_approval_of(call: &str, verdicts: Arc<Mutex<Vec<PermissionDecision>>>) -> HarnessEvent {
    HarnessEvent::EscalationAsked {
        question: "no tool named · execute".to_owned(),
        reply: PermissionReply::new(Box::new(move |d| verdicts.lock().unwrap().push(d))),
        kind: Some("execute".to_owned()),
        command: Vec::new(),
        command_prose: None,
        url: None,
        locations: Vec::new(),
        escalation: HarnessEscalation::new().with_mcp(call),
    }
}

/// Records each request, then plays the client's beats for it: the confinement it settled,
/// the seat's notice when it has one, one edit ask on `location` (or the MCP approval for
/// [`MCP_APPROVAL`]), the terminal outcome.
struct BridgeTape {
    location: String,
    notice: Option<nika_kernel::ai::harness::HarnessNotice>,
    requests: Mutex<Vec<HarnessRequest>>,
    verdicts: Arc<Mutex<Vec<PermissionDecision>>>,
}

impl DynAgentBackend for BridgeTape {
    fn run_agent_boxed(
        &self,
        request: HarnessRequest,
    ) -> Pin<
        Box<dyn std::future::Future<Output = Result<HarnessEventStream, HarnessError>> + Send + '_>,
    > {
        self.requests.lock().unwrap().push(request);
        let verdicts = Arc::clone(&self.verdicts);
        let notice = (self.notice.clone()).map(|notice| Ok(HarnessEvent::Notice { notice }));
        let events = [Ok(HarnessEvent::SessionConfined {
            mode: Some("read-only".to_owned()),
            selected: true,
            unasked: "Without asking, the harness reads any file".to_owned(),
        })]
        .into_iter()
        .chain(notice)
        .chain([
            Ok(if self.location == MCP_APPROVAL {
                mcp_approval(verdicts)
            } else {
                HarnessEvent::PermissionAsked {
                    question: "Edit files".to_owned(),
                    reply: PermissionReply::new(Box::new(move |d| {
                        verdicts.lock().unwrap().push(d);
                    })),
                    kind: Some("edit".to_owned()),
                    locations: vec![self.location.clone()],
                    command: Vec::new(),
                    url: None,
                    search: None,
                    command_prose: None,
                }
            }),
            Ok(HarnessEvent::Completed {
                outcome: Box::new(HarnessOutcome::new("written")),
            }),
        ])
        .collect::<Vec<_>>();
        Box::pin(
            async move { Ok(Box::pin(futures_util::stream::iter(events)) as HarnessEventStream) },
        )
    }
}

type Seated = Runtime<
    MockShell,
    MockToolExecutor,
    nika_providers::NoHttp,
    MockProvider,
    MockToolDefinitionProvider,
    MockClock,
>;

fn runtime(root: &std::path::Path) -> Seated {
    runtime_on(root, MockToolExecutor::new())
}

/// [`runtime`], its tool calls answered by `tools`.
fn runtime_on(root: &std::path::Path, tools: MockToolExecutor) -> Seated {
    let invoke = Arc::new(InvokeVerb::new(Arc::new(tools)));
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
            Arc::new(MockProvider::new("mock")),
            invoke,
            Arc::new(MockToolDefinitionProvider::new()),
            "mock/echo",
        ),
        MockClock::new(),
        RuntimeConfig::default().with_sandbox_root(root.to_path_buf()),
    )
}

struct World(std::path::PathBuf);

impl Drop for World {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// `(plane, gate, decision)` of every `permit_checked` frame the task `draw` journaled.
fn witnesses(events: &[Event]) -> Vec<(String, String, String)> {
    let field = |e: &Event, key: &str| {
        e.fields
            .iter()
            .find(|f| f.key == key)
            .and_then(|f| match &f.value {
                FieldValue::String(text) => Some(text.clone()),
                _ => None,
            })
            .unwrap_or_default()
    };
    events
        .iter()
        .filter(|e| e.kind == EventKind::PermitChecked && field(e, "task") == "draw")
        .map(|e| (field(e, "plane"), field(e, "gate"), field(e, "decision")))
        .collect()
}

async fn run(runtime: &Seated, permits: &str) -> (RunOutcome, Vec<Event>) {
    let yaml = format!(
        "nika: confined\nmodel: mock/echo\npermits: {permits}\ntasks:\n  draw:\n    agent:\n      \
         prompt: \"write the report\"\n"
    );
    let wf = nika_schema::parse(
        &yaml,
        nika_schema::FileId::new(0),
        nika_schema::ParseMode::Strict,
    )
    .expect("fixture parses");
    let report = nika_check::check(&wf);
    assert!(report.is_clean(), "{report:?}");
    let mut sink = VecSink::new();
    let outcome = runtime
        .run(&wf, &report, &mut DeterministicStamper::new(), &mut sink)
        .await
        .expect("the run settles");
    (outcome, sink.into_events())
}

#[tokio::test]
async fn a_seated_agent_is_rooted_confined_and_every_decision_is_journaled() {
    let base =
        std::env::temp_dir().join(format!("nika-harness-confinement-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(base.join("out")).unwrap();
    let world = World(std::fs::canonicalize(&base).unwrap());
    assert_ne!(
        std::env::current_dir().unwrap(),
        world.0,
        "the process runs elsewhere"
    );
    let backend = Arc::new(BridgeTape {
        location: "out/report.md".to_owned(),
        notice: None,
        requests: Mutex::new(Vec::new()),
        verdicts: Arc::new(Mutex::new(Vec::new())),
    });
    let runtime = runtime(&world.0)
        .with_harness_backend(backend.clone(), "tape".into())
        .expect("the project holds the seat");
    let (outcome, events) = run(&runtime, "{ fs: { write: [\"./out/**\"] } }").await;
    assert!(outcome.ok, "{events:?}");
    let requests = backend.requests.lock().unwrap();
    assert_eq!(
        requests[0].cwd, world.0,
        "the session root is the admitted project, never the host process's cwd"
    );
    assert_eq!(
        requests[0].confinement,
        Some(HarnessConfinement::WorkspaceWrite)
    );
    assert_eq!(
        *backend.verdicts.lock().unwrap(),
        [PermissionDecision::AllowOnce]
    );
    assert_eq!(
        witnesses(&events),
        [
            (
                "agent".to_owned(),
                "session mode · read-only".to_owned(),
                "confine".to_owned()
            ),
            (
                "fs".to_owned(),
                "edit · out/report.md".to_owned(),
                "allow".to_owned()
            ),
        ],
        "both decisions ride the run's journal"
    );
}

/// The image tool the engine serves a seat runs `nika:image_generate`. Under no `permits:`
/// block the trust gate re-derives no lane, so the run is fed the clean report of a twin that
/// grants the builtin: the draw is still refused at dispatch, before the seat is asked, as an
/// `invoke:` of the builtin is, and the refusal is journaled.
#[tokio::test]
async fn a_draw_without_a_permits_block_is_refused_before_the_seat_is_asked() {
    let base = std::env::temp_dir().join(format!(
        "nika-harness-confinement-draw-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).unwrap();
    let world = World(std::fs::canonicalize(&base).unwrap());
    let backend = Arc::new(BridgeTape {
        location: "out/banner.png".to_owned(),
        notice: None,
        requests: Mutex::new(Vec::new()),
        verdicts: Arc::new(Mutex::new(Vec::new())),
    });
    let runtime = runtime(&world.0)
        .with_harness_backend(backend.clone(), "tape".into())
        .expect("the project holds the seat");
    let body = "tasks:\n  draw:\n    agent:\n      prompt: \"draw a banner\"\n      \
                images:\n        draw: { model: \"openai/gpt-image-2\" }\n";
    let parse = |yaml: &str| {
        nika_schema::parse(
            yaml,
            nika_schema::FileId::new(0),
            nika_schema::ParseMode::Strict,
        )
        .expect("fixture parses")
    };
    let wf = parse(&format!("nika: drawn\nmodel: mock/echo\n{body}"));
    assert!(
        !nika_check::check(&wf).is_clean(),
        "the honest check refuses the draw"
    );
    let report = nika_check::check(&parse(&format!(
        "nika: drawn\nmodel: mock/echo\npermits: {{ tools: [\"nika:image_generate\"] }}\n{body}"
    )));
    assert!(report.is_clean(), "{report:?}");
    let mut sink = VecSink::new();
    let outcome = runtime
        .run(&wf, &report, &mut DeterministicStamper::new(), &mut sink)
        .await
        .expect("the run settles");
    let events = sink.into_events();
    assert!(!outcome.ok, "{events:?}");
    let error = outcome.records["draw"].error.as_ref().expect("a failure");
    assert_eq!(error.code, "NIKA-SEC-004", "the dispatch gate's own code");
    assert!(
        backend.requests.lock().unwrap().is_empty(),
        "the seat was never asked"
    );
    assert_eq!(
        witnesses(&events),
        [(
            "tool".to_owned(),
            "nika:image_generate".to_owned(),
            "deny".to_owned()
        )]
    );
}

/// Without a write grant the same edit is outside: refused, the run going on, nothing
/// allowed, and the refusal journaled beside the read-only confinement.
#[tokio::test]
async fn an_edit_without_a_write_grant_is_refused_and_journaled() {
    let base = std::env::temp_dir().join(format!(
        "nika-harness-confinement-ro-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).unwrap();
    let world = World(std::fs::canonicalize(&base).unwrap());
    let backend = Arc::new(BridgeTape {
        location: "out/report.md".to_owned(),
        notice: None,
        requests: Mutex::new(Vec::new()),
        verdicts: Arc::new(Mutex::new(Vec::new())),
    });
    let runtime = runtime(&world.0)
        .with_harness_backend(backend.clone(), "tape".into())
        .expect("the project holds the seat");
    let (outcome, events) = run(&runtime, "{}").await;
    assert!(
        outcome.ok && outcome.paused.is_none(),
        "a refused ask never pauses the run"
    );
    assert_eq!(
        backend.requests.lock().unwrap()[0].confinement,
        Some(HarnessConfinement::ReadOnly)
    );
    assert_eq!(
        *backend.verdicts.lock().unwrap(),
        [PermissionDecision::Deny],
        "the ask was answered no"
    );
    let journaled = witnesses(&events);
    assert_eq!(journaled[0].2, "confine", "{journaled:?}");
    assert_eq!(
        (
            journaled[1].0.as_str(),
            journaled[1].1.as_str(),
            journaled[1].2.as_str()
        ),
        ("fs", "edit · out/report.md", "deny"),
        "{journaled:?}"
    );
}

/// `nika run` pauses a run on the harness gate. The paused task never settles, yet its
/// decisions, the session's confinement and the ask that escalated, are journaled before the
/// pause frame; they used to vanish with the unsettled task, so the paused trace named no
/// decision at all (the NIK-266 live check).
/// The pause frame records the notices its seat sent.
#[tokio::test]
async fn a_paused_gate_journals_the_confinement_and_the_escalation_before_the_pause() {
    let base = std::env::temp_dir().join(format!(
        "nika-harness-confinement-paused-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).unwrap();
    let world = World(std::fs::canonicalize(&base).unwrap());
    let backend = Arc::new(BridgeTape {
        location: MCP_APPROVAL.to_owned(),
        notice: Some(
            nika_kernel::ai::harness::HarnessNotice::new(
                nika_kernel::ai::harness::NoticeSeverity::Warning,
                "Auto mode unavailable",
            )
            .expect("a notice"),
        ),
        requests: Mutex::new(Vec::new()),
        verdicts: Arc::new(Mutex::new(Vec::new())),
    });
    let runtime = runtime(&world.0)
        .with_prompt_pause(true)
        .with_harness_backend(backend.clone(), "tape".into())
        .expect("the project holds the seat");
    let (outcome, events) = run(&runtime, "{}").await;
    let pause = outcome.paused.as_ref().expect("the run paused on the gate");
    assert_eq!(
        (pause.task.as_str(), pause.message.as_deref()),
        // The question: the ask's head, then the MCP call it approves.
        (
            "draw",
            Some(
                "no tool named · execute: the harness's own MCP call server `docs`, tool `search` · one call, \
             its arguments not known to Nika"
            )
        )
    );
    assert!(
        backend.verdicts.lock().unwrap().is_empty(),
        "nothing allowed"
    );
    assert_eq!(
        witnesses(&events),
        [
            (
                "agent".to_owned(),
                "session mode · read-only".to_owned(),
                "confine".to_owned()
            ),
            (
                "tools".to_owned(),
                "mcp · server `docs`, tool `search`".to_owned(),
                "escalate".to_owned()
            ),
        ]
    );
    let paused_at = (events.iter())
        .position(|e| e.kind == EventKind::WorkflowPaused)
        .expect("the pause frame");
    let last_witness = (events.iter())
        .rposition(|e| e.kind == EventKind::PermitChecked)
        .expect("a witness");
    assert!(last_witness < paused_at, "the decisions precede the pause");
    // The paused turn's notice rides the frame that settles the pause, with its count.
    let paused = &events[paused_at];
    assert_eq!(paused.int_field("seat_notice_count"), Some(1));
    assert_eq!(
        paused.str_field("seat_notices"),
        Some(r#"[{"attempt":1,"severity":"warning","title":"Auto mode unavailable"}]"#)
    );
}

/// A disposable project named `name` and the tape whose one ask approves one of the harness's
/// own MCP tool calls in it, which pauses the run.
fn project(name: &str) -> (World, Arc<BridgeTape>) {
    let base = std::env::temp_dir().join(format!(
        "nika-harness-confinement-{name}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).unwrap();
    let backend = Arc::new(BridgeTape {
        location: MCP_APPROVAL.to_owned(),
        notice: None,
        requests: Mutex::new(Vec::new()),
        verdicts: Arc::new(Mutex::new(Vec::new())),
    });
    (World(std::fs::canonicalize(&base).unwrap()), backend)
}

/// The prompt of a turn paused at the permission gate went out: the run counts that call, of
/// unknown cost, when it pauses. The pause frame settles from the ledger read after the paused
/// attempt's debit, so the frame and the outcome carry one unpriced call and no total. The
/// paused task never settles, so no task frame carries the call.
#[tokio::test]
async fn a_turn_paused_at_the_gate_counts_one_unpriced_call_on_the_pause() {
    let (world, backend) = project("paused-call");
    let runtime = runtime(&world.0)
        .with_prompt_pause(true)
        .with_harness_backend(backend.clone(), "tape".into())
        .expect("the project holds the seat");
    let (outcome, events) = run(&runtime, "{}").await;
    let pause = outcome.paused.as_ref().expect("the run paused on the gate");
    assert_eq!(pause.task, "draw");
    assert_eq!(backend.requests.lock().unwrap().len(), 1, "one session");
    let spend = &outcome.settlement.spend;
    assert_eq!(
        (
            spend.priced_calls,
            spend.unpriced_calls,
            spend.total_cost_usd,
            spend.qualifier
        ),
        (0, 1, None, nika_event::settlement::CostQualifier::Unpriced)
    );
    assert_eq!(
        (
            outcome.priced_calls,
            outcome.unpriced_calls,
            outcome.total_cost_usd
        ),
        (0, 1, None),
        "the outcome projects its settlement"
    );
    let paused = (events.iter())
        .find(|e| e.kind == EventKind::WorkflowPaused)
        .expect("the pause frame");
    assert_eq!(
        (
            paused.int_field("priced_calls"),
            paused.int_field("unpriced_calls"),
            paused.str_field("cost_qualifier"),
        ),
        (Some(0), Some(1), Some("unpriced"))
    );
    assert_eq!(
        paused.field("total_cost_usd"),
        None,
        "unknown is never a total"
    );
    let settled = (events.iter())
        .filter(|e| matches!(e.kind, EventKind::TaskFailed | EventKind::TaskCompleted))
        .count();
    assert_eq!(settled, 0, "the paused task never settles");
}

/// Where the gate fails its task instead of pausing the run (no pause rider), the failure frame
/// names the call: the subscription's, its counts not reported, no cost; the run's terminal
/// frame counts it.
#[tokio::test]
async fn a_gate_that_fails_its_task_names_the_call_on_the_failure_frame() {
    let (world, backend) = project("failed-call");
    let runtime = runtime(&world.0)
        .with_harness_backend(backend.clone(), "tape".into())
        .expect("the project holds the seat");
    let (outcome, events) = run(&runtime, "{}").await;
    assert!(outcome.paused.is_none() && !outcome.ok);
    let error = outcome.records["draw"].error.as_ref().expect("a failure");
    assert_eq!(error.code, "NIKA-1806");
    let failed = (events.iter())
        .find(|e| e.kind == EventKind::TaskFailed && e.str_field("task") == Some("draw"))
        .expect("the task's failure frame");
    assert_eq!(
        (
            failed.str_field("cost_unpriced"),
            failed.str_field("usage_source"),
            failed.int_field("tokens_in"),
            failed.int_field("tokens_out"),
        ),
        (Some("subscription_quota"), Some("unreported"), None, None)
    );
    assert_eq!(failed.field("cost_usd"), None, "unknown is never a cost");
    let end = (events.iter())
        .find(|e| e.kind == EventKind::WorkflowFailed)
        .expect("the run's terminal frame");
    assert_eq!(
        (
            end.int_field("priced_calls"),
            end.int_field("unpriced_calls"),
            end.str_field("cost_qualifier"),
        ),
        (Some(0), Some(1), Some("unpriced"))
    );
    assert_eq!((outcome.priced_calls, outcome.unpriced_calls), (0, 1));
}

/// One MCP tool approval per session, each verdict recorded with the server it named. The first
/// session's turn then fails the way a 429 retry exhaustion does once the adapter reports it
/// typed (a session death `retry:` replays, NIK-275); the second session asks about a DIFFERENT
/// server, then completes. The approval is the one ask a person answers.
struct ReplayTape {
    sessions: std::sync::atomic::AtomicUsize,
    verdicts: Arc<Mutex<Vec<(String, PermissionDecision)>>>,
}

impl DynAgentBackend for ReplayTape {
    fn run_agent_boxed(
        &self,
        _request: HarnessRequest,
    ) -> Pin<
        Box<dyn std::future::Future<Output = Result<HarnessEventStream, HarnessError>> + Send + '_>,
    > {
        let session = (self.sessions).fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let server = if session == 0 {
            "server `a`, tool `t`"
        } else {
            "server `b`, tool `t`"
        };
        let verdicts = Arc::clone(&self.verdicts);
        let ask = HarnessEvent::EscalationAsked {
            question: "no tool named · execute".to_owned(),
            reply: PermissionReply::new(Box::new(move |d| {
                verdicts.lock().unwrap().push((server.to_owned(), d));
            })),
            kind: Some("execute".to_owned()),
            command: Vec::new(),
            command_prose: None,
            url: None,
            locations: Vec::new(),
            escalation: HarnessEscalation::new().with_mcp(server),
        };
        let end = if session == 0 {
            Err(HarnessError::Session {
                reason: "the harness reported a failed turn (error · limit): exceeded retry \
                         limit, last status: 429 Too Many Requests"
                    .to_owned(),
            })
        } else {
            Ok(HarnessEvent::Completed {
                outcome: Box::new(HarnessOutcome::new("done")),
            })
        };
        let events = vec![Ok(ask), end];
        Box::pin(
            async move { Ok(Box::pin(futures_util::stream::iter(events)) as HarnessEventStream) },
        )
    }
}

/// B5 · one operator answer decides ONE ask for the whole task (the NIK-275 review, high): the
/// first leg paused on the call of server `a`; the resumed leg's answer approves that call, the
/// turn fails as a 429 retry exhaustion, `retry:` replays the session, and the replay's first
/// ask is a different call. The replay never receives a spent answer: its ask pauses, never
/// answered, and the witness shows the one operator grant.
#[tokio::test]
async fn a_retried_attempt_never_reuses_the_operators_answer() {
    let base = std::env::temp_dir().join(format!(
        "nika-harness-confinement-replay-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).unwrap();
    let world = World(std::fs::canonicalize(&base).unwrap());
    let tape = || {
        Arc::new(ReplayTape {
            sessions: std::sync::atomic::AtomicUsize::new(0),
            verdicts: Arc::new(Mutex::new(Vec::new())),
        })
    };
    let leg = |tape: &Arc<ReplayTape>| {
        runtime(&world.0)
            .with_prompt_pause(true)
            .with_harness_backend(tape.clone(), "tape".into())
            .expect("the project holds the seat")
    };
    let yaml = "nika: replayed\nmodel: mock/echo\npermits: { exec: true }\ntasks:\n  draw:\n    \
                retry: { max_attempts: 3 }\n    agent:\n      prompt: \"run it\"\n";
    let wf = nika_schema::parse(
        yaml,
        nika_schema::FileId::new(0),
        nika_schema::ParseMode::Strict,
    )
    .expect("fixture parses");
    let report = nika_check::check(&wf);
    assert!(report.is_clean(), "{report:?}");
    let mut sink = VecSink::new();
    let asked = leg(&tape())
        .run(&wf, &report, &mut DeterministicStamper::new(), &mut sink)
        .await
        .expect("the run settles");
    assert!(asked.paused.is_some(), "the first call is asked");
    let paused = gate_calls::paused_from(&sink.into_events());
    assert!(paused.is_some(), "the pause holds the ticket of the ask");

    let backend = tape();
    let runtime = leg(&backend)
        .with_paused_approval(paused)
        .with_prompt_answers(BTreeMap::from([(
            "draw".to_owned(),
            serde_json::Value::Bool(true),
        )]));
    let mut sink = VecSink::new();
    let outcome = runtime
        .run(&wf, &report, &mut DeterministicStamper::new(), &mut sink)
        .await
        .expect("the run settles");
    let events = sink.into_events();
    assert_eq!(
        backend.sessions.load(std::sync::atomic::Ordering::SeqCst),
        2,
        "the failed turn was replayed once"
    );
    assert_eq!(
        *backend.verdicts.lock().unwrap(),
        [(
            "server `a`, tool `t`".to_owned(),
            PermissionDecision::AllowOnce
        )],
        "the answer approved the first call only"
    );
    let pause = outcome.paused.as_ref().expect("the replay's ask paused");
    assert_eq!(
        (pause.task.as_str(), pause.message.as_deref()),
        (
            "draw",
            Some(
                "no tool named · execute: the harness's own MCP call server `b`, tool `t` · one call, \
             its arguments not known to Nika"
            )
        )
    );
    assert_eq!(
        witnesses(&events),
        [
            (
                "tools".to_owned(),
                "mcp · server `a`, tool `t`".to_owned(),
                "allow".to_owned()
            ),
            (
                "tools".to_owned(),
                "mcp · server `b`, tool `t`".to_owned(),
                "escalate".to_owned()
            ),
        ]
    );
}
