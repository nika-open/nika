// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Where the run of a part stopped, for a person: the file whose data stopped it, the line that
//! holds the value the failure quotes when one line alone does, and what the step could not do.
//! It decides one thing of a verdict: whether a step gave nothing of the files it reads, and that
//! may explain a failure.

use nika_compile_cognition::rehearse::plain;
use nika_runtime::{RunOutcome, TaskRecord, TaskStatus};
use serde_json::Value;

use super::{Failure, JQ, PROVED, Part, Step, reached, record};

impl Step {
    /// Whether the files this step reads, lists or converts gave it nothing yet, as `record`
    /// tells: blank text, no row, no item, a table that holds its header alone. One of the items
    /// of a step that runs once per item is enough.
    pub(super) fn gave_nothing(&self, record: &TaskRecord) -> bool {
        let header = || {
            let table = |path: &str| {
                let path = path.to_ascii_lowercase();
                [".csv", ".tsv"].iter().any(|end| path.ends_with(end))
            };
            let rows = |text: &str| text.lines().filter(|line| !line.trim().is_empty()).count();
            self.reads.as_deref().is_some_and(table)
                && record.output.as_str().is_some_and(|text| rows(text) < 2)
        };
        let none = || match &record.output {
            Value::Array(items) if self.each => items.is_empty() || items.iter().any(blank),
            output => blank(output),
        };
        self.source && record.status == TaskStatus::Success && (none() || header())
    }

    /// Whether what this step gave, as `record` tells, may explain `failure`: it gave nothing, and
    /// jq names no value that only another file can hold.
    pub(super) fn explains(&self, record: &TaskRecord, failure: &TaskRecord) -> bool {
        let named = (failure.error.as_ref())
            .filter(|error| error.code.as_str() == JQ)
            .is_some_and(|error| names_data(&plain(JQ, &error.message), &record.output));
        self.gave_nothing(record) && !named
    }
}

/// Whether the text, list or object a jq failure says it `cannot` use holds data that `nothing`,
/// what an empty file gave, does not (a table's header alone is text). None does when the other
/// side is null or empty: `[…] - null` breaks on what is missing. A number is no data: a program
/// computes 0 over no row.
pub(super) fn names_data(said: &str, nothing: &Value) -> bool {
    let rest = (said.strip_prefix("cannot ")).and_then(|said| Some(said.split_once(' ')?.1));
    let Some(rest) = rest else { return false };
    // A message too long is cut in its middle, and says so at its end.
    let whole = rest.strip_suffix(" characters in full)");
    let rest = (whole.and_then(|rest| rest.rsplit_once(" ("))).map_or(rest, |(rest, _)| rest);
    let mut values = serde_json::Deserializer::from_str(rest).into_iter::<Value>();
    let named = match values.next() {
        Some(Ok(Value::Null | Value::Bool(_) | Value::Number(_))) => false,
        Some(Ok(value)) => {
            let within = |text: &str| nothing.as_str().is_some_and(|held| held.contains(text));
            !blank(&value) && !value.as_str().is_some_and(within)
        }
        _ => rest.starts_with(['[', '{', '"']) && rest.contains('…'),
    };
    let mut ends = rest.match_indices(' ').map(|(at, _)| rest.split_at(at).1);
    named && !ends.any(|end| serde_json::from_str(end).is_ok_and(|other| blank(&other)))
}

/// Whether `value` holds no data: null, blank text, or JSON text, a list or an object of nothing
/// but such values.
pub(super) fn blank(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::Bool(_) | Value::Number(_) => false,
        Value::String(text) => {
            text.trim().is_empty() || serde_json::from_str(text).is_ok_and(|held| blank(&held))
        }
        Value::Array(items) => items.iter().all(blank),
        Value::Object(fields) => fields.values().all(blank),
    }
}

impl Part {
    /// What `failure` is, in one sentence for a person.
    pub(super) fn sentence(&self, failure: Failure<'_>, run: &RunOutcome) -> String {
        let (_, step, record) = failure;
        let (code, message) = (record.error.as_ref()).map_or(("", ""), |error| {
            (error.code.as_str(), error.message.as_str())
        });
        let said = record::cut(&plain(code, message));
        if code == PROVED {
            return said;
        }
        format!(
            "{}, task {} stops: {said}",
            self.place(failure, &said, run),
            step.id
        )
    }

    /// The data the step at `failing` stopped on: of the files read before it whose path is known,
    /// the one line that holds the value `said` quotes, the file that holds nothing yet when that
    /// may explain it, or the only one that holds data.
    fn place(&self, (failing, _, failure): Failure<'_>, said: &str, run: &RunOutcome) -> String {
        let feeds = |at: usize| {
            let from = reached(&self.links, std::iter::once(at));
            from.iter().any(|(task, _)| *task == failing)
        };
        let files: Vec<(&str, &Step, &TaskRecord)> = (self.steps.iter().enumerate())
            .filter(|(at, step)| step.reads.is_some() && feeds(*at))
            .filter_map(|(_, step)| {
                Some((step.reads.as_deref()?, step, run.records.get(&step.id)?))
            })
            .collect();
        let mut full = files.clone();
        full.retain(|(_, step, record)| !step.gave_nothing(record));
        if let Some(value) = quoted(said) {
            let lines: Vec<(&str, usize)> = (full.iter())
                .flat_map(|(path, _, record)| {
                    let text = record.output.as_str().unwrap_or_default();
                    let lines = text.lines().enumerate();
                    lines
                        .filter(|(_, line)| holds_value(line, &value))
                        .map(move |(at, _)| (*path, at + 1))
                })
                .collect();
            if let [(path, line)] = lines.as_slice() {
                return format!("on line {line} of {path}");
            }
        }
        let empty = (files.iter()).find(|(_, step, record)| step.explains(record, failure));
        match (empty, full.as_slice()) {
            (Some((path, ..)), _) => format!("on {path}, which holds no data yet"),
            (None, [(path, ..)]) => format!("on {path} as it is now"),
            _ => "on the files as they are now".to_owned(),
        }
    }
}

/// The text or the number a jq failure says it could not use (`cannot parse "N/A" as JSON: …`),
/// when it quotes one whole.
pub(super) fn quoted(said: &str) -> Option<String> {
    let (_, rest) = said.strip_prefix("cannot ")?.split_once(' ')?;
    let mut values = serde_json::Deserializer::from_str(rest).into_iter::<Value>();
    match values.next()?.ok()? {
        Value::String(text) => (!text.trim().is_empty()).then_some(text),
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    }
}

/// Whether `line` holds `value` whole: no letter or digit goes on right before or after it.
pub(super) fn holds_value(line: &str, value: &str) -> bool {
    line.match_indices(value).any(|(at, _)| {
        let (head, tail) = line.split_at(at);
        let goes_on = |next: Option<char>| next.is_some_and(char::is_alphanumeric);
        !goes_on(head.chars().next_back()) && !goes_on(tail.chars().nth(value.chars().count()))
    })
}
