// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The composition lane (spec `14-composition.md`) — the static half of
//! the ten laws, as four findings:
//!
//! - `NIKA-COMP-001` · a `workflow:` target that is not statically
//!   resolvable (templated · malformed · unpinned registry ref ·
//!   unreadable · unparseable) — law 1.
//! - `NIKA-COMP-002` · the child's effect needs exceed the parent/child
//!   declared intersection — laws 3/4 (the runtime twin is `NIKA-SEC-004`).
//! - `NIKA-COMP-003` · the static call graph is not acyclic (literal
//!   self-launch · A→B→A) — law 7 (`NIKA-SEC-003` is the run backstop).
//! - `NIKA-COMP-004` · the typed call does not compose (args ⋢ the
//!   child's `vars:` inputs, or the child's `outputs:` ⋢ the parent's
//!   `returns:`) — law 2, judged with the ONE type core
//!   ([`nika_types::types::assignable`]).
//! - `NIKA-AUTH-013` · the call reaches a child that names its state folder
//!   (spec 10 §The state folder · a parent never holds a grant to a child's
//!   state folder), or one whose own check refuses a grant that reaches a
//!   state folder, the child itself or one below it.
//!
//! Two halves, one voice: [`scan_static`] is PURE (runs in every
//! `check()` — a templated target needs no filesystem to refuse);
//! [`scan_resolved_with`] walks the call graph through an injected reader
//! (the [`nika_schema::resolve_skills`] pattern — this crate stays zero-I/O;
//! the CLI hands `fs::read_to_string`). What one invocation judges:
//! every call a run could reach carries the full law set, judged against the
//! boundary composed above it and reported on the ROOT's own call; the
//! reachable closure is walked for acyclicity. The same walk
//! then resolves each direct call's child contract for the ROOT's other
//! lanes ([`super::composed_call`]): where untrusted content goes through
//! the call (the trifecta) and which root grants it holds (drift).

use std::collections::{BTreeMap, BTreeSet};

use nika_cap::{ExecPermit, FileGrants, Permits, ToolGrant};
use nika_types::types::{Field, NikaType, assignable, parse_type};

use super::{ByteSpan, Hint};
use crate::project_files::ChildFiles;
use nika_schema::raw::{RawAction, RawInvokeTarget, RawWorkflow};
use nika_schema::source::Span;
use nika_schema::types::{OutputDecl, VarDecl, fits, type_expr_display};

/// The static call-graph walk refuses to draw past this many distinct
/// files — acyclicity that cannot be verified is acyclicity refused
/// (fail-closed · the same posture as the runtime depth backstop).
const MAX_GRAPH_FILES: usize = 64;

/// The calls below the root the walk judges: the run's own nesting limit (spec 14), past which
/// no call runs (`NIKA-SEC-003`).
const MAX_JUDGED_DEPTH: usize = 8;

/// The distinct (call site, composed boundary) pairs one check judges. Past it the call is
/// refused, like a graph past [`MAX_GRAPH_FILES`].
const MAX_JUDGED_CALLS: usize = 4096;

/// One composition finding (the `NIKA-COMP` namespace · spec 14).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[non_exhaustive]
pub struct CompositionFinding {
    /// The calling task id.
    pub task: String,
    /// The `workflow:` target as written.
    pub target: String,
    /// `NIKA-COMP-001` | `NIKA-COMP-002` | `NIKA-COMP-003` | `NIKA-COMP-004`, or
    /// `NIKA-AUTH-013` for a call to a child that names its state folder or holds a grant that
    /// reaches one.
    pub code: &'static str,
    /// The human detail (names the exact repair).
    pub detail: String,
    /// The target's source byte range (the LSP diagnostic anchor).
    pub span: ByteSpan,
}

impl CompositionFinding {
    /// The shared human row — every surface prints THIS (one voice).
    #[must_use]
    pub fn row(&self) -> String {
        format!(
            "[{code} · composition] task `{task}` → `{target}` · {detail} · fix: nika explain {code}",
            code = self.code,
            task = self.task,
            target = self.target,
            detail = self.detail,
        )
    }
}

/// Every `invoke: workflow:` call site — `(task id, target)` in
/// declaration order, main verbs AND `on_finally` mini-tasks (the mini
/// parser shares the verb grammar).
fn workflow_calls(wf: &RawWorkflow) -> Vec<(&str, &nika_schema::source::Spanned<String>)> {
    let mut out = Vec::new();
    for task in &wf.tasks {
        let id = task.value.id.value.as_str();
        if let RawAction::Invoke(a) = &task.value.action
            && let RawInvokeTarget::Workflow(w) = &a.target
        {
            out.push((id, w));
        }
    }
    out
}

/// The PURE half — every `workflow:` target refusable without a reader
/// (law 1's textual part). Runs in every `check()`.
pub(super) fn scan_static(wf: &RawWorkflow) -> Vec<CompositionFinding> {
    let mut out = Vec::new();
    for (task, target) in workflow_calls(wf) {
        if let Some(detail) = static_target_defect(&target.value) {
            out.push(CompositionFinding {
                task: task.to_owned(),
                target: target.value.clone(),
                code: "NIKA-COMP-001",
                detail,
                span: byte_span(target.span),
            });
        }
    }
    out
}

/// Why a target string is not statically resolvable — `None` = clean.
pub(super) fn static_target_defect(target: &str) -> Option<String> {
    if target.contains("${{") {
        return Some(
            "the target is `${{ }}`-templated — a call graph you cannot draw \
             before the run is a call graph you cannot bound (spec 14 law 1); \
             write a literal path or a pinned registry ref"
                .to_owned(),
        );
    }
    if let Some(rest) = target.strip_prefix("registry:") {
        match nika_vocab::registry_ref::parse(rest) {
            Err(defect) => {
                return Some(format!(
                    "malformed registry ref — {} (spec 14 §the form)",
                    defect.teaching()
                ));
            }
            Ok(parsed) if parsed.version.is_none() => {
                return Some(
                    "the registry ref carries no `@version` pin — an unpinned ref \
                     resolves to different bodies over time (spec 14 law 1); pin it: \
                     `registry:owner/name@1.2.0`"
                        .to_owned(),
                );
            }
            Ok(_) => {}
        }
        // A well-formed pinned ref is resolvable in FORM, but this engine
        // does not resolve registry children, so the child cannot run — the
        // child runner refuses it at run. Refuse it here in the same words, so
        // check and run agree (spec 14 law 1): a call a run cannot make is
        // refused. The words state the present limit and promise no release.
        return Some(
            "this engine does not run registry children; \
             run a filesystem child (`./child.nika`) (spec 14 §the form)"
                .to_owned(),
        );
    }
    if target.contains('\\') || target.starts_with('/') {
        return Some(
            "the target must be an owned-relative `*.nika` path (no absolute prefix, no `\\`)"
                .to_owned(),
        );
    }
    let name = nika_source::path_file_name(target).unwrap_or(target);
    if nika_source::is_retired_program_file_name(name) {
        return Some(nika_source::retired_rename_hint(name).unwrap_or_else(|| {
            format!("`{target}` uses a retired Nika program suffix; rename to `*.nika`")
        }));
    }
    if !nika_source::is_canonical_program_path(target) {
        return Some(format!(
            "`{target}` is not a Nika program; live program files use the `*.nika` suffix"
        ));
    }
    None
}

/// What the resolved half learned: the lane's findings, and every direct
/// call judged through its child for the caller's other lanes.
pub(super) struct Resolved {
    /// The FULL composition lane (static defects included).
    pub(super) findings: Vec<CompositionFinding>,
    /// Every direct `invoke: workflow:` call, in task order.
    pub(super) calls: Vec<crate::ComposedCall>,
    /// The child workflows the walk read that call a project connection, with the connections
    /// they name: a child binds no connection, so the check refuses them as the run's admission
    /// does (ADR-157).
    pub(super) connection_children: Vec<(String, Vec<String>)>,
    /// Each child workflow the walk read, with its own `secrets:` (judged against the root
    /// project's connections: a child may not hold a connection's store either).
    pub(super) child_secrets: Vec<(String, crate::connections::Secrets)>,
    /// Each child workflow the walk read, with its own `permits.env` passthrough (judged against
    /// the root project's connections the same way).
    pub(super) child_env: Vec<(String, Vec<String>)>,
    /// Each child workflow the walk read that declares `permits:`, with those permits and whether
    /// it runs an `exec:` task: its `permits.fs` grants are judged against the root project's
    /// connections the same way.
    pub(super) child_permits: Vec<(String, Permits, bool)>,
    /// Each child workflow the walk read that reaches a remote MCP server bound to a project
    /// connection, with each `(server, connection)` it reaches: a child binds no connection, so
    /// the check refuses it (ADR-158).
    pub(super) bound_mcp_children: Vec<(String, Vec<(String, String)>)>,
    /// What the walk advises on the calls, beside its findings.
    pub(super) hints: Vec<Hint>,
}

