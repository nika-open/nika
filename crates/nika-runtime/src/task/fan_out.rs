// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! `for_each:` fan-out (spec 03) — collection resolve, completion-order
//! collection, input-order fold. Dispatch (`run_fan_out` · `run_iteration`)
//! stays in the parent.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::Duration;

use futures_util::StreamExt;
use nika_schema::raw::ForEachValue;
use serde_json::Value;

use super::{RanTask, RetryStamp, RunResult, SettleAs, VAR_TYPE_CODE, runtime_error_record};
use crate::bags::ValueBags;
use crate::errors::RuntimeError;
use crate::expr::{self, Scope};
use crate::record::TaskErrorRecord;
use crate::usage::UsageSplit;

/// Collection over item-free boundary bindings. Empty → `skipped`. A
/// collection longer than `max_items` → refused before the first item
/// (#1510).
pub(super) fn resolve_fan_out_items(
    collection: &ForEachValue,
    max_items: Option<u32>,
    boundary_with: &BTreeMap<String, Value>,
    bags: ValueBags<'_>,
) -> Result<Vec<Value>, Box<SettleAs>> {
    let empty_records = BTreeMap::new();
    let scope =
        (bags.scope(&empty_records)).with_task_context(Some(boundary_with), None, None, None);
    let items = resolve_collection(collection, max_items, &scope)?;
    if items.is_empty() {
        return Err(Box::new(SettleAs::SkippedGate {
            note: "for_each · empty collection",
            expr: None,
        }));
    }
    Ok(items)
}

/// Per-iteration results reduced in INPUT order (spec 03 §null-at-index).
pub(super) struct FanOutAccum {
    pub(super) outputs: Vec<Value>,
    pub(super) retries: Vec<RetryStamp>,
    pub(super) agent_events: Vec<crate::agent_events::StampedAgentEvent>,
    pub(super) decisions: Vec<crate::witness::PermitDecision>,
    pub(super) first_error: Option<TaskErrorRecord>,
    pub(super) operator_cancelled: Option<Box<super::FailedOutcome>>,
    pub(super) tokens_sum: Option<i64>,
    pub(super) cost_sum: Option<f64>,
    pub(super) unpriced: Option<nika_types::cost::UnpricedReason>,
    pub(super) recovered: usize,
    pub(super) failed_items: Vec<String>,
    /// Why each recovered item failed, in input order: its code, the cause its message gives
    /// without the item prefix, and the item's label (its name when short, else `#<index>`). The
    /// fan-out's note groups them, so a batch refused on one cause says that cause once, with
    /// its count and its items (#1042: the note still names which item recovered).
    pub(super) recovered_reasons: Vec<RecoveredReason>,
    pub(super) first_recovered_from: Option<TaskErrorRecord>,
    /// One pair per recovered item, in input order: its index and the
    /// identity of the value its recovery gave (`None` for an
    /// `on_error: skip`, and where that value carries a secret).
    pub(super) recovered_rows: Vec<(usize, Option<String>)>,
    /// One row per consumed iteration, in input order (#1276 · #1397):
    /// index · item · status · code · message · child (the trace file a
    /// child workflow wrote, NIK-385).
    pub(super) items: Vec<Value>,
}

/// Drive the batch in COMPLETION order (spec 03): under `fail_fast` the first
/// failure to complete stops it, whatever its index; the caller then drops what
/// is still in flight (`cancelled`) or queued (`never_started`). Every
/// iteration that completed before the stop is kept, folded in INPUT order.
pub(super) async fn collect_fan_out<S, D>(
    stream: &mut S,
    total: usize,
    fail_fast: bool,
    deadline: D,
) -> (FanOutAccum, bool)
where
    S: futures_util::Stream<Item = (usize, RanTask)> + Unpin,
    D: std::future::Future<Output = ()>,
{
    let mut done = BTreeMap::new();
    // The fan's deadline (#2275) races every item: when it wins, the items
    // settled so far are kept, and the caller drops the rest (`cancelled` if
    // they began, else `never_started`), as a `fail_fast` stop does.
    let mut deadline = std::pin::pin!(deadline);
    let mut timed_out = false;
    loop {
        let next = match futures_util::future::select(stream.next(), deadline.as_mut()).await {
            futures_util::future::Either::Left((next, _)) => next,
            futures_util::future::Either::Right(((), _)) => {
                timed_out = true;
                break;
            }
        };
        let Some((index, ran)) = next else { break };
        let failed = matches!(
            ran.result,
            RunResult::Failed { .. }
                | RunResult::OperatorCancelled(_)
                | RunResult::PendingRecovery(_)
        );
        done.insert(index, ran);
        if fail_fast && failed {
            break;
        }
    }
    let mut acc = FanOutAccum {
        outputs: Vec::with_capacity(total),
        retries: Vec::new(),
        agent_events: Vec::new(),
        decisions: Vec::new(),
        first_error: None,
        operator_cancelled: None,
        tokens_sum: None,
        cost_sum: None,
        unpriced: None,
        recovered: 0,
        failed_items: Vec::new(),
        recovered_reasons: Vec::new(),
        first_recovered_from: None,
        recovered_rows: Vec::new(),
        items: Vec::new(),
    };
    for (index, ran) in done {
        consume_iteration(&mut acc, index, ran);
    }
    (acc, timed_out)
}

/// The fan's pace (`for_each.min_interval` · #2273): each item starts at
/// least `interval` after the item that started before it, whatever
/// `max_parallel` admits. An item waits BEFORE it is polled as begun, so a
/// batch that stops meanwhile records it `never_started`.
pub(super) struct Pace {
    interval: Option<Duration>,
    /// The earliest start of the next item.
    next: std::sync::Mutex<Option<std::time::Instant>>,
}

impl Pace {
    pub(super) fn new(interval: Option<Duration>) -> Self {
        Self {
            interval,
            next: std::sync::Mutex::new(None),
        }
    }

    /// How long an item admitted at `now` waits for its start, its start
    /// reserved: none for the first, else until `interval` after the start
    /// reserved before it.
    fn reserve(&self, now: std::time::Instant) -> Duration {
        let Some(interval) = self.interval else {
            return Duration::ZERO;
        };
        let mut next = self
            .next
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let start = next.map_or(now, |at| at.max(now));
        *next = start.checked_add(interval).or(*next);
        start.saturating_duration_since(now)
    }

    /// Run `item` once its start comes, on `clock`.
    pub(super) async fn paced<C, F>(&self, clock: &C, item: F) -> F::Output
    where
        C: nika_kernel::clock::ClockDyn,
        F: std::future::Future,
    {
        let wait = self.reserve(clock.now());
        if !wait.is_zero() {
            clock.sleep(wait).await;
        }
        item.await
    }
}

