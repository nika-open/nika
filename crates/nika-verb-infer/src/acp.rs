// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! An `infer:` under `run.access.protocol: acp` — ONE turn over the
//! route's attested ACP one-shot profile (`nika_harness::run_acp`), never
//! its direct CLI one-shot and never another route.
//!
//! The session carries the prompt, the system, the model, the native
//! effort and a declared `run.access.service_tier` (each applied and read
//! back before the prompt; the tier through the adapter's own measured
//! speed option, or refused) and the task's `vision:` files as ACP image
//! blocks (sent only to an agent whose
//! `initialize` advertises image prompts). Any other explicit task control
//! (`temperature` · `max_tokens` · `thinking` · a task-level effort · a
//! `vision:` URL, which Nika would have to fetch) cannot be applied by the
//! session, so it refuses before any spawn instead of being dropped.
//!
//! The profile's own output level is text. A `schema:` task meets its need
//! through the ENGINE (spec 02 §Subscription harness access, conjunct 3):
//! the prompt carries the schema, the terminal answer is validated here, an
//! answer that does not validate is never the task output (`NIKA-INFER-002`),
//! and each repair is a new one-shot turn under the same profile — a fresh
//! session that receives the earlier answer and the errors as text.

use std::collections::BTreeMap;
use std::sync::Arc;

use nika_harness::{AcpOneShot, SpawnedHarness, StructuredOutputGrade};
use nika_kernel::ai::harness::{DynAgentBackend, HarnessError, HarnessOutcome, HarnessRequest};

use nika_types::access::AdapterIdentity;

use crate::{HarnessInferOutput, InferInput, InferVerb, VerbInferError, selection, structured};

/// A lent ACP one-shot transport (an embedder's or a test's). It must drive
/// the route's completion profile ([`nika_harness::AcpOneShot::drive`]); without one,
/// the route's registry adapter is spawned under that profile.
#[derive(Clone)]
pub(crate) struct AcpTransport(pub(crate) Arc<dyn DynAgentBackend>);

impl std::fmt::Debug for AcpTransport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("AcpTransport")
    }
}

/// The route adapters a verb spawned, one per route, shared by the verb's clones. A verb is
/// composed per run, so each adapter keeps its first good proof for every later turn of the
/// run (repairs included) instead of probing again on a loaded machine (NIK-385). Turns that
/// ask at the same time get the same adapter, whose sessions run one proof between them.
#[derive(Clone, Default)]
pub(crate) struct AcpSeats(Arc<std::sync::Mutex<BTreeMap<&'static str, Arc<SpawnedHarness>>>>);

impl AcpSeats {
    /// The run's adapter for `one_shot`'s route, built under its completion profile the first
    /// time it is asked for, while the map is held (building starts nothing): every caller
    /// gets the map's entry.
    pub(crate) fn seat(&self, one_shot: AcpOneShot) -> Result<Arc<SpawnedHarness>, HarnessError> {
        // A panic elsewhere cannot leave a half-written entry: an insert is the only write.
        let mut seats = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(seat) = seats.get(one_shot.seat) {
            return Ok(Arc::clone(seat));
        }
        let seat = Arc::new(one_shot.transport()?);
        seats.insert(one_shot.seat, Arc::clone(&seat));
        Ok(seat)
    }
}

impl std::fmt::Debug for AcpSeats {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("AcpSeats")
    }
}

impl<H> InferVerb<H> {
    /// One `infer:` over `seat`'s attested ACP one-shot.
    pub(crate) async fn run_on_acp(
        &self,
        seat: &str,
        input: InferInput,
    ) -> Result<HarnessInferOutput, VerbInferError> {
        // The profile's own level: text. A schema is the engine's to enforce (below).
        let one_shot = nika_harness::meet_acp_one_shot(seat)
            .and_then(|one_shot| one_shot.grade(StructuredOutputGrade::Text))
            .map_err(|refused| VerbInferError::HarnessAccess {
                detail: format!("{refused}; nothing was sent"),
            })?;
        refuse_uncarried(&input, seat)?;
        let validator = match input.schema.as_ref() {
            Some(schema) => Some(structured::compile_schema(schema).map_err(|detail| {
                VerbInferError::InvalidParam {
                    param: "schema",
                    detail,
                }
            })?),
            None => None,
        };
        let images = crate::vision::prompt_images(&input.vision)?;
        let requested_model = input
            .model
            .clone()
            .unwrap_or_else(|| self.default_model.clone());
        let requirement = input.requirement.clone();
        let asked = match &input.schema {
            Some(schema) => format!(
                "{prompt}\n\nReply with ONLY a JSON value that satisfies this JSON Schema, \
                 no prose, no code fences:\n{rendered}",
                prompt = input.prompt,
                rendered = structured::render_schema(schema)
            ),
            None => input.prompt.clone(),
        };
        let (timeout, system) = (input.timeout, input.system.clone());
        let turn = |prompt: String| {
            // The scratch root is the one-shot's own; this path is replaced.
            let mut request = HarnessRequest::new(prompt, std::path::PathBuf::new())
                .with_requested_model(requested_model.clone())
                .with_requested_effort(requirement.as_ref().and_then(|r| r.effort.clone()))
                .with_requested_service_tier(selection::requested_tier(requirement.as_ref()))
                .with_requested_profile(requirement.as_ref().and_then(|r| r.profile.clone()))
                .with_images(images.clone());
            request.system.clone_from(&system);
            let transport = self.acp_transport.clone();
            let seats = self.acp_seats.clone();
            async move {
                match transport {
                    Some(lent) => one_shot.run_over(lent.0.as_ref(), request, timeout).await,
                    None => match seats.seat(one_shot) {
                        Ok(seat) => one_shot.run_over(&*seat, request, timeout).await,
                        Err(refused) => Err(refused),
                    },
                }
                .map_err(|source| VerbInferError::Harness { source })
            }
        };
        let mut outcome = turn(asked.clone()).await?;
        // Every turn's counts, a repair's included: what the seat spent on the task, unknown as
        // soon as one turn reported none (`summed`).
        let mut usage = outcome.usage.clone();
        let value = match (input.schema.as_ref(), validator.as_ref()) {
            (Some(schema), Some(validator)) => {
                let mut attempts: u32 = 1;
                loop {
                    let errors = match structured::judge_reply(
                        &outcome.output,
                        validator,
                        schema,
                        input.exact,
                    ) {
                        structured::Validation::Valid(value) => break value,
                        structured::Validation::Invalid(errors) => errors,
                    };
                    if attempts > u32::from(self.schema_retry_budget) {
                        return Err(schema_failure(attempts, &errors, usage.take()));
                    }
                    attempts += 1;
                    let repair = repair_prompt(&asked, &outcome, &errors, schema);
                    outcome = turn(repair).await.map_err(after_the_first_turn)?;
                    usage = summed(usage, outcome.usage.as_ref());
                }
            }
            _ => serde_json::Value::String(outcome.output.clone()),
        };
        let evidence = requirement
            .as_ref()
            .map(|r| selection::acp_evidence(r, &requested_model, &outcome));
        let adapter = (outcome.agent_info.as_ref())
            .map(|info| AdapterIdentity::received(info.name.as_deref(), info.version.as_deref()));
        Ok(HarnessInferOutput::new(value, requested_model)
            .with_selection(evidence)
            .with_adapter(adapter)
            .with_usage(usage))
    }
}

