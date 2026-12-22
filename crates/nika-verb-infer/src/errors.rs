// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! `VerbInferError` — the `infer` verb error surface (NIKA-430..436).
//!
//! Constants are registry-owned in `nika_error::codes` (same pattern as
//! the M2 computer-use ranges); the spec-level rows are
//! `NIKA-INFER-001..005` in `nika-spec spec/05-errors.md` — 430 maps to
//! 001 (provider call), 431 maps to 002 (schema validation), 434 maps to
//! 003 (usage unmetered), 435 maps to 004 (empty answer · #651), 436 maps
//! to 005 (answer cut at the output cap).

use nika_error::codes::{self, NikaCode};
use nika_error::traits::NikaErrorCode;
use nika_kernel::ai::harness::{HarnessError, TurnFailureCategory};
use nika_kernel::ai::provider::ProviderError;
use nika_types::cost::SpendOnFailure;

/// Errors from the `infer` verb executor.
#[derive(Debug, thiserror::Error, miette::Diagnostic)]
#[non_exhaustive]
pub enum VerbInferError {
    /// A subscription seat could not prove or execute the infer-grade
    /// one-shot contract. No provider spend is attached: the seat consumes
    /// subscription quota, never an invented token or price meter.
    #[error("harness access failed during `infer`: {detail}")]
    #[diagnostic(code(nika::verb::infer_provider_call))]
    HarnessAccess {
        /// Attestation refusal or adapter execution witness.
        detail: String,
    },

    /// The ACP session of a declared `run.access.protocol: acp` one-shot
    /// failed the task, typed by its own class (unavailable · the session
    /// died · refused: an unoffered model or effort, a read-back that does
    /// not hold, a tool beat · the harness reported a failed turn). The
    /// task's code is the spec's `NIKA-INFER-001`; the class and its
    /// diagnostic number (NIKA-1803 · NIKA-1804 · NIKA-1805) are the
    /// record's `details.access`. The `agent:` twin under the same
    /// declaration speaks the same code and the same details.
    #[error("infer harness: {source}")]
    #[diagnostic(code(nika::access::infer_harness))]
    Harness {
        /// The harness's typed failure.
        #[source]
        source: nika_kernel::ai::harness::HarnessError,
    },

    /// The provider call failed (HTTP error, refusal, rate limit, …).
    #[error("provider call failed during `infer`: {source}")]
    #[diagnostic(code(nika::verb::infer_provider_call))]
    ProviderCall {
        /// The underlying provider error.
        #[source]
        source: ProviderError,
        /// The spend of the round-trips that DID run before this call
        /// failed (a schema-repair loop bills every round-trip; the
        /// failing call itself reports no usage — providers do not
        /// bill errored requests). Boxed: the split would otherwise
        /// dominate the whole error's size (`result_large_err`).
        spend: Box<SpendOnFailure>,
    },

