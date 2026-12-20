// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The SUCCESS arms of the two model verbs — one verb output folded
//! into one [`Dispatched`] (value · tokens · spend · the admitted lane).
//! Split from `dispatch.rs` at the 100-line fn cap (One Door · wave 1
//! threaded the lane through both arms); the bodies moved verbatim.

use nika_error::traits::NikaErrorCode;
use nika_kernel::ai::harness::{HarnessError, ModelProvenance, TurnFailureCategory};
use nika_types::access::{AccessPlan, AccessRefused};
use nika_types::cost::UnpricedReason;
use nika_verb_agent::{AgentEvent, AgentOutput, AgentValue};
#[cfg(feature = "access-harness")]
use nika_verb_infer::HarnessInferOutput;
use nika_verb_infer::{InferOutput, InferValue};
use serde_json::Value;

use super::{Dispatched, FailedDispatch, failed_usage_split, price_failed_spend, spend_for_model};
use crate::errors::RuntimeError;
use crate::record::TaskErrorRecord;
use crate::usage::UsageSplit;

/// A one-shot `infer:` that answered — the resolved model prices the
/// usage through the SAME resolver as the check-time floor.
pub(super) fn infer_success(out: InferOutput, access: Option<AccessPlan>) -> Dispatched {
    let note = format!("infer · {}", out.model_resolved);
    let value = match out.output {
        InferValue::Text(text) => Value::String(text),
        // Structured output IS a JSON value (spec 04 typed dataflow —
        // downstream templates render it canonically · for_each can
        // fan over arrays).
        InferValue::Structured(value) => value,
        // #[non_exhaustive] · a future value form fails loudly.
        other => {
            return Dispatched::unwired(
                &note,
                format!("infer value form not wired yet: {other:?}"),
            );
        }
    };
    let tokens = Some(i64::try_from(out.usage.output_tokens).unwrap_or(i64::MAX));
    // #651 · the empty-answer footgun (OBS-E) now settles FAILED at the
    // verb (NIKA-INFER-004) — a blank answer with token spend never
    // reaches this success arm, so the non-fatal warning lane is
    // retired here.
    let warning = None;
    // Each dispatch carries its own qualified estimate and provenance.
    // A requested model or aggregate usage never selects a billing route.
    let (cost_usd, cost_unpriced) = if out.transport.inference_calls.is_empty() {
        spend_for_model(&out.model_resolved, &out.usage)
    } else {
        super::spend::spend_for_calls(&out.transport.inference_calls)
    };
    let cost_source = Some(out.model_resolved.clone());
    // the split that PRICED the call rides the frame beside the
    // number, with the responder's own identity (`gen_ai.response.model`
    // / `.id` — captured at the wire since ADR-112's precondition was
    // met, dropped at this seam until now) and the TRANSPORT's account
    // of the call (the round-trips sent, reported by the verb since the
    // product-convergence war room and dropped at this seam until then).
    let split = UsageSplit::of(&out.usage)
        .served_by(
            out.response.gen_ai.response_model.clone(),
            out.response.gen_ai.response_id.clone(),
        )
        .transported(&out.transport)
        .carried();
    Dispatched::ok_metered(
        note,
        value,
        tokens,
        warning,
        cost_usd,
        cost_source,
        cost_unpriced,
    )
    .with_usage(split)
    .with_access(access.map(|lane| lane.with_selection(out.selection)))
}

/// A model step its case file answered (`nika test` · `samples.rs`): the sample is the value,
/// as the verb's own success carries it. No provider was called and no lane was ridden, so the
/// step carries no usage, no spend, no served model and no access. An `agent:` sample is the
/// loop's final result alone: no turn was played and no tool ran.
pub(super) fn sample_success(verb: &str, value: Value) -> Dispatched {
    Dispatched::ok(format!("{verb} · sample"), value, None)
}

/// The refusal of the lane a task's model rides, judged when the task runs (a model rendered
/// at dispatch). The pin judge's own number is the task's code, with one exception: a seat
/// that cannot run the task here (`NIKA-1803`) is a seat failure, so the task fails the spec's
/// `NIKA-INFER-001`, as a seat failing at the call does. The number stays its diagnostic, in the
/// record's `details.access` beside the class `unavailable` under a declared access.
pub(super) fn lane_refusal(note: &str, err: &RuntimeError, declared: bool) -> Dispatched {
    if !matches!(err, RuntimeError::AccessUnavailable { .. }) {
        return Dispatched::comp_refusal(note, &err.nika_code().to_string(), err.to_string());
    }
    let access =
        serde_json::json!({"class": "unavailable", "diagnostic": err.nika_code().to_string()});
    let details = declared.then(|| serde_json::json!({ "access": access }));
    Dispatched {
        note: note.to_owned(),
        result: Err(FailedDispatch::unspent(TaskErrorRecord::detailed(
            "NIKA-INFER-001",
            err.wire_message(),
            false,
            details,
        ))),
    }
}

