// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
#![allow(clippy::expect_used, clippy::panic)]
//! The operator's Stop and the child runs of a call (#2529): a child the stop ended is
//! cancelled, never failed. Its siblings at work finish and are counted, no `on_error:` keeps a
//! fallback in its place, and a resume runs it again. Every child here is a real nested run over
//! an HTTP double, on a paused clock: no request leaves.

use std::collections::BTreeMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use nika_check::CheckReport;
use nika_clock::SystemClock;
use nika_event::{Event, EventKind};
use nika_kernel::http::{HttpError, HttpPostDyn, HttpRequest, HttpResponse, HttpStreamResponse};
use nika_kernel::secret::Secret;
use nika_kernel_mock::{MockProvider, MockShell, MockToolDefinitionProvider, MockToolExecutor};
use nika_providers::{ProviderRegistry, ProvidersConfig};
use nika_runtime::child::{ChildCall, ChildOutcome, ChildRunRefusal, ChildRunSummary, ChildRunner};
use nika_runtime::resume::{PriorSuccess, ResumePlan, fields};
use nika_runtime::{
    DeterministicStamper, RunOutcome, Runtime, RuntimeConfig, TaskStatus, TerminalCause, VecSink,
};
use nika_schema::raw::RawWorkflow;
use nika_types::cancel::CancelCtx;
use nika_verb_agent::AgentVerb;
use nika_verb_exec::ExecVerb;
use nika_verb_infer::InferVerb;
use nika_verb_invoke::InvokeVerb;
use serde_json::{Value, json};

/// The child: one call to the vendor, which waits one minute before it asks again.
const KID: &str = "nika: kid
model: gemini/gemini-3.8-flash
inputs:
  who: { type: string, required: true }
permits: {}
tasks:
  ask:
    infer: { prompt: \"${{ inputs.who }}\", max_tokens: 1000 }
    retry: { max_attempts: 3, backoff_ms: 60000, backoff_strategy: fixed, jitter: false }
outputs:
  said: { value: \"${{ tasks.ask.output }}\", type: string }
";

/// What one answered call costs: 100,000 input tokens at 1,500 nano-dollars and 1,000 output
/// tokens at 7,500.
const ONE_CALL_USD: f64 = 0.1575;

/// The vendor: `busy` is refused with a 503 while `down`, any other caller works three seconds.
struct Vendor {
    down: AtomicBool,
    /// Who was answered, in order.
    answered: Mutex<Vec<String>>,
}

impl Vendor {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            down: AtomicBool::new(true),
            answered: Mutex::new(Vec::new()),
        })
    }
}

impl HttpPostDyn for Vendor {
    fn supports_single_attempt(&self) -> bool {
        true
    }
    async fn post(&self, req: HttpRequest) -> Result<HttpResponse, HttpError> {
        let sent: Value =
            serde_json::from_slice(req.body.as_ref().expect("a body")).expect("a JSON body");
        let who = sent["contents"][0]["parts"][0]["text"]
            .as_str()
            .expect("the prompt")
            .to_owned();
        let (status, reply) = if who == "busy" && self.down.load(Ordering::SeqCst) {
            (
                503,
                json!({ "error": { "code": 503, "message": "overloaded" } }),
            )
        } else {
            tokio::time::sleep(Duration::from_secs(3)).await;
            self.answered.lock().expect("answered").push(who.clone());
            let reply = json!({
                "candidates": [{"content": {"role": "model", "parts": [{"text": who}]},
                                "finishReason": "STOP"}],
                "usageMetadata": {
                    "promptTokenCount": 100_000, "candidatesTokenCount": 1_000,
                    "totalTokenCount": 101_000, "serviceTier": "standard",
                    "promptTokensDetails": [{"modality": "TEXT", "tokenCount": 100_000}]
                },
                "modelVersion": "gemini-3.8-flash", "responseId": "g-1",
            });
            (200, reply)
        };
        let body = reply.to_string().into();
        Ok(HttpResponse::new(status, BTreeMap::new(), body, req.url))
    }
    async fn send_streaming(&self, _: HttpRequest) -> Result<HttpStreamResponse, HttpError> {
        panic!("nothing here streams");
    }
}

