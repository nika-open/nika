// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Sample answers (`nika test`): the answer a model step gives, read from a case file instead
//! of a model, so a workflow's branches can be rehearsed offline.
//!
//! A case file is JSON data, never a program:
//!
//! ```text
//! {"nika_case": 1, "samples": {"<task id>": {"answer": <value>, "items": {"<n>": <value>}}}}
//! ```
//!
//! A sample names an `infer:` or `agent:` task. `answer` answers its step; under `for_each:`,
//! `items` gives the item at zero-based index `<n>` its own answer and `answer` answers the
//! others. A step with no answer of its own keeps the run's model, as a task with no sample
//! does. An `agent:` sample is the loop's final result alone: no turn is played and no tool
//! runs. Any other key, and any `nika_case` but 1, is refused.
//!
//! [`SampleBook::admit`] judges every sample against its task before any task runs. The value
//! must conform to the task's effective schema (`schema:`, else the projection of `returns:`;
//! a task that declares neither answers text, so its sample is a string), judged by the
//! structured lane's own validator ([`nika_verb_infer::conforms`]): a violation is
//! `NIKA-INFER-002`, named by task, item and JSON pointer. A sample for a task the workflow
//! does not have, for a task that asks no model, or for an item its task never has (a task
//! that does not fan out, an index past a literal list) is refused the same way.
//!
//! The runtime serves an admitted book where the step would send its request, after every
//! check that comes before the send (`dispatch.rs`): no provider is called, and the step
//! carries no usage, no spend and no served model. Only `nika test` admits a case file; every
//! other run holds an empty book, which still counts the steps its model answered
//! ([`ModelSteps`]).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::sync::{Mutex, PoisonError};

use nika_dataflow::TaskRecord;
use nika_schema::raw::{ForEachValue, RawAction, RawTask, RawWorkflow};
use serde_json::Value;

use crate::AnswerUnused;

/// The case file format this engine reads (`nika_case`).
const CASE_FORMAT: u64 = 1;

/// One task's sample: its answer, and the answers of single `for_each` items by index.
#[derive(Debug)]
struct Sample {
    answer: Option<Value>,
    items: BTreeMap<usize, Value>,
}

/// What a run served from its book, and the steps its model answered.
#[derive(Debug, Default)]
struct Tally {
    /// The tasks whose step reached its sample, by task id, each with the item index of every
    /// step a sample answered (`None` off a fan-out): empty when no step found an answer.
    served: BTreeMap<String, BTreeSet<Option<usize>>>,
    sampled: u32,
    agent_sampled: u32,
    answered: u32,
}

/// The samples a run serves, by task id, each admitted against its task before any task runs
/// ([`Self::admit`]), and the tally of the run's model steps by what answered them. A runtime
/// runs one workflow, so its tally is that run's.
#[derive(Debug, Default)]
pub struct SampleBook {
    samples: BTreeMap<String, Sample>,
    tally: Mutex<Tally>,
}

impl SampleBook {
    /// Read the case file `text` and judge each of its samples against the task it names in
    /// `wf` (module docs): the book, or every refusal. A text that is not a case file this
    /// engine reads is one refusal.
    ///
    /// # Errors
    ///
    /// Every refusal, ordered by task id: nothing may run.
    pub fn admit(text: &str, wf: &RawWorkflow) -> Result<Self, Vec<SampleRefusal>> {
        let samples = parse(text).map_err(|why| vec![SampleRefusal::Format(why)])?;
        let refusals: Vec<SampleRefusal> = (samples.iter())
            .flat_map(|(id, sample)| judge(wf, id, sample))
            .collect();
        if refusals.is_empty() {
            Ok(Self {
                samples,
                tally: Mutex::default(),
            })
        } else {
            Err(refusals)
        }
    }

    /// The answer the book holds for `task`, its item's under `for_each`, counted as served:
    /// `None` leaves the step to the run's model. `agent` marks an `agent:` step. A task whose
    /// step reaches its sample is recorded even when no answer fits the item, so an `items`
    /// entry no dispatched item matched is named unused ([`Self::steps`]).
    pub(crate) fn serve(&self, task: &str, item: Option<usize>, agent: bool) -> Option<Value> {
        let sample = self.samples.get(task)?;
        let answer = (item.and_then(|n| sample.items.get(&n))).or(sample.answer.as_ref());
        let mut tally = self.tally.lock().unwrap_or_else(PoisonError::into_inner);
        let served = tally.served.entry(task.to_owned()).or_default();
        let answer = answer?;
        served.insert(item);
        tally.sampled = tally.sampled.saturating_add(1);
        if agent {
            tally.agent_sampled = tally.agent_sampled.saturating_add(1);
        }
        Some(answer.clone())
    }

    /// Count a step the run's own model answered.
    pub(crate) fn model_answered(&self) {
        let mut tally = self.tally.lock().unwrap_or_else(PoisonError::into_inner);
        tally.answered = tally.answered.saturating_add(1);
    }