/// The RESOLVED half — walks the call graph through the injected reader.
/// `root` is the parent workflow's own id (the path the caller loaded it
/// from); relative targets resolve against each file's own directory.
/// Returns the FULL lane (static defects included — one superset, so the
/// caller replaces, never merges). With `files`, the project files of every
/// child the walk loaded compose too, each from the child's own folder.
/// The same walker then resolves each direct call's child contract
/// ([`super::composed_call`]), after the files composed, so the walk adds
/// no file to that composition.
pub(super) fn scan_resolved_with(
    wf: &RawWorkflow,
    root: &str,
    read: &mut dyn FnMut(&str) -> Result<String, String>,
    files: Option<&mut ChildFiles<'_, '_>>,
) -> Resolved {
    let mut out = scan_static(wf);
    let statically_bad: Vec<String> = out.iter().map(|f| f.target.clone()).collect();
    let parent_env = BTreeMap::new();
    let parent_permits = wf.permits.as_ref().map(|s| &s.value);
    let above = [FileGrants::new(
        root,
        parent_permits.cloned().unwrap_or_default(),
    )];
    let mut walker = GraphWalker {
        read,
        parsed: BTreeMap::new(),
        file_cap_hit: false,
        judged: BTreeMap::new(),
        judged_cap_hit: false,
        hints: Vec::new(),
    };
    for task in &wf.tasks {
        let id = task.value.id.value.as_str();
        let RawAction::Invoke(a) = &task.value.action else {
            continue;
        };
        let RawInvokeTarget::Workflow(w) = &a.target else {
            continue;
        };
        if statically_bad.contains(&w.value) {
            continue; // COMP-001 already said it — one voice
        }
        judge_capped(
            &JudgeCtx {
                at: (id, w),
                target: w,
                args: a.args.as_ref().map(|s| &s.value),
                returns: task.value.returns.as_ref(),
                parent_env: &parent_env,
                parent_permits,
                above: &above,
                root,
                path: root,
                inner: None,
            },
            &mut walker,
            &mut out,
        );
    }
    if let Some(files) = files {
        for (id, child) in &walker.parsed {
            files.compose_child(id, child);
        }
    }
    let child_secrets = (walker.parsed.iter())
        .map(|(id, child)| (id.clone(), child.secrets.clone()))
        .collect();
    let child_env = (walker.parsed.iter())
        .map(|(id, child)| {
            let names = (child.permits.as_ref())
                .map(|p| p.value.env_passthrough().to_vec())
                .unwrap_or_default();
            (id.clone(), names)
        })
        .collect();
    let child_permits = (walker.parsed.iter())
        .filter_map(|(id, child)| {
            let permits = child.permits.as_ref()?.value.clone();
            Some((id.clone(), permits, crate::connections::runs_exec(child)))
        })
        .collect();
    let connection_children = (walker.parsed.iter())
        .map(|(id, child)| (id.clone(), crate::connections::connection_names(child)))
        .filter(|(_, names)| !names.is_empty())
        .collect();
    let calls = super::composed_call::resolve(wf, root, &mut walker);
    let bound_mcp_children = bound_mcp_children(&mut walker);
    let mut hints = walker.hints;
    hints.dedup();
    Resolved {
        findings: out,
        calls,
        connection_children,
        child_secrets,
        child_env,
        child_permits,
        bound_mcp_children,
        hints,
    }
}

/// Each child workflow the walk read whose tasks reach a remote MCP server bound to a project
/// connection, with each `(server, connection)` it reaches, read from the registry through the
/// walk's own reader.
fn bound_mcp_children(walker: &mut GraphWalker<'_>) -> Vec<(String, Vec<(String, String)>)> {
    let GraphWalker { read, parsed, .. } = walker;
    (parsed.iter())
        .filter_map(|(id, child)| {
            let bound: Vec<(String, String)> = (crate::remote_mcp::calls(child, &mut **read))
                .iter()
                .filter_map(crate::remote_mcp::RemoteCall::bound)
                .collect();
            (!bound.is_empty()).then(|| (id.clone(), bound))
        })
        .collect()
}

/// [`scan_resolved_with`] without project files: the composition tests' seam.
#[cfg(test)]
pub(super) fn scan_resolved(
    wf: &RawWorkflow,
    root: &str,
    read: &mut dyn FnMut(&str) -> Result<String, String>,
) -> Vec<CompositionFinding> {
    scan_resolved_with(wf, root, read, None).findings
}

/// Everything one call is judged against (laws 1-resolve · 2 ·
/// 3/4 · 7) — bundled so the judge stays under the fn-length cap.
struct JudgeCtx<'a> {
    /// The root's own call (its task id and target): every finding below it is reported there,
    /// where the checked file has a line to point at.
    at: (&'a str, &'a nika_schema::source::Spanned<String>),
    target: &'a nika_schema::source::Spanned<String>,
    args: Option<&'a serde_json::Value>,
    returns: Option<&'a nika_schema::source::Spanned<serde_json::Value>>,
    parent_env: &'a BTreeMap<String, NikaType>,
    parent_permits: Option<&'a Permits>,
    /// The block of every file down to the current one: a file path is judged by each of them, as
    /// the run judges it.
    above: &'a [FileGrants],
    /// The current file the call is written in (the base of a relative target).
    root: &'a str,
    /// The files composed down to that one (`root -> child`), for a message that says where.
    path: &'a str,
    /// Below the root's own call: the task that makes this one, and how deep it sits.
    inner: Option<(&'a str, usize)>,
}

/// Parse-once cache + reader for the call-graph walk.
pub(super) struct GraphWalker<'a> {
    read: &'a mut dyn FnMut(&str) -> Result<String, String>,
    parsed: BTreeMap<String, RawWorkflow>,
    file_cap_hit: bool,
    /// The (call site, composed boundary) pairs judged below the root, each with the smallest
    /// depth it was judged at: the same pair gets the same answer, except that a route nearer
    /// the root also judges the calls the depth limit left out.
    judged: BTreeMap<(String, String), usize>,
    judged_cap_hit: bool,
    /// What the walk advises, no refusal ([`env_hint`]).
    hints: Vec<Hint>,
}

impl GraphWalker<'_> {
    /// Resolve + parse one file id (memoized). `Err(detail)` = COMP-001.
    pub(super) fn load(&mut self, id: &str) -> Result<&RawWorkflow, String> {
        if !self.parsed.contains_key(id) {
            if self.parsed.len() >= MAX_GRAPH_FILES {
                self.file_cap_hit = true;
                return Err(file_cap_detail());
            }
            let text = (self.read)(id).map_err(|e| format!("cannot read `{id}`: {e}"))?;
            let parsed = nika_schema::parse(
                &text,
                nika_schema::source::FileId::new(0),
                nika_schema::ParseMode::Strict,
            )
            .map_err(|err| format!("`{id}` is not a parseable workflow: {err}"))?;
            self.parsed.insert(id.to_owned(), parsed);
        }
        Ok(&self.parsed[id])
    }
}

/// One priced call — the child's ceiling plus the calling task's own
/// multipliers (the [`super::cost::CostCeiling::fold_composed`] input).
pub(super) struct PricedCall {
    /// The calling task's id.
    pub task: String,
    /// The child target as written.
    pub target: String,
    /// The child's ceiling (its own composed half folded already).
    pub child: super::cost::CostCeiling,
    /// The `for_each` multiplier — `None` when the count is not statically
    /// known (the unbounded arm, same law as [`super::cost::ceiling`]).
    pub iterations: Option<u64>,
    /// The retry multiplier (`max_attempts` · first-try is 1).
    pub attempts: u64,
    /// A `when:` gate — the cheapest path never calls.
    pub gated: bool,
}

/// The composition COST walk (spec 14 · the 2026-07-29 finding): every
/// direct `workflow:` call contributes the CHILD's ceiling — recursively,
/// so a parent whose child alone explains `≤$X` stops printing `$0 model
/// spend`. Returns one [`PricedCall`] per resolvable call; an unresolvable
/// child contributes nothing (its `NIKA-COMP-001` finding already owns
/// the verdict — never a double report). Cycle-safe and file-capped like
/// the judgment walk: a cyclic branch contributes nothing (`NIKA-COMP-003`
/// owns the cycle), and past [`MAX_GRAPH_FILES`] the walk stops rather
/// than hang.
pub(super) fn price_resolved(
    wf: &RawWorkflow,
    root: &str,
    read: &mut dyn FnMut(&str) -> Result<String, String>,
) -> Vec<PricedCall> {
    let mut walker = PriceWalker {
        read,
        ceilings: BTreeMap::new(),
        visiting: BTreeSet::new(),
    };
    let mut out = Vec::new();
    for task in &wf.tasks {
        let RawAction::Invoke(a) = &task.value.action else {
            continue;
        };
        let RawInvokeTarget::Workflow(w) = &a.target else {
            continue;
        };
        if w.value.starts_with("registry:") {
            continue; // no filesystem child today (law 1's own arm)
        }
        // The calling task's OWN multipliers (the per-task law of
        // `cost::ceiling`, applied across the wall): fan-out count · retry
        // attempts · gate.
        let iterations = match task.value.for_each.as_ref().map(|f| &f.value) {
            None => Some(1),
            Some(nika_schema::raw::ForEachValue::List(arr)) => {
                Some(arr.as_array().map_or(1, Vec::len) as u64)
            }
            // A count the file cannot show is bounded by the fan's declared
            // `max_items` (#1510 · #2259): the run refuses a longer collection.
            Some(nika_schema::raw::ForEachValue::Expression(expr)) => {
                super::cost::static_vars_array_len(wf, expr)
                    .or_else(|| (task.value.max_items.as_ref()).map(|cap| u64::from(cap.value)))
            }
            #[allow(
                clippy::unreachable,
                reason = "non_exhaustive future variant — enum and checker ship together; fail loud beats silently-wrong output"
            )]
            other => unreachable!("unknown for_each form: {other:?}"),
        };
        let attempts = task
            .value
            .retry
            .as_ref()
            .map_or(1, |r| u64::from(r.value.max_attempts.max(1)));
        let id = resolve_relative(root, &w.value);
        if let Some(child) = walker.ceiling_of(&id) {
            out.push(PricedCall {
                task: task.value.id.value.clone(),
                target: w.value.clone(),
                child,
                iterations,
                attempts,
                gated: task.value.when.is_some(),
            });
        }
    }
    out
}

