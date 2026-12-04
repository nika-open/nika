// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The names a seat's session folder gave (spec 17 §Harness image folder reads): each entry a
//! read skipped (`harness_image_folder`, on an `agent_image_folder_read` frame) and the entry an
//! image was read from (`folder_entry` in `harness_image`, on an `agent_image_observed` frame).
//! Each is a received name, already under the kernel's receive bound of 255 bytes, and is
//! masked by the id rule of a seat's tool call (`tool_calls`): every occurrence of a run secret,
//! as written or JSON-escaped, line feeds between its bytes included, becomes `***`, whatever
//! the secret's length, with no fold and no head rule. So are an image observation's
//! `tool_call_id` and `request_tool_call_id`, the ids it joins its call's row and its image
//! request by (spec 17 §Harness image requests). The record or observation around them is then
//! scrubbed as any other field.
//!
//! A folder read's record the sink cannot read as a JSON object is withheld whole; an image
//! observation it cannot read is scrubbed as before this rule.
//!
//! The id a seat's application answered the opening of a session with (`session_id` in
//! `harness_session`, on an `agent_session_opened` frame · spec 17 §Harness sessions) is received
//! text too, under the same receive bound as a tool call's id: masked by the same rule, then the
//! record scrubbed as its field, and a record that is not a JSON object withheld whole.

use std::borrow::Cow;

use serde_json::Value;

use super::{REDACTED, RedactingSink};

impl RedactingSink<'_> {
    /// `harness_image_folder` with each skipped entry masked by the id rule, then scrubbed as
    /// its field; withheld whole when it is not a JSON object.
    pub(super) fn folder_read<'t>(&self, text: &'t str) -> Cow<'t, str> {
        let Ok(Value::Object(mut record)) = serde_json::from_str::<Value>(text) else {
            return Cow::Owned(REDACTED.to_owned());
        };
        if let Some(Value::Array(skipped)) = record.get_mut("skipped") {
            for skip in skipped {
                if let Some(Value::String(entry)) = skip.get_mut("entry") {
                    self.id_rule(entry);
                }
            }
        }
        self.rewritten(text, &Value::Object(record), "harness_image_folder")
    }

    /// `harness_image` with the entry it was read from, for an image taken from a session
    /// folder, and the ids it joins by (`tool_call_id`, the call that carried it, and
    /// `request_tool_call_id`, the image request it names) masked by the id rule, then scrubbed
    /// as its field: each id is masked as the row's and the request's are (spec 17 §Harness
    /// image requests · the join), so they still match.
    pub(super) fn image_observation<'t>(&self, text: &'t str) -> Cow<'t, str> {
        let Ok(Value::Object(mut observation)) = serde_json::from_str::<Value>(text) else {
            return self.scrub("harness_image", text);
        };
        let mut named = false;
        for key in ["folder_entry", "tool_call_id", "request_tool_call_id"] {
            if let Some(Value::String(name)) = observation.get_mut(key) {
                self.id_rule(name);
                named = true;
            }
        }
        if !named {
            return self.scrub("harness_image", text);
        }
        self.rewritten(text, &Value::Object(observation), "harness_image")
    }

    /// `harness_session` with its `session_id` masked by the id rule, then scrubbed as its field;
    /// withheld whole when it is not a JSON object.
    pub(super) fn session_record<'t>(&self, text: &'t str) -> Cow<'t, str> {
        let Ok(Value::Object(mut record)) = serde_json::from_str::<Value>(text) else {
            return Cow::Owned(REDACTED.to_owned());
        };
        if let Some(Value::String(id)) = record.get_mut("session_id") {
            self.id_rule(id);
        }
        self.rewritten(text, &Value::Object(record), "harness_session")
    }

    /// A received name masked as a tool call's id is.
    fn id_rule(&self, name: &mut String) {
        let masked = self.scrub("tool_call_id", name).into_owned();
        *name = masked;
    }

    /// `value` written back and scrubbed as the field `key`, borrowed when that is `text`.
    fn rewritten<'t>(&self, text: &'t str, value: &Value, key: &str) -> Cow<'t, str> {
        let rewritten = value.to_string();
        let scrubbed = self.scrub(key, &rewritten).into_owned();
        if scrubbed == text {
            Cow::Borrowed(text)
        } else {
            Cow::Owned(scrubbed)
        }
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
mod tests {
    use std::collections::BTreeMap;

