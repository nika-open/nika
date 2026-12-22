// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The one refusal this wire answers itself. A Claude model with preserved thinking refuses a
//! thinking block sent back after the instructions, the tools or an earlier message changed, and
//! the engine makes such changes: the typed re-ask of a final `agent:` answer carries no tool, a
//! session shortens its history. Anthropic's page « Fix a thinking block bound to a different
//! conversation » (read 2026-12-22) says to recognise the error by its message, since no error
//! code names it, and to send the request once more asking the API to leave those blocks out.

use bytes::Bytes;
use nika_kernel::ai::provider::ProviderError;
use nika_kernel::http::HttpRequest;
use serde_json::{Value, json};

use crate::registry::ResolvedProvider;

/// The part of the error's message Anthropic says to match: the rest of it can change.
const BOUND_ELSEWHERE: &str = "is bound to a different conversation";
/// The beta header that lets a request carry `thinking.block_binding`.
const BLOCK_BINDING_BETA: &str = "thinking-binding-controls-2026-08-01";

/// The request to send once more after Anthropic answered `sent` with `refused`: the same one,
/// asking the API to leave out the thinking blocks that no longer match their conversation (it
/// keeps the others). `None` for any other error, on an operator-pointed endpoint, for a
/// `block_binding` the author wrote, and for a `thinking` other than adaptive, on which the API
/// refuses the setting: `refused` is then the caller's error, as is the second answer's.
///
/// A narrow exception to the rule that a provider's prose is never classified: it reads one
/// phrase, from the provider's own endpoint, on a request it refused.
pub(super) fn left_out(
    rp: &ResolvedProvider<impl Sized>,
    mut sent: HttpRequest,
    refused: &ProviderError,
) -> Option<HttpRequest> {
    let ProviderError::HttpResponse { details } = refused else {
        return None;
    };
    let says = details.message().unwrap_or_default();
    if details.status() != 400
        || !says.contains(BOUND_ELSEWHERE)
        || rp.base_url != rp.profile.base_url
    {
        return None;
    }
    let mut body: Value = serde_json::from_slice(sent.body.as_deref()?).ok()?;
    // The models that run this check think adaptively when a request names no `thinking`.
    let thinking = body
        .as_object_mut()?
        .entry("thinking")
        .or_insert_with(|| json!({"type": "adaptive"}))
        .as_object_mut()?;
    if thinking.get("type").and_then(Value::as_str) != Some("adaptive")
        || thinking.contains_key("block_binding")
    {
        return None;
    }
    thinking.insert(
        "block_binding".to_owned(),
        json!({"prefix_mismatch_behavior": "drop_block"}),
    );
    sent.body = Some(Bytes::from(serde_json::to_vec(&body).ok()?));
    sent.headers
        .insert("anthropic-beta".to_owned(), BLOCK_BINDING_BETA.to_owned());
    Some(sent)
}

#[cfg(test)]
mod tests;
