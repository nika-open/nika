// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! `access:` / `reasoning:` shape law, under `run:` and beside a task's
//! `model:`: exact values on success, the exact refusal class on every
//! malformed shape, in both modes.

use nika_types::access::{AccessFallback, AccessProtocol, ServiceTier};

use crate::parser::{ParseMode, parse};
use crate::source::FileId;
use crate::types::{AccessVia, RunAccess, RunClock, RunDecl, RunEntropy, RunReasoning};

const BASE: &str = "nika: demo\n";

/// The shared rich fixture (the language owner's preservation input).
const RICH: &str = include_str!("../../../tests/fixtures/run-access-rich.nika");

fn decl(yaml: &str) -> RunDecl {
    parse(yaml, FileId::new(0), ParseMode::Strict)
        .expect("parses")
        .run
        .expect("run block")
        .value
}

fn refused(yaml: &str) -> (String, String) {
    let err = parse(yaml, FileId::new(0), ParseMode::Strict).expect_err("refused");
    (err.spec_code().to_string(), err.to_string())
}

fn run_block(body: &str) -> String {
    format!("{BASE}run:\n{body}")
}

#[test]
fn the_rich_fixture_parses_every_authored_field_exactly() {
    let decl = decl(RICH);
    assert_eq!(decl.entropy, Some(RunEntropy::Seeded(42)));
    assert_eq!(decl.clock, Some(RunClock::Virtual));
    assert_eq!(
        decl.access,
        Some(RunAccess::new(
            Some("codex".to_owned()),
            Some(AccessProtocol::Acp),
            Some(AccessFallback::None),
        ))
    );
    assert_eq!(
        decl.reasoning,
        Some(RunReasoning::new(Some("xhigh".to_owned())))
    );
    let req = decl.access_requirement().expect("declared");
    assert_eq!(
        req.to_json(),
        serde_json::json!({"via":"codex","protocol":"acp","fallback":"none","effort":"xhigh"})
    );
}

#[test]
fn absent_blocks_keep_the_status_quo_and_entropy_still_parses() {
    let decl = decl(&run_block("  entropy: none\n"));
    assert_eq!(decl.entropy, Some(RunEntropy::None));
    assert_eq!(decl.access, None);
    assert_eq!(decl.reasoning, None);
    assert_eq!(decl.access_requirement(), None);
    let wf = parse(BASE, FileId::new(0), ParseMode::Strict).expect("parses");
    assert!(wf.run.is_none());
}

#[test]
fn each_access_key_is_optional_alone() {
    let only_via = decl(&run_block("  access: { via: claude-code }\n"));
    assert_eq!(
        only_via.access,
        Some(RunAccess::new(Some("claude-code".to_owned()), None, None))
    );
    let only_protocol = decl(&run_block("  access: { protocol: api }\n"));
    assert_eq!(
        only_protocol.access,
        Some(RunAccess::new(None, Some(AccessProtocol::Api), None))
    );
    let only_fallback = decl(&run_block("  access: { fallback: none }\n"));
    assert_eq!(
        only_fallback.access,
        Some(RunAccess::new(None, None, Some(AccessFallback::None)))
    );
    let only_effort = decl(&run_block("  reasoning: { effort: \"3\" }\n"));
    assert_eq!(
        only_effort.reasoning,
        Some(RunReasoning::new(Some("3".to_owned()))),
        "a quoted native value is the author's string, verbatim"
    );
    assert_eq!(only_effort.access, None);
}

#[test]
fn unknown_keys_are_refused_in_both_modes_with_a_suggestion() {
    for mode in [ParseMode::Strict, ParseMode::Lenient] {
        for (body, typo, near) in [
            ("  acess: { via: codex }\n", "acess", "access"),
            (
                "  access: { via: codex, protocl: acp }\n",
                "protocl",
                "protocol",
            ),
            ("  reasoning: { efort: high }\n", "efort", "effort"),
        ] {
            let err = parse(&run_block(body), FileId::new(0), mode).expect_err(typo);
            assert_eq!(err.spec_code().to_string(), "NIKA-PARSE-005", "{typo}");
            let text = err.to_string();
            assert!(text.contains(typo) && text.contains(near), "{text}");
        }
    }
}

