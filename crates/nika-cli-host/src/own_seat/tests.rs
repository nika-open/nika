// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! What the check says of a model on a seat that does not serve it (#2577).

#![allow(clippy::expect_used, clippy::panic)]

use nika_display::check_render::VerdictLayers;
use nika_providers::probe::{ProviderProbe, harness_access_probe};

use crate::models_rung::verdict_layers_noted;
use crate::seat_advice::SeatAsk;

/// Each of `seats` installed and signed in, as the registry lists it.
fn machine(seats: &[&str]) -> Vec<ProviderProbe> {
    let rows = nika_harness::registry_with(&|_| None).expect("the static table");
    (seats.iter())
        .map(|seat| {
            let row = (rows.iter().find(|row| row.adapter.id == *seat)).expect("a shipped seat");
            let serves = row.serves.iter().map(|id| (*id).to_owned()).collect();
            harness_access_probe(*seat, serves, true, true, true)
        })
        .collect()
}

/// The layers the check gives `yaml` on a machine with `seats`, under `--access pin`.
fn layers(yaml: &str, pin: Option<&str>, seats: &[&str]) -> VerdictLayers {
    let wf = nika_schema::parse(
        yaml,
        nika_schema::FileId::new(0),
        nika_schema::ParseMode::Strict,
    )
    .expect("the fixture parses");
    let report = nika_check::check(&wf);
    let probes = machine(seats);
    let plan = nika_service_execution::access::resolve_plan_over(&wf, &report, None, pin, &probes);
    assert!(plan.is_admitted(), "{yaml}: {:?}", plan.refusal());
    let notes = super::notes(&SeatAsk::new(&wf, &report, None), &plan, &probes);
    verdict_layers_noted(&plan, true, &[], None, &notes)
}

/// One task that asks `model` by `verb`.
fn one(model: &str, verb: &str) -> String {
    format!("nika: t\nmodel: {model}\ntasks:\n  say:\n    {verb}: {{ prompt: hi }}\n")
}

/// The one blocker of a file that is not ready.
fn blocker(layers: &VerdictLayers) -> &str {
    assert_eq!(layers.run_ready(), Some(false), "{:?}", layers.access_lines);
    let [blocker] = layers.blockers.as_slice() else {
        panic!("one blocker: {:?}", layers.blockers);
    };
    blocker
}

/// A model whose vendor has its own application is not ready on another vendor's. The line names
/// the vendor's application when this machine would admit the file there, and nothing in its
/// place when it is not installed.
#[test]
fn a_model_is_not_ready_on_another_vendors_application() {
    for (model, seat, own, itself) in [
        (
            "anthropic/claude-sonnet-5-5",
            "codex",
            "claude-code",
            "openai/<name>",
        ),
        (
            "openai/gpt-6-sol",
            "claude-code",
            "codex",
            "anthropic/<name>",
        ),
        (
            "gemini/gemini-4-pro",
            "kimi-code",
            "gemini-cli",
            "moonshot/<name>",
        ),
    ] {
        let fact = format!("· `{seat}` does not serve this model · ");
        let itself = format!(
            "name a model of `{seat}` itself (`model: {itself}`; `nika doctor --seats {seat}` \
             lists those its adapter knows)"
        );
        let both = layers(&one(model, "agent"), Some(seat), &[seat, own]);
        let said = blocker(&both);
        assert!(
            said.starts_with(&format!("access: {model} → {seat} (harness · "))
                && said.contains(&format!(
                    "{fact}`{own}` does (`--access {own}`, or `via: {own}` in the file) · or \
                     {itself}"
                )),
            "{said}"
        );
        let there = layers(&one(model, "agent"), Some(own), &[seat, own]);
        assert_eq!(there.run_ready(), Some(true), "{:?}", there.blockers);
        let alone = layers(&one(model, "agent"), Some(seat), &[seat]);
        let said = blocker(&alone);
        assert!(said.contains(&format!("{fact}{itself}")), "{said}");
    }
}

