// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The workflow's authored access selection on the `infer` verb.
//!
//! A declared `run.reasoning.effort` is the route's NATIVE word. On the
//! API path it becomes the wire's level only when the word IS one of the
//! levels the kernel request carries (the wire then still qualifies the
//! exact model and its direct endpoint before a byte leaves); any other
//! word refuses before any request — no alias, no translation. A direct
//! one-shot seat refuses an effort it cannot carry and never satisfies a
//! declared `acp`. The receipt keeps what was requested, what was sent and
//! what the route named apart.
//!
//! A declared `run.access.service_tier` rides only an ACP session, which
//! binds the word to its adapter's own speed option after the effort, or
//! refuses. The API path and the direct one-shot bind no speed control, so
//! each refuses a declared tier before any request.
//!
//! A declared `run.access.profile` runs only on an agent application over
//! `acp`. The API path runs no application and refuses it; the direct
//! one-shot never satisfies the `acp` a profile selects; the ACP one-shot
//! carries it to the seat, whose spawner applies it or refuses.

use nika_kernel::ai::provider::ReasoningEffort;
#[cfg(feature = "access-harness")]
use nika_types::access::ServiceTierEvidence;
use nika_types::access::{AccessProtocol, AccessRequirement, SelectedValue, SelectionEvidence};

use crate::{InferInput, InferOutput, VerbInferError};

/// The refusal a route with no bound speed control owes a declared tier: a
/// strict selection is honored or refused, never dropped.
fn unbound_tier(requirement: &AccessRequirement, route: &str) -> Result<(), VerbInferError> {
    let Some(tier) = requirement.service_tier else {
        return Ok(());
    };
    Err(VerbInferError::InvalidParam {
        param: "service_tier",
        detail: format!(
            "`run.access.service_tier: {tier}` cannot ride {route}: no speed control is bound \
             for it (declare an agent seat over `acp` that offers one, or remove the key to \
             keep the route's own tier); nothing was sent"
        ),
    })
}

/// The refusal a route that runs no agent application owes a named profile: it is honored or
/// refused, never dropped and never replaced by a default.
fn no_profile(requirement: &AccessRequirement, route: &str) -> Result<(), VerbInferError> {
    let Some(profile) = requirement.profile.as_deref() else {
        return Ok(());
    };
    Err(VerbInferError::InvalidParam {
        param: "profile",
        detail: format!(
            "`run.access.profile: {profile}` cannot ride {route}: a named profile runs only on \
             an agent application reached over `acp` (declare its seat, or remove the key); \
             nothing was sent"
        ),
    })
}

/// The declared effort as the API wire's exact level, or the refusal.
pub(crate) fn with_declared_level(
    mut input: InferInput,
    requirement: &AccessRequirement,
) -> Result<InferInput, VerbInferError> {
    no_profile(requirement, "this API route")?;
    unbound_tier(requirement, "this API route")?;
    let Some(word) = requirement.effort.as_deref() else {
        return Ok(input);
    };
    let Some(level) = ReasoningEffort::parse(word) else {
        return Err(VerbInferError::InvalidParam {
            param: "reasoning_effort",
            detail: format!(
                "`run.reasoning.effort: {word}` is not a level this API route carries (low · \
                 high · max are its exact words); nothing was sent"
            ),
        });
    };
    if input.reasoning_effort.is_some_and(|asked| asked != level) {
        return Err(VerbInferError::InvalidParam {
            param: "reasoning_effort",
            detail: format!(
                "the task asks another reasoning effort than `run.reasoning.effort: {word}`; \
                 nothing was sent"
            ),
        });
    }
    input.reasoning_effort = Some(level);
    Ok(input)
}

/// The API call's receipt: the protocol, the model and level sent through
/// the request body, and the responder the answer itself named.
pub(crate) fn stamp_api(
    out: InferOutput,
    requirement: &AccessRequirement,
    requested: String,
    wire_model: Option<String>,
) -> InferOutput {
    let responder = out.response.gen_ai.response_model.clone();
    let model = SelectedValue::new()
        .requested(Some(requested))
        .transmitted(Some("model".into()), wire_model);
    let level = requirement
        .effort
        .as_deref()
        .and_then(ReasoningEffort::parse)
        .map(|level| level.word().to_owned());
    let effort = SelectedValue::new()
        .requested(requirement.effort.clone())
        .transmitted(level.as_ref().map(|_| "reasoning_effort".into()), level);
    let evidence = SelectionEvidence::new(Some(AccessProtocol::Api))
        .with_model(model)
        .with_effort(effort)
        .with_responder(responder, "api_response");
    out.with_selection(Some(evidence))
}

/// The direct one-shot's gate: it never satisfies `acp`, and it carries
/// the declared effort only to have the seat refuse it before spawning.
#[cfg(feature = "access-harness")]
pub(crate) fn direct_one_shot(
    requirement: Option<&AccessRequirement>,
    seat: &str,
) -> Result<Option<String>, VerbInferError> {
    let Some(requirement) = requirement else {
        return Ok(None);
    };
    if requirement.effective_protocol() == Some(AccessProtocol::Acp) {
        return Err(VerbInferError::HarnessAccess {
            detail: format!(
                "`{seat}` would serve this `infer:` through its direct one-shot, which never \
                 satisfies `run.access.protocol: acp` (a declared `run.access.profile` selects \
                 it too); nothing was sent"
            ),
        });
    }
    no_profile(requirement, &format!("the direct `{seat}` one-shot"))?;
    unbound_tier(requirement, &format!("the direct `{seat}` one-shot"))?;
    Ok(requirement.effort.clone())
}