    /// The run's model steps by what answered them, and the samples it did not serve, ordered
    /// by task id: one whose task did not ask its model (why, read from `records` as for an
    /// unused `--answer`), and an `items` entry of a task that asked, no item of that index
    /// having been dispatched.
    pub(crate) fn steps(
        &self,
        wf: &RawWorkflow,
        records: &BTreeMap<String, TaskRecord>,
    ) -> ModelSteps {
        let tally = self.tally.lock().unwrap_or_else(PoisonError::into_inner);
        let mut unused = Vec::new();
        for (task, sample) in &self.samples {
            let Some(served) = tally.served.get(task) else {
                if let Some(why) = crate::unused_answers::why(wf, records, task) {
                    let task = task.clone();
                    unused.push(UnusedSample::Task { task, why });
                }
                continue;
            };
            let missed = (sample.items.keys()).filter(|n| !served.contains(&Some(**n)));
            unused.extend(missed.map(|n| UnusedSample::Item {
                task: task.clone(),
                item: *n,
            }));
        }
        ModelSteps {
            from_samples: tally.sampled,
            agent_from_samples: tally.agent_sampled,
            from_model: tally.answered,
            unused,
        }
    }
}

/// The samples of a case file, or why it is not one this engine reads.
fn parse(text: &str) -> Result<BTreeMap<String, Sample>, String> {
    let doc: Value = serde_json::from_str(text).map_err(|e| format!("it is not JSON ({e})"))?;
    let Value::Object(top) = doc else {
        return Err("a case file is one JSON object".to_owned());
    };
    if let Some(key) = (top.keys()).find(|key| !matches!(key.as_str(), "nika_case" | "samples")) {
        return Err(format!(
            "`{key}` is not a case file key: a case file holds `nika_case` and `samples`"
        ));
    }
    let declared = top.get("nika_case");
    if declared.and_then(Value::as_u64) != Some(CASE_FORMAT) {
        let found = declared.map_or_else(|| "none".to_owned(), ToString::to_string);
        return Err(format!(
            "this engine reads `\"nika_case\": {CASE_FORMAT}`, and the file declares {found}"
        ));
    }
    match top.get("samples") {
        None => Ok(BTreeMap::new()),
        Some(Value::Object(entries)) => (entries.iter())
            .map(|(id, entry)| sample(id, entry).map(|parsed| (id.clone(), parsed)))
            .collect::<Result<BTreeMap<String, Sample>, String>>(),
        Some(_) => Err("`samples` is an object, from a task id to its sample".to_owned()),
    }
}

/// One sample entry: `answer`, `items`, or both.
fn sample(id: &str, entry: &Value) -> Result<Sample, String> {
    let Value::Object(fields) = entry else {
        return Err(format!(
            "sample `{id}` is an object holding `answer`, `items`, or both"
        ));
    };
    if let Some(key) = (fields.keys()).find(|key| !matches!(key.as_str(), "answer" | "items")) {
        return Err(format!(
            "sample `{id}`: `{key}` is not a sample key: a sample holds `answer` and `items`"
        ));
    }
    let items = match fields.get("items") {
        None => BTreeMap::new(),
        Some(Value::Object(items)) => (items.iter())
            .map(|(key, value)| index(id, key).map(|n| (n, value.clone())))
            .collect::<Result<BTreeMap<usize, Value>, String>>()?,
        Some(_) => {
            return Err(format!(
                "sample `{id}`: `items` is an object, from an item index to its answer"
            ));
        }
    };
    let answer = fields.get("answer").cloned();
    if answer.is_none() && items.is_empty() {
        return Err(format!(
            "sample `{id}` holds no answer: give it `answer`, `items`, or both"
        ));
    }
    Ok(Sample { answer, items })
}

/// An `items` key: a zero-based index written in decimal digits, with no sign and no leading
/// zero, so two keys never name one item.
fn index(id: &str, key: &str) -> Result<usize, String> {
    let digits = !key.is_empty() && key.bytes().all(|b| b.is_ascii_digit());
    let canonical = digits && (key == "0" || !key.starts_with('0'));
    (key.parse::<usize>().ok())
        .filter(|_| canonical)
        .ok_or_else(|| {
            format!("sample `{id}`: item `{key}` is not an item index (`0`, `1`, `2`, …)")
        })
}

/// The refusals of one sample against the workflow: none when it may be served.
fn judge(wf: &RawWorkflow, id: &str, sample: &Sample) -> Vec<SampleRefusal> {
    let task = (wf.tasks.iter()).find(|task| task.value.id.value == id);
    let Some(task) = task.map(|task| &task.value) else {
        return vec![SampleRefusal::UnknownTask {
            task: id.to_owned(),
        }];
    };
    let declared = match &task.action {
        RawAction::Infer(action) => action.schema.as_ref(),
        RawAction::Agent(action) => action.schema.as_ref(),
        other => {
            return vec![SampleRefusal::NotAModelStep {
                task: id.to_owned(),
                verb: other.verb(),
            }];
        }
    };
    let literal = literal_items(task);
    let fans_out = task.for_each.is_some();
    let mut refusals: Vec<SampleRefusal> = (sample.items.keys())
        .filter(|n| !fans_out || literal.is_some_and(|count| **n >= count))
        .map(|n| SampleRefusal::NoSuchItem {
            task: id.to_owned(),
            item: *n,
            items: literal,
        })
        .collect();
    let schema = effective_schema(task, declared);
    let answers = (sample.answer.iter().map(|value| (None, value)))
        .chain(sample.items.iter().map(|(n, value)| (Some(*n), value)));
    for (item, value) in answers {
        let Err(found) = nika_verb_infer::conforms(value, &schema) else {
            continue;
        };
        refusals.extend(
            found
                .into_iter()
                .map(|(pointer, words)| SampleRefusal::Breaks {
                    task: id.to_owned(),
                    item,
                    pointer,
                    words,
                }),
        );
    }
    refusals
}

