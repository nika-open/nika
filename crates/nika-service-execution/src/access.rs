// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The ONE composition of « what this run needs » with « what this
//! machine offers » (One Door · wave 1): the checked requirements joined
//! with each task's verb and the access selection that serves it, the
//! `--model` override applied, the caller's inputs read where a route is
//! theirs to pick, the `--access` pin carried, this machine's probe rows
//! collected once — resolved into
//! the frozen [`ExecutionAccessPlan`] every door EXECUTES: `nika run`,
//! the answered gate leg, `nika serve`'s resident jobs, an ARM beat.
//! Descended from `nika-cli-host` in wave 1b so the resident door and
//! the CLI door read one resolver (the host crate re-exports these).
//! Before wave 1 the same question was answered five times on one run
//! path, and the answers could disagree.

use std::collections::{BTreeMap, BTreeSet};

use nika_check::CheckReport;
use nika_providers::probe::ProviderProbe;
use nika_providers::{ExecutionAccessPlan, ModelNeed, RouteAsk, VerbNeeds};
use nika_schema::raw::{RawAction, RawTask, RawWorkflow};
use nika_schema::selection::Selection;
use nika_types::access::{AccessRejection, AccessRequirement};
use serde_json::Value;

/// This machine's access-probe rows: the provider rows (key presence ·
/// endpoint overrides · the locals) PLUS the harness rows when the
/// feature is on — ONE door, so the run's gate, `check`, `explain` and
/// the resident's jobs can never judge different rows.
#[must_use]
pub fn access_probes_env() -> Vec<ProviderProbe> {
    nika_providers::probe::collect_access_probes_env(nika_runtime::compose::config_from_env())
}

/// Effective provider endpoints and key presence only. This does not query
/// harness authentication, local ports, model listings or inference.
#[must_use]
pub fn provider_probes_env() -> Vec<ProviderProbe> {
    let registry =
        nika_providers::ProviderRegistry::without_http(nika_runtime::compose::config_from_env());
    nika_providers::probe::collect_provider_probes(&registry)
}

/// The verbs that read each static model — the checked requirements
/// (task `model:` ?? envelope) joined with the action kind of every
/// task that resolves to the model. The eligibility facts a harness
/// candidate is judged against (an ACP-only seat drives `agent:`,
/// never a one-shot `infer:`).
#[must_use]
pub fn model_needs(wf: &RawWorkflow, report: &CheckReport) -> Vec<ModelNeed> {
    needs_of(wf, report, |_| true)
}

/// [`model_needs`] over the tasks `serves` keeps: a model none of them reads is not a need.
fn needs_of(
    wf: &RawWorkflow,
    report: &CheckReport,
    serves: impl Fn(&RawTask) -> bool,
) -> Vec<ModelNeed> {
    needs_over(wf, report, serves, false)
}

/// [`needs_of`], a closed model choice read as every member it offers when `choices` (a check,
/// with no caller to pick): each pair of a member model and a member route is then judged, and a
/// run takes the one its inputs pick.
fn needs_over(
    wf: &RawWorkflow,
    report: &CheckReport,
    serves: impl Fn(&RawTask) -> bool,
    choices: bool,
) -> Vec<ModelNeed> {
    let needs: Vec<ModelNeed> = report
        .requirements
        .models
        .iter()
        .filter_map(|req| {
            let readers = (req.tasks.iter()).filter_map(|id| {
                (wf.tasks.iter().map(|task| &task.value))
                    .find(|task| task.id.value == *id)
                    .filter(|task| serves(task))
            });
            let mut read = false;
            let verbs = readers.fold(VerbNeeds::new(false, false), |verbs, task| {
                read = true;
                with_verb(verbs, &task.action)
            });
            read.then(|| ModelNeed::new(req.model.clone(), verbs.infer, verbs.agent))
        })
        .collect();
    if !choices {
        return needs;
    }
    let mut out: Vec<ModelNeed> = Vec::new();
    for need in needs {
        let members = nika_check::analyzer::model_choice(&need.model, wf)
            .unwrap_or_else(|| vec![need.model.clone()]);
        for model in members {
            match out.iter_mut().find(|known| known.model == model) {
                Some(known) => {
                    known.infer |= need.infer;
                    known.agent |= need.agent;
                }
                None => out.push(ModelNeed::new(model, need.infer, need.agent)),
            }
        }
    }
    out
}

/// Of `needs`, the models only a closed `model:` choice offers: none of the tasks `serves` keeps
/// reads it when its caller says nothing.
fn offered_only(
    wf: &RawWorkflow,
    needs: &[ModelNeed],
    serves: &dyn Fn(&RawTask) -> bool,
) -> Vec<String> {
    let none = BTreeMap::new();
    let taken: BTreeSet<String> = (nika_check::analyzer::resolved_task_models(wf, None, &none))
        .into_iter()
        .filter(|(id, _)| {
            (wf.tasks.iter()).any(|task| task.value.id.value == *id && serves(&task.value))
        })
        .map(|(_, model)| model)
        .collect();
    (needs.iter())
        .filter(|need| !need.model.contains("${{") && !taken.contains(&need.model))
        .map(|need| need.model.clone())
        .collect()
}

const fn with_verb(mut verbs: VerbNeeds, action: &RawAction) -> VerbNeeds {
    match action {
        RawAction::Infer(_) => verbs.infer = true,
        RawAction::Agent(_) => verbs.agent = true,
        _ => {}
    }
    verbs
}

