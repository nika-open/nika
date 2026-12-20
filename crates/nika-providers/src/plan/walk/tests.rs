// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The walk over a list's routes by value: where a task starts, when the next route takes over
//! and when it never does, and the record each settles with.

use nika_types::access::{AccessProtocol, AccessRequirement, RouteLeft, RouteLeftAt};
use serde_json::{Value, json};

use super::RouteWalk;

/// A walk over `routes` (`via`, model, admitted at launch, class of a launch refusal), its
/// model decided as written, standing on its first usable route.
fn walk(routes: &[(&str, &str, bool, Option<RouteLeft>)]) -> RouteWalk {
    let mut walk = RouteWalk {
        count: routes.len(),
        decided: true,
        ..RouteWalk::default()
    };
    for (via, model, admitted, left) in routes {
        let asked = AccessRequirement::new()
            .with_via(Some((*via).to_owned()))
            .with_protocol(Some(AccessProtocol::Acp));
        walk.asked.push(Some(asked));
        walk.effective.push(Some((*model).to_owned()));
        walk.admitted.push((*admitted, *left));
    }
    walk.keep_rehearsals();
    walk.at = walk.first_usable(0).unwrap_or(0);
    walk
}

/// A walk over an API selection that writes `written` and runs `effective`, with one real
/// alternative of its own model behind it, its task model decided when `effective` is.
fn behind(written: &str, effective: Option<&str>) -> RouteWalk {
    let api = |via: &str| {
        AccessRequirement::new()
            .with_via(Some(via.to_owned()))
            .with_protocol(Some(AccessProtocol::Api))
    };
    let real = "openrouter/openai/gpt-5.5";
    let mut walk = RouteWalk {
        count: 2,
        decided: effective.is_some(),
        ..RouteWalk::default()
    };
    let _ = written; // the record names the model the run resolves, never the one written
    walk.asked.push(Some(api("openai")));
    walk.asked.push(Some(api("openrouter")));
    walk.effective.push(effective.map(str::to_owned));
    walk.effective.push(Some(real.to_owned()));
    walk.admitted.extend([(true, None), (true, None)]);
    walk.keep_rehearsals();
    walk
}

fn record(walk: &RouteWalk) -> Value {
    serde_json::from_str(&walk.record().expect("a list records")).expect("JSON text")
}

const CODEX: (&str, &str, bool, Option<RouteLeft>) = ("codex", "openai/gpt-5.5", true, None);
const CLAUDE: (&str, &str, bool, Option<RouteLeft>) =
    ("claude-code", "anthropic/claude-sonnet-4-6", true, None);

fn entry(index: usize, via: &str, model: &str, left: Option<(&str, &str)>) -> Value {
    json!({
        "index": index, "via": via, "protocol": "acp", "model": model,
        "left": left.map(|(class, _)| class), "at": left.map(|(_, at)| at),
    })
}

#[test]
fn a_route_refused_at_launch_is_recorded_and_the_task_starts_on_the_next() {
    let mut walk = walk(&[
        (
            "codex",
            "openai/gpt-5.5",
            false,
            Some(RouteLeft::Unreachable),
        ),
        CLAUDE,
    ]);
    assert_eq!(walk.route(), 1);
    walk.served();
    assert_eq!(
        record(&walk),
        json!([
            entry(
                0,
                "codex",
                "openai/gpt-5.5",
                Some(("unreachable", "launch"))
            ),
            entry(1, "claude-code", "anthropic/claude-sonnet-4-6", None),
        ])
    );
}

#[test]
fn a_session_refused_before_its_prompt_hands_over_and_the_next_serves() {
    let mut walk = walk(&[CODEX, CLAUDE]);
    assert_eq!(walk.route(), 0);
    walk.attempt_failed(Some((RouteLeft::NotOffered, RouteLeftAt::Session)));
    assert!(walk.hand_over());
    assert_eq!(walk.route(), 1);
    walk.served();
    assert_eq!(
        record(&walk),
        json!([
            entry(
                0,
                "codex",
                "openai/gpt-5.5",
                Some(("not_offered", "session"))
            ),
            entry(1, "claude-code", "anthropic/claude-sonnet-4-6", None),
        ])
    );
}