    use nika_event::{Event, EventKind};
    use nika_types::id::EventId;
    use nika_types::resource::{KeyValue, Value as FieldValue};
    use nika_types::timestamp::Timestamp;
    use serde_json::{Value, json};

    use crate::stamp::EventSink as _;

    use super::RedactingSink;

    /// `field` of `kind`, holding `value`, through the sink of a run whose one secret is
    /// `secret`; the field as it was journaled.
    fn journaled(secret: &str, kind: EventKind, field: &str, value: &Value) -> Value {
        let resolved = BTreeMap::from([("tok".to_owned(), Value::String(secret.to_owned()))]);
        let event = Event::new(
            EventId::new(uuid::Uuid::nil()),
            Timestamp::from_unix_ms(0),
            kind,
        )
        .with_field(KeyValue::new("task", FieldValue::String("draw".to_owned())))
        .with_field(KeyValue::new(field, FieldValue::String(value.to_string())));
        let mut inner = crate::VecSink::new();
        RedactingSink::new(&mut inner, &resolved).emit(event);
        let events = inner.into_events();
        let text = (events[0].fields.iter())
            .find(|kv| kv.key == field)
            .and_then(|kv| match &kv.value {
                FieldValue::String(text) => Some(text.clone()),
                _ => None,
            })
            .expect("the field rides");
        serde_json::from_str(&text).unwrap_or(Value::String(text))
    }

    /// Spec 17 §Harness image folder reads · a skipped entry and an image's folder entry are
    /// masked by the id rule: a secret of three bytes is masked in them, never in the seat's
    /// name or the schema the record names.
    #[test]
    fn folder_entries_are_masked_by_the_id_rule() {
        let record = json!({"schema": "nika/harness-image-folder@1", "seat": "antigravity",
            "state": "read", "listed": 2, "new_entries": 2, "stale": 0, "images": 0,
            "not_examined": 0, "skipped_more": 0,
            "skipped": [{"entry": "ant.txt", "reason": "not_an_image"},
                        {"entry": "plan.md", "reason": "not_an_image"}]});
        let masked = journaled(
            "ant",
            EventKind::AgentImageFolderRead,
            "harness_image_folder",
            &record,
        );
        let mut expected = record.clone();
        expected["skipped"][0]["entry"] = json!("***.txt");
        assert_eq!(
            masked, expected,
            "only the entry holding the secret changed"
        );

        let observation = json!({"schema": "nika/harness-image-observation@1",
            "source": "seat_session_folder", "seat": "antigravity", "folder_entry": "ant.jpg",
            "tool_call_id": null, "mime_type": "image/jpeg"});
        let masked = journaled(
            "ant",
            EventKind::AgentImageObserved,
            "harness_image",
            &observation,
        );
        assert_eq!(masked["folder_entry"], "***.jpg");
        assert_eq!(masked["seat"], "antigravity");

        let clean = journaled(
            "zzz",
            EventKind::AgentImageFolderRead,
            "harness_image_folder",
            &record,
        );
        assert_eq!(
            clean, record,
            "a record that holds no secret is journaled as written"
        );
    }

    /// Spec 17 §Harness sessions · a session's id is masked by the id rule, a secret of three
    /// bytes included (shorter than any other field's scrub reaches); the schema is never
    /// rewritten, a record that holds no secret is journaled as written, and one the sink cannot
    /// read as an object is withheld whole.
    #[test]
    fn a_session_id_is_masked_by_the_id_rule() {
        let session = |id: &str| json!({"schema": "nika/harness-session@1", "session_id": id});
        let kind = EventKind::AgentSessionOpened;
        let masked = journaled("ant", kind, "harness_session", &session("s-ant-1"));
        assert_eq!(masked, session("s-***-1"), "only the id changed");
        let clean = journaled("zzz", kind, "harness_session", &session("s-ant-1"));
        assert_eq!(clean, session("s-ant-1"));
        let unreadable = journaled("ant", kind, "harness_session", &json!("s-ant-1"));
        assert_eq!(unreadable, Value::String(super::REDACTED.to_owned()));
    }

    /// A record the sink cannot read as an object is withheld whole.
    #[test]
    fn an_unreadable_folder_record_is_withheld() {
        let journaled = journaled(
            "ant",
            EventKind::AgentImageFolderRead,
            "harness_image_folder",
            &json!(["ant.txt"]),
        );
        assert_eq!(journaled, Value::String(super::REDACTED.to_owned()));
    }
}
