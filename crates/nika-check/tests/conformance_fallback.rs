// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
#![allow(clippy::expect_used, clippy::panic)]
#![allow(clippy::disallowed_methods)]

//! Spec conformance · declared alternatives (spec 01 §run · Declared alternatives): the static
//! fixtures of a `fallback:` list, named one by one so a pin without them fails here, and what
//! `nika check` shows of a list (each route a destination, the ceiling at the dearest route).

mod common;

use common::{fixture_dirs, fixture_verdict, skip_in_mutants_sandbox, spec_dir};
use nika_schema::parser::{ParseMode, parse};
use nika_schema::source::FileId;

/// Every static fixture the list brought, by tier directory.
const LIST_FIXTURES: [(&str, &[&str]); 3] = [
    (
        "core/envelope",
        &[
            "103-run-access-fallback-list-passes",
            "104-task-access-fallback-list-passes",
            "105-access-fallback-via-from-input-passes",
            "106-access-fallback-alternative-profile-passes",
            "107-access-fallback-alternative-every-key-passes",
            "108-access-fallback-empty-list-refused",
            "109-access-fallback-five-alternatives-refused",
            "110-access-fallback-alternative-unknown-key-refused",
            "111-access-fallback-alternative-without-via-refused",
            "112-access-fallback-alternative-via-from-input-refused",
            "113-access-fallback-alternative-without-protocol-refused",
            "114-access-fallback-alternative-model-template-refused",
            "115-access-fallback-alternative-effort-template-refused",
            "116-access-fallback-inside-an-alternative-refused",
            "117-access-fallback-list-without-via-refused",
            "118-access-fallback-duplicate-alternative-refused",
            "119-access-fallback-alternative-equal-to-selection-refused",
            "120-access-fallback-alternative-profile-api-refused",
            "121-access-fallback-list-without-protocol-refused",
            "122-access-fallback-alternative-other-protocol-refused",
        ],
    ),
    (
        "core/verbs-shape",
        &[
            "058-agent-vision-alternatives-on-seats-valid",
            "059-agent-images-draw-alternative-codex-refused",
            "060-agent-images-draw-alternatives-claude-code-valid",
        ],
    ),
    (
        "core/infer-classify",
        &["032-decision-model-alternative-without-classify-refused"],
    ),
];

#[test]
fn every_static_fixture_of_a_list_holds() {
    if skip_in_mutants_sandbox() {
        return;
    }
    let mut failures = Vec::new();
    for (tier, names) in LIST_FIXTURES {
        let root = spec_dir().join("conformance/tests").join(tier);
        let mut walked: Vec<String> = Vec::new();
        for dir in fixture_dirs(&root) {
            let Some(name) = dir.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if !names.contains(&name) {
                continue;
            }
            walked.push(name.to_owned());
            if let Some(failure) = fixture_verdict(&dir, false) {
                failures.push(format!("{tier}/{name} · {failure}"));
            }
        }
        walked.sort();
        assert_eq!(
            walked, names,
            "the pinned spec lacks a fixture of {tier} — set NIKA_SPEC_DIR to its pin"
        );
    }
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
}

fn check(yaml: &str) -> nika_check::CheckReport {
    let wf = parse(yaml, FileId::new(0), ParseMode::Strict).expect("parses");
    nika_check::check(&wf)
}

/// A list of seats behind a seat: each route the call may take receives the prompt.
const SEATS: &str = "nika: seats\nmodel: openai/gpt-5.5\ntasks:\n  paint:\n    agent:\n      \
                     access:\n        via: codex\n        protocol: acp\n        fallback:\n          \
                     - { via: claude-code, protocol: acp, model: anthropic/claude-sonnet-4-6 }\n      \
                     prompt: draw\n";

#[test]
fn each_route_of_a_list_is_a_seat_the_prompt_goes_through() {
    let report = check(SEATS);
    let seats: Vec<(Option<&str>, Vec<&str>)> = (report.data_journey.seats.iter())
        .map(|seat| {
            let tasks = seat.tasks.iter().map(String::as_str).collect();
            (seat.seat.id.as_deref(), tasks)
        })
        .collect();
    assert_eq!(
        seats,
        [
            (Some("codex"), vec!["paint"]),
            (Some("claude-code"), vec!["paint"])
        ]
    );
    let endpoints: Vec<(&str, Option<&str>)> = (report.data_journey.model_endpoints.iter())
        .map(|ep| {
            let seat = ep.seat.as_ref().and_then(|s| s.id.as_deref());
            (ep.model.as_str(), seat)
        })
        .collect();
    assert_eq!(
        endpoints,
        [
            ("openai/gpt-5.5", Some("codex")),
            ("anthropic/claude-sonnet-4-6", Some("claude-code"))
        ]
    );
}

