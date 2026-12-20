// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The workflow's authored access selection on the `agent` verb.
//!
//! On a harness seat the native effort travels to the session, which
//! applies it through its own reasoning option and reads it back before
//! the prompt (`nika-harness`); the receipt keeps what was asked, sent and
//! read back apart, and the responder stays unknown (an ACP prompt result
//! names none). On the native loop the effort becomes every turn's exact
//! request level, or refuses before the first call — no alias, ever.
//!
//! A declared service tier travels the same way on a seat: the session binds
//! the word to its adapter's own speed option after the effort, or refuses.
//! The native loop binds no speed control, so it refuses a declared tier
//! before its first call.
//!
//! A named profile is the application's own: the seat's spawner applies it
//! at launch, or refuses, and the receipt keeps the name requested and sent.
//! The native loop runs no application, so it refuses a named profile before
//! its first call.

use nika_kernel::ai::harness::{HarnessError, HarnessSelection, ModelProvenance};
use nika_kernel::ai::provider::ReasoningEffort;
use nika_types::access::{
    AccessProtocol, AccessRequirement, SelectedValue, SelectionEvidence, ServiceTierEvidence,
};

use crate::VerbAgentError;

/// The declared effort as the native loop's exact request level. A declared
/// service tier refuses here: this API loop binds no speed control, and a
/// strict selection is never dropped.
pub(crate) fn native_level(
    requirement: Option<&AccessRequirement>,
) -> Result<Option<ReasoningEffort>, VerbAgentError> {
    if let Some(profile) = requirement.and_then(|r| r.profile.as_deref()) {
        return Err(VerbAgentError::InvalidParam {
            param: "profile",
            detail: format!(
                "`run.access.profile: {profile}` runs only on an agent application reached over \
                 `acp`, and this API route runs none (declare the application's seat, such as \
                 `run.access.via: antigravity`, or remove the key); no model call was made"
            ),
        });
    }
    if let Some(tier) = requirement.and_then(|r| r.service_tier) {
        return Err(VerbAgentError::InvalidParam {
            param: "service_tier",
            detail: format!(
                "`run.access.service_tier: {tier}` cannot ride this API route: no speed control \
                 is bound for it (declare an agent seat that offers one, or remove the key to \
                 keep the route's own tier); no model call was made"
            ),
        });
    }
    let Some(word) = requirement.and_then(|r| r.effort.as_deref()) else {
        return Ok(None);
    };
    ReasoningEffort::parse(word)
        .map(Some)
        .ok_or_else(|| VerbAgentError::InvalidParam {
            param: "reasoning_effort",
            detail: format!(
                "`run.reasoning.effort: {word}` is not a level this API route carries (low · \
                 high · max are its exact words); no model call was made"
            ),
        })
}

/// The native loop's receipt: the API protocol, the requested model and
/// the exact level every turn carried (the wire refuses an unqualified
/// one before a byte leaves). No read-back exists on an API.
pub(crate) fn native_evidence(
    requirement: &AccessRequirement,
    requested_model: Option<String>,
) -> SelectionEvidence {
    let level = requirement
        .effort
        .as_deref()
        .and_then(ReasoningEffort::parse)
        .map(|level| level.word().to_owned());
    SelectionEvidence::new(Some(AccessProtocol::Api))
        .with_model(SelectedValue::new().requested(requested_model))
        .with_effort(
            SelectedValue::new()
                .requested(requirement.effort.clone())
                .transmitted(level.as_ref().map(|_| "reasoning_effort".into()), level),
        )
}

/// The ACP session's receipt, from what the client sent and read back.
pub(crate) fn harness_evidence(
    requirement: &AccessRequirement,
    requested_model: Option<String>,
    configured_model: Option<String>,
    model_source: Option<&'static str>,
    selection: &HarnessSelection,
) -> SelectionEvidence {
    // An ACK without an echoed value is not a read-back: the model then
    // stays `configured: null` beside its `accepted_request` evidence.
    let configured_model = configured_model.filter(|_| model_source != Some("accepted_request"));
    let model = SelectedValue::new()
        .requested(requested_model)
        .transmitted(
            selection.model_option.clone(),
            selection.transmitted_model.clone(),
        )
        .configured(configured_model, model_source.map(str::to_owned));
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
    SelectionEvidence::new(Some(AccessProtocol::Acp))
        .with_model(model)
        .with_effort(effort)
        .with_changes(selection.changed_mid_turn.clone())
        .with_service_tier(tier_evidence(requirement, selection))
        .with_profile(profile_evidence(requirement, selection))
}

/// The named-profile block of the receipt, only when the file named a profile: the name
/// asked, the seat's own control it travelled through and the name sent, and the name the
/// session reported with how it was learned. A session that reports none (Antigravity
/// 1.5.23) leaves the profile requested, never confirmed.
pub(crate) fn profile_evidence(
    requirement: &AccessRequirement,
    selection: &HarnessSelection,
) -> Option<SelectedValue> {
    let profile = requirement.profile.clone()?;
    Some(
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
            ),
    )
}

/// The declared service tier as the word the session request carries.
#[cfg(feature = "access-harness")]
pub(crate) fn requested_tier(requirement: Option<&AccessRequirement>) -> Option<String> {
    let tier = requirement.and_then(|r| r.service_tier)?;
    Some(tier.as_str().to_owned())
}

/// The service-tier block of the receipt, only when the file declared a tier:
/// the word asked, what the session offered for its speed option, the native
/// value sent and the one read back. The tier a turn carried and the tier
/// that served it are not facts an ACP session states, so they stay unknown.
fn tier_evidence(
    requirement: &AccessRequirement,
    selection: &HarnessSelection,
) -> Option<ServiceTierEvidence> {
    let tier = requirement.service_tier?;
    Some(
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
            ),
    )
}

/// The receipt of a route whose session refused the selection before its prompt, from what the
/// client had sent it and what it reported back ([`HarnessError::Selection`] with its selection):
/// the file's words, what was sent and what the session confirmed, apart (spec 01 §run · « Four
/// facts », kept for each route tried). `None` for any other failure, and for a refusal that
/// came before any session was configured.
pub(crate) fn refused_evidence(
    requirement: &AccessRequirement,
    requested_model: Option<String>,
    err: &HarnessError,
) -> Option<SelectionEvidence> {
    let HarnessError::Selection {
        selection: Some(selection),
        ..
    } = err
    else {
        return None;
    };
    let source = selection
        .configured_model_source
        .map(ModelProvenance::as_str);
    Some(harness_evidence(
        requirement,
        requested_model,
        selection.configured_model.clone(),
        source,
        selection,
    ))
}