    /// The seat rejected a request that carried the task `schema:`
    /// natively — HTTP 400 or 422 at the door with `response_format` set
    /// (NIKA-430 · wire `NIKA-INFER-001`). Nothing was sampled; a retry
    /// re-asks the identical refusal. The fix is the schema or the seat,
    /// and the message names both.
    #[error(
        "`{model}` rejected the structured request while the task `schema:` travelled as native {wire}: {source} — either the schema (simplify it: drop formats, patterns, minLength; or seat a model the catalog lists with json_mode: schema, `nika catalog --json`) or the account (a provider answers an exhausted credit balance or quota with this same status: check its billing page); the reply was never sampled"
    )]
    #[diagnostic(code(nika::verb::infer_provider_call))]
    SchemaRefused {
        /// The seat that refused (`provider/name`).
        model: String,
        /// How the schema travelled: `json_schema` or `json_object`.
        wire: &'static str,
        /// The refusal, as the provider named it.
        #[source]
        source: Box<ProviderError>,
        /// The spend of the round-trips that DID answer before this one.
        spend: Box<SpendOnFailure>,
    },

    /// The backend omitted the usage block on a PRICED model (NIKA-434 ·
    /// wire `NIKA-INFER-003`) — the ledger would bill this task $0 while
    /// the provider charges real money (the 2026-07-29 audit, run 3 ·
    /// R3-F1 · the agent loop's `NIKA-AGENT-005` sibling). Fail-closed; a
    /// mock/local zero is a TRUE zero (the documented unmetered
    /// carve-out), never an invented number.
    #[error(
        "the provider reported no token usage for priced model `{model}` — the ledger cannot bill this call honestly (fail-closed)"
    )]
    #[diagnostic(code(nika::verb::infer_usage_unmetered))]
    UsageUnmetered {
        /// The priced model whose spend is now invisible.
        model: String,
        /// The spend of the round-trips that DID run before this call.
        spend: Box<SpendOnFailure>,
    },

    /// The provider spent tokens yet the VISIBLE answer is empty
    /// (NIKA-435 · wire `NIKA-INFER-004` · #651 — the OBS-E warn,
    /// promoted): a thinking model under a tight `max_tokens` can spend
    /// the whole budget on its reasoning trace and conclude BLANK — the
    /// run used to settle green over an empty `output`. Fail-closed with
    /// the `max_tokens` / thinking-budget teaching on `detail`; a blank
    /// answer with ZERO tokens of any kind is a plain empty completion
    /// and never reaches this variant.
    #[error("infer produced an empty answer on `{model}` — {detail}")]
    #[diagnostic(code(nika::verb::infer_empty_answer))]
    EmptyAnswer {
        /// The model that answered blank (`provider/name`).
        model: String,
        /// The spend signal that fired + the `max_tokens` /
        /// thinking-budget teaching (the warn's text, carried over
        /// verbatim).
        detail: String,
        /// The spend of the round-trip that answered blank — the tokens
        /// ARE billed whether or not anything visible came back.
        spend: Box<SpendOnFailure>,
    },

    /// The provider stopped at the output cap (`max_tokens`) after a visible answer had
    /// begun (NIKA-436 · wire `NIKA-INFER-005`): the answer is cut, so it is never the task
    /// output and never validated against `schema:` (a repair under the same cap would be
    /// cut again). The text received rides `partial_output` for an `on_error:` recovery; an
    /// empty answer stays [`Self::EmptyAnswer`].
    #[error(
        "infer answer on `{model}` was cut at the output cap (stop reason `{stop_reason}`) — {detail}"
    )]
    #[diagnostic(code(nika::verb::infer_answer_cut))]
    AnswerCut {
        /// The model whose answer was cut (`provider/name`).
        model: String,
        /// Who set the cap and how the output tokens split, with the remedy.
        detail: String,
        /// The visible text received before the cut (spec 05 `partial_output`).
        partial_output: String,
        /// The provider's own word for the stop (`max_tokens` · `length` · `MAX_TOKENS`).
        stop_reason: String,
        /// The spend of the round-trips that ran, the cut one included (billed in full).
        spend: Box<SpendOnFailure>,
    },

    /// The provider interrupted the generation on its side (`StopReason::Interrupted` ·
    /// NIKA-430 · wire `NIKA-INFER-001`, a provider call that failed): the answer is incomplete,
    /// so it is never the task output and carries no `partial_output` (the output cap's
    /// contract). The provider can serve the next call: the author's `retry:` decides.
    #[error(
        "infer answer on `{model}` was interrupted by the provider (stop reason \
         `{stop_reason}`): the answer is incomplete; the task's retry: decides"
    )]
    #[diagnostic(code(nika::verb::infer_answer_interrupted))]
    AnswerInterrupted {
        /// The model whose answer was interrupted (`provider/name`).
        model: String,
        /// The provider's own word for the stop (`insufficient_system_resource` · `aborted` ·
        /// `error` · `pause_turn` · `schema_enforcement_failed`).
        stop_reason: String,
        /// The spend of the round-trips that ran, the interrupted one included.
        spend: Box<SpendOnFailure>,
    },

    /// The output never satisfied the task `schema:` within the retry budget.
    #[error("structured output failed schema validation after {attempts} attempt(s): {detail}")]
    #[diagnostic(code(nika::verb::infer_schema_validation))]
    SchemaValidation {
        /// Total provider round-trips spent (initial call + retries).
        attempts: u32,
        /// The last validation failure, human-readable.
        detail: String,
        /// The spend of those billed round-trips — real money whether
        /// or not the shape converged (the ledger + budget see it).
        spend: Box<SpendOnFailure>,
    },

    /// An `infer` parameter is invalid (empty prompt · temperature out of
    /// 0-2 · an empty or unreadable `vision:` image), or one its seat route
    /// cannot carry (`vision:` on a direct one-shot · over ACP an explicit
    /// sampling, token or thinking control, or a `vision:` URL).
    #[error("invalid `infer` parameter `{param}`: {detail}")]
    #[diagnostic(code(nika::verb::infer_invalid_param))]
    InvalidParam {
        /// Which parameter failed validation.
        param: &'static str,
        /// Why it failed.
        detail: String,
    },

    /// The classification cannot be asked as written (NIKA-438 · wire `NIKA-INFER-008` · spec
    /// 02 §Classification): a decision model without `classify:` or beside `temperature:`,
    /// `thinking:` or `vision:`, or options that break the options law once rendered. Refused
    /// before any provider call; no retry changes it.
    #[error("the classification cannot be asked on `{model}`: {detail}")]
    #[diagnostic(code(nika::verb::infer_classify_refused))]
    ClassifyRefused {
        /// The model the task asks (`provider/name`).
        model: String,
        /// What breaks the law, and the repair.
        detail: String,
    },

    /// The validated classification fell short of its floor (NIKA-437 · wire
    /// `NIKA-INFER-007` · spec 02 §The confidence floor): its confidence is below
    /// `classify.min_confidence`, or the model reported none. The answer rides the error's
    /// `details.classification`, never the task output.
    #[error(
        "the classification on `{model}` fell short of its floor: confidence {confidence} under \
         min_confidence {min_confidence} — take it over through on_error: (on_codes: \
         [NIKA-INFER-007]) or a task on the failure edge"
    )]
    #[diagnostic(code(nika::verb::infer_classify_floor))]
    BelowFloor {
        /// The model that answered (`provider/name`).
        model: String,
        /// The answer's confidence, `none reported` when the model reported none.
        confidence: String,
        /// The task's floor.
        min_confidence: f64,
        /// The validated answer and its record (the trace keeps it).
        classified: Box<crate::classify::Classified>,
        /// The spend of the call that answered (billed whether or not it cleared the floor).
        spend: Box<SpendOnFailure>,
    },

    /// The `model:` string did not resolve to a provider profile.
    #[error("model `{model}` failed to resolve: {source}")]
    #[diagnostic(code(nika::verb::infer_model_resolution))]
    ModelResolution {
        /// The model string as received.
        model: String,
        /// The registry resolution error.
        #[source]
        source: ProviderError,
    },
}

