// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The System One wire (`typesafe` · stdlib/providers §`typesafe`): one bounded choice per
//! request, in the shared wire form of [`crate::system_one`].
//!
//! A decision model answers only [`ResponseFormat::Choice`] (spec 02 §Classification); any other
//! request is refused before a byte leaves. The request is one choice question: its
//! instructions are the task's `system:` when set, else a fixed sentence; its state is
//! `{ "input": <prompt> }`; its criteria are the task's options, then `none` with the criterion
//! « none of the other options fits » (the service has no « none » of its own). The reply becomes
//! one JSON text `{ choice, probabilities, confidence }`, each number as the service reported it
//! or `null`. A refusal is read by the closed reason its body names, never by its words. The key
//! rides only in the `Authorization` header, and no redirect is followed.

use std::collections::BTreeMap;

use bytes::Bytes;
use nika_kernel::ai::provider::{
    ChoiceFormat, ContentBlock, InferRequest, InferResponse, ProviderError, ResponseFormat, Role,
    StopReason, TokenUsage, UsageCompleteness,
};
use nika_kernel::http::{HttpPostDyn, HttpRequest};
use nika_types::classify::{NONE_CRITERION, NONE_KEY};
use serde_json::{Map, Value, json};

use crate::registry::ResolvedProvider;
use crate::system_one::{self, Refusal};

/// The id of the one question a request asks (never shown to the model).
const QUESTION: &str = "classify";

/// The instructions of a task that sets no `system:`.
const INSTRUCTIONS: &str =
    "Read the input in the state and choose the one option whose criterion it fits.";

/// One round-trip: the choice asked, its answer read.
pub(crate) async fn infer_routed<H>(
    rp: &ResolvedProvider<H>,
    request: InferRequest,
    route: &mut Option<crate::retry::BillingRoute>,
    call: &mut Option<nika_types::cost::InferenceCall>,
) -> Result<InferResponse, ProviderError>
where
    H: HttpPostDyn + Send + Sync + 'static,
{
    let ResponseFormat::Choice(choice) = &request.response_format else {
        return Err(ProviderError::Other {
            reason: format!(
                "`{}/{}` is a decision model: it answers only a bounded question ({})",
                rp.profile.id,
                rp.wire_model(),
                nika_types::classify::DECISION_ANSWERS
            ),
        });
    };
    super::reasoning::unsupported(&request, rp.profile.id, rp.wire_model())?;
    let key = rp.key.as_ref().ok_or_else(|| ProviderError::AuthFailed {
        reason: "typesafe requires an API key".to_owned(),
    })?;
    let body = body(rp.wire_model(), &request, choice);
    let target = format!("{}{}", rp.base_url.trim_end_matches('/'), system_one::PATH);
    let mut http_req = HttpRequest::post(target.clone());
    let mut headers = BTreeMap::new();
    headers.insert(
        "authorization".to_owned(),
        format!("Bearer {}", key.expose()),
    );
    headers.insert("content-type".to_owned(), "application/json".to_owned());
    http_req.headers = headers;
    http_req.body = Some(Bytes::from(serde_json::to_vec(&body).map_err(|e| {
        ProviderError::Other {
            reason: format!("typesafe request did not serialize: {e}"),
        }
    })?));
    http_req.timeout = super::transport_deadline(&request, false);
    // A redirect would send the prompt, the criteria and the key to another place: the 3xx is
    // the answer, read as a refusal, as on the compiler's seat.
    http_req.follow_redirects = false;
    let http = rp.http.as_ref().ok_or_else(|| ProviderError::Other {
        reason: "system-one wire reached without an http effect (registry bug)".to_owned(),
    })?;
    *call = Some(nika_types::cost::InferenceCall::new());
    if let Some(c) = call {
        c.requested_endpoint =
            crate::retry::BillingRoute::new(rp.profile.id.into(), rp.wire_model.clone(), target)
                .map(|r| r.endpoint);
    }
    crate::dispatch_journal::sent(call.as_ref());
    let resp = http
        .post(http_req)
        .await
        .map_err(|e| super::map_http_err(&e))?;
    *route = crate::retry::BillingRoute::new(
        rp.profile.id.into(),
        rp.wire_model.clone(),
        resp.final_url.clone(),
    );
    crate::retry::record(call, route.as_ref(), None, None);
    if let Some(refused) = system_one::refusal(resp.status, &resp.body) {
        let retry_after = resp.headers.get("retry-after").map(String::as_str);
        return Err(super::naming_the_key(
            rp,
            refusal_error(refused, retry_after),
        ));
    }
    let response = answer(&resp.body)?;
    crate::retry::record(call, route.as_ref(), Some(&response), None);
    Ok(response)
}

