// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! `when:`-gate reachability — dead tasks proven before a token is spent
//! (ADR-092 ladder #6 · the no-SMT slice).
//!
//! Because the DAG is acyclic BY CONSTRUCTION, reachability is cheap:
//! per Prinz, Schwanen & van der Aalst 2026 *Deciding Reachability and
//! the Covering Problem with Diagnostics for Sound Acyclic Free-Choice
//! Workflow Nets* (arxiv.org/abs/2602.02447 · Feb 2026) the acyclic
//! free-choice class admits quadratic decision WITH diagnostics, while
//! the general problem is EXPSPACE-complete (Blondin, Mazowiecki &
//! Offtermatt 2022 *The complexity of soundness in workflow nets* ·
//! arxiv.org/abs/2201.05588). Nika's acyclicity is exactly what buys
//! tractability — no Z3, no state-space explosion.
//!
//! Method: ONE topological pass of abstract interpretation over the
//! terminal-status domain (spec `03-dag.md` §Task states · the four
//! `when:`-observable outcomes `success · failure · skipped ·
//! cancelled`), then per-gate EXACT enumeration over the referenced
//! upstream status sets in Kleene three-valued logic (non-status atoms
//! evaluate Unknown — sound: an Unknown gate is never declared dead).
//!
//! Soundness of the dead-claim: the per-task possible-status sets
//! over-approximate the reachable joint assignments (independent
//! product ⊇ true set, and `cancelled` is always possible — operator
//! stop · timeout · budget kill). A gate false under EVERY assignment
//! of the over-approximation is false under every real run.
//!
//! Two finding kinds ship in this slice ·
//! - **dead task** — the gate is unsatisfiable (contradiction ·
//!   impossible status · upstream-dead cascade). The task can never
//!   run; everything the author intended downstream is unreachable.
//! - **bad status literal** — a status atom compares against a string
//!   outside the spec vocabulary (`'failed'` for `'failure'` is the
//!   wild-caught class) — `==` never matches · `!=` always holds.

use std::collections::BTreeMap;

use nika_schema::expression::Expr;
use nika_schema::raw::RawWorkflow;
use nika_schema::types::{OnErrorAction, WhenGate};
use nika_types::suggest::damerau_levenshtein;

use super::ByteSpan;
// The gate substrate (Kleene-3 · the gate island) and the settled-state
// domain (the bitset · the pass-set masks) live in the analyzer member —
// ONE copy, shared with the consent lane (descended 2026-09-18).
use crate::analyzer::gates::parse_gate;
use crate::analyzer::producer_edges::{self, state_names};
use crate::analyzer::settle::{S_ALL, S_CANCELLED, S_FAILURE, S_SKIPPED, S_SUCCESS, edge_mask};
use crate::analyzer::status_gate::{
    StatusBindings, collect_bad_literals, collect_status_refs, judge_gate, status_bindings,
};

/// The `when:`-observable terminal statuses (spec `03-dag.md` §Task
/// states — `pending`/`running` are non-terminal and never observable
/// by a gate, which evaluates once all deps are terminal).
pub const STATUS_VOCAB: [&str; 4] = ["success", "failure", "skipped", "cancelled"];

/// What a gate-reachability finding is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum GateFindingKind {
    /// The task's `when:` gate is unsatisfiable — the task NEVER runs.
    DeadTask,
    /// A status comparison uses a literal outside the spec vocabulary.
    BadStatusLiteral,
}

impl GateFindingKind {
    /// The spec error code this finding refuses under (05-errors ·
    /// one-voice: every check refusal names its code).
    #[must_use]
    pub fn wire_code(self) -> &'static str {
        match self {
            Self::DeadTask => "NIKA-DAG-006",
            Self::BadStatusLiteral => "NIKA-DAG-007",
        }
    }
}