/// A chosen seat that failed at the call — the typed refusal the
/// terminal frame carries (`access_refused`): the seat, its OWN witness
/// (the error's words · the seat's refusal text rides them), the next
/// READY path the admission recorded and the one flag that pins it.
/// The run fails as it always did; nothing falls through onto a metered
/// path the author did not choose — the frame says what to pin, and the
/// class of the failure when its typed harness error names one.
pub(super) fn seat_refused(
    seat_id: &str,
    err: &dyn NikaErrorCode,
    access: Option<&AccessPlan>,
) -> AccessRefused {
    let mut refused = AccessRefused::from_plan(seat_id, err.to_string(), access);
    refused.class = harness_failure(err).map(|failure| failure.class().to_owned());
    refused
}

/// The typed harness failure behind an error: the one a verb wraps when a
/// declared seat failed its task (`agent:` and `infer:` alike), or the
/// harness failure itself. Every other error holds none.
fn harness_failure(err: &dyn NikaErrorCode) -> Option<&HarnessError> {
    let any = err.as_any();
    if let Some(nika_verb_agent::VerbAgentError::Harness { source, .. }) = any.downcast_ref() {
        return Some(source);
    }
    if let Some(nika_verb_infer::VerbInferError::Harness { source }) = any.downcast_ref() {
        return Some(source);
    }
    any.downcast_ref()
}

/// `access_refused` only when the error is a proven seat/access
/// refusal (NIKA-1800..1805, an infer harness-access miss, or a
/// harness error wrapped as agent inference). A tool, max-turns, or
/// schema failure after a seat already ran is not a pin: teaching
/// `--access api` there would lie. Nor is a turn the seat served and
/// reported as failed (a limit it reached, a rejected request, a service
/// failure): the access was open and the prompt was sent.
pub(super) fn proven_seat_refusal(
    seat_id: &str,
    err: &dyn NikaErrorCode,
    access: Option<&AccessPlan>,
) -> Option<AccessRefused> {
    is_proven_access_refusal(err).then(|| seat_refused(seat_id, err, access))
}

fn is_proven_access_refusal(err: &dyn NikaErrorCode) -> bool {
    // A failed turn reads under a refusal's diagnostic number, so its own class decides
    // first: only the adapter's `access` category says the access itself was denied.
    if let Some(HarnessError::TurnFailed { category, .. }) = harness_failure(err) {
        return *category == TurnFailureCategory::Access;
    }
    let code = err.nika_code();
    if code.category == nika_error::codes::Category::Access {
        return (1800..=1805).contains(&code.num);
    }
    if let Some(infer) = err
        .as_any()
        .downcast_ref::<nika_verb_infer::VerbInferError>()
    {
        return matches!(infer, nika_verb_infer::VerbInferError::HarnessAccess { .. });
    }
    // The agent bridge currently erases HarnessError into ProviderError::Other.
    // A provider's text can imitate that spelling; it is not typed evidence.
    false
}

/// A one-shot `infer:` served by the operator's subscription seat: the
/// subscription absorbs the spend — named (`SubscriptionQuota`), never
/// a fabricated $0.
#[cfg(feature = "access-harness")]
pub(super) fn harness_infer_success(
    seat_id: &str,
    out: HarnessInferOutput,
    access: Option<AccessPlan>,
) -> Dispatched {
    // The harness's own report of its model, never a response attestation.
    let reported = out
        .observed_model
        .as_deref()
        .map_or_else(String::new, |model| format!(" · harness reported {model}"));
    // The counts the seat reported for the task's turns (#2474), split as an agent task's are:
    // its frame names where they came from, or that it reported none.
    let tokens = (out.usage.as_ref()).map(|usage| {
        let sum = usage.input_tokens.saturating_add(usage.output_tokens);
        i64::try_from(sum).unwrap_or(i64::MAX)
    });
    let mut split = out.usage.as_ref().map_or_else(
        crate::usage::UsageSplit::default,
        crate::usage::UsageSplit::of,
    );
    split.seat = Some(crate::usage::SeatFacts {
        usage_source: out
            .usage
            .as_ref()
            .map(|_| nika_kernel::ai::harness::AdapterReport::PromptResult.as_str()),
        ..crate::usage::SeatFacts::default()
    });
    Dispatched::ok_metered(
        format!(
            "infer · seat {seat_id} · requested {}{reported}",
            out.requested_model
        ),
        out.output,
        tokens,
        None,
        None,
        None,
        Some(UnpricedReason::SubscriptionQuota),
    )
    .with_usage(split.carried())
    .with_access(access.map(|lane| lane.with_selection(out.selection).with_adapter(out.adapter)))
}

