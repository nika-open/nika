// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A task as its author wrote it, as one canonical value: the raw side of the resume identity
//! (ADR-099 · the definition a journaled success is compared with), and the walk both sides of
//! that identity share. Nothing here dispatches a task or reads a value the run produced;
//! `nika_runtime::resume` hashes what this gives.

use std::collections::BTreeMap;

use nika_schema::Spanned;
use nika_schema::raw::{
    ForEachValue, LiftLaw, RawAction, RawAgentAction, RawCommand, RawExecAction, RawInferAction,
    RawInvokeAction, RawTask, VisionInput,
};
use nika_schema::types::{OnErrorAction, WhenGate};
use serde_json::{Value, json};

use crate::canonical::MARK;
use crate::expr::{self, Scope};
use crate::record::TaskRecord;

/// The `item` stand-in bound during a fan-out key render — the real
/// per-item data participates through the resolved collection itself.
fn item_marker() -> Value {
    Value::String(format!("{MARK}nika:item{MARK}"))
}

/// A walkable stand-in for `item` during a *task-level* fan-out stamp.
///
/// The collection itself is the input identity. This object only has to
/// satisfy `item.field` / nested navigation so a prompt like
/// `${{ item.stem }}` does not fail eligibility (the string marker
/// cannot — CEL's `.field` on a string is `NIKA-VAR-001`). Leaves are
/// the same marker; keys are the union of every element's shape.
#[must_use]
pub fn item_stand_in(items: &Value) -> Value {
    match items {
        Value::Array(arr) => {
            let mut shape = Value::Null;
            for el in arr {
                shape = merge_item_shape(&shape, el);
            }
            mask_item_leaves(&shape)
        }
        other => mask_item_leaves(other),
    }
}

/// Union of two JSON shapes (objects merge keys · arrays pad to max
/// length · a container wins over a scalar · first non-null scalar
/// keeps). Used only to make the stand-in navigable.
fn merge_item_shape(acc: &Value, next: &Value) -> Value {
    match (acc, next) {
        (Value::Null, v) => v.clone(),
        (Value::Object(a), Value::Object(b)) => {
            let mut out = a.clone();
            for (k, bv) in b {
                let existing = out.get(k).cloned().unwrap_or(Value::Null);
                out.insert(k.clone(), merge_item_shape(&existing, bv));
            }
            Value::Object(out)
        }
        (Value::Array(a), Value::Array(b)) => {
            let n = a.len().max(b.len());
            let mut out = Vec::with_capacity(n);
            for i in 0..n {
                let av = a.get(i).unwrap_or(&Value::Null);
                let bv = b.get(i).unwrap_or(&Value::Null);
                out.push(merge_item_shape(av, bv));
            }
            Value::Array(out)
        }
        (Value::Object(_) | Value::Array(_), _) => acc.clone(),
        (_, Value::Object(_) | Value::Array(_)) => next.clone(),
        _ => acc.clone(),
    }
}

/// Replace every leaf with [`item_marker`] so rendered action text never
/// carries a real item value (those already ride in `items`).
fn mask_item_leaves(v: &Value) -> Value {
    match v {
        Value::Object(m) if !m.is_empty() => Value::Object(
            m.iter()
                .map(|(k, child)| (k.clone(), mask_item_leaves(child)))
                .collect(),
        ),
        Value::Array(items) => Value::Array(items.iter().map(mask_item_leaves).collect()),
        _ => item_marker(),
    }
}

/// The task ids a task's definition can observe — its incoming edges
/// (`with:` refs + `after:` targets · the boundary) plus every
/// `tasks.<id>` token in its raw template text. The `--from <task_id>`
/// override walks this REVERSED to force the transitive downstream to
/// re-run even on a hash match (ADR-099 §3). Over-collection is the safe
/// direction (more re-runs, never a wrong skip).
#[must_use]
pub fn referenced_upstreams(task: &RawTask) -> std::collections::BTreeSet<String> {
    let mut out: std::collections::BTreeSet<String> =
        nika_check::analyzer::edges::producer_ids(task)
            .into_iter()
            .collect();
    if let Some(def) = definition_value(task) {
        scan_task_refs(&def.to_string(), &mut out);
    }
    out
}