impl VerbInferError {
    /// `lane`, the route this failure left, with what its session was sent and confirmed when
    /// the session refused the selection before the prompt (spec 01 §run · « Four facts », kept
    /// for each route tried, apart). Any other failure leaves `lane` as it was.
    #[cfg(feature = "access-harness")]
    #[must_use]
    pub fn witnessed(
        &self,
        lane: nika_types::access::AccessPlan,
    ) -> nika_types::access::AccessPlan {
        let Self::Harness { source } = self else {
            return lane;
        };
        let refused = (lane.requirement.as_deref())
            .and_then(|asked| crate::selection::refused_evidence(asked, &lane.model, source));
        match refused {
            Some(evidence) => lane.with_selection(Some(evidence)),
            None => lane,
        }
    }

    /// The spend the failed execution had already incurred, when the
    /// variant carries one AND it could price to anything (a
    /// zero-signal spend — e.g. the FIRST call failing — reads as
    /// `None`: nothing was billed, nothing to meter).
    #[must_use]
    pub fn spend(&self) -> Option<&SpendOnFailure> {
        match self {
            Self::ProviderCall { spend, .. }
            | Self::SchemaRefused { spend, .. }
            | Self::UsageUnmetered { spend, .. }
            | Self::EmptyAnswer { spend, .. }
            | Self::AnswerCut { spend, .. }
            | Self::AnswerInterrupted { spend, .. }
            | Self::SchemaValidation { spend, .. }
            | Self::BelowFloor { spend, .. } => spend.has_signal().then_some(spend),
            Self::HarnessAccess { .. }
            | Self::Harness { .. }
            | Self::InvalidParam { .. }
            | Self::ClassifyRefused { .. }
            | Self::ModelResolution { .. } => None,
        }
    }

