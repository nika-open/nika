// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Values too large for one journal line, kept beside the journal (NIK-131).
//!
//! A journal line is bounded ([`crate::chain::MAX_LINE_BYTES`]): the verifier
//! refuses a longer one before any parse. A task whose output was larger (a
//! fetched 454,763-byte page made a 1,180,930-byte `task_completed`: its
//! `output` and its `outcome` each carry the value) stopped the journal at
//! that line, so the trace ended there and the run could not be resumed.
//!
//! The writer now moves the largest string field values of such a line, one
//! at a time, to `<journal>.values/<sha256 hex>` (the value's exact UTF-8
//! bytes, owner-only like the journal) until the line fits. Each moved field
//! keeps the digest, `sha256:<hex>`, as its value, and the line's
//! [`SPILLED_FIELDS`] field names the fields it moved. The chain hashes the
//! line as written, so it commits to each digest, and a value is read back
//! only when its bytes hash to its digest: [`rehydrate`] restores the event
//! as it was emitted; a missing or altered value stays a digest, which a
//! reader treats as absent, never as other bytes. A resume reads the values
//! of the finished tasks through `held::HeldValues`, which holds each one
//! once. A line that stays over the bound with every value moved is
//! refused as before. Nothing is dropped.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Read as _;
use std::path::{Path, PathBuf};

use nika_event::Event;
use nika_event::source_id::sha256_hex;
use nika_types::resource::Value as FieldValue;
use serde_json::Value;

pub(crate) mod held;

/// The field naming, as a JSON array of keys, the fields of a line whose
/// values the journal keeps beside it.
pub const SPILLED_FIELDS: &str = "spilled_fields";

/// The prefix of a kept value's reference: `sha256:<64 lowercase hex>`.
const DIGEST_PREFIX: &str = "sha256:";

/// A value shorter than this stays on its line: moving it saves too little.
const MIN_SPILL_BYTES: usize = 1024;

/// The most bytes one kept value is read back with (the whole-journal bound).
const MAX_VALUE_BYTES: u64 = crate::bounded::MAX_JOURNAL_BYTES as u64;

/// The bytes a journal may read back for values it already read back once. A value read once is
/// a file on this disk, but each further line that cites it costs its whole size again, so a
/// journal of a few hundred kilobytes could ask for any amount of memory. Two journals at their
/// whole bound: over a thousand further citations of a value just past a line's half.
const MAX_REPEATED_BYTES: u64 = 2 * crate::bounded::MAX_JOURNAL_BYTES as u64;

/// `<journal>.values` — the directory beside a journal holding its kept values.
#[must_use]
pub fn values_dir(journal: &Path) -> PathBuf {
    let mut name = journal.as_os_str().to_owned();
    name.push(".values");
    PathBuf::from(name)
}

/// The bytes of the values `journal` keeps beside it (0 when it keeps none).
pub(crate) fn kept_bytes(journal: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(values_dir(journal)) else {
        return 0;
    };
    (entries.flatten())
        .filter_map(|entry| entry.metadata().ok())
        .filter(std::fs::Metadata::is_file)
        .map(|meta| meta.len())
        .fold(0, u64::saturating_add)
}

/// Remove the values `journal` keeps beside it, with the journal they belong
/// to (retention): fail-open, like the journal's own removal.
pub(crate) fn remove_values(journal: &Path) {
    let _ = std::fs::remove_dir_all(values_dir(journal));
}

/// Move the largest string value of an event-shaped `record` (a `fields`
/// array of `{key, value}`) beside `journal`, its field keeping the digest.
/// `Ok(false)` when no value is left worth moving.
///
/// # Errors
/// The value could not be written beside the journal.
pub(crate) fn spill_largest(record: &mut Value, journal: &Path) -> std::io::Result<bool> {
    let Some(fields) = record.get_mut("fields").and_then(Value::as_array_mut) else {
        return Ok(false);
    };
    let largest = (fields.iter().enumerate())
        .filter(|(_, kv)| kv.get("key").and_then(Value::as_str) != Some(SPILLED_FIELDS))
        .filter_map(|(at, kv)| Some((kv.get("value")?.as_str()?.len(), at)))
        .filter(|(len, _)| *len >= MIN_SPILL_BYTES)
        .max_by(|a, b| a.0.cmp(&b.0).then(b.1.cmp(&a.1)));
    let Some((_, at)) = largest else {
        return Ok(false);
    };
    let key = fields[at]["key"].as_str().unwrap_or_default().to_owned();
    let text = fields[at]["value"].as_str().unwrap_or_default();
    let digest = sha256_hex(text.as_bytes());
    store(&values_dir(journal), &digest, text.as_bytes())?;
    fields[at]["value"] = Value::String(format!("{DIGEST_PREFIX}{digest}"));
    let mut keys: Vec<String> = (fields.iter())
        .find(|kv| kv.get("key").and_then(Value::as_str) == Some(SPILLED_FIELDS))
        .and_then(|kv| serde_json::from_str(kv.get("value")?.as_str()?).ok())
        .unwrap_or_default();
    keys.push(key);
    fields.retain(|kv| kv.get("key").and_then(Value::as_str) != Some(SPILLED_FIELDS));
    let listed = serde_json::to_string(&keys).map_err(std::io::Error::from)?;
    fields.push(serde_json::json!({ "key": SPILLED_FIELDS, "value": listed }));
    Ok(true)
}