/// One reachability finding (ADR-092 #6).
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
#[non_exhaustive]
pub struct GateFinding {
    /// The task whose gate is at fault.
    pub task: String,
    /// Dead gate or bad vocabulary.
    pub kind: GateFindingKind,
    /// Human diagnostic (the WHY — the paper's « with diagnostics »).
    pub detail: String,
    /// Machine-applicable fix, when one exists.
    pub fix: Option<String>,
    /// The gate's source span.
    pub span: Option<ByteSpan>,
}

/// The closest vocabulary word, with a CLOSED-VOCABULARY threshold:
/// the rustc-style `max(len/3, 1)` bound is tuned for open identifier
/// spaces and rejects `'failed'` → `'failure'` (distance 3); over a
/// fixed 4-word vocabulary a distance ≤ 3 suggestion is still
/// unambiguous and exactly the wild-caught class.
fn closest_status(lit: &str) -> Option<&'static str> {
    STATUS_VOCAB
        .iter()
        .map(|cand| (damerau_levenshtein(lit, cand), *cand))
        .filter(|(d, _)| *d <= 3)
        .min_by_key(|(d, _)| *d)
        .map(|(_, cand)| cand)
}

/// Run the reachability analysis. `waves` is the valid topological
/// order (the caller — `check()` — only invokes this when conformance
/// holds, the same gating as the IFC secret analysis).
pub(crate) fn scan_gates(
    wf: &RawWorkflow,
    waves: &[Vec<usize>],
    edges: &[crate::analyzer::edges::Edge],
) -> Vec<GateFinding> {
    let mut findings = Vec::new();
    // possible terminal-status set per task, keyed by id
    let mut possible: BTreeMap<&str, u8> = BTreeMap::new();

    // The Graph IR — the abstract gate judges the SAME edges the
    // runtime will (one-truth: the analyzer derived them ONCE, this
    // pass consumes them — a re-derivation here cost check ~2× on the
    // bench and split the truth in two).
    let mut incoming: Vec<Vec<(usize, crate::analyzer::edges::EdgeKind)>> =
        vec![Vec::new(); wf.tasks.len()];
    for e in edges {
        incoming[e.to].push((e.from, e.kind));
    }

    for wave in waves {
        for &idx in wave {
            let task = &wf.tasks[idx].value;
            let id = task.id.value.as_str();
            let bindings = status_bindings(task);
            let set = fold_task(
                task,
                id,
                &possible,
                &incoming[idx],
                wf,
                &bindings,
                &mut findings,
            );
            possible.insert(id, set);
        }
    }
    findings
}

/// One task's possible terminal-status set — pushing findings along
/// the way (GATE-v2 · the gate is judged over the DERIVED edges, then
/// `when:` refines POST-gate · spec 03 §gate algebra).
#[allow(clippy::too_many_arguments)]
fn fold_task(
    task: &nika_schema::raw::RawTask,
    id: &str,
    possible: &BTreeMap<&str, u8>,
    incoming: &[(usize, crate::analyzer::edges::EdgeKind)],
    wf: &RawWorkflow,
    bindings: &StatusBindings,
    findings: &mut Vec<GateFinding>,
) -> u8 {
    let span = task
        .when
        .as_ref()
        .map(|w| ByteSpan::new(w.span.start.0, w.span.end.0));

    // `on_error: { skip: true }` makes `skipped` reachable
    let skip_route = task
        .on_error
        .as_ref()
        .is_some_and(|oe| matches!(oe.value.action, OnErrorAction::Skip));

    let mut set = S_CANCELLED; // always possible (operator · timeout · budget)

    let gate_live = gate_can_admit(incoming, possible, wf, id, span, findings);

    if gate_live {
        match task.when.as_ref().map(|w| &w.value) {
            Some(WhenGate::Literal(false)) => {
                // the documented never-pattern (feature-flag) — not a
                // finding; the task is skipped by explicit intent
                // (POST-gate · skipped, never cancelled)
                set |= S_SKIPPED;
            }
            Some(WhenGate::Literal(true)) | None => {
                set |= S_SUCCESS | S_FAILURE;
            }
            Some(WhenGate::Expr(src)) => match parse_gate(src) {
                Some(expr) => {
                    for (ref_task, lit) in collect_bad_literals(&expr, bindings) {
                        let fix = closest_status(&lit).map(|s| format!("did you mean '{s}'?"));
                        findings.push(GateFinding {
                            task: id.to_owned(),
                            kind: GateFindingKind::BadStatusLiteral,
                            detail: format!(
                                "the status of `{ref_task}` is compared against '{lit}' — \
                                 not a status (the vocabulary is success · failure · \
                                 skipped · cancelled), so `==` never matches and `!=` \
                                 always holds"
                            ),
                            fix,
                            span,
                        });
                    }
                    let verdict = judge_gate(&expr, possible, bindings);
                    if verdict.satisfiable {
                        set |= S_SUCCESS | S_FAILURE;
                    } else {
                        findings.push(GateFinding {
                            task: id.to_owned(),
                            kind: GateFindingKind::DeadTask,
                            detail: dead_detail(&expr, possible, bindings),
                            fix: None,
                            span,
                        });
                    }
                    if verdict.falsifiable {
                        set |= S_SKIPPED;
                    }
                }
                // unparseable when: the analyzer owns that error — stay
                // silent and assume anything
                None => set |= S_SUCCESS | S_FAILURE | S_SKIPPED,
            },
        }
        // an empty for_each collection settles `skipped` (spec 03
        // §for_each semantics) — the state is reachable whenever the
        // task can run at all.
        if task.for_each.is_some() {
            set |= S_SKIPPED;
        }
    }
    if skip_route {
        set |= S_SKIPPED;
    }
    set
}

