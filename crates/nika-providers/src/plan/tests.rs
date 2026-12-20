// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The plan per task: two tasks on one model ride two routes, and every question is asked of
//! the task.

use std::collections::BTreeMap;

use nika_types::access::{
    AccessClass, AccessPlan, AccessProtocol, AccessRequirement, SelectionSite,
};

use super::*;
use crate::probe::{ExecutionLocus, ProviderReadiness};

/// C6 · the API-lane predicate: only an admitted lane on the API class
/// counts, matched by the canonical provider its model names; a local
/// lane, a refused lane and another provider do not.
#[test]
fn an_api_lane_is_admitted_only_for_its_own_provider_on_the_api_class() {
    let lane = |model: &str, provider: &str, chosen: AccessClass| {
        let billing = chosen.default_billing();
        let plan = AccessPlan::new(
            model,
            provider,
            provider,
            chosen,
            billing,
            false,
            Vec::new(),
        );
        LaneVerdict::Admitted(ResolvedLane::new(plan, 1))
    };
    let mut lanes = BTreeMap::new();
    lanes.insert(
        "openai/gpt-4.1-mini".to_owned(),
        lane("openai/gpt-4.1-mini", "openai", AccessClass::Api),
    );
    lanes.insert(
        "ollama/llama3".to_owned(),
        lane("ollama/llama3", "ollama", AccessClass::Local),
    );
    let plan = ExecutionAccessPlan::new(lanes, None, None, None);
    assert!(plan.admits_api_lane("openai"));
    assert!(
        !plan.admits_api_lane("ollama"),
        "a local lane is not an API lane"
    );
    assert!(
        !plan.admits_api_lane("anthropic"),
        "no lane names this provider"
    );
    let empty = ExecutionAccessPlan::new(BTreeMap::new(), None, None, None);
    assert!(!empty.admits_api_lane("openai"));
}

fn lane(model: &str, access: &str, chosen: AccessClass) -> LaneVerdict {
    let (provider, _) = model.split_once('/').expect("provider/name");
    let billing = chosen.default_billing();
    let plan = AccessPlan::new(model, provider, access, chosen, billing, true, Vec::new());
    LaneVerdict::Admitted(ResolvedLane::new(plan, 1))
}

fn api_probe(id: &str) -> ProviderProbe {
    ProviderProbe::new(
        id,
        true,
        true,
        "",
        false,
        ProviderReadiness::new(
            true,
            true,
            None,
            None,
            true,
            ExecutionLocus::Cloud,
            AccessClass::Api,
        ),
        "https://api.example.com",
    )
}

const MODEL: &str = "openai/gpt-5-mini";

fn agent_on(requirement: Option<AccessRequirement>) -> RouteAsk {
    let need = ModelNeed::new(MODEL, false, true);
    RouteAsk::new(vec![need], VerbNeeds::new(false, true)).asking(requirement)
}

fn over_api(id: &str) -> AccessRequirement {
    AccessRequirement::new()
        .with_via(Some(id.to_owned()))
        .with_protocol(Some(AccessProtocol::Api))
        .written_in(SelectionSite::Agent, SelectionSite::Agent)
}

/// A selection that serves no task refuses nothing, whatever it names; the same selection on a
/// task refuses the run, and its message names the task and the field.
#[test]
fn a_selection_is_judged_only_where_it_serves_a_task() {
    let probes = [api_probe("openai")];
    let idle = ExecutionAccessPlan::resolve(None, &[], &probes, None);
    assert!(idle.is_admitted() && idle.seats().is_empty());
    let unknown = agent_on(Some(over_api("no-such-route")));
    let own = [("paint".to_owned(), unknown)];
    let plan = ExecutionAccessPlan::resolve(Some(&agent_on(None)), &own, &probes, None);
    assert!(!plan.is_admitted());
    assert!(plan.task("write").is_admitted(), "the run's tasks are");
    let Some(PinRefusal::UnknownToken { message }) = plan.pin_refusal() else {
        panic!("{:?}", plan.refusal());
    };
    assert!(
        message.starts_with("task `paint` · ")
            && message.contains("`agent.access.via: no-such-route`"),
        "{message}"
    );
}

