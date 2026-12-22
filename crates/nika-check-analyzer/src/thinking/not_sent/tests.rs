// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! What a route is not sent of a task's `thinking:` (#2587): one line per task and route, naming
//! the part and the way out, and none where the route is sent it or the block asks nothing new.

#![allow(clippy::expect_used)]

use nika_schema::parser::{ParseMode, parse};
use nika_schema::source::FileId;

use super::*;

fn lines_of(yaml: &str) -> Vec<ThinkingFinding> {
    let wf = parse(yaml, FileId::new(0), ParseMode::Strict).expect("fixture parses");
    thinking_not_sent(&wf)
}

/// One `infer:` on `model` with the `thinking:` `block`, and `head` keys above the tasks.
fn asking(head: &str, model: &str, block: &str) -> String {
    format!(
        "nika: w\n{head}tasks:\n  t:\n    infer:\n      prompt: hi\n      model: \"{model}\"\n      \
         max_tokens: 4096\n      thinking: {block}\n"
    )
}

/// The one line `yaml` draws, on the task `t`.
fn the_line(yaml: &str) -> ThinkingFinding {
    let mut lines = lines_of(yaml);
    assert_eq!(lines.len(), 1, "{lines:?}\n{yaml}");
    assert_eq!(lines[0].task, "t");
    lines.remove(0)
}

const OFF: &str = "{ enabled: false }";
const ON: &str = "{ enabled: true }";
const BUDGET: &str = "{ enabled: true, budget_tokens: 2000 }";

/// Every provider the switch is not sent to: the line names the model and asks for room, whatever
/// the model is (no list of models decides it). It says the model may still reason where the
/// catalog records that it does, and that the model decides where it records nothing.
#[test]
fn an_off_switch_no_field_carries_is_said() {
    for model in [
        "openai/gpt-6.1-terra",
        "mistral/mistral-large-latest",
        "xai/a-model",
        "groq/a-maker/a-model",
        "scaleway/a-model",
        "openrouter/a-maker/a-model",
        "moonshot/a-model",
        "nvidia/a-model",
        "huggingface/a-model",
        "lmstudio/a-model",
        "vllm/a-model",
        "localai/a-model",
        "anthropic/claude-sonnet-5-5",
        "gemini/gemini-2.5-pro",
    ] {
        let line = the_line(&asking("", model, OFF));
        assert_eq!(line.model, model);
        let (provider, name) = model.split_once('/').expect("a provider and a name");
        let wording = if nika_catalog::model_capabilities(provider, name).reasoning {
            "may still reason"
        } else {
            "nothing is sent for this model, which decides itself whether it reasons"
        };
        for part in [
            "`thinking: { enabled: false }` on `t` is not sent",
            wording,
            "`max_tokens` room",
        ] {
            assert!(line.why.contains(part), "{model}: {}", line.why);
        }
    }
}

/// A known model with no recorded reasoning is unknown, never one that cannot reason: gpt-oss
/// reasons by default. The line says that nothing is sent and that the model decides.
#[test]
fn a_model_with_no_recorded_reasoning_is_told_nothing_is_sent() {
    for model in [
        "vertex/gemini-3.5-flash-lite",
        "gemini/gemini-3.7-flash",
        "groq/openai/gpt-oss-120b",
        "vllm/Qwen/Qwen3-8B",
    ] {
        let line = the_line(&asking("", model, OFF));
        for part in ["nothing is sent for this model", "decides itself whether"] {
            assert!(line.why.contains(part), "{model}: {}", line.why);
        }
        let line = the_line(&asking("", model, ON));
        let part = "as its provider sets it";
        assert!(line.why.contains(part), "{model}: {}", line.why);
    }
}

/// Issue 2602 · Gemini 3 is recorded as thinking by default: the off switch is not sent and the
/// line says that the model may still reason; the on switch sends nothing either, and the line
/// offers the one part this API is sent, a budget.
#[test]
fn a_gemini_3_model_is_told_that_no_switch_is_sent() {
    for name in [
        "gemini-3.8-flash",
        "gemini-3.6-flash",
        "gemini-3.5-flash-lite",
        "gemini-3.1-pro-preview",
        "gemini-3.1-flash-lite",
        "gemini-3-flash-preview",
    ] {
        let seat = format!("gemini/{name}");
        let off = the_line(&asking("", &seat, OFF)).why;
        assert!(off.contains("may still reason"), "{seat}: {off}");
        let on = the_line(&asking("", &seat, ON)).why;
        assert!(on.contains("Add `budget_tokens`"), "{seat}: {on}");
        assert!(lines_of(&asking("", &seat, BUDGET)).is_empty(), "{seat}");
    }
}

/// A model recorded as unable to reason has nothing to turn off: the line would send its reader
/// after a reasoning that does not exist. `enabled: true` there is the finding's to refuse.
#[test]
fn a_model_that_cannot_reason_has_no_line() {
    for block in [OFF, ON] {
        let lines = lines_of(&asking("", "openai/gpt-4o-mini", block));
        assert!(lines.is_empty(), "{block}: {lines:?}");
    }
}

