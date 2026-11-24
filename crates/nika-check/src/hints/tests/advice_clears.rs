// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A hint's advice must lead to a file where that hint is gone and no other
//! hint takes its place. Each test applies the advice the hint prints, then
//! asserts the exact hint set of the result.

use nika_schema::parser::{ParseMode, parse};
use nika_schema::source::FileId;

fn hints(yaml: &str) -> Vec<(String, String)> {
    let wf = parse(yaml, FileId::new(0), ParseMode::Strict).expect("fixture parses");
    crate::check(&wf)
        .hints
        .into_iter()
        .map(|h| (h.kind.to_owned(), h.task))
        .collect()
}

fn advice(yaml: &str, kind: &str) -> String {
    let wf = parse(yaml, FileId::new(0), ParseMode::Strict).expect("fixture parses");
    crate::check(&wf)
        .hints
        .into_iter()
        .find(|h| h.kind == kind)
        .map(|h| h.advice)
        .unwrap_or_default()
}

/// A model extract, a jq law over it, the same law proven on known facts,
/// and a write. `GATE` is the writer's `after:` line.
const LAW_THEN_WRITE: &str = r#"
nika: law-then-write
model: mock/echo
const:
  known: { n: 5 }
permits:
  tools: ["nika:jq", "nika:assert", "nika:write"]
  fs: { write: ["out/verdict.json"] }
tasks:
  facts:
    infer:
      prompt: "count the open issues"
      max_tokens: 200
      schema: { type: object, properties: { n: { type: integer } }, required: [n], additionalProperties: false }
  law:
    with: { f: "${{ tasks.facts.output }}" }
    invoke:
      tool: "nika:jq"
      args: { expression: "if .n > 3 then \"red\" else \"green\" end", input: "${{ with.f }}" }
  law_on_known:
    invoke:
      tool: "nika:jq"
      args: { expression: "if .n > 3 then \"red\" else \"green\" end", input: "${{ const.known }}" }
  proven:
    with: { got: "${{ tasks.law_on_known.output }}" }
    invoke:
      tool: "nika:assert"
      args: { condition: "${{ with.got == 'red' }}", message: "the law scores the known facts" }
  save:
    with: { v: "${{ tasks.law.output }}" }
GATE    invoke:
      tool: "nika:write"
      args: { path: out/verdict.json, content: "${{ with.v }}" }
"#;

#[test]
fn a_proven_law_before_every_write_reaches_zero_hints() {
    // The 0.125.0 report: the law proof cleared `unproven-law`, and the
    // assert next to a write kept `assert-quarantine` whatever the author
    // did. Gated, the file has nothing left to improve.
    let gated = LAW_THEN_WRITE.replace("GATE", "    after: { proven: success }\n");
    assert_eq!(hints(&gated), Vec::<(String, String)>::new());
}

#[test]
fn a_write_beside_the_assert_is_named_and_either_printed_gate_clears_it() {
    let open = LAW_THEN_WRITE.replace("GATE", "");
    assert_eq!(
        hints(&open),
        vec![("assert-quarantine".to_owned(), "proven".to_owned())]
    );
    let text = advice(&open, "assert-quarantine");
    for sentence in [
        "does not gate `save`",
        "a failed run (this assert or any task) moves each file a `nika:write`/`nika:edit` task created into `.nika/quarantine/<run>/`",
        "A file that existed before the run stays in place",
        "`after: { proven: success }`",
        "`after: { proven: terminal }`",
    ] {
        assert!(text.contains(sentence), "{sentence} · {text}");
    }
    for gate in ["success", "terminal"] {
        let applied = LAW_THEN_WRITE.replace("GATE", &format!("    after: {{ proven: {gate} }}\n"));
        assert_eq!(hints(&applied), Vec::<(String, String)>::new(), "{gate}");
    }
}

#[test]
fn a_write_past_a_terminal_hop_still_finishes_on_a_red_assert() {
    // `report` runs whatever `proven` did, and `save` reads it: the assert
    // gates `report`'s predecessor, not the write.
    let yaml = LAW_THEN_WRITE.replace(
        "  save:\n    with: { v: \"${{ tasks.law.output }}\" }\nGATE",
        "  after_proof:\n    after: { proven: success }\n    invoke: { tool: \"nika:jq\", args: { expression: \".\", input: 1 } }\n  report:\n    after: { after_proof: terminal }\n    with: { s: \"${{ tasks.after_proof.status }}\" }\n    invoke: { tool: \"nika:jq\", args: { expression: \".\", input: \"${{ with.s }}\" } }\n  save:\n    with: { v: \"${{ tasks.report.output }}\" }\n",
    );
    assert_eq!(
        hints(&yaml),
        vec![("assert-quarantine".to_owned(), "proven".to_owned())]
    );
    assert!(advice(&yaml, "assert-quarantine").contains("does not gate `save`"));
}

#[test]
fn a_law_over_a_status_scores_no_extract() {
    // A jq that reads `tasks.drafts.status` tests whether the call ran, not
    // what the model said: no law to prove.
    let yaml = r#"
nika: status-law
model: mock/echo
permits:
  tools: ["nika:jq"]
tasks:
  drafts:
    infer: { prompt: "draft a note", max_tokens: 200 }
  drafts_ran:
    with: { s: "${{ tasks.drafts.status }}" }
    invoke:
      tool: "nika:jq"
      args: { expression: ". == \"success\"", input: "${{ with.s }}" }
outputs:
  ran: ${{ tasks.drafts_ran.output }}
  draft: ${{ tasks.drafts.output }}
"#;
    assert_eq!(hints(yaml), Vec::<(String, String)>::new());
}

const ERROR_REPORT: &str = r#"
nika: error-report
permits:
  tools: ["nika:jq"]
tasks:
  work:
    invoke: { tool: "nika:jq", args: { expression: ".a", input: { a: 1 } } }
  report:
    after: { work: terminal }
    with: { seen: "${{ tasks.work.FIELD }}" }
    invoke: { tool: "nika:jq", args: { expression: ".", input: "${{ with.seen }}" } }
outputs:
  report: ${{ tasks.report.output }}
"#;

#[test]
fn an_error_read_beside_after_terminal_says_the_report_skips_on_success() {
    let error = ERROR_REPORT.replace("FIELD", "error");
    assert_eq!(
        hints(&error),
        vec![("redundant-gate".to_owned(), "report".to_owned())]
    );
    let text = advice(&error, "redundant-gate");
    assert!(
        text.contains("`report` is cancelled when `work` succeeds")
            && text.contains("read `tasks.work.status`"),
        "{text}"
    );
    // The printed repair: a status read runs in every case, and is silent.
    assert_eq!(
        hints(&ERROR_REPORT.replace("FIELD", "status")),
        Vec::<(String, String)>::new()
    );
}