/// The pin is judged against every selection that serves a task: one it contradicts refuses the
/// run even when the run's own tasks accept it.
#[test]
fn a_pin_that_contradicts_one_tasks_selection_refuses_the_run() {
    let probes = [api_probe("openai"), api_probe("deepseek")];
    let own = [("paint".to_owned(), agent_on(Some(over_api("deepseek"))))];
    let run = agent_on(None);
    let plan = ExecutionAccessPlan::resolve(Some(&run), &own, &probes, Some("openai"));
    assert!(plan.task("write").is_admitted());
    let Some(PinRefusal::PinUnsatisfied { message }) = plan.pin_refusal() else {
        panic!("{:?}", plan.refusal());
    };
    assert!(
        message.contains("task `paint`")
            && message.contains("`--access openai` contradicts")
            && message.contains("`agent.access.via: deepseek`"),
        "{message}"
    );
    let agreed = ExecutionAccessPlan::resolve(Some(&run), &own, &probes, None);
    assert!(
        agreed.task("paint").requirement().is_some()
            && agreed.task("write").requirement().is_none(),
        "a task's own selection, and nothing for the others"
    );
}

/// A route nothing picked is refused at launch and at dispatch, whatever this machine offers,
/// and dropping the launch judgment never opens another route in its place.
#[test]
fn an_unpicked_route_is_refused_at_launch_and_at_dispatch() {
    let probes = [api_probe("openai")];
    let verbs = VerbNeeds::new(false, true);
    let ask = RouteAsk::new(vec![ModelNeed::new(MODEL, false, true)], verbs)
        .unpicked("`agent.access.via` reads `inputs.seat`, which has no value");
    let plan = ExecutionAccessPlan::resolve(None, &[("paint".to_owned(), ask)], &probes, None);
    assert!(!plan.is_admitted());
    for plan in [plan.clone(), plan.without_launch_judgment()] {
        let refused = plan.task("paint").task_lane(MODEL, verbs);
        assert!(
            matches!(&refused, Err(PinRefusal::NoPath { message })
                if message.contains("task `paint`") && message.contains("has no value")),
            "{refused:?}"
        );
        assert_eq!(plan.task("paint").seat_for(MODEL), None);
    }
}

/// A check's plan of a choice lists every member and is never one a run may execute; the route a
/// run takes is the default's, and with no default one admitted member is enough.
#[test]
fn a_choice_lists_every_member_and_is_not_settled() {
    let probes = [api_probe("openai")];
    let members = vec![over_api("openai"), over_api("deepseek")];
    let choice = |default| {
        let ask = agent_on(None).one_of(members.clone(), default);
        ExecutionAccessPlan::resolve(None, &[("paint".to_owned(), ask)], &probes, None)
    };
    let defaulted = choice(Some(1));
    assert!(!defaulted.is_settled());
    let routes: Vec<_> = (defaulted.task_routes("paint"))
        .filter_map(|route| route.requirement()?.via.clone())
        .collect();
    assert_eq!(routes, ["deepseek", "openai"], "the default first");
    assert!(
        !defaulted.is_admitted(),
        "the route a run takes by default is not ready here"
    );
    assert!(choice(Some(0)).is_admitted());
    let open = choice(None);
    assert!(open.is_admitted(), "a caller can pick the ready one");
    assert!(open.lanes().all(|lane| !lane.taken));
    let literal = [("paint".to_owned(), agent_on(Some(over_api("openai"))))];
    assert!(ExecutionAccessPlan::resolve(None, &literal, &probes, None).is_settled());
}

/// Two tasks on ONE model and two seats: the plan answers each for its own, and lists two lanes
/// whose names never collide. The same question asked of the model has no answer to give.
#[test]
fn two_tasks_on_one_model_ride_their_own_seats() {
    let seated = |id: &str| {
        let lanes = BTreeMap::from([(MODEL.to_owned(), lane(MODEL, id, AccessClass::Harness))]);
        RoutePlan::new(lanes, None, Some(id.to_owned()), None)
    };
    let plan = ExecutionAccessPlan {
        pin: None,
        run: Routes::of(seated("codex")),
        own: vec![("paint".to_owned(), Routes::of(seated("antigravity")))],
    };
    assert_eq!(plan.task("write").seat_for(MODEL), Some("codex"));
    assert_eq!(plan.task("paint").seat_for(MODEL), Some("antigravity"));
    assert_eq!(plan.seats(), ["codex", "antigravity"]);
    let labels: Vec<_> = plan.lanes().map(|lane| lane.label()).collect();
    assert_eq!(
        labels,
        [MODEL.to_owned(), format!("{MODEL} (task `paint`)")]
    );
    assert_eq!(plan.own_tasks().collect::<Vec<_>>(), ["paint"]);
}

