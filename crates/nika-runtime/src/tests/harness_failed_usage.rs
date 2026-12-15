// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A seat task that fails after its prompt went out, end to end on the REAL ACP client against
//! scripted duplex peers (no host program, no adapter): the seat was asked on the person's
//! subscription and its cost is unknown, so the failure frame carries the counts the adapter
//! reported, where they came from and the model it reported, and the run counts the call
//! unpriced. A turn without counts is still one call of unknown cost; a task refused before its
//! prompt counts no call; a lost sign-in counts no call unless the seat reported output with
//! it, and then it keeps its counts and counts one call; a repair turn that fails keeps the
//! counts of both prompts.

use std::collections::VecDeque;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

use nika_event::settlement::CostQualifier;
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

/// How the seat answers one prompt: the updates it sends, then the prompt's result, or an
/// error answer with its code and message.
#[derive(Clone)]
enum Answer {
    Result(Vec<Value>, Value),
    Error(Vec<Value>, i64, &'static str),
}

/// What one scripted session does: answer `session/new` or refuse it, then each prompt.
struct Script {
    refuse_session: bool,
    answers: Mutex<VecDeque<Answer>>,
    prompts: Mutex<usize>,
}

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

/// The answer to one request: a prompt's updates are sent first, then its result or its error.
async fn answer(w: &mut Writer, request: &Value, script: &Script, mode: &mut String) -> Value {
    let config = |mode: &str| {
        json!([
            select("model", "model", "echo", &["default", "echo"]),
            select("mode", "mode", mode, &["default", "plan"])
        ])
    };
    let result = match request["method"].as_str() {
        Some("initialize") => json!({"protocolVersion":1,"agentInfo":{"name":
            HarnessBoundary::CLAUDE_AGENT_ACP.agents[0],"version":"0.81.1"}}),
        Some("session/new") if script.refuse_session => {
            return json!({"jsonrpc":"2.0","id":request["id"],
                "error":{"code":-32602,"message":"this session cannot be opened"}});
        }
        Some("session/new") => json!({"sessionId":"s","configOptions":config(mode)}),
        Some("session/set_config_option") => {
            if request["params"]["configId"] == "mode" {
                let value = request["params"]["value"].as_str().unwrap_or_default();
                value.clone_into(mode);
            }
            json!({"configOptions":config(mode)})
        }
        Some("session/prompt") => {
            *script.prompts.lock().expect("prompts") += 1;
            let next = script.answers.lock().expect("answers").pop_front();
            let (updates, end) = match next.expect("a scripted answer") {
                Answer::Result(updates, result) => (updates, Ok(result)),
                Answer::Error(updates, code, message) => (updates, Err((code, message))),
            };
            for update in updates {
                send(
                    w,
                    &json!({"jsonrpc":"2.0","method":"session/update",
                        "params":{"sessionId":"s","update":update}}),
                )
                .await;
            }
            match end {
                Ok(result) => result,
                Err((code, message)) => {
                    return json!({"jsonrpc":"2.0","id":request["id"],
                        "error":{"code":code,"message":message}});
                }
            }
        }
        _ => json!({}),
    };
    json!({"jsonrpc":"2.0","id":request["id"],"result":result})
}

async fn session(mut r: Reader, mut w: Writer, script: Arc<Script>) {
    let mut mode = "default".to_owned();
    let mut line = String::new();
    loop {
        line.clear();
        if !matches!(r.read_line(&mut line).await, Ok(n) if n > 0) {
            return;
        }
        let request: Value = serde_json::from_str(&line).expect("JSON request");
        if request.get("id").is_none() {
            continue;
        }
        let reply = answer(&mut w, &request, &script, &mut mode).await;
        send(&mut w, &reply).await;
    }
}

struct Seat(Arc<Script>);

impl DynAgentBackend for Seat {
    fn run_agent_boxed(
        &self,
        request: HarnessRequest,
    ) -> Pin<Box<dyn Future<Output = Result<HarnessEventStream, HarnessError>> + Send + '_>> {
        let (ours, theirs) = tokio::io::duplex(1024 * 1024);
        let (client_read, client_write) = tokio::io::split(ours);
        let (peer_read, peer_write) = tokio::io::split(theirs);
        tokio::spawn(session(
            BufReader::new(peer_read),
            peer_write,
            Arc::clone(&self.0),
        ));
        Box::pin(async move { Ok(nika_harness::drive(client_read, client_write, request)) })
    }
}