#[test]
fn an_api_alternative_is_a_destination_of_its_own() {
    let report = check(
        "nika: apis\nmodel: openai/gpt-5.5\ntasks:\n  ask:\n    infer:\n      prompt: hi\n      \
         access:\n        via: openai\n        protocol: api\n        fallback:\n          - { \
         via: openrouter, protocol: api, model: openrouter/openai/gpt-5.5 }\n",
    );
    let providers: Vec<&str> = (report.data_journey.model_endpoints.iter())
        .map(|ep| ep.provider.as_str())
        .collect();
    assert_eq!(providers, ["openai", "openrouter"]);
    assert!(
        report.data_journey.seats.is_empty(),
        "an API seats no session"
    );
}

#[test]
fn the_ceiling_is_priced_at_the_dearest_route_and_reads_unknown_for_an_unpriced_one() {
    let (cheap, dear) = (
        "anthropic/claude-haiku-4-5-20251001",
        "anthropic/claude-opus-4-5-20251101",
    );
    let price = |m: &str| nika_catalog::find_pricing_for(m).map(|p| p.output_per_million);
    let (Some(low), Some(high)) = (price(cheap), price(dear)) else {
        panic!("the catalog prices both models");
    };
    assert!(low < high, "{cheap} costs less than {dear}");
    let listed = |task: &str, alternative: &str| {
        format!(
            "nika: priced\ntasks:\n  ask:\n    infer:\n      model: {task}\n      max_tokens: \
             1000\n      prompt: hi\n      access:\n        via: anthropic\n        protocol: \
             api\n        fallback:\n          - {{ via: openrouter, protocol: api, model: \
             {alternative} }}\n"
        )
    };
    let report = check(&listed(cheap, dear));
    assert_eq!(report.cost.tasks[0].model.as_deref(), Some(dear));
    let report = check(&listed(dear, cheap));
    assert_eq!(report.cost.tasks[0].model.as_deref(), Some(dear));
    let report = check(&listed(cheap, "fakecloud/agent-model"));
    assert_eq!(
        report.cost.tasks[0].model.as_deref(),
        Some("fakecloud/agent-model")
    );
    assert_eq!(
        report.cost.tasks[0].usd, None,
        "an unpriced route reads unknown"
    );
    assert!(report.cost.has_unbounded);
}

#[test]
fn a_draw_on_an_alternative_that_brings_its_own_channel_names_the_alternative() {
    let report = check(
        "nika: drawn\nmodel: anthropic/claude-sonnet-4-6\npermits:\n  fs: { write: \
         [\"./out/**\"] }\n  tools: [\"nika:image_generate\"]\ntasks:\n  banner:\n    agent:\n      \
         access:\n        via: claude-code\n        protocol: acp\n        fallback:\n          - \
         { via: codex, protocol: acp, model: openai/gpt-5.5 }\n      prompt: draw\n      images:\n        \
         draw: { model: \"openai/gpt-image-2\" }\n        save: \"./out/banner.png\"\n",
    );
    let refused: Vec<(&str, &str, &str)> = (report.run_decl_findings.iter())
        .map(|f| (f.task.as_str(), f.source, f.code))
        .collect();
    assert_eq!(refused, [("banner", "images draw", "NIKA-INFER-006")]);
    let detail = &report.run_decl_findings[0].detail;
    assert!(
        detail.contains("agent.access.fallback[0].via: codex"),
        "{detail}"
    );
}

/// A task under `infer:` on `selection` (reached `via0`) with `alternative` (reached `via1`)
/// behind it, every route an API, with `max_tokens` when given.
fn priced_list(
    (selection, via0): (&str, &str),
    (alternative, via1): (&str, &str),
    max_tokens: Option<u32>,
    classify: bool,
) -> String {
    let tokens = max_tokens.map_or_else(String::new, |n| format!("      max_tokens: {n}\n"));
    let options = if classify {
        "      classify:\n        options:\n          a: \"the first\"\n          b: \"the second\"\n"
    } else {
        ""
    };
    format!(
        "nika: priced\ntasks:\n  ask:\n    infer:\n      model: {selection}\n{tokens}      prompt: \
         hi\n{options}      access:\n        via: {via0}\n        protocol: api\n        fallback:\n          \
         - {{ via: {via1}, protocol: api, model: {alternative} }}\n"
    )
}

/// The ceiling charges each route per call (spec 07): a free-output decision model at its
/// request limit and input rate, a generative one at `max_tokens` and its output rate. With a
/// small `max_tokens`, the decision model is the dearest route whatever its output price, in
/// either order.
#[test]
fn each_route_is_ranked_by_what_the_ceiling_charges_per_call() {
    let (decision, generative) = ("typesafe/jev-1.14.0", "anthropic/claude-haiku-4-5-20251001");
    let free = nika_check::analyzer::free_output_call_usd(decision).expect("a free-output model");
    let rate = nika_catalog::find_pricing_for(generative)
        .expect("a priced model")
        .output_per_million;
    let small = 10.0 * rate / 1_000_000.0;
    assert!(small < free, "{small} per call is below {free}");
    for routes in [
        ((generative, "anthropic"), (decision, "typesafe")),
        ((decision, "typesafe"), (generative, "anthropic")),
    ] {
        let report = check(&priced_list(routes.0, routes.1, Some(10), true));
        let task = &report.cost.tasks[0];
        assert_eq!(task.model.as_deref(), Some(decision), "{routes:?}");
        assert_eq!(task.usd, Some(free), "{routes:?}");
    }
}

