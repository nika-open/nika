// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
//! a case file's sample answers a model step in place of the model, so a workflow's
//! branches are rehearsed offline. Each sample is judged against its task before any task runs
//! ([`SampleBook::admit`]); an admitted one is served where the step would send its request,
//! with no provider call; an `agent:` sample is the loop's final result alone; the outcome
//! counts the steps by what answered them and names the samples the run did not serve.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use bytes::Bytes;
use nika_check::CheckReport;
use nika_event::EventKind;
use nika_kernel::http::{HttpError, HttpPostDyn, HttpRequest, HttpResponse, HttpStreamResponse};
use nika_kernel::secret::Secret;
use nika_kernel_mock::{
    MockClock, MockProvider, MockShell, MockToolDefinitionProvider, MockToolExecutor,
};
use nika_providers::{ProviderRegistry, ProvidersConfig};
use nika_runtime::{
    AnswerUnused, DeterministicStamper, ModelSteps, RunOutcome, Runtime, RuntimeConfig, SampleBook,
    SampleRefusal, TaskStatus, UnusedSample, VecSink,
};
use nika_schema::raw::RawWorkflow;
use nika_verb_agent::AgentVerb;
use nika_verb_exec::ExecVerb;
use nika_verb_infer::InferVerb;
use nika_verb_invoke::InvokeVerb;
use serde_json::json;

/// A ticket the mock default always labels `routine` (an enum answers its first entry), and the
/// escalation only an `urgent` label opens.
const TRIAGE: &str = r#"
nika: triage
model: mock/echo
tasks:
  classify:
    infer:
      prompt: "Is this ticket urgent? The printer is on fire."
      schema:
        type: object
        properties:
          label: { type: string, enum: [routine, urgent] }
        required: [label]
        additionalProperties: false
  escalate:
    with: { label: "${{ tasks.classify.output.label }}" }
    when: ${{ with.label == 'urgent' }}
    infer: { prompt: "Write the escalation note." }
outputs:
  label: ${{ tasks.classify.output.label }}
  escalation: ${{ tasks.escalate.output }}
"#;

const URGENT: &str =
    r#"{"nika_case": 1, "samples": {"classify": {"answer": {"label": "urgent"}}}}"#;

/// A fan-out over a literal list of three items.
const FAN: &str = r#"
nika: fan
model: mock/echo
tasks:
  rate:
    for_each: { items: ["alpha", "beta", "gamma"] }
    infer: { prompt: "rate ${{ item }}" }
outputs:
  rates: ${{ tasks.rate.output }}
"#;

/// A task whose answer meets its `returns:` contract (no `schema:`).
const SCORED: &str = "nika: scored\nmodel: mock/echo\ntasks:\n  score:\n    infer: { prompt: \"score it\" }\n    returns: { object: { score: integer } }\n";

/// A fan-out over a collection the run resolves: its item count is known only then.
const DYNAMIC: &str = "nika: fan\nmodel: mock/echo\nconst:\n  words: [\"alpha\", \"beta\"]\ntasks:\n  rate:\n    for_each: { items: \"${{ const.words }}\" }\n    infer: { prompt: \"rate ${{ item }}\" }\n";

/// An agent the mock default would drive into its granted tool.
const AGENT: &str = r#"
nika: plan
model: mock/echo
permits:
  tools: ["nika:jq"]
tasks:
  plan:
    agent:
      prompt: "Plan the release."
      tools: ["nika:jq"]
outputs:
  plan: ${{ tasks.plan.output }}
"#;

fn checked(yaml: &str) -> (RawWorkflow, CheckReport) {
    let wf = nika_schema::parse(
        yaml,
        nika_schema::FileId::new(0),
        nika_schema::ParseMode::Strict,
    )
    .expect("fixture parses");
    let report = nika_check::check(&wf);
    assert!(report.is_clean(), "fixture passes the ladder: {report:?}");
    (wf, report)
}

fn admitted(case: &str, wf: &RawWorkflow) -> SampleBook {
    SampleBook::admit(case, wf).unwrap_or_else(|refusals| panic!("admitted: {refusals:?}"))
}

fn refusals(case: &str, yaml: &str) -> Vec<SampleRefusal> {
    let (wf, _) = checked(yaml);
    SampleBook::admit(case, &wf).expect_err("the case file is refused")
}

/// The seams a run is built on: the agent's provider and the tool plane are kept to read
/// what they were asked.
struct Seams {
    provider: MockProvider,
    tools: MockToolExecutor,
}

impl Seams {
    fn new() -> Self {
        Self {
            provider: MockProvider::new("mock"),
            tools: MockToolExecutor::new(),
        }
    }
}

