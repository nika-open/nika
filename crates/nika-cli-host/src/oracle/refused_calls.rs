// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The `invoke:` calls a run always refuses, on the RUN READY rung: a file that always makes one
//! is not ready to run, whatever its other layers say. Two refusals are known before the run: an
//! MCP tool the project has not approved (`NIKA-MCP-006`, #1375) or whose pins cannot be trusted
//! (`NIKA-MCP-004`), read where the `mcp-pins` hints are made, and a decision bundle written in
//! the file that breaks its own laws (`NIKA-DECIDE-001`, #1401), judged by the evaluator
//! `nika:decide` runs. A child that always asks is the third (`child_question`).

use std::collections::BTreeSet;

use nika_builtin::decide::{DecideError, evaluate};
use nika_check::CheckReport;
use nika_check::analyzer::settle::S_SUCCESS;
use nika_check::analyzer::status_gate::success_world;
use nika_check::analyzer::{bare_static_ref, static_literal_of};
use nika_display::render::escape_controls;
use nika_schema::raw::{RawAction, RawInvokeAction, RawTask, RawWorkflow};
use nika_schema::types::OnErrorAction;
use serde_json::{Value, json};

use super::approvals::UNTRUSTED_PINS;

/// One blocker per call the run always makes and always refuses, in the file's order. Any other
/// call keeps what its hint says, because a run can finish without making it or without its
/// result: one behind a `when:` or a `for_each`, one on a failure path, one after a task whose
/// failure is skipped, one whose `on_error:` absorbs the refusal, and the tools an `agent:`
/// lists, out of which the run leaves the unapproved ones.
pub(super) fn blockers(wf: &RawWorkflow, report: &CheckReport) -> Vec<String> {
    let refused = |(task, invoke): (&RawTask, &RawInvokeAction)| {
        let tool = invoke.tool()?.value.as_str();
        let id = task.id.value.as_str();
        let (code, why) = if tool == "nika:decide" {
            refused_bundle(wf, invoke)
        } else {
            unapproved(report, id, tool)
        }?;
        // The ids, the tool and the bundle are the file's own words.
        (!absorbs(task, code))
            .then(|| escape_controls(&format!("{code} · task `{id}` {why}")).into_owned())
    };
    always_made(wf).into_iter().filter_map(refused).collect()
}

/// The `invoke:` tasks a run starts whenever every task before them succeeds. A task whose
/// failure `on_error: { skip: true }` turns into a skip can stop every task after it while the
/// run ends well: none of those is always made.
pub(super) fn always_made(wf: &RawWorkflow) -> Vec<(&RawTask, &RawInvokeAction)> {
    let Ok(analyzed) = nika_check::analyzer::analyze(wf) else {
        return Vec::new();
    };
    let world = success_world(wf, &analyzed.edges, &analyzed.topo_waves, &|_| None);
    let mut after_a_skip = BTreeSet::new();
    for n in analyzed.topo_waves.iter().flatten() {
        let from_one = (analyzed.edges.iter())
            .filter(|edge| edge.to == *n)
            .any(|edge| after_a_skip.contains(&edge.from) || may_skip(wf, edge.from));
        if from_one {
            after_a_skip.insert(*n);
        }
    }
    (wf.tasks.iter().enumerate())
        .filter(|(n, _)| world.of(*n) == S_SUCCESS && !after_a_skip.contains(n))
        .filter_map(|(_, task)| match &task.value.action {
            RawAction::Invoke(invoke) => Some((&task.value, invoke)),
            _ => None,
        })
        .collect()
}

/// Whether a failure of task `n` settles it as skipped.
fn may_skip(wf: &RawWorkflow, n: usize) -> bool {
    (wf.tasks.get(n))
        .and_then(|task| task.value.on_error.as_ref())
        .is_some_and(|on_error| matches!(on_error.value.action, OnErrorAction::Skip))
}