/// Collect every `tasks.<snake_case_id>` token in `text` (task ids are
/// checker-enforced `snake_case`, so the boundary scan is exact enough —
/// and a false positive only ever forces an extra re-run).
fn scan_task_refs(text: &str, out: &mut std::collections::BTreeSet<String>) {
    let mut rest = text;
    while let Some(at) = rest.find("tasks.") {
        let after = &rest[at + "tasks.".len()..];
        let end = after
            .find(|c: char| !(c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_'))
            .unwrap_or(after.len());
        if end > 0 {
            out.insert(after[..end].to_owned());
        }
        rest = &after[end..];
    }
}

/// Does this task's behavior depend on the run's DEFAULT model? True
/// when its action is
/// an infer/agent WITHOUT its own `model:` — those resolve against the
/// envelope/`--model` default at dispatch, so that default is part of
/// their behavior (#409).
#[must_use]
pub fn reads_default_model(task: &RawTask) -> bool {
    let action_reads = |action: &RawAction| match action {
        RawAction::Infer(a) => a.model.is_none(),
        RawAction::Agent(a) => a.model.is_none(),
        _ => false,
    };
    action_reads(&task.action)
}

/// The task's own literal `model:` (an infer/agent that pins one) — a
/// templated model is not a static fact (`None` · the lane map never
/// carries it either).
#[must_use]
pub fn task_model(task: &RawTask) -> Option<&str> {
    let model = match &task.action {
        RawAction::Infer(a) => a.model.as_ref(),
        RawAction::Agent(a) => a.model.as_ref(),
        _ => None,
    }?;
    (!model.value.contains("${{")).then_some(model.value.as_str())
}

/// The R-1 detector (P3): does this task run an infer/agent action
/// (main verb or any `on_finally` mini)? Those tasks' identities carry
/// the access pin; every other action kind never reads it.
#[must_use]
pub fn touches_intelligence(task: &RawTask) -> bool {
    let is_ai = |a: &RawAction| matches!(a, RawAction::Infer(_) | RawAction::Agent(_));
    is_ai(&task.action)
}

/// Every STATIC child-workflow target this task carries (the main verb
/// plus every `on_finally` mini) — the `skill_paths` twin for spec 14.
/// A `tool:` invoke never lands here: its identity is the tool ref plus
/// its args alone, unchanged.
#[must_use]
pub fn workflow_targets(task: &RawTask) -> Vec<&str> {
    fn of(action: &RawAction) -> Option<&str> {
        match action {
            RawAction::Invoke(a) => match &a.target {
                nika_schema::raw::RawInvokeTarget::Workflow(w) => Some(w.value.as_str()),
                nika_schema::raw::RawInvokeTarget::Tool(_) => None,
            },
            _ => None,
        }
    }
    of(&task.action).into_iter().collect()
}

/// Every `skills:` path this task carries — declaration order ·
/// duplicates deduped by the map they land in. The per-task twin of
/// `nika_schema::skill_refs`.
#[must_use]
pub fn skill_paths(task: &RawTask) -> Vec<&str> {
    fn of(action: &RawAction) -> Vec<&str> {
        match action {
            RawAction::Agent(a) => a.skills.iter().map(|s| s.value.as_str()).collect(),
            _ => Vec::new(),
        }
    }
    of(&task.action)
}

/// The behavior-bearing fields as WRITTEN (ADR-099 §1: the verb body ·
/// `with:` · `output:` · `retry:`/`on_error:`/`on_finally:` · `when:` ·
/// `for_each:` — plus the scheduling knobs that change behavior). `None`
/// on any `#[non_exhaustive]` form this recipe does not know. (W2
/// re-keyed the definition — `after:` replaced `depends_on` · prior
/// resume caches re-run one-shot, the assumed pre-1.0 cost.)
///
/// The W6 semantic hash (`nika_runtime::proof`) reuses THIS span-free
/// desugared projection as a task's semantic subtree — one
/// canonicalization discipline for both the resume identity and the
/// semantic hash it generalizes (spec 15 · "seed: the `ResumeKey`'s
/// JCS+blake3 definition hash, generalized").
#[must_use]
pub fn definition_value(task: &RawTask) -> Option<Value> {
    let mut definition = json!({
        "after": task.after.iter()
            .map(|(target, pred)| json!([target.value, pred.value.as_str()]))
            .collect::<Vec<_>>(),
        "when": when_value(task.when.as_ref()),
        "for_each": for_each_raw(task.for_each.as_ref())?,
        "max_parallel": task.max_parallel.as_ref().map(|m| m.value),
        "fail_fast": task.fail_fast.as_ref().map(|f| f.value),
        "retry": retry_value(task),
        "on_error": on_error_value(task)?,
        "timeout_ms": task.timeout.as_ref().map(duration_ms),
        "with": raw_with_object(&task.with),
        "output": task.extract.iter()
            .map(|(name, program)| (name.value.clone(), Value::String(program.value.clone())))
            .collect::<serde_json::Map<_, _>>(),
        "action": action_value(&task.action, None)?,
    });
    // `max_items` (#1510) changes what the fan REFUSES, so it is identity
    // — keyed only when declared, so every pre-existing definition hash
    // (and the journals that carry them) stays byte-identical.
    if let Some(cap) = &task.max_items {
        definition["max_items"] = json!(cap.value);
    }
    // The fan's pace and its deadline (#2273 · #2275) change when items
    // start and what the fan gives up: identity, keyed only when declared.
    if let Some(pace) = &task.min_interval {
        definition["min_interval_ms"] = json!(duration_ms(pace));
    }
    if let Some(deadline) = &task.deadline {
        definition["deadline_ms"] = json!(duration_ms(deadline));
    }
    Some(definition)
}

/// The authored fields of `task` that [`definition_value`] leaves out, since
/// none changes what a settled task gave: its group, its `lift:` doors and its
/// `returns:`. A ticket binds them beside the definition. `None` = a door this
/// recipe does not know.
#[must_use]
pub fn authored_beside(task: &RawTask) -> Option<Value> {
    let lift = (task.lift.iter())
        .map(|door| {
            let law = match door.law.value {
                LiftLaw::Taint => "taint",
                LiftLaw::DataAsCode => "data-as-code",
                _ => return None,
            };
            Some(json!({
                "because": door.because.value,
                "from": door.from.as_ref().map(|from| &from.value),
                "law": law,
            }))
        })
        .collect::<Option<Vec<Value>>>()?;
    Some(json!({
        "group": task.group.as_ref().map(|group| &group.value),
        "lift": lift,
        "returns": task.returns.as_ref().map(|returns| &returns.value),
    }))
}

/// The fields of a verb's body that [`action_value`] leaves out, as written: how an `exec:` reads
/// what its program prints, the images an `agent:` is sent and the ones it may draw. A ticket
/// names them beside the definition. No hash holds them, neither a task's nor a question's: an
/// earlier version journaled both without them, and what it settled or asked is still known.
/// `null` where the task declares none. `None` = a form this recipe does not know.
#[must_use]
pub fn action_beside(action: &RawAction) -> Option<Value> {
    Some(match action {
        RawAction::Exec(exec) => match &exec.decode {
            None => Value::Null,
            Some(decode) => json!({ "decode": decode.value.to_string() }),
        },
        RawAction::Agent(agent) => {
            let draw = (agent.images.as_ref()).and_then(|images| images.value.draw.as_ref());
            if draw.is_none() && agent.vision.is_empty() {
                return Some(Value::Null);
            }
            let draw = draw.map(|draw| {
                json!({
                    "max": draw.value.max.as_ref().map(|max| max.value),
                    "model": draw.value.model.value,
                })
            });
            json!({ "draw": draw, "vision": vision_value(&agent.vision, None)? })
        }
        RawAction::Infer(_) | RawAction::Invoke(_) => Value::Null,
        // A future verb is out of this recipe.
        _ => return None,
    })
}

fn when_value(when: Option<&Spanned<WhenGate>>) -> Value {
    match when.map(|w| &w.value) {
        None => Value::Null,
        // CLOSED vocabulary (nika-vocab) — both gate forms named.
        Some(WhenGate::Literal(b)) => json!({ "literal": b }),
        Some(WhenGate::Expr(e)) => json!({ "expr": e }),
    }
}

fn for_each_raw(for_each: Option<&Spanned<ForEachValue>>) -> Option<Value> {
    Some(match for_each.map(|f| &f.value) {
        None => Value::Null,
        Some(ForEachValue::Expression(e)) => json!({ "expr": e }),
        Some(ForEachValue::List(v)) => json!({ "list": v }),
        Some(_) => return None,
    })
}

fn retry_value(task: &RawTask) -> Value {
    match task.retry.as_ref().map(|r| &r.value) {
        None => Value::Null,
        Some(retry) => json!({
            "max_attempts": retry.max_attempts,
            "backoff_ms": retry.backoff_ms,
            "backoff_strategy": retry.backoff_strategy.to_string(),
            "backoff_max_ms": retry.backoff_max_ms,
            "jitter": retry.jitter,
            "on_codes": retry.on_codes,
        }),
    }
}

fn on_error_value(task: &RawTask) -> Option<Value> {
    let Some(on_error) = task.on_error.as_ref().map(|o| &o.value) else {
        return Some(Value::Null);
    };
    let action = match &on_error.action {
        OnErrorAction::Recover(v) => json!({ "recover": v.value }),
        OnErrorAction::Skip => json!("skip"),
        _ => return None,
    };
    Some(json!({
        "action": action,
        "on_codes": on_error.on_codes.iter().map(|c| c.value.clone()).collect::<Vec<_>>(),
    }))
}

fn duration_ms(d: &Spanned<std::time::Duration>) -> u64 {
    u64::try_from(d.value.as_millis()).unwrap_or(u64::MAX)
}

/// The raw `with:` pairs as an object — JCS sorts the keys, so authored
/// order never leaks into the hash (trap 3/5 · never completion order).
fn raw_with_object(with: &[(Spanned<String>, Spanned<Value>)]) -> Value {
    Value::Object(
        with.iter()
            .map(|(k, v)| (k.value.clone(), v.value.clone()))
            .collect(),
    )
}

/// Whether the task's `with:` folds a group (`${{ group.<name> }}`).
#[must_use]
pub fn folds_a_group(task: &RawTask) -> bool {
    let mut names = Vec::new();
    for (_key, value) in &task.with {
        nika_check::analyzer::edges::group_refs_in_value(&value.value, &mut names);
    }
    !names.is_empty()
}

/// The records with their clock readings cleared — the start, the end and
/// the duration never enter a key (ADR-099).
#[must_use]
pub fn without_clocks(records: &BTreeMap<String, TaskRecord>) -> BTreeMap<String, TaskRecord> {
    records
        .iter()
        .map(|(id, record)| {
            let mut record = record.clone();
            record.started_at = None;
            record.ended_at = None;
            record.duration_ms = None;
            (id.clone(), record)
        })
        .collect()
}

/// One verb body as a canonical payload. `scope: None` = the RAW template
/// strings (definition side) · `Some` = every templated field rendered to
/// the value it resolves to (input side). ONE walk for both sides, so a
/// field can never be covered by one hash and missed by the other.
#[must_use]
pub fn action_value(action: &RawAction, scope: Option<&Scope<'_>>) -> Option<Value> {
    Some(match action {
        RawAction::Infer(a) => json!({ "infer": infer_value(a, scope)? }),
        RawAction::Exec(a) => json!({ "exec": exec_value(a, scope)? }),
        RawAction::Invoke(a) => json!({ "invoke": invoke_value(a, scope)? }),
        RawAction::Agent(a) => json!({ "agent": agent_value(a, scope)? }),
        // A future verb is out of this recipe — not eligible.
        _ => return None,
    })
}

/// A templated string field — raw, or rendered to its resolved value.
fn text(s: &Spanned<String>, scope: Option<&Scope<'_>>) -> Option<Value> {
    match scope {
        None => Some(Value::String(s.value.clone())),
        Some(sc) => expr::render_json(&Value::String(s.value.clone()), sc).ok(),
    }
}

/// An optional templated string field (`Null` when absent).
fn opt_text(s: Option<&Spanned<String>>, scope: Option<&Scope<'_>>) -> Option<Value> {
    match s {
        None => Some(Value::Null),
        Some(s) => text(s, scope),
    }
}

/// A templated JSON field (`args:` · `schema:`) — raw, or deep-rendered.
fn json_field(v: Option<&Spanned<Value>>, scope: Option<&Scope<'_>>) -> Option<Value> {
    match (v, scope) {
        (None, _) => Some(Value::Null),
        (Some(v), None) => Some(v.value.clone()),
        (Some(v), Some(sc)) => expr::render_json(&v.value, sc).ok(),
    }
}

/// The images of a `vision:` list, each by its path or its address.
fn vision_value(images: &[Spanned<VisionInput>], scope: Option<&Scope<'_>>) -> Option<Vec<Value>> {
    (images.iter())
        .map(|v| match &v.value {
            VisionInput::File { path } => text(path, scope).map(|p| json!({ "file": p })),
            VisionInput::Url { url } => text(url, scope).map(|u| json!({ "url": u })),
            _ => None,
        })
        .collect()
}

fn infer_value(a: &RawInferAction, scope: Option<&Scope<'_>>) -> Option<Value> {
    let vision = vision_value(&a.vision, scope)?;
    let mut value = json!({
        "prompt": text(&a.prompt, scope)?,
        "system": opt_text(a.system.as_ref(), scope)?,
        "model": opt_text(a.model.as_ref(), scope)?,
        // No float fields in the key: the sampling temperature rides as
        // its display string (deterministic shortest round-trip repr).
        "temperature": a.temperature.as_ref().map(|t| t.value.to_string()),
        "max_tokens": a.max_tokens.as_ref().map(|m| m.value),
        "schema": json_field(a.schema.as_ref(), scope)?,
        "thinking": a.thinking.as_ref().map(|t| json!({
            "enabled": t.value.enabled,
            "budget_tokens": t.value.budget_tokens,
        })),
        "vision": vision,
    });
    // A classification is part of the question (spec 02 §Classification): its rendered options
    // and its floor key the step. Present only on a `classify:` task, so every other key holds.
    if let Some(classify) = &a.classify {
        value["classify"] = classify_value(&classify.value, scope)?;
    }
    selection_value(&mut value, (a.access.as_ref(), a.reasoning.as_ref()), scope)?;
    Some(value)
}

/// A task's own `access:` and `reasoning:` as written, the input its `via:` reads rendered on the
/// input side: two files that differ only there are two definitions. Present only when the task
/// writes one, so every other key holds. What the run's selection asks of a task rides its route,
/// which the operator's resume context folds beside this definition.
fn selection_value(
    value: &mut Value,
    (access, reasoning): (
        Option<&Spanned<nika_schema::types::RunAccess>>,
        Option<&nika_schema::types::RunReasoning>,
    ),
    scope: Option<&Scope<'_>>,
) -> Option<()> {
    if let Some(access) = access {
        let via = match &access.value.via {
            Some(via) => text(&Spanned::new(via.to_string(), access.span), scope)?,
            None => Value::Null,
        };
        let written = access.value.requirement(None).to_json();
        value["access"] = json!({ "via": via, "keys": written });
    }
    if let Some(reasoning) = reasoning {
        value["reasoning"] = json!({ "effort": reasoning.effort });
    }
    Some(())
}

/// The key of a `classify:`: each criterion as rendered (or the options expression), `none`, and
/// the floor as its display string (no float in a key).
fn classify_value(c: &nika_schema::raw::Classify, scope: Option<&Scope<'_>>) -> Option<Value> {
    let options = match &c.options {
        nika_schema::raw::ClassifyOptions::Literal(entries) => {
            let mut map = serde_json::Map::new();
            for (key, criterion) in entries {
                map.insert(key.value.clone(), text(criterion, scope)?);
            }
            Value::Object(map)
        }
        nika_schema::raw::ClassifyOptions::Expression(expression) => text(expression, scope)?,
        _ => return None,
    };
    Some(json!({
        "options": options,
        "none": c.none,
        "min_confidence": c.min_confidence.as_ref().map(|f| f.value.to_string()),
    }))
}

fn exec_value(a: &RawExecAction, scope: Option<&Scope<'_>>) -> Option<Value> {
    let command = match &a.command {
        RawCommand::Shell(s) => json!({ "shell": text(s, scope)? }),
        RawCommand::Argv(parts) => json!({
            "argv": parts.iter().map(|p| text(p, scope)).collect::<Option<Vec<_>>>()?
        }),
        _ => return None,
    };
    let mut env = serde_json::Map::new();
    for (key, value) in &a.env {
        env.insert(key.value.clone(), text(value, scope)?);
    }
    let capture = match a.capture.as_ref().map(|c| c.value) {
        None => Value::Null,
        Some(mode) => {
            // The closed spec enum (a future mode → not eligible).
            let word = match mode {
                nika_schema::types::CaptureMode::Stdout => "stdout",
                nika_schema::types::CaptureMode::Stderr => "stderr",
                nika_schema::types::CaptureMode::Combined => "combined",
                nika_schema::types::CaptureMode::Structured => "structured",
                _ => return None,
            };
            Value::String(word.to_owned())
        }
    };
    let mut value = json!({
        "command": command,
        "cwd": opt_text(a.cwd.as_ref(), scope)?,
        "env": env,
        "stdin": opt_text(a.stdin.as_ref(), scope)?,
        "capture": capture,
    });
    // `ok_exit` (#2307) changes which exits succeed: identity, keyed only
    // when declared, so every existing definition hash is unchanged.
    if let Some(codes) = &a.ok_exit {
        value["ok_exit"] = json!(codes.value);
    }
    Some(value)
}

fn invoke_value(a: &RawInvokeAction, scope: Option<&Scope<'_>>) -> Option<Value> {
    Some(match &a.target {
        nika_schema::raw::RawInvokeTarget::Tool(t) => json!({
            "tool": text(t, scope)?,
            "args": json_field(a.args.as_ref(), scope)?,
        }),
        // The child call's identity is its STATIC target + rendered args
        // (the child's own semantic identity lives on the child's chain —
        // the trace forest, spec 14 law 8).
        nika_schema::raw::RawInvokeTarget::Workflow(w) => json!({
            "workflow": text(w, scope)?,
            "args": json_field(a.args.as_ref(), scope)?,
        }),
    })
}

fn agent_value(a: &RawAgentAction, scope: Option<&Scope<'_>>) -> Option<Value> {
    let mut value = json!({
        "prompt": text(&a.prompt, scope)?,
        "system": opt_text(a.system.as_ref(), scope)?,
        "model": opt_text(a.model.as_ref(), scope)?,
        "tools": a.tools.iter().map(|t| t.value.clone()).collect::<Vec<_>>(),
        // Static paths (never templated · parser-enforced) — the TEXTS
        // ride the definition separately (`skills_content` · stamp()).
        "skills": a.skills.iter().map(|s| s.value.clone()).collect::<Vec<_>>(),
        "max_turns": a.max_turns.as_ref().map(|m| m.value),
        "max_tokens_total": a.max_tokens_total.as_ref().map(|m| m.value),
        "temperature": a.temperature.as_ref().map(|t| t.value.to_string()),
        "schema": json_field(a.schema.as_ref(), scope)?,
    });
    // `images:` changes the output's shape and writes files: it joins the identity, and only
    // when declared, so every task without it keeps the identity it had.
    if let (Some(images), Some(fields)) = (&a.images, value.as_object_mut()) {
        fields.insert(
            "images".to_owned(),
            json!({"save": opt_text(images.value.save.as_ref(), scope)?}),
        );
    }
    selection_value(&mut value, (a.access.as_ref(), a.reasoning.as_ref()), scope)?;
    Some(value)
}
