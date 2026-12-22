// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A `when:` gate judged over the statuses its upstream tasks can settle: the exact
//! enumeration in Kleene-3, and the one world where every task that runs succeeds.
//!
//! Descended from `nika-check`'s `reach.rs` when a second reader needed the same judge (#2424:
//! whether a run reaches a child workflow only after something failed). The dead-gate lane keeps
//! its findings and its over-approximate pass; both read THIS judge, so a fallback written as a
//! `when:` on a status is read the way its deadness is.

use std::collections::{BTreeMap, BTreeSet};

use nika_schema::expression::{Expr, Literal, RelOp, scan_templates};
use nika_schema::raw::RawWorkflow;
use nika_schema::types::WhenGate;

use crate::edges::Edge;
use crate::gates::{K3, parse_gate};
use crate::settle::{
    S_ALL, S_CANCELLED, S_FAILURE, S_SKIPPED, S_SUCCESS, Settled, fold_settled_reading,
};

/// Gates referencing more distinct tasks than this are not enumerated
/// (4^6 = 4096 evaluations max per gate) — treated satisfiable, which
/// is the sound direction.
const MAX_GATE_REFS: usize = 6;

/// A gate whose `in [...]` list is longer than this is not enumerated. Each
/// of the up-to-`4^MAX_GATE_REFS` leaf evaluations re-scans the list, so a
/// huge list is O(4096 × len) per gate (a 3.6 MiB gate ≈ 0.9 s · Gate-11 F2).
/// A status list has ≤ 4 meaningful values, so a larger one is adversarial
/// padding — the gate widens to satisfiable∧falsifiable (the same sound
/// back-off as [`MAX_GATE_REFS`]).
const MAX_GATE_LIST_ITEMS: usize = 256;

/// The `when:`-observable terminal statuses (spec `03-dag.md` §Task
/// states — `pending`/`running` are non-terminal and never observable
/// by a gate, which evaluates once all deps are terminal).
pub const STATUS_VOCAB: [&str; 4] = ["success", "failure", "skipped", "cancelled"];

fn status_bit(lit: &str) -> Option<u8> {
    match lit {
        "success" => Some(S_SUCCESS),
        "failure" => Some(S_FAILURE),
        "skipped" => Some(S_SKIPPED),
        "cancelled" => Some(S_CANCELLED),
        _ => None,
    }
}

/// The with-binding names that resolve to a producer's STATUS — a
/// binding whose value is exactly one `${{ tasks.<id>.status }}` island
/// (W2 · the when: surface reads `with.<name>`, the binding carries the
/// observation · spec 03 §after pairing).
pub type StatusBindings = BTreeMap<String, String>;

/// A status observation → the observed task id · either directly
/// (`tasks.<id>.status` — legal on `on_finally` surfaces) or through a
/// status-carrying `with:` binding (`with.<name>` · the W2 idiom).
fn status_ref<'e>(e: &'e Expr, bindings: &'e StatusBindings) -> Option<&'e str> {
    match e {
        Expr::Member { base, field } if field == "status" => match base.as_ref() {
            Expr::Member { base, field } => match base.as_ref() {
                Expr::Ident(root) if root == "tasks" => Some(field),
                _ => None,
            },
            Expr::Index { base, index } => match (base.as_ref(), index.as_ref()) {
                (Expr::Ident(root), Expr::Lit(Literal::Str(id))) if root == "tasks" => Some(id),
                _ => None,
            },
            _ => None,
        },
        // `with.<name>` — resolves through the status-binding map.
        Expr::Member { base, field } => match base.as_ref() {
            Expr::Ident(root) if root == "with" => bindings.get(field).map(String::as_str),
            _ => None,
        },
        Expr::Index { base, index } => match (base.as_ref(), index.as_ref()) {
            (Expr::Ident(root), Expr::Lit(Literal::Str(name))) if root == "with" => {
                bindings.get(name).map(String::as_str)
            }
            _ => None,
        },
        _ => None,
    }
}

