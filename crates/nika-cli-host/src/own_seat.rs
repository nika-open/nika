// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! What an agent application does with the model a file names (#2577).
//!
//! A model belongs to the application of its vendor (`anthropic/…` is Claude Code's) or to the
//! one it is named under (`opencode/big-pickle`). On another vendor's application its session
//! refuses the name, or a direct `infer:` sends none and the application answers with a default
//! of its own. A run under that pin starts all the same, so the check says what becomes of the
//! model, and names another application only when the plan that judges the run would admit it on
//! this machine and it would get the name.

use nika_providers::probe::ProviderProbe;
use nika_providers::{ExecutionAccessPlan, ModelNeed, PlanLane};
use nika_schema::raw::{RawAction, RawTask};
use nika_types::access::AccessClass;

use crate::seat_advice::{SeatAsk, fits, structured_fits};

/// One lane of a plan that a seat takes, with the tasks that ask its model there.
pub(crate) struct SeatLane<'a> {
    pub(crate) model: &'a str,
    seat: &'a str,
    pub(crate) taken: bool,
    over_acp: bool,
    pub(crate) tasks: Vec<&'a RawTask>,
}

/// The lanes of `plan`, one per lane it admits and in its order; `None` for one no seat takes.
pub(crate) fn lanes<'a>(
    ask: &SeatAsk<'a>,
    plan: &'a ExecutionAccessPlan,
) -> Vec<Option<SeatLane<'a>>> {
    let routes = (plan.all_routes()).flat_map(|route| route.admitted().map(move |_| route));
    (plan.admitted().zip(routes))
        .map(|((row, lane), route)| {
            (lane.plan.chosen == AccessClass::Harness).then(|| SeatLane {
                model: row.model,
                seat: &lane.plan.access,
                taken: row.taken,
                over_acp: route.over_acp(),
                tasks: readers(ask, plan, &row),
            })
        })
        .collect()
}

/// The tasks that ask the model of `row` on its route; every task of the route that calls a
/// model when none names this one by a literal (a choice, the `model:` of an alternative).
fn readers<'a>(
    ask: &SeatAsk<'a>,
    plan: &ExecutionAccessPlan,
    row: &PlanLane<'_>,
) -> Vec<&'a RawTask> {
    let default = (ask.workflow.model.as_ref()).map(|model| model.value.as_str());
    let default = ask.model_override.or(default);
    let calls: Vec<&RawTask> = (ask.workflow.tasks.iter().map(|task| &task.value))
        .filter(|task| matches!(task.action, RawAction::Infer(_) | RawAction::Agent(_)))
        .filter(|task| match row.task {
            Some(own) => own == task.id.value,
            None => !plan.own_tasks().any(|own| own == task.id.value),
        })
        .collect();
    let read: Vec<&RawTask> = (calls.iter().copied())
        .filter(|task| own_model(task).or(default) == Some(row.model))
        .collect();
    if read.is_empty() { calls } else { read }
}

/// The `model:` a task names for itself.
pub(crate) fn own_model(task: &RawTask) -> Option<&str> {
    match &task.action {
        RawAction::Infer(infer) => infer.model.as_ref(),
        RawAction::Agent(agent) => agent.model.as_ref(),
        _ => None,
    }
    .map(|model| model.value.as_str())
}

