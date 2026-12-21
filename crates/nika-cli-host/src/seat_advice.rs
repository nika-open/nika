// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The seat a refusal advises (#2453).
//!
//! After a seat is refused, or after a seat's turn failed for a reason another seat could
//! avoid, the run names one seat to pin next. The candidates are the seats ready on this machine
//! ([`AccessCensus::harness_ready`]). A seat whose probe names the model's provider (its
//! `serves` list, e.g. `claude-code` for `anthropic/...`) is tried first, so a pinned seat that
//! admits every model (ADR-122) is not named ahead of the application that serves this model.
//! Within each group the order every default reads is kept. The first candidate that the same
//! plan resolution admits for this workflow under `--access <seat>` is named
//! ([`nika_service_execution::access::resolve_plan_over`]). The seat that was just refused, or
//! that just served the failed turn, is never named. When no other seat qualifies, the line says
//! so and names what remains: a model whose API key is set, or an `agent:` task.

use nika_check::CheckReport;
use nika_providers::census::AccessCensus;
use nika_providers::probe::ProviderProbe;
use nika_schema::raw::{RawAction, RawWorkflow};

/// The workflow the advised seat must run, as the run judges it.
#[derive(Debug, Clone, Copy)]
pub struct SeatAsk<'a> {
    /// The checked workflow.
    pub workflow: &'a RawWorkflow,
    /// Its check report.
    pub report: &'a CheckReport,
    /// The operator's `--model`, when one was given.
    pub model_override: Option<&'a str>,
}

impl<'a> SeatAsk<'a> {
    /// The workflow, its report and the operator's `--model`.
    #[must_use]
    pub const fn new(
        workflow: &'a RawWorkflow,
        report: &'a CheckReport,
        model_override: Option<&'a str>,
    ) -> Self {
        Self {
            workflow,
            report,
            model_override,
        }
    }
}

/// The line after a refused seat or a seat's failed turn; `refused` names that seat. This
/// machine is read here alone (the seats ready, the access rows), so a caller asks only once
/// the line is known to print. `None` when no seat was involved and none is ready.
#[must_use]
pub fn seat_advice(ask: &SeatAsk<'_>, refused: Option<&str>) -> Option<String> {
    let census = AccessCensus::collect(nika_runtime::compose::config_from_env());
    let ready = census.harness_ready();
    if ready.is_empty() && refused.is_none() {
        return None;
    }
    let probes = nika_service_execution::access::access_probes_env();
    advice_over(ask, &ready, refused, &probes)
}

/// [`seat_advice`] over the seats ready and the access rows given: the pure half.
#[must_use]
pub fn advice_over(
    ask: &SeatAsk<'_>,
    ready: &[&str],
    refused: Option<&str>,
    probes: &[ProviderProbe],
) -> Option<String> {
    let provider = model_provider(ask);
    let serves_model = |seat: &str| {
        provider.is_some_and(|provider| {
            probes
                .iter()
                .any(|probe| probe.id == seat && probe.serves.iter().any(|s| s == provider))
        })
    };
    let candidates = (ready.iter().copied()).filter(|seat| Some(*seat) != refused);
    let (serving, others): (Vec<&str>, Vec<&str>) = candidates.partition(|seat| serves_model(seat));
    let next = (serving.into_iter().chain(others)).find(|seat| admits(ask, seat, probes));
    if let Some(seat) = next {
        return Some(format!(
            "or use a seat present on this machine: `--access {seat}` (its login is judged at run)"
        ));
    }
    let refused = refused?;
    let agent = if has_infer(ask.workflow) {
        ", or write the step as an `agent:` task, which a seat runs as a session"
    } else {
        ""
    };
    Some(format!(
        "no other seat ready on this machine can run this workflow in place of `{refused}`: name \
         a model whose API key is set (`model: <provider>/<name>`){agent}"
    ))
}

/// Whether `--access <seat>` admits the workflow: the plan the run resolves under that pin is
/// runnable, and a seat whose `infer:` answers text alone is not offered for a structured one.
#[must_use]
pub fn admits(ask: &SeatAsk<'_>, seat: &str, probes: &[ProviderProbe]) -> bool {
    let plan = nika_service_execution::access::resolve_plan_over(
        ask.workflow,
        ask.report,
        ask.model_override,
        Some(seat),
        probes,
    );
    plan.is_admitted() && structured_fits(ask.workflow, seat)
}

/// The provider the model is served by (`anthropic` for `anthropic/claude-sonnet-5-5`): the
/// operator's `--model` when given, else the workflow's `model:`. `None` when neither names one.
fn model_provider<'a>(ask: &SeatAsk<'a>) -> Option<&'a str> {
    let model = ask.model_override.or_else(|| {
        ask.workflow
            .model
            .as_ref()
            .map(|model| model.value.as_str())
    })?;
    model.split_once('/').map(|(provider, _)| provider)
}

fn has_infer(wf: &RawWorkflow) -> bool {
    (wf.tasks.iter()).any(|task| matches!(task.value.action, RawAction::Infer(_)))
}

/// A workflow whose `infer:` asks a structured answer (`schema:`, `classify:`) fits only a seat
/// whose one-shot holds a JSON Schema; the plan admits a seat at the text grade.
#[cfg(feature = "access-harness")]
fn structured_fits(wf: &RawWorkflow, seat: &str) -> bool {
    let structured = (wf.tasks.iter()).any(|task| match &task.value.action {
        RawAction::Infer(infer) => {
            infer.schema.is_some() || infer.schema_file.is_some() || infer.classify.is_some()
        }
        _ => false,
    });
    !structured
        || nika_harness::meet_infer_grade(seat, nika_harness::StructuredOutputGrade::JsonSchema)
            .is_ok()
}

/// Without the harness there is no seat, so nothing narrows here.
#[cfg(not(feature = "access-harness"))]
fn structured_fits(_wf: &RawWorkflow, _seat: &str) -> bool {
    true
}

#[cfg(all(test, feature = "access-harness"))]
mod tests;