/// A seated `infer:` task that failed: the counts its error kept of the turns the seat ran (a
/// schema failure keeps every turn's, #2474) ride the frame split as a seated success's are,
/// with where they came from, and the call is the subscription's, named unpriced (never a
/// fabricated $0). A failure that kept none carries no counts and no spend.
#[cfg(feature = "access-harness")]
pub(super) fn harness_infer_failure_spend(
    err: &nika_verb_infer::VerbInferError,
) -> (Option<Box<UsageSplit>>, FailedSpend) {
    let Some(spend) = err.spend() else {
        return (None, (None, None, None));
    };
    let mut split = UsageSplit::of(&spend.usage);
    split.seat = Some(crate::usage::SeatFacts {
        usage_source: Some(nika_kernel::ai::harness::AdapterReport::PromptResult.as_str()),
        ..crate::usage::SeatFacts::default()
    });
    let unpriced = (None, None, Some(UnpricedReason::SubscriptionQuota));
    (split.carried(), unpriced)
}

/// An `agent:` loop that settled — BOTH spend channels ride: the loop's
/// TOOL spend (exact · tool-reported — an agent-driven $0.02 render must
/// never show as $0.00) PLUS the LLM turns priced from the loop's
/// absorbed usage split via the same resolver `infer` uses (the seam
/// closed 2026-07-08). Either alone still rides; an unpriced LLM leg
/// names its reason next to whatever tool spend DID meter.
pub(super) fn agent_success(mut out: AgentOutput, access: Option<AccessPlan>) -> Dispatched {
    let note = format!("agent · {} turns", out.turns);
    let value = match out.output {
        AgentValue::Text(text) => Value::String(text),
        AgentValue::Structured(value) => value,
        // #[non_exhaustive] · a future value form fails loudly.
        other => {
            return Dispatched::unwired(
                &note,
                format!("agent value form not wired yet: {other:?}"),
            );
        }
    };
    let warning = not_offered_warning(&out.tools_not_offered);
    // The completion count, as on `infer:` (#2502); a seat with no counts leaves it unknown.
    let reported = (out.seat.as_ref()).is_none_or(|seat| seat.usage_source.is_some());
    let tokens = reported.then(|| i64::try_from(out.usage.output_tokens).unwrap_or(i64::MAX));
    let (llm_cost, llm_unpriced) = if out.inference_calls.is_empty() {
        match out.model_resolved.as_deref() {
            Some(model) => spend_for_model(model, &out.usage),
            // Harness-built (B7): the subscription absorbs it — named,
            // NEVER a fabricated $0 (the ledger law).
            None => (None, Some(UnpricedReason::SubscriptionQuota)),
        }
    } else {
        super::spend::spend_for_calls(&out.inference_calls)
    };
    let cost_usd = match (llm_cost, out.tools_cost_usd) {
        (None, None) => None,
        (llm, tools) => Some(llm.unwrap_or(0.0) + tools.unwrap_or(0.0)),
    };
    // the loop's ABSORBED split (every turn summed, like the
    // `tokens` it rides beside). No response id: a loop has many.
    // A harness reports its session model, with provenance: never served, never priced.
    let mut split = UsageSplit::of(&out.usage).with_calls(&out.inference_calls);
    split.model_reported = out.model_reported.clone().map(|m| {
        (
            m,
            out.model_reported_source
                .map_or("unspecified", ModelProvenance::as_str),
        )
    });
    // The adapter the seat ran on rides the lane, beside the selection; the rest of its
    // report rides the split.
    let adapter = (out.seat.as_mut()).and_then(|seat| seat.adapter.take());
    split.seat = out.seat.map(seat_facts);
    let split = split.carried();
    // C-D3 · a paid media tool call that billed with no reported spend, and
    // an `mcp:` call that reads local or unpriced (spec 02 §The cost of an MCP
    // call), is outside `cost_usd`: counted per call by the ledger, and one
    // reason is named on the frame, the first a USD cap meters whatever the
    // order of the calls ([`UnpricedReason::named`]).
    let unpriced = UnpricedReason::named(
        llm_unpriced
            .into_iter()
            .chain(out.tools_unpriced.iter().copied()),
    );
    let mut dispatched = Dispatched::ok_metered(
        note,
        value,
        tokens,
        warning,
        cost_usd,
        out.model_resolved.clone(),
        unpriced,
    )
    .with_usage(split)
    .with_access(access.map(|lane| lane.with_selection(out.selection).with_adapter(adapter)));
    if let Ok(ok) = &mut dispatched.result {
        ok.unpriced_inner_calls = u32::try_from(out.tools_unpriced.len()).unwrap_or(u32::MAX);
    }
    dispatched
}