impl SeatLane<'_> {
    fn infers(&self) -> bool {
        (self.tasks.iter()).any(|task| matches!(task.action, RawAction::Infer(_)))
    }

    /// Why the seat does not serve the lane's model. `None` when it may: only its session knows
    /// which models it offers.
    pub(crate) fn unserved(&self) -> Option<String> {
        let (seat, model) = (self.seat, self.model);
        let unsent = self.infers() && !self.over_acp && sends_no_name(seat, model);
        let another = one_vendor(seat) && !is_its(seat, model);
        if unsent && another {
            Some(format!(
                "`{seat}` does not serve this model: the run sends it no model name, so this \
                 `model:` has no effect"
            ))
        } else if unsent {
            Some(format!(
                "the run sends `{seat}` no model name for it, so this `model:` has no effect"
            ))
        } else {
            (another && of(model).is_some()).then(|| format!("`{seat}` does not serve this model"))
        }
    }

    /// The application of the lane's vendor, when a task that asks it by `via:` would be
    /// admitted there on this machine and it would get the model's name.
    fn served_by(&self, ask: &SeatAsk<'_>, probes: &[ProviderProbe]) -> Option<String> {
        let own = of(self.model).filter(|own| own != self.seat && !self.over_acp)?;
        let agent = (self.tasks.iter()).any(|task| matches!(task.action, RawAction::Agent(_)));
        let need = ModelNeed::new(self.model, self.infers(), agent);
        let there = SeatLane {
            model: self.model,
            seat: &own,
            taken: self.taken,
            over_acp: false,
            tasks: self.tasks.clone(),
        };
        let served = there.unserved().is_none()
            && structured_fits(ask.workflow, &own)
            && nika_providers::resolve_execution_plan(&[need], probes, Some(&own)).is_admitted();
        served.then_some(own)
    }
}

/// What the check says of each lane `plan` admits, in its order; `None` when it has nothing to
/// say of its model. The first lane a run takes also says what to write instead, once.
pub(crate) fn notes(
    ask: &SeatAsk<'_>,
    plan: &ExecutionAccessPlan,
    probes: &[ProviderProbe],
) -> Vec<Option<String>> {
    let lanes = lanes(ask, plan);
    let first = (lanes.iter()).position(|lane| {
        (lane.as_ref()).is_some_and(|lane| lane.taken && lane.unserved().is_some())
    });
    (lanes.iter().enumerate())
        .map(|(at, lane)| {
            let lane = lane.as_ref()?;
            let fact = lane.unserved()?;
            if first != Some(at) {
                return Some(fact);
            }
            let seat = lane.seat;
            let itself = models_of(seat).map(|model| {
                format!(
                    "name a model of `{seat}` itself (`model: {model}`; `nika doctor --seats \
                     {seat}` lists those its adapter knows)"
                )
            });
            let ways: Vec<String> = (elsewhere(ask, plan, &lanes, probes).into_iter())
                .chain(itself)
                .collect();
            Some(format!("{fact} · {}", ways.join(" · or ")))
        })
        .collect()
}