/// The failure of a fan its deadline stopped (`for_each.deadline` · #2275):
/// the timeout code, never retryable, naming the deadline and how many items
/// settled.
pub(super) fn deadline_record(deadline: Duration, settled: usize, total: usize) -> TaskErrorRecord {
    TaskErrorRecord::new(
        crate::record::TIMEOUT_CODE,
        format!(
            "the fan exceeded its deadline of {} ms · {settled} of {total} items settled; the \
             others were stopped or never started",
            deadline.as_millis()
        ),
        false,
    )
}

fn consume_iteration(acc: &mut FanOutAccum, index: usize, iter_ran: RanTask) {
    let attempts: Vec<String> = (iter_ran.retries.iter())
        .filter_map(|retry| retry.child.as_ref()?.trace_id.clone())
        .collect();
    acc.retries.extend(iter_ran.retries);
    acc.agent_events.extend(iter_ran.agent_events);
    acc.decisions.extend(iter_ran.decisions);
    let identity = identity_from_note(&iter_ran.note);
    let child = child_trace(&iter_ran.result);
    let usage = iter_ran.usage.as_deref();
    let routes = usage.and_then(|usage| usage.routes_tried.clone());
    let row = match iter_ran.result {
        RunResult::Success {
            value,
            tokens,
            cost_usd,
            cost_unpriced,
            recovered_from,
            recover_identity,
            ..
        } => {
            let status = if recovered_from.is_some() {
                "recovered"
            } else {
                "ok"
            };
            let row = item_row(index, &identity, status, recovered_from.as_ref());
            if let Some(original) = recovered_from {
                acc.recovered += 1;
                acc.recovered_reasons
                    .push(recovered_reason(&original, index, &identity));
                acc.recovered_rows
                    .push((index, recover_identity.map(String::from)));
                if acc.first_recovered_from.is_none() {
                    acc.first_recovered_from = Some(original);
                }
            }
            acc.outputs.push(value);
            fold_spend(acc, tokens, cost_usd, cost_unpriced);
            row
        }
        RunResult::SkippedWithError { error, .. } => {
            let row = item_row(index, &identity, "recovered", Some(&error));
            acc.recovered += 1;
            acc.recovered_reasons
                .push(recovered_reason(&error, index, &identity));
            acc.recovered_rows.push((index, None));
            acc.outputs.push(Value::Null);
            if acc.first_recovered_from.is_none() {
                acc.first_recovered_from = Some(error);
            }
            row
        }
        RunResult::Failed { error, .. } => {
            let row = item_row(index, &identity, "failed", Some(&error));
            acc.outputs.push(Value::Null);
            acc.failed_items.push(identity);
            if acc.first_error.is_none() {
                acc.first_error = Some(error);
            }
            row
        }
        RunResult::OperatorCancelled(stopped) => {
            acc.outputs.push(Value::Null);
            fold_spend(acc, None, stopped.cost_usd, stopped.cost_unpriced);
            if acc.operator_cancelled.is_none() {
                acc.operator_cancelled = Some(stopped);
            }
            item_row(index, &identity, "cancelled", None)
        }
        RunResult::PendingRecovery(pending) => {
            let row = item_row(index, &identity, "failed", Some(&pending.render_error));
            acc.outputs.push(Value::Null);
            acc.failed_items.push(identity);
            if acc.first_error.is_none() {
                acc.first_error = Some(pending.render_error);
            }
            row
        }
    };
    let row = with_attempts(with_child(row, child), attempts);
    acc.items.push(with_routes(row, routes));
}

/// The row, carrying the routes of the task's `fallback:` list its iteration reached (spec 17
/// §Per-item evidence · `routes_tried`, the array the task-level field holds as text): each
/// iteration starts at the first route not known refused, so each row names its own. The
/// receipts of the routes it left ride the task's frame ([`fan_usage`]).
fn with_routes(mut row: Value, routes: Option<String>) -> Value {
    let value = routes.and_then(|text| serde_json::from_str::<Value>(&text).ok());
    if let (Some(value), Some(object)) = (value, row.as_object_mut()) {
        object.insert("routes_tried".to_owned(), value);
    }
    row
}

/// The trace file the child workflow of an iteration wrote (spec 14 law 8),
/// whatever the iteration settled as, a skip or a recovery included: `None`
/// off an `invoke: workflow:` call, and when its runner kept no trace.
fn child_trace(result: &RunResult) -> Option<String> {
    let summary = match result {
        RunResult::Success { child, .. }
        | RunResult::Failed { child, .. }
        | RunResult::SkippedWithError { child, .. } => child.as_deref(),
        RunResult::OperatorCancelled(stopped) => stopped.child.as_deref(),
        RunResult::PendingRecovery(pending) => pending.failed.child.as_deref(),
    };
    summary.and_then(|row| row.trace_id.clone())
}

/// The row, naming the trace its iteration's child workflow wrote when there
/// is one: the per-child record of spec 14 law 8, for a fan-out (NIK-385). A
/// row that already names one keeps it: the settled result is the authority.
fn with_child(mut row: Value, child: Option<String>) -> Value {
    if let (Some(child), Some(object)) = (child, row.as_object_mut()) {
        object
            .entry("child")
            .or_insert_with(|| Value::String(child));
    }
    row
}

/// The row, naming the traces of the earlier attempts of its iteration's retried child call
/// (`child_attempts`, oldest first), so every attempt's trace lives as long as its root
/// (NIK-385). A trace the row already names, as `child` or an earlier attempt, is not repeated;
/// a row with no earlier attempt has no `child_attempts`.
fn with_attempts(mut row: Value, traces: Vec<String>) -> Value {
    let Some(object) = row.as_object_mut() else {
        return row;
    };
    let last = object
        .get("child")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let mut named: Vec<Value> = (object.get("child_attempts").and_then(Value::as_array))
        .cloned()
        .unwrap_or_default();
    for trace in traces {
        if last.as_deref() != Some(trace.as_str()) && !named.iter().any(|n| *n == trace) {
            named.push(Value::String(trace));
        }
    }
    if !named.is_empty() {
        object.insert("child_attempts".to_owned(), Value::Array(named));
    }
    row
}

fn fold_spend(
    acc: &mut FanOutAccum,
    tokens: Option<i64>,
    cost_usd: Option<f64>,
    cost_unpriced: Option<nika_types::cost::UnpricedReason>,
) {
    if let Some(n) = tokens {
        acc.tokens_sum = Some(acc.tokens_sum.unwrap_or(0).saturating_add(n));
    }
    if let Some(c) = cost_usd {
        acc.cost_sum = Some(acc.cost_sum.unwrap_or(0.0) + c);
    }
    if acc.unpriced.is_none() {
        acc.unpriced = cost_unpriced;
    }
}