#[test]
fn a_failure_that_served_something_or_is_unknown_never_hands_over() {
    let mut walk = walk(&[CODEX, CLAUDE]);
    walk.attempt_failed(None);
    assert!(
        !walk.hand_over(),
        "a typed failure once the prompt was sent"
    );
    walk.failed();
    assert_eq!(
        record(&walk),
        json!([entry(0, "codex", "openai/gpt-5.5", None)])
    );
}

#[test]
fn every_attempt_on_a_route_must_have_served_nothing() {
    let mut walk = walk(&[CODEX, CLAUDE]);
    walk.attempt_failed(Some((RouteLeft::RateLimited, RouteLeftAt::FirstRequest)));
    walk.attempt_failed(None);
    assert!(
        !walk.hand_over(),
        "a retry that met another failure keeps the route"
    );
    walk.failed();
    assert_eq!(walk.tried.len(), 1);
    assert_eq!(walk.tried[0].left, None);
}

#[test]
fn the_last_route_that_served_nothing_records_its_class() {
    let mut walk = walk(&[CODEX, CLAUDE]);
    walk.attempt_failed(Some((RouteLeft::Quota, RouteLeftAt::FirstRequest)));
    assert!(walk.hand_over());
    walk.attempt_failed(Some((RouteLeft::SignedOut, RouteLeftAt::Session)));
    assert!(!walk.hand_over(), "no route is left");
    walk.failed();
    assert_eq!(
        record(&walk),
        json!([
            entry(
                0,
                "codex",
                "openai/gpt-5.5",
                Some(("quota", "first_request"))
            ),
            entry(
                1,
                "claude-code",
                "anthropic/claude-sonnet-4-6",
                Some(("signed_out", "session"))
            ),
        ])
    );
}

#[test]
fn a_timeout_leaves_the_route_in_force_with_no_class() {
    let mut walk = walk(&[CODEX, CLAUDE]);
    walk.attempt_failed(Some((RouteLeft::RateLimited, RouteLeftAt::FirstRequest)));
    // The task's `timeout:` fires during the retry's wait: the outcome is unknown.
    walk.unsettled();
    assert_eq!(
        record(&walk),
        json!([entry(0, "codex", "openai/gpt-5.5", None)])
    );
}

#[test]
fn an_alternative_equal_to_the_rendered_selection_is_skipped_never_tried_twice() {
    let mut walk = walk(&[CODEX, CODEX, CLAUDE]);
    walk.attempt_failed(Some((RouteLeft::NotOffered, RouteLeftAt::Session)));
    assert!(walk.hand_over());
    assert_eq!(walk.route(), 2, "the second codex is the selection again");
    walk.served();
    assert_eq!(
        record(&walk),
        json!([
            entry(
                0,
                "codex",
                "openai/gpt-5.5",
                Some(("not_offered", "session"))
            ),
            entry(
                1,
                "codex",
                "openai/gpt-5.5",
                Some(("same_route", "skipped"))
            ),
            entry(2, "claude-code", "anthropic/claude-sonnet-4-6", None),
        ])
    );
}

#[test]
fn a_task_without_a_list_records_nothing() {
    let mut walk = RouteWalk::default();
    walk.attempt_failed(Some((RouteLeft::Quota, RouteLeftAt::FirstRequest)));
    assert!(!walk.hand_over());
    walk.failed();
    walk.served();
    assert_eq!(walk.record(), None);
    assert_eq!(walk.route(), 0);
}

#[test]
fn a_rehearsal_never_hands_its_task_to_a_real_route() {
    let mut walk = RouteWalk {
        count: 3,
        decided: true,
        ..RouteWalk::default()
    };
    for (via, model) in [
        ("mock", "mock/echo"),
        ("mock", "mock/decision"),
        ("openrouter", "openrouter/openai/gpt-5.5"),
    ] {
        let asked = AccessRequirement::new()
            .with_via(Some(via.to_owned()))
            .with_protocol(Some(AccessProtocol::Api));
        walk.asked.push(Some(asked));
        walk.effective.push(Some(model.to_owned()));
        walk.admitted.push((true, None));
    }
    walk.keep_rehearsals();
    assert_eq!(walk.count, 2, "the list stops before the real route");
    assert_eq!(
        walk.attempt_failed(Some((RouteLeft::Quota, RouteLeftAt::FirstRequest))),
        1
    );
    assert!(walk.hand_over(), "a rehearsal may hand over to a rehearsal");
    walk.attempt_failed(Some((RouteLeft::Quota, RouteLeftAt::FirstRequest)));
    assert_eq!(walk.next_model(), None, "no route is left to take over");
    assert!(!walk.hand_over(), "never to the real route behind it");
    assert_eq!(walk.route(), 1);
}