/// Where the models the plan's seats do not serve are served on this machine: one application
/// for the whole file, else the application of each task. `None` when one of them has none.
fn elsewhere(
    ask: &SeatAsk<'_>,
    plan: &ExecutionAccessPlan,
    lanes: &[Option<SeatLane<'_>>],
    probes: &[ProviderProbe],
) -> Option<String> {
    let taken = || (lanes.iter().flatten()).filter(|lane| lane.taken);
    let mut seats: Vec<String> = Vec::new();
    for lane in taken().filter(|lane| lane.unserved().is_some()) {
        let own = of(lane.model).filter(|own| own != lane.seat)?;
        if !seats.contains(&own) {
            seats.push(own);
        }
    }
    if let [own] = seats.as_slice()
        && fits(ask, own, probes)
    {
        return Some(format!(
            "`{own}` does (`--access {own}`, or `via: {own}` in the file)"
        ));
    }
    let mut seats: Vec<String> = Vec::new();
    for lane in taken() {
        let seat = match lane.unserved() {
            Some(_) => lane.served_by(ask, probes)?,
            None => lane.seat.to_owned(),
        };
        if !seats.contains(&seat) {
            seats.push(seat);
        }
    }
    let routes: Vec<String> = (seats.iter())
        .map(|seat| format!("`access: {{ via: {seat} }}`"))
        .collect();
    let bare = plan.pin.as_ref().map_or("", |_| ", without `--access`");
    Some(format!(
        "give each task the application of its model ({}){bare}",
        routes.join(", ")
    ))
}

/// The seat whose application is the one of `model`'s vendor; `None` when none is known for it.
#[cfg(feature = "access-harness")]
pub(crate) fn of(model: &str) -> Option<String> {
    (rows().into_iter())
        .find(|row| belongs(row, model))
        .map(|row| row.adapter.id)
}

/// How a model of `seat` itself is written in `model:`: under its vendor's provider
/// (`openai/<name>` on Codex), or under the name its session lists it with (`github/<name>`).
/// `None` for a seat whose own name no `model:` takes.
#[cfg(feature = "access-harness")]
pub(crate) fn models_of(seat: &str) -> Option<String> {
    let known = |id: &&str| nika_providers::CANONICAL_IDS.contains(id);
    let listed = nika_types::access::HarnessRuntime::lookup(seat)?.served_id_is_model_namespace;
    let row = rows().into_iter().find(|row| row.adapter.id == seat)?;
    let provider = (row.serves.iter().copied().find(known))
        .or_else(|| row.serves.first().copied().filter(|_| listed))?;
    Some(format!("{provider}/<name>"))
}

/// Whether the direct one-shot of `seat` hands its application no name for `model`: the function
/// that builds its command says so. `<provider>/default` asks for the application's own choice,
/// so it loses nothing.
#[cfg(feature = "access-harness")]
fn sends_no_name(seat: &str, model: &str) -> bool {
    !model.ends_with("/default")
        && nika_harness::meet_infer_grade(seat, nika_harness::StructuredOutputGrade::Text)
            .is_ok_and(|one_shot| one_shot.model_sent(model).is_none())
}

/// Whether `seat` is the application of one vendor and serves that vendor's models alone. The
/// others (Copilot, `OpenCode`, Antigravity, Qwen Code) offer the models of several: only their
/// session knows which.
#[cfg(feature = "access-harness")]
fn one_vendor(seat: &str) -> bool {
    (rows().iter()).any(|row| {
        row.adapter.id == seat
            && (row.serves.iter()).any(|id| nika_providers::CANONICAL_IDS.contains(id))
    })
}

#[cfg(feature = "access-harness")]
fn is_its(seat: &str, model: &str) -> bool {
    (rows().iter()).any(|row| row.adapter.id == seat && belongs(row, model))
}

#[cfg(feature = "access-harness")]
fn belongs(row: &nika_harness::AdapterRow, model: &str) -> bool {
    model.split_once('/').is_some_and(|(prefix, _)| {
        row.adapter.id == prefix
            || row
                .serves
                .contains(&nika_providers::canonical_provider(prefix))
    })
}

/// Every seat this binary ships: whose application a model is does not depend on the ones the
/// operator switched off.
#[cfg(feature = "access-harness")]
fn rows() -> Vec<nika_harness::AdapterRow> {
    nika_harness::registry_with(&|_| None).unwrap_or_default()
}

/// Without the harness there is no seat: no model belongs to one, and none is asked for one.
#[cfg(not(feature = "access-harness"))]
mod without_seats {
    pub(crate) fn of(_model: &str) -> Option<String> {
        None
    }
    pub(crate) fn models_of(_seat: &str) -> Option<String> {
        None
    }
    pub(super) fn sends_no_name(_seat: &str, _model: &str) -> bool {
        false
    }
    pub(super) fn one_vendor(_seat: &str) -> bool {
        false
    }
    pub(super) fn is_its(_seat: &str, _model: &str) -> bool {
        true
    }
}
#[cfg(not(feature = "access-harness"))]
use without_seats::{is_its, one_vendor, sends_no_name};
#[cfg(not(feature = "access-harness"))]
pub(crate) use without_seats::{models_of, of};

#[cfg(all(test, feature = "access-harness"))]
mod tests;
