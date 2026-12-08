// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! the case file of `nika test`: named by the golden's stem, its
//! samples drive a branch the mock default never takes, a sample the case
//! file cannot serve exits 2 before any task runs, and every verdict says
//! what the run simulated, counted from the run's outcome.

#![allow(clippy::expect_used, clippy::panic)]

use std::collections::BTreeMap;

use serde_json::{Value, json};

use super::*;

/// A ticket the mock default always labels `routine`; only `urgent` opens
/// the escalation.
const TRIAGE: &str = r#"nika: triage
model: mock/echo
tasks:
  classify:
    infer:
      prompt: "Is this ticket urgent? The printer is on fire."
      schema:
        type: object
        properties:
          label: { type: string, enum: [routine, urgent] }
        required: [label]
        additionalProperties: false
  escalate:
    with: { label: "${{ tasks.classify.output.label }}" }
    when: ${{ with.label == 'urgent' }}
    infer: { prompt: "Write the escalation note." }
outputs:
  label: ${{ tasks.classify.output.label }}
  escalation: ${{ tasks.escalate.output }}
"#;

const URGENT: &str =
    r#"{"nika_case": 1, "samples": {"classify": {"answer": {"label": "urgent"}}}}"#;

/// A fan-out over a literal list of three items.
const FAN: &str = r#"nika: fan
model: mock/echo
tasks:
  rate:
    for_each: { items: ["alpha", "beta", "gamma"] }
    infer: { prompt: "rate ${{ item }}" }
outputs:
  rates: ${{ tasks.rate.output }}
"#;

/// An agent the mock default would drive into its granted tool.
const AGENT: &str = r#"nika: plan
model: mock/echo
permits:
  tools: ["nika:jq"]
tasks:
  plan:
    agent:
      prompt: "Plan the release."
      tools: ["nika:jq"]
outputs:
  plan: ${{ tasks.plan.output }}
"#;

fn plain_theme() -> Theme {
    Theme::new(false, true, false)
}

