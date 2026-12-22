// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The `invoke: workflow:` dispatch arm — the composition lane's
//! runtime half (spec `14-composition.md`), split from `dispatch.rs`
//! at the 1500-LOC file cap (the settle/task split precedent). The
//! router lives in [`crate::Runtime::dispatch`]; the laws judged here
//! are the module doc of [`crate::child`].

use crate::errors::RuntimeError;
use nika_kernel::ai::provider::{ProviderInferDyn, ProviderMeta};
use nika_kernel::ai::tool_defs::ToolDefinitionProviderDyn;
use nika_kernel::http::HttpPostDyn;
use nika_kernel::process::ShellRunDyn;
use nika_kernel::tool_executor::ToolExecuteDyn;
use serde_json::Value;

use crate::Runtime;
use crate::dispatch::{DispatchOk, Dispatched, FailedDispatch};
use crate::expr::{self, Scope};
use crate::record::TaskErrorRecord;

/// What a refused argument adds on a rehearsal: a real answer could have fitted.
const MOCK_ANSWER: &str = " · this run answers with a mock model, whose text does not follow a \
     type: give the task a `returns:` or rehearse with a real model";

impl<S, T, H, P, D, C> Runtime<S, T, H, P, D, C>
where
    S: ShellRunDyn + Sync,
    T: ToolExecuteDyn,
    H: HttpPostDyn + Send + Sync + 'static,
    P: ProviderInferDyn + ProviderMeta,
    D: ToolDefinitionProviderDyn,
{
    /// Dispatch an `invoke: workflow:` call — the composition lane
    /// (spec `14-composition.md`). The laws judged HERE, before the
    /// injected [`crate::child::ChildRunner`] runs the child:
    ///
    /// - **depth** (`NIKA-SEC-003` · fail-closed) — the runtime backstop
    ///   behind static acyclicity; refused BEFORE any I/O.
    /// - **budget input** (law 6) — the ledger's remaining USD rides the
    ///   call; the runner composes `min(remaining, child declared)`.
    /// - **deadline** (law 6) — the attempt loop already bounds this
    ///   whole dispatch with the task's `timeout:` (a child cannot
    ///   outlive its caller); the deadline also rides the call.
    /// - **authority input** (laws 3/4) — the caller's effective boundary
    ///   rides the call; the runner intersects the child's into it, and the
    ///   result is the boundary the child hands further down.
    /// - **trace forest** (law 8) + **receipt commit** (law 9) — the
    ///   returned child summary rides the parent's terminal frame, which
    ///   is itself hash-chained: the parent's receipt commits to the
    ///   child's chain head.
    /// - **stack** — the child run is created, polled and destroyed on
    ///   this same thread with a guaranteed stack
    ///   ([`nika_runtime_laws::stack::grown`]): the depth law, not the
    ///   caller's native stack, bounds nesting.
    pub(crate) async fn dispatch_workflow_call(
        &self,
        task: &str,
        target: &nika_schema::source::Spanned<String>,
        raw_args: Option<&nika_schema::source::Spanned<Value>>,
        scope: &Scope<'_>,
        (deadline, child_budget, run_start): (
            Option<std::time::Duration>,
            Option<f64>,
            nika_kernel::tool_executor::ToolRunStart,
        ),
        contract: Option<&crate::contract::TaskContract<'_>>,
    ) -> Dispatched {
        let note = format!("invoke · workflow:{}", target.value);
        // Depth gate FIRST — fail-closed, before the runner, before I/O.
        let child_depth = self.run_depth.saturating_add(1);
        if child_depth > crate::child::MAX_RUN_DEPTH {
            return Dispatched::comp_refusal(
                &note,
                "NIKA-SEC-003",
                format!(
                    "nested-run depth {child_depth} exceeds the run-recursion bound \
                     ({max}) — the static call graph is acyclic by check \
                     (NIKA-COMP-003); this backstop refuses what a static checker \
                     cannot draw (spec 14 §errors)",
                    max = crate::child::MAX_RUN_DEPTH
                ),
            );
        }
        let Some(runner) = self.child_runner.as_ref() else {
            return Dispatched::comp_refusal(
                &note,
                "NIKA-COMP-001",
                format!(
                    "no child-workflow surface is composed on this runtime — \
                     `workflow: {}` cannot resolve here (the composer injects the \
                     runner via with_child_runner; spec 14 §the form)",
                    target.value
                ),
            );
        };
        // Render `args:` (they MAY carry `${{ }}` — the target may not).
        let args = match raw_args {
            None => serde_json::Map::new(),
            Some(a) => match expr::render_json(&a.value, scope) {
                Ok(Value::Object(map)) => map,
                Ok(_) => {
                    return Dispatched::comp_refusal(
                        &note,
                        "NIKA-COMP-004",
                        "`invoke.args` must render to an object — the child's typed \
                         `vars:` inputs (spec 14 law 2)"
                            .to_owned(),
                    );
                }
                Err(err) => return Dispatched::template_err(&note, &RuntimeError::from(err)),
            },
        };
        // The child serves this run's instant (spec 04 §`run`): the facts as this run opened
        // with them, at its opening stamp.
        let facts = (self.run_facts)
            .resolved(nika_types::timestamp::Timestamp::from_unix_ns(
                run_start.unix_ns(),
            ))
            .told();
        let call = crate::child::ChildCall::new(
            target.value.clone(),
            args.into_iter().collect(),
            child_depth,
        )
        .with_remaining_budget_usd(child_budget)
        .with_deadline(deadline)
        .with_parent_permits(scope.permits().cloned())
        .with_run_facts(facts)
        // The child stops with this run: the operator's Stop and a changed world reach it.
        .with_stop(crate::child::ChildStop {
            run: self
                .cancel
                .as_ref()
                .map(nika_types::cancel::CancelCtx::child),
            world: self.config.standing_world.clone(),
        });
        match nika_runtime_laws::stack::grown(|| runner.run_child(call)).await {
            Ok(out) => Self::settle_child_outcome(&note, &target.value, out, contract),
            Err(refusal) => {
                let mock = refusal.code == "NIKA-COMP-004"
                    && nika_catalog::is_mock_model(self.infer.default_model());
                let hint = if mock { MOCK_ANSWER } else { "" };
                Dispatched::comp_refusal(
                    &note,
                    &refusal.code,
                    format!("task `{task}` · {}{hint}", refusal.message),
                )
            }
        }
    }

    /// The parent's `returns:` refused a child that ran and billed: the failure
    /// keeps what the child spent and its row (laws 5/6/8), as a refused tool
    /// call keeps its spend.
    fn child_refused_by_returns(
        note: &str,
        err: &RuntimeError,
        out: crate::child::ChildOutcome,
        cost_source: Option<String>,
    ) -> Dispatched {
        let mut refused = Dispatched::template_err(note, err);
        if let Err(failed) = &mut refused.result {
            failed.cost_usd = out.cost_usd;
            failed.cost_source = cost_source;
            failed.unpriced_inner_calls = out.unpriced_calls;
            failed.child = out.trace.map(Box::new);
        }
        refused
    }

    /// Fold a finished child run into the dispatch outcome — the value
    /// is the child's typed `outputs:` object (law 2 · the parent's
    /// `returns:` contract fits it downstream in the SAME pipeline as
    /// every verb); the spend debits the parent ledger (laws 5/6); the
    /// summary rides to the terminal frame (laws 8/9).
    fn settle_child_outcome(
        note: &str,
        target: &str,
        mut out: crate::child::ChildOutcome,
        contract: Option<&crate::contract::TaskContract<'_>>,
    ) -> Dispatched {
        let cost_source = out.cost_usd.is_some().then(|| format!("workflow:{target}"));
        // SKELETON (child-depth prompt pause), wired in the window: a child that paused on a
        // `nika:prompt` gate (`out.paused`) re-raises as the dispatch's own
        // pause, not a failure — e.g. a `Dispatched::child_pause(note, pause)`
        // arm the parent run collects into `RunOutcome.paused`, so the run
        // pauses at any depth and `--resume --answer <child-path>:<task>=…`
        // binds into the child. `out.paused` is always `None` today.
        if out.ok {
            let value = Value::Object(std::mem::take(&mut out.outputs).into_iter().collect());
            // Law 2, run half — the child's outputs fit the parent's
            // `returns:` (the SAME judgment every verb clears ·
            // NIKA-TYPE-101). The check proved it statically for the
            // DECLARED types; this covers the child's untyped outputs.
            if let Some(c) = contract
                && let Err(err) = c.check_fit(note, &value)
            {
                return Self::child_refused_by_returns(note, &err, out, cost_source);
            }
            let mut ok = DispatchOk {
                access: None,
                value,
                tokens: None,
                warning: None,
                child: out.trace.map(Box::new),
                cost_usd: out.cost_usd,
                cost_source,
                cost_unpriced: None,
                unpriced_inner_calls: out.unpriced_calls,
                // F-P6 · the child's OWN trace attests its steps (spec 14
                // law 9) — the call itself fires no exec/tool bytes.
                commit: None,
                // The child's own frames carry its metered calls' splits.
                usage: None,
            };
            // Belt: a runner that kept no trace still records the
            // outcome class (the forest row is check≡run material).
            if ok.child.is_none() {
                ok.child = Some(Box::new(crate::child::ChildRunSummary::new(
                    target,
                    true,
                    (None, None, None),
                )));
            }
            return Dispatched {
                note: note.to_owned(),
                result: Ok(ok),
            };
        }
        let (code, message) = child_failure(out.failure);
        // The message keeps the child's trace id and chain head that a reader
        // already follows; the typed `child` row below carries the same facts
        // for tools (spec 14 law 8).
        let trace_note = out
            .trace
            .as_ref()
            .map(|t| {
                format!(
                    " · child trace {} · chain head {}",
                    t.trace_id.as_deref().unwrap_or("(none)"),
                    t.chain_head.as_deref().unwrap_or("(none)")
                )
            })
            .unwrap_or_default();
        Dispatched {
            note: note.to_owned(),
            result: Err(FailedDispatch {
                operator_cancelled: out.stopped,
                access_refused: None,
                record: ended_child(target, (code, message), &trace_note, out.stopped),
                retry_forbidden: false,
                cost_usd: out.cost_usd,
                cost_source,
                cost_unpriced: None,
                unpriced_inner_calls: out.unpriced_calls,
                evidence: None, // F-P6 · the child's own trace attests its steps.
                // The child's own frames carry its metered calls' splits.
                usage: None,
                access: None,
                served_nothing: None, // a child runs no route of a list
                // spec 14 law 8 · the failed child rides the same typed row a
                // success does (`outcome: "failure"`), not a text note.
                child: out.trace.clone().map(Box::new),
            }),
        }
    }
}

