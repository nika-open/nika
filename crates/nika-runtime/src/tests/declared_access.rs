// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The authored `run.access` + `run.reasoning.effort` from the FILE to the
//! wire: parser → the declared plan (no flag) → dispatch → the agent verb
//! → the real ACP client driver against a scripted codex-acp peer that
//! asserts every configuration payload. The terminal frames carry the
//! authored requirement and the call's receipt; the API provider beside
//! the seat is never dialed; an unoffered effort refuses with ZERO
//! prompts; an `infer:` over the codex ACP route is admitted at the gate
//! (its completion profile is attested); and a changed effort changes the
//! resume identity.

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

fn workflow(effort: &str, verb: &str) -> RawWorkflow {
    let body = match verb {
        "agent" => "    agent:\n      prompt: \"summarise the invariants\"\n",
        _ => "    infer:\n      prompt: \"summarise the invariants\"\n",
    };
    let yaml = format!(
        "nika: declared-access\nmodel: {MODEL}\npermits: {{}}\nrun:\n  access:\n    via: codex\n    \
         protocol: acp\n    fallback: none\n  reasoning:\n    effort: {effort}\ntasks:\n  ask:\n{body}"
    );
    nika_schema::parse(
        &yaml,
        nika_schema::FileId::new(0),
        nika_schema::ParseMode::Strict,
    )
    .expect("the ratified shape parses")
}

/// This machine: an `openai` key READY and a signed-in codex seat — the key
/// must never be substituted for the file's route.
fn probes() -> Vec<ProviderProbe> {
    let api = ProviderProbe::new(
        "openai",
        true,
        true,
        "OPENAI_API_KEY",
        false,
        ProviderReadiness::new(
            true,
            true,
            None,
            None,
            true,
            ExecutionLocus::Cloud,
            AccessClass::Api,
        ),
        "https://api.openai.com",
    );
    let codex = ProviderProbe::new(
        "codex",
        false,
        true,
        "",
        false,
        ProviderReadiness::new(
            true,
            true,
            None,
            None,
            false,
            ExecutionLocus::Loopback,
            AccessClass::Harness,
        ),
        "",
    )
    .with_serves(vec!["openai".to_owned()]);
    vec![api, codex]
}

/// The plan the CLI door resolves for this file with NO `--access` flag.
fn plan(wf: &RawWorkflow, infer: bool) -> ExecutionAccessPlan {
    let requirement = wf
        .run
        .as_ref()
        .and_then(|run| run.value.access_requirement())
        .expect("declared");
    let needs = [ModelNeed::new(MODEL, infer, !infer)];
    nika_providers::resolve_execution_plan_declared(
        &needs,
        &probes(),
        None,
        VerbNeeds::new(infer, !infer),
        Some(&requirement),
    )
}

type Peer = (
    BufReader<tokio::io::ReadHalf<tokio::io::DuplexStream>>,
    tokio::io::WriteHalf<tokio::io::DuplexStream>,
);

async fn read(peer: &mut Peer) -> Option<Value> {
    let mut line = String::new();
    let n = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        peer.0.read_line(&mut line),
    )
    .await
    .expect("dialogue settles")
    .expect("read");
    (n != 0).then(|| serde_json::from_str(&line).expect("json"))
}

async fn write(peer: &mut Peer, message: &Value) {
    let mut bytes = serde_json::to_vec(message).expect("json");
    bytes.push(b'\n');
    peer.1.write_all(&bytes).await.expect("write");
}

async fn reply(peer: &mut Peer, request: &Value, result: Value) {
    write(
        peer,
        &json!({"jsonrpc":"2.0","id":request["id"],"result":result}),
    )
    .await;
}

fn config(model: &str, effort: &str, efforts: &[&str]) -> Value {
    let select = |id: &str, category: &str, current: &str, values: &[&str]| {
        json!({"id":id,"name":id,"category":category,"type":"select","currentValue":current,
            "options":values.iter().map(|v| json!({"value":v,"name":v})).collect::<Vec<_>>()})
    };
    json!([
        select("model", "model", model, &["gpt-5.5", "gpt-6-astra"]),
        select("reasoning_effort", "thought_level", effort, efforts)
    ])
}