/// The failure of a schema task whose `attempts` never validated, `errors` the last one's: the
/// counts the seat reported for every turn it ran (`usage`) stay the task's, since its
/// subscription paid them whether or not the shape converged. No model prices them.
fn schema_failure(
    attempts: u32,
    errors: &[String],
    usage: Option<nika_kernel::provider::TokenUsage>,
) -> VerbInferError {
    let spent = nika_types::cost::SpendOnFailure::new(usage.unwrap_or_default(), None, None);
    VerbInferError::SchemaValidation {
        attempts,
        detail: errors.join("; "),
        spend: Box::new(spent),
    }
}

/// The counts of the task's turns so far and of one more: summed when both were reported,
/// unknown otherwise. A turn that reported none leaves the task's counts unknown: a sum that
/// leaves out a turn is never recorded as what the adapter reported.
fn summed(
    sum: Option<nika_kernel::provider::TokenUsage>,
    more: Option<&nika_kernel::provider::TokenUsage>,
) -> Option<nika_kernel::provider::TokenUsage> {
    let (mut sum, more) = (sum?, more?);
    sum.absorb(more);
    Some(sum)
}

/// A repair turn's failure: the task's first prompt was answered on this route, so a selection
/// the repair's fresh session refused before its own prompt came once work began there
/// ([`HarnessError::SelectionAfterPrompt`]), never from a route that served nothing.
fn after_the_first_turn(err: VerbInferError) -> VerbInferError {
    match err {
        VerbInferError::Harness {
            source: HarnessError::Selection { reason, .. },
        } => VerbInferError::Harness {
            source: HarnessError::SelectionAfterPrompt { reason },
        },
        other => other,
    }
}

/// A repair turn's prompt: a one-shot session holds no memory of the earlier turn, so the
/// request carries the original ask, the answer that missed the schema and the errors.
fn repair_prompt(
    asked: &str,
    previous: &HarnessOutcome,
    errors: &[String],
    schema: &serde_json::Value,
) -> String {
    format!(
        "{asked}\n\nYour previous reply was:\n{answer}\n\n{repair}",
        answer = previous.output,
        repair = structured::retry_message(errors, schema)
    )
}

/// The explicit task controls an ACP session cannot apply, in the order its
/// refusal names them: the direct seat's `vision:` refusal reads the same
/// list before it offers the ACP route.
pub(crate) fn uncarried(input: &InferInput) -> Vec<&'static str> {
    let mut named: Vec<&'static str> = Vec::new();
    if input.temperature.is_some() {
        named.push("temperature");
    }
    if input.max_tokens.is_some() {
        named.push("max_tokens");
    }
    if input.thinking_budget.is_some() {
        named.push("thinking");
    }
    if input.reasoning_effort.is_some() {
        named.push("reasoning_effort");
    }
    if input
        .vision
        .iter()
        .any(|part| matches!(part, crate::VisionPart::Url { .. }))
    {
        named.push("vision URL");
    }
    named
}

/// The explicit task controls an ACP session cannot apply, refused before
/// any spawn — never dropped.
fn refuse_uncarried(input: &InferInput, seat: &str) -> Result<(), VerbInferError> {
    let named = uncarried(input);
    let Some(first) = named.first().copied() else {
        return Ok(());
    };
    Err(VerbInferError::InvalidParam {
        param: if first == "vision URL" {
            "vision"
        } else {
            first
        },
        detail: format!(
            "`{seat}` over ACP carries the prompt, system, model, native effort, a `schema:` Nika \
             validates and `vision:` files — this task also sets {}, which the session cannot \
             apply (a `vision:` URL would need Nika to fetch it: point it at a local file); drop \
             it or declare an API route (nothing was sent)",
            named.join(" · ")
        ),
    })
}
