// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A `nika:prompt` gate as a file writes it: which task is one, the answer or the `default:` it
//! carries, the fields it shows, and what an answer may be. Nothing here asks anyone.

use nika_schema::raw::{RawAction, RawTask};
use serde_json::Value;

/// Is this task a direct `invoke: nika:prompt` (the gate's only subject)?
#[must_use]
pub fn is_prompt_task(task: &RawTask) -> bool {
    matches!(
        &task.action,
        RawAction::Invoke(invoke)
            if invoke.tool().map(|t| t.value.as_str()) == Some("nika:prompt")
    )
}

/// Bind an answer as `default:` after the gate has validated its ticket.
#[must_use]
pub fn prompt_task_with_default(task: &RawTask, answer: &Value) -> RawTask {
    let mut bound = task.clone();
    let RawAction::Invoke(invoke) = &mut bound.action else {
        return bound; // unreachable — the gate only calls for a prompt
    };
    if let Some(args) = invoke.args.as_mut() {
        // Preserve non-object args for the builtin's own validation.
        if let Value::Object(map) = &mut args.value {
            map.insert("default".to_owned(), answer.clone());
        }
    } else {
        // Bind even without args; the builtin still validates required fields.
        let span = task.id.span;
        invoke.args = Some(nika_schema::Spanned::new(
            serde_json::json!({ "default": answer }),
            span,
        ));
    }
    bound
}

/// The task's coarse effect classes, sorted for canonical content.
#[must_use]
pub fn effect_classes_of(task: &RawTask) -> Vec<&'static str> {
    let tool = match &task.action {
        RawAction::Invoke(invoke) => invoke.tool().map(|t| t.value.as_str()),
        _ => None,
    };
    let mut names: Vec<&'static str> = nika_cap::EffectClass::classify(task.action.verb(), tool)
        .iter()
        .map(|c| c.as_str())
        .collect();
    names.sort_unstable();
    names
}

/// The prompt's shown fields in rendered `args:` — `mode` (default
/// `confirm`) · `message` · the string `choices` — read ONE way for the
/// approval's canonical content AND the pause payload.
#[must_use]
pub fn prompt_fields(rendered: &Value) -> (String, Option<String>, Vec<String>) {
    let mode = rendered
        .get("mode")
        .and_then(Value::as_str)
        .unwrap_or("confirm")
        .to_owned();
    let message = rendered
        .get("message")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let choices = rendered
        .get("choices")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    (mode, message, choices)
}

/// The answer-shape law (#1284): what a gate MODE accepts — `None` = it
/// fits (unknown modes stay un-judged; the builtin owns them).
#[must_use]
pub fn answer_shape_error(mode: &str, choices: &Value, answer: &Value) -> Option<&'static str> {
    match mode {
        "confirm" if !answer.is_boolean() => Some("a confirm gate takes true or false"),
        "input" if !answer.is_string() => Some("an input gate takes a string (quote it)"),
        "choice"
            if !answer.is_string()
                || choices
                    .as_array()
                    .is_some_and(|items| !items.contains(answer)) =>
        {
            Some("a choice gate takes one of its declared choices as a string")
        }
        _ => None,
    }
}

/// The `default:` a prompt declares, as written: a policy that decides without asking anyone.
#[must_use]
pub fn prompt_default(task: &RawTask) -> Option<&Value> {
    match &task.action {
        RawAction::Invoke(invoke) => invoke.args.as_ref()?.value.get("default"),
        _ => None,
    }
}

/// `task` asking a person: its `default:` left out.
#[must_use]
pub fn prompt_task_without_default(task: &RawTask) -> RawTask {
    let mut asks = task.clone();
    if let RawAction::Invoke(invoke) = &mut asks.action
        && let Some(Value::Object(args)) = invoke.args.as_mut().map(|args| &mut args.value)
    {
        args.remove("default");
    }
    asks
}

/// Whether `task` is a prompt that asks a person: nothing behind it runs on another answer.
#[must_use]
pub fn asks_its_own_question(task: &RawTask) -> bool {
    is_prompt_task(task) && prompt_default(task).is_none()
}