/// The collection, resolved and fitted to the declared fan shape. The
/// ONE emission site of the evaluation-plane code for a `for_each`
/// collection: not an array, or longer than `max_items` (#1510 — the
/// cap is the fan's `maxItems`, and a collection that exceeds it is
/// refused HERE, before the first item, never truncated in silence).
fn resolve_collection(
    collection: &ForEachValue,
    max_items: Option<u32>,
    scope: &Scope<'_>,
) -> Result<Vec<Value>, Box<SettleAs>> {
    let resolved = match collection {
        ForEachValue::List(value) => expr::render_json(value, scope),
        // A collection position, never a string one: the whitespace a block scalar leaves around
        // the reference (`for_each: |`) is no text, the collection keeps its type.
        ForEachValue::Expression(text) => {
            expr::render_json(&Value::String(text.trim().to_owned()), scope)
        }
        other => Err(nika_dataflow::DataflowError::WhenUnsupported {
            expr: format!("for_each form not wired in the runtime yet: {other:?}"),
        }),
    }
    .map_err(RuntimeError::from);
    match resolved {
        Ok(Value::Array(items)) => match max_items {
            Some(cap) if items.len() > cap as usize => Err(Box::new(SettleAs::FailedBeforeStart {
                stage: "for_each",
                error: TaskErrorRecord::new(
                    VAR_TYPE_CODE,
                    format!(
                        "for_each collection has {} items but `max_items: {cap}` caps the fan — \
                         refused before the first item (never a silent truncation); raise the \
                         cap or narrow the collection",
                        items.len()
                    ),
                    false,
                ),
            })),
            _ => Ok(items),
        },
        Ok(other) => Err(Box::new(SettleAs::FailedBeforeStart {
            stage: "for_each",
            error: TaskErrorRecord::new(
                VAR_TYPE_CODE,
                format!(
                    "for_each collection must be an array · got {}",
                    json_kind(&other)
                ),
                false,
            ),
        })),
        Err(err) => Err(Box::new(SettleAs::FailedBeforeStart {
            stage: "for_each",
            error: runtime_error_record(&err),
        })),
    }
}

/// The fan-out's aggregate result: its first failure, or the success of its
/// outputs in input order, recovered from its first repaired item's error
/// and identified by the pairs of its recovered rows
/// ([`crate::resume::fan_out_identity`]).
pub(super) fn fan_out_result(
    outputs: Vec<Value>,
    tokens_sum: Option<i64>,
    (first_error, first_recovered_from): (Option<TaskErrorRecord>, Option<TaskErrorRecord>),
    recovered_rows: &[(usize, Option<String>)],
    spend: (Option<f64>, Option<nika_types::cost::UnpricedReason>),
) -> RunResult {
    let (cost_usd, cost_unpriced) = spend;
    match first_error {
        None => RunResult::Success {
            value: Value::Array(outputs),
            tokens: tokens_sum,
            recover_identity: first_recovered_from
                .as_ref()
                .and_then(|_| crate::resume::fan_out_identity(recovered_rows))
                .map(String::into_boxed_str),
            recovered_from: first_recovered_from,
            warning: None,
            child: None,
            cost_usd,
            cost_unpriced,
            model: None,
            access: None,
        },
        Some(error) => RunResult::Failed {
            error,
            cost_usd,
            cost_unpriced,
            access: None,
            access_refused: None,
            // A fan-out aggregate failure has no single child (law 8).
            child: None,
        },
    }
}

/// The fan-out's one-line note. A recovered item is told by WHY it was recovered, never by a
/// preview of its input: the reasons are grouped in input order, each with its count, so four
/// items refused on one spent quota read `NIKA-AGENT-007 ×4: <cause>` once. The items
/// themselves stay on the fan-out's rows (#1276).
pub(super) fn fan_note(
    total: usize,
    recovered: usize,
    failed_items: &[String],
    recovered_reasons: &[RecoveredReason],
) -> String {
    if !failed_items.is_empty() {
        return format!(
            "{} of {total} items failed: {}",
            failed_items.len(),
            failed_items.join(", "),
        );
    }
    if recovered > 0 {
        let ok = total.saturating_sub(recovered);
        if recovered_reasons.is_empty() {
            format!("for_each · {ok}/{total} ok · {recovered} recovered")
        } else {
            format!(
                "for_each · {ok}/{total} ok · {recovered} recovered · {}",
                grouped_reasons(recovered_reasons),
            )
        }
    } else {
        format!("for_each · {total} items")
    }
}

/// The longest cause a recovered item's reason keeps on the note, in characters.
const REASON_MAX: usize = 160;

/// The longest item name the note shows as is; a longer or structured item reads `#<index>`.
const LABEL_MAX: usize = 24;

/// One recovered item on the note: its code, its cause and its label.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct RecoveredReason {
    pub(super) code: String,
    pub(super) cause: String,
    pub(super) label: String,
}

/// How the note names an item: a short plain name as is (`gamma`), anything longer or
/// structured (a JSON object, a list, a quoted string) by its position (`#2`), never a preview.
fn item_label(index: usize, identity: &str) -> String {
    let plain = !identity.starts_with(['{', '[', '"']) && !identity.contains('\n');
    if plain && !identity.is_empty() && identity.chars().count() <= LABEL_MAX {
        identity.to_owned()
    } else {
        format!("#{index}")
    }
}

/// Why one recovered item failed, as the note tells it: its code, and the first sentence of its
/// message once the item prefix the iteration added is taken off, cut at [`REASON_MAX`].
fn recovered_reason(error: &TaskErrorRecord, index: usize, identity: &str) -> RecoveredReason {
    let prefix = format!("{ITEM_ERROR_PREFIX}{index}] {identity}: ");
    let message = innermost_cause(
        error
            .message
            .strip_prefix(&prefix)
            .unwrap_or(&error.message),
    );
    let sentence = message.split_once(". ").map_or(message, |(first, _)| first);
    let cause = if sentence.chars().count() <= REASON_MAX {
        sentence.to_owned()
    } else {
        let mut cut: String = sentence.chars().take(REASON_MAX - 1).collect();
        cut.push('…');
        cut
    };
    RecoveredReason {
        code: error.code.clone(),
        cause,
        label: item_label(index, identity),
    }
}

/// The most item labels one group names before it says how many more.
const LABELS_SHOWN: usize = 4;

/// The cause under the wrappers a failure gathers on its way up, so the note spends its room on
/// what happened. The openings of a child workflow, a task and a tool, and a leading code, are
/// taken off the front as often as they repeat.
fn innermost_cause(message: &str) -> &str {
    let mut rest = message.trim_start();
    loop {
        let before = rest;
        for (open, close) in [
            ("child workflow `", "` failed: "),
            ("task `", "`: "),
            ("tool `", "` reported an error: "),
        ] {
            if let Some(tail) = rest.strip_prefix(open)
                && let Some(end) = tail.find(close)
            {
                rest = &tail[end + close.len()..];
            }
        }
        if rest.starts_with("NIKA-")
            && let Some((code, tail)) = rest.split_once(" · ")
            && !code.contains(' ')
        {
            rest = tail;
        }
        if rest == before {
            return rest;
        }
    }
}