/// Who picks a route the file leaves to an input (`via: ${{ inputs.<name> }}`).
#[derive(Debug, Clone, Copy)]
pub(crate) enum RouteInputs<'a> {
    /// A run: the values its caller gives, over the declared defaults. One route per task.
    Given(&'a BTreeMap<String, Value>),
    /// A check: no caller yet. Every member of a choice is judged as if it were written there,
    /// and a run refuses the plan.
    NotGiven,
}

/// Resolve the plan as a CHECK reads it, over THIS machine's probe rows: the effective models
/// (`--model` applied; a per-task `model:` keeps winning), their verbs, the selection that
/// serves each task, every member of a choice, and the explicit `--access` pin.
/// When no task requires model access, no provider or harness probe runs.
/// Otherwise the probes may check authentication through an installed CLI.
#[must_use]
pub fn resolve_plan(
    wf: &RawWorkflow,
    report: &CheckReport,
    model_override: Option<&str>,
    pin: Option<&str>,
) -> ExecutionAccessPlan {
    resolve_plan_using(wf, report, model_override, pin, access_probes_env)
}

fn resolve_plan_using(
    wf: &RawWorkflow,
    report: &CheckReport,
    model_override: Option<&str>,
    pin: Option<&str>,
    collect: impl FnOnce() -> Vec<ProviderProbe>,
) -> ExecutionAccessPlan {
    let verbs = verb_needs(wf);
    let probes = if !verbs.infer && !verbs.agent && pin.is_none() {
        Vec::new()
    } else {
        collect()
    };
    resolve_plan_over(wf, report, model_override, pin, &probes)
}

/// The access requirement of the run's own block (`run.access` · `run.reasoning`), when the file
/// declares one whose route it names itself. `None` when an input picks the route: there is no
/// one requirement until a caller gives it. What serves a task is the plan's answer.
#[must_use]
pub fn declared_requirement(wf: &RawWorkflow) -> Option<AccessRequirement> {
    let run = Selection::of_run(wf);
    (run.input().is_none())
        .then(|| run.requirement(&BTreeMap::new()).ok().flatten())
        .flatten()
}

/// The first selection that serves a task of `wf` and names a profile (`profile:`), as the file
/// writes it, an alternative of its `fallback:` list included (spec 01 §run · Declared
/// alternatives): what a check reads a project's profile definitions for.
#[must_use]
pub fn declared_profile(wf: &RawWorkflow) -> Option<AccessRequirement> {
    (wf.tasks.iter())
        .flat_map(|task| nika_schema::selection::task_routes(wf, &task.value))
        .find(|asked| asked.profile.is_some())
}

/// Whether a selection that serves a task of `wf` names a path (a route, a protocol, or a
/// profile, which selects `acp`): its plan is judged over this machine's rows exactly like a
/// flag. A `run.access` no task uses selects for nobody.
#[must_use]
pub fn selects_a_path(wf: &RawWorkflow) -> bool {
    (wf.tasks.iter())
        .flat_map(|task| nika_schema::selection::task_routes(wf, &task.value))
        .any(|asked| asked.selects_path())
}

/// [`resolve_plan`] over INJECTED probe rows — the pure half (tests
/// drive this; the process environment is never read here).
#[must_use]
pub fn resolve_plan_over(
    wf: &RawWorkflow,
    report: &CheckReport,
    model_override: Option<&str>,
    pin: Option<&str>,
    probes: &[ProviderProbe],
) -> ExecutionAccessPlan {
    resolve(
        (wf, report),
        model_override,
        RouteInputs::NotGiven,
        (pin, probes),
    )
}

/// The plan a RUN executes, over injected probe rows: the caller's `inputs` (the values it gives,
/// over the declared defaults) pick the route a `via:` leaves to them, once, before any task.
#[must_use]
pub fn resolve_run_plan_over(
    wf: &RawWorkflow,
    report: &CheckReport,
    model_override: Option<&str>,
    inputs: &BTreeMap<String, Value>,
    pin: Option<&str>,
    probes: &[ProviderProbe],
) -> ExecutionAccessPlan {
    resolve(
        (wf, report),
        model_override,
        RouteInputs::Given(inputs),
        (pin, probes),
    )
}