/// A scripted codex-acp: the default model offers low/medium; selecting
/// `gpt-6-astra` refreshes the effort set to `refreshed`. Every request
/// the client sends is recorded (method + params).
async fn codex_peer(
    mut peer: Peer,
    refreshed: &'static [&'static str],
    seen: Arc<Mutex<Vec<Value>>>,
) {
    let mut next = read(&mut peer).await;
    while let Some(request) = next {
        seen.lock()
            .expect("seen")
            .push(json!({"method":request["method"],"params":request["params"]}));
        match request["method"].as_str() {
            Some("initialize") => reply(&mut peer, &request, json!({"protocolVersion":1})).await,
            Some("session/new") => {
                let result = json!({"sessionId":"s-run","configOptions":config("gpt-5.5", "medium", &["low", "medium"])});
                reply(&mut peer, &request, result).await;
            }
            Some("session/set_config_option") if request["params"]["configId"] == "model" => {
                let model = request["params"]["value"].as_str().expect("value");
                let options = json!({"configOptions":config(model, "medium", refreshed)});
                reply(&mut peer, &request, options).await;
            }
            Some("session/set_config_option") => {
                let effort = request["params"]["value"].as_str().expect("value");
                let options = json!({"configOptions":config("gpt-6-astra", effort, refreshed)});
                reply(&mut peer, &request, options).await;
            }
            Some("session/prompt") => {
                write(
                    &mut peer,
                    &json!({"jsonrpc":"2.0","method":"session/update","params":{
                    "sessionId":"s-run","update":{"sessionUpdate":"agent_message_chunk",
                    "content":{"type":"text","text":"three invariants"}}}}),
                )
                .await;
                reply(&mut peer, &request, json!({"stopReason":"end_turn"})).await;
            }
            other => panic!("unexpected client request {other:?}"),
        }
        next = read(&mut peer).await;
    }
}

/// The seat backend: each delegated run drives the REAL client over a
/// duplex against the scripted peer.
struct ScriptedCodex {
    refreshed: &'static [&'static str],
    seen: Arc<Mutex<Vec<Value>>>,
}

impl DynAgentBackend for ScriptedCodex {
    fn run_agent_boxed(
        &self,
        request: HarnessRequest,
    ) -> Pin<Box<dyn Future<Output = Result<HarnessEventStream, HarnessError>> + Send + '_>> {
        let (ours, theirs) = tokio::io::duplex(64 * 1024);
        let (client_read, client_write) = tokio::io::split(ours);
        let (peer_read, peer_write) = tokio::io::split(theirs);
        tokio::spawn(codex_peer(
            (BufReader::new(peer_read), peer_write),
            self.refreshed,
            Arc::clone(&self.seen),
        ));
        Box::pin(async move { Ok(nika_harness::drive(client_read, client_write, request)) })
    }
}

type SeatRuntime = Runtime<
    MockShell,
    MockToolExecutor,
    nika_providers::NoHttp,
    MockProvider,
    MockToolDefinitionProvider,
    MockClock,
>;

fn runtime(api: Arc<MockProvider>) -> SeatRuntime {
    let invoke = Arc::new(InvokeVerb::new(Arc::new(MockToolExecutor::new())));
    Runtime::new(
        ExecVerb::new(Arc::new(MockShell::new())),
        Arc::clone(&invoke),
        InferVerb::new(
            Arc::new(nika_providers::ProviderRegistry::without_http(
                nika_providers::ProvidersConfig::new(),
            )),
            MODEL,
        ),
        AgentVerb::new(
            api,
            invoke,
            Arc::new(MockToolDefinitionProvider::new()),
            MODEL,
        ),
        MockClock::new(),
        RuntimeConfig::default(),
    )
}

fn text<'a>(event: &'a Event, key: &str) -> Option<&'a str> {
    event
        .fields
        .iter()
        .find(|kv| kv.key == key)
        .and_then(|kv| match &kv.value {
            FieldValue::String(value) => Some(value.as_str()),
            _ => None,
        })
}