async fn run_on(yaml: &str, case: Option<&str>, seams: &Seams) -> (RunOutcome, VecSink) {
    let (wf, report) = checked(yaml);
    let samples = case.map_or_else(SampleBook::default, |case| admitted(case, &wf));
    let registry = Arc::new(ProviderRegistry::without_http(ProvidersConfig::default()));
    let invoke = Arc::new(InvokeVerb::new(Arc::new(seams.tools.clone())));
    let runtime = Runtime::new(
        ExecVerb::new(Arc::new(MockShell::new())),
        Arc::clone(&invoke),
        InferVerb::new(registry, "mock/echo"),
        AgentVerb::new(
            Arc::new(seams.provider.clone()),
            invoke,
            Arc::new(MockToolDefinitionProvider::new()),
            "mock/echo",
        ),
        MockClock::new(),
        RuntimeConfig::default(),
    )
    .with_samples(samples);
    let mut stamper = DeterministicStamper::new();
    let mut sink = VecSink::new();
    let outcome = runtime
        .run(&wf, &report, &mut stamper, &mut sink)
        .await
        .expect("the run settles");
    (outcome, sink)
}

async fn run(yaml: &str, case: Option<&str>) -> (RunOutcome, VecSink) {
    run_on(yaml, case, &Seams::new()).await
}

/// The outcome's counts: steps answered from samples, of them the agents', and by the model.
fn counts(steps: &ModelSteps) -> (u32, u32, u32) {
    (
        steps.from_samples,
        steps.agent_from_samples,
        steps.from_model,
    )
}

/// The mock default never opens the escalation; a sample that labels the ticket `urgent`
/// does, and the escalation itself is answered by the mock default.
#[tokio::test]
async fn a_sample_drives_a_when_branch_the_mock_default_never_takes() {
    let (default, _) = run(TRIAGE, None).await;
    assert!(default.ok, "{default:?}");
    assert_eq!(default.outputs["label"], json!("routine"));
    assert_eq!(default.records["escalate"].status, TaskStatus::Skipped);
    assert_eq!(
        counts(&default.model_steps),
        (0, 0, 1),
        "a run handed no case"
    );

    let (sampled, sink) = run(TRIAGE, Some(URGENT)).await;
    assert!(sampled.ok, "{sampled:?}");
    assert_eq!(sampled.outputs["label"], json!("urgent"));
    assert_eq!(sampled.records["escalate"].status, TaskStatus::Success);
    let escalation = sampled.outputs["escalation"]
        .as_str()
        .expect("a text answer");
    assert!(
        escalation.starts_with("mock(echo)") && escalation.contains("escalation note"),
        "the opened branch is the mock default's: {escalation}"
    );
    assert_eq!(counts(&sampled.model_steps), (1, 0, 1));
    let served = sink
        .events()
        .iter()
        .find(|e| e.kind == EventKind::TaskCompleted && e.str_field("task") == Some("classify"))
        .expect("classify completes");
    assert_eq!(served.str_field("note"), Some("infer · sample"));
    for key in ["model", "model_served", "tokens", "cost_usd"] {
        assert!(
            served.field(key).is_none(),
            "a served sample carries no `{key}`"
        );
    }
}

/// `answer` answers every item of a fan-out; `items` gives one item its own answer, by index.
/// An item with neither keeps the mock default.
#[tokio::test]
async fn a_fan_out_takes_the_default_answer_and_each_item_override() {
    let case =
        r#"{"nika_case": 1, "samples": {"rate": {"answer": "plain", "items": {"1": "special"}}}}"#;
    let (outcome, _) = run(FAN, Some(case)).await;
    assert!(outcome.ok, "{outcome:?}");
    assert_eq!(
        outcome.outputs["rates"],
        json!(["plain", "special", "plain"])
    );
    assert_eq!(counts(&outcome.model_steps), (3, 0, 0));

    let only_last = r#"{"nika_case": 1, "samples": {"rate": {"items": {"2": "last"}}}}"#;
    let (outcome, _) = run(FAN, Some(only_last)).await;
    assert!(outcome.ok, "{outcome:?}");
    let rates = outcome.outputs["rates"]
        .as_array()
        .expect("one answer per item");
    assert_eq!(rates.len(), 3);
    assert_eq!(rates[2], json!("last"));
    for (n, rate) in rates.iter().take(2).enumerate() {
        let text = rate.as_str().expect("a text answer");
        assert!(
            text.starts_with("mock(echo)"),
            "item {n} keeps the mock: {text}"
        );
    }
    assert_eq!(counts(&outcome.model_steps), (1, 0, 2));
}

