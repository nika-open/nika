// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! What one `tools/call` returned, mapped off the wire.

use nika_kernel::tool_executor::StopOutcome;
use serde_json::Value;

use super::bounded;

/// What one `tools/call` returned, mapped off the wire: the text view the
/// model reads, the typed value when the server sent `structuredContent`,
/// and the MCP `isError` flag (a TOOL failure is a successful reply — the
/// model sees it and adapts).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct CallOutcome {
    /// The text content blocks joined by newlines (a non-text block leaves
    /// a `[<type> content]` marker so nothing vanishes silently).
    pub content: String,
    /// The `structuredContent` value verbatim, when present.
    pub structured: Option<Value>,
    /// The server's `isError` flag.
    pub is_error: bool,
    /// Set when the run stopped waiting for the call: whether it was sent.
    pub stopped: Option<StopOutcome>,
    /// What the call's answer carried that its value does not say: the echo
    /// of a connection's credential, masked (ADR-158 §5). The event of the
    /// call says it.
    pub warning: Option<String>,
}

impl CallOutcome {
    /// Build an outcome (INV-019 · the `#[non_exhaustive]` constructor).
    #[must_use]
    pub fn new(content: impl Into<String>, structured: Option<Value>, is_error: bool) -> Self {
        Self {
            content: content.into(),
            structured,
            is_error,
            stopped: None,
            warning: None,
        }
    }

    /// A call the run stopped waiting for: a failed outcome saying `content`
    /// and whether the call was sent.
    #[must_use]
    pub fn stopped(content: impl Into<String>, outcome: StopOutcome) -> Self {
        Self {
            stopped: Some(outcome),
            ..Self::new(content, None, true)
        }
    }

    /// Map a `tools/call` RESULT payload onto the outcome. A result whose
    /// `resultType` is not `complete` (an `input_required` or a `task`, the
    /// 2026-07-28 shapes) asks for a continuation this client never declared
    /// it could give: a failed call, never an empty success. An
    /// absent `resultType` is a complete result, as every earlier revision
    /// writes it.
    #[must_use]
    pub fn from_result(result: &Value) -> Self {
        match result.get("resultType") {
            None => {}
            Some(Value::String(kind)) if kind == "complete" => {}
            Some(kind) => {
                return Self::new(
                    format!(
                        "the server answered `tools/call` with resultType {}, which this client \
                         cannot continue (it declared no capability for it): the call did not \
                         complete",
                        bounded(kind)
                    ),
                    None,
                    true,
                );
            }
        }
        let mut lines = Vec::new();
        if let Some(blocks) = result.get("content").and_then(Value::as_array) {
            for block in blocks {
                match block.get("type").and_then(Value::as_str) {
                    Some("text") => lines.push(
                        block
                            .get("text")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_owned(),
                    ),
                    Some(other) => lines.push(format!("[{other} content]")),
                    None => lines.push("[untyped content]".to_owned()),
                }
            }
        }
        Self {
            content: lines.join("\n"),
            structured: result.get("structuredContent").cloned(),
            is_error: result
                .get("isError")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            stopped: None,
            warning: None,
        }
    }

    /// The same outcome, saying `warning` beside it.
    #[must_use]
    pub fn with_warning(mut self, warning: Option<String>) -> Self {
        self.warning = warning;
        self
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_call_result_maps_text_blocks_structured_and_is_error() {
        let result = json!({
            "content": [
                {"type": "text", "text": "line one"},
                {"type": "image", "data": "…", "mimeType": "image/png"},
                {"type": "text", "text": "line two"},
                {"data": "?"}
            ],
            "structuredContent": {"who": "x"},
            "isError": false
        });
        let out = CallOutcome::from_result(&result);
        assert_eq!(
            out.content,
            "line one\n[image content]\nline two\n[untyped content]"
        );
        assert_eq!(out.structured, Some(json!({"who": "x"})));
        assert!(!out.is_error);
    }

    #[test]
    fn a_bare_error_result_is_a_tool_error_with_no_structured_value() {
        let result = json!({"content": [{"type": "text", "text": "boom"}], "isError": true});
        let out = CallOutcome::from_result(&result);
        assert_eq!(out.content, "boom");
        assert!(out.structured.is_none());
        assert!(out.is_error);
        // An empty / shapeless result is an empty success, never a panic.
        let empty = CallOutcome::from_result(&Value::Null);
        assert_eq!(empty, CallOutcome::new("", None, false));
    }

    /// A result that is not `complete` asks for a continuation
    /// this client never declared it could give: a failed call, never an
    /// empty success. A `complete` result, or one with no `resultType` (every
    /// earlier revision), stays a success.
    #[test]
    fn a_result_that_is_not_complete_is_a_failed_call() {
        for result in [
            json!({"resultType": "input_required", "requestState": "x"}),
            json!({"resultType": "task", "task": {"taskId": "t"}}),
            json!({"resultType": 7}),
        ] {
            let out = CallOutcome::from_result(&result);
            assert!(out.is_error, "{result}");
            assert!(out.content.contains("did not complete"), "{}", out.content);
            assert!(out.structured.is_none(), "{result}");
        }
        let text = json!([{"type": "text", "text": "ok"}]);
        let complete = json!({"resultType": "complete", "content": text});
        assert_eq!(
            CallOutcome::from_result(&complete),
            CallOutcome::new("ok", None, false)
        );
        assert_eq!(
            CallOutcome::from_result(&json!({"content": text})),
            CallOutcome::new("ok", None, false)
        );
    }
}