/// A model is judged on the route of each task that reads it: on the seat whose own namespace
/// names it, it runs; on the other task's direct route the same model is refused, and that task
/// alone is named. Judged by the model, one answer would cover both.
#[test]
fn a_model_is_refused_only_on_the_route_of_the_task_that_cannot_run_it() {
    const NAMED: &str = "opencode/big-pickle";
    let lanes = BTreeMap::from([(
        NAMED.to_owned(),
        lane(NAMED, "opencode", AccessClass::Harness),
    )]);
    let plan = ExecutionAccessPlan {
        pin: None,
        run: Routes::of(RoutePlan::new(
            lanes,
            None,
            Some("opencode".to_owned()),
            None,
        )),
        own: vec![(
            "paint".to_owned(),
            Routes::of(RoutePlan::new(BTreeMap::new(), None, None, None)),
        )],
    };
    let probe = crate::probe::harness_access_probe(
        "opencode",
        vec!["opencode".to_owned()],
        true,
        true,
        true,
    );
    let tasks = ["write".to_owned(), "paint".to_owned()];
    let refused = crate::resolve_refusals_per_task(NAMED, &tasks, &[probe], Some(&plan));
    assert_eq!(refused.len(), 1, "{refused:?}");
    assert_eq!(
        refused[0].1,
        ["paint"],
        "only the task whose route cannot run it"
    );
    assert!(
        refused[0].0.why.contains("lists this one nowhere"),
        "{}",
        refused[0].0.why
    );
}

/// Every route a refusal stops is listed once: the route a task's own selection takes blocks,
/// another member of its choice is listed and never blocks. A model only a choice offers never
/// refuses the route a run takes.
#[test]
fn every_refused_route_is_listed_and_only_a_taken_one_refuses() {
    const OTHER: &str = "gemini/gemini-4-neon";
    let refused = |message: &str| {
        RoutePlan::new(
            BTreeMap::new(),
            None,
            None,
            Some(PinRefusal::NoPath {
                message: message.to_owned(),
            }),
        )
    };
    let lanes = BTreeMap::from([(MODEL.to_owned(), lane(MODEL, "codex", AccessClass::Harness))]);
    let plan = ExecutionAccessPlan {
        pin: None,
        run: Routes::of(RoutePlan::new(lanes, None, Some("codex".to_owned()), None)),
        own: vec![(
            "paint".to_owned(),
            Routes {
                taken: refused("antigravity is not signed in"),
                others: vec![refused("claude-code is not installed")],
                open: false,
                alternatives: Vec::new(),
            },
        )],
    };
    let listed: Vec<(Option<&str>, bool)> = (plan.refused_routes().iter())
        .map(|route| (route.task, route.taken))
        .collect();
    assert_eq!(listed, [(Some("paint"), true), (Some("paint"), false)]);
    let mut offered = RoutePlan::new(
        BTreeMap::from([
            (MODEL.to_owned(), lane(MODEL, "codex", AccessClass::Harness)),
            (
                OTHER.to_owned(),
                LaneVerdict::Refused(AccessRefusal::new(OTHER, "gemini", Vec::new())),
            ),
        ]),
        None,
        Some("codex".to_owned()),
        None,
    );
    offered.offered.insert(OTHER.to_owned());
    assert!(
        offered.is_admitted(),
        "a model only a choice offers refuses nothing"
    );
    let plan = ExecutionAccessPlan {
        pin: None,
        run: Routes::of(offered),
        own: Vec::new(),
    };
    let taken: Vec<(&str, bool)> = plan.lanes().map(|row| (row.model, row.taken)).collect();
    assert_eq!(taken, [(OTHER, false), (MODEL, true)]);
}