#[test]
fn malformed_shapes_are_refused_with_the_failed_field() {
    let cases = [
        ("  access: codex\n", "run.access"),
        ("  access: {}\n", "selects nothing"),
        ("  reasoning: {}\n", "needs `effort:`"),
        ("  reasoning: high\n", "run.reasoning"),
        ("  access: { via: [codex] }\n", "run.access.via"),
        ("  access: { via: Codex }\n", "kebab-case"),
        ("  access: { via: claude_code }\n", "kebab-case"),
        ("  access: { via: 9lives }\n", "kebab-case"),
        ("  access: { via: \"\" }\n", "non-empty"),
        ("  access: { via: null }\n", "got null"),
        ("  access: { via: ~ }\n", "got null"),
        ("  access: { via: \" codex\" }\n", "verbatim"),
        ("  access: { protocol: native }\n", "`api` or `acp`"),
        ("  access: { protocol: cli }\n", "`api` or `acp`"),
        ("  access: { protocol: ACP }\n", "`api` or `acp`"),
        ("  access: { fallback: api }\n", "a list of 1 to 4"),
        ("  reasoning: { effort: 3 }\n", "YAML number"),
        ("  reasoning: { effort: true }\n", "YAML boolean"),
        ("  reasoning: { effort: \"  \" }\n", "non-empty"),
        (
            "  reasoning: { effort: \"${{ inputs.effort }}\" }\n",
            "literal value",
        ),
        (
            "  reasoning: { effort: { level: high } }\n",
            "must be a string",
        ),
    ];
    for (body, needle) in cases {
        let (code, text) = refused(&run_block(body));
        assert_eq!(code, "NIKA-PARSE-019", "{body}: {text}");
        assert!(text.contains(needle), "{body}: {text}");
    }
}

#[test]
fn the_determinism_law_still_judges_beside_an_access_block() {
    let (code, text) = refused(&run_block(
        "  entropy: ambient\n  clock: virtual\n  access: { via: codex }\n",
    ));
    assert_eq!(code, "NIKA-PARSE-026", "{text}");
    let (code, _) = refused(&run_block(
        "  entropy: none\n  clock: system\n  reasoning: { effort: high }\n",
    ));
    assert_eq!(code, "NIKA-PARSE-027");
}

#[test]
fn a_shape_error_in_access_is_reported_before_the_contradiction_law() {
    // The shape pass runs first: the author fixes the typo, then meets
    // the semantic law (one refusal at a time, the earliest layer).
    let (code, _) = refused(&run_block(
        "  entropy: ambient\n  clock: virtual\n  access: { protocol: cli }\n",
    ));
    assert_eq!(code, "NIKA-PARSE-019");
}

/// The rich fixture declares no tier: it is the omission witness, and its
/// exact values above must not move when the key exists.
#[test]
fn the_rich_fixture_declares_no_service_tier() {
    let access = decl(RICH).access.expect("an access block");
    assert_eq!(access.service_tier, None);
}