/// The memoized, cycle-guarded ceiling walker (parse-once per file id).
struct PriceWalker<'a> {
    read: &'a mut dyn FnMut(&str) -> Result<String, String>,
    /// `None` = the file did not load/parse (COMP-001 owns that verdict).
    ceilings: BTreeMap<String, Option<super::cost::CostCeiling>>,
    /// The in-progress stack — a re-entered id is a cycle: the branch
    /// contributes nothing and COMP-003 names it, the walk never hangs.
    visiting: BTreeSet<String>,
}

impl PriceWalker<'_> {
    fn ceiling_of(&mut self, id: &str) -> Option<super::cost::CostCeiling> {
        if let Some(c) = self.ceilings.get(id) {
            return c.clone();
        }
        if self.ceilings.len() >= MAX_GRAPH_FILES || !self.visiting.insert(id.to_owned()) {
            return None; // over the verified-graph cap (fail-closed) · a cycle
        }
        let parsed = (self.read)(id).ok().and_then(|text| {
            nika_schema::parse(
                &text,
                nika_schema::source::FileId::new(0),
                nika_schema::ParseMode::Strict,
            )
            .ok()
        });
        let ceiling = parsed.map(|wf| {
            let mut ceiling = super::cost::ceiling(&wf);
            // The child's OWN composed half folds in (the recursion is the
            // topological pass — the call graph is static and acyclic when
            // clean, so this terminates and a child is priced once).
            for task in &wf.tasks {
                let RawAction::Invoke(a) = &task.value.action else {
                    continue;
                };
                let RawInvokeTarget::Workflow(w) = &a.target else {
                    continue;
                };
                if w.value.starts_with("registry:") {
                    continue;
                }
                let child_id = resolve_relative(id, &w.value);
                if let Some(child) = self.ceiling_of(&child_id) {
                    ceiling.min_path_total_usd += child.min_path_total_usd;
                    ceiling.bounded_total_usd += child.bounded_total_usd;
                    ceiling.has_unbounded |= child.has_unbounded;
                    // A grandchild's paid media is the calling task's too
                    // (C-D3): an unpriced one deep in the tree is refused at
                    // the root's launch, never at a nested launch after the
                    // run already spent.
                    ceiling
                        .media
                        .extend(child.media.iter().map(|call| super::cost::MediaCost {
                            task: task.value.id.value.clone(),
                            ..call.clone()
                        }));
                }
            }
            ceiling
        });
        self.visiting.remove(id);
        self.ceilings.insert(id.to_owned(), ceiling.clone());
        ceiling
    }
}

/// The refusal of a call whose closure reaches past [`MAX_GRAPH_FILES`] files.
fn file_cap_detail() -> String {
    format!(
        "the static call graph exceeds {MAX_GRAPH_FILES} files — \
         acyclicity that cannot be verified is refused (fail-closed)"
    )
}

/// [`judge_call`], failing closed at the file cap: a call whose closure walk reached past
/// [`MAX_GRAPH_FILES`] files was not verified whole, and is refused `NIKA-COMP-001` (once: a call
/// whose own child the cap already refused keeps that one finding).
fn judge_capped(
    cx: &JudgeCtx<'_>,
    walker: &mut GraphWalker<'_>,
    out: &mut Vec<CompositionFinding>,
) {
    walker.file_cap_hit = false;
    walker.judged_cap_hit = false;
    let before = out.len();
    judge_call(cx, walker, out);
    let refused = (out.iter().skip(before)).any(|finding| finding.code == "NIKA-COMP-001");
    if (walker.file_cap_hit || walker.judged_cap_hit) && !refused {
        out.push(CompositionFinding {
            task: cx.at.0.to_owned(),
            target: cx.at.1.value.clone(),
            code: "NIKA-COMP-001",
            detail: if walker.file_cap_hit {
                file_cap_detail()
            } else {
                format!(
                    "the composed calls exceed {MAX_JUDGED_CALLS} distinct judgments \
                     (spec 14 law 1); call fewer workflows from one another"
                )
            },
            span: byte_span(cx.at.1.span),
        });
    }
}

/// Judge ONE call: resolve the child (COMP-001), then laws 2 (COMP-004),
/// the state folder (AUTH-013), 3/4 (COMP-002) and 7 (COMP-003 over the
/// closure), then the child's own calls ([`judge_children`]).
fn judge_call(cx: &JudgeCtx<'_>, walker: &mut GraphWalker<'_>, out: &mut Vec<CompositionFinding>) {
    let mut push = |code: &'static str, detail: String| {
        out.push(CompositionFinding {
            task: cx.at.0.to_owned(),
            target: cx.at.1.value.clone(),
            code,
            detail: match cx.inner {
                Some((task, _)) => format!(
                    "{detail} · called by task `{task}` as `{}` along `{}`",
                    cx.target.value, cx.path
                ),
                None => detail,
            },
            span: byte_span(cx.at.1.span),
        });
    };
    if cx.inner.is_some()
        && let Some(defect) = static_target_defect(&cx.target.value)
    {
        push("NIKA-COMP-001", defect);
        return;
    }
    if cx.target.value.starts_with("registry:") {
        // A pinned registry ref is statically WELL-FORMED (law 1's
        // grammar) but is not a filesystem child, and this engine does
        // not resolve registry children: there is no child contract to
        // check here (the static scan refuses it NIKA-COMP-001 for that).
        return;
    }
    let child_id = resolve_relative(cx.root, &cx.target.value);
    // Law 7 — the closure walk (self-launch is the 1-cycle).
    let mut stack = vec![normalize_path(cx.root)];
    if let Some(cycle) = find_cycle(&child_id, &mut stack, walker) {
        push(
            "NIKA-COMP-003",
            format!("the static call graph is not acyclic: {cycle} (spec 14 law 7)"),
        );
        return; // a cyclic child has no well-founded contract to judge
    }
    let child = match walker.load(&child_id) {
        Ok(c) => c.clone(),
        Err(detail) => {
            push("NIKA-COMP-001", detail);
            return;
        }
    };
    // Law 2 — the typed call (args ⋢ inputs · outputs ⋢ returns).
    for detail in typed_call_defects(cx.args, cx.returns, &child, cx.parent_env) {
        push("NIKA-COMP-004", detail);
    }
    // A workflow that names its state folder is never called as a child: a
    // parent never holds a grant to a child's state folder (spec 10 §The state
    // folder). A child whose own check refuses a grant that reaches a state
    // folder, another workflow's included, is refused at the call the same way:
    // the state folder law is judged on the child itself, never by containment.
    let reserved = crate::analyzer::state_folder::scan(&child);
    if crate::analyzer::state_folder::names_own_state_folder(&child) || !reserved.is_empty() {
        push("NIKA-AUTH-013", state_folder_call_detail(&child, &reserved));
        return;
    }
    // Laws 3/4 — effect containment (child ⊆ parent). F-O8 « absent =
    // zero authority »: an absent parent block IS the empty boundary.
    // NEP-0003 retires the draft-inferred reading (ex LAW-AUTH-0306): an
    // absent CHILD block is the DECLARED zero — the parent's grants never
    // flow down implicitly. The judged formula (the Python oracle's twin):
    // child NEEDS − (parent ∩ child-declared) — the inference only ever
    // computes NEEDS, never the judged boundary itself.
    for detail in boundary_violations(&child, (cx.parent_permits, cx.above), (cx.path, &child_id)) {
        push("NIKA-COMP-002", detail);
    }
    walker.hints.extend(env_hint(cx, &child, &child_id));
    judge_children(&child, &child_id, cx, walker, out);
}

/// The advice on a call whose child passes its programs a variable (`permits.env`) one of the files
/// above it does not: the run leaves the variable out, and the program that reads it starts without
/// it. Advice alone, for no check knows which variables a program reads.
fn env_hint(cx: &JudgeCtx<'_>, child: &RawWorkflow, child_id: &str) -> Option<Hint> {
    if !crate::connections::runs_exec(child) {
        return None;
    }
    let passed = child.permits.as_ref()?.value.env_passthrough();
    let (names, files): (BTreeSet<&str>, BTreeSet<&str>) = (cx.above.iter())
        .flat_map(|file| passed.iter().map(move |name| (name.as_str(), file)))
        .filter(|(name, file)| !file.permits.allows_env_key(name))
        .map(|(name, file)| (name, file.file.as_str()))
        .unzip();
    if names.is_empty() {
        return None;
    }
    let list = |words: &BTreeSet<&str>| {
        let quoted: Vec<String> = words.iter().map(|word| format!("`{word}`")).collect();
        quoted.join(", ")
    };
    let (names, files) = (list(&names), list(&files));
    Some(Hint::permits(
        cx.at.0,
        format!(
            "`{child_id}` passes {names} to its programs (`permits.env`), and a file above it \
             does not: they start without it · to pass it, add {names} to `permits.env` in {files}"
        ),
    ))
}

