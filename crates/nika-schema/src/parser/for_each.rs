// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The `for_each:` block parser — the fan-out and the two knobs that have
//! no meaning without it (spec `03-dag.md` §`for_each`). Split out of
//! `tasks.rs` under the ADR-023 1,500-LOC ceiling, the same wall
//! `lift.rs` cleared.

use marked_yaml::types::MarkedMappingNode;

use crate::error::SchemaError;
use crate::raw::ForEachValue;
use crate::source::Spanned;

use super::Cx;
use super::tasks::parse_bool_field;
use super::value::json_value;

/// The parsed `for_each:` block — the collection plus the knobs that have
/// no meaning without it (`max_parallel` · `max_items` · `fail_fast` ·
/// `min_interval` · `deadline`).
#[derive(Default)]
pub(super) struct ForEach {
    pub(super) collection: Option<Spanned<ForEachValue>>,
    pub(super) max_parallel: Option<Spanned<u32>>,
    pub(super) max_items: Option<Spanned<u32>>,
    pub(super) fail_fast: Option<Spanned<bool>>,
    pub(super) min_interval: Option<Spanned<std::time::Duration>>,
    pub(super) deadline: Option<Spanned<std::time::Duration>>,
}

/// `for_each:` — ONE block, so the concurrency is visible where the
/// fan-out is declared (spec 03 §`for_each`). `max_parallel`,
/// `max_items` and `fail_fast` live INSIDE it because they mean nothing
/// without it; as task-level siblings they read as general knobs and
/// were silently inert on a task that never fans out.
///
/// The IR keeps the four flat on [`crate::raw::RawTask`]: the GRAMMAR
/// nests them, the internal shape does not need to, and flattening
/// leaves the resume wire keys (`max_parallel` · `fail_fast`) exactly
/// where they are — a wire rename needs its own version bump, not a
/// grammar change.
///
/// `max_items` (#1510) is the fan's hard ceiling on the count axis: the
/// run refuses a longer collection before its first item, so a LITERAL
/// list longer than the cap is a contradiction the file already shows —
/// refused here, at parse, rather than at the wave.
pub(super) fn parse_for_each(
    cx: &Cx<'_>,
    mapping: &MarkedMappingNode,
) -> Result<ForEach, SchemaError> {
    const KEYS: &[&str] = &[
        "items",
        "max_parallel",
        "max_items",
        "fail_fast",
        "min_interval",
        "deadline",
    ];
    let Some(node) = mapping.get_node("for_each") else {
        return Ok(ForEach::default());
    };
    let Some(block) = node.as_mapping() else {
        return Err(SchemaError::Validation {
            message: "`for_each` must be a block with `items:` (plus optional \
                      `max_parallel:` / `max_items:` / `fail_fast:` / `min_interval:` / \
                      `deadline:`)"
                .to_owned(),
            span: cx.span(node.span()),
        });
    };
    cx.check_unknown_keys(block, KEYS, "the `for_each:` block")?;
    let Some(items) = block.get_node("items") else {
        return Err(SchemaError::Validation {
            message: "`for_each` must name `items:` — the collection to fan out over".to_owned(),
            span: cx.span(node.span()),
        });
    };
    let span = cx.span_or_zero(items.span());
    let collection = if let Some(scalar) = items.as_scalar() {
        Spanned::new(ForEachValue::Expression(scalar.as_str().to_owned()), span)
    } else if items.as_sequence().is_some() {
        Spanned::new(ForEachValue::List(json_value(cx, items)?), span)
    } else {
        return Err(SchemaError::Validation {
            message: "`for_each.items` must be a `${{ … }}` expression or a literal list"
                .to_owned(),
            span: cx.span(items.span()),
        });
    };
    let max_parallel = parse_positive_u32(cx, block, "max_parallel")?;
    let max_items = parse_positive_u32(cx, block, "max_items")?;
    let fail_fast = parse_bool_field(cx, block, "fail_fast")?;
    if let (ForEachValue::List(list), Some(cap)) = (&collection.value, &max_items)
        && let Some(count) = list.as_array().map(Vec::len)
        && count > cap.value as usize
    {
        return Err(SchemaError::Validation {
            message: format!(
                "`for_each.items` lists {count} items but `max_items: {}` caps the fan — the \
                 run refuses the {}th item rather than truncating; raise the cap or shorten \
                 the list",
                cap.value,
                cap.value + 1
            ),
            span: Some(cap.span),
        });
    }
    Ok(ForEach {
        collection: Some(collection),
        max_parallel,
        max_items,
        fail_fast,
        min_interval: fan_duration(cx, block, "min_interval")?,
        deadline: fan_duration(cx, block, "deadline")?,
    })
}

/// `min_interval:` / `deadline:` — a duration in the `timeout:` format
/// (spec 03 §`for_each.min_interval` · §`for_each.deadline`), its refusal
/// naming the field it judged.
fn fan_duration(
    cx: &Cx<'_>,
    block: &MarkedMappingNode,
    key: &str,
) -> Result<Option<Spanned<std::time::Duration>>, SchemaError> {
    super::tasks::parse_timeout(cx, block, key).map_err(|error| match error {
        SchemaError::BadTimeout { reason, span } => SchemaError::Validation {
            message: format!("invalid `for_each.{key}:` — {reason}"),
            span,
        },
        other => other,
    })
}

/// `max_parallel:` / `max_items:` — positive integer ≥ 1 (spec 03
/// §`max_parallel` · « **Positive integer** · `1` to `n`. `1` =
/// sequential » · `max_items` is the same shape on the count axis).
fn parse_positive_u32(
    cx: &Cx<'_>,
    mapping: &MarkedMappingNode,
    key: &str,
) -> Result<Option<Spanned<u32>>, SchemaError> {
    let Some(node) = mapping.get_node(key) else {
        return Ok(None);
    };
    let value = node
        .as_scalar()
        .and_then(marked_yaml::types::MarkedScalarNode::as_u32)
        .ok_or_else(|| SchemaError::Validation {
            message: format!("`{key}` must be a positive integer"),
            span: cx.span(node.span()),
        })?;
    if value == 0 {
        return Err(SchemaError::Validation {
            message: format!("`{key}` must be ≥ 1"),
            span: cx.span(node.span()),
        });
    }
    Ok(Some(Spanned::new(value, cx.span_or_zero(node.span()))))
}
