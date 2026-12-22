// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A value bound under `with:` that the task never reads — a check HINT (#2558).
//!
//! `with:` is a task's one way to see another task's value, and a value nothing reads never
//! reaches the work: an `infer:` whose `notes` binding is missing from its prompt sends the model
//! no notes, under a green check. The scan names the binding and says how to read it.
//!
//! **What the advice never offers**: to remove the binding, or to write an `after:` entry in its
//! place. A binding is also an edge, and the edges of one producer intersect: beside a read
//! `.status`, an unread `.output` is what keeps a deploy from running after failed tests. No one
//! predicate says what a value or an error edge admits either (each lets a skipped producer
//! through). Who bound it for the order leaves it where it is.
//!
//! **What counts as a read**: `${{ with.<name> }}` anywhere in the task, that is the fields of its
//! verb at any depth (the args of a builtin, an MCP tool or a child workflow, and the prompt,
//! `vision:`, `images:`, `skills:` and `tools:` of an agent included), its `when:`, `for_each:`,
//! `extract:`, `returns:` and `on_error:`, and another value under `with:`.
//!
//! **What stays silent**, since a wrong hint is worse than none:
//! - a task whose reads cannot be listed: an expression that does not parse, `with` read whole or
//!   at a computed key, a mistyped `${ with.x }`, a `{ file: }` this door did not read;
//! - a binding that the `silent-literal` hint already names as a mustache island: one defect, one
//!   row;
//! - a value that `on_error: { recover: … }` reads at its source (`recover: ${{ tasks.seed.output }}`
//!   beside `seed: ${{ tasks.seed.output }}`): it does reach the task.
//!
//! Advisory, never a refusal: the run is legal.

use std::collections::BTreeSet;
use std::fmt::Write as _;

use nika_schema::expression::{
    Expr, NamespaceRef, expr_refs, scan_templates, single_brace_reference_heads,
};
use nika_schema::raw::{ForEachValue, ProjectFileRef, RawAction, RawTask, RawWorkflow};
use nika_schema::types::OnErrorAction;
use nika_types::suggest::did_you_mean;
use serde_json::Value;

use crate::edges::{group_refs_in_value, task_refs_in_value};
use crate::scan::action_surfaces;
use crate::schema_typing::collect_value_strings;
use crate::silent_literal;

/// Every binding its task never reads: `(task id, advice)` rows in declaration order.
#[must_use]
pub fn scan(wf: &RawWorkflow) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for task in &wf.tasks {
        scan_task(&task.value, &mut out);
    }
    out
}

fn scan_task(task: &RawTask, out: &mut Vec<(String, String)>) {
    if task.with.is_empty() || holds_unread_file(&task.action) {
        return;
    }
    let Some(read) = names_read(&task_strings(task)) else {
        return;
    };
    let id = task.id.value.as_str();
    let meant = silent_literal::bindings_meant(task);
    for (name, value) in &task.with {
        let name = name.value.as_str();
        if read.contains(name) || meant.contains(name) || recovers(task, &value.value) {
            continue;
        }
        out.push((id.to_owned(), advice(task, &read, name, &value.value)));
    }
}

/// Whether the task's `on_error: { recover: … }` reads every task value `bound` reads: it is the
/// one place that may name `tasks.*` beside `with:`.
fn recovers(task: &RawTask, bound: &Value) -> bool {
    let Some(OnErrorAction::Recover(fallback)) = task.on_error.as_ref().map(|e| &e.value.action)
    else {
        return false;
    };
    let (mut reads, mut recovered) = (Vec::new(), Vec::new());
    task_refs_in_value(bound, &mut reads);
    task_refs_in_value(&fallback.value, &mut recovered);
    !reads.is_empty() && reads.iter().all(|read| recovered.contains(read))
}

/// The fact, and the one gesture that changes nothing else: read the binding, or leave it where the
/// order it holds is the point. When the task reads a name close to it that no binding has, that
/// name is the likely slip and the advice says it.
fn advice(task: &RawTask, read: &BTreeSet<String>, name: &str, value: &Value) -> String {
    let id = task.id.value.as_str();
    let undeclared = (read.iter().map(String::as_str))
        .filter(|read| !task.with.iter().any(|(bound, _)| bound.value == *read));
    if let Some(slip) = did_you_mean(name, undeclared) {
        return format!(
            "`with.{name}` is never read by `{id}`, which reads `with.{slip}`, a name no binding \
             has; read it as `${{{{ with.{name} }}}}`"
        );
    }
    let mut out =
        format!("`with.{name}` is never read by `{id}`; read it as `${{{{ with.{name} }}}}`");
    let waited = producers(value);
    if !waited.is_empty() {
        let _ = write!(
            out,
            ", or leave it if you only want `{id}` to wait for {}",
            waited.join(" and ")
        );
    }
    out
}

