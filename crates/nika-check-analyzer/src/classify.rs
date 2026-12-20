// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The classification laws `nika check` can judge (spec 02 §Classification · §Decision models):
//! what the parser leaves to the check because it needs the catalog, a constant or the task
//! around the verb.
//!
//! - `NIKA-INFER-008` · a decision model named on an `infer:` without `classify:` or on an
//!   `agent:`, or beside `temperature:`, `thinking:` or `vision:`; options read through a whole
//!   bare `${{ const.<name> }}` whose value breaks the options law. The model is judged when it
//!   is a literal: the task's own `model:`, or the workflow's that a task naming none inherits.
//!   A model that renders at run is judged at run, before any provider call.
//! - `NIKA-TYPE-003` · `returns:` beside `classify:`: one contract, one spelling.
//! - Each alternative of the task's `fallback:` list is judged as if it were the selection (spec
//!   01 §run · Declared alternatives): a decision model it names is refused where the task's
//!   own would be.
//!
//! A model's interface is a catalog fact ([`nika_catalog::model_interface`]).

use std::collections::BTreeMap;

use nika_catalog::ModelInterface;
use nika_schema::Spanned;
use nika_schema::error::spec_code::{SpecCategory, SpecCode};
use nika_schema::raw::{Classify, ClassifyOptions, RawAction, RawTask, RawWorkflow};
use nika_types::classify::{DECISION_ANSWERS, options_findings};
use serde_json::{Value, json};

/// The code of a classification that cannot be asked as written.
pub const REFUSED: &str = "NIKA-INFER-008";

/// The code of `returns:` beside `classify:`.
pub const TWO_CONTRACTS: &str = "NIKA-TYPE-003";

/// The fields that ask a decision model for what its choice interface cannot do.
const DECISION_REFUSED: [&str; 3] = ["temperature", "thinking", "vision"];

/// One classification refusal of the check.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[non_exhaustive]
pub struct ClassifyFinding {
    /// The offending task.
    pub task: String,
    /// `NIKA-INFER-008` or `NIKA-TYPE-003`.
    pub code: &'static str,
    /// What the task asks that the law refuses.
    pub detail: String,
    /// The repair.
    pub fix: String,
}

impl ClassifyFinding {
    fn new(task: &str, code: &'static str, detail: String, fix: &str) -> Self {
        Self {
            task: task.to_owned(),
            code,
            detail,
            fix: fix.to_owned(),
        }
    }

    /// The spec code the conformance runner matches on.
    #[must_use]
    pub fn spec_code(&self) -> SpecCode {
        if self.code == TWO_CONTRACTS {
            SpecCode::new("TYPE", 3, SpecCategory::ValidationError)
        } else {
            SpecCode::new("INFER", 8, SpecCategory::ValidationError)
        }
    }
}

/// The repair of a decision model asked for what it cannot answer.
const DECISION_FIX: &str = "give the infer: a classify: with the options the decision model \
                            chooses among, or name a generative model";

/// Every classification refusal the check can judge, in task order.
#[must_use]
pub fn classify_findings(wf: &RawWorkflow) -> Vec<ClassifyFinding> {
    let mut findings = Vec::new();
    for task in &wf.tasks {
        let t = &task.value;
        let id = t.id.value.as_str();
        match &t.action {
            RawAction::Agent(agent) => {
                if let Some(model) = decision_model(wf, agent.model.as_ref()) {
                    findings.push(ClassifyFinding::new(
                        id,
                        REFUSED,
                        format!(
                            "{} is a decision model: it answers a bounded choice, never an \
                             agent loop ({DECISION_ANSWERS})",
                            named("agent", agent.model.as_ref(), model)
                        ),
                        "ask it from an infer: with classify:, or name a generative model for \
                         the agent",
                    ));
                }
            }
            RawAction::Infer(infer) => match &infer.classify {
                None => {
                    if let Some(model) = decision_model(wf, infer.model.as_ref()) {
                        findings.push(ClassifyFinding::new(
                            id,
                            REFUSED,
                            format!(
                                "{} is a decision model: it answers only a bounded question \
                                 ({DECISION_ANSWERS})",
                                named("infer", infer.model.as_ref(), model)
                            ),
                            DECISION_FIX,
                        ));
                    }
                }
                Some(classify) => {
                    judge_classify(wf, t, id, &classify.value, &mut findings);
                    if let Some(model) = decision_model(wf, infer.model.as_ref()) {
                        let present = [
                            infer.temperature.is_some(),
                            infer.thinking.is_some(),
                            !infer.vision.is_empty(),
                        ];
                        for (field, _) in DECISION_REFUSED
                            .iter()
                            .zip(present)
                            .filter(|(_, present)| *present)
                        {
                            findings.push(ClassifyFinding::new(
                                id,
                                REFUSED,
                                format!(
                                    "infer.{field}: asks the decision model `{model}` for what \
                                     its choice interface cannot do"
                                ),
                                "drop it, or ask a generative model",
                            ));
                        }
                    }
                }
            },
            _ => {}
        }
        findings.extend(alternative_findings(wf, t, id));
    }
    findings
}

