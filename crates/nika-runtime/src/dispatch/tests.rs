// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The #824 check⇄run parity proofs — a templated `model:`
//! (`${{ inputs.model }}`) checked green (the MODELS rung judges the
//! DECLARED DEFAULT via `static_literal_of`) but the dispatch handed the
//! RAW template to the provider, dying NIKA-INFER-001. The dispatch now
//! renders `model:` through the SAME `${{ }}` seam as
//! `prompt:`/`system:`, so the resolved default is what reaches the
//! wire — infer AND agent (one shared line each). The infer half reuses
//! the deadline rig's capturing seam
//! (`super::infer_deadline_tests::run_and_capture` · `pub(super)` for
//! exactly this).

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use std::sync::Arc;

use nika_kernel_mock::{
    MockClock, MockProvider, MockShell, MockToolDefinitionProvider, MockToolExecutor,
};
use nika_providers::{ProviderRegistry, ProvidersConfig};
use nika_verb_agent::AgentVerb;
use nika_verb_exec::ExecVerb;
use nika_verb_invoke::InvokeVerb;

use crate::{DeterministicStamper, Runtime, RuntimeConfig, VecSink};

/// The issue's repro shape (a deployment-supplied `inputs.model`
/// default · the ollama wire so the RESOLVED string is observable in
/// the request body the provider seam captured). The issue was filed
/// against `config.model`; that authority died with the 9-key
/// envelope and the defect it pins lives on the surviving root.
const ISSUE_824_REPRO: &str = "nika: seat-from-an-input\n\
     inputs:\n  \
     model: { type: string, required: false, default: \"ollama/llama3.2:3b\" }\n\
     tasks:\n  \
     ask:\n    \
     infer: { model: \"${{ inputs.model }}\", max_tokens: 32, prompt: \"say ok\" }\n";

#[tokio::test]
async fn infer_model_input_template_resolves_before_the_wire() {
    let captured = super::infer_deadline_tests::run_and_capture(ISSUE_824_REPRO).await;
    assert_eq!(
        captured.len(),
        1,
        "one provider round-trip — no NIKA-INFER-001 on the raw template"
    );
    let body: serde_json::Value = serde_json::from_slice(
        captured[0]
            .body
            .as_ref()
            .expect("the infer wire has a body"),
    )
    .expect("the native Ollama body is json");
    assert!(captured[0].url.ends_with("/api/chat"));
    assert_eq!(body["options"]["num_predict"], 32);
    assert_eq!(
        body["model"], "llama3.2:3b",
        "the RESOLVED input default reaches the provider, never the raw `${{{{ }}}}`"
    );
}

#[tokio::test]
async fn agent_model_input_template_resolves_before_the_provider() {
    let wf = nika_schema::parse(
        "nika: agent-seat\n\
         inputs:\n  \
         model: { type: string, required: false, default: \"mock/echo\" }\n\
         tasks:\n  \
         go:\n    \
         agent: { model: \"${{ inputs.model }}\", prompt: \"hi\" }\n",
        nika_schema::FileId::new(0),
        nika_schema::ParseMode::Strict,
    )
    .expect("fixture parses");
    let report = nika_check::check(&wf);
    assert!(report.is_clean(), "fixture passes the ladder: {report:?}");

    let provider = Arc::new(MockProvider::new("mock").enqueue_text("done"));
    let invoke = Arc::new(InvokeVerb::new(Arc::new(MockToolExecutor::new())));
    let runtime = Runtime::new(
        ExecVerb::new(Arc::new(MockShell::new())),
        Arc::clone(&invoke),
        nika_verb_infer::InferVerb::new(
            Arc::new(ProviderRegistry::without_http(ProvidersConfig::new())),
            "mock/echo",
        ),
        AgentVerb::new(
            Arc::clone(&provider),
            invoke,
            Arc::new(MockToolDefinitionProvider::new()),
            "mock/echo",
        ),
        MockClock::new(),
        RuntimeConfig::default(),
    );
    let mut stamper = DeterministicStamper::new();
    let mut sink = VecSink::new();
    let outcome = runtime
        .run(&wf, &report, &mut stamper, &mut sink)
        .await
        .expect("clean run");
    assert!(outcome.ok, "the agent task settles green");
    let requests = provider.captured_requests();
    assert_eq!(requests.len(), 1, "one provider round-trip");
    assert_eq!(
        requests[0].model, "mock/echo",
        "the RESOLVED config default reaches the provider, never the raw `${{{{ }}}}`"
    );
}