/// What to do about a question a child asks: the run does not pause for it, so the answers the
/// question names on its own, `--answer` and `--resume`, bind to nothing in the caller (#2452).
const ASK_IN_THE_CALLER: &str = "a run does not pause for a question its child asks: take it out \
                                 of the child, or give it a `default:`, and ask it in the workflow \
                                 that calls the child, before the call, \
                                 which then runs on the answer";

/// The code and the message a failed child gives its caller. An unanswered question keeps the
/// task and the cause it names, and says what this run can do about it.
fn child_failure(failure: Option<(String, String)>) -> (String, String) {
    let Some((code, message)) = failure else {
        return (
            "NIKA-COMP-001".to_owned(),
            "child run failed without a failure surface".to_owned(),
        );
    };
    if code != "NIKA-BUILTIN-PROMPT-001" || message.contains(ASK_IN_THE_CALLER) {
        return (code, message);
    }
    let cause = message
        .split_once(" · pre-answer with ")
        .map_or(message.as_str(), |(cause, _)| cause);
    let message = format!("{cause} · {ASK_IN_THE_CALLER}");
    (code, message)
}

use std::sync::Arc;

impl<S, T, H, P, D, C> Runtime<S, T, H, P, D, C> {
    /// Inject the child-workflow execution seam (spec 14 · composition).
    /// The runner owns the I/O half of a nested run (resolve · parse ·
    /// check · compose · run); the runtime keeps the laws it can judge
    /// locally (depth gate · budget/deadline inputs · the trace-forest
    /// record). Absent (default), an `invoke: workflow:` task fails
    /// loudly with the composition code — never a silent no-op.
    #[must_use]
    pub fn with_child_runner(mut self, runner: Arc<dyn crate::child::ChildRunner>) -> Self {
        self.child_runner = Some(runner);
        self
    }

    /// Declare THIS run's nesting depth (root = 0). The composer sets
    /// `parent depth + 1` on each child runtime so the fail-closed
    /// [`crate::child::MAX_RUN_DEPTH`] gate (`NIKA-SEC-003`) sees the truth.
    #[must_use]
    pub fn with_run_depth(mut self, depth: u32) -> Self {
        self.run_depth = depth;
        self
    }
}

/// The error of a child run that did not succeed: the child's own, or the operator's Stop when
/// that is what ended it, control and never the child's failure (spec 13 `cancelled` ·
/// `operator`).
fn ended_child(
    target: &str,
    (code, message): (String, String),
    trace_note: &str,
    stopped: bool,
) -> TaskErrorRecord {
    if stopped {
        let ended = format!("child workflow `{target}` was cancelled by the operator{trace_note}");
        return TaskErrorRecord::new("NIKA-CANCEL-001", ended, false);
    }
    let ended = format!("child workflow `{target}` failed: {message}{trace_note}");
    TaskErrorRecord::new(code, ended, false)
}

#[cfg(test)]
mod tests;
