// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A limit an `agent:` task declares on a seat, end to end on the REAL ACP client against
//! scripted duplex peers (no host program, no adapter): `max_turns` reaches the Claude Code
//! session as `maxTurns` beside its closed options and nothing else moves; on Codex and on a
//! seat whose turn limit is not read, and `temperature` on any seat, the task is refused before
//! the peer reads a request; a first prompt stopped at the limit fails with its code and no
//! repair prompt is written.

use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use nika_kernel::ai::harness::{DynAgentBackend, HarnessError, HarnessEventStream, HarnessRequest};
use nika_kernel_mock::{
    MockClock, MockProvider, MockShell, MockToolDefinitionProvider, MockToolExecutor,
};
use nika_types::access::HarnessBoundary;
use nika_verb_agent::AgentVerb;
use nika_verb_exec::ExecVerb;
use nika_verb_infer::InferVerb;
use nika_verb_invoke::InvokeVerb;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

use super::*;

type Reader = BufReader<tokio::io::ReadHalf<tokio::io::DuplexStream>>;
type Writer = tokio::io::WriteHalf<tokio::io::DuplexStream>;

async fn send(w: &mut Writer, message: &Value) {
    let mut bytes = serde_json::to_vec(message).expect("JSON");
    bytes.push(b'\n');
    let _ = w.write_all(&bytes).await;
    let _ = w.flush().await;
}

fn select(id: &str, category: &str, current: &str, values: &[&str]) -> Value {
    json!({"id":id,"name":id,"category":category,"type":"select","currentValue":current,
        "options":values.iter().map(|v| json!({"value":v,"name":v})).collect::<Vec<_>>()})
}

/// One scripted session: answers `initialize` under `name`, keeps a model and a mode option,
/// and ends every prompt with `result` after one message chunk. Every request is recorded as
/// it is read.
async fn session(
    mut r: Reader,
    mut w: Writer,
    name: &'static str,
    result: Value,
    heard: Arc<Mutex<Vec<Value>>>,
) {
    let (mut model, mut mode) = ("echo".to_owned(), "default".to_owned());
    let mut line = String::new();
    loop {
        line.clear();
        if !matches!(r.read_line(&mut line).await, Ok(n) if n > 0) {
            return;
        }
        let request: Value = serde_json::from_str(&line).expect("JSON request");
        heard.lock().expect("heard").push(request.clone());
        let config = |model: &str, mode: &str| {
            json!([
                select(
                    "model",
                    "model",
                    model,
                    &["default", "echo", "claude-opus-5-5"]
                ),
                select("mode", "mode", mode, &["default", "plan"])
            ])
        };
        let answer = match request["method"].as_str() {
            Some("initialize") => {
                json!({"protocolVersion":1,"agentInfo":{"name":name,"version":"0.81.1"}})
            }
            Some("session/new") => json!({"sessionId":"s","configOptions":config(&model, &mode)}),
            Some("session/set_config_option") => {
                let value = request["params"]["value"].as_str().unwrap_or_default();
                match request["params"]["configId"].as_str() {
                    Some("model") => value.clone_into(&mut model),
                    Some("mode") => value.clone_into(&mut mode),
                    _ => {}
                }
                json!({"configOptions":config(&model, &mode)})
            }
            Some("session/prompt") => {
                let chunk = json!({"sessionUpdate":"agent_message_chunk",
                    "content":{"type":"text","text":"{\"partial\": true}"}});
                send(
                    &mut w,
                    &json!({"jsonrpc":"2.0","method":"session/update",
                        "params":{"sessionId":"s","update":chunk}}),
                )
                .await;
                result.clone()
            }
            _ => json!({}),
        };
        if request.get("id").is_some() {
            send(
                &mut w,
                &json!({"jsonrpc":"2.0","id":request["id"],"result":answer}),
            )
            .await;
        }
    }
}

/// A scripted seat: each session it opens is one [`session`], awaited after the run so every
/// request the client wrote is read.
struct Seat {
    name: &'static str,
    result: Value,
    opened: AtomicUsize,
    heard: Arc<Mutex<Vec<Value>>>,
    peers: Mutex<Vec<tokio::task::JoinHandle<()>>>,
}

impl DynAgentBackend for Seat {
    fn run_agent_boxed(
        &self,
        request: HarnessRequest,
    ) -> Pin<Box<dyn Future<Output = Result<HarnessEventStream, HarnessError>> + Send + '_>> {
        self.opened.fetch_add(1, Ordering::SeqCst);
        let (ours, theirs) = tokio::io::duplex(1024 * 1024);
        let (client_read, client_write) = tokio::io::split(ours);
        let (peer_read, peer_write) = tokio::io::split(theirs);
        let peer = tokio::spawn(session(
            BufReader::new(peer_read),
            peer_write,
            self.name,
            self.result.clone(),
            Arc::clone(&self.heard),
        ));
        self.peers.lock().expect("peers").push(peer);
        Box::pin(async move { Ok(nika_harness::drive(client_read, client_write, request)) })
    }
}