/// The either-order status atom: `<status-obs> <op> <other>` OR
/// `<other> <op> <status-obs>` — ONE destructure shared by the
/// evaluator and the literal collector.
fn status_atom<'e>(
    lhs: &'e Expr,
    rhs: &'e Expr,
    bindings: &'e StatusBindings,
) -> Option<(&'e str, &'e Expr)> {
    match (status_ref(lhs, bindings), status_ref(rhs, bindings)) {
        (Some(id), None) => Some((id, rhs)),
        (None, Some(id)) => Some((id, lhs)),
        _ => None,
    }
}

/// Evaluate a gate under one status assignment — Kleene-3, total.
/// `sigma` maps task ids to their assigned status bit.
fn eval_k3<'e>(e: &'e Expr, sigma: &BTreeMap<&str, u8>, b: &'e StatusBindings) -> K3 {
    match e {
        Expr::Lit(Literal::Bool(v)) => {
            if *v {
                K3::True
            } else {
                K3::False
            }
        }
        Expr::Not(inner) => eval_k3(inner, sigma, b).negate(),
        Expr::And(x, y) => eval_k3(x, sigma, b).and(eval_k3(y, sigma, b)),
        Expr::Or(x, y) => eval_k3(x, sigma, b).or(eval_k3(y, sigma, b)),
        Expr::Relation { op, lhs, rhs } => eval_relation(*op, lhs, rhs, sigma, b),
        // ternary/has/size/strings/members/… — beyond the status
        // fragment: Unknown (sound — never contributes to a dead-claim)
        _ => K3::Unknown,
    }
}

/// A relation — exact over status atoms, Unknown beyond them.
fn eval_relation<'e>(
    op: RelOp,
    lhs: &'e Expr,
    rhs: &'e Expr,
    sigma: &BTreeMap<&str, u8>,
    b: &'e StatusBindings,
) -> K3 {
    let Some((id, other)) = status_atom(lhs, rhs, b) else {
        return K3::Unknown;
    };
    let Some(&assigned) = sigma.get(id) else {
        return K3::Unknown;
    };
    match (op, other) {
        (RelOp::Eq | RelOp::Ne, Expr::Lit(Literal::Str(lit))) => {
            // an out-of-vocabulary literal NEVER equals a real status
            let holds = status_bit(lit).is_some_and(|bit| bit == assigned);
            let holds = if op == RelOp::Eq { holds } else { !holds };
            if holds { K3::True } else { K3::False }
        }
        (RelOp::In, Expr::List(items)) => {
            let holds = items.iter().any(|item| {
                matches!(item, Expr::Lit(Literal::Str(lit))
                    if status_bit(lit).is_some_and(|bit| bit == assigned))
            });
            if holds { K3::True } else { K3::False }
        }
        _ => K3::Unknown,
    }
}

/// Walk every sub-expression (the one recursion both collectors share).
fn walk<'e>(e: &'e Expr, visit: &mut dyn FnMut(&'e Expr)) {
    visit(e);
    match e {
        Expr::Not(a) | Expr::SizeCall(a) | Expr::HasCall(a) | Expr::SizeMethod(a) => {
            walk(a, visit);
        }
        Expr::And(a, b) | Expr::Or(a, b) => {
            walk(a, visit);
            walk(b, visit);
        }
        Expr::Relation { lhs, rhs, .. } => {
            walk(lhs, visit);
            walk(rhs, visit);
        }
        Expr::Ternary { cond, then, else_ } => {
            walk(cond, visit);
            walk(then, visit);
            walk(else_, visit);
        }
        Expr::StringMethod { base, arg, .. } => {
            walk(base, visit);
            walk(arg, visit);
        }
        Expr::Member { base, .. } => walk(base, visit),
        Expr::Index { base, index } => {
            walk(base, visit);
            walk(index, visit);
        }
        Expr::List(items) => {
            for item in items {
                walk(item, visit);
            }
        }
        Expr::Ident(_) | Expr::Lit(_) => {}
    }
}

