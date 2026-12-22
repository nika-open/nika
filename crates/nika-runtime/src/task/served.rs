// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! What a cache hit says of the files on disk. A served `nika:read` hands the
//! run a file's bytes without reading the file, and a served `nika:write` or
//! `nika:edit` leaves it as the earlier leg did, so the run's write-origins
//! ledger is told which file and which bytes: before a later task replaces
//! other bytes standing there, the ledger copies them aside.

use std::collections::BTreeMap;

use nika_kernel::ai::provider::{ProviderInferDyn, ProviderMeta};
use nika_kernel::ai::tool_defs::ToolDefinitionProviderDyn;
use nika_kernel::clock::ClockDyn;
use nika_kernel::http::HttpPostDyn;
use nika_kernel::process::ShellRunDyn;
use nika_kernel::tool_executor::ToolExecuteDyn;
use nika_schema::raw::{RawAction, RawTask, RawWorkflow};
use serde_json::Value;

use super::fan_out::resolve_fan_out_items;
use super::with_map::render_with;
use crate::Runtime;
use crate::bags::ValueBags;
use crate::expr;
use crate::record::TaskRecord;

impl<S, T, H, P, D, C> Runtime<S, T, H, P, D, C>
where
    S: ShellRunDyn + Sync,
    T: ToolExecuteDyn,
    H: HttpPostDyn + Send + Sync + 'static,
    P: ProviderInferDyn + ProviderMeta,
    D: ToolDefinitionProviderDyn,
    C: ClockDyn + Sync,
{
    /// Tell the write-origins ledger what the journal answered for a served
    /// `nika:read`, `nika:write` or `nika:edit` task, one call per item of a
    /// `for_each:`.
    /// A call whose arguments do not render, and a value a recovery gave in
    /// place of the call's, say nothing.
    pub(super) fn say_served(
        &self,
        (task, wf): (&RawTask, &RawWorkflow),
        (records, bags, boundary_with): (
            &BTreeMap<String, TaskRecord>,
            ValueBags<'_>,
            &BTreeMap<String, Value>,
        ),
    ) {
        let (Some(ledger), RawAction::Invoke(action), Some(prior)) = (
            self.config.write_origins.as_deref(),
            &task.action,
            self.resume_plan.get(&task.id.value),
        ) else {
            return;
        };
        let (Some(tool), Some(args)) = (action.tool(), &action.args) else {
            return;
        };
        let tool = tool.value.as_str();
        if !matches!(tool, "nika:read" | "nika:write" | "nika:edit") {
            return;
        }
        let say = |with: &BTreeMap<String, Value>, item: Option<(usize, &Value)>, output| {
            let (index, item) = item.unzip();
            let scope = (bags.scope(records)).with_task_context(Some(with), item, index, None);
            if let Ok(args) = expr::render_json(&args.value, &scope) {
                ledger.served(tool, &args, output);
            }
        };
        let Some(collection) = &task.for_each else {
            if prior.recovery.is_none() {
                say(boundary_with, None, &prior.output);
            }
            return;
        };
        let cap = task.max_items.as_ref().map(|max| max.value);
        let (Ok(items), Value::Array(outputs)) = (
            resolve_fan_out_items(&collection.value, cap, boundary_with, bags),
            &*prior.output,
        ) else {
            return;
        };
        let recovered = prior.recovery.as_ref().map(|mark| &mark.rows);
        for (index, (item, output)) in items.iter().zip(outputs).enumerate() {
            if recovered.is_some_and(|rows| rows.contains(&index)) {
                continue;
            }
            let with = render_with(task, &wf.tasks, records, bags, Some(item), Some(index));
            if let Ok(with) = with {
                say(&with, Some((index, item)), output);
            }
        }
    }
}