/// Whether the task's `on_error:` handles `code`: it names no code, or it lists this one.
pub(super) fn absorbs(task: &RawTask, code: &str) -> bool {
    task.on_error.as_ref().is_some_and(|on_error| {
        let codes = &on_error.value.on_codes;
        codes.is_empty() || codes.iter().any(|listed| listed.value == code)
    })
}

/// The refusal of a call to an MCP tool the project has not approved, with the command that
/// approves its server, or of one whose pins cannot be trusted, which no approval repairs.
fn unapproved(report: &CheckReport, task: &str, tool: &str) -> Option<(&'static str, String)> {
    let (server, _) = tool.strip_prefix("mcp:")?.split_once('/')?;
    let mut hints = (report.hints.iter())
        .filter(|hint| hint.kind == "mcp-pins" && hint.task == task)
        .peekable();
    hints.peek()?;
    if hints.any(|hint| hint.code == Some(UNTRUSTED_PINS)) {
        let why = format!(
            "calls `{tool}`, and `.nika/mcp_pins.json` cannot be trusted: restore it from version \
             control, or delete it and approve every server again"
        );
        return Some((UNTRUSTED_PINS, why));
    }
    let why = format!("calls `{tool}`, not approved for this project: `nika mcp approve {server}`");
    Some(("NIKA-MCP-006", why))
}