/// The task's own warning for the `mcp:` tools its loop offered to no model (spec 02 §MCP
/// approval and pins): one clause per tool, joined; `None` when none was left out. It is the
/// task's diagnostic, never a message any model reads.
fn not_offered_warning(tools: &[String]) -> Option<String> {
    let clauses: Vec<String> = (tools.iter())
        .map(|tool| {
            format!("tool `{tool}` offered to no model: its name is outside the MCP tool-name set")
        })
        .collect();
    (!clauses.is_empty()).then(|| clauses.join(" · "))
}

/// The spend of a failed dispatch: its known USD, the model that priced it, why part of it is
/// unpriced.
type FailedSpend = (Option<f64>, Option<String>, Option<UnpricedReason>);

/// A failed `agent:` dispatch's usage split and spend: a seat task that failed after a prompt
/// went out was asked ([`seat_failure`], from the attempt's buffered events from `start` on);
/// any other failure carries what the verb's error priced.
pub(super) fn agent_failure_spend(
    err: &nika_verb_agent::VerbAgentError,
    buffer: &crate::agent_events::BufferingObserver,
    start: usize,
) -> (Option<Box<UsageSplit>>, FailedSpend) {
    match buffer.failed_seat_turn(start) {
        Some(turn) => seat_failure(turn),
        None => (
            failed_usage_split(err.spend()),
            price_failed_spend(err.spend()),
        ),
    }
}

/// A seat task that failed after a prompt went out: the seat was asked and its cost is unknown,
/// so the call is the subscription's, named unpriced as [`agent_success`] names it (never a
/// fabricated $0), with the counts, their source, the seat's report and the model its adapter
/// reported. Counts it did not report stay unknown, never a counted zero.
fn seat_failure(turn: AgentEvent) -> (Option<Box<UsageSplit>>, FailedSpend) {
    let unpriced = (None, None, Some(UnpricedReason::SubscriptionQuota));
    let AgentEvent::HarnessTurnFailed {
        usage,
        seat,
        model_reported,
        model_reported_source,
    } = turn
    else {
        return (None, unpriced);
    };
    let mut split = UsageSplit::of(&usage.unwrap_or_default());
    split.model_reported = model_reported.map(|m| {
        (
            m,
            model_reported_source.map_or("unspecified", ModelProvenance::as_str),
        )
    });
    split.seat = Some(seat_facts(*seat));
    (split.carried(), unpriced)
}

/// A seat's report as the terminal frame carries it (`crate::usage::SeatFacts`).
fn seat_facts(seat: nika_verb_agent::SeatReport) -> crate::usage::SeatFacts {
    crate::usage::SeatFacts {
        stop_reason: seat.stop_reason,
        usage_source: seat.usage_source,
        token_ceiling: seat.token_ceiling,
        context: seat.context.map(|context| (context.used, context.size)),
        cost_estimate: seat.cost_estimate.map(|cost| cost.to_json().to_string()),
        transcript: seat.transcript,
        notices: seat.notices,
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::panic)]
mod proven_refusal_tests {
    use nika_kernel::ai::harness::{HarnessError, TurnFailureCategory};
    use nika_kernel::ai::provider::ProviderError;
    use nika_types::blame::BlamePolarity;
    use nika_types::cost::SpendOnFailure;
    use nika_verb_agent::VerbAgentError;
    use nika_verb_infer::VerbInferError;

    use super::{is_proven_access_refusal, proven_seat_refusal};

