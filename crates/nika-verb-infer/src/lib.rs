// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! # nika-verb-infer — the `infer` verb executor (L2)
//!
//! One-shot LLM inference per `nika-spec spec/02-verbs.md §infer` — the
//! first of the 4 verbs (`infer · exec · invoke · agent` · locked forever
//! per D-2026-05-22-N18).
//!
//! ## Shape
//!
//! - **Resolution** — `model: provider/name` resolves through the
//!   [`nika_providers::ProviderRegistry`] (L1.5 · D-2026-05-22-N17: the
//!   provider layer lives BELOW the verbs so `infer` and `agent` share it
//!   without a sideways dep).
//! - **Request shaping** — builds the kernel
//!   [`nika_kernel::ai::provider::InferRequest`] from already-resolved
//!   task fields (`${{ }}` CEL binding happens upstream).
//! - **Structured output floor** — when the task carries a `schema:`,
//!   picks the wire per the internal `SchemaWire` decision: fully-specified
//!   schemas forward as
//!   `ResponseFormat::JsonSchema`; an UNDERSPECIFIED schema on a strict
//!   wire falls back to the provider's native JSON mode + LOCAL validation
//!   (F2 · ADR-098); profiles without native support get the instruction
//!   fallback. In every path the reply is extracted, validated locally,
//!   and retried within a bounded budget (spec-sanctioned: « MAY
//!   auto-retry validation before emitting NIKA-INFER-002 »).
//!
//! ## Fences (what this crate is NOT)
//!
//! Streaming passthrough (`verb-agent`/engine surface) · file IO (a
//! `vision:` file arrives as bytes the runtime read inside the workflow's
//! `permits.fs.read`; CAS staging is `nika-media-*`'s, deferred) ·
//! `${{ }}` resolution (upstream binding) · transport retry (the provider
//! layer never re-sends a call; the authored `retry:` is the runtime's —
//! only the schema-validation retry lives here, and the transport's own
//! account rides [`InferOutput::transport`]).
//!
//! ## Example (mock · zero key · zero network)
//!
//! ```
//! use std::sync::Arc;
//! use nika_providers::{ProviderRegistry, ProvidersConfig};
//! use nika_verb_infer::{InferInput, InferVerb};
//!
//! # async fn demo() -> Result<(), Box<dyn std::error::Error>> {
//! let registry = Arc::new(ProviderRegistry::without_http(ProvidersConfig::default()));
//! let verb = InferVerb::new(registry, "mock/echo");
//! let out = verb.run(InferInput::new("Say hello.")).await?;
//! # Ok(())
//! # }
//! ```

#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

#[cfg(feature = "access-harness")]
mod acp;
mod classify;
mod coerce;
mod errors;
mod selection;
mod structured;
mod vision;

use nika_types::cost::SpendOnFailure;
use std::sync::Arc;

use nika_kernel::ai::provider::{
    ContentBlock, InferRequest, InferResponse, Message, ProviderError, ProviderMeta,
    ResponseFormat, Role, StopReason, TokenUsage,
};
use nika_kernel::http::HttpPostDyn;
use nika_providers::{ProviderRegistry, ResolvedProvider, TransportReport};

pub use classify::{Classification, Classified};
pub use errors::VerbInferError;
/// The explicit reasoning effort an input may ask (R4 B16), at the path its callers read.
pub use nika_kernel::ai::provider::ReasoningEffort;
pub use structured::conforms;
pub use vision::VisionPart;

/// Default schema-validation retry budget (provider re-calls AFTER the
/// initial one — 2 retries = up to 3 round-trips on a structured task).
pub const DEFAULT_SCHEMA_RETRY_BUDGET: u8 = 2;

/// The `infer` task input — spec fields, already CEL-resolved.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct InferInput {
    /// The user prompt (required · spec §infer).
    pub prompt: String,
    /// Optional system prompt.
    pub system: Option<String>,
    /// Optional `provider/name` override of the verb's default model.
    pub model: Option<String>,
    /// Sampling temperature (0-2 · validated here).
    pub temperature: Option<f32>,
    /// Maximum output tokens.
    pub max_tokens: Option<u32>,
    /// JSON Schema for structured output (spec `schema:`).
    pub schema: Option<serde_json::Value>,
    /// Extended-thinking token budget (spec `thinking.budget_tokens`).
    pub thinking_budget: Option<u32>,
    /// What the task's `thinking:` says of reasoning (its `enabled:`), sent where the provider
    /// takes a switch; `None` without the block. A decision model refuses the block whatever it
    /// says (spec 02 §Decision models).
    pub thinking: Option<bool>,
    /// `classify:` — a bounded classification, its options rendered (spec 02 §Classification).
    pub classify: Option<Classification>,
    /// Whether the reply is judged as the model wrote it, with no rescue pass: set by the
    /// classification lane alone, whose `choice` is never coerced.
    pub(crate) exact: bool,
    /// An explicit reasoning effort (R4 B16): sent only on a route whose catalog qualifies the
    /// level, refused before any request elsewhere; `None` keeps the route's own default.
    pub reasoning_effort: Option<ReasoningEffort>,
    /// The task-level `timeout:` budget (spec 03) — plumbed to the
    /// provider transport deadline so the HTTP effect's fixed default
    /// cannot undercut a longer task budget (F1 · a local model
    /// routinely needs minutes). `None` → the adapter's per-provider
    /// default governs.
    pub timeout: Option<std::time::Duration>,
    /// `infer.vision:` — loaded files (read by the caller inside the
    /// workflow's `permits.fs.read`) are inlined as `data:` URLs; remote URLs
    /// stay URLs. Empty means text-only (the historical path).
    pub vision: Vec<VisionPart>,
    /// The workflow's authored access selection (`run.access` ·
    /// `run.reasoning`), when it declares one: its native effort is
    /// applied exactly or refused before any request, and the output then
    /// carries the selection receipt.
    pub requirement: Option<nika_types::access::AccessRequirement>,
}

