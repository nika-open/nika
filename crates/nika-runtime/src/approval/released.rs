// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! What an answer releases, name by name (NEP-0013 law 1): the question, each task it lets run
//! with the permits that task can use, and what those tasks read: constants, inputs, secrets by
//! name, the outputs already settled. A task they wait for that has not settled is named by its
//! own definition and by what it reads, since its output is not known. A gated task an earlier
//! leg finished runs no more: only its output is named, where another task reads it. The ticket
//! carries one digest a name, never a value; a name whose value was not there to bind when the
//! gate asked is listed as not covered. A leg computes the same names from its own file and
//! values, and the answer binds only where each of them is what the ticket says.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use nika_runtime_laws::approval::{self as laws, Released};
use nika_schema::expression::NamespaceRef;
use nika_schema::raw::{RawTask, RawWorkflow};
use nika_schema::types::AfterPredicate;
use serde_json::{Value, json};

use super::{Closure, asks_its_own_question, is_prompt_task};
use crate::known_values;
use crate::record::{TaskRecord, TaskStatus, TerminalCause};
use crate::resume::{self, ResumeContext};

/// One value a gated task reads, by the name its author wrote.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Read {
    Const(String),
    Input(String),
    Secret(String),
    Output(String),
}

/// The values the templates of `task` read. A text that does not scan, or a namespace read
/// whole, reads every name the file declares there: the ticket names too much, never too little.
pub(super) fn reads_of(task: &RawTask, wf: &RawWorkflow, ctx: &ResumeContext) -> BTreeSet<Read> {
    let texts = resume::rendered_texts(task, ctx);
    let scanned = texts.as_ref().and_then(known_values::refs_of);
    let mut reads = BTreeSet::new();
    let refs = scanned.unwrap_or_else(|| {
        let upstreams = resume::referenced_upstreams(task).into_iter();
        reads.extend(upstreams.map(Read::Output));
        vec![
            NamespaceRef::Const(String::new()),
            NamespaceRef::Inputs(String::new()),
            NamespaceRef::Secrets(String::new()),
            NamespaceRef::Group(String::new()),
        ]
    });
    for named in &refs {
        read(named, wf, ctx, &mut reads);
    }
    reads
}

/// Add what one reference reads; an empty name is its namespace read whole.
fn read(named: &NamespaceRef, wf: &RawWorkflow, ctx: &ResumeContext, reads: &mut BTreeSet<Read>) {
    let mut add = |name: &str, declared: Vec<&String>, of: fn(String) -> Read| {
        if name.is_empty() {
            reads.extend(declared.into_iter().cloned().map(of));
        } else {
            reads.insert(of(name.to_owned()));
        }
    };
    match named {
        NamespaceRef::Const(name) => {
            add(
                name,
                wf.consts.iter().map(|(k, _)| &k.value).collect(),
                Read::Const,
            );
        }
        NamespaceRef::Inputs(name) => {
            add(
                name,
                wf.inputs.iter().map(|(k, _)| &k.value).collect(),
                Read::Input,
            );
        }
        NamespaceRef::Secrets(name) => {
            add(
                name,
                wf.secrets.iter().map(|(k, _)| &k.value).collect(),
                Read::Secret,
            );
        }
        NamespaceRef::Tasks { id, .. } => {
            add(
                id,
                wf.tasks.iter().map(|t| &t.value.id.value).collect(),
                Read::Output,
            );
        }
        NamespaceRef::Group(name) => {
            let members = (ctx.groups().iter())
                .filter(|(group, _)| name.is_empty() || *group == name)
                .flat_map(|(_, members)| members.iter().cloned());
            reads.extend(members.map(Read::Output));
        }
        // A loop local and a `with:` name hold what the texts above render; the facts of the
        // run come back from the trace.
        _ => {}
    }
}

/// The file and the values one leg reads.
#[derive(Clone, Copy)]
pub(crate) struct Leg<'a> {
    pub(crate) wf: &'a RawWorkflow,
    /// The records of the waves before the gate's.
    pub(crate) frozen: &'a BTreeMap<String, TaskRecord>,
    /// Those, what settled beside the gate, and what the journal settles on its own, behind the
    /// gate included (`task/replay.rs`).
    pub(crate) known: &'a BTreeMap<String, TaskRecord>,
    /// The tasks an earlier leg finished: this one runs none of them.
    pub(crate) done: &'a BTreeSet<String>,
    pub(crate) inputs: &'a BTreeMap<String, Value>,
    pub(crate) consts: &'a BTreeMap<String, Value>,
    pub(crate) ctx: &'a ResumeContext,
    /// The folder the run's relative paths start from.
    pub(crate) root: &'a Path,
}