/// What one run left: its outcome, its frames, and how many prompts the seat read.
struct Ran {
    outcome: RunOutcome,
    events: Vec<Event>,
    prompts: usize,
}

impl Ran {
    /// The task's failure frame.
    fn failed(&self) -> &Event {
        (self.events.iter().rev())
            .find(|e| e.kind == EventKind::TaskFailed && e.str_field("task") == Some("ask"))
            .expect("the task's failure frame")
    }

    /// The failure's message.
    fn message(&self) -> Option<&str> {
        let record = &self.outcome.records["ask"];
        record.error.as_ref().map(|e| e.message.as_str())
    }

    /// The failure's code.
    fn code(&self) -> String {
        assert!(!self.outcome.ok, "the task fails");
        let record = &self.outcome.records["ask"];
        record.error.as_ref().expect("a failure").code.clone()
    }

    /// The run's settled spend: priced calls, unpriced calls, the total and its qualifier. The
    /// outcome and the run's terminal frame, which the run's report reads, say the same.
    fn spend(&self) -> (u32, u32, Option<f64>, CostQualifier) {
        let spend = &self.outcome.settlement.spend;
        assert_eq!(
            (self.outcome.priced_calls, self.outcome.unpriced_calls),
            (spend.priced_calls, spend.unpriced_calls),
            "the outcome projects its settlement"
        );
        let end = (self.events.iter().rev())
            .find(|e| e.kind == EventKind::WorkflowFailed)
            .expect("the run's terminal frame");
        assert_eq!(
            (
                end.int_field("priced_calls"),
                end.int_field("unpriced_calls"),
                end.str_field("cost_qualifier"),
            ),
            (
                Some(i64::from(spend.priced_calls)),
                Some(i64::from(spend.unpriced_calls)),
                Some(spend.qualifier.as_str()),
            ),
            "the terminal frame carries the settlement"
        );
        (
            spend.priced_calls,
            spend.unpriced_calls,
            spend.total_cost_usd,
            spend.qualifier,
        )
    }

    /// The failure frame's counts, in the order `tokens_in`, `tokens_out`, `tokens_cache_read`,
    /// `tokens_cache_write`, `tokens_reasoning`.
    fn counts(&self) -> [Option<i64>; 5] {
        let frame = self.failed();
        [
            "tokens_in",
            "tokens_out",
            "tokens_cache_read",
            "tokens_cache_write",
            "tokens_reasoning",
        ]
        .map(|key| frame.int_field(key))
    }

    /// The failure frame's words about the call: `cost_unpriced`, `usage_source`,
    /// `seat_stop_reason`, `model_reported`, `model_reported_source`, `token_ceiling`.
    fn words(&self) -> [Option<String>; 6] {
        let frame = self.failed();
        [
            "cost_unpriced",
            "usage_source",
            "seat_stop_reason",
            "model_reported",
            "model_reported_source",
            "token_ceiling",
        ]
        .map(|key| frame.str_field(key).map(str::to_owned))
    }
}

