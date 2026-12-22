// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The DYNAMIC scrub half of the secrets seam — it implements the run's
//! `EventSink` (the stamp seam this member re-exports · ADR-127) and is
//! the custody's home; the resolution half descended to `nika-secret`
//! 2026-08-06.

use std::borrow::Cow;
use std::collections::BTreeMap;

use nika_event::settlement::{
    ERROR_DETAILS_FIELD, OUTPUTS_BYTES_FIELD, OUTPUTS_FIELD, OUTPUTS_KEPT, OUTPUTS_WITHHELD_FIELD,
};
use nika_event::{Event, EventKind};
use nika_types::resource::Value as FieldValue;
use serde_json::Value;

pub use nika_secret::{REDACTED, resolve_secrets};

use crate::resume_fields::fields::{CARRIED, IDENTITY, PAYLOAD};
use crate::stamp::EventSink;

#[cfg(test)]
mod access_adapter_tests;
mod cut;
mod encoded;
#[cfg(test)]
mod encoded_tests;
mod folder_entries;
mod hits;
mod image_requests;
#[cfg(test)]
mod line_feed_tests;
mod notices;
mod received;
mod tails;
mod tool_calls;

/// Below this length a needle scrubs ONLY the payload fields: a
/// handful of characters rides inside hashes · ids · ordinary words
/// and a frame-wide scrub would mangle the journal.
const WIDE_SCRUB_MIN: usize = 8;

/// The dynamic-flow backstop (S1). The static IFC sanctions every
/// DECLARED secret flow; it cannot see a value that reaches a task's
/// output through a side channel (an `exec` catting a file-sourced
/// secret · an mcp tool echoing its input), and the terminal frame's
/// `outcome`/`output` payloads would carry that value into the journal
/// in plaintext. The runtime knows the resolved map, so the run's ONE
/// sink seam is wrapped and every event's string fields are scrubbed
/// (needles under `WIDE_SCRUB_MIN` · the [`PAYLOAD`] fields only)
/// before any lane (journal · `--json` · the live fold) sees them.
///
/// The same seat cuts the received text a failure keeps (NIK-402 · the
/// `received` module) to its first 64 KiB, on every run and only AFTER
/// the scrub: a cut that split a secret first would leave a prefix the
/// scrub no longer matches. It masks a seat's notices and makes their
/// lines on every run too (the `notices` module): the exact secrets,
/// through the split, the bounds and the fold a notice's text goes through.
/// A seat's tool-call rows are masked and their titles cut the same way, on
/// every run (the `tool_calls` module), and a seat's session-folder entries
/// by the id rule (the `folder_entries` module). A seat's image requests are
/// masked, never folded nor cut, and their ids by the id rule, on every run
/// (the `image_requests` module).
pub struct RedactingSink<'a> {
    /// The lane this scrub rides (the run verb's whole tee in production).
    inner: &'a mut dyn EventSink,
    /// The needles (raw · json-escaped, each also without its line feeds,
    /// and from [`WIDE_SCRUB_MIN`] bytes percent-encoded, in any letter case
    /// and in base64), deduped — empty on the common no-secrets run, where
    /// emit scrubs nothing. The escaped form catches the value INSIDE a
    /// payload that carries serialized JSON text (the `outcome`/`output`
    /// fields), where it appears escaped.
    needles: hits::Needles,
    /// Each secret, as written and JSON-escaped, as the fold of a notice's
    /// line makes it, never empty, each once (`notices::forms_of`).
    forms: Vec<String>,
    /// The values recorded so far that begin with the end of a secret (`tails`).
    tails: Vec<tails::Tail>,
}

impl<'a> RedactingSink<'a> {
    /// Wrap the run's sink with the scrub set derived from the RESOLVED
    /// secrets map (the same map the run's [`Scope`](crate::expr::Scope)
    /// binds).
    pub fn new(inner: &'a mut dyn EventSink, resolved: &BTreeMap<String, Value>) -> Self {
        let needles = needles_of(resolved);
        let forms = notices::forms_of(&needles.list);
        Self {
            inner,
            needles,
            forms,
            tails: Vec::new(),
        }
    }

    /// `text` with every needle's hits masked, as written or JSON-escaped, also across line
    /// feeds, their union once (the `hits` module's rule). Borrowed when nothing matched (the
    /// common field), owned only on a hit. A needle shorter than [`WIDE_SCRUB_MIN`] bites only
    /// when `key` is a [`PAYLOAD`] member — the over-redaction bound (P0-19) — and so
    /// does a needle whose text without line feeds is shorter. A field of [`IDENTITY`] is
    /// compared by its exact text: only the secret as written is masked there.
    fn scrub<'t>(&self, key: &str, text: &'t str) -> Cow<'t, str> {
        // `carried_records` holds no record a secret is found in: what is left names tasks.
        if IDENTITY.contains(&key) || key == CARRIED {
            return hits::mask_written(text, &self.needles, WIDE_SCRUB_MIN);
        }
        let shortest = if PAYLOAD.contains(&key) {
            0
        } else {
            WIDE_SCRUB_MIN
        };
        hits::mask(text, &self.needles, shortest)
    }

    /// Item tables contain both content and protocol vocabulary. Scrub
    /// identities and messages as values so a short needle cannot rewrite
    /// indexes, statuses, keys or the JSON grammar that closes a page set.
    /// `child` and `child_attempts` stay as written: they hold trace ids the
    /// runner issues (a journal's file name, never a rendered value), and the
    /// trace reader resolves each as a file in the trace directory, so a
    /// short needle that happens to occur inside one must not rewrite it.
    fn scrub_items<'t>(&self, text: &'t str) -> Cow<'t, str> {
        self.scrub_rows("items", text, &["item", "message"])
    }

    /// The rows of the recoveries a pause left waiting hold hashes the next
    /// leg compares, counts and engine codes beside each error's message:
    /// only the message is scrubbed as a value, so a short needle cannot
    /// rewrite a hash.
    fn scrub_parked<'t>(&self, text: &'t str) -> Cow<'t, str> {
        self.scrub_rows(crate::resume_fields::fields::PARKED, text, &["message"])
    }

    /// The error a recovered task's failed frame names: its code and its
    /// message are scrubbed as values, as a `task_completed`'s whole outcome
    /// is (a code may come from a tool's own error, not only the engine's),
    /// and its flag is kept. Anything but one such object is withheld whole.
    fn scrub_recovered_from<'t>(&self, text: &'t str) -> Cow<'t, str> {
        let rows = format!("[{text}]");
        let field = crate::resume_fields::fields::RECOVERED_FROM;
        match self.scrub_rows(field, &rows, &["code", "message"]) {
            Cow::Borrowed(_) => Cow::Borrowed(text),
            Cow::Owned(scrubbed) => Cow::Owned(
                (scrubbed
                    .strip_prefix('[')
                    .and_then(|row| row.strip_suffix(']')))
                .map_or_else(|| REDACTED.to_owned(), str::to_owned),
            ),
        }
    }

    /// A settlement's error details (#2387): one JSON object whose strings are scrubbed as values,
    /// at any depth, so a short needle cannot rewrite a status, a key or the grammar a reader
    /// parses. Anything but an object, and one whose keys hold a secret, is withheld whole.
    fn scrub_details<'t>(&self, text: &'t str) -> Cow<'t, str> {
        let Ok(mut details @ Value::Object(_)) = serde_json::from_str::<Value>(text) else {
            return Cow::Owned(REDACTED.to_owned());
        };
        if !holds(&details, &self.needles) {
            return Cow::Borrowed(text);
        }
        if keyed(&details, &self.needles) {
            return Cow::Owned(REDACTED.to_owned());
        }
        scrub_value(&mut details, &self.needles, hits::mask);
        Cow::Owned(details.to_string())
    }

    /// The rows of the JSON array `text`, field `field`, with the string
    /// `values` of each row scrubbed as values of that field and nothing
    /// else rewritten. Anything but an array of objects whose `values` are
    /// strings is withheld whole.
    fn scrub_rows<'t>(&self, field: &str, text: &'t str, values: &[&str]) -> Cow<'t, str> {
        let Ok(mut rows) = serde_json::from_str::<Vec<Value>>(text) else {
            return Cow::Owned(REDACTED.to_owned());
        };
        let mut changed = false;
        for row in &mut rows {
            let Some(row) = row.as_object_mut() else {
                return Cow::Owned(REDACTED.to_owned());
            };
            for key in values {
                match row.get_mut(*key) {
                    Some(Value::String(value)) => {
                        if let Cow::Owned(scrubbed) = self.scrub(field, value) {
                            *value = scrubbed;
                            changed = true;
                        }
                    }
                    Some(_) => return Cow::Owned(REDACTED.to_owned()),
                    None => {}
                }
            }
        }
        if changed {
            serde_json::to_string(&rows)
                .map_or_else(|_| Cow::Owned(REDACTED.to_owned()), Cow::Owned)
        } else {
            Cow::Borrowed(text)
        }
    }

    /// Whether a terminal frame's outputs map may be published as it is:
    /// it is a JSON object, and no key and no string at any depth holds a
    /// hit of a needle. Examined as JSON, never by replacing text inside
    /// it: anything else withholds the whole map. A hit is judged, not a
    /// change: a value made of the marker's own characters masks to itself.
    fn outputs_unchanged(&self, text: &str) -> bool {
        let Ok(map @ Value::Object(_)) = serde_json::from_str::<Value>(text) else {
            return false;
        };
        !holds(&map, &self.needles)
    }
}

