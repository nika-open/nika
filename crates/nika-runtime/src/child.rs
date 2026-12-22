// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Child-workflow execution — the composition seam (spec `14-composition.md`).
//!
//! A task `invoke: { workflow: <static target>, args: {…} }` executes the
//! child as a NESTED RUN. The runtime owns the laws it can judge locally
//! (the `NIKA-SEC-003` depth backstop · budget/deadline inheritance inputs ·
//! the trace-forest record); the CALLER owns the I/O half through this
//! injected seam (resolve the target, compose a child runtime, run it) —
//! the same shape as every other kernel edge: the L3 runtime stays
//! filesystem-free.
//!
//! The trace forest (law 8): the child keeps its OWN hash-chain; the
//! parent's terminal frame records the child's `{trace_id, chain_head,
//! def_hash, outcome}`. Because every parent frame is itself hash-chained,
//! embedding the child's chain head makes the parent's receipt COMMIT to
//! the child's (law 9 · Merkle composition — a proof of the whole contains
//! a proof of each part).

use std::collections::BTreeMap;
use std::future::Future;
use std::pin::Pin;
use std::time::Duration;

use nika_schema::types::Permits;
use serde_json::Value;

mod announce;

pub(crate) use announce::ChildAnnounce;
pub use announce::announce_trace;

/// The run-recursion bound (`NIKA-SEC-003` · spec `14-composition.md`
/// §errors). Defense in depth: the PRIMARY guard is static acyclicity
/// (`NIKA-COMP-003` at check); this cap refuses fail-closed at run the
/// cases a static checker cannot draw (an embedder that skipped check ·
/// a registry child resolving deeper than its pin promised).
pub const MAX_RUN_DEPTH: u32 = 8;

/// One child-workflow call — everything the parent knows at the call
/// site, handed to the injected [`ChildRunner`]. Built with
/// [`ChildCall::new`] and its builders: a later field breaks no caller.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct ChildCall {
    /// The static target as written (`./child.nika` ·
    /// `registry:owner/name@version`) — check proved it resolvable
    /// (`NIKA-COMP-001`); the runner resolves it relative to the PARENT
    /// workflow's own location.
    pub target: String,
    /// Rendered call args — the child's `inputs:` (spec 14 law 2 · the typed
    /// call). The runner judges each by its declaration before the child
    /// starts: a text is read as `--var` reads it, a number or a boolean
    /// becomes its text where only a text can stand (`1` fits
    /// `{ enum: ["1", "2"] }`), a list or an object never does, and `null`
    /// goes through an input that may be left out.
    pub args: BTreeMap<String, Value>,
    /// The CHILD's nesting depth (root run = 0 · its children = 1 · …).
    /// Already depth-gated by the runtime before the runner is called.
    pub depth: u32,
    /// Parent budget remaining at call time (USD) — the child runs under
    /// `min(parent remaining, child declared)` (law 6). `None` = the
    /// parent run carries no cost budget.
    pub remaining_budget_usd: Option<f64>,
    /// The parent task's `timeout:` budget — the attempt loop already
    /// bounds the WHOLE dispatch with it (a child cannot outlive its
    /// caller: the child future is dropped at the deadline); the runner
    /// may additionally hand it to the child for graceful bounding.
    pub deadline: Option<Duration>,
    /// The caller's effective boundary. The child's own `permits:` are met with
    /// it before any dispatch, and the result is what a further child receives
    /// (law 3/4 · the check-time `NIKA-COMP-002` proof made structural at run). `None`: the
    /// caller declares no block, and the runner hands its child the empty boundary.
    pub parent_permits: Option<Permits>,
    /// The calling run's facts (spec 04 §`run` · law 6): the child serves its
    /// caller's instant and covers its silence. The runner tells them to the
    /// child run ([`crate::Runtime::with_run_facts`]).
    pub run_facts: crate::RunFacts,
    /// How the child stops with its caller: the caller's run token, whose child the child
    /// runs on (the operator's Stop and a changed world reach it), and the reads of a run held
    /// to a standing consent record, which the child's reads are judged against too. The
    /// runner hands the token to [`crate::Runtime::with_cancel`] and the world to the child's
    /// [`crate::RuntimeConfig::with_standing_world`].
    pub stop: ChildStop,
}