/// One run of the agent task `ask` (its body extended by `body`) on the `claude-code` seat,
/// whose adapter answers its prompts with `answers` in order, or refuses its session.
async fn run_seat(body: &str, refuse_session: bool, answers: Vec<Answer>) -> Ran {
    let yaml = format!(
        "nika: seat-failed-usage\nmodel: mock/echo\npermits: {{}}\ntasks:\n  ask:\n    agent:\n      \
         prompt: \"audit the parser\"\n{body}"
    );
    let wf = nika_schema::parse(
        &yaml,
        nika_schema::FileId::new(0),
        nika_schema::ParseMode::Strict,
    )
    .expect("fixture parses");
    let report = nika_check::check(&wf);
    assert!(report.is_clean(), "{report:?}");
    let script = Arc::new(Script {
        refuse_session,
        answers: Mutex::new(answers.into()),
        prompts: Mutex::new(0),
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
            "mock/echo",
        ),
        AgentVerb::new(
            Arc::clone(&api),
            invoke,
            Arc::new(MockToolDefinitionProvider::new()),
            "mock/echo",
        ),
        MockClock::new(),
        RuntimeConfig::default(),
    )
    .with_harness_backend(
        Arc::new(Seat(Arc::clone(&script))) as Arc<dyn DynAgentBackend>,
        "claude-code".into(),
    )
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
    let prompts = *script.prompts.lock().expect("prompts");
    Ran {
        outcome,
        events: sink.into_events(),
        prompts,
    }
}

fn text(text: &str) -> Value {
    json!({"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":text}})
}

/// claude-agent-acp's `usage_update`: the context, its cost estimate, and the model it answered
/// with.
fn usage_update() -> Value {
    json!({"sessionUpdate":"usage_update","used":1300,"size":200_000,
        "cost":{"amount":0.0123,"currency":"USD"},
        "_meta":{"_claude/model":"claude-opus-4-5-20251101"}})
}

/// A prompt result's `usage`, in ACP's words: `inputTokens` leaves out the cache.
fn counts(input: u64, output: u64, read: u64, write: u64) -> Value {
    json!({"inputTokens":input,"outputTokens":output,"cachedReadTokens":read,
        "cachedWriteTokens":write,"totalTokens":input + output + read + write})
}

/// claude-agent-acp 0.81.1's failed turn at its turn limit (`error_max_turns`): the stop reason
/// `end_turn` beside a `limit` session failure, with `usage` when it sends one.
fn failed_at_the_limit(usage: Option<Value>) -> Value {
    let mut result = json!({"stopReason":"end_turn","_meta":{"jetbrains":{"air":{"version":1,
        "sessionFailure":{"id":"turn-1:error","revision":1,"category":"limit",
        "severity":"error","title":"Reached maximum number of turns (1)",
        "actions":["new_session"]}}}}});
    if let Some(usage) = usage {
        result["usage"] = usage;
    }
    result
}

const ATTESTED: &str = "claude-opus-4-5-20251101";

/// Every word of a failure frame whose seat reported its counts and its model: the call is the
/// subscription's, the counts are the prompt result's.
fn reported(stop: Option<&str>) -> [Option<String>; 6] {
    [
        Some("subscription_quota".to_owned()),
        Some("adapter_prompt_result".to_owned()),
        stop.map(str::to_owned),
        Some(ATTESTED.to_owned()),
        Some("adapter_usage_update".to_owned()),
        None,
    ]
}

/// A turn that reported its counts, then stopped at the task's turn limit (`max_turn_requests`):
/// the failure frame keeps the exact counts, their source, the stop and the model the adapter
/// reported, beside its context and estimate and no `cost_usd`; the run counts one unpriced call.
#[tokio::test]
async fn a_turn_that_reports_its_counts_then_stops_keeps_them_on_its_failure() {
    let result = json!({"stopReason":"max_turn_requests","usage":counts(200, 80, 1000, 0)});
    let answer = Answer::Result(vec![text("I read the notes."), usage_update()], result);
    let ran = run_seat("      max_turns: 1\n", false, vec![answer]).await;
    assert_eq!(ran.code(), "NIKA-INFER-001", "the failure is unchanged");
    assert_eq!(
        ran.counts(),
        [Some(1200), Some(80), Some(1000), Some(0), None]
    );
    assert_eq!(ran.words(), reported(Some("max_turn_requests")));
    let frame = ran.failed();
    assert_eq!(
        (
            frame.int_field("context_used"),
            frame.int_field("context_size")
        ),
        (Some(1300), Some(200_000))
    );
    assert_eq!(frame.field("cost_usd"), None, "an estimate is never spend");
    assert_eq!(
        (frame.str_field("access"), frame.str_field("billing")),
        (Some("harness"), Some("unknown")),
        "the lane that failed is named as a completed seat call's is"
    );
    assert_eq!(ran.spend(), (0, 1, None, CostQualifier::Unpriced));
    assert_eq!(ran.prompts, 1);
}