    #[test]
    fn infer_harness_access_is_a_typed_refusal() {
        let err = VerbInferError::HarnessAccess {
            detail: "not infer-grade".to_owned(),
        };
        let refused = proven_seat_refusal("gemini-cli", &err, None).expect("seat refusal");
        assert_eq!(refused.seat, "gemini-cli");
        assert!(refused.witness.contains("not infer-grade"), "{refused:?}");
    }

    #[test]
    fn infer_schema_after_the_seat_is_not_a_pin() {
        let err = VerbInferError::SchemaValidation {
            attempts: 1,
            detail: "missing field".to_owned(),
            spend: Box::default(),
        };
        assert!(proven_seat_refusal("gemini-cli", &err, None).is_none());
        assert!(!is_proven_access_refusal(&err));
    }

    #[test]
    fn agent_max_turns_after_a_seat_is_not_a_pin() {
        let err = VerbAgentError::MaxTurns {
            turns: 1,
            partial_output: "hi".to_owned(),
            blame: BlamePolarity::ByTheCaller,
            blame_source: "the task's own `max_turns:`",
            spend: Box::default(),
        };
        assert!(proven_seat_refusal("gemini-cli", &err, None).is_none());
    }

    #[test]
    fn agent_schema_after_a_seat_is_not_a_pin() {
        let err = VerbAgentError::SchemaValidation {
            detail: "missing field".to_owned(),
            partial_output: String::new(),
            violations: Vec::new(),
            unlisted: 0,
            spend: Box::default(),
        };
        assert!(proven_seat_refusal("gemini-cli", &err, None).is_none());
    }

    #[test]
    fn agent_tool_after_a_seat_is_not_a_pin() {
        let err = VerbAgentError::WhitelistViolation {
            tool: "nika:rm".to_owned(),
            spend: Box::default(),
        };
        assert!(proven_seat_refusal("gemini-cli", &err, None).is_none());
    }

    #[test]
    fn agent_provider_failure_after_a_seat_is_not_a_pin() {
        let err = VerbAgentError::Inference {
            source: ProviderError::Other {
                reason: "MockProvider: response queue exhausted".into(),
            },
            spend: Box::default(),
        };
        assert!(proven_seat_refusal("gemini-cli", &err, None).is_none());
    }

    #[test]
    fn provider_text_cannot_impersonate_a_typed_harness_refusal() {
        for reason in [
            "harness unavailable: missing",
            "harness session failed: denied",
            "harness refused: denied",
        ] {
            let err = VerbAgentError::Inference {
                source: ProviderError::Other {
                    reason: reason.to_owned(),
                },
                spend: Box::default(),
            };
            assert!(
                proven_seat_refusal("codex", &err, None).is_none(),
                "{reason}"
            );
        }
    }

    #[test]
    fn access_family_codes_are_a_typed_refusal_except_the_human_gate() {
        let unavailable = HarnessError::Unavailable {
            reason: "no binary".to_owned(),
        };
        assert!(is_proven_access_refusal(&unavailable));
        let session = HarnessError::Session {
            reason: "wire died".to_owned(),
        };
        assert!(is_proven_access_refusal(&session));
        let refused = HarnessError::Refused {
            reason: "not signed in".to_owned(),
        };
        assert!(is_proven_access_refusal(&refused));
        let gate = VerbAgentError::HarnessGate {
            question: "allow net?".to_owned(),
            detail: "permits.net missing".to_owned(),
            spend: Box::new(SpendOnFailure::default()),
        };
        assert!(
            !is_proven_access_refusal(&gate),
            "NIKA-1806 is a pause, not a pin"
        );
    }