/// The items of a task's literal `for_each:` list: `None` for a collection the run resolves,
/// or a task that does not fan out.
fn literal_items(task: &RawTask) -> Option<usize> {
    match task.for_each.as_ref().map(|spanned| &spanned.value) {
        Some(ForEachValue::List(Value::Array(items))) => Some(items.len()),
        _ => None,
    }
}

/// The schema a task's answer meets: `schema:`, else `lower(returns)` (the dispatch's own
/// [`crate::dispatch::task_schema`]), else text.
fn effective_schema(task: &RawTask, declared: Option<&nika_schema::Spanned<Value>>) -> Value {
    // Type expressions are self-contained: the run's name environment is empty too.
    let named: BTreeMap<String, nika_types::types::NikaType> = BTreeMap::new();
    let contract = crate::contract::TaskContract::of(task, &named);
    crate::dispatch::task_schema(declared, contract.as_ref())
        .unwrap_or_else(|| serde_json::json!({ "type": "string" }))
}

/// Why a case file cannot be served: nothing runs.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum SampleRefusal {
    /// The text is not a case file this engine reads: why.
    Format(String),
    /// The sample names a task the workflow does not have.
    UnknownTask {
        /// The id the sample names.
        task: String,
    },
    /// The sample names a task that asks no model.
    NotAModelStep {
        /// The task.
        task: String,
        /// Its verb.
        verb: &'static str,
    },
    /// An `items` entry names an item its task never has.
    NoSuchItem {
        /// The task.
        task: String,
        /// The index the entry names.
        item: usize,
        /// The items of the task's literal `for_each:` list; `None` when it does not fan out.
        items: Option<usize>,
    },
    /// An answer breaks its task's effective schema (`NIKA-INFER-002`).
    Breaks {
        /// The task.
        task: String,
        /// The item whose answer breaks it; `None` for `answer`.
        item: Option<usize>,
        /// The JSON pointer of the value the violation is about (`""` for the whole answer).
        pointer: String,
        /// The validator's words.
        words: String,
    },
}

impl fmt::Display for SampleRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Format(why) => write!(f, "not a case file this engine reads: {why}"),
            Self::UnknownTask { task } => {
                write!(f, "sample `{task}`: the workflow has no task `{task}`")
            }
            Self::NotAModelStep { task, verb } => write!(
                f,
                "sample `{task}`: an `{verb}:` task asks no model; a sample answers an \
                 `infer:` or `agent:` step"
            ),
            Self::NoSuchItem {
                task,
                item,
                items: None,
            } => write!(
                f,
                "sample `{task}` item {item}: the task does not fan out (no `for_each:`)"
            ),
            Self::NoSuchItem {
                task,
                item,
                items: Some(count),
            } => write!(
                f,
                "sample `{task}` item {item}: its `for_each:` lists {count} items, indexed \
                 from 0"
            ),
            Self::Breaks {
                task,
                item,
                pointer,
                words,
            } => {
                write!(f, "NIKA-INFER-002 · sample `{task}`")?;
                if let Some(n) = item {
                    write!(f, " item {n}")?;
                }
                if pointer.is_empty() {
                    write!(f, " · the whole answer: {words}")
                } else {
                    write!(f, " · at `{pointer}`: {words}")
                }
            }
        }
    }
}

/// A run's model steps by what answered them, and the samples it did not serve. A step is one
/// `infer:` or `agent:` dispatch that answered; each `for_each` item is one.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct ModelSteps {
    /// The steps a sample answered.
    pub from_samples: u32,
    /// Of those, the `agent:` steps: the loop's final result alone, no turn played, no tool run.
    pub agent_from_samples: u32,
    /// The steps the run's model answered (under `nika test`, the mock default).
    pub from_model: u32,
    /// The samples the run did not serve, ordered by task id.
    pub unused: Vec<UnusedSample>,
}

/// A sample the run did not serve.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum UnusedSample {
    /// The task did not ask its model: why, as for an unused `--answer`.
    Task {
        /// The task.
        task: String,
        /// Why its step did not run.
        why: AnswerUnused,
    },
    /// The task asked its model, and no item with this `items` index was dispatched.
    Item {
        /// The task.
        task: String,
        /// The index.
        item: usize,
    },
}

impl UnusedSample {
    /// The task the sample names.
    #[must_use]
    pub fn task(&self) -> &str {
        match self {
            Self::Task { task, .. } | Self::Item { task, .. } => task.as_str(),
        }
    }
}