/// The turn the adapter fails at its turn limit, as claude-agent-acp 0.81.1 reports it: its counts
/// ride the session failure's prompt result, and the failure frame keeps them, their source and
/// the model the adapter reported; the message is the limit the adapter reported, which it does
/// not attribute, never a refusal.
#[tokio::test]
async fn a_turn_the_adapter_fails_at_its_limit_keeps_the_counts_sent_with_the_failure() {
    let result = failed_at_the_limit(Some(counts(336, 150, 2000, 64)));
    let answer = Answer::Result(vec![text("{\"partial\": true}"), usage_update()], result);
    let ran = run_seat("      max_turns: 1\n", false, vec![answer]).await;
    assert_eq!(ran.code(), "NIKA-INFER-001");
    assert_eq!(
        ran.outcome.records["ask"]
            .error
            .as_ref()
            .map(|e| e.message.as_str()),
        Some(
            "agent inference failed: provider error: the harness reported a limit it reached and \
             does not say which (turns, budget, context or retries); its report: \"Reached \
             maximum number of turns (1)\""
        )
    );
    assert_eq!(
        ran.counts(),
        [Some(2400), Some(150), Some(2000), Some(64), None]
    );
    assert_eq!(ran.words(), reported(None));
    assert_eq!(ran.spend(), (0, 1, None, CostQualifier::Unpriced));
}

/// A turn that reported no counts and failed, by its stop reason, by a session failure without
/// `usage`, or by an error answer to its prompt: still one call, of unknown cost. The frame says
/// the counts were not reported, carries none, and a declared ceiling reads unjudged; the model
/// is the one the session confirmed, as a completed turn without a report records it.
#[tokio::test]
async fn a_failed_turn_without_counts_is_one_call_of_unknown_cost() {
    let unreported = |stop: Option<&str>| {
        [
            Some("subscription_quota".to_owned()),
            Some("unreported".to_owned()),
            stop.map(str::to_owned),
            Some("echo".to_owned()),
            Some("confirmed_selection".to_owned()),
            Some("unjudged".to_owned()),
        ]
    };
    let cases = [
        (
            Answer::Result(
                vec![text("I can't help with that.")],
                json!({"stopReason":"refusal"}),
            ),
            Some("refusal"),
        ),
        (
            Answer::Result(vec![text("{")], failed_at_the_limit(None)),
            None,
        ),
        (
            Answer::Error(vec![text("working")], -32603, "the session ended"),
            None,
        ),
    ];
    for (n, (answer, stop)) in cases.into_iter().enumerate() {
        let ran = run_seat("      max_tokens_total: 500\n", false, vec![answer]).await;
        assert_eq!(ran.code(), "NIKA-INFER-001", "case {n}");
        assert_eq!(ran.counts(), [None; 5], "case {n}: unknown, never 0");
        assert_eq!(ran.words(), unreported(stop), "case {n}");
        assert_eq!(
            ran.spend(),
            (0, 1, None, CostQualifier::Unpriced),
            "case {n}: one call of unknown cost"
        );
        assert_eq!(ran.prompts, 1, "case {n}");
    }
}

