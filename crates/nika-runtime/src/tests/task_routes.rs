// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Two tasks on ONE model and two routes, end to end (spec 01 §A task's own route): each task
//! rides the seat its own route names, is asked the effort of that route alone, and its terminal
//! frame names that route and the selection it was asked under. Asked by its model, either task
//! would ride the other's seat.

use std::collections::BTreeMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

use nika_kernel::ai::harness::{
    DynAgentBackend, HarnessError, HarnessEvent, HarnessEventStream, HarnessOutcome, HarnessRequest,
};
use nika_kernel_mock::{
    MockClock, MockProvider, MockShell, MockToolDefinitionProvider, MockToolExecutor,
};
use nika_providers::probe::{ExecutionLocus, ProviderProbe, ProviderReadiness};
use nika_providers::{ExecutionAccessPlan, ModelNeed, RouteAsk, VerbNeeds};
use nika_schema::raw::RawTask;
use nika_types::access::AccessClass;
use nika_verb_agent::AgentVerb;
use nika_verb_exec::ExecVerb;
use nika_verb_infer::InferVerb;
use nika_verb_invoke::InvokeVerb;
use serde_json::{Value, json};

use super::*;

const MODEL: &str = "openai/gpt-6-astra";

/// A seat that records what each session was asked and answers its one prompt.
#[derive(Default)]
struct Tape {
    asked: Mutex<Vec<(String, Option<String>)>>,
}

impl DynAgentBackend for Tape {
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
        let asked = (prompt, request.requested_effort.clone());
        self.asked.lock().expect("asked").push(asked);
        let done = HarnessEvent::Completed {
            outcome: Box::new(HarnessOutcome::new("done")),
        };
        let events = vec![Ok(done)];
        Box::pin(
            async move { Ok(Box::pin(futures_util::stream::iter(events)) as HarnessEventStream) },
        )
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

fn api(id: &str) -> ProviderProbe {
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
        "OPENAI_API_KEY",
        false,
        ready,
        "https://api.openai.com",
    )
}

fn parse(yaml: &str) -> RawWorkflow {
    let wf = nika_schema::parse(
        yaml,
        nika_schema::FileId::new(0),
        nika_schema::ParseMode::Strict,
    )
    .expect("the fixture parses");
    assert!(
        nika_check::check(&wf).is_clean(),
        "{:?}",
        nika_check::check(&wf)
    );
    wf
}

/// The plan the run door resolves for `wf`: the run's selection for the tasks that select
/// none, each other task's own, every task an `agent:` on `MODEL`.
fn plan(wf: &RawWorkflow) -> ExecutionAccessPlan {
    plan_for(wf, &BTreeMap::new())
}

/// [`plan`], the routes an input picks read from the caller's `inputs`.
fn plan_for(wf: &RawWorkflow, inputs: &BTreeMap<String, Value>) -> ExecutionAccessPlan {
    let ask = |tasks: Vec<&RawTask>| {
        let task = tasks[0];
        let asked = nika_schema::selection::task_requirement(wf, task, inputs).expect("picked");
        RouteAsk::new(
            vec![ModelNeed::new(MODEL, false, true)],
            VerbNeeds::new(false, true),
        )
        .asking(asked)
    };
    let own = |task: &RawTask| {
        nika_schema::selection::Selection::of_task(wf, task).is_some_and(|s| s.is_own())
    };
    let tasks: Vec<&RawTask> = wf.tasks.iter().map(|task| &task.value).collect();
    let run = ask(tasks.iter().copied().filter(|task| !own(task)).collect());
    let mine: Vec<(String, RouteAsk)> = (tasks.iter().copied())
        .filter(|task| own(task))
        .map(|task| (task.id.value.clone(), ask(vec![task])))
        .collect();
    let probes = [
        harness("codex", "openai"),
        harness("antigravity", "antigravity"),
        api("openai"),
    ];
    let plan = ExecutionAccessPlan::resolve(Some(&run), &mine, &probes, None);
    assert!(plan.is_admitted(), "{:?}", plan.refusal());
    plan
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
    runtime_with(root, MockShell::new())
}

fn runtime_with(root: &std::path::Path, shell: MockShell) -> Seated {
    let invoke = Arc::new(InvokeVerb::new(Arc::new(MockToolExecutor::new())));
    Runtime::new(
        ExecVerb::new(Arc::new(shell)),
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
        let dir =
            std::env::temp_dir().join(format!("nika-task-routes-{tag}-{}", std::process::id()));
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
    event
        .fields
        .iter()
        .find(|f| f.key == key)
        .and_then(|f| match &f.value {
            FieldValue::String(text) => Some(text.as_str()),
            _ => None,
        })
}

fn terminal<'a>(events: &'a [Event], task: &str) -> &'a Event {
    events
        .iter()
        .find(|e| {
            matches!(e.kind, EventKind::TaskCompleted | EventKind::TaskFailed)
                && text(e, "task") == Some(task)
        })
        .unwrap_or_else(|| panic!("no terminal frame for `{task}`: {events:?}"))
}