impl InferInput {
    /// A plain-text inference with every optional field unset.
    #[must_use]
    pub fn new(prompt: impl Into<String>) -> Self {
        Self {
            prompt: prompt.into(),
            system: None,
            model: None,
            temperature: None,
            max_tokens: None,
            schema: None,
            thinking_budget: None,
            thinking: None,
            classify: None,
            exact: false,
            reasoning_effort: None,
            timeout: None,
            vision: Vec::new(),
            requirement: None,
        }
    }

    /// Carry the workflow's authored access selection.
    #[must_use]
    pub fn with_requirement(
        mut self,
        requirement: Option<&nika_types::access::AccessRequirement>,
    ) -> Self {
        self.requirement = requirement.cloned();
        self
    }
}

/// The verb's result value — plain text, or the validated JSON value when
/// the task carried a `schema:`.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum InferValue {
    /// Free-form text output.
    Text(String),
    /// Schema-validated structured output.
    Structured(serde_json::Value),
}

/// The `infer` verb output.
#[derive(Debug)]
#[non_exhaustive]
pub struct InferOutput {
    /// The shaped output value (`.output` in spec terms).
    pub output: InferValue,
    /// Token usage summed across EVERY provider round-trip this task spent
    /// (schema retries included) — the number the ledger bills. Before this
    /// was the FINAL round-trip alone, so a structured task that retried
    /// twice billed ~⅓ of its real spend. The final round-trip by itself
    /// stays available as `response.usage`.
    pub usage: TokenUsage,
    /// The model string that was resolved (`provider/name`).
    pub model_resolved: String,
    /// The full kernel response of the FINAL round-trip (engine surface:
    /// events · cost · trace propagation). Its `usage` is that round-trip
    /// alone — the task total lives in `self.usage`.
    pub response: InferResponse,
    /// What the transport did across EVERY round-trip of this task: the
    /// round-trips sent (the transport never re-sends one, so each is a
    /// call this verb made) — the receipt's account of the task.
    pub transport: TransportReport,
    /// How the authored selection travelled (`access_selection`) — set
    /// only when the input carried a requirement.
    pub selection: Option<nika_types::access::SelectionEvidence>,
    /// The validated classification of a `classify:` task, for the trace's `infer_classified`
    /// record (spec 17 §Classification records); `None` for any other task.
    pub classified: Option<Classified>,
}

/// A subscription-seat result. It has no price: the subscription absorbs the spend. Its
/// counts are the ones the seat reported for its turns, when it reported them (#2474), and its
/// responder is the one the seat named, an observation, never the request.
#[cfg(feature = "access-harness")]
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct HarnessInferOutput {
    /// Text or locally schema-validated JSON in the runtime value plane.
    pub output: serde_json::Value,
    /// The author-requested model identity, not a claim about the responder.
    pub requested_model: String,
    /// The responder the seat's own CLI named, when it did (`modelUsage` · the assistant
    /// message's model); the receipt carries it as an observation, never as the request.
    pub observed_model: Option<String>,
    /// How the authored selection travelled — set only under a requirement.
    pub selection: Option<nika_types::access::SelectionEvidence>,
    /// The adapter the seat's session ran on, as it named itself on `initialize`; `None` when
    /// no answer to it was read.
    pub adapter: Option<nika_types::access::AdapterIdentity>,
    /// The validated classification of a `classify:` task (spec 17 §Classification records).
    pub classified: Option<Classified>,
    /// The token counts the seat reported for the task's turns, summed over a schema repair's
    /// turns too; `None` when it reported none for any of them (unknown, never zero).
    pub usage: Option<nika_kernel::provider::TokenUsage>,
}

#[cfg(feature = "access-harness")]
impl HarnessInferOutput {
    /// Construct without any numeric meter or responder identity.
    #[must_use]
    pub fn new(output: serde_json::Value, requested_model: impl Into<String>) -> Self {
        Self {
            output,
            requested_model: requested_model.into(),
            observed_model: None,
            selection: None,
            adapter: None,
            classified: None,
            usage: None,
        }
    }

    /// Attach the counts the seat reported.
    #[must_use]
    pub fn with_usage(mut self, usage: Option<nika_kernel::provider::TokenUsage>) -> Self {
        self.usage = usage;
        self
    }

    /// Attach the adapter the seat's session ran on.
    #[must_use]
    pub fn with_adapter(mut self, adapter: Option<nika_types::access::AdapterIdentity>) -> Self {
        self.adapter = adapter;
        self
    }

    /// Attach the responder the seat named.
    #[must_use]
    pub fn with_observed_model(mut self, model: Option<String>) -> Self {
        self.observed_model = model;
        self
    }

    /// Attach the selection receipt.
    #[must_use]
    pub fn with_selection(
        mut self,
        selection: Option<nika_types::access::SelectionEvidence>,
    ) -> Self {
        self.selection = selection;
        self
    }
}

impl InferOutput {
    /// Construct from the final round-trip + the task-total usage the run
    /// loop accumulated across every round-trip (single-shot tasks pass the
    /// one response's usage — total and final coincide).
    #[must_use]
    pub fn new(
        output: InferValue,
        model_resolved: String,
        response: InferResponse,
        usage: TokenUsage,
    ) -> Self {
        Self {
            output,
            usage,
            model_resolved,
            response,
            transport: TransportReport::new(),
            selection: None,
            classified: None,
        }
    }