/// GATE-v2 admission liveness — every incoming edge must be ABLE to
/// admit: a producer whose whole possible-set lies outside an edge's
/// pass-set makes the consumer permanently dead (cancelled on every
/// run · a `DeadTask` finding per such edge).
fn gate_can_admit(
    incoming: &[(usize, crate::analyzer::edges::EdgeKind)],
    possible: &BTreeMap<&str, u8>,
    wf: &RawWorkflow,
    id: &str,
    span: Option<ByteSpan>,
    findings: &mut Vec<GateFinding>,
) -> bool {
    let (mut gate_live, before) = (true, findings.len());
    for &(from, kind) in incoming {
        let producer = wf.tasks[from].value.id.value.as_str();
        let producer_possible = possible.get(producer).copied().unwrap_or(S_ALL);
        if producer_possible & edge_mask(kind) == 0 {
            gate_live = false;
            findings.push(GateFinding {
                task: id.to_owned(),
                kind: GateFindingKind::DeadTask,
                detail: format!(
                    "the {} edge from `{producer}` can never admit — `{producer}` \
                     can only settle a state outside the edge's pass-set (spec 03 \
                     \u{a7}gate algebra v2); this task is cancelled on every run",
                    kind.wire_kind()
                ),
                fix: None,
                span,
            });
        }
    }
    // Each edge can admit alone: the ones from one producer compose by intersection (#2380).
    let settles = |id: &str| possible.get(id).copied().unwrap_or(S_ALL);
    for why in producer_edges::disagreements(wf, incoming, settles).filter(|_| gate_live) {
        findings.push(GateFinding {
            task: id.to_owned(),
            kind: GateFindingKind::DeadTask,
            detail: why,
            fix: None,
            span,
        });
    }
    gate_live && findings.len() == before
}