const TWO_SEATS: &str = "nika: two-seats\nmodel: openai/gpt-6-astra\npermits: {}\nrun:\n  access: \
    { via: codex, protocol: acp }\n  reasoning: { effort: high }\ntasks:\n  write:\n    agent: { \
    prompt: \"write the brief\" }\n  paint:\n    agent:\n      prompt: \"paint the cover\"\n      \
    access: { via: antigravity, protocol: acp }\n";

/// One model, two seats: `write` rides the run's codex seat with the run's effort, `paint` its
/// own antigravity seat with none, each terminal frame naming its own route and selection, and
/// the boot manifest naming both seats.
#[tokio::test]
async fn two_tasks_on_one_model_ride_their_own_seats() {
    let project = Project::new("seats");
    let wf = parse(TWO_SEATS);
    let (codex, antigravity) = (Arc::new(Tape::default()), Arc::new(Tape::default()));
    let runtime = runtime(&project.0)
        .with_harness_backend(codex.clone(), "codex".into())
        .and_then(|rt| rt.with_harness_backend(antigravity.clone(), "antigravity".into()))
        .expect("seated")
        .with_access_plan(plan(&wf));
    let mut sink = VecSink::new();
    let report = nika_check::check(&wf);
    let outcome = runtime
        .run(&wf, &report, &mut DeterministicStamper::new(), &mut sink)
        .await
        .expect("the run settles");
    let events = sink.into_events();
    assert!(outcome.ok, "{events:?}");
    assert_eq!(
        *codex.asked.lock().expect("asked"),
        [("write the brief".to_owned(), Some("high".to_owned()))]
    );
    assert_eq!(
        *antigravity.asked.lock().expect("asked"),
        [("paint the cover".to_owned(), None)],
        "the run's effort is another route's value: it never travels"
    );
    let requirement = |task: &str| -> Value {
        let done = terminal(&events, task);
        serde_json::from_str(text(done, "access_requirement").expect("a requirement"))
            .expect("json")
    };
    assert_eq!(text(terminal(&events, "write"), "access_id"), Some("codex"));
    assert_eq!(
        text(terminal(&events, "paint"), "access_id"),
        Some("antigravity")
    );
    assert_eq!(
        requirement("write"),
        json!({"via": "codex", "protocol": "acp", "effort": "high"})
    );
    assert_eq!(
        requirement("paint"),
        json!({"via": "antigravity", "protocol": "acp"})
    );
    let started = events
        .iter()
        .find(|e| e.kind == EventKind::WorkflowStarted)
        .expect("an opening frame");
    assert_eq!(text(started, "harness_seat"), Some("codex,antigravity"));
}

/// The opening frame records the route an input picked, never the expression (spec 01 §run): a
/// run whose `run.access.via` reads `inputs.seat` names the default it took, or the caller's
/// value, and its task rides that seat alone.
#[tokio::test]
async fn the_opening_frame_names_the_route_an_input_picked() {
    let wf = parse(
        "nika: picked\nmodel: openai/gpt-6-astra\npermits: {}\ninputs:\n  seat: { type: { enum: \
         [codex, antigravity] }, default: codex }\nrun:\n  access: { via: \"${{ inputs.seat }}\", \
         protocol: acp }\ntasks:\n  write:\n    agent: { prompt: \"write the brief\" }\n",
    );
    for (value, seat) in [(None, "codex"), (Some("antigravity"), "antigravity")] {
        let project = Project::new(seat);
        let inputs: BTreeMap<String, Value> = value
            .map(|value| ("seat".to_owned(), json!(value)))
            .into_iter()
            .collect();
        let (codex, antigravity) = (Arc::new(Tape::default()), Arc::new(Tape::default()));
        let runtime = runtime(&project.0)
            .with_harness_backend(codex.clone(), "codex".into())
            .and_then(|rt| rt.with_harness_backend(antigravity.clone(), "antigravity".into()))
            .expect("seated")
            .with_var_overrides(inputs.clone())
            .with_access_plan(plan_for(&wf, &inputs));
        let mut sink = VecSink::new();
        let report = nika_check::check(&wf);
        let outcome = runtime
            .run(&wf, &report, &mut DeterministicStamper::new(), &mut sink)
            .await
            .expect("the run settles");
        let events = sink.into_events();
        assert!(outcome.ok, "{events:?}");
        let started = events
            .iter()
            .find(|e| e.kind == EventKind::WorkflowStarted)
            .expect("an opening frame");
        let recorded: Value =
            serde_json::from_str(text(started, "access_requirement").expect("the run's selection"))
                .expect("json");
        let picked = json!({"via": seat, "protocol": "acp"});
        assert_eq!(recorded, picked, "{value:?}");
        let rode = [("codex", &codex), ("antigravity", &antigravity)]
            .map(|(id, tape)| (id, tape.asked.lock().expect("asked").len()));
        let expected = ["codex", "antigravity"].map(|id| (id, usize::from(id == seat)));
        assert_eq!(rode, expected, "{value:?}");
    }
}