/// An application that runs `agent:` tasks alone refuses every `infer:`: installed or not, an
/// `infer:` is never sent there.
#[test]
fn an_infer_is_never_sent_to_an_application_that_refuses_it() {
    for (model, own) in [
        ("gemini/gemini-2.5-pro", "gemini-cli"),
        ("moonshot/kimi-k3.1-pro", "kimi-code"),
        ("qwen/qwen3-max", "qwen-code"),
        ("opencode/big-pickle", "opencode"),
    ] {
        let infer = layers(&one(model, "infer"), Some("codex"), &["codex", own]);
        let said = blocker(&infer);
        for named in [
            format!("`{own}`"),
            format!("--access {own}"),
            format!("via: {own}"),
        ] {
            assert!(!said.contains(&named), "{own} runs no `infer:`: {said}");
        }
        assert!(
            said.contains(
                "`codex` does not serve this model: the run sends it no model name, so this \
                 `model:` has no effect · name a model of `codex` itself (`model: openai/<name>`"
            ),
            "{said}"
        );
        let agent = layers(&one(model, "agent"), Some("codex"), &["codex", own]);
        let said = blocker(&agent);
        assert!(said.contains(&format!("`{own}` does (")), "{said}");
    }
}

/// A direct `infer:` hands its application a name only under the application's own provider. Any
/// other one is dropped and the application answers with its default: never « ready ».
#[test]
fn a_model_the_run_never_names_is_not_ready() {
    for (model, seat, fact) in [
        (
            "mistral/mistral-large-latest",
            "codex",
            "`codex` does not serve this model: the run sends it no model name, so this `model:` \
             has no effect · name a model of `codex` itself (`model: openai/<name>`",
        ),
        (
            "openrouter/anthropic/claude-sonnet-5-5",
            "claude-code",
            "`claude-code` does not serve this model: the run sends it no model name, so this \
             `model:` has no effect · name a model of `claude-code` itself (`model: \
             anthropic/<name>`",
        ),
        (
            "anthropic/claude-sonnet-5-5",
            "copilot",
            "the run sends `copilot` no model name for it, so this `model:` has no effect · name \
             a model of `copilot` itself (`model: github/<name>`",
        ),
        (
            "claude/claude-sonnet-5-5",
            "claude-code",
            "the run sends `claude-code` no model name for it, so this `model:` has no effect · \
             name a model of `claude-code` itself (`model: anthropic/<name>`",
        ),
    ] {
        let infer = layers(&one(model, "infer"), Some(seat), &[seat]);
        let said = blocker(&infer);
        assert!(said.contains(fact), "{model} on {seat}: {said}");
        assert!(
            !infer.access_lines[0].contains("proven only by the run"),
            "a run that names no model proves none: {:?}",
            infer.access_lines
        );
    }
}

/// The vendor's own application, a seat whose session may offer the model, a session that is
/// told a model no application is known for, and an application asked for its own default stay
/// ready, the model proven only by the run.
#[test]
fn a_model_its_seat_may_offer_stays_ready() {
    let over_acp = "nika: t\nmodel: mistral/mistral-large-latest\nrun:\n  access: { via: codex, \
                    protocol: acp }\ntasks:\n  say:\n    infer: { prompt: hi }\n";
    for (yaml, seat) in [
        (one("anthropic/claude-sonnet-5-5", "infer"), "claude-code"),
        (one("openai/gpt-6-sol", "infer"), "codex"),
        (one("github/gpt-6-sol", "infer"), "copilot"),
        (one("anthropic/default", "infer"), "claude-code"),
        (one("gemini/gemini-3.5-flash-lite", "agent"), "antigravity"),
        (one("anthropic/claude-sonnet-5-5", "agent"), "copilot"),
        (one("mistral/mistral-large-latest", "agent"), "codex"),
        (over_acp.to_owned(), "codex"),
    ] {
        let layers = layers(&yaml, Some(seat), &[seat]);
        assert_eq!(layers.run_ready(), Some(true), "{yaml}: {layers:?}");
        assert!(layers.blockers.is_empty(), "{:?}", layers.blockers);
        assert!(
            layers.access_lines[0].contains("the model is proven only by the run"),
            "{:?}",
            layers.access_lines
        );
    }
}

