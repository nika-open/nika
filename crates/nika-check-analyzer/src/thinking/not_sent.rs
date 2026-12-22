// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! What of a task's `thinking:` its route is not sent (#2587).
//!
//! `thinking: { enabled, budget_tokens }` was parsed and, on most routes, dropped without a word:
//! a task that asked for no reasoning was billed its reasoning. A route is now sent the part its
//! provider takes ([`nika_catalog::carries_thinking_switch`],
//! [`nika_catalog::carries_thinking_budget`], which the wires read too), and [`thinking_not_sent`]
//! says the rest, one line per route the file gives the task. A line is a hint, never a refusal:
//! a file that runs today keeps running.
//!
//! No claim on a model only the run knows, on a seat the machine picks unasked, on the mock, on a
//! decision model, on what a finding already refuses, or on an off switch that asks nothing of a
//! model recorded as unable to reason. A model the catalog records no reasoning for is unknown,
//! never one that cannot reason: its line says that nothing is sent and that it decides.

use nika_catalog::ModelInterface;
use nika_catalog::types::model::{ModelCapabilities, ThinkingOff};
use nika_schema::raw::{RawAction, RawInferAction, RawTask, RawWorkflow, Thinking};
use nika_schema::selection::Selection;
use nika_types::access::{AccessProtocol, AccessRequirement, HarnessRuntime};

use super::{ThinkingFinding, judged_model, refused_as_dead};

/// One line per task and route whose `thinking:`, or a part of it, is not sent.
#[must_use]
pub fn thinking_not_sent(wf: &RawWorkflow) -> Vec<ThinkingFinding> {
    let mut lines: Vec<ThinkingFinding> = Vec::new();
    for task in &wf.tasks {
        let RawAction::Infer(action) = &task.value.action else {
            continue;
        };
        let Some(thinking) = action.thinking.as_ref().map(|t| &t.value) else {
            continue;
        };
        let id = task.value.id.value.as_str();
        for (asked, model) in routes(wf, &task.value, action) {
            let line = match asked.as_ref().and_then(seat_of) {
                Some((seat, acp)) => seat_line(id, thinking, &seat, acp),
                None => model.as_deref().and_then(|judged| {
                    let (provider, name) = judged.split_once('/')?;
                    let route = Route {
                        id,
                        judged,
                        provider,
                        name,
                        effort: asked.as_ref().and_then(|asked| asked.effort.as_deref()),
                        own_budget: typed_answer_budget(&task.value, action, (provider, name)),
                    };
                    route_line(&route, thinking)
                }),
            };
            lines.extend(line.filter(|line| !lines.contains(line)));
        }
    }
    lines
}

/// Whether the `thinking: { enabled: false }` of `action` turns the reasoning of `provider`/`name`
/// off, by a field the route is sent. An explicit effort outranks the switch, and an agent
/// application is sent neither.
pub(crate) fn switched_off(
    wf: &RawWorkflow,
    task: &RawTask,
    action: &RawInferAction,
    (provider, name): (&str, &str),
) -> bool {
    let off = (action.thinking.as_ref()).is_some_and(|thinking| !thinking.value.enabled);
    off && nika_catalog::carries_thinking_switch(provider, name, false)
        && routes(wf, task, action)
            .iter()
            .filter_map(|(asked, _)| asked.as_ref())
            .all(|asked| asked.effort.is_none() && seat_of(asked).is_none())
}

/// Whether the catalog records that `provider`/`name` reasons only when a budget asks for it, or
/// never does.
pub(crate) fn off_by_default(provider: &str, name: &str) -> bool {
    capabilities(provider, name).reasoning_facts.thinking_off == Some(ThinkingOff::ByDefault)
        || cannot_reason(provider, name)
}

/// Whether the catalog records that `provider`/`name` cannot reason: its rule says that it does
/// not by default and records no reasoning to ask for. A rule that says neither leaves the model
/// unknown (#2602).
pub(crate) fn cannot_reason(provider: &str, name: &str) -> bool {
    let caps = capabilities(provider, name);
    !caps.reasoning && caps.reasoning_facts.reasons_by_default == Some(false)
}