    /// Stamp the transport's account of the task (every round-trip summed).
    #[must_use]
    pub fn with_transport(mut self, transport: TransportReport) -> Self {
        self.transport = transport;
        self
    }

    /// Attach the selection receipt.
    #[must_use]
    pub fn with_selection(
        mut self,
        selection: Option<nika_types::access::SelectionEvidence>,
    ) -> Self {
        self.selection = selection;
        self
    }
}

/// One-shot LLM inference — the `infer` verb executor.
#[derive(Debug)]
pub struct InferVerb<H = nika_providers::NoHttp> {
    registry: Arc<ProviderRegistry<H>>,
    default_model: String,
    schema_retry_budget: u8,
    /// A lent ACP one-shot transport; `None` spawns the route's adapter.
    #[cfg(feature = "access-harness")]
    acp_transport: Option<acp::AcpTransport>,
    /// The route adapters this verb spawned, one per route, kept for its run: an adapter
    /// is proven once per run (NIK-385).
    #[cfg(feature = "access-harness")]
    acp_seats: acp::AcpSeats,
}

impl<H> InferVerb<H> {
    /// Create the verb over a registry with the workflow's default model.
    #[must_use]
    pub fn new(registry: Arc<ProviderRegistry<H>>, default_model: impl Into<String>) -> Self {
        Self {
            registry,
            default_model: default_model.into(),
            schema_retry_budget: DEFAULT_SCHEMA_RETRY_BUDGET,
            #[cfg(feature = "access-harness")]
            acp_transport: None,
            #[cfg(feature = "access-harness")]
            acp_seats: acp::AcpSeats::default(),
        }
    }

    /// Lend the transport a declared `run.access.protocol: acp` `infer:`
    /// runs over (a test · an embedder owning the adapter process). It
    /// MUST drive the route's completion profile ([`nika_harness::AcpOneShot::drive`]);
    /// without one, each call spawns the route's registry adapter under it.
    #[cfg(feature = "access-harness")]
    #[must_use]
    pub fn with_acp_transport(
        mut self,
        transport: Arc<dyn nika_kernel::ai::harness::DynAgentBackend>,
    ) -> Self {
        self.acp_transport = Some(acp::AcpTransport(transport));
        self
    }

    /// Override the schema-validation retry budget (0 = single shot).
    #[must_use]
    pub fn with_schema_retry_budget(mut self, budget: u8) -> Self {
        self.schema_retry_budget = budget;
        self
    }

    /// The EFFECTIVE default a model-less task runs on (`--model` ||
    /// envelope `model:`) — the runtime keys its access lane on it.
    #[must_use]
    pub fn default_model(&self) -> &str {
        &self.default_model
    }

    /// Execute one `infer:` through a proved subscription harness seat.
    ///
    /// This is a single-shot lane: schema failure never retries and no
    /// numeric usage leaves the harness adapter.
    ///
    /// # Errors
    ///
    /// Invalid task parameters, an unattested seat, adapter execution
    /// failure, or a final value that violates the task schema.
    #[cfg(feature = "access-harness")]
    pub async fn run_on_harness(
        &self,
        seat_id: &str,
        input: InferInput,
    ) -> Result<HarnessInferOutput, VerbInferError> {
        let model = input
            .model
            .clone()
            .unwrap_or_else(|| self.default_model.clone());
        // Spec 02 §Classification: a seat answers with text, so a classification on it is the
        // generative lane; a decision model is asked through its provider, never a seat.
        let asked = match classify::lane(&input, &model)? {
            classify::Lane::Plain => None,
            classify::Lane::Generative(asked) => Some(asked),
            classify::Lane::Decision(_) => {
                return Err(VerbInferError::ClassifyRefused {
                    model,
                    detail: format!(
                        "a decision model answers through its own provider, never the seat \
                         `{seat_id}` — drop the seat for this model"
                    ),
                });
            }
        };
        let input = match &asked {
            Some(asked) => classify::as_schema_input(input, asked),
            None => input,
        };
        let out = self.run_seat(seat_id, input).await?;
        let Some(asked) = asked else {
            return Ok(out);
        };
        let classified = classify::from_generative(&out.output, &asked, &model);
        if classified.cleared() == Some(false) {
            return Err(classify::below_floor(classified, Box::default()));
        }
        let mut out = out;
        out.output = classified.output();
        out.classified = Some(classified);
        Ok(out)
    }