/// A nickname is read as the model it names, so the short name draws the line of the full one.
#[test]
fn a_nickname_draws_the_line_of_the_model_it_names() {
    for seat in ["mistral/large", "xai/mini", "openrouter/default"] {
        let (provider, name) = seat.split_once('/').expect("a provider and a name");
        let wire = nika_catalog::nickname_wire(provider, name).expect("a nickname");
        let full = format!("{provider}/{wire}");
        let short = the_line(&asking("", seat, OFF)).why;
        assert!(short.contains("may still reason"), "{seat}: {short}");
        let line = the_line(&asking("", &full, OFF)).why;
        assert_eq!(
            short.replace(&format!("`{seat}`"), &format!("`{full}`")),
            line
        );
    }
}

/// Every model the catalog lists, by its wire id and its nickname: `enabled: false` is silent on a
/// recorded fact alone (the switch is sent, the model reasons only when asked, it is a decision
/// model or the mock), and said on every other.
#[test]
fn no_listed_model_is_silent_without_a_recorded_fact() {
    let rows = (nika_catalog::all_providers().iter())
        .flat_map(|row| row.models.iter().map(move |m| (row.id, m)))
        .flat_map(|(provider, m)| [(provider, m.id), (provider, m.model)]);
    let mut said = 0;
    for (provider, name) in rows {
        let seat = format!("{provider}/{name}");
        let fact = nika_catalog::carries_thinking_switch(provider, name, false)
            || off_by_default(provider, name)
            || nika_catalog::model_interface(&seat) == ModelInterface::Decision
            || nika_catalog::is_mock_model(&seat);
        let lines = lines_of(&asking("", &seat, OFF));
        assert_eq!(lines.is_empty(), fact, "{seat}: {lines:?}");
        said += lines.len();
    }
    assert!(said > 50, "the walk reached the catalog: {said}");
}

/// Gemini 2.5 is sent a budget of its own on a typed answer under a cap, unless the task asks to
/// think. The line of `enabled: false` names that budget and its reason, `enabled: true` is sent
/// nothing there and says so, and without the cap no budget is claimed.
#[test]
fn a_typed_answer_names_the_budget_its_route_is_sent() {
    let typed = |model: &str, block: &str, shape: &str| {
        the_line(&format!("{}{shape}", asking("", model, block))).why
    };
    let lite = "gemini/gemini-2.5-flash-lite";
    for shape in [
        "      schema: { type: object }\n",
        "    returns: { object: { ok: boolean } }\n",
        "      classify:\n        options: { a: \"first\", b: \"second\" }\n",
    ] {
        let off = typed(lite, OFF, shape);
        assert!(
            off.contains(
                "is not sent to `gemini/gemini-2.5-flash-lite`, but a thinking budget of 0"
            ) && off.contains("for the typed answer"),
            "{shape}: {off}"
        );
    }
    let schema = "      schema: { type: object }\n";
    let pro = typed("gemini/gemini-2.5-pro", OFF, schema);
    assert!(
        pro.contains("budget of 128") && pro.contains("still reasons within it"),
        "{pro}"
    );
    for model in [lite, "gemini/gemini-2.5-flash", "gemini/gemini-2.5-pro"] {
        let on = typed(model, ON, schema);
        assert!(
            on.contains("as its provider sets it") && !on.contains("budget of"),
            "{model}: {on}"
        );
    }
    let uncapped = asking("", lite, OFF).replace("      max_tokens: 4096\n", schema);
    let plain = the_line(&uncapped).why;
    assert!(
        plain.contains("Nika carries no switch") && !plain.contains("budget of"),
        "{plain}"
    );
}

/// The routes sent the switch draw no line, nor does a model that reasons only when a budget
/// asks, or the mock.
#[test]
fn an_off_switch_that_holds_draws_no_line() {
    for model in [
        "deepseek/deepseek-flash",
        "deepseek/deepseek-v4-pro",
        "deepseek/a-later-model",
        "llamacpp/a-model",
        "ollama/qwen3.5:4b",
        "gemini/gemini-2.5-flash",
        "anthropic/claude-sonnet-4-5-20250929",
        "mock/echo",
        "Mock/echo",
    ] {
        let lines = lines_of(&asking("", model, OFF));
        assert!(lines.is_empty(), "{model}: {lines:?}");
    }
}

/// `enabled: true` alone: `DeepSeek` is sent its switch; elsewhere nothing is sent and no budget
/// is invented, so the line says the provider decides, and offers a budget only where the model
/// takes one.
#[test]
fn an_on_switch_is_said_where_nothing_is_sent() {
    assert!(lines_of(&asking("", "deepseek/deepseek-flash", ON)).is_empty());
    for (model, budget) in [
        ("openai/gpt-6.1-terra", false),
        ("ollama/a-model", false),
        ("llamacpp/a-model", false),
        ("anthropic/claude-sonnet-5-5", false),
        ("anthropic/claude-sonnet-4-5-20250929", true),
        ("gemini/gemini-2.5-flash", true),
    ] {
        let line = the_line(&asking("", model, ON));
        assert!(
            line.why
                .contains("`thinking: { enabled: true }` on `t` is not sent"),
            "{model}: {}",
            line.why
        );
        assert_eq!(
            line.why.contains("Add `budget_tokens`"),
            budget,
            "{model}: {}",
            line.why
        );
    }
}