#[test]
fn invoke_meters_a_top_level_cost_usd_from_structured_output() {
    // The honest-spend channel: a media builtin the engine bills reports
    // real spend as a top-level numeric `cost_usd`, and it is metered; junk
    // shapes never are, and neither is what an `mcp:` tool reports about
    // itself or what a data builtin passes on.
    // (Rides with the #824 parity proofs since the D1-era extraction —
    // the inline `mod tests` block it came from collided with this
    // sibling file's declaration at the #884 merge.)
    let extract =
        |v: serde_json::Value| nika_verb_invoke::reported_spend("nika:image_generate", &v);
    assert_eq!(
        nika_verb_invoke::reported_spend("mcp:s/paid", &serde_json::json!({ "cost_usd": 0.02 })),
        None,
        "an MCP tool's own figure is never spend"
    );
    assert_eq!(
        nika_verb_invoke::reported_spend("nika:jq", &serde_json::json!({ "cost_usd": 5 })),
        None,
        "a data builtin's figure is never spend"
    );
    assert_eq!(
        extract(serde_json::json!({ "cost_usd": 0.02, "images": [] })),
        Some(0.02)
    );
    assert_eq!(extract(serde_json::json!({ "cost_usd": null })), None);
    assert_eq!(
        extract(serde_json::json!({ "cost_usd": -1.0 })),
        None,
        "negative refused"
    );
    assert_eq!(
        extract(serde_json::json!({ "cost_usd": "0.02" })),
        None,
        "strings refused"
    );
    assert_eq!(extract(serde_json::json!({ "other": 1 })), None);
    assert_eq!(extract(serde_json::json!("just text")), None);
    assert_eq!(
        extract(serde_json::json!({ "cost_usd": f64::NAN })),
        None,
        "non-finite refused"
    );
}

/// The builtins whose own figure is spend are exactly the catalog's paid
/// media builtins, the ones the engine bills from its dated media table, and
/// no other builtin's figure is. A paid media builtin added to the catalog
/// fails this test until it also joins `BILLED_MEDIA_TOOLS` in
/// `nika-verb-invoke` and the expected pair at the end.
#[test]
fn only_the_catalogs_paid_media_builtins_report_spend() {
    let figure = serde_json::json!({ "cost_usd": 1.0 });
    let mut counted = Vec::new();
    for builtin in nika_catalog::all_builtins() {
        let tool = format!("nika:{}", builtin.name);
        let paid = nika_catalog::builtin_media_provider(&tool, Some("openai"), None).is_some();
        let spends = nika_verb_invoke::reported_spend(&tool, &figure).is_some();
        assert_eq!(spends, paid, "{tool}");
        if spends {
            counted.push(tool);
        }
    }
    assert_eq!(counted, ["nika:image_generate", "nika:tts_generate"]);
}

/// #1135 · the filed 0.111.0 capture was text-only
/// `{"messages":[{"content":"MARKER-PROMPT-XYZ","role":"user"}]}`.
/// A URL vision part MUST appear as `image_url` through parse → check → run.
#[tokio::test]
async fn url_vision_reaches_the_openai_compat_image_url_part() {
    let captured = super::infer_deadline_tests::run_and_capture(
        "nika: vision-wire-probe\n\
         model: openai/gpt-4o-mini\n\
         tasks:\n  \
         look:\n    \
         infer:\n      \
         model: openai/gpt-4o-mini\n      \
         prompt: \"MARKER-PROMPT-XYZ\"\n      \
         max_tokens: 16\n      \
         vision:\n        \
         - source: url\n          \
         url: \"http://127.0.0.1:8731/x.png\"\n",
    )
    .await;
    assert_eq!(captured.len(), 1, "one provider round-trip");
    let body: serde_json::Value =
        serde_json::from_slice(captured[0].body.as_ref().expect("body")).expect("json");
    assert_eq!(
        captured[0].url,
        "https://api.openai.com/v1/chat/completions"
    );
    let content = &body["messages"][0]["content"];
    assert!(
        content.is_array(),
        "multimodal content is an array, never a text string — the 0.111.0 drop: {content}"
    );
    let parts = content.as_array().expect("parts");
    assert!(
        parts.iter().any(|p| {
            p["type"] == "image_url" && p["image_url"]["url"] == "http://127.0.0.1:8731/x.png"
        }),
        "URL vision rides as image_url: {content}"
    );
}

