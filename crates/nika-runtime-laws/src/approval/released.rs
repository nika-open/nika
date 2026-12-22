// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! What an answer releases beside the content its ticket hashes (NEP-0013 law 1), name by name:
//! the record a ticket carries, its journaled text, and what changed between two of them, in
//! words. The runtime computes the names and the digests; nothing here reads a value.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use serde_json::{Value, json};

/// The recipe of the digests and of their journaled text.
const RECIPE: u64 = 1;

/// What an answer releases, name by name: a digest for each thing it covers, the names it does
/// not cover, the tasks it lets run and the ones already done. One pointer wide: a ticket
/// travels in the futures of a whole run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Released(Arc<Names>);

#[derive(Debug, Clone, PartialEq, Eq)]
struct Names {
    /// Each covered name and the blake3 hex of what it stood for: `question`, `tasks.<id>` (a
    /// task's definition), `tasks.<id>.<part>` (its `model`, `access`, `skills`, `workflow`,
    /// `permits`, `items` or `output`), `const.<name>`, `inputs.<name>`, `secrets.<name>`.
    covers: BTreeMap<String, String>,
    /// The names read whose value the ticket cannot hold: an output not settled when the gate
    /// asked, or one a resume runs again; a secret's value; a value that carries a secret.
    not_covered: BTreeSet<String>,
    /// The gated tasks the answer lets run.
    lets_run: BTreeSet<String>,
    /// Those of them an earlier leg ran to its end: they run a second time.
    ran_before: BTreeSet<String>,
    /// The gated tasks an earlier leg finished: no answer runs them again.
    already_done: BTreeSet<String>,
}

impl Released {
    /// Read back [`Self::to_json`]. `None` = another recipe or another shape: the ticket then
    /// covers nothing, and the gate asks again.
    #[must_use]
    pub fn from_json(text: &str) -> Option<Self> {
        Self::from_value(&serde_json::from_str(text).ok()?)
    }

    /// Read back [`Self::value`], as [`Self::from_json`] reads its text.
    #[must_use]
    pub fn from_value(read: &Value) -> Option<Self> {
        if read.get("v").and_then(Value::as_u64) != Some(RECIPE) {
            return None;
        }
        let covers = (read.get("covers")?.as_object()?.iter())
            .map(|(name, digest)| Some((name.clone(), digest.as_str()?.to_owned())))
            .collect::<Option<_>>()?;
        let names = |key: &str| {
            (read.get(key)?.as_array()?.iter())
                .map(|name| name.as_str().map(str::to_owned))
                .collect::<Option<BTreeSet<String>>>()
        };
        Some(Self(Arc::new(Names {
            covers,
            not_covered: names("not_covered")?,
            lets_run: names("lets_run")?,
            ran_before: names("ran_before")?,
            already_done: names("already_done")?,
        })))
    }

    /// The one compact JSON text a frame journals.
    #[must_use]
    pub fn to_json(&self) -> String {
        self.value().to_string()
    }

    /// The canonical value of the ticket digest, of the journaled text and of
    /// the machine envelope.
    #[must_use]
    pub fn value(&self) -> Value {
        json!({
            "v": RECIPE,
            "covers": self.0.covers,
            "not_covered": self.0.not_covered,
            "lets_run": self.0.lets_run,
            "ran_before": self.0.ran_before,
            "already_done": self.0.already_done,
        })
    }

    /// The gated tasks an earlier leg finished, which no answer runs again.
    #[must_use]
    pub fn already_done(&self) -> &BTreeSet<String> {
        &self.0.already_done
    }

    /// The tasks the answer lets run a second time.
    #[must_use]
    pub fn ran_before(&self) -> &BTreeSet<String> {
        &self.0.ran_before
    }

    /// These names, saying of each task they let run whether it is one of `ran`: the tasks an
    /// earlier leg ran to their end.
    #[must_use]
    pub fn having_run(mut self, ran: &BTreeSet<String>) -> Self {
        let names = Arc::make_mut(&mut self.0);
        names.ran_before = names.lets_run.intersection(ran).cloned().collect();
        self
    }
}