/// The reasons, grouped by code and cause in the order they first came, each with its count and
/// the items it holds (`NIKA-AGENT-007 ×4: <cause> (#0, #1, #2, #3)`).
fn grouped_reasons(reasons: &[RecoveredReason]) -> String {
    let mut groups: Vec<(&str, &str, Vec<&str>)> = Vec::new();
    for reason in reasons {
        match groups
            .iter_mut()
            .find(|(code, cause, _)| *code == reason.code && *cause == reason.cause)
        {
            Some((_, _, labels)) => labels.push(&reason.label),
            None => groups.push((&reason.code, &reason.cause, vec![&reason.label])),
        }
    }
    groups
        .iter()
        .map(|(code, cause, labels)| {
            let shown = labels
                .iter()
                .take(LABELS_SHOWN)
                .copied()
                .collect::<Vec<_>>()
                .join(", ");
            let more = labels.len().saturating_sub(LABELS_SHOWN);
            let items = if more > 0 {
                format!("{shown} and {more} more")
            } else {
                shown
            };
            match labels.len() {
                1 => format!("{code}: {cause} ({items})"),
                n => format!("{code} ×{n}: {cause} ({items})"),
            }
        })
        .collect::<Vec<_>>()
        .join("; ")
}

const ITEM_IDENTITY_MAX: usize = 80;

/// The name an item goes by on the fan-out's rows, on its notes and in the
/// error of an item that failed: the text the journal keeps of the item
/// ([`crate::emit_task::journaled`]), cut at [`ITEM_IDENTITY_MAX`]
/// characters. An item that carries opaque bytes is named by their length
/// and digest.
pub(super) fn item_identity(item: &Value) -> String {
    let journaled = crate::emit_task::journaled(item);
    truncate_identity(&crate::record::render_value(&journaled))
}

fn truncate_identity(raw: &str) -> String {
    if raw.chars().count() <= ITEM_IDENTITY_MAX {
        return raw.to_owned();
    }
    let mut truncated: String = raw.chars().take(ITEM_IDENTITY_MAX - 1).collect();
    truncated.push('…');
    truncated
}

pub(super) fn iteration_note(index: usize, identity: &str) -> String {
    format!("for_each[{index}]={identity}")
}

pub(super) fn stamp_iteration(ran: &mut RanTask, index: usize, item: &Value) {
    let identity = item_identity(item);
    ran.note = iteration_note(index, &identity);
    match &mut ran.result {
        RunResult::Failed { error, .. } | RunResult::SkippedWithError { error, .. } => {
            annotate_error_in_place(error, index, &identity);
        }
        RunResult::Success { recovered_from, .. } => {
            if let Some(error) = recovered_from {
                annotate_error_in_place(error, index, &identity);
            }
        }
        RunResult::OperatorCancelled(stopped) => {
            annotate_error_in_place(&mut stopped.record, index, &identity);
        }
        RunResult::PendingRecovery(pending) => {
            annotate_error_in_place(&mut pending.render_error, index, &identity);
            annotate_error_in_place(&mut pending.failed.record, index, &identity);
        }
    }
}

const ITEM_ERROR_PREFIX: &str = "for_each item [";

fn annotate_error_in_place(error: &mut TaskErrorRecord, index: usize, identity: &str) {
    if error.message.starts_with(ITEM_ERROR_PREFIX) {
        return;
    }
    error.message = format!("for_each item [{index}] {identity}: {}", error.message);
}

/// One item's terminal row (#1276 · #1397): the index and the identity the
/// iteration note carries, the status, and the recorded error's code and
/// message when there is one.
fn item_row(index: usize, identity: &str, status: &str, error: Option<&TaskErrorRecord>) -> Value {
    let mut row = serde_json::json!({ "index": index, "item": identity, "status": status });
    if let (Some(error), Some(object)) = (error, row.as_object_mut()) {
        object.insert("code".to_owned(), Value::String(error.code.clone()));
        object.insert("message".to_owned(), Value::String(error.message.clone()));
    }
    row
}

/// What one item's iteration leaves while it runs (spec 03 · 17): whether it
/// began, and the trace its child workflow writes, told as soon as that trace
/// opens (NIK-385). A batch that stops drops the iterations still in flight,
/// their children with them; the row of such an item still names that trace,
/// so the trace lives as long as its root.
pub(super) struct ItemMark {
    began: AtomicBool,
    child: Arc<crate::child::ChildAnnounce>,
}

/// One mark per item, none begun, each listening for a child of a run at
/// `run_depth` (the depth its `invoke: workflow:` calls run at, plus one).
pub(super) fn unstarted(total: usize, run_depth: u32) -> Vec<ItemMark> {
    (0..total)
        .map(|_| ItemMark {
            began: AtomicBool::new(false),
            child: crate::child::ChildAnnounce::new(run_depth.saturating_add(1)),
        })
        .collect()
}

/// Drive one iteration; its FIRST poll marks it begun (building it does not)
/// and listens, from then on, for the trace its child workflow opens. The
/// output keeps the item's index: the batch completes out of order.
pub(super) async fn started_on_first_poll<F: std::future::Future>(
    index: usize,
    mark: Option<&ItemMark>,
    iteration: F,
) -> (usize, F::Output) {
    let Some(mark) = mark else {
        return (index, iteration.await);
    };
    mark.began.store(true, Relaxed);
    (index, Arc::clone(&mark.child).listen(iteration).await)
}

/// The fan-out's item table as ONE compact JSON text (#1276 · #1397): one row
/// per item, in input order. A kept iteration has its own row; an item the
/// batch stopped without one (`fail_fast` · the budget) is `cancelled` if it
/// began, else `never_started`; neither has an output or is a billing verdict
/// (spec 17). A row whose iteration's child workflow opened a trace names it
/// (`child`), the `cancelled` row of an abandoned iteration included, and the
/// earlier attempts of a retried child call (`child_attempts`). Rendered on
/// the terminal frame as `items`.
pub(super) fn items_json(rows: Vec<Value>, items: &[Value], marks: &[ItemMark]) -> String {
    let mut rows = rows.into_iter().peekable();
    let table: Vec<Value> = (items.iter().enumerate())
        .map(|(index, item)| {
            let mark = marks.get(index);
            let row = rows
                .next_if(|row| row["index"] == index)
                .unwrap_or_else(|| {
                    let began = mark.is_some_and(|m| m.began.load(Relaxed));
                    let status = if began { "cancelled" } else { "never_started" };
                    item_row(index, &item_identity(item), status, None)
                });
            let row = with_child(row, mark.and_then(|m| m.child.trace()));
            with_attempts(row, mark.map(|m| m.child.traces()).unwrap_or_default())
        })
        .collect();
    serde_json::to_string(&table).unwrap_or_else(|_| "[]".to_owned())
}

fn identity_from_note(note: &str) -> String {
    note.split_once('=')
        .map(|(_, id)| id.to_owned())
        .filter(|id| !id.is_empty())
        .unwrap_or_else(|| note.to_owned())
}

