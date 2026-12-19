// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The schema the Codex seat is sent, and the answer given back (#2451).
//!
//! `codex exec --output-schema` hands its schema to the service as a strict response format,
//! which refuses an object that does not list every property in `required`, or whose
//! `additionalProperties` is not `false` (measured on codex-cli 0.174.0, 2026-12-16: « 'required'
//! is required to be supplied and to be an array including every key in properties. Missing
//! 'colour' »). An authored schema may leave a property optional, which is ordinary.
//!
//! So the seat is sent the same schema with each optional property required and allowed to be
//! null (`anyOf` the authored schema and `null`, the form the service accepts, measured the same
//! day), and with `additionalProperties: false` on every object that lists its properties and
//! does not already say `false`. Its answer is given back with each null it wrote for such a
//! property removed, so the property is absent again, as the authored schema allows. Nothing
//! else is changed, and the answer is still judged against the authored schema afterwards: a
//! null is removed only where the authored schema refused it and allowed absence, and closing an
//! object narrows what the seat may write, so every answer judged valid here is valid for the
//! authored schema.

use serde_json::{Map, Value};

/// The keys under which a schema holds the subschemas this walk reaches.
const BRANCHES: [&str; 2] = ["anyOf", "items"];

/// The keys under which a schema holds named definitions a `$ref` may name.
const DEFINITIONS: [&str; 2] = ["$defs", "definitions"];

/// The schema the Codex seat is sent for the authored `schema`: each optional property required
/// and nullable, each object that lists its properties closed.
pub(super) fn for_codex(schema: &Value) -> Value {
    let mut sent = schema.clone();
    strict(&mut sent);
    sent
}

fn strict(node: &mut Value) {
    let Value::Object(map) = node else {
        return;
    };
    if let Some(Value::Object(properties)) = map.get_mut("properties") {
        for property in properties.values_mut() {
            strict(property);
        }
    }
    if let Some(Value::Object(properties)) = map.get("properties") {
        let optional = optional_keys(map, properties);
        let keys: Vec<Value> = properties.keys().cloned().map(Value::String).collect();
        if let Some(Value::Object(properties)) = map.get_mut("properties") {
            for key in &optional {
                if let Some(property) = properties.get_mut(key)
                    && !accepts_null(property)
                {
                    *property = nullable(property.take());
                }
            }
        }
        map.insert("required".to_owned(), Value::Array(keys));
        if map
            .get("additionalProperties")
            .is_none_or(|open| open == &Value::Bool(true))
        {
            map.insert("additionalProperties".to_owned(), Value::Bool(false));
        }
    }
    for key in BRANCHES {
        match map.get_mut(key) {
            Some(Value::Array(all)) => all.iter_mut().for_each(strict),
            Some(one @ Value::Object(_)) => strict(one),
            _ => {}
        }
    }
    for key in DEFINITIONS {
        if let Some(Value::Object(named)) = map.get_mut(key) {
            named.values_mut().for_each(strict);
        }
    }
}

/// The properties `node` lists that its `required` does not, in listed order.
fn optional_keys(node: &Map<String, Value>, properties: &Map<String, Value>) -> Vec<String> {
    let required: Vec<&str> = (node.get("required").and_then(Value::as_array))
        .map(|all| all.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    (properties.keys())
        .filter(|key| !required.contains(&key.as_str()))
        .cloned()
        .collect()
}

/// `schema` or null: the authored schema stays whole as the first branch.
fn nullable(schema: Value) -> Value {
    let null = serde_json::json!({"type": "null"});
    Value::Object(Map::from_iter([(
        "anyOf".to_owned(),
        Value::Array(vec![schema, null]),
    )]))
}

/// Whether `schema` already accepts null: its `type` is or lists `null`, or a branch of its
/// `anyOf` does. A property that does keeps any null the seat writes.
fn accepts_null(schema: &Value) -> bool {
    let typed = |node: &Value| match node.get("type") {
        Some(Value::String(one)) => one == "null",
        Some(Value::Array(all)) => all.iter().any(|t| t == "null"),
        _ => false,
    };
    typed(schema)
        || (schema.get("anyOf").and_then(Value::as_array)).is_some_and(|all| all.iter().any(typed))
}

/// The seat's answer for the authored `schema`, each null written for a property the authored
/// schema left optional and refuses null for removed. An answer that is not JSON is given back
/// as it came: the judge of the authored schema says what is wrong with it.
pub(super) fn restored(answer: &str, schema: &Value) -> String {
    let Ok(mut value) = serde_json::from_str::<Value>(answer) else {
        return answer.to_owned();
    };
    let before = value.clone();
    absent_again(&mut value, schema, schema);
    if value == before {
        return answer.to_owned();
    }
    serde_json::to_string(&value).unwrap_or_else(|_| answer.to_owned())
}

/// Walk `value` along `schema` (`root` resolves a local `$ref`): at each object the schema
/// lists properties for, remove the nulls written for its optional, non-nullable properties.
fn absent_again(value: &mut Value, schema: &Value, root: &Value) {
    let schema = resolved(schema, root);
    if value.is_object() && schema.get("properties").is_none() {
        if let Some(branch) = one_object_branch(schema, root) {
            absent_again(value, branch, root);
        }
        return;
    }
    match value {
        Value::Object(fields) => {
            let (Value::Object(node), Some(Value::Object(properties))) =
                (schema, schema.get("properties"))
            else {
                return;
            };
            for key in optional_keys(node, properties) {
                let made = properties.get(&key).is_some_and(|p| !accepts_null(p));
                if made && fields.get(&key) == Some(&Value::Null) {
                    fields.remove(&key);
                }
            }
            for (key, field) in fields.iter_mut() {
                if let Some(property) = properties.get(key) {
                    absent_again(field, property, root);
                }
            }
        }
        Value::Array(items) => {
            if let Some(each) = schema.get("items").filter(|each| each.is_object()) {
                for item in items {
                    absent_again(item, each, root);
                }
            }
        }
        _ => {}
    }
}

/// The one `anyOf` branch that lists properties, when exactly one does: an answer object can
/// then be read against no other branch. With two, nothing is removed.
fn one_object_branch<'a>(schema: &'a Value, root: &'a Value) -> Option<&'a Value> {
    let branches = schema.get("anyOf")?.as_array()?;
    let mut objects = (branches.iter())
        .map(|branch| resolved(branch, root))
        .filter(|branch| branch.get("properties").is_some());
    let one = objects.next()?;
    objects.next().is_none().then_some(one)
}

/// `schema`, or the local definition its `$ref` names (`#/$defs/<name>`,
/// `#/definitions/<name>`) in `root`; a reference this walk cannot follow stays as it is.
fn resolved<'a>(schema: &'a Value, root: &'a Value) -> &'a Value {
    let Some(reference) = schema.get("$ref").and_then(Value::as_str) else {
        return schema;
    };
    DEFINITIONS
        .iter()
        .find_map(|key| {
            let name = reference.strip_prefix(&format!("#/{key}/"))?;
            root.get(*key)?.get(name)
        })
        .unwrap_or(schema)
}

#[cfg(test)]
mod tests;
