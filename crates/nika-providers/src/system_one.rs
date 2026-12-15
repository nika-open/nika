// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The System One wire form shared by every engine door that asks the `TypeSafe` decision
//! service (`POST /v1/systemone`), without any transport: the body of one choice question, the
//! reading of one answer by its id, the usage a response reports and the refusal its body names.
//! It sits in the provider layer so both the runtime's `typesafe` provider (an `infer:` with
//! `classify:` · spec 02 §Classification) and the compiler's decision seat (`nika-compile-seats`,
//! which re-exports it at `decide::system_one`) read the service in one voice. Nothing here opens
//! a connection, holds a credential or decides a retry.
//!
//! A refusal is read by the closed reason its body names, never by its words ([`refusal`]):
//! `max_tokens_exceeded` is the service's one capacity signal, and the same HTTP 400 also
//! carries an invalid request (`api_usage_error`), so a status alone never says capacity.

use std::collections::BTreeMap;

use serde_json::{Map, Value, json};

/// The path of the service's one endpoint, after its base URL.
pub const PATH: &str = "/v1/systemone";

/// The `detail.error_type` of a request the service refuses as more tokens than the model's
/// context holds (HTTP 400 on `jev-1.13.0`, no numbers: the documented capacities are 64k tokens
/// per request and 32k for the state with the longest question, and the code names neither).
const MAX_TOKENS: &str = "max_tokens_exceeded";

/// The `detail.error_type` of a request the service refuses as invalid (HTTP 400 on
/// `jev-1.13.0`, where the API reference documents 422 for a body that fails validation).
const INVALID: &str = "api_usage_error";

/// Why one non-success System One response answered no question, as far as its body names a
/// closed reason: never its words, which may reflect the request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Refusal {
    /// More tokens than the model's context holds (`max_tokens_exceeded`): the only refusal that
    /// the same questions asked in smaller requests may avoid. It does not say which documented
    /// capacity was exceeded, so it never says a smaller request will fit.
    Capacity {
        /// The response status.
        status: u16,
    },
    /// An invalid request (`api_usage_error`): asking it again, whole or in parts, cannot cure it.
    Invalid {
        /// The response status.
        status: u16,
    },
    /// Any other non-success response, whatever its body: its status alone.
    Status(u16),
}

impl Refusal {
    /// The status of the response.
    #[must_use]
    pub const fn status(&self) -> u16 {
        match self {
            Self::Capacity { status } | Self::Invalid { status } | Self::Status(status) => *status,
        }
    }

    /// The journal's word: `capacity` · `invalid` · `status`.
    #[must_use]
    pub const fn word(&self) -> &'static str {
        match self {
            Self::Capacity { .. } => "capacity",
            Self::Invalid { .. } => "invalid",
            Self::Status(_) => "status",
        }
    }

    /// The refusal a response of `status` makes, its body already parsed (`None` when it is not
    /// JSON), by the closed reason a 4xx body names in `detail.error_type`; `None` for a success.
    #[must_use]
    pub fn of(status: u16, parsed: Option<&Value>) -> Option<Self> {
        if (200..300).contains(&status) {
            return None;
        }
        let named = parsed.and_then(|body| body["detail"]["error_type"].as_str());
        Some(match named {
            Some(MAX_TOKENS) if (400..500).contains(&status) => Self::Capacity { status },
            Some(INVALID) if (400..500).contains(&status) => Self::Invalid { status },
            _ => Self::Status(status),
        })
    }
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let status = self.status();
        match self {
            Self::Capacity { .. } => write!(
                f,
                "typesafe http status {status}: {MAX_TOKENS}, the request reads more tokens than the model's context holds"
            ),
            Self::Invalid { .. } => write!(
                f,
                "typesafe http status {status}: {INVALID}, the service refused the request as invalid"
            ),
            Self::Status(_) => write!(f, "typesafe http status {status}"),
        }
    }
}

/// The refusal one response (`status`, `body`) makes, by the closed reason a 4xx body names in
/// `detail.error_type`; `None` for a success.
#[must_use]
pub fn refusal(status: u16, body: &[u8]) -> Option<Refusal> {
    let parsed = serde_json::from_slice::<Value>(body).ok();
    Refusal::of(status, parsed.as_ref())
}

/// What one request's response reported it used, counted once per physical request, never per
/// question: `None` when it did not say.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Usage {
    /// Reported input tokens.
    pub input_tokens: Option<u64>,
    /// Reported output tokens.
    pub output_tokens: Option<u64>,
    /// The service's reported billing units — never relabelled as input tokens.
    pub billing_units: Option<u64>,
}

impl Usage {
    /// A usage from its three counts, each `None` when unreported.
    #[must_use]
    pub const fn new(
        input_tokens: Option<u64>,
        output_tokens: Option<u64>,
        billing_units: Option<u64>,
    ) -> Self {
        Self {
            input_tokens,
            output_tokens,
            billing_units,
        }
    }

    /// The usage a parsed System One response reports.
    #[must_use]
    pub fn of(parsed: &Value) -> Self {
        let count = |name: &str| parsed["usage"].get(name).and_then(Value::as_u64);
        Self {
            input_tokens: count("input_tokens"),
            output_tokens: count("output_tokens"),
            billing_units: count("billing_units"),
        }
    }

    /// Whether the response reported any of it.
    #[must_use]
    pub fn reported(&self) -> bool {
        self.input_tokens.is_some() || self.output_tokens.is_some() || self.billing_units.is_some()
    }

