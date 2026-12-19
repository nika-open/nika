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
