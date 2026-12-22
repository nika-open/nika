// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! An `infer:` on a seat's direct one-shot (no declared `run.access.protocol: acp`): the
//! seat's command carries the prompt, system, model and a `schema:`, never an image, so a
//! `vision:` input is refused before the seat is spawned (NIKA-432) instead of answered
//! without the images it names.
//!
//! Every input here also asks a reasoning effort, which a direct one-shot refuses before it
//! spawns anything: were the vision refusal ever lost, the seat would still refuse before a
//! process starts, so these tests never reach a real CLI on the machine that runs them.

use nika_error::traits::NikaErrorCode;
use nika_providers::ProvidersConfig;
use nika_types::access::{AccessRequirement, ServiceTier};

use super::*;

fn verb() -> InferVerb {
    let registry = Arc::new(ProviderRegistry::without_http(ProvidersConfig::default()));
    InferVerb::new(registry, "openai/gpt-5.5")
}

/// A direct-route input (no protocol declared) carrying the effort guard above.
fn ask(vision: Vec<VisionPart>) -> InferInput {
    let guard = AccessRequirement::new().with_effort(Some("high".to_owned()));
    let mut input = InferInput::new("describe the logo").with_requirement(Some(&guard));
    input.vision = vision;
    input
}

fn png() -> VisionPart {
    VisionPart::loaded("./in/logo.png", b"\x89PNG\r\n\x1a\nIHDR-bytes".to_vec())
}

/// Every direct one-shot refuses the image before its seat is spawned, and names the route
/// that carries it: the ACP one-shot where the seat has one that reads images, else an API.
#[tokio::test]
async fn a_vision_file_on_a_direct_seat_is_refused_before_the_seat_is_spawned() {
    for (seat, route) in [
        ("codex", "`run.access: { via: codex, protocol: acp }`"),
        (
            "claude-code",
            "`run.access: { via: claude-code, protocol: acp }`",
        ),
        ("grok-build", "run the task on an API route"),
        ("copilot", "run the task on an API route"),
    ] {
        let err = verb()
            .run_on_harness(seat, ask(vec![png()]))
            .await
            .expect_err("never answered without its image");
        match &err {
            VerbInferError::InvalidParam { param, detail } => {
                assert_eq!(*param, "vision", "{seat}");
                assert!(
                    detail.contains(&format!(
                        "`{seat}` serves this `infer:` through its direct one-shot"
                    )) && detail.contains("never an image")
                        && detail.contains(route)
                        && detail.ends_with("(nothing was sent)"),
                    "{seat}: {detail}"
                );
            }
            other => panic!("{seat}: expected the vision refusal, got {other:?}"),
        }
        assert_eq!(err.nika_code().to_string(), "NIKA-432", "{seat}");
        assert!(
            !err.is_transient(),
            "{seat}: a retry meets the same command"
        );
    }
}

/// A `vision:` URL rides no direct command either: the same refusal, never a dropped URL. The
/// ACP one-shot refuses a URL too, so the API route leads and the ACP route is named with it.
#[tokio::test]
async fn a_vision_url_on_a_direct_seat_is_refused_too() {
    let err = verb()
        .run_on_harness(
            "codex",
            ask(vec![VisionPart::url("https://example.com/logo.png")]),
        )
        .await
        .expect_err("a URL is not sent either");
    assert!(
        matches!(&err, VerbInferError::InvalidParam { param: "vision", detail }
        if detail.contains("never an image")
            && detail.contains(
                ": run the task on an API route or drop `vision:` — `run.access: { via: \
                 codex, protocol: acp }` carries `vision:` files, not a `vision:` URL \
                 (nothing was sent)"
            )),
        "{err:?}"
    );
}

/// The ACP route is offered as the fix only when its session would carry the whole task: a
/// task that also sets what that session refuses (here `max_tokens`, `temperature` and a
/// `thinking` budget) is told to take an API route first, with the ACP route's refusals named,
/// so following the remedy never meets a second refusal.
#[tokio::test]
async fn the_acp_route_is_offered_only_when_its_session_carries_the_whole_task() {
    let mut input = ask(vec![png()]);
    input.max_tokens = Some(256);
    let err = verb()
        .run_on_harness("codex", input)
        .await
        .expect_err("never answered without its image");
    assert!(
        matches!(&err, VerbInferError::InvalidParam { param: "vision", detail }
        if detail.ends_with(
            ": run the task on an API route or drop `vision:` — `run.access: { via: codex, \
             protocol: acp }` carries `vision:` files, not `max_tokens` (nothing was sent)"
        )),
        "{err:?}"
    );
    let mut input = ask(vec![png()]);
    input.temperature = Some(0.2);
    input.thinking_budget = Some(1024);
    let err = verb()
        .run_on_harness("claude-code", input)
        .await
        .expect_err("never answered without its image");
    assert!(
        matches!(&err, VerbInferError::InvalidParam { param: "vision", detail }
            if detail.contains(
                "`run.access: { via: claude-code, protocol: acp }` carries `vision:` files, not \
                 `temperature` · `thinking`"
            ) && !detail.contains("declare `run.access")),
        "{err:?}"
    );
}