/// The body of the one choice question a classification asks.
fn body(model: &str, request: &InferRequest, choice: &ChoiceFormat) -> Value {
    let text = |role: Role| {
        request
            .messages
            .iter()
            .filter(|m| m.role == role)
            .flat_map(|m| &m.content)
            .filter_map(|block| match block {
                ContentBlock::Text { text } => Some(text.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("\n\n")
    };
    let system = text(Role::System);
    let instructions = if system.is_empty() {
        INSTRUCTIONS.to_owned()
    } else {
        system
    };
    let mut criteria: Map<String, Value> = choice
        .options
        .iter()
        .map(|(key, criterion)| (key.clone(), Value::String(criterion.clone())))
        .collect();
    if choice.none {
        criteria.insert(
            NONE_KEY.to_owned(),
            Value::String(NONE_CRITERION.to_owned()),
        );
    }
    system_one::choice_request(
        model,
        QUESTION,
        &instructions,
        &json!({ "input": text(Role::User) }),
        &criteria,
    )
}

/// A refusal by its closed reason, never by the body's words: a capacity refusal is an
/// overflow, any other the status's own class (a rate limit stays transient).
fn refusal_error(refused: Refusal, retry_after: Option<&str>) -> ProviderError {
    match refused {
        Refusal::Capacity { .. } => ProviderError::ContextOverflow {
            limit: None,
            details: None,
        },
        Refusal::Invalid { status } => ProviderError::Api {
            status,
            message: refused.to_string(),
        },
        Refusal::Status(status) => super::status_error(status, b"", retry_after, None),
    }
}

/// The service's answer as one JSON text `{ choice, probabilities, confidence }`, its numbers
/// passed through exactly as reported (`null` when absent) so the verb judges them against the
/// options offered, with the usage it reported (the input is billed, the output free).
fn answer(body: &[u8]) -> Result<InferResponse, ProviderError> {
    let parsed: Value = serde_json::from_slice(body).map_err(|e| ProviderError::Other {
        reason: format!("typesafe response is not JSON: {e}"),
    })?;
    let reply = system_one::choice_reply(&parsed, QUESTION)
        .map_err(|reason| ProviderError::Other { reason })?;
    let reported = &parsed["answers"][QUESTION];
    let field = |name: &str| reported.get(name).cloned().unwrap_or(Value::Null);
    let text = json!({
        "choice": reply.choice,
        "probabilities": field("probabilities"),
        "confidence": field("confidence"),
    })
    .to_string();
    let usage = TokenUsage::new(
        reply.usage.input_tokens.unwrap_or(0),
        reply.usage.output_tokens.unwrap_or(0),
    );
    let mut response = InferResponse::new(
        vec![ContentBlock::Text { text }],
        usage,
        StopReason::EndTurn,
    );
    // The input is the one priced meter (the output is free): its count is the whole bill, and a
    // response that reports none leaves the spend unknown.
    response.usage_reported = reply.usage.input_tokens.is_some();
    if response.usage_reported {
        response.usage_completeness = UsageCompleteness::Complete;
    }
    response.finish_reason_raw = Some("choice".to_owned());
    response.gen_ai.response_model = Some(reply.model);
    Ok(response)
}

#[cfg(test)]
mod tests;