/// A task refused before its prompt went out, by the verb (a `temperature` no seat is sent) or
/// by the adapter (its session refused): no call happened, the run counts none, and the frame
/// carries no call's words.
#[tokio::test]
async fn a_task_refused_before_its_prompt_counts_no_call() {
    for (n, (body, refuse_session, code)) in [
        ("      temperature: 0.2\n", false, "NIKA-465"),
        ("", true, "NIKA-INFER-001"),
    ]
    .into_iter()
    .enumerate()
    {
        let ran = run_seat(body, refuse_session, Vec::new()).await;
        assert_eq!(ran.code(), code, "case {n}");
        assert_eq!(ran.prompts, 0, "case {n}: nothing was prompted");
        assert_eq!(ran.counts(), [None; 5], "case {n}");
        assert_eq!(
            ran.words(),
            [None, None, None, None, None, None],
            "case {n}"
        );
        assert_eq!(
            ran.spend(),
            (0, 0, None, CostQualifier::Unmetered),
            "case {n}: no call"
        );
    }
}

/// A turn whose prompt met a lost sign-in and that reported no output: a lost sign-in counts no
/// call unless the seat reported output with it, so the frame and the run's report stay those
/// of a task that made none: no counts, no call's words, no lane, no call counted. The failure
/// is unchanged.
async fn signed_out(answer: Answer) {
    let ran = run_seat("      max_tokens_total: 500\n", false, vec![answer]).await;
    assert_eq!(ran.code(), "NIKA-INFER-001");
    assert!(
        ran.message()
            .is_some_and(|said| said.starts_with(SIGNED_OUT) && said.len() > SIGNED_OUT.len()),
        "{:?}",
        ran.message()
    );
    assert_eq!(ran.prompts, 1, "the prompt went out");
    assert_eq!(ran.counts(), [None; 5]);
    assert_eq!(ran.words(), [None, None, None, None, None, None]);
    let frame = ran.failed();
    assert_eq!(
        ["context_used", "cost_estimate", "access", "billing"].map(|key| frame.field(key)),
        [None, None, None, None]
    );
    assert_eq!(
        ran.spend(),
        (0, 0, None, CostQualifier::Unmetered),
        "no call"
    );
}

/// The failure's message for a refused account (a lost sign-in among them), before the app's
/// own words (#2375).
const SIGNED_OUT: &str = "agent inference failed: provider error: harness unavailable: the app \
                          refused this account: its sign-in has expired or was revoked, or its \
                          plan or client is not served; the app said: \"";

/// A prompt result whose session failure offers `login` (the app's sign-in is gone), with
/// `usage` when it sends one.
fn login_failure(usage: Option<Value>) -> Value {
    let mut login = failed_at_the_limit(usage);
    let failure = &mut login["_meta"]["jetbrains"]["air"]["sessionFailure"];
    failure["category"] = json!("auth");
    failure["title"] = json!("Please run /login");
    failure["actions"] = json!(["login"]);
    login
}

/// A session failure that offers `login` with counts beside it that show output: the lost
/// sign-in keeps them and counts one call, as any failure after the prompt does. The frame
/// keeps the exact counts, their source and the model the adapter reported; the failure is
/// unchanged.
#[tokio::test]
async fn a_login_failure_with_counts_keeps_them_and_counts_one_call() {
    let result = login_failure(Some(counts(336, 150, 2000, 64)));
    let answer = Answer::Result(vec![text("working"), usage_update()], result);
    let ran = run_seat("", false, vec![answer]).await;
    assert_eq!(ran.code(), "NIKA-INFER-001");
    assert!(
        ran.message()
            .is_some_and(|said| said.starts_with(SIGNED_OUT) && said.len() > SIGNED_OUT.len()),
        "{:?}",
        ran.message()
    );
    assert_eq!(ran.prompts, 1);
    assert_eq!(
        ran.counts(),
        [Some(2400), Some(150), Some(2000), Some(64), None]
    );
    assert_eq!(ran.words(), reported(None));
    let frame = ran.failed();
    assert_eq!(
        (frame.str_field("access"), frame.str_field("billing")),
        (Some("harness"), Some("unknown"))
    );
    assert_eq!(ran.spend(), (0, 1, None, CostQualifier::Unpriced));
}