fn parsed(source: &str) -> (RawWorkflow, CheckReport) {
    let wf = nika_schema::parse(
        source,
        nika_schema::FileId::new(0),
        nika_schema::ParseMode::Strict,
    )
    .expect("fixture parses");
    let report = nika_check::check(&wf);
    assert!(report.is_clean(), "{:?}", report.findings);
    (wf, report)
}

type OverVendor = Runtime<
    MockShell,
    MockToolExecutor,
    Vendor,
    MockProvider,
    MockToolDefinitionProvider,
    SystemClock,
>;

fn over(vendor: &Arc<Vendor>) -> OverVendor {
    let config = ProvidersConfig::new().with_key("gemini", Secret::new("fixture"));
    let registry = ProviderRegistry::new(Arc::clone(vendor), config);
    let invoke = Arc::new(InvokeVerb::new(Arc::new(MockToolExecutor::new())));
    Runtime::new(
        ExecVerb::new(Arc::new(MockShell::new())),
        Arc::clone(&invoke),
        InferVerb::new(Arc::new(registry), "gemini/gemini-3.8-flash"),
        AgentVerb::new(
            Arc::new(MockProvider::new("mock")),
            invoke,
            Arc::new(MockToolDefinitionProvider::new()),
            "mock/echo",
        ),
        SystemClock,
        RuntimeConfig::default(),
    )
}

/// Runs [`KID`] for real, on the token its caller hands it, and keeps its journal by caller.
struct Nested {
    vendor: Arc<Vendor>,
    journals: Mutex<BTreeMap<String, Vec<Event>>>,
}

impl Nested {
    fn new(vendor: &Arc<Vendor>) -> Arc<Self> {
        Arc::new(Self {
            vendor: Arc::clone(vendor),
            journals: Mutex::default(),
        })
    }

    /// The kinds of the frames the child of `who` journaled.
    fn kinds(&self, who: &str) -> Vec<EventKind> {
        let journals = self.journals.lock().expect("journals");
        let journal = journals.get(who).expect("a settled child journal");
        journal.iter().map(|event| event.kind).collect()
    }
}

impl ChildRunner for Nested {
    fn run_child<'a>(
        &'a self,
        call: ChildCall,
    ) -> Pin<Box<dyn Future<Output = Result<ChildOutcome, ChildRunRefusal>> + 'a>> {
        Box::pin(async move {
            let who = (call.args["who"].as_str().expect("who")).to_owned();
            let (wf, report) = parsed(KID);
            let stop = call.stop.run.clone().expect("a call under a run's token");
            let runtime = over(&self.vendor)
                .with_var_overrides(call.args.clone())
                .with_run_depth(call.depth)
                .with_cancel(stop);
            let mut sink = VecSink::new();
            let run = runtime
                .run(&wf, &report, &mut DeterministicStamper::new(), &mut sink)
                .await
                .expect("the child settles");
            let kept = (Some(format!("{who}.ndjson")), None, None);
            (self.journals.lock().expect("journals")).insert(who, sink.events().to_vec());
            Ok(ChildOutcome {
                ok: run.ok,
                outputs: run.outputs,
                cost_usd: run.total_cost_usd,
                unpriced_calls: run.unpriced_calls,
                trace: Some(ChildRunSummary::new(call.target, run.ok, kept)),
                failure: None,
                stopped: run.cancelled,
                paused: None,
            })
        })
    }
}

/// Run `source` over `runner`, the operator stopping it one second in when `stopped`: the
/// outcome, the journal and the seconds it took.
async fn drive(
    source: &str,
    runner: Arc<dyn ChildRunner>,
    stopped: bool,
    plan: ResumePlan,
) -> (RunOutcome, Vec<Event>, f64) {
    let (wf, report) = parsed(source);
    let cancel = CancelCtx::new();
    let operator = cancel.clone();
    if stopped {
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(1)).await;
            operator.cancel();
        });
    }
    let runtime = over(&Vendor::new())
        .with_child_runner(runner)
        .with_cancel(cancel)
        .with_resume_plan(plan);
    let mut sink = VecSink::new();
    let began = tokio::time::Instant::now();
    let outcome = runtime
        .run(&wf, &report, &mut DeterministicStamper::new(), &mut sink)
        .await
        .expect("the run settles");
    let took = began.elapsed().as_secs_f64();
    (outcome, sink.events().to_vec(), took)
}