/// The refusal of a decision bundle the file writes whole, inline or as one `const:` value. The
/// evaluator judges the bundle before it reads any evidence, so an evidence it always refuses
/// stops it between the two, and only the bundle's own laws can answer `Bundle`. A path, an input
/// and a bundle with a templated part stay the run's to judge.
fn refused_bundle(wf: &RawWorkflow, invoke: &RawInvokeAction) -> Option<(&'static str, String)> {
    let bundle = match invoke.args.as_ref()?.value.get("bundle")? {
        Value::String(text) => {
            let (authority, _) = bare_static_ref(text)?;
            (authority == "const.").then(|| static_literal_of(wf, text))??
        }
        written => written,
    };
    if !bundle.is_object() || bundle.to_string().contains("${{") {
        return None;
    }
    match evaluate(bundle, &json!({ "evidence": null })) {
        Err(DecideError::Bundle(law)) => Some((
            "NIKA-DECIDE-001",
            format!("decides on a bundle its own laws refuse: {law}"),
        )),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The blockers of `tasks`, the project registering `abench` without approving it.
    fn judged(tasks: &str) -> Vec<String> {
        judged_beside("", tasks)
    }

    /// [`judged`], with `blocks` written above the tasks.
    fn judged_beside(blocks: &str, tasks: &str) -> Vec<String> {
        let (wf, report) = checked(blocks, tasks);
        blockers(&wf, &report)
    }

    /// The file those two make, and its report.
    fn checked(blocks: &str, tasks: &str) -> (RawWorkflow, CheckReport) {
        let wf = nika_schema::parse(
            &format!(
                "nika: w\ninputs:\n  go: {{ type: bool, required: true }}\n{blocks}tasks:\n{tasks}"
            ),
            nika_schema::FileId::new(0),
            nika_schema::ParseMode::Strict,
        )
        .expect("fixture parses");
        let report = nika_check::check_composed(&wf, "w.nika", &mut |path| match path {
            ".nika/mcp_servers.json" => Ok(r#"{"mcp_servers_format": 1, "servers":
                {"abench": {"command": "/bin/true", "args": []}}}"#
                .to_owned()),
            _ => Err(format!("no `{path}`")),
        });
        assert_eq!(
            report.hints.iter().any(|hint| hint.kind == "mcp-pins"),
            tasks.contains("mcp:"),
            "the premise, an unapproved server: {:?}",
            report.hints
        );
        (wf, report)
    }

    const CALL: &str = "    invoke: { tool: \"mcp:abench/find\" }\n";

    #[test]
    fn a_call_the_run_always_makes_blocks_run_ready_with_the_command() {
        let found = judged(&format!(
            "  first:\n    exec: {{ command: [\"true\"] }}\n  find:\n    after: {{ first: \
             success }}\n{CALL}"
        ));
        assert_eq!(
            found,
            [
                "NIKA-MCP-006 · task `find` calls `mcp:abench/find`, not approved for this \
              project: `nika mcp approve abench`"
            ]
        );
    }

    /// The refusal is `find`'s, whatever was written about other codes or absorbed before it.
    #[test]
    fn a_handler_that_does_not_cover_the_refusal_absorbs_nothing() {
        for (what, tasks) in [
            (
                "a handler for another code",
                format!(
                    "  find:\n    on_error: {{ on_codes: [NIKA-BUILTIN-READ-001], recover: [] \
                     }}\n{CALL}"
                ),
            ),
            (
                "after a task that recovers, which runs on",
                format!(
                    "  first:\n    on_error: {{ recover: \"\" }}\n    exec: {{ command: \
                     [\"true\"] }}\n  find:\n    after: {{ first: success }}\n{CALL}"
                ),
            ),
            (
                "beside a task that skips",
                format!(
                    "  first:\n    on_error: {{ skip: true }}\n    exec: {{ command: [\"true\"] \
                     }}\n  find:\n{CALL}"
                ),
            ),
        ] {
            let found = judged(&tasks);
            assert!(
                matches!(found.as_slice(), [one] if one.starts_with("NIKA-MCP-006 · task `find`")),
                "{what}: {found:?}"
            );
        }
    }

    /// Pins that cannot be trusted refuse the call with their own code: that is the code named,
    /// and the one a handler has to list.
    #[test]
    fn a_call_on_pins_that_cannot_be_trusted_names_the_runs_own_code() {
        let named = |on_error: &str| {
            let (wf, mut report) = checked("", &format!("  find:\n{on_error}{CALL}"));
            for hint in &mut report.hints {
                hint.code = Some(UNTRUSTED_PINS);
            }
            blockers(&wf, &report)
        };
        let refused = "NIKA-MCP-004 · task `find` calls `mcp:abench/find`, and \
                       `.nika/mcp_pins.json` cannot be trusted: restore it from version control, \
                       or delete it and approve every server again";
        assert_eq!(named(""), [refused]);
        assert_eq!(
            named("    on_error: { on_codes: [NIKA-MCP-006], recover: [] }\n"),
            [refused]
        );
        assert_eq!(
            named("    on_error: { on_codes: [NIKA-MCP-004], recover: [] }\n"),
            Vec::<String>::new()
        );
    }

    /// Each of these runs can finish without the call, or with its refusal absorbed.
    #[test]
    fn a_call_a_run_can_finish_without_keeps_its_hint_alone() {
        for (what, tasks) in [
            (
                "behind a `when:`",
                format!("  find:\n    when: ${{{{ inputs.go == true }}}}\n{CALL}"),
            ),
            (
                "over a list that may be empty",
                format!("  find:\n    for_each: {{ items: [\"a\"] }}\n{CALL}"),
            ),
            (
                "its refusal recovered",
                format!("  find:\n    on_error: {{ recover: [] }}\n{CALL}"),
            ),
            (
                "its refusal skipped",
                format!("  find:\n    on_error: {{ skip: true }}\n{CALL}"),
            ),
            (
                "its refusal recovered by its code",
                format!(
                    "  find:\n    on_error: {{ on_codes: [NIKA-MCP-004, NIKA-MCP-006], recover: \
                     [] }}\n{CALL}"
                ),
            ),
            (
                "two tasks after one whose failure is skipped",
                format!(
                    "  first:\n    on_error: {{ skip: true }}\n    exec: {{ command: [\"true\"] \
                     }}\n  then:\n    after: {{ first: success }}\n    exec: {{ command: \
                     [\"true\"] }}\n  find:\n    after: {{ then: success }}\n{CALL}"
                ),
            ),
            (
                "on a failure path",
                format!(
                    "  first:\n    exec: {{ command: [\"true\"] }}\n  find:\n    after: {{ \
                     first: failure }}\n{CALL}"
                ),
            ),
            (
                "listed by an agent, which runs without it",
                "  find:\n    agent: { prompt: go, tools: [\"mcp:abench/find\"] }\n".to_owned(),
            ),
        ] {
            assert_eq!(judged(&tasks), Vec::<String>::new(), "{what}");
        }
    }

    /// A bundle the evaluator admits when `fixture` holds a contradictory case.
    fn bundle(fixture: &str) -> String {
        let law = r#"{ manifest: { id: d, version: "1", owner: o, license: MIT },
            evidence_schema: { n: { type: integer, required: true, sources: [here] } },
            transforms: { same: { kind: clamp, min: 0, max: 10000 } },
            rules: { dimensions: { fit: { terms: [
                { evidence: n, transform: same, weight_bp: 10000 } ] } },
                thresholds: [ { dimension: fit, recommend_gte_bp: 5000 } ] },
            governance: { never_automatic: [] },
            fixtures: [ FIXTURE ] }"#
            .replace("FIXTURE", fixture);
        law.split_whitespace().collect::<Vec<_>>().join(" ")
    }
    const PROVED: &str = "{ name: c, class: contradictory, evidence: { n: 1 } }";
    const UNPROVED: &str = "{ name: p, class: positive, evidence: { n: 1 } }";

    /// The blockers of one `nika:decide` whose `bundle:` is `bundle`, `consts` above it.
    fn decided(consts: &str, bundle: &str, beside: &str) -> Vec<String> {
        judged_beside(
            consts,
            &format!(
                "  rule:\n{beside}    invoke:\n      tool: \"nika:decide\"\n      args:\n        \
                 evidence: {{ t: 0, evidence: [] }}\n        bundle: {bundle}\n"
            ),
        )
    }

    /// A bundle the run refuses with NIKA-DECIDE-001 whatever the evidence says is named with
    /// the evaluator's own sentence, inline or behind one `const:`; one it admits is not.
    #[test]
    fn a_bundle_written_in_the_file_is_judged_by_the_runs_own_laws() {
        let unproved = bundle(UNPROVED);
        let refused = "NIKA-DECIDE-001 · task `rule` decides on a bundle its own laws refuse: \
                       fixtures · a CONTRADICTORY fixture is mandatory";
        for found in [
            decided("", &unproved, ""),
            decided(
                &format!("const:\n  law: {unproved}\n"),
                "\"${{ const.law }}\"",
                "",
            ),
            decided(
                "",
                &unproved,
                "    on_error: { on_codes: [NIKA-DECIDE-002], recover: {} }\n",
            ),
        ] {
            assert_eq!(found.len(), 1, "{found:?}");
            assert!(found[0].starts_with(refused), "{found:?}");
        }
        let float = bundle(PROVED).replace("weight_bp: 10000", "weight_bp: 0.5");
        let found = decided("", &float, "");
        assert!(found[0].contains("integer basis-points only"), "{found:?}");
        assert_eq!(decided("", &bundle(PROVED), ""), Vec::<String>::new());
    }

    /// What the file does not write whole, and a call a run can finish without, stay the run's.
    #[test]
    fn a_bundle_only_the_run_knows_is_left_to_it() {
        let unproved = bundle(UNPROVED);
        let templated = unproved.replace("id: d", "id: \"${{ inputs.go }}\"");
        for (what, found) in [
            ("a path", decided("", "./law.json", "")),
            ("an input", decided("", "\"${{ inputs.go }}\"", "")),
            ("a templated part", decided("", &templated, "")),
            (
                "behind a `when:`",
                decided("", &unproved, "    when: ${{ inputs.go == true }}\n"),
            ),
            (
                "its refusal recovered",
                decided("", &unproved, "    on_error: { recover: {} }\n"),
            ),
            (
                "its refusal recovered by its code",
                decided(
                    "",
                    &unproved,
                    "    on_error: { on_codes: [NIKA-DECIDE-001], recover: {} }\n",
                ),
            ),
        ] {
            assert_eq!(found, Vec::<String>::new(), "{what}");
        }
    }
}
