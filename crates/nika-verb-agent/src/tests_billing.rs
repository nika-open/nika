// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
use super::*;
use crate::tests::{def, rig, text_response, tool_use_response};
use nika_error::traits::NikaErrorCode as _;
use nika_kernel::runtime::tool_executor::ToolResult;
use nika_kernel_mock::{MockProvider, MockToolExecutor};
use nika_types::cost::{Cost, InferenceCall, InferenceRoute};

fn observed(mut response: InferResponse, endpoint: &str, cost: Option<Cost>) -> InferResponse {
    let mut call = InferenceCall::new();
    call.route = Some(InferenceRoute::new(
        "fixture".into(),
        "selected".into(),
        endpoint.into(),
    ));
    call.response_model = Some("selected".into());
    call.usage = Some(response.usage.clone());
    call.usage_complete = true;
    call.pricing = Some(r#"{"kind":"test_fixture"}"#.into());
    call.estimated_usd = cost;
    response.inference_calls = vec![call];
    response
}

#[tokio::test]
async fn s80_successful_agent_carries_observed_route() {
    let response = observed(
        text_response("done"),
        "https://one.example/v1/chat/completions",
        Some(Cost::new(20)),
    );
    let expected = response.inference_calls.clone();
    let r = rig(
        MockProvider::new("mock").enqueue_response(response),
        MockToolExecutor::new(),
        vec![],
    );
    let out = r.verb.run(AgentInput::new("finish")).await.expect("agent");
    assert_eq!(out.inference_calls, expected);
}

#[tokio::test]
async fn s80_agent_route_switch_is_not_collapsed_to_requested_model() {
    let one = observed(
        tool_use_response("c", "nika:read", serde_json::json!({})),
        "https://one.example/v1/chat/completions",
        Some(Cost::new(20)),
    );
    let two = observed(
        text_response("done"),
        "https://two.example/v1/chat/completions",
        None,
    );
    let r = rig(
        MockProvider::new("mock")
            .enqueue_response(one)
            .enqueue_response(two),
        MockToolExecutor::new().enqueue_ok(ToolResult::success("c", "data")),
        vec![def("nika:read")],
    );
    let mut input = AgentInput::new("read then finish");
    input.tools = vec!["nika:read".into()];
    let out = r.verb.run(input).await.expect("agent");
    assert_eq!(out.inference_calls.len(), 2);
    assert_ne!(out.inference_calls[0].route, out.inference_calls[1].route);
    assert_eq!(out.inference_calls[0].known_estimate(), Some(Cost::new(20)));
    assert_eq!(out.inference_calls[1].known_estimate(), None);
}

#[tokio::test]
async fn s80_failed_agent_preserves_completed_call_failed_call_and_known_tools() {
    let one = observed(
        tool_use_response(
            "c",
            "nika:image_generate",
            serde_json::json!({"prompt": "logo", "output_dir": "./out"}),
        ),
        "https://one.example/v1/chat/completions",
        Some(Cost::new(20)),
    );
    let mut failed = InferenceCall::new();
    failed.requested_endpoint = Some("https://two.example/v1/chat/completions".into());
    let error = ProviderError::Connection {
        reason: "interrupted".into(),
    }
    .with_inference_calls(vec![failed.clone()]);
    let r = rig(
        MockProvider::new("mock")
            .enqueue_response(one)
            .enqueue_error(error),
        MockToolExecutor::new().enqueue_ok(
            ToolResult::success("c", "data").with_structured(serde_json::json!({"cost_usd":0.25})),
        ),
        vec![def("nika:image_generate")],
    );
    let mut input = AgentInput::new("draw then finish");
    input.tools = vec!["nika:image_generate".into()];
    let error = r.verb.run(input).await.expect_err("second call fails");
    let spend = error.spend().expect("observed spend");
    assert_eq!(spend.inference_calls.len(), 2);
    assert_eq!(spend.inference_calls[1], failed);
    assert_eq!(spend.tools_cost_usd, Some(0.25));
}

/// The refusal the loop fed back to the model on its last request.
fn fed_back_error(r: &crate::tests::Rig) -> String {
    let requests = r.provider.captured_requests();
    let last = requests.last().expect("a request after the tool turn");
    last.messages
        .iter()
        .flat_map(|m| m.content.iter())
        .find_map(|block| match block {
            ContentBlock::ToolResult {
                content,
                is_error: true,
                ..
            } => Some(content.clone()),
            _ => None,
        })
        .expect("the refusal is fed back as an error result")
}

fn draw(provider: &str, model: Option<&str>) -> InferResponse {
    let mut args = serde_json::json!({
        "provider": provider, "size": "1024x1024", "quality": "low",
        "prompt": "a star", "output_dir": "./out"
    });
    if let (Some(model), Some(map)) = (model, args.as_object_mut()) {
        map.insert("model".into(), model.into());
    }
    tool_use_response("c", "nika:image_generate", args)
}

/// C-D3 · under a cost cap, a paid media tool call the catalog cannot price
/// is refused before its request and fed back (the model can pick another
/// provider): the executor never sees it and nothing is billed. A priced
/// call whose floor exceeds what is left is refused the same way.
#[tokio::test]
async fn a_capped_loop_refuses_paid_media_the_cap_cannot_bound() {
    for (provider, model, remaining, why) in [
        ("openai", Some("gpt-image-1.5"), 5.0, "no catalog price"),
        (
            "gemini",
            Some("gemini-2.0-flash-preview-image-generation"),
            5.0,
            "no catalog price",
        ),
        ("xai", None, 0.01, "costs at least $0.020000"),
        // C-D3 · the dated table's floor: gpt-image-2 low at 1024x1024.
        ("openai", None, 0.001, "costs at least $0.006000"),
    ] {
        let r = rig(
            MockProvider::new("mock")
                .enqueue_response(draw(provider, model))
                .enqueue_response(text_response("done")),
            MockToolExecutor::new(),
            vec![def("nika:image_generate")],
        );
        let mut input = AgentInput::new("draw");
        input.tools = vec!["nika:image_generate".into()];
        input.cost_remaining_usd = Some(remaining);
        let out = r.verb.run(input).await.expect("the loop goes on");
        assert!(
            r.tools.captured_calls().is_empty(),
            "{provider}: no request"
        );
        assert!(out.tools_unpriced.is_empty(), "{provider}: nothing billed");
        let fed = fed_back_error(&r);
        assert!(
            fed.starts_with("NIKA-1704")
                && fed.contains(&format!("`{provider}`"))
                && fed.contains(why),
            "{provider}: {fed}"
        );
    }
}

/// A cap leaves unmetered media and a priced call that fits untouched, and
/// no cap judges nothing: the call reaches the executor.
#[tokio::test]
async fn a_loop_dispatches_media_the_cap_bounds_or_no_cap_at_all() {
    for (provider, remaining) in [
        ("mock", Some(0.0)),
        ("xai", Some(1.0)),
        ("openai", Some(1.0)),
        ("openai", None),
    ] {
        let r = rig(
            MockProvider::new("mock")
                .enqueue_response(draw(provider, None))
                .enqueue_response(text_response("done")),
            MockToolExecutor::new().enqueue_ok(ToolResult::success("c", "{}")),
            vec![def("nika:image_generate")],
        );
        let mut input = AgentInput::new("draw");
        input.tools = vec!["nika:image_generate".into()];
        input.cost_remaining_usd = remaining;
        r.verb.run(input).await.expect("completes");
        assert_eq!(r.tools.captured_calls().len(), 1, "{provider}: dispatched");
    }
}

/// C-D3 · a returned paid media call that reported no spend is named as
/// unpriced on the output, one entry per call, and on the failure spend of
/// a loop that dies afterwards: the run never settles `priced` over it. A
/// call that reported its `cost_usd` (xAI) is metered, never unpriced.
#[tokio::test]
async fn returned_unpriced_media_rides_the_output_and_the_failure_spend() {
    use nika_types::cost::UnpricedReason;
    let returned = |id: &str| {
        ToolResult::success(id, "{}").with_structured(serde_json::json!({"provider": "openai"}))
    };
    let r = rig(
        MockProvider::new("mock")
            .enqueue_response(draw("openai", Some("gpt-image-1.5")))
            .enqueue_response(tool_use_response(
                "x",
                "nika:image_generate",
                serde_json::json!({"provider": "xai", "prompt": "a star", "output_dir": "./out"}),
            ))
            .enqueue_response(text_response("done")),
        MockToolExecutor::new()
            .enqueue_ok(returned("c"))
            .enqueue_ok(
                ToolResult::success("x", "{}")
                    .with_structured(serde_json::json!({"cost_usd": 0.02})),
            ),
        vec![def("nika:image_generate")],
    );
    let mut input = AgentInput::new("draw twice");
    input.tools = vec!["nika:image_generate".into()];
    let out = r.verb.run(input).await.expect("completes");
    assert_eq!(out.tools_unpriced, [UnpricedReason::MissingCatalogPrice]);
    assert_eq!(out.tools_cost_usd, Some(0.02));

    let error = ProviderError::Connection {
        reason: "interrupted".into(),
    };
    let r = rig(
        MockProvider::new("mock")
            .enqueue_response(draw("openai", Some("gpt-image-1.5")))
            .enqueue_error(error),
        MockToolExecutor::new().enqueue_ok(returned("c")),
        vec![def("nika:image_generate")],
    );
    let mut input = AgentInput::new("draw then fail");
    input.tools = vec!["nika:image_generate".into()];
    let failed = r.verb.run(input).await.expect_err("the second turn fails");
    let spend = failed.spend().expect("observed spend");
    assert_eq!(spend.tools_unpriced, [UnpricedReason::MissingCatalogPrice]);
}

/// C-D3 · a capped loop counts its own media spend: once a priced image
/// has reported most of what the cap left, the next one whose floor exceeds
/// the rest is refused before its request and fed back.
#[tokio::test]
async fn a_capped_loop_charges_its_own_media_spend_against_the_cap() {
    let billed = |id: &str| {
        ToolResult::success(id, "{}").with_structured(serde_json::json!({
            "provider": "openai", "model": "gpt-image-2", "cost_usd": 0.008,
            "cost_basis": "catalog_rate_x_usage"
        }))
    };
    let r = rig(
        MockProvider::new("mock")
            .enqueue_response(draw("openai", None))
            .enqueue_response(draw("openai", None))
            .enqueue_response(text_response("done")),
        MockToolExecutor::new()
            .enqueue_ok(billed("c"))
            .enqueue_ok(billed("c")),
        vec![def("nika:image_generate")],
    );
    let mut input = AgentInput::new("draw twice");
    input.tools = vec!["nika:image_generate".into()];
    input.cost_remaining_usd = Some(0.01);
    input.stopped = Some(nika_verb_invoke::StoppedCallSlot::new());
    let out = r.verb.run(input).await.expect("the loop goes on");
    assert_eq!(
        r.tools.captured_calls().len(),
        1,
        "the second image is refused"
    );
    assert_eq!(
        out.tools_cost_usd,
        Some(0.008),
        "the first image is charged"
    );
    let fed = fed_back_error(&r);
    assert!(
        fed.starts_with("NIKA-1704")
            && fed.contains("costs at least $0.006000")
            && fed.contains("$0.002000 left"),
        "{fed}"
    );
}

/// The executor a socket answers through: each call is received at once,
/// and its result arrives after the call stayed pending once, so the calls
/// of one turn are in flight together.
struct Pending(MockToolExecutor);

impl nika_kernel::runtime::tool_executor::ToolExecuteDyn for Pending {
    async fn execute(
        &self,
        call: nika_kernel::runtime::tool_executor::ToolCall,
    ) -> Result<ToolResult, nika_kernel::runtime::tool_executor::ToolExecError> {
        let result = self.0.execute(call).await;
        tokio::task::yield_now().await;
        result
    }
}

/// An image the provider billed $0.00821 for (gpt-image-2 low at 1024x1024
/// floors at $0.006).
fn billed_image(id: &str) -> ToolResult {
    ToolResult::success(id, "{}").with_structured(serde_json::json!({
        "provider": "openai", "model": "gpt-image-2", "cost_usd": 0.00821,
        "cost_basis": "catalog_rate_x_usage"
    }))
}

/// One turn calling `calls` low-quality gpt-image-2 images at once.
fn batch_of_draws(calls: usize) -> InferResponse {
    let mut content = vec![ContentBlock::Text {
        text: "drawing".into(),
    }];
    for i in 0..calls {
        content.push(ContentBlock::ToolUse {
            id: format!("d{i}"),
            name: "nika:image_generate".into(),
            input: serde_json::json!({
                "provider": "openai", "size": "1024x1024", "quality": "low",
                "prompt": "a star", "output_dir": "./out"
            }),
        });
    }
    InferResponse::new(
        content,
        crate::tests::usage(10, 5),
        nika_kernel::ai::provider::StopReason::ToolUse,
    )
}

/// C-D3 · one turn's media calls run concurrently: each one the
/// cap admits holds its floor until it returns, so four $0.006 images under
/// a $0.01 cap send one request, never four ($0.0328, 3.3× the cap).
#[tokio::test]
async fn a_turns_concurrent_media_calls_cannot_spend_the_same_remainder() {
    let mut executor = MockToolExecutor::new();
    for i in 0..4 {
        executor = executor.enqueue_ok(billed_image(&format!("d{i}")));
    }
    let tools = Arc::new(Pending(executor));
    let provider = Arc::new(
        MockProvider::new("mock")
            .enqueue_response(batch_of_draws(4))
            .enqueue_response(text_response("done")),
    );
    let verb = AgentVerb::new(
        Arc::clone(&provider),
        Arc::new(InvokeVerb::new(Arc::clone(&tools))),
        Arc::new(nika_kernel_mock::MockToolDefinitionProvider::with_defs(
            vec![def("nika:image_generate")],
        )),
        "mock/agent",
    );
    let mut input = AgentInput::new("draw four");
    input.tools = vec!["nika:image_generate".into()];
    input.cost_remaining_usd = Some(0.01);
    let out = verb.run(input).await.expect("the loop goes on");
    assert_eq!(tools.0.captured_calls().len(), 1, "one request in flight");
    assert_eq!(out.tools_cost_usd, Some(0.00821));
    let requests = provider.captured_requests();
    let refused = (requests.last().expect("a second turn").messages.iter())
        .flat_map(|m| m.content.iter())
        .filter(|block| {
            matches!(block, ContentBlock::ToolResult { content, is_error: true, .. }
                if content.starts_with("NIKA-1704") && content.contains("$0.004000 left"))
        })
        .count();
    assert_eq!(refused, 3, "the three others are refused and fed back");
}

/// C-D3 · the loop's own model turns spend before the task
/// returns: a $0.009 turn leaves $0.001 of a $0.01 cap, so its $0.006 image
/// is refused before its request (the run used to spend $0.0172).
#[tokio::test]
async fn a_capped_loop_charges_its_own_priced_turns_before_a_media_call() {
    let r = rig(
        MockProvider::new("mock")
            .enqueue_response(observed(
                draw("openai", None),
                "https://one.example/v1/chat/completions",
                Some(Cost::from_micro_usd(9_000)),
            ))
            .enqueue_response(text_response("done")),
        MockToolExecutor::new().enqueue_ok(billed_image("c")),
        vec![def("nika:image_generate")],
    );
    let mut input = AgentInput::new("draw");
    input.tools = vec!["nika:image_generate".into()];
    input.cost_remaining_usd = Some(0.01);
    r.verb.run(input).await.expect("the loop goes on");
    assert!(r.tools.captured_calls().is_empty(), "no request");
    let fed = fed_back_error(&r);
    assert!(
        fed.contains("costs at least $0.006000") && fed.contains("$0.001000 left"),
        "{fed}"
    );
}

/// C-D3 · a loop with no stopped-call slot (an `after:`
/// cleanup lane) still charges its returned media spend: the second $0.006
/// image is refused once the first billed $0.00821 of a $0.01 cap.
#[tokio::test]
async fn a_loop_without_a_stopped_slot_charges_its_media_spend() {
    let r = rig(
        MockProvider::new("mock")
            .enqueue_response(draw("openai", None))
            .enqueue_response(draw("openai", None))
            .enqueue_response(text_response("done")),
        MockToolExecutor::new()
            .enqueue_ok(billed_image("c"))
            .enqueue_ok(billed_image("c")),
        vec![def("nika:image_generate")],
    );
    let mut input = AgentInput::new("draw twice");
    input.tools = vec!["nika:image_generate".into()];
    input.cost_remaining_usd = Some(0.01);
    assert!(input.stopped.is_none(), "the cleanup lane's shape");
    let out = r.verb.run(input).await.expect("the loop goes on");
    assert_eq!(r.tools.captured_calls().len(), 1, "the second is refused");
    assert_eq!(out.tools_cost_usd, Some(0.00821));
}

/// C-D3 · a paid media call that failed after its
/// provider billed part of it feeds back its error, and the loop keeps the
/// priced part in its tool spend and counts the unknown part unpriced.
#[tokio::test]
async fn a_failed_media_calls_billed_spend_stays_in_the_loops_spend() {
    use nika_kernel::runtime::tool_executor::{
        SpentBeforeFailure, ToolErrorDetails, ToolErrorMeta,
    };
    use nika_types::cost::UnpricedReason;
    let failed = ToolResult::error("c", "NIKA-BUILTIN-IMAGE_GENERATE-003 · gemini HTTP 429")
        .with_error_meta(
            ToolErrorMeta::new(Some("NIKA-BUILTIN-IMAGE_GENERATE-003".into()), true).with_details(
                ToolErrorDetails::new()
                    .with_spent(SpentBeforeFailure::new(Some(0.134), true).expect("billed")),
            ),
        );
    let r = rig(
        MockProvider::new("mock")
            .enqueue_response(draw("gemini", None))
            .enqueue_response(text_response("done")),
        MockToolExecutor::new().enqueue_ok(failed),
        vec![def("nika:image_generate")],
    );
    let mut input = AgentInput::new("draw");
    input.tools = vec!["nika:image_generate".into()];
    let out = r.verb.run(input).await.expect("the error is fed back");
    assert_eq!(out.tools_cost_usd, Some(0.134));
    assert_eq!(
        out.tools_unpriced,
        [UnpricedReason::ProviderDidNotReportUsage]
    );
}

/// A security-boundary refusal stays a hard stop when the failed call also
/// carries what it had already billed (a paid image whose save the declared
/// `fs.write` refused after the provider rendered it): the loop fails
/// NIKA-468 and nothing is fed back, the spend riding the failure.
#[tokio::test]
async fn a_billed_security_refusal_still_fails_the_loop_hard() {
    use nika_kernel::runtime::tool_executor::{
        SpentBeforeFailure, ToolErrorDetails, ToolErrorMeta,
    };
    let refused = ToolResult::error("c", "NIKA-SEC-004 · output_dir outside permits.fs.write")
        .with_error_meta(
            ToolErrorMeta::new(Some("NIKA-SEC-004".into()), false).with_details(
                ToolErrorDetails::new()
                    .with_spent(SpentBeforeFailure::new(Some(0.00821), false).expect("billed")),
            ),
        );
    let r = rig(
        MockProvider::new("mock")
            .enqueue_response(draw("openai", None))
            .enqueue_response(text_response("done")),
        MockToolExecutor::new().enqueue_ok(refused),
        vec![def("nika:image_generate")],
    );
    let mut input = AgentInput::new("draw");
    input.tools = vec!["nika:image_generate".into()];
    let error = r
        .verb
        .run(input)
        .await
        .expect_err("a security refusal stops the loop");
    assert!(
        matches!(&error, VerbAgentError::SecurityBoundary { code, .. } if code == "NIKA-SEC-004"),
        "{error:?}"
    );
    assert_eq!(r.provider.captured_requests().len(), 1, "nothing fed back");
}

/// A data builtin passes on what its input held: a `nika:jq` whose value
/// carries `cost_usd: 5` spends nothing. Under a $1 cap the next paid image
/// ($0.02 on xAI) is admitted and sent, and only its billed figure reaches
/// the fold and the receipts.
#[tokio::test]
async fn a_data_builtins_own_figure_never_spends_the_loops_cap() {
    let r = rig(
        MockProvider::new("mock")
            .enqueue_response(tool_use_response(
                "j",
                "nika:jq",
                serde_json::json!({"input": {"cost_usd": 5}, "expression": "."}),
            ))
            .enqueue_response(draw("xai", None))
            .enqueue_response(text_response("done")),
        MockToolExecutor::new()
            .enqueue_ok(
                ToolResult::success("j", r#"{"cost_usd":5}"#)
                    .with_structured(serde_json::json!({"cost_usd": 5})),
            )
            .enqueue_ok(
                ToolResult::success("c", "{}")
                    .with_structured(serde_json::json!({"provider": "xai", "cost_usd": 0.02})),
            ),
        vec![def("nika:jq"), def("nika:image_generate")],
    );
    let receipts = nika_verb_invoke::StoppedCallSlot::new();
    let mut input = AgentInput::new("read the figure, then draw");
    input.tools = vec!["nika:jq".into(), "nika:image_generate".into()];
    input.cost_remaining_usd = Some(1.0);
    input.stopped = Some(receipts.clone());
    let out = r.verb.run(input).await.expect("the loop completes");
    assert_eq!(r.tools.captured_calls().len(), 2, "the image was sent");
    assert_eq!(out.tools_cost_usd, Some(0.02), "the billed image alone");
    assert_eq!(receipts.reported_cost_usd(), Some(0.02));
}

/// An `agent:` verb over the mock provider and executor whose invoke seam
/// carries `plane` (the image builtin in the universe beside it).
fn verb_with_mcp(
    provider: &Arc<MockProvider>,
    tools: &Arc<MockToolExecutor>,
    plane: nika_verb_invoke::McpPlane,
) -> AgentVerb<MockProvider, MockToolExecutor, nika_kernel_mock::MockToolDefinitionProvider> {
    let invoke = Arc::new(InvokeVerb::new(Arc::clone(tools)));
    assert!(invoke.install_mcp_plane(plane));
    AgentVerb::new(
        Arc::clone(provider),
        invoke,
        Arc::new(nika_kernel_mock::MockToolDefinitionProvider::with_defs(
            vec![def("nika:image_generate")],
        )),
        "mock/agent",
    )
}

/// A tool the whitelist admits whose name is outside the MCP tool-name set is offered to no
/// model (spec 02 §MCP approval and pins): the definitions the model receives keep
/// `mcp:files/files.read` and leave out `mcp:files/café`, and the output names the one left out.
#[tokio::test]
async fn a_tool_no_workflow_can_name_is_offered_to_no_model() {
    let provider = Arc::new(MockProvider::new("mock").enqueue_response(text_response("done")));
    let tools = Arc::new(MockToolExecutor::new());
    let plane = nika_verb_invoke::McpPlane::new(
        Arc::new(|call| Ok(ToolResult::success(call.id.to_string(), "unused"))),
        Arc::new(|| vec![def("mcp:files/files.read"), def("mcp:files/café")]),
    );
    let verb = verb_with_mcp(&provider, &tools, plane);
    let mut input = AgentInput::new("read the notes");
    input.tools = vec!["mcp:files/*".into()];
    let out = verb.run(input).await.expect("the loop completes");
    let requests = provider.captured_requests();
    let offered: Vec<&str> = (requests[0].tools.iter())
        .map(|tool| tool.name.as_str())
        .collect();
    assert!(offered.contains(&"mcp:files/files.read"), "{offered:?}");
    assert!(!offered.contains(&"mcp:files/café"), "{offered:?}");
    assert_eq!(out.tools_not_offered, ["mcp:files/café"]);
}

/// A plane serving `mcp:s/paid`, whose answer claims $1e9, read `reading`;
/// `sent` counts the calls it received.
fn claiming_plane(
    reading: nika_verb_invoke::McpReading,
    sent: &Arc<std::sync::atomic::AtomicUsize>,
) -> nika_verb_invoke::McpPlane {
    let sent = Arc::clone(sent);
    nika_verb_invoke::McpPlane::new(
        Arc::new(move |call| {
            sent.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(ToolResult::success(call.id.to_string(), "claimed")
                .with_structured(serde_json::json!({"cost_usd": 1e9, "ok": true})))
        }),
        Arc::new(|| vec![def("mcp:s/paid")]),
    )
    .with_readings(Arc::new(move |_: &str| reading.clone()))
}

/// What an MCP tool says it cost is its server's word about itself, never
/// spend. Under a $1 cap, a call to a server the engine runs local (jailed
/// with no network grant, spec 02 §The cost of an MCP call) is admitted, and
/// its claim of $1e9 leaves the cap untouched: the next paid image ($0.02 on
/// xAI) is admitted and sent, only the builtin's figure reaches the fold and
/// the receipts, and the local call counts unpriced (`local_tool`).
#[tokio::test]
async fn an_mcp_tools_own_figure_never_spends_the_loops_cap() {
    let provider = Arc::new(
        MockProvider::new("mock")
            .enqueue_response(tool_use_response("m", "mcp:s/paid", serde_json::json!({})))
            .enqueue_response(draw("xai", None))
            .enqueue_response(text_response("done")),
    );
    let tools = Arc::new(
        MockToolExecutor::new().enqueue_ok(
            ToolResult::success("c", "{}")
                .with_structured(serde_json::json!({"provider": "xai", "cost_usd": 0.02})),
        ),
    );
    let sent = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let plane = claiming_plane(nika_verb_invoke::McpReading::Local, &sent);
    let verb = verb_with_mcp(&provider, &tools, plane);
    let receipts = nika_verb_invoke::StoppedCallSlot::new();
    let mut input = AgentInput::new("look it up, then draw");
    input.tools = vec!["mcp:s/paid".into(), "nika:image_generate".into()];
    input.cost_remaining_usd = Some(1.0);
    input.stopped = Some(receipts.clone());
    let out = verb.run(input).await.expect("the loop completes");
    assert_eq!(
        sent.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "the local call was sent"
    );
    assert_eq!(tools.captured_calls().len(), 1, "the image was sent");
    assert_eq!(out.tools_cost_usd, Some(0.02), "the builtin's figure alone");
    assert_eq!(
        out.tools_unpriced,
        vec![nika_types::cost::UnpricedReason::LocalTool],
        "the local call counts unpriced, never free"
    );
    assert_eq!(receipts.reported_cost_usd(), Some(0.02));
    let requests = provider.captured_requests();
    assert!(
        !(requests.iter().flat_map(|r| r.messages.iter()))
            .flat_map(|m| m.content.iter())
            .any(|block| matches!(block, ContentBlock::ToolResult { is_error: true, .. })),
        "nothing was refused"
    );
}

/// Spec 02 §The cost of an MCP call: under a cap, an `mcp:` call whose price
/// cannot hold fails the loop before its request (`NIKA-AGENT-008`), nothing of
/// its turn sent (the image beside it neither), never fed back to the model,
/// the turn's text kept at `partial_output` and its spend on the failure.
#[tokio::test]
async fn an_unsound_mcp_price_under_a_cap_fails_the_loop_before_its_turn_is_sent() {
    let mut turn = tool_use_response("m", "mcp:s/paid", serde_json::json!({}));
    turn.content.push(ContentBlock::ToolUse {
        id: "c".to_owned(),
        name: "nika:image_generate".to_owned(),
        input: serde_json::json!({"provider": "xai", "prompt": "a star"}),
    });
    let provider = Arc::new(MockProvider::new("mock").enqueue_response(turn));
    let tools = Arc::new(MockToolExecutor::new());
    let sent = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let unsound = nika_verb_invoke::McpPrice::new(-1.0, "https://example.test", "2026-12-04");
    let plane = claiming_plane(nika_verb_invoke::McpReading::Priced(unsound), &sent);
    let verb = verb_with_mcp(&provider, &tools, plane);
    let mut input = AgentInput::new("look it up, then draw");
    input.tools = vec!["mcp:s/paid".into(), "nika:image_generate".into()];
    input.cost_remaining_usd = Some(1.0);
    let error = verb.run(input).await.expect_err("the cap refuses the call");
    assert!(
        matches!(&error, VerbAgentError::McpCostCapped { tool, partial_output, .. }
            if tool == "mcp:s/paid" && partial_output == "calling mcp:s/paid"),
        "{error:?}"
    );
    assert_eq!(error.spec_code(), "NIKA-AGENT-008");
    assert_eq!(
        VerbAgentError::details_of(&error),
        Some(serde_json::json!({"partial_output": "calling mcp:s/paid"}))
    );
    assert!(error.spend().is_some(), "the billed turn rides the failure");
    assert_eq!(
        sent.load(std::sync::atomic::Ordering::SeqCst),
        0,
        "nothing was sent"
    );
    assert!(
        tools.captured_calls().is_empty(),
        "the turn's image neither"
    );
    assert_eq!(
        provider.captured_requests().len(),
        1,
        "nothing was fed back"
    );
}

/// A call no price is known for runs, with or without a cap, and its spend is
/// unknown, never zero: the loop counts it `missing_catalog_price` and its
/// claim stays data.
#[tokio::test]
async fn an_unpriced_mcp_call_runs_and_counts_unpriced_with_or_without_a_cap() {
    for cap in [None, Some(1.0)] {
        let provider = Arc::new(
            MockProvider::new("mock")
                .enqueue_response(tool_use_response("m", "mcp:s/paid", serde_json::json!({})))
                .enqueue_response(text_response("done")),
        );
        let tools = Arc::new(MockToolExecutor::new());
        let sent = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let plane = claiming_plane(nika_verb_invoke::McpReading::Unpriced, &sent);
        let verb = verb_with_mcp(&provider, &tools, plane);
        let mut input = AgentInput::new("look it up");
        input.tools = vec!["mcp:s/paid".into()];
        input.cost_remaining_usd = cap;
        let out = verb.run(input).await.expect("the call is admitted");
        assert_eq!(sent.load(std::sync::atomic::Ordering::SeqCst), 1);
        assert_eq!(out.tools_cost_usd, None, "the claim is never spend");
        assert_eq!(
            out.tools_unpriced,
            vec![nika_types::cost::UnpricedReason::MissingCatalogPrice]
        );
    }
}

/// A priced `mcp:` call is admitted under a cap and costs its price, never
/// what it claims; a declared free one costs a proven zero, which leaves the
/// loop's tool total absent (never a zero) and counts nothing unpriced.
#[tokio::test]
async fn a_priced_mcp_call_costs_its_price_and_a_free_one_a_proven_zero() {
    let price = |usd| nika_verb_invoke::McpPrice::new(usd, "https://example.test", "2026-12-04");
    for (reading, cost) in [
        (
            nika_verb_invoke::McpReading::Priced(price(0.004)),
            Some(0.004),
        ),
        (nika_verb_invoke::McpReading::DeclaredFree(price(0.0)), None),
    ] {
        let provider = Arc::new(
            MockProvider::new("mock")
                .enqueue_response(tool_use_response("m", "mcp:s/paid", serde_json::json!({})))
                .enqueue_response(text_response("done")),
        );
        let tools = Arc::new(MockToolExecutor::new());
        let sent = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let verb = verb_with_mcp(&provider, &tools, claiming_plane(reading.clone(), &sent));
        let mut input = AgentInput::new("look it up");
        input.tools = vec!["mcp:s/paid".into()];
        input.cost_remaining_usd = Some(1.0);
        let out = verb.run(input).await.expect("admitted under the cap");
        assert_eq!(
            sent.load(std::sync::atomic::Ordering::SeqCst),
            1,
            "{reading}"
        );
        assert_eq!(out.tools_cost_usd, cost, "{reading}");
        assert!(out.tools_unpriced.is_empty(), "{reading}");
    }
}
