// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A seat's tool call on its row (`harness_tool_call`, an `agent_tool_call_observed` frame): the
//! JSON object `HarnessToolCall::observation` writes, whose texts (the call's id, its title, each
//! path) reach the sink as the harness sent them, each bounded in bytes by the kernel. The sink
//! writes back only a row it understands: a row with another key, or with one of these of
//! another shape, is withheld whole.
//!
//! The rule is the notices' (`notices`): fold, find every hit, mask their union once, cut.
//!
//! 1. The title and each path are folded onto one line ([`one_line`]), whole.
//! 2. Every occurrence of every run secret's folded form, as written and JSON-escaped, is a hit;
//!    before the marker of a text the kernel's byte bound cut, so is the longest tail that is a
//!    head of a form, from 4 bytes (a shorter head at that cut stays in view, as in a notice).
//! 3. The hits are merged and each merged range becomes `***`, once.
//! 4. The masked title is cut to its shown line (`HarnessToolCall::shown_title`): its head and
//!    its tail around the number of bytes left out, and the row's `title_cut` turns `true`. A
//!    cut of a masked text shows nothing the text did not, so no secret the rule finds is ever
//!    halved by the cut.
//!
//! The id is masked as the `tool_call_id` field of an ask's decision is, by the scrub of every
//! field (as written, not folded), so the two still join. A path is never cut beyond the kernel's
//! bound. A `think` call's title, the agent's thought, is emptied before any of this, whoever
//! wrote the row (`title_bytes` keeps its size).

use nika_kernel::ai::harness::{HarnessToolCall, ToolCallKind, ToolCallStatus};
use nika_kernel::ai::text::one_line;
use serde_json::{Map, Value};

use super::hits::masked;
use super::{REDACTED, RedactingSink};

/// Whether a row may hold `key` with `value`, as the kernel writes it.
fn understood(key: &str, value: &Value) -> bool {
    match key {
        "schema" => value.as_str() == Some(HarnessToolCall::SCHEMA),
        "source" => value.as_str() == Some("harness_reported"),
        "tool_call_id" | "title" => value.is_string(),
        "kind" => (value.as_str()).is_some_and(|word| ToolCallKind::parse(word).as_str() == word),
        "status" => (value.as_str()).is_some_and(|word| ToolCallStatus::parse(word).is_some()),
        "locations" => (value.as_array()).is_some_and(|paths| {
            paths.len() <= HarnessToolCall::MAX_LOCATIONS && paths.iter().all(Value::is_string)
        }),
        "title_bytes" | "locations_more" | "updates" => value.is_u64(),
        "raw_input_bytes" | "raw_output_bytes" => value.is_u64() || value.is_null(),
        "title_cut" | "asked" => value.is_boolean(),
        _ => false,
    }
}

impl RedactingSink<'_> {
    /// `harness_tool_call` with its texts masked and its title made the line it shows, or
    /// `None` when the row already is; a field of another shape, or a row the sink does not
    /// understand, is withheld whole.
    pub(super) fn tool_call(&self, text: &str) -> Option<String> {
        let withheld = || Some(REDACTED.to_owned());
        let Ok(Value::Object(mut row)) = serde_json::from_str::<Value>(text) else {
            return withheld();
        };
        if !row.iter().all(|(key, value)| understood(key, value)) {
            return withheld();
        }
        self.mask_row(&mut row);
        match serde_json::to_string(&row) {
            Ok(rewritten) if rewritten == text => None,
            Ok(rewritten) => Some(rewritten),
            Err(_) => withheld(),
        }
    }

    /// The row's id masked as a field is, its title and paths folded and masked, and its title
    /// cut to its line. A `think` call's title, the agent's thought, is emptied whoever wrote
    /// the row: its size stays in `title_bytes`.
    fn mask_row(&self, row: &mut Map<String, Value>) {
        if row.get("kind").and_then(Value::as_str) == Some(ToolCallKind::Think.as_str()) {
            row.insert("title".to_owned(), Value::String(String::new()));
            row.insert("title_cut".to_owned(), Value::Bool(false));
        }
        if let Some(Value::String(id)) = row.get_mut("tool_call_id") {
            let masked = self.scrub("tool_call_id", id).into_owned();
            *id = masked;
        }
        if let Some(Value::Array(paths)) = row.get_mut("locations") {
            for path in paths {
                if let Value::String(text) = path {
                    *text = self.line(text);
                }
            }
        }
        let Some(Value::String(title)) = row.get_mut("title") else {
            return;
        };
        let line = self.line(title);
        let shown = HarnessToolCall::shown_title(&line);
        let cut = shown != line;
        *title = shown;
        if cut {
            row.insert("title_cut".to_owned(), Value::Bool(true));
        }
    }

    /// A received text folded onto one line, every hit of the run's secrets masked once: each
    /// whole occurrence and, before the marker of a text the byte bound cut, the head of one.
    fn line(&self, text: &str) -> String {
        let folded = one_line(text);
        let mut hits = self.whole_hits(&folded);
        hits.extend(self.cut_head_hit(&folded));
        masked(&folded, hits)
    }
}

#[cfg(test)]
mod tests;
