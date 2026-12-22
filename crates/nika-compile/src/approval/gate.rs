// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The gate a person asked for, written before a task of an author's workflow: a blocking
//! `nika:prompt` that says what the task is about to do, and the task held on its yes. The gate
//! binds what the task itself binds, shows no secret, and waits for what the task waits for. A
//! task it cannot hold so (a condition read item by item, one that is no expression) gets none.

use serde_json::{Map, Value, json};

const PROMPT: &str = "nika:prompt";

/// `doc` with each of `tasks` held on a person's yes, or `None` when one cannot be. `said` is
/// what the gate says the task does, and what it asks.
pub(super) fn before(doc: &Value, tasks: &[String], said: (&str, &str)) -> Option<Value> {
    let mut gated = doc.clone();
    for task in tasks {
        hold(gated.get_mut("tasks")?.as_object_mut()?, task, said)?;
    }
    let permits = gated.get_mut("permits")?.as_object_mut()?;
    let tools = permits.entry("tools").or_insert_with(|| json!([]));
    let tools = tools.as_array_mut()?;
    let granted = |tool: &Value| matches!(tool.as_str(), Some(PROMPT | "nika:*"));
    if !tools.iter().any(granted) {
        tools.push(json!(PROMPT));
    }
    Some(gated)
}

/// Write the gate of `task` into `tasks`, and hold the task on it.
fn hold(tasks: &mut Map<String, Value>, task: &str, (does, asks): (&str, &str)) -> Option<()> {
    let node = tasks.get(task)?.clone();
    let mut with = match node.get("with") {
        None | Some(Value::Null) => Map::new(),
        Some(with) => with.as_object()?.clone(),
    };
    let condition = match node.get("when") {
        None | Some(Value::Null | Value::Bool(true)) => None,
        Some(when) => Some(when.as_str()?.to_owned()),
    };
    let shown = |expression: &str| {
        // A gate stands before the loop: it has no item and no index.
        let private = |text: &str| ["item", "index", "secrets"].iter().any(|n| reads(text, n));
        let bound = |name: &String| reads(expression, &format!("with.{name}"));
        !private(expression)
            && (with.iter().filter(|(name, _)| bound(name))).all(|(_, value)| {
                !leaves(value)
                    .iter()
                    .any(|text| expressions(text).any(private))
            })
    };
    let approved = free(&with, "approved");
    let mut held = format!("with.{approved} == true");
    if let Some(condition) = &condition {
        let condition = inner(condition).filter(|condition| shown(condition))?;
        held = format!("({}) && {held}", condition.trim());
    }
    let message = format!(
        "The task `{task}` is about to {does} {}. {asks}",
        acts(&node, shown)
    );
    let texts: Vec<&str> = (condition.iter().map(String::as_str))
        .chain([message.as_str()])
        .collect();
    let used = |name: &str| {
        let binding = format!("with.{name}");
        (texts.iter()).any(|text| expressions(text).any(|read| reads(read, &binding)))
    };
    let mut gate = Map::new();
    let bound: Map<String, Value> = (with.iter())
        .filter(|(name, _)| used(name))
        .map(|(name, value)| (name.clone(), value.clone()))
        .collect();
    if !bound.is_empty() {
        gate.insert("with".to_owned(), Value::Object(bound));
    }
    for key in ["when", "after"] {
        if let Some(value) = node.get(key).filter(|value| !value.is_null()) {
            gate.insert(key.to_owned(), value.clone());
        }
    }
    let prompt = json!({"tool": PROMPT, "args": {"message": message}});
    gate.insert("invoke".to_owned(), prompt);
    let id = free(tasks, &format!("approve_{task}"));
    with.insert(approved, json!(format!("${{{{ tasks.{id}.output }}}}")));
    let node = tasks.get_mut(task)?.as_object_mut()?;
    node.insert("with".to_owned(), Value::Object(with));
    node.insert("when".to_owned(), json!(format!("${{{{ {held} }}}}")));
    tasks.insert(id, Value::Object(gate));
    Some(())
}