    /// One `infer:` through a proved subscription seat: the text or `schema:` lane.
    #[cfg(feature = "access-harness")]
    async fn run_seat(
        &self,
        seat_id: &str,
        input: InferInput,
    ) -> Result<HarnessInferOutput, VerbInferError> {
        validate_params(&input)?;
        // A declared `acp` is the protocol, not the program: the route's
        // ACP one-shot, never the direct one below.
        if selection::declares_acp(input.requirement.as_ref()) {
            return self.run_on_acp(seat_id, input).await;
        }
        let validator = match input.schema.as_ref() {
            Some(schema) => Some(structured::compile_schema(schema).map_err(|detail| {
                VerbInferError::InvalidParam {
                    param: "schema",
                    detail,
                }
            })?),
            None => None,
        };
        // The direct command carries no image: a `vision:` input is refused, never dropped,
        // before the seat's schema grade is met (the order `nika check` judges them in).
        vision::refuse_on_direct_seat(&input, seat_id)?;
        let need = if input.schema.is_some() {
            nika_harness::StructuredOutputGrade::JsonSchema
        } else {
            nika_harness::StructuredOutputGrade::Text
        };
        let seat = nika_harness::meet_infer_grade(seat_id, need).map_err(|err| {
            VerbInferError::HarnessAccess {
                detail: err.to_string(),
            }
        })?;
        let requested_model = input
            .model
            .clone()
            .unwrap_or_else(|| self.default_model.clone());
        let effort = selection::direct_one_shot(input.requirement.as_ref(), seat_id)?;
        let request = nika_harness::HarnessInferRequest::new(input.prompt, &requested_model)
            .with_system(input.system)
            .with_schema(input.schema.clone())
            .with_timeout(input.timeout)
            .with_effort(effort.clone());
        let outcome = match seat.run(request).await {
            Ok(outcome) => outcome,
            Err(err) => {
                let way = match &err {
                    nika_harness::InferGradeError::Refused { .. } => {
                        seat.way_out(way_out_wait(input.timeout)).await
                    }
                    _ => None,
                };
                return Err(direct_failure(with_way_out(err, way)));
            }
        };
        debug_assert_eq!(outcome.requested_model, requested_model);
        debug_assert!(outcome.usage_observed);
        let evidence = input
            .requirement
            .as_ref()
            .map(|_| selection::direct_evidence(&requested_model, effort.as_deref(), &outcome));
        let output = match (input.schema.as_ref(), validator.as_ref()) {
            (Some(schema), Some(validator)) => {
                match structured::judge_reply(&outcome.output, validator, schema, input.exact) {
                    structured::Validation::Valid(value) => value,
                    structured::Validation::Invalid(errors) => {
                        return Err(VerbInferError::SchemaValidation {
                            attempts: 1,
                            detail: errors.join("; "),
                            spend: Box::default(),
                        });
                    }
                }
            }
            _ => serde_json::Value::String(outcome.output),
        };
        Ok(HarnessInferOutput::new(output, requested_model)
            .with_observed_model(outcome.observed_model)
            .with_selection(evidence))
    }
}

impl<H> InferVerb<H>
where
    H: HttpPostDyn + Send + Sync + 'static,
{
    /// Execute the `infer` task.
    ///
    /// CANCEL SAFETY: cancel-safe at the provider transport (kernel
    /// contract) — no state is mutated; dropping the future mid-call
    /// abandons the request.
    ///
    /// # Errors
    ///
    /// [`VerbInferError::InvalidParam`] on an empty prompt, out-of-range
    /// temperature, or an empty `vision:` image ·
    /// [`VerbInferError::ModelResolution`] when the model string resolves
    /// to no profile · [`VerbInferError::ProviderCall`]
    /// when the provider round-trip fails
    /// ([`VerbInferError::SchemaRefused`] when the seat refused a request
    /// carrying the `schema:` natively) ·
    /// [`VerbInferError::SchemaValidation`] when a `schema:` task exhausts
    /// the retry budget without a conforming reply ·
    /// [`VerbInferError::EmptyAnswer`] when the provider spent tokens yet
    /// the visible answer is blank (NIKA-INFER-004 · #651). A declared
    /// `run.reasoning.effort` that is not one of the request's exact
    /// levels refuses with [`VerbInferError::InvalidParam`] before any
    /// request.
    pub async fn run(&self, input: InferInput) -> Result<InferOutput, VerbInferError> {
        let Some(requirement) = input.requirement.clone() else {
            return self.run_resolved(input).await;
        };
        let input = selection::with_declared_level(input, &requirement)?;
        let requested = input
            .model
            .clone()
            .unwrap_or_else(|| self.default_model.clone());
        let wire_model = self
            .registry
            .resolve(&requested)
            .ok()
            .map(|provider| provider.wire_model().to_owned());
        let out = self.run_resolved(input).await?;
        Ok(selection::stamp_api(
            out,
            &requirement,
            requested,
            wire_model,
        ))
    }

    async fn run_resolved(&self, input: InferInput) -> Result<InferOutput, VerbInferError> {
        let model = input
            .model
            .clone()
            .unwrap_or_else(|| self.default_model.clone());
        // Spec 02 §Classification: the model's interface picks the lane, before any call.
        match classify::lane(&input, &model)? {
            classify::Lane::Plain => self.run_plain(input).await,
            classify::Lane::Generative(asked) => {
                let out = self
                    .run_plain(classify::as_schema_input(input, &asked))
                    .await?;
                let InferValue::Structured(value) = &out.output else {
                    return Err(VerbInferError::InvalidParam {
                        param: "classify",
                        detail: "internal: the closed schema answered no object".to_owned(),
                    });
                };
                let classified = classify::from_generative(value, &asked, &model);
                classify::settle(classified, out)
            }
            classify::Lane::Decision(asked) => self.run_decision(input, &asked, &model).await,
        }
    }

    /// The provider that serves `model`.
    fn resolved(&self, model: &str) -> Result<ResolvedProvider<H>, VerbInferError> {
        (self.registry.resolve(model)).map_err(|source| VerbInferError::ModelResolution {
            model: model.to_owned(),
            source,
        })
    }

    /// The text or `schema:` lane: one model asked, its answer validated.
    async fn run_plain(&self, input: InferInput) -> Result<InferOutput, VerbInferError> {
        validate_params(&input)?;
        let validator = compiled_schema(&input)?;
        let model = input.model.as_deref().unwrap_or(&self.default_model);
        let provider = self.resolved(model)?;
        // B-5: a silent/mute local server refuses HERE — before any wire call.
        refuse_unlive_local(&self.registry, model)?;
        let wire = schema_wire(
            &input,
            provider.supports_response_format(),
            provider.strict_schema_rejects_underspecified(),
        );

        let mut messages = base_messages(&input, wire);
        attach_vision(&mut messages, &input.vision)?;
        // u32 counter: a u8 would saturate at budget = u8::MAX and loop
        // forever on paid calls (review lens 1 · P1).
        let mut attempts: u32 = 0;
        // EVERY round-trip's usage folds in — a schema retry is a real paid
        // call and the ledger bills `InferOutput::usage`. Keeping only the
        // final response's usage under-billed retried tasks by up to
        // budget+1 × (the cost-undercount finding · deep review 2026-07-07).
        let mut usage_total = TokenUsage::default();
        // The transport's account of the task — summed across the schema
        // round-trips the same way usage is.
        let mut transport_total = TransportReport::new();
        // Failure decoration — billed round-trips ride the error.
        let incurred = |u: &TokenUsage, t: &TransportReport| {
            Box::new(
                SpendOnFailure::new(u.clone(), None, Some(model.to_owned()))
                    .with_inference_calls(t.inference_calls.clone()),
            )
        };
        loop {
            attempts += 1;
            let request = build_request(&input, provider.wire_model(), messages.clone(), wire);
            let (response, transport) = match provider.infer_reported(request).await {
                Ok(pair) => pair,
                Err((source, report)) => {
                    transport_total.absorb(&report);
                    return Err(provider_failure(
                        model,
                        source,
                        wire,
                        incurred(&usage_total, &transport_total),
                    ));
                }
            };
            transport_total.absorb(&transport);
            usage_total.absorb(&response.usage);
            // R3-F1 (2026-07-29 audit · run 3 · the agent loop's own
            // `NIKA-AGENT-005` sibling): the usage-absence gate.
            refuse_unusable_response(&response, model, incurred(&usage_total, &transport_total))?;
            // An answer the API could not hold to the schema is discarded and never shown back:
            // the same request goes again, on the re-ask budget. The last one is the interruption.
            let may_reask = attempts <= u32::from(self.schema_retry_budget);
            if validator.is_some() && may_reask && schema_not_held(&response) {
                continue;
            }
            let text = response_text(&response);
            // A cut answer is never the output, never validated (NIKA-INFER-005).
            let spend = incurred(&usage_total, &transport_total);
            refuse_interrupted_answer(&response, model, &spend)?;
            refuse_cut_answer(&text, &response, model, input.max_tokens, spend)?;

            let (Some(schema), Some(validator)) = (input.schema.as_ref(), validator.as_ref())
            else {
                return finish_text_lane(text, model, response, usage_total, transport_total);
            };

            match structured::judge_reply(&text, validator, schema, input.exact) {
                structured::Validation::Valid(value) => {
                    return Ok(InferOutput::new(
                        InferValue::Structured(value),
                        model.to_owned(),
                        response,
                        usage_total,
                    )
                    .with_transport(transport_total));
                }
                structured::Validation::Invalid(errors) => {
                    let truncated = matches!(response.stop_reason, StopReason::MaxTokens);
                    if truncated || !may_reask {
                        return Err(schema_failure(
                            attempts,
                            &errors,
                            &response.stop_reason,
                            incurred(&usage_total, &transport_total),
                        ));
                    }
                    messages.push(Message::text(Role::Assistant, text));
                    messages.push(Message::text(
                        Role::User,
                        structured::retry_message(&errors, schema),
                    ));
                }
            }
        }
    }
}