/// The refusal of a call whose child names its own state folder, or holds a grant its own
/// check refuses for reaching a state folder (`findings`, the child's state-folder rows).
fn state_folder_call_detail(child: &RawWorkflow, findings: &[crate::StateFolderFinding]) -> String {
    let name = child.workflow.as_ref().map_or("", |n| n.value.as_str());
    if crate::analyzer::state_folder::names_own_state_folder(child) {
        return format!(
            "the child `{name}` names its state folder `./.nika/state/{name}/`, and a workflow \
             that names its state folder is never called as a child workflow: a parent never \
             holds a grant to a child's state folder (spec 10 §The state folder); run it on its \
             own"
        );
    }
    let rows: Vec<&str> = findings.iter().map(|f| f.detail.as_str()).collect();
    format!(
        "the child `{name}` holds a grant that reaches a `.nika/state` folder, which its own \
         check refuses (spec 10 §The state folder): {}",
        rows.join(" · ")
    )
}

/// Law 4 at every depth: judge the child's own calls against the composed
/// boundary, `caller ∩ child`, so a grandchild meets every file above it and a
/// refusal names the way down. A child that declares nothing contributes the
/// empty boundary (F-O8); the composed boundary only ever narrows.
fn judge_children(
    child: &RawWorkflow,
    child_id: &str,
    cx: &JudgeCtx<'_>,
    walker: &mut GraphWalker<'_>,
    out: &mut Vec<CompositionFinding>,
) {
    let depth = cx.inner.map_or(1, |(_, depth)| depth) + 1;
    if depth > MAX_JUDGED_DEPTH {
        return;
    }
    let zero = Permits::new();
    let own = child.permits.as_ref().map_or(&zero, |s| &s.value);
    let composed = cx.parent_permits.unwrap_or(&zero).intersect(own);
    let mut above = cx.above.to_vec();
    above.push(FileGrants::new(child_id, own.clone()));
    let blocks: BTreeSet<String> = (above.iter())
        .map(|file| format!("{:?}", file.permits))
        .collect();
    let path = format!("{} -> {child_id}", cx.path);
    let inner_env = BTreeMap::new();
    for task in &child.tasks {
        let RawAction::Invoke(a) = &task.value.action else {
            continue;
        };
        let RawInvokeTarget::Workflow(w) = &a.target else {
            continue;
        };
        let site = format!("{child_id}#{}", task.value.id.value);
        let judgment = (site, format!("{composed:?} {blocks:?}"));
        let before = walker.judged.get(&judgment).copied();
        if before.is_some_and(|before| before <= depth) {
            continue;
        }
        if before.is_none() && walker.judged.len() >= MAX_JUDGED_CALLS {
            walker.judged_cap_hit = true;
            return;
        }
        walker.judged.insert(judgment, depth);
        judge_call(
            &JudgeCtx {
                at: cx.at,
                target: w,
                args: a.args.as_ref().map(|s| &s.value),
                returns: task.value.returns.as_ref(),
                parent_env: &inner_env,
                parent_permits: Some(&composed),
                above: &above,
                root: child_id,
                path: &path,
                inner: Some((task.value.id.value.as_str(), depth)),
            },
            walker,
            out,
        );
    }
}

/// DFS the child's reachable `workflow:` closure looking for a cycle.
/// Returns the human cycle path when found. Registry refs and templated
/// targets are not walked (the former pin immutable bodies; the latter
/// are already COMP-001).
fn find_cycle(
    child_id: &str,
    stack: &mut Vec<String>,
    walker: &mut GraphWalker<'_>,
) -> Option<String> {
    let id = normalize_path(child_id);
    if stack.contains(&id) {
        let mut path = stack.clone();
        path.push(id);
        return Some(path.join(" → "));
    }
    let Ok(child) = walker.load(&id) else {
        return None; // unreadable — COMP-001's voice, not a cycle
    };
    let targets: Vec<String> = workflow_calls(child)
        .into_iter()
        .map(|(_, t)| t.value.clone())
        .filter(|t| !t.starts_with("registry:") && !t.contains("${{"))
        .collect();
    stack.push(id.clone());
    for t in targets {
        let next = resolve_relative(&id, &t);
        if let Some(cycle) = find_cycle(&next, stack, walker) {
            stack.pop();
            return Some(cycle);
        }
    }
    stack.pop();
    None
}