#[test]
fn a_declared_service_tier_parses_to_its_exact_word() {
    for (word, tier) in [
        ("fast", ServiceTier::Fast),
        ("standard", ServiceTier::Standard),
    ] {
        let parsed = decl(&run_block(&format!(
            "  access: {{ via: codex, protocol: acp, service_tier: {word} }}\n"
        )));
        assert_eq!(
            parsed.access,
            Some(
                RunAccess::new(Some("codex".to_owned()), Some(AccessProtocol::Acp), None)
                    .with_service_tier(Some(tier))
            ),
            "{word}"
        );
        let req = parsed.access_requirement().expect("declared");
        assert_eq!(
            req.to_json(),
            serde_json::json!({"via":"codex","protocol":"acp","service_tier": word})
        );
    }
    // Each access key is optional on its own, the tier included.
    let alone = decl(&run_block("  access: { service_tier: fast }\n"));
    assert_eq!(
        alone.access,
        Some(RunAccess::default().with_service_tier(Some(ServiceTier::Fast)))
    );
    assert_eq!(
        alone.access_requirement().expect("declared").identity(),
        "service_tier=fast"
    );
    // A quoted word is the same literal.
    let quoted = decl(&run_block("  access: { service_tier: \"standard\" }\n"));
    assert_eq!(
        quoted.access.and_then(|access| access.service_tier),
        Some(ServiceTier::Standard)
    );
}

/// The tier is two exact words. A route's own word for its speed control,
/// another case, a boolean, a template or a non-scalar is refused with the
/// failed field named, never mapped.
#[test]
fn a_malformed_service_tier_is_refused_with_the_failed_field() {
    let cases = [
        (
            "  access: { service_tier: priority }\n",
            "`standard` or `fast`",
        ),
        ("  access: { service_tier: Fast }\n", "`standard` or `fast`"),
        ("  access: { service_tier: on }\n", "`standard` or `fast`"),
        ("  access: { service_tier: off }\n", "`standard` or `fast`"),
        (
            "  access: { service_tier: \"true\" }\n",
            "`standard` or `fast`",
        ),
        ("  access: { service_tier: true }\n", "YAML boolean"),
        ("  access: { service_tier: 1 }\n", "YAML number"),
        ("  access: { service_tier: \"\" }\n", "non-empty"),
        ("  access: { service_tier: null }\n", "got null"),
        ("  access: { service_tier: \" fast\" }\n", "verbatim"),
        (
            "  access: { service_tier: \"${{ inputs.tier }}\" }\n",
            "literal value",
        ),
        (
            "  access: { service_tier: [fast] }\n",
            "run.access.service_tier",
        ),
        (
            "  access: { service_tier: { tier: fast } }\n",
            "must be a string",
        ),
    ];
    for (body, needle) in cases {
        let (code, text) = refused(&run_block(body));
        assert_eq!(code, "NIKA-PARSE-019", "{body}: {text}");
        assert!(text.contains(needle), "{body}: {text}");
        assert!(text.contains("run.access.service_tier"), "{body}: {text}");
    }
}

/// The key belongs to `run.access` and nowhere else: under `run:`, under
/// `run.reasoning:` or misspelled inside `access:`, it is an unknown key in
/// both parse modes, with the near key named.
#[test]
fn a_misplaced_or_misspelled_service_tier_key_is_refused_in_both_modes() {
    for mode in [ParseMode::Strict, ParseMode::Lenient] {
        for (body, key) in [
            ("  service_tier: fast\n", "service_tier"),
            (
                "  reasoning: { effort: low, service_tier: fast }\n",
                "service_tier",
            ),
            (
                "  access: { via: codex, service-tier: fast }\n",
                "service-tier",
            ),
            (
                "  access: { via: codex, serviceTier: fast }\n",
                "serviceTier",
            ),
        ] {
            let err = parse(&run_block(body), FileId::new(0), mode).expect_err(key);
            assert_eq!(err.spec_code().to_string(), "NIKA-PARSE-005", "{body}");
            assert!(err.to_string().contains(key), "{body}: {err}");
        }
    }
    // Inside `access:` the near key is offered, so `check --fix` can splice it.
    let err = parse(
        &run_block("  access: { via: codex, service-tier: fast }\n"),
        FileId::new(0),
        ParseMode::Strict,
    )
    .expect_err("an unknown key");
    assert!(err.to_string().contains("service_tier"), "{err}");
}

