// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
//! The one tool a `for_each` called, told from the task's own frames (#2562). A fan-out's note
//! is its own (`for_each · 3 items`) and names no tool: the tool-plane permit decisions between
//! `task_started` and the terminal frame do.

use super::{BTreeMap, Event, EventKind, str_field};

/// What the frames of one task said of its tools.
#[derive(Debug, Default)]
pub(super) struct Tools {
    /// The first tool a tool-plane decision allowed.
    allowed: Option<String>,
    /// More than one tool answered, or an agent's frames came from the task: its value is no
    /// one tool's answer.
    mixed: bool,
}

impl Tools {
    /// The tool that answered every item, when there is exactly one.
    pub(super) fn only(&self) -> Option<&str> {
        self.allowed.as_deref().filter(|_| !self.mixed)
    }
}

/// Fold one event. A new attempt or a cache hit starts the task's facts again.
pub(super) fn apply(all: &mut BTreeMap<String, Tools>, event: &Event) {
    let Some(task) = str_field(event, "task") else {
        return;
    };
    match event.kind {
        EventKind::TaskStarted | EventKind::TaskCacheHit => {
            all.remove(task);
        }
        EventKind::PermitChecked
            if str_field(event, "plane") == Some("tool")
                && str_field(event, "decision") == Some("allow") =>
        {
            let Some(gate) = str_field(event, "gate") else {
                return;
            };
            let tools = all.entry(task.to_owned()).or_default();
            match &tools.allowed {
                Some(first) => tools.mixed |= first != gate,
                None => tools.allowed = Some(gate.to_owned()),
            }
        }
        EventKind::AgentToolsSelected
        | EventKind::ToolInvoked
        | EventKind::AgentNudge
        | EventKind::AgentStalled
        | EventKind::AgentComposeChecked
        | EventKind::AgentBudgetCheckpoint
        | EventKind::AgentImageObserved
        | EventKind::AgentImageFolderRead
        | EventKind::AgentImageRequestObserved
        | EventKind::AgentToolCallObserved
        | EventKind::AgentSessionOpened
        | EventKind::AgentVisionSent => {
            all.entry(task.to_owned()).or_default().mixed = true;
        }
        _ => {}
    }
}
