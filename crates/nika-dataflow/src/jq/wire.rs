// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! An `extract:` binding of a run, evaluated by the isolation the process registered.
//!
//! A request is a compact JSON header (`seam`, the binding's `name`, its `program` and the run's
//! start in nanoseconds), then a newline and the input's own JSON text, never encoded twice. An
//! answer is `{"value":true}`, then a newline and the value's JSON text; or the failure's `code`
//! and `message`, exactly as the in-process evaluator builds them. A compact header holds no
//! newline byte. The helper answers with [`eval_binding`] itself, so a binding reads the same
//! value, or fails with the same code and words, wherever it runs.

use nika_cap::{JqClock, JqNoAnswer};
use nika_types::timestamp::Timestamp;
use serde_json::{Value, json};

use super::{VAR_CARDINALITY, VAR_RUNTIME, check_input, eval_binding, runtime_err};
use crate::errors::DataflowError;

/// The `seam` a binding request names.
const SEAM: &str = "binding";

/// Evaluate a run's `extract:` binding: in the helper process the isolation this process
/// registered gives it, or in this process with [`eval_binding`] when it registered none.
///
/// # Errors
///
/// Every error [`eval_binding`] returns, in its words; and [`DataflowError::OutputBinding`] ·
/// `NIKA-VAR-004` when no answer came back from the helper ([`JqNoAnswer`]).
pub fn eval_run_binding(
    name: &str,
    program: &str,
    input: &Value,
    clock: JqClock,
) -> Result<Value, DataflowError> {
    match eval_isolated(name, program, input, clock) {
        Some(isolated) => isolated,
        None => eval_binding(name, program, input, clock),
    }
}

/// `header`, then a newline and `text`.
fn with_text(header: &Value, text: &[u8]) -> Vec<u8> {
    let mut bytes = serde_json::to_vec(header).unwrap_or_default();
    bytes.push(b'\n');
    bytes.extend_from_slice(text);
    bytes
}

/// The header of `bytes` read as JSON, and the text after its newline when one follows.
fn header_and_text(bytes: &[u8]) -> Option<(Value, Option<&[u8]>)> {
    let (header, text) = match bytes.iter().position(|byte| *byte == b'\n') {
        Some(at) => (bytes.get(..at)?, Some(bytes.get(at + 1..)?)),
        None => (bytes, None),
    };
    Some((serde_json::from_slice(header).ok()?, text))
}

/// The binding evaluated by the isolation this process registered; `None` when it registered
/// none.
fn eval_isolated(
    name: &str,
    program: &str,
    input: &Value,
    clock: JqClock,
) -> Option<Result<Value, DataflowError>> {
    if !super::is_isolated() {
        return None;
    }
    let text = match serde_json::to_vec(input) {
        Ok(text) => text,
        Err(error) => return Some(Err(runtime_err(name, &error.to_string()))),
    };
    let header = json!({
        "seam": SEAM,
        "name": name,
        "program": program,
        "run_start_ns": clock.run_started_at().unix_ns,
    });
    let answered = super::answer_isolated(&with_text(&header, &text))?;
    Some(match answered {
        Ok(answer) => read_answer(name, &answer),
        Err(why) => Err(no_answer(name, why)),
    })
}

/// The `NIKA-VAR-004` of a binding that got no answer from its helper.
fn no_answer(name: &str, why: JqNoAnswer) -> DataflowError {
    runtime_err(name, &why.to_string())
}

/// The binding's value or failure `answer` carries.
fn read_answer(name: &str, answer: &[u8]) -> Result<Value, DataflowError> {
    let unreadable = || no_answer(name, JqNoAnswer::Unreadable);
    let (header, text) = header_and_text(answer).ok_or_else(unreadable)?;
    if header.get("value") == Some(&Value::Bool(true)) {
        return text
            .and_then(|text| serde_json::from_slice(text).ok())
            .ok_or_else(unreadable);
    }
    let code = match header.get("code").and_then(Value::as_str) {
        Some(code) if code == VAR_CARDINALITY => VAR_CARDINALITY,
        Some(code) if code == VAR_RUNTIME => VAR_RUNTIME,
        _ => return Err(unreadable()),
    };
    let message = header
        .get("message")
        .and_then(Value::as_str)
        .ok_or_else(unreadable)?;
    Err(DataflowError::OutputBinding {
        code,
        message: message.to_owned(),
    })
}

/// The input a request carries, checked and read as [`eval_binding`] checks and reads its own,
/// and refused in the same words.
fn request_input(name: &str, text: &[u8]) -> Result<Value, DataflowError> {
    check_input(text).map_err(|bound| runtime_err(name, &bound.to_string()))?;
    serde_json::from_slice(text).map_err(|_| runtime_err(name, "the isolated request is malformed"))
}

/// Answer `request` when it is a binding request, with [`eval_binding`]; `None` when it names
/// another seam, or none. A binding request whose parts are malformed is answered with the
/// binding's own failure.
#[must_use]
pub fn answer_binding(request: &[u8]) -> Option<Vec<u8>> {
    let (header, text) = header_and_text(request)?;
    (header.get("seam").and_then(Value::as_str) == Some(SEAM)).then_some(())?;
    let name = header.get("name").and_then(Value::as_str).unwrap_or("");
    let parts = (
        header.get("program").and_then(Value::as_str),
        header.get("run_start_ns").and_then(Value::as_i64),
        text,
    );
    let outcome = match parts {
        (Some(program), Some(ns), Some(text)) => request_input(name, text).and_then(|input| {
            eval_binding(
                name,
                program,
                &input,
                JqClock::at(Timestamp::from_unix_ns(ns)),
            )
        }),
        _ => Err(runtime_err(name, "the isolated request is malformed")),
    };
    Some(match outcome {
        Ok(value) => with_text(
            &json!({ "value": true }),
            &serde_json::to_vec(&value).unwrap_or_default(),
        ),
        Err(error) => {
            let (code, message) = match error {
                DataflowError::OutputBinding { code, message } => (code, message),
                other => (VAR_RUNTIME, other.to_string()),
            };
            serde_json::to_vec(&json!({ "code": code, "message": message })).unwrap_or_default()
        }
    })
}