/// #1135 sibling · `thinking.budget_tokens` parsed then vanished before
/// `InferRequest`. The anthropic wire is the observation point (openai-compat
/// has no thinking field).
#[tokio::test]
async fn thinking_budget_reaches_the_anthropic_wire() {
    let captured = super::infer_deadline_tests::run_and_capture(
        "nika: thinking-budget-probe\n\
         model: ollama/llama3.2\n\
         tasks:\n  \
         ask:\n    \
         infer:\n      \
         model: anthropic/claude-sonnet-4-20250514\n      \
         prompt: \"hello\"\n      \
         thinking:\n        \
         enabled: true\n        \
         budget_tokens: 2048\n",
    )
    .await;
    assert_eq!(captured.len(), 1, "one provider round-trip");
    let body: serde_json::Value =
        serde_json::from_slice(captured[0].body.as_ref().expect("body")).expect("json");
    assert_eq!(
        body["thinking"]["budget_tokens"], 2048,
        "thinking.budget_tokens reaches the anthropic wire: {body}"
    );
}

/// #2587 · `thinking: { enabled }` was parsed, then dropped between the task and the request: a
/// task that asked `DeepSeek` for no reasoning was billed its reasoning all the same. What the
/// file writes is what the body carries, both ways, and a file that writes nothing sends nothing.
#[tokio::test]
async fn the_thinking_switch_reaches_the_deepseek_wire() {
    for (block, sent) in [
        (
            "      thinking: { enabled: false }\n",
            serde_json::json!({"type": "disabled"}),
        ),
        (
            "      thinking: { enabled: true }\n",
            serde_json::json!({"type": "enabled"}),
        ),
        ("", serde_json::Value::Null),
    ] {
        let captured = super::infer_deadline_tests::run_and_capture(&format!(
            "nika: thinking-switch\ntasks:\n  ask:\n    infer:\n      \
             model: deepseek/deepseek-flash\n      prompt: \"hello\"\n      \
             max_tokens: 512\n{block}"
        ))
        .await;
        assert_eq!(captured.len(), 1, "one provider round-trip");
        let body: serde_json::Value =
            serde_json::from_slice(captured[0].body.as_ref().expect("body")).expect("json");
        assert_eq!(
            body["model"], "deepseek-flash",
            "the task's own route: {body}"
        );
        assert_eq!(body["thinking"], sent, "{block}: {body}");
    }
}

#[cfg(feature = "access-harness")]
#[test]
fn seated_infer_records_quota_without_any_numeric_meter_or_responder_claim() {
    let dispatched = super::verb_outcome::harness_infer_success(
        "codex",
        nika_verb_infer::HarnessInferOutput::new(
            serde_json::Value::String("answer".to_owned()),
            "anthropic/claude-sonnet-4-6",
        ),
        None,
    );
    assert!(dispatched.note.contains("seat codex"));
    assert!(
        dispatched
            .note
            .contains("requested anthropic/claude-sonnet-4-6")
    );
    let Ok(ok) = dispatched.result else {
        panic!("the synthetic seated inference must succeed");
    };
    assert_eq!(ok.tokens, None, "subscription quota is never token-counted");
    assert_eq!(ok.cost_usd, None, "subscription quota has no numeric price");
    assert_eq!(
        ok.cost_source, None,
        "the receipt never claims which model responded"
    );
    assert_eq!(
        ok.cost_unpriced,
        Some(nika_types::cost::UnpricedReason::SubscriptionQuota)
    );
    // A harness's report of its model keeps the requested name and says it was
    // reported: it never claims who answered, and no responder field or price.
    let reported = super::verb_outcome::harness_infer_success(
        "claude-code",
        nika_verb_infer::HarnessInferOutput::new(
            serde_json::Value::String("answer".to_owned()),
            "anthropic/claude-sonnet-4-6",
        )
        .with_observed_model(Some("claude-fable-5-1".to_owned())),
        None,
    );
    let note = &reported.note;
    assert!(
        note.contains("requested anthropic/claude-sonnet-4-6"),
        "{note}"
    );
    assert!(note.contains("harness reported claude-fable-5-1"), "{note}");
    assert!(
        !note.contains("answered"),
        "no response attestation: {note}"
    );
    let Ok(ok) = reported.result else {
        panic!("the synthetic seated inference must succeed");
    };
    // No count reported: the frame says so (`usage_source: unreported`), and serves no model.
    let split = ok.usage.expect("the seat's facts ride");
    assert_eq!(split.model_served, None, "no model_served frame field");
    assert_eq!(split.seat.as_ref().and_then(|seat| seat.usage_source), None);
    assert_eq!((split.input, split.output), (0, 0));
    assert_eq!(ok.tokens, None, "unknown, never a counted zero");
    assert_eq!((ok.cost_usd, ok.cost_source), (None, None));
    assert_eq!(
        ok.cost_unpriced,
        Some(nika_types::cost::UnpricedReason::SubscriptionQuota)
    );
}