/// What a task acts on, in the text of a gate: its arguments or its command, and the items it
/// goes through. An expression the gate may not show is left out.
fn acts(node: &Value, shown: impl Fn(&str) -> bool) -> String {
    let mut args = node.pointer("/invoke/args").cloned().unwrap_or_default();
    if let Some(args) = args.as_object_mut() {
        args.remove("headers");
        if node["invoke"]["tool"] == "nika:notify" {
            // How the message travels says nothing of what is sent.
            args.remove("channel");
            args.remove("severity");
        }
    }
    let command = leaves(&node["exec"]["command"]).join(" ");
    let mut said = leaves(&args);
    said.extend([command, leaves(&node["agent"]["tools"]).join(" ")]);
    if let Some(each) = node.get("for_each") {
        said.extend(leaves(each.get("items").unwrap_or(each)));
    }
    let said: Vec<String> = (said.iter())
        .map(|text| kept(text, &shown))
        .filter(|text| text.chars().any(char::is_alphanumeric))
        .collect();
    if said.is_empty() {
        return "what it selects".to_owned();
    }
    said.join(" · ")
}

/// `text` with every expression that is not `shown` replaced by `…`.
fn kept(text: &str, shown: impl Fn(&str) -> bool) -> String {
    let mut out = String::new();
    for (at, part) in text.split("${{").enumerate() {
        match part.split_once("}}").filter(|_| at > 0) {
            Some((expression, rest)) if shown(expression) => {
                out.push_str("${{");
                out.push_str(expression);
                out.push_str("}}");
                out.push_str(rest);
            }
            Some((_, rest)) => {
                out.push('…');
                out.push_str(rest);
            }
            None => out.push_str(part),
        }
    }
    out
}

/// The expressions a text interpolates.
fn expressions(text: &str) -> impl Iterator<Item = &str> {
    (text.split("${{").skip(1)).filter_map(|part| Some(part.split_once("}}")?.0))
}

/// The expression a text is made of, when it is one and nothing else.
pub(super) fn inner(text: &str) -> Option<&str> {
    let expression = text.trim().strip_prefix("${{")?.strip_suffix("}}")?;
    (!expression.contains("${{") && !expression.contains("}}")).then_some(expression)
}

/// Whether an expression reads `name`, as a whole and never as a field of another value.
fn reads(expression: &str, name: &str) -> bool {
    let part = |c: char| c.is_alphanumeric() || c == '_';
    expression.match_indices(name).any(|(at, _)| {
        let before = expression[..at].chars().next_back();
        let after = expression[at + name.len()..].chars().next();
        before.is_none_or(|c| !part(c) && c != '.') && after.is_none_or(|c| !part(c))
    })
}

/// `name`, or the first of `name_2`, `name_3`… no entry of `taken` holds.
fn free(taken: &Map<String, Value>, name: &str) -> String {
    let mut free = name.to_owned();
    let mut count = 1;
    while taken.contains_key(&free) {
        count += 1;
        free = format!("{name}_{count}");
    }
    free
}

