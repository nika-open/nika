// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A seat that fails for a passing reason is retried by a plain `retry:` (no `on_codes`), and a
//! lost sign-in is not: an `agent:` task on the file's declared codex ACP route, through the
//! runtime's attempt loop, against the real spawn and the real client.
//!
//! - an adapter whose identity probe does not answer inside the probe deadline (a real program
//!   that sleeps; the clock is paused, so the 30 s deadline passes at once) is unanswered, the
//!   session class (diagnostic NIKA-1804) and transient: every declared attempt runs;
//! - a scripted codex-acp that answers `session/new` with `-32603` (« workspace routing
//!   discovery timed out », measured on a loaded machine) is a session that did not open: the
//!   same, and each attempt opens a new session;
//! - the same answer carrying the adapter's `authentication_failed` kind is a lost sign-in:
//!   the unavailable class (diagnostic NIKA-1803), final after its one attempt.
//!
//! Every one of them fails the task `NIKA-INFER-001`, the code a `retry:` can name: a
//! `retry.on_codes: [NIKA-INFER-001]` replays a seat failure of any class, a refusal included,
//! on a declared route as on a pinned seat.

use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

use nika_kernel::ai::harness::{DynAgentBackend, HarnessError, HarnessEventStream, HarnessRequest};
use nika_kernel_mock::{
    MockClock, MockProvider, MockShell, MockToolDefinitionProvider, MockToolExecutor,
};
use nika_providers::probe::{ExecutionLocus, ProviderProbe, ProviderReadiness};
use nika_providers::{ExecutionAccessPlan, ModelNeed, VerbNeeds};
use nika_types::access::AccessClass;
use nika_verb_agent::AgentVerb;
use nika_verb_exec::ExecVerb;
use nika_verb_infer::InferVerb;
use nika_verb_invoke::InvokeVerb;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

use super::*;

const MODEL: &str = "openai/gpt-6-astra";

/// The task the measured workflow declares, minus its minute of backoff.
fn workflow() -> RawWorkflow {
    let yaml = format!(
        "nika: harness-retry\nmodel: {MODEL}\npermits: {{}}\nrun:\n  access:\n    via: codex\n    \
         protocol: acp\n    fallback: none\ntasks:\n  ask:\n    retry: {{ max_attempts: 3, \
         backoff_ms: 1 }}\n    agent:\n      prompt: \"summarise the invariants\"\n"
    );
    nika_schema::parse(
        &yaml,
        nika_schema::FileId::new(0),
        nika_schema::ParseMode::Strict,
    )
    .expect("the declared shape parses")
}

/// This machine: a signed-in codex seat, an unused API key.
fn probes() -> [ProviderProbe; 2] {
    let readiness =
        |priced, locus, class| ProviderReadiness::new(true, true, None, None, priced, locus, class);
    let api = ProviderProbe::new(
        "openai",
        true,
        true,
        "OPENAI_API_KEY",
        false,
        readiness(true, ExecutionLocus::Cloud, AccessClass::Api),
        "https://api.openai.com",
    );
    let codex = ProviderProbe::new(
        "codex",
        false,
        true,
        "",
        false,
        readiness(false, ExecutionLocus::Loopback, AccessClass::Harness),
        "",
    )
    .with_serves(vec!["openai".to_owned()]);
    [api, codex]
}

/// The plan the CLI resolves for the file alone.
fn plan(wf: &RawWorkflow) -> ExecutionAccessPlan {
    let requirement = (wf.run.as_ref())
        .and_then(|run| run.value.access_requirement())
        .expect("declared");
    nika_providers::resolve_execution_plan_declared(
        &[ModelNeed::new(MODEL, false, true)],
        &probes(),
        None,
        VerbNeeds::new(false, true),
        Some(&requirement),
    )
}

/// The plan the CLI resolves for a file that declares no route, launched with `--access codex`.
fn pinned_plan() -> ExecutionAccessPlan {
    nika_providers::resolve_execution_plan_declared(
        &[ModelNeed::new(MODEL, false, true)],
        &probes(),
        Some("codex"),
        VerbNeeds::new(false, true),
        None,
    )
}

/// The failed task's record and the attempts its terminal frame reports, after one run of the
/// workflow on `backend`.
async fn run_on(backend: Arc<dyn DynAgentBackend>) -> (TaskErrorRecord, Value) {
    let (error, attempts, _) = run_traced(backend).await;
    (error, attempts)
}

