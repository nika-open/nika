// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! `fallback:` as a list: exact values on success, the exact refusal on every malformed list,
//! in both parse modes, for the run's selection and a task's own.

use nika_types::access::{AccessAlternative, AccessProtocol, ServiceTier};

use crate::parser::{ParseMode, parse};
use crate::raw::{RawAction, RawWorkflow};
use crate::source::FileId;

fn parsed(yaml: &str, mode: ParseMode) -> Result<RawWorkflow, (String, String)> {
    parse(yaml, FileId::new(0), mode).map_err(|err| (err.spec_code().to_string(), err.to_string()))
}

/// The run's list, parsed in both modes, which agree.
fn run_list(yaml: &str) -> Vec<AccessAlternative> {
    let mut lists = [ParseMode::Strict, ParseMode::Lenient].map(|mode| {
        let wf = parsed(yaml, mode).expect("parses");
        let run = wf.run.expect("run block").value;
        run.access.expect("access").alternatives
    });
    assert_eq!(lists[0], lists[1], "the two modes read one list");
    std::mem::take(&mut lists[0])
}

/// The refusal of `yaml`, the same in both modes.
fn refusal(yaml: &str) -> (String, String) {
    let strict = parsed(yaml, ParseMode::Strict).expect_err("refused");
    let lenient = parsed(yaml, ParseMode::Lenient).expect_err("refused in lenient mode too");
    assert_eq!(strict.0, lenient.0, "{yaml}");
    strict
}

fn run_with(fallback: &str) -> String {
    format!(
        "nika: demo\nmodel: openai/gpt-5.5\nrun:\n  access:\n    via: codex\n    protocol: \
         acp\n    fallback:\n{fallback}tasks:\n  greet:\n    agent:\n      prompt: hi\n"
    )
}

#[test]
fn a_run_list_reads_each_alternative_whole() {
    let list = run_list(&run_with(
        "      - via: claude-code\n        protocol: acp\n        model: \
         anthropic/claude-sonnet-4-6\n      - via: antigravity\n        profile: brief\n        \
         service_tier: fast\n        model: gemini/gemini-3-pro\n        reasoning: { effort: \
         high }\n",
    ));
    assert_eq!(
        list,
        vec![
            AccessAlternative::new("claude-code")
                .with_protocol(Some(AccessProtocol::Acp))
                .with_model(Some("anthropic/claude-sonnet-4-6".into())),
            AccessAlternative::new("antigravity")
                .with_profile(Some("brief".into()))
                .with_service_tier(Some(ServiceTier::Fast))
                .with_model(Some("gemini/gemini-3-pro".into()))
                .with_effort(Some("high".into())),
        ]
    );
}

#[test]
fn a_task_list_rides_its_own_access_and_its_requirement() {
    let yaml = "nika: demo\nmodel: openai/gpt-5.5\ntasks:\n  greet:\n    infer:\n      prompt: \
                hi\n      access:\n        via: openai\n        protocol: api\n        fallback:\n          \
                - { via: openrouter, protocol: api, model: openrouter/openai/gpt-5.5 }\n";
    let wf = parsed(yaml, ParseMode::Strict).expect("parses");
    let RawAction::Infer(infer) = &wf.tasks[0].value.action else {
        panic!("an infer task");
    };
    let access = &infer.access.as_ref().expect("own access").value;
    assert_eq!(access.fallback, None, "a list is not the word `none`");
    let req = access.requirement(Some("openai".into()));
    assert_eq!(
        req.alternatives,
        vec![
            AccessAlternative::new("openrouter")
                .with_protocol(Some(AccessProtocol::Api))
                .with_model(Some("openrouter/openai/gpt-5.5".into()))
        ]
    );
    let route = req.alternative_route(0).expect("the first alternative");
    assert_eq!(route.access_field("model"), "run.access.fallback[0].model");
}

#[test]
fn a_list_beside_a_via_an_input_picks_passes() {
    let yaml = "nika: demo\nmodel: openai/gpt-5.5\ninputs:\n  seat:\n    type: { enum: [codex, \
                antigravity] }\n    default: codex\ntasks:\n  paint:\n    agent:\n      access:\n        \
                via: ${{ inputs.seat }}\n        protocol: acp\n        fallback:\n          - { via: \
                claude-code, protocol: acp, model: anthropic/claude-sonnet-4-6 }\n      prompt: \
                draw\n";
    parsed(yaml, ParseMode::Strict).expect("parses");
}