#[test]
fn a_rehearsal_is_judged_on_the_model_the_run_resolves_never_the_one_written() {
    let quota = Some((RouteLeft::Quota, RouteLeftAt::FirstRequest));
    // Written real, run on the mock backend (an override): the real route is out of reach.
    let mut overridden = behind("openai/gpt-5.5", Some("mock/echo"));
    assert_eq!(overridden.count, 1);
    overridden.attempt_failed(quota);
    assert!(!overridden.hand_over());
    // Written on the mock backend, run on a real model: the list stays whole.
    let mut real = behind("mock/echo", Some("openai/gpt-5.5"));
    assert_eq!(real.count, 2);
    real.attempt_failed(quota);
    assert_eq!(real.next_model(), Some(Some("openrouter/openai/gpt-5.5")));
    assert!(real.hand_over());
}

#[test]
fn an_undecided_model_hands_over_only_once_a_render_says_it_is_real() {
    let quota = Some((RouteLeft::Quota, RouteLeftAt::FirstRequest));
    let mut silent = behind("${{ tasks.pick.output }}", None);
    silent.attempt_failed(quota);
    silent.rendered(None);
    assert_eq!(silent.next_model(), None, "undecided: fail closed");
    assert!(!silent.hand_over());
    let mut mock = behind("${{ tasks.pick.output }}", None);
    mock.attempt_failed(quota);
    mock.rendered(Some("mock/echo"));
    assert!(
        !mock.hand_over(),
        "a rendered rehearsal never reaches a real route"
    );
    let mut real = behind("${{ tasks.pick.output }}", None);
    real.attempt_failed(quota);
    real.rendered(Some("openai/gpt-5.5"));
    assert!(real.hand_over());
}

#[test]
fn a_real_selection_keeps_its_whole_list() {
    let mut walk = walk(&[CODEX, CLAUDE]);
    walk.keep_rehearsals();
    assert_eq!(walk.count, 2);
}

/// An API selection over `openai` (its key set or not on this machine) with an `openrouter`
/// alternative of its own model behind it, for one `agent:` task `t`, resolved as a run does.
fn api_plan(openai_signed_in: bool) -> crate::ExecutionAccessPlan {
    use crate::probe::{ExecutionLocus, ProviderProbe, ProviderReadiness};
    use nika_types::access::{AccessClass, SelectionSite};
    let probe = |id: &str, configured: bool| {
        let ready = ProviderReadiness::new(
            true,
            configured,
            None,
            None,
            true,
            ExecutionLocus::Cloud,
            AccessClass::Api,
        );
        ProviderProbe::new(
            id,
            true,
            configured,
            "",
            false,
            ready,
            "https://api.example.test",
        )
    };
    let api = |via: &str| {
        AccessRequirement::new()
            .with_via(Some(via.to_owned()))
            .with_protocol(Some(AccessProtocol::Api))
            .written_in(SelectionSite::Agent, SelectionSite::Agent)
    };
    let need = crate::ModelNeed::new("openai/gpt-5-mini", false, true);
    let ask = crate::RouteAsk::new(vec![need], crate::VerbNeeds::new(false, true))
        .asking(Some(api("openai")))
        .with_alternatives(vec![(
            api("openrouter"),
            Some("openrouter/openai/gpt-5.5".to_owned()),
        )]);
    let probes = [probe("openai", openai_signed_in), probe("openrouter", true)];
    crate::ExecutionAccessPlan::resolve(None, &[("t".to_owned(), ask)], &probes, None)
}

/// A model only a render decides does not keep a task on a selection the launch refused: nothing
/// ran there, so the task starts on the first route the launch admits (spec 01 §run · « At
/// launch »), and only a handover once it started waits for the render.
#[test]
fn an_undecided_task_starts_on_the_first_route_the_launch_admits() {
    let plan = api_plan(false);
    assert!(plan.is_admitted(), "{:?}", plan.refusal());
    let walk = RouteWalk::of(Some(&plan), "t", None);
    assert_eq!(walk.route(), 1, "the signed-out selection is passed");
    let decided = RouteWalk::of(Some(&plan), "t", Some("openai/gpt-5-mini"));
    assert_eq!(decided.route(), 1);
}