/// An `agent:` sample is the loop's final result alone: the provider is never asked, no tool
/// is called, no turn or tool frame is written, and the step is counted as an agent's.
#[tokio::test]
async fn an_agent_sample_is_its_final_result_and_runs_no_tool() {
    let seams = Seams::new();
    let case = r#"{"nika_case": 1, "samples": {"plan": {"answer": "ship on friday"}}}"#;
    let (outcome, sink) = run_on(AGENT, Some(case), &seams).await;
    assert!(outcome.ok, "{outcome:?}");
    assert_eq!(outcome.outputs["plan"], json!("ship on friday"));
    assert!(
        seams.provider.captured_requests().is_empty(),
        "no turn was played"
    );
    assert!(seams.tools.captured_calls().is_empty(), "no tool ran");
    let tool_frames: Vec<&str> = (sink.events().iter())
        .map(|e| e.kind.as_str())
        .filter(|kind| *kind == "tool_invoked" || kind.starts_with("agent_"))
        .collect();
    assert!(
        tool_frames.is_empty(),
        "no tool or turn frame: {tool_frames:?}"
    );
    let done = sink
        .events()
        .iter()
        .find(|e| e.kind == EventKind::TaskCompleted && e.str_field("task") == Some("plan"))
        .expect("plan completes");
    assert_eq!(done.str_field("note"), Some("agent · sample"));
    assert_eq!(counts(&outcome.model_steps), (1, 1, 0));
}

/// Every request a run sends to a provider, answered with one OpenAI-shaped completion.
#[derive(Default)]
struct ProviderSpy {
    requests: Mutex<Vec<HttpRequest>>,
}

const OPENAI_OK: &str = r#"{"id":"cc","model":"m",
    "choices":[{"message":{"content":"ok"},"finish_reason":"stop"}],
    "usage":{"prompt_tokens":1,"completion_tokens":1}}"#;

impl HttpPostDyn for ProviderSpy {
    async fn post(&self, request: HttpRequest) -> Result<HttpResponse, HttpError> {
        self.requests.lock().expect("spy").push(request.clone());
        Ok(HttpResponse::new(
            200,
            BTreeMap::new(),
            Bytes::from_static(OPENAI_OK.as_bytes()),
            request.url,
        ))
    }

    async fn send_streaming(&self, _request: HttpRequest) -> Result<HttpStreamResponse, HttpError> {
        Err(HttpError::Unsupported {
            reason: "streaming is not exercised here".to_owned(),
        })
    }
}

/// A task that pins a cloud model and has a sample sends nothing: the spy at the provider's
/// HTTP seam sees the one request of the task beside it, which has none.
#[tokio::test]
async fn a_sampled_step_calls_no_provider_even_with_a_pinned_model() {
    let yaml = r#"
nika: pinned
model: mock/echo
tasks:
  sampled:
    infer: { model: openai/gpt-4o-mini, prompt: "answered from the case file" }
  asked:
    infer: { model: openai/gpt-4o-mini, prompt: "answered by the provider" }
outputs:
  sampled: ${{ tasks.sampled.output }}
  asked: ${{ tasks.asked.output }}
"#;
    let (wf, report) = checked(yaml);
    let case = r#"{"nika_case": 1, "samples": {"sampled": {"answer": "from the case"}}}"#;
    let spy = Arc::new(ProviderSpy::default());
    let registry = Arc::new(ProviderRegistry::new(
        Arc::clone(&spy),
        ProvidersConfig::new().with_key("openai", Secret::new("sk-test")),
    ));
    let invoke = Arc::new(InvokeVerb::new(Arc::new(MockToolExecutor::new())));
    let runtime = Runtime::new(
        ExecVerb::new(Arc::new(MockShell::new())),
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
    )
    .with_samples(admitted(case, &wf));
    let mut stamper = DeterministicStamper::new();
    let mut sink = VecSink::new();
    let outcome = runtime
        .run(&wf, &report, &mut stamper, &mut sink)
        .await
        .expect("the run settles");
    assert!(outcome.ok, "{outcome:?}");
    assert_eq!(outcome.outputs["sampled"], json!("from the case"));
    assert_eq!(outcome.outputs["asked"], json!("ok"));
    let requests = spy.requests.lock().expect("spy").clone();
    assert_eq!(requests.len(), 1, "only the task with no sample asked");
    let body = requests[0]
        .body
        .as_deref()
        .map(String::from_utf8_lossy)
        .unwrap_or_default();
    assert!(body.contains("answered by the provider"), "{body}");
    assert!(!body.contains("answered from the case file"), "{body}");
    assert_eq!(counts(&outcome.model_steps), (1, 0, 1));
}

