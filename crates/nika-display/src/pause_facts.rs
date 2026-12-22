// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! What the paused card says of an answer beside its question, read from the pause frame: why
//! the question is put again, the tasks already done, the ones the answer lets run, what it does
//! not cover, and until when it counts. The frame names tasks and values; it holds no value of
//! theirs.

use nika_event::Event;
use nika_types::resource::Value as FieldValue;
use nika_types::timestamp::Timestamp;
use serde_json::Value;

/// The facts of one pause, each list in the words the card prints.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct PauseFacts {
    /// Why a question already put to a person is put again.
    pub(crate) asked_again: Option<String>,
    already_done: Vec<String>,
    lets_run: Vec<String>,
    not_covered: Vec<String>,
    /// The last minute an answer counts in, and how many minutes the window lasts.
    until: Option<(String, i64)>,
}

impl PauseFacts {
    /// Read the facts of the `workflow_paused` frame `pause`. One that says none of them (an
    /// earlier engine's) gives none.
    pub(crate) fn of(pause: &Event) -> Self {
        let field = |key: &str| {
            let found = pause.fields.iter().find(|field| field.key == key);
            found.map(|field| &field.value)
        };
        let text = |key: &str| match field(key) {
            Some(FieldValue::String(text)) => Some(text.as_str()),
            _ => None,
        };
        let released: Value = text("approval_released")
            .and_then(|text| serde_json::from_str(text).ok())
            .unwrap_or_default();
        let names = |key: &str| {
            let names = released[key].as_array().into_iter().flatten();
            (names.filter_map(Value::as_str)).map(str::to_owned)
        };
        let count = |key: &str| match field(key) {
            Some(FieldValue::Int(count)) => Some(*count),
            _ => None,
        };
        let window = count("approval_minted_at_ms").zip(count("approval_ttl_seconds"));
        let lets_run: Vec<String> = names("lets_run").collect();
        let not_covered: Vec<String> = names("not_covered").collect();
        let ran: Vec<String> = names("ran_before").collect();
        let said = |task: &String| {
            let again = ran.contains(task).then_some(" (already ran once)");
            format!("{task}{}", again.unwrap_or_default())
        };
        Self {
            asked_again: text("asked_again").map(str::to_owned),
            already_done: names("already_done").collect(),
            not_covered: in_words(&not_covered, &lets_run),
            lets_run: lets_run.iter().map(said).collect(),
            until: window
                .and_then(|(asked, seconds)| Some((minute(asked, seconds)?, seconds / 60))),
        }
    }

    /// The card's lines, a label and its text each, in the order it prints them.
    pub(crate) fn lines(&self) -> Vec<(&'static str, String)> {
        let mut lines = Vec::new();
        let mut list = |label, names: &[String], after: &str| {
            if !names.is_empty() {
                lines.push((label, format!("{}{after}", names.join(" · "))));
            }
        };
        list("already done, not run again: ", &self.already_done, "");
        list("the answer lets run: ", &self.lets_run, "");
        // An answer to an agent lets its one call through, and no task.
        let still = if self.lets_run.is_empty() {
            " (the answer still counts if this changes)"
        } else {
            " (the answer still counts if this changes before those tasks run)"
        };
        list("not covered: ", &self.not_covered, still);
        if let Some((minute, minutes)) = &self.until {
            let until = format!("{minute} UTC, {minutes} minutes after the question");
            lines.push(("an answer counts until: ", until));
        }
        lines
    }
}

/// The most tasks named one by one for what they return.
const NAMED: usize = 3;

/// The names the answer does not cover, in the words of the person who wrote the file. What the
/// tasks it lets run return is said once for all of them: the line above names them.
fn in_words(names: &[String], lets_run: &[String]) -> Vec<String> {
    let (mut said, mut returns, mut behind) = (Vec::new(), Vec::new(), Vec::new());
    for name in names {
        let secret = (name.strip_prefix("secrets.")).and_then(|name| name.strip_suffix(".value"));
        let task = name.strip_prefix("tasks.").map(|task| task.split_once('.'));
        match (secret, task) {
            (Some(secret), _) => said.push(format!("the value of secret `{secret}`")),
            (None, Some(Some((task, "items")))) => {
                said.push(format!("the items of task `{task}` that hold a secret"));
            }
            (None, Some(Some((task, _)))) if lets_run.iter().any(|id| id == task) => {
                behind.push(format!("what task `{task}` returns"));
            }
            (None, Some(Some((task, _)))) => returns.push(format!("what task `{task}` returns")),
            (None, Some(None)) => said.push(format!("what `{}` does", &name["tasks.".len()..])),
            (None, None) => said.push(format!("the value of `{name}`")),
        }
    }
    if behind.len() > 1 {
        behind = vec!["what those tasks return".to_owned()];
    }
    if returns.len() > NAMED {
        let more = returns.split_off(NAMED).len();
        returns.push(format!("what {more} more return"));
    }
    said.into_iter().chain(returns).chain(behind).collect()
}

/// The minute, on a UTC clock, a window of `seconds` opened at `asked` (Unix ms) closes in.
fn minute(asked: i64, seconds: i64) -> Option<String> {
    let closes = asked.checked_add(seconds.checked_mul(1_000)?)?;
    let at = Timestamp::from_unix_ms(u64::try_from(closes).ok()?).to_string();
    let (_, clock) = at.split_once('T')?;
    clock.get(..5).map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said(names: &[&str], lets_run: &[&str]) -> Vec<String> {
        let own = |names: &[&str]| {
            names
                .iter()
                .map(|name| (*name).to_owned())
                .collect::<Vec<_>>()
        };
        in_words(&own(names), &own(lets_run))
    }

    /// A gate in front of a long file stays readable: what the tasks behind it return is one
    /// phrase, and the others are named up to three.
    #[test]
    fn what_an_answer_does_not_cover_stays_short() {
        let behind = ["tasks.plan.output", "tasks.queue.output"];
        assert_eq!(
            said(&behind[..1], &["plan", "queue"]),
            ["what task `plan` returns"]
        );
        assert_eq!(
            said(&behind, &["plan", "queue"]),
            ["what those tasks return"]
        );
        assert_eq!(
            said(&["tasks.draw.items"], &[]),
            ["the items of task `draw` that hold a secret"]
        );
        let beside = ["a", "b", "c", "d", "e"].map(|id| format!("tasks.{id}.output"));
        let beside: Vec<&str> = beside.iter().map(String::as_str).collect();
        let named = ["a", "b", "c"].map(|id| format!("what task `{id}` returns"));
        assert_eq!(said(&beside[..3], &["plan"]), named);
        let every = [&beside[..], &behind[..], &["secrets.token.value"]].concat();
        assert_eq!(
            said(&every, &["plan", "queue"]),
            [
                "the value of secret `token`",
                named[0].as_str(),
                named[1].as_str(),
                named[2].as_str(),
                "what 2 more return",
                "what those tasks return",
            ]
        );
    }
}
