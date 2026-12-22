// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A run held to a standing consent record that a changed world stopped (spec 10, standing
//! consent (b) · spec 13 `world_changed`).
//!
//! Once a read after a gate passed on the record found the world the record bound changed,
//! the record's latch cancels the run's own token: no task, attempt or fan-out item starts, an
//! `mcp:` call under way is stopped, and every builtin call is refused. In-flight work
//! completes and is counted. A started task whose verb that read or the stop refused, or the
//! stop stopped, settles `failure` · `verb_error` with `NIKA-SEC-010`, never cancelled, and
//! neither `on_error` nor `retry:` applies to it. The tasks that had not started settle
//! `cancelled` · `world_changed` at the wave boundary.

use nika_dataflow::TaskErrorRecord;

use crate::Runtime;
use crate::task::{FailedOutcome, RunResult, SettleAs};

/// The code a run a changed world stopped carries (spec 05 · `approval.world_changed`).
pub(crate) const WORLD_CHANGED_CODE: &str = "NIKA-SEC-010";

impl<S, T, H, P, D, C> Runtime<S, T, H, P, D, C> {
    /// Why the run stops, once a read after a gate passed on a standing consent record found
    /// the world the record bound changed. `None` while it agrees, or when no record holds the
    /// run.
    pub(crate) fn world_changed(&self) -> Option<String> {
        (self.config.standing_world.as_ref()).and_then(nika_builtin::StandingWorld::changed)
    }

    /// Whether the operator's Stop reached the run: its own token, or the one a record's latch
    /// cancels.
    pub(crate) fn stop_asked(&self) -> bool {
        (self.cancel.as_ref()).is_some_and(nika_error::CancelCtx::is_cancelled)
    }

    /// The attempt a stopped run keeps from going out. A changed world keeps back any attempt:
    /// a retry after its backoff, or the first attempt of a task the wave pulled before the
    /// stop. The operator's Stop keeps back every attempt but the first (#2529): work the wave
    /// admitted before it still starts (spec 13 `cancelled` · `operator`). The retry its
    /// backoff announced is not counted, and the child run the last attempt ran rides the
    /// stopped outcome instead. `None` while the run goes on.
    pub(crate) fn stopped_before(
        &self,
        attempt: u32,
        retries: &mut Vec<crate::task::RetryStamp>,
        spent: (Option<f64>, Option<nika_types::cost::UnpricedReason>),
    ) -> Option<FailedOutcome> {
        let withheld = match self.world_changed() {
            Some(why) => attempt_not_dispatched(&why, spent),
            None if attempt > 1 && self.stop_asked() => retry_withheld(spent),
            None => return None,
        };
        let child = (attempt > 1)
            .then(|| retries.pop())
            .flatten()
            .and_then(|retry| retry.child);
        Some(withheld.with_child(child))
    }

    /// The kept unwinds a stop settles (a copy, the lock released at once).
    pub(crate) fn kept_unwinds(&self) -> std::collections::BTreeSet<String> {
        (self.unwinds_kept.lock()).map_or_else(
            |_| std::collections::BTreeSet::default(),
            |kept| kept.clone(),
        )
    }

    /// Whether a changed world stopped the run ([`Self::world_changed`] without its reason).
    pub(crate) fn world_stopped(&self) -> bool {
        (self.config.standing_world.as_ref()).is_some_and(nika_builtin::StandingWorld::has_changed)
    }
}

/// Whether `error` is the refusal a builtin answers once the run is latched, or the refusal of
/// the read that found the world changed (`NIKA-SEC-010` · `approval.world_changed`).
pub(crate) fn is_world_refusal(error: &TaskErrorRecord) -> bool {
    error.code == WORLD_CHANGED_CODE && error.message.contains("approval.world_changed")
}

/// A refused task's failure, with no `on_error:` applied: the task fails with its own error.
pub(crate) fn failed_without_armor(failed: FailedOutcome) -> RunResult {
    RunResult::Failed {
        error: failed.record,
        cost_usd: failed.cost_usd,
        cost_unpriced: failed.cost_unpriced,
        access: failed.access,
        access_refused: failed.access_refused,
        child: failed.child,
    }
}

/// The attempt a run a changed world stopped never dispatches: the stop stopped its task,
/// which fails `NIKA-SEC-010` ([`settle_under_the_stop`]), with what its earlier attempts
/// spent.
pub(crate) fn attempt_not_dispatched(
    why: &str,
    (cost_usd, cost_unpriced): (Option<f64>, Option<nika_types::cost::UnpricedReason>),
) -> FailedOutcome {
    let record = TaskErrorRecord::new(
        WORLD_CHANGED_CODE,
        format!("approval.world_changed · {why} · the run stopped before this attempt"),
        false,
    );
    FailedOutcome::new(record, cost_usd, cost_unpriced, None).with_operator_cancelled(true)
}

/// The retry the operator's Stop kept from going out: operator control, never an authored
/// error, with what the task's earlier attempts spent.
fn retry_withheld(
    (cost_usd, cost_unpriced): (Option<f64>, Option<nika_types::cost::UnpricedReason>),
) -> FailedOutcome {
    let record = TaskErrorRecord::new(
        "NIKA-CANCEL-001",
        "cancelled by the operator before the next attempt could start",
        false,
    );
    FailedOutcome::new(record, cost_usd, cost_unpriced, None).with_operator_cancelled(true)
}

/// The note of a fan-out the stop stopped: the world's, or the operator's.
pub(crate) fn fan_out_stop_note(world: bool) -> String {
    if world {
        "for_each · stopped · the world a standing consent record bound changed".to_owned()
    } else {
        "for_each · cancelled by the operator".to_owned()
    }
}

/// The error a started task the stop stopped carries, keeping what the stop recorded of the
/// call it stopped (`stopped_call`).
fn stopped_error(why: &str, stopped: &TaskErrorRecord) -> TaskErrorRecord {
    let mut error = TaskErrorRecord::new(
        WORLD_CHANGED_CODE,
        format!(
            "approval.world_changed · {why} · a standing consent record let a gate through and \
             the world it bound changed since: the run stopped this task"
        ),
        false,
    );
    error.details.clone_from(&stopped.details);
    error
}

/// A ran task under a stopped run: the stop's control becomes the task's failure. A task the
/// stop stopped (an `mcp:` call, a fan-out, an agent loop) fails with `NIKA-SEC-010`; a task
/// whose own failure the stop kept from `on_error` and `retry:` fails with its own error. A
/// task that completed keeps its outcome: in-flight work is counted.
pub(crate) fn settle_under_the_stop(settle: &mut SettleAs, why: &str) {
    let SettleAs::Ran(ran) = settle else {
        return;
    };
    let RunResult::OperatorCancelled(stopped) = &ran.result else {
        return;
    };
    let error = if stopped.operator_cancelled {
        stopped_error(why, &stopped.record)
    } else {
        stopped.record.clone()
    };
    ran.result = RunResult::Failed {
        error,
        cost_usd: stopped.cost_usd,
        cost_unpriced: stopped.cost_unpriced,
        access: stopped.access.clone(),
        access_refused: stopped.access_refused.clone(),
        child: stopped.child.clone(),
    };
}
