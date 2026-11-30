// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
//! The tool calls a task's seat reported, as a bounded sample. Every call stays in its own
//! journal frame (`agent_tool_call_observed`); the fold keeps the latest few rows, the exact
//! number of rows, how many of them were asked, and how many more the task's last row says
//! were not recorded. A row is the seat's own report: never a permission and never a verdict.

use std::collections::VecDeque;

use super::{BTreeMap, Event, EventKind, RunView, int_field, str_field};

/// Rows a task detail shows, the latest; the trace keeps every recorded one.
const SAMPLE: usize = 8;
/// A single row larger than this is malformed evidence.
const FRAME_BYTES: usize = 64 * 1024;

#[derive(Debug, Clone, Default)]
pub(super) struct ToolCalls {
    rows: VecDeque<serde_json::Value>,
    recorded: u64,
    asked: u64,
    not_recorded: u64,
    malformed: bool,
    /// The view's JSON: `calls` (the latest rows) · `recorded` · `asked` · `not_recorded` ·
    /// `malformed`.
    json: String,
}

impl ToolCalls {
    fn refresh(&mut self) {
        self.json = serde_json::json!({
            "calls": self.rows,
            "recorded": self.recorded,
            "asked": self.asked,
            "not_recorded": self.not_recorded,
            "malformed": self.malformed,
        })
        .to_string();
    }
}

impl RunView {
    /// The tool calls task `task`'s seat reported, as JSON: `calls` (the latest rows, each
    /// `{call, attempt, iteration}`), `recorded` (every row the trace holds), `asked`,
    /// `not_recorded` (the calls past the task's bound) and `malformed`. The seat's own report:
    /// never a permission, never a verdict.
    #[must_use]
    pub fn harness_tool_calls(&self, task: &str) -> Option<&str> {
        self.harness_tool_calls
            .get(task)
            .map(|calls| calls.json.as_str())
    }
}

/// Fold one event. A new start or a cache hit forgets the task's calls.
pub(super) fn apply(all: &mut BTreeMap<String, ToolCalls>, event: &Event) {
    if event.kind == EventKind::WorkflowStarted {
        all.clear();
        return;
    }
    let Some(task) = str_field(event, "task") else {
        return;
    };
    match event.kind {
        EventKind::TaskStarted | EventKind::TaskCacheHit => {
            all.remove(task);
        }
        EventKind::AgentToolCallObserved => {
            let calls = all.entry(task.to_owned()).or_default();
            if let Some(left_out) = int_field(event, "harness_tool_calls_not_recorded") {
                calls.not_recorded = u64::try_from(left_out).unwrap_or(0);
                calls.refresh();
                return;
            }
            let call = str_field(event, "harness_tool_call")
                .filter(|raw| raw.len() <= FRAME_BYTES)
                .and_then(|raw| serde_json::from_str::<serde_json::Value>(raw).ok())
                .filter(serde_json::Value::is_object);
            let Some(call) = call else {
                calls.malformed = true;
                calls.refresh();
                return;
            };
            calls.recorded = calls.recorded.saturating_add(1);
            if call["asked"] == true {
                calls.asked = calls.asked.saturating_add(1);
            }
            if calls.rows.len() == SAMPLE {
                calls.rows.pop_front();
            }
            calls.rows.push_back(serde_json::json!({
                "call": call,
                "attempt": int_field(event, "attempt"),
                "iteration": int_field(event, "iteration"),
            }));
            calls.refresh();
        }
        _ => {}
    }
}
