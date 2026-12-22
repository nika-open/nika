// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A seat's turn stopped at the task's `timeout:` instead of dropped with its attempt.
//!
//! Each task's attempts carry ONE [`HarnessStop`] (`DispatchCtx::seat_stop`), which the agent
//! verb's seat path puts on its session request. When the timer wins, the stop is asked:
//!
//! - no seat serves a turn under it (every other verb, a route that is not a seat, a seat still
//!   opening its session or between two attempts): the attempt is dropped at once, as before;
//! - a seat serves one: the SAME attempt future is polled for at most [`HarnessStop::GRACE`] on
//!   the run's clock, while the seat calls the turn off, closes its session and fails the
//!   attempt with the turn's text. Once the stop is asked the attempt loop never retries or
//!   backs off (the budget is spent). The grace passing drops the attempt, as before.
//!
//! Either way the task fails with the one timeout record its budget builds (same code, same
//! message, never retryable): a stopped seat task only adds what the handed-back failure's
//! details hold of its turn, `partial_output` (the turn's text, or during a repair the first
//! turn's message) and `stop_reason`, and the spend that failure carries ([`counted`]): the
//! counts the stopped turn reported, one call of the seat's, unpriced for the reason it gave.
//! Under `images:`, the record also names each image the task received that no save wrote
//! ([`name_kept_images`]), handed back or not: its bytes are kept, and they were paid for.
//! The details were masked with the failure at dispatch, and the run's redacting sink masks the
//! record again. So a task stopped at its `timeout:` ends at most [`HarnessStop::GRACE`] after
//! it.

use nika_kernel::ai::harness::HarnessStop;
use nika_kernel::clock::ClockDyn;
use nika_schema::raw::RawAction;
use nika_verb_agent::AgentEvent;
use serde_json::{Map, Value, json};

use crate::agent_events::StampedAgentEvent;
use crate::dispatch::{DispatchOk, FailedDispatch};
use crate::task::{FailedOutcome, TIMEOUT_CODE};

/// What a stopped seat turn's failure keeps on the task's timeout record.
const KEPT: [&str; 2] = ["partial_output", "stop_reason"];

/// Ask the task's stop; when a seat serves a turn under it, poll `attempts` for at most the
/// stop's grace. The attempt's own result when it ends in that time, `None` otherwise.
pub(super) async fn seat_grace<F, K>(
    clock: &K,
    attempts: F,
    seat_stop: &HarnessStop,
) -> Option<Result<DispatchOk, FailedOutcome>>
where
    F: Future<Output = Result<DispatchOk, FailedOutcome>> + Unpin,
    K: ClockDyn,
{
    if !seat_stop.request() {
        return None;
    }
    let grace = std::pin::pin!(clock.sleep(HarnessStop::GRACE));
    match futures_util::future::select(attempts, grace).await {
        futures_util::future::Either::Left((result, _)) => Some(result),
        futures_util::future::Either::Right(((), _)) => None,
    }
}

/// A failed attempt once the task's stop was asked: the stop spent the budget, so the attempt
/// loop never retries it or backs off, whatever the task's `retry:` names.
pub(super) fn spent(mut failed: FailedDispatch, seat_stop: &HarnessStop) -> FailedDispatch {
    failed.retry_forbidden |= seat_stop.is_requested();
    failed
}

/// The timeout record's details: the `mcp:` call the attempt's drop stopped, and what the
/// failure a stopped seat turn handed back keeps of the turn. `None` when neither holds any.
pub(super) fn timeout_details(
    stopped_call: Option<Value>,
    handed_back: Option<&Result<DispatchOk, FailedOutcome>>,
) -> Option<Value> {
    let mut details = Map::new();
    if let Some(call) = stopped_call {
        details.insert("stopped_call".to_owned(), call);
    }
    if let Some(Err(failed)) = handed_back
        && let Some(turn) = &failed.record.details
    {
        for key in KEPT {
            if let Some(value) = turn.get(key) {
                details.insert(key.to_owned(), value.clone());
            }
        }
    }
    (!details.is_empty()).then_some(Value::Object(details))
}

/// Name, on the timeout failure of a task that declares `images:`, each image of `events` whose
/// bytes the run keeps and no `save:` wrote (#2484), at `images` and in its message: the keys of
/// an `.output` image, and the blob that holds the bytes. Any other outcome is unchanged.
pub(super) fn name_kept_images(
    outcome: &mut Result<DispatchOk, FailedOutcome>,
    action: &RawAction,
    events: &[StampedAgentEvent],
) {
    let declared = matches!(action, RawAction::Agent(agent) if agent.images.is_some());
    let failed = match outcome {
        Err(failed) if declared && failed.record.code == TIMEOUT_CODE => failed,
        _ => return,
    };
    let (mut rows, mut words) = (Vec::new(), Vec::new());
    for stamped in events {
        if let AgentEvent::HarnessImageObserved { image } = &stamped.event
            && image.saved_path.is_none()
            && let Some(blob) = &image.stored_blob
        {
            rows.push(json!({"sha256": image.sha256, "mime_type": blob.mime_type,
                "size_bytes": blob.size, "blob": blob.hash}));
            words.push(format!(
                "{}, {} bytes, blob {}",
                blob.mime_type, blob.size, blob.hash
            ));
        }
    }
    if !rows.is_empty() {
        let named = format!(" · received and kept, not saved: {}", words.join("; "));
        failed.record.message.push_str(&named);
        (failed.record.details.get_or_insert_default())
            .insert("images".to_owned(), Value::Array(rows));
    }
}

/// The timeout record of a task whose stopped seat turn was handed back, with that turn's spend
/// and lane: the usage, the cost and why it is unpriced, which the attempt loop already folded
/// into the handed-back failure, and the route it rode, which the terminal names. A record whose
/// attempt was dropped (no turn handed back) keeps none.
pub(super) fn counted(
    mut timeout: FailedOutcome,
    handed_back: Option<Result<DispatchOk, FailedOutcome>>,
) -> FailedOutcome {
    if let Some(Err(turn)) = handed_back {
        timeout.usage = turn.usage;
        timeout.cost_usd = turn.cost_usd;
        timeout.cost_unpriced = turn.cost_unpriced;
        timeout.access = turn.access;
    }
    timeout
}
