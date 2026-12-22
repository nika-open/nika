// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The declared `outputs:` a run that succeeded could not resolve (#2557).
//!
//! An output whose reference does not resolve is left out of the result
//! and the verdict is unchanged (spec 03). That is the right silence when
//! the task it reads failed. When every task settled well it hides a typo:
//! the run says which output is missing, the reference it names, and the
//! keys the value does have.
//!
//! Built from the final records for the outcome alone: no frame carries
//! it. A key is a value of the run, so it is masked as the outputs are.

use std::collections::BTreeMap;

use nika_dataflow::{Scope, TaskErrorRecord, TaskRecord, expr};
use nika_schema::raw::RawWorkflow;
use serde_json::{Value, json};

use crate::bags::ValueBags;

/// Most keys named for one missing output; the rest are counted.
const KEYS: usize = 6;

/// Each declared output `outputs` lacks, with why it did not resolve over the final `records`.
pub(crate) fn of(
    wf: &RawWorkflow,
    outputs: &BTreeMap<String, Value>,
    bags: ValueBags<'_>,
    records: &BTreeMap<String, TaskRecord>,
) -> BTreeMap<String, TaskErrorRecord> {
    let (scope, guarded) = (bags.scope(records), bags.guarded());
    (wf.outputs.iter())
        .filter(|(key, _)| !outputs.contains_key(&key.value))
        .filter_map(|(key, decl)| {
            let why = why(&decl.value().value, &scope, &guarded)?;
            Some((key.value.clone(), why))
        })
        .collect()
}

/// `texts` with every guarded value masked, by the rule the outputs are masked by.
fn masked(texts: &[String], guarded: &BTreeMap<String, Value>) -> Vec<String> {
    let mut held = BTreeMap::from([(String::new(), json!(texts))]);
    crate::secret::scrub_outputs(&mut held, guarded);
    (held.into_values().flat_map(|value| match value {
        Value::Array(texts) => texts,
        _ => Vec::new(),
    }))
    .filter_map(|text| text.as_str().map(str::to_owned))
    .collect()
}

/// Why `template` does not resolve: the evaluator's own code, the first reference that fails
/// (`details.reference`) and, for a plain path, the value the path stops in (`details.within`)
/// with its keys (`details.keys`, `details.more` past [`KEYS`]) or its type (`details.holds`).
/// `None` when it does resolve.
fn why(
    template: &str,
    scope: &Scope<'_>,
    guarded: &BTreeMap<String, Value>,
) -> Option<TaskErrorRecord> {
    let error = expr::render_json(&Value::String(template.to_owned()), scope).err()?;
    let islands = nika_tmpl::scan_islands(template).unwrap_or_default();
    let reference = (islands.iter())
        .map(|island| island.body.trim())
        .find(|body| scope.resolve_expr(body).is_err())
        .unwrap_or(template);
    let Some((within, value)) = stops_in(reference, scope) else {
        let details = json!({ "reference": reference });
        return Some(TaskErrorRecord::detailed(
            error.spec_code(),
            masked(&[error.wire_message()], guarded).concat(),
            false,
            Some(details),
        ));
    };
    let mut details = json!({ "reference": reference, "within": within });
    let has = match &value {
        Value::Object(map) if !map.is_empty() => {
            let keys: Vec<String> = map.keys().take(KEYS).cloned().collect();
            let keys = masked(&keys, guarded);
            let more = map.len().saturating_sub(KEYS);
            details["keys"] = json!(keys);
            let mut said = keys.join(", ");
            if more > 0 {
                details["more"] = json!(more);
                said = format!("{said} and {more} more");
            }
            format!("has: {said}")
        }
        Value::Object(_) => {
            details["keys"] = json!([]);
            "is an empty object".to_owned()
        }
        other => {
            details["holds"] = json!(super::json_type_name(other));
            match other {
                Value::String(_) => "is a text".to_owned(),
                Value::Number(_) => "is a number".to_owned(),
                Value::Bool(_) => "is true or false".to_owned(),
                Value::Array(items) => format!("is a list of {}", items.len()),
                Value::Null | Value::Object(_) => "is empty".to_owned(),
            }
        }
    };
    // A task's whole output is what a person calls its answer.
    let holder = (within.strip_prefix("tasks."))
        .and_then(|path| path.strip_suffix(".output"))
        .filter(|task| !task.contains(['.', '[']))
        .map_or_else(
            || format!("`{within}`"),
            |task| format!("the answer of `{task}`"),
        );
    Some(TaskErrorRecord::detailed(
        error.spec_code(),
        format!("`{reference}` does not resolve: {holder} {has}"),
        false,
        Some(details),
    ))
}