fn claude() -> &'static str {
    HarnessBoundary::CLAUDE_AGENT_ACP.agents[0]
}

fn codex() -> &'static str {
    HarnessBoundary::CODEX_ACP.agents[0]
}

fn ended() -> Value {
    json!({"stopReason":"end_turn"})
}

/// What one run left: its outcome, how many sessions the seat was asked to open, and every
/// request its peers read.
struct Ran {
    outcome: RunOutcome,
    opened: usize,
    heard: Vec<Value>,
    events: Vec<Event>,
}

impl Ran {
    fn methods(&self) -> Vec<&str> {
        (self.heard.iter())
            .filter_map(|request| request["method"].as_str())
            .collect()
    }

    fn session_new(&self) -> &Value {
        (self.heard.iter())
            .find(|request| request["method"] == "session/new")
            .expect("a session/new")
    }

    /// The task's failure: its code and message.
    fn failure(&self) -> (String, String) {
        assert!(!self.outcome.ok, "the task fails");
        let error = self.outcome.records["ask"]
            .error
            .clone()
            .expect("a failure");
        (error.code, error.message)
    }
}

/// One run of the agent task `ask` (its body extended by `body`) on the seat `id`, whose
/// adapter answers `initialize` as `name` and ends each prompt with `result`.
async fn run_seat(id: &str, name: &'static str, body: &str, result: Value) -> Ran {
    let yaml = format!(
        "nika: seat-limits\nmodel: mock/echo\npermits: {{}}\ntasks:\n  ask:\n    agent:\n      \
         prompt: \"audit the parser\"\n{body}"
    );
    run_yaml(&yaml, "mock/echo", id, name, result, None).await
}

/// One run of the workflow `yaml`, whose model is `model`, on the seat `id`, under the
/// launch's `plan` when there is one (a file that declares its route has one).
async fn run_yaml(
    yaml: &str,
    model: &str,
    id: &str,
    name: &'static str,
    result: Value,
    plan: Option<nika_providers::ExecutionAccessPlan>,
) -> Ran {
    let wf = nika_schema::parse(
        yaml,
        nika_schema::FileId::new(0),
        nika_schema::ParseMode::Strict,
    )
    .expect("fixture parses");
    let report = nika_check::check(&wf);
    assert!(report.is_clean(), "{report:?}");
    let seat = Arc::new(Seat {
        name,
        result,
        opened: AtomicUsize::new(0),
        heard: Arc::new(Mutex::new(Vec::new())),
        peers: Mutex::new(Vec::new()),
    });
    let invoke = Arc::new(InvokeVerb::new(Arc::new(MockToolExecutor::new())));
    let api = Arc::new(MockProvider::new("mock"));
    let runtime = Runtime::new(
        ExecVerb::new(Arc::new(MockShell::new())),
        Arc::clone(&invoke),
        InferVerb::new(
            Arc::new(nika_providers::ProviderRegistry::without_http(
                nika_providers::ProvidersConfig::new(),
            )),
            model,
        ),
        AgentVerb::new(
            Arc::clone(&api),
            invoke,
            Arc::new(MockToolDefinitionProvider::new()),
            model,
        ),
        MockClock::new(),
        RuntimeConfig::default(),
    );
    let runtime = match plan {
        Some(plan) => runtime.with_access_plan(plan),
        None => runtime,
    }
    .with_harness_backend(Arc::clone(&seat) as Arc<dyn DynAgentBackend>, id.into())
    .expect("seated");
    let mut sink = VecSink::new();
    let outcome = runtime
        .run(&wf, &report, &mut DeterministicStamper::new(), &mut sink)
        .await
        .expect("the run settles");
    assert!(
        api.captured_requests().is_empty(),
        "the seat answers, never the API"
    );
    let peers = std::mem::take(&mut *seat.peers.lock().expect("peers"));
    for peer in peers {
        tokio::time::timeout(std::time::Duration::from_secs(5), peer)
            .await
            .expect("the client closed the session")
            .expect("the peer ran");
    }
    let heard = seat.heard.lock().expect("heard").clone();
    Ran {
        outcome,
        opened: seat.opened.load(Ordering::SeqCst),
        heard,
        events: sink.into_events(),
    }
}