/// Whether a key or a string of `value`, at any depth, holds a hit of a
/// needle (the `hits` module's rule).
fn holds(value: &Value, needles: &hits::Needles) -> bool {
    let hit = |text: &str| matches!(hits::mask(text, needles, 0), Cow::Owned(_));
    match value {
        Value::String(text) => hit(text),
        Value::Object(map) => map.iter().any(|(key, v)| hit(key) || holds(v, needles)),
        Value::Array(items) => items.iter().any(|v| holds(v, needles)),
        _ => false,
    }
}

/// Whether a key of `value`, at any depth, holds a hit of a needle of at least
/// [`WIDE_SCRUB_MIN`] bytes: a shorter one rides inside the engine's own key names.
fn keyed(value: &Value, needles: &hits::Needles) -> bool {
    let hit = |key: &str| matches!(hits::mask(key, needles, WIDE_SCRUB_MIN), Cow::Owned(_));
    match value {
        Value::Object(map) => map.iter().any(|(key, v)| hit(key) || keyed(v, needles)),
        Value::Array(items) => items.iter().any(|v| keyed(v, needles)),
        _ => false,
    }
}

/// The companion field a run's terminal frame records its resolved
/// `outputs:` map in: the compact JSON object when it fits [`OUTPUTS_KEPT`]
/// bytes; past it, its exact size and no payload; withheld when it cannot
/// be encoded or its size is not an `i64`. Exactly one field. The JSON is
/// written into a buffer kept only up to the cap; past it the bytes are
/// counted and dropped.
#[must_use]
pub fn output_fields(outputs: &BTreeMap<String, Value>) -> Vec<(&'static str, FieldValue)> {
    let withheld = (OUTPUTS_WITHHELD_FIELD, FieldValue::Bool(true));
    let mut capped = Capped::default();
    let field = match serde_json::to_writer(&mut capped, outputs) {
        Err(_) => withheld,
        Ok(()) if capped.total <= OUTPUTS_KEPT => match String::from_utf8(capped.kept) {
            Ok(json) => (OUTPUTS_FIELD, FieldValue::String(json)),
            Err(_) => withheld,
        },
        Ok(()) => match i64::try_from(capped.total) {
            Ok(bytes) => (OUTPUTS_BYTES_FIELD, FieldValue::Int(bytes)),
            Err(_) => withheld,
        },
    };
    vec![field]
}

/// A writer that keeps bytes up to [`OUTPUTS_KEPT`] and counts every byte.
#[derive(Default)]
struct Capped {
    kept: Vec<u8>,
    total: usize,
}

