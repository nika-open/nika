// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The status observations a `when:` gate reads (spec 03 §after pairing): which expression is the
//! STATUS of a task, directly or through a `with:` binding that carries it. Substrate of the gate
//! reachability lane (`nika-check`'s `reach.rs`), beside the Kleene-3 and settled-state halves it
//! already shares from here.

use std::collections::BTreeMap;

use nika_schema::expression::{Expr, Literal, scan_templates};
use nika_schema::raw::RawTask;

/// The with-binding names that resolve to a producer's STATUS — a
/// binding whose value is exactly one `${{ tasks.<id>.status }}` island
/// (W2 · the when: surface reads `with.<name>`, the binding carries the
/// observation · spec 03 §after pairing).
pub type StatusBindings = BTreeMap<String, String>;

/// A status observation → the observed task id · either directly
/// (`tasks.<id>.status` — legal on `on_finally` surfaces) or through a
/// status-carrying `with:` binding (`with.<name>` · the W2 idiom).
#[must_use]
pub fn status_ref<'e>(e: &'e Expr, bindings: &'e StatusBindings) -> Option<&'e str> {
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

/// The with-bindings of a task that carry EXACTLY one bare
/// `${{ tasks.<id>.status }}` island — the W2 observation idiom the
/// gate analysis resolves through (`with.<name> == 'success'`).
#[must_use]
pub fn status_bindings(task: &RawTask) -> StatusBindings {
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