/// The Claude Code agent session's options, every isolation key at its exact value, with the
/// declared turn limit when there is one.
fn claude_options(max_turns: Option<u32>) -> Value {
    let mut meta = json!({"claudeCode": {"options": {
        "settingSources": [], "strictMcpConfig": true, "mcpServers": {},
        "plugins": [], "skills": [], "agents": {},
        "allowDangerouslySkipPermissions": false,
        "env": {"CLAUDE_CODE_DISABLE_AUTO_MEMORY": "1",
                "ENABLE_CLAUDEAI_MCP_SERVERS": "false"},
        "thinking": {"type": "adaptive", "display": "summarized"}}}});
    if let Some(limit) = max_turns {
        meta["claudeCode"]["options"]["maxTurns"] = json!(limit);
    }
    meta
}

/// `max_turns: 7` on the Claude Code seat: `session/new` carries `maxTurns: 7` beside the exact
/// isolation keys. Without it the same session carries no `maxTurns`.
#[tokio::test]
async fn a_declared_turn_limit_reaches_the_claude_code_session_as_max_turns() {
    for (body, max_turns) in [("      max_turns: 7\n", Some(7)), ("", None)] {
        let ran = run_seat("claude-code", claude(), body, ended()).await;
        assert!(ran.outcome.ok, "{body}: {:?}", ran.outcome.records);
        assert_eq!(
            ran.session_new()["params"]["_meta"],
            claude_options(max_turns),
            "{body}"
        );
        assert_eq!(ran.methods().last(), Some(&"session/prompt"), "{body}");
    }
}

/// The run's refusal of a `max_turns` on a seat that is sent none.
const MAX_TURNS_REFUSED: &str = "invalid `agent` parameter `max_turns`: a turn limit is not \
     enforceable on this harness access — the harness runs its OWN loop and Nika sends this seat \
     no turn limit; drop `max_turns:` or run the task on the `claude-code` seat or an API or \
     local model";

/// The run's refusal of a `temperature` on any seat.
const TEMPERATURE_REFUSED: &str = "invalid `agent` parameter `temperature`: a sampling \
     temperature is not enforceable on a harness access — the harness samples its OWN model and \
     Nika sends no seat a temperature; drop `temperature:` or run the task on an API or local \
     model";

/// `max_turns` on Codex and on a seat whose turn limit is not read (Kimi Code): the task is
/// refused before the seat is asked for a session, in the run's exact words, and the peer reads
/// nothing.
#[tokio::test]
async fn a_turn_limit_on_a_seat_that_takes_none_is_refused_before_any_request() {
    for (id, name) in [("codex", codex()), ("kimi-code", "Kimi Code CLI")] {
        let ran = run_seat(id, name, "      max_turns: 6\n", ended()).await;
        assert_eq!(
            ran.failure(),
            ("NIKA-465".to_owned(), MAX_TURNS_REFUSED.to_owned()),
            "{id}"
        );
        assert_eq!((ran.opened, ran.heard.len()), (0, 0), "{id}: nothing sent");
    }
}

/// `temperature` on the Claude Code seat and on Codex: refused the same way, the peer reads
/// nothing.
#[tokio::test]
async fn a_temperature_on_any_seat_is_refused_before_any_request() {
    for (id, name) in [("claude-code", claude()), ("codex", codex())] {
        let ran = run_seat(id, name, "      temperature: 0.2\n", ended()).await;
        assert_eq!(
            ran.failure(),
            ("NIKA-465".to_owned(), TEMPERATURE_REFUSED.to_owned()),
            "{id}"
        );
        assert_eq!((ran.opened, ran.heard.len()), (0, 0), "{id}: nothing sent");
    }
}

/// A first turn stopped by its turn limit, as the run fails it.
const STOPPED_AT_THE_LIMIT: &str = "agent harness ended its turn without completing it (stop \
     reason `max_turn_requests`): the harness reached its limit of model requests for the turn \
     (the task's `max_turns:` when the seat was sent one, otherwise the harness's own); recover \
     the text received through on_error:";

/// A turn the adapter failed at its turn limit, as a run without a declared access fails it: a
/// limit the adapter does not attribute, never a refusal.
const FAILED_AT_THE_LIMIT: &str = "agent inference failed: provider error: the harness reported \
     a limit it reached and does not say which (turns, budget, context or retries); its report: \
     \"Reached maximum number of turns (3)\"";

