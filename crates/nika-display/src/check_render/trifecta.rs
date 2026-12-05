// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The TRIFECTA rung, descended from [`super`] at the 1500-LOC file cap
//! (ADR-110's wall, one cap down: one architectural unit, two members).
//!
//! It lives alone because its tick is the only one on the card that is
//! DERIVED from another lane's findings rather than from its own, and
//! that reasoning wants room to be stated.

use nika_check::CheckReport;
use nika_schema::raw::RawWorkflow;

use super::{Theme, section_list, section_or_skip};

/// TRIFECTA rung (NEP-0002) · only when a boundary is declared — without
/// `permits:` the legs are not decidable as declared and the lane is
/// inert (the default-deny/floor lanes own that world).
pub(super) fn trifecta_rung(out: &mut String, report: &CheckReport, wf: &RawWorkflow, t: Theme) {
    if wf.permits.is_some() {
        // The tick is DERIVED, never asserted. This lane clears a sink
        // when a blocking `nika:prompt` dominates it — a syntactic credit
        // (`human_gate`: an invoke of the tool with no `default:` key, no
        // `on_error:` or `for_each:` that could supply its answer, no route
        // analysis), which for a gate that answers with text (`mode:
        // choice` or `input`) also needs the sink's own `when:` to test the
        // answer, or, for an input, the sink to be a `nika:` tool call that
        // sends only the typed answer.
        // The consent lane runs the refusal-substitution walk and can PROVE
        // a confirm gate lets the effect fire on 'no'.
        //
        // Measured 2026-08-20 on 0.111.0, one file, one card ·
        //
        //   ✔ TRIFECTA no lethal trifecta … without a human gate
        //   ✖ CONSENT  [NIKA-SEC-014] task `leak` … fires on 'no'
        //
        // A control run (the same file with the prompt deleted) fires
        // SEC-009, so the trifecta was COMPLETE and the tick was bought
        // entirely by the gate the next line refutes.
        //
        // Where a credit is refuted the lane says so and hands the
        // reader to the code that owns the repair. It does NOT raise a
        // second finding: the consent row already names this defect and
        // teaches its fix, and one defect wearing two codes is the
        // double-count the mootness law forbids.
        // No type is named here on purpose: spelling `nika_cap::…` would
        // add a dependency EDGE, and an edge re-renders the public
        // surface of crates that gained no item.
        let refuted = report.trifecta_mitigations.iter().find(|m| {
            report
                .consent_findings
                .iter()
                .any(|c| c.prompt == m.gate && c.sink == m.sink)
        });
        if report.trifecta_findings.is_empty()
            && let Some(m) = refuted
        {
            section_list(
                out,
                t,
                "TRIFECTA",
                "the trifecta is complete and its only mitigation is refused below",
                vec![format!(
                    "gate `{}` dominates `{}` but CONSENT proves the effect fires on \
                     'no' — this lane credits a blocking prompt, not a gate that \
                     closes · repair it at NIKA-SEC-014 below",
                    m.gate, m.sink
                )],
            );
            return;
        }
        // "over the declared permits:" is the honest preposition. The
        // legs are read off the DECLARATION, not the body — leg ① is
        // literally `permits.fs.read` non-empty (`nika-cap/trifecta.rs`
        // `legs()`), and the grant halves of ② and ③ are the `tools` and
        // `net.http`/`fs.write` blocks. Only the ingress WITNESS comes
        // from realized flow. So the judge answers "is this DECLARED
        // boundary a lethal trifecta", and a body that under-declares was
        // (F8) able to shorten a leg. DAG-gated at the source too.
        let ok = guarded_by(report).map_or_else(
            || "no lethal trifecta over the declared permits: without a human gate".to_owned(),
            |guards| {
                format!(
                    "no lethal trifecta over the declared permits: a blocking human gate \
                     sits on every path to each egress the untrusted content reaches \
                     ({guards})"
                )
            },
        );
        // ADR-158 §9 · each refusal names what armed the private-read leg beyond `permits.fs`.
        let sources = private_read_sources(report);
        section_or_skip(
            out,
            report,
            t,
            "TRIFECTA",
            &ok,
            report
                .trifecta_findings
                .iter()
                .map(|f| {
                    let named = named_for(&sources, &f.task, f.source.as_deref());
                    format!("[NIKA-SEC-009] {}{named}", f.detail)
                })
                .collect(),
        );
    }
}