/// The direct one-shot's receipt: no protocol, the requested model, and
/// the responder its CLI named (a report, not a proof). A requested effort
/// is recorded like the ACP path's (#2372): the value asked, and the flag and
/// value the command carried; a one-shot reads nothing back, so nothing is
/// configured.
#[cfg(feature = "access-harness")]
pub(crate) fn direct_evidence(
    requested: &str,
    effort: Option<&str>,
    outcome: &nika_harness::HarnessInferOutcome,
) -> SelectionEvidence {
    let evidence = SelectionEvidence::new(None)
        .with_model(SelectedValue::new().requested(Some(requested.to_owned())))
        .with_responder(outcome.observed_model.clone(), "cli_reported");
    match effort {
        Some(effort) => evidence.with_effort(
            SelectedValue::new()
                .requested(Some(effort.to_owned()))
                .transmitted(
                    outcome.effort_option.clone(),
                    outcome.transmitted_effort.clone(),
                ),
        ),
        None => evidence,
    }
}

/// Whether the workflow declares the ACP protocol, or a named profile, which selects it: its
/// `infer:` then rides the route's ACP one-shot, never the direct CLI one.
#[cfg(feature = "access-harness")]
pub(crate) fn declares_acp(requirement: Option<&AccessRequirement>) -> bool {
    requirement.is_some_and(|r| r.effective_protocol() == Some(AccessProtocol::Acp))
}

/// The ACP one-shot's receipt, from what the client sent and read back —
/// the law of the `agent:` receipt on the same session: an ACK without an
/// echoed value is no read-back (`configured: null` beside its
/// `accepted_request` evidence), and the responder stays unknown (an ACP
/// prompt result names none).
#[cfg(feature = "access-harness")]
pub(crate) fn acp_evidence(
    requirement: &AccessRequirement,
    requested_model: &str,
    outcome: &nika_kernel::ai::harness::HarnessOutcome,
) -> SelectionEvidence {
    let source = outcome
        .observed_model_source
        .map(nika_kernel::ai::harness::ModelProvenance::as_str);
    let configured = (outcome.observed_model.clone(), source);
    session_evidence(requirement, requested_model, configured, &outcome.selection)
}

/// The receipt of a route whose session refused the selection before its prompt, from what the
/// client had sent it and what it reported back (`HarnessError::Selection` with its selection),
/// by the law of [`acp_evidence`]. `None` for any other failure, and for a refusal that came
/// before any session was configured.
#[cfg(feature = "access-harness")]
pub(crate) fn refused_evidence(
    requirement: &AccessRequirement,
    requested_model: &str,
    err: &nika_kernel::ai::harness::HarnessError,
) -> Option<SelectionEvidence> {
    let nika_kernel::ai::harness::HarnessError::Selection {
        selection: Some(selection),
        ..
    } = err
    else {
        return None;
    };
    let source =
        (selection.configured_model_source).map(nika_kernel::ai::harness::ModelProvenance::as_str);
    let configured = (selection.configured_model.clone(), source);
    Some(session_evidence(
        requirement,
        requested_model,
        configured,
        selection,
    ))
}

/// The receipt of one ACP session from what the client sent (`selection`) and the model it read
/// back with how it was learned (`configured`).
#[cfg(feature = "access-harness")]
fn session_evidence(
    requirement: &AccessRequirement,
    requested_model: &str,
    (configured, source): (Option<String>, Option<&'static str>),
    selection: &nika_kernel::ai::harness::HarnessSelection,
) -> SelectionEvidence {
    let configured = configured.filter(|_| source != Some("accepted_request"));
    let model = SelectedValue::new()
        .requested(Some(requested_model.to_owned()))
        .transmitted(
            selection.model_option.clone(),
            selection.transmitted_model.clone(),
        )
        .configured(configured, source.map(str::to_owned));
    let effort = SelectedValue::new()
        .requested(requirement.effort.clone())
        .transmitted(
            selection.effort_option.clone(),
            selection.transmitted_effort.clone(),
        )
        .configured(
            selection.configured_effort.clone(),
            selection
                .configured_effort_source
                .map(|source| source.as_str().to_owned()),
        );
    let tier = requirement.service_tier.map(|tier| {
        // Only when the file declared a tier: the word asked, what the session offered for
        // its speed option, the native value sent and the one read back. The tier a turn
        // carried and the tier that served it are not facts an ACP session states.
        ServiceTierEvidence::new(tier)
            .offered(
                selection.service_tier_option.clone(),
                selection.offered_service_tier.clone(),
            )
            .transmitted(selection.transmitted_service_tier.clone())
            .configured(
                selection.configured_service_tier.clone(),
                selection
                    .configured_service_tier_source
                    .map(|source| source.as_str().to_owned()),
            )
    });
    SelectionEvidence::new(Some(AccessProtocol::Acp))
        .with_model(model)
        .with_effort(effort)
        .with_changes(selection.changed_mid_turn.clone())
        .with_service_tier(tier)
        .with_profile(requirement.profile.clone().map(|profile| {
            // Only when the file named a profile: the name asked, the seat's control and the
            // name sent, and the name the session reported, where it reports one.
            SelectedValue::new()
                .requested(Some(profile))
                .transmitted(
                    selection.profile_option.clone(),
                    selection.transmitted_profile.clone(),
                )
                .configured(
                    selection.configured_profile.clone(),
                    selection
                        .configured_profile_source
                        .map(|source| source.as_str().to_owned()),
                )
        }))
}

/// The declared service tier as the word the session request carries.
#[cfg(feature = "access-harness")]
pub(crate) fn requested_tier(requirement: Option<&AccessRequirement>) -> Option<String> {
    let tier = requirement.and_then(|r| r.service_tier)?;
    Some(tier.as_str().to_owned())
}