/// A first prompt that ends at the declared limit fails and writes no second prompt, with a
/// `schema:` (whose session keeps room for a repair) as without. Both shapes fail
/// `NIKA-INFER-001`, as they do under a declared access (`run.access`), which the test below
/// runs. claude-agent-acp 0.81.1 ends such a turn with the stop
/// reason `max_turn_requests`, or, when the SDK's result is an error (`error_max_turns`), with
/// a `limit` session failure titled with the SDK's own error words (`errors.join(", ")`, here
/// "Reached maximum number of turns (3)", the words of the CLI result `nika-harness` records):
/// both are scripted.
#[tokio::test]
async fn a_first_prompt_at_the_declared_limit_fails_and_writes_no_second_prompt() {
    let stopped = json!({"stopReason":"max_turn_requests"});
    let failed = json!({"stopReason":"end_turn","_meta":{"jetbrains":{"air":{"version":1,
        "sessionFailure":{"id":"turn-1:error","revision":1,"category":"limit",
        "severity":"error","title":"Reached maximum number of turns (3)",
        "actions":["new_session"]}}}}});
    let schema = "      schema: { type: object, required: [title], properties: { title: { type: \
                  string } } }\n";
    for with_schema in [false, true] {
        let body = format!(
            "      max_turns: 3\n{}",
            if with_schema { schema } else { "" }
        );
        for (result, code, text) in [
            (&stopped, "NIKA-INFER-001", STOPPED_AT_THE_LIMIT),
            (&failed, "NIKA-INFER-001", FAILED_AT_THE_LIMIT),
        ] {
            let ran = run_seat("claude-code", claude(), &body, result.clone()).await;
            assert_eq!(
                ran.failure(),
                (code.to_owned(), text.to_owned()),
                "schema {with_schema} {result}"
            );
            assert_eq!(
                ran.session_new()["params"]["_meta"]["claudeCode"]["options"]["maxTurns"],
                3
            );
            let prompts = (ran.methods().iter())
                .filter(|method| **method == "session/prompt")
                .count();
            assert_eq!(
                prompts, 1,
                "schema {with_schema} {result}: no repair prompt"
            );
            assert_eq!(ran.opened, 1, "schema {with_schema} {result}: one session");
        }
    }
}

/// The plan the CLI resolves for a file that declares the Claude Code ACP route: a signed-in
/// seat, an unused API key.
fn declared_claude_plan(wf: &RawWorkflow, model: &str) -> nika_providers::ExecutionAccessPlan {
    use nika_providers::probe::{ExecutionLocus, ProviderProbe, ProviderReadiness};
    use nika_types::access::AccessClass;
    let readiness =
        |priced, locus, class| ProviderReadiness::new(true, true, None, None, priced, locus, class);
    let api = ProviderProbe::new(
        "anthropic",
        true,
        true,
        "ANTHROPIC_API_KEY",
        false,
        readiness(true, ExecutionLocus::Cloud, AccessClass::Api),
        "https://api.anthropic.com",
    );
    let seat = ProviderProbe::new(
        "claude-code",
        false,
        true,
        "",
        false,
        readiness(false, ExecutionLocus::Loopback, AccessClass::Harness),
        "",
    )
    .with_serves(vec!["anthropic".to_owned()]);
    let requirement = (wf.run.as_ref())
        .and_then(|run| run.value.access_requirement())
        .expect("declared");
    nika_providers::resolve_execution_plan_declared(
        &[nika_providers::ModelNeed::new(model, false, true)],
        &[api, seat],
        None,
        nika_providers::VerbNeeds::new(false, true),
        Some(&requirement),
    )
}

