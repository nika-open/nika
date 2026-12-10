// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Reference extraction + boolean-shape classification.
//!
//! `expr_refs` walks an expression and classifies every ROOT identifier
//! against the 5 namespaces + 2 loop-locals (spec `04-variables.md`
//! §Resolution order) — the analyzer's input for `NIKA-VAR-001`
//! (unresolved refs) and `NIKA-VAR-021` (`tasks.*` confined to the
//! boundary — `with:` bindings ARE the edges since W2 « the flow »).
//!
//! `is_boolean_shaped` is the static `when:` gate (spec `03-dag.md`
//! §when · « an engine MAY additionally reject statically-non-boolean-
//! shaped roots » · we DO · the spec NIKA-VAR-005 class).

use super::ast::{Expr, Literal, NamespaceRef};

/// Collect + classify every root reference in an expression.
///
/// Roots are returned in source order, including roots inside list
/// elements, `size()` arguments, index expressions and parentheses.
#[must_use]
pub fn expr_refs(expr: &Expr) -> Vec<NamespaceRef> {
    let mut out = Vec::new();
    walk_chains(expr, &mut |root, path| out.push(classify_root(root, path)));
    out
}

/// Every `tasks.<id>.output.<path…>` access chain with its FULL path
/// after `output` — the dataflow schema-typing surface (ADR-092 #4).
/// A bare `tasks.x.output` (no deeper path) yields an empty path; a
/// `status`/`error` field access yields nothing (not the output).
/// Numeric/dynamic index hops (`output[0]`) are not path segments —
/// the schema resolver descends `items` for them.
#[must_use]
pub fn task_output_paths(expr: &Expr) -> Vec<(String, Vec<String>)> {
    let mut out = Vec::new();
    walk_chains(expr, &mut |root, path| {
        if root == "tasks"
            && path.len() >= 2
            && path[1] == "output"
            && let Some(id) = path.first()
        {
            out.push((id.clone(), path[2..].to_vec()));
        }
    });
    out
}

/// Every `tasks.<id>.error.<path…>` access chain with its full path after `error`: a bare
/// `tasks.x.error` yields an empty path, `tasks.x.error.code` yields `["code"]`. A closed
/// workflow (spec 10 §The state folder) reads no task's error but its `.error.code`, so a path
/// other than exactly `["code"]` is a read of more. An index hop that is not a name is not a
/// segment, so `tasks.x.error[0]` yields an empty path.
#[must_use]
pub fn task_error_paths(expr: &Expr) -> Vec<(String, Vec<String>)> {
    let mut out = Vec::new();
    walk_chains(expr, &mut |root, path| {
        if root == "tasks"
            && path.len() >= 2
            && path[1] == "error"
            && let Some(id) = path.first()
        {
            out.push((id.clone(), path[2..].to_vec()));
        }
    });
    out
}

/// A read of a task's record whose shape does not prove it reads nothing but the task's
/// `.error.code`, `.output…` or `.status`: at run it may return the task's error whole. A closed
/// workflow (spec 10 §The state folder) reads no task's error but its `.error.code`, and a read
/// of unknown shape counts as such a read. A spelled `tasks.<id>.error…` path is not one of
/// these: [`task_error_paths`] lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OpaqueTaskRead {
    /// A bare `tasks.<id>`: the whole record, its error included.
    Record(String),
    /// The `tasks` namespace read whole, or a task chosen by an index that is not a literal
    /// name: `tasks`, `tasks[k]`.
    AnyTask,
    /// A field of `tasks.<id>` chosen by an index that is not a literal name: `tasks.x[k]`,
    /// `tasks.x[0]`, `tasks.x.error[k]`.
    ComputedField(String),
    /// A `group.<name>` read other than one member's `.status`, `.output…` or `.error.code`
    /// (`group.g[i].status`): a group folds each member's status, output and error. `None` when
    /// no literal name names the group.
    Group(Option<String>),
    /// A member or an index on a value that is not a plain name chain (a conditional, a list, a
    /// computed value) and holds a `tasks` or `group` read: `(c ? tasks.a : tasks.b).error`.
    ComputedBase,
}