/// [`run_on`], with the run's events.
async fn run_traced(backend: Arc<dyn DynAgentBackend>) -> (TaskErrorRecord, Value, Vec<Event>) {
    let wf = workflow();
    let report = nika_check::check(&wf);
    assert!(report.is_clean(), "{report:?}");
    let plan = plan(&wf);
    assert!(plan.is_admitted(), "{:?}", plan.pin_refusal());
    let api = Arc::new(MockProvider::new("mock").enqueue_text("never asked"));
    let invoke = Arc::new(InvokeVerb::new(Arc::new(MockToolExecutor::new())));
    let runtime = Runtime::new(
        ExecVerb::new(Arc::new(MockShell::new())),
        Arc::clone(&invoke),
        InferVerb::new(
            Arc::new(nika_providers::ProviderRegistry::without_http(
                nika_providers::ProvidersConfig::new(),
            )),
            MODEL,
        ),
        AgentVerb::new(
            Arc::clone(&api),
            invoke,
            Arc::new(MockToolDefinitionProvider::new()),
            MODEL,
        ),
        MockClock::new(),
        RuntimeConfig::default(),
    )
    .with_access_plan(plan)
    .with_harness_backend(backend, "codex".into())
    .expect("seated");
    let mut sink = VecSink::new();
    let outcome = runtime
        .run(&wf, &report, &mut DeterministicStamper::new(), &mut sink)
        .await
        .expect("the run settles");
    assert!(!outcome.ok, "every attempt fails");
    assert!(api.captured_requests().is_empty(), "no substitute route");
    let error = outcome.records["ask"].error.clone().expect("a failure");
    let terminal = (sink.events().iter().rev())
        .find(|e| e.kind == EventKind::TaskFailed && e.str_field("task") == Some("ask"))
        .and_then(|e| e.str_field("outcome"))
        .expect("the terminal frame's outcome");
    let outcome: Value = serde_json::from_str(terminal).expect("JSON");
    let attempts = outcome["payload"]["attempts"].clone();
    (error, attempts, sink.into_events())
}

/// A real program whose identity probe never answers: the probe deadline passes, the task is
/// retried to its declared bound, and the record names the unanswered probe. The program is
/// `/bin/sh`, so the test runs where it exists.
#[cfg(unix)]
#[tokio::test(start_paused = true)]
async fn an_unanswered_identity_probe_is_retried_by_a_plain_retry() {
    let adapter = nika_harness::HarnessAdapter::new("codex", "/bin/sh")
        .expect("id")
        .with_version_args(vec!["-c".to_owned(), "exec sleep 600".to_owned()])
        .with_version_pin(nika_harness::VersionPin::new((0, 16), 1));
    let backend = Arc::new(nika_harness::SpawnedHarness::new(adapter));
    let (error, attempts) = run_on(backend).await;
    assert_eq!(error.code, "NIKA-INFER-001");
    assert_eq!(
        error.to_value()["details"]["access"],
        json!({"class": "session", "diagnostic": "NIKA-1804"})
    );
    assert!(error.transient);
    assert!(
        error.message.ends_with(
            "version probe `/bin/sh -c exec sleep 600` did not answer in 30s; \
             `NIKA_HARNESS_PROBE_SECS` sets this wait, up to 600 seconds"
        ),
        "{}",
        error.message
    );
    assert_eq!(attempts, json!(3), "every declared attempt ran");
}

type Peer = (
    BufReader<tokio::io::ReadHalf<tokio::io::DuplexStream>>,
    tokio::io::WriteHalf<tokio::io::DuplexStream>,
);

async fn read(peer: &mut Peer) -> Option<Value> {
    let mut line = String::new();
    let n = peer.0.read_line(&mut line).await.expect("read");
    (n != 0).then(|| serde_json::from_str(&line).expect("json"))
}

async fn write(peer: &mut Peer, message: &Value) {
    let mut bytes = serde_json::to_vec(message).expect("json");
    bytes.push(b'\n');
    peer.1.write_all(&bytes).await.expect("write");
}

/// A codex-acp that admits `initialize` and answers each `session/new` with `error`, recording
/// every request it reads.
struct FailingSessions {
    error: Value,
    seen: Arc<Mutex<Vec<String>>>,
}

