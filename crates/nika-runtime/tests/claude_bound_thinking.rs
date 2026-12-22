// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
#![allow(clippy::expect_used, clippy::panic)]

//! A typed `agent:` on the Claude models that check the conversation before a thinking block they
//! receive back (Anthropic's prefix-checks page, read 2026-12-22), through the real parse, check
//! and run chain: the double signs each thinking block with the instructions, the tools and the
//! messages before it, and refuses a changed one as those models document. The last request of a
//! typed `agent:` asks for the schema with its tools gone, so a block is sent back after a change.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use nika_kernel::http::{HttpError, HttpPostDyn, HttpRequest, HttpResponse, HttpStreamResponse};
use nika_kernel::provider::ToolDef;
use nika_kernel::secret::Secret;
use nika_kernel::tool_executor::ToolResult;
use nika_kernel_mock::{MockClock, MockShell, MockToolDefinitionProvider, MockToolExecutor};
use nika_providers::{ProviderRegistry, ProvidersConfig};
use nika_runtime::{DeterministicStamper, RunOutcome, Runtime, RuntimeConfig, VecSink};
use nika_verb_agent::AgentVerb;
use nika_verb_exec::ExecVerb;
use nika_verb_infer::InferVerb;
use nika_verb_invoke::InvokeVerb;
use serde_json::{Value, json};

/// The error of the page « Fix a thinking block bound to a different conversation ».
const BOUND_ELSEWHERE: &str = "messages.1.content.0: Invalid `signature` in `thinking` block. \
    The block is bound to a different conversation. Remove the block, or set \
    `thinking.block_binding.prefix_mismatch_behavior` to \"drop_block\".";

/// One request as Anthropic received it.
struct Received {
    body: Value,
    beta: Option<String>,
    status: u16,
}

/// Anthropic's Messages API, with its prefix check.
#[derive(Default)]
struct Anthropic {
    received: Mutex<Vec<Received>>,
}

/// `value` without the cache markers, which the check ignores.
fn uncached(value: &Value) -> Value {
    match value {
        Value::Object(map) => (map.iter())
            .filter(|(key, _)| *key != "cache_control")
            .map(|(key, value)| (key.clone(), uncached(value)))
            .collect(),
        Value::Array(items) => items.iter().map(uncached).collect(),
        other => other.clone(),
    }
}

/// What stands before the message at `at`: the instructions, the tools, the earlier messages.
fn before(body: &Value, at: usize) -> String {
    let earlier = &body["messages"].as_array().expect("messages")[..at];
    uncached(&json!([body["system"], body["tools"], earlier])).to_string()
}

/// Whether a thinking block of `body` was signed before something else than what precedes it.
fn changed(body: &Value) -> bool {
    let messages = body["messages"].as_array().expect("messages");
    messages.iter().enumerate().any(|(at, message)| {
        let blocks = message["content"].as_array().into_iter().flatten();
        blocks
            .filter(|block| block["type"] == "thinking")
            .any(|block| block["signature"] != before(body, at).as_str())
    })
}

/// The answer to `body`: a tool call, then prose, then the typed answer once the tools are gone.
fn answer(body: &Value) -> Value {
    let turns = body["messages"].as_array().expect("messages").len();
    let thinking = json!({"type": "thinking", "thinking": "", "signature": before(body, turns)});
    let content = match (body["tools"].as_array(), turns) {
        (Some(tools), 1) => json!([
            thinking,
            {"type": "tool_use", "id": "toolu_1", "name": tools[0]["name"],
             "input": {"path": "./notes.md"}}
        ]),
        (Some(_), _) => json!([thinking, {"type": "text", "text": "The notes add up to 42."}]),
        (None, _) => json!([{"type": "text", "text": "{\"total\": 42}"}]),
    };
    let stop = if content[1]["type"] == "tool_use" {
        "tool_use"
    } else {
        "end_turn"
    };
    json!({
        "id": format!("msg_{turns}"), "type": "message", "role": "assistant",
        "model": body["model"], "content": content,
        "stop_reason": stop, "stop_sequence": null,
        "usage": {"input_tokens": 100, "output_tokens": 20}
    })
}

impl HttpPostDyn for Anthropic {
    async fn post(&self, req: HttpRequest) -> Result<HttpResponse, HttpError> {
        let body: Value = serde_json::from_slice(req.body.as_ref().expect("a body")).expect("json");
        let beta = req.headers.get("anthropic-beta").cloned();
        let drops = body["thinking"]["block_binding"]["prefix_mismatch_behavior"] == "drop_block"
            && beta.as_deref() == Some("thinking-binding-controls-2026-08-01");
        let refused = changed(&body) && !drops;
        let (status, reply) = if refused {
            let error = json!({"type": "invalid_request_error", "message": BOUND_ELSEWHERE});
            (400, json!({"type": "error", "error": error}))
        } else {
            (200, answer(&body))
        };
        self.received
            .lock()
            .expect("received")
            .push(Received { body, beta, status });
        Ok(HttpResponse::new(
            status,
            BTreeMap::new(),
            reply.to_string().into(),
            req.url.clone(),
        ))
    }
    async fn send_streaming(&self, _: HttpRequest) -> Result<HttpStreamResponse, HttpError> {
        panic!("the agent verb dispatches buffered, never streamed");
    }
}