/// The decision models the alternatives of `task`'s `fallback:` list name, judged as the task's
/// own `model:` is: on an `agent:`, on an `infer:` without `classify:`, or beside a field its
/// choice interface cannot answer. An alternative that names no model runs the task's, already
/// judged.
fn alternative_findings(wf: &RawWorkflow, task: &RawTask, id: &str) -> Vec<ClassifyFinding> {
    let Some(selection) = nika_schema::selection::Selection::of_task(wf, task) else {
        return Vec::new();
    };
    let mut findings = Vec::new();
    for (route, model) in selection.alternatives() {
        let Some(model) =
            model.filter(|m| nika_catalog::model_interface(m) == ModelInterface::Decision)
        else {
            continue;
        };
        let named = format!("{} `{model}`", route.access_field("model"));
        let (detail, fix) = match &task.action {
            RawAction::Agent(_) => (
                format!(
                    "{named} is a decision model: it answers a bounded choice, never an agent \
                     loop ({DECISION_ANSWERS}) — each route of the list is judged as the selection"
                ),
                "name a generative model for this alternative, or drop it",
            ),
            RawAction::Infer(infer) if infer.classify.is_none() => (
                format!(
                    "{named} is a decision model: it answers only a bounded question \
                     ({DECISION_ANSWERS}) — each route of the list is judged as the selection"
                ),
                DECISION_FIX,
            ),
            RawAction::Infer(infer) => {
                let present = [
                    infer.temperature.is_some(),
                    infer.thinking.is_some(),
                    !infer.vision.is_empty(),
                ];
                let Some((field, _)) = (DECISION_REFUSED.iter().zip(present)).find(|(_, p)| *p)
                else {
                    continue;
                };
                (
                    format!(
                        "infer.{field}: asks the decision model {named} for what its choice \
                         interface cannot do"
                    ),
                    "drop it, or name a generative model for this alternative",
                )
            }
            _ => continue,
        };
        findings.push(ClassifyFinding::new(id, REFUSED, detail, fix));
    }
    findings
}

/// The laws of one `classify:` beyond its parsed shape: `returns:` beside it, and options read
/// through a constant.
fn judge_classify(
    wf: &RawWorkflow,
    task: &RawTask,
    id: &str,
    classify: &Classify,
    findings: &mut Vec<ClassifyFinding>,
) {
    if task.returns.is_some() {
        findings.push(ClassifyFinding::new(
            id,
            TWO_CONTRACTS,
            "returns: and infer.classify: are two spellings of one contract: the \
             classification is the output's shape"
                .to_owned(),
            "drop returns:; the output is { choice, probabilities, confidence }",
        ));
    }
    let ClassifyOptions::Expression(expression) = &classify.options else {
        return;
    };
    let Some(("const.", name)) = crate::bare_static_ref(&expression.value) else {
        return;
    };
    let Some(value) = crate::static_literal_of(wf, &expression.value) else {
        return;
    };
    let details = match value {
        Value::Object(map) => options_findings(
            map.iter().map(|(key, c)| (key.as_str(), c.as_str())),
            classify.none,
        ),
        _ => vec!["classify.options: must be a mapping of option key to criterion".to_owned()],
    };
    findings.extend(details.into_iter().map(|detail| {
        ClassifyFinding::new(
            id,
            REFUSED,
            format!("const.{name} as {detail}"),
            "make the constant a mapping of 1 to 32 option keys (2 to 32 under none: false), \
             each matching ^[a-z][a-z0-9_]*$ and never none, each with a non-empty criterion",
        )
    }));
}