impl DynAgentBackend for FailingSessions {
    fn run_agent_boxed(
        &self,
        request: HarnessRequest,
    ) -> Pin<Box<dyn Future<Output = Result<HarnessEventStream, HarnessError>> + Send + '_>> {
        let (ours, theirs) = tokio::io::duplex(64 * 1024);
        let (client_read, client_write) = tokio::io::split(ours);
        let (peer_read, peer_write) = tokio::io::split(theirs);
        let (error, seen) = (self.error.clone(), Arc::clone(&self.seen));
        tokio::spawn(async move {
            let mut peer: Peer = (BufReader::new(peer_read), peer_write);
            while let Some(request) = read(&mut peer).await {
                let method = request["method"].as_str().unwrap_or_default().to_owned();
                seen.lock().expect("seen").push(method.clone());
                let answer = match method.as_str() {
                    "initialize" => {
                        json!({"jsonrpc":"2.0","id":request["id"],"result":{"protocolVersion":1}})
                    }
                    _ => json!({"jsonrpc":"2.0","id":request["id"],"error":error}),
                };
                write(&mut peer, &answer).await;
            }
        });
        Box::pin(async move { Ok(nika_harness::drive(client_read, client_write, request)) })
    }
}

/// `-32603` at `session/new` is a session that did not open: retried, a new session each time.
/// The same answer typed `authentication_failed` is a lost sign-in: one attempt, final.
#[tokio::test]
async fn an_internal_error_at_session_new_is_retried_and_a_lost_sign_in_is_not() {
    let busy = json!({"code":-32603,"message":"Internal error",
        "data":{"details":"workspace routing discovery timed out"}});
    let expired = json!({"code":-32603,"message":"Internal error",
        "data":{"errorKind":"authentication_failed"}});
    for (error, class, diagnostic, transient, attempts) in [
        (busy, "session", "NIKA-1804", true, 3),
        (expired, "unavailable", "NIKA-1803", false, 1),
    ] {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let backend = Arc::new(FailingSessions {
            error,
            seen: Arc::clone(&seen),
        });
        let (record, reported) = run_on(backend).await;
        assert_eq!(record.code, "NIKA-INFER-001", "{class}");
        assert_eq!(
            record.to_value()["details"]["access"],
            json!({"class": class, "diagnostic": diagnostic})
        );
        assert_eq!(record.transient, transient, "{}", record.message);
        assert_eq!(reported, json!(attempts), "{class}");
        let methods = seen.lock().expect("seen").clone();
        assert_eq!(
            methods,
            ["initialize", "session/new"].repeat(attempts),
            "one new session per attempt, never a prompt"
        );
    }
}

/// The same task with a `retry:` that names the seat failure's code. `declared` writes the
/// file's own codex ACP route; without it the seat is the launch's pin.
fn workflow_naming_the_code(declared: bool) -> RawWorkflow {
    let access = if declared {
        "run:\n  access:\n    via: codex\n    protocol: acp\n    fallback: none\n"
    } else {
        ""
    };
    let yaml = format!(
        "nika: harness-retry\nmodel: {MODEL}\npermits: {{}}\n{access}tasks:\n  ask:\n    retry: \
         {{ max_attempts: 2, backoff_ms: 1, on_codes: [NIKA-INFER-001] }}\n    agent:\n      \
         prompt: \"summarise the invariants\"\n"
    );
    nika_schema::parse(
        &yaml,
        nika_schema::FileId::new(0),
        nika_schema::ParseMode::Strict,
    )
    .expect("the shape parses")
}

/// A seat that refuses its first `refusals` sessions, then answers. A refusal is never
/// transient, so a plain `retry:` leaves it final: only a code the task names replays it.
struct RefusingSeat {
    refusals: usize,
    asked: std::sync::atomic::AtomicUsize,
}

impl DynAgentBackend for RefusingSeat {
    fn run_agent_boxed(
        &self,
        _request: HarnessRequest,
    ) -> Pin<Box<dyn Future<Output = Result<HarnessEventStream, HarnessError>> + Send + '_>> {
        use nika_kernel::ai::harness::{HarnessEvent, HarnessOutcome};
        let asked = self.asked.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let refused = asked < self.refusals;
        Box::pin(async move {
            if refused {
                return Err(HarnessError::Refused {
                    reason: "the seat declined this session".to_owned(),
                });
            }
            let done = HarnessEvent::Completed {
                outcome: Box::new(HarnessOutcome::new("three invariants")),
            };
            Ok(Box::pin(futures_util::stream::iter([Ok(done)])) as HarnessEventStream)
        })
    }
}