/// Collect the distinct tasks referenced by status atoms.
#[must_use]
pub fn collect_status_refs<'e>(e: &'e Expr, b: &'e StatusBindings) -> Vec<&'e str> {
    let mut out = Vec::new();
    // Set-based dedup keeps this O(n log n): the `when:` gate is
    // attacker-authored and a linear `Vec::contains` scan per atom is
    // quadratic on a hostile expression (see `collect_bad_literals`).
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    walk(e, &mut |node| {
        if let Some(id) = status_ref(node, b)
            && seen.insert(id)
        {
            out.push(id);
        }
    });
    out
}

/// The longest `Expr::List` anywhere in the gate expression — one O(n) pass,
/// the back-off guard for [`judge_gate`] (see [`MAX_GATE_LIST_ITEMS`]).
fn max_list_len(e: &Expr) -> usize {
    let mut max = 0;
    walk(e, &mut |node| {
        if let Expr::List(items) = node {
            max = max.max(items.len());
        }
    });
    max
}

/// Collect out-of-vocabulary status literals (the `'failed'` class).
#[must_use]
pub fn collect_bad_literals(e: &Expr, b: &StatusBindings) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    // The `when:` gate is attacker-authored and an `in [...]` list literal
    // is uncapped (each element is depth-1, so MAX_DEPTH never fires). A
    // linear `Vec::contains` dedup made this O(n²) — a 40k-literal list of
    // distinct non-statuses burned ~3s of CPU on a 2-task workflow,
    // bypassing every cap (MAX_TASKS · MAX_DEPTH · MAX_GATE_REFS). The
    // `seen` set keeps dedup O(log n) per push → O(n log n) overall.
    let mut seen: BTreeSet<(String, String)> = BTreeSet::new();
    walk(e, &mut |node| {
        let Expr::Relation { op, lhs, rhs } = node else {
            return;
        };
        let Some((id, other)) = status_atom(lhs, rhs, b) else {
            return;
        };
        let mut push = |lit: &str| {
            let pair = (id.to_owned(), lit.to_owned());
            if seen.insert(pair.clone()) {
                out.push(pair);
            }
        };
        match (op, other) {
            (RelOp::Eq | RelOp::Ne, Expr::Lit(Literal::Str(lit))) => {
                if status_bit(lit).is_none() {
                    push(lit);
                }
            }
            (RelOp::In, Expr::List(items)) => {
                for item in items {
                    if let Expr::Lit(Literal::Str(lit)) = item
                        && status_bit(lit).is_none()
                    {
                        push(lit);
                    }
                }
            }
            _ => {}
        }
    });
    out
}

/// The per-gate verdict over the upstream possible-status sets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct GateVerdict {
    /// Some reachable assignment opens the gate, or may.
    pub satisfiable: bool,
    /// Some reachable assignment closes the gate, or may.
    pub falsifiable: bool,
}

/// Enumerate every assignment of the referenced tasks' possible sets.
#[must_use]
pub fn judge_gate<'e>(
    expr: &'e Expr,
    possible: &BTreeMap<&str, u8>,
    b: &'e StatusBindings,
) -> GateVerdict {
    // A pathologically large `in [...]` list is not enumerated: each leaf
    // would re-scan it (O(4096 × len)). Widen to satisfiable∧falsifiable —
    // the sound back-off (no dead/redundant claim on an un-enumerated gate).
    if max_list_len(expr) > MAX_GATE_LIST_ITEMS {
        return GateVerdict {
            satisfiable: true,
            falsifiable: true,
        };
    }
    let refs = collect_status_refs(expr, b);
    // unknown refs (not yet computed / not a dep) widen to the full set
    let domains: Vec<(&str, u8)> = refs
        .iter()
        .map(|id| (*id, possible.get(id).copied().unwrap_or(S_ALL)))
        .collect();
    if domains.len() > MAX_GATE_REFS {
        return GateVerdict {
            satisfiable: true,
            falsifiable: true,
        };
    }
    let mut verdict = GateVerdict {
        satisfiable: false,
        falsifiable: false,
    };
    let mut sigma: BTreeMap<&str, u8> = BTreeMap::new();
    enumerate(expr, &domains, 0, &mut sigma, &mut verdict, b);
    verdict
}

