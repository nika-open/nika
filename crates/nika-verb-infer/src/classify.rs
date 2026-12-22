// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The classification lane of `infer:` (spec 02 §Classification).
//!
//! A task with `classify:` asks a bounded question; any model answers it. The lane is chosen by
//! the model's interface, a catalog fact ([`nika_catalog::model_interface`]):
//!
//! - a **generative** model is asked through the structured-output lane `schema:` uses, with
//!   exactly the closed schema `{ "choice": enum }` over the offered keys, and the criteria in
//!   the user message after the prompt, one line per offered key (`- <key>: <criterion>`). It
//!   answers `choice` alone: `probabilities` and `confidence` are `null`;
//! - a **decision** model is asked through its choice interface
//!   ([`ResponseFormat::Choice`]) and fills the three fields as it reports them.
//!
//! Before any provider call the lane refuses what cannot be asked (`NIKA-INFER-008`): a decision
//! model without `classify:` or beside `temperature:`, `thinking:` or `vision:`, and options
//! whose rendered value breaks the options law. After it, an answer that does not fit the
//! options fails `NIKA-INFER-002`, judged as the model wrote it (the `schema:` lane's rescue
//! pass, which snaps `"Invoice"` to `invoice`, never runs on a classification), and one below
//! the floor `NIKA-INFER-007`. The engine never makes up a number: a probability or a
//! confidence is one the model reported.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use nika_catalog::ModelInterface;
use nika_kernel::ai::provider::{
    ChoiceFormat, InferRequest, Message, ResponseFormat, Role, TokenUsage,
};
use nika_providers::TransportReport;
use nika_types::classify::{
    DECISION_ANSWERS, NONE_CRITERION, NONE_KEY, RECORD_SCHEMA, options_findings,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::{InferInput, InferOutput, InferValue, VerbInferError};

/// The classification a task asks (spec 02 §Classification), its options rendered.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct Classification {
    /// The rendered options: a mapping of option key to criterion, judged by the options law
    /// before any provider call.
    pub options: Value,
    /// Whether the option `none` is offered after the task's own.
    pub none: bool,
    /// The least confidence the task accepts, `0 < x <= 1`.
    pub min_confidence: Option<f64>,
}

impl Classification {
    /// A classification over `options`, `none` offered and no floor.
    #[must_use]
    pub fn new(options: Value) -> Self {
        Self {
            options,
            none: true,
            min_confidence: None,
        }
    }

    /// The same classification, `none` offered or not.
    #[must_use]
    pub fn with_none(mut self, none: bool) -> Self {
        self.none = none;
        self
    }

    /// The same classification under a confidence floor.
    #[must_use]
    pub fn with_min_confidence(mut self, floor: Option<f64>) -> Self {
        self.min_confidence = floor;
        self
    }
}

/// One validated answer, with what the trace keeps of it (spec 17 §Classification records).
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct Classified {
    /// The model asked (`provider/name`).
    pub model: String,
    /// How it was asked: `decision` (its choice interface) or `generative` (the closed schema).
    pub interface: &'static str,
    /// The offered keys: the task's own in code-point order, then `none` when offered.
    pub offered: Vec<String>,
    /// The SHA-256 of the canonical JSON of the options as asked, `none` not included.
    pub criteria_sha256: String,
    /// The offered key the model chose.
    pub choice: String,
    /// Every offered key's probability as the model reported it, or `None` when it reported none.
    pub probabilities: Option<BTreeMap<String, f64>>,
    /// The confidence the model reported, or `None`.
    pub confidence: Option<f64>,
    /// The task's floor, when it sets one.
    pub min_confidence: Option<f64>,
}

impl Classified {
    /// The task's `.output`: `{ choice, probabilities, confidence }`.
    #[must_use]
    pub fn output(&self) -> Value {
        json!({
            "choice": self.choice,
            "probabilities": self.probabilities,
            "confidence": self.confidence,
        })
    }