/// The names of one answer, while they are gathered.
#[derive(Default)]
struct Names {
    covers: BTreeMap<String, String>,
    not_covered: BTreeSet<String>,
}

impl Names {
    /// Cover `name`, which stands for `value`. `None` = no digest can be taken.
    fn cover(&mut self, name: String, value: &Value) -> Option<()> {
        self.covers.insert(name, resume::jcs_blake3_hex(value)?);
        Some(())
    }

    /// Cover `name` where `value` is there to bind, and say it is not covered elsewhere.
    fn bind(&mut self, name: String, value: Option<&Value>) -> Option<()> {
        if let Some(value) = value {
            return self.cover(name, value);
        }
        self.not_covered.insert(name);
        Some(())
    }
}

impl<'a> Leg<'a> {
    /// The gated tasks of `closure` an earlier leg finished.
    pub(super) fn finished(self, closure: &Closure) -> BTreeSet<String> {
        (closure.tasks().filter(|id| self.done.contains(*id)))
            .map(str::to_owned)
            .collect()
    }

    /// The gated tasks of `closure` its answer may still let run: not the finished ones, nor the
    /// cleanup of one.
    fn unfinished(self, closure: &Closure) -> BTreeSet<String> {
        (closure.tasks().filter(|id| !self.done.contains(*id)))
            .filter(|id| {
                !self
                    .task(id)
                    .is_some_and(|task| self.cleans_up_a_finished(task))
            })
            .map(str::to_owned)
            .collect()
    }

    fn cleans_up_a_finished(self, task: &RawTask) -> bool {
        (task.after.iter()).any(|(id, predicate)| {
            matches!(predicate.value, AfterPredicate::Unwind) && self.done.contains(&id.value)
        })
    }

    /// Whether a task of `closure` is left to run: one nothing settled, a prompt that asks its
    /// own question apart.
    pub(super) fn leaves_any(self, closure: &Closure) -> bool {
        (self.unfinished(closure).iter())
            .filter(|id| !self.known.contains_key(*id))
            .any(|id| !self.task(id).is_some_and(asks_its_own_question))
    }

    /// What the answer to the gate `step` releases on this leg, `question` being the gate as it
    /// asks. `None` = a digest cannot be taken, so nothing can be signed.
    pub(super) fn released(
        self,
        step: &str,
        closure: &Closure,
        question: &Value,
    ) -> Option<Released> {
        let mut names = Names::default();
        names.cover(laws::QUESTION.to_owned(), question)?;
        let (behind, mut already_done) = (self.unfinished(closure), self.finished(closure));
        already_done.retain(|id| !self.task(id).is_some_and(is_prompt_task));
        self.name(step, behind.iter().cloned().collect(), &mut names)?;
        let mut lets_run = behind;
        lets_run.retain(|id| !self.task(id).is_some_and(asks_its_own_question));
        let tasks = (lets_run, already_done);
        Some(laws::released(names.covers, names.not_covered, tasks))
    }

    /// What the answer to an ask of the agent task `task` holds for: the task and what it reads,
    /// as a gate names the tasks behind it, and the items it runs over, since the question names
    /// one of them. An item that carries a secret has no digest: the list says it is there. `None`
    /// = a digest cannot be taken, so no answer to the ask counts.
    pub(super) fn ask(self, task: &RawTask) -> Option<Released> {
        let (id, mut names) = (&task.id.value, Names::default());
        self.name("", vec![id.clone()], &mut names)?;
        if task.for_each.is_some() {
            let name = format!("tasks.{id}.items");
            let items = resume::items_of(task, self.frozen, self.inputs, self.consts, self.ctx);
            let items = match items? {
                Value::Array(items) => items,
                whole => vec![whole],
            };
            let items: Vec<_> = (items.iter())
                .map(|item| (!self.ctx.carries_secret(item)).then(|| resume::journaled(item)))
                .collect();
            if items.iter().any(Option::is_none) {
                names.not_covered.insert(name.clone());
            }
            names.cover(name, &json!(items))?;
        }
        let none = (BTreeSet::new(), BTreeSet::new());
        Some(laws::released(names.covers, names.not_covered, none))
    }