/// How a child run stops with its caller ([`ChildCall::stop`]).
#[derive(Debug, Clone, Default)]
#[non_exhaustive]
pub struct ChildStop {
    /// A child of the caller's run token. `None` = the caller runs with none.
    pub run: Option<nika_types::cancel::CancelCtx>,
    /// The reads of the caller's run under a standing consent record. `None` = no record.
    pub world: Option<nika_builtin::StandingWorld>,
}

impl ChildCall {
    /// A call of `target` with its rendered `args`, at nesting `depth`, with no budget, no
    /// deadline, no parent permits, the default run facts and no stop.
    #[must_use]
    pub fn new(target: impl Into<String>, args: BTreeMap<String, Value>, depth: u32) -> Self {
        Self {
            target: target.into(),
            args,
            depth,
            remaining_budget_usd: None,
            deadline: None,
            parent_permits: None,
            run_facts: crate::RunFacts::default(),
            stop: ChildStop::default(),
        }
    }

    /// The parent's remaining budget (USD).
    #[must_use]
    pub fn with_remaining_budget_usd(mut self, remaining: Option<f64>) -> Self {
        self.remaining_budget_usd = remaining;
        self
    }

    /// The parent task's `timeout:` budget.
    #[must_use]
    pub fn with_deadline(mut self, deadline: Option<Duration>) -> Self {
        self.deadline = deadline;
        self
    }

    /// The caller's effective boundary (see [`crate::Runtime::with_parent_permits`]).
    #[must_use]
    pub fn with_parent_permits(mut self, permits: Option<Permits>) -> Self {
        self.parent_permits = permits;
        self
    }

    /// The calling run's facts.
    #[must_use]
    pub fn with_run_facts(mut self, facts: crate::RunFacts) -> Self {
        self.run_facts = facts;
        self
    }

    /// How the child stops with its caller.
    #[must_use]
    pub fn with_stop(mut self, stop: ChildStop) -> Self {
        self.stop = stop;
        self
    }
}

/// What the parent records about a finished child run — the trace-forest
/// row (law 8) + the receipt commitment (law 9).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[non_exhaustive]
pub struct ChildRunSummary {
    /// The target as written at the call site.
    pub target: String,
    /// The child's trace identity (the runner's trace file stem / run id).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trace_id: Option<String>,
    /// The head of the child's OWN hash-chain — embedding it in the
    /// parent's (chained) frame is the Merkle commitment of law 9.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chain_head: Option<String>,
    /// The child definition's content hash (the source bytes the child
    /// run was launched from). The SEMANTIC identity (canonical Semantic
    /// IR · law 10) is W6's — this is the honest pre-W6 anchor.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub def_hash: Option<String>,
    /// The child run's terminal class — `success` | `failure`.
    pub outcome: String,
}

impl ChildRunSummary {
    /// Construct a summary row (INV-019 · `#[non_exhaustive]` structs
    /// ship a constructor). `ok` folds to the closed outcome vocabulary.
    #[must_use]
    pub fn new(
        target: impl Into<String>,
        ok: bool,
        (trace_id, chain_head, def_hash): (Option<String>, Option<String>, Option<String>),
    ) -> Self {
        Self {
            target: target.into(),
            trace_id,
            chain_head,
            def_hash,
            outcome: if ok { "success" } else { "failure" }.to_owned(),
        }
    }

    /// The frame value the settle pass emits under `child`.
    #[must_use]
    pub fn json(&self) -> Value {
        serde_json::to_value(self).unwrap_or(Value::Null)
    }
}

