// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The seat a refusal advises (#2453).
//!
//! After a seat is refused, or after a seat's turn failed for a reason another seat could
//! avoid, the run names one seat to pin next. That seat is the first one ready on this machine,
//! in the order every default reads ([`AccessCensus::harness_ready`]), that the same plan
//! resolution admits for this workflow under `--access <seat>`: the resolver that refused the
//! first one ([`nika_service_execution::access::resolve_plan_over`]). The seat that was just
//! refused, or that just served the failed turn, is never named. The application of the model's
//! own vendor comes first (#2577); a seat that would not get the model's name is named only with
//! a model of its own, and where to write it. When no other seat qualifies, the line says so and
//! names what remains: a model whose API key is set, or an `agent:` task.

use nika_check::CheckReport;
use nika_providers::ExecutionAccessPlan;
use nika_providers::census::AccessCensus;
use nika_providers::probe::ProviderProbe;
use nika_schema::raw::{RawAction, RawTask, RawWorkflow};

use crate::own_seat;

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
    let others = || (ready.iter().copied()).filter(|seat| Some(*seat) != refused);
    let fitting: Vec<&str> = others().filter(|seat| fits(ask, seat, probes)).collect();
    let vendors = (fitting.iter()).find(|seat| is_the_vendors(ask, seat, probes));
    if let Some(seat) = vendors.or_else(|| fitting.first()) {
        return Some(format!(
            "or use a seat present on this machine: `--access {seat}` (its login is judged at run)"
        ));
    }
    if let Some(line) = others().find_map(|seat| with_its_own_model(ask, seat, probes)) {
        return Some(line);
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
    plan_on(ask, seat, probes).is_admitted() && structured_fits(ask.workflow, seat)
}

/// Whether `--access <seat>` runs the workflow as it is written: it admits it, and the seat may
/// serve every model it is asked for.
pub(crate) fn fits(ask: &SeatAsk<'_>, seat: &str, probes: &[ProviderProbe]) -> bool {
    admits(ask, seat, probes) && {
        let plan = plan_on(ask, seat, probes);
        (own_seat::lanes(ask, &plan).iter().flatten())
            .all(|lane| !lane.taken || lane.unserved().is_none())
    }
}

/// Whether no model of the workflow belongs to another application than `seat`.
fn is_the_vendors(ask: &SeatAsk<'_>, seat: &str, probes: &[ProviderProbe]) -> bool {
    (plan_on(ask, seat, probes).lanes())
        .all(|lane| own_seat::of(lane.model).is_none_or(|own| own == seat))
}

/// The line that sends a person to `seat` with a model of its own in place of those it would not
/// serve. `--model` replaces the file's default alone, so a model a task names for itself is
/// changed on that task.
fn with_its_own_model(ask: &SeatAsk<'_>, seat: &str, probes: &[ProviderProbe]) -> Option<String> {
    if !admits(ask, seat, probes) {
        return None;
    }
    let model = own_seat::models_of(seat)?;
    let plan = plan_on(ask, seat, probes);
    let lanes = own_seat::lanes(ask, &plan);
    let tasks: Vec<&RawTask> = (lanes.iter().flatten())
        .filter(|lane| lane.taken && lane.unserved().is_some())
        .flat_map(|lane| lane.tasks.iter().copied())
        .collect();
    let change = if tasks.iter().all(|task| own_seat::own_model(task).is_none()) {
        format!("`--access {seat} --model {model}`")
    } else {
        let named: Vec<String> = (tasks.iter())
            .map(|task| format!("`{}`", task.id.value))
            .collect();
        format!(
            "`--access {seat}`, and `model: {model}` in task {}",
            named.join(", ")
        )
    };
    Some(format!(
        "or use a seat present on this machine with a model of its own: {change} (`nika doctor \
         --seats {seat}` lists those its adapter knows; its login is judged at run)"
    ))
}

fn plan_on(ask: &SeatAsk<'_>, seat: &str, probes: &[ProviderProbe]) -> ExecutionAccessPlan {
    nika_service_execution::access::resolve_plan_over(
        ask.workflow,
        ask.report,
        ask.model_override,
        Some(seat),
        probes,
    )
}

fn has_infer(wf: &RawWorkflow) -> bool {
    (wf.tasks.iter()).any(|task| matches!(task.value.action, RawAction::Infer(_)))
}

/// A workflow whose `infer:` asks a structured answer (`schema:`, `classify:`) fits only a seat
/// whose one-shot holds a JSON Schema; the plan admits a seat at the text grade.
#[cfg(feature = "access-harness")]
pub(crate) fn structured_fits(wf: &RawWorkflow, seat: &str) -> bool {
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
pub(crate) fn structured_fits(_wf: &RawWorkflow, _seat: &str) -> bool {
    true
}

#[cfg(all(test, feature = "access-harness"))]
mod tests;