/// A file with models of two vendors gets one sentence, once, whichever application is pinned:
/// it names both. Followed, every task is ready.
#[test]
fn a_file_of_two_vendors_is_told_both_applications_once() {
    let file = |plan: &str, write: &str| {
        format!(
            "nika: t\nmodel: openai/gpt-6-sol\ntasks:\n  plan:\n    infer: {{ prompt: p{plan} \
             }}\n  write:\n    infer: {{ prompt: w, model: anthropic/claude-sonnet-5-5{write} \
             }}\n  sum:\n    infer: {{ prompt: s, model: anthropic/claude-opus-5-6{write} }}\n"
        )
    };
    let seats = ["codex", "claude-code"];
    for (pin, order, unserved) in [
        (
            "codex",
            "`access: { via: claude-code }`, `access: { via: codex }`",
            2,
        ),
        (
            "claude-code",
            "`access: { via: claude-code }`, `access: { via: codex }`",
            1,
        ),
    ] {
        let layers = layers(&file("", ""), Some(pin), &seats);
        assert_eq!(layers.run_ready(), Some(false));
        assert_eq!(layers.blockers.len(), unserved, "{:?}", layers.blockers);
        let advice = format!(
            "give each task the application of its model ({order}), without `--access` · or name \
             a model of `{pin}` itself ("
        );
        let told = (layers.blockers.iter())
            .filter(|line| line.contains(&advice))
            .count();
        assert_eq!(told, 1, "{:?}", layers.blockers);
        for blocker in &layers.blockers {
            assert!(!blocker.contains("`--access c"), "never in turn: {blocker}");
        }
    }
    let followed = file(", access: { via: codex }", ", access: { via: claude-code }");
    let layers = layers(&followed, None, &seats);
    assert_eq!(layers.run_ready(), Some(true), "{:?}", layers.blockers);
}

/// A `via:` the file declares is judged against `--access`, which refuses another one: the
/// application is then named on the task, and the file so written is ready.
#[test]
fn a_file_that_declares_its_route_is_told_a_route_not_a_flag() {
    let file = |own: &str| {
        format!(
            "nika: t\nmodel: anthropic/claude-sonnet-5-5\nrun:\n  access: {{ via: codex }}\n\
             tasks:\n  say:\n    infer: {{ prompt: hi{own} }}\n"
        )
    };
    let seats = ["codex", "claude-code"];
    let declared = layers(&file(""), None, &seats);
    let said = blocker(&declared);
    assert!(
        said.contains(
            " · give each task the application of its model (`access: { via: claude-code }`) · or"
        ),
        "{said}"
    );
    let followed = layers(&file(", access: { via: claude-code }"), None, &seats);
    assert_eq!(followed.run_ready(), Some(true), "{:?}", followed.blockers);
}

/// An alternative of a `fallback:` list is reached only when the route before it served nothing:
/// on another vendor's application its line says so, and it never blocks a run that is ready.
#[test]
fn an_alternative_on_another_vendors_application_never_blocks() {
    let yaml = "nika: t\nmodel: anthropic/claude-sonnet-5-5\nrun:\n  access:\n    via: \
                claude-code\n    protocol: acp\n    fallback:\n      - { via: codex, protocol: \
                acp }\ntasks:\n  say:\n    agent: { prompt: hi }\n";
    let layers = layers(yaml, None, &["claude-code", "codex"]);
    assert_eq!(layers.run_ready(), Some(true), "{:?}", layers.blockers);
    assert!(layers.blockers.is_empty(), "{:?}", layers.blockers);
    assert!(
        (layers.access_lines.iter()).any(|line| line.contains("(fallback[0]) → codex")
            && line.ends_with("· `codex` does not serve this model")),
        "{:?}",
        layers.access_lines
    );
}