#[test]
fn the_empty_access_block_teaches_every_key_it_takes() {
    let (code, text) = refused(&run_block("  access: {}\n"));
    assert_eq!(code, "NIKA-PARSE-019");
    for key in [
        "`via:`",
        "`protocol:`",
        "`fallback:`",
        "`service_tier:`",
        "`profile:`",
    ] {
        assert!(text.contains(key), "{key}: {text}");
    }
}

#[test]
fn the_determinism_law_still_judges_beside_a_service_tier() {
    let (code, text) = refused(&run_block(
        "  entropy: ambient\n  clock: virtual\n  access: { service_tier: fast }\n",
    ));
    assert_eq!(code, "NIKA-PARSE-026", "{text}");
    let seeded = decl(&run_block(
        "  entropy: { seeded: 7 }\n  clock: virtual\n  access: { service_tier: standard }\n",
    ));
    assert_eq!(seeded.entropy, Some(RunEntropy::Seeded(7)));
    assert_eq!(
        seeded.access.and_then(|access| access.service_tier),
        Some(ServiceTier::Standard)
    );
}

#[test]
fn the_rich_fixture_names_no_profile() {
    let access = decl(RICH).access.expect("an access block");
    assert_eq!(access.profile, None);
}

/// A named profile parses verbatim beside an `acp` route, and alone (spec
/// conformance `066` · `070`): the requirement keeps the author's words, and
/// a profile alone selects `acp` without writing the protocol.
#[test]
fn a_named_profile_parses_verbatim_beside_acp_and_alone() {
    let parsed = decl(&run_block(
        "  access: { via: antigravity, protocol: acp, profile: draw }\n",
    ));
    assert_eq!(
        parsed.access,
        Some(
            RunAccess::new(
                Some("antigravity".to_owned()),
                Some(AccessProtocol::Acp),
                None
            )
            .with_profile(Some("draw".to_owned()))
        )
    );
    let req = parsed.access_requirement().expect("declared");
    assert_eq!(
        req.to_json(),
        serde_json::json!({"via":"antigravity","protocol":"acp","profile":"draw"})
    );
    let alone = decl(&run_block("  access: { profile: image-brief-2 }\n"));
    assert_eq!(
        alone.access,
        Some(RunAccess::default().with_profile(Some("image-brief-2".to_owned())))
    );
    let req = alone.access_requirement().expect("declared");
    assert_eq!(req.protocol, None, "the author wrote no protocol");
    assert_eq!(req.effective_protocol(), Some(AccessProtocol::Acp));
    assert_eq!(req.identity(), "profile=image-brief-2");
    let quoted = decl(&run_block(
        "  access: { via: antigravity, profile: \"draw\" }\n",
    ));
    assert_eq!(
        quoted.access.and_then(|access| access.profile).as_deref(),
        Some("draw")
    );
}

/// The name is kebab-case that starts with a letter, a literal, and never
/// beside `protocol: api` (spec conformance `067`–`069` · `073`–`075`): each
/// refusal names the failed field.
#[test]
fn a_malformed_or_misplaced_profile_is_refused_with_the_failed_field() {
    let cases = [
        (
            "  access: { via: openai, protocol: api, profile: draw }\n",
            "`acp`",
        ),
        (
            "  access: { via: antigravity, profile: Draw Agent }\n",
            "kebab-case",
        ),
        (
            "  access: { via: antigravity, profile: Draw }\n",
            "kebab-case",
        ),
        (
            "  access: { via: antigravity, profile: draw_agent }\n",
            "kebab-case",
        ),
        (
            "  access: { via: antigravity, profile: \"--help\" }\n",
            "kebab-case",
        ),
        (
            "  access: { via: antigravity, profile: \"-draw\" }\n",
            "kebab-case",
        ),
        (
            "  access: { via: antigravity, profile: \"2d\" }\n",
            "kebab-case",
        ),
        (
            "  access: { via: antigravity, profile: \"draw\\n\" }\n",
            "verbatim",
        ),
        (
            "  access: { via: antigravity, profile: true }\n",
            "YAML boolean",
        ),
        (
            "  access: { via: antigravity, profile: 7 }\n",
            "YAML number",
        ),
        (
            "  access: { via: antigravity, profile: \"\" }\n",
            "non-empty",
        ),
        (
            "  access: { via: antigravity, profile: null }\n",
            "got null",
        ),
        (
            "  access: { via: antigravity, profile: \"${{ inputs.who }}\" }\n",
            "literal value",
        ),
        (
            "  access: { via: antigravity, profile: [draw] }\n",
            "run.access.profile",
        ),
    ];
    for (body, needle) in cases {
        let (code, text) = refused(&run_block(body));
        assert_eq!(code, "NIKA-PARSE-019", "{body}: {text}");
        assert!(text.contains(needle), "{body}: {text}");
        assert!(text.contains("run.access.profile"), "{body}: {text}");
    }
}

