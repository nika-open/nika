// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A failure's words are written once (#2422). The record holds them whole; the event that
//! settled the job and the settlement in it keep their first words, so a long reason costs the
//! bounded store its own length and no more.
//!
//! A reader gets each copy whole again: an SDK takes a failure from the settlement first (it
//! names the task), then from the event. The stored event keeps the bytes its hash binds.

use std::borrow::Cow;

use nika_service_execution::shortened_message;
use serde_json::{Value, json};

use super::JobRecord;

/// `payloads` as the log keeps them, once `record` holds the diagnosis they carry.
pub(super) fn written_once<'a>(record: &JobRecord, payloads: &'a [Value]) -> Cow<'a, [Value]> {
    let whole = &record.error_message;
    if shortened_message(whole) == *whole {
        return Cow::Borrowed(payloads);
    }
    let mut kept = payloads.to_vec();
    for payload in &mut kept {
        if let Some(message) = payload.get_mut("message") {
            rewrite(message, whole, shortened_message);
        }
        if let Some(settlement) = payload.get_mut("settlement") {
            rewrite_settlement(settlement, whole, shortened_message);
        }
    }
    Cow::Owned(kept)
}

/// The settlement of the event that ended `record`, its error whole again.
pub(super) fn made_whole(settlement: &mut Value, whole: &str) {
    rewrite_settlement(settlement, whole, str::to_owned);
}

impl JobRecord {
    /// What the job says where its terminal event says `said`: the whole diagnosis when the
    /// event keeps its first words, `said` itself when it is another text.
    pub(crate) fn whole<'a>(&'a self, said: &'a str) -> &'a str {
        if is_copy(said, &self.error_message) {
            &self.error_message
        } else {
            said
        }
    }
}

/// A settlement names the failed task beside its text, where the record's text starts with it.
fn rewrite_settlement(settlement: &mut Value, whole: &str, form: fn(&str) -> String) {
    let Some(error) = settlement.get_mut("error") else {
        return;
    };
    let named = (error.get("task").and_then(Value::as_str)).map(|task| format!("task `{task}`: "));
    let whole = named
        .and_then(|named| whole.strip_prefix(&named))
        .unwrap_or(whole);
    if let Some(message) = error.get_mut("message") {
        rewrite(message, whole, form);
    }
}

fn rewrite(message: &mut Value, whole: &str, form: fn(&str) -> String) {
    if message.as_str().is_some_and(|said| is_copy(said, whole)) {
        *message = json!(form(whole));
    }
}

/// Whether `said` is `whole` or its short form. Two copies cut at the public bound differ by
/// their last words only, and have the same short form.
fn is_copy(said: &str, whole: &str) -> bool {
    shortened_message(said) == shortened_message(whole)
}
