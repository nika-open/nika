// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The AFFIRMATIVE permits statement — what this workflow is ALLOWED to
//! touch, stated positively on every report (#346).
//!
//! Violations were always first-class (`capability_escapes` ·
//! `secret_leaks` · `secret_egresses`) but a GREEN check said nothing a
//! consumer could render: the nika-action comment derived tool lists
//! from graph labels (lossy) because the report carried no grants. This
//! module states the contract both ways — the boundary in force (the
//! declared `permits:` block, or the F-O8 ZERO boundary when none is
//! declared · « absent = zero authority ») AND the tightest boundary the
//! body statically needs (the SAME derivation `nika check
//! --infer-permits` prints — one inference, two consumers).

use serde::Serialize;

use super::permits_infer;
use crate::flow::FlowFacts;
use nika_schema::raw::RawWorkflow;
use nika_schema::types::{ExecPermit, Permits};

/// Where the effective boundary comes from. `lowercase` on the wire.
/// Additive: `report_version` stays 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum PermitsSource {
    /// A `permits:` block is declared — the checker fits every effect
    /// against it and the runtime enforces it (default-deny).
    Declared,
    /// No boundary declared — F-O8 « absent = zero authority »: the
    /// boundary in force is the EMPTY set (every effect refused · the
    /// always-on floors — masking · taint · SSRF · blocklist — stay on
    /// top, independent). The pre-F-O8 « engine floor = unconfined »
    /// reading is retired.
    Absent,
}

/// The effective grants + the derived need, on every report — consumers
/// render the positive contract on a green check instead of
/// reconstructing it lossily; violations stay in `capability_escapes` /
/// `secret_*`. Additive: `report_version` stays 1.
#[derive(Debug, Clone, Serialize)]
#[non_exhaustive]
pub struct EffectivePermits {
    /// Where the boundary in force comes from.
    pub source: PermitsSource,
    /// The declared `permits:` block, spec-shaped (`None` on
    /// [`PermitsSource::Absent`]).
    pub declared: Option<Permits>,
    /// The TIGHTEST boundary the body statically needs (exec programs ·
    /// net hosts · fs paths · tools), independent of what is declared:
    /// what the body reaches. The block `--infer-permits` prints may
    /// leave a host of it out, one whose grant is the decision of the
    /// person who owns a secret, and [`notes`](Self::notes) names each
    /// host left out.
    pub needed: Permits,
    /// Effects too dynamic to pin statically (a computed host, a
    /// templated path) — the inference's honesty notes, verbatim, as
    /// `--infer-permits` prints them — plus the loopback-declassification
    /// statements (#395): each exact loopback literal in the declared
    /// `net.http`, stated affirmatively so a green check TEACHES that the
    /// SSRF floor is cleared for it.
    pub notes: Vec<String>,
    /// Which faces of the derivation of `needed` are INCOMPLETE (a host
    /// computed at run, a templated path), the machine-readable half of
    /// the honesty notes. When any is set, `needed` is a FLOOR and no
    /// consumer may present it as the tightest boundary. A host of
    /// `needed` that `--infer-permits` leaves out sets no face here: it
    /// is reached, and [`notes`](Self::notes) names it.
    pub partial: crate::permits_infer::PartialFaces,
}

impl EffectivePermits {
    /// Compact grant list for a first-glance card. Absent is `none`;
    /// an explicit empty block is `{}` (the legal zero). Persona 4 ·
    /// gauntlet g2: the default card said `declared` while `--json`
    /// already named the grants.
    #[must_use]
    pub fn glance(&self) -> String {
        match self.declared.as_ref() {
            None => "none".to_owned(),
            Some(p) => format_grants(p),
        }
    }

    /// Whether the body is pure compute: nothing escapes (`escapes_empty`, the escape scan's
    /// verdict) AND the derivation pins every file path. A read or write the derivation cannot
    /// pin (a rendered `vision:` file, `nika:read` path or `images.save`) is the run's to judge,
    /// so such a body is never pure compute and `permits: {}` would still refuse it at run (spec
    /// 02 §Vision inputs). The legal-zero hint and the check card's PERMITS rung read this one
    /// predicate, so they cannot disagree.
    #[must_use]
    pub const fn is_pure_compute(&self, escapes_empty: bool) -> bool {
        escapes_empty && !self.partial.fs
    }
}