/// Depth-first product walk — stops once both flags are set.
fn enumerate<'d>(
    expr: &Expr,
    domains: &'d [(&'d str, u8)],
    depth: usize,
    sigma: &mut BTreeMap<&'d str, u8>,
    verdict: &mut GateVerdict,
    b: &'d StatusBindings,
) {
    if verdict.satisfiable && verdict.falsifiable {
        return;
    }
    let Some((id, set)) = domains.get(depth) else {
        match eval_k3(expr, sigma, b) {
            K3::True => verdict.satisfiable = true,
            K3::False => verdict.falsifiable = true,
            // Unknown — and any value `K3` may grow (it is `#[non_exhaustive]`
            // · FCI-002): could go either way at runtime — both, the one
            // reading that never declares a gate dead.
            _ => {
                verdict.satisfiable = true;
                verdict.falsifiable = true;
            }
        }
        return;
    };
    for bit in [S_SUCCESS, S_FAILURE, S_SKIPPED, S_CANCELLED] {
        if set & bit != 0 {
            sigma.insert(id, bit);
            enumerate(expr, domains, depth + 1, sigma, verdict, b);
        }
    }
    sigma.remove(id);
}

/// The with-bindings of a task that carry EXACTLY one bare
/// `${{ tasks.<id>.status }}` island — the W2 observation idiom the
/// gate analysis resolves through (`with.<name> == 'success'`).
#[must_use]
pub fn status_bindings(task: &nika_schema::raw::RawTask) -> StatusBindings {
    let mut out = StatusBindings::new();
    for (key, value) in &task.with {
        let serde_json::Value::String(s) = &value.value else {
            continue;
        };
        let t = s.trim();
        if !(t.starts_with("${{") && t.ends_with("}}")) {
            continue;
        }
        let Ok(islands) = scan_templates(t) else {
            continue;
        };
        let [island] = islands.as_slice() else {
            continue;
        };
        // the DIRECT form only — the binding IS the observation
        let Expr::Member { base, field } = &island.expr else {
            continue;
        };
        if field != "status" {
            continue;
        }
        let target = match base.as_ref() {
            Expr::Member { base, field } => match base.as_ref() {
                Expr::Ident(root) if root == "tasks" => Some(field.clone()),
                _ => None,
            },
            Expr::Index { base, index } => match (base.as_ref(), index.as_ref()) {
                (Expr::Ident(root), Expr::Lit(Literal::Str(id))) if root == "tasks" => {
                    Some(id.clone())
                }
                _ => None,
            },
            _ => None,
        };
        if let Some(target) = target {
            out.insert(key.value.clone(), target);
        }
    }
    out
}