/// The one assembly: each task's selection ([`Selection`]) with the models and the verb it
/// reads. The tasks the run's selection serves share one route, and so does a task that writes
/// `reasoning:` alone: it rides that route and asks it for its own effort. A task that selects
/// its own route is judged on its own.
fn resolve(
    (wf, report): (&RawWorkflow, &CheckReport),
    model_override: Option<&str>,
    inputs: RouteInputs<'_>,
    (pin, probes): (Option<&str>, &[ProviderProbe]),
) -> ExecutionAccessPlan {
    let swapped = model_override.map(|model| {
        let wf = nika_check::with_model_override(wf, model);
        let report = nika_check::check(&wf);
        (wf, report)
    });
    let (wf, report) = swapped
        .as_ref()
        .map_or((wf, report), |(wf, report)| (wf, report));
    let own = |task: &RawTask| Selection::of_task(wf, task).is_some_and(|s| s.is_own());
    // The models and the verbs of the tasks `serves` keeps, and whether any calls a model.
    let tasks = |serves: &dyn Fn(&RawTask) -> bool| {
        let verbs = (wf.tasks.iter())
            .filter(|task| serves(&task.value))
            .fold(VerbNeeds::new(false, false), |verbs, task| {
                with_verb(verbs, &task.value.action)
            });
        // A check reads a closed model choice as every member it offers; a run, as the one its
        // inputs pick at dispatch.
        let choices = matches!(inputs, RouteInputs::NotGiven);
        let needs = needs_over(wf, report, serves, choices);
        let offered = if choices {
            offered_only(wf, &needs, serves)
        } else {
            Vec::new()
        };
        (
            RouteAsk::new(needs, verbs).offering(offered),
            verbs.infer || verbs.agent,
        )
    };
    let ask = |selection: Selection<'_>, serves: &dyn Fn(&RawTask) -> bool| {
        let (asked, served) = tasks(serves);
        served.then(|| asking(asked, selection, inputs))
    };
    let riders: Vec<(&RawTask, (Option<&str>, nika_types::access::SelectionSite))> =
        (wf.tasks.iter().map(|task| &task.value))
            .filter_map(|task| Some((task, own_effort(wf, task)?)))
            .collect();
    let (shared, served) = tasks(&|task| !own(task) && own_effort(wf, task).is_none());
    let run = (served || !riders.is_empty()).then(|| {
        let mut run = asking(shared, Selection::of_run(wf), inputs);
        for (task, (effort, site)) in &riders {
            let id = task.id.value.as_str();
            let (alone, _) = tasks(&|other| other.id.value == id);
            run = run.ridden_by(id, alone, (effort.map(str::to_owned), *site));
        }
        run
    });
    let own: Vec<(String, RouteAsk)> = (wf.tasks.iter().map(|task| &task.value))
        .filter(|task| own(task))
        .filter_map(|task| {
            let id = task.id.value.clone();
            let only = |other: &RawTask| other.id.value == id;
            let asked = ask(Selection::of_task(wf, task)?, &only)?;
            Some((task.id.value.clone(), asked))
        })
        .collect();
    let plan = ExecutionAccessPlan::resolve(run.as_ref(), &own, probes, pin);
    // A `run.access` no task uses selects nothing and is judged on nothing (spec 01 §run): the
    // plan still carries it as written, so the run's record names it as it always did.
    match run {
        Some(_) => plan,
        None => plan.with_requirement(declared_requirement(wf)),
    }
}

/// The effort `task` asks of the run's route when it writes `reasoning:` and no `access:`
/// ([`Selection::own_effort`]).
fn own_effort<'w>(
    wf: &'w RawWorkflow,
    task: &'w RawTask,
) -> Option<(Option<&'w str>, nika_types::access::SelectionSite)> {
    Selection::of_task(wf, task)?.own_effort()
}

/// `ask` under what `selection` asks of its route, its input read as `inputs` says, with the
/// routes its `fallback:` list declares, each with the model it names.
fn asking(ask: RouteAsk, selection: Selection<'_>, inputs: RouteInputs<'_>) -> RouteAsk {
    let alternatives = (selection.alternatives().into_iter())
        .map(|(route, model)| (route, model.map(str::to_owned)))
        .collect();
    let ask = ask.with_alternatives(alternatives);
    let given = match inputs {
        RouteInputs::Given(inputs) => inputs,
        RouteInputs::NotGiven if selection.input().is_some() => {
            let members = selection.candidates();
            let default = (selection.requirement(&BTreeMap::new()).ok().flatten())
                .and_then(|picked| members.iter().position(|member| *member == picked));
            return ask.one_of(members, default);
        }
        RouteInputs::NotGiven => &BTreeMap::new(),
    };
    match selection.requirement(given) {
        Ok(requirement) => ask.asking(requirement),
        Err(unpicked) => ask.unpicked(unpicked.to_string()),
    }
}

/// The verbs the WORKFLOW carries, whatever its models say (W3-F1: a
/// model-less `infer:` task yields no model need; the pin judge and the
/// readiness layer must still see the infer).
#[must_use]
pub fn verb_needs(wf: &RawWorkflow) -> VerbNeeds {
    (wf.tasks.iter()).fold(VerbNeeds::new(false, false), |verbs, task| {
        with_verb(verbs, &task.value.action)
    })
}

pub use nika_runtime::first_modelless_task;

/// The ONE machine shape of an access lane (One Door · wave 2 · the W1
/// gauntlet met three): `check --json`'s `access_plan[]`, `run --dry-run
/// --json`'s `access.plans[]` and the trace's boot manifest `access_plan`
/// all carry exactly these rows — `model` · `provider` · `resolved` ·
/// `access` (the id that serves) · `chosen` (its class) · `billing` ·
/// `trust` (declared · discovered · observed · ADR-134 · `null` on a
/// refused lane: no path serves, the rejected candidates carry their own
/// witnesses) · `pinned` · `rejected[]` with `access` · `dimension` · `layer` ·
/// `witness`. A refused lane carries `resolved: false` and its witnesses.
/// A lane a task selects for itself also names it, `task`: two tasks on one
/// model can ride two routes, and one row each says so. A check's row of a
/// member of a choice that no default takes says `choice: true`, and a row of
/// an alternative of a `fallback:` list names its place, `fallback`.
#[must_use]
pub fn lane_rows(plan: &ExecutionAccessPlan) -> Vec<Value> {
    plan.lanes()
        .map(|row| {
            let mut json = lane_row(row.model, row.verdict);
            if let (Some(task), Some(object)) = (row.task, json.as_object_mut()) {
                object.insert("task".to_owned(), task.into());
            }
            match (row.alternative, json.as_object_mut()) {
                (Some(at), Some(object)) => {
                    object.insert("fallback".to_owned(), at.into());
                }
                (None, Some(object)) if !row.taken => {
                    object.insert("choice".to_owned(), true.into());
                }
                _ => {}
            }
            json
        })
        .collect()
}