/// claude-agent-acp 0.81.1's lost sign-in, as the wire's model of its typed failures has it:
/// `usage` beside the `login` failure, its quota and its details.
fn claude_code_login(usage: Value) -> Value {
    let mut result = json!({"stopReason":"end_turn",
        "_meta":{"quota":{"token_count":{"input_tokens":3},"model_usage":[]},
            "jetbrains":{"air":{"version":1,"sessionFailure":{"id":"turn-7:error",
                "revision":1,"category":"access","severity":"error",
                "title":"Sign in to continue using Claude.","details":"request id req_1",
                "reason":"provider","actions":["login"]}}}}});
    result["usage"] = usage;
    result
}

/// Claude Code's lost sign-in, 3 in and 0 out beside it: counts that show no output prove no
/// answer, so the task counts no call, and its frame and the run's settlement are those of a
/// task that made none.
#[tokio::test]
async fn a_claude_code_login_failure_without_output_counts_no_call() {
    let result = claude_code_login(counts(3, 0, 0, 0));
    signed_out(Answer::Result(
        vec![text("working"), usage_update()],
        result,
    ))
    .await;
}

/// A session failure that offers `login` and reports no counts.
#[tokio::test]
async fn a_login_failure_without_counts_counts_no_call() {
    let answer = Answer::Result(vec![text("working"), usage_update()], login_failure(None));
    signed_out(answer).await;
}

/// An error answer `-32000` (authentication required) to the prompt.
#[tokio::test]
async fn an_authentication_error_answer_counts_no_call() {
    signed_out(Answer::Error(
        vec![text("working")],
        -32000,
        "Authentication required",
    ))
    .await;
}

const SCHEMA: &str = "      schema: { type: object, required: [title], properties: { title: { \
                      type: string } } }\n";

/// A first turn that missed the `schema:` and reported its counts, then a repair prompt that met
/// a lost sign-in (an error answer `-32000`) and reported no counts: the first prompt was
/// answered, a real call, so the failure frame keeps its exact counts alone and the run counts
/// one unpriced call; the prompt that met the lost sign-in adds nothing.
#[tokio::test]
async fn a_repair_that_lost_its_sign_in_keeps_the_first_prompts_counts() {
    let answers = vec![
        Answer::Result(
            vec![text("not an object")],
            json!({"stopReason":"end_turn","usage":counts(100, 40, 900, 0)}),
        ),
        Answer::Error(vec![text("still")], -32000, "Authentication required"),
    ];
    let ran = run_seat(SCHEMA, false, answers).await;
    assert_eq!(ran.code(), "NIKA-INFER-002", "the first turn's miss");
    assert_eq!(ran.prompts, 2, "the repair prompt went out");
    assert_eq!(
        ran.counts(),
        [Some(1000), Some(40), Some(900), Some(0), None],
        "the first prompt alone"
    );
    assert_eq!(
        ran.words(),
        [
            Some("subscription_quota".to_owned()),
            Some("adapter_prompt_result".to_owned()),
            Some("end_turn".to_owned()),
            Some("echo".to_owned()),
            Some("confirmed_selection".to_owned()),
            None,
        ]
    );
    let frame = ran.failed();
    assert_eq!(
        (frame.str_field("access"), frame.str_field("billing")),
        (Some("harness"), Some("unknown"))
    );
    assert_eq!(ran.spend(), (0, 1, None, CostQualifier::Unpriced));
}