/// #2474 · a seated `infer:` whose schema never validated keeps the counts its turns reported:
/// split as a seated success's are, with their source, named the subscription's, never priced.
/// A seated failure that kept none carries no counts.
#[cfg(feature = "access-harness")]
#[test]
fn a_seated_schema_failure_keeps_the_counts_its_turns_reported() {
    let err = nika_verb_infer::VerbInferError::SchemaValidation {
        attempts: 2,
        detail: "missing field".to_owned(),
        spend: Box::new(nika_types::cost::SpendOnFailure::new(
            nika_kernel::provider::TokenUsage::new(220, 15),
            None,
            None,
        )),
    };
    let (split, (cost, source, unpriced)) = super::verb_outcome::harness_infer_failure_spend(&err);
    let split = split.expect("the counts ride");
    assert_eq!((split.input, split.output), (220, 15));
    assert_eq!(
        split.seat.as_ref().and_then(|seat| seat.usage_source),
        Some(nika_kernel::ai::harness::AdapterReport::PromptResult.as_str())
    );
    assert_eq!((cost, source), (None, None));
    assert_eq!(
        unpriced,
        Some(nika_types::cost::UnpricedReason::SubscriptionQuota)
    );
    let refused = nika_verb_infer::VerbInferError::HarnessAccess {
        detail: "not infer-grade".to_owned(),
    };
    let (split, spend) = super::verb_outcome::harness_infer_failure_spend(&refused);
    assert!(split.is_none());
    assert_eq!(spend, (None, None, None));
}

/// #2474 · a seat `infer:` records the counts its adapter reported in the prompt result (the
/// task's turns summed), with where they came from; still no price, the subscription absorbs it.
#[cfg(feature = "access-harness")]
#[test]
fn seated_infer_records_the_counts_its_adapter_reported() {
    let mut usage = nika_kernel::provider::TokenUsage::new(27_405, 6);
    usage.cache_read_tokens = Some(11_392);
    usage.reasoning_tokens = Some(0);
    usage.total_tokens = Some(27_411);
    let dispatched = super::verb_outcome::harness_infer_success(
        "codex",
        nika_verb_infer::HarnessInferOutput::new(
            serde_json::Value::String("PONG".to_owned()),
            "openai/gpt-6.3-astra",
        )
        .with_usage(Some(usage)),
        None,
    );
    let Ok(ok) = dispatched.result else {
        panic!("the synthetic seated inference must succeed");
    };
    assert_eq!(ok.tokens, Some(27_411));
    let split = ok.usage.expect("the counts ride");
    assert_eq!((split.input, split.output), (27_405, 6));
    assert_eq!(split.cache_read, Some(11_392));
    assert_eq!(
        split.seat.as_ref().and_then(|seat| seat.usage_source),
        Some("adapter_prompt_result")
    );
    assert_eq!(ok.cost_usd, None, "the subscription absorbs the spend");
    assert_eq!(
        ok.cost_unpriced,
        Some(nika_types::cost::UnpricedReason::SubscriptionQuota)
    );
}