/// The key belongs to `run.access` and nowhere else (spec conformance `071` ·
/// `072`): under `run:` or misspelled inside `access:` it is an unknown key in
/// both parse modes, and on a task in the strict mode the conformance gate
/// reads.
#[test]
fn a_profile_key_outside_run_access_is_refused() {
    for mode in [ParseMode::Strict, ParseMode::Lenient] {
        for (body, key) in [
            ("  profile: draw\n", "profile"),
            ("  access: { via: antigravity, agent: draw }\n", "agent"),
        ] {
            let err = parse(&run_block(body), FileId::new(0), mode).expect_err(key);
            assert_eq!(err.spec_code().to_string(), "NIKA-PARSE-005", "{body}");
            assert!(err.to_string().contains(key), "{body}: {err}");
        }
    }
    let task = format!(
        "{BASE}tasks:\n  draw:\n    profile: draw\n    agent:\n      prompt: \"draw a fox\"\n"
    );
    let err = parse(&task, FileId::new(0), ParseMode::Strict).expect_err("a task key");
    assert_eq!(err.spec_code().to_string(), "NIKA-PARSE-005", "{err}");
    assert!(err.to_string().contains("profile"), "{err}");
}

/// A file whose input `seat` declares `input`, with `block` as the access selection of the run
/// and of one `agent:` task: the two places are judged by one parser.
fn both_places(input: &str, block: &str) -> [(&'static str, String); 2] {
    let inputs = format!("{BASE}inputs:\n  seat: {input}\n");
    [
        (
            "run.access",
            format!("{inputs}run:\n  access: {block}\ntasks:\n  t:\n    agent: {{ prompt: go }}\n"),
        ),
        (
            "agent.access",
            format!("{inputs}tasks:\n  t:\n    agent: {{ prompt: go, access: {block} }}\n"),
        ),
    ]
}

const CHOICE: &str = "{ type: { enum: [codex, antigravity] }, default: codex }";

/// The one expression of a selection parses to its own form, never to a route.
#[test]
fn a_via_reads_one_input_over_a_closed_choice_of_route_ids() {
    for input in [
        CHOICE,
        "{ type: { enum: [codex, antigravity] }, required: true }",
    ] {
        for (at, yaml) in both_places(input, "{ via: \"${{ inputs.seat }}\", protocol: acp }") {
            let wf = parse(&yaml, FileId::new(0), ParseMode::Strict).expect(at);
            let access = match at {
                "run.access" => wf.run.and_then(|run| run.value.access),
                _ => wf.tasks[0]
                    .value
                    .action
                    .own_access()
                    .map(|access| access.value.clone()),
            }
            .expect("an access block");
            assert_eq!(
                access.via,
                Some(AccessVia::Input("seat".to_owned())),
                "{at}"
            );
            assert_eq!(access.protocol, Some(AccessProtocol::Acp));
        }
    }
    // The spacing inside the island is free, and a profile fixes the protocol as well.
    for (at, yaml) in both_places(CHOICE, "{ via: \"${{inputs.seat}}\", profile: draw }") {
        parse(&yaml, FileId::new(0), ParseMode::Strict).expect(at);
    }
}

/// Any other expression is refused, and the message names the field of the place it was
/// written in.
#[test]
fn any_other_expression_in_a_via_is_refused() {
    for via in [
        "${{ inputs.seat }}-code",
        "x${{ inputs.seat }}",
        "${{ inputs.seat }}${{ inputs.seat }}",
        "${{ const.seat }}",
        "${{ with.seat }}",
        "${{ item }}",
        "${{ tasks.pick.output }}",
        "${{ inputs['seat'] }}",
        "${{ inputs.seat.id }}",
        "${{ inputs.9seat }}",
        "${{ inputs.seat",
    ] {
        for (at, yaml) in both_places(CHOICE, &format!("{{ via: \"{via}\", protocol: acp }}")) {
            let (code, text) = refused(&yaml);
            assert_eq!(code, "NIKA-PARSE-019", "{via}: {text}");
            assert!(
                text.contains(&format!("`{at}.via` takes one route id, or exactly one")),
                "{via}: {text}"
            );
        }
    }
}

/// The input a `via:` reads declares a closed choice of route ids and always has a value; the
/// protocol sits beside it. Each law names the field, the input and what is missing.
#[test]
fn the_input_a_via_reads_is_a_closed_choice_that_always_has_a_value() {
    let over_acp = "{ via: \"${{ inputs.seat }}\", protocol: acp }";
    for (input, block, needle) in [
        (
            "{ type: string, default: codex }",
            over_acp,
            "declares no closed choice",
        ),
        (
            "{ type: { enum: [codex, \"Claude Code\"] }, default: codex }",
            over_acp,
            "offers \"Claude Code\", which is not a route id",
        ),
        (
            "{ type: { enum: [codex, 3] }, default: codex }",
            over_acp,
            "offers 3, which is not a route id",
        ),
        (
            "{ type: { enum: [codex, antigravity] } }",
            over_acp,
            "is optional and has no `default:`",
        ),
        (
            CHOICE,
            "{ via: \"${{ inputs.seat }}\" }",
            "no protocol is fixed beside it",
        ),
        (
            CHOICE,
            "{ via: \"${{ inputs.seat }}\", service_tier: fast }",
            "no protocol is fixed beside it",
        ),
    ] {
        for (at, yaml) in both_places(input, block) {
            for mode in [ParseMode::Strict, ParseMode::Lenient] {
                let err = parse(&yaml, FileId::new(0), mode).expect_err(needle);
                assert_eq!(err.spec_code().to_string(), "NIKA-PARSE-019", "{err}");
                let text = err.to_string();
                assert!(
                    text.contains(&format!("`{at}.via` reads `inputs.seat`"))
                        && text.contains(needle),
                    "{needle}: {text}"
                );
            }
        }
    }
}

/// An input the file does not declare is the reference scan's refusal (NIKA-VAR-001), never a
/// shape error: the parser hands it over.
#[test]
fn an_undeclared_input_is_left_to_the_reference_scan() {
    let decl = decl(&run_block(
        "  access: { via: \"${{ inputs.seat }}\", protocol: acp }\n",
    ));
    assert_eq!(
        decl.access.expect("an access block").via,
        Some(AccessVia::Input("seat".to_owned()))
    );
}

/// `infer:` and `agent:` take the two blocks beside `model:`, in the run's shapes.
#[test]
fn a_model_task_writes_its_own_selection_beside_its_model() {
    for verb in ["infer", "agent"] {
        let yaml = format!(
            "{BASE}tasks:\n  t:\n    {verb}:\n      prompt: go\n      access: {{ via: antigravity, \
             protocol: acp, fallback: none, profile: draw }}\n      reasoning: {{ effort: high }}\n"
        );
        let wf = parse(&yaml, FileId::new(0), ParseMode::Strict).expect(verb);
        let action = &wf.tasks[0].value.action;
        assert_eq!(
            action.own_access().expect("own access").value,
            RunAccess::new(
                Some("antigravity".to_owned()),
                Some(AccessProtocol::Acp),
                Some(AccessFallback::None)
            )
            .with_profile(Some("draw".to_owned()))
        );
        assert_eq!(
            action.own_reasoning(),
            Some(&RunReasoning::new(Some("high".to_owned())))
        );
    }
}

/// Every refusal of a task's own block names that block, never the run's.
#[test]
fn a_tasks_own_block_is_refused_with_its_own_field() {
    for (body, needle) in [
        ("access: {}", "`agent.access` selects nothing"),
        (
            "access: { via: Codex }",
            "`agent.access.via` names one route id",
        ),
        (
            "access: { via: codex, protocol: \"${{ inputs.wire }}\" }",
            "`agent.access.protocol` is resolved before task 1",
        ),
        (
            "access: { via: codex, profile: \"${{ inputs.who }}\" }",
            "`agent.access.profile` is resolved before task 1",
        ),
        (
            "access: { protocol: api, profile: draw }",
            "`agent.access.profile` runs only on an agent application",
        ),
        ("reasoning: {}", "`agent.reasoning` needs `effort:`"),
        (
            "reasoning: { effort: \"${{ inputs.effort }}\" }",
            "`agent.reasoning.effort` is resolved before task 1",
        ),
    ] {
        let (code, text) = refused(&format!(
            "{BASE}tasks:\n  t:\n    agent: {{ prompt: go, {body} }}\n"
        ));
        assert_eq!(code, "NIKA-PARSE-019", "{body}: {text}");
        assert!(text.contains(needle), "{body}: {text}");
    }
    let (code, text) = refused(&format!(
        "{BASE}tasks:\n  t:\n    infer: {{ prompt: go, access: {{ via: codex, transport: acp }} }}\n"
    ));
    assert_eq!(code, "NIKA-PARSE-005", "{text}");
    assert!(text.contains("`infer.access`"), "{text}");
}

/// Where no model is called the two keys are unknown in BOTH modes, and the message says where
/// they go: ignored, the task would reach its model by a route nobody wrote.
#[test]
fn a_misplaced_selection_is_refused_in_both_modes_and_says_where_it_goes() {
    let tasks = |body: &str| format!("{BASE}tasks:\n  t:\n{body}");
    for (yaml, key, needle) in [
        (
            tasks("    access: { via: codex }\n    infer: { prompt: hi }\n"),
            "access",
            "beside its `model:`",
        ),
        (
            tasks("    reasoning: { effort: high }\n    infer: { prompt: hi }\n"),
            "reasoning",
            "beside its `model:`",
        ),
        (
            tasks("    exec: { command: [\"true\"], access: { via: codex } }\n"),
            "access",
            "calls no model",
        ),
        (
            tasks("    invoke: { tool: \"nika:uuid\", reasoning: { effort: high } }\n"),
            "reasoning",
            "calls no model",
        ),
    ] {
        for mode in [ParseMode::Strict, ParseMode::Lenient] {
            let err = parse(&yaml, FileId::new(0), mode).expect_err(key);
            assert_eq!(err.spec_code().to_string(), "NIKA-PARSE-005", "{yaml}");
            let text = err.to_string();
            assert!(text.contains(key) && text.contains(needle), "{text}");
        }
    }
    // A key of the selection itself, beside the verb, is taught where it goes.
    for key in ["service_tier: fast", "profile: draw", "via: codex"] {
        let (code, text) = refused(&tasks(&format!("    {key}\n    agent: {{ prompt: hi }}\n")));
        assert_eq!(code, "NIKA-PARSE-005", "{key}");
        assert!(text.contains("a key of an `access:` selection"), "{text}");
    }
}