    /// Its journal projection.
    #[must_use]
    pub fn record(&self) -> Value {
        json!({
            "input_tokens": self.input_tokens,
            "output_tokens": self.output_tokens,
            "billing_units": self.billing_units,
        })
    }
}

/// The body of one request asking one choice question `id` (never shown to the model): the
/// state it reads, its instructions and its criteria, each offered key with what choosing it
/// means.
#[must_use]
pub fn choice_request(
    model: &str,
    id: &str,
    instructions: &str,
    state: &Value,
    criteria: &Map<String, Value>,
) -> Value {
    let question = json!({"type": "choice", "instructions": instructions, "criteria": criteria});
    json!({"model": model, "state": state, "questions": {id: question}})
}

/// One answered choice, as the service reported it.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct ChoiceReply {
    /// The model the response named.
    pub model: String,
    /// The key the service chose; its reader judges it against what it offered.
    pub choice: String,
    /// The probabilities it reported, each kept only within `0..=1`.
    pub probabilities: BTreeMap<String, f64>,
    /// Whether the answer carried a `probabilities` map at all.
    pub probabilities_reported: bool,
    /// The concentration statistic it reported, kept only within `0..=1`.
    pub confidence: Option<f64>,
    /// What the response reported it used.
    pub usage: Usage,
}

/// The answer to `id` in one parsed System One response, as a single question reads it.
///
/// # Errors
/// The response names no model or no answer to `id`, or the answer is not a choice.
pub fn choice_reply(parsed: &Value, id: &str) -> Result<ChoiceReply, String> {
    let model = (parsed.get("model").and_then(Value::as_str)).ok_or("response lacks model")?;
    let answer =
        (parsed.get("answers").and_then(|a| a.get(id))).ok_or("response lacks the answer")?;
    if answer.get("type").and_then(Value::as_str) != Some("choice") {
        return Err("answer is not a choice".to_owned());
    }
    let choice = (answer.get("choice").and_then(Value::as_str)).ok_or("answer lacks choice")?;
    let reported = answer.get("probabilities").and_then(Value::as_object);
    let probabilities = reported
        .into_iter()
        .flatten()
        .filter_map(|(key, value)| unit(Some(value)).map(|p| (key.clone(), p)))
        .collect();
    Ok(ChoiceReply {
        model: model.to_owned(),
        choice: choice.to_owned(),
        probabilities,
        probabilities_reported: reported.is_some(),
        confidence: unit(answer.get("confidence")),
        // Billing units are the service's own accounting, not tokens: never relabelled as input.
        usage: Usage::of(parsed),
    })
}

/// A reported probability or concentration, kept only within `0..=1`.
#[must_use]
pub fn unit(value: Option<&Value>) -> Option<f64> {
    value
        .and_then(Value::as_f64)
        .filter(|p| (0.0..=1.0).contains(p))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refusal_is_read_by_its_closed_reason_never_its_words() {
        let capacity =
            br#"{"detail":{"error_type":"max_tokens_exceeded","message":"secret text"}}"#;
        assert_eq!(
            refusal(400, capacity),
            Some(Refusal::Capacity { status: 400 })
        );
        let invalid = br#"{"detail":{"error_type":"api_usage_error"}}"#;
        assert_eq!(
            refusal(400, invalid),
            Some(Refusal::Invalid { status: 400 })
        );
        assert_eq!(refusal(500, capacity), Some(Refusal::Status(500)));
        assert_eq!(refusal(401, b"not json"), Some(Refusal::Status(401)));
        assert_eq!(refusal(200, b"{}"), None);
        let said = Refusal::Capacity { status: 400 }.to_string();
        assert!(!said.contains("secret text"), "{said}");
    }

    #[test]
    fn one_question_is_one_body_and_its_answer_reads_back_by_id() {
        let criteria: Map<String, Value> =
            [("billing", "a payment issue"), ("none", "nothing fits")]
                .into_iter()
                .map(|(k, c)| (k.to_owned(), Value::String(c.to_owned())))
                .collect();
        let body = choice_request(
            "jev-1.14.0",
            "q",
            "Which fits?",
            &json!({"input": "x"}),
            &criteria,
        );
        assert_eq!(
            body,
            json!({"model": "jev-1.14.0", "state": {"input": "x"}, "questions": {"q": {
                "type": "choice", "instructions": "Which fits?",
                "criteria": {"billing": "a payment issue", "none": "nothing fits"}}}})
        );
        let reply = choice_reply(
            &json!({"model": "jev-1.14.0", "answers": {"q": {"type": "choice", "choice": "billing",
                "probabilities": {"billing": 0.9, "none": 0.1, "odd": 7}, "confidence": 0.9}},
                "usage": {"input_tokens": 120, "output_tokens": 0, "billing_units": 3}}),
            "q",
        )
        .expect("an answer");
        assert_eq!(reply.choice, "billing");
        assert_eq!(reply.confidence, Some(0.9));
        assert_eq!(
            reply.probabilities.len(),
            2,
            "a number outside 0..=1 is not kept"
        );
        assert!(reply.probabilities_reported);
        assert_eq!(reply.usage.input_tokens, Some(120));
        assert_eq!(reply.usage.billing_units, Some(3));
        let missing = choice_reply(&json!({"model": "m", "answers": {}}), "q").expect_err("none");
        assert_eq!(missing, "response lacks the answer");
    }
}