/// Every text of a value, in order.
pub(super) fn leaves(value: &Value) -> Vec<String> {
    match value {
        Value::String(text) => vec![text.clone()],
        Value::Array(items) => items.iter().flat_map(leaves).collect(),
        Value::Object(fields) => fields.values().flat_map(leaves).collect(),
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::before;
    use serde_json::{Value, json};

    fn doc(tasks: &Value) -> Value {
        json!({"nika": "x", "const": {"old": "./in/old.txt"},
            "permits": {"tools": ["nika:remove_file"]}, "tasks": tasks})
    }

    /// The gate of the only task of `tasks`, called `remove`, and that task once held.
    fn held(node: &Value) -> Option<(Value, Value)> {
        let gated = before(
            &doc(&json!({"remove": node})),
            &["remove".to_owned()],
            ("remove", "Remove?"),
        )?;
        assert_eq!(
            gated["permits"]["tools"],
            json!(["nika:remove_file", "nika:prompt"])
        );
        let tasks = &gated["tasks"];
        Some((tasks["approve_remove"].clone(), tasks["remove"].clone()))
    }

    /// The gate shows what the task goes through, binds only what it reads, and waits for what
    /// the task waits for; the task keeps its own condition beside the yes.
    #[test]
    fn a_gate_shows_and_waits_for_what_its_task_does() {
        let (gate, task) = held(&json!({
            "with": {"list": "${{ tasks.find.output }}", "count": "${{ tasks.count.output }}",
                "note": "${{ tasks.note.output }}", "approved": "${{ tasks.old.output }}"},
            "when": "${{ with.count > 0 || with.approved }}",
            "after": {"backup": "success"},
            "for_each": {"items": "${{ with.list }}"},
            "invoke": {"tool": "nika:remove_file", "args": {"path": "./in/${{ item }}"}}
        }))
        .unwrap();
        assert_eq!(
            gate,
            json!({
                "with": {"list": "${{ tasks.find.output }}", "count": "${{ tasks.count.output }}",
                    "approved": "${{ tasks.old.output }}"},
                "when": "${{ with.count > 0 || with.approved }}",
                "after": {"backup": "success"},
                "invoke": {"tool": "nika:prompt", "args": {"message":
                    "The task `remove` is about to remove ./in/… · ${{ with.list }}. Remove?"}}
            })
        );
        assert_eq!(
            task["with"]["approved_2"],
            "${{ tasks.approve_remove.output }}"
        );
        assert_eq!(task["with"]["approved"], "${{ tasks.old.output }}");
        assert_eq!(
            task["when"],
            "${{ (with.count > 0 || with.approved) && with.approved_2 == true }}"
        );
        assert_eq!(task["after"], json!({"backup": "success"}));
    }

    /// No secret reaches the gate, in place or through a binding, and no header does.
    #[test]
    fn a_gate_shows_no_secret() {
        let (gate, _) = held(&json!({
            "with": {"key": "${{ secrets.CRM }}", "id": "${{ tasks.find.output }}"},
            "invoke": {"tool": "nika:fetch", "args": {"method": "DELETE",
                "url": "https://api.acme.test/${{ with.id }}?k=${{ with.key }}&t=${{ secrets.T }}",
                "headers": {"authorization": "Bearer abc"}}}
        }))
        .unwrap();
        assert_eq!(gate["with"], json!({"id": "${{ tasks.find.output }}"}));
        assert_eq!(
            gate["invoke"]["args"]["message"],
            "The task `remove` is about to remove DELETE · https://api.acme.test/${{ with.id }}?k=…&t=…. Remove?"
        );
    }

    /// A condition the gate cannot read before the task runs gets no gate rather than a wrong one.
    #[test]
    fn a_condition_no_gate_can_wait_for_gets_none() {
        for when in [
            json!("${{ item.old }}"),
            json!("${{ secrets.T == 'x' }}"),
            json!("yes"),
            json!(false),
        ] {
            let node = json!({"when": when, "exec": {"command": ["rm", "./in/old.txt"]}});
            assert!(held(&node).is_none(), "{when}");
        }
    }

    /// A message sent in a loop by its rank gets a gate that reads neither the rank nor the item,
    /// and no word of how the message travels.
    #[test]
    fn a_gate_before_a_loop_reads_neither_its_index_nor_its_item() {
        let (gate, task) = held(&json!({
            "with": {"list": "${{ tasks.find.output }}", "rank": "${{ index }}"},
            "for_each": {"items": "${{ with.list }}"},
            "invoke": {"tool": "nika:notify", "args": {"channel": "webhook", "severity": "info",
                "target": "https://hooks.acme.test/x",
                "message": "${{ index }} ${{ item }} ${{ with.rank }}"}}
        }))
        .unwrap();
        let expected = json!({
            "with": {"list": "${{ tasks.find.output }}"},
            "invoke": {"tool": "nika:prompt", "args": {"message":
                "The task `remove` is about to remove https://hooks.acme.test/x · ${{ with.list }}. Remove?"}}
        });
        assert_eq!(gate, expected);
        assert_eq!(task["when"], "${{ with.approved == true }}");
    }
}