/// The fan-out's receipt on its terminal frame: every yielded iteration's
/// provider calls, in index order, the markers of the price an `mcp:`
/// call's figure was read from, the first iteration's that carries them
/// (every item calls the task's one tool), and the receipts of the routes
/// each iteration left, each naming its iteration.
pub(super) fn fan_usage(
    usages: BTreeMap<usize, Option<Box<UsageSplit>>>,
) -> Option<Box<UsageSplit>> {
    let left =
        (usages.iter()).filter_map(|(at, u)| Some((*at, u.as_ref()?.route_receipts.as_deref()?)));
    let route_receipts = nika_providers::stamp::iteration_receipts(left);
    let usages: Vec<Box<UsageSplit>> = usages.into_values().flatten().collect();
    let calls: Vec<_> = usages
        .iter()
        .flat_map(|usage| usage.inference_calls.iter().cloned())
        .collect();
    let priced_by = usages.iter().find_map(|usage| usage.mcp_price.clone());
    let split = UsageSplit {
        route_receipts,
        ..UsageSplit::default()
    };
    split.with_calls(&calls).with_mcp_price(priced_by).carried()
}

pub(super) fn budget_stop_record(denied: usize) -> TaskErrorRecord {
    TaskErrorRecord::new(
        nika_error::codes::NIKA_1704.to_string(),
        format!(
            "run budget (--max-cost-usd) reached — {denied} iteration(s) were not started \
             (in-flight work completed and was counted)"
        ),
        false,
    )
}