    /// Whether the answer cleared the floor · `None` when the task sets none. A confidence equal
    /// to the floor clears it; a confidence the model did not report never does.
    #[must_use]
    pub fn cleared(&self) -> Option<bool> {
        let floor = self.min_confidence?;
        Some(self.confidence.is_some_and(|c| c >= floor))
    }

    /// The `classification` of the `infer_classified` frame (spec 17 §Classification records):
    /// one compact JSON object, a criterion never copied into it.
    #[must_use]
    pub fn record(&self) -> Value {
        let reported_by = if self.probabilities.is_none() && self.confidence.is_none() {
            "none"
        } else {
            "model"
        };
        let mut record = json!({
            "schema": RECORD_SCHEMA,
            "model": self.model,
            "interface": self.interface,
            "offered": self.offered,
            "criteria_sha256": self.criteria_sha256,
            "choice": self.choice,
            "probabilities": self.probabilities,
            "confidence": self.confidence,
            "reported_by": reported_by,
        });
        if let (Some(floor), Some(cleared)) = (self.min_confidence, self.cleared()) {
            record["min_confidence"] = json!(floor);
            record["cleared"] = json!(cleared);
        }
        record
    }
}

/// A classification that passed the options law: what the lane asks.
#[derive(Debug, Clone)]
pub(crate) struct Asked {
    /// The task's own options in code-point order: key → criterion.
    own: BTreeMap<String, String>,
    none: bool,
    floor: Option<f64>,
    interface: ModelInterface,
}

/// How one `infer:` is asked.
pub(crate) enum Lane {
    /// No classification and a generative model: the text or `schema:` lane.
    Plain,
    /// A classification on a generative model: the closed schema through the `schema:` lane.
    Generative(Asked),
    /// A classification on a decision model: its choice interface.
    Decision(Asked),
}

/// The lane an `infer:` on `model` takes, or why it cannot be asked (`NIKA-INFER-008`), judged
/// before any provider call.
pub(crate) fn lane(input: &InferInput, model: &str) -> Result<Lane, VerbInferError> {
    let interface = nika_catalog::model_interface(model);
    let refuse = |detail: String| VerbInferError::ClassifyRefused {
        model: model.to_owned(),
        detail,
    };
    if interface == ModelInterface::Decision {
        if input.classify.is_none() {
            return Err(refuse(format!(
                "a decision model answers only a bounded question ({DECISION_ANSWERS}) — give \
                 the infer: a classify: with the options it chooses among, or name a \
                 generative model"
            )));
        }
        let refused: Vec<&str> = [
            ("temperature:", input.temperature.is_some()),
            (
                "thinking:",
                input.thinking.is_some() || input.thinking_budget.is_some(),
            ),
            ("vision:", !input.vision.is_empty()),
        ]
        .into_iter()
        .filter_map(|(field, present)| present.then_some(field))
        .collect();
        if !refused.is_empty() {
            return Err(refuse(format!(
                "{} asks a decision model for what its choice interface cannot do (sampling, a \
                 reasoning budget, images) — drop it, or ask a generative model",
                refused.join(", ")
            )));
        }
    }
    let Some(classification) = &input.classify else {
        return Ok(Lane::Plain);
    };
    let asked = judge(classification, interface).map_err(refuse)?;
    Ok(match interface {
        ModelInterface::Decision => Lane::Decision(asked),
        _ => Lane::Generative(asked),
    })
}

/// The options law over the rendered options (spec 02 §Classification).
fn judge(classification: &Classification, interface: ModelInterface) -> Result<Asked, String> {
    let Value::Object(map) = &classification.options else {
        return Err(format!(
            "classify.options rendered to {}, not a mapping of option key to criterion",
            kind(&classification.options)
        ));
    };
    let findings = options_findings(
        map.iter().map(|(key, c)| (key.as_str(), c.as_str())),
        classification.none,
    );
    if !findings.is_empty() {
        return Err(findings.join(" · "));
    }
    let own = map
        .iter()
        .filter_map(|(key, c)| c.as_str().map(|c| (key.clone(), c.to_owned())))
        .collect();
    Ok(Asked {
        own,
        none: classification.none,
        floor: classification.min_confidence,
        interface,
    })
}