    /// The record's `details` (spec 05) of a cut answer: the text received and the
    /// provider's stop reason. A failure of a declared seat carries its class and diagnostic
    /// number at `access`. Every other failure, and any other error, carries none.
    #[must_use]
    pub fn details_of(err: &dyn NikaErrorCode) -> Option<serde_json::Value> {
        match err.as_any().downcast_ref::<Self>()? {
            Self::AnswerCut {
                partial_output,
                stop_reason,
                ..
            } => Some(serde_json::json!({
                "partial_output": partial_output,
                "stop_reason": stop_reason,
            })),
            Self::Harness { source } => Some(access_details(source)),
            Self::BelowFloor {
                classified,
                min_confidence,
                ..
            } => Some(serde_json::json!({
                "classification": classified.output(),
                "min_confidence": min_confidence,
            })),
            _ => None,
        }
    }

    /// The validated classification an error carries (an answer under its floor), for the
    /// trace's `infer_classified` record (spec 17 §Classification records).
    #[must_use]
    pub fn classified(&self) -> Option<&crate::classify::Classified> {
        match self {
            Self::BelowFloor { classified, .. } => Some(classified),
            _ => None,
        }
    }
}

/// The `details` of a task a declared seat failed (spec 05): at `access`, the failure's
/// `class` and the `diagnostic` number `nika explain` knows it by. The task's code is the
/// spec's `NIKA-INFER-001` whatever the class, so this is where a reader tells them apart. A
/// failed turn adds the adapter's `category`, whether it offered a retry (`retry_offered`)
/// and, for a limit, which one: `limit: quota` for a spent usage quota the seat's report
/// marks by its shape, `limit: rate` for a rate limit it marks so (#2458), each with
/// `resets_at` (RFC 3339, UTC) and `reset_zone` when the seat dated the reset;
/// `limit: unattributed` when the adapter does not say which limit it reached.
fn access_details(source: &HarnessError) -> serde_json::Value {
    let mut access = serde_json::json!({
        "class": source.class(),
        "diagnostic": source.nika_code().to_string(),
    });
    if let HarnessError::TurnFailed {
        category,
        retry_offered,
        quota,
        ..
    } = source
    {
        access["category"] = serde_json::json!(match category {
            TurnFailureCategory::Limit => "limit",
            TurnFailureCategory::Request => "request",
            TurnFailureCategory::Service => "service",
            TurnFailureCategory::Access => "access",
            _ => "unknown",
        });
        access["retry_offered"] = serde_json::json!(retry_offered);
        if *category == TurnFailureCategory::Limit {
            match quota {
                Some(quota) => {
                    // A rate limit passes; a spent allowance comes back at its reset.
                    let kind = if quota.rate_limit { "rate" } else { "quota" };
                    access["limit"] = serde_json::json!(kind);
                    if let Some(at) = &quota.resets_at {
                        access["resets_at"] = serde_json::json!(at);
                    }
                    if let Some(zone) = &quota.reset_zone {
                        access["reset_zone"] = serde_json::json!(zone);
                    }
                }
                None => access["limit"] = serde_json::json!("unattributed"),
            }
        }
    }
    serde_json::json!({ "access": access })
}

impl NikaErrorCode for VerbInferError {
    fn nika_code(&self) -> NikaCode {
        match self {
            Self::ProviderCall { .. }
            | Self::SchemaRefused { .. }
            | Self::HarnessAccess { .. }
            | Self::AnswerInterrupted { .. } => codes::NIKA_430,
            Self::UsageUnmetered { .. } => codes::NIKA_434,
            Self::EmptyAnswer { .. } => codes::NIKA_435,
            Self::AnswerCut { .. } => codes::NIKA_436,
            Self::SchemaValidation { .. } => codes::NIKA_431,
            Self::BelowFloor { .. } => codes::NIKA_437,
            Self::ClassifyRefused { .. } => codes::NIKA_438,
            Self::InvalidParam { .. } => codes::NIKA_432,
            Self::ModelResolution { .. } => codes::NIKA_433,
            Self::Harness { source } => source.nika_code(),
        }
    }