async fn run(
    effort: &str,
    refreshed: &'static [&'static str],
) -> (RunOutcome, Vec<Event>, Vec<Value>, usize) {
    let wf = workflow(effort, "agent");
    let report = nika_check::check(&wf);
    assert!(report.is_clean(), "{report:?}");
    let plan = plan(&wf, false);
    assert!(plan.is_admitted(), "{:?}", plan.pin_refusal());
    assert_eq!(
        plan.seats().first().copied(),
        Some("codex"),
        "the file alone seats codex"
    );
    let api = Arc::new(MockProvider::new("mock").enqueue_text("never asked"));
    let seen = Arc::new(Mutex::new(Vec::new()));
    let backend = Arc::new(ScriptedCodex {
        refreshed,
        seen: Arc::clone(&seen),
    });
    let runtime = runtime(Arc::clone(&api))
        .with_access_plan(plan)
        .with_harness_backend(backend, "codex".into())
        .expect("seated");
    let mut sink = VecSink::new();
    let outcome = runtime
        .run(&wf, &report, &mut DeterministicStamper::new(), &mut sink)
        .await
        .expect("the run settles");
    let seen = seen.lock().expect("seen").clone();
    (
        outcome,
        sink.into_events(),
        seen,
        api.captured_requests().len(),
    )
}

#[tokio::test]
async fn the_file_route_model_and_effort_reach_the_session_before_the_prompt() {
    let (outcome, events, seen, api_calls) = run("xhigh", &["medium", "high", "xhigh"]).await;
    assert!(outcome.ok, "{events:?}");
    let methods: Vec<&str> = seen.iter().filter_map(|r| r["method"].as_str()).collect();
    assert_eq!(
        methods,
        [
            "initialize",
            "session/new",
            "session/set_config_option",
            "session/set_config_option",
            "session/prompt"
        ],
        "configure, read back, then exactly one prompt"
    );
    assert_eq!(
        seen[2]["params"],
        json!({"sessionId":"s-run","configId":"model","value":"gpt-6-astra"})
    );
    assert_eq!(
        seen[3]["params"],
        json!({"sessionId":"s-run","configId":"reasoning_effort","value":"xhigh"})
    );
    assert_eq!(
        api_calls, 0,
        "the ready API key beside the seat is never dialed"
    );
    let done = events
        .iter()
        .find(|e| e.kind == EventKind::TaskCompleted)
        .expect("completed");
    assert_eq!(text(done, "access"), Some("harness"));
    assert_eq!(text(done, "access_id"), Some("codex"));
    let requirement: Value =
        serde_json::from_str(text(done, "access_requirement").expect("requirement")).expect("json");
    assert_eq!(
        requirement,
        json!({"via":"codex","protocol":"acp","fallback":"none","effort":"xhigh"})
    );
    let selection: Value =
        serde_json::from_str(text(done, "access_selection").expect("receipt")).expect("json");
    assert_eq!(
        selection,
        json!({
            "schema": "nika/access-selection@1",
            "protocol": "acp",
            "model": {"requested": MODEL, "option": "model", "transmitted": "gpt-6-astra",
                "configured": "gpt-6-astra", "configured_source": "confirmed_selection"},
            "effort": {"requested": "xhigh", "option": "reasoning_effort", "transmitted": "xhigh",
                "configured": "xhigh", "configured_source": "confirmed_selection"},
            "responder": {"model": null, "evidence": "unknown"}
        })
    );
    let opening = events.first().expect("an opening frame");
    let boot_requirement = events
        .iter()
        .find_map(|e| text(e, "access_requirement").filter(|_| e.kind != EventKind::TaskCompleted));
    assert!(
        boot_requirement.is_some(),
        "the prologue records the authored selection: {opening:?}"
    );
}