/// A seat's direct command says what it carries: the schema-grade ones carry a `schema:`,
/// `copilot` (text-grade) does not. Its `vision:` refusal comes before its schema grade, the
/// order `nika check` judges them in, so a task with both reads NIKA-432 on both doors rather
/// than NIKA-432 at check and the schema-grade refusal at run.
#[tokio::test]
async fn a_text_grade_seat_names_what_its_command_carries_and_refuses_vision_first() {
    let schema = serde_json::json!({ "type": "object" });
    let mut input = ask(vec![png()]);
    input.schema = Some(schema.clone());
    let err = verb()
        .run_on_harness("copilot", input)
        .await
        .expect_err("never answered without its image");
    match &err {
        VerbInferError::InvalidParam { param, detail } => {
            assert_eq!(*param, "vision");
            assert!(
                detail
                    .contains("whose command carries the prompt, system and model, never an image")
                    && !detail.contains("schema:"),
                "{detail}"
            );
        }
        other => panic!("expected the vision refusal first, got {other:?}"),
    }
    assert_eq!(err.nika_code().to_string(), "NIKA-432");
    for seat in ["codex", "claude-code", "grok-build"] {
        let mut input = ask(vec![png()]);
        input.schema = Some(schema.clone());
        let err = verb()
            .run_on_harness(seat, input)
            .await
            .expect_err("never answered without its image");
        assert!(
            matches!(&err, VerbInferError::InvalidParam { param: "vision", detail }
            if detail.contains(
                "whose command carries the prompt, system, model and a `schema:`, never an \
                 image"
            )),
            "{seat}: {err:?}"
        );
    }
    // Without `vision:` the text-grade seat still meets its schema grade, unchanged.
    let mut input = ask(Vec::new());
    input.schema = Some(schema);
    let err = verb()
        .run_on_harness("copilot", input)
        .await
        .expect_err("copilot has no schema grade");
    assert!(
        matches!(&err, VerbInferError::HarnessAccess { detail }
            if detail.contains("not infer-grade for json_schema")),
        "{err:?}"
    );
}

/// A declared service tier never rides a direct one-shot, which binds no speed control: it
/// is refused before the seat is spawned. The requirement keeps the effort guard, so a lost
/// tier refusal would still stop before a process starts.
#[tokio::test]
async fn a_declared_service_tier_is_refused_before_the_direct_seat_is_spawned() {
    let guard = AccessRequirement::new()
        .with_effort(Some("high".to_owned()))
        .with_service_tier(Some(ServiceTier::Fast));
    let err = verb()
        .run_on_harness(
            "codex",
            InferInput::new("describe the logo").with_requirement(Some(&guard)),
        )
        .await
        .expect_err("no speed control on a direct one-shot");
    assert!(
        matches!(&err, VerbInferError::InvalidParam { param: "service_tier", detail }
            if detail.contains("run.access.service_tier: fast")
                && detail.contains("the direct `codex` one-shot")
                && detail.contains("nothing was sent")),
        "{err:?}"
    );
}

/// Without `vision:` the direct seat meets its other gates: here the effort guard refuses on a
/// one-shot whose CLI takes no effort flag (`grok -p`; codex, claude-code and copilot carry it,
/// #2372), so the vision refusal never fires on a task that names no image.
#[tokio::test]
async fn without_vision_the_direct_seat_meets_its_other_gates() {
    let err = verb()
        .run_on_harness("grok-build", ask(Vec::new()))
        .await
        .expect_err("the effort guard refuses");
    assert!(
        matches!(&err, VerbInferError::HarnessAccess { detail }
            if detail.contains("`high`")
                && detail.contains("no effort flag")
                && detail.contains("nothing was sent")),
        "{err:?}"
    );
}

