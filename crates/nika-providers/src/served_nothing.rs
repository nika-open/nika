// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Whether a failed model call served nothing (spec 01 §run · Declared alternatives), the one
//! question asked before the next route of a `fallback:` list takes the task's place, and the
//! closed class it records (spec 17 §Routes tried), read from the kernel's typed failures; the
//! runtime asks it of each verb's error. Anything this module cannot place in a class
//! hands nothing over: the same work is never paid twice, and text in the prompt never chooses
//! the route.
//!
//! - On a seat, a route served nothing only when it was refused before its prompt was sent.
//!   The engine knows that for sure of one failure: its own judgment of the session's offer
//!   against the selection, made before any prompt ([`HarnessError::Selection`], a model, an
//!   effort, a tier or a profile the session does not offer or hold): `not_offered`. The same
//!   selection not held once a prompt of the task went out ([`HarnessError::SelectionAfterPrompt`]:
//!   the agent moved it during its turn, or a re-ask's session refused it) came once work
//!   began, and hands nothing over. Every other seat failure (a lost sign-in, a refused request,
//!   a session that died, a turn the adapter failed) may come after the prompt, so it hands
//!   nothing over.
//! - Whatever a failure served, its task changes route only as a retry starts
//!   ([`unless_stopped`]): never once the run stopped, never past a replay veto on a request
//!   that went out.
//! - On an API route, only the task's FIRST request may hand over: no round-trip of the attempt
//!   answered before it (no round-trip of the attempt answered, no meter, at most the one
//!   dispatch that failed). Its answer is read by the provider's typed error on the status the
//!   provider documents for it ([`typed`]), never by a status or its words alone: a billing
//!   refusal, a spent quota, a rate limit, a refused credential, a credential that lacks a
//!   permission, a model the route does not serve. An untyped 4xx, a 5xx, an overload, a
//!   refusal about the content of the request, an error a stream carried, a timeout and a lost
//!   connection hand nothing over.

use nika_kernel::ai::harness::HarnessError;
use nika_kernel::ai::provider::{ProviderError, ProviderHttpError};
use nika_types::access::{RouteLeft, RouteLeftAt};
use nika_types::cost::SpendOnFailure;

/// A seat's failure: its session refused before the prompt, as the engine judged its offer.
#[must_use]
pub fn seat(err: &HarnessError) -> Option<(RouteLeft, RouteLeftAt)> {
    matches!(err, HarnessError::Selection { .. })
        .then_some((RouteLeft::NotOffered, RouteLeftAt::Session))
}

/// `served`, kept only while the run lets the task change route, as it lets a retry start
/// (01 « When none does »): never once the run `stopped` (the operator cancelled, a changed world
/// stopped it, or its cost cap tripped), and never past a replay veto (`replay_forbidden`: an
/// effect may have happened) on a request that went out. A route refused before anything was
/// sent on it (`at: session`) carries a veto only as « the same route refuses again ».
#[must_use]
pub fn unless_stopped(
    served: Option<(RouteLeft, RouteLeftAt)>,
    (stopped, replay_forbidden): (bool, bool),
) -> Option<(RouteLeft, RouteLeftAt)> {
    served.filter(|&(_, at)| !stopped && (!replay_forbidden || at == RouteLeftAt::Session))
}

/// An API route's failure, when it is the task's first request on the route, refused before
/// any content by an answer the route types.
#[must_use]
pub fn first_request(
    err: &ProviderError,
    spend: &SpendOnFailure,
) -> Option<(RouteLeft, RouteLeftAt)> {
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
/// status the provider documents for it, the first entry of the table that matches either word.
/// A word the kernel's closed vocabulary does not carry never reaches here (`OpenAI`'s spend and
/// usage limits), and a region refusal its provider documents by status and message alone names
/// no word. The pair rules out what only looks typed:
///
/// - an in-band error a stream carries once content began, which a wire files under a status of
///   its own making (`400` for an Anthropic `rate_limit_error` event);
/// - a word the engine stamps from a status alone (`credit_balance_exhausted` on any `402`) or
///   from the provider's prose (`key_limit_reached`);
/// - `not_found_error`, which names a model or an endpoint alike.
///
/// None of those hands over.
#[must_use]
pub fn typed(details: &ProviderHttpError) -> Option<RouteLeft> {
    const TYPED: [(u16, &str, RouteLeft); 7] = [
        // An exhausted prepaid balance. Evidence (checked 2026-12-20): `OpenAI`'s API error table
        // lists « 429 - Credit balance exhausted », code `credit_balance_exhausted`, « Your
        // organization has no prepaid credits remaining », and notes that the broader
        // `error.type` of a billing error can still be `insufficient_quota`: so this row comes
        // before the quota word, and its code names the class.
        (429, "credit_balance_exhausted", RouteLeft::Billing),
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
mod tests;