    /// Name each task of `queue` and what it reads, for an answer to `step`.
    fn name(self, step: &str, mut queue: Vec<String>, names: &mut Names) -> Option<()> {
        let mut seen: BTreeSet<String> = queue.iter().cloned().collect();
        seen.insert(step.to_owned());
        while let Some(id) = queue.pop() {
            let Some(task) = self.task(&id) else { continue };
            self.definition(task, names)?;
            let permits = self.wf.permits.as_ref().map(|permits| &permits.value);
            if let Some(reach) = laws::reach(task, permits, self.root) {
                names.cover(format!("tasks.{id}.permits"), &reach)?;
            }
            let reads = reads_of(task, self.wf, self.ctx);
            for read in &reads {
                self.read(read, step, names)?;
            }
            let waits = nika_check::analyzer::edges::producer_ids(task);
            let read = reads.iter().filter_map(|read| match read {
                Read::Output(id) => Some(id.clone()),
                _ => None,
            });
            for producer in read.chain(waits) {
                let Some(task) = self.task(&producer) else {
                    continue;
                };
                if !seen.insert(producer.clone()) {
                    continue;
                }
                // A settled task is known by its output. One that has not settled is known by
                // its own definition and by what it reads.
                if self.output(&producer).is_some() || self.done.contains(&producer) {
                    self.definition(task, names)?;
                } else {
                    queue.push(producer);
                }
            }
        }
        Some(())
    }

    /// Name `task` as written, and beside it each part of its identity its text does not hold.
    /// A task the engine holds no identity for is covered by its text alone, and said not to be.
    fn definition(self, task: &RawTask, names: &mut Names) -> Option<()> {
        let name = format!("tasks.{}", task.id.value);
        let Some((written, parts)) = resume::definition_parts(task, self.ctx) else {
            names.not_covered.insert(name.clone());
            return names.cover(name, &resume::rendered_texts(task, self.ctx)?);
        };
        names.cover(name.clone(), &written)?;
        for (part, value) in parts {
            names.cover(format!("{name}.{part}"), &json!({ "is": value }))?;
        }
        Some(())
    }

    /// Name one value a task reads.
    fn read(self, read: &Read, step: &str, names: &mut Names) -> Option<()> {
        match read {
            Read::Const(name) => {
                let value = self.value(self.consts, name);
                names.bind(format!("const.{name}"), value.as_ref())
            }
            Read::Input(name) => {
                let value = self.value(self.inputs, name);
                names.bind(format!("inputs.{name}"), value.as_ref())
            }
            Read::Secret(name) => {
                names.not_covered.insert(format!("secrets.{name}.value"));
                names.cover(format!("secrets.{name}"), &self.declared(name)?)
            }
            // The gate's own output is the answer.
            Read::Output(id) if id == step => Some(()),
            Read::Output(id) => names.bind(format!("tasks.{id}.output"), self.output(id).as_ref()),
        }
    }

    pub(super) fn task(self, id: &str) -> Option<&'a RawTask> {
        (self.wf.tasks.iter().map(|task| &task.value)).find(|task| task.id.value == id)
    }

    /// The value `name` resolved to, `[]` where the leg holds none; `None` when it carries a
    /// secret, whose digest is never taken.
    fn value(self, bag: &BTreeMap<String, Value>, name: &str) -> Option<Value> {
        match bag.get(name) {
            Some(value) if self.ctx.carries_secret(value) => None,
            Some(value) => Some(json!([value])),
            None => Some(json!([])),
        }
    }

    /// The secret `name` as the file declares it: its store, its key and where it may go, never
    /// its value. `None` = the declaration has no JSON form.
    fn declared(self, name: &str) -> Option<Value> {
        let secret = (self.wf.secrets.iter())
            .find(|(declared, _)| declared.value == name)
            .map(|(_, secret)| &secret.value);
        Some(json!({ "declared": serde_json::to_value(secret).ok()? }))
    }

    /// The output task `id` settled with, where a resume of this leg serves that same output:
    /// a success with a resume identity, whose value the journal holds whole and no secret is
    /// in. Its `output:` programs come with it, since a reader may read what they bind.
    fn output(self, id: &str) -> Option<Value> {
        let task = self.task(id)?;
        let record = self.known.get(id)?;
        // Beside the gate, another gate is judged on its own and a recovery is evaluated again.
        let settled = self.frozen.contains_key(id)
            || (record.cause == TerminalCause::Normal && !is_prompt_task(task));
        if !settled || record.status != TaskStatus::Success {
            return None;
        }
        resume::stamp(task, self.known, self.inputs, self.consts, self.ctx)?;
        let output = resume::journaled(&record.output);
        if resume::withholds_bytes(&output) || self.ctx.carries_secret(&output) {
            return None;
        }
        let bindings: BTreeMap<&str, &str> = (task.extract.iter())
            .map(|(name, program)| (name.value.as_str(), program.value.as_str()))
            .collect();
        Some(json!({ "output": output, "bindings": bindings }))
    }
}