/// The task schema compiled ONCE, before any provider call — a schema that
/// doesn't compile is a task-authoring error (NIKA-432), not a validation
/// failure, and must not burn paid round-trips (review lenses 1+3 · P1).
fn compiled_schema(input: &InferInput) -> Result<Option<jsonschema::Validator>, VerbInferError> {
    match input.schema.as_ref() {
        Some(schema) => structured::compile_schema(schema)
            .map(Some)
            .map_err(|detail| VerbInferError::InvalidParam {
                param: "schema",
                detail,
            }),
        None => Ok(None),
    }
}

/// The B-5 gate (the sibling of [`refuse_unusable_response`] — a named refusal
/// BEFORE the hang, never a silent one): probe the local endpoint a
/// server-backed keyless model would call, and refuse FAST when it is
/// silent (nothing listening · DNS stalled · blackholed) or mute
/// (accepts, never speaks). `None` from the gate — a keyed cloud
/// provider, `mock`, an unknown provider, a probe that itself failed —
/// never blocks a run: the gate is a diagnostic, the transport's own
/// errors stay the fallback truth.
///
/// The call is blocking IO on the executor (this crate is deliberately
/// tokio-free in prod): milliseconds against a live engine, ≤1.5s on
/// the dead path — the cold path that used to cost the user a kill.
fn refuse_unlive_local<H>(
    registry: &Arc<ProviderRegistry<H>>,
    model: &str,
) -> Result<(), VerbInferError>
where
    H: HttpPostDyn + Send + Sync + 'static,
{
    use nika_providers::probe::LocalLiveness;

    let (addr, cause) = match nika_providers::probe::local_run_gate(registry, model) {
        None | Some(LocalLiveness::Live(_)) => return Ok(()),
        Some(LocalLiveness::Mute(addr)) => (
            addr,
            "accepts connections but never answers HTTP (1s cap) — a stuck server",
        ),
        Some(LocalLiveness::Silent(addr)) => (
            addr,
            "nothing answers there (300ms cap) — no server listening",
        ),
    };
    Err(VerbInferError::ProviderCall {
        source: ProviderError::Other {
            reason: format!(
                "local endpoint {addr}: {cause} — start the engine (e.g. `ollama serve`) \
                 or rehearse keyless with `mock/echo`; the run stopped BEFORE any wire call"
            ),
        },
        // Zero billed, zero signal — the gate fired before any round-trip.
        spend: Box::default(),
    })
}