#[tokio::test]
async fn an_effort_the_selected_model_does_not_offer_refuses_with_zero_prompts() {
    let (outcome, events, seen, api_calls) = run("xhigh", &["low", "medium", "high"]).await;
    assert!(!outcome.ok);
    assert!(
        !seen.iter().any(|r| r["method"] == "session/prompt"),
        "zero prompts: {seen:?}"
    );
    assert_eq!(api_calls, 0, "no substitute route");
    let failed = events
        .iter()
        .find(|e| e.kind == EventKind::TaskFailed)
        .expect("task_failed");
    let detail = text(failed, "detail").expect("detail");
    assert!(
        detail.starts_with("NIKA-INFER-001 · ")
            && detail.contains("`xhigh`")
            && detail.contains("low · medium · high"),
        "{detail}"
    );
    // The code is the one a workflow names; the class and its diagnostic number are the
    // record's details, and the proven refusal's row names the class too.
    let recorded: Value =
        serde_json::from_str(text(failed, "outcome").expect("outcome")).expect("json");
    assert_eq!(
        recorded["payload"]["error"]["details"]["access"],
        json!({"class": "selection", "diagnostic": "NIKA-1805"})
    );
    let refused: Value =
        serde_json::from_str(text(failed, "access_refused").expect("a refusal")).expect("json");
    assert_eq!(refused["class"], "selection");
    assert_eq!(refused["seat"], "codex");
}

/// The infer role over the codex ACP route is admitted at the gate: its
/// completion profile is attested (the turn itself is proven by the
/// harness's scripted Codex peers and the live qualification).
#[test]
fn an_infer_task_over_the_codex_acp_route_is_admitted_at_the_gate() {
    let wf = workflow("high", "infer");
    let plan = plan(&wf, true);
    assert!(plan.is_admitted(), "{:?}", plan.pin_refusal());
    assert_eq!(plan.seats().first().copied(), Some("codex"));
}

#[test]
fn a_changed_effort_changes_the_resume_identity() {
    let stamp_of = |effort: &str| {
        let wf = workflow(effort, "agent");
        let runtime =
            runtime(Arc::new(MockProvider::new("mock"))).with_access_plan(plan(&wf, false));
        let ctx = runtime.resume_context(&wf, &BTreeMap::new());
        let task = &wf.tasks[0].value;
        resume::stamp(
            task,
            &BTreeMap::new(),
            &BTreeMap::new(),
            &BTreeMap::new(),
            &ctx,
        )
        .expect("eligible")
        .def_hash
    };
    assert_eq!(stamp_of("high"), stamp_of("high"), "stable");
    assert_ne!(
        stamp_of("high"),
        stamp_of("low"),
        "a changed effort never reuses the old output"
    );
}

/// A seat whose adapter is gone at the call.
struct GoneSeat;

impl DynAgentBackend for GoneSeat {
    fn run_agent_boxed(
        &self,
        _request: HarnessRequest,
    ) -> Pin<Box<dyn Future<Output = Result<HarnessEventStream, HarnessError>> + Send + '_>> {
        Box::pin(async {
            Err(HarnessError::Unavailable {
                reason: "codex-acp exited before initialize".into(),
            })
        })
    }
}

/// `fallback: none` survives a run-time liveness failure: the task fails
/// with the seat's typed class, and the READY API key is never dialed.
#[tokio::test]
async fn a_seat_lost_at_the_call_fails_typed_and_never_falls_back() {
    let wf = workflow("high", "agent");
    let report = nika_check::check(&wf);
    let api = Arc::new(MockProvider::new("mock").enqueue_text("never asked"));
    let runtime = runtime(Arc::clone(&api))
        .with_access_plan(plan(&wf, false))
        .with_harness_backend(Arc::new(GoneSeat), "codex".into())
        .expect("seated");
    let mut sink = VecSink::new();
    let outcome = runtime
        .run(&wf, &report, &mut DeterministicStamper::new(), &mut sink)
        .await
        .expect("the run settles");
    assert!(!outcome.ok);
    let events = sink.into_events();
    let failed = events
        .iter()
        .find(|e| e.kind == EventKind::TaskFailed)
        .expect("task_failed");
    let detail = text(failed, "detail").expect("detail");
    assert!(detail.starts_with("NIKA-INFER-001 · "), "{detail}");
    let recorded: Value =
        serde_json::from_str(text(failed, "outcome").expect("outcome")).expect("json");
    assert_eq!(
        recorded["payload"]["error"]["details"]["access"],
        json!({"class": "unavailable", "diagnostic": "NIKA-1803"})
    );
    let refused: Value =
        serde_json::from_str(text(failed, "access_refused").expect("a refusal")).expect("json");
    assert_eq!(refused["class"], "unavailable");
    assert_eq!(text(failed, "access_id"), Some("codex"));
    assert!(api.captured_requests().is_empty(), "no substitute route");
}