#[test]
fn every_malformed_list_is_refused_with_its_own_teaching() {
    let cases: &[(&str, &str)] = &[
        ("      []\n", "lists no alternative"),
        (
            "      - { via: claude-code, protocol: acp }\n      - { via: antigravity, protocol: \
             acp }\n      - { via: gemini-cli, protocol: acp }\n      - { via: opencode, \
             protocol: acp }\n      - { via: goose, protocol: acp }\n",
            "at most 4",
        ),
        (
            "      - { via: claude-code, protocol: acp, effort: high }\n",
            "effort",
        ),
        (
            "      - { protocol: acp, model: anthropic/claude-sonnet-4-6 }\n",
            "names no route",
        ),
        ("      - { via: openai }\n", "not its protocol"),
        (
            "      - { via: claude-code, protocol: acp, model: \"anthropic/${{ inputs.flavor \
             }}\" }\n",
            "literal value",
        ),
        (
            "      - { via: claude-code, protocol: acp, model: sonnet }\n",
            "<provider>/<name>",
        ),
        (
            "      - { via: claude-code, protocol: acp, reasoning: { effort: \"${{ inputs.e }}\" \
             } }\n",
            "literal value",
        ),
        (
            "      - { via: claude-code, protocol: acp, fallback: none }\n",
            "no `fallback:` of its own",
        ),
        (
            "      - { via: \"${{ inputs.spare }}\", protocol: acp }\n",
            "never an input",
        ),
        (
            "      - { via: openai, protocol: api }\n",
            "every alternative states",
        ),
        (
            "      - via: claude-code\n        protocol: acp\n      - via: claude-code\n        \
             protocol: acp\n",
            "equal to fallback[0]",
        ),
        (
            "      - { via: codex, protocol: acp }\n",
            "equal to the selection",
        ),
        ("      - claude-code\n", "must be a YAML mapping"),
    ];
    for (list, needle) in cases {
        let (code, text) = refusal(&run_with(list));
        assert!(code.starts_with("NIKA-PARSE-"), "{list}: {code} {text}");
        assert!(text.contains(needle), "{list}: {text}");
    }
}

#[test]
fn a_list_needs_its_via_and_its_protocol_beside_it() {
    let no_via = "nika: demo\nrun:\n  access:\n    protocol: acp\n    fallback:\n      - { via: \
                  claude-code, protocol: acp }\ntasks:\n  greet:\n    agent:\n      prompt: hi\n";
    let (_, text) = refusal(no_via);
    assert!(text.contains("beside no `via:`"), "{text}");
    let no_protocol = "nika: demo\nrun:\n  access:\n    via: codex\n    fallback:\n      - { via: \
                       claude-code, protocol: acp }\ntasks:\n  greet:\n    agent:\n      prompt: \
                       hi\n";
    let (_, text) = refusal(no_protocol);
    assert!(text.contains("fixes no protocol"), "{text}");
    // A profile fixes `acp` beside the via, and on an alternative.
    let profiled = "nika: demo\nrun:\n  access:\n    via: antigravity\n    profile: draw\n    \
                    fallback:\n      - { via: antigravity, profile: brief }\ntasks:\n  greet:\n    \
                    agent:\n      prompt: hi\n";
    parsed(profiled, ParseMode::Strict).expect("a profile fixes acp on both sides");
    let profile_api = "nika: demo\nrun:\n  access:\n    via: openai\n    protocol: api\n    \
                       fallback:\n      - { via: openrouter, protocol: api, profile: brief }\n\
                       tasks:\n  greet:\n    agent:\n      prompt: hi\n";
    let (_, text) = refusal(profile_api);
    assert!(text.contains("runs only on an agent application"), "{text}");
}

#[test]
fn equality_reads_an_omitted_model_as_the_task_s_and_an_omitted_effort_as_none() {
    // The same seat with another model is another route.
    let other_model =
        run_with("      - { via: codex, protocol: acp, model: anthropic/claude-sonnet-4-6 }\n");
    parsed(&other_model, ParseMode::Strict).expect("another model is another route");
    // The task's own model written out is the selection again.
    let written = run_with("      - { via: codex, protocol: acp, model: openai/gpt-5.5 }\n");
    let (_, text) = refusal(&written);
    assert!(text.contains("equal to the selection"), "{text}");
    // The run's effort belongs to the selection: an alternative that omits it asks none, so
    // it is another route.
    let efforted = "nika: demo\nmodel: openai/gpt-5.5\nrun:\n  access:\n    via: codex\n    \
                    protocol: acp\n    fallback:\n      - { via: codex, protocol: acp }\n  \
                    reasoning: { effort: high }\ntasks:\n  greet:\n    agent:\n      prompt: hi\n";
    parsed(efforted, ParseMode::Strict).expect("no effort is another route");
    // A task's own model decides for the list of the run it rides.
    let task_model = "nika: demo\nmodel: openai/gpt-5.5\nrun:\n  access:\n    via: codex\n    \
                      protocol: acp\n    fallback:\n      - { via: codex, protocol: acp, model: \
                      openai/gpt-6 }\ntasks:\n  greet:\n    agent:\n      model: openai/gpt-6\n      \
                      prompt: hi\n";
    let (_, text) = refusal(task_model);
    assert!(text.contains("`openai/gpt-6`"), "{text}");
    // A via an input picks equals no literal as written.
    let input = "nika: demo\nmodel: openai/gpt-5.5\ninputs:\n  seat:\n    type: { enum: [codex, \
                 antigravity] }\n    default: codex\nrun:\n  access:\n    via: ${{ inputs.seat }}\n    \
                 protocol: acp\n    fallback:\n      - { via: codex, protocol: acp }\ntasks:\n  \
                 greet:\n    agent:\n      prompt: hi\n";
    parsed(input, ParseMode::Strict).expect("an input's via equals no literal");
}
