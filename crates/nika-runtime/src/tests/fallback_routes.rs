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
    HarnessRequest, TurnFailureCategory,
};
use nika_kernel::ai::provider::{ProviderError, ProviderHttpError};
use nika_kernel_mock::{
    MockClock, MockProvider, MockShell, MockToolDefinitionProvider, MockToolExecutor,
};
use nika_providers::probe::{ExecutionLocus, ProviderProbe, ProviderReadiness};
use nika_providers::{ExecutionAccessPlan, ModelNeed, RouteAsk, VerbNeeds};
use nika_types::access::AccessClass;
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
    /// The prompt went out, a chunk came back, then the turn failed on a spent quota.
    FailsAfterOutput,
    /// The prompt went out and the turn failed with nothing written.
    FailsTurn,
    /// The session died.
    Dies,
}

/// A seat that records each session's prompt and model, and answers as scripted.
struct Seat {
    answer: Answer,
    asked: Mutex<Vec<(String, Option<String>)>>,
}

impl Seat {
    fn new(answer: Answer) -> Arc<Self> {
        Arc::new(Self {
            answer,
            asked: Mutex::new(Vec::new()),
        })
    }

    fn asked(&self) -> Vec<(String, Option<String>)> {
        self.asked.lock().expect("asked").clone()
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
        let asked = (request.prompt.clone(), request.requested_model.clone());
        self.asked.lock().expect("asked").push(asked);
        let answer = self.answer;
        Box::pin(async move {
            let events: Vec<Result<HarnessEvent, HarnessError>> = match answer {
                Answer::Serves => vec![Ok(HarnessEvent::Completed {
                    outcome: Box::new(HarnessOutcome::new("done")),
                })],
                Answer::RefusesBeforePrompt => {
                    return Err(HarnessError::Selection {
                        reason: "the session offers no such model".to_owned(),
                    });
                }
                Answer::FailsAfterOutput => vec![
                    Ok(HarnessEvent::MessageChunk {
                        text: "half an answer".to_owned(),
                    }),
                    Err(turn_failed()),
                ],
                Answer::FailsTurn => vec![Err(turn_failed())],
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
        .find(|e| matches!(e.kind, EventKind::TaskCompleted | EventKind::TaskFailed))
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
    let project = Project::new(tag);
    let wf = parse(SEATS);
    let plan = plan(&wf, probes);
    assert!(plan.is_admitted(), "{:?}", plan.refusal());
    let (codex, claude) = (Seat::new(codex), Seat::new(Answer::Serves));
    let runtime = runtime(&project.0, MockProvider::new("mock"))
        .with_harness_backend(codex.clone(), "codex".into())
        .and_then(|rt| rt.with_harness_backend(claude.clone(), "claude-code".into()))
        .expect("seated")
        .with_access_plan(plan);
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

#[tokio::test]
async fn a_list_with_no_admissible_route_refuses_the_run() {
    let wf = parse(SEATS);
    let plan = plan(&wf, &[]);
    assert!(!plan.is_admitted(), "no route of the list can be admitted");
    let Some(nika_providers::PlanRefusal::Pin(nika_providers::PinRefusal::NoPath { message })) =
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
    let probes = [
        api("openai", "OPENAI_API_KEY"),
        api("openrouter", "OPENROUTER_API_KEY"),
    ];
    let task = &wf.tasks[0].value;
    let selection = nika_schema::selection::Selection::of_task(&wf, task).expect("a model task");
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

/// A selection refused for the file's own error (a route id no one knows, a route its declared
/// protocol can never reach) is the author's to fix: no alternative takes its place, and the
/// run is refused as a single route is, even with the alternative's seat ready.
#[tokio::test]
async fn an_error_of_the_file_never_hands_over() {
    for selection in ["via: nosuch-route", "via: openai"] {
        let wf = parse(&SEATS.replace("via: codex", selection));
        let plan = plan(&wf, &both_seats());
        assert!(
            !plan.is_admitted(),
            "{selection}: the alternative never stands in for the author's error"
        );
    }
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
    assert!(refused.to_string().contains("floor"), "{refused}");
}

/// Before a route takes the place of another, its floor per call is judged against what the
/// cap leaves: a dear alternative the cap cannot pay is never asked, and the task fails
/// `NIKA-1704`.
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
    let failed = terminal(&events);
    assert!(
        text(failed, "detail").is_some_and(|d| d.starts_with("NIKA-1704")),
        "{failed:?}"
    );
    let record = routes_tried(&events).expect("a list records");
    assert_eq!(record.as_array().map(Vec::len), Some(1));
    assert_eq!(record[0]["left"], "quota");
}