fn json_kind(v: &Value) -> &'static str {
    match v {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
mod tests {
    use super::*;
    use crate::task::RunResult;

    fn boom(message: &str) -> TaskErrorRecord {
        TaskErrorRecord::new("NIKA-EXEC-001", message, false)
    }

    fn ran(note: &str, result: RunResult) -> RanTask {
        RanTask {
            usage: None,
            note: note.to_owned(),
            retries: Vec::new(),
            agent_events: Vec::new(),
            decisions: Vec::new(),
            cleanup_declassified: Vec::new(),
            evidence: None,
            duration_ms: 0,
            began_at_ns: None,
            items: None,
            result,
        }
    }

    fn failed_iter(index: usize, item: &str) -> RanTask {
        let identity = item.to_owned();
        ran(
            &iteration_note(index, &identity),
            RunResult::Failed {
                access_refused: None,
                error: TaskErrorRecord::new(
                    "NIKA-EXEC-001",
                    format!("for_each item [{index}] {identity}: boom"),
                    false,
                ),
                cost_usd: None,
                cost_unpriced: None,
                access: None,
                child: None,
            },
        )
    }

    fn ok_iter(index: usize, item: &str) -> RanTask {
        ran(
            &iteration_note(index, item),
            RunResult::Success {
                value: Value::String(item.into()),
                tokens: None,
                recovered_from: None,
                recover_identity: None,
                warning: None,
                child: None,
                cost_usd: None,
                cost_unpriced: None,
                model: None,
                access: None,
            },
        )
    }

    /// Collect a batch whose remaining iterations never complete: a
    /// collector that waited for them fails the bound instead of hanging.
    async fn collect_then_nothing(done: Vec<(usize, RanTask)>, fail_fast: bool) -> FanOutAccum {
        let mut stream = futures_util::stream::iter(done).chain(futures_util::stream::pending());
        let collected = async {
            collect_fan_out(&mut stream, 3, fail_fast, std::future::pending())
                .await
                .0
        };
        tokio::time::timeout(std::time::Duration::from_secs(5), collected)
            .await
            .expect("the first completed failure stops the batch")
    }

    /// The table of `alpha · beta · gamma` where `began` items were polled.
    fn table(acc: FanOutAccum, began: &[usize]) -> Vec<Value> {
        let items = ["alpha", "beta", "gamma"].map(Value::from);
        let started = unstarted(3, 0);
        for index in began {
            started[*index].began.store(true, Relaxed);
        }
        serde_json::from_str(&items_json(acc.items, &items, &started)).expect("rows")
    }

    /// B10 · spec 03: iterations arrive in COMPLETION order. A later item's
    /// failure that completes first stops the batch at once, whatever its
    /// index: the rows still read in input order, the slower earlier sibling
    /// that began is `cancelled`, the queued one `never_started`, and the
    /// parent error is the failure that completed.
    #[tokio::test]
    async fn a_later_failure_that_completes_first_stops_the_batch() {
        let acc = collect_then_nothing(vec![(1, failed_iter(1, "beta"))], true).await;
        let error = acc.first_error.clone().expect("the completed failure");
        assert!(error.message.contains("beta"), "{}", error.message);
        let rows = table(acc, &[0, 1]);
        let words: Vec<&str> = rows.iter().filter_map(|r| r["status"].as_str()).collect();
        assert_eq!(words, ["cancelled", "failed", "never_started"]);
        assert_eq!(rows[1]["code"], "NIKA-EXEC-001");
    }

    /// B10 · a sibling that completed before the stop keeps its own terminal:
    /// a success is never relabelled `cancelled` because an earlier-index
    /// sibling was slower than the failure.
    #[tokio::test]
    async fn a_success_completed_before_the_stop_keeps_its_row() {
        let done = vec![(2, ok_iter(2, "gamma")), (1, failed_iter(1, "beta"))];
        let acc = collect_then_nothing(done, true).await;
        let rows = table(acc, &[0, 1, 2]);
        let words: Vec<&str> = rows.iter().filter_map(|r| r["status"].as_str()).collect();
        assert_eq!(words, ["cancelled", "failed", "ok"]);
    }

    /// B10 · whatever the completion order, the kept iterations fold in INPUT
    /// order: outputs, rows and the parent error read as the input does.
    #[tokio::test]
    async fn completed_iterations_fold_in_input_order() {
        let mut stream = futures_util::stream::iter([
            (2, ok_iter(2, "gamma")),
            (0, ok_iter(0, "alpha")),
            (1, ok_iter(1, "beta")),
        ]);
        let acc = collect_fan_out(&mut stream, 3, true, std::future::pending())
            .await
            .0;
        assert!(acc.first_error.is_none());
        assert_eq!(acc.outputs, ["alpha", "beta", "gamma"].map(Value::from));
        let indexes: Vec<&Value> = acc.items.iter().map(|r| &r["index"]).collect();
        assert_eq!(
            indexes,
            [0, 1, 2].map(Value::from).iter().collect::<Vec<_>>()
        );
    }

    /// The summary a child workflow run leaves its parent (spec 14 law 8).
    fn summary(trace_id: Option<&str>, ok: bool) -> crate::child::ChildRunSummary {
        crate::child::ChildRunSummary::new(
            "./round.nika",
            ok,
            (trace_id.map(str::to_owned), Some("head".to_owned()), None),
        )
    }

    /// NIK-385 · spec 14 law 8: an iteration that ran a child workflow names
    /// the trace that child wrote on its row, on success and on failure. A
    /// plain iteration's row, and one whose runner kept no trace, stay as
    /// they were.
    #[tokio::test]
    async fn an_item_row_names_its_child_trace_exactly_when_one_ran() {
        let ran_child = |index: usize, item: &str, trace: Option<&str>| {
            let mut ran = ok_iter(index, item);
            if let RunResult::Success { child, .. } = &mut ran.result {
                *child = Some(Box::new(summary(trace, true)));
            }
            ran
        };
        let mut failed = failed_iter(2, "gamma");
        if let RunResult::Failed { child, .. } = &mut failed.result {
            *child = Some(Box::new(summary(
                Some("2026-11-25T12-08-26Z-c3d4.ndjson"),
                false,
            )));
        }
        let mut stream = futures_util::stream::iter([
            (
                0,
                ran_child(0, "alpha", Some("2026-11-25T12-08-24Z-a1b2.ndjson")),
            ),
            (1, ok_iter(1, "beta")),
            (2, failed),
            (3, ran_child(3, "delta", None)),
        ]);
        let acc = collect_fan_out(&mut stream, 4, false, std::future::pending())
            .await
            .0;
        assert_eq!(
            acc.items,
            vec![
                serde_json::json!({
                    "child": "2026-11-25T12-08-24Z-a1b2.ndjson",
                    "index": 0, "item": "alpha", "status": "ok",
                }),
                serde_json::json!({"index": 1, "item": "beta", "status": "ok"}),
                serde_json::json!({
                    "child": "2026-11-25T12-08-26Z-c3d4.ndjson",
                    "code": "NIKA-EXEC-001", "index": 2, "item": "gamma",
                    "message": "for_each item [2] gamma: boom", "status": "failed",
                }),
                serde_json::json!({"index": 3, "item": "delta", "status": "ok"}),
            ]
        );
    }

    #[test]
    fn item_identity_strings_are_bare() {
        assert_eq!(item_identity(&Value::String("gamma".into())), "gamma");
        assert_eq!(item_identity(&serde_json::json!({"k": 1})), r#"{"k":1}"#);
    }

    #[test]
    fn item_identity_truncates_huge_values() {
        let huge = "x".repeat(200);
        let id = item_identity(&Value::String(huge));
        assert_eq!(id.chars().count(), ITEM_IDENTITY_MAX);
        assert!(
            id.ends_with('…'),
            "truncated identity ends with an ellipsis: {id}"
        );
    }

    #[test]
    fn fan_note_healthy_stays_count_only() {
        assert_eq!(fan_note(3, 0, &[], &[]), "for_each · 3 items");
    }

    #[test]
    fn fan_note_names_failed_items() {
        let failed = ["beta".to_owned(), "gamma".to_owned()];
        assert_eq!(
            fan_note(3, 0, &failed, &[]),
            "2 of 3 items failed: beta, gamma"
        );
    }

    fn reason(code: &str, cause: &str, label: &str) -> RecoveredReason {
        RecoveredReason {
            code: code.to_owned(),
            cause: cause.to_owned(),
            label: label.to_owned(),
        }
    }

    /// A child workflow's failure reaches the note without its wrappers: the room goes to the
    /// cause (16 December 2026: the wrappers alone filled the note before « quota »).
    #[test]
    fn a_child_failure_reaches_the_note_without_its_wrappers() {
        let wrapped = "child workflow `./lib/quick-draw.nika` failed: task `both_failed`: tool \
                       `nika:assert` reported an error: NIKA-BUILTIN-ASSERT-001 · no seat drew this \
                       variant: antigravity quota";
        assert_eq!(
            innermost_cause(wrapped),
            "no seat drew this variant: antigravity quota"
        );
        assert_eq!(
            innermost_cause("command exited with status 1"),
            "command exited with status 1"
        );
        assert_eq!(
            innermost_cause("task `draw`: its image tool refused to draw"),
            "its image tool refused to draw"
        );
    }

    #[test]
    fn fan_note_says_why_an_item_was_recovered_and_which() {
        let recovered = [reason(
            "NIKA-EXEC-001",
            "command exited with status 1",
            "gamma",
        )];
        assert_eq!(
            fan_note(3, 1, &[], &recovered),
            "for_each · 2/3 ok · 1 recovered · NIKA-EXEC-001: command exited with status 1 (gamma)"
        );
    }

    /// Four items refused on one cause say it once, with the count and their positions, and no
    /// preview of their input: the end of a run whose seat had no image quota left
    /// (16 December 2026).
    #[test]
    fn fan_note_groups_one_cause_and_never_previews_the_items() {
        let quota = "its image tool refused to draw: the seat's image quota is spent (HTTP 429)";
        let busy = "its image tool had no capacity to draw (HTTP 503): the seat is busy, and a \
                    later attempt may draw";
        let reasons = [
            reason("NIKA-AGENT-007", quota, "#0"),
            reason("NIKA-AGENT-007", quota, "#1"),
            reason("NIKA-AGENT-007", busy, "#2"),
            reason("NIKA-AGENT-007", quota, "#3"),
        ];
        assert_eq!(
            fan_note(4, 4, &[], &reasons),
            "for_each · 0/4 ok · 4 recovered · NIKA-AGENT-007 ×3: its image tool refused to draw: \
             the seat's image quota is spent (HTTP 429) (#0, #1, #3); NIKA-AGENT-007: its image \
             tool had no capacity to draw (HTTP 503): the seat is busy, and a later attempt may \
             draw (#2)"
        );
        let many: Vec<_> = (0..6)
            .map(|i| reason("NIKA-EXEC-001", "boom", &format!("i{i}")))
            .collect();
        assert_eq!(
            fan_note(6, 6, &[], &many),
            "for_each · 0/6 ok · 6 recovered · NIKA-EXEC-001 ×6: boom (i0, i1, i2, i3 and 2 more)"
        );
    }

    /// The item prefix an iteration puts on its error is taken off, only the first sentence of the
    /// cause is kept, and a structured item is named by its position, never previewed.
    #[test]
    fn a_recovered_reason_drops_the_item_prefix_and_keeps_the_first_sentence() {
        let identity = r#"{"direction":"the most direct reading of the request"}"#;
        let error = TaskErrorRecord::new(
            "NIKA-AGENT-007",
            format!(
                "for_each item [2] {identity}: its image tool refused to draw: the seat's image \
                 quota is spent (HTTP 429). Nothing was saved: the task declares a save"
            ),
            false,
        );
        assert_eq!(
            recovered_reason(&error, 2, identity),
            reason(
                "NIKA-AGENT-007",
                "its image tool refused to draw: the seat's image quota is spent (HTTP 429)",
                "#2"
            )
        );
        let long = TaskErrorRecord::new("NIKA-EXEC-001", "x".repeat(400), false);
        let cut = recovered_reason(&long, 0, "a");
        assert_eq!(cut.cause.chars().count(), REASON_MAX);
        assert!(cut.cause.ends_with('…'));
        assert_eq!(cut.label, "a", "a short plain item keeps its name");
        assert_eq!(
            item_label(5, &"y".repeat(30)),
            "#5",
            "a long one reads by position"
        );
    }

    #[test]
    fn annotate_keeps_the_original_code() {
        let mut error = boom("command exited with status 1:");
        annotate_error_in_place(&mut error, 2, "gamma");
        assert_eq!(error.code, "NIKA-EXEC-001");
        assert!(
            error.message.contains("gamma"),
            "the item name is in the message: {}",
            error.message
        );
        assert!(
            error.message.contains("for_each item [2]"),
            "index + item, not a count: {}",
            error.message
        );
        annotate_error_in_place(&mut error, 9, "other");
        assert!(
            !error.message.contains("other"),
            "a second stamp must not double-prefix: {}",
            error.message
        );
    }

    #[tokio::test]
    async fn collect_fan_out_keeps_every_failed_identity() {
        let mut stream = futures_util::stream::iter([
            (0, failed_iter(0, "alpha")),
            (1, failed_iter(1, "beta")),
            (2, failed_iter(2, "gamma")),
        ]);
        let acc = collect_fan_out(&mut stream, 3, false, std::future::pending())
            .await
            .0;
        assert_eq!(
            acc.failed_items,
            vec!["alpha", "beta", "gamma"],
            "fail_fast:false collects every named item, not only first_error"
        );
        let first = acc.first_error.expect("first failure is the parent error");
        assert_eq!(first.code, "NIKA-EXEC-001");
        assert!(
            first.message.contains("alpha"),
            "the first error names its item: {}",
            first.message
        );
        assert_eq!(
            fan_note(3, acc.recovered, &acc.failed_items, &acc.recovered_reasons),
            "3 of 3 items failed: alpha, beta, gamma"
        );
        // #1276 · every failure reaches the table, with its code.
        assert_eq!(acc.items.len(), 3, "one row per item: {:?}", acc.items);
        for (index, row) in acc.items.iter().enumerate() {
            assert_eq!(row["index"], index, "{row}");
            assert_eq!(row["status"], "failed", "{row}");
            assert_eq!(row["code"], "NIKA-EXEC-001", "{row}");
        }
        assert_eq!(acc.items[1]["item"], "beta");
    }

    /// #1397 · the items a stopped batch never started are named as such,
    /// after the consumed rows, in input order.
    #[test]
    fn items_json_names_the_never_started_tail() {
        let items = [
            Value::String("alpha".into()),
            Value::String("beta".into()),
            Value::String("gamma".into()),
        ];
        let consumed = vec![item_row(0, "alpha", "ok", None)];
        let text = items_json(consumed, &items, &unstarted(3, 0));
        let rows: Vec<Value> = serde_json::from_str(&text).expect("a JSON array");
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0]["status"], "ok");
        assert_eq!(rows[1]["status"], "never_started");
        assert_eq!(rows[1]["item"], "beta");
        assert_eq!(rows[2]["index"], 2);
        assert!(
            rows[1].get("code").is_none(),
            "no error on a never-started row"
        );
    }

    /// B8 · spec 03/17: an item whose iteration began but left no recorded
    /// terminal is `cancelled`; one that never began stays `never_started`.
    /// Neither row carries a code, a message or an output.
    #[test]
    fn items_json_tells_a_began_item_from_one_never_started() {
        let items = [
            Value::String("alpha".into()),
            Value::String("beta".into()),
            Value::String("gamma".into()),
        ];
        let started = unstarted(3, 0);
        started[0].began.store(true, Relaxed);
        started[1].began.store(true, Relaxed);
        let consumed = vec![item_row(0, "alpha", "failed", Some(&boom("x")))];
        let text = items_json(consumed, &items, &started);
        let rows: Vec<Value> = serde_json::from_str(&text).expect("a JSON array");
        let words: Vec<&str> = rows.iter().filter_map(|r| r["status"].as_str()).collect();
        assert_eq!(words, ["failed", "cancelled", "never_started"]);
        for row in &rows[1..] {
            assert_eq!(row.as_object().map(serde_json::Map::len), Some(3), "{row}");
        }
    }

    /// B8 · building the iteration's future is not execution: the flag rises
    /// on the first poll, never at construction.
    #[test]
    fn the_started_flag_rises_on_the_first_poll_only() {
        use std::future::Future as _;
        let marks = unstarted(1, 0);
        let mut iteration = std::pin::pin!(started_on_first_poll(
            0,
            marks.first(),
            std::future::pending::<()>()
        ));
        assert!(!marks[0].began.load(Relaxed), "constructed, not polled");
        let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
        assert!(iteration.as_mut().poll(&mut cx).is_pending());
        assert!(marks[0].began.load(Relaxed), "the first poll began it");
    }

    /// NIK-385 · an iteration the batch abandons while its child workflow runs
    /// (`fail_fast` drops it in flight) leaves a `cancelled` row that still
    /// names the trace the child opened, so that trace lives as long as its
    /// root. A grandchild's trace, told from inside that child, is not the
    /// item's.
    #[test]
    fn an_abandoned_item_row_names_the_trace_its_child_opened() {
        use std::future::Future as _;
        let marks = unstarted(3, 0);
        let mut iteration = std::pin::pin!(started_on_first_poll(0, marks.first(), async {
            crate::child::announce_trace(1, "2026-11-25T14-02-11Z-9e0f.ndjson");
            crate::child::announce_trace(2, "2026-11-25T14-02-12Z-7a7a.ndjson");
            std::future::pending::<()>().await;
        }));
        let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
        assert!(iteration.as_mut().poll(&mut cx).is_pending());
        let items = ["alpha", "beta", "gamma"].map(Value::from);
        let consumed = vec![item_row(1, "beta", "failed", Some(&boom("x")))];
        let rows: Vec<Value> =
            serde_json::from_str(&items_json(consumed, &items, &marks)).expect("rows");
        assert_eq!(
            rows[0],
            serde_json::json!({
                "child": "2026-11-25T14-02-11Z-9e0f.ndjson",
                "index": 0, "item": "alpha", "status": "cancelled"
            })
        );
        assert_eq!(
            rows[2],
            serde_json::json!({"index": 2, "item": "gamma", "status": "never_started"})
        );
    }

    /// NIK-385 review · an iteration abandoned during its retried child call names the trace
    /// of every attempt: the last one as `child`, the earlier ones, oldest first, as
    /// `child_attempts`. A trace told twice is named once.
    #[test]
    fn an_abandoned_retried_item_row_names_every_attempt() {
        use std::future::Future as _;
        let marks = unstarted(1, 0);
        let mut iteration = std::pin::pin!(started_on_first_poll(0, marks.first(), async {
            crate::child::announce_trace(1, "attempt-1.ndjson");
            crate::child::announce_trace(1, "attempt-2.ndjson");
            crate::child::announce_trace(1, "attempt-2.ndjson");
            crate::child::announce_trace(1, "attempt-3.ndjson");
            std::future::pending::<()>().await;
        }));
        let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
        assert!(iteration.as_mut().poll(&mut cx).is_pending());
        let rows: Vec<Value> =
            serde_json::from_str(&items_json(Vec::new(), &[Value::from("alpha")], &marks))
                .expect("rows");
        assert_eq!(
            rows[0],
            serde_json::json!({
                "child": "attempt-3.ndjson",
                "child_attempts": ["attempt-1.ndjson", "attempt-2.ndjson"],
                "index": 0, "item": "alpha", "status": "cancelled"
            })
        );
    }

    /// NIK-385 · a child workflow that failed under the
    /// iteration's `on_error: skip`, or whose failure a `recover:` repaired,
    /// leaves a `recovered` row that names the child's terminal error code
    /// and its trace: the parent alone says why the item settled so.
    #[tokio::test]
    async fn a_skipped_or_recovered_child_names_its_code_and_its_trace() {
        let child_failed = |index: usize| {
            TaskErrorRecord::new(
                "NIKA-1803",
                format!("for_each item [{index}] x: child workflow `./round.nika` failed"),
                false,
            )
        };
        let skipped = ran(
            "for_each[0]=alpha",
            RunResult::SkippedWithError {
                error: child_failed(0),
                cost_usd: None,
                cost_unpriced: None,
                child: Some(Box::new(summary(
                    Some("2026-11-25T14-10-00Z-5a5a.ndjson"),
                    false,
                ))),
            },
        );
        let recovered = ran(
            "for_each[1]=beta",
            RunResult::recovered(
                Value::Null,
                child_failed(1),
                (None, None),
                Some(Box::new(summary(
                    Some("2026-11-25T14-10-01Z-6b6b.ndjson"),
                    false,
                ))),
                None,
            ),
        );
        let mut stream = futures_util::stream::iter([(0, skipped), (1, recovered)]);
        let acc = collect_fan_out(&mut stream, 2, false, std::future::pending())
            .await
            .0;
        let rows: Vec<(&Value, &Value, &Value)> = (acc.items.iter())
            .map(|r| (&r["status"], &r["code"], &r["child"]))
            .collect();
        assert_eq!(
            rows,
            [
                (
                    &Value::from("recovered"),
                    &Value::from("NIKA-1803"),
                    &Value::from("2026-11-25T14-10-00Z-5a5a.ndjson")
                ),
                (
                    &Value::from("recovered"),
                    &Value::from("NIKA-1803"),
                    &Value::from("2026-11-25T14-10-01Z-6b6b.ndjson")
                ),
            ]
        );
    }

    /// Each recovered item leaves its index and the identity of the value its
    /// recovery gave, in input order, and the fan-out's identity pairs them;
    /// a skipped item leaves none, and the fan-out then has no identity.
    #[tokio::test]
    async fn the_recovered_rows_carry_their_identity_in_input_order() {
        let recovered = |index: usize, identity: Option<String>| {
            let result =
                RunResult::recovered(Value::Null, boom("boom"), (None, None), None, identity);
            ran(&iteration_note(index, "x"), result)
        };
        let (a, b, c) = (
            Some("a".repeat(64)),
            Some("b".repeat(64)),
            Some("c".repeat(64)),
        );
        let mut stream = futures_util::stream::iter([
            (2, recovered(2, b.clone())),
            (0, recovered(0, a.clone())),
            (1, ok_iter(1, "y")),
        ]);
        let acc = collect_fan_out(&mut stream, 3, false, std::future::pending())
            .await
            .0;
        assert_eq!(acc.recovered_rows, vec![(0, a.clone()), (2, b.clone())]);
        let first = (acc.first_error, acc.first_recovered_from);
        let rows = &acc.recovered_rows;
        let RunResult::Success {
            recover_identity, ..
        } = fan_out_result(acc.outputs, None, first, rows, (None, None))
        else {
            panic!("a recovered fan-out succeeds");
        };
        let pairs = crate::resume::fan_out_identity(&[(0, a), (2, b)]);
        assert!(pairs.is_some());
        assert_eq!(recover_identity.map(String::from), pairs);

        let skip = ran(
            "for_each[0]=x",
            RunResult::SkippedWithError {
                error: boom("boom"),
                cost_usd: None,
                cost_unpriced: None,
                child: None,
            },
        );
        let mut stream = futures_util::stream::iter([(0, skip), (1, recovered(1, c.clone()))]);
        let acc = collect_fan_out(&mut stream, 2, false, std::future::pending())
            .await
            .0;
        assert_eq!(acc.recovered_rows, vec![(0, None), (1, c)]);
        assert_eq!(crate::resume::fan_out_identity(&acc.recovered_rows), None);
    }

    #[tokio::test]
    async fn collect_fan_out_skip_keeps_the_item() {
        let skip = ran(
            "for_each[1]=beta",
            RunResult::SkippedWithError {
                error: boom("for_each item [1] beta: boom"),
                cost_usd: None,
                cost_unpriced: None,
                child: None,
            },
        );
        let ok = ran(
            "for_each[0]=alpha",
            RunResult::Success {
                value: Value::String("ok".into()),
                tokens: None,
                recovered_from: None,
                recover_identity: None,
                warning: None,
                child: None,
                cost_usd: None,
                cost_unpriced: None,
                model: None,
                access: None,
            },
        );
        let mut stream = futures_util::stream::iter([(0, ok), (1, skip)]);
        let acc = collect_fan_out(&mut stream, 2, false, std::future::pending())
            .await
            .0;
        assert!(acc.first_error.is_none(), "skip does not fail the parent");
        assert_eq!(
            acc.recovered_reasons,
            vec![reason("NIKA-EXEC-001", "boom", "beta")],
            "the skipped item's reason, its item prefix taken off, and its name"
        );
        let kept = acc
            .first_recovered_from
            .expect("skip preserves the original error");
        assert!(
            kept.message.contains("beta"),
            "the recovered witness names the skipped item: {}",
            kept.message
        );
        assert_eq!(
            fan_note(2, acc.recovered, &acc.failed_items, &acc.recovered_reasons),
            "for_each · 1/2 ok · 1 recovered · NIKA-EXEC-001: boom (beta)"
        );
    }

    #[test]
    fn stamp_iteration_puts_item_on_note_and_error() {
        let mut ran = ran(
            "exec · false",
            RunResult::Failed {
                access_refused: None,
                error: boom("command exited with status 1:"),
                cost_usd: None,
                cost_unpriced: None,
                access: None,
                child: None,
            },
        );
        stamp_iteration(&mut ran, 2, &Value::String("gamma".into()));
        assert_eq!(ran.note, "for_each[2]=gamma");
        match ran.result {
            RunResult::Failed { error, .. } => {
                assert_eq!(error.code, "NIKA-EXEC-001");
                assert_eq!(
                    error.message,
                    "for_each item [2] gamma: command exited with status 1:"
                );
            }
            RunResult::Success { .. }
            | RunResult::SkippedWithError { .. }
            | RunResult::OperatorCancelled(_)
            | RunResult::PendingRecovery(_) => {
                panic!("expected Failed after stamping a failed iteration")
            }
        }
    }
}
