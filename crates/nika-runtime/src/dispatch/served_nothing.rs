// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Whether a failed model call served nothing (spec 01 §run · Declared alternatives), the one
//! question asked before the next route of a `fallback:` list takes the task's place, and the
//! closed class it records (spec 17 §Routes tried). Anything this module cannot place in a class
//! hands nothing over: the same work is never paid twice, and text in the prompt never chooses
//! the route.
//!
//! - On a seat, a route served nothing only when it was refused before its prompt was sent.
//!   The engine knows that for sure of one failure: its own judgment of the session's offer
//!   against the selection, made before any prompt ([`HarnessError::Selection`], a model, an
//!   effort, a tier or a profile the session does not offer or hold): `not_offered`. Every other
//!   seat failure (a lost sign-in, a refused request, a session that died, a turn the adapter
//!   failed) may come after the prompt, so it hands nothing over. A turn the route documents as
//!   not run has no typed failure the verb tells apart yet.
//! - On an API route, only the task's FIRST request may hand over: no round-trip of the attempt
//!   answered before it (no round-trip of the attempt answered, no meter, at most the one
//!   dispatch that failed). Its answer is read by the provider's typed error on the status the
//!   provider documents for it ([`typed`]), never by a status or its words alone: a spent quota,
//!   a rate limit, a refused credential, a credential that lacks a permission, a model the route
//!   does not serve. An untyped 4xx, a 5xx, an overload, a refusal about the content of the
//!   request, an error a stream carried, a timeout and a lost connection hand nothing over.

use nika_kernel::ai::harness::HarnessError;
use nika_kernel::ai::provider::{ProviderError, ProviderHttpError};
use nika_types::access::{RouteLeft, RouteLeftAt};
use nika_types::cost::SpendOnFailure;
use nika_verb_agent::VerbAgentError;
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
/// its loop's first request was refused (the spend of the turns that ran before it is empty).
pub(super) fn agent(err: &VerbAgentError) -> Option<(RouteLeft, RouteLeftAt)> {
    match err {
        VerbAgentError::Harness { source, .. } => seat(source),
        VerbAgentError::Inference { source, spend } => first_request(source, spend),
        _ => None,
    }
}

/// A seat's failure: its session refused before the prompt, as the engine judged its offer.
fn seat(err: &HarnessError) -> Option<(RouteLeft, RouteLeftAt)> {
    matches!(err, HarnessError::Selection { .. })
        .then_some((RouteLeft::NotOffered, RouteLeftAt::Session))
}

/// An API route's failure, when it is the task's first request on the route, refused before
/// any content by an answer the route types.
fn first_request(err: &ProviderError, spend: &SpendOnFailure) -> Option<(RouteLeft, RouteLeftAt)> {
    let answered = spend.usage.input_tokens > 0
        || spend.usage.output_tokens > 0
        || spend.tools_cost_usd.is_some()
        || !spend.tools_unpriced.is_empty()
        || spend.inference_calls.len() > 1
        || err.inference_calls().len() > 1;
    if answered {
        return None;
    }
    match err.unobserved() {
        ProviderError::HttpResponse { details } => typed(details),
        _ => None,
    }
    .map(|class| (class, RouteLeftAt::FirstRequest))
}

/// The class a provider's typed refusal names: one word of the closed vocabulary its error code
/// and type carry ([`ProviderHttpError::code`], [`ProviderHttpError::error_type`]), on the very
/// status the provider documents for it. The pair rules out what only looks typed:
///
/// - an in-band error a stream carries once content began, which a wire files under a status of
///   its own making (`400` for an Anthropic `rate_limit_error` event);
/// - a word the engine stamps from a status alone (`credit_balance_exhausted` on any `402`) or
///   from the provider's prose (`key_limit_reached`);
/// - `not_found_error`, which names a model or an endpoint alike.
///
/// None of those hands over.
pub(crate) fn typed(details: &ProviderHttpError) -> Option<RouteLeft> {
    const TYPED: [(u16, &str, RouteLeft); 6] = [
        (429, "insufficient_quota", RouteLeft::Quota),
        (429, "rate_limit_exceeded", RouteLeft::RateLimited),
        (429, "rate_limit_error", RouteLeft::RateLimited),
        (401, "invalid_api_key", RouteLeft::SignedOut),
        (401, "authentication_error", RouteLeft::SignedOut),
        (403, "permission_error", RouteLeft::Permission),
    ];
    if details.status() == 404 && details.code() == Some("model_not_found") {
        return Some(RouteLeft::NotOffered);
    }
    let words = [details.code(), details.error_type()];
    TYPED.into_iter().find_map(|(status, word, class)| {
        (details.status() == status && words.contains(&Some(word))).then_some(class)
    })
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::panic)]
mod tests;
