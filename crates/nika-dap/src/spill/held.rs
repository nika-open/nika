// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The kept values one resume holds.
//!
//! A resume serves what the finished tasks returned, so it holds those values. [`HeldValues`]
//! reads each distinct output once, checks it against its digest, parses it once and shares it
//! between the tasks that cite it, whatever their number: a journal the run itself could hold is
//! one its resume can hold. What a resume holds is bounded, and so is what it reads and lets go.
//! A value past the bound is [`Unheld`], never read as absent: a task that finished would run
//! again.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use nika_event::Event;
use nika_runtime::resume::fields;
use serde_json::Value;

use super::{
    MAX_VALUE_BYTES, NotRead, SPILLED_FIELDS, kind_name, listed_keys, read_value, reference,
    unread, value_bytes, values_dir,
};

/// The most bytes of kept values one resume holds: sixteen values as large as any other reader
/// of a journal reads one.
pub(crate) const MAX_HELD_BYTES: u64 = 16 * MAX_VALUE_BYTES;

/// A kept value that does not fit in what a resume holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Unheld {
    field: String,
    bytes: u64,
    /// What the resume held when it met the value.
    held: u64,
    most: u64,
}

impl fmt::Display for Unheld {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mib = |bytes: u64| {
            let tenths = u128::from(bytes) * 10 / (1024 * 1024);
            format!("{}.{} MiB", tenths / 10, tenths % 10)
        };
        write!(
            f,
            "its `{}` is {}, and a resume holds at most {}",
            self.field,
            mib(self.bytes),
            mib(self.most)
        )?;
        if self.held > 0 {
            write!(f, " ({} of it is taken)", mib(self.held))?;
        }
        Ok(())
    }
}

/// An `outcome` without the value its task returned, and the bytes that leaves.
type Outcome = (Arc<Value>, u64);

/// The values kept beside one journal, as its resume reads them.
#[derive(Default)]
pub(crate) struct HeldValues {
    /// `None` where the events hold every value they are read with.
    dir: Option<PathBuf>,
    most: u64,
    /// The bytes held: each distinct output once, and each copy of any other text.
    held: u64,
    /// The bytes read and let go.
    read: u64,
    outputs: BTreeMap<String, Option<Arc<Value>>>,
    outcomes: BTreeMap<String, Option<Outcome>>,
    unverified: BTreeSet<String>,
    /// One entry per citation of a value missing or altered, as
    /// [`super::Rehydrated::unresolved`] names it.
    pub(crate) unresolved: Vec<String>,
}

impl HeldValues {
    /// The values kept beside `journal`, `most` bytes of them at once.
    pub(crate) fn beside(journal: &Path, most: u64) -> Self {
        Self {
            dir: Some(values_dir(journal)),
            most,
            ..Self::default()
        }
    }

    /// The parsed `output` of `event`, shared by every event that cites it: `None` when it
    /// holds none, or when it does not read back.
    pub(crate) fn output(&mut self, event: &Event) -> Result<Option<Arc<Value>>, Unheld> {
        let Some((text, digest)) = self.cited(event, fields::OUTPUT) else {
            return Ok(None);
        };
        let Some(digest) = digest else {
            return Ok(serde_json::from_str(text).ok().map(Arc::new));
        };
        if let Some(known) = self.outputs.get(digest) {
            return Ok(known.clone());
        }
        let read = self.fetch(event, fields::OUTPUT, digest, true)?;
        let value = read.and_then(|text| serde_json::from_str(&text).ok().map(Arc::new));
        self.outputs.insert(digest.to_owned(), value.clone());
        Ok(value)
    }

    /// The `outcome` of `event` without the value its task returned, which `output` holds.
    pub(crate) fn outcome(&mut self, event: &Event) -> Result<Option<Arc<Value>>, Unheld> {
        let Some((text, digest)) = self.cited(event, OUTCOME) else {
            return Ok(None);
        };
        let Some(digest) = digest else {
            return Ok(without_its_value(text).map(|(outcome, _)| outcome));
        };
        if !self.outcomes.contains_key(digest) {
            let read = self.fetch(event, OUTCOME, digest, false)?;
            let read = read.as_deref().and_then(without_its_value);
            self.outcomes.insert(digest.to_owned(), read);
        }
        let Some((outcome, left)) = self.outcomes.get(digest).cloned().flatten() else {
            return Ok(None);
        };
        // Each task that cites it keeps a copy of what it states.
        let room = self.most.saturating_sub(self.held);
        if left > room {
            return Err(self.unheld(OUTCOME, left, self.held));
        }
        self.held += left;
        Ok(Some(outcome))
    }