/// A sample is judged against its task's effective schema before any task runs, with the
/// structured lane's own validator: `schema:`, else the projection of `returns:`, else text.
/// Each violation is `NIKA-INFER-002`, named by task, item and JSON pointer.
#[test]
fn a_sample_that_breaks_its_schema_is_refused_by_task_item_and_pointer() {
    let maybe = r#"{"nika_case": 1, "samples": {"classify": {"answer": {"label": "maybe"}}}}"#;
    let refused = refusals(maybe, TRIAGE);
    assert!(
        matches!(
            refused.as_slice(),
            [SampleRefusal::Breaks { task, item: None, pointer, .. }]
                if task == "classify" && pointer == "/label"
        ),
        "{refused:?}"
    );
    let said = refused[0].to_string();
    assert!(
        said.starts_with("NIKA-INFER-002 · sample `classify` · at `/label`: "),
        "the contract's code, the task and the pointer: {said}"
    );

    let high = r#"{"nika_case": 1, "samples": {"score": {"answer": {"score": "high"}}}}"#;
    let refused = refusals(high, SCORED);
    assert!(
        matches!(
            refused.first(),
            Some(SampleRefusal::Breaks { task, pointer, .. }) if task == "score" && pointer == "/score"
        ),
        "`returns:` is the contract when no `schema:` is declared: {refused:?}"
    );

    let item = r#"{"nika_case": 1, "samples": {"rate": {"answer": "plain", "items": {"2": 7}}}}"#;
    let refused = refusals(item, FAN);
    assert!(
        matches!(
            refused.as_slice(),
            [SampleRefusal::Breaks { task, item: Some(2), pointer, .. }]
                if task == "rate" && pointer.is_empty()
        ),
        "a text step's sample is a string: {refused:?}"
    );
    let said = refused[0].to_string();
    assert!(
        said.starts_with("NIKA-INFER-002 · sample `rate` item 2 · the whole answer: "),
        "{said}"
    );
}

/// A sample for a task the workflow does not have, for a task that asks no model, or for an
/// item its task never has is refused before any task runs.
#[test]
fn samples_naming_no_task_no_model_step_or_no_item_are_refused() {
    let yaml = "nika: mixed\nmodel: mock/echo\npermits: { tools: [\"nika:jq\"] }\ntasks:\n  shape:\n    invoke: { tool: \"nika:jq\", args: { input: 1, expression: \".\" } }\n  talk:\n    infer: { prompt: \"hello\" }\n";
    let nobody = r#"{"nika_case": 1, "samples": {"nobody": {"answer": "x"}}}"#;
    assert_eq!(
        refusals(nobody, yaml),
        vec![SampleRefusal::UnknownTask {
            task: "nobody".to_owned()
        }]
    );
    let tool = r#"{"nika_case": 1, "samples": {"shape": {"answer": "x"}}}"#;
    assert_eq!(
        refusals(tool, yaml),
        vec![SampleRefusal::NotAModelStep {
            task: "shape".to_owned(),
            verb: "invoke"
        }]
    );
    let no_fan = r#"{"nika_case": 1, "samples": {"talk": {"items": {"0": "x"}}}}"#;
    assert_eq!(
        refusals(no_fan, yaml),
        vec![SampleRefusal::NoSuchItem {
            task: "talk".to_owned(),
            item: 0,
            items: None
        }]
    );
    let past = r#"{"nika_case": 1, "samples": {"rate": {"items": {"3": "x", "1": "y"}}}}"#;
    let refused = refusals(past, FAN);
    assert_eq!(
        refused,
        vec![SampleRefusal::NoSuchItem {
            task: "rate".to_owned(),
            item: 3,
            items: Some(3)
        }]
    );
    assert!(
        refused[0].to_string().contains("lists 3 items"),
        "{refused:?}"
    );
}

