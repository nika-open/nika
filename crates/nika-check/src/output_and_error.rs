// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The output-and-error hint (#2380) — a task that binds both the output and the error of one
//! task that can be skipped. The judgment is the analyzer's ([`crate::analyzer::producer_edges`]);
//! this lane names the kind. The same pair on a task that cannot skip is dead, and the gate lane
//! refuses it as `NIKA-DAG-006` ([`crate::reach`]).

use nika_schema::raw::RawWorkflow;

use crate::analyzer::{Edge, producer_edges};
use crate::hints::Hint;
use crate::reach::{GateFinding, GateFindingKind};

/// The hint kind (`nika explain output-and-error` · the catalog row).
pub(crate) const KIND: &str = "output-and-error";

/// The hints over a checked graph; none when it did not conform (it then has no edge).
pub(crate) fn hints(wf: &RawWorkflow, edges: &[Edge], gates: &[GateFinding]) -> Vec<Hint> {
    let dead = |id: &str| {
        (gates.iter()).any(|gate| gate.kind == GateFindingKind::DeadTask && gate.task == id)
    };
    (producer_edges::scan(wf, edges, dead).into_iter())
        .map(|(task, advice)| crate::hints::hint(KIND, &task, advice))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use nika_schema::parser::{ParseMode, parse};
    use nika_schema::source::FileId;

    /// The issue's file: the answer if there is one, the error code otherwise.
    const ISSUE: &str = r#"
nika: silent-cancel
inputs:
  url: { type: string, required: true }
permits: { exec: false, tools: ["nika:fetch", "nika:jq"], net: { http: ["127.0.0.1"] } }
tasks:
  hop:
    on_error: { skip: true }
    invoke:
      tool: "nika:fetch"
      args: { url: "${{ inputs.url }}", mode: raw }
  read:
    with:
      answer: "${{ tasks.hop.output }}"
      code: "${{ tasks.hop.error.code }}"
    invoke:
      tool: "nika:jq"
      args: { input: { answer: "${{ with.answer }}", code: "${{ with.code }}" }, expression: "." }
"#;

    fn report(yaml: &str) -> (crate::CheckReport, Vec<Hint>) {
        let wf = parse(yaml, FileId::new(0), ParseMode::Strict).expect("fixture parses");
        let report = crate::check(&wf);
        let ours = (report.hints.iter()).filter(|hint| hint.kind == KIND);
        let ours = ours.cloned().collect();
        (report, ours)
    }

    #[test]
    fn the_issue_file_says_when_the_reader_is_cancelled_and_the_shape_that_works() {
        let (report, hints) = report(ISSUE);
        assert!(report.is_clean(), "advisory: {:?}", report.findings);
        assert_eq!(hints.len(), 1, "{:?}", report.hints);
        assert_eq!((hints[0].task.as_str(), hints[0].code), ("read", None));
        assert_eq!(
            hints[0].advice,
            "`answer` reads the output of `hop` and `code` its error, and only a skipped `hop` \
             admits both: this task is cancelled when `hop` succeeds, and `answer` is null \
             whenever it runs; to read whichever there is, give `hop` a group (`group: \
             hop_outcome`) and bind `${{ group.hop_outcome }}`: one record per member, its \
             `status`, `output` and `error`, whatever happened"
        );
    }

    /// The advice leads to a file with no hint at all, and a producer already in a group is told
    /// to fold that one.
    #[test]
    fn the_fold_the_advice_names_clears_the_hint() {
        let grouped = ISSUE.replace("  hop:\n", "  hop:\n    group: hop_outcome\n");
        let (_, hints) = report(&grouped);
        assert!(
            hints[0]
                .advice
                .contains("there is, bind `${{ group.hop_outcome }}`")
        );
        let start = grouped.find("    with:\n").expect("the reader's bindings");
        let folded = format!(
            "{}    with: {{ seen: \"${{{{ group.hop_outcome }}}}\" }}\n    invoke:\n      tool: \"nika:jq\"\n      args: {{ input: \"${{{{ with.seen }}}}\", expression: \".[0] | {{status, answer: .output, code: .error.code}}\" }}\n",
            &grouped[..start]
        );
        let (report, _) = report(&folded);
        assert!(report.is_clean(), "{:?}", report.findings);
        assert_eq!(report.hints, Vec::new());
    }

    /// A producer that cannot skip leaves no state that admits both: the gate lane refuses the
    /// reader, and the hint does not say it twice. Either read alone, or the error beside a status,
    /// is no pair.
    #[test]
    fn a_dead_reader_is_refused_once_and_a_single_read_is_silent() {
        let (dead, hints) = report(&ISSUE.replace("    on_error: { skip: true }\n", ""));
        assert_eq!(hints, Vec::new());
        let codes: Vec<&str> = (dead.findings.iter())
            .filter_map(|f| f.code.as_deref())
            .collect();
        assert_eq!(codes, ["NIKA-DAG-006"], "{:?}", dead.findings);
        for other in ["tasks.hop.status", "tasks.hop.error.message"] {
            let (_, hints) = report(&ISSUE.replace("tasks.hop.output", other));
            assert_eq!(hints, Vec::new(), "{other}");
        }
    }
}