/// The literal model a task asks (its own `model:`, else the workflow's) when it is a decision
/// model · `None` for a generative one, a model that renders at run, or no model at all.
fn decision_model<'w>(wf: &'w RawWorkflow, model: Option<&'w Spanned<String>>) -> Option<&'w str> {
    literal_model(wf, model)
        .filter(|m| nika_catalog::model_interface(m) == ModelInterface::Decision)
}

/// How a refusal names the model a `verb` task asks: its own `model:`, or the one it inherits
/// from the workflow's `model:` (the operator's `--model` replaces that one).
fn named(verb: &str, own: Option<&Spanned<String>>, model: &str) -> String {
    if own.is_some() {
        format!("{verb}.model `{model}`")
    } else {
        format!(
            "the model `{model}` this {verb} inherits (the workflow's `model:`, or \
             `--model`)"
        )
    }
}

/// The model a task asks when check can read it: a literal, its own or the one it inherits.
fn literal_model<'w>(wf: &'w RawWorkflow, model: Option<&'w Spanned<String>>) -> Option<&'w str> {
    let model = model.or(wf.model.as_ref())?;
    (!model.value.contains("${{")).then_some(model.value.as_str())
}

/// The `check` hint (spec 02 §The confidence floor · a SHOULD): a floor beside a literal
/// generative model fails every answer, since a generative model reports no confidence. One
/// `(task, advice)` per such task; `mock/echo` rehearsing the fallback included, said as such.
#[must_use]
pub fn floor_hints(wf: &RawWorkflow) -> Vec<(String, String)> {
    let mut hints = Vec::new();
    for task in &wf.tasks {
        let RawAction::Infer(infer) = &task.value.action else {
            continue;
        };
        let Some(floor) = infer
            .classify
            .as_ref()
            .and_then(|c| c.value.min_confidence.as_ref())
        else {
            continue;
        };
        let Some(model) = literal_model(wf, infer.model.as_ref()) else {
            continue;
        };
        if nika_catalog::model_interface(model) != ModelInterface::Generative {
            continue;
        }
        let id = task.value.id.value.as_str();
        hints.push((
            id.to_owned(),
            format!(
                "`{id}` sets classify.min_confidence: {} on the generative model `{model}`, \
                 which reports no confidence: every answer fails NIKA-INFER-007, so the failure \
                 path always runs — ask a decision model, or drop min_confidence (a floor on \
                 mock/echo rehearses the fallback)",
                floor.value
            ),
        ));
    }
    hints
}

/// The ceiling of one call to a model whose output is free (spec 07 §Cost ceiling · 02
/// §Classification, a decision model's often): the request limit the catalog gives times the
/// input rate, never `max_tokens` times a rate. `None` for a model whose output is priced, or
/// with no sourced rate or no request limit (it then reads as any other model).
#[must_use]
pub fn free_output_call_usd(model: &str) -> Option<f64> {
    let pricing = nika_catalog::find_pricing_for(model)?;
    if pricing.output_per_million != 0.0 || pricing.input_per_million <= 0.0 {
        return None;
    }
    let (provider, name) = model.split_once('/')?;
    let limit = nika_catalog::find_provider(provider)?
        .models
        .iter()
        .find(|m| m.id == name || m.model == name)?
        .context_window_tokens;
    Some(f64::from(limit) * pricing.input_per_million / 1_000_000.0)
}

/// The output shape of every `infer:` with `classify:` (spec 04 §Static binding validation): the
/// closed object `{ choice, probabilities, confidence }`, whose `probabilities` lists the offered
/// keys when the options are literal and stays open when they render at run.
#[must_use]
pub fn classify_outputs(wf: &RawWorkflow) -> BTreeMap<String, Value> {
    let mut out = BTreeMap::new();
    for task in &wf.tasks {
        let RawAction::Infer(infer) = &task.value.action else {
            continue;
        };
        let Some(classify) = &infer.classify else {
            continue;
        };
        out.insert(task.value.id.value.clone(), output_schema(&classify.value));
    }
    out
}