/// Write `bytes` as `<dir>/<digest>`, once: a value already kept there is the
/// same value. Owner-only (0700 · 0600) on unix, as the journal is: a kept
/// value is task output. The bytes land under a temporary name first, so the
/// digest's name only ever holds a whole value.
fn store(dir: &Path, digest: &str, bytes: &[u8]) -> std::io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt as _;
        builder.mode(0o700);
    }
    builder.create(dir)?;
    let path = dir.join(digest);
    if path.is_file() {
        return Ok(());
    }
    // A new owner-only temporary under a random name, renamed over the
    // digest's name: a fixed name could be an entry planted there. Its
    // data is synced before the rename, as before.
    nika_fs::replace_file(
        &path,
        bytes,
        nika_fs::ReplaceMode::New(0o600),
        nika_fs::Durability::Data,
    )
}

/// The digest a kept value's reference names, when `text` is one.
fn reference(text: &str) -> Option<&str> {
    let digest = text.strip_prefix(DIGEST_PREFIX)?;
    let hex = |b: u8| b.is_ascii_digit() || (b'a'..=b'f').contains(&b);
    (digest.len() == 64 && digest.bytes().all(hex)).then_some(digest)
}

/// The size of the value kept as `<dir>/<digest>`, when that is a file: a pipe or a device put
/// in its place holds no value, and opening one could wait for ever.
fn value_bytes(dir: &Path, digest: &str) -> Option<u64> {
    let kept = std::fs::metadata(dir.join(digest)).ok()?;
    kept.is_file().then_some(kept.len())
}

/// The value kept as `<dir>/<digest>`, when it is at most `most` bytes that hash to the digest.
fn read_value(dir: &Path, digest: &str, most: u64) -> Option<String> {
    let size = value_bytes(dir, digest).filter(|size| *size <= most)?;
    let file = std::fs::File::open(dir.join(digest)).ok()?;
    let mut bytes = Vec::with_capacity(usize::try_from(size).ok()?);
    file.take(size.saturating_add(1))
        .read_to_end(&mut bytes)
        .ok()?;
    if u64::try_from(bytes.len()) != Ok(size) || sha256_hex(&bytes) != digest {
        return None;
    }
    String::from_utf8(bytes).ok()
}

/// The values one journal read back: which ones, and the bytes of those it read back again.
struct ReadBack<'a> {
    dir: &'a Path,
    seen: BTreeSet<String>,
    /// The values found missing or altered, which no further citation reads again.
    unverified: BTreeSet<String>,
    repeated: u64,
    most_repeated: u64,
}

/// Why a kept value was not read back.
enum NotRead {
    /// Missing, or its bytes do not hash to its digest.
    Unverified,
    /// Read back before, and the journal's repeats reached their bound.
    Repeated,
}

impl ReadBack<'_> {
    /// The value kept under `digest`.
    fn value(&mut self, digest: &str) -> Result<String, NotRead> {
        if self.unverified.contains(digest) {
            return Err(NotRead::Unverified);
        }
        let again = self.seen.contains(digest);
        if again && self.repeated >= self.most_repeated {
            return Err(NotRead::Repeated);
        }
        let Some(value) = read_value(self.dir, digest, MAX_VALUE_BYTES) else {
            self.unverified.insert(digest.to_owned());
            return Err(NotRead::Unverified);
        };
        if again {
            self.repeated = self.repeated.saturating_add(value.len() as u64);
        } else {
            self.seen.insert(digest.to_owned());
        }
        Ok(value)
    }
}

/// What [`rehydrate`] restored.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Rehydrated {
    /// Values read back from beside the journal.
    pub restored: usize,
    /// One `<kind>.<field> sha256:<16 hex>` per value missing or altered
    /// beside the journal, or cited again past the bytes one journal may
    /// repeat, which the entry says; its field keeps the digest.
    pub unresolved: Vec<String>,
}

impl Rehydrated {
    /// Why the value a field cites as `text` was not read back, in the words a reader shows
    /// beside it; `None` when `text` names no value left unresolved.
    #[must_use]
    pub fn why(&self, text: &str) -> Option<&'static str> {
        let cited = shown(text);
        let entry = (self.unresolved.iter()).find(|entry| entry.contains(&cited))?;
        reference(text).map(|_| {
            if entry.ends_with(REPEATED) {
                "cited again past what one journal may repeat"
            } else {
                "missing or altered beside the journal"
            }
        })
    }
}

