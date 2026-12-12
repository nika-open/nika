// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The adapter a seat ran on (`access_adapter`, on a task terminal) is scrubbed as any other
//! field: the names the four seats' adapters give themselves come through whole beside the
//! short secrets a run may hold, and a secret the record holds is masked.

#![allow(clippy::expect_used, clippy::panic)]

use std::collections::BTreeMap;

use nika_event::{Event, EventKind};
use nika_types::id::EventId;
use nika_types::resource::{KeyValue, Value as FieldValue};
use nika_types::timestamp::Timestamp;
use serde_json::{Value, json};

use super::RedactingSink;
use crate::stamp::EventSink as _;

/// The four seats' adapters, as each named itself on `initialize`.
const NAMES: [&str; 4] = [
    "@agentclientprotocol/codex-acp",
    "@agentclientprotocol/claude-agent-acp",
    "OpenCode",
    "Antigravity ACP Server",
];

/// The `access_adapter` record of a task terminal naming `name`, through the sink of a run
/// whose secrets are `secrets`; the record as it was journaled.
fn journaled(secrets: &[&str], name: &str) -> Value {
    let resolved: BTreeMap<String, Value> = (secrets.iter().enumerate())
        .map(|(i, secret)| (format!("s{i}"), Value::String((*secret).to_owned())))
        .collect();
    let record = json!({"schema": "nika/access-adapter@1", "name": name, "version": "1.13.1"});
    let event = Event::new(
        EventId::new(uuid::Uuid::nil()),
        Timestamp::from_unix_ms(0),
        EventKind::TaskCompleted,
    )
    .with_field(KeyValue::new("task", FieldValue::String("ask".to_owned())))
    .with_field(KeyValue::new(
        "access_adapter",
        FieldValue::String(record.to_string()),
    ));
    let mut inner = crate::VecSink::new();
    RedactingSink::new(&mut inner, &resolved).emit(event);
    let events = inner.into_events();
    let text = (events[0].fields.iter())
        .find(|kv| kv.key == "access_adapter")
        .and_then(|kv| match &kv.value {
            FieldValue::String(text) => Some(text.clone()),
            _ => None,
        })
        .expect("the record rides");
    serde_json::from_str(&text).expect("the record stays JSON")
}

#[test]
fn every_seat_adapters_name_comes_through_whole_beside_short_secrets() {
    // Secrets shorter than the wide scrub's floor that each name holds a piece of.
    let short = ["acp", "code", "Code", "agent", "Server", "1.13"];
    for name in NAMES {
        assert_eq!(
            journaled(&short, name),
            json!({"schema": "nika/access-adapter@1", "name": name, "version": "1.13.1"}),
            "{name}"
        );
    }
}

#[test]
fn a_secret_the_record_holds_is_masked() {
    let journaled = journaled(&["sk-live-0123456789abcdef"], "sk-live-0123456789abcdef");
    assert_eq!(journaled["name"], json!("***"));
    assert_eq!(journaled["schema"], json!("nika/access-adapter@1"));
}