/// The record names the model each route was asked: once a render decides a model only it
/// could, the route that runs it records that model, never `null` (spec 17 §Routes tried).
#[test]
fn the_record_names_the_model_a_render_decided() {
    let plan = api_plan(true);
    let mut walk = RouteWalk::of(Some(&plan), "t", None);
    assert_eq!(walk.route(), 0);
    walk.rendered(Some("openai/gpt-5-mini"));
    walk.served();
    assert_eq!(
        record(&walk)[0]["model"],
        "openai/gpt-5-mini",
        "{}",
        record(&walk)
    );
}

/// A task that rides the run's route with an effort of its own (`reasoning:` alone) that the
/// route does not offer passes that route at launch, as the run's own selection would (spec 01
/// §run · Declared alternatives, « At launch »): `not_offered`, and the task starts on the next
/// route of the list. The run's own tasks keep the route, and without a list the same effort
/// still refuses the run.
#[test]
fn a_riders_effort_the_route_does_not_offer_passes_it_at_launch() {
    use crate::probe::{ExecutionLocus, ProviderProbe, ProviderReadiness};
    use nika_types::access::{AccessClass, SelectionSite};
    // The catalog lists `low · high · max` for this model: `xhigh` is not offered.
    const MODEL: &str = "deepseek/deepseek-flash";
    let probe = |id: &str| {
        let ready = ProviderReadiness::new(
            true,
            true,
            None,
            None,
            true,
            ExecutionLocus::Cloud,
            AccessClass::Api,
        );
        ProviderProbe::new(id, true, true, "", false, ready, "https://api.example.test")
    };
    let api = |via: &str| {
        AccessRequirement::new()
            .with_via(Some(via.to_owned()))
            .with_protocol(Some(AccessProtocol::Api))
    };
    let tasks = || {
        crate::RouteAsk::new(
            vec![crate::ModelNeed::new(MODEL, true, false)],
            crate::VerbNeeds::new(true, false),
        )
    };
    let ask = |listed: bool| {
        let run = tasks().asking(Some(api("deepseek")));
        let alternative = (
            api("openrouter"),
            Some("openrouter/openai/gpt-5.5".to_owned()),
        );
        let run = if listed {
            run.with_alternatives(vec![alternative])
        } else {
            run
        };
        let effort = (Some("xhigh".to_owned()), SelectionSite::Infer);
        run.ridden_by("think", tasks(), effort)
    };
    let probes = [probe("deepseek"), probe("openrouter")];
    let listed = crate::ExecutionAccessPlan::resolve(Some(&ask(true)), &[], &probes, None);
    assert!(listed.is_admitted(), "{:?}", listed.refusal());
    let think = listed.task_route_at("think", 0).expect("the selection");
    assert!(
        !think.is_admitted(),
        "the route does not offer the rider's effort"
    );
    assert_eq!(think.launch_left(), Some(RouteLeft::NotOffered));
    let walk = RouteWalk::of(Some(&listed), "think", Some(MODEL));
    assert_eq!(walk.route(), 1, "the rider starts on the alternative");
    let record: Value = serde_json::from_str(&walk.record().expect("a list")).expect("JSON");
    assert_eq!(
        (&record[0]["left"], &record[0]["at"]),
        (&json!("not_offered"), &json!("launch"))
    );
    assert_eq!(
        RouteWalk::of(Some(&listed), "write", Some(MODEL)).route(),
        0,
        "the run's own tasks keep the route"
    );
    let bare = crate::ExecutionAccessPlan::resolve(Some(&ask(false)), &[], &probes, None);
    assert!(
        !bare.is_admitted(),
        "without a list the effort refuses the run"
    );
}