/// What each task settles in the run where every task that runs succeeds (#2424): GATE-v2
/// admission over that one world, then each `when:` judged on the statuses the world gives. A
/// task that cannot settle `success` there runs only after something did not succeed: a fallback,
/// whether its edge says so (`tasks.<id>.error`, `after: failure`) or its `when:` does
/// (`with.s == 'failure'`).
///
/// `decided(n)` is what the caller already knows of the gate of `n` (an input's value); a gate
/// nobody can decide may go either way, so the task keeps `success`: on a doubt it is read as
/// reached, never as a fallback. A `for_each` may go over nothing, which settles `skipped`.
#[must_use]
pub fn success_world(
    wf: &RawWorkflow,
    edges: &[Edge],
    topo_waves: &[Vec<usize>],
    decided: &dyn Fn(usize) -> Option<bool>,
) -> Settled {
    fold_settled_reading(wf.tasks.len(), edges, topo_waves, None, |n, so_far| {
        let Some(task) = wf.tasks.get(n).map(|task| &task.value) else {
            return S_ALL;
        };
        let may_be_empty = if task.for_each.is_some() {
            S_SKIPPED
        } else {
            0
        };
        let runs = S_SUCCESS | may_be_empty;
        match (decided(n), task.when.as_ref().map(|w| &w.value)) {
            (Some(false), _) | (None, Some(WhenGate::Literal(false))) => S_SKIPPED,
            (Some(true), _) | (None, None | Some(WhenGate::Literal(true))) => runs,
            (None, Some(WhenGate::Expr(src))) => {
                let Some(expr) = parse_gate(src) else {
                    return runs | S_SKIPPED;
                };
                let possible: BTreeMap<&str, u8> = (wf.tasks.iter().enumerate())
                    .map(|(i, t)| (t.value.id.value.as_str(), so_far.of(i)))
                    .collect();
                let verdict = judge_gate(&expr, &possible, &status_bindings(task));
                match (verdict.satisfiable, verdict.falsifiable) {
                    (true, false) => runs,
                    (false, true) => S_SKIPPED,
                    _ => runs | S_SKIPPED,
                }
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use nika_schema::{FileId, ParseMode, parse};

    /// Whether each task can succeed in the all-success world.
    fn reached(tasks: &str) -> BTreeMap<String, bool> {
        let wf = parse(
            &format!(
                "nika: w\ninputs:\n  pick: {{ type: string, required: true }}\ntasks:\n{tasks}"
            ),
            FileId::new(0),
            ParseMode::Strict,
        )
        .expect("fixture parses");
        let analyzed = crate::analyze(&wf).expect("fixture analyzes");
        let world = success_world(&wf, &analyzed.edges, &analyzed.topo_waves, &|_| None);
        (wf.tasks.iter().enumerate())
            .map(|(n, t)| (t.value.id.value.clone(), world.of(n) & S_SUCCESS != 0))
            .collect()
    }

    const STEP: &str = "    exec: { command: [\"true\"] }\n";

    /// Every way to write a fallback on a status reads as one, through the binding the engine
    /// resolves, and so does what hangs below it.
    #[test]
    fn a_when_on_a_failed_status_is_not_reached_when_everything_succeeds() {
        for gate in [
            "with.s == 'failure'",
            "'failure' == with.s",
            "with.s != 'success'",
            "with.s in ['failure', 'cancelled']",
            "!(with.s == 'success')",
            "with.s == 'failure' && inputs.pick == 'b'",
        ] {
            let got = reached(&format!(
                "  a:\n{STEP}  b:\n    with: {{ s: \"${{{{ tasks.a.status }}}}\" }}\n    when: ${{{{ {gate} }}}}\n{STEP}  c:\n    after: {{ b: success }}\n{STEP}"
            ));
            assert!(got["a"] && !got["b"] && !got["c"], "{gate}: {got:?}");
        }
    }

    /// A gate the world cannot decide, or one it opens, keeps the task on the main path.
    #[test]
    fn a_gate_nobody_can_decide_keeps_the_task_on_the_main_path() {
        for gate in [
            "inputs.pick == 'b'",
            "with.s == 'success'",
            "with.s == 'failure' || inputs.pick == 'b'",
            "with.o == 'failure'",
        ] {
            let got = reached(&format!(
                "  a:\n{STEP}  b:\n    with: {{ s: \"${{{{ tasks.a.status }}}}\", o: \"${{{{ tasks.a.output }}}}\" }}\n    when: ${{{{ {gate} }}}}\n{STEP}"
            ));
            assert!(got["b"], "{gate}: {got:?}");
        }
        // Skipped without any failure: `a` may be gated off, so `b` is no fallback.
        let got = reached(&format!(
            "  a:\n    when: ${{{{ inputs.pick == 'a' }}}}\n{STEP}  b:\n    with: {{ s: \"${{{{ tasks.a.status }}}}\" }}\n    when: ${{{{ with.s == 'skipped' }}}}\n{STEP}"
        ));
        assert!(got["b"], "{got:?}");
    }

    #[test]
    fn k3_truth_tables_are_kleene() {
        use K3::{False as F, True as T, Unknown as U};
        // and — strong Kleene
        let and_table = [
            (T, T, T),
            (T, F, F),
            (F, T, F),
            (F, F, F),
            (T, U, U),
            (U, T, U),
            (F, U, F),
            (U, F, F),
            (U, U, U),
        ];
        for (a, b, want) in and_table {
            assert_eq!(a.and(b), want, "{a:?} AND {b:?}");
        }
        // or — the dual
        let or_table = [
            (T, T, T),
            (T, F, T),
            (F, T, T),
            (F, F, F),
            (T, U, T),
            (U, T, T),
            (F, U, U),
            (U, F, U),
            (U, U, U),
        ];
        for (a, b, want) in or_table {
            assert_eq!(a.or(b), want, "{a:?} OR {b:?}");
        }
        assert_eq!(T.negate(), F);
        assert_eq!(F.negate(), T);
        assert_eq!(U.negate(), U);
    }

    #[test]
    fn status_ref_requires_the_tasks_root_exactly() {
        // direct AST: vars.a.status / item.a.status are NOT status atoms
        let none = StatusBindings::new();
        let mk = |root: &str| Expr::Member {
            base: Box::new(Expr::Member {
                base: Box::new(Expr::Ident(root.to_owned())),
                field: "a".to_owned(),
            }),
            field: "status".to_owned(),
        };
        assert_eq!(status_ref(&mk("tasks"), &none), Some("a"));
        assert_eq!(status_ref(&mk("vars"), &none), None);
        assert_eq!(status_ref(&mk("item"), &none), None);
        // index form: tasks['a'].status vs vars['a'].status
        let mk_idx = |root: &str| Expr::Member {
            base: Box::new(Expr::Index {
                base: Box::new(Expr::Ident(root.to_owned())),
                index: Box::new(Expr::Lit(Literal::Str("a".to_owned()))),
            }),
            field: "status".to_owned(),
        };
        assert_eq!(status_ref(&mk_idx("tasks"), &none), Some("a"));
        assert_eq!(status_ref(&mk_idx("vars"), &none), None);
    }

    #[test]
    fn status_ref_resolves_with_bindings() {
        // W2: `with.st` IS a status atom when the binding `st` carries
        // exactly one bare `${{ tasks.a.status }}` island — member and
        // index forms resolve through the same map; an unknown binding
        // (or an empty map) resolves nothing.
        let mut b = StatusBindings::new();
        b.insert("st".to_owned(), "a".to_owned());
        let member = Expr::Member {
            base: Box::new(Expr::Ident("with".to_owned())),
            field: "st".to_owned(),
        };
        assert_eq!(status_ref(&member, &b), Some("a"));
        let index = Expr::Index {
            base: Box::new(Expr::Ident("with".to_owned())),
            index: Box::new(Expr::Lit(Literal::Str("st".to_owned()))),
        };
        assert_eq!(status_ref(&index, &b), Some("a"));
        let unknown = Expr::Member {
            base: Box::new(Expr::Ident("with".to_owned())),
            field: "other".to_owned(),
        };
        assert_eq!(status_ref(&unknown, &b), None);
        assert_eq!(status_ref(&member, &StatusBindings::new()), None);
    }

    #[test]
    fn eval_k3_handles_the_boolean_arms_exactly() {
        let sigma: BTreeMap<&str, u8> = BTreeMap::new();
        let none = StatusBindings::new();
        let t = Expr::Lit(Literal::Bool(true));
        let f = Expr::Lit(Literal::Bool(false));
        // Lit(Bool) is exact — not Unknown
        assert_eq!(eval_k3(&t, &sigma, &none), K3::True);
        assert_eq!(eval_k3(&f, &sigma, &none), K3::False);
        // Not / Or are exact over exact operands
        assert_eq!(
            eval_k3(&Expr::Not(Box::new(f.clone())), &sigma, &none),
            K3::True
        );
        assert_eq!(
            eval_k3(
                &Expr::Or(Box::new(f.clone()), Box::new(t.clone())),
                &sigma,
                &none
            ),
            K3::True
        );
        assert_eq!(
            eval_k3(&Expr::And(Box::new(t), Box::new(f)), &sigma, &none),
            K3::False
        );
    }
}