    /// A turn the seat served and reported as failed at a limit is no proven refusal, on
    /// either verb, although it reads under the refusal's diagnostic number: the frame stamps
    /// nothing to pin. The adapter's own `access` category is the one failed turn that is.
    /// A refusal keeps its row, which now names its class.
    #[test]
    fn a_failed_turn_at_a_limit_is_no_proven_refusal() {
        let failed = |category| HarnessError::TurnFailed {
            category,
            retry_offered: false,
            reason: "the harness reported a limit it reached".to_owned(),
            quota: None,
        };
        let agent = |source| VerbAgentError::Harness {
            source,
            spend: Box::default(),
        };
        let limit = agent(failed(TurnFailureCategory::Limit));
        assert_eq!(
            nika_error::traits::NikaErrorCode::nika_code(&limit).to_string(),
            "NIKA-1805"
        );
        assert_eq!(proven_seat_refusal("claude-code", &limit, None), None);
        let infer = VerbInferError::Harness {
            source: failed(TurnFailureCategory::Limit),
        };
        assert_eq!(proven_seat_refusal("claude-code", &infer, None), None);
        for category in [
            TurnFailureCategory::Request,
            TurnFailureCategory::Service,
            TurnFailureCategory::Unknown,
        ] {
            assert!(
                !is_proven_access_refusal(&agent(failed(category))),
                "{category:?}"
            );
        }
        let denied = proven_seat_refusal(
            "claude-code",
            &agent(failed(TurnFailureCategory::Access)),
            None,
        )
        .expect("the adapter says the access was denied");
        assert_eq!(denied.class.as_deref(), Some("turn_failed"));
        let refused = agent(HarnessError::Refused {
            reason: "not signed in".to_owned(),
        });
        let row = proven_seat_refusal("claude-code", &refused, None).expect("a refusal");
        assert_eq!(row.class.as_deref(), Some("refused"));
        assert!(row.witness.contains("not signed in"), "{row:?}");
        let session = VerbInferError::Harness {
            source: HarnessError::Session {
                reason: "wire died".to_owned(),
            },
        };
        let row = proven_seat_refusal("codex", &session, None).expect("a session death");
        assert_eq!(row.class.as_deref(), Some("session"));
        // An infer harness-access miss carries no typed harness class.
        let miss = VerbInferError::HarnessAccess {
            detail: "not infer-grade".to_owned(),
        };
        let row = proven_seat_refusal("gemini-cli", &miss, None).expect("a miss");
        assert_eq!(row.class, None);
    }
}

#[cfg(test)]
#[allow(clippy::panic)]
mod not_offered_tests {
    use nika_verb_agent::{AgentOutput, AgentValue};

    /// Each `mcp:` tool the loop offered to no model adds one clause to the task's own warning,
    /// in the exact words a reader sees, joined in the order the loop left them out.
    #[test]
    fn each_tool_offered_to_no_model_adds_one_clause_to_the_task_warning() {
        let out = AgentOutput::new(
            AgentValue::Text("done".into()),
            nika_kernel::runtime::agent::AgentStopReason::Completed,
            1,
            0,
        )
        .with_tools_not_offered(vec!["mcp:files/café".to_owned()]);
        let Ok(ok) = super::agent_success(out, None).result else {
            panic!("success");
        };
        assert_eq!(
            ok.warning.as_deref(),
            Some(
                "tool `mcp:files/café` offered to no model: its name is outside the MCP tool-name \
                 set"
            )
        );
        let two = AgentOutput::new(
            AgentValue::Text("done".into()),
            nika_kernel::runtime::agent::AgentStopReason::Completed,
            1,
            0,
        )
        .with_tools_not_offered(vec!["mcp:a/x~1".to_owned(), "mcp:b/y z".to_owned()]);
        let Ok(ok) = super::agent_success(two, None).result else {
            panic!("success");
        };
        assert_eq!(
            ok.warning.as_deref(),
            Some(
                "tool `mcp:a/x~1` offered to no model: its name is outside the MCP tool-name set \
                 · tool `mcp:b/y z` offered to no model: its name is outside the MCP tool-name set"
            )
        );
        let none = AgentOutput::new(
            AgentValue::Text("done".into()),
            nika_kernel::runtime::agent::AgentStopReason::Completed,
            1,
            0,
        );
        let Ok(ok) = super::agent_success(none, None).result else {
            panic!("success");
        };
        assert_eq!(ok.warning, None);
    }
}

#[cfg(test)]
#[allow(clippy::panic)]
mod tokens_tests {
    use nika_verb_agent::{AgentOutput, AgentValue};

    /// #2502 · an API loop's `tokens` is its completion count, summed over its round-trips as
    /// on an `infer:` frame, never the budget weight its `max_tokens_total` is judged on.
    #[test]
    fn an_agent_loop_counts_its_completion_as_its_tokens() {
        let mut usage = nika_kernel::provider::TokenUsage::new(5_015, 9);
        usage.cache_read_tokens = Some(4_992);
        let out = AgentOutput::new(
            AgentValue::Text("done".into()),
            nika_kernel::runtime::agent::AgentStopReason::Completed,
            2,
            32,
        )
        .with_spend_identity(usage, "mock/echo".into());
        let Ok(ok) = super::agent_success(out, None).result else {
            panic!("success");
        };
        assert_eq!(ok.tokens, Some(9));
        let Some(split) = ok.usage.as_deref() else {
            panic!("the split rides beside the count");
        };
        assert_eq!((split.input, split.output), (5_015, 9));
    }
}