/// An explicit `--access` that contradicts the file refuses at the gate:
/// zero events, zero spend, the file field named.
#[tokio::test]
async fn a_contradicting_flag_refuses_at_the_gate() {
    let wf = workflow("high", "agent");
    let report = nika_check::check(&wf);
    let requirement = wf.run.as_ref().and_then(|r| r.value.access_requirement());
    let plan = nika_providers::resolve_execution_plan_declared(
        &[ModelNeed::new(MODEL, false, true)],
        &probes(),
        Some("openai"),
        VerbNeeds::new(false, true),
        requirement.as_ref(),
    );
    let api = Arc::new(MockProvider::new("mock").enqueue_text("never asked"));
    let runtime = runtime(Arc::clone(&api)).with_access_plan(plan);
    let mut sink = VecSink::new();
    let err = runtime
        .run(&wf, &report, &mut DeterministicStamper::new(), &mut sink)
        .await
        .expect_err("refused before the prologue");
    assert!(
        matches!(err, RuntimeError::AccessPinUnsatisfied { .. }),
        "{err:?}"
    );
    assert!(err.to_string().contains("run.access.via: codex"), "{err}");
    assert!(sink.events().is_empty());
    assert!(api.captured_requests().is_empty());
}

/// A model RENDERED from an input has no static lane, yet it rides the
/// declared seat with its whole receipt: the exact route id, the authored
/// requirement and the call's read-back with the responder unknown.
#[tokio::test]
async fn a_rendered_model_on_the_declared_seat_keeps_its_receipt() {
    let yaml = "nika: declared-access\ninputs:\n  m: { type: string, required: true }\npermits: {}\n\
                run:\n  access: { via: codex, protocol: acp, fallback: none }\n  reasoning: { \
                effort: xhigh }\ntasks:\n  ask:\n    agent:\n      prompt: \"summarise the \
                invariants\"\n      model: \"${{ inputs.m }}\"\n";
    let wf = nika_schema::parse(
        yaml,
        nika_schema::FileId::new(0),
        nika_schema::ParseMode::Strict,
    )
    .expect("parses");
    let report = nika_check::check(&wf);
    let requirement = wf.run.as_ref().and_then(|r| r.value.access_requirement());
    let plan = nika_providers::resolve_execution_plan_declared(
        &[],
        &probes(),
        None,
        VerbNeeds::new(false, true),
        requirement.as_ref(),
    );
    assert!(
        plan.is_admitted() && plan.lanes().next().is_none(),
        "{plan:?}"
    );
    let api = Arc::new(MockProvider::new("mock").enqueue_text("never asked"));
    let seen = Arc::new(Mutex::new(Vec::new()));
    let backend = Arc::new(ScriptedCodex {
        refreshed: &["medium", "high", "xhigh"],
        seen: Arc::clone(&seen),
    });
    let runtime = runtime(Arc::clone(&api))
        .with_access_plan(plan)
        .with_harness_backend(backend, "codex".into())
        .expect("seated")
        .with_var_overrides([("m".to_owned(), Value::from(MODEL))].into_iter().collect());
    let mut sink = VecSink::new();
    let outcome = runtime
        .run(&wf, &report, &mut DeterministicStamper::new(), &mut sink)
        .await
        .expect("the run settles");
    let events = sink.into_events();
    assert!(outcome.ok, "{events:?}");
    assert!(
        api.captured_requests().is_empty(),
        "the API key is never dialed"
    );
    let prompts = seen
        .lock()
        .expect("seen")
        .iter()
        .filter(|r| r["method"] == "session/prompt")
        .count();
    assert_eq!(prompts, 1);
    let done = events
        .iter()
        .find(|e| e.kind == EventKind::TaskCompleted)
        .expect("completed");
    assert_eq!(
        (text(done, "access"), text(done, "access_id")),
        (Some("harness"), Some("codex"))
    );
    let requirement: Value =
        serde_json::from_str(text(done, "access_requirement").expect("requirement")).expect("json");
    assert_eq!(
        requirement,
        json!({"via":"codex","protocol":"acp","fallback":"none","effort":"xhigh"})
    );
    let selection: Value =
        serde_json::from_str(text(done, "access_selection").expect("receipt")).expect("json");
    assert_eq!(selection["effort"]["configured"], "xhigh");
    assert_eq!(
        selection["effort"]["configured_source"],
        "confirmed_selection"
    );
    assert_eq!(selection["model"]["transmitted"], "gpt-6-astra");
    assert_eq!(
        selection["responder"],
        json!({"model": null, "evidence": "unknown"})
    );
}