impl std::io::Write for Capped {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.total = (self.total.checked_add(buf.len()))
            .ok_or_else(|| std::io::Error::other("the outputs size overflows"))?;
        if self.total <= OUTPUTS_KEPT {
            self.kept.extend_from_slice(buf);
        } else if !self.kept.is_empty() {
            self.kept = Vec::new();
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Scrub the run's resolved `outputs:` map with the same needles the
/// sink uses.
///
/// [`RedactingSink`] wraps the EVENT lane, and the outputs map is not an
/// event: it rides `RunOutcome` straight to `--output json`, where the
/// CLI serializes it verbatim. So the identical bytes were redacted in
/// `.nika/traces` and printed in the clear on stdout, in the same run
/// (2026-08-02 · found by an adversarial pass over the day's work).
///
/// The static IFC refuses a DECLARED egress (`outputs: ${{ secrets.x }}`
/// is `NIKA-SEC-007`, and a red file never runs). This closes the side
/// channel the runtime's own doc names as the reason this backstop
/// exists: an `exec` catting a file-sourced secret, an mcp tool echoing
/// its input — a value that never mentions `secrets.` and so is
/// invisible to the checker.
///
/// Every output is a value payload by nature, so the short-needle bound
/// does not apply here: a six-byte token in a returned value is exactly
/// the leak, not a false positive.
pub fn scrub_outputs(outputs: &mut BTreeMap<String, Value>, resolved: &BTreeMap<String, Value>) {
    let needles = needles_of(resolved);
    if needles.list.is_empty() {
        return;
    }
    for value in outputs.values_mut() {
        scrub_value(value, &needles, hits::mask);
    }
}

/// The run's resolved secrets as a tool call carries them: the masker's own needles, each value
/// raw and JSON-escaped, so a transport judges a rendered request by the forms this sink masks,
/// and each form knows the length of the secret it spells.
#[must_use]
pub fn call_secrets(resolved: &BTreeMap<String, Value>) -> nika_kernel::http::RequestSecrets {
    nika_kernel::http::RequestSecrets::from_secrets(
        (needles_of(resolved).list.into_iter()).map(|needle| needle.raw),
    )
}

/// One text with its secrets masked: [`hits::mask`], or [`cut::mask`] for a text that can have been
/// cut.
type Mask = for<'t> fn(&'t str, &hits::Needles, usize) -> Cow<'t, str>;

/// Rewrite every needle inside a JSON value, at any depth, by the sink's
/// one rule (the `hits` module) · a secret nested in a returned object or
/// array leaks exactly as loudly as one at the top.
fn scrub_value(value: &mut Value, needles: &hits::Needles, mask: Mask) {
    match value {
        Value::String(s) => {
            if let Cow::Owned(masked) = mask(s, needles, 0) {
                *s = masked;
            }
        }
        Value::Array(items) => {
            for item in items {
                scrub_value(item, needles, mask);
            }
        }
        Value::Object(map) => {
            for v in map.values_mut() {
                scrub_value(v, needles, mask);
            }
        }
        _ => {}
    }
}

impl EventSink for RedactingSink<'_> {
    fn emit(&mut self, mut event: Event) {
        if !self.needles.list.is_empty() {
            // First: it reads the turn's whole text before any of it is masked.
            self.frame_tail(&mut event);
            let terminal = matches!(
                event.kind,
                EventKind::WorkflowCompleted | EventKind::WorkflowFailed
            );
            for kv in &mut event.fields {
                // The terminal's outputs map is published unchanged or
                // withheld whole, never rewritten inside its JSON.
                if terminal && kv.key == OUTPUTS_FIELD {
                    let kept = |t: &str| self.outputs_unchanged(t) && !self.holds_tail(t);
                    if !matches!(&kv.value, FieldValue::String(t) if kept(t)) {
                        OUTPUTS_WITHHELD_FIELD.clone_into(&mut kv.key);
                        kv.value = FieldValue::Bool(true);
                    }
                    continue;
                }
                // Only a String field can carry a value (the enum's other
                // arms are numbers/bools) — and the marker swaps whole
                // bytes, never the field's shape.
                if let FieldValue::String(text) = &mut kv.value {
                    let scrubbed = match kv.key.as_str() {
                        "items" => self.scrub_items(text),
                        ERROR_DETAILS_FIELD => self.scrub_details(text),
                        crate::resume_fields::fields::PARKED => self.scrub_parked(text),
                        crate::resume_fields::fields::RECOVERED_FROM => {
                            self.scrub_recovered_from(text)
                        }
                        // A session folder's entries are masked by the id rule first.
                        "harness_image_folder" => self.folder_read(text),
                        "harness_image" => self.image_observation(text),
                        // So is a session's id (spec 17 §Harness sessions).
                        "harness_session" => self.session_record(text),
                        // The label of a seat's ask is cut before it comes here.
                        "gate" => cut::mask(text, &self.needles, WIDE_SCRUB_MIN),
                        // Not scrubbed here: a mask before every hit is found
                        // hides a longer secret (one that holds this one, or that
                        // the fold rebuilds). Masked with its lines below.
                        "seat_notices" | "harness_tool_call" | "harness_image_request" => continue,
                        key => self.scrub(key, text),
                    };
                    if let Cow::Owned(scrubbed) = scrubbed {
                        *text = scrubbed;
                    }
                }
            }
        }
        // After the scrub, on every run (NIK-402): a received text is cut
        // only once each secret in it is masked whole.
        // A seat's notices are folded, masked and cut into their lines here.
        for kv in &mut event.fields {
            let bounded = match (kv.key.as_str(), &kv.value) {
                ("outcome", FieldValue::String(text)) => received::bounded_outcome(text),
                ("seat_transcript", FieldValue::String(text)) => received::bounded_text(text),
                ("seat_notices", FieldValue::String(text)) => self.seat_notices(text),
                ("harness_tool_call", FieldValue::String(text)) => self.tool_call(text),
                ("harness_image_request", FieldValue::String(text)) => self.image_request(text),
                _ => None,
            };
            if let (Some(bounded), FieldValue::String(text)) = (bounded, &mut kv.value) {
                *text = bounded;
            }
        }
        self.inner.emit(event);
    }
}

/// The needles (raw · json-escaped) of the resolved secrets map, each
/// value once (two secrets may share one), the LONGEST first. PROVENANCE, not
/// length (P0-19): every resolved value is a needle, down to one byte; only
/// the EMPTY string is refused (replacing it would detonate every field). One
/// secret can hold another (`abc` inside `abcdef`) or overlap it: every hit
/// is found before any is masked and their union is masked once (`hits`), so
/// no tail of either survives (never `***def`). The longest goes first, equal
/// lengths in the value order, an order the notices' forms keep.
fn needles_of(resolved: &BTreeMap<String, Value>) -> hits::Needles {
    let mut raws: Vec<String> = resolved
        .values()
        .filter_map(|v| match v {
            Value::String(s) if !s.is_empty() => Some(s.clone()),
            _ => None,
        })
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect();
    // A stable sort: the set's value order breaks a tie.
    raws.sort_by_key(|raw| std::cmp::Reverse(raw.len()));
    let list = (raws.into_iter())
        .map(|raw| {
            let escaped = json_escaped(&raw);
            hits::Needle::new(raw, escaped)
        })
        .collect();
    hits::Needles::new(list)
}

/// The run's secrets, for a caller that must know whether a text may be recorded to be served
/// again: a resume never serves a value the journal holds masked.
#[derive(Default)]
pub struct HeldSecrets(hits::Needles);

impl HeldSecrets {
    /// The secrets of the resolved map.
    #[must_use]
    pub fn new(resolved: &BTreeMap<String, Value>) -> Self {
        Self(needles_of(resolved))
    }

    /// Whether `text` holds one of them, whatever its length: exactly where [`RedactingSink`]
    /// masks a payload, since the same search answers both.
    #[must_use]
    pub fn found_in(&self, text: &str) -> bool {
        !hits::find(text, &self.0, 0).is_empty()
    }

    /// Mask every one of them in `value`, an error's detail, at any depth: each of its texts as
    /// [`Self::mask_message`] masks a message.
    pub fn scrub(&self, value: &mut Value) {
        scrub_value(value, &self.0, cut::mask);
    }
}

