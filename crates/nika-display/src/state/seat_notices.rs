// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! What a seat's harness told the person apart from its answer, as a task's terminal frame
//! records it: `seat_notices` (a JSON array of `{attempt, iteration, severity, title,
//! description}`, the latest [`NOTICES_LISTED`], each line already folded, masked and cut by the
//! run) and `seat_notice_count` (at least the notices that arrived). The display trusts no
//! frame: a field past its bound or not that JSON lists nothing, and a notice whose words are
//! not one printable line within the record's bounds is not printed; the count still says how
//! many arrived.

use super::{Event, int_field, str_field};

/// The most notices a terminal frame lists (the run's bound): the latest that arrived.
pub(crate) const NOTICES_LISTED: usize = 32;

/// The most bytes of a `seat_notices` field the fold reads: the run lists at most
/// [`NOTICES_LISTED`] notices, each a 256-character title and a 1,000-character description. A
/// longer field is malformed.
const FIELD_BYTES: usize = 256 * 1024;

/// The most characters a printed title holds, its marker included (the record's bound).
const TITLE_CHARS: usize = 256;

/// The most characters a printed description holds, its marker included (the record's bound).
const DESCRIPTION_CHARS: usize = 1_000;

/// How serious the harness said its notice was: one of the record's four words.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Severity {
    /// `info`.
    Info,
    /// `warning`.
    Warning,
    /// `error`: the harness's word, never the task's verdict.
    Error,
    /// `other`, and any word the record does not use.
    Other,
}

impl Severity {
    fn of(word: Option<&str>) -> Self {
        match word {
            Some("info") => Self::Info,
            Some("warning") => Self::Warning,
            Some("error") => Self::Error,
            _ => Self::Other,
        }
    }

    /// The word a line prints.
    pub(crate) const fn word(self) -> &'static str {
        match self {
            Self::Info => "info",
            Self::Warning => "warning",
            Self::Error => "error",
            Self::Other => "other",
        }
    }

    /// Whether the line speaks in the warn role (`warning`, `error`) rather than quietly.
    pub(crate) const fn loud(self) -> bool {
        matches!(self, Self::Warning | Self::Error)
    }
}

/// One notice the frame lists, safe to print on one line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SeatNotice {
    pub(crate) severity: Severity,
    pub(crate) title: String,
    pub(crate) description: Option<String>,
}

/// A task's seat notices: those safe to print, in arrival order, and at least how many arrived.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SeatNotices {
    pub(crate) listed: Vec<SeatNotice>,
    pub(crate) count: u64,
}

impl SeatNotices {
    /// The notices a terminal frame records; `None` when it records none.
    pub(super) fn of(event: &Event) -> Option<Self> {
        let raw = str_field(event, "seat_notices");
        let count = int_field(event, "seat_notice_count").and_then(|n| u64::try_from(n).ok());
        let listed: Vec<SeatNotice> = (raw.filter(|raw| raw.len() <= FIELD_BYTES))
            .and_then(|raw| serde_json::from_str::<Vec<serde_json::Value>>(raw).ok())
            .map(|rows| rows.iter().filter_map(notice).collect())
            .unwrap_or_default();
        let at_least = u64::try_from(listed.len()).unwrap_or(u64::MAX);
        let count = count.unwrap_or(0).max(at_least);
        (count > 0).then_some(Self { listed, count })
    }
}

/// One listed notice, when its words are printable lines within the record's bounds.
fn notice(row: &serde_json::Value) -> Option<SeatNotice> {
    let text = |key: &str, max: usize| {
        row.get(key)
            .map(|value| value.as_str().filter(|words| printable(words, max)))
    };
    let title = text("title", TITLE_CHARS)??;
    let description = match text("description", DESCRIPTION_CHARS) {
        None => None,
        Some(description) => Some(description?),
    };
    Some(SeatNotice {
        severity: Severity::of(row.get("severity").and_then(serde_json::Value::as_str)),
        title: title.to_owned(),
        description: description.map(str::to_owned),
    })
}

/// Whether `words` print as one line that cannot steer a terminal: not blank, at most `max`
/// characters, and no control character, format character or whitespace but the space.
fn printable(words: &str, max: usize) -> bool {
    !words.trim().is_empty()
        && words.chars().count() <= max
        && (words.chars()).all(|c| {
            c == ' ' || !(c.is_control() || c.is_whitespace() || crate::render::is_format_char(c))
        })
}

#[cfg(test)]
mod tests;
