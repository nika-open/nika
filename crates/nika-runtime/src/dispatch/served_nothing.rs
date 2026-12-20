// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Whether a failed `infer:` or `agent:` dispatch served nothing (spec 01 §run · Declared
//! alternatives), asked of each verb's error; the classes and the rules that place a failure in
//! one are [`nika_providers::served_nothing`]'s. Anything it cannot place hands nothing over.

use nika_providers::served_nothing::{first_request, seat};
use nika_types::access::{RouteLeft, RouteLeftAt};
use nika_verb_agent::{AgentEvent, VerbAgentError};

use crate::agent_events::BufferingObserver;
use nika_verb_infer::VerbInferError;

/// The class of an `infer:` failure that served nothing, and when its route was left.
pub(super) fn infer(err: &VerbInferError) -> Option<(RouteLeft, RouteLeftAt)> {
    match err {
        VerbInferError::Harness { source } => seat(source),
        VerbInferError::ProviderCall { source, spend } => first_request(source, spend),
        _ => None,
    }
}

/// The class of an `agent:` failure that served nothing: its seat refused before the prompt, or
/// its loop's first request was refused (the spend of the turns that ran before it is empty),
/// and the attempt's events from `start` on show no request ([`AgentEvent::shows_a_request`]).
pub(super) fn agent(
    err: &VerbAgentError,
    (events, start): (&BufferingObserver, usize),
) -> Option<(RouteLeft, RouteLeftAt)> {
    if events.any_since(start, AgentEvent::shows_a_request) {
        return None;
    }
    match err {
        VerbAgentError::Harness { source, .. } => seat(source),
        VerbAgentError::Inference { source, spend } => first_request(source, spend),
        _ => None,
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::panic)]
mod tests;
