// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Which selection serves a task: replaced whole, never merged; an effort belongs to a route;
//! an input picks among the routes the file names.

use std::collections::BTreeMap;

use nika_types::access::{AccessProtocol, AccessRequirement, SelectionSite};
use serde_json::{Value, json};

use super::{Selection, UnpickedRoute, task_candidates, task_requirement};
use crate::raw::RawWorkflow;
use crate::{FileId, ParseMode, parse};

fn wf(yaml: &str) -> RawWorkflow {
    parse(yaml, FileId::new(0), ParseMode::Strict).expect("parses")
}

fn asked(wf: &RawWorkflow, id: &str) -> Option<AccessRequirement> {
    asked_with(wf, id, &BTreeMap::new()).expect("a picked route")
}

fn asked_with(
    wf: &RawWorkflow,
    id: &str,
    inputs: &BTreeMap<String, Value>,
) -> Result<Option<AccessRequirement>, UnpickedRoute> {
    let task = wf
        .tasks
        .iter()
        .find(|task| task.value.id.value == id)
        .expect("the task");
    task_requirement(wf, &task.value, inputs)
}

const RUN: &str = "nika: t\nrun:\n  access: { via: codex, protocol: acp, service_tier: fast }\n  \
                   reasoning: { effort: high }\ntasks:\n";

#[test]
fn the_run_serves_a_task_that_selects_nothing_and_no_task_that_calls_no_model() {
    let wf = wf(&format!(
        "{RUN}  ask:\n    infer: {{ prompt: hi }}\n  shell:\n    exec: {{ command: [\"true\"] }}\n"
    ));
    let run = asked(&wf, "ask").expect("the run's");
    assert_eq!(
        run.identity(),
        "via=codex;protocol=acp;service_tier=fast;effort=high"
    );
    assert_eq!(run.access_field("via"), "run.access.via");
    assert_eq!(asked(&wf, "shell"), None);
    let own = |id: usize| Selection::of_task(&wf, &wf.tasks[id].value).map(|s| s.is_own());
    assert_eq!(own(0), Some(false));
    assert_eq!(own(1), None, "exec calls no model");
}

/// A task's `access:` takes the run's place whole: the tier and the protocol it leaves out are
/// absent, and the run's effort, another route's native value, does not travel.
#[test]
fn an_own_access_replaces_the_runs_whole_and_asks_for_no_effort() {
    let wf = wf(&format!(
        "{RUN}  paint:\n    agent: {{ prompt: go, access: {{ via: antigravity }} }}\n"
    ));
    let own = asked(&wf, "paint").expect("its own");
    assert_eq!(own.via.as_deref(), Some("antigravity"));
    assert_eq!(own.protocol, None, "absent, never the run's acp");
    assert_eq!(own.service_tier, None);
    assert_eq!(own.effort, None, "an effort belongs to a route");
    assert_eq!(own.access_field("via"), "agent.access.via");
}

/// `reasoning:` alone keeps the run's route and asks it for that effort; beside an own
/// `access:` it is asked of that one.
#[test]
fn an_own_reasoning_is_asked_of_the_route_that_serves_the_task() {
    let wf = wf(&format!(
        "{RUN}  think:\n    infer: {{ prompt: hi, reasoning: {{ effort: max }} }}\n  paint:\n    \
         agent: {{ prompt: go, access: {{ via: antigravity }}, reasoning: {{ effort: low }} }}\n"
    ));
    let think = asked(&wf, "think").expect("declared");
    assert_eq!(
        think.identity(),
        "via=codex;protocol=acp;service_tier=fast;effort=max"
    );
    assert_eq!(think.access_site, SelectionSite::Run);
    assert_eq!(think.effort_field(), "infer.reasoning.effort");
    let paint = asked(&wf, "paint").expect("declared");
    assert_eq!(paint.identity(), "via=antigravity;effort=low");
    let selection = |id: usize| Selection::of_task(&wf, &wf.tasks[id].value).expect("a task");
    assert!(
        !selection(0).is_own(),
        "`reasoning:` alone keeps the run's route"
    );
    assert_eq!(
        selection(0).own_effort(),
        Some((Some("max"), SelectionSite::Infer))
    );
    assert!(selection(0).asks_its_own());
    assert!(selection(1).is_own(), "an own `access:` is an own route");
    assert_eq!(selection(1).own_effort(), None, "asked of its own route");
    assert!(selection(1).asks_its_own());
}