/// A task `t` whose model only a render decides, under an `openai` selection no one knows here
/// (refused at launch), with two API alternatives behind it: `openrouter` naming a model of its
/// own, then `deepseek` naming none, so it asks the task's.
fn own_model_plan() -> crate::ExecutionAccessPlan {
    use crate::probe::{ExecutionLocus, ProviderProbe, ProviderReadiness};
    use nika_types::access::{AccessAlternative, AccessClass, SelectionSite};
    let probe = |id: &str| {
        let ready = ProviderReadiness::new(
            true,
            true,
            None,
            None,
            true,
            ExecutionLocus::Cloud,
            AccessClass::Api,
        );
        ProviderProbe::new(id, true, true, "", false, ready, "https://api.example.test")
    };
    let api = |via: &str| {
        AccessRequirement::new()
            .with_via(Some(via.to_owned()))
            .with_protocol(Some(AccessProtocol::Api))
            .written_in(SelectionSite::Agent, SelectionSite::Agent)
    };
    // The selection carries its list as the file wrote it, and the ask each route of it.
    let listed = vec![
        AccessAlternative::new("openrouter")
            .with_protocol(Some(AccessProtocol::Api))
            .with_model(Some(OWN_MODEL.to_owned())),
        AccessAlternative::new("deepseek").with_protocol(Some(AccessProtocol::Api)),
    ];
    let routes = (listed.iter().enumerate())
        .map(|(at, alt)| (alt.requirement(SelectionSite::Agent, at), alt.model.clone()))
        .collect();
    let ask = crate::RouteAsk::new(Vec::new(), crate::VerbNeeds::new(false, true))
        .asking(Some(api("openai").with_alternatives(listed)))
        .with_alternatives(routes);
    let probes = [probe("openrouter"), probe("deepseek")];
    crate::ExecutionAccessPlan::resolve(None, &[("t".to_owned(), ask)], &probes, None)
}

const OWN_MODEL: &str = "openrouter/openai/gpt-5.5";
const TASK_MODEL: &str = "deepseek/deepseek-flash";

/// The model an alternative names is that route's own, never the task's (spec 01 §run ·
/// Declared alternatives: an omitted `model:` is the task's). The walk starts on `openrouter`,
/// whose attempt rides its own model and whose session refuses before the prompt: that model
/// decides nothing for `deepseek`, which stays undecided, so no cap prices it and nothing hands
/// over to it. Once the task's own model is known, `deepseek` asks that one, the cap prices it
/// and the record names it (spec 17 §Routes tried, `model`: the model asked of the route).
#[test]
fn an_alternatives_own_model_never_decides_the_tasks() {
    let plan = own_model_plan();
    assert!(plan.is_admitted(), "{:?}", plan.refusal());
    let refused = Some((RouteLeft::NotOffered, RouteLeftAt::Session));
    let mut walk = RouteWalk::of(Some(&plan), "t", None);
    assert_eq!(walk.route(), 1, "the unknown selection is passed at launch");
    walk.rendered(Some(OWN_MODEL));
    walk.attempt_failed(refused);
    assert!(!walk.decided, "the alternative's model is not the task's");
    assert_eq!(walk.effective[2], None, "deepseek stays undecided");
    assert_eq!(
        walk.next_model(),
        None,
        "no cap prices deepseek at openrouter's model"
    );
    assert!(!walk.hand_over(), "undecided: nothing hands over");
    walk.failed();
    let failed = record(&walk);
    let routes: Vec<_> = (failed.as_array().expect("an array").iter())
        .map(|entry| (entry["index"].clone(), entry["model"].clone()))
        .collect();
    assert_eq!(
        routes,
        [(json!(0), Value::Null), (json!(1), json!(OWN_MODEL))],
        "deepseek is never reached, and no entry but openrouter's names its model: {failed}"
    );

    let mut known = RouteWalk::of(Some(&plan), "t", Some(TASK_MODEL));
    assert_eq!(known.route(), 1);
    known.rendered(Some(OWN_MODEL));
    known.attempt_failed(refused);
    assert_eq!(
        known.next_model(),
        Some(Some(TASK_MODEL)),
        "the cap prices the task's model"
    );
    assert!(known.hand_over());
    assert_eq!(known.route(), 2);
    known.served_on(None);
    let served = record(&known);
    assert_eq!(
        (&served[1]["model"], &served[1]["left"], &served[1]["at"]),
        (&json!(OWN_MODEL), &json!("not_offered"), &json!("session"))
    );
    assert_eq!(
        (&served[2]["via"], &served[2]["model"], &served[2]["left"]),
        (&json!("deepseek"), &json!(TASK_MODEL), &Value::Null),
        "{served}"
    );
}