/// `vision:` is judged on the task's own route: `look`, whose own route resolves to the
/// engine's loop, is refused `NIKA-INFER-006` before any file is read, while `write`, on the
/// run's seat with the same model, is served. Asked by the model, `look` would ride the seat.
#[tokio::test]
async fn vision_is_refused_on_the_route_of_its_own_task() {
    let project = Project::new("vision");
    let wf = parse(
        "nika: one-model\nmodel: openai/gpt-6-astra\npermits:\n  fs: { read: [\"./refs/**\"] }\nrun:\n  \
         access: { via: codex, protocol: acp }\ntasks:\n  write:\n    agent: { prompt: \"write\" }\n  \
         look:\n    agent:\n      prompt: \"look\"\n      access: { via: openai }\n      vision:\n        \
         - { source: file, path: \"./refs/a.png\" }\n",
    );
    let codex = Arc::new(Tape::default());
    let runtime = runtime(&project.0)
        .with_harness_backend(codex.clone(), "codex".into())
        .expect("seated")
        .with_access_plan(plan(&wf));
    let mut sink = VecSink::new();
    let report = nika_check::check(&wf);
    let _ = runtime
        .run(&wf, &report, &mut DeterministicStamper::new(), &mut sink)
        .await
        .expect("the run settles");
    let events = sink.into_events();
    assert_eq!(
        *codex.asked.lock().expect("asked"),
        [("write".to_owned(), None)]
    );
    let refused = terminal(&events, "look");
    assert_eq!(refused.kind, EventKind::TaskFailed, "{refused:?}");
    let detail = text(refused, "detail").unwrap_or_default();
    assert!(detail.starts_with("NIKA-INFER-006"), "{refused:?}");
    assert!(
        detail.contains("declare a seat (`agent.access.protocol: acp`)"),
        "the remedy names the block that selects the task's route: {detail}"
    );
}

/// A model only the run decides is judged against the cap before its request, on the route of
/// the task that calls it: the task the run's seat serves is the subscription's to bound and
/// is sent, the task on its own API route is refused before any request (`NIKA-1704`). Asked by
/// the model, both would ride the seat.
#[tokio::test]
async fn a_run_decided_model_is_judged_on_the_route_of_its_task() {
    // An id no catalog prices: under a cap it is refused unless a seat bounds it.
    const UNPRICED: &str = "gemini/nika-b20-unpriced-canary";
    let project = Project::new("decided");
    let wf = parse(
        "nika: decided\npermits: { exec: [\"true\"] }\nrun:\n  access: { via: codex, protocol: \
         acp }\ntasks:\n  pick:\n    exec: { command: [\"true\"] }\n  on_seat:\n    with: { m: \
         \"${{ tasks.pick.output }}\" }\n    agent: { prompt: \"write\", model: \"${{ with.m }}\" }\n  \
         on_key:\n    with: { m: \"${{ tasks.pick.output }}\" }\n    agent:\n      prompt: \
         \"paint\"\n      model: \"${{ with.m }}\"\n      access: { via: gemini, protocol: api }\n",
    );
    let none = BTreeMap::new();
    let ask = |task: &RawTask| {
        let asked = nika_schema::selection::task_requirement(&wf, task, &none).expect("picked");
        RouteAsk::new(Vec::new(), VerbNeeds::new(false, true)).asking(asked)
    };
    let (on_seat, on_key) = (&wf.tasks[1].value, &wf.tasks[2].value);
    let own = [(on_key.id.value.clone(), ask(on_key))];
    let rows = [harness("codex", "gemini"), api("gemini")];
    let plan = ExecutionAccessPlan::resolve(Some(&ask(on_seat)), &own, &rows, None);
    assert!(plan.is_admitted(), "{:?}", plan.refusal());
    let codex = Arc::new(Tape::default());
    let runtime = runtime_with(&project.0, MockShell::new().enqueue_ok(UNPRICED))
        .with_harness_backend(codex.clone(), "codex".into())
        .expect("seated")
        .with_access_plan(plan)
        .with_max_cost_usd(Some(0.0));
    let mut sink = VecSink::new();
    let report = nika_check::check(&wf);
    let outcome = runtime
        .run(&wf, &report, &mut DeterministicStamper::new(), &mut sink)
        .await
        .expect("the launch cannot judge a model only the run decides");
    assert_eq!(
        *codex.asked.lock().expect("asked"),
        [("write".to_owned(), None)]
    );
    assert_eq!(outcome.records["on_seat"].status, TaskStatus::Success);
    let refused = outcome.records["on_key"].error.as_ref().expect("refused");
    assert_eq!(refused.code, "NIKA-1704", "{}", refused.message);
    assert!(
        refused
            .message
            .contains("refused before the provider request"),
        "{}",
        refused.message
    );
}