fn kind(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "a boolean",
        Value::Number(_) => "a number",
        Value::String(_) => "a string",
        Value::Array(_) => "a list",
        Value::Object(_) => "a mapping",
    }
}

impl Asked {
    /// The offered keys: the task's own in code-point order, then `none` when offered.
    fn offered(&self) -> Vec<String> {
        let mut keys: Vec<String> = self.own.keys().cloned().collect();
        if self.none {
            keys.push(NONE_KEY.to_owned());
        }
        keys
    }

    /// The closed schema a generative model is asked with, its `enum` in offered-key order.
    pub(crate) fn schema(&self) -> Value {
        json!({
            "type": "object",
            "additionalProperties": false,
            "required": ["choice"],
            "properties": { "choice": { "type": "string", "enum": self.offered() } },
        })
    }

    /// The choice a decision model is asked.
    pub(crate) fn format(&self) -> ResponseFormat {
        ResponseFormat::Choice(ChoiceFormat::new(self.own.clone(), self.none))
    }

    /// The criteria as a generative model reads them after the prompt: one line per offered key.
    fn criteria(&self) -> String {
        let mut text = String::from(
            "Choose the one option whose criterion the input above fits, and answer with its \
             key as `choice`. The options:",
        );
        for (key, criterion) in &self.own {
            let _ = write!(text, "\n- {key}: {criterion}");
        }
        if self.none {
            let _ = write!(text, "\n- {NONE_KEY}: {NONE_CRITERION}");
        }
        text
    }

    /// The digest of the canonical JSON (sorted keys, no spaces, raw UTF-8) of the options as
    /// asked, `none` not included.
    fn criteria_sha256(&self) -> String {
        let canonical = serde_json::to_string(&self.own).unwrap_or_default();
        let mut hex = String::with_capacity(64);
        for byte in Sha256::digest(canonical.as_bytes()) {
            let _ = write!(hex, "{byte:02x}");
        }
        hex
    }

    fn classified(&self, model: &str, choice: String) -> Classified {
        Classified {
            model: model.to_owned(),
            interface: match self.interface {
                ModelInterface::Decision => "decision",
                _ => "generative",
            },
            offered: self.offered(),
            criteria_sha256: self.criteria_sha256(),
            choice,
            probabilities: None,
            confidence: None,
            min_confidence: self.floor,
        }
    }
}

/// The input a generative model is asked with: the closed schema through the `schema:` lane and
/// the criteria after the prompt, its reply judged as written.
pub(crate) fn as_schema_input(mut input: InferInput, asked: &Asked) -> InferInput {
    input.prompt = format!("{}\n\n{}", input.prompt, asked.criteria());
    input.schema = Some(asked.schema());
    input.exact = true;
    input.classify = None;
    input
}

/// A generative model's validated `{ choice }`: its numbers `null`.
pub(crate) fn from_generative(value: &Value, asked: &Asked, model: &str) -> Classified {
    let choice = value["choice"].as_str().unwrap_or_default().to_owned();
    asked.classified(model, choice)
}