/// A folder of its own per test (the parallel-test collision class), the
/// workflow written in it; its path as the verb reads it.
fn stage(tag: &str, source: &str) -> String {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let dir = std::env::temp_dir().join(format!(
        "nika-cli-test-case-{tag}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("tmp dir");
    let path = dir.join("w.nika");
    std::fs::write(&path, source).expect("workflow written");
    path.to_string_lossy().into_owned()
}

fn golden(path: &str) -> Value {
    let raw = std::fs::read_to_string(path).expect("golden written");
    serde_json::from_str(&raw).expect("golden is JSON")
}

/// The workflow at `source` run on the mock plane with the case file `case`
/// admitted, as `nika test` runs it.
fn ran(source: &str, case: &str) -> MockRun {
    let wf = nika_schema::parse(
        source,
        nika_schema::FileId::new(0),
        nika_schema::ParseMode::Strict,
    )
    .expect("fixture parses");
    let report = nika_check::check(&wf);
    assert!(report.is_clean(), "fixture passes the ladder: {report:?}");
    let samples = nika_runtime::SampleBook::admit(case, &wf)
        .unwrap_or_else(|refusals| panic!("admitted: {refusals:?}"));
    crate::verbs::run::capture_mock_outputs_with_answers(
        &wf,
        &report,
        BTreeMap::new(),
        (BTreeMap::new(), samples),
        crate::verbs::run::inputs::ValidatedInputs {
            values: BTreeMap::new(),
            origins: BTreeMap::new(),
        },
        nika_runtime::RunFacts::default(),
        plain_theme(),
        &nika_runtime::connections::WithheldStores::default(),
    )
    .expect("composition succeeds")
}

/// One stem names both files of a case: the golden and the case file.
#[test]
fn the_case_file_is_named_by_the_golden_stem() {
    assert_eq!(
        case_file_path_of("flows/w.nika", None),
        "flows/w.nika.case.json"
    );
    assert_eq!(
        case_golden_path_of("flows/w.nika", None),
        "flows/w.nika.golden.json"
    );
    assert_eq!(
        case_file_path_of("flows/w.nika", Some("urgent")),
        "flows/w.nika.urgent.case.json"
    );
    assert_eq!(
        case_golden_path_of("flows/w.nika", Some("urgent")),
        "flows/w.nika.urgent.golden.json"
    );
    for case in [None, Some("urgent")] {
        let stem = case_stem("flows/w.nika", case);
        assert!(case_file_path_of("flows/w.nika", case).starts_with(&stem));
        assert!(case_golden_path_of("flows/w.nika", case).starts_with(&stem));
    }
}

/// The mock default pins `routine` and skips the escalation; the `urgent`
/// case's file answers `classify` from its sample, so the case's own golden
/// pins the branch the mock never takes, and each golden matches again.
#[test]
fn a_case_file_drives_a_branch_the_mock_default_never_takes() {
    let file = stage("branch", TRIAGE);
    assert_eq!(run(&file, true, plain_theme()), exit::OK);
    let plain = golden(&case_golden_path_of(&file, None));
    assert_eq!(plain["label"], json!("routine"), "{plain}");
    assert!(plain["escalation"].is_null(), "{plain}");
    let outputs = plain.as_object().expect("the outputs object");
    assert!(
        (outputs.keys()).all(|key| key == "label" || key == "escalation"),
        "a golden pins the workflow's `outputs:` and nothing else: {plain}"
    );

    std::fs::write(case_file_path_of(&file, Some("urgent")), URGENT).expect("case file");
    let urgent: (&[String], Option<&str>) = (&[], Some("urgent"));
    assert_eq!(run_case(&file, true, &[], urgent, plain_theme()), exit::OK);
    let pinned = golden(&case_golden_path_of(&file, Some("urgent")));
    assert_eq!(pinned["label"], json!("urgent"), "{pinned}");
    let escalation = pinned["escalation"].as_str().expect("the branch ran");
    assert!(escalation.starts_with("mock(echo)"), "{escalation}");

    assert_eq!(run_case(&file, false, &[], urgent, plain_theme()), exit::OK);
    assert_eq!(
        run(&file, false, plain_theme()),
        exit::OK,
        "a run with no case file is unchanged: the default golden still matches"
    );
}

/// A sample that breaks its task's schema, names no task, names a task that
/// asks no model or an item the task never has exits 2 before any task runs:
/// no golden is written. A text that is not a case file exits 2 as well; a
/// case file that cannot be read is the environment's.
#[test]
fn a_case_file_that_cannot_be_served_exits_2_before_any_task_runs() {
    for (tag, case) in [
        (
            "schema",
            r#"{"nika_case": 1, "samples": {"classify": {"answer": {"label": "maybe"}}}}"#,
        ),
        (
            "nobody",
            r#"{"nika_case": 1, "samples": {"nobody": {"answer": "x"}}}"#,
        ),
        (
            "no-fan",
            r#"{"nika_case": 1, "samples": {"escalate": {"items": {"0": "x"}}}}"#,
        ),
        (
            "unknown-key",
            r#"{"nika_case": 1, "samples": {}, "inputs": {}}"#,
        ),
        ("version", r#"{"nika_case": 9, "samples": {}}"#),
    ] {
        let file = stage(tag, TRIAGE);
        std::fs::write(case_file_path_of(&file, None), case).expect("case file");
        assert_eq!(run(&file, true, plain_theme()), exit::FILE, "{tag}");
        assert!(
            !std::path::Path::new(&case_golden_path_of(&file, None)).exists(),
            "{tag}: nothing ran, nothing was pinned"
        );
    }
    let file = stage(
        "tool",
        "nika: tool\nmodel: mock/echo\npermits: { tools: [\"nika:jq\"] }\ntasks:\n  shape:\n    invoke: { tool: \"nika:jq\", args: { input: 1, expression: \".\" } }\n",
    );
    std::fs::write(
        case_file_path_of(&file, None),
        r#"{"nika_case": 1, "samples": {"shape": {"answer": 1}}}"#,
    )
    .expect("case file");
    assert_eq!(run(&file, true, plain_theme()), exit::FILE);

    let file = stage("unreadable", TRIAGE);
    std::fs::create_dir_all(case_file_path_of(&file, None)).expect("a folder in its place");
    assert_eq!(run(&file, true, plain_theme()), exit::ENV);
}

/// The refusal names every reason: the contract code, the task, the item
/// and the JSON pointer of a broken answer, and what a case file holds.
#[test]
fn a_refusal_names_the_code_the_task_the_item_and_the_pointer() {
    let wf = nika_schema::parse(
        FAN,
        nika_schema::FileId::new(0),
        nika_schema::ParseMode::Strict,
    )
    .expect("fixture parses");
    let case = r#"{"nika_case": 1, "samples": {"rate": {"items": {"1": {"stars": 5}}}}}"#;
    let refusals = nika_runtime::SampleBook::admit(case, &wf).expect_err("a text step's sample");
    let text = samples::refused_text("w.nika.case.json", &refusals);
    assert!(
        text.starts_with(
            "nika test: the case file w.nika.case.json cannot be served, so no task ran\n"
        ),
        "{text}"
    );
    assert!(
        text.contains("\n  NIKA-INFER-002 · sample `rate` item 1 · the whole answer: "),
        "{text}"
    );
    assert!(
        text.ends_with(
            "  a case file is data: {\"nika_case\": 1, \"samples\": {\"<task>\": {\"answer\": …, \
             \"items\": {\"<n>\": …}}}}\n"
        ),
        "{text}"
    );
}

/// The second line of every verdict, from the run's own counts: two items a
/// sample answered and one the mock default answered.
#[test]
fn the_verdict_line_counts_samples_and_the_mock_default() {
    let fan = ran(
        FAN,
        r#"{"nika_case": 1, "samples": {"rate": {"items": {"0": "a", "2": "c"}}}}"#,
    );
    assert_eq!(fan.code, exit::OK);
    assert_eq!(
        samples::simulated_line(&fan.steps),
        "simulated · 2 of 3 model steps answered from samples · 1 by the mock default · \
         no model was called · not judged: what a real model answers"
    );

    let agent = ran(
        AGENT,
        r#"{"nika_case": 1, "samples": {"plan": {"answer": "ship on friday"}}}"#,
    );
    assert_eq!(agent.code, exit::OK);
    assert_eq!(agent.outputs["plan"], json!("ship on friday"));
    assert_eq!(
        samples::simulated_line(&agent.steps),
        "simulated · 1 of 1 model step answered from samples · 0 by the mock default · \
         no model was called · agent tools not run · not judged: what a real model answers"
    );

    assert_eq!(
        samples::simulated_line(&nika_runtime::ModelSteps::default()),
        "simulated · no model step ran · not judged: what a real model answers"
    );
}

/// A sample the run did not serve is named as `nika run` names an unused
/// `--answer`, with why: its task's `when:` closed. The run still counts
/// the step the mock default answered.
#[test]
fn an_unused_sample_is_named_as_an_unused_answer_is() {
    let triage = ran(
        TRIAGE,
        r#"{"nika_case": 1, "samples": {"escalate": {"answer": "never read"}}}"#,
    );
    assert_eq!(triage.code, exit::OK);
    assert_eq!(triage.outputs["label"], json!("routine"));
    assert_eq!(
        samples::unused_lines(&triage.steps),
        ["sample escalate was not used: its when: closed, so its step did not run"]
    );
    assert_eq!(
        samples::simulated_line(&triage.steps),
        "simulated · 0 of 1 model step answered from samples · 1 by the mock default · \
         no model was called · not judged: what a real model answers"
    );
}