/// One run of [`workflow_naming_the_code`] on a seat that refuses `refusals` sessions: the
/// outcome, the events, and how many sessions the seat was asked for.
async fn run_naming_the_code(declared: bool, refusals: usize) -> (RunOutcome, Vec<Event>, usize) {
    let wf = workflow_naming_the_code(declared);
    let report = nika_check::check(&wf);
    assert!(report.is_clean(), "{report:?}");
    let plan = if declared { plan(&wf) } else { pinned_plan() };
    assert!(plan.is_admitted(), "{:?}", plan.pin_refusal());
    assert_eq!(
        plan.seats().first().copied(),
        Some("codex"),
        "declared {declared}"
    );
    let seat = Arc::new(RefusingSeat {
        refusals,
        asked: std::sync::atomic::AtomicUsize::new(0),
    });
    let api = Arc::new(MockProvider::new("mock").enqueue_text("never asked"));
    let invoke = Arc::new(InvokeVerb::new(Arc::new(MockToolExecutor::new())));
    let runtime = Runtime::new(
        ExecVerb::new(Arc::new(MockShell::new())),
        Arc::clone(&invoke),
        InferVerb::new(
            Arc::new(nika_providers::ProviderRegistry::without_http(
                nika_providers::ProvidersConfig::new(),
            )),
            MODEL,
        ),
        AgentVerb::new(
            Arc::clone(&api),
            invoke,
            Arc::new(MockToolDefinitionProvider::new()),
            MODEL,
        ),
        MockClock::new(),
        RuntimeConfig::default(),
    )
    .with_access_plan(plan)
    .with_harness_backend(
        Arc::clone(&seat) as Arc<dyn DynAgentBackend>,
        "codex".into(),
    )
    .expect("seated");
    let mut sink = VecSink::new();
    let outcome = runtime
        .run(&wf, &report, &mut DeterministicStamper::new(), &mut sink)
        .await
        .expect("the run settles");
    assert!(api.captured_requests().is_empty(), "no substitute route");
    let asked = seat.asked.load(std::sync::atomic::Ordering::SeqCst);
    (outcome, sink.into_events(), asked)
}

/// A seat's failure carries the code a task can name. With `on_codes: [NIKA-INFER-001]` a
/// refusal (final for a plain `retry:`) is replayed and the second session answers, under the
/// file's declared route as under a pinned seat. A seat that refuses every session leaves that
/// same code on the record, after both attempts.
#[tokio::test]
async fn on_codes_naming_infer_001_retries_a_declared_seat_failure() {
    for declared in [true, false] {
        let (outcome, events, asked) = run_naming_the_code(declared, 1).await;
        let failed: Vec<&str> = (events.iter())
            .filter(|e| e.kind == EventKind::TaskFailed)
            .filter_map(|e| e.str_field("detail"))
            .collect();
        assert!(
            outcome.ok,
            "declared {declared}: the named code replays the refusal: {failed:?}"
        );
        assert_eq!(asked, 2, "declared {declared}: one refusal, one answer");
        let retries = (events.iter())
            .filter(|e| e.kind == EventKind::TaskRetrying)
            .count();
        assert_eq!(retries, 1, "declared {declared}");

        let (outcome, _, asked) = run_naming_the_code(declared, usize::MAX).await;
        assert!(!outcome.ok, "declared {declared}: every session refused");
        let error = outcome.records["ask"].error.clone().expect("a failure");
        assert_eq!(error.code, "NIKA-INFER-001", "declared {declared}");
        assert!(!error.transient, "declared {declared}: {}", error.message);
        assert_eq!(asked, 2, "declared {declared}: both attempts ran");
    }
}

/// A codex seat whose turn reports its image call's row, with `request` that call's image
/// request, then loses its session (a transport failure, transient); no image ever arrives.
struct LostAfterACall {
    request: bool,
    asked: std::sync::atomic::AtomicUsize,
}

impl DynAgentBackend for LostAfterACall {
    fn run_agent_boxed(
        &self,
        _request: HarnessRequest,
    ) -> Pin<Box<dyn Future<Output = Result<HarnessEventStream, HarnessError>> + Send + '_>> {
        use nika_kernel::ai::harness::{
            HarnessEvent, HarnessImageRequest, HarnessToolCall, ImageRequestRecognizer,
        };
        self.asked.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let mut call = HarnessToolCall::new("ig_1");
        call.set_title("Image generation");
        call.set_status("completed");
        let codex = ImageRequestRecognizer::CodexImageGeneration;
        let mut request = HarnessImageRequest::new(&call, codex);
        request.set_prompt("a red paper boat, flat illustration", std::iter::empty());
        let mut events: Vec<Result<HarnessEvent, HarnessError>> =
            vec![Ok(HarnessEvent::ToolCallObserved {
                call: Box::new(call),
            })];
        if self.request {
            events.push(Ok(HarnessEvent::ImageRequestObserved {
                request: Box::new(request),
            }));
        }
        events.push(Err(HarnessError::Session {
            reason: "the adapter's pipe closed mid-turn".to_owned(),
        }));
        Box::pin(
            async move { Ok(Box::pin(futures_util::stream::iter(events)) as HarnessEventStream) },
        )
    }
}