/// The run of one typed `agent:` on `model`, and what Anthropic received.
async fn run(model: &str) -> (RunOutcome, Arc<Anthropic>) {
    let source = format!(
        "nika: typed-agent\nmodel: anthropic/{model}\npermits:\n  tools: [\"nika:read\"]\n  fs:\n    read: [\"./notes.md\"]\ntasks:\n  sum:\n    agent:\n      prompt: \"Read ./notes.md and add its numbers.\"\n      tools: [\"nika:read\"]\n      max_turns: 4\n      schema:\n        type: object\n        properties: {{ total: {{ type: integer }} }}\n        required: [total]\n"
    );
    let wf = nika_schema::parse(
        &source,
        nika_schema::FileId::new(0),
        nika_schema::ParseMode::Strict,
    )
    .expect("fixture parses");
    let report = nika_check::check(&wf);
    assert!(report.is_clean(), "{:?}", report.findings);
    let wire = Arc::new(Anthropic::default());
    let config = ProvidersConfig::new().with_key("anthropic", Secret::new("sk-ant-fixture"));
    let registry = Arc::new(ProviderRegistry::new(Arc::clone(&wire), config));
    let tools = MockToolExecutor::new().enqueue_ok(ToolResult::success("toolu_1", "40 and 2"));
    let invoke = Arc::new(InvokeVerb::new(Arc::new(tools)));
    let read = ToolDef::new("nika:read", "read a file", json!({"type": "object"}));
    let default_model = format!("anthropic/{model}");
    let claude = registry.resolve(&default_model).expect("resolves");
    let runtime = Runtime::new(
        ExecVerb::new(Arc::new(MockShell::new())),
        Arc::clone(&invoke),
        InferVerb::new(registry, default_model.as_str()),
        AgentVerb::new(
            Arc::new(claude),
            invoke,
            Arc::new(MockToolDefinitionProvider::with_defs(vec![read])),
            default_model.as_str(),
        ),
        MockClock::new(),
        RuntimeConfig::default(),
    );
    let mut stamper = DeterministicStamper::new();
    let mut sink = VecSink::new();
    let outcome = runtime
        .run(&wf, &report, &mut stamper, &mut sink)
        .await
        .expect("the run settles");
    (outcome, wire)
}

/// A model that refuses a thinking block whose conversation changed (Opus 5.6 and Sonnet 5.6 by
/// default, Opus 5.5 possibly) still ends the typed `agent:` with its typed answer. The requests of
/// an unchanged conversation leave once, as they always did; only the refused one leaves again,
/// and only that one asks the API to leave the unmatched thinking out.
#[tokio::test]
async fn a_typed_agent_ends_on_the_models_that_check_the_conversation() {
    for model in ["claude-opus-5-6", "claude-sonnet-5-6", "claude-opus-5-5"] {
        let (outcome, wire) = run(model).await;
        let received = wire.received.lock().expect("received");
        let statuses: Vec<u16> = received.iter().map(|r| r.status).collect();
        assert_eq!(statuses, [200, 200, 400, 200], "{model}: {outcome:?}");
        assert!(outcome.ok, "{model}: {outcome:?}");
        assert_eq!(
            outcome.records["sum"].output,
            json!({"total": 42}),
            "{model}"
        );
        for (at, request) in received.iter().enumerate() {
            let body = &request.body;
            for control in ["temperature", "top_p", "top_k"] {
                assert!(body.get(control).is_none(), "{model} {control}: {body}");
            }
            let choice = body.get("tool_choice");
            let free = body.get("tools").map(|_| json!({"type": "auto"}));
            assert_eq!(choice, free.as_ref(), "{model} {at}: never a forced choice");
            let again = at == 3;
            let setting = json!({"type": "adaptive",
                "block_binding": {"prefix_mismatch_behavior": "drop_block"}});
            assert_eq!(
                body.get("thinking"),
                again.then_some(&setting),
                "{model} {at}"
            );
            assert_eq!(request.beta.is_some(), again, "{model} {at}");
            assert_eq!(changed(body), at >= 2, "{model} {at}: the tools are gone");
        }
        let sent_back = &received[1].body["messages"][1]["content"][0]["type"];
        assert_eq!(
            sent_back, "thinking",
            "{model}: a loop turn sends its block back"
        );
    }
}