/// What the digests in `covers` and the names in `not_covered` say an answer releases: it lets
/// `lets_run` run, and `already_done` is finished.
#[must_use]
pub fn released(
    covers: BTreeMap<String, String>,
    not_covered: BTreeSet<String>,
    (lets_run, already_done): (BTreeSet<String>, BTreeSet<String>),
) -> Released {
    Released(Arc::new(Names {
        covers,
        not_covered,
        lets_run,
        ran_before: BTreeSet::new(),
        already_done,
    }))
}

/// The names read `now` that `then` does not bind as they are: one whose digest moved, one it
/// never named, one it covered and that cannot be read any more. A name only `then` holds is
/// nothing the answer would let run now. Empty = the answer still says what it said.
fn moved<'n>(then: &Names, now: &'n Names) -> BTreeSet<&'n str> {
    let digests = (now.covers.iter()).filter(|(name, digest)| match then.covers.get(*name) {
        Some(was) => was != *digest,
        None => !then.not_covered.contains(*name),
    });
    let unread = (now.not_covered.iter()).filter(|name| !then.not_covered.contains(*name));
    (digests.map(|(name, _)| name.as_str()))
        .chain(unread.map(String::as_str))
        .collect()
}

/// The most changes one sentence names.
const NAMED: usize = 4;

/// What changed between what an answer released `then` and what it would release `now`, as the
/// subject and verb of a sentence that ends on « since … ». `None` = nothing did.
#[must_use]
pub fn changed(then: &Released, now: &Released) -> Option<String> {
    let (then, now) = (&*then.0, &*now.0);
    let names = moved(then, now);
    // A task whose definition moved says it all: neither the permits it uses now, nor its items,
    // nor its output are named beside it.
    let whole = |name: &str| {
        let task = name
            .strip_prefix("tasks.")
            .and_then(|rest| rest.split_once('.'));
        task.is_some_and(|(id, part)| {
            let known = then.covers.contains_key(&format!("tasks.{id}"));
            let edited = names.contains(format!("tasks.{id}").as_str());
            edited && (matches!(part, "output" | "permits" | "items") || !known)
        })
    };
    let said: Vec<String> = (names.iter())
        .filter(|name| !whole(name))
        .map(|name| in_words(name, then))
        .collect();
    let (last, first) = said.split_last()?;
    if first.is_empty() {
        return Some(last.clone());
    }
    if said.len() > NAMED {
        let shown = said[..NAMED].join(", ");
        return Some(format!(
            "{shown} and {} more have changed",
            said.len() - NAMED
        ));
    }
    Some(format!("{} and {last}", first.join(", ")))
}

/// One changed name in the words of the person who wrote the file.
fn in_words(name: &str, then: &Names) -> String {
    if name == QUESTION {
        return "the question has changed".to_owned();
    }
    let Some(task) = name.strip_prefix("tasks.") else {
        return format!("`{name}` has changed");
    };
    let (id, part) = task.split_once('.').unwrap_or((task, ""));
    match part {
        "" if then.covers.contains_key(name) => format!("task `{id}` was edited"),
        "" if then.already_done.contains(id) => format!("task `{id}`, already done, has changed"),
        "" => format!("task `{id}` was added"),
        "model" => format!("the model of task `{id}` has changed"),
        "access" => format!("the access of task `{id}` has changed"),
        "skills" => format!("a skill of task `{id}` was edited"),
        "workflow" => format!("the workflow task `{id}` calls was edited"),
        "permits" => format!("the permits task `{id}` uses have changed"),
        "items" => format!("the items of task `{id}` have changed"),
        _ => format!("the output of task `{id}` has changed"),
    }
}

/// The name of the question itself among the covered names: the gate as written and as shown.
pub const QUESTION: &str = "question";

#[cfg(test)]
#[allow(clippy::expect_used)] // REASON: test fixtures
mod tests;
