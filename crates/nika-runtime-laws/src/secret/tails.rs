// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The value of a delegated turn that said a run secret across two of its messages. A task without
//! `schema:` takes the turn's last message as its value, so the end of a secret begun in an earlier
//! message stands at its head, where no search of that value alone can tell what it is. Its frame
//! carries the turn's whole text beside it (`seat_transcript`): the hits are found there, and what
//! the frame records of the value (`outcome`, `output`) is the end of that text, masked.
//!
//! The run's `outputs:` may return such a value: its terminal frame withholds the map, as it does
//! one that holds a secret, and the map the run returns is masked the same way
//! ([`RedactingSink::mask_tails`]). The value a later task reads is the seat's, unchanged.
//!
//! Not seen: a value made from this one (a later task's answer, an `output:` binding, a returned
//! text that holds it when it is shorter than eight bytes), and the rows of a `for_each`, whose
//! frame carries no turn's whole text.

use std::collections::BTreeMap;
use std::ops::Range;

use nika_event::Event;
use nika_types::resource::Value as FieldValue;
use serde_json::Value;

use super::hits::{Needles, find, mask, masked};
use super::{HeldSecrets, RedactingSink, WIDE_SCRUB_MIN};

/// A value the run recorded that begins with the end of a secret.
pub(super) struct Tail {
    /// The value, as the seat said it, and as the scrub of a returned value leaves it.
    said: [String; 2],
    /// The same with every secret of the turn's whole text masked in it.
    masked: String,
}

impl Tail {
    /// `said`, the last message of the turn whose text is `whole`, when a secret begun before it
    /// ends in it.
    fn of(whole: &str, said: &str, needles: &Needles) -> Option<Self> {
        // Only blank messages may follow it.
        let start = whole.rfind(said).filter(|_| !said.is_empty())?;
        let end = start + said.len();
        let hits = find(whole, needles, 0);
        if !(hits.iter()).any(|hit| hit.start < start && hit.end > start) {
            return None;
        }
        let within: Vec<Range<usize>> = (hits.iter())
            .map(|hit| hit.start.clamp(start, end) - start..hit.end.clamp(start, end) - start)
            .filter(|hit| !hit.is_empty())
            .collect();
        Some(Self {
            said: [said.to_owned(), mask(said, needles, 0).into_owned()],
            masked: masked(said, within),
        })
    }

    /// Mask every string of `value`, at any depth, that is the value said, or holds it when it has
    /// [`WIDE_SCRUB_MIN`] bytes or more: a shorter one stands inside ordinary words. Whether one
    /// was.
    fn mask(&self, value: &mut Value) -> bool {
        match value {
            Value::String(text) => {
                let returned = |said: &&String| {
                    text == *said || (said.len() >= WIDE_SCRUB_MIN && text.contains(said.as_str()))
                };
                let Some(said) = self.said.iter().find(returned) else {
                    return false;
                };
                *text = text.replace(said, &self.masked);
                true
            }
            Value::Array(items) => {
                (items.iter_mut()).fold(false, |held, item| self.mask(item) || held)
            }
            Value::Object(map) => {
                (map.values_mut()).fold(false, |held, item| self.mask(item) || held)
            }
            _ => false,
        }
    }
}

/// The text of the field `key` of `event`.
fn text_of<'e>(event: &'e mut Event, key: &str) -> Option<&'e mut String> {
    let field = event.fields.iter_mut().find(|field| field.key == key)?;
    match &mut field.value {
        FieldValue::String(text) => Some(text),
        _ => None,
    }
}

impl RedactingSink<'_> {
    /// Before the scrub of a frame that carries a turn's whole text: when its value begins with
    /// the end of a secret, the frame records that value masked, and the run remembers it.
    pub(super) fn frame_tail(&mut self, event: &mut Event) {
        let Some(whole) = text_of(event, "seat_transcript").map(|whole| whole.clone()) else {
            return;
        };
        let Some(outcome) = text_of(event, "outcome") else {
            return;
        };
        let Ok(mut settled) = serde_json::from_str::<Value>(outcome) else {
            return;
        };
        let value = settled.pointer_mut("/payload/value");
        let Some(Value::String(said)) = value else {
            return;
        };
        let Some(tail) = Tail::of(&whole, said, &self.needles) else {
            return;
        };
        said.clone_from(&tail.masked);
        *outcome = settled.to_string();
        if let Some(output) = text_of(event, crate::resume_fields::fields::OUTPUT) {
            *output = Value::String(tail.masked.clone()).to_string();
        }
        self.tails.push(tail);
    }

    /// Whether a map of `outputs:` in JSON returns a value that begins with the end of a secret.
    pub(super) fn holds_tail(&self, outputs: &str) -> bool {
        !self.tails.is_empty()
            && serde_json::from_str(outputs)
                .is_ok_and(|mut map: Value| (self.tails.iter()).any(|tail| tail.mask(&mut map)))
    }

    /// The outputs a run returns, with the end of a secret a seat began in an earlier message
    /// masked as this sink masked it in the frames.
    pub fn mask_tails(&self, outputs: &mut BTreeMap<String, Value>) {
        for value in outputs.values_mut() {
            for tail in &self.tails {
                tail.mask(value);
            }
        }
    }
}

impl HeldSecrets {
    /// Whether `said`, the last message of the turn whose text is `whole`, begins with the end of
    /// a secret begun in an earlier one: the journal then masks it there.
    #[must_use]
    pub fn split_before(&self, whole: &str, said: &str) -> bool {
        Tail::of(whole, said, &self.0).is_some()
    }
}

#[cfg(test)]
#[path = "tails_tests.rs"]
mod tests;