/// A model rendered at run time is judged against the seat when its task runs, on the rows
/// the plan froze. A plan judged for fewer verbs than the run carries (an embedder's, here
/// one that judged none) finds the seat unable to run the `agent:` task only then: the seat's
/// ACP speaker is absent. That is a seat failure, so the task's code is `NIKA-INFER-001`, as
/// it is when the seat fails at the call; the number stays its diagnostic, in the record under
/// a declared access. Nothing reaches the seat or the API key beside it.
#[tokio::test]
async fn a_seat_unavailable_when_a_rendered_model_runs_names_the_canonical_code() {
    let declared = "run:\n  access: { via: codex, protocol: acp, fallback: none }\n";
    for (run_block, pin) in [(declared, None), ("", Some("codex"))] {
        let yaml = format!(
            "nika: declared-access\ninputs:\n  m: {{ type: string, required: true }}\npermits: \
             {{}}\n{run_block}tasks:\n  ask:\n    agent:\n      prompt: \"summarise the \
             invariants\"\n      model: \"${{{{ inputs.m }}}}\"\n"
        );
        let wf = nika_schema::parse(
            &yaml,
            nika_schema::FileId::new(0),
            nika_schema::ParseMode::Strict,
        )
        .expect("parses");
        let report = nika_check::check(&wf);
        let requirement = wf.run.as_ref().and_then(|r| r.value.access_requirement());
        // The codex product is here, its ACP speaker is not: no agent turn can run on it.
        let rows: Vec<ProviderProbe> = probes()
            .into_iter()
            .map(|row| {
                if row.id != "codex" {
                    return row;
                }
                ProviderProbe::new("codex", false, false, "", false, row.readiness, "")
                    .with_product_present(true)
                    .with_serves(vec!["openai".to_owned()])
            })
            .collect();
        let plan = nika_providers::resolve_execution_plan_declared(
            &[],
            &rows,
            pin,
            VerbNeeds::new(false, false),
            requirement.as_ref(),
        );
        assert!(plan.is_admitted(), "{:?}", plan.pin_refusal());
        let api = Arc::new(MockProvider::new("mock").enqueue_text("never asked"));
        let seen = Arc::new(Mutex::new(Vec::new()));
        let backend = Arc::new(ScriptedCodex {
            refreshed: &["medium", "high"],
            seen: Arc::clone(&seen),
        });
        let runtime = runtime(Arc::clone(&api))
            .with_access_plan(plan)
            .with_harness_backend(backend, "codex".into())
            .expect("seated")
            .with_var_overrides([("m".to_owned(), Value::from(MODEL))].into_iter().collect());
        let mut sink = VecSink::new();
        let outcome = runtime
            .run(&wf, &report, &mut DeterministicStamper::new(), &mut sink)
            .await
            .expect("the run settles");
        let events = sink.into_events();
        assert!(!outcome.ok, "{events:?}");
        assert!(
            seen.lock().expect("seen").is_empty(),
            "the seat is never asked"
        );
        assert!(api.captured_requests().is_empty(), "no substitute route");
        let failed = events
            .iter()
            .find(|e| e.kind == EventKind::TaskFailed)
            .expect("task_failed");
        let recorded: Value =
            serde_json::from_str(text(failed, "outcome").expect("outcome")).expect("json");
        let error = &recorded["payload"]["error"];
        assert_eq!(error["code"], "NIKA-INFER-001", "pin {pin:?}: {error}");
        let message = error["message"].as_str().unwrap_or_default();
        assert!(!message.contains("NIKA-18"), "{message}");
        let expected = pin
            .is_none()
            .then(|| json!({"access": {"class": "unavailable", "diagnostic": "NIKA-1803"}}));
        assert_eq!(error.get("details").cloned(), expected, "pin {pin:?}");
        let detail = text(failed, "detail").expect("detail");
        assert!(detail.starts_with("NIKA-INFER-001 · "), "{detail}");
        if pin.is_none() {
            assert!(detail.contains("`run.access.via: codex`"), "{detail}");
        }
    }
}