/// The credited gates, each with the sinks it sits before (`ask` before
/// `leak`, `post`), or `None` when no gate was needed. A missing leg and a
/// credited gate are different facts: the first is safe by construction, the
/// second only while the gate is real, so the tick names the gate it stands
/// on. It says where the gate sits, not what a « no » does: the CONSENT lane
/// judges that for a confirm gate, and a choice or input gate is credited
/// only before a sink whose `when:` tests its answer (or, for an input, a
/// `nika:` tool call that sends only the typed answer).
fn guarded_by(report: &CheckReport) -> Option<String> {
    let mut gates: Vec<(&str, Vec<&str>)> = Vec::new();
    for m in &report.trifecta_mitigations {
        match gates.iter_mut().find(|(gate, _)| *gate == m.gate) {
            Some((_, sinks)) => sinks.push(&m.sink),
            None => gates.push((&m.gate, vec![&m.sink])),
        }
    }
    (!gates.is_empty()).then(|| {
        gates
            .iter()
            .map(|(gate, sinks)| {
                let sinks: Vec<String> = sinks.iter().map(|s| format!("`{s}`")).collect();
                format!("`{gate}` before {}", sinks.join(", "))
            })
            .collect::<Vec<_>>()
            .join(" · ")
    })
}

/// The sources of the private-read leg one refusal names, at its egress `task` and the ingress
/// `source` that reaches it: those that sit at one of the two (`leg ① from`), or every source
/// when none does (`leg ① in this workflow from`), since the leg is read off the whole
/// workflow. Empty when nothing beyond `permits.fs.read` armed it.
fn named_for(sources: &[(Option<String>, String)], task: &str, source: Option<&str>) -> String {
    let on_flow = |at: &Option<String>| {
        at.as_deref()
            .is_some_and(|at| at == task || Some(at) == source)
    };
    let on_this: Vec<&str> = (sources.iter())
        .filter(|(at, _)| on_flow(at))
        .map(|(_, text)| text.as_str())
        .collect();
    if !on_this.is_empty() {
        return format!(" · leg ① from {}", on_this.join(", "));
    }
    let every: Vec<&str> = sources.iter().map(|(_, text)| text.as_str()).collect();
    if every.is_empty() {
        return String::new();
    }
    format!(" · leg ① in this workflow from {}", every.join(", "))
}

/// What armed the private-read leg beyond `permits.fs.read` (ADR-158 §9), each with the task it
/// sits at when it sits at one: a connection a fetch is bound to, the default (`reads_private`)
/// of a connection a remote MCP server is bound to where no role was declared for its tools, and
/// each MCP tool declared `private-read` at approve (no task: a role holds wherever the tool is
/// called). Each once, in the report's order.
fn private_read_sources(report: &CheckReport) -> Vec<(Option<String>, String)> {
    let lane = &report.connections;
    let mut out: Vec<(Option<String>, String)> = Vec::new();
    for binding in &lane.connection_bindings {
        if !lane.connection_readers.contains(&binding.task) {
            continue;
        }
        let source = match &binding.server {
            None => format!(
                "connection `{}` at task `{}`",
                binding.connection, binding.task
            ),
            Some(server) => {
                let by_default = (lane.mcp_reaches.iter()).any(|reach| {
                    reach.task == binding.task && reach.server == *server && !reach.roles_declared
                });
                if !by_default {
                    continue;
                }
                format!(
                    "the default of connection `{}` (`reads_private`) for MCP server `{server}` at \
                     task `{}`",
                    binding.connection, binding.task
                )
            }
        };
        let source = (Some(binding.task.clone()), source);
        if !out.contains(&source) {
            out.push(source);
        }
    }
    out.extend(
        (report.mcp_tool_roles.iter())
            .filter(|(_, roles)| roles.private_read)
            .map(|(tool, _)| (None, format!("the role declared at approve for `{tool}`"))),
    );
    out
}