fn format_grants(p: &Permits) -> String {
    let mut cells = Vec::new();
    match &p.exec {
        Some(ExecPermit::Any) => cells.push("exec:any".to_owned()),
        Some(ExecPermit::Programs(ps)) if !ps.is_empty() => {
            cells.push(format!("exec:{}", ps.join(",")));
        }
        _ => {}
    }
    if let Some(tools) = &p.tools
        && !tools.is_empty()
    {
        cells.push(format!("tools:{}", tools.join(",")));
    }
    if let Some(fs) = &p.fs {
        if !fs.read.is_empty() {
            cells.push(format!("read:{}", fs.read.join(",")));
        }
        if !fs.write.is_empty() {
            cells.push(format!("write:{}", fs.write.join(",")));
        }
    }
    if let Some(net) = &p.net
        && !net.http.is_empty()
    {
        cells.push(format!("http:{}", net.http.join(",")));
    }
    if let Some(env) = &p.env
        && !env.is_empty()
    {
        cells.push(format!("env:{}", env.join(",")));
    }
    if cells.is_empty() {
        "{}".to_owned()
    } else {
        cells.join(" ")
    }
}

/// State the affirmative contract for one workflow (total — a
/// half-broken workflow still states what it declares and needs).
/// `needed` and `partial` are what the body reaches, a fact; the
/// notes are the ones `--infer-permits` prints, so a host whose grant
/// the owner of a secret decides is left to that owner here too. One
/// inference over `flow`, the facts the check computed, states all
/// three ([`permits_infer::infer_block_with`]).
pub(super) fn collect(wf: &RawWorkflow, flow: &FlowFacts) -> EffectivePermits {
    let inference = permits_infer::infer_block_with(wf, flow);
    let declared = wf.permits.as_ref().map(|p| p.value.clone());
    let mut notes = inference.block.notes;
    // The loopback declassification, stated (#395 · ADR-092 egress
    // precedent): the exact literal is the author's explicit act — the
    // note is the informational surface that replaces the pre-#395
    // dead-grant/floor findings for these entries.
    if let Some(net) = declared.as_ref().and_then(|p| p.net.as_ref()) {
        for entry in &net.http {
            if nika_types::net::is_exact_loopback_literal(entry) {
                notes.push(format!(
                    "permits.net.http entry `{entry}` is an exact loopback literal — \
                     the explicit permit clears the always-on SSRF floor \
                     (NIKA-SEC-005) for that host only"
                ));
            }
        }
    }
    EffectivePermits {
        source: if declared.is_some() {
            PermitsSource::Declared
        } else {
            PermitsSource::Absent
        },
        declared,
        needed: inference.needed,
        notes,
        partial: inference.partial,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nika_schema::parser::{ParseMode, parse};
    use nika_schema::source::FileId;

    fn wf(yaml: &str) -> RawWorkflow {
        parse(yaml, FileId::new(0), ParseMode::Strict).expect("fixture parses")
    }

    /// The statement of `yaml`, over the flow facts of the workflow alone.
    fn collected(yaml: &str) -> EffectivePermits {
        let wf = wf(yaml);
        collect(&wf, &crate::destination::facts_of(&wf))
    }

    /// No `permits:` block → the F-O8 zero boundary, stated as such:
    /// `declared` is null on the wire and the derived need still names
    /// what the body touches (the renderer's affirmative line — and the
    /// NIKA-AUTH-006 repair surface when the need is non-empty).
    #[test]
    fn absent_states_the_zero_and_still_derives_the_need() {
        let report = collected(
            "nika: w\ntasks:\n  a:\n    invoke: { tool: \"nika:fetch\", args: { url: \"https://api.github.com/repos\" } }\n",
        );
        assert_eq!(report.source, PermitsSource::Absent);
        assert!(report.declared.is_none());
        let json = serde_json::to_value(&report).expect("serializes");
        assert_eq!(json["source"], "absent");
        assert_eq!(json["declared"], serde_json::Value::Null);
        let hosts = json["needed"]["net"]["http"]
            .as_array()
            .expect("derived hosts");
        assert!(
            hosts.iter().any(|h| h == "api.github.com"),
            "the need names the host: {json}"
        );
    }

    /// A declared block rides the report spec-shaped, and the derived
    /// need stays independent of it (declared wide · needed tight).
    #[test]
    fn declared_boundary_rides_beside_the_derived_need() {
        let report = collected(
            "nika: w\npermits: { exec: false, net: { http: [\"api.github.com\", \"example.com\"] } }\ntasks:\n  a:\n    invoke: { tool: \"nika:fetch\", args: { url: \"https://api.github.com/repos\" } }\n",
        );
        assert_eq!(report.source, PermitsSource::Declared);
        let json = serde_json::to_value(&report).expect("serializes");
        assert_eq!(json["source"], "declared");
        let declared_hosts = json["declared"]["net"]["http"]
            .as_array()
            .expect("declared hosts");
        assert_eq!(declared_hosts.len(), 2, "the grant is stated as written");
        let needed_hosts = json["needed"]["net"]["http"]
            .as_array()
            .expect("needed hosts");
        assert_eq!(needed_hosts.len(), 1, "the need stays tight: {json}");
    }

    /// A dynamic effect (templated URL) lands in `notes` — stated
    /// honesty, never a silently-missing grant.
    #[test]
    fn dynamic_effects_surface_as_notes() {
        let report = collected(
            "nika: w\ninputs:\n  host: { type: string, default: \"https://x.dev\" }\ntasks:\n  a:\n    invoke: { tool: \"nika:fetch\", args: { url: \"${{ inputs.host }}\" } }\n",
        );
        assert!(
            !report.notes.is_empty(),
            "the un-pinnable fetch is named: {:?}",
            report.notes
        );
    }

    /// One inference states what the body reaches as [`permits_infer::infer`] does and carries
    /// the notes [`permits_infer::infer_block`] prints: `send` carries `token` to
    /// api.example.com, which the rule of `token` does not allow, so the block leaves that host
    /// out and its note names it, while `needed` keeps it.
    #[test]
    fn a_host_the_block_leaves_out_stays_in_needed() {
        let yaml = "nika: w\nsecrets:\n  token: { source: env, key: TOKEN, egress: [{ to: \
                    \"nika:fetch\", host: \"crm.example.com\" }] }\npermits:\n  tools: \
                    [\"nika:fetch\"]\ntasks:\n  send:\n    invoke: { tool: \"nika:fetch\", args: { \
                    url: \"https://api.example.com/v1\", headers: { x-token: \
                    \"${{ secrets.token }}\" } } }\n";
        let workflow = wf(yaml);
        let statement = collected(yaml);
        let body = permits_infer::infer(&workflow);
        let block = permits_infer::infer_block(&workflow);
        assert_eq!(
            statement.needed, body.permits,
            "`needed` is what the body reaches"
        );
        assert_eq!(statement.partial, body.partial, "`partial` is the body's");
        assert_eq!(statement.notes, block.notes, "the notes are the block's");
        let hosts = |permits: &Permits| -> Vec<String> {
            permits
                .net
                .iter()
                .flat_map(|net| net.http.iter().cloned())
                .collect()
        };
        assert_eq!(hosts(&statement.needed), ["api.example.com"]);
        assert_eq!(hosts(&block.permits), Vec::<String>::new());
        assert!(
            statement
                .notes
                .iter()
                .any(|n| n.ends_with("; `api.example.com` is not inferred")),
            "{:?}",
            statement.notes
        );
    }

    /// An exact loopback literal in the declared boundary is STATED
    /// (#395): the informational note names the entry and the clearing —
    /// and an ordinary public grant stays silent.
    #[test]
    fn loopback_declassification_is_stated_as_a_note() {
        let report = collected(
            "nika: w\npermits: { net: { http: [\"127.0.0.1\", \"api.x.com\"] }, tools: [\"nika:fetch\"], exec: false }\ntasks:\n  a:\n    invoke: { tool: \"nika:fetch\", args: { url: \"http://127.0.0.1:8971/price.json\" } }\n",
        );
        let loopback: Vec<&String> = report
            .notes
            .iter()
            .filter(|n| n.contains("exact loopback literal"))
            .collect();
        assert_eq!(loopback.len(), 1, "one note per qualifying entry");
        assert!(loopback[0].contains("`127.0.0.1`"), "{}", loopback[0]);
        assert!(loopback[0].contains("NIKA-SEC-005"), "{}", loopback[0]);
        assert!(
            !loopback[0].contains("api.x.com"),
            "public grants are not loopback-stated"
        );
    }
}