/// The closed shape one classification's `.output` holds.
#[must_use]
pub fn output_schema(classify: &Classify) -> Value {
    let probabilities = match classify.offered_keys() {
        Some(keys) => {
            let properties: serde_json::Map<String, Value> = keys
                .into_iter()
                .map(|k| (k, json!({"type": "number"})))
                .collect();
            json!({"type": ["object", "null"], "additionalProperties": false,
                   "properties": properties})
        }
        None => json!({"type": ["object", "null"]}),
    };
    json!({
        "type": "object",
        "additionalProperties": false,
        "required": ["choice", "probabilities", "confidence"],
        "properties": {
            "choice": {"type": "string"},
            "probabilities": probabilities,
            "confidence": {"type": ["number", "null"]},
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use nika_schema::parser::{ParseMode, parse};
    use nika_schema::source::FileId;

    fn wf(yaml: &str) -> RawWorkflow {
        parse(yaml, FileId::new(0), ParseMode::Strict).expect("parses")
    }

    fn codes(yaml: &str) -> Vec<(String, &'static str)> {
        classify_findings(&wf(yaml))
            .into_iter()
            .map(|f| (f.task, f.code))
            .collect()
    }

    const TWO: &str = "      classify:\n        options:\n          invoice: \"asks for \
                       payment\"\n          receipt: \"confirms a payment\"\n";

    #[test]
    fn a_decision_model_without_classify_or_on_an_agent_is_refused() {
        let own =
            "nika: a\ntasks:\n  t:\n    infer:\n      model: mock/decision\n      prompt: \"x\"\n";
        assert_eq!(codes(own), [("t".to_owned(), REFUSED)]);
        let inherited =
            "nika: a\nmodel: typesafe/jev-1.15.0\ntasks:\n  t:\n    infer:\n      prompt: \"x\"\n";
        assert_eq!(codes(inherited), [("t".to_owned(), REFUSED)]);
        let agent =
            "nika: a\ntasks:\n  l:\n    agent:\n      model: mock/decision\n      prompt: \"x\"\n";
        assert_eq!(codes(agent), [("l".to_owned(), REFUSED)]);
        // #2368 · each refusal names the model as the task asks it, and says where a decision
        // model answers.
        for (yaml, refusal) in [
            (own, "infer.model `mock/decision` is a decision model"),
            (
                inherited,
                "the model `typesafe/jev-1.15.0` this infer inherits (the workflow's `model:`, \
                 or `--model`) is a decision model",
            ),
            (agent, "agent.model `mock/decision` is a decision model"),
        ] {
            let found = classify_findings(&wf(yaml));
            assert_eq!(found.len(), 1, "{yaml}");
            assert!(found[0].detail.starts_with(refusal), "{}", found[0].detail);
            assert!(
                found[0].detail.ends_with(
                    "(an infer: with classify:, `nika compile --decision-model` and the \
                     Session ask one)"
                ),
                "{}",
                found[0].detail
            );
        }
        let generative =
            "nika: a\ntasks:\n  t:\n    infer:\n      model: mock/echo\n      prompt: \"x\"\n";
        assert!(codes(generative).is_empty());
        let templated = "nika: a\ninputs:\n  m: { type: string, default: \"mock/decision\" }\ntasks:\n  t:\n    infer:\n      model: \"${{ inputs.m }}\"\n      prompt: \"x\"\n";
        assert!(
            codes(templated).is_empty(),
            "a model that renders is the run's"
        );
    }

    #[test]
    fn each_refused_field_beside_a_decision_model_is_named() {
        let yaml = format!(
            "nika: a\ntasks:\n  t:\n    infer:\n      model: typesafe/jev-1.14.0\n      prompt: \
             \"x\"\n      temperature: 0.2\n      thinking: {{ enabled: true }}\n      vision:\n        \
             - source: url\n          url: \"https://example.com/a.png\"\n{TWO}"
        );
        let found = classify_findings(&wf(&yaml));
        let details: Vec<&str> = found.iter().map(|f| f.detail.as_str()).collect();
        assert_eq!(found.len(), 3, "{details:?}");
        for (finding, field) in found.iter().zip(["temperature", "thinking", "vision"]) {
            assert_eq!(finding.code, REFUSED);
            assert!(
                finding.detail.starts_with(&format!("infer.{field}:")),
                "{}",
                finding.detail
            );
        }
        let clean = format!(
            "nika: a\ntasks:\n  t:\n    infer:\n      model: mock/decision\n      prompt: \"x\"\n      \
             max_tokens: 64\n{TWO}"
        );
        assert!(
            codes(&clean).is_empty(),
            "max_tokens is admitted beside a decision model"
        );
    }

    #[test]
    fn returns_beside_classify_is_type_003() {
        let yaml = format!(
            "nika: a\ntasks:\n  t:\n    infer:\n      prompt: \"x\"\n{TWO}    returns: {{ object: {{ choice: string }} }}\n"
        );
        let found = classify_findings(&wf(&yaml));
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].code, TWO_CONTRACTS);
        assert_eq!(found[0].spec_code().to_string(), "NIKA-TYPE-003");
    }

    #[test]
    fn options_read_through_a_constant_are_judged_on_its_value() {
        let one = "nika: a\nconst:\n  labels:\n    invoice: \"asks for payment\"\ntasks:\n  t:\n    \
                   infer:\n      prompt: \"x\"\n      classify:\n        options: \"${{ const.labels }}\"\n        none: false\n";
        let found = classify_findings(&wf(one));
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].spec_code().to_string(), "NIKA-INFER-008");
        assert!(
            found[0]
                .detail
                .contains("const.labels as classify.options: holds 1 entry")
        );
        let ok = one.replace("        none: false\n", "");
        assert!(
            codes(&ok).is_empty(),
            "one option against none is a question"
        );
        let input = "nika: a\ninputs:\n  labels: { type: { map: string }, required: true }\ntasks:\n  \
                     t:\n    infer:\n      prompt: \"x\"\n      classify:\n        options: \"${{ inputs.labels }}\"\n";
        assert!(codes(input).is_empty(), "an input renders at run");
    }

    #[test]
    fn the_floor_hint_names_a_literal_generative_model_only() {
        let floor = |model: &str| {
            format!(
                "nika: a\ntasks:\n  t:\n    infer:\n      model: {model}\n      prompt: \"x\"\n{TWO}        min_confidence: 0.7\n"
            )
        };
        let hints = floor_hints(&wf(&floor("mock/echo")));
        assert_eq!(hints.len(), 1);
        assert!(hints[0].1.contains("NIKA-INFER-007"), "{}", hints[0].1);
        assert!(floor_hints(&wf(&floor("mock/decision"))).is_empty());
        assert!(floor_hints(&wf(&floor("typesafe/jev-1.14.0"))).is_empty());
    }

    /// Spec 07 §Cost ceiling: a free output prices the request limit at the input rate:
    /// 64,000 tokens × $0.042 per million for a `TypeSafe` call, whatever `max_tokens` says; a model
    /// whose output is priced, or one with no sourced rate, is not this law's.
    #[test]
    fn a_free_output_ceiling_is_the_request_limit_at_the_input_rate() {
        let per_call = free_output_call_usd("typesafe/jev-1.14.0").expect("priced, output free");
        assert!((per_call - 0.002_688).abs() < 1e-12, "{per_call}");
        assert_eq!(
            free_output_call_usd("typesafe/jev-1.15.0"),
            None,
            "unpriced"
        );
        assert_eq!(
            free_output_call_usd("anthropic/claude-haiku-4-5-20251001"),
            None
        );
        assert_eq!(free_output_call_usd("mock/decision"), None);
    }

    #[test]
    fn the_output_shape_lists_the_offered_keys_when_literal() {
        let yaml = format!("nika: a\ntasks:\n  t:\n    infer:\n      prompt: \"x\"\n{TWO}");
        let shapes = classify_outputs(&wf(&yaml));
        let shape = &shapes["t"];
        let keys: Vec<&String> = shape["properties"]["probabilities"]["properties"]
            .as_object()
            .expect("literal options list their keys")
            .keys()
            .collect();
        assert_eq!(keys, ["invoice", "none", "receipt"]);
        assert_eq!(shape["additionalProperties"], json!(false));
    }
}