/// The resume hashes of [`a_run_route_tasks_resume_identity_keeps_its_bytes`], as the engine
/// computed them before a task could select its own route (measured on the base, 2026-12-16).
const GOLDEN_AGENT_DEF: &str = "7b55faae987dc32e3a7839b5d9a16f0ecddb9fb3bd4bbdf70120a30cbebdea97";
const GOLDEN_AGENT_INPUT: &str = "7ba4734e97fe2822210ace20ce7f0f38461e6127c4e1fad96eccdfb85fe68020";
const GOLDEN_INFER_DEF: &str = "4636bb76f3587f5d1e752e20637729f06b36792cb599116e22bbbea98653924b";
const GOLDEN_INFER_INPUT: &str = "e74891602b15939aaa4049d2874eb145212b64c30c3935691cc87327e973f3e5";

/// The resume identity of a task the run's route serves keeps its bytes: pinned to the hashes
/// the engine computed before a task could select its own route, so no later change moves a
/// resumed run's reuse silently.
#[test]
fn a_run_route_tasks_resume_identity_keeps_its_bytes() {
    let stamp_of = |verb: &str| {
        let wf = workflow("high", verb);
        let runtime = runtime(Arc::new(MockProvider::new("mock")))
            .with_access_plan(plan(&wf, verb == "infer"));
        let ctx = runtime.resume_context(&wf, &BTreeMap::new());
        let task = &wf.tasks[0].value;
        let stamp = resume::stamp(
            task,
            &BTreeMap::new(),
            &BTreeMap::new(),
            &BTreeMap::new(),
            &ctx,
        )
        .expect("eligible");
        (stamp.def_hash, stamp.input_hash)
    };
    assert_eq!(
        [stamp_of("agent"), stamp_of("infer")],
        [
            (GOLDEN_AGENT_DEF.to_owned(), GOLDEN_AGENT_INPUT.to_owned()),
            (GOLDEN_INFER_DEF.to_owned(), GOLDEN_INFER_INPUT.to_owned()),
        ]
    );
}

/// A file with no `run:` block: its task's route is the pin's or the engine's own.
fn undeclared(verb: &str) -> RawWorkflow {
    let body = match verb {
        "agent" => "    agent:\n      prompt: \"summarise the invariants\"\n",
        _ => "    infer:\n      prompt: \"summarise the invariants\"\n",
    };
    let yaml =
        format!("nika: declared-access\nmodel: {MODEL}\npermits: {{}}\ntasks:\n  ask:\n{body}");
    nika_schema::parse(
        &yaml,
        nika_schema::FileId::new(0),
        nika_schema::ParseMode::Strict,
    )
    .expect("the shape parses")
}