/// A first turn that missed the `schema:` and reported its counts, then a repair turn that
/// reported its own and failed, by its stop reason or by a session failure: the failure frame
/// keeps the counts of both prompts, summed, and the run counts the task's one unpriced call.
#[tokio::test]
async fn a_repair_turn_that_fails_keeps_the_counts_of_both_prompts() {
    let first = || {
        Answer::Result(
            vec![text("not an object")],
            json!({"stopReason":"end_turn","usage":counts(100, 40, 900, 0)}),
        )
    };
    let refused = json!({"stopReason":"refusal","usage":counts(90, 30, 1000, 10)});
    let failed = failed_at_the_limit(Some(counts(90, 30, 1000, 10)));
    for (n, (repair, stop)) in [(refused, Some("refusal")), (failed, None)]
        .into_iter()
        .enumerate()
    {
        let answers = vec![
            first(),
            Answer::Result(vec![text("still not"), usage_update()], repair),
        ];
        let ran = run_seat(SCHEMA, false, answers).await;
        assert_eq!(
            ran.code(),
            "NIKA-INFER-002",
            "case {n}: the first turn's miss"
        );
        assert_eq!(ran.prompts, 2, "case {n}: the repair prompt went out");
        assert_eq!(
            ran.counts(),
            [Some(2100), Some(70), Some(1900), Some(10), None],
            "case {n}: both prompts"
        );
        assert_eq!(ran.words(), reported(stop), "case {n}");
        assert_eq!(
            ran.spend(),
            (0, 1, None, CostQualifier::Unpriced),
            "case {n}"
        );
    }
}

/// A first turn that missed the `schema:`, then a repair prompt that met a lost sign-in with
/// counts beside it (a `login` failure): both prompts' counts are kept, summed, and the run
/// counts the task's one unpriced call.
#[tokio::test]
async fn a_repair_that_lost_its_sign_in_with_counts_keeps_both_prompts() {
    let answers = vec![
        Answer::Result(
            vec![text("not an object")],
            json!({"stopReason":"end_turn","usage":counts(100, 40, 900, 0)}),
        ),
        Answer::Result(
            vec![text("still not"), usage_update()],
            login_failure(Some(counts(90, 30, 1000, 10))),
        ),
    ];
    let ran = run_seat(SCHEMA, false, answers).await;
    assert_eq!(ran.code(), "NIKA-INFER-002", "the first turn's miss");
    assert_eq!(ran.prompts, 2, "the repair prompt went out");
    assert_eq!(
        ran.counts(),
        [Some(2100), Some(70), Some(1900), Some(10), None],
        "both prompts"
    );
    assert_eq!(ran.words(), reported(None));
    assert_eq!(ran.spend(), (0, 1, None, CostQualifier::Unpriced));
}

/// A first turn that missed the `schema:` and reported its counts, then a repair prompt that met
/// Claude Code's lost sign-in with counts that show no output: that prompt counts no call, so
/// the failure frame keeps the first prompt's exact counts alone and the run counts one
/// unpriced call.
#[tokio::test]
async fn a_repair_that_lost_its_sign_in_without_output_keeps_the_first_prompts_counts() {
    let answers = vec![
        Answer::Result(
            vec![text("not an object")],
            json!({"stopReason":"end_turn","usage":counts(100, 40, 900, 0)}),
        ),
        Answer::Result(vec![text("still")], claude_code_login(counts(3, 0, 0, 0))),
    ];
    let ran = run_seat(SCHEMA, false, answers).await;
    assert_eq!(ran.code(), "NIKA-INFER-002", "the first turn's miss");
    assert_eq!(ran.prompts, 2, "the repair prompt went out");
    assert_eq!(
        ran.counts(),
        [Some(1000), Some(40), Some(900), Some(0), None],
        "the first prompt alone"
    );
    assert_eq!(
        ran.words(),
        [
            Some("subscription_quota".to_owned()),
            Some("adapter_prompt_result".to_owned()),
            Some("end_turn".to_owned()),
            Some("echo".to_owned()),
            Some("confirmed_selection".to_owned()),
            None,
        ]
    );
    let frame = ran.failed();
    assert_eq!(
        (frame.str_field("access"), frame.str_field("billing")),
        (Some("harness"), Some("unknown"))
    );
    assert_eq!(ran.spend(), (0, 1, None, CostQualifier::Unpriced));
}
