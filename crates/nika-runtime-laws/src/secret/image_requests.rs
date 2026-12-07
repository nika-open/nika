// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A seat's image request (spec 17 §Harness image requests): `harness_image_request`, on an
//! `agent_image_request_observed` frame, the JSON object `HarnessImageRequest::record` writes.
//! Its text is the seat's own report, received text that the kernel already bounded to
//! 32,768 bytes as received (its longest head on a character boundary, then `…`, and
//! `prompt_cut: true`). The sink writes back only a record it understands: exactly the spec's
//! keys, each of its shape, the role its recognizer's, no text past the receive bound and no
//! record past the reader's bound (262,144 bytes). Anything else is withheld whole, as `***`.
//!
//! The text is masked, and never folded, cut or digested:
//!
//! 1. Every occurrence of every run secret is a hit, as written or JSON-escaped, line feeds
//!    between its bytes included, whatever the secret's length (the `hits` module's rule, as a
//!    payload field's).
//! 2. When the receive bound cut the text, the longest tail before its `…` that is the head of
//!    such a secret, from 4 bytes of it, is a hit too, line feeds between its bytes included.
//!    A shorter head at that cut stays in view.
//! 3. The hits are merged where they overlap or touch, and each merged range becomes `***`, once.
//!
//! Nothing cuts the masked text, so no secret the rule finds is halved after it. Each session path
//! in `references` is masked by rules 1 and 3 alone, and is never cut either.
//! The call's id is masked as a row's (`tool_calls`) and an ask's decision's are, by the scrub of
//! the `tool_call_id` field, so the request joins its row. `prompt_bytes`, `in_sent_prompt`,
//! `verbatim`, `matched_prefix_bytes` and the reference counts keep what the kernel judged on the
//! text and the references as sent, before any of this.

use std::ops::Range;

use nika_kernel::ai::harness::{
    HarnessImageRequest, HarnessToolCall, ImageReferences, ImageRequestRecognizer, ToolCallStatus,
};
use serde_json::{Map, Value};

use super::hits::{Unbroken, find, masked};
use super::notices::head_start;
use super::{REDACTED, RedactingSink};

/// The keys of a record, each once.
const KEYS: [&str; 15] = [
    "schema",
    "source",
    "tool_call_id",
    "recognizer",
    "prompt_role",
    "prompt",
    "prompt_bytes",
    "prompt_cut",
    "in_sent_prompt",
    "status",
    "verbatim",
    "matched_prefix_bytes",
    "references",
    "references_more",
    "references_outside",
];

/// Whether a record may hold `key` with `value`, as the kernel writes it: its id and its text
/// within their receive bounds.
fn understood(key: &str, value: &Value) -> bool {
    let within = |max: usize| (value.as_str()).is_some_and(|text| text.len() <= max);
    match key {
        "tool_call_id" => within(HarnessToolCall::MAX_ID_BYTES),
        "prompt" => within(HarnessImageRequest::MAX_PROMPT_BYTES),
        // Their words are judged together (`readable`): the role and the source are the
        // recognizer's (`engine_served` for `nika.draw` alone, `harness_reported` otherwise),
        // and so is the version (`@3` for `nika.draw` alone).
        "schema" | "recognizer" | "prompt_role" | "source" => value.is_string(),
        "prompt_bytes" | "matched_prefix_bytes" | "references_more" | "references_outside" => {
            value.is_u64() || value.is_null()
        }
        "prompt_cut" | "in_sent_prompt" | "verbatim" | "request_sent" => value.is_boolean(),
        "references" => value.is_null() || value.as_array().is_some_and(|paths| listed(paths)),
        "status" => (value.as_str()).is_some_and(|word| ToolCallStatus::parse(word).is_some()),
        _ => false,
    }
}

/// Whether `paths` is a list the kernel writes: at most 16 strings, each of at most 512 bytes.
fn listed(paths: &[Value]) -> bool {
    paths.len() <= ImageReferences::MAX_LISTED
        && (paths.iter()).all(|path| {
            (path.as_str()).is_some_and(|path| path.len() <= ImageReferences::MAX_PATH_BYTES)
        })
}