#[test]
fn nothing_declared_asks_for_nothing() {
    let wf = wf("nika: t\ntasks:\n  ask:\n    infer: { prompt: hi }\n");
    assert_eq!(asked(&wf, "ask"), None);
    assert!(task_candidates(&wf, &wf.tasks[0].value).is_empty());
}

fn choice(input: &str) -> RawWorkflow {
    wf(&format!(
        "nika: t\ninputs:\n  seat: {input}\nrun:\n  access: {{ via: openai, protocol: api }}\n\
         tasks:\n  paint:\n    agent:\n      prompt: go\n      access: {{ via: \"${{{{ inputs.seat \
         }}}}\", protocol: acp }}\n"
    ))
}

/// The caller's word wins over the default, and the rendered word is the selection: what the
/// record names and what a resume compares.
#[test]
fn the_rendered_word_is_the_selection() {
    let wf = choice("{ type: { enum: [codex, antigravity] }, default: codex }");
    let defaulted = asked(&wf, "paint").expect("declared");
    assert_eq!(defaulted.via.as_deref(), Some("codex"));
    assert_eq!(defaulted.protocol, Some(AccessProtocol::Acp));
    let picked = BTreeMap::from([("seat".to_owned(), json!("antigravity"))]);
    let picked = asked_with(&wf, "paint", &picked).expect("offered");
    assert_eq!(
        picked.expect("declared").to_json(),
        json!({"via": "antigravity", "protocol": "acp"})
    );
}

/// No value, or one the file does not offer, gives no route at all: never the default in its
/// place, never the run's.
#[test]
fn a_value_the_file_does_not_offer_picks_no_route() {
    let wf = choice("{ type: { enum: [codex, antigravity] }, default: codex }");
    for value in [
        json!("claude-code"),
        json!(""),
        json!(null),
        json!(["codex"]),
    ] {
        let inputs = BTreeMap::from([("seat".to_owned(), value.clone())]);
        let refused = asked_with(&wf, "paint", &inputs).expect_err("not offered");
        assert_eq!(
            refused,
            UnpickedRoute::NotOffered {
                field: "agent.access.via".to_owned(),
                input: "seat".to_owned(),
                value: value.to_string(),
                offered: "codex · antigravity".to_owned(),
            }
        );
    }
    let required = choice("{ type: { enum: [codex, antigravity] }, required: true }");
    assert_eq!(
        asked_with(&required, "paint", &BTreeMap::new()).expect_err("no value"),
        UnpickedRoute::Unbound {
            field: "agent.access.via".to_owned(),
            input: "seat".to_owned(),
        }
    );
}

/// Check judges every member as if it were written there, whatever the default is.
#[test]
fn every_member_of_a_choice_is_a_candidate() {
    let wf = choice("{ type: { enum: [codex, antigravity] }, required: true }");
    let routes: Vec<_> = task_candidates(&wf, &wf.tasks[0].value)
        .into_iter()
        .map(|asked| (asked.via.unwrap_or_default(), asked.protocol))
        .collect();
    assert_eq!(
        routes,
        [
            ("codex".to_owned(), Some(AccessProtocol::Acp)),
            ("antigravity".to_owned(), Some(AccessProtocol::Acp)),
        ]
    );
}

/// An input that gives no route speaks the access family's no-path code.
#[test]
fn an_unpicked_route_is_a_refused_access_path() {
    use nika_error::traits::NikaErrorCode as _;
    let unpicked = UnpickedRoute::Unbound {
        field: "run.access.via".to_owned(),
        input: "seat".to_owned(),
    };
    assert_eq!(unpicked.spec_code(), "NIKA-1800");
}