/// The value as it appears INSIDE a serialized JSON text (the shape the
/// `outcome`/`output` payload fields carry): its JSON string literal
/// minus the quotes, as `serde_json` escapes it (another writer's
/// escapes, such as `\u00e9` or an escaped `/`, are other strings).
/// Serializing a String is infallible in practice — a failure degrades to
/// the raw form (the scrub stays total, never panics).
fn json_escaped(raw: &str) -> String {
    match serde_json::to_string(raw) {
        Ok(quoted) => quoted
            .strip_prefix('"')
            .and_then(|q| q.strip_suffix('"'))
            .unwrap_or(&quoted)
            .to_owned(),
        Err(_) => raw.to_owned(),
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
mod tests {
    use super::*;
    use nika_schema::{SecretRef, SecretSource, Spanned};
    use nika_secret::{
        NoSecrets, SecretResolveError, WorkflowSecretResolver, source_is_runtime_resolvable,
    };
    use proptest::prelude::*;

    /// A scripted resolver mapping `name → value` (the composer's role,
    /// without touching env/files).
    struct MapResolver(BTreeMap<String, String>);

    impl WorkflowSecretResolver for MapResolver {
        fn resolve(
            &self,
            name: &str,
            _reference: &SecretRef,
        ) -> Result<String, SecretResolveError> {
            self.0.get(name).cloned().ok_or_else(|| SecretResolveError {
                name: name.to_owned(),
                reason: "absent".to_owned(),
            })
        }
    }

    fn declared(
        name: &str,
        source: SecretSource,
        key: &str,
    ) -> Vec<(Spanned<String>, Spanned<SecretRef>)> {
        vec![(
            Spanned::new(name.to_owned(), nika_schema::Span::default()),
            Spanned::new(SecretRef::new(source, key), nika_schema::Span::default()),
        )]
    }

    #[test]
    fn resolves_each_declared_secret_into_the_namespace() {
        let resolver = MapResolver(BTreeMap::from([(
            "api_key".to_owned(),
            "sk-123".to_owned(),
        )]));
        let map = resolve_secrets(&resolver, &declared("api_key", SecretSource::Env, "MY_KEY"));
        assert_eq!(
            map.get("api_key"),
            Some(&Value::String("sk-123".to_owned()))
        );
    }

    #[test]
    fn unresolved_reference_is_omitted_fail_closed() {
        // A miss leaves the secret UNBOUND (omitted) so the reference site
        // raises NIKA-1702 — never a silent "null", never a panic.
        let resolver = MapResolver(BTreeMap::new());
        let map = resolve_secrets(
            &resolver,
            &declared("api_key", SecretSource::Env, "MISSING"),
        );
        assert!(
            map.is_empty(),
            "an unresolved secret is omitted, not 'null'"
        );
    }

    #[test]
    fn no_secrets_resolver_always_fails_closed() {
        let err = NoSecrets
            .resolve("k", &SecretRef::new(SecretSource::Env, "K"))
            .expect_err("no resolver → closed");
        assert_eq!(err.name, "k");
        // The whole namespace is empty under NoSecrets (prior behavior).
        assert!(resolve_secrets(&NoSecrets, &declared("k", SecretSource::Env, "K")).is_empty());
    }

    #[test]
    fn empty_declaration_resolves_to_empty_map() {
        let map = resolve_secrets(&NoSecrets, &[]);
        assert!(map.is_empty());
    }

    #[test]
    fn source_resolvability_matches_the_wired_set() {
        assert!(source_is_runtime_resolvable(SecretSource::Env));
        assert!(source_is_runtime_resolvable(SecretSource::File));
        assert!(!source_is_runtime_resolvable(SecretSource::Vault));
    }

    // ───────────────── S1 · the redaction seam ─────────────────

    use nika_event::{Event, EventKind};
    use nika_types::id::EventId;
    use nika_types::resource::KeyValue;
    use nika_types::timestamp::Timestamp;

    /// One terminal-shaped event whose `outcome` field carries `payload`
    /// verbatim — the frame the journal-mirror test pins semantically.
    fn outcome_event(payload: &str) -> Event {
        Event::new(
            EventId::new(uuid::Uuid::nil()),
            Timestamp::from_unix_ms(0),
            EventKind::TaskCompleted,
        )
        .with_field(KeyValue::new(
            "outcome",
            FieldValue::String(payload.to_owned()),
        ))
        .with_field(KeyValue::new("tokens", FieldValue::Int(7)))
    }

    /// One failure-shaped event whose `detail` field carries `payload`
    /// verbatim — the settle.rs `error.code · error.message` frame,
    /// where the message embeds up to 1024 bytes of raw process stderr
    /// (the audit's 6-byte OTP leak).
    fn detail_event(payload: &str) -> Event {
        Event::new(
            EventId::new(uuid::Uuid::nil()),
            Timestamp::from_unix_ms(0),
            EventKind::TaskFailed,
        )
        .with_field(KeyValue::new(
            "detail",
            FieldValue::String(payload.to_owned()),
        ))
    }

    fn field_text<'e>(event: &'e Event, key: &str) -> &'e str {
        event
            .fields
            .iter()
            .find(|kv| kv.key == key)
            .and_then(|kv| match &kv.value {
                FieldValue::String(s) => Some(s.as_str()),
                _ => None,
            })
            .unwrap_or_else(|| panic!("the {key} field rides"))
    }

    fn resolved(secret: &str) -> BTreeMap<String, Value> {
        BTreeMap::from([("tok".to_owned(), Value::String(secret.to_owned()))])
    }

    fn item_event(kind: EventKind, items: &str) -> Event {
        Event::new(
            EventId::new(uuid::Uuid::nil()),
            Timestamp::from_unix_ms(0),
            kind,
        )
        .with_field(KeyValue::new("items", FieldValue::String(items.to_owned())))
        .with_field(KeyValue::new("page", FieldValue::Int(0)))
    }

    #[test]
    fn item_content_is_masked_without_rewriting_page_vocabulary() {
        for kind in [EventKind::TaskCompleted, EventKind::TaskItems] {
            for secret in [
                "827351",
                "0",
                "ok",
                "\"\n",
                "long-secret-value",
                "NIKA-TEST-001",
            ] {
                let items = serde_json::json!([{
                    "index": 0, "item": secret, "status": "ok",
                    "code": "NIKA-TEST-001", "message": secret
                }])
                .to_string();
                let events = scrubbed(secret, item_event(kind, &items));
                let rows: Value = serde_json::from_str(field_text(&events[0], "items"))
                    .expect("the table stays JSON");
                assert_eq!(rows[0]["index"], 0);
                assert_eq!(rows[0]["status"], "ok");
                assert_eq!(rows[0]["code"], "NIKA-TEST-001");
                assert!(rows[0]["item"] == REDACTED, "item content was not masked");
                assert!(
                    rows[0]["message"] == REDACTED,
                    "item message was not masked"
                );
                assert_eq!(events[0].kind, kind);
                assert_eq!(events[0].fields[1].value, FieldValue::Int(0));
            }
        }
    }

    /// An item row's `child` and `child_attempts` are trace ids the runner issues, read back as
    /// file names in the trace directory: a short secret that also occurs inside one leaves the
    /// id as written, while the row's `item` and `message` are masked.
    #[test]
    fn a_child_trace_id_stays_while_the_item_and_message_are_masked() {
        let secret = "cbf5";
        let child = "2026-11-26T06-27-34Z-cbf5.ndjson";
        let attempt = "2026-11-26T06-27-30Z-cbf5.ndjson";
        let items = serde_json::json!([{
            "index": 0, "item": secret, "status": "failed", "code": "NIKA-TEST-001",
            "message": format!("{secret} refused"), "child": child, "child_attempts": [attempt]
        }])
        .to_string();
        for kind in [EventKind::TaskCompleted, EventKind::TaskItems] {
            let events = scrubbed(secret, item_event(kind, &items));
            let rows: Value = serde_json::from_str(field_text(&events[0], "items"))
                .expect("the table stays JSON");
            assert!(
                rows[0]["child"] == child,
                "the child trace id was rewritten"
            );
            assert!(
                rows[0]["child_attempts"] == serde_json::json!([attempt]),
                "an attempt's trace id was rewritten"
            );
            assert!(rows[0]["item"] == REDACTED, "item content was not masked");
            assert!(
                rows[0]["message"] == format!("{REDACTED} refused"),
                "item message was not masked"
            );
        }
    }

    #[test]
    fn item_scrub_preserves_untouched_bytes_and_refuses_malformed_content() {
        let untouched = "[ {\"status\":\"ok\", \"item\":\"safe\", \"index\":0} ]";
        let events = scrubbed("827351", item_event(EventKind::TaskItems, untouched));
        assert_eq!(field_text(&events[0], "items"), untouched);
        for malformed in ["827351", "[827351]", "[{\"item\":827351}]"] {
            let events = scrubbed("827351", item_event(EventKind::TaskItems, malformed));
            assert!(
                field_text(&events[0], "items") == REDACTED,
                "malformed item content was not masked"
            );
        }
    }

    #[test]
    fn short_secrets_are_masked_in_parked_rows_and_their_hashes_kept() {
        let secret = "827351";
        let hash = format!("{secret}{}", "a".repeat(58));
        let rows = serde_json::json!([{
            "task": "risky",
            "code": "NIKA-EXEC-001",
            "message": format!("exit 1: {secret}"),
            "transient": false,
            "attempts": 1,
            "def_hash": hash,
            "input_hash": hash,
        }])
        .to_string();
        let event = Event::new(
            EventId::new(uuid::Uuid::nil()),
            Timestamp::from_unix_ms(0),
            EventKind::WorkflowPaused,
        )
        .with_field(KeyValue::new(
            crate::resume_fields::fields::PARKED,
            FieldValue::String(rows),
        ));
        let events = scrubbed(secret, event);
        let kept: Value = serde_json::from_str(field_text(&events[0], "parked")).expect("JSON");
        assert_eq!(kept[0]["message"], "exit 1: ***");
        assert_eq!(
            kept[0]["def_hash"],
            hash.as_str(),
            "a hash is never rewritten"
        );
        assert_eq!(kept[0]["input_hash"], hash.as_str());
    }

    #[test]
    fn short_and_long_secrets_are_masked_in_a_failed_recovery_error() {
        for (label, secret) in [
            ("short", "827351"),
            ("long", "a-long-resolved-secret-value"),
        ] {
            let error = serde_json::json!({
                "code": "NIKA-EXEC-001",
                "message": format!("exit 1: {secret}"),
                "transient": false,
            })
            .to_string();
            let hash = format!("{secret}{}", "a".repeat(40));
            let event = Event::new(
                EventId::new(uuid::Uuid::nil()),
                Timestamp::from_unix_ms(0),
                EventKind::TaskFailed,
            )
            .with_field(KeyValue::new(
                crate::resume_fields::fields::RECOVERED_FROM,
                FieldValue::String(error),
            ))
            .with_field(KeyValue::new(
                crate::resume_fields::fields::DEF_HASH_CORE,
                FieldValue::String(hash.clone()),
            ));
            let events = scrubbed(secret, event);
            let field = crate::resume_fields::fields::RECOVERED_FROM;
            let kept: Value = serde_json::from_str(field_text(&events[0], field)).expect("JSON");
            assert_eq!(kept["message"], "exit 1: ***", "a {label} secret");
            assert_eq!(
                kept["code"], "NIKA-EXEC-001",
                "a code the secret is not in stays"
            );
            assert_eq!(kept["transient"], false);
            let core = field_text(&events[0], crate::resume_fields::fields::DEF_HASH_CORE);
            if secret.len() < WIDE_SCRUB_MIN {
                assert_eq!(core, hash, "a {label} needle never rewrites a hash");
            }
        }
    }

    #[test]
    fn a_secret_inside_a_recovered_from_code_is_masked() {
        let error = serde_json::json!({"code": "TOOL-827351", "message": "m", "transient": true});
        let event = Event::new(
            EventId::new(uuid::Uuid::nil()),
            Timestamp::from_unix_ms(0),
            EventKind::TaskFailed,
        )
        .with_field(KeyValue::new(
            crate::resume_fields::fields::RECOVERED_FROM,
            FieldValue::String(error.to_string()),
        ));
        let events = scrubbed("827351", event);
        let field = crate::resume_fields::fields::RECOVERED_FROM;
        let kept: Value = serde_json::from_str(field_text(&events[0], field)).expect("JSON");
        assert_eq!(kept["code"], "TOOL-***");
        assert_eq!(kept["transient"], true);
    }

    #[test]
    fn a_recovered_from_that_is_not_one_error_object_is_withheld_whole() {
        let event = Event::new(
            EventId::new(uuid::Uuid::nil()),
            Timestamp::from_unix_ms(0),
            EventKind::TaskFailed,
        )
        .with_field(KeyValue::new(
            crate::resume_fields::fields::RECOVERED_FROM,
            FieldValue::String(r#"{"code":"X","message":["827351"]}"#.to_owned()),
        ));
        let events = scrubbed("827351", event);
        let field = crate::resume_fields::fields::RECOVERED_FROM;
        assert_eq!(field_text(&events[0], field), REDACTED);
    }

    #[test]
    fn short_secrets_are_masked_in_task_notes() {
        for secret in ["0", "ok", "827351", "\"\n"] {
            let event = Event::new(
                EventId::new(uuid::Uuid::nil()),
                Timestamp::from_unix_ms(0),
                EventKind::TaskCompleted,
            )
            .with_field(KeyValue::new(
                "note",
                FieldValue::String(format!("failed item: {secret}")),
            ));
            let events = scrubbed(secret, event);
            assert!(
                field_text(&events[0], "note") == "failed item: ***",
                "a task note retained resolved content"
            );
            assert_eq!(events[0].kind, EventKind::TaskCompleted);
        }
    }

    #[test]
    fn short_secrets_are_masked_in_terminal_error_messages() {
        use nika_event::settlement::{RunCause, RunSettlement, RunState, SettlementError};

        for secret in ["827351", "0", "ok", "\"\n"] {
            let settlement = RunSettlement::new(RunState::Failed, RunCause::TaskFailed)
                .with_elapsed_ms(10)
                .with_error(Some(SettlementError::new(
                    "NIKA-TEST-001",
                    format!("task returned: {secret}"),
                    Some("task-0-ok".to_owned()),
                )));
            let mut event = Event::new(
                EventId::new(uuid::Uuid::nil()),
                Timestamp::from_unix_ms(0),
                settlement.terminal_kind(),
            );
            for field in settlement.fields() {
                event = event.with_field(field);
            }
            let events = scrubbed(secret, event);
            let projected = RunSettlement::from_event(&events[0]).expect("terminal settlement");
            let error = projected.error.as_ref().expect("failure stays present");
            assert_eq!(
                error.message, "task returned: ***",
                "terminal error content was not masked"
            );
            assert_eq!(error.code, "NIKA-TEST-001");
            assert_eq!(error.task.as_deref(), Some("task-0-ok"));
            assert_eq!(projected.state, settlement.state);
            assert_eq!(projected.cause, settlement.cause);
            assert_eq!(projected.elapsed_ms, settlement.elapsed_ms);
        }
    }

    /// #2387 · the failed task's details on the terminal frame are scrubbed as JSON values, at any
    /// depth and whatever the secret's length, and stay the object a reader parses: a short secret
    /// rewrites no status, no key and no grammar. A key that holds a secret, or a text that is no
    /// object, withholds them whole.
    #[test]
    fn terminal_error_details_are_scrubbed_as_values_and_stay_an_object() {
        use nika_event::settlement::{RunCause, RunSettlement, RunState, SettlementError};
        use serde_json::json;

        let published = |secret: &str, details: &Value| {
            let error = SettlementError::new("NIKA-TEST-001", "failed", Some("t".to_owned()))
                .with_details(details.as_object().cloned());
            let settlement =
                RunSettlement::new(RunState::Failed, RunCause::TaskFailed).with_error(Some(error));
            let mut event = Event::new(
                EventId::new(uuid::Uuid::nil()),
                Timestamp::from_unix_ms(0),
                settlement.terminal_kind(),
            );
            for field in settlement.fields() {
                event = event.with_field(field);
            }
            let events = scrubbed(secret, event);
            let text = field_text(&events[0], ERROR_DETAILS_FIELD).to_owned();
            let read = RunSettlement::from_event(&events[0]).expect("a terminal frame");
            (
                text,
                read.error.expect("the error").details.map(Value::Object),
            )
        };
        for secret in ["4", "to", "\"\n", "sk-live-9f2c7e4a1b6d"] {
            let details = |held: &str| {
                json!({"status_code": 404, "failure": "status",
                       "redirects": {"hops": [{"url": format!("https://a.test/?k={held}")}]}})
            };
            let (text, read) = published(secret, &details(secret));
            let mut expected = details(REDACTED);
            if secret == "to" {
                // The word holds the two letters nowhere else in a value.
                assert!(!text.contains("k=to"), "{text}");
            }
            assert_eq!(read, Some(expected.take()), "{secret:?}: {text}");
        }
        let secret = "sk-live-9f2c7e4a1b6d";
        let (text, read) = published(secret, &json!({"seen": {(secret): 1}}));
        assert_eq!((text.as_str(), read), (REDACTED, None));
        let frame = outcome_event("x").with_field(KeyValue::new(
            ERROR_DETAILS_FIELD,
            FieldValue::String(format!("not an object {secret}")),
        ));
        let events = scrubbed(secret, frame);
        assert_eq!(field_text(&events[0], ERROR_DETAILS_FIELD), REDACTED);
    }

    /// Drive one event through the scrub and return the collected stream.
    fn scrubbed(secret: &str, event: Event) -> Vec<Event> {
        let mut inner = crate::VecSink::new();
        {
            let mut sink = RedactingSink::new(&mut inner, &resolved(secret));
            sink.emit(event);
        }
        inner.into_events()
    }

    fn outcome_of(event: &Event) -> &str {
        field_text(event, "outcome")
    }

    /// The audit's leak: a resolved value surfaced inside a task output
    /// and rides the terminal frame's JSON-text payload — the scrub
    /// rewrites it to the marker, leaving the payload valid JSON.
    #[test]
    fn redacting_sink_rewrites_a_raw_occurrence() {
        let secret = "sk-live-9f2c7e4a1b6d";
        let events = scrubbed(secret, outcome_event(&format!("echo {secret} done")));
        let outcome = outcome_of(&events[0]);
        assert!(!outcome.contains(secret), "the value is gone: {outcome}");
        assert!(outcome.contains(REDACTED), "the marker stands: {outcome}");
        // Non-string fields are never touched (numbers stay numbers).
        assert!(
            events[0]
                .fields
                .iter()
                .any(|kv| kv.key == "tokens" && kv.value == FieldValue::Int(7)),
            "a numeric field is out of the scrub's scope"
        );
    }

    /// The double-encoded case: inside a payload that carries serialized
    /// JSON text, the value appears ESCAPED — the escaped needle is the
    /// one that bites, and the payload stays parseable afterwards.
    #[test]
    fn redacting_sink_rewrites_the_json_escaped_form() {
        let secret = "ab\"cd1234"; // carries a quote — provenance governs, never length
        let payload = serde_json::json!({"class": "ok", "value": secret}).to_string();
        let events = scrubbed(secret, outcome_event(&payload));
        let outcome = outcome_of(&events[0]);
        assert!(
            !outcome.contains("ab\\\"cd1234") && !outcome.contains(secret),
            "neither the escaped nor the raw form survives: {outcome}"
        );
        let parsed: serde_json::Value =
            serde_json::from_str(outcome).expect("the payload stays valid JSON");
        assert_eq!(parsed["value"], serde_json::json!(REDACTED));
    }

    proptest! {
        /// P0-19 · redaction follows PROVENANCE, never a length threshold:
        /// a value resolved through the `secrets` map — down to ONE byte
        /// (the PIN/OTP class the audit named) — never survives in an event
        /// payload, whatever its length. The marker stands in its place.
        /// (Alphanumeric alphabet: those bytes JSON-escape to themselves,
        /// so the raw and escaped needles coincide.)
        #[test]
        fn redacting_sink_redacts_a_secret_of_any_length(
            secret in "[a-zA-Z0-9]{1,7}",
        ) {
            let events = scrubbed(&secret, outcome_event(&format!("echo {secret} done")));
            let outcome = outcome_of(&events[0]);
            prop_assert!(
                !outcome.contains(&secret),
                "the short value is gone: {outcome}"
            );
            prop_assert!(
                outcome.contains(REDACTED),
                "the marker stands: {outcome}"
            );
        }
    }

    /// P0-19 · the over-redaction bound: a short needle scrubs the
    /// VALUE-PAYLOAD fields (`outcome` · `output`) but leaves every
    /// other String field alone — a 1-byte needle over the whole frame
    /// would mangle ids · hashes · labels (`attested` carries the
    /// needle `a` and must ride through untouched).
    #[test]
    fn short_secret_scrubs_only_the_payload_fields() {
        let secret = "a";
        let event = outcome_event("echo a done").with_field(KeyValue::new(
            "integrity",
            FieldValue::String("attested".to_owned()),
        ));
        let events = scrubbed(secret, event);
        let outcome = outcome_of(&events[0]);
        assert!(outcome.contains(REDACTED), "payload scrubbed: {outcome}");
        let integrity = field_text(&events[0], "integrity");
        assert_eq!(
            integrity, "attested",
            "a short needle never touches non-payload fields"
        );
    }

    /// One completion event whose `output` field carries `payload` —
    /// the field a task's own result lands in, and the third member of
    /// [`PAYLOAD`].
    fn output_event(payload: &str) -> Event {
        Event::new(
            EventId::new(uuid::Uuid::nil()),
            Timestamp::from_unix_ms(0),
            EventKind::TaskCompleted,
        )
        .with_field(KeyValue::new(
            crate::resume_fields::fields::OUTPUT,
            FieldValue::String(payload.to_owned()),
        ))
    }

    /// `output` is where a task's own result lands, so it is where a
    /// secret reaching a value through a side channel arrives — an
    /// `exec` catting a file-sourced credential, an mcp tool echoing
    /// its input. It is the whole reason this backstop exists.
    ///
    /// It was the one member of [`PAYLOAD`] no test named:
    /// removing it from the array left the suite green (2026-08-02),
    /// while its two siblings were each caught by name. The sibling
    /// above even documents covering it.
    #[test]
    fn short_secret_scrubs_the_output_field() {
        let secret = "827351"; // under WIDE_SCRUB_MIN, like the OTP leak
        let events = scrubbed(secret, output_event(&format!("token: {secret}")));
        let out = field_text(&events[0], crate::resume_fields::fields::OUTPUT);
        assert!(
            !out.contains(secret),
            "a secret reaching a task output must not ride the journal: {out}"
        );
        assert!(
            out.contains(REDACTED),
            "and it is redacted, not dropped: {out}"
        );
    }

    /// A delegated seat's turn text rides its own field beside the value:
    /// a short secret the turn echoed is masked there as in `output`.
    #[test]
    fn short_secret_scrubs_the_seat_transcript_field() {
        let secret = "827351"; // under WIDE_SCRUB_MIN
        let event = Event::new(
            EventId::new(uuid::Uuid::nil()),
            Timestamp::from_unix_ms(0),
            EventKind::TaskCompleted,
        )
        .with_field(KeyValue::new(
            "seat_transcript",
            FieldValue::String(format!("I used the code {secret}. {{\"ok\": true}}")),
        ));
        let events = scrubbed(secret, event);
        let text = field_text(&events[0], "seat_transcript");
        assert_eq!(
            text,
            format!("I used the code {REDACTED}. {{\"ok\": true}}")
        );
    }

    /// Every payload field, from the const — so a member added later
    /// inherits the proof instead of waiting for someone to notice.
    /// (The floor that keeps one from LEAVING is the array's own length,
    /// which the compiler checks.)
    #[test]
    fn every_payload_field_scrubs_a_short_needle() {
        let secret = "827351";
        for field in PAYLOAD {
            let event = Event::new(
                EventId::new(uuid::Uuid::nil()),
                Timestamp::from_unix_ms(0),
                EventKind::TaskCompleted,
            )
            .with_field(KeyValue::new(
                field,
                FieldValue::String(format!("carries {secret} inside")),
            ));
            let events = scrubbed(secret, event);
            let text = field_text(&events[0], field);
            assert!(
                !text.contains(secret),
                "payload field `{field}` let a short needle through: {text}"
            );
        }
    }

    /// The audit's `detail` leak (2026-07-31): a failed exec journals
    /// `error.code · error.message` as the `detail` field — and the
    /// message embeds raw process stderr, so a 6-byte OTP rides the
    /// trace in plaintext while the `outcome` copy is scrubbed.
    /// `detail` is a value-payload field: the needle must not survive.
    #[test]
    fn short_secret_scrubs_the_detail_field() {
        let secret = "827351"; // the 6-byte OTP — under WIDE_SCRUB_MIN
        let events = scrubbed(
            secret,
            detail_event(&format!(
                "NIKA-EXEC-001 · command exited with status 3: {secret}"
            )),
        );
        let detail = field_text(&events[0], "detail");
        assert!(
            !detail.contains(secret),
            "the detail copy carries no plaintext: {detail}"
        );
        assert!(
            detail.contains(REDACTED),
            "the marker stands in its place: {detail}"
        );
    }

    proptest! {
        /// The `detail` sibling of the length property above: a needle
        /// of ANY length under the wide-scrub threshold is rewritten in
        /// the failure frame's detail payload, never just in `outcome`.
        #[test]
        fn redacting_sink_redacts_a_short_secret_in_detail(
            secret in "[a-zA-Z0-9]{1,7}",
        ) {
            let events = scrubbed(
                &secret,
                detail_event(&format!("NIKA-EXEC-001 · boom: {secret}")),
            );
            let detail = field_text(&events[0], "detail");
            prop_assert!(
                !detail.contains(&secret),
                "the short value is gone from detail: {detail}"
            );
            prop_assert!(
                detail.contains(REDACTED),
                "the marker stands: {detail}"
            );
        }
    }

    /// An EMPTY resolved value never joins the scrub set — replacing
    /// the empty needle would detonate the field (a marker between
    /// every byte).
    #[test]
    fn empty_secret_value_never_becomes_a_needle() {
        let events = scrubbed("", outcome_event("echo done"));
        assert_eq!(
            outcome_of(&events[0]),
            "echo done",
            "the empty needle is no needle"
        );
    }

    /// No declared secrets (the common run): the event crosses the seam
    /// byte-unchanged.
    #[test]
    fn redacting_sink_without_secrets_is_a_passthrough() {
        let event = outcome_event("echo sk-live-9f2c7e4a1b6d done");
        let mut inner = crate::VecSink::new();
        {
            let mut sink = RedactingSink::new(&mut inner, &BTreeMap::new());
            sink.emit(event.clone());
        }
        assert_eq!(
            inner.into_events(),
            vec![event],
            "zero needles · zero rewrites"
        );
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
mod outputs_scrub_tests {
    use super::{REDACTED, scrub_outputs};
    use serde_json::{Value, json};
    use std::collections::BTreeMap;

    fn resolved(v: &str) -> BTreeMap<String, Value> {
        let mut m = BTreeMap::new();
        m.insert("db_pass".to_owned(), Value::String(v.to_owned()));
        m
    }

    /// The side channel the runtime's own doc names: a task reads the
    /// secret's FILE by an ordinary tool, so nothing ever mentions
    /// `secrets.` and the static IFC has nothing to refuse. The value
    /// then rides `outputs:` to `--output json` stdout, where the
    /// redacting sink — an EVENT wrapper — never looked (2026-08-02).
    #[test]
    fn a_secret_reaching_outputs_by_a_side_channel_is_redacted() {
        let secrets = resolved("hunter2-secret");
        let mut outputs = BTreeMap::new();
        outputs.insert(
            "result".to_owned(),
            Value::String("hunter2-secret\n".to_owned()),
        );
        scrub_outputs(&mut outputs, &secrets);
        let text = outputs["result"].as_str().expect("string");
        assert!(
            !text.contains("hunter2-secret"),
            "the secret rode out: {text}"
        );
        assert!(text.contains(REDACTED), "redacted, not dropped: {text}");
    }

    /// Depth is not a hiding place: an object or array member leaks as
    /// loudly as a top-level string.
    #[test]
    fn a_nested_secret_is_redacted_at_any_depth() {
        let secrets = resolved("hunter2-secret");
        let mut outputs = BTreeMap::new();
        outputs.insert(
            "report".to_owned(),
            json!({"rows": [{"creds": "user:hunter2-secret@host"}], "n": 1}),
        );
        scrub_outputs(&mut outputs, &secrets);
        let dumped = serde_json::to_string(&outputs).expect("json");
        assert!(
            !dumped.contains("hunter2-secret"),
            "nested secret rode out: {dumped}"
        );
        assert!(dumped.contains(REDACTED), "{dumped}");
    }

    /// A short needle IS scrubbed here. Every output is a value payload
    /// by nature, so the six-byte OTP in a returned value is the leak,
    /// not a false positive — the bound that protects ids and labels on
    /// the event lane has nothing to protect here.
    #[test]
    fn a_short_needle_is_scrubbed_in_an_output() {
        let secrets = resolved("827351");
        let mut outputs = BTreeMap::new();
        outputs.insert("code".to_owned(), Value::String("otp 827351".to_owned()));
        scrub_outputs(&mut outputs, &secrets);
        assert_eq!(outputs["code"].as_str(), Some("otp ***"));
    }

    /// One secret inside another (`abc` in `abcdef`): every hit of both is
    /// found, then their union is masked once, so no fragment of either
    /// survives in an output (never `***def`).
    #[test]
    fn a_secret_inside_another_leaves_no_fragment_of_either() {
        let secrets = BTreeMap::from([
            ("short".to_owned(), Value::from("abc")),
            ("long".to_owned(), Value::from("abcdef")),
        ]);
        let mut outputs = BTreeMap::from([(
            "keys".to_owned(),
            json!(["abcdef", "abc", "xabcdefx", "abc abcdef"]),
        )]);
        scrub_outputs(&mut outputs, &secrets);
        assert_eq!(outputs["keys"], json!(["***", "***", "x***x", "*** ***"]));
    }

    /// A run with no secrets pays nothing and changes nothing.
    #[test]
    fn no_secrets_leaves_every_output_untouched() {
        let mut outputs = BTreeMap::new();
        outputs.insert("a".to_owned(), Value::String("plain text".to_owned()));
        let before = outputs.clone();
        scrub_outputs(&mut outputs, &BTreeMap::new());
        assert_eq!(outputs, before);
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
mod outputs_record_tests {
    //! The outputs map a terminal frame records: one bounded companion field,
    //! examined by the sink as JSON, published unchanged or withheld whole.

    use super::*;
    use nika_types::id::EventId;
    use nika_types::resource::KeyValue;
    use nika_types::timestamp::Timestamp;
    use serde_json::json;

    fn map(value: Value) -> BTreeMap<String, Value> {
        serde_json::from_value(value).expect("a map")
    }

    fn terminal(kind: EventKind, fields: Vec<(&'static str, FieldValue)>) -> Event {
        let mut event = Event::new(
            EventId::new(uuid::Uuid::nil()),
            Timestamp::from_unix_ms(0),
            kind,
        );
        for (key, value) in fields {
            event = event.with_field(KeyValue::new(key, value));
        }
        event
    }

    /// The fields an event carries after the sink, with `secrets` resolved.
    fn through(secrets: &[&str], event: Event) -> Vec<(String, FieldValue)> {
        let resolved: BTreeMap<String, Value> = (secrets.iter().enumerate())
            .map(|(n, s)| (format!("s{n}"), Value::String((*s).to_owned())))
            .collect();
        let mut inner = crate::VecSink::new();
        {
            let mut sink = RedactingSink::new(&mut inner, &resolved);
            sink.emit(event);
        }
        let events = inner.into_events();
        (events[0].fields.iter())
            .map(|kv| (kv.key.clone(), kv.value.clone()))
            .collect()
    }

    /// One secret inside another (`abc` in `abcdef`) in an event's payload
    /// field: the sink finds every hit of both, then masks their union once,
    /// so no fragment of either survives (never `***def`).
    #[test]
    fn a_secret_inside_another_leaves_no_fragment_in_an_event() {
        let event = terminal(
            EventKind::TaskFailed,
            vec![(
                "detail",
                FieldValue::String("keys abcdef and abc".to_owned()),
            )],
        );
        assert_eq!(
            through(&["abc", "abcdef"], event),
            [(
                "detail".to_owned(),
                FieldValue::String("keys *** and ***".to_owned())
            )]
        );
    }

    #[test]
    fn the_map_is_one_compact_json_object_within_the_cap() {
        for value in [
            json!({}),
            json!({"x": null}),
            json!({"x": ""}),
            json!({"é": "\"\n"}),
        ] {
            let fields = output_fields(&map(value.clone()));
            assert_eq!(fields.len(), 1, "{value}");
            let (key, FieldValue::String(json)) = &fields[0] else {
                panic!("a JSON text: {fields:?}");
            };
            assert_eq!(*key, OUTPUTS_FIELD);
            assert_eq!(serde_json::from_str::<Value>(json).expect("json"), value);
            assert_eq!(json, &serde_json::to_string(&value).expect("compact"));
        }
    }

    /// `{"value":"<n x>"}` is twelve bytes plus `n`: the cap is kept whole,
    /// one byte more records the exact size and no payload.
    #[test]
    fn past_the_cap_only_the_exact_size_is_recorded() {
        let at_cap = map(json!({"value": "x".repeat(OUTPUTS_KEPT - 12)}));
        assert!(
            matches!(&output_fields(&at_cap)[0], (OUTPUTS_FIELD, FieldValue::String(j)) if j.len() == OUTPUTS_KEPT)
        );
        let over = map(json!({"value": "x".repeat(OUTPUTS_KEPT - 11)}));
        let size = i64::try_from(OUTPUTS_KEPT + 1).expect("size");
        assert_eq!(
            output_fields(&over),
            [(OUTPUTS_BYTES_FIELD, FieldValue::Int(size))]
        );
        let wide = map(json!({"é": "é".repeat(OUTPUTS_KEPT)}));
        let exact = serde_json::to_string(&wide).expect("json").len();
        let exact = i64::try_from(exact).expect("size");
        assert_eq!(
            output_fields(&wide),
            [(OUTPUTS_BYTES_FIELD, FieldValue::Int(exact))]
        );
    }

    #[test]
    fn a_map_no_needle_touches_is_published_unchanged() {
        let json = r#"{"n":1,"note":"***","s":"a b"}"#.to_owned();
        let event = terminal(
            EventKind::WorkflowCompleted,
            vec![(OUTPUTS_FIELD, FieldValue::String(json.clone()))],
        );
        // `***` is a legitimate value; the short needles `1` and `:` never
        // rewrite the JSON text (the number 1 is not a string holding `1`).
        let out = through(&["zz-secret-zz", "1", ":"], event);
        assert_eq!(out, [(OUTPUTS_FIELD.to_owned(), FieldValue::String(json))]);
    }

    #[test]
    fn any_change_or_a_secret_key_withholds_the_whole_map() {
        let cases: [(&[&str], Value); 7] = [
            (&["tok-123"], json!({"v": "a tok-123 b"})),
            (&["tok-123"], json!({"tok-123": 1})),
            (&["tok-123"], json!({"v": {"inner tok-123": true}})),
            (&["*"], json!({"v": "***"})),
            (&[":"], json!({"v": "a:b"})),
            (&["ab", "abc"], json!({"v": ["xabcx"]})),
            (&["1"], json!({"v": ["1"]})),
        ];
        for (secrets, value) in cases {
            let json = value.to_string();
            for kind in [EventKind::WorkflowCompleted, EventKind::WorkflowFailed] {
                let event = terminal(
                    kind,
                    vec![(OUTPUTS_FIELD, FieldValue::String(json.clone()))],
                );
                let out = through(secrets, event);
                assert!(
                    out == [(OUTPUTS_WITHHELD_FIELD.to_owned(), FieldValue::Bool(true))],
                    "a secret-bearing output must be withheld as one whole map"
                );
            }
        }
        for broken in ["{\"v\":", "[1]", "null", "\"text\""] {
            let event = terminal(
                EventKind::WorkflowCompleted,
                vec![(OUTPUTS_FIELD, FieldValue::String(broken.to_owned()))],
            );
            let out = through(&["zz-secret-zz"], event);
            assert_eq!(
                out,
                [(OUTPUTS_WITHHELD_FIELD.to_owned(), FieldValue::Bool(true))],
                "{broken}"
            );
        }
    }

    #[test]
    fn sizes_markers_other_frames_and_secretless_runs_keep_their_rules() {
        let size = (OUTPUTS_BYTES_FIELD, FieldValue::Int(70_000));
        let event = terminal(EventKind::WorkflowCompleted, vec![size.clone()]);
        assert_eq!(through(&["tok-123"], event), [(size.0.to_owned(), size.1)]);
        // An `outputs` field elsewhere keeps the generic scrub, as before.
        let task = terminal(
            EventKind::TaskCompleted,
            vec![(
                OUTPUTS_FIELD,
                FieldValue::String("a long-secret-value".to_owned()),
            )],
        );
        assert_eq!(
            through(&["long-secret-value"], task),
            [(
                OUTPUTS_FIELD.to_owned(),
                FieldValue::String(format!("a {REDACTED}"))
            )]
        );
        let json = r#"{"tok-123":"tok-123"}"#.to_owned();
        let event = terminal(
            EventKind::WorkflowCompleted,
            vec![(OUTPUTS_FIELD, FieldValue::String(json.clone()))],
        );
        assert_eq!(
            through(&[], event),
            [(OUTPUTS_FIELD.to_owned(), FieldValue::String(json))]
        );
    }
}