/// The thinking budget the route of `provider`/`name` is sent without being asked, to keep
/// `max_tokens` for the task's typed answer ([`nika_catalog::typed_answer_thinking_budget`]):
/// typed by `schema:`, `returns:` or `classify:`, and capped.
pub(crate) fn typed_answer_budget(
    task: &RawTask,
    action: &RawInferAction,
    (provider, name): (&str, &str),
) -> Option<u32> {
    let typed = action.schema.is_some()
        || action.schema_file.is_some()
        || action.classify.is_some()
        || task.returns.is_some();
    (typed && action.max_tokens.is_some())
        .then(|| nika_catalog::typed_answer_thinking_budget(provider, name))
        .flatten()
}

/// The capabilities of the model `provider`/`name` names, a catalog nickname read as its model.
fn capabilities(provider: &str, name: &str) -> ModelCapabilities {
    let wire = nika_catalog::nickname_wire(provider, name).unwrap_or(name);
    nika_catalog::model_capabilities(provider, wire)
}

/// Every route the file gives `task`, with the model it runs there when that is known: its
/// selection (each member of a choice an input picks from), then each alternative of its
/// `fallback:` list. One route with nothing asked when the file selects none.
fn routes(
    wf: &RawWorkflow,
    task: &RawTask,
    action: &RawInferAction,
) -> Vec<(Option<AccessRequirement>, Option<String>)> {
    let own = judged_model(wf, action.model.as_ref());
    let selection = Selection::of_task(wf, task);
    let mut routes: Vec<_> = (selection.iter())
        .flat_map(Selection::candidates)
        .map(|asked| (Some(asked), own.clone()))
        .collect();
    if routes.is_empty() {
        routes.push((None, own.clone()));
    }
    for (asked, model) in selection.iter().flat_map(Selection::alternatives) {
        let model = model.map(str::to_owned).or_else(|| own.clone());
        routes.push((Some(asked), model));
    }
    routes
}

/// The agent application a selection asks for, by its id or by the `acp` protocol alone, and
/// whether it speaks that protocol; `None` for a provider's API and a local server.
fn seat_of(asked: &AccessRequirement) -> Option<(String, bool)> {
    let acp = asked.effective_protocol() == Some(AccessProtocol::Acp);
    match asked.via.as_deref() {
        Some(via) => HarnessRuntime::lookup(via).map(|_| (format!("`{via}`"), acp)),
        None => acp.then(|| ("the agent application the run picks".to_owned(), acp)),
    }
}

/// The line of a task on the agent application `seat`, which is sent no part of `thinking:`. A
/// budget over `acp` is refused by the run, and the seat's own line says that.
fn seat_line(id: &str, thinking: &Thinking, seat: &str, acp: bool) -> Option<ThinkingFinding> {
    if thinking.enabled && thinking.budget_tokens.is_some() && acp {
        return None;
    }
    Some(ThinkingFinding::new(
        id.to_owned(),
        seat.trim_matches('`').to_owned(),
        format!(
            "`thinking:` on `{id}` is not sent to {seat}: an agent application decides itself \
             how much its model reasons. Remove the block, or run the task on a provider's API \
             that takes it"
        ),
    ))
}

/// One provider route of a task, with what its line depends on beside the block.
struct Route<'a> {
    id: &'a str,
    /// The seat as the file names it, then its two halves.
    judged: &'a str,
    provider: &'a str,
    name: &'a str,
    /// The reasoning effort asked beside the block.
    effort: Option<&'a str>,
    /// The budget the route is sent unasked, for a typed answer ([`typed_answer_budget`]).
    own_budget: Option<u32>,
}