    /// The user-facing SPEC code (`spec/05-errors.md` · what `on_codes:`
    /// filters on). `NIKA-430` → `NIKA-INFER-001` (provider call) · `NIKA-431`
    /// → `NIKA-INFER-002` (schema validation) · `NIKA-433` (model resolution)
    /// is the `NIKA-INFER-001` family (a provider-resolution failure) ·
    /// `NIKA-434` → `NIKA-INFER-003` (usage unmetered) · `NIKA-435` →
    /// `NIKA-INFER-004` (empty answer · #651) · `NIKA-436` → `NIKA-INFER-005`
    /// (answer cut at the output cap). A failure of a declared seat
    /// (`Harness`) is `NIKA-INFER-001` too: its diagnostic number is
    /// internal and rides `details.access`, so `on_codes:` can name the
    /// failure. `NIKA-432` (`InvalidParam`) has NO spec row (an
    /// upstream-reject guard) — it keeps its numeric wire form via the
    /// trait default.
    fn spec_code(&self) -> String {
        match self {
            Self::ProviderCall { .. }
            | Self::SchemaRefused { .. }
            | Self::HarnessAccess { .. }
            | Self::ModelResolution { .. }
            | Self::AnswerInterrupted { .. }
            | Self::Harness { .. } => "NIKA-INFER-001".to_owned(),
            Self::UsageUnmetered { .. } => "NIKA-INFER-003".to_owned(),
            Self::EmptyAnswer { .. } => "NIKA-INFER-004".to_owned(),
            Self::AnswerCut { .. } => "NIKA-INFER-005".to_owned(),
            Self::SchemaValidation { .. } => "NIKA-INFER-002".to_owned(),
            Self::BelowFloor { .. } => "NIKA-INFER-007".to_owned(),
            Self::ClassifyRefused { .. } => "NIKA-INFER-008".to_owned(),
            Self::InvalidParam { .. } => self.nika_code().to_string(),
        }
    }

