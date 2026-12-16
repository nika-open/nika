// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! `infer.classify:` at run (spec 02 §Classification): the options render, each criterion like
//! the prompt and a whole `${{ }}` to the value it names, and the verb judges them again before
//! any provider call (`NIKA-INFER-008`). Each answer the verb validated writes one
//! `infer_classified` frame (spec 17 §Classification records), through the task's per-attempt
//! buffer so the frame carries its attempt and, under `for_each`, its item; it is written whether
//! or not the answer clears its floor, and never for an answer refused before or after the call.
//!
//! An `agent:` whose model renders to a decision model is refused here too, before anything is
//! sent: a decision model answers a bounded choice, never an agent loop.

use nika_schema::Spanned;
use nika_schema::raw::{Classify, ClassifyOptions};
use nika_verb_agent::{AgentEvent, AgentObserver as _};
use nika_verb_infer::{Classification, Classified, VerbInferError};
use serde_json::Value;

use crate::agent_events::BufferingObserver;
use crate::expr::{self, Scope};

/// The task's classification, rendered: `None` without `classify:`.
pub(super) fn render(
    classify: Option<&Spanned<Classify>>,
    scope: &Scope<'_>,
) -> Result<Option<Classification>, nika_dataflow::DataflowError> {
    let Some(classify) = classify.map(|c| &c.value) else {
        return Ok(None);
    };
    let options = match &classify.options {
        ClassifyOptions::Literal(entries) => Value::Object(
            entries
                .iter()
                .map(|(key, criterion)| {
                    let text = expr::render(&criterion.value, scope)?;
                    Ok((key.value.clone(), Value::String(text)))
                })
                .collect::<Result<_, nika_dataflow::DataflowError>>()?,
        ),
        ClassifyOptions::Expression(expression) => {
            expr::render_json(&Value::String(expression.value.clone()), scope)?
        }
        // A form this build does not know renders to nothing the options law admits.
        _ => Value::Null,
    };
    let floor = classify.min_confidence.as_ref().map(|f| f.value);
    Ok(Some(
        Classification::new(options)
            .with_none(classify.none)
            .with_min_confidence(floor),
    ))
}

/// Buffer the `infer_classified` record of a validated answer.
pub(super) fn record(buffer: &BufferingObserver, classified: Option<&Classified>) {
    if let Some(classified) = classified {
        buffer.on_event(&AgentEvent::InferClassified {
            classification: classified.record().to_string(),
        });
    }
}

/// The refusal of a decision model on an `agent:` (`NIKA-INFER-008`), `None` for a generative one.
pub(super) fn agent_refusal(model: &str) -> Option<VerbInferError> {
    (nika_catalog::model_interface(model) == nika_catalog::ModelInterface::Decision).then(|| {
        VerbInferError::ClassifyRefused {
            model: model.to_owned(),
            detail: format!(
                "a decision model answers a bounded choice, never an agent loop ({}) — ask \
                 it from an infer: with classify:, or name a generative model for the agent",
                nika_types::classify::DECISION_ANSWERS
            ),
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #2368 · a decision model on an `agent:` is refused with where decision models answer; a
    /// generative one is the agent's.
    #[test]
    fn a_decision_model_on_an_agent_says_where_one_answers() {
        let refusal = agent_refusal("mock/decision");
        assert!(
            matches!(
                &refusal,
                Some(VerbInferError::ClassifyRefused { model, detail })
                    if model == "mock/decision"
                        && detail.contains("never an agent loop")
                        && detail.contains(nika_types::classify::DECISION_ANSWERS)
            ),
            "{refusal:?}"
        );
        assert!(agent_refusal("mock/echo").is_none());
    }
}
