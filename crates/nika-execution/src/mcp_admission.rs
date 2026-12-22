// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The admission of a host that runs no `mcp:` tool (#1612).
//!
//! Such a host refuses a world whose run is certain to end on an MCP call: the job would fail
//! there, after its earlier tasks spent and acted. A call the run may never reach, or whose
//! failure the workflow handles, is admitted: that job can succeed, and a call it does reach
//! fails its task with the same way out.

use std::collections::BTreeSet;

use nika_check::analyzer::{EdgeKind, SettledState};
use nika_schema::raw::{ForEachValue, RawAction, RawTask, RawWorkflow};
use nika_schema::types::OnErrorAction;

use crate::service::parse;
use crate::snapshot::resolve_relative;
use crate::{ExecutionError, ExecutionSnapshot};

/// Refuse the world of `workflow`, whose root is `root`, when its run is certain to call an
/// `mcp:` tool and to fail there on `host`, which runs none. Each finding names the file, the
/// task, the tool and the command that runs it.
pub(crate) fn refuse_mcp_tools(
    snapshot: &ExecutionSnapshot,
    (root, workflow): (&str, &RawWorkflow),
    host: &str,
) -> Result<(), ExecutionError> {
    let mut findings = Vec::new();
    let mut read = BTreeSet::from([root.to_owned()]);
    certain_calls(snapshot, (root, workflow), host, (&mut read, &mut findings));
    if findings.is_empty() {
        return Ok(());
    }
    Err(ExecutionError::CheckFailed { findings })
}

/// The finding of each `mcp:` call a run of `workflow` is certain to make, its children's
/// included: a child is read when the call that runs it is certain too. `read` holds the files
/// already read, so none is read twice.
fn certain_calls(
    snapshot: &ExecutionSnapshot,
    (path, workflow): (&str, &RawWorkflow),
    host: &str,
    (read, findings): (&mut BTreeSet<String>, &mut Vec<String>),
) {
    for task in certain_tasks(workflow) {
        let RawAction::Invoke(invoke) = &task.action else {
            continue; // an agent that lists an MCP tool may never call it
        };
        if task.on_error.is_some() {
            continue; // the workflow handles its failure
        }
        if let Some(tool) = invoke.tool().filter(|tool| tool.value.starts_with("mcp:")) {
            findings.push(format!(
                "`{host}` runs no MCP tool: `{path}` task `{}` calls `{}` · start this workflow \
                 with `nika run`",
                task.id.value, tool.value
            ));
        }
        let child = (invoke.workflow())
            .and_then(|target| resolve_relative(path, &target.value).ok())
            .filter(|child| read.insert(child.clone()));
        if let Some(child) = child
            && let Some(parsed) = (snapshot.text(&child)).and_then(|text| parse(&child, text).ok())
        {
            certain_calls(snapshot, (&child, &parsed), host, (read, findings));
        }
    }
}

/// The tasks a run starts unless an earlier failure already ends it as failed: no `when:` on the
/// task or on a task before it, a `for_each:` that lists its items, and an order that waits for
/// what each task before it settles when it goes well, or when its `on_error: skip` skipped it.
fn certain_tasks(workflow: &RawWorkflow) -> impl Iterator<Item = &RawTask> {
    let graph = nika_check::analyze(workflow).ok();
    let mut certain = vec![false; workflow.tasks.len()];
    let waves = (graph.iter()).flat_map(|graph| graph.topo_waves.iter().flatten());
    for &at in waves {
        let Some(task) = workflow.tasks.get(at) else {
            continue;
        };
        let reached = (graph.iter())
            .flat_map(|graph| graph.edges.iter())
            .filter(|edge| edge.to == at)
            .all(|edge| {
                certain.get(edge.from) == Some(&true)
                    && (workflow.tasks.get(edge.from))
                        .is_some_and(|before| passes(edge.kind, &before.value))
            });
        certain[at] = reached && task.value.when.is_none() && lists_items(&task.value);
    }
    (workflow.tasks.iter())
        .zip(certain)
        .filter_map(|(task, certain)| certain.then_some(&task.value))
}

/// Whether `kind` lets its consumer start after `before`, whichever way `before` settles short of
/// failing the run.
fn passes(kind: EdgeKind, before: &RawTask) -> bool {
    let skips = (before.on_error.as_ref())
        .is_some_and(|on_error| matches!(on_error.value.action, OnErrorAction::Skip));
    kind.admits(SettledState::Success) && (!skips || kind.admits(SettledState::Skipped))
}

/// Whether the task runs at least once: no `for_each:`, or one that writes out an item.
fn lists_items(task: &RawTask) -> bool {
    (task.for_each.as_ref()).is_none_or(|items| match &items.value {
        ForEachValue::List(items) => items.as_array().is_some_and(|items| !items.is_empty()),
        _ => false,
    })
}