/// Law 2 defects — the parent's `args:` against the child's `vars:`
/// (the child's own `--var` refusal law, judged statically) and the
/// child's `outputs:` against the parent's `returns:` (one type core).
fn typed_call_defects(
    args: Option<&serde_json::Value>,
    returns: Option<&nika_schema::source::Spanned<serde_json::Value>>,
    child: &RawWorkflow,
    parent_env: &BTreeMap<String, NikaType>,
) -> Vec<String> {
    let mut out = Vec::new();
    let empty = serde_json::Map::new();
    let arg_map = args
        .and_then(serde_json::Value::as_object)
        .unwrap_or(&empty);
    let declared: BTreeMap<&str, &VarDecl> = child
        .inputs
        .iter()
        .map(|(n, d)| (n.value.as_str(), d))
        .collect();
    for key in arg_map.keys() {
        if !declared.contains_key(key.as_str()) {
            out.push(format!(
                "arg `{key}` is not a declared child input — the child refuses \
                 unknown vars (spec 14 law 2 · the `--var` law, statically)"
            ));
        }
    }
    // The declared TypeExpr renders for the findings; the fit itself is
    // judged by the one type core. There is no named env on either side
    // any more — a type expression is self-contained.
    let child_named = BTreeMap::new();
    let child_type_names = BTreeSet::new();
    for (name, decl) in &declared {
        let VarDecl::Typed {
            r#type,
            required,
            default,
            ..
        } = decl
        else {
            continue;
        };
        let display = type_expr_display(&r#type.value);
        match arg_map.get(*name) {
            None if *required && default.is_none() => out.push(format!(
                "required child input `{name}` ({display}) is not supplied by `args:` \
                 (spec 14 law 2)"
            )),
            Some(v) if is_literal(v) => {
                if let Ok(ty) = parse_type(&r#type.value, &child_type_names, name)
                    && !fits(v, &ty, &child_named)
                {
                    out.push(format!(
                        "arg `{name}` does not fit the child's declared `{display}` input \
                         (spec 14 law 2 · args ⋢ inputs)"
                    ));
                }
            }
            _ => {}
        }
    }
    if let Some(ret) = returns {
        let names: std::collections::BTreeSet<String> = parent_env.keys().cloned().collect();
        if let Ok(want) = nika_types::types::parse_type(&ret.value, &names, "returns")
            && !assignable(&child_outputs_type(child), &want, parent_env)
        {
            out.push(
                "the child's `outputs:` do not fit the parent's `returns:` \
                 (spec 14 law 2 · outputs ⋢ returns · one type core)"
                    .to_owned(),
            );
        }
    }
    out
}

/// The child's composed output type — an OBJECT of its `outputs:`
/// entries (`{name: declared-or-Unknown}` · closed). This IS the value
/// shape the runtime hands the parent task (the child `RunOutcome`
/// outputs map), so the static judgment and the run agree. A declared
/// `type:` is parsed as a self-contained `TypeExpr` (R3b) — a broken
/// expression degrades to `Unknown` (gradual · its refusal is the
/// child's own check).
fn child_outputs_type(child: &RawWorkflow) -> NikaType {
    let child_type_names = BTreeSet::new();
    let fields: BTreeMap<String, Field> = child
        .outputs
        .iter()
        .map(|(name, decl)| {
            let ty = match decl {
                OutputDecl::Typed {
                    r#type: Some(t), ..
                } => parse_type(&t.value, &child_type_names, &name.value)
                    .unwrap_or(NikaType::Unknown),
                OutputDecl::Typed { r#type: None, .. } | OutputDecl::Untyped(_) => {
                    NikaType::Unknown
                }
            };
            (name.value.clone(), Field::new(ty, false))
        })
        .collect();
    NikaType::Object {
        fields,
        additional: false,
    }
}

/// A JSON arg value with no `${{ }}` island anywhere — statically
/// judgeable. A templated value is the run's to render (gradual).
fn is_literal(v: &serde_json::Value) -> bool {
    !serde_json::to_string(v).unwrap_or_default().contains("${{")
}

/// Laws 3/4 — the meet (a grant inside the other side's glob is kept at its
/// narrower spelling · `nika_cap`) stays the sole refusal gate. Attribution
/// probes each side with the SAME predicate; two incomparable globs may both
/// admit an effect yet leave no entry in the meet. Probes explain a refusal,
/// never grant authority. Needs are inferred effects, not declared permits.
///
/// A file path is judged by each file on its own ([`file_refusals`]).
///
/// A tool is judged as the run asks for it ([`crate::tool_asks`]): a pure builtin needs no grant,
/// and a file that denies a tool with a `!` line is named with that line.
fn boundary_violations(
    body: &RawWorkflow,
    (parent, above): (Option<&Permits>, &[FileGrants]),
    paths: (&str, &str),
) -> Vec<String> {
    let needs = super::permits_infer::reached(body);
    let child = body.permits.as_ref().map(|s| &s.value);
    // Below the first call the parent is what every file on the path leaves together.
    let composed = paths.0.contains(" -> ");
    let parent_name = if composed {
        format!("the boundary composed along `{}`", paths.0)
    } else {
        boundary_name("parent", paths.0, parent)
    };
    let (there, both) = if composed {
        (
            "each of those files that lacks it",
            "every file that lacks it",
        )
    } else {
        ("that file", "both files")
    };
    let child_name = boundary_name("child", paths.1, child);
    let zero = Permits::new();
    let (parent, child) = (parent.unwrap_or(&zero), child.unwrap_or(&zero));
    let meet = parent.intersect(child);
    let mut out = Vec::new();
    let repair = |by_parent: bool, by_child: bool| match (by_parent, by_child) {
        (false, true) => {
            format!("{parent_name} does not admit it; add the intended grant in {there}")
        }
        (true, false) => format!(
            "{child_name} does not admit it; grants never descend; add the intended grant in that file"
        ),
        (false, false) => format!(
            "{parent_name} and {child_name} do not admit it; add the intended grant in {both}"
        ),
        (true, true) => format!(
            "{parent_name} and {child_name} each admit it, but their conservative intersection does not; \
                 align a common narrow grant"
        ),
    };
    let said = |effect: String, by_parent: bool, by_child: bool| {
        let repair = repair(by_parent, by_child);
        format!("child body needs {effect}; {repair} (spec 14 laws 3/4)")
    };
    let refusal = |effect: String, admits: &dyn Fn(&Permits) -> bool| {
        (!admits(&meet)).then(|| said(effect, admits(parent), admits(child)))
    };
    if let Some(fs) = &needs.fs {
        let met_only = super::permits_infer::reads_by_met_names(body);
        out.extend(file_refusals(
            (fs, &met_only),
            (&meet, above, child),
            &child_name,
            &said,
        ));
    }
    if let Some(net) = &needs.net {
        for h in &net.http {
            out.extend(refusal(format!("net host `{h}`"), &|b| b.allows_host(h)));
        }
    }
    // The exec axis stays tri-state: a program list cannot admit a shell.
    match &needs.exec {
        None | Some(ExecPermit::No) => {}
        Some(ExecPermit::Any) => out.extend(refusal(
            "exec authority (`exec: true`, any program)".to_owned(),
            &|b| matches!(b.exec, Some(ExecPermit::Any)),
        )),
        Some(ExecPermit::Programs(list)) => {
            for p in list {
                out.extend(refusal(format!("exec program `{p}`"), &|b| {
                    b.allows_program(p)
                }));
            }
        }
        // `#[non_exhaustive]` — an exec form this checker does not know
        // cannot be proven contained: refuse loudly (fail-closed).
        Some(other) => out.push(format!(
            "child needs an exec form this checker cannot bound ({other:?}) \
             — containment unprovable, refused (spec 14 law 3 · fail-closed)"
        )),
    }
    out.extend(tool_refusals(
        body,
        (&meet, parent, child),
        (above, paths.1),
        &said,
    ));
    out
}

/// The files a called body opens that the run would refuse, judged by names.
///
/// A file path has no meet: the run judges the place it leads to by each file's own grants, so
/// each file above judges it here and refuses it only where the names alone settle that it does
/// not hold it ([`Permits::names_hold`]). The child judges its own body as its own check does
/// ([`Permits::allows_path`]): a run starts no child its own check refuses.
///
/// A read of `met_only` is opened by the names of the common boundary (a script its interpreter
/// opens in the jail, an image a seat is shown): two patterns that each hold it, neither inside
/// the other, leave nothing that opens it.
fn file_refusals(
    (needs, met_only): (&nika_cap::FsPermits, &BTreeSet<String>),
    (meet, above, child): (&Permits, &[FileGrants], &Permits),
    child_name: &str,
    said: &dyn Fn(String, bool, bool) -> String,
) -> Vec<String> {
    let mut out = Vec::new();
    for (paths, write, kind) in [(&needs.read, false, "read"), (&needs.write, true, "write")] {
        for p in paths {
            let effect = format!("fs {kind} `{p}`");
            let above: Vec<_> = (above.iter())
                .map(|file| file.permits.names_hold(p, write))
                .collect();
            let by_parent = !above.contains(&Some(false));
            let by_child = child.allows_path(p, write);
            if by_parent && !by_child && child.names_hold(p, write).is_none() {
                out.push(format!(
                    "child body needs {effect}; {child_name} does not admit it by that name; \
                     write the grant in that file as the task writes the path (spec 14 laws 3/4)"
                ));
                continue;
            }
            let opened = write
                || !met_only.contains(p)
                || above.contains(&None)
                || meet.allows_path(p, write);
            if !(by_parent && by_child && opened) {
                out.push(said(effect, by_parent, by_child));
            }
        }
    }
    out
}

/// The tools `body` asks for that the met boundary refuses, one refusal for each name, in the
/// order of the names. What the meet refuses because a file denies it is never repaired by a
/// grant: the refusal gives that file and its `!` line, the caller's before the child's.
fn tool_refusals(
    body: &RawWorkflow,
    (meet, parent, child): (&Permits, &Permits, &Permits),
    (above, child_id): (&[FileGrants], &str),
    said: &dyn Fn(String, bool, bool) -> String,
) -> Vec<String> {
    let mut refused = BTreeMap::new();
    let files: Vec<(&str, &Permits)> = (above.iter())
        .map(|file| (file.file.as_str(), &file.permits))
        .chain([(child_id, child)])
        .collect();
    for ask in crate::tool_asks::of(body) {
        let says = |block: &Permits, tool: &str| {
            !(ask.refused_by(block).iter()).any(|(refused, _)| *refused == tool)
        };
        for (tool, _) in ask.refused_by(meet) {
            let denial = files.iter().find_map(|(file, block)| {
                (ask.refused_by(block).into_iter()).find_map(|(refused, held)| match held {
                    ToolGrant::Denied(line) if refused == tool => Some((*file, line.to_owned())),
                    _ => None,
                })
            });
            let detail = match denial {
                Some((file, line)) => denied_by_a_file(tool, file, &line),
                None => said(
                    format!("tool `{tool}`"),
                    says(parent, tool),
                    says(child, tool),
                ),
            };
            refused.entry(tool).or_insert(detail);
        }
    }
    refused.into_values().collect()
}

/// The refusal of `tool`, which `file` denies with `line`.
fn denied_by_a_file(tool: &str, file: &str, line: &str) -> String {
    let repair = if tool.contains('*') {
        format!("add \"{line}\" to the agent's `tools:`, after \"{tool}\"")
    } else {
        "a called workflow runs inside the grants of each file that calls it: use a tool they \
         all grant"
            .to_owned()
    };
    format!(
        "child body needs tool `{tool}`; `{file}` denies it with `{line}` in permits.tools; \
         {repair} (spec 14 laws 3/4)"
    )
}

/// Name the repair file without claiming an absent block was written as `{}`.
fn boundary_name(role: &str, path: &str, declared: Option<&Permits>) -> String {
    let declaration = match declared {
        None => "absent `permits:` block: zero authority",
        Some(p) if *p == Permits::new() => "declared `permits: {}`: zero authority",
        Some(_) => "`permits:` declared",
    };
    format!("{role} boundary in `{path}` ({declaration})")
}

/// The report-shaped byte range of a source span.
fn byte_span(s: Span) -> ByteSpan {
    ByteSpan::new(s.start.0, s.end.0)
}

/// The root workflow's folder, normalized as the lane names files: the project root a check
/// composes the children's project files within.
pub(super) fn folder_of(root: &str) -> String {
    normalize_path(root.rsplit_once('/').map_or("", |(dir, _)| dir))
}

/// Lexically resolve `target` against the DIRECTORY of `base` (both as
/// the caller names them) — pure, no filesystem, `..`/`.` normalized.
pub(super) fn resolve_relative(base: &str, target: &str) -> String {
    if target.starts_with('/') {
        return normalize_path(target);
    }
    let dir = match base.rfind('/') {
        Some(i) => &base[..i],
        None => "",
    };
    if dir.is_empty() {
        normalize_path(target)
    } else {
        normalize_path(&format!("{dir}/{target}"))
    }
}

/// Lexical `.`/`..` normalization (never touches the filesystem — the
/// SAME id two spellings of one path collapse to, so the cycle walk
/// cannot be dodged with `./a/../a/child.yaml`).
pub(super) fn normalize_path(p: &str) -> String {
    let absolute = p.starts_with('/');
    let mut parts: Vec<&str> = Vec::new();
    for seg in p.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                if parts.last().is_some_and(|s| *s != "..") {
                    parts.pop();
                } else if !absolute {
                    parts.push("..");
                }
            }
            s => parts.push(s),
        }
    }
    let joined = parts.join("/");
    if absolute {
        format!("/{joined}")
    } else {
        joined
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(yaml: &str) -> RawWorkflow {
        nika_schema::parse(
            yaml,
            nika_schema::source::FileId::new(0),
            nika_schema::ParseMode::Strict,
        )
        .expect("fixture parses")
    }

    const CHILD_OK: &str = "\
nika: child
inputs:
  url: { type: string, required: true }
permits:
  exec: [\"echo\"]
tasks:
  fetch:
    exec: { command: [\"echo\", \"${{ inputs.url }}\"] }
outputs:
  report: { value: \"${{ tasks.fetch.output }}\", type: string }
";

    fn parent_yaml(target: &str, args: &str) -> String {
        format!(
            "nika: parent\ntasks:\n  audit:\n    invoke:\n      workflow: \"{target}\"\n      args: {args}\n"
        )
    }

    #[test]
    fn retired_child_suffix_is_comp_001_purely() {
        let wf = parse(&parent_yaml("./child.nika.yaml", "{}"));
        let f = scan_static(&wf);
        assert_eq!(f.len(), 1, "{f:?}");
        assert_eq!(f[0].code, "NIKA-COMP-001");
        assert!(f[0].detail.contains("retired"), "{}", f[0].detail);
        assert!(
            !f[0].detail.contains("cannot read"),
            "suffix gate is before parse: {}",
            f[0].detail
        );
    }

    #[test]
    fn templated_target_is_comp_001_purely() {
        let wf = parse(&parent_yaml("./x-${{ inputs.env }}.nika", "{}"));
        let f = scan_static(&wf);
        assert_eq!(f.len(), 1, "{f:?}");
        assert_eq!(f[0].code, "NIKA-COMP-001");
        assert!(f[0].detail.contains("templated"), "{}", f[0].detail);
    }

    #[test]
    fn a_pinned_registry_child_is_refused_as_a_present_limit() {
        // A well-formed pinned registry child passes the FORM checks, but this
        // engine does not resolve registry children, so it cannot run; check
        // refuses it NIKA-COMP-001 in the same words as the child runner,
        // stating the limit without promising the release that lifts it.
        let wf = parse(&parent_yaml("registry:acme/x@1.0.0", "{}"));
        let f = scan_static(&wf);
        assert_eq!(f.len(), 1, "{f:?}");
        assert_eq!(f[0].code, "NIKA-COMP-001");
        assert!(
            f[0].detail
                .contains("this engine does not run registry children"),
            "{}",
            f[0].detail
        );
        assert!(!f[0].detail.contains("lands with"), "{}", f[0].detail);
    }

    #[test]
    fn unpinned_registry_ref_is_comp_001() {
        let wf = parse(&parent_yaml("registry:acme/audit", "{}"));
        let f = scan_static(&wf);
        assert_eq!(f.len(), 1, "{f:?}");
        assert!(f[0].detail.contains("@version"), "{}", f[0].detail);
        // …and the pinned form is well formed: it asks for no version, and it is
        // refused only because this engine does not run registry children
        // (spec 14 §the form).
        let wf = parse(&parent_yaml("registry:acme/audit@1.2.0", "{}"));
        let f = scan_static(&wf);
        assert_eq!(f.len(), 1, "{f:?}");
        assert_eq!(f[0].code, "NIKA-COMP-001");
        assert!(!f[0].detail.contains("@version"), "{}", f[0].detail);
        assert!(
            f[0].detail.contains("does not run registry children"),
            "{}",
            f[0].detail
        );
    }

    #[test]
    fn unreadable_child_is_comp_001_resolved() {
        let wf = parse(&parent_yaml("./ghost.nika", "{}"));
        let f = scan_resolved(&wf, "parent.nika", &mut |_| {
            Err("No such file or directory (os error 2)".to_owned())
        });
        assert_eq!(f.len(), 1, "{f:?}");
        assert_eq!(f[0].code, "NIKA-COMP-001");
        assert!(f[0].detail.contains("cannot read"), "{}", f[0].detail);
    }

    #[test]
    fn typed_call_judges_args_and_returns() {
        // unknown arg + missing required + literal misfit + returns misfit
        let yaml = "\
nika: parent
permits:
  exec: [\"echo\"]
tasks:
  audit:
    invoke:
      workflow: \"./child.nika\"
      args: { bogus: 1 }
    returns: integer
";
        let wf = parse(yaml);
        let f = scan_resolved(&wf, "parent.nika", &mut |p| {
            assert_eq!(p, "child.nika", "resolved against the parent dir");
            Ok(CHILD_OK.to_owned())
        });
        let codes: Vec<&str> = f.iter().map(|x| x.code).collect();
        assert_eq!(
            codes,
            vec!["NIKA-COMP-004", "NIKA-COMP-004", "NIKA-COMP-004"],
            "{f:?}"
        );
        assert!(f[0].detail.contains("`bogus`"), "{}", f[0].detail);
        assert!(f[1].detail.contains("`url`"), "{}", f[1].detail);
        assert!(f[2].detail.contains("outputs"), "{}", f[2].detail);
    }

    #[test]
    fn a_fitting_typed_call_is_clean() {
        let yaml = "\
nika: parent
permits:
  exec: [\"echo\"]
tasks:
  audit:
    invoke:
      workflow: \"./child.nika\"
      args: { url: \"https://example.com\" }
    returns: { object: { report: string } }
";
        let wf = parse(yaml);
        let f = scan_resolved(&wf, "parent.nika", &mut |_| Ok(CHILD_OK.to_owned()));
        assert!(f.is_empty(), "{f:?}");
    }

    #[test]
    fn literal_arg_misfit_is_comp_004_and_templated_is_gradual() {
        let yaml = "\
nika: parent
const:
  u: \"x\"
permits:
  exec: [\"echo\"]
tasks:
  audit:
    invoke:
      workflow: \"./child.nika\"
      args: { url: 42 }
  audit2:
    invoke:
      workflow: \"./child.nika\"
      args: { url: \"${{ const.u }}\" }
";
        let wf = parse(yaml);
        let f = scan_resolved(&wf, "parent.nika", &mut |_| Ok(CHILD_OK.to_owned()));
        assert_eq!(f.len(), 1, "templated arg is the run's to render: {f:?}");
        assert_eq!(f[0].task, "audit");
        assert!(f[0].detail.contains("`url`"), "{}", f[0].detail);
    }

    #[test]
    fn self_launch_is_comp_003() {
        let yaml = parent_yaml("./parent.nika", "{}");
        let wf = parse(&yaml);
        let f = scan_resolved(&wf, "./parent.nika", &mut |_| Ok(yaml.clone()));
        assert_eq!(f.len(), 1, "{f:?}");
        assert_eq!(f[0].code, "NIKA-COMP-003");
        assert!(f[0].detail.contains("→"), "{}", f[0].detail);
    }

    #[test]
    fn two_file_cycle_is_comp_003() {
        let a = parent_yaml("./b.nika", "{}");
        let b = parent_yaml("./a.nika", "{}");
        let wf = parse(&a);
        let f = scan_resolved(&wf, "a.nika", &mut |p| match p {
            "b.nika" => Ok(b.clone()),
            "a.nika" => Ok(a.clone()),
            other => Err(format!("unexpected read `{other}`")),
        });
        assert_eq!(f.len(), 1, "{f:?}");
        assert_eq!(f[0].code, "NIKA-COMP-003");
    }

    #[test]
    fn acyclic_chain_is_clean_and_reads_are_memoized() {
        let a = parent_yaml("./b.nika", "{}");
        let b = parent_yaml("./c.nika", "{}");
        let mut reads = 0usize;
        let wf = parse(&a);
        let f = scan_resolved(&wf, "a.nika", &mut |p| {
            reads += 1;
            match p {
                "b.nika" => Ok(b.clone()),
                "c.nika" => Ok(
                    "nika: leaf\nmodel: mock/echo\ntasks:\n  say:\n    infer: { prompt: hi, max_tokens: 8 }\n"
                        .to_owned(),
                ),
                other => Err(format!("unexpected read `{other}`")),
            }
        });
        assert!(f.is_empty(), "{f:?}");
        assert_eq!(reads, 2, "each file read once (memoized)");
    }

    #[test]
    fn a_call_graph_past_the_file_cap_is_comp_001() {
        // An acyclic chain longer than the walk draws: c0 → c1 → c2 → …
        let wf = parse(&parent_yaml("./c1.nika", "{}"));
        let mut reads = 0usize;
        let f = scan_resolved(&wf, "c0.nika", &mut |p: &str| -> Result<String, String> {
            reads += 1;
            let n: usize = (p.strip_prefix('c'))
                .and_then(|rest| rest.strip_suffix(".nika"))
                .and_then(|n| n.parse().ok())
                .ok_or_else(|| format!("unexpected read `{p}`"))?;
            Ok(parent_yaml(&format!("./c{}.nika", n + 1), "{}"))
        });
        assert_eq!(reads, MAX_GRAPH_FILES, "the walk stops at the cap");
        assert_eq!(f.len(), 1, "{f:?}");
        assert_eq!(f[0].code, "NIKA-COMP-001");
        assert_eq!(f[0].task, "audit");
        assert_eq!(f[0].target, "./c1.nika");
        assert!(f[0].detail.contains("exceeds 64 files"), "{}", f[0].detail);
    }

    #[test]
    fn composed_calls_past_the_judgment_cap_are_comp_001() {
        // Six layers of four files: each file calls the whole next layer and grants every
        // program but its own, so each way down composes a boundary of its own.
        let names: Vec<String> = (1..=7)
            .flat_map(|layer| (0..4).map(move |n| format!("l{layer}n{n}")))
            .collect();
        let grants = |own: &str| {
            let kept: Vec<&str> = (names.iter().map(String::as_str))
                .filter(|name| *name != own)
                .collect();
            format!("permits: {{ exec: [{}] }}\n", kept.join(", "))
        };
        let root = format!(
            "nika: root\n{}tasks:\n  top:\n    invoke: {{ workflow: ./l1n0.nika }}\n",
            grants("")
        );
        let f = scan_resolved(&parse(&root), "root.nika", &mut |p| {
            let own = p.strip_suffix(".nika").unwrap_or(p);
            let layer: usize = own[1..2].parse().map_err(|_| format!("read `{p}`"))?;
            let calls = (0..4)
                .map(|n| {
                    format!(
                        "  c{n}:\n    invoke: {{ workflow: ./l{}n{n}.nika }}\n",
                        layer + 1
                    )
                })
                .collect::<Vec<_>>()
                .concat();
            let tasks = if layer == 7 {
                "  say:\n    infer: { prompt: hi, max_tokens: 8 }\n".to_owned()
            } else {
                calls
            };
            Ok(format!(
                "nika: {own}\nmodel: mock/echo\n{}tasks:\n{tasks}",
                grants(own)
            ))
        });
        assert_eq!(f.len(), 1, "{} findings", f.len());
        assert_eq!((f[0].code, f[0].task.as_str()), ("NIKA-COMP-001", "top"));
        assert!(
            f[0].detail.contains("exceed 4096 distinct judgments"),
            "{}",
            f[0].detail
        );
    }

    #[test]
    fn effect_containment_is_comp_002() {
        // Parent declares a narrow boundary; the child (no declared
        // permits) INFERS an exec effect — outside the parent's wall.
        let parent = "\
nika: parent
permits:
  net:
    http: [\"api.example.com\"]
tasks:
  audit:
    invoke:
      workflow: \"./child.nika\"
      args: { url: \"https://api.example.com/x\" }
";
        let wf = parse(parent);
        let f = scan_resolved(&wf, "parent.nika", &mut |_| Ok(CHILD_OK.to_owned()));
        assert_eq!(f.len(), 1, "{f:?}");
        assert_eq!(f[0].code, "NIKA-COMP-002");
        assert!(f[0].detail.contains("exec"), "{}", f[0].detail);
    }

    #[test]
    fn contained_child_is_clean_under_declared_parent() {
        let parent = "\
nika: parent
permits:
  exec: [\"echo\"]
tasks:
  audit:
    invoke:
      workflow: \"./child.nika\"
      args: { url: \"https://example.com\" }
";
        let child = "\
nika: child
inputs:
  url: { type: string, required: true }
permits:
  exec: [\"echo\"]
tasks:
  fetch:
    exec: { command: [\"echo\", \"${{ inputs.url }}\"] }
";
        let wf = parse(parent);
        let f = scan_resolved(&wf, "parent.nika", &mut |_| Ok(child.to_owned()));
        assert!(f.is_empty(), "{f:?}");
    }

    /// A child whose `channel:` is computed may post to the webhook, so its network face is
    /// partial. That is no concrete need: a parent that passes `desktop` and grants no network is
    /// not refused, and the run keeps the child inside `parent ∩ child`, which holds no host.
    #[test]
    fn a_child_with_a_computed_channel_asks_no_network_of_its_parent() {
        let child = "\
nika: child
inputs:
  ch: { type: string, required: true }
permits:
  tools: [\"nika:notify\"]
  net: { http: [\"hooks.example.com\"] }
tasks:
  ping:
    invoke:
      tool: \"nika:notify\"
      args: { channel: \"${{ inputs.ch }}\", target: \"https://hooks.example.com/x\", message: hi }
";
        let parent = "\
nika: parent
permits:
  tools: [\"nika:notify\"]
tasks:
  tell:
    invoke: { workflow: \"./child.nika\", args: { ch: desktop } }
";
        let found = scan_resolved(&parse(parent), "parent.nika", &mut |_| Ok(child.to_owned()));
        assert!(found.is_empty(), "{found:?}");
        // The literal webhook is a concrete need: the parent must hold its host.
        let posting = child.replace("${{ inputs.ch }}", "webhook");
        let found = scan_resolved(&parse(parent), "parent.nika", &mut |_| Ok(posting.clone()));
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].code, "NIKA-COMP-002");
        assert!(
            found[0].detail.contains("hooks.example.com"),
            "{}",
            found[0].detail
        );
    }

    /// Spec 02 §Vision inputs · a child's `vision:` file is a read its needs carry, so it is
    /// contained by the parent's read boundary like any other read (spec 14 laws 3/4).
    #[test]
    fn a_childs_vision_file_needs_the_parents_read_grant() {
        let child = "\
nika: child
permits:
  fs: { read: [\"./diagrams/**\"] }
tasks:
  look:
    infer:
      prompt: \"Describe the flow\"
      vision:
        - { source: file, path: \"./diagrams/flow.png\" }
";
        let parent = |read: &str| {
            format!(
                "nika: parent\npermits:\n  fs: {{ read: [\"{read}\"] }}\ntasks:\n  audit:\n    \
                 invoke:\n      workflow: \"./child.nika\"\n"
            )
        };
        let narrow = parse(&parent("./docs/**"));
        let f = scan_resolved(&narrow, "parent.nika", &mut |_| Ok(child.to_owned()));
        assert_eq!(f.len(), 1, "{f:?}");
        assert_eq!(f[0].code, "NIKA-COMP-002");
        assert!(
            f[0].detail.contains("./diagrams/flow.png"),
            "the refusal names the read: {}",
            f[0].detail
        );
        let covering = parse(&parent("./diagrams/**"));
        let f = scan_resolved(&covering, "parent.nika", &mut |_| Ok(child.to_owned()));
        assert!(f.is_empty(), "{f:?}");
    }

    #[test]
    fn undeclared_parent_boundary_is_zero_authority() {
        // F-O8 « absent = zero authority »: no parent permits ⇒ the parent
        // boundary is ∅ (not « no wall »), so the child's concrete exec
        // need exceeds it — containment refuses (law 3's ∩ cuts to zero).
        let wf = parse(&parent_yaml("./child.nika", "{}"));
        let child = "\
nika: child
tasks:
  go:
    exec: { command: [\"rm\", \"-rf\", \"x\"] }
";
        let f = scan_resolved(&wf, "parent.nika", &mut |_| Ok(child.to_owned()));
        assert!(
            f.iter().any(|x| x.code == "NIKA-COMP-002"),
            "absent parent boundary = ∅ → the child's need escapes it: {f:?}"
        );
    }

    #[test]
    fn normalization_makes_dodged_spellings_one_id() {
        assert_eq!(normalize_path("./a/../a/x.yaml"), "a/x.yaml");
        assert_eq!(normalize_path("a/x.yaml"), "a/x.yaml");
        assert_eq!(resolve_relative("dir/p.yaml", "./c.yaml"), "dir/c.yaml");
        assert_eq!(resolve_relative("dir/p.yaml", "../c.yaml"), "c.yaml");
        assert_eq!(resolve_relative("p.yaml", "c.yaml"), "c.yaml");
        assert_eq!(resolve_relative("dir/p.yaml", "/abs/c.yaml"), "/abs/c.yaml");
    }

    /// The emitted⊆registered ratchet, check-only tier: every code this
    /// lane (and its runtime twin) stamps as a STRING must exist in the
    /// vendored canon registry — the same law `spec_code.rs` pins for
    /// `SchemaError` variants.
    #[test]
    fn every_composition_code_is_registered_in_the_canon() {
        let registered: std::collections::BTreeSet<String> = nika_pack::error_codes()
            .into_iter()
            .map(|row| row.code.to_string())
            .collect();
        for code in [
            "NIKA-COMP-001",
            "NIKA-COMP-002",
            "NIKA-COMP-003",
            "NIKA-COMP-004",
            "NIKA-SEC-003", // the run-recursion backstop the dispatch stamps
        ] {
            assert!(
                registered.contains(code),
                "`{code}` is not in the canon registry (spec/05-errors.md SSOT)"
            );
        }
    }

    #[test]
    fn finding_row_is_one_voice() {
        let f = CompositionFinding {
            task: "audit".to_owned(),
            target: "./c.yaml".to_owned(),
            code: "NIKA-COMP-001",
            detail: "cannot read `./c.yaml`".to_owned(),
            span: ByteSpan::new(0, 0),
        };
        let row = f.row();
        assert!(row.starts_with("[NIKA-COMP-001 · composition] task `audit`"));
        assert!(row.ends_with("fix: nika explain NIKA-COMP-001"), "{row}");
    }

    // ─── the composition COST half (the 2026-07-29 finding) ──────────

    /// A child with a priced infer task (the fixture's floor comes from
    /// its OWN check — the assertion is catalog-move-proof).
    const CHILD_PRICED: &str = "\
nika: child
tasks:
  spend:
    infer: { prompt: hi, max_tokens: 1000000, model: \"anthropic/claude-sonnet-5\" }
outputs:
  said: { value: \"${{ tasks.spend.output }}\", type: string }
";

    fn parent_calling(target: &str) -> RawWorkflow {
        parse(&format!(
            "nika: parent\ntasks:\n  call:\n    invoke:\n      workflow: \"{target}\"\n"
        ))
    }

    #[test]
    fn a_priced_child_folds_into_the_parent_envelope() {
        let wf = parent_calling("./child.nika");
        let child_floor = crate::check(&parse(CHILD_PRICED)).cost.min_path_total_usd;
        assert!(child_floor > 0.0, "the fixture prices");
        let report =
            crate::check_composed(&wf, "parent.nika", &mut |_| Ok(CHILD_PRICED.to_owned()));
        assert_eq!(report.cost.composed.len(), 1, "{:?}", report.cost.composed);
        assert_eq!(report.cost.composed[0].task, "call");
        assert_eq!(report.cost.composed[0].target, "./child.nika");
        assert!(
            (report.cost.min_path_total_usd - child_floor).abs() < 1e-12,
            "the parent's floor IS the child's: {} vs {child_floor}",
            report.cost.min_path_total_usd
        );
        assert!(
            !report.cost.has_unbounded,
            "a fully-bounded child bounds the parent too"
        );
        // …and the reader-less `check` stays child-blind BY DESIGN.
        let pure = crate::check(&wf);
        assert!(pure.cost.composed.is_empty());
        assert_eq!(pure.cost.min_path_total_usd, 0.0);
    }

    #[test]
    fn a_grandchild_folds_through_the_child() {
        let middle = "\
nika: middle
tasks:
  call:
    invoke:
      workflow: \"./leaf.nika\"
";
        let wf = parent_calling("./middle.nika");
        let leaf_floor = crate::check(&parse(CHILD_PRICED)).cost.min_path_total_usd;
        let report = crate::check_composed(&wf, "parent.nika", &mut |p| {
            Ok(match p {
                "middle.nika" => middle.to_owned(),
                "leaf.nika" => CHILD_PRICED.to_owned(),
                other => panic!("unexpected read: {other}"),
            })
        });
        assert!(
            (report.cost.min_path_total_usd - leaf_floor).abs() < 1e-12,
            "the grandchild's floor reaches the parent through the child: {}",
            report.cost.min_path_total_usd
        );
    }

    /// C-D3 · a grandchild's paid media reaches the root's envelope
    /// through the child, under the root's calling task: an unpriced voice
    /// two calls deep is listed (and refused at the root's launch under a
    /// cap), never discovered at a nested launch after the root spent.
    #[test]
    fn a_grandchilds_paid_media_folds_through_the_child() {
        let middle = "\
nika: middle
tasks:
  call:
    invoke:
      workflow: \"./leaf.nika\"
";
        let leaf = "\
nika: leaf
permits: { tools: [\"nika:tts_generate\"] }
tasks:
  speak:
    invoke: { tool: \"nika:tts_generate\", args: { provider: openai, text: hi, output_dir: ./out } }
";
        let wf = parent_calling("./middle.nika");
        let report = crate::check_composed(&wf, "parent.nika", &mut |p| {
            Ok(match p {
                "middle.nika" => middle.to_owned(),
                "leaf.nika" => leaf.to_owned(),
                other => panic!("unexpected read: {other}"),
            })
        });
        let media: Vec<(&str, &str, Option<&str>, bool)> = (report.cost.media.iter())
            .map(|m| {
                (
                    m.task.as_str(),
                    m.provider.as_str(),
                    m.model.as_deref(),
                    m.unpriced(),
                )
            })
            .collect();
        assert_eq!(media, [("call", "openai", Some("gpt-4o-mini-tts"), true)]);
    }

    /// The amplification law (§7b's untested row, closed): a call task's
    /// OWN multipliers apply across the wall — `for_each` N calls are
    /// always made (floor ×N) and every retry attempt can re-run the whole
    /// child (ceiling ×N×attempts). A gated call's cheapest path is zero.
    #[test]
    fn the_calling_tasks_multipliers_scale_the_child() {
        let wf = parse(
            "nika: parent\ntasks:\n  call:\n    for_each: { items: [\"a\", \"b\"] }\n    retry: { max_attempts: 3 }\n    invoke:\n      workflow: \"./child.nika\"\n",
        );
        let child = crate::check(&parse(CHILD_PRICED)).cost;
        let report =
            crate::check_composed(&wf, "parent.nika", &mut |_| Ok(CHILD_PRICED.to_owned()));
        assert!(
            (report.cost.min_path_total_usd - 2.0 * child.min_path_total_usd).abs() < 1e-12,
            "2 fanned-out calls, first-try each: {} vs {}",
            report.cost.min_path_total_usd,
            2.0 * child.min_path_total_usd
        );
        assert!(
            (report.cost.bounded_total_usd - 6.0 * child.bounded_total_usd).abs() < 1e-9,
            "2 calls × 3 attempts at worst: {} vs {}",
            report.cost.bounded_total_usd,
            6.0 * child.bounded_total_usd
        );
    }

    /// A gated call contributes zero to the cheapest path; a `for_each`
    /// over an unknown-count source makes the parent unbounded.
    #[test]
    fn a_gated_call_floors_at_zero_and_an_unknown_fanout_unbounds() {
        let gated = parse(
            "nika: parent\ntasks:\n  call:\n    when: ${{ inputs.go == \"yes\" }}\n    invoke:\n      workflow: \"./child.nika\"\n",
        );
        let child = crate::check(&parse(CHILD_PRICED)).cost;
        let report =
            crate::check_composed(&gated, "parent.nika", &mut |_| Ok(CHILD_PRICED.to_owned()));
        assert_eq!(
            report.cost.min_path_total_usd, 0.0,
            "gates closed ⇒ the cheapest path never calls"
        );
        assert!(
            (report.cost.bounded_total_usd - child.bounded_total_usd).abs() < 1e-9,
            "gates open ⇒ one full child at worst"
        );

        let fanned = parse(
            "nika: parent\ntasks:\n  call:\n    for_each: { items: \"${{ tasks.seed.output }}\" }\n    invoke:\n      workflow: \"./child.nika\"\n  seed:\n    exec: { command: [\"echo\", \"[]\"] }\n",
        );
        let report =
            crate::check_composed(&fanned, "parent.nika", &mut |_| Ok(CHILD_PRICED.to_owned()));
        assert!(
            report.cost.has_unbounded,
            "an unknown iteration count makes the call's spend unbounded"
        );
    }

    #[test]
    fn an_unbounded_child_propagates_the_warning() {
        let child = "\
nika: child
tasks:
  spend:
    infer: { prompt: hi, model: \"anthropic/claude-sonnet-5\" }
";
        let wf = parent_calling("./child.nika");
        let report = crate::check_composed(&wf, "parent.nika", &mut |_| Ok(child.to_owned()));
        assert!(
            report.cost.has_unbounded,
            "no max_tokens in the child ⇒ the parent's total is no ceiling"
        );
    }

    #[test]
    fn an_unreadable_child_contributes_nothing_and_comp_001_owns_it() {
        let wf = parent_calling("./ghost.nika");
        let report = crate::check_composed(&wf, "parent.nika", &mut |_| {
            Err("No such file or directory (os error 2)".to_owned())
        });
        assert!(report.cost.composed.is_empty(), "no double report");
        assert!(
            report.composition.iter().any(|f| f.code == "NIKA-COMP-001"),
            "the one voice: {:?}",
            report.composition
        );
    }

    #[test]
    fn a_cyclic_call_graph_neither_hangs_nor_contributes() {
        let a = "\
nika: a
tasks:
  call:
    invoke:
      workflow: \"./b.nika\"
";
        let b = "\
nika: b
tasks:
  call:
    invoke:
      workflow: \"./a.nika\"
";
        let report = crate::check_composed(&parse(a), "a.nika", &mut |p| {
            Ok(match p {
                "a.nika" => a.to_owned(),
                "b.nika" => b.to_owned(),
                other => panic!("unexpected read: {other}"),
            })
        });
        assert!(
            report.cost.composed.iter().all(|c| !c.has_unbounded),
            "no phantom unbounded spend through a cycle: {:?}",
            report.cost.composed
        );
        assert!(
            report.cost.min_path_total_usd == 0.0 && report.cost.bounded_total_usd == 0.0,
            "a cyclic branch adds zero spend (COMP-003 owns the verdict): {}",
            report.cost.min_path_total_usd
        );
        assert!(
            report.composition.iter().any(|f| f.code == "NIKA-COMP-003"),
            "the cycle is named: {:?}",
            report.composition
        );
    }
}