fn lane_row(model: &str, verdict: &nika_providers::LaneVerdict) -> Value {
    match verdict {
        nika_providers::LaneVerdict::Admitted(lane) => serde_json::json!({
            "model": model,
            "provider": lane.plan.provider,
            "resolved": true,
            "access": lane.plan.access,
            "chosen": lane.plan.chosen.as_str(),
            "billing": lane.plan.billing.as_str(),
            "trust": lane.plan.trust.as_str(),
            "pinned": lane.plan.pinned,
            "rejected": rejection_rows(&lane.plan.rejected),
            "outranked": rejection_rows(&lane.plan.outranked),
            "candidates": lane.candidates,
        }),
        nika_providers::LaneVerdict::Refused(refusal) => serde_json::json!({
            "model": model,
            "provider": refusal.provider,
            "resolved": false,
            "trust": Value::Null,
            "rejected": rejection_rows(&refusal.rejected),
        }),
        // `#[non_exhaustive]` · a verdict this build does not know is
        // never rendered as admitted (fail closed on the machine face).
        _ => serde_json::json!({
            "model": model,
            "resolved": false,
            "trust": Value::Null,
            "rejected": [],
            "note": "lane verdict unknown to this build",
        }),
    }
}

fn rejection_rows(rejected: &[AccessRejection]) -> Vec<serde_json::Value> {
    rejected
        .iter()
        .map(|r| {
            serde_json::json!({
                "access": r.access,
                "dimension": r.dimension.as_str(),
                "layer": r.layer.as_str(),
                "witness": r.witness,
            })
        })
        .collect()
}