/// A limit the seat reports under a declared access is the seat's report of a limit, never an
/// access refusal. The file declares the Claude Code route and `max_turns: 3`; the adapter
/// fails the turn with a `limit` session failure that offers no retry. The task fails with the
/// code a workflow can name, its words say neither that the access was refused nor that
/// `max_turns` was the cause (the adapter does not say which limit), the frame names the seat
/// that served and stamps no access refusal, and the record's details carry the class, the
/// adapter's category and the diagnostic number.
#[tokio::test]
async fn a_limit_reported_on_a_declared_seat_is_not_an_access_refusal() {
    const MODEL: &str = "anthropic/claude-opus-5-5";
    let yaml = format!(
        "nika: seat-limits\nmodel: {MODEL}\npermits: {{}}\nrun:\n  access:\n    via: \
         claude-code\n    protocol: acp\n    fallback: none\ntasks:\n  ask:\n    agent:\n      \
         prompt: \"audit the parser\"\n      max_turns: 3\n"
    );
    let failed = json!({"stopReason":"end_turn","_meta":{"jetbrains":{"air":{"version":1,
        "sessionFailure":{"id":"turn-1:error","revision":1,"category":"limit",
        "severity":"error","title":"Reached maximum number of turns (3)",
        "actions":["new_session"]}}}}});
    let wf = nika_schema::parse(
        &yaml,
        nika_schema::FileId::new(0),
        nika_schema::ParseMode::Strict,
    )
    .expect("fixture parses");
    let plan = declared_claude_plan(&wf, MODEL);
    assert!(plan.is_admitted(), "{:?}", plan.pin_refusal());
    let ran = run_yaml(&yaml, MODEL, "claude-code", claude(), failed, Some(plan)).await;
    assert!(!ran.outcome.ok, "the task fails");
    let frame = (ran.events.iter().rev())
        .find(|e| e.kind == EventKind::TaskFailed && e.str_field("task") == Some("ask"))
        .expect("the task_failed frame");
    let detail = frame.str_field("detail").expect("detail");
    assert!(detail.starts_with("NIKA-INFER-001 · "), "{detail}");
    assert_eq!(
        ran.session_new()["params"]["_meta"]["claudeCode"]["options"]["maxTurns"],
        3,
        "the declared limit reached the seat: {detail}"
    );
    assert!(!detail.contains("refused"), "{detail}");
    assert!(!detail.contains("max_turns"), "{detail}");
    assert!(
        detail.contains("\"Reached maximum number of turns (3)\""),
        "the adapter's own report is quoted: {detail}"
    );
    assert_eq!(frame.str_field("access_refused"), None, "{detail}");
    assert_eq!(frame.str_field("access"), Some("harness"));
    assert_eq!(frame.str_field("access_id"), Some("claude-code"));
    assert_eq!(
        frame.str_field("access_adapter"),
        None,
        "a failed task names no adapter: {detail}"
    );
    // Its session opened before the turn failed: that frame names the adapter.
    let opened = (ran.events.iter())
        .find(|e| e.kind == EventKind::AgentSessionOpened && e.str_field("task") == Some("ask"))
        .expect("the agent_session_opened frame");
    let adapter: Value =
        serde_json::from_str(opened.str_field("access_adapter").expect("access_adapter"))
            .expect("JSON");
    assert_eq!(
        adapter,
        json!({"schema": "nika/access-adapter@1", "name": claude(), "version": "0.81.1"})
    );
    let outcome: Value =
        serde_json::from_str(frame.str_field("outcome").expect("outcome")).expect("JSON");
    let access = json!({"class": "turn_failed", "category": "limit", "limit": "unattributed",
        "retry_offered": false, "diagnostic": "NIKA-1805"});
    assert_eq!(outcome["payload"]["error"]["details"]["access"], access);
    let error = ran.outcome.records["ask"].error.clone().expect("a failure");
    assert_eq!(error.code, "NIKA-INFER-001");
    assert!(!error.transient, "the adapter offered no retry");
    assert_eq!(error.to_value()["details"]["access"], access);
}

/// A task a declared seat completed names the adapter its session ran on, as the adapter
/// named itself on `initialize`, beside the rest of its access facts.
#[tokio::test]
async fn a_completed_seat_task_names_the_adapter_it_ran_on() {
    const MODEL: &str = "anthropic/claude-opus-5-5";
    let yaml = format!(
        "nika: seat-adapter\nmodel: {MODEL}\npermits: {{}}\nrun:\n  access:\n    via: \
         claude-code\n    protocol: acp\n    fallback: none\ntasks:\n  ask:\n    agent:\n      \
         prompt: \"audit the parser\"\n"
    );
    let wf = nika_schema::parse(
        &yaml,
        nika_schema::FileId::new(0),
        nika_schema::ParseMode::Strict,
    )
    .expect("fixture parses");
    let plan = declared_claude_plan(&wf, MODEL);
    let ran = run_yaml(&yaml, MODEL, "claude-code", claude(), ended(), Some(plan)).await;
    assert!(ran.outcome.ok, "the task completes");
    let frame = (ran.events.iter().rev())
        .find(|e| e.kind == EventKind::TaskCompleted && e.str_field("task") == Some("ask"))
        .expect("the task_completed frame");
    let adapter: Value =
        serde_json::from_str(frame.str_field("access_adapter").expect("access_adapter"))
            .expect("JSON");
    assert_eq!(
        adapter,
        json!({"schema": "nika/access-adapter@1", "name": claude(), "version": "0.81.1"})
    );
    // The session's frame names the same adapter, byte for byte.
    let opened = (ran.events.iter())
        .find(|e| e.kind == EventKind::AgentSessionOpened && e.str_field("task") == Some("ask"))
        .expect("the agent_session_opened frame");
    assert_eq!(
        opened.str_field("access_adapter"),
        frame.str_field("access_adapter"),
        "one record in both frames"
    );
}