/// A case file is data: one JSON object of `nika_case` 1 and `samples`. Another key, another
/// format, a sample with no answer or an item key that is not an index is refused.
#[test]
fn a_case_file_is_data_and_anything_else_is_refused() {
    let (wf, _) = checked(TRIAGE);
    for (text, said) in [
        ("not json", "it is not JSON"),
        ("[1]", "one JSON object"),
        (
            r#"{"nika_case": 1, "samples": {}, "run": "rm -rf"}"#,
            "`run` is not a case file key",
        ),
        (r#"{"samples": {}}"#, "declares none"),
        (r#"{"nika_case": 2, "samples": {}}"#, "declares 2"),
        (
            r#"{"nika_case": 1, "samples": []}"#,
            "`samples` is an object",
        ),
        (
            r#"{"nika_case": 1, "samples": {"classify": {"anwser": 1}}}"#,
            "`anwser` is not a sample key",
        ),
        (
            r#"{"nika_case": 1, "samples": {"classify": {}}}"#,
            "holds no answer",
        ),
        (
            r#"{"nika_case": 1, "samples": {"classify": {"items": {"01": 1}}}}"#,
            "item `01` is not an item index",
        ),
        (
            r#"{"nika_case": 1, "samples": {"classify": {"items": {"-1": 1}}}}"#,
            "item `-1` is not an item index",
        ),
    ] {
        let refused = SampleBook::admit(text, &wf).expect_err(text);
        let [SampleRefusal::Format(why)] = refused.as_slice() else {
            panic!("{text}: one format refusal, got {refused:?}");
        };
        assert!(why.contains(said), "{text}: {why}");
        let line = refused[0].to_string();
        assert!(
            line.starts_with("not a case file this engine reads: ") && !line.contains("NIKA-"),
            "a defect of the case file breaks no contract code: {line}"
        );
    }
}

/// A sample that meets `returns:` (the task declares no `schema:`) is served as its value.
#[tokio::test]
async fn a_sample_that_meets_returns_is_served_as_the_task_value() {
    let three = r#"{"nika_case": 1, "samples": {"score": {"answer": {"score": 3}}}}"#;
    let (outcome, _) = run(SCORED, Some(three)).await;
    assert!(outcome.ok, "{outcome:?}");
    assert_eq!(outcome.records["score"].output, json!({ "score": 3 }));
    assert_eq!(counts(&outcome.model_steps), (1, 0, 0));
}

/// A sample the run did not serve is named like an unused `--answer`: its task's `when:`
/// closed; and an `items` entry no item of a fan-out resolved at run time was dispatched for,
/// beside an `answer` or alone.
#[tokio::test]
async fn an_unused_sample_is_named_like_an_unused_answer() {
    let routine = r#"{"nika_case": 1, "samples": {"escalate": {"answer": "never read"}}}"#;
    let (outcome, _) = run(TRIAGE, Some(routine)).await;
    assert!(outcome.ok, "{outcome:?}");
    assert_eq!(
        outcome.model_steps.unused,
        vec![UnusedSample::Task {
            task: "escalate".to_owned(),
            why: AnswerUnused::WhenClosed
        }]
    );
    assert_eq!(outcome.model_steps.unused[0].task(), "escalate");
    let item_five = [UnusedSample::Item {
        task: "rate".to_owned(),
        item: 5,
    }];

    // The collection resolves at run time: item 5 can only be found missing then.
    let past =
        r#"{"nika_case": 1, "samples": {"rate": {"answer": "plain", "items": {"5": "never"}}}}"#;
    let (outcome, _) = run(DYNAMIC, Some(past)).await;
    assert!(outcome.ok, "{outcome:?}");
    assert_eq!(outcome.records["rate"].output, json!(["plain", "plain"]));
    assert_eq!(counts(&outcome.model_steps), (2, 0, 0));
    assert_eq!(outcome.model_steps.unused, item_five);

    // `items` alone: no dispatched item has an answer, the mock default answers each, and the
    // entry is still named.
    let only_past = r#"{"nika_case": 1, "samples": {"rate": {"items": {"5": "never"}}}}"#;
    let (outcome, _) = run(DYNAMIC, Some(only_past)).await;
    assert!(outcome.ok, "{outcome:?}");
    assert_eq!(counts(&outcome.model_steps), (0, 0, 2));
    assert_eq!(outcome.model_steps.unused, item_five);
}

/// A run handed no samples asks its model at every step, as before, and counts each answer;
/// so does a run whose case file holds no sample.
#[tokio::test]
async fn a_run_with_no_case_file_asks_its_model_and_counts_each_step() {
    for case in [None, Some(r#"{"nika_case": 1}"#)] {
        let (outcome, _) = run(FAN, case).await;
        assert!(outcome.ok, "{case:?}: {outcome:?}");
        let rates = outcome.outputs["rates"].as_array().expect("three answers");
        assert!(
            rates.iter().all(|rate| rate
                .as_str()
                .is_some_and(|text| text.starts_with("mock(echo)"))),
            "{case:?}: {rates:?}"
        );
        assert_eq!(counts(&outcome.model_steps), (0, 0, 3), "{case:?}");
        assert_eq!(
            outcome.model_steps.unused,
            Vec::<UnusedSample>::new(),
            "{case:?}"
        );
    }
}