    fn is_transient(&self) -> bool {
        match self {
            // Inherit the provider's own retry classification (rate limits
            // and 5xx are transient; auth and model-not-found are not): the
            // transport never re-sends, so the author's `retry:` decides.
            // The provider interrupted the generation on its side: the next call can be served.
            Self::AnswerInterrupted { .. } => true,
            Self::ProviderCall { source, .. } => source.is_transient(),
            // A session death, or a failed turn the adapter offers to retry, heals on
            // retry — of the SAME route.
            Self::Harness { source } => source.is_transient(),
            // An empty answer at the SAME budget re-asks for the identical
            // failure — the remedy is `max_tokens`, never a retry (#651); a
            // seat that refused the schema at the door refuses it again.
            Self::HarnessAccess { .. }
            | Self::SchemaRefused { .. }
            | Self::EmptyAnswer { .. }
            | Self::AnswerCut { .. }
            | Self::SchemaValidation { .. }
            | Self::UsageUnmetered { .. }
            | Self::InvalidParam { .. }
            | Self::BelowFloor { .. }
            | Self::ClassifyRefused { .. }
            | Self::ModelResolution { .. } => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn provider_err() -> ProviderError {
        ProviderError::Api {
            status: 500,
            message: "boom".to_owned(),
        }
    }

    fn rate_limited() -> ProviderError {
        ProviderError::HttpResponse {
            details: nika_kernel::ai::provider::ProviderHttpError::new(
                429,
                Some("rate_limit_exceeded"),
                None,
                Some("2"),
            ),
        }
    }

    fn bad_request() -> ProviderError {
        ProviderError::HttpResponse {
            details: nika_kernel::ai::provider::ProviderHttpError::new(
                400,
                None,
                Some("invalid_request_error"),
                None,
            ),
        }
    }

    /// The readings of a failed call: both speak `NIKA-INFER-001`; a
    /// rate-limited call stays transient (the transport never re-sends, so
    /// the author's `retry:` decides) and names the delay the seat asked
    /// for; the schema refusal names the next safe action.
    #[test]
    fn a_rate_limited_call_stays_transient_and_the_schema_refusal_names_the_seat() {
        let limited = VerbInferError::ProviderCall {
            source: rate_limited(),
            spend: Box::default(),
        };
        assert_eq!(limited.spec_code(), "NIKA-INFER-001");
        assert!(limited.is_transient(), "the author's retry: decides");
        let text = limited.to_string();
        assert!(text.contains("rate limited (HTTP 429)"), "{text}");
        assert!(text.contains("Retry-After=2"), "{text}");
        assert!(limited.spend().is_none(), "a refused answer bills nothing");

        let refused = VerbInferError::SchemaRefused {
            model: "openai/gpt-4o-mini".to_owned(),
            wire: "json_schema",
            source: Box::new(bad_request()),
            spend: Box::default(),
        };
        assert_eq!(refused.spec_code(), "NIKA-INFER-001");
        assert!(
            !refused.is_transient(),
            "the seat refuses the same schema again"
        );
        let text = refused.to_string();
        assert!(text.contains("`openai/gpt-4o-mini` rejected"), "{text}");
        assert!(text.contains("native json_schema"), "{text}");
        assert!(text.contains("HTTP 400"), "{text}");
        assert!(text.contains("either the schema"), "{text}");
        assert!(text.contains("json_mode: schema"), "{text}");
        assert!(text.contains("never sampled"), "{text}");
    }

    #[test]
    fn codes_match_the_registry() {
        let cases: Vec<(VerbInferError, NikaCode)> = vec![
            (
                VerbInferError::ProviderCall {
                    source: provider_err(),
                    spend: Box::default(),
                },
                codes::NIKA_430,
            ),
            (
                VerbInferError::HarnessAccess {
                    detail: "unattested seat".to_owned(),
                },
                codes::NIKA_430,
            ),
            (
                VerbInferError::SchemaValidation {
                    attempts: 3,
                    detail: "missing field".to_owned(),
                    spend: Box::default(),
                },
                codes::NIKA_431,
            ),
            (
                VerbInferError::InvalidParam {
                    param: "temperature",
                    detail: "3.5 out of 0-2".to_owned(),
                },
                codes::NIKA_432,
            ),
            (
                VerbInferError::ModelResolution {
                    model: "ghost/model".to_owned(),
                    source: provider_err(),
                },
                codes::NIKA_433,
            ),
            (
                VerbInferError::EmptyAnswer {
                    model: "ollama/qwen3.5:4b".to_owned(),
                    detail: "reasoning consumed 84 tokens".to_owned(),
                    spend: Box::default(),
                },
                codes::NIKA_435,
            ),
            (
                VerbInferError::SchemaRefused {
                    model: "openai/gpt-4o-mini".to_owned(),
                    wire: "json_schema",
                    source: Box::new(bad_request()),
                    spend: Box::default(),
                },
                codes::NIKA_430,
            ),
        ];
        for (err, expected) in cases {
            assert_eq!(err.nika_code(), expected, "{err}");
            // Wire parity: the registry resolves the Display form back.
            assert_eq!(codes::lookup(&expected.to_string()), Some(expected));
        }
    }

    #[test]
    fn spec_codes_match_the_wire_table() {
        // The infer half of the one-voice contract (#468): the provider
        // class is `NIKA-INFER-001`, the schema gate `NIKA-INFER-002` —
        // the SAME codes the agent loop's chained failures carry.
        let provider = VerbInferError::ProviderCall {
            source: provider_err(),
            spend: Box::default(),
        };
        assert_eq!(provider.spec_code(), "NIKA-INFER-001");
        let harness = VerbInferError::HarnessAccess {
            detail: "unattested seat".to_owned(),
        };
        assert_eq!(harness.spec_code(), "NIKA-INFER-001");
        assert!(!harness.is_transient());
        let resolution = VerbInferError::ModelResolution {
            model: "ghost/model".to_owned(),
            source: provider_err(),
        };
        assert_eq!(resolution.spec_code(), "NIKA-INFER-001");
        let schema = VerbInferError::SchemaValidation {
            attempts: 3,
            detail: "missing field".to_owned(),
            spend: Box::default(),
        };
        assert_eq!(schema.spec_code(), "NIKA-INFER-002");
        // The promoted empty-answer footgun (#651) speaks its own row.
        let empty = VerbInferError::EmptyAnswer {
            model: "ollama/qwen3.5:4b".to_owned(),
            detail: "reasoning consumed 84 tokens".to_owned(),
            spend: Box::default(),
        };
        assert_eq!(empty.spec_code(), "NIKA-INFER-004");
        assert!(
            !empty.is_transient(),
            "the remedy is max_tokens, never a retry"
        );
        // The upstream-reject guard has no spec row — numeric wire form.
        let param = VerbInferError::InvalidParam {
            param: "temperature",
            detail: "3.5 out of 0-2".to_owned(),
        };
        assert_eq!(param.spec_code(), "NIKA-432");
    }

    #[test]
    fn transience_classification() {
        // Verb-local failures are never transient.
        assert!(
            !VerbInferError::SchemaValidation {
                attempts: 1,
                detail: String::new(),
                spend: Box::default(),
            }
            .is_transient()
        );
        assert!(
            !VerbInferError::InvalidParam {
                param: "prompt",
                detail: String::new(),
            }
            .is_transient()
        );
        assert!(
            !VerbInferError::ModelResolution {
                model: "x/y".to_owned(),
                source: provider_err(),
            }
            .is_transient()
        );
        // Provider transience is inherited, not overridden — both branches.
        let transient = VerbInferError::ProviderCall {
            source: provider_err(),
            spend: Box::default(),
        };
        assert!(provider_err().is_transient(), "500 is retry-eligible");
        assert!(transient.is_transient());
        let auth = || ProviderError::AuthFailed {
            reason: "bad key".to_owned(),
        };
        assert!(!auth().is_transient(), "auth failure is terminal");
        assert!(
            !VerbInferError::ProviderCall {
                source: auth(),
                spend: Box::default(),
            }
            .is_transient()
        );
    }

    /// A declared ACP one-shot that fails on its seat speaks the spec's inference code,
    /// whatever its class (the `agent:` twin does the same): the class and the diagnostic
    /// number are the record's `details.access`, the number stays what `nika explain` reads,
    /// it carries no spend, and a session death is the one transient class without a failed
    /// turn.
    #[test]
    fn a_harness_failure_speaks_the_inference_code_and_details_its_class() {
        let reason = || "x".to_owned();
        let cases = [
            (
                HarnessError::Unavailable { reason: reason() },
                codes::NIKA_1803,
                "unavailable",
                false,
            ),
            (
                HarnessError::Session { reason: reason() },
                codes::NIKA_1804,
                "session",
                true,
            ),
            (
                HarnessError::Refused { reason: reason() },
                codes::NIKA_1805,
                "refused",
                false,
            ),
            (
                HarnessError::Selection {
                    reason: reason(),
                    selection: None,
                },
                codes::NIKA_1805,
                "selection",
                false,
            ),
        ];
        for (source, code, class, transient) in cases {
            let err = VerbInferError::Harness { source };
            assert_eq!(err.nika_code(), code, "{err}");
            assert_eq!(err.spec_code(), "NIKA-INFER-001", "{err}");
            assert_eq!(err.is_transient(), transient, "{err}");
            assert!(err.spend().is_none(), "{err}");
            assert_eq!(
                VerbInferError::details_of(&err),
                Some(serde_json::json!({"access": {
                    "class": class, "diagnostic": code.to_string()}})),
                "{err}"
            );
        }
    }

    /// A failed turn adds what the adapter said of it: its category, whether it offered a
    /// retry (its transience, and the diagnostic row it reads under) and, for a limit, that
    /// the limit is not attributed.
    #[test]
    fn a_failed_turn_details_the_adapters_category_and_offer() {
        let failed = |category, retry_offered| VerbInferError::Harness {
            source: HarnessError::TurnFailed {
                category,
                retry_offered,
                reason: "the harness reported a failed turn".to_owned(),
                quota: None,
            },
        };
        let limit = failed(TurnFailureCategory::Limit, false);
        assert_eq!(limit.spec_code(), "NIKA-INFER-001");
        assert!(!limit.is_transient());
        assert_eq!(
            limit.to_string(),
            "infer harness: the harness reported a failed turn"
        );
        assert_eq!(
            VerbInferError::details_of(&limit),
            Some(
                serde_json::json!({"access": {"class": "turn_failed", "category": "limit",
                "limit": "unattributed", "retry_offered": false, "diagnostic": "NIKA-1805"}})
            )
        );
        for (category, word) in [
            (TurnFailureCategory::Request, "request"),
            (TurnFailureCategory::Service, "service"),
            (TurnFailureCategory::Access, "access"),
            (TurnFailureCategory::Unknown, "unknown"),
        ] {
            let err = failed(category, true);
            assert_eq!(err.spec_code(), "NIKA-INFER-001");
            assert!(err.is_transient(), "the adapter offered a retry: {err}");
            assert_eq!(
                VerbInferError::details_of(&err),
                Some(
                    serde_json::json!({"access": {"class": "turn_failed", "category": word,
                    "retry_offered": true, "diagnostic": "NIKA-1804"}})
                ),
                "{word}"
            );
        }
    }

    /// A spent quota the seat's report marks is detailed as a quota, with its reset when the
    /// seat dated it; the task's code and its permanence do not change.
    #[test]
    fn a_spent_quota_is_detailed_with_its_reset() {
        use nika_kernel::ai::harness::SeatQuota;
        let spent = |quota| VerbInferError::Harness {
            source: HarnessError::TurnFailed {
                category: TurnFailureCategory::Limit,
                retry_offered: false,
                reason: "the harness reported its usage quota is spent".to_owned(),
                quota: Some(quota),
            },
        };
        let dated = spent(SeatQuota::resetting(
            "2026-12-13T11:05:00Z".to_owned(),
            "Europe/Paris".to_owned(),
        ));
        assert_eq!(dated.spec_code(), "NIKA-INFER-001");
        assert!(!dated.is_transient());
        assert_eq!(
            VerbInferError::details_of(&dated),
            Some(
                serde_json::json!({"access": {"class": "turn_failed", "category": "limit",
                "limit": "quota", "resets_at": "2026-12-13T11:05:00Z",
                "reset_zone": "Europe/Paris", "retry_offered": false,
                "diagnostic": "NIKA-1805"}})
            )
        );
        let undated = spent(SeatQuota::unread());
        assert_eq!(
            VerbInferError::details_of(&undated),
            Some(
                serde_json::json!({"access": {"class": "turn_failed", "category": "limit",
                "limit": "quota", "retry_offered": false, "diagnostic": "NIKA-1805"}})
            )
        );
    }

    /// #2458 · a rate limit the seat's report marks is detailed as `limit: rate`, its retry
    /// still offered (transient), with its reset when it was read.
    #[test]
    fn a_rate_limit_is_detailed_as_a_rate_with_its_reset() {
        use nika_kernel::ai::harness::SeatQuota;
        let rated = |quota| VerbInferError::Harness {
            source: HarnessError::TurnFailed {
                category: TurnFailureCategory::Limit,
                retry_offered: true,
                reason: "the harness reported a rate limit".to_owned(),
                quota: Some(quota),
            },
        };
        let dated = rated(SeatQuota::rate_limited(Some((
            "2026-12-17T16:05:00Z".to_owned(),
            "UTC".to_owned(),
        ))));
        assert!(dated.is_transient());
        assert_eq!(
            VerbInferError::details_of(&dated),
            Some(
                serde_json::json!({"access": {"class": "turn_failed", "category": "limit",
                "limit": "rate", "resets_at": "2026-12-17T16:05:00Z", "reset_zone": "UTC",
                "retry_offered": true, "diagnostic": "NIKA-1804"}})
            )
        );
        let undated = rated(SeatQuota::rate_limited(None));
        assert_eq!(
            VerbInferError::details_of(&undated),
            Some(
                serde_json::json!({"access": {"class": "turn_failed", "category": "limit",
                "limit": "rate", "retry_offered": true, "diagnostic": "NIKA-1804"}})
            )
        );
    }
}