/// #1025 — the exec jail derives `permits.fs` through `spec_of`: a
/// portable `~/` grant must land as this operator's absolute path, not
/// as the literal `~` the launcher refuses, and not as another tree.
#[test]
fn a_tilde_fs_grant_expands_to_the_operator_home_on_the_jail() {
    use nika_schema::types::{FsPermits, Permits};

    let home = "/tmp/nika-op-home";
    let mut permits = Permits::new();
    permits.fs = Some(FsPermits::new(
        vec!["~/.gitconfig".into(), "$HOME/.config/git/**".into()],
        vec![],
    ));
    let spec = nika_exec_runner::sandbox_spec::spec_of_with_home(
        &permits,
        std::path::Path::new("/repo"),
        Some(home),
    )
    .expect("home grants expand to absolute paths");
    assert_eq!(
        spec.fs_read,
        vec![
            format!("{home}/.gitconfig"),
            format!("{home}/.config/git/**"),
        ]
    );
    let mut jail = Permits::new();
    jail.fs = Some(FsPermits::new(spec.fs_read, vec![]));
    assert!(jail.jail_admits_read(&format!("{home}/.gitconfig")));
    assert!(!jail.jail_admits_read("/tmp/evil/.gitconfig"));
    assert!(!jail.jail_admits_read("/etc/passwd"));
}

/// #1025 — the production launcher receives unresolved portable home
/// grants as non-absolute paths and refuses before spawn. Both missing
/// and non-absolute homes cover the three spellings and their exact tokens.
#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn unresolved_home_grants_fail_closed_at_the_production_launcher() {
    use nika_kernel::command_sandbox::{CommandSandbox, CommandSandboxError};
    use nika_kernel::process::ShellCommand;
    use nika_schema::types::{FsPermits, Permits};

    #[cfg(target_os = "linux")]
    let sandbox = nika_sandbox_landlock::LandlockSandbox::new();
    #[cfg(target_os = "macos")]
    let sandbox = nika_sandbox_seatbelt::SeatbeltSandbox::new();

    let grants = [
        "~",
        "~/.gitconfig",
        "$HOME",
        "$HOME/.gitconfig",
        "${HOME}",
        "${HOME}/.config/git/**",
    ];
    for home in [None, Some("relative/home")] {
        for grant in grants {
            let mut permits = Permits::new();
            permits.fs = Some(FsPermits::new(vec![grant.to_owned()], vec![]));
            let spec = nika_exec_runner::sandbox_spec::spec_of_with_home(
                &permits,
                std::path::Path::new("/repo"),
                home,
            )
            .expect("an unresolved home reaches the launcher's refusal");
            assert_eq!(spec.fs_read, vec![grant], "home = {home:?}");
            assert!(!spec.fs_read[0].starts_with('/'));

            let refusal = sandbox
                .confine(&spec, ShellCommand::new("/usr/bin/true"))
                .expect_err("an unresolved home grant must refuse before spawn");
            assert!(
                matches!(
                    refusal,
                    CommandSandboxError::Profile { .. } | CommandSandboxError::Unavailable { .. }
                ),
                "home = {home:?}, grant = {grant:?}: {refusal:?}"
            );
        }
    }
}

/// Spec 02 §Project files: the dispatch of an `infer:` or `agent:` refuses a field kept in a
/// project file no compose step read, before any render or send; a composed one passes.
#[test]
fn an_unread_project_file_never_reaches_a_provider() {
    use nika_schema::raw::{ProjectFileRef, RawAction, RawAgentAction, RawInferAction};
    let text = || nika_schema::Spanned::new(String::new(), nika_schema::Span::default());
    let path = nika_schema::Spanned::new("prompts/a.md".to_owned(), nika_schema::Span::default());
    let mut infer = RawInferAction::new(text());
    infer.system_file = Some(ProjectFileRef::new(path.clone()));
    let refused =
        super::Dispatched::unread_file(&RawAction::Infer(Box::new(infer.clone()))).expect("infer");
    let Err(failed) = &refused.result else {
        panic!("refused before any send");
    };
    assert_eq!(failed.record.code, "NIKA-FILE-002");
    assert!(!failed.record.transient);
    assert!(failed.record.message.contains("prompts/a.md"));
    let mut agent = RawAgentAction::new(text());
    agent.schema_file = Some(ProjectFileRef::new(path));
    assert!(super::Dispatched::unread_file(&RawAction::Agent(Box::new(agent))).is_some());
    if let Some(file) = infer.system_file.as_mut() {
        file.composed = true;
    }
    assert!(super::Dispatched::unread_file(&RawAction::Infer(Box::new(infer))).is_none());
}