/// Every read of a task's record the expression makes whose shape does not prove it reads
/// nothing but `.error.code`, `.output…` or `.status` ([`OpaqueTaskRead`]), in source order:
/// any `group.*` read but one member's narrow field, a bare `tasks.<id>`, the `tasks` namespace
/// whole, an index that is not a literal name where a `tasks` chain needs a name, and a member
/// or index on a computed value that holds a `tasks` or `group` read.
#[must_use]
pub fn opaque_task_reads(expr: &Expr) -> Vec<OpaqueTaskRead> {
    let mut out = Vec::new();
    opaque_walk(expr, &mut out);
    out
}

/// One hop of an access chain, as [`opaque_task_reads`] judges it: a literal name (`.x`,
/// `['x']`), or an index that is not one (`[0]`, `[k]`).
enum Hop<'a> {
    Name(&'a str),
    Index,
}

/// [`walk_chains`]'s recursion, keeping what it drops: the kind of each index hop, and the hops
/// on a base that is not a plain name chain.
fn opaque_walk(expr: &Expr, out: &mut Vec<OpaqueTaskRead>) {
    match expr {
        Expr::Or(lhs, rhs) | Expr::And(lhs, rhs) | Expr::Relation { lhs, rhs, .. } => {
            opaque_walk(lhs, out);
            opaque_walk(rhs, out);
        }
        Expr::Not(inner)
        | Expr::SizeCall(inner)
        | Expr::SizeMethod(inner)
        | Expr::HasCall(inner) => opaque_walk(inner, out),
        Expr::Ternary { cond, then, else_ } => {
            opaque_walk(cond, out);
            opaque_walk(then, out);
            opaque_walk(else_, out);
        }
        Expr::StringMethod { base, arg, .. } => {
            opaque_walk(base, out);
            opaque_walk(arg, out);
        }
        Expr::Member { .. } | Expr::Index { .. } | Expr::Ident(_) => opaque_chain(expr, out),
        Expr::List(items) => {
            for item in items {
                opaque_walk(item, out);
            }
        }
        Expr::Lit(_) => {}
    }
}

/// Judge one member/index chain: rooted at `tasks` or `group`, by its hops; rooted at a value
/// that is not a name, by whether that value holds a `tasks` or `group` read. Every index that
/// is not a literal string is walked as an expression of its own.
fn opaque_chain(expr: &Expr, out: &mut Vec<OpaqueTaskRead>) {
    let mut hops: Vec<Hop<'_>> = Vec::new();
    let mut current = expr;
    loop {
        match current {
            Expr::Member { base, field } => {
                hops.push(Hop::Name(field));
                current = base;
            }
            Expr::Index { base, index } => {
                if let Expr::Lit(Literal::Str(key)) = index.as_ref() {
                    hops.push(Hop::Name(key));
                } else {
                    hops.push(Hop::Index);
                    opaque_walk(index, out);
                }
                current = base;
            }
            Expr::Ident(root) => {
                hops.reverse();
                out.extend(match root.as_str() {
                    "tasks" => opaque_tasks_chain(&hops),
                    "group" => opaque_group_chain(&hops),
                    _ => None,
                });
                return;
            }
            other => {
                if !hops.is_empty() && holds_task_read(other) {
                    out.push(OpaqueTaskRead::ComputedBase);
                }
                opaque_walk(other, out);
                return;
            }
        }
    }
}