/// NIK-385 · a direct seat's attestation that did not answer in time is the transient session
/// class a plain `retry:` replays; a refused attestation stays the final access miss.
#[test]
fn an_unanswered_attestation_is_transient_and_a_refusal_is_not() {
    let unanswered = direct_failure(nika_harness::InferGradeError::Unanswered {
        seat: "claude-code",
        detail: "spawn-time attestation of `claude`: `--version` did not answer in 30s".to_owned(),
    });
    assert_eq!(unanswered.spec_code(), "NIKA-INFER-001");
    assert_eq!(unanswered.nika_code().to_string(), "NIKA-1804");
    assert_eq!(
        VerbInferError::details_of(&unanswered),
        Some(serde_json::json!({"access": {"class": "session", "diagnostic": "NIKA-1804"}}))
    );
    assert!(unanswered.is_transient());
    assert_eq!(
        unanswered.to_string(),
        "infer harness: harness session failed: infer-grade seat `claude-code`: spawn-time \
         attestation of `claude`: `--version` did not answer in 30s"
    );
    let refused = direct_failure(nika_harness::InferGradeError::Refused {
        witness: "seat `claude-code` is not infer-grade for json_schema".to_owned(),
    });
    assert_eq!(refused.spec_code(), "NIKA-INFER-001");
    assert!(!refused.is_transient());
}

/// A refused direct route names the seat's other route after the refusal, and stays the final
/// access miss it was; a failure that is not a refusal of the route names none.
#[test]
fn a_refused_direct_route_names_the_other_one() {
    use nika_harness::InferGradeError;
    let way = || {
        Some(
            "`codex` also serves `infer:` over ACP: write `access: { via: codex, protocol: acp }`"
                .to_owned(),
        )
    };
    let refused = || InferGradeError::Refused {
        witness: "codex-cli 0.175 is not measured; no provider fallback".to_owned(),
    };
    let named = direct_failure(with_way_out(refused(), way()));
    let said = named.to_string();
    assert!(
        said.contains(
            "codex-cli 0.175 is not measured; no provider fallback · `codex` also serves \
             `infer:` over ACP"
        ) && said.contains("write `access: { via: codex, protocol: acp }`"),
        "{said}"
    );
    assert!(!named.is_transient());
    assert_eq!(named.spec_code(), "NIKA-INFER-001");
    let alone = direct_failure(with_way_out(refused(), None)).to_string();
    assert!(alone.ends_with("no provider fallback"), "{alone}");
    let failed = InferGradeError::Execution {
        seat: "codex",
        detail: "codex exited 1".to_owned(),
    };
    let failed = direct_failure(with_way_out(failed, way())).to_string();
    assert!(!failed.contains("over ACP"), "{failed}");
}

/// Asking the seat's programs who they are never takes the time a task was given to answer.
#[test]
fn the_other_route_is_asked_for_a_quarter_of_the_tasks_time_at_most() {
    use std::time::Duration;
    for (timeout, wait) in [
        (None, 10_000),
        (Some(Duration::from_secs(300)), 10_000),
        (Some(Duration::from_secs(8)), 2_000),
        (Some(Duration::from_millis(400)), 100),
    ] {
        assert_eq!(way_out_wait(timeout), Duration::from_millis(wait));
    }
}

/// #2576 · a typed answer the application did not finish in the turns of its call is a turn the
/// seat served: a transient failed turn at its limit, which a plain `retry:` replays, and never
/// a harness access miss.
#[test]
fn a_typed_answer_out_of_turns_is_a_transient_failed_turn() {
    let unfinished = direct_failure(nika_harness::InferGradeError::Unfinished {
        seat: "claude-code",
        detail: "the typed answer did not fit in the 7 turns this call allows".to_owned(),
    });
    assert_eq!(unfinished.spec_code(), "NIKA-INFER-001");
    assert!(unfinished.is_transient());
    assert_eq!(
        VerbInferError::details_of(&unfinished),
        Some(serde_json::json!({"access": {
            "class": "turn_failed",
            "diagnostic": "NIKA-1804",
            "category": "limit",
            "retry_offered": true,
            "limit": "unattributed",
        }}))
    );
    assert_eq!(
        unfinished.to_string(),
        "infer harness: infer-grade seat `claude-code`: the typed answer did not fit in the 7 \
         turns this call allows"
    );
    let failed = direct_failure(nika_harness::InferGradeError::Execution {
        seat: "claude-code",
        detail: "claude exited 1".to_owned(),
    });
    assert!(!failed.is_transient(), "any other failure stays final");
}