/// A finished child run, as the runner reports it.
#[derive(Debug, Clone)]
pub struct ChildOutcome {
    /// Whether the child run settled green.
    pub ok: bool,
    /// The child's typed `outputs:` map — the parent task's value
    /// (spec 14 law 2 · the child's outputs fit the parent's `returns:`).
    pub outputs: BTreeMap<String, Value>,
    /// The child run's total metered spend — the parent ledger debits it
    /// (law 5/6 · resources summed · one count, attributed to the call).
    pub cost_usd: Option<f64>,
    /// How many of the child run's calls spent outside `cost_usd` (its
    /// settlement's `unpriced_calls` · C-D3): the parent ledger counts them,
    /// so the parent never settles `priced` over a child's unknown spend.
    pub unpriced_calls: u32,
    /// The trace-forest row (absent when the runner kept no trace —
    /// e.g. a hermetic test runner).
    pub trace: Option<ChildRunSummary>,
    /// The child's failure surface when `ok == false` — `(code, message)`
    /// of the FIRST terminal failure (the child's own spec-plane code).
    pub failure: Option<(String, String)>,
    /// The operator's Stop ended the child: no task of it failed by itself. The caller's
    /// task settles `cancelled`, with the child's spend: no retry, no `on_error:`, and its
    /// siblings at work finish. `false` for any other end, a changed world's included.
    pub stopped: bool,
    /// SKELETON (child-depth prompt pause), wired in the integration window. The pause a
    /// child run raised when a `nika:prompt` gate blocked inside it: the
    /// runner carries the child's [`crate::pause::WorkflowPause`] out here
    /// (its `task` already namespaced `<child-path>:<task>` via
    /// [`crate::pause::WorkflowPause::nested`]) so the parent can re-raise it
    /// as a run-level pause instead of folding it to a failure. `None` when
    /// the child did not pause. Always `None` today — the re-raise is not yet
    /// wired (a child prompt still fails `NIKA-BUILTIN-PROMPT-001`).
    pub paused: Option<crate::pause::WorkflowPause>,
}

/// A composition refusal from the runner — the run-side voice of the
/// check-time `NIKA-COMP` findings (the skills `NIKA-AGENT-003/004`
/// dual-surface precedent: check refuses first; this path fires for an
/// embedder that skipped the contract — fail the task loudly).
#[derive(Debug, Clone)]
pub struct ChildRunRefusal {
    /// The spec-plane code (`NIKA-COMP-001` unresolvable · `NIKA-COMP-002`
    /// containment · `NIKA-COMP-004` typed-call · `NIKA-SEC-003` depth).
    pub code: String,
    /// The human detail (names the exact repair).
    pub message: String,
}

/// The child-execution seam — implemented by the CALLER (the CLI's
/// production composer · a hermetic mock in tests). Dyn-compatible by
/// construction (boxed future) so the runtime can hold it type-erased:
/// a generic child runtime would recurse the `Runtime` type parameters.
///
/// The future is deliberately NOT `Send`: a nested run drives
/// [`crate::Runtime::run`], whose future holds the `&mut dyn Stamper` /
/// `&mut dyn EventSink` seams (erased without auto-trait bounds), and
/// every run executes on a current-thread executor by design (the CLI's
/// `block_on`). A multi-threaded embedder adds a `Send` lane the day it
/// exists — never speculatively.
pub trait ChildRunner: Send + Sync {
    /// Execute one child call to completion (or refusal).
    ///
    /// The runtime has ALREADY gated the depth (`MAX_RUN_DEPTH` ·
    /// fail-closed `NIKA-SEC-003`) and rendered the args; the runner
    /// resolves + parses + checks + runs the child, composing budgets
    /// (`min(remaining, declared)`), permits (`child ∩ parent`) and the
    /// child's own trace sink. Once that trace opens, the runner names it
    /// with [`announce_trace`], so a `for_each:` iteration the batch
    /// abandons still cites it (NIK-385).
    fn run_child<'a>(
        &'a self,
        call: ChildCall,
    ) -> Pin<Box<dyn Future<Output = Result<ChildOutcome, ChildRunRefusal>> + 'a>>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summary_json_carries_the_forest_row() {
        let s = ChildRunSummary::new(
            "./child.nika",
            true,
            (
                Some("run-1".to_owned()),
                Some("abc123".to_owned()),
                Some("deadbeef".to_owned()),
            ),
        );
        let v = s.json();
        assert_eq!(v["target"], "./child.nika");
        assert_eq!(v["chain_head"], "abc123");
        assert_eq!(v["outcome"], "success");
    }

    #[test]
    fn summary_json_omits_absent_fields() {
        let s = ChildRunSummary::new("t", false, (None, None, None));
        let v = s.json();
        assert!(v.get("chain_head").is_none(), "{v}");
        assert!(v.get("trace_id").is_none(), "{v}");
    }
}
