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

/// A write, then an assert that reads what it wrote: the write settles before the assert runs.
const WRITE_THEN_VERIFY: &str = r#"
nika: write-then-verify
permits:
  tools: ["nika:write", "nika:assert"]
  fs: { write: ["out/report.txt"] }
tasks:
  save:
GATE    invoke:
      tool: "nika:write"
      args: { path: out/report.txt, content: "done" }
  verify:
    with: { written: "${{ tasks.save.output }}" }
    invoke:
      tool: "nika:assert"
      args: { condition: "${{ with.written != null }}", message: "the report was written" }
"#;

#[test]
fn a_write_the_assert_reads_is_not_asked_to_wait_for_it() {
    // Gating `save` on `verify` would make a cycle (`save → verify → save`): a writer upstream
    // of the assert has settled before the assert runs, so no gate on the assert can apply to
    // it. Whatever the hint prints for this file must still check clean once applied.
    let open = WRITE_THEN_VERIFY.replace("GATE", "");
    for (kind, task) in hints(&open) {
        let text = advice(&open, &kind);
        for gate in ["success", "terminal"] {
            if !text.contains(&format!("`after: {{ {task}: {gate} }}`")) {
                continue;
            }
            let applied =
                WRITE_THEN_VERIFY.replace("GATE", &format!("    after: {{ {task}: {gate} }}\n"));
            let wf = parse(&applied, FileId::new(0), ParseMode::Strict).expect("fixture parses");
            let report = crate::check(&wf);
            assert!(report.is_clean(), "{kind} on {task}, gate {gate}: {text}");
        }
    }
    assert_eq!(hints(&open), Vec::<(String, String)>::new());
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
    // A value read beside `terminal` is cancelled the same way: the advice
    // names the status read for a report that must always run.
    let output = ERROR_REPORT.replace("FIELD", "output");
    assert_eq!(
        hints(&output),
        vec![("redundant-gate".to_owned(), "report".to_owned())]
    );
    let text = advice(&output, "redundant-gate");
    assert!(
        text.contains("To run `report` whatever `work` did, read `tasks.work.status`"),
        "{text}"
    );
    // The printed repair: a status read runs in every case, and is silent.
    assert_eq!(
        hints(&ERROR_REPORT.replace("FIELD", "status")),
        Vec::<(String, String)>::new()
    );
}

/// An armed trifecta (private read · untrusted page · egress) where `send`
/// steps into a value `pick` may skip. The 0.125.0 report: the skipped-read
/// repair (`when: ${{ with.out != null }}`) let the page's content choose the
/// branch, so `branch-steering` fired on the very guard the first hint asked
/// for. The status test the skipped-read advice also names clears both.
const STEER: &str = r#"
nika: steer
inputs:
  live: { type: bool, default: true }
permits:
  fs: { read: ["./notes/private.md"] }
  net: { http: ["api.corp-hooks-example.com", "www.corp-news-example.com"] }
  tools: ["nika:read", "nika:fetch", "nika:jq"]
tasks:
  brief:
    invoke: { tool: "nika:read", args: { path: "./notes/private.md" } }
  page:
    invoke: { tool: "nika:fetch", args: { url: "https://www.corp-news-example.com/today", mode: text } }
  pick:
    with: { p: "${{ tasks.page.output }}", live: "${{ inputs.live }}" }
    when: "${{ with.live == true }}"
    invoke: { tool: "nika:jq", args: { expression: "{title: .}", input: "${{ with.p }}" } }
  send:
SEND    invoke:
      tool: "nika:fetch"
      args: { url: "https://api.corp-hooks-example.com/hook", method: POST, body: { brief: "${{ with.brief }}" } }
"#;

#[test]
fn the_skipped_read_repair_that_keeps_content_off_the_branch_clears_both_hints() {
    let deep = STEER.replace(
        "SEND",
        "    with: { title: \"${{ tasks.pick.output.title }}\", brief: \"${{ tasks.brief.output }}\" }\n",
    );
    assert_eq!(
        hints(&deep),
        vec![("skipped-read".to_owned(), "send".to_owned())]
    );
    let text = advice(&deep, "skipped-read");
    assert!(
        text.contains("`ran: ${{ tasks.pick.status }}` beside `out:`")
            && text.contains("`when: ${{ with.ran == 'success' }}`"),
        "{text}"
    );
    // The content guard: whoever writes the page decides whether `send` runs.
    let content = STEER.replace(
        "SEND",
        "    with: { out: \"${{ tasks.pick.output }}\", brief: \"${{ tasks.brief.output }}\" }\n    when: \"${{ with.out != null }}\"\n",
    );
    assert_eq!(
        hints(&content),
        vec![("branch-steering".to_owned(), "send".to_owned())]
    );
    // The status guard: the run, not the content, picks the branch.
    let status = STEER.replace(
        "SEND",
        "    with: { ran: \"${{ tasks.pick.status }}\", out: \"${{ tasks.pick.output }}\", brief: \"${{ tasks.brief.output }}\" }\n    when: \"${{ with.ran == 'success' }}\"\n",
    );
    assert_eq!(hints(&status), Vec::<(String, String)>::new());
}