/// The one frame of `kind` that names `task`.
fn frame<'a>(events: &'a [Event], kind: EventKind, task: &str) -> &'a Event {
    let mut frames =
        (events.iter()).filter(|e| e.kind == kind && e.str_field("task") == Some(task));
    let (Some(frame), None) = (frames.next(), frames.next()) else {
        panic!("one {kind:?} frame of {task}: {events:?}");
    };
    frame
}

fn dollars(event: &Event) -> Option<f64> {
    let row = serde_json::to_value(event).expect("a frame serializes");
    (row["fields"].as_array().into_iter().flatten())
        .find(|field| field["key"] == "cost_usd")
        .and_then(|field| field["value"].as_f64())
}

fn cancelled_by_the_operator(run: &RunOutcome, task: &str) {
    let record = &run.records[task];
    assert_eq!(
        (record.status, record.cause),
        (TaskStatus::Cancelled, TerminalCause::Operator),
        "{record:?}"
    );
    assert!(record.error.is_none() && record.recovered_from.is_none());
    assert!(run.cancelled && !run.ok);
}

/// Two children run when the stop comes: the one that waits for its retry ends at once, the one
/// in a paid call finishes it, and the run counts what it cost. Under the default `fail_fast`,
/// neither drops the other.
#[tokio::test(start_paused = true)]
async fn a_stop_lets_the_working_child_finish_and_counts_its_call() {
    let source = "nika: parent
tasks:
  each:
    for_each: { items: [\"busy\", \"slow\"], max_parallel: 2 }
    invoke: { workflow: \"./kid.nika\", args: { who: \"${{ item }}\" } }
";
    let vendor = Vendor::new();
    let nested = Nested::new(&vendor);
    let runner: Arc<dyn ChildRunner> = nested.clone();
    let (run, events, took) = drive(source, runner, true, ResumePlan::new()).await;
    assert!((3.0..4.0).contains(&took), "the paid call ends: {took}");
    assert_eq!(*vendor.answered.lock().expect("answered"), ["slow"]);
    cancelled_by_the_operator(&run, "each");

    // Both children were stopped, each names its journal, and each journal is whole.
    let settled = frame(&events, EventKind::TaskCancelled, "each");
    let rows: Value =
        serde_json::from_str(settled.str_field("items").expect("items")).expect("rows");
    let told: Vec<_> = (rows.as_array().expect("rows").iter())
        .map(|row| (row["status"].clone(), row["child"].clone()))
        .collect();
    assert_eq!(
        told,
        [
            (json!("cancelled"), json!("busy.ndjson")),
            (json!("cancelled"), json!("slow.ndjson")),
        ]
    );
    assert!(!nested.kinds("busy").contains(&EventKind::TaskCompleted));
    assert!(nested.kinds("slow").contains(&EventKind::TaskCompleted));
    for who in ["busy", "slow"] {
        assert_eq!(
            nested.kinds(who).last(),
            Some(&EventKind::WorkflowCancelled),
            "{who}"
        );
    }

    // The paid call is in the run's total and on the frame a replay re-sums; the refusal that
    // billed nothing known stays the one unpriced call.
    let total = run.total_cost_usd.expect("a priced call");
    assert!((total - ONE_CALL_USD).abs() < 1e-9, "{total}");
    assert_eq!(dollars(settled), Some(total));
    assert_eq!(run.unpriced_calls, 1);
}

/// A child the stop ended is no failure to recover from: its call settles cancelled, the
/// fallback is not kept, and a resume runs the child again.
#[tokio::test(start_paused = true)]
async fn a_stopped_child_is_never_recovered_and_a_resume_runs_it_again() {
    let vendor = Vendor::new();
    for on_error in ["{ recover: \"fallback\" }", "{ skip: true }"] {
        vendor.down.store(true, Ordering::SeqCst);
        let source = format!(
            "nika: parent\ntasks:\n  call:\n    invoke: {{ workflow: \"./kid.nika\", args: {{ who: \"busy\" }} }}\n    on_error: {on_error}\n"
        );
        let (run, events, took) =
            drive(&source, Nested::new(&vendor), true, ResumePlan::new()).await;
        assert!(took < 2.0, "the stop ends the child's wait: {took}");
        cancelled_by_the_operator(&run, "call");
        let settled = frame(&events, EventKind::TaskCancelled, "call");
        let detail = settled.str_field("detail").expect("detail");
        assert!(
            detail.starts_with("child workflow `./kid.nika` was cancelled by the operator"),
            "{detail}"
        );
        let child = settled.str_field("child").expect("the child row");
        assert!(child.contains("busy.ndjson"), "{child}");

        let plan: ResumePlan = (events.iter())
            .filter(|event| event.kind == EventKind::TaskCompleted)
            .map(|event| {
                let text = |key: &str| event.str_field(key).expect("a resume key").to_owned();
                let output = serde_json::from_str(&text(fields::OUTPUT)).expect("output JSON");
                let prior =
                    PriorSuccess::new(text(fields::DEF_HASH), text(fields::INPUT_HASH), output);
                (text("task"), prior)
            })
            .collect();
        assert!(plan.is_empty(), "nothing is kept for a resume to serve");
        vendor.down.store(false, Ordering::SeqCst);
        let (resumed, _, _) = drive(&source, Nested::new(&vendor), false, plan).await;
        assert!(resumed.ok, "{on_error}");
        assert!(resumed.cache_hits.is_empty());
        assert_eq!(resumed.records["call"].output, json!({ "said": "busy" }));
    }
}

/// A child that failed by itself, after one second when `late`, each run costing half a dollar.
struct Fails {
    late: bool,
}

impl ChildRunner for Fails {
    fn run_child<'a>(
        &'a self,
        call: ChildCall,
    ) -> Pin<Box<dyn Future<Output = Result<ChildOutcome, ChildRunRefusal>> + 'a>> {
        Box::pin(async move {
            if self.late {
                let stop = call.stop.run.clone().expect("a call under a run's token");
                while !stop.is_cancelled() {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
            }
            let kept = (Some("own.ndjson".to_owned()), None, None);
            Ok(ChildOutcome {
                ok: false,
                outputs: BTreeMap::new(),
                cost_usd: Some(0.5),
                unpriced_calls: 0,
                trace: Some(ChildRunSummary::new(call.target, false, kept)),
                failure: Some(("NIKA-EXEC-002".to_owned(), "exit 3".to_owned())),
                stopped: false,
                paused: None,
            })
        })
    }
}

/// A child that failed by itself while the run was stopping keeps its failure: its caller's
/// `on_error:` applies, as it does to any task in flight.
#[tokio::test(start_paused = true)]
async fn a_child_that_failed_by_itself_under_the_stop_keeps_its_failure() {
    let source = "nika: parent
tasks:
  call:
    invoke: { workflow: \"./kid.nika\" }
    on_error: { recover: \"fallback\" }
";
    let runner = Arc::new(Fails { late: true });
    let (run, _, _) = drive(source, runner, true, ResumePlan::new()).await;
    assert!(run.cancelled);
    let record = &run.records["call"];
    assert_eq!(
        (record.status, record.cause),
        (TaskStatus::Success, TerminalCause::Recovered)
    );
    assert_eq!(record.output, json!("fallback"));
    let error = record.recovered_from.as_ref().expect("the original error");
    assert_eq!(error.code, "NIKA-EXEC-002");
}

/// The attempt that failed before the stop was paid for: the task whose retry is withheld
/// carries that cost on its frame, as the run does in its total.
#[tokio::test(start_paused = true)]
async fn a_withheld_retry_keeps_what_the_earlier_attempts_spent() {
    let source = "nika: parent
tasks:
  call:
    invoke: { workflow: \"./kid.nika\" }
    retry: { max_attempts: 3, backoff_ms: 60000, backoff_strategy: fixed, jitter: false, on_codes: [NIKA-EXEC-002] }
";
    let runner = Arc::new(Fails { late: false });
    let (run, events, took) = drive(source, runner, true, ResumePlan::new()).await;
    assert!(took < 2.0, "{took}");
    cancelled_by_the_operator(&run, "call");
    let settled = frame(&events, EventKind::TaskCancelled, "call");
    assert_eq!(dollars(settled), Some(0.5));
    assert_eq!(run.total_cost_usd, Some(0.5));
}