/// Boot evidence projected from the exact plan attached to this runtime.
/// Root and child attempts stamp their own lanes and the inherited explicit pin.
#[must_use]
pub fn boot_access_fields(
    plan: &ExecutionAccessPlan,
) -> Vec<(&'static str, nika_types::resource::Value)> {
    use nika_types::resource::Value as FieldValue;
    let mut fields = Vec::new();
    if let Some(pin) = &plan.pin {
        fields.push(("access_pin", FieldValue::String(pin.clone())));
    }
    let rows = lane_rows(plan);
    if !rows.is_empty() {
        fields.push((
            "access_plan",
            FieldValue::String(serde_json::Value::Array(rows).to_string()),
        ));
    }
    fields
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
mod tests {
    use nika_providers::probe::{ExecutionLocus, ProviderReadiness};
    use nika_types::access::AccessClass;

    use super::*;

    fn parse(src: &str) -> RawWorkflow {
        nika_schema::parse(
            src,
            nika_schema::FileId::new(0),
            nika_schema::ParseMode::Strict,
        )
        .expect("fixture parses")
    }

    fn api_probe(id: &str, key_present: bool) -> ProviderProbe {
        ProviderProbe::new(
            id,
            true,
            key_present,
            format!("{}_API_KEY", id.to_uppercase()),
            false,
            ProviderReadiness::new(
                true,
                key_present,
                None,
                None,
                true,
                ExecutionLocus::Cloud,
                AccessClass::Api,
            ),
            "https://api.example.com",
        )
    }

    /// The needs join the requirement's tasks with their verbs: one
    /// model read by an infer AND an agent task carries both flags.
    #[test]
    fn needs_join_each_model_with_the_verbs_that_read_it() {
        let wf = parse(
            "nika: t\nmodel: mistral/mistral-small-latest\ntasks:\n  a:\n    infer: { prompt: hi }\n  b:\n    agent: { prompt: go, tools: [] }\n  c:\n    infer: { prompt: hi, model: \"mock/echo\" }\n",
        );
        let report = nika_check::check(&wf);
        let mut needs = model_needs(&wf, &report);
        needs.sort_by(|a, b| a.model.cmp(&b.model));
        assert_eq!(needs.len(), 2);
        assert_eq!(needs[0].model, "mistral/mistral-small-latest");
        assert!(needs[0].infer && needs[0].agent, "{:?}", needs[0]);
        assert_eq!(needs[1].model, "mock/echo");
        assert!(needs[1].infer && !needs[1].agent, "{:?}", needs[1]);
    }

    /// `--model` swaps the ENVELOPE model before the plan is resolved —
    /// the plan speaks about the run, never about the file (the shipped
    /// door announced the file's model under `--model mock/echo`).
    #[test]
    fn the_override_is_what_the_plan_resolves() {
        let wf = parse(
            "nika: t\nmodel: mistral/mistral-small-latest\ntasks:\n  a:\n    infer: { prompt: hi }\n",
        );
        let report = nika_check::check(&wf);
        let probes = [api_probe("mistral", false)];
        let file_plan = resolve_plan_over(&wf, &report, None, None, &probes);
        assert!(
            !file_plan.is_admitted(),
            "no mistral key → the file's lane refuses"
        );
        let run_plan = resolve_plan_over(&wf, &report, Some("mock/echo"), None, &probes);
        assert!(run_plan.is_admitted(), "the run rides mock");
        let route = run_plan.task("a");
        assert!(route.lane("mock/echo").is_some());
        assert!(route.lane("mistral/mistral-small-latest").is_none());
    }

    /// The one shape: an admitted lane and a refused lane render the
    /// same keys on every machine surface (`resolved` tells them apart).
    #[test]
    fn the_lane_rows_carry_one_shape_for_admitted_and_refused() {
        let wf = parse(
            "nika: t\nmodel: mistral/mistral-small-latest\ntasks:\n  a:\n    infer: { prompt: hi }\n  b:\n    infer: { prompt: hi, model: \"mock/echo\" }\n",
        );
        let report = nika_check::check(&wf);
        let probes = [api_probe("mistral", false)];
        let plan = resolve_plan_over(&wf, &report, None, None, &probes);
        let rows = lane_rows(&plan);
        assert_eq!(rows.len(), 2, "{rows:?}");
        let refused = rows
            .iter()
            .find(|r| r["model"] == "mistral/mistral-small-latest")
            .expect("row");
        assert_eq!(refused["resolved"], false);
        assert_eq!(refused["provider"], "mistral");
        assert!(
            refused["trust"].is_null(),
            "ADR-134 §3 · every row says trust · a refused lane says null: {refused}"
        );
        assert!(
            refused["rejected"]
                .as_array()
                .is_some_and(|r| !r.is_empty()),
            "{refused}"
        );
        let admitted = rows
            .iter()
            .find(|r| r["model"] == "mock/echo")
            .expect("row");
        assert_eq!(admitted["resolved"], true);
        assert_eq!(admitted["chosen"], "mock");
        assert_eq!(admitted["access"], "mock");
        assert_eq!(admitted["pinned"], false);
        assert_eq!(
            admitted["trust"], "observed",
            "the mock is the engine's own"
        );
    }

    #[test]
    fn a_model_free_workflow_never_collects_access_probes() {
        for (envelope, model_override) in [
            ("", None),
            ("model: mistral/mistral-small-latest\n", None),
            ("", Some("mistral/mistral-small-latest")),
        ] {
            let wf = parse(&format!(
                "nika: copy\n{envelope}tasks:\n  read:\n    invoke: {{ tool: nika:read, args: {{ path: ./input.txt }} }}\n"
            ));
            let report = nika_check::check(&wf);
            let plan = resolve_plan_using(&wf, &report, model_override, None, || {
                panic!("a file operation must not inspect model credentials or launch a CLI")
            });
            assert!(plan.is_admitted());
            assert!(plan.lanes().next().is_none() && plan.pin.is_none() && plan.seats().is_empty());
        }
    }

    #[test]
    fn model_verbs_collect_once_and_keep_the_admitted_model() {
        for action in ["infer: { prompt: hi }", "agent: { prompt: hi, tools: [] }"] {
            let wf = parse(&format!(
                "nika: model\nmodel: mistral/mistral-small-latest\ntasks:\n  ask:\n    {action}\n"
            ));
            let report = nika_check::check(&wf);
            let calls = std::cell::Cell::new(0);
            let plan = resolve_plan_using(&wf, &report, None, None, || {
                calls.set(calls.get() + 1);
                vec![api_probe("mistral", true)]
            });
            assert_eq!(calls.get(), 1);
            assert!(plan.is_admitted());
            assert!(
                plan.task("ask")
                    .lane("mistral/mistral-small-latest")
                    .is_some()
            );
        }
    }

    #[test]
    fn a_model_less_model_verb_still_collects_access_probes() {
        for action in ["infer: { prompt: hi }", "agent: { prompt: hi, tools: [] }"] {
            let wf = parse(&format!("nika: missing\ntasks:\n  ask:\n    {action}\n"));
            let report = nika_check::check(&wf);
            let calls = std::cell::Cell::new(0);
            let plan = resolve_plan_using(&wf, &report, None, None, || {
                calls.set(calls.get() + 1);
                Vec::new()
            });
            assert_eq!(calls.get(), 1, "the verb still requires model access");
            assert!(
                plan.lanes().next().is_none(),
                "no static model was invented"
            );
        }
    }

    #[test]
    fn an_explicit_access_pin_still_collects_for_a_model_free_workflow() {
        let wf = parse(
            "nika: copy\ntasks:\n  read:\n    invoke: { tool: nika:read, args: { path: ./input.txt } }\n",
        );
        let report = nika_check::check(&wf);
        let calls = std::cell::Cell::new(0);
        let plan = resolve_plan_using(&wf, &report, None, Some("api"), || {
            calls.set(calls.get() + 1);
            vec![api_probe("mistral", true)]
        });
        assert_eq!(calls.get(), 1, "an explicit pin keeps its access judgment");
        assert_eq!(plan.pin.as_deref(), Some("api"));
        assert!(plan.lanes().next().is_none());
    }

    /// A signed-in codex seat: the ACP speaker on PATH, its login answered.
    fn codex_probe() -> ProviderProbe {
        ProviderProbe::new(
            "codex",
            false,
            true,
            "",
            false,
            ProviderReadiness::new(
                true,
                true,
                None,
                None,
                false,
                ExecutionLocus::Loopback,
                AccessClass::Harness,
            ),
            "",
        )
        .with_serves(vec!["openai".to_owned()])
    }

    const DECLARED: &str = "nika: t\nmodel: openai/gpt-6-astra\nrun:\n  access: { via: codex, \
         protocol: acp, fallback: none }\n  reasoning: { effort: high }\ntasks:\n  a:\n    \
         agent: { prompt: go }\n";

    /// NIK-13 · the ordinary door honors the FILE: no flag, a ready
    /// `openai` key beside a signed-in codex seat, and the plan seats codex
    /// under the authored requirement — the key is never substituted.
    #[test]
    fn a_declared_route_is_honored_with_no_flag() {
        let wf = parse(DECLARED);
        let report = nika_check::check(&wf);
        let probes = [api_probe("openai", true), codex_probe()];
        let plan = resolve_plan_over(&wf, &report, None, None, &probes);
        assert!(plan.is_admitted(), "{:?}", plan.pin_refusal());
        assert_eq!(plan.pin, None, "no operator flag was given");
        assert_eq!(plan.seats().first().copied(), Some("codex"));
        let lane = plan.task("a").lane("openai/gpt-6-astra").expect("admitted");
        assert_eq!(lane.plan.access, "codex");
        assert_eq!(lane.plan.chosen, AccessClass::Harness);
        let requirement = declared_requirement(&wf).expect("declared");
        assert_eq!(plan.task("a").requirement(), Some(&requirement));
        assert_eq!(requirement.effort.as_deref(), Some("high"));
    }

    /// A file without `run.access`/`run.reasoning` resolves exactly as
    /// before: the same plan the undeclared resolver returns.
    #[test]
    fn an_undeclared_file_keeps_its_plan() {
        let wf =
            parse("nika: t\nmodel: openai/gpt-6-astra\ntasks:\n  a:\n    agent: { prompt: go }\n");
        let report = nika_check::check(&wf);
        let probes = [api_probe("openai", true), codex_probe()];
        let plan = resolve_plan_over(&wf, &report, None, None, &probes);
        let old = nika_providers::resolve_execution_plan_for(
            &model_needs(&wf, &report),
            &probes,
            None,
            verb_needs(&wf),
        );
        assert_eq!(plan, old);
        assert_eq!(
            plan.task("a")
                .lane("openai/gpt-6-astra")
                .map(|l| l.plan.chosen),
            Some(AccessClass::Api),
            "unpinned, the ready key outranks the unproven seat as before"
        );
    }

    /// A declared route is judged over this machine's rows even when no
    /// static model lane exists (a templated model), like a flag.
    #[test]
    fn a_declared_route_collects_probes_without_a_static_lane() {
        let wf = parse(
            "nika: t\ninputs:\n  m: { type: string, default: openai/gpt-6-astra }\nrun:\n  \
             access: { via: codex, protocol: acp }\ntasks:\n  a:\n    agent: { prompt: go, \
             model: \"${{ inputs.m }}\" }\n",
        );
        let report = nika_check::check(&wf);
        let calls = std::cell::Cell::new(0);
        let plan = resolve_plan_using(&wf, &report, None, None, || {
            calls.set(calls.get() + 1);
            vec![codex_probe()]
        });
        assert_eq!(calls.get(), 1, "the file's route is judged on real rows");
        assert_eq!(plan.seats().first().copied(), Some("codex"));
        assert_eq!(plan.task("a").seat_for("${{ inputs.m }}"), Some("codex"));
    }

    /// The file of [`DECLARED`] with a service tier beside its route.
    fn tiered(access: &str) -> RawWorkflow {
        parse(&format!(
            "nika: t\nmodel: openai/gpt-6-astra\nrun:\n  access: {access}\n  reasoning: {{ \
             effort: low }}\ntasks:\n  a:\n    agent: {{ prompt: go }}\n"
        ))
    }

    /// A declared service tier reaches the plan the ordinary door resolves: the codex seat is
    /// admitted under the whole requirement and the tier joins the resume pin. The same file
    /// without the key keeps the pin it had.
    #[test]
    fn a_declared_service_tier_reaches_the_plan_and_its_resume_pin() {
        let probes = [api_probe("openai", true), codex_probe()];
        let wf = tiered("{ via: codex, protocol: acp, fallback: none, service_tier: fast }");
        let report = nika_check::check(&wf);
        let plan = resolve_plan_over(&wf, &report, None, None, &probes);
        assert!(plan.is_admitted(), "{:?}", plan.pin_refusal());
        assert_eq!(plan.seats().first().copied(), Some("codex"));
        let requirement = declared_requirement(&wf).expect("declared");
        assert_eq!(
            requirement.service_tier,
            Some(nika_types::access::ServiceTier::Fast)
        );
        assert_eq!(plan.task("a").requirement(), Some(&requirement));
        assert_eq!(
            plan.task("a").resume_pin().as_deref(),
            Some("run.access[via=codex;protocol=acp;service_tier=fast;effort=low]")
        );
        let untiered = tiered("{ via: codex, protocol: acp, fallback: none }");
        let report = nika_check::check(&untiered);
        let plan = resolve_plan_over(&untiered, &report, None, None, &probes);
        assert_eq!(
            plan.task("a").resume_pin().as_deref(),
            Some("run.access[via=codex;protocol=acp;effort=low]"),
            "no tier declared, the pin it always had"
        );
    }

    /// A tier no route of this machine can carry refuses the plan before task 1: on a
    /// declared API route, and declared alone on a model a ready key serves. The signed-in
    /// codex seat beside it never stands in for the route the file resolved to.
    #[test]
    fn a_service_tier_on_an_api_route_refuses_the_plan() {
        let probes = [api_probe("openai", true), codex_probe()];
        for (access, word) in [
            ("{ via: openai, protocol: api, service_tier: fast }", "fast"),
            ("{ service_tier: standard }", "standard"),
        ] {
            let wf = tiered(access);
            let plan = resolve_plan_over(&wf, &nika_check::check(&wf), None, None, &probes);
            assert!(!plan.is_admitted(), "{access}");
            assert!(
                matches!(
                    &plan.pin_refusal(),
                    Some(nika_providers::PinRefusal::NoPath { message })
                        if message.contains(&format!("`run.access.service_tier: {word}`"))
                            && message.contains("`openai/gpt-6-astra` resolves to `openai` (api)")
                            && message.contains("nothing ran")
                ),
                "{access}: {:?}",
                plan.pin_refusal()
            );
            assert!(plan.seats().is_empty(), "{access}");
        }
    }

    /// A tier declared alone beside a model rendered at dispatch: the plan freezes no static
    /// lane (and, with no flag, no row), so the dispatch-time judge is the one that refuses
    /// the tier on the provider path the rendered model keeps.
    #[test]
    fn a_tier_declared_alone_refuses_a_rendered_model_at_dispatch() {
        let wf = parse(
            "nika: t\ninputs:\n  m: { type: string, default: openai/gpt-6-astra }\nrun:\n  \
             access: { service_tier: fast }\ntasks:\n  a:\n    agent: { prompt: go, \
             model: \"${{ inputs.m }}\" }\n",
        );
        let report = nika_check::check(&wf);
        let plan = resolve_plan_over(&wf, &report, None, None, &[]);
        assert!(plan.lanes().next().is_none(), "no static lane to judge");
        match (plan.task("a")).task_lane("openai/gpt-6-astra", VerbNeeds::new(false, true)) {
            Err(nika_providers::PinRefusal::NoPath { message }) => assert!(
                message.contains("`run.access.service_tier: fast`")
                    && message.contains("keeps its own provider path (`openai`)"),
                "{message}"
            ),
            other => panic!("a provider path binds no speed control: {other:?}"),
        }
    }

    /// A flag that contradicts the file refuses before task 1.
    #[test]
    fn a_contradicting_flag_refuses_the_plan() {
        let wf = parse(DECLARED);
        let report = nika_check::check(&wf);
        let probes = [api_probe("openai", true), codex_probe()];
        let plan = resolve_plan_over(&wf, &report, None, Some("openai"), &probes);
        assert!(!plan.is_admitted());
        assert!(
            matches!(
                &plan.pin_refusal(),
                Some(nika_providers::PinRefusal::PinUnsatisfied { message })
                    if message.contains("run.access.via: codex")
            ),
            "{:?}",
            plan.pin_refusal()
        );
    }

    /// A signed-in Antigravity seat, which serves its own name.
    fn antigravity_probe() -> ProviderProbe {
        ProviderProbe::new(
            "antigravity",
            false,
            true,
            "",
            false,
            ProviderReadiness::new(
                true,
                true,
                None,
                None,
                false,
                ExecutionLocus::Loopback,
                AccessClass::Harness,
            ),
            "",
        )
        .with_serves(vec!["antigravity".to_owned()])
    }

    const TWO_ROUTES: &str = "nika: t\nmodel: openai/gpt-6-astra\ninputs:\n  seat: { type: { \
         enum: [codex, antigravity] }, default: codex }\nrun:\n  access: { via: codex, protocol: \
         acp }\ntasks:\n  write:\n    agent: { prompt: go }\n  paint:\n    agent: { prompt: go, \
         access: { via: antigravity, protocol: acp } }\n  pick:\n    agent: { prompt: go, access: \
         { via: \"${{ inputs.seat }}\", protocol: acp } }\n";

    /// One model, three tasks, three selections: each task is answered for itself, a check
    /// lists every route a choice offers, and a run takes the one its inputs pick.
    #[test]
    fn each_task_is_planned_on_the_selection_that_serves_it() {
        let wf = parse(TWO_ROUTES);
        let report = nika_check::check(&wf);
        assert!(report.is_clean(), "{report:?}");
        let probes = [
            api_probe("openai", true),
            codex_probe(),
            antigravity_probe(),
        ];
        let model = "openai/gpt-6-astra";
        let check = resolve_plan_over(&wf, &report, None, None, &probes);
        assert!(check.is_admitted(), "{:?}", check.refusal());
        assert!(!check.is_settled(), "a check lists the choice whole");
        assert_eq!(check.task("write").seat_for(model), Some("codex"));
        assert_eq!(check.task("paint").seat_for(model), Some("antigravity"));
        let offered: Vec<_> = (check.task_routes("pick"))
            .filter_map(|route| route.seat_for(model))
            .collect();
        assert_eq!(offered, ["codex", "antigravity"], "the default first");
        let given = BTreeMap::from([("seat".to_owned(), serde_json::json!("antigravity"))]);
        let run = resolve_run_plan_over(&wf, &report, None, &given, None, &probes);
        assert!(run.is_settled() && run.is_admitted(), "{:?}", run.refusal());
        assert_eq!(run.task("pick").seat_for(model), Some("antigravity"));
        assert_eq!(run.seats(), ["codex", "antigravity"]);
        let rows = lane_rows(&run);
        let tasks: Vec<_> = rows.iter().map(|row| row["task"].clone()).collect();
        assert_eq!(
            tasks,
            [Value::Null, "paint".into(), "pick".into()],
            "one row per route, the task's own named: {rows:?}"
        );
        let wrong = BTreeMap::from([("seat".to_owned(), serde_json::json!("claude-code"))]);
        let refused = resolve_run_plan_over(&wf, &report, None, &wrong, None, &probes);
        assert!(
            matches!(refused.pin_refusal(), Some(nika_providers::PinRefusal::NoPath { message })
                if message.contains("task `pick`") && message.contains("not a route the file offers")),
            "{:?}",
            refused.refusal()
        );
    }

    /// A `run.access` no task uses refuses nothing and asks this machine nothing: only its shape
    /// is judged.
    #[test]
    fn a_run_access_no_task_uses_refuses_nothing() {
        let wf = parse(
            "nika: t\nrun:\n  access: { via: no-such-route, protocol: acp }\ntasks:\n  read:\n    \
             invoke: { tool: nika:read, args: { path: ./input.txt } }\n",
        );
        assert!(!selects_a_path(&wf));
        let report = nika_check::check(&wf);
        let plan = resolve_plan_using(&wf, &report, None, None, || {
            panic!("no task dials a model: nothing is probed")
        });
        assert!(plan.is_admitted(), "{:?}", plan.refusal());
    }

    /// A signed-in seat named `id` that serves `gemini` models, with no ACP one-shot unless it is
    /// `codex` or `claude-code`.
    fn gemini_seat(id: &str) -> ProviderProbe {
        let mut probe = codex_probe();
        probe.id = id.to_owned();
        probe.with_serves(vec!["gemini".to_owned()])
    }

    /// `reasoning:` alone keeps the run's route (spec 01 §run): the task rides the seat the run's
    /// other tasks ride, asks it for its own effort, and its verb joins the route's choice, so it
    /// never moves the others. Two seats serve the model; only one can take an `infer:`.
    #[test]
    fn a_task_that_writes_reasoning_alone_rides_the_runs_route() {
        let wf = parse(
            "nika: t\nmodel: gemini/gemini-4-neon\nrun:\n  access: { protocol: acp }\n  \
             reasoning: { effort: high }\ntasks:\n  write:\n    agent: { prompt: go }\n  think:\n    \
             infer: { prompt: go, reasoning: { effort: low } }\n",
        );
        let report = nika_check::check(&wf);
        let probes = [gemini_seat("gemini-cli"), gemini_seat("codex")];
        let plan = resolve_plan_over(&wf, &report, None, None, &probes);
        let model = "gemini/gemini-4-neon";
        let (write, think) = (plan.task("write"), plan.task("think"));
        assert_eq!(
            write.seat_for(model),
            think.seat_for(model),
            "one route for both: {:?}",
            plan.refusal()
        );
        assert_eq!(plan.seats().len(), 1, "{:?}", plan.seats());
        let effort = |route: &nika_providers::RoutePlan| {
            (route.requirement()).and_then(|asked| asked.effort.clone())
        };
        assert_eq!(effort(write).as_deref(), Some("high"), "the run's");
        assert_eq!(effort(think).as_deref(), Some("low"), "its own");
        let asked = think.requirement().expect("asked");
        assert_eq!(asked.access_block(), "run.access", "the run's route");
        assert_eq!(
            asked.effort_field(),
            "infer.reasoning.effort",
            "its own effort"
        );
    }

    /// A model and a route both picked from closed inputs: a check judges every pair the two
    /// choices make, lists each, refuses none a run takes only when its caller picks it, and
    /// prices the ceiling at the member that costs the most.
    #[test]
    fn a_check_judges_every_pair_of_a_model_choice_and_a_route_choice() {
        let wf = parse(
            "nika: t\ninputs:\n  seat: { type: { enum: [codex, antigravity] }, default: codex }\n  \
             model: { type: { enum: [openai/gpt-6-sol, gemini/gemini-4-neon] }, default: \
             openai/gpt-6-sol }\ntasks:\n  paint:\n    agent:\n      model: \"${{ inputs.model }}\"\n      \
             access: { via: \"${{ inputs.seat }}\", protocol: acp }\n      prompt: go\n      \
             max_tokens_total: 20000\n",
        );
        let report = nika_check::check(&wf);
        let codex = codex_probe();
        let mut antigravity = codex_probe().with_serves(vec!["gemini".to_owned()]);
        antigravity.id = "antigravity".to_owned();
        let plan = resolve_plan_over(&wf, &report, None, None, &[codex, antigravity]);
        let pairs: Vec<(String, bool, bool)> = (plan.lanes())
            .map(|row| (row.label(), row.admitted().is_some(), row.taken))
            .collect();
        assert_eq!(pairs.len(), 4, "two models on two routes: {pairs:?}");
        assert!(
            pairs.iter().filter(|(_, _, taken)| *taken).count() == 1,
            "a run takes the default pair alone: {pairs:?}"
        );
        assert!(plan.is_admitted(), "{:?}", plan.refusal());
        let ceiling = &report.cost.tasks[0];
        assert_eq!(
            ceiling.model.as_deref(),
            Some("gemini/gemini-4-neon"),
            "{ceiling:?}"
        );
        assert!(ceiling.usd.is_some(), "{ceiling:?}");
    }

    static RUN_DOOR_PROBES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    fn run_door_probe() -> Vec<ProviderProbe> {
        RUN_DOOR_PROBES.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        vec![api_probe("openai", true), codex_probe()]
    }

    /// The run door itself (`resolve_access_plan`, what `nika run` and
    /// every other door call with no flag): a model-less agent task yields
    /// no static lane, yet the declared route is judged over this
    /// machine's rows — never over none, which would refuse a signed-in
    /// seat as absent.
    #[test]
    fn the_run_door_judges_a_declared_route_on_this_machine() {
        let directory = tempfile::tempdir().expect("tempdir");
        let source = "nika: root\nrun:\n  access: { via: codex, protocol: acp, fallback: none }\n  \
                      reasoning: { effort: high }\ntasks:\n  act:\n    agent: { prompt: go, \
                      tools: [] }\n";
        std::fs::write(directory.path().join("root.nika"), source).expect("write");
        let project = nika_fs::OwnedDir::open(directory.path()).expect("project");
        let service = nika_execution::ExecutionService::default();
        let admitted = service
            .admit_with_model_override(&project, std::path::Path::new("root.nika"), None)
            .expect("admitted");
        let session = service.begin(admitted);
        let mut driver =
            crate::ServiceExecutionDriver::new(session.context(), std::path::PathBuf::new())
                .expect("driver");
        driver.probe_source = run_door_probe;
        let plan = driver.resolve_access_plan(None, None, &BTreeMap::new());
        assert_eq!(RUN_DOOR_PROBES.load(std::sync::atomic::Ordering::SeqCst), 1);
        assert!(plan.is_admitted(), "{:?}", plan.pin_refusal());
        assert_eq!(plan.pin, None, "no operator flag was given");
        assert_eq!(plan.seats().first().copied(), Some("codex"));
        assert_eq!(
            plan.task("act")
                .requirement()
                .and_then(|r| r.effort.as_deref()),
            Some("high")
        );
    }
}