/// The R3-F1 gate (extracted under the fn-length law · the agent loop's
/// `NIKA-AGENT-005` sibling): a priced backend that omits the usage
/// block would bill this task $0 in the ledger while charging real
/// money — fail CLOSED; a mock/local zero is a TRUE zero (the
/// documented unmetered carve-out), never an invented number. Explicit
/// refusals then stop before output validation, with the incurred spend.
fn refuse_unusable_response(
    response: &InferResponse,
    model: &str,
    spend: Box<SpendOnFailure>,
) -> Result<(), VerbInferError> {
    if !response.usage_reported && nika_catalog::find_pricing_for(model).is_some() {
        return Err(VerbInferError::UsageUnmetered {
            model: model.to_owned(),
            spend,
        });
    }
    // A refusal is terminal, including valid JSON or a schema reask.
    if matches!(response.stop_reason, StopReason::ContentFilter)
        || response.finish_reason_raw.as_deref() == Some("refusal")
    {
        return Err(VerbInferError::ProviderCall {
            source: ProviderError::Other {
                reason: "provider explicitly refused the response".to_owned(),
            },
            spend,
        });
    }
    Ok(())
}

/// The plain-text lane's exit — the #651 gate lives on this path (OBS-E
/// promoted): a blank visible answer PAIRED with token spend settles
/// FAILED (NIKA-INFER-004) — the warn-only era let the run finish green
/// over `""`. Split from `run` under the 100-line fn ratchet.
fn finish_text_lane(
    text: String,
    model: &str,
    response: InferResponse,
    usage: TokenUsage,
    transport: TransportReport,
) -> Result<InferOutput, VerbInferError> {
    refuse_blank_answer(&text, &usage, model).map_err(|mut error| {
        if let VerbInferError::EmptyAnswer { spend, .. } = &mut error {
            spend.inference_calls.clone_from(&transport.inference_calls);
        }
        error
    })?;
    Ok(
        InferOutput::new(InferValue::Text(text), model.to_owned(), response, usage)
            .with_transport(transport),
    )
}

/// The verb's reading of a failed provider call — two shapes, one spec
/// code (`NIKA-INFER-001`): the seat refusing a request that carried the
/// task `schema:` natively (a 400 or 422 at the door — the fix is the
/// schema or the seat, never a retry); every other failure as the provider
/// named it, a rate-limited or overloaded seat included (the transport
/// never re-sends; the transience survives for an authored `retry:`).
fn provider_failure(
    model: &str,
    source: ProviderError,
    wire: SchemaWire,
    spend: Box<SpendOnFailure>,
) -> VerbInferError {
    let native = match wire {
        SchemaWire::Strict => Some("json_schema"),
        SchemaWire::JsonMode => Some("json_object"),
        SchemaWire::None | SchemaWire::Instruction => None,
    };
    // A refusal for billing or quota is the account's, not the schema's:
    // it keeps the provider's own words (top up, or seat another model).
    let quota =
        matches!(&source, ProviderError::HttpResponse { details } if details.is_quota_exhausted());
    if let Some(wire) = native
        && !quota
        && matches!(http_status(&source), Some(400 | 422))
    {
        return VerbInferError::SchemaRefused {
            model: model.to_owned(),
            wire,
            source: Box::new(source),
            spend,
        };
    }
    VerbInferError::ProviderCall { source, spend }
}

/// The HTTP status a provider error carries, when it carries one.
fn http_status(err: &ProviderError) -> Option<u16> {
    match err {
        ProviderError::HttpResponse { details } => Some(details.status()),
        ProviderError::Api { status, .. } => Some(*status),
        _ => None,
    }
}

/// The #651 gate (OBS-E promoted from a runtime warn to a typed failure):
/// a thinking model (gemini-2.5-flash · openai o-series · anthropic
/// extended-thinking) under a tight `max_tokens` can spend the whole
/// budget on its reasoning trace and conclude with a BLANK visible
/// answer — the task used to settle green over `""` and every downstream
/// `${{ tasks.X.output }}` silently resolved to nothing.
///
/// The signal is the **blank visible answer paired with token spend**,
/// under either report shape:
///
/// - a REPORTED reasoning split (`thinking_tokens` · anthropic
///   extended-thinking; `reasoning_tokens` · `OpenAI` o-series; the
///   gemini wire folds `thoughtsTokenCount` INTO `output_tokens`, so its
///   heavy-think empty answer reports `output_tokens == thoughts > 0`), or
/// - NO split at all with `output_tokens > 0` (#410 · the ollama path
///   strips the think block upstream and reports one undifferentiated
///   count: 512 tokens consumed, 2 bytes visible — the exact footgun).
///
/// A blank answer with ZERO tokens of any kind stays GREEN — nothing was
/// spent, so this is a plain empty completion, not the thinking footgun
/// (the warn's carve-out, preserved). The gate sits on the plain-text
/// lane: under a `schema:`, an empty REPLY already dies NIKA-INFER-002 at
/// extraction, and a schema-VALIDATED empty container (`[]` · `{}`) is a
/// legitimate conformant answer, never the footgun.
fn refuse_blank_answer(text: &str, usage: &TokenUsage, model: &str) -> Result<(), VerbInferError> {
    if !text.trim().is_empty() {
        return Ok(());
    }
    let reasoning = usage
        .thinking_tokens
        .unwrap_or(0)
        .saturating_add(usage.reasoning_tokens.unwrap_or(0));
    let detail = if reasoning > 0 {
        format!(
            "max_tokens likely too low for a thinking model (reasoning consumed {reasoning} tokens)"
        )
    } else if usage.output_tokens > 0 {
        format!(
            "the provider consumed {} tokens yet the visible answer is empty — a thinking model \
             may have spent the budget inside its think block (raise max_tokens, or use a \
             no-think variant)",
            usage.output_tokens
        )
    } else {
        return Ok(());
    };
    Err(VerbInferError::EmptyAnswer {
        model: model.to_owned(),
        detail,
        spend: Box::new(SpendOnFailure::new(
            usage.clone(),
            None,
            Some(model.to_owned()),
        )),
    })
}