/// Whether `record` is one the kernel writes: exactly the spec's keys of its version (a
/// `nika.draw` record `@3` with `request_sent`, any other `@2`), each understood, the role
/// and the source its recognizer's, a text the bound cut ending with the bound's marker, a
/// matched prefix there exactly when a size is and no longer than it, and the references with
/// both their counts, all three or none, from a recognizer that reads them.
fn readable(record: &Map<String, Value>) -> bool {
    let word = |key: &str| record.get(key).and_then(Value::as_str);
    let size = |key: &str| record.get(key).and_then(Value::as_u64);
    let null = |key: &str| record.get(key).is_some_and(Value::is_null);
    let recognizer = word("recognizer").and_then(ImageRequestRecognizer::parse);
    let role = recognizer.map(ImageRequestRecognizer::prompt_role);
    let cut = record.get("prompt_cut").and_then(Value::as_bool) == Some(true);
    let marker = HarnessImageRequest::MARKER;
    let matched = match (size("matched_prefix_bytes"), size("prompt_bytes")) {
        (Some(matched), Some(bytes)) => matched <= bytes,
        (None, None) => true,
        _ => false,
    };
    let references = ["references", "references_more", "references_outside"];
    let reported = if references.iter().all(|key| null(key)) {
        true
    } else {
        references.iter().all(|key| !null(key))
            && recognizer.is_some_and(ImageRequestRecognizer::reads_references)
    };
    // A `nika.draw` record is `@3`, its keys and `request_sent`; any other one `@2`.
    let served = matches!(recognizer, Some(ImageRequestRecognizer::NikaDraw));
    let (schema, keys) = if served {
        (HarnessImageRequest::SERVED_SCHEMA, KEYS.len() + 1)
    } else {
        (HarnessImageRequest::SCHEMA, KEYS.len())
    };
    record.len() == keys
        && KEYS.iter().all(|key| record.contains_key(*key))
        && (!served || record.contains_key("request_sent"))
        && word("schema") == Some(schema)
        && record.iter().all(|(key, value)| understood(key, value))
        && role.is_some()
        && word("prompt_role") == role
        && word("source") == recognizer.map(ImageRequestRecognizer::source)
        && (!cut || word("prompt").is_some_and(|text| text.ends_with(marker)))
        && matched
        && reported
}

impl RedactingSink<'_> {
    /// `harness_image_request` with its text and its id masked, or `None` when the record
    /// already is; a record the sink cannot read is withheld whole.
    pub(super) fn image_request(&self, text: &str) -> Option<String> {
        let withheld = || Some(REDACTED.to_owned());
        if text.len() > HarnessImageRequest::MAX_RECORD_BYTES {
            return withheld();
        }
        let Ok(Value::Object(mut record)) = serde_json::from_str::<Value>(text) else {
            return withheld();
        };
        if !readable(&record) {
            return withheld();
        }
        let cut = record.get("prompt_cut").and_then(Value::as_bool) == Some(true);
        if let Some(Value::String(prompt)) = record.get_mut("prompt") {
            let masked = self.request_text(prompt, cut);
            *prompt = masked;
        }
        if let Some(Value::String(id)) = record.get_mut("tool_call_id") {
            let masked = self.scrub("tool_call_id", id).into_owned();
            *id = masked;
        }
        if let Some(Value::Array(paths)) = record.get_mut("references") {
            for path in paths.iter_mut() {
                if let Value::String(path) = path {
                    let hidden = masked(path, find(path, &self.needles, 0));
                    *path = hidden;
                }
            }
        }
        match serde_json::to_string(&record) {
            Ok(rewritten) if rewritten == text => None,
            Ok(rewritten) => Some(rewritten),
            Err(_) => withheld(),
        }
    }

    /// A request's text with every hit masked once: each whole occurrence of a run secret and,
    /// when the bound `cut` it, the head of one before its marker (the module's rule).
    fn request_text(&self, text: &str, cut: bool) -> String {
        let mut hits = find(text, &self.needles, 0);
        if cut && let Some(body) = text.strip_suffix(HarnessImageRequest::MARKER) {
            hits.extend(self.cut_secret_head(body));
        }
        masked(text, hits)
    }

    /// The longest tail of `body` that is the head of a run secret, from `HEAD_MIN` (4) bytes
    /// of it, as written or JSON-escaped, line feeds between its bytes included: to the end of
    /// `body`.
    fn cut_secret_head(&self, body: &str) -> Option<Range<usize>> {
        let views = [Unbroken::of(body, false), Unbroken::of(body, true)];
        let mut start: Option<usize> = None;
        for needle in &self.needles {
            let forms = [&needle.raw, &needle.escaped]
                .into_iter()
                .zip(&needle.unbroken);
            for ((form, whole), view) in forms.zip(&views) {
                let across = head_start(&view.text, whole);
                let across = across.map(|at| view.original(&(at..at + 1)).start);
                start = [start, head_start(body, form), across]
                    .into_iter()
                    .flatten()
                    .min();
            }
        }
        start.map(|start| start..body.len())
    }
}

#[cfg(test)]
mod tests;