/// What a bound value makes its task wait for, each once: the tasks it reads, then the groups.
fn producers(value: &Value) -> Vec<String> {
    let (mut tasks, mut groups) = (Vec::new(), Vec::new());
    task_refs_in_value(value, &mut tasks);
    group_refs_in_value(value, &mut groups);
    let tasks = tasks.into_iter().map(|(id, _)| id);
    let mut out: Vec<String> = Vec::new();
    for named in (tasks
        .filter(|id| !id.is_empty())
        .map(|id| format!("`{id}`")))
    .chain(groups.iter().map(|name| format!("the group `{name}`")))
    {
        if !out.contains(&named) {
            out.push(named);
        }
    }
    out
}

/// The `with:` names the texts read. `None` when they cannot all be listed: an expression that
/// does not parse (the reference scan refuses it), `with` read whole or at an index that is not a
/// name, or a `${ with.x }` that lost a brace (refused on its own).
fn names_read(texts: &[&str]) -> Option<BTreeSet<String>> {
    let mut read = BTreeSet::new();
    for text in texts {
        let mistyped = single_brace_reference_heads(text);
        if (mistyped.iter()).any(|head| head.trim_start().starts_with("with")) {
            return None;
        }
        for island in scan_templates(text).ok()? {
            read.extend(names_in(&island.expr)?);
        }
    }
    Some(read)
}

/// The `with:` names one expression reads, or `None` when it reads `with` itself.
fn names_in(expr: &Expr) -> Option<Vec<String>> {
    (expr_refs(expr).into_iter())
        .filter_map(|reference| match reference {
            NamespaceRef::With(name) => Some((!name.is_empty()).then_some(name)),
            _ => None,
        })
        .collect()
}

/// Every string of the task an expression may sit in, its own `with:` values included (a value
/// may read another binding).
fn task_strings(task: &RawTask) -> Vec<&str> {
    let mut texts = verb_strings(&task.action);
    texts.extend(task.when.iter().filter_map(|when| when.value.as_expr()));
    match task.for_each.as_ref().map(|each| &each.value) {
        Some(ForEachValue::Expression(source)) => texts.push(source),
        Some(ForEachValue::List(items)) => collect_value_strings(items, &mut texts),
        _ => {}
    }
    for (_, value) in &task.with {
        collect_value_strings(&value.value, &mut texts);
    }
    texts.extend(
        task.extract
            .iter()
            .map(|(_, program)| program.value.as_str()),
    );
    if let Some(returns) = &task.returns {
        collect_value_strings(&returns.value, &mut texts);
    }
    if let Some(on_error) = &task.on_error
        && let OnErrorAction::Recover(value) = &on_error.value.action
    {
        collect_value_strings(&value.value, &mut texts);
    }
    texts
}

/// Every string of the verb: the surfaces the reference scan reads, plus the fields it leaves to
/// another rule (an agent's images, tools, skills and `vision:`, an authored `schema:`, the target
/// of a child workflow call).
fn verb_strings(action: &RawAction) -> Vec<&str> {
    let (strings, values) = action_surfaces(action);
    let mut texts: Vec<&str> = strings.iter().map(|text| text.value.as_str()).collect();
    for value in values {
        collect_value_strings(&value.value, &mut texts);
    }
    match action {
        RawAction::Infer(infer) => {
            if let Some(schema) = &infer.schema {
                collect_value_strings(&schema.value, &mut texts);
            }
        }
        RawAction::Agent(agent) => {
            texts.extend(agent.tools.iter().map(|tool| tool.value.as_str()));
            texts.extend(agent.skills.iter().map(|skill| skill.value.as_str()));
            texts.extend(agent.vision.iter().filter_map(|entry| match &entry.value {
                nika_schema::raw::VisionInput::File { path } => Some(path.value.as_str()),
                nika_schema::raw::VisionInput::Url { url } => Some(url.value.as_str()),
                _ => None,
            }));
            if let Some(schema) = &agent.schema {
                collect_value_strings(&schema.value, &mut texts);
            }
            if let Some(images) = &agent.images {
                texts.extend(images.value.save.iter().map(|save| save.value.as_str()));
                let draw = images.value.draw.iter();
                texts.extend(draw.map(|draw| draw.value.model.value.as_str()));
            }
        }
        RawAction::Invoke(invoke) => {
            texts.extend(invoke.workflow().map(|target| target.value.as_str()));
        }
        _ => {}
    }
    texts
}

/// Whether the verb names a `{ file: }` this door did not read: its text may read any binding.
fn holds_unread_file(action: &RawAction) -> bool {
    let unread = |file: &Option<ProjectFileRef>| file.as_ref().is_some_and(|f| !f.composed);
    match action {
        RawAction::Infer(a) => {
            unread(&a.prompt_file) || unread(&a.system_file) || unread(&a.schema_file)
        }
        RawAction::Agent(a) => {
            unread(&a.prompt_file) || unread(&a.system_file) || unread(&a.schema_file)
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests;
