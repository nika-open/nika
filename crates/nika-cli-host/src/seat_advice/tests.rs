// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The seat a refusal advises (#2453).

#![allow(clippy::expect_used)]

use nika_providers::probe::{ProviderProbe, harness_access_probe};

use super::{SeatAsk, admits, advice_over};

fn workflow(model: &str, verb: &str) -> (nika_schema::raw::RawWorkflow, nika_check::CheckReport) {
    let yaml = format!(
        "nika: advice\nmodel: {model}\ntasks:\n  say:\n    {verb}:\n      prompt: \"Answer with \
         the single word ready.\"\n"
    );
    let wf = nika_schema::parse(
        &yaml,
        nika_schema::source::FileId::new(0),
        nika_schema::ParseMode::Strict,
    )
    .expect("the fixture parses");
    let report = nika_check::check(&wf);
    (wf, report)
}

/// The seats of the machine the issue was found on, each detected and signed in: Kimi Code
/// and Antigravity run `agent:` only, Codex and Claude Code answer `infer:` too.
fn machine() -> Vec<ProviderProbe> {
    let seat = |id: &str, serves: &str| {
        harness_access_probe(id, vec![serves.to_owned()], true, true, true)
    };
    vec![
        seat("kimi-code", "moonshot"),
        seat("antigravity", "google"),
        seat("codex", "openai"),
        seat("claude-code", "anthropic"),
    ]
}

/// The order the ready seats are read in puts the refused one first: it is skipped, and the seat
/// named is one the same plan resolution admits under `--access`, which refused the first.
#[test]
fn the_advised_seat_is_admitted_by_the_plan_that_refused_the_first() {
    let probes = machine();
    let ready = ["kimi-code", "antigravity", "codex", "claude-code"];
    for (model, verb, refused) in [
        ("openai/gpt-6-sol", "infer", "kimi-code"),
        ("moonshot/kimi-k3.1-pro", "infer", "kimi-code"),
        ("moonshot/kimi-k3.1-pro", "infer", "antigravity"),
        ("openai/gpt-6-sol", "agent", "codex"),
    ] {
        let (wf, report) = workflow(model, verb);
        let ask = SeatAsk::new(&wf, &report, None);
        assert!(
            !admits(&ask, refused, &probes) || verb == "agent",
            "{model} {verb}: `{refused}` is refused by the plan"
        );
        let line = advice_over(&ask, &ready, Some(refused), &probes).expect("a line is said");
        assert!(
            !line.contains(&format!("`--access {refused}`")),
            "{model} {verb}: never the refused seat: {line}"
        );
        if let Some(named) = line
            .split("`--access ")
            .nth(1)
            .and_then(|rest| rest.split('`').next())
        {
            assert!(
                admits(&ask, named, &probes),
                "{model} {verb}: `{named}` is admitted by the same plan: {line}"
            );
            if verb == "infer" {
                for agent_only in ["kimi-code", "antigravity"] {
                    assert_ne!(
                        named, agent_only,
                        "an agent-only seat never serves infer: {line}"
                    );
                }
            }
        } else {
            assert!(line.starts_with("no other seat ready"), "{line}");
        }
    }
}

/// With no other seat the plan admits, the line says so and names the ways out; with no seat
/// involved and none admitted, nothing is said.
#[test]
fn with_no_other_seat_the_line_says_so_and_names_the_ways_out() {
    let probes = vec![harness_access_probe(
        "kimi-code",
        vec!["moonshot".to_owned()],
        true,
        true,
        true,
    )];
    let (wf, report) = workflow("moonshot/kimi-k3.1-pro", "infer");
    let ask = SeatAsk::new(&wf, &report, None);
    assert_eq!(
        advice_over(&ask, &["kimi-code"], Some("kimi-code"), &probes).as_deref(),
        Some(
            "no other seat ready on this machine can run this workflow in place of \
             `kimi-code`: name a model whose API key is set (`model: <provider>/<name>`), or \
             write the step as an `agent:` task, which a seat runs as a session"
        )
    );
    assert_eq!(advice_over(&ask, &["kimi-code"], None, &probes), None);
}

/// A Claude model is advised to the signed-in application that serves Claude (`claude-code`)
/// before a seat that merely admits every model (`codex`), even when `codex` is read first.
#[test]
fn advice_names_the_seat_that_serves_the_model_first() {
    let probes = vec![
        harness_access_probe("codex", vec!["openai".to_owned()], true, true, true),
        harness_access_probe(
            "claude-code",
            vec!["anthropic".to_owned()],
            true,
            true,
            true,
        ),
    ];
    let (wf, report) = workflow("anthropic/claude-sonnet-5-5", "infer");
    let ask = SeatAsk::new(&wf, &report, None);
    let line = advice_over(&ask, &["codex", "claude-code"], None, &probes).expect("a line is said");
    assert_eq!(
        line,
        "or use a seat present on this machine: `--access claude-code` (its login is judged at run)"
    );
    let line = advice_over(&ask, &["claude-code", "codex"], None, &probes).expect("a line is said");
    assert!(line.contains("`--access claude-code`"), "{line}");
}

/// A structured `infer:` is never advised to a seat whose one-shot answers text alone.
#[test]
fn a_structured_answer_is_never_advised_to_a_text_only_seat() {
    let yaml = "nika: advice\nmodel: openai/gpt-6-sol\ntasks:\n  say:\n    infer:\n      prompt: \
                \"Name a fruit.\"\n      schema: { type: object, properties: { fruit: { type: \
                string } } }\n";
    let wf = nika_schema::parse(
        yaml,
        nika_schema::source::FileId::new(0),
        nika_schema::ParseMode::Strict,
    )
    .expect("the fixture parses");
    let report = nika_check::check(&wf);
    let ask = SeatAsk::new(&wf, &report, None);
    let probes = vec![
        harness_access_probe("copilot", vec!["github".to_owned()], true, true, true),
        harness_access_probe("codex", vec!["openai".to_owned()], true, true, true),
    ];
    assert!(!admits(&ask, "copilot", &probes));
    let line = advice_over(&ask, &["copilot", "codex"], Some("kimi-code"), &probes);
    assert!(
        line.as_deref()
            .is_some_and(|line| line.contains("`--access codex`")),
        "{line:?}"
    );
}