/// A decision model's answer, validated against the options offered (`NIKA-INFER-002` on a miss):
/// `choice` an offered key, `probabilities` `null` or exactly the offered keys mapped to numbers
/// in `[0, 1]`, `confidence` `null` or such a number. Never coerced, never mapped to the nearest
/// key.
pub(crate) fn from_decision(text: &str, asked: &Asked, model: &str) -> Result<Classified, String> {
    let Ok(Value::Object(answer)) = serde_json::from_str::<Value>(text) else {
        return Err("the decision model's answer is not one JSON object".to_owned());
    };
    if let Some(extra) = answer
        .keys()
        .find(|k| !["choice", "probabilities", "confidence"].contains(&k.as_str()))
    {
        return Err(format!(
            "the answer holds `{extra}`, beside choice, probabilities and confidence"
        ));
    }
    let offered = asked.offered();
    let choice = match answer.get("choice") {
        Some(Value::String(choice)) if offered.contains(choice) => choice.clone(),
        Some(Value::String(choice)) => {
            return Err(format!(
                "choice `{choice}` is not an offered key ({})",
                offered.join(", ")
            ));
        }
        _ => return Err("the answer names no choice".to_owned()),
    };
    let probabilities = match answer.get("probabilities") {
        None | Some(Value::Null) => None,
        Some(Value::Object(map)) => {
            let mut read = BTreeMap::new();
            for (key, p) in map {
                if !offered.contains(key) {
                    return Err(format!(
                        "probabilities names `{key}`, which was not offered"
                    ));
                }
                read.insert(key.clone(), unit(p, &format!("probabilities.{key}"))?);
            }
            if read.len() != offered.len() {
                return Err(format!(
                    "probabilities maps {} of the {} offered keys",
                    read.len(),
                    offered.len()
                ));
            }
            Some(read)
        }
        Some(_) => return Err("probabilities is neither a mapping nor null".to_owned()),
    };
    let confidence = match answer.get("confidence") {
        None | Some(Value::Null) => None,
        Some(c) => Some(unit(c, "confidence")?),
    };
    let mut classified = asked.classified(model, choice);
    classified.probabilities = probabilities;
    classified.confidence = confidence;
    Ok(classified)
}

/// A number in `[0, 1]`, as reported.
fn unit(value: &Value, field: &str) -> Result<f64, String> {
    value
        .as_f64()
        .filter(|x| (0.0..=1.0).contains(x))
        .ok_or_else(|| format!("{field} is not a number in [0, 1]"))
}

/// The floor's verdict over a validated answer (`NIKA-INFER-007`): the output on a clear, or the
/// error that carries the answer.
pub(crate) fn settle(
    classified: Classified,
    mut output: InferOutput,
) -> Result<InferOutput, VerbInferError> {
    if classified.cleared() == Some(false) {
        let spend = nika_types::cost::SpendOnFailure::new(
            output.usage.clone(),
            None,
            Some(classified.model.clone()),
        )
        .with_inference_calls(output.transport.inference_calls.clone());
        return Err(below_floor(classified, Box::new(spend)));
    }
    output.output = InferValue::Structured(classified.output());
    output.classified = Some(classified);
    Ok(output)
}

/// The `NIKA-INFER-007` failure of an answer under its floor, the answer kept.
pub(crate) fn below_floor(
    classified: Classified,
    spend: Box<nika_types::cost::SpendOnFailure>,
) -> VerbInferError {
    VerbInferError::BelowFloor {
        model: classified.model.clone(),
        confidence: classified
            .confidence
            .map_or_else(|| "none reported".to_owned(), |c| c.to_string()),
        min_confidence: classified.min_confidence.unwrap_or_default(),
        classified: Box::new(classified),
        spend,
    }
}