/// A priced selection with an unpriced local alternative: the worst case reads unknown, and the
/// floor stays the selection's, which a run starts on first try. A zero budget and a budget
/// below that floor both refuse, as they do without the list.
#[test]
fn an_unpriced_alternative_never_hides_the_floor_of_a_priced_selection() {
    let selection = ("anthropic/claude-haiku-4-5-20251001", "anthropic");
    let local = ("ollama/llama3", "ollama");
    let rate = nika_catalog::find_pricing_for(selection.0)
        .expect("a priced model")
        .output_per_million;
    let floor = 1_000.0 * rate / 1_000_000.0;
    let bounded = check(&priced_list(selection, local, Some(1_000), false));
    let task = &bounded.cost.tasks[0];
    assert_eq!(
        task.usd, None,
        "an unpriced route makes the worst case unknown"
    );
    assert_eq!(task.min_path_usd, Some(floor));
    assert!(bounded.cost.has_unbounded);
    assert!((bounded.cost.min_path_total_usd - floor).abs() < f64::EPSILON);
    assert!(nika_check::floor_refusal(bounded.cost.min_path_total_usd, 0.0).is_some());
    assert!(nika_check::floor_refusal(bounded.cost.min_path_total_usd, floor / 2.0).is_some());
    let unbounded = check(&priced_list(selection, local, None, false));
    let refused = unbounded
        .cost
        .zero_budget_refusal(0.0)
        .expect("a zero budget refuses");
    assert!(refused.contains("`ask`"), "{refused}");
}

/// A task that rehearses on the mock backend still names a real alternative: it is a route the
/// call may take, a destination of its own, and where a secret in the prompt goes.
#[test]
fn a_rehearsal_task_names_its_real_alternative_and_where_a_secret_goes() {
    let report = check(
        "nika: rehearse\nsecrets:\n  token: { source: env, key: T }\ntasks:\n  ask:\n    \
         infer:\n      model: mock/echo\n      prompt: \"use ${{ secrets.token }}\"\n      \
         access:\n        via: mock\n        protocol: api\n        fallback:\n          - { via: \
         openrouter, protocol: api, model: openrouter/openai/gpt-5.5 }\n",
    );
    let providers: Vec<&str> = (report.data_journey.model_endpoints.iter())
        .map(|ep| ep.provider.as_str())
        .collect();
    assert!(providers.contains(&"openrouter"), "{providers:?}");
    let flows: Vec<&str> = (report.data_journey.secrets_used.iter())
        .filter(|used| used.name == "token")
        .flat_map(|used| used.flows_to.iter().map(String::as_str))
        .collect();
    assert!(flows.contains(&"openrouter"), "{flows:?}");
}

/// Without the frozen plan, a launch may start on any route of the list (the ones before it
/// refused at launch): the floor is the highest a priced route can start at.
#[test]
fn without_a_plan_the_floor_is_the_dearest_priced_route_a_launch_can_start_on() {
    let (cheap, dear) = (
        ("anthropic/claude-haiku-4-5-20251001", "anthropic"),
        ("openai/gpt-daybreak-red-latest", "openai"),
    );
    let at = |model: &str| {
        let rate = nika_catalog::find_pricing_for(model).expect("a priced model");
        1_000.0 * rate.output_per_million / 1_000_000.0
    };
    assert!(at(cheap.0) < at(dear.0));
    let report = check(&priced_list(cheap, dear, Some(1_000), false));
    assert_eq!(report.cost.tasks[0].min_path_usd, Some(at(dear.0)));
    assert_eq!(
        nika_check::route_call_usd(cheap.0, Some(1_000)),
        Some(at(cheap.0)),
        "the per-call price a launch with its plan reads"
    );
}

/// A route that reasons beyond `max_tokens` is named even when another route of the list is
/// the dearest, in either order.
#[test]
fn a_route_that_reasons_beyond_its_bound_is_named_whichever_route_is_the_dearest() {
    let (decision, reasoning) = ("typesafe/jev-1.14.0", "xai/grok-4.7");
    assert!(nika_catalog::admission::reasons_beyond_bound(reasoning));
    for routes in [
        ((decision, "typesafe"), (reasoning, "xai")),
        ((reasoning, "xai"), (decision, "typesafe")),
    ] {
        let report = check(&priced_list(routes.0, routes.1, Some(10), true));
        let task = &report.cost.tasks[0];
        assert_eq!(task.model.as_deref(), Some(decision), "the dearest route");
        assert!(task.reasoning_beyond, "{routes:?}");
        let named = task.reasoning_model.as_deref().or(task.model.as_deref());
        assert_eq!(named, Some(reasoning), "{routes:?}");
    }
}