/// An image request is an effect: its image tool may have billed or drawn. One request with no
/// image, then a transport failure a plain `retry:` replays, gives exactly one attempt; the
/// failure keeps its own code and the request its record. The same turn without the request
/// is replayed to the declared bound, so the request alone makes the difference.
#[tokio::test]
async fn an_image_request_then_a_lost_session_is_never_replayed() {
    for (request, attempts) in [(true, 1), (false, 3)] {
        let seat = Arc::new(LostAfterACall {
            request,
            asked: std::sync::atomic::AtomicUsize::new(0),
        });
        let backend = Arc::clone(&seat) as Arc<dyn DynAgentBackend>;
        let (error, reported, events) = run_traced(backend).await;
        let asked = seat.asked.load(std::sync::atomic::Ordering::SeqCst);
        assert_eq!(asked, attempts, "request {request}: sessions opened");
        assert_eq!(
            reported,
            json!(attempts),
            "request {request}: attempts reported"
        );
        assert_eq!(error.code, "NIKA-INFER-001", "request {request}");
        assert!(error.transient, "request {request}: {}", error.message);
        let records: Vec<(Option<&str>, Option<i64>)> = (events.iter())
            .filter(|e| e.kind == EventKind::AgentImageRequestObserved)
            .map(|e| (e.str_field("task"), e.int_field("attempt")))
            .collect();
        let expected: Vec<(Option<&str>, Option<i64>)> = if request {
            vec![(Some("ask"), Some(1))]
        } else {
            Vec::new()
        };
        assert_eq!(records, expected, "request {request}: the request's record");
    }
}

/// A seat whose every turn fails on a spent quota that comes back at a known instant, counting
/// the sessions it is asked for.
struct SpentQuota {
    asked: std::sync::atomic::AtomicUsize,
}

impl DynAgentBackend for SpentQuota {
    fn run_agent_boxed(
        &self,
        _request: HarnessRequest,
    ) -> Pin<Box<dyn Future<Output = Result<HarnessEventStream, HarnessError>> + Send + '_>> {
        use nika_kernel::ai::harness::{SeatQuota, TurnFailureCategory};
        self.asked.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Box::pin(async move {
            let spent = HarnessError::TurnFailed {
                category: TurnFailureCategory::Limit,
                retry_offered: false,
                reason: "the harness reported its usage quota is spent until \
                         2026-12-13T11:05:00Z; its report: \"You’ve hit your usage limit.\""
                    .to_owned(),
                quota: Some(SeatQuota::resetting(
                    "2026-12-13T11:05:00Z".to_owned(),
                    "Europe/Paris".to_owned(),
                )),
            };
            Ok(Box::pin(futures_util::stream::iter([Err(spent)])) as HarnessEventStream)
        })
    }
}

/// A spent quota on the declared codex route: the record reads it as a quota with its reset,
/// under the code a workflow names, and a plain `retry:` does not replay it.
#[tokio::test]
async fn a_spent_quota_is_recorded_with_its_reset_and_never_replayed() {
    let seat = Arc::new(SpentQuota {
        asked: std::sync::atomic::AtomicUsize::new(0),
    });
    let (error, attempts) = run_on(Arc::clone(&seat) as Arc<dyn DynAgentBackend>).await;
    assert_eq!(error.code, "NIKA-INFER-001");
    assert!(!error.transient, "{}", error.message);
    assert_eq!(
        error.to_value()["details"]["access"],
        json!({"class": "turn_failed", "category": "limit", "limit": "quota",
            "resets_at": "2026-12-13T11:05:00Z", "reset_zone": "Europe/Paris",
            "retry_offered": false, "diagnostic": "NIKA-1805"})
    );
    assert!(
        error
            .message
            .contains("usage quota is spent until 2026-12-13T11:05:00Z"),
        "{}",
        error.message
    );
    assert_eq!(attempts, json!(1), "a spent quota is never replayed");
    assert_eq!(seat.asked.load(std::sync::atomic::Ordering::SeqCst), 1);
}