/// Restore the values `events`, read from `journal`, keep beside it: each
/// field [`SPILLED_FIELDS`] names gets back its value, admitted only when its
/// bytes hash to the digest the line carries. An event whose values all came
/// back loses its [`SPILLED_FIELDS`] field, so it reads as it was emitted. A
/// value cited again is read back until the repeats reach 512 MiB, and stays
/// a digest past it.
#[must_use]
pub fn rehydrate(events: &mut [Event], journal: &Path) -> Rehydrated {
    rehydrate_where(events, journal, |_, _| true)
}

/// [`rehydrate`] for a reader of some fields only: a value is read back where `reads` says the
/// field (its key) of the event is read. Any other stays a digest, and is not reported.
#[must_use]
pub fn rehydrate_where(
    events: &mut [Event],
    journal: &Path,
    reads: impl Fn(&Event, &str) -> bool,
) -> Rehydrated {
    rehydrate_within(events, journal, MAX_REPEATED_BYTES, reads)
}

/// [`rehydrate_where`], its repeated values bounded to `most_repeated` bytes.
fn rehydrate_within(
    events: &mut [Event],
    journal: &Path,
    most_repeated: u64,
    reads: impl Fn(&Event, &str) -> bool,
) -> Rehydrated {
    let dir = values_dir(journal);
    let mut kept = ReadBack {
        dir: &dir,
        seen: BTreeSet::new(),
        unverified: BTreeSet::new(),
        repeated: 0,
        most_repeated,
    };
    let mut report = Rehydrated {
        restored: 0,
        unresolved: Vec::new(),
    };
    for event in events.iter_mut() {
        let Some(mut keys) = event.str_field(SPILLED_FIELDS).and_then(listed_keys) else {
            continue;
        };
        let listed = keys.len();
        keys.retain(|key| reads(event, key));
        let mut whole = keys.len() == listed;
        if keys.is_empty() {
            continue;
        }
        let kind = kind_name(event);
        for kv in event.fields.iter_mut().filter(|kv| keys.contains(&kv.key)) {
            let FieldValue::String(text) = &kv.value else {
                continue;
            };
            let value = reference(text)
                .ok_or(NotRead::Unverified)
                .and_then(|digest| kept.value(digest));
            match value {
                Ok(value) => {
                    kv.value = FieldValue::String(value);
                    report.restored += 1;
                }
                Err(why) => {
                    whole = false;
                    report.unresolved.push(unread(&kind, &kv.key, text, &why));
                }
            }
        }
        if whole {
            event.fields.retain(|kv| kv.key != SPILLED_FIELDS);
        }
    }
    report
}

/// How an entry of [`Rehydrated::unresolved`] says its value was read back too often.
const REPEATED: &str = " (cited again past what one journal may repeat)";

/// The entry of [`Rehydrated::unresolved`] for the value `kind`'s field `key` cites as `text`.
fn unread(kind: &str, key: &str, text: &str, why: &NotRead) -> String {
    let why = match why {
        NotRead::Unverified => "",
        NotRead::Repeated => REPEATED,
    };
    format!("{kind}.{key} {}{why}", shown(text))
}

/// The start of a value's reference, as an entry shows it.
fn shown(text: &str) -> String {
    text.chars().take(DIGEST_PREFIX.len() + 16).collect()
}

/// The keys a [`SPILLED_FIELDS`] value lists.
fn listed_keys(text: &str) -> Option<BTreeSet<String>> {
    serde_json::from_str::<Vec<String>>(text)
        .ok()
        .map(|keys| keys.into_iter().collect())
}

/// Every value a raw journal keeps beside `journal` that is missing there or
/// whose bytes no longer hash to the digest its line carries, as
/// [`Rehydrated::unresolved`] names them. Empty when every value is whole.
/// Each value is read once however many lines cite it, and none is held.
#[must_use]
pub fn unresolved_values(raw: &str, journal: &Path) -> Vec<String> {
    let dir = values_dir(journal);
    let mut whole: BTreeMap<String, bool> = BTreeMap::new();
    let mut unresolved = Vec::new();
    let events = (raw.lines())
        .filter(|line| line.contains(SPILLED_FIELDS))
        .filter_map(|line| serde_json::from_str::<Event>(line).ok());
    for event in events {
        let Some(keys) = event.str_field(SPILLED_FIELDS).and_then(listed_keys) else {
            continue;
        };
        let kind = kind_name(&event);
        for kv in event.fields.iter().filter(|kv| keys.contains(&kv.key)) {
            let FieldValue::String(text) = &kv.value else {
                continue;
            };
            let holds = reference(text).is_some_and(|digest| {
                *(whole.entry(digest.to_owned()))
                    .or_insert_with(|| read_value(&dir, digest, MAX_VALUE_BYTES).is_some())
            });
            if !holds {
                unresolved.push(unread(&kind, &kv.key, text, &NotRead::Unverified));
            }
        }
    }
    unresolved
}

/// The wire name of `event`'s kind.
fn kind_name(event: &Event) -> String {
    serde_json::to_value(event.kind)
        .ok()
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests;
