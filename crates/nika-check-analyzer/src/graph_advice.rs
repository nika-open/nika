// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! What a reader of a graph wants to know, from what the file says alone.
//! Neither part fails a file.
//!
//! - The longest chain ([`longest_chain`]): the links that set how long a
//!   run takes, each with the value it carries. A link that carries nothing
//!   only orders, so it is worth a reason.
//! - `fetch-mode`: a page or an API answer fetched as text, and the one
//!   task that reads it parses by hand what a `mode:` of `nika:fetch`
//!   returns. The judgment crate wraps the rows as hints.

use std::collections::{BTreeMap, BTreeSet};

use nika_schema::raw::{RawAction, RawInvokeAction, RawTask, RawWorkflow};
use serde_json::{Value, json};

use crate::edges::{derive_edges, group_refs_in_value, task_refs_in_value};

fn argument<'a>(call: &'a RawInvokeAction, name: &str) -> Option<&'a Value> {
    call.args.as_ref()?.value.get(name)
}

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

/// Whether a `with:` binding of `task` reads `producer`, by name or through
/// its group.
fn reads(task: &RawTask, producer: &RawTask) -> bool {
    task.with.iter().any(|(_, value)| {
        let mut tasks = Vec::new();
        task_refs_in_value(&value.value, &mut tasks);
        let mut groups = Vec::new();
        group_refs_in_value(&value.value, &mut groups);
        tasks.iter().any(|(id, _)| *id == producer.id.value)
            || producer
                .group
                .as_ref()
                .is_some_and(|group| groups.contains(&group.value))
    })
}

/// What a jq program looks for in fetched text, and the mode that returns
/// it parsed.
const HAND_PARSED: &[(&[&str], &str, &str)] = &[
    (&["<loc>"], "sitemap", "`[{loc, lastmod}]`"),
    (
        &["<item>", "<entry>", "<pubDate>"],
        "feed",
        "`{title, items: [{id, title, link, published, summary}]}`",
    ),
    (
        &["og:title", "og:description", "og:image", "<title>"],
        "metadata",
        "`{title, description, canonical, og}`",
    ),
    (
        &["href="],
        "links",
        "every link of the page, resolved, as a list of URLs",
    ),
];

/// `(task id, advice)` for each fetch whose text one `nika:jq` parses by
/// hand where a `mode:` returns the value.
#[must_use]
pub fn fetch_mode(wf: &RawWorkflow) -> Vec<(String, String)> {
    let mut rows = Vec::new();
    for task in &wf.tasks {
        let fetched = &task.value;
        let RawAction::Invoke(call) = &fetched.action else {
            continue;
        };
        let as_text = ["response", "redirects", "traverse"]
            .iter()
            .all(|name| argument(call, name).is_none());
        let mode = argument(call, "mode").map_or(Some("markdown"), Value::as_str);
        if call.tool().is_none_or(|t| t.value != "nika:fetch") || !as_text || mode != Some("raw") {
            continue;
        }
        let mut readers = wf
            .tasks
            .iter()
            .map(|t| &t.value)
            .filter(|t| reads(t, fetched));
        let (Some(reader), None) = (readers.next(), readers.next()) else {
            continue;
        };
        let Some(program) = jq_over(reader, &fetched.id.value) else {
            continue;
        };
        let id = &fetched.id.value;
        let parsed = &reader.id.value;
        let advice = if program.trim_start().starts_with("fromjson") {
            format!(
                "`{parsed}` decodes the JSON `{id}` fetched as text: `mode: jq` with \
                 `jq: \"…\"` answers the fields in the fetch itself"
            )
        } else if let Some((_, mode, gives)) = HAND_PARSED
            .iter()
            .find(|(marks, ..)| marks.iter().any(|mark| program.contains(mark)))
        {
            format!(
                "`{parsed}` picks out of the text of `{id}` what `mode: {mode}` returns parsed: \
                 {gives}"
            )
        } else {
            continue;
        };
        rows.push((id.clone(), advice));
    }
    rows
}

/// The program of a `nika:jq` task whose whole input is the output of
/// `producer`.
fn jq_over<'a>(task: &'a RawTask, producer: &str) -> Option<&'a str> {
    let RawAction::Invoke(call) = &task.action else {
        return None;
    };
    if task.for_each.is_some() || call.tool()?.value != "nika:jq" {
        return None;
    }
    let bare = |text: &str| -> Option<String> {
        let inner = text.trim().strip_prefix("${{")?.strip_suffix("}}")?;
        Some(inner.trim().to_owned())
    };
    let input = bare(argument(call, "input")?.as_str()?)?;
    let (_, bound) = task
        .with
        .iter()
        .find(|(name, _)| input == format!("with.{}", name.value))?;
    (bare(bound.value.as_str()?)? == format!("tasks.{producer}.output"))
        .then(|| argument(call, "expression")?.as_str())
        .flatten()
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::{fetch_mode, longest_chain};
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

    fn ids(rows: &[(String, String)]) -> Vec<&str> {
        rows.iter().map(|(id, _)| id.as_str()).collect()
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

    fn parsed_by(mode: &str, program: &str) -> Vec<(String, String)> {
        fetch_mode(&wf(&format!(
            "  page:\n    invoke: {{ tool: nika:fetch, args: {{ url: \"https://a.test/x\", mode: {mode} }} }}\n  pick:\n    with: {{ text: \"${{{{ tasks.page.output }}}}\" }}\n    invoke:\n      tool: nika:jq\n      args:\n        input: \"${{{{ with.text }}}}\"\n        expression: '{program}'\n"
        )))
    }

    #[test]
    fn a_mode_parsed_by_hand_is_named() {
        for (program, said) in [
            ("fromjson | .items", "`mode: jq`"),
            ("[scan(\"<loc>([^<]+)</loc>\")]", "`mode: sitemap`"),
            ("[scan(\"<item>.*?</item>\")]", "`mode: feed`"),
            ("[scan(\"href=.([^ ]+)\")]", "`mode: links`"),
            ("capture(\"<title>(?<t>[^<]+)\")", "`mode: metadata`"),
        ] {
            let rows = parsed_by("raw", program);
            assert_eq!(ids(&rows), ["page"], "{program}");
            assert!(rows[0].1.contains(said), "{program}: {}", rows[0].1);
        }
    }

    #[test]
    fn text_read_as_text_says_nothing() {
        assert!(parsed_by("raw", "split(\"\\n\")").is_empty());
        assert!(parsed_by("links", "map(select(test(\"href=\")))").is_empty());
        // A second reader needs the text itself.
        let two = "  page:\n    invoke: { tool: nika:fetch, args: { url: \"https://a.test/x\", mode: raw } }\n  pick:\n    with: { text: \"${{ tasks.page.output }}\" }\n    invoke: { tool: nika:jq, args: { input: \"${{ with.text }}\", expression: fromjson } }\n  print:\n    with: { text: \"${{ tasks.page.output }}\" }\n    invoke: { tool: nika:hash, args: { content: \"${{ with.text }}\" } }\n";
        assert!(fetch_mode(&wf(two)).is_empty());
    }
}