impl<H> crate::InferVerb<H>
where
    H: nika_kernel::http::HttpPostDyn + Send + Sync + 'static,
{
    /// The decision lane: one call through the model's choice interface, its answer validated
    /// against the options offered (`NIKA-INFER-002`), then the floor (`NIKA-INFER-007`). No
    /// engine-internal retry: the same model asked the same question is no cure.
    pub(crate) async fn run_decision(
        &self,
        input: InferInput,
        asked: &Asked,
        model: &str,
    ) -> Result<InferOutput, VerbInferError> {
        crate::validate_params(&input)?;
        let provider =
            self.registry
                .resolve(model)
                .map_err(|source| VerbInferError::ModelResolution {
                    model: model.to_owned(),
                    source,
                })?;
        let mut messages = Vec::with_capacity(2);
        if let Some(system) = &input.system {
            messages.push(Message::text(Role::System, system.clone()));
        }
        messages.push(Message::text(Role::User, input.prompt.clone()));
        let mut request = InferRequest::new(provider.wire_model(), messages);
        // `max_tokens:` is admitted and bounds nothing: the answer holds no text to cut.
        request.max_tokens = input.max_tokens;
        request.reasoning_effort = input.reasoning_effort;
        request.timeout = input.timeout;
        request.response_format = asked.format();
        let incurred = |usage: &TokenUsage, transport: &TransportReport| {
            Box::new(
                nika_types::cost::SpendOnFailure::new(usage.clone(), None, Some(model.to_owned()))
                    .with_inference_calls(transport.inference_calls.clone()),
            )
        };
        let (response, transport) = match provider.infer_reported(request).await {
            Ok(pair) => pair,
            Err((source, report)) => {
                let spend = incurred(&TokenUsage::default(), &report);
                return Err(VerbInferError::ProviderCall { source, spend });
            }
        };
        let usage = response.usage.clone();
        crate::refuse_unusable_response(&response, model, incurred(&usage, &transport))?;
        let text = crate::response_text(&response);
        let classified = from_decision(&text, asked, model).map_err(|detail| {
            VerbInferError::SchemaValidation {
                attempts: 1,
                detail,
                spend: incurred(&usage, &transport),
            }
        })?;
        let output = InferOutput::new(
            InferValue::Structured(Value::Null),
            model.to_owned(),
            response,
            usage,
        )
        .with_transport(transport);
        settle(classified, output)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(options: Value, none: bool) -> InferInput {
        let mut input = InferInput::new("Which kind?");
        input.classify = Some(Classification::new(options).with_none(none));
        input
    }

    fn two() -> Value {
        json!({ "receipt": "confirms a payment", "invoice": "asks for payment" })
    }

    #[test]
    fn a_decision_model_refuses_what_its_interface_cannot_take() {
        let plain = InferInput::new("Summarize.");
        let Err(VerbInferError::ClassifyRefused { detail, .. }) = lane(&plain, "mock/decision")
        else {
            panic!("a decision model without classify is refused");
        };
        assert!(detail.contains("bounded question"), "{detail}");
        assert!(detail.contains(DECISION_ANSWERS), "#2368 · {detail}");

        let mut warm = input(two(), true);
        warm.temperature = Some(0.2);
        warm.thinking = Some(true);
        let Err(err) = lane(&warm, "typesafe/jev-1.15.0") else {
            panic!("refused");
        };
        assert_eq!(
            nika_error::traits::NikaErrorCode::spec_code(&err),
            "NIKA-INFER-008"
        );
        assert!(err.to_string().contains("temperature:, thinking:"), "{err}");
        assert!(matches!(
            lane(&input(two(), true), "mock/decision"),
            Ok(Lane::Decision(_))
        ));
        assert!(matches!(
            lane(&input(two(), true), "mock/echo"),
            Ok(Lane::Generative(_))
        ));
        assert!(matches!(lane(&plain, "mock/echo"), Ok(Lane::Plain)));
    }

    #[test]
    fn rendered_options_are_judged_before_any_call() {
        for (options, none, why) in [
            (json!("invoice"), true, "rendered to a string"),
            (json!({ "invoice": "x" }), false, "holds 1 entry"),
            (json!({ "Invoice": "x" }), true, "^[a-z]"),
            (json!({ "none": "x", "a": "y" }), true, "reserves"),
            (json!({ "a": "" }), true, "non-empty"),
            (json!({ "a": 3 }), true, "non-empty"),
        ] {
            let Err(err) = lane(&input(options, none), "mock/echo") else {
                panic!("{why}: refused");
            };
            assert!(err.to_string().contains(why), "{why}: {err}");
        }
    }

    #[test]
    fn the_closed_schema_and_criteria_follow_the_offered_order() {
        let Ok(Lane::Generative(asked)) = lane(&input(two(), true), "mock/echo") else {
            panic!("generative");
        };
        assert_eq!(
            asked.schema(),
            json!({ "type": "object", "additionalProperties": false, "required": ["choice"],
                    "properties": { "choice": { "type": "string",
                        "enum": ["invoice", "receipt", "none"] } } })
        );
        let shaped = as_schema_input(input(two(), true), &asked);
        assert!(shaped.prompt.starts_with("Which kind?\n\n"));
        assert!(shaped.prompt.ends_with(
            "- invoice: asks for payment\n- receipt: confirms a payment\n- none: none of the \
             other options fits"
        ));
        assert!(shaped.classify.is_none());
        // sha256 of {"invoice":"asks for payment","receipt":"confirms a payment"}
        assert_eq!(
            asked.criteria_sha256(),
            "244e5c4818b6b0285b0d86d89f09ba9d159c41363484aa89f81572bcbf91d08a"
        );
    }

    #[test]
    fn a_decision_answer_is_validated_never_coerced() {
        let Ok(Lane::Decision(asked)) = lane(&input(two(), true), "mock/decision") else {
            panic!("decision");
        };
        let ok = from_decision(
            r#"{"choice":"invoice","probabilities":{"invoice":0.8,"receipt":0.15,"none":0.05},"confidence":0.8}"#,
            &asked,
            "mock/decision",
        )
        .expect("valid");
        assert_eq!(ok.choice, "invoice");
        assert_eq!(ok.confidence, Some(0.8));
        assert_eq!(ok.probabilities.as_ref().map(|p| p["none"]), Some(0.05));
        let nulls = from_decision(
            r#"{"choice":"none","probabilities":null,"confidence":null}"#,
            &asked,
            "m",
        )
        .expect("numbers may be unreported");
        assert_eq!(nulls.record()["reported_by"], "none");
        for (text, why) in [
            (r#"{"choice":"contract"}"#, "not an offered key"),
            (
                r#"{"choice":"invoice","probabilities":{"invoice":1}}"#,
                "maps 1 of the 3",
            ),
            (
                r#"{"choice":"invoice","probabilities":{"invoice":1,"receipt":0,"other":0}}"#,
                "not offered",
            ),
            (
                r#"{"choice":"invoice","confidence":1.5}"#,
                "confidence is not a number in [0, 1]",
            ),
            (
                r#"{"choice":"invoice","probabilities":{"invoice":2,"receipt":0,"none":0}}"#,
                "probabilities.invoice",
            ),
            (r#"{"choice":"invoice","why":"x"}"#, "holds `why`"),
            ("invoice", "not one JSON object"),
        ] {
            let err = from_decision(text, &asked, "m").expect_err(why);
            assert!(err.contains(why), "{why}: {err}");
        }
        let Ok(Lane::Decision(closed)) = lane(&input(two(), false), "mock/decision") else {
            panic!("decision");
        };
        let none = from_decision(r#"{"choice":"none"}"#, &closed, "m").expect_err("not offered");
        assert!(none.contains("not an offered key"), "{none}");
    }

    #[test]
    fn the_floor_reads_confidence_alone_and_an_equal_one_clears() {
        let Ok(Lane::Decision(asked)) = lane(
            &{
                let mut i = input(two(), true);
                i.classify = i.classify.map(|c| c.with_min_confidence(Some(0.7)));
                i
            },
            "mock/decision",
        ) else {
            panic!("decision");
        };
        let at = |c: &str| {
            from_decision(
                &format!(r#"{{"choice":"invoice","confidence":{c}}}"#),
                &asked,
                "m",
            )
            .expect("valid")
        };
        assert_eq!(at("0.7").cleared(), Some(true));
        assert_eq!(at("0.69").cleared(), Some(false));
        assert_eq!(at("null").cleared(), Some(false));
        let record = at("0.69").record();
        assert_eq!(record["schema"], RECORD_SCHEMA);
        assert_eq!(record["interface"], "decision");
        assert_eq!(record["offered"], json!(["invoice", "receipt", "none"]));
        assert_eq!(record["min_confidence"], json!(0.7));
        assert_eq!(record["cleared"], json!(false));
        assert_eq!(record["reported_by"], "model");
        assert!(
            record.get("criteria").is_none(),
            "a criterion is never copied"
        );
    }
}