/// NIKA-INFER-005: the provider says it stopped at the output cap after a visible answer had
/// begun. That answer is cut: never the output, never validated against `schema:` (a repair
/// under the same cap would be cut again). A blank one stays the empty-answer gate's
/// (NIKA-INFER-004). The message names who set the cap; an absent `max_tokens` is never
/// imputed to the task.
fn refuse_cut_answer(
    text: &str,
    response: &InferResponse,
    model: &str,
    max_tokens: Option<u32>,
    spend: Box<SpendOnFailure>,
) -> Result<(), VerbInferError> {
    if !matches!(response.stop_reason, StopReason::MaxTokens) || text.trim().is_empty() {
        return Ok(());
    }
    let usage = &response.usage;
    let reasoning =
        (usage.thinking_tokens.unwrap_or(0)).saturating_add(usage.reasoning_tokens.unwrap_or(0));
    let cap = max_tokens.map_or_else(
        || "no max_tokens on the task: the provider's default cap".to_owned(),
        |cap| format!("the task's max_tokens {cap}"),
    );
    let detail = format!(
        "{cap}, {} output tokens, {reasoning} of them reasoning: raise max_tokens, or \
         recover the partial answer through on_error:",
        usage.output_tokens
    );
    Err(VerbInferError::AnswerCut {
        model: model.to_owned(),
        detail,
        partial_output: text.to_owned(),
        stop_reason: (response.finish_reason_raw.clone())
            .unwrap_or_else(|| "max_tokens".to_owned()),
        spend,
    })
}

/// Whether the API gave up holding the answer to the request's schema (Anthropic's models later
/// than 5.5): the same request, sent again, can succeed.
fn schema_not_held(response: &InferResponse) -> bool {
    response.stop_reason == StopReason::Interrupted
        && response.finish_reason_raw.as_deref() == Some("schema_enforcement_failed")
}

/// An answer the provider interrupted on its side (`StopReason::Interrupted`) is never the
/// output: a provider call that failed (`NIKA-INFER-001`), transient, so the author's `retry:`
/// decides. It carries no `partial_output`, which is the output cap's contract (NIKA-INFER-005).
fn refuse_interrupted_answer(
    response: &InferResponse,
    model: &str,
    spend: &SpendOnFailure,
) -> Result<(), VerbInferError> {
    if response.stop_reason != StopReason::Interrupted {
        return Ok(());
    }
    Err(VerbInferError::AnswerInterrupted {
        model: model.to_owned(),
        stop_reason: (response.finish_reason_raw.clone())
            .unwrap_or_else(|| "interrupted".to_owned()),
        spend: Box::new(spend.clone()),
    })
}

/// Spec-level parameter validation (NIKA-432 class).
fn validate_params(input: &InferInput) -> Result<(), VerbInferError> {
    if input.prompt.trim().is_empty() {
        return Err(VerbInferError::InvalidParam {
            param: "prompt",
            detail: "prompt must be a non-empty string".to_owned(),
        });
    }
    if let Some(t) = input.temperature
        && !(0.0..=2.0).contains(&t)
    {
        return Err(VerbInferError::InvalidParam {
            param: "temperature",
            detail: format!("{t} is outside the spec range 0-2"),
        });
    }
    Ok(())
}

/// How the task `schema:` reaches the provider wire (F2 · ADR-098).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SchemaWire {
    /// No `schema:` on the task — plain text.
    None,
    /// Fully-specified schema on a wire with native structured support —
    /// forward verbatim as `ResponseFormat::JsonSchema` (today's path).
    Strict,
    /// UNDERSPECIFIED schema (an object without `properties` · an array
    /// without `items` anywhere in the tree) on a strict wire that would
    /// 400 on it — request the provider's native JSON mode instead, put
    /// the schema instruction in the prompt, validate LOCALLY.
    JsonMode,
    /// No native support on this wire at all — instruction-only prompt
    /// (+ the lenient extraction strips prose/code fences), local
    /// validation as everywhere.
    Instruction,
}

/// Pick the schema wire once per run — the F2 decision, made from the
/// resolved provider's two capability answers.
fn schema_wire(input: &InferInput, native: bool, strict_rejects: bool) -> SchemaWire {
    let Some(schema) = &input.schema else {
        return SchemaWire::None;
    };
    if !native {
        return SchemaWire::Instruction;
    }
    if strict_rejects && structured::is_underspecified(schema) {
        return SchemaWire::JsonMode;
    }
    SchemaWire::Strict
}

/// The opening conversation: optional system, then the user prompt (with
/// the schema instruction appended whenever the schema does NOT travel
/// natively as `JsonSchema` — the JSON-mode and instruction fallbacks
/// both steer the model through the prompt).
fn base_messages(input: &InferInput, wire: SchemaWire) -> Vec<Message> {
    let mut messages = Vec::with_capacity(2);
    if let Some(system) = &input.system {
        messages.push(Message::text(Role::System, system.clone()));
    }
    let prompt = match (&input.schema, wire) {
        (Some(schema), SchemaWire::JsonMode | SchemaWire::Instruction) => format!(
            "{prompt}\n\nReply with ONLY a JSON value that satisfies this \
             JSON Schema, no prose, no code fences:\n{rendered}",
            prompt = input.prompt,
            rendered = structured::render_schema(schema)
        ),
        _ => input.prompt.clone(),
    };
    messages.push(Message::text(Role::User, prompt));
    messages
}

