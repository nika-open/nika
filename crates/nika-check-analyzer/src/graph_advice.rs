// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! What a reader of a graph wants to know, from what the file says alone.
//! Nothing here fails a file.
//!
//! - The longest chain ([`longest_chain`]): the links that set how long a
//!   run takes, each with the value it carries. A link that carries nothing
//!   only orders, so it is worth a reason.

use std::collections::{BTreeMap, BTreeSet};

use nika_schema::raw::{RawTask, RawWorkflow};
use serde_json::{Value, json};

use crate::edges::{derive_edges, group_refs_in_value, task_refs_in_value};

/// The longest chain of the graph, one link per row: `{from, to, carries,
/// after}`. `carries` names what the second task reads of the first
/// (`tasks.<id>.<field>`, or a group), empty when it reads nothing; `after`
/// is the predicate of an `after:` entry between them, or null. `waves` are
/// the task indices of each wave. Among chains of equal length, a link that
/// carries nothing is kept in view.
#[must_use]
pub fn longest_chain(wf: &RawWorkflow, waves: &[Vec<usize>]) -> Vec<Value> {
    let wave_of = |index: usize| waves.iter().position(|wave| wave.contains(&index));
    let ids: BTreeMap<String, usize> = (wf.tasks.iter().enumerate())
        .map(|(index, task)| (task.value.id.value.clone(), index))
        .collect();
    let edges = derive_edges(&wf.tasks, &ids);
    let task = |index: usize| wf.tasks.get(index).map(|task| &task.value);
    let Some(mut end) = waves.last().and_then(|wave| wave.first().copied()) else {
        return Vec::new();
    };
    let mut links = Vec::new();
    while let Some(wave) = wave_of(end).filter(|wave| *wave > 0) {
        let before: BTreeSet<usize> = edges
            .iter()
            .filter(|edge| edge.to == end && edge.kind.is_scheduling())
            .map(|edge| edge.from)
            .filter(|from| wave_of(*from) == Some(wave - 1))
            .collect();
        let mut steps: Vec<(usize, Value)> = before
            .iter()
            .filter_map(|from| Some((*from, link(task(*from)?, task(end)?))))
            .collect();
        steps.sort_by_key(|(_, row)| row["carries"].as_array().map_or(0, Vec::len));
        let Some((from, row)) = steps.into_iter().next() else {
            break;
        };
        links.push(row);
        end = from;
    }
    links.reverse();
    links
}

/// What `second` reads of `first`, and the order it declares on it.
fn link(first: &RawTask, second: &RawTask) -> Value {
    let id = &first.id.value;
    let mut carries: Vec<String> = Vec::new();
    for (_, value) in &second.with {
        let mut tasks = Vec::new();
        task_refs_in_value(&value.value, &mut tasks);
        let mut groups = Vec::new();
        group_refs_in_value(&value.value, &mut groups);
        let read = tasks.into_iter().filter(|(task, _)| task == id);
        let named = read.map(|(_, field)| match field {
            Some(field) => format!("tasks.{id}.{field}"),
            None => format!("tasks.{id}"),
        });
        let member = first.group.as_ref().map(|group| group.value.as_str());
        let folded = (groups.iter())
            .filter(|group| member == Some(group.as_str()))
            .map(|group| format!("group.{group}"));
        for name in named.chain(folded) {
            if !carries.contains(&name) {
                carries.push(name);
            }
        }
    }
    let after = (second.after.iter())
        .find(|(producer, _)| producer.value == *id)
        .map(|(_, predicate)| predicate.value.as_str());
    json!({ "from": id, "to": second.id.value, "carries": carries, "after": after })
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::longest_chain;
    use nika_schema::raw::RawWorkflow;
    use nika_schema::{FileId, ParseMode, parse};
    use serde_json::json;

    fn wf(tasks: &str) -> RawWorkflow {
        parse(
            &format!("nika: shape\nmodel: mock/echo\ntasks:\n{tasks}"),
            FileId::new(0),
            ParseMode::Strict,
        )
        .expect("fixture")
    }

    /// The chain goes from the first wave to the last, and each link says
    /// what it carries, or that it carries nothing.
    #[test]
    fn the_longest_chain_names_what_each_link_carries() {
        let file = wf(
            "  a:\n    group: g\n    invoke: { tool: nika:jq, args: { input: 1, expression: . } }\n  side:\n    invoke: { tool: nika:jq, args: { input: 1, expression: . } }\n  b:\n    with: { x: \"${{ tasks.a.output }}\", s: \"${{ tasks.side.output }}\" }\n    invoke: { tool: nika:jq, args: { input: \"${{ with.x }}\", expression: . } }\n  c:\n    after: { b: success }\n    with: { all: \"${{ group.g }}\" }\n    invoke: { tool: nika:jq, args: { input: \"${{ with.all }}\", expression: . } }\n  d:\n    with: { how: \"${{ tasks.c.status }}\" }\n    after: { c: terminal }\n    invoke: { tool: nika:jq, args: { input: \"${{ with.how }}\", expression: . } }\n",
        );
        let waves = crate::analyze(&file).expect("a graph").topo_waves;
        assert_eq!(
            longest_chain(&file, &waves),
            [
                json!({"from": "a", "to": "b", "carries": ["tasks.a.output"], "after": null}),
                json!({"from": "b", "to": "c", "carries": [], "after": "success"}),
                json!({"from": "c", "to": "d", "carries": ["tasks.c.status"], "after": "terminal"}),
            ]
        );
        // Of two ways back of the same length, the one that carries nothing.
        let two = wf(
            "  a:\n    invoke: { tool: nika:jq, args: { input: 1, expression: . } }\n  b:\n    invoke: { tool: nika:jq, args: { input: 1, expression: . } }\n  c:\n    with: { x: \"${{ tasks.a.output }}\" }\n    after: { b: success }\n    invoke: { tool: nika:jq, args: { input: \"${{ with.x }}\", expression: . } }\n",
        );
        let waves = crate::analyze(&two).expect("a graph").topo_waves;
        let chain = longest_chain(&two, &waves);
        assert_eq!(chain.len(), 1);
        assert_eq!(chain[0]["from"], "b", "{chain:?}");
        // One wave has no chain, nor has a file with no valid order.
        let one = wf("  a:\n    invoke: { tool: nika:jq, args: { input: 1, expression: . } }\n");
        let waves = crate::analyze(&one).expect("a graph").topo_waves;
        assert!(longest_chain(&one, &waves).is_empty());
        assert!(longest_chain(&one, &[]).is_empty());
    }
}