/// The diagnostic for a dead gate — names the upstream sets so the
/// author sees WHY (the « with diagnostics » discipline).
fn dead_detail<'e>(expr: &'e Expr, possible: &BTreeMap<&str, u8>, b: &'e StatusBindings) -> String {
    let mut parts: Vec<String> = Vec::new();
    for id in collect_status_refs(expr, b) {
        let set = possible.get(id).copied().unwrap_or(S_ALL);
        parts.push(format!("`{id}` can only be {{{}}}", state_names(set)));
    }
    let upstream = if parts.is_empty() {
        String::new()
    } else {
        format!(" — upstream: {}", parts.join(" · "))
    };
    format!(
        "the `when:` gate is FALSE under every reachable combination of upstream \
         statuses — this task can never run{upstream}"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use nika_schema::{FileId, ParseMode, parse};

    fn gates(yaml: &str) -> Vec<GateFinding> {
        let wf = parse(yaml, FileId::new(0), ParseMode::Strict).expect("parse");
        let analyzed = crate::analyze(&wf).expect("analyze");
        scan_gates(&wf, &analyzed.topo_waves, &analyzed.edges)
    }

    fn wf(tasks: &str) -> String {
        format!("nika: w\nmodel: anthropic/claude-sonnet-4-6\ntasks:\n{tasks}")
    }

    #[test]
    fn contradiction_on_one_task_is_dead() {
        let f = gates(&wf(
            "  a:\n    exec: { command: [\"true\"] }\n  b:\n    with: { a_status: \"${{ tasks.a.status }}\" }\n    when: ${{ with.a_status == 'success' && with.a_status == 'failure' }}\n    exec: { command: [\"true\"] }\n",
        ));
        assert_eq!(f.len(), 1, "{f:?}");
        assert_eq!(f[0].kind, GateFindingKind::DeadTask);
        assert_eq!(f[0].task, "b");
        assert!(f[0].detail.contains("can never run"), "{}", f[0].detail);
        assert!(f[0].span.is_some(), "the gate carries its span");
    }

    /// #2380 · edges from one producer compose by intersection: each admits alone, no state admits
    /// both, so the task is cancelled on every run. An output beside an error names the fold that
    /// reads both; a skip route makes the pair reachable, and the dead claim goes.
    #[test]
    fn edges_of_one_producer_that_never_admit_together_are_dead() {
        let pair = |producer: &str, reader: &str| {
            gates(&wf(&format!(
                "  a:\n    exec: {{ command: [\"true\"] }}\n{producer}  b:\n{reader}    exec: {{ command: [\"true\"] }}\n"
            )))
        };
        let both =
            "    with: { out: \"${{ tasks.a.output }}\", code: \"${{ tasks.a.error.code }}\" }\n";
        let dead = pair("", both);
        assert_eq!(dead.len(), 1, "{dead:?}");
        assert_eq!(
            (dead[0].kind, dead[0].task.as_str()),
            (GateFindingKind::DeadTask, "b")
        );
        assert_eq!(
            dead[0].detail,
            "no one state of `a` admits every edge from it: value {success, skipped} · \
             failure-observation {failure, skipped}, and `a` can only settle {success, failure, \
             cancelled} (edges from one task compose by intersection · spec 03 §gate algebra \
             v2); this task is cancelled on every run; to read whichever there is, give `a` a \
             group (`group: a_outcome`) and bind `${{ group.a_outcome }}`: one record per \
             member, its `status`, `output` and `error`, whatever happened"
        );
        let after = "    after: { a: failure }\n    with: { out: \"${{ tasks.a.output }}\" }\n";
        let dead = pair("", after);
        assert_eq!(dead.len(), 1, "{dead:?}");
        assert!(!dead[0].detail.contains("group"), "{}", dead[0].detail);
        assert!(pair("    on_error: { skip: true }\n", both).is_empty());
        // Two edges one state admits, and edges of two producers, are no pair.
        let live = "    after: { a: success }\n    with: { out: \"${{ tasks.a.output }}\" }\n";
        assert!(pair("", live).is_empty());
        let apart = "  z:\n    exec: { command: [\"true\"] }\n";
        let two =
            "    with: { out: \"${{ tasks.z.output }}\", code: \"${{ tasks.a.error.code }}\" }\n";
        assert!(pair(apart, two).is_empty());
    }

    #[test]
    fn oversized_gate_in_list_is_bounded_not_quadratic() {
        // Gate-11 F2 regression (2026-06-16): a `when:` gate's `in [...]` list
        // was re-scanned by each of the 4^MAX_GATE_REFS leaf evaluations →
        // O(4096 × len) (a 3.6 MiB gate ≈ 0.9 s). `max_list_len` + the
        // `judge_gate` back-off bound it to one O(n) pass. A list past
        // `MAX_GATE_LIST_ITEMS` settles instantly; the gate stays live (the
        // back-off widens to satisfiable∧falsifiable — never a false finding).
        use std::fmt::Write as _;
        let mut list = String::from("'success'");
        for _ in 0..5_000 {
            write!(list, ", 'success'").expect("write to String is infallible");
        }
        let f = gates(&wf(&format!(
            "  a:\n    exec: {{ command: [\"true\"] }}\n  b:\n    with: {{ a_status: \"${{{{ tasks.a.status }}}}\" }}\n    when: ${{{{ with.a_status in [{list}] }}}}\n    exec: {{ command: [\"true\"] }}\n"
        )));
        assert!(
            !f.iter().any(|g| g.task == "b"),
            "an oversized-but-live gate must not be flagged: {f:?}"
        );
    }

    #[test]
    fn bad_status_literal_failed_is_caught_with_the_fix() {
        // the wild-caught class: 'failed' is not a status — 'failure' is
        let f = gates(&wf(
            "  a:\n    exec: { command: [\"true\"] }\n  b:\n    with: { a_status: \"${{ tasks.a.status }}\" }\n    when: ${{ with.a_status == 'failed' }}\n    exec: { command: [\"true\"] }\n",
        ));
        // == 'failed' never matches → ALSO dead
        assert_eq!(f.len(), 2, "{f:?}");
        assert_eq!(f[0].kind, GateFindingKind::BadStatusLiteral);
        assert_eq!(f[0].fix.as_deref(), Some("did you mean 'failure'?"));
        assert_eq!(f[1].kind, GateFindingKind::DeadTask);
    }

    #[test]
    fn ne_bad_literal_flags_vocabulary_but_lives() {
        // != 'failed' always holds — a bug, but the task CAN run
        let f = gates(&wf(
            "  a:\n    exec: { command: [\"true\"] }\n  b:\n    with: { a_status: \"${{ tasks.a.status }}\" }\n    when: ${{ with.a_status != 'failed' }}\n    exec: { command: [\"true\"] }\n",
        ));
        assert_eq!(f.len(), 1, "{f:?}");
        assert_eq!(f[0].kind, GateFindingKind::BadStatusLiteral);
    }

    #[test]
    fn impossible_skipped_without_a_skip_route_is_dead() {
        // `a` has no when: and no on_error:skip — it can never be
        // `skipped`, so gating b on it is dead (the spec's own note)
        let f = gates(&wf(
            "  a:\n    exec: { command: [\"true\"] }\n  b:\n    with: { a_status: \"${{ tasks.a.status }}\" }\n    when: ${{ with.a_status == 'skipped' }}\n    exec: { command: [\"true\"] }\n",
        ));
        assert_eq!(f.len(), 1, "{f:?}");
        assert_eq!(f[0].kind, GateFindingKind::DeadTask);
        assert!(f[0].detail.contains("`a` can only be"), "{}", f[0].detail);
    }

    #[test]
    fn skip_route_makes_skipped_reachable() {
        let f = gates(&wf(
            "  a:\n    exec: { command: [\"true\"] }\n    on_error: { skip: true }\n  b:\n    with: { a_status: \"${{ tasks.a.status }}\" }\n    when: ${{ with.a_status == 'skipped' }}\n    exec: { command: [\"true\"] }\n",
        ));
        assert!(f.is_empty(), "{f:?}");
    }

    #[test]
    fn failure_gate_is_alive_and_cancelled_gate_is_alive() {
        // == 'failure' is the documented escalation pattern; cancelled
        // is always possible (operator stop) — neither is dead (the
        // status binding is a terminal-observation edge · admits all)
        let f = gates(&wf(
            "  a:\n    exec: { command: [\"true\"] }\n  b:\n    with: { a_status: \"${{ tasks.a.status }}\" }\n    when: ${{ with.a_status == 'failure' }}\n    exec: { command: [\"true\"] }\n  c:\n    with: { a_status: \"${{ tasks.a.status }}\" }\n    when: ${{ with.a_status == 'cancelled' }}\n    exec: { command: [\"true\"] }\n",
        ));
        assert!(f.is_empty(), "{f:?}");
    }

    #[test]
    fn dead_cascades_through_the_dag() {
        // b is dead (contradiction) → b can only be skipped/cancelled →
        // c gated on b == 'success' is dead TOO, with the diagnostic
        let f = gates(&wf(
            "  a:\n    exec: { command: [\"true\"] }\n  b:\n    with: { a_status: \"${{ tasks.a.status }}\" }\n    when: ${{ with.a_status == 'success' && with.a_status == 'failure' }}\n    exec: { command: [\"true\"] }\n  c:\n    with: { b_status: \"${{ tasks.b.status }}\" }\n    when: ${{ with.b_status == 'success' }}\n    exec: { command: [\"true\"] }\n",
        ));
        assert_eq!(f.len(), 2, "{f:?}");
        assert!(f.iter().all(|g| g.kind == GateFindingKind::DeadTask));
        let c = f.iter().find(|g| g.task == "c").expect("c dead");
        assert!(
            c.detail.contains("`b` can only be {skipped, cancelled}"),
            "{}",
            c.detail
        );
    }

    #[test]
    fn unknown_atoms_are_sound_not_dead() {
        // vars/env/output atoms → Unknown → never a dead-claim
        let f = gates(
            "nika: w\nmodel: anthropic/claude-sonnet-4-6\nconst: { env: \"staging\" }\ntasks:\n  a:\n    exec: { command: [\"true\"] }\n  b:\n    with: { a_status: \"${{ tasks.a.status }}\" }\n    when: ${{ const.env == 'production' && with.a_status == 'success' }}\n    exec: { command: [\"true\"] }\n  c:\n    with:\n      a_out_x: \"${{ tasks.a.output.x }}\"\n      a_status: \"${{ tasks.a.status }}\"\n    when: \"${{ has(with.a_out_x) ? with.a_status == 'success' : false }}\"\n    exec: { command: [\"true\"] }\n",
        );
        assert!(f.is_empty(), "{f:?}");
    }

    #[test]
    fn in_list_with_vocab_lives_and_bad_member_is_flagged() {
        let f = gates(&wf(
            "  a:\n    exec: { command: [\"true\"] }\n  b:\n    with: { a_status: \"${{ tasks.a.status }}\" }\n    when: ${{ with.a_status in ['success', 'skipped'] }}\n    exec: { command: [\"true\"] }\n  c:\n    with: { a_status: \"${{ tasks.a.status }}\" }\n    when: ${{ with.a_status in ['failed'] }}\n    exec: { command: [\"true\"] }\n",
        ));
        // b: alive (in-list over vocab — skipped unreachable for a, but
        // success IS reachable → satisfiable). c: bad literal AND dead.
        assert_eq!(f.len(), 2, "{f:?}");
        assert!(
            f.iter()
                .any(|g| g.task == "c" && g.kind == GateFindingKind::BadStatusLiteral)
        );
        assert!(
            f.iter()
                .any(|g| g.task == "c" && g.kind == GateFindingKind::DeadTask)
        );
    }

    #[test]
    fn when_false_literal_is_the_documented_never_pattern_not_a_finding() {
        let f = gates(&wf(
            "  a:\n    exec: { command: [\"true\"] }\n  b:\n    after: { a: success }\n    when: false\n    exec: { command: [\"true\"] }\n",
        ));
        assert!(f.is_empty(), "{f:?}");
    }

    #[test]
    fn status_bits_are_disjoint_and_all_covers_exactly_four() {
        let bits = [S_SUCCESS, S_FAILURE, S_SKIPPED, S_CANCELLED];
        for (i, a) in bits.iter().enumerate() {
            for b in &bits[i + 1..] {
                assert_eq!(a & b, 0, "bits must be disjoint");
            }
        }
        assert_eq!(S_ALL, S_SUCCESS + S_FAILURE + S_SKIPPED + S_CANCELLED);
        assert_eq!(S_ALL.count_ones(), 4);
    }

    #[test]
    fn index_form_status_ref_is_the_same_atom() {
        // the index forms must hit the same analysis — `tasks['a'].status`
        // on the binding side, `with['a_status']` on the gate side:
        // alive on 'failure', dead on impossible 'skipped'
        let f = gates(&wf(
            "  a:\n    exec: { command: [\"true\"] }\n  b:\n    with: { a_status: \"${{ tasks['a'].status }}\" }\n    when: ${{ with.a_status == 'failure' }}\n    exec: { command: [\"true\"] }\n  c:\n    with: { a_status: \"${{ tasks['a'].status }}\" }\n    when: ${{ with['a_status'] == 'skipped' }}\n    exec: { command: [\"true\"] }\n",
        ));
        assert_eq!(f.len(), 1, "{f:?}");
        assert_eq!(f[0].task, "c");
        assert_eq!(f[0].kind, GateFindingKind::DeadTask);
    }

    #[test]
    fn reversed_operand_order_is_the_same_atom() {
        // 'skipped' == with.a_status — literal first, same verdict
        let f = gates(&wf(
            "  a:\n    exec: { command: [\"true\"] }\n  b:\n    with: { a_status: \"${{ tasks.a.status }}\" }\n    when: ${{ 'skipped' == with.a_status }}\n    exec: { command: [\"true\"] }\n",
        ));
        assert_eq!(f.len(), 1, "{f:?}");
        assert_eq!(f[0].kind, GateFindingKind::DeadTask);
    }

    #[test]
    fn when_false_makes_skipped_reachable_downstream() {
        // b is when:false (skipped by intent — S_SKIPPED reachable) —
        // c gated on b == 'skipped' is ALIVE: the never-pattern makes
        // skipped a real status downstream
        let f = gates(&wf(
            "  a:\n    exec: { command: [\"true\"] }\n  b:\n    after: { a: success }\n    when: false\n    exec: { command: [\"true\"] }\n  c:\n    with: { b_status: \"${{ tasks.b.status }}\" }\n    when: ${{ with.b_status == 'skipped' }}\n    exec: { command: [\"true\"] }\n",
        ));
        assert!(f.is_empty(), "{f:?}");
    }

    #[test]
    fn reversed_operand_bad_literal_is_flagged_too() {
        // 'failed' == with.a_status — literal first, vocabulary still checked
        let f = gates(&wf(
            "  a:\n    exec: { command: [\"true\"] }\n  b:\n    with: { a_status: \"${{ tasks.a.status }}\" }\n    when: ${{ 'failed' == with.a_status }}\n    exec: { command: [\"true\"] }\n",
        ));
        assert!(
            f.iter()
                .any(|g| g.kind == GateFindingKind::BadStatusLiteral),
            "{f:?}"
        );
    }

    #[test]
    fn the_ref_cap_boundary_still_enumerates_at_exactly_six() {
        // 6 distinct resolved refs = the cap boundary — MUST still
        // enumerate (a contradiction among them is provably dead); 7+
        // refs back off to satisfiable. The mutant `> 6` → `>= 6`/`== 6`
        // dies here. u1 is referenced twice through its ONE binding —
        // dedup is by resolved task, exactly as pre-W2.
        use std::fmt::Write as _;
        let mut tasks = String::new();
        for i in 1..=6 {
            let _ = write!(tasks, "  u{i}:\n    exec: {{ command: [\"true\"] }}\n");
        }
        tasks.push_str("  z:\n    with:\n");
        for i in 1..=6 {
            let _ = writeln!(tasks, "      u{i}_status: \"${{{{ tasks.u{i}.status }}}}\"");
        }
        tasks.push_str(
            "    when: ${{ with.u1_status == 'success' && with.u1_status == 'failure' && with.u2_status == 'success' && with.u3_status == 'success' && with.u4_status == 'success' && with.u5_status == 'success' && with.u6_status == 'success' }}\n    exec: { command: [\"true\"] }\n",
        );
        let f = gates(&wf(&tasks));
        assert_eq!(f.len(), 1, "{f:?}");
        assert_eq!(f[0].kind, GateFindingKind::DeadTask);
    }

    #[test]
    fn satisfiable_chains_keep_success_reachable() {
        // alive chain through BOTH gate forms: when:true and a sat expr —
        // the |= S_SUCCESS paths must really add SUCCESS (a &= mutant
        // kills the chain and the downstream gates go dead)
        let f = gates(&wf(
            "  a:\n    exec: { command: [\"true\"] }\n  b:\n    after: { a: success }\n    when: true\n    exec: { command: [\"true\"] }\n  c:\n    with: { b_status: \"${{ tasks.b.status }}\" }\n    when: ${{ with.b_status == 'success' }}\n    exec: { command: [\"true\"] }\n  d:\n    with: { c_status: \"${{ tasks.c.status }}\" }\n    when: ${{ with.c_status == 'success' }}\n    exec: { command: [\"true\"] }\n",
        ));
        assert!(f.is_empty(), "{f:?}");
    }

    #[test]
    fn vocabulary_is_pinned_to_the_spec() {
        // spec 03-dag.md §Task states — the four when:-observable
        // terminal statuses, verbatim
        assert_eq!(STATUS_VOCAB, ["success", "failure", "skipped", "cancelled"]);
    }

    #[test]
    fn bad_literals_dedup_repeated_members() {
        // Repeated identical out-of-vocab members collapse to ONE pair —
        // dedup is by (ref_task, literal), not by position.
        let expr =
            parse_gate("${{ tasks.a.status in ['nope', 'nope', 'nope'] }}").expect("gate parses");
        assert_eq!(collect_bad_literals(&expr, &StatusBindings::new()).len(), 1);
    }

    #[test]
    fn huge_in_list_of_distinct_literals_is_not_quadratic() {
        // DoS regression guard: an `in [...]` list literal is uncapped (each
        // element is depth-1, so MAX_DEPTH never fires) and feeds
        // collect_bad_literals. With the old `Vec::contains` dedup, 20k
        // distinct non-status literals were O(n²) — seconds of CPU on a
        // 2-task workflow, bypassing MAX_TASKS / MAX_DEPTH / MAX_GATE_REFS.
        // With set-based dedup it is O(n log n): this test COMPLETING fast
        // is the proof. All 20k distinct literals are still collected.
        let n = 20_000usize;
        let list = (0..n)
            .map(|i| format!("'x{i}'"))
            .collect::<Vec<_>>()
            .join(", ");
        let src = format!("${{{{ tasks.a.status in [{list}] }}}}");
        let expr = parse_gate(&src).expect("gate parses");
        assert_eq!(collect_bad_literals(&expr, &StatusBindings::new()).len(), n);
    }

    #[test]
    fn default_gate_with_deps_keeps_downstream_success_reachable() {
        // A task with incoming edges and no `when:` must keep SUCCESS
        // reachable when its gate is live. `b` here has a control edge
        // from `a` and no gate; `c` observes `b` and gates on success.
        // If the gate-live fold wrongly empties b's set (a `|=` →
        // `&=` mutant on the S_SUCCESS path, or an inverted edge-mask
        // test), `b` stays {cancelled} → `c`'s success gate goes DEAD.
        // Asserting `c` is alive pins the default-gate path through a
        // downstream status observation.
        let f = gates(&wf("  a:\n    exec: { command: [\"true\"] }\n  b:\n    \
             after: { a: success }\n    exec: { command: [\"true\"] }\n  c:\n    \
             with: { b_status: \"${{ tasks.b.status }}\" }\n    when: ${{ with.b_status == 'success' }}\n    \
             exec: { command: [\"true\"] }\n"));
        assert!(f.is_empty(), "{f:?}");
    }
}