/// Append the image blocks onto the user turn. An empty image fails here
/// — before the provider loop spends anything.
fn attach_vision(messages: &mut [Message], parts: &[VisionPart]) -> Result<(), VerbInferError> {
    if parts.is_empty() {
        return Ok(());
    }
    let images = vision::vision_blocks(parts)?;
    let Some(user) = messages.last_mut() else {
        return Err(VerbInferError::InvalidParam {
            param: "vision",
            detail: "internal: user message missing before vision attach".to_owned(),
        });
    };
    user.content.extend(images);
    Ok(())
}

/// Shape the kernel request for one round-trip.
fn build_request(
    input: &InferInput,
    wire_model: &str,
    messages: Vec<Message>,
    wire: SchemaWire,
) -> InferRequest {
    let mut request = InferRequest::new(wire_model, messages);
    request.temperature = input.temperature;
    request.max_tokens = input.max_tokens;
    request.thinking_budget = input.thinking_budget;
    request.thinking = input.thinking;
    request.reasoning_effort = input.reasoning_effort;
    // The task `timeout:` rides every round-trip of this task (schema
    // retries included) — the OUTER attempt-loop budget still enforces
    // the real total; this only stops the transport from undercutting it.
    request.timeout = input.timeout;
    match (&input.schema, wire) {
        (Some(schema), SchemaWire::Strict) => {
            request.response_format = ResponseFormat::JsonSchema(schema.clone());
        }
        // The F2 fallback: ask for JSON (which the wire CAN promise) ·
        // the user schema is enforced by the LOCAL validation layer.
        (Some(_), SchemaWire::JsonMode) => {
            request.response_format = ResponseFormat::Json;
        }
        _ => {}
    }
    request
}

/// An actionable suffix when a structured reply failed AND the provider
/// stopped for a reason that EXPLAINS the failure — truncation and content
/// filtering otherwise masquerade as a bare schema mismatch, hiding the real
/// cause. Empty for a normal stop (the schema genuinely went unmet).
/// The terminal schema failure. Reached on either: (a) the retry budget
/// is spent, or (b) TRUNCATION fast-fail — a reply cut at `max_tokens`
/// cannot be repaired by re-asking at the SAME budget (the identical
/// request cuts again, and the retry message makes the prompt LONGER),
/// so every re-ask is a paid call spent on a known failure class whose
/// remedy is the budget, not the schema. Providers document
/// length-exhaustion as its own escape hatch (structured output
/// explicitly does NOT hold across it); the `stop_reason_hint` prints
/// the actionable fix either way. The billed round-trips ride the error
/// as `spend` — a failed task is not a refunded task.
fn schema_failure(
    attempts: u32,
    errors: &[String],
    stop: &StopReason,
    spend: Box<SpendOnFailure>,
) -> VerbInferError {
    let detail = format!("{}{}", errors.join("; "), stop_reason_hint(stop));
    VerbInferError::SchemaValidation {
        attempts,
        detail,
        spend,
    }
}

fn stop_reason_hint(stop: &StopReason) -> &'static str {
    match stop {
        StopReason::MaxTokens => {
            " · the reply was cut off at the token limit before it could \
             complete — raise `max_tokens` or simplify the schema"
        }
        StopReason::ContentFilter => " · the provider's content filter blocked the reply",
        _ => "",
    }
}

/// Concatenated text blocks of the response content.
fn response_text(response: &InferResponse) -> String {
    response
        .content
        .iter()
        .filter_map(|block| match block {
            ContentBlock::Text { text } => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("")
}

/// How long the seat's programs are asked who they are before a refusal is said without its
/// other route: a quarter of the task's own `timeout:` at most, so the refusal is still told.
#[cfg(feature = "access-harness")]
fn way_out_wait(timeout: Option<std::time::Duration>) -> std::time::Duration {
    const LONGEST: std::time::Duration = std::time::Duration::from_secs(10);
    timeout.map_or(LONGEST, |limit| LONGEST.min(limit / 4))
}

/// A refused direct one-shot followed by the seat's other route, `way`, when this machine would
/// admit it: what a person writes to take it. The refusal stays a refusal: no route is changed.
#[cfg(feature = "access-harness")]
fn with_way_out(
    err: nika_harness::InferGradeError,
    way: Option<String>,
) -> nika_harness::InferGradeError {
    match (err, way) {
        (nika_harness::InferGradeError::Refused { witness }, Some(way)) => {
            nika_harness::InferGradeError::Refused {
                witness: format!("{witness} · {way}"),
            }
        }
        (err, _) => err,
    }
}

/// A direct one-shot's failure as the task's: an attestation that did not answer in time is
/// unknown, never a refusal, so it is the transient session class (`NIKA-1804`) a task's
/// `retry:` replays. A typed answer out of turns is a turn the seat served and did not finish,
/// with no tool to call: a failed turn at its limit, never an access miss, which `retry:`
/// replays too (#2576). Every other failure is the harness access miss it was.
#[cfg(feature = "access-harness")]
fn direct_failure(err: nika_harness::InferGradeError) -> VerbInferError {
    use nika_kernel::ai::harness::{HarnessError, TurnFailureCategory};
    match err {
        nika_harness::InferGradeError::Unanswered { .. } => VerbInferError::Harness {
            source: HarnessError::Session {
                reason: err.to_string(),
            },
        },
        nika_harness::InferGradeError::Unfinished { .. } => VerbInferError::Harness {
            source: HarnessError::TurnFailed {
                category: TurnFailureCategory::Limit,
                retry_offered: true,
                reason: err.to_string(),
                quota: None,
            },
        },
        err => VerbInferError::HarnessAccess {
            detail: err.to_string(),
        },
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod proptests;
