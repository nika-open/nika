// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The words of the launch refusal a budget owes (NIKA-1709). The figure it compares is a floor,
//! the DECLARED limits on the cheapest path (gates closed, first try): three items under
//! `max_items: 300` are judged as three hundred, and a gated task or a second try adds to it. So
//! the words say « at its declared limits » and « at least », then name the task that adds most to
//! the figure, the limits that make it, and which one to lower (#2563). One line: the run, its
//! JSON envelope, the dry run and an armed beat's readiness all print it as it is. The figures are
//! the caller's; nothing is priced here.
//!
//! What one task adds is told in two texts: how its figure is made, then how to make it smaller.

use nika_schema::raw::{ForEachValue, RawAction, RawTask, RawWorkflow};

/// The refusal of a `floor` over its `budget`, naming the task that adds most to it by its two
/// texts (`largest`), or where to look when none is known.
#[must_use]
pub fn floor_refusal_words(floor: f64, budget: f64, largest: Option<(String, String)>) -> String {
    let advice = largest.map_or_else(
        || "lower the limits `nika check` shows, or raise the ceiling".to_owned(),
        |(what, lower)| format!("its largest part is {what} · {lower}"),
    );
    format!(
        "refusing to start: at its declared limits this workflow spends at least {} on its \
         cheapest path, over --max-cost-usd {} · {advice}\n",
        dollars(floor),
        dollars(budget)
    )
}

/// The two texts of an `infer:` or `agent:` task that adds `usd`: its `items` × its token bound,
/// or × one request for a `model` billed by the request.
#[must_use]
pub fn model_floor_words(
    wf: &RawWorkflow,
    task: &RawTask,
    (items, max_tokens): (u64, Option<u64>),
    model: Option<&str>,
    usd: f64,
) -> (String, String) {
    let by_request = model.is_some_and(|m| crate::free_output_call_usd(m).is_some());
    let per_item = match (&task.action, max_tokens) {
        (RawAction::Agent(_), Some(tokens)) if !by_request => {
            format!("{} tokens (max_tokens_total)", grouped(tokens))
        }
        (_, Some(tokens)) if !by_request => {
            format!("{} output tokens (max_tokens)", grouped(tokens))
        }
        _ => "1 request".to_owned(),
    };
    let capped = is_capped(wf, task, items);
    let times = match items {
        1 => String::new(),
        many if capped => format!("up to {} items (max_items) × ", grouped(many)),
        many => format!("{} items × ", grouped(many)),
    };
    let tokens = match &task.action {
        _ if by_request => None,
        RawAction::Agent(_) => Some("max_tokens_total"),
        _ => Some("max_tokens"),
    };
    let limits: Vec<&str> = capped
        .then_some("max_items")
        .into_iter()
        .chain(tokens)
        .collect();
    let lower = if limits.is_empty() {
        "choose a cheaper model, or raise the ceiling".to_owned()
    } else {
        let limits = limits.join(" or ");
        format!("lower {limits} to what the job needs, or raise the ceiling")
    };
    let what = format!(
        "task `{}`: {times}{per_item} = {}",
        task.id.value,
        dollars(usd)
    );
    (what, lower)
}

/// Whether the `items` a task is priced for are its `max_items`, not a list the check counted.
fn is_capped(wf: &RawWorkflow, task: &RawTask, items: u64) -> bool {
    let unknown = matches!(
        task.for_each.as_ref().map(|list| &list.value),
        Some(ForEachValue::Expression(list)) if crate::static_literal_of(wf, list).is_none()
    );
    unknown && (task.max_items.as_ref()).is_some_and(|cap| u64::from(cap.value) == items)
}

/// The two texts of a task that calls a child workflow: the child's own limits make its `usd`.
#[must_use]
pub fn child_floor_words(task: &str, target: &str, usd: f64) -> (String, String) {
    let target = target.escape_debug();
    (
        format!("task `{task}`: it runs {target} = {}", dollars(usd)),
        format!("lower the limits in {target}, or raise the ceiling"),
    )
}

/// The two texts of a task that adds `usd` by its `calls` to a paid `tool`.
#[must_use]
pub fn tool_floor_words(task: &str, tool: &str, calls: u64, usd: f64) -> (String, String) {
    let times = if calls == 1 { "call" } else { "calls" };
    let calls = grouped(calls);
    (
        format!(
            "task `{task}`: {calls} {times} to {tool} = {}",
            dollars(usd)
        ),
        "ask for less there, or raise the ceiling".to_owned(),
    )
}

/// `usd` at six decimals, less the zeros past the cents: `$0.72`, `$0.000019`.
fn dollars(usd: f64) -> String {
    let six = format!("{usd:.6}");
    match six.split_once('.') {
        Some((whole, decimals)) => format!("${whole}.{:0<2}", decimals.trim_end_matches('0')),
        None => format!("${six}"),
    }
}

/// `count` with its thousands apart: `2,000`.
fn grouped(count: u64) -> String {
    let digits = count.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (at, digit) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{dollars, grouped};

    /// A figure keeps its cents and never rounds a small one away.
    #[test]
    fn a_figure_keeps_its_cents_and_its_small_decimals() {
        let said = [0.72, 0.000_019, 12.5, 3.0, 0.0102].map(dollars);
        assert_eq!(said, ["$0.72", "$0.000019", "$12.50", "$3.00", "$0.0102"]);
        let counts = [7, 300, 2_000, 1_234_567].map(grouped);
        assert_eq!(counts, ["7", "300", "2,000", "1,234,567"]);
    }
}