/// The resume hashes `(definition, input)` of the one task of `wf` under `plan`, an admitted one,
/// run with the operator's `--access` `pin` set as the run door sets it, before the plan.
fn stamp_under(wf: &RawWorkflow, plan: ExecutionAccessPlan, pin: Option<&str>) -> (String, String) {
    assert!(plan.is_admitted(), "{plan:?}");
    let runtime = runtime(Arc::new(MockProvider::new("mock")))
        .with_access_pin(pin.map(str::to_owned))
        .with_access_plan(plan);
    let ctx = runtime.resume_context(wf, &BTreeMap::new());
    let empty = BTreeMap::new();
    let stamp = resume::stamp(&wf.tasks[0].value, &BTreeMap::new(), &empty, &empty, &ctx)
        .expect("eligible");
    (stamp.def_hash, stamp.input_hash)
}

/// The other routes a task the run serves can take, for each verb: an `--access` pin alone, a
/// pin over a declared `run.access`, and the engine's own resolution with neither.
fn other_route_stamps() -> Vec<(&'static str, &'static str, (String, String))> {
    let mut out = Vec::new();
    for verb in ["agent", "infer"] {
        let infer = verb == "infer";
        let needs = [ModelNeed::new(MODEL, infer, !infer)];
        let bare = undeclared(verb);
        let pinned = nika_providers::resolve_execution_plan(&needs, &probes(), Some("codex"));
        out.push(("pin", verb, stamp_under(&bare, pinned, Some("codex"))));
        let declared = workflow("high", verb);
        let requirement = (declared.run.as_ref())
            .and_then(|run| run.value.access_requirement())
            .expect("declared");
        let both = nika_providers::resolve_execution_plan_declared(
            &needs,
            &probes(),
            Some("codex"),
            VerbNeeds::new(infer, !infer),
            Some(&requirement),
        );
        let stamped = stamp_under(&declared, both, Some("codex"));
        out.push(("pin and run.access", verb, stamped));
        let resolved = nika_providers::resolve_execution_plan(&needs, &probes(), None);
        out.push(("resolved", verb, stamp_under(&bare, resolved, None)));
    }
    out
}

/// The definition hashes of [`the_other_routes_resume_identities_keep_their_bytes`], computed by
/// a build of `main` (452487ef3, 2026-12-19) before a task could select its own route: each case
/// and verb, in [`other_route_stamps`] order. Every route keeps its verb's golden input hash.
const GOLDEN_OTHER_DEFS: [&str; 6] = [
    "557fc0d9d02221e80b78a7bdf7b896cb6df0b2249f75b01f76204a06ce95c61e",
    "9d39d844c06126f6d5a4e47793f5a9db158eecac034ab3256591deba8f286951",
    "e893b74c8f942c1920f5a4ff9b4a5f667a09ba52d09c85e49a6063406b239d54",
    "35b538af07f774797e1dfc18953dec0e3b0ec63842281d49f44f6f927097fb28",
    "c1a59a7b8df98440af32da8bd2707ec7a78fd556ebad299a20694cea3cf31839",
    "fee1d5e7763f4a292f172cfc8e52e6761a57b6c41bc2590c18b633ae996fbd0f",
];

/// The resume identity of a task the run serves keeps its bytes on every other route it can take
/// (an `--access` pin alone, a pin over a declared `run.access`, the engine's own resolution),
/// pinned to the hashes `main` computed, so per-task routes move no resumed run's reuse.
#[test]
fn the_other_routes_resume_identities_keep_their_bytes() {
    let measured: Vec<(&str, &str, (String, String))> = other_route_stamps();
    let expected: Vec<(&str, &str, (String, String))> = (measured.iter())
        .zip(GOLDEN_OTHER_DEFS)
        .map(|((case, verb, _), def)| {
            let input = if *verb == "agent" {
                GOLDEN_AGENT_INPUT
            } else {
                GOLDEN_INFER_INPUT
            };
            (*case, *verb, (def.to_owned(), input.to_owned()))
        })
        .collect();
    assert_eq!(measured.len(), 6);
    assert_eq!(measured, expected);
}