/// The longest part of the plain path `reference` that resolves, with its value. `None` for a
/// richer expression, whose parts are not a path.
fn stops_in<'r>(reference: &'r str, scope: &Scope<'_>) -> Option<(&'r str, Value)> {
    let plain = |c: char| c.is_alphanumeric() || "_-.[]\"'".contains(c);
    if !reference.chars().all(plain) {
        return None;
    }
    let mut part = reference;
    while let Some(cut) = part.rfind(['.', '[']) {
        part = part.get(..cut)?;
        if let Ok(value) = scope.resolve_expr(part) {
            return Some((part, value));
        }
    }
    None
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use nika_dataflow::{TaskStatus, TerminalCause};

    /// Why `template` does not resolve over one settled task `stats` that answered `output`.
    fn over(output: Value, template: &str) -> Option<TaskErrorRecord> {
        let mut record = TaskRecord::unran(TaskStatus::Success, TerminalCause::Normal);
        record.output = output;
        let records = BTreeMap::from([("stats".to_owned(), record)]);
        let inputs = BTreeMap::new();
        let guarded = BTreeMap::from([("secrets.key".to_owned(), json!("sk-not-a-real-key"))]);
        why(template, &Scope::workflow(&records, &inputs), &guarded)
    }

    #[test]
    fn a_missing_key_names_the_reference_and_the_keys_that_exist() {
        let missing = over(json!({"total": 79}), "${{ tasks.stats.output.totl }}")
            .expect("the key is not there");
        assert_eq!(missing.code, "NIKA-VAR-001");
        assert_eq!(
            missing.message,
            "`tasks.stats.output.totl` does not resolve: the answer of `stats` has: total"
        );
        assert_eq!(
            missing.details.map(Value::Object),
            Some(json!({
                "reference": "tasks.stats.output.totl",
                "within": "tasks.stats.output",
                "keys": ["total"],
            }))
        );
        assert_eq!(
            over(json!({"total": 79}), "${{ tasks.stats.output.total }}"),
            None
        );
    }

    /// The path is cut where it stops, however deep; the keys named are bounded, the rest counted.
    #[test]
    fn a_deep_path_stops_where_it_breaks_and_its_keys_are_bounded() {
        let wide: serde_json::Map<String, Value> =
            (0..9).map(|n| (format!("k{n}"), json!(n))).collect();
        let missing = over(
            json!({"rows": wide}),
            "total: ${{ tasks.stats.output.rows.totl.sum }}",
        )
        .expect("the key is not there");
        assert_eq!(
            missing.message,
            "`tasks.stats.output.rows.totl.sum` does not resolve: `tasks.stats.output.rows` has: \
             k0, k1, k2, k3, k4, k5 and 3 more"
        );
        assert_eq!(
            missing.details.as_ref().and_then(|d| d.get("more")),
            Some(&json!(3))
        );
    }

    /// A key of the value is a value of the run: a guarded one is masked in the words and in the
    /// details, as it is in the outputs.
    #[test]
    fn a_key_that_holds_a_secret_is_masked() {
        let missing = over(
            json!({"sk-not-a-real-key": 1, "total": 2}),
            "${{ tasks.stats.output.totl }}",
        )
        .expect("the key is not there");
        let said = missing.to_value().to_string();
        assert!(!said.contains("sk-not-a-real-key"), "{said}");
        assert!(missing.message.contains("total"), "{said}");
    }

    /// A value with no key says what it is, in plain words, its JSON type in the details; a richer
    /// expression keeps the evaluator's words.
    #[test]
    fn a_value_without_keys_says_its_type() {
        let scalar = over(json!("done"), "${{ tasks.stats.output.total }}").expect("no key");
        assert_eq!(
            scalar.message,
            "`tasks.stats.output.total` does not resolve: the answer of `stats` is a text"
        );
        assert_eq!(
            scalar.details.map(|details| details["holds"].clone()),
            Some(json!("string"))
        );
        for (value, is) in [
            (json!(7), "is a number"),
            (json!(true), "is true or false"),
            (json!([1, 2]), "is a list of 2"),
            (json!(null), "is empty"),
        ] {
            let why = over(value, "${{ tasks.stats.output.total }}").expect("no key");
            assert!(why.message.ends_with(is), "{is}: {}", why.message);
        }
        let empty = over(json!({}), "${{ tasks.stats.output.total }}").expect("no key");
        assert!(empty.message.ends_with("is an empty object"), "{empty:?}");
        let rich = over(json!({}), "${{ size(tasks.stats.output.rows) }}").expect("no key");
        assert_eq!(rich.code, "NIKA-VAR-001");
        assert_eq!(
            rich.details.map(Value::Object),
            Some(json!({ "reference": "size(tasks.stats.output.rows)" }))
        );
    }
}