/// Nika sends a number of reasoning tokens to Anthropic and Gemini alone, whatever other providers
/// document, and the line claims no more than that; Ollama's run refuses the task, and the line
/// says that instead.
#[test]
fn a_budget_no_field_carries_is_said() {
    for model in [
        "anthropic/claude-sonnet-4-5-20250929",
        "gemini/gemini-2.5-flash",
    ] {
        let lines = lines_of(&asking("", model, BUDGET));
        assert!(lines.is_empty(), "{model}: {lines:?}");
    }
    for model in [
        "deepseek/deepseek-flash",
        "openai/gpt-6.1-terra",
        "openrouter/a-maker/a-model",
        "llamacpp/a-model",
        "vllm/a-model",
    ] {
        let line = the_line(&asking("", model, BUDGET));
        assert!(
            line.why
                .contains("Nika sends no number of reasoning tokens"),
            "{model}: {}",
            line.why
        );
        assert!(
            line.why
                .contains("`thinking.budget_tokens: 2000` on `t` is not sent")
                && line.why.contains("the model decides how much it reasons"),
            "{model}: {}",
            line.why
        );
    }
    let ollama = the_line(&asking("", "ollama/a-model", BUDGET));
    assert!(
        ollama.why.contains("the run refuses the task") && ollama.why.contains("Remove"),
        "{}",
        ollama.why
    );
}

/// An effort asks the model to reason: it is what the route is sent, and the line names both.
#[test]
fn an_effort_outranks_the_off_switch_and_the_line_says_so() {
    let run = "run:\n  reasoning: { effort: low }\n";
    let line = the_line(&asking(run, "deepseek/deepseek-flash", OFF));
    assert!(
        line.why.contains("reasoning effort `low`") && line.why.contains("Remove one of the two"),
        "{}",
        line.why
    );
    assert!(lines_of(&asking(run, "deepseek/deepseek-flash", ON)).is_empty());
    // Where no switch is sent, the effort is what the route is sent, not the provider's default.
    let claude = the_line(&asking(run, "anthropic/claude-sonnet-5-5", ON)).why;
    assert!(
        claude.contains("the reasoning effort `low` beside it is what the route is sent"),
        "{claude}"
    );
}

/// An agent application is sent no part of the block, by its direct command or over ACP. A budget
/// over ACP is refused by the run, whose own line says it.
#[test]
fn an_agent_application_is_sent_no_part_of_the_block() {
    for access in [
        "{ via: codex }",
        "{ via: claude-code, protocol: acp }",
        "{ protocol: acp }",
    ] {
        let run = format!("run:\n  access: {access}\n");
        let line = the_line(&asking(&run, "deepseek/deepseek-flash", OFF));
        assert!(
            line.why.contains("an agent application decides itself"),
            "{access}: {}",
            line.why
        );
    }
    let acp = "run:\n  access: { via: codex, protocol: acp }\n";
    assert!(lines_of(&asking(acp, "openai/gpt-6.1-terra", BUDGET)).is_empty());
}

/// Each route the file gives a task is judged: the selection, then each alternative of its
/// `fallback:` list with the model it names. The same line is said once.
#[test]
fn every_route_of_a_task_is_judged_once() {
    let listed = |via: &str, alternative: &str| {
        lines_of(&format!(
            "nika: w\nmodel: deepseek/deepseek-flash\ntasks:\n  t:\n    infer:\n      prompt: \
             hi\n      thinking: {OFF}\n      access:\n        via: deepseek\n        protocol: \
             api\n        fallback:\n          - {{ via: {via}, protocol: api, model: \
             {alternative} }}\n"
        ))
    };
    let lines = listed("openai", "openai/gpt-6.1-terra");
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert_eq!(lines[0].model, "openai/gpt-6.1-terra");
    assert!(listed("anthropic", "anthropic/claude-sonnet-4-5-20250929").is_empty());
}

/// No claim on a model only the run knows; one with a literal default is judged through it, as
/// every other thinking law reads it.
#[test]
fn a_model_only_the_run_knows_draws_no_line() {
    let input = |decl: &str| {
        asking(
            &format!("inputs:\n  seat: {{ type: string, {decl} }}\n"),
            "${{ inputs.seat }}",
            OFF,
        )
    };
    assert!(lines_of(&input("required: true")).is_empty());
    let line = the_line(&input("default: \"openai/gpt-6.1-terra\""));
    assert_eq!(line.model, "openai/gpt-6.1-terra");
}