/// The line of a task on a provider's API or a local server, naming the part of `thinking:` that
/// the route is not sent.
fn route_line(route: &Route<'_>, thinking: &Thinking) -> Option<ThinkingFinding> {
    let Route {
        judged,
        provider,
        name,
        ..
    } = *route;
    if nika_catalog::is_mock_model(judged)
        || nika_catalog::find_provider(provider).is_none()
        || nika_catalog::model_interface(judged) == ModelInterface::Decision
        || (thinking.enabled && refused_as_dead(provider, name, judged))
    {
        return None;
    }
    let why = match (thinking.enabled, thinking.budget_tokens) {
        (false, _) => off_line(route)?,
        (true, Some(budget)) => budget_line(route, budget)?,
        (true, None) => on_line(route)?,
    };
    Some(ThinkingFinding::new(
        route.id.to_owned(),
        judged.to_owned(),
        why,
    ))
}

/// `enabled: false`, when the route is sent no switch or an effort outranks it.
fn off_line(route: &Route<'_>) -> Option<String> {
    let Route {
        id,
        judged,
        provider,
        name,
        ..
    } = *route;
    if nika_catalog::carries_thinking_switch(provider, name, false) {
        return route.effort.map(|effort| {
            format!(
                "`thinking: {{ enabled: false }}` on `{id}` is not sent beside the reasoning \
                 effort `{effort}`, which asks `{judged}` to reason. Remove one of the two"
            )
        });
    }
    if off_by_default(provider, name) {
        return None;
    }
    let what = format!("`thinking: {{ enabled: false }}` on `{id}` is not sent to `{judged}`");
    Some(match route.own_budget {
        Some(0) => format!(
            "{what}, but a thinking budget of 0 is, to keep `max_tokens` for the typed answer: it \
             asks for no reasoning. Without a typed answer or without `max_tokens`, nothing is sent"
        ),
        Some(least) => format!(
            "{what}, but a thinking budget of {least}, the least this model takes, is, to keep \
             `max_tokens` for the typed answer: the model still reasons within it"
        ),
        None if capabilities(provider, name).reasoning => format!(
            "{what}: Nika carries no switch on this route, so the model may still reason, billed \
             as output. Give `max_tokens` room for its reasoning and the answer, or seat a \
             no-think variant"
        ),
        None => format!(
            "{what}: nothing is sent for this model, which decides itself whether it reasons, \
             billed as output. Give `max_tokens` room for a reasoning and the answer, or remove \
             the line"
        ),
    })
}

/// `budget_tokens`, when the route is sent no budget.
fn budget_line(route: &Route<'_>, budget: u32) -> Option<String> {
    let Route {
        id,
        judged,
        provider,
        ..
    } = *route;
    if nika_catalog::carries_thinking_budget(provider) {
        return None;
    }
    let what = format!("`thinking.budget_tokens: {budget}` on `{id}` is not sent to `{judged}`");
    let ollama = nika_catalog::find_provider(provider).is_some_and(|row| row.id == "ollama");
    Some(if ollama {
        format!(
            "{what}: Ollama takes no number of reasoning tokens, and the run refuses the task \
             before anything is sent. Remove `budget_tokens`"
        )
    } else {
        format!(
            "{what}: Nika sends no number of reasoning tokens on this route, so the model decides \
             how much it reasons. Give `max_tokens` room for its reasoning and the answer"
        )
    })
}

/// `enabled: true` with no budget, when the route is sent nothing for it.
fn on_line(route: &Route<'_>) -> Option<String> {
    let Route {
        id,
        judged,
        provider,
        name,
        ..
    } = *route;
    if nika_catalog::carries_thinking_switch(provider, name, true) {
        return None;
    }
    let what = format!("`thinking: {{ enabled: true }}` on `{id}` is not sent to `{judged}`");
    if let Some(effort) = route.effort {
        return Some(format!(
            "{what}: the reasoning effort `{effort}` beside it is what the route is sent. Remove \
             the block"
        ));
    }
    let budget = nika_catalog::carries_thinking_budget(provider)
        && !nika_catalog::refuses_thinking_budget(provider, name);
    let remedy = if budget {
        ". Add `budget_tokens`, which this provider takes, to ask for reasoning"
    } else {
        ""
    };
    Some(format!(
        "{what}: the model reasons or not as its provider sets it{remedy}"
    ))
}

#[cfg(test)]
mod tests;