    /// Whether what `event` shows of the value its task returned holds `mark`.
    pub(crate) fn shows(&mut self, event: &Event, mark: &str) -> bool {
        let Some((text, digest)) = self.cited(event, OUTCOME) else {
            return false;
        };
        let read;
        let text = match digest {
            None => text,
            Some(digest) => {
                read = self.fetch(event, OUTCOME, digest, false).ok().flatten();
                read.as_deref().unwrap_or_default()
            }
        };
        returned(text).is_some_and(|value| value.to_string().contains(mark))
    }

    /// The text of the field `key` of `event` as it was emitted. A value missing or altered
    /// beside the journal stays the digest the line carries.
    pub(crate) fn text<'e>(
        &mut self,
        event: &'e Event,
        key: &str,
    ) -> Result<Option<Cow<'e, str>>, Unheld> {
        let Some((text, digest)) = self.cited(event, key) else {
            return Ok(None);
        };
        let Some(digest) = digest else {
            return Ok(Some(Cow::Borrowed(text)));
        };
        let read = self.fetch(event, key, digest, true)?;
        Ok(Some(read.map_or(Cow::Borrowed(text), Cow::Owned)))
    }

    /// Whether `event` cites a value found missing or altered.
    pub(crate) fn unverified_in(&self, event: &Event) -> bool {
        (event.fields.iter())
            .filter_map(|kv| self.cited(event, &kv.key)?.1)
            .any(|digest| self.unverified.contains(digest))
    }

    /// The text of the field `key` of `event`, and the digest it names when its value is kept
    /// beside the journal.
    fn cited<'e>(&self, event: &'e Event, key: &str) -> Option<(&'e str, Option<&'e str>)> {
        let text = event.str_field(key)?;
        let kept = self.dir.is_some()
            && (event.str_field(SPILLED_FIELDS).and_then(listed_keys))
                .is_some_and(|keys| keys.contains(key));
        Some((text, reference(text).filter(|_| kept)))
    }

    /// The value the field `key` of `event` cites as `digest`, whole and verified. It counts as
    /// held when it is to `stay`, as read otherwise. `None` when it is missing or altered.
    fn fetch(
        &mut self,
        event: &Event,
        key: &str,
        digest: &str,
        stay: bool,
    ) -> Result<Option<String>, Unheld> {
        let known = self.unverified.contains(digest);
        let found = (self.dir.as_deref()).filter(|_| !known);
        let mut value = None;
        if let Some((dir, bytes)) = found.and_then(|dir| Some((dir, value_bytes(dir, digest)?))) {
            let spent = if stay { self.held } else { self.read };
            if bytes > self.most.saturating_sub(spent) {
                return Err(self.unheld(key, bytes, spent));
            }
            value = read_value(dir, digest, bytes);
            if value.is_some() {
                *(if stay { &mut self.held } else { &mut self.read }) += bytes;
            }
        }
        if value.is_none() {
            self.unverified.insert(digest.to_owned());
            let text = event.str_field(key).unwrap_or_default();
            let entry = unread(&kind_name(event), key, text, &NotRead::Unverified);
            self.unresolved.push(entry);
        }
        Ok(value)
    }

    fn unheld(&self, field: &str, bytes: u64, held: u64) -> Unheld {
        Unheld {
            field: field.to_owned(),
            bytes,
            held,
            most: self.most,
        }
    }
}

const OUTCOME: &str = "outcome";

/// The value a task returned, as the outcome `text` shows it: a secret in it is masked.
pub(crate) fn returned(text: &str) -> Option<Value> {
    let mut outcome: Value = serde_json::from_str(text).ok()?;
    Some(outcome.get_mut("payload")?.get_mut("value")?.take())
}

/// The outcome `text` states, without `payload.value`.
fn without_its_value(text: &str) -> Option<Outcome> {
    let mut outcome: Value = serde_json::from_str(text).ok()?;
    if let Some(payload) = outcome.get_mut("payload").and_then(Value::as_object_mut) {
        payload.remove("value");
    }
    let left = serde_json::to_string(&outcome).ok()?.len();
    Some((Arc::new(outcome), u64::try_from(left).unwrap_or(u64::MAX)))
}

#[cfg(test)]
mod tests;