/// A `tasks` chain whose shape does not prove a narrow read. A literal field other than
/// `error` reads no error (`output…`, `status`, a binding, a timestamp); a spelled `error` path
/// is [`task_error_paths`]'s to judge.
fn opaque_tasks_chain(hops: &[Hop<'_>]) -> Option<OpaqueTaskRead> {
    let id = match hops.first() {
        Some(Hop::Name(id)) => (*id).to_owned(),
        Some(Hop::Index) | None => return Some(OpaqueTaskRead::AnyTask),
    };
    match (hops.get(1), hops.get(2)) {
        (None, _) => Some(OpaqueTaskRead::Record(id)),
        (Some(Hop::Index), _) | (Some(Hop::Name("error")), Some(Hop::Index)) => {
            Some(OpaqueTaskRead::ComputedField(id))
        }
        (Some(Hop::Name(_)), _) => None,
    }
}

/// A `group` chain that is not one member's narrow field: `group.<name>[i].status`,
/// `group.<name>[i].output…` or `group.<name>[i].error.code…`, `i` any index.
fn opaque_group_chain(hops: &[Hop<'_>]) -> Option<OpaqueTaskRead> {
    let name = match hops.first() {
        Some(Hop::Name(name)) => Some((*name).to_owned()),
        Some(Hop::Index) | None => None,
    };
    let narrow = name.is_some()
        && matches!(hops.get(1), Some(Hop::Index))
        && matches!(
            hops.get(2..),
            Some(
                [Hop::Name("status" | "output"), ..] | [Hop::Name("error"), Hop::Name("code"), ..]
            )
        );
    (!narrow).then_some(OpaqueTaskRead::Group(name))
}

/// Whether the expression holds a chain rooted at `tasks` or `group`.
fn holds_task_read(expr: &Expr) -> bool {
    let mut holds = false;
    walk_chains(expr, &mut |root, _| {
        holds |= root == "tasks" || root == "group";
    });
    holds
}

/// Every task referenced as a BARE envelope — `tasks.<id>` with no
/// field hop at all. The envelope (status · timestamps · output) is
/// legitimate plumbing in gates; bound into `outputs:` it is the
/// golden-drift trap the `envelope-output` hint teaches.
#[must_use]
pub fn bare_task_refs(expr: &Expr) -> Vec<String> {
    let mut out = Vec::new();
    walk_chains(expr, &mut |root, path| {
        if root == "tasks"
            && let [id] = path
        {
            out.push(id.clone());
        }
    });
    out
}

/// Every `with.<alias>.<path…>` access chain with its FULL path after
/// the alias — the aliased twin of [`task_output_paths`]: a `with:`
/// binding can hold a task's whole output, so a deep read THROUGH the
/// alias is the same dataflow hop as the direct deep reference (F3's
/// own repro binds `with.bill` then reads `with.bill.total_usd`).
#[must_use]
pub fn with_alias_paths(expr: &Expr) -> Vec<(String, Vec<String>)> {
    let mut out = Vec::new();
    walk_chains(expr, &mut |root, path| {
        if root == "with"
            && path.len() >= 2
            && let Some(alias) = path.first()
        {
            out.push((alias.clone(), path[1..].to_vec()));
        }
    });
    out
}

/// Whether the expression ROOT is boolean-shaped (spec `03-dag.md`
/// §when valid/invalid lists) · `||` · `&&` · `!` · any relation · or a
/// bool literal. A bare path / non-bool literal root is NOT.
#[must_use]
pub fn is_boolean_shaped(expr: &Expr) -> bool {
    matches!(
        expr,
        Expr::Or(_, _)
            | Expr::And(_, _)
            | Expr::Not(_)
            | Expr::Relation { .. }
            | Expr::Lit(Literal::Bool(_))
            // a ternary selecting values is accepted as a when:-shape ·
            // a non-boolean RESULT is a runtime error (NIKA-VAR-006)
            | Expr::Ternary { .. }
            // the presence macro + string predicates are boolean-valued
            | Expr::HasCall(_)
            | Expr::StringMethod { .. }
    )
}

/// Recursive walk · invoke `on_chain(root, path)` for every member/index
/// chain rooted at an identifier — the ONE chain-flattening core every
/// extractor ([`expr_refs`] · [`task_output_paths`]) shares, so they
/// cannot drift on the subtle rules (string-literal indices are path
/// segments per CEL · dynamic indices recurse as independent expressions).
fn walk_chains(expr: &Expr, on_chain: &mut dyn FnMut(&str, &[String])) {
    match expr {
        Expr::Or(lhs, rhs) | Expr::And(lhs, rhs) | Expr::Relation { lhs, rhs, .. } => {
            walk_chains(lhs, on_chain);
            walk_chains(rhs, on_chain);
        }
        Expr::Not(inner)
        | Expr::SizeCall(inner)
        | Expr::SizeMethod(inner)
        | Expr::HasCall(inner) => {
            walk_chains(inner, on_chain);
        }
        Expr::Ternary { cond, then, else_ } => {
            walk_chains(cond, on_chain);
            walk_chains(then, on_chain);
            walk_chains(else_, on_chain);
        }
        Expr::StringMethod { base, arg, .. } => {
            walk_chains(base, on_chain);
            walk_chains(arg, on_chain);
        }
        Expr::Member { .. } | Expr::Index { .. } | Expr::Ident(_) => {
            flatten_chain(expr, on_chain);
        }
        Expr::List(items) => {
            for item in items {
                walk_chains(item, on_chain);
            }
        }
        Expr::Lit(_) => {}
    }
}

/// Flatten a member/index access chain rooted at an identifier.
///
/// `tasks.build.status` → root `tasks` + path `[build, status]`. Index
/// segments with a STRING literal count as path segments
/// (`tasks['build'].status` ≡ `tasks.build.status` per CEL); dynamic
/// indices recurse as independent expressions.
fn flatten_chain(expr: &Expr, on_chain: &mut dyn FnMut(&str, &[String])) {
    let mut path: Vec<String> = Vec::new();
    let mut current = expr;
    loop {
        match current {
            Expr::Member { base, field } => {
                path.push(field.clone());
                current = base;
            }
            Expr::Index { base, index } => {
                if let Expr::Lit(Literal::Str(key)) = index.as_ref() {
                    path.push(key.clone());
                } else {
                    // Dynamic / numeric index · not a path segment ·
                    // its own roots still count.
                    walk_chains(index, on_chain);
                }
                current = base;
            }
            Expr::Ident(root) => {
                path.reverse();
                on_chain(root, &path);
                return;
            }
            // A chain rooted at a non-identifier (a list · a size()
            // call · a parenthesized relation) — no root to classify ·
            // recurse for inner roots.
            other => {
                walk_chains(other, on_chain);
                return;
            }
        }
    }
}

/// Map a root identifier + access path to a [`NamespaceRef`].
fn classify_root(root: &str, path: &[String]) -> NamespaceRef {
    let first = path.first().cloned();
    match root {
        "vars" => NamespaceRef::Vars(first.unwrap_or_default()),
        "inputs" => NamespaceRef::Inputs(first.unwrap_or_default()),
        "const" => NamespaceRef::Const(first.unwrap_or_default()),
        "with" => NamespaceRef::With(first.unwrap_or_default()),
        "env" => NamespaceRef::Env(first.unwrap_or_default()),
        "secrets" => NamespaceRef::Secrets(first.unwrap_or_default()),
        "tasks" => NamespaceRef::Tasks {
            id: first.unwrap_or_default(),
            field: path.get(1).cloned(),
        },
        "group" => NamespaceRef::Group(first.unwrap_or_default()),
        "run" => NamespaceRef::Run(first.unwrap_or_default()),
        "item" => NamespaceRef::Item,
        "index" => NamespaceRef::Index,
        other => NamespaceRef::Unknown(other.to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::expression::parser::parse_expression;

    fn refs(src: &str) -> Vec<NamespaceRef> {
        expr_refs(&parse_expression(src).expect("parse"))
    }

    #[test]
    fn classify_the_facts_of_the_run() {
        assert_eq!(
            refs("run.scheduled_for"),
            vec![NamespaceRef::Run("scheduled_for".into())]
        );
        assert_eq!(
            refs("run.missed.count"),
            vec![NamespaceRef::Run("missed".into())]
        );
        assert_eq!(
            refs("run.missed == null"),
            vec![NamespaceRef::Run("missed".into())]
        );
        assert_eq!(
            refs("run.started"),
            vec![NamespaceRef::Run("started".into())]
        );
    }

    #[test]
    fn classify_the_five_namespaces() {
        assert_eq!(refs("vars.topic"), vec![NamespaceRef::Vars("topic".into())]);
        assert_eq!(
            refs("with.content"),
            vec![NamespaceRef::With("content".into())]
        );
        assert_eq!(refs("env.HOME"), vec![NamespaceRef::Env("HOME".into())]);
        assert_eq!(
            refs("secrets.api_key"),
            vec![NamespaceRef::Secrets("api_key".into())]
        );
        assert_eq!(
            refs("tasks.build.status"),
            vec![NamespaceRef::Tasks {
                id: "build".into(),
                field: Some("status".into()),
            }]
        );
    }

    #[test]
    fn bare_task_refs_finds_envelopes_only() {
        let bare = |src: &str| bare_task_refs(&parse_expression(src).expect("parse"));
        assert_eq!(bare("tasks.brief"), vec!["brief".to_owned()]);
        // Any field hop — output, status, deep — is NOT a bare envelope.
        assert!(bare("tasks.brief.output").is_empty());
        assert!(bare("tasks.brief.status").is_empty());
        assert!(bare("tasks.brief.output.title").is_empty());
        // Other namespaces never match.
        assert!(bare("vars.brief").is_empty());
    }

    fn out_paths(src: &str) -> Vec<(String, Vec<String>)> {
        task_output_paths(&parse_expression(src).expect("parse"))
    }

    fn error_paths(src: &str) -> Vec<(String, Vec<String>)> {
        task_error_paths(&parse_expression(src).expect("parse"))
    }

    #[test]
    fn task_error_paths_carry_every_segment_after_error() {
        assert_eq!(error_paths("tasks.a.error.code"), vec![hop("a", &["code"])]);
        assert_eq!(
            error_paths("tasks.a.error.message"),
            vec![hop("a", &["message"])]
        );
        assert_eq!(error_paths("tasks.a.error"), vec![hop("a", &[])]);
        assert_eq!(
            error_paths("tasks['a'].error['message']"),
            vec![hop("a", &["message"])]
        );
        assert_eq!(error_paths("tasks.a.error[0]"), vec![hop("a", &[])]);
        assert_eq!(
            error_paths("tasks.a.error.code == 'X' && tasks.b.error.details.y"),
            vec![hop("a", &["code"]), hop("b", &["details", "y"])]
        );
    }

    #[test]
    fn task_error_paths_ignore_every_other_shape() {
        assert!(error_paths("tasks.a.output.error").is_empty());
        assert!(error_paths("tasks.a.status").is_empty());
        assert!(error_paths("tasks.a").is_empty());
        assert!(error_paths("with.a.error.message").is_empty());
        assert!(error_paths("42 > 0").is_empty());
    }

    fn opaque(src: &str) -> Vec<OpaqueTaskRead> {
        opaque_task_reads(&parse_expression(src).expect("parse"))
    }

    #[test]
    fn a_bare_task_and_the_whole_namespace_are_opaque() {
        assert_eq!(
            opaque("tasks.page"),
            vec![OpaqueTaskRead::Record("page".into())]
        );
        assert_eq!(
            opaque("tasks['page']"),
            vec![OpaqueTaskRead::Record("page".into())]
        );
        assert_eq!(
            opaque("size(tasks.page) > 0"),
            vec![OpaqueTaskRead::Record("page".into())]
        );
        assert_eq!(opaque("tasks"), vec![OpaqueTaskRead::AnyTask]);
        assert_eq!(
            opaque("tasks[const.k].status"),
            vec![OpaqueTaskRead::AnyTask]
        );
        assert_eq!(opaque("tasks[0]"), vec![OpaqueTaskRead::AnyTask]);
    }

    #[test]
    fn an_index_that_is_not_a_name_where_a_task_chain_needs_one_is_opaque() {
        for src in [
            "tasks.page[const.f]",
            "tasks.page[0]",
            "tasks.page[true ? 'error' : 'output'].message",
            "tasks.page.error[const.f]",
            "tasks.page.error[const.f].code",
        ] {
            assert_eq!(
                opaque(src),
                vec![OpaqueTaskRead::ComputedField("page".into())],
                "{src}"
            );
        }
    }

    #[test]
    fn a_member_of_a_computed_value_that_holds_a_task_read_is_opaque() {
        assert_eq!(
            opaque("(true ? tasks.page : tasks.page).error.message"),
            vec![
                OpaqueTaskRead::ComputedBase,
                OpaqueTaskRead::Record("page".into()),
                OpaqueTaskRead::Record("page".into()),
            ]
        );
        assert_eq!(
            opaque("(true ? tasks.a.output : tasks.b.output).x"),
            vec![OpaqueTaskRead::ComputedBase]
        );
        assert_eq!(
            opaque("[tasks.a.status][0]"),
            vec![OpaqueTaskRead::ComputedBase]
        );
        // A computed value that holds no task or group read reads no record.
        assert!(opaque("[const.a, const.b][index]").is_empty());
        assert!(opaque("(true ? const.a : const.b).x").is_empty());
    }

    #[test]
    fn every_group_read_but_one_members_narrow_field_is_opaque() {
        for src in [
            "group.pings",
            "group['pings']",
            "size(group.pings)",
            "group.pings[0]",
            "group.pings[0].error",
            "group.pings[0].error.message",
            "group.pings[0].id",
            "group.pings.status",
        ] {
            assert_eq!(
                opaque(src),
                vec![OpaqueTaskRead::Group(Some("pings".into()))],
                "{src}"
            );
        }
        assert_eq!(opaque("group"), vec![OpaqueTaskRead::Group(None)]);
        assert_eq!(
            opaque("group[const.g][0].status"),
            vec![OpaqueTaskRead::Group(None)]
        );
        for src in [
            "group.pings[0].status",
            "group.pings[index].output.x",
            "group.pings[0].error.code",
            "group['pings'][0]['error']['code']",
        ] {
            assert!(opaque(src).is_empty(), "{src}");
        }
    }

    #[test]
    fn a_narrow_or_spelled_read_is_not_opaque() {
        for src in [
            "tasks.page.output",
            "tasks.page.output[const.k]",
            "tasks.page.output[0].x",
            "tasks.page.status",
            "tasks.page.started_at",
            "tasks.page.title",
            "tasks.page.error.code",
            "tasks.page.error['code']",
            // A spelled error path is `task_error_paths`'s to judge.
            "tasks.page.error",
            "tasks.page.error.message",
            "with.page.error.message",
            "size(with.changes) > 0",
            "'literal'",
        ] {
            assert!(opaque(src).is_empty(), "{src}: {:?}", opaque(src));
        }
    }

    fn alias_paths(src: &str) -> Vec<(String, Vec<String>)> {
        with_alias_paths(&parse_expression(src).expect("parse"))
    }

    fn hop(id: &str, path: &[&str]) -> (String, Vec<String>) {
        (
            id.to_owned(),
            path.iter().map(|s| (*s).to_owned()).collect(),
        )
    }

    #[test]
    fn task_output_paths_carry_every_segment_after_output() {
        assert_eq!(
            out_paths("tasks.bill.output.total_usd"),
            vec![hop("bill", &["total_usd"])]
        );
        assert_eq!(
            out_paths("tasks.a.output.x.y.z"),
            vec![hop("a", &["x", "y", "z"])]
        );
        assert_eq!(out_paths("tasks.a.output"), vec![hop("a", &[])]);
        assert_eq!(out_paths("tasks['a'].output['k']"), vec![hop("a", &["k"])]);
        assert_eq!(out_paths("tasks.a.output[0]"), vec![hop("a", &[])]);
    }

    #[test]
    fn task_output_paths_ignore_every_other_shape() {
        assert!(out_paths("tasks.a.status").is_empty());
        assert!(out_paths("tasks.a.error.code").is_empty());
        assert!(out_paths("tasks.a").is_empty());
        assert!(out_paths("with.a.output.title").is_empty());
        assert!(out_paths("inputs.a.output.title").is_empty());
        assert!(out_paths("42 > 0").is_empty());
    }

    #[test]
    fn task_output_paths_find_every_chain_in_source_order() {
        assert_eq!(
            out_paths("tasks.a.output.x == tasks.b.output.y.z"),
            vec![hop("a", &["x"]), hop("b", &["y", "z"])]
        );
        assert_eq!(
            out_paths("size(tasks.a.output.items) > 0"),
            vec![hop("a", &["items"])]
        );
        assert_eq!(
            out_paths("[tasks.a.output.x, tasks.b.output]"),
            vec![hop("a", &["x"]), hop("b", &[])]
        );
    }

    #[test]
    fn with_alias_paths_carry_every_segment_after_the_alias() {
        assert_eq!(
            alias_paths("with.bill.total_usd"),
            vec![hop("bill", &["total_usd"])]
        );
        assert_eq!(
            alias_paths("with.a.x.y.z"),
            vec![hop("a", &["x", "y", "z"])]
        );
        assert_eq!(alias_paths("with['a'].k"), vec![hop("a", &["k"])]);
        assert_eq!(
            alias_paths("with.a.x == with.b.y"),
            vec![hop("a", &["x"]), hop("b", &["y"])]
        );
    }

    #[test]
    fn with_alias_paths_need_a_hop_past_the_alias() {
        assert!(alias_paths("with.bill").is_empty());
        assert!(alias_paths("tasks.a.output.x").is_empty());
        assert!(alias_paths("inputs.a.b").is_empty());
        assert!(alias_paths("'literal'").is_empty());
    }

    #[test]
    fn classify_loop_locals() {
        assert_eq!(refs("item"), vec![NamespaceRef::Item]);
        assert_eq!(refs("index"), vec![NamespaceRef::Index]);
        assert_eq!(refs("item.url"), vec![NamespaceRef::Item]);
    }

    #[test]
    fn classify_unknown_root() {
        assert_eq!(
            refs("ghost.field"),
            vec![NamespaceRef::Unknown("ghost".into())]
        );
        assert_eq!(
            refs("obj['key-with-dash']"),
            vec![NamespaceRef::Unknown("obj".into())]
        );
    }

    #[test]
    fn task_ref_without_field() {
        assert_eq!(
            refs("tasks.build"),
            vec![NamespaceRef::Tasks {
                id: "build".into(),
                field: None,
            }]
        );
    }

    #[test]
    fn task_ref_via_string_index() {
        // tasks['build'].status ≡ tasks.build.status per CEL.
        assert_eq!(
            refs("tasks['build'].status"),
            vec![NamespaceRef::Tasks {
                id: "build".into(),
                field: Some("status".into()),
            }]
        );
    }

    #[test]
    fn refs_inside_compound_expressions() {
        assert_eq!(
            refs("tasks.a.status == 'success' && tasks.b.status == 'success'"),
            vec![
                NamespaceRef::Tasks {
                    id: "a".into(),
                    field: Some("status".into()),
                },
                NamespaceRef::Tasks {
                    id: "b".into(),
                    field: Some("status".into()),
                },
            ]
        );
    }

    #[test]
    fn refs_inside_size_list_and_index() {
        assert_eq!(
            refs("size(vars.items) > 0"),
            vec![NamespaceRef::Vars("items".into())]
        );
        assert_eq!(
            refs("tasks.deploy.status in ['success', 'skipped']"),
            vec![NamespaceRef::Tasks {
                id: "deploy".into(),
                field: Some("status".into()),
            }]
        );
        // Dynamic index roots count too.
        assert_eq!(
            refs("vars.list[index]"),
            vec![NamespaceRef::Index, NamespaceRef::Vars("list".into())]
        );
    }

    #[test]
    fn numeric_index_is_not_a_path_segment() {
        assert_eq!(
            refs("tasks.list.output[0]"),
            vec![NamespaceRef::Tasks {
                id: "list".into(),
                field: Some("output".into()),
            }]
        );
    }

    #[test]
    fn no_refs_in_pure_literals() {
        assert!(refs("true").is_empty());
        assert!(refs("42 > 0").is_empty());
        assert!(refs("'a' in ['a', 'b']").is_empty());
    }

    // ── Boolean shape (spec §when valid/invalid lists) ──────────────

    #[test]
    fn spec_when_valid_examples_are_boolean_shaped() {
        for src in [
            "vars.env == \"production\"",
            "tasks.upstream.status == \"success\"",
            "tasks.scan.alerts.size() > 0",
            "vars.dry_run == false && tasks.check.passed",
            "tasks.X.output != null",
            "!(tasks.test.status == 'failure')",
            "tasks.deploy.status in ['success', 'skipped']",
            "true",
        ] {
            let e = parse_expression(src).expect("parse");
            assert!(is_boolean_shaped(&e), "should be boolean-shaped: {src}");
        }
    }

    #[test]
    fn spec_when_invalid_examples_are_not_boolean_shaped() {
        // 03-dag.md §when invalid · « returns integer/object/string ·
        // not bool ».
        for src in [
            "vars.threshold",
            "tasks.X.output",
            "vars.message",
            "42",
            "'literal'",
            "null",
            "size(vars.items)",
            "vars.items.size()",
            "[1, 2]",
        ] {
            let e = parse_expression(src).expect("parse");
            assert!(!is_boolean_shaped(&e), "must NOT be boolean-shaped: {src}");
        }
    }
}
