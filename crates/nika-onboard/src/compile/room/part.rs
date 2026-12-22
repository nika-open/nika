// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The part of a candidate a room can run when some of its tasks need an effect a rehearsal
//! denies (a model, the network, a process, an MCP server, a person, a nested workflow): the
//! tasks that depend on none of them, by the engine's own graph (values, order, fan-in, cleanup
//! and the reads of a recovery). One model step used to keep a whole file out of the room, and a
//! file whose jq failed on its first run, before that step, was answered ready
//! (nika-open/nika#2566).
//!
//! Only a failure that is the file's own ([`OWN_FAULTS`]) changes what the candidate is answered:
//! it is reported as a failure of a whole rehearsal is, the first such one whatever else failed
//! before it. Any other end keeps the refusal the candidate had, with what became of each task
//! told beside it: a part that passed is no evidence of the whole, and one that stopped says why.
//!
//! The whole candidate is admitted from its bytes alone, whatever part of it runs. One that calls
//! an MCP tool or a nested workflow is not admitted there (the room holds neither the project's
//! server registry nor the child's file), so no part of it is run.

use std::collections::{BTreeMap, VecDeque};

use nika_compile_cognition::rehearse::{Attempt, Partial, Rehearsal, RehearsalReport, judged_run};
use nika_compile_fidelity::behavior::RunEnd;
use nika_runtime::{RunOutcome, TaskRecord, TaskStatus};
use nika_schema::raw::{RawAction, RawInvokeTarget, RawTask, RawWorkflow};

use super::record;
use super::screen::{Refused, Screened, known};

mod place;
#[cfg(test)]
mod tests;

/// The codes a failure of the part is held against the file for, and sent back to its author: the
/// file asks for something wrong. Every other failure is told and never held, whatever it is: a
/// guard that stops on today's data, a limit the file sets on its own time (the room is slower
/// than a run), a file that is not there, data a tool cannot read, the room's bounds, the engine.
///
/// A code covers two cases, and nothing else in the failure tells them apart: for one,
/// `NIKA-BUILTIN-JQ-001` is a program that cannot compile, wrong whatever it reads, and a program
/// that breaks on the value it reads. So each is held only over the person's data as they stand
/// ([`Part::holds`]): a step that breaks on the very file it was written for would fail at its
/// first run. A file that holds nothing yet proves nothing of a program, unless jq names a value
/// that file cannot hold.
const OWN_FAULTS: &[&str] = &[
    // A program: jq that does not compile, or breaks on what it reads.
    JQ,
    // A `${{ }}`: a reference that does not resolve, a form outside the language, a wrong type.
    "NIKA-VAR-001",
    "NIKA-VAR-005",
    "NIKA-VAR-006",
    // An argument the tool refuses.
    "NIKA-BUILTIN-CONVERT-001",
    "NIKA-BUILTIN-DATE-001",
    "NIKA-BUILTIN-HASH-001",
    "NIKA-BUILTIN-VALIDATE-001",
    PROVED,
];

/// A jq program that does not compile, breaks on what it reads, or stops itself with `error`.
const JQ: &str = "NIKA-BUILTIN-JQ-001";

/// The room's own proof, after a run that passed: a filter that breaks on the null of a step the
/// day that step is skipped, and passes on a value in its place. It rests on no data of today.
const PROVED: &str = "NIKA-REHEARSAL-SKIPPED";

/// One task of the candidate.
#[derive(Debug)]
struct Step {
    id: String,
    /// Why the part leaves it out, when it does.
    left: Option<String>,
    /// How a stop of it is its own guard's, when it has one: « by » for `nika:assert`, « maybe
    /// by » for a jq program that calls `error` ([`Step::stopped_itself`]).
    guard: Option<&'static str>,
    /// It gives what files hold: it reads, lists or converts them.
    source: bool,
    /// It runs once per item.
    each: bool,
    /// The file it reads, when that is known before the run.
    reads: Option<String>,
    /// It reads what a run may give otherwise than the room does: an input of the workflow, or a
    /// listing's pattern or a jq program that was not known before the run.
    open: bool,
}

/// A step that failed in the run of the part: its index, itself and its record.
type Failure<'a> = (usize, &'a Step, &'a TaskRecord);

/// What a candidate's part leaves out, and what tells whether a failure of it is the file's own.
/// The tasks and outputs of the part are those of the [`Screened`] narrowed with it.
#[derive(Debug)]
pub(super) struct Part {
    /// The refusal of the whole candidate: its first task that needs a denied effect.
    refused: Refused,
    /// Every task of the candidate, in its order.
    steps: Vec<Step>,
    /// The candidate's graph, by task index: a task, and one that depends on it.
    links: Vec<(usize, usize)>,
}

impl Part {
    /// The part of `workflow`, parsed from `candidate`, that depends on no task of `denied` (each
    /// task index with its refusal, in the candidate's order), and `screened` narrowed to it;
    /// `None` when nothing is denied.
    ///
    /// # Errors
    /// The candidate's own refusal, alone, when the engine derives no graph of it.
    pub(super) fn of(
        (workflow, candidate): (&RawWorkflow, &str),
        screened: &mut Screened,
        mut denied: VecDeque<(usize, Refused)>,
    ) -> Result<Option<Self>, Refused> {
        let mut left: BTreeMap<usize, String> = (denied.iter())
            .map(|(task, refused)| (*task, refused.reason.clone()))
            .collect();
        let Some((_, refused)) = denied.pop_front() else {
            return Ok(None);
        };
        let Ok(graph) = nika_check::analyze(workflow) else {
            return Err(refused);
        };
        let links: Vec<(usize, usize)> = (graph.edges.iter().map(|edge| (edge.from, edge.to)))
            .chain((graph.recovery_reads.iter()).map(|read| (read.from, read.to)))
            .collect();
        let name = |task: usize| screened.tasks.get(task).map_or("", String::as_str);
        for (task, root) in reached(&links, left.keys().copied()) {
            left.entry(task).or_insert_with(|| {
                let (task, root) = (name(task), name(root));
                format!("task {task} depends on {root}, which is not rehearsed")
            });
        }
        let steps: Vec<Step> = (workflow.tasks.iter().enumerate())
            .map(|(at, task)| {
                let span = task.span.start.as_usize()..task.span.end.as_usize();
                let text = candidate.get(span).unwrap_or_default();
                Step::new(workflow, (&task.value, text), left.remove(&at))
            })
            .collect();
        let kept = |id: &String| (steps.iter()).any(|step| step.id == *id && step.left.is_none());
        screened.tasks.retain(&kept);
        for output in &mut screened.outputs {
            output.writers.retain(|(writer, _)| kept(writer));
        }
        screened.outputs.retain(|output| !output.writers.is_empty());
        Ok(Some(Self {
            refused,
            steps,
            links,
        }))
    }

    /// The refusal of the whole candidate, alone.
    #[cfg(test)]
    pub(super) fn into_refused(self) -> Refused {
        self.refused
    }

    /// The report of a candidate no task of which was run, for `why` when the part held one;
    /// `began` when a run was started and `why` is what ended it.
    pub(super) fn unrun(self, sha256: String, why: &str, began: bool) -> RehearsalReport {
        let left = (self.steps.into_iter())
            .map(|step| (step.id, step.left.unwrap_or_else(|| why.to_owned())))
            .collect();
        let stopped = began.then(|| why.to_owned());
        record::refused(sha256, self.refused)
            .with_partial(Partial::new(Vec::new(), left).with_stopped(stopped))
    }

    /// The report of the whole candidate once its part was run as `ran` tells (`run`: the
    /// runtime's own records, when it settled), over the observed `inputs` and the `targets`
    /// read back.
    pub(super) fn settled(
        self,
        mut ran: RehearsalReport,
        run: Option<&RunOutcome>,
        (inputs, targets): (&[String], &[String]),
    ) -> RehearsalReport {
        let end = judged_run("part", &ran, inputs, targets, &[]).end;
        let began = !matches!(ran.attempt, Attempt::NeverAttempted);
        let run = match (&ran.outcome, end, run) {
            (Rehearsal::NotRun { reason }, _, _) => {
                return self.unrun(ran.candidate_sha256, reason, began);
            }
            (_, RunEnd::InvalidHarness { reason } | RunEnd::NotRun { reason }, _) => {
                return self.unrun(ran.candidate_sha256, &reason, began);
            }
            (Rehearsal::Failed { code, message, .. }, _, None) => {
                let why = format!("the rehearsal did not start: {code} {message}");
                return self.unrun(ran.candidate_sha256, &why, began);
            }
            (_, _, None) => {
                let why = "the part left no record of its run";
                return self.unrun(ran.candidate_sha256, why, began);
            }
            (_, _, Some(run)) => run,
        };
        let failures: Vec<Failure<'_>> = (self.steps.iter().enumerate())
            .filter_map(|(at, step)| Some((at, step, run.records.get(&step.id)?)))
            .filter(|(_, _, record)| !run.ok && record.status == TaskStatus::Failure)
            .collect();
        let held = (failures.iter().copied()).find(|failure| self.holds(*failure, run));
        let stopped = (held.or(failures.first().copied())).map(|first| self.sentence(first, run));
        let held = held.map(|(_, step, record)| {
            let (outcome, failure) = record::failing(&step.id, record);
            ran.outcome = outcome;
            ran.observation.failure = Some(failure);
            step.id.clone()
        });
        let (mut rehearsed, mut left) = (Vec::new(), Vec::new());
        for step in self.steps {
            let out = step.left.clone();
            match out.or_else(|| step.unsettled(run, held.as_deref())) {
                Some(why) => left.push((step.id, why)),
                None => rehearsed.push(step.id),
            }
        }
        let partial = Partial::new(rehearsed, left).with_stopped(stopped);
        if held.is_some() {
            return ran.with_partial(partial);
        }
        record::refused(ran.candidate_sha256, self.refused).with_partial(partial)
    }

    /// Whether a failure is the file's own: one of [`OWN_FAULTS`], in a step that is no guard,
    /// proved whatever the data are or met over the person's data as they stand.
    fn holds(&self, (at, step, record): Failure<'_>, run: &RunOutcome) -> bool {
        let code = (record.error.as_ref()).map_or("", |error| error.code.as_str());
        OWN_FAULTS.contains(&code)
            && step.stopped_itself(record).is_none()
            && (code == PROVED || !self.clouded((at, record), run))
    }

    /// Whether the step at `failing`, or one it depends on, is open to another answer, was
    /// repaired of an error, or gave nothing of the files it reads, which may explain `failure`.
    fn clouded(&self, (failing, failure): (usize, &TaskRecord), run: &RunOutcome) -> bool {
        let clouds = (self.steps.iter().enumerate()).filter(|(at, step)| {
            step.open
                || run.records.get(&step.id).is_some_and(|record| {
                    let erred = record.error.is_some() || record.recovered_from.is_some();
                    step.explains(record, failure) || (erred && *at != failing)
                })
        });
        let clouds = reached(&self.links, clouds.map(|(at, _)| at));
        clouds.iter().any(|(task, _)| *task == failing)
    }
}

impl Step {
    /// `task`, written as `text`, `left` out for a reason or not.
    fn new(workflow: &RawWorkflow, (task, text): (&RawTask, &str), left: Option<String>) -> Self {
        let (tool, args) = match &task.action {
            RawAction::Invoke(invoke) => match &invoke.target {
                RawInvokeTarget::Tool(tool) => (tool.value.as_str(), invoke.args.as_ref()),
                RawInvokeTarget::Workflow(_) => ("", None),
            },
            _ => ("", None),
        };
        let telling = match tool {
            "nika:glob" => Some("pattern"),
            "nika:jq" => Some("expression"),
            _ => None,
        };
        let argument = |name: &str| known(workflow, args?.value.get(name)?);
        let written = telling.map(argument);
        let read = (tool == "nika:read").then(|| argument("path"));
        Self {
            id: task.id.value.clone(),
            left,
            guard: match tool {
                "nika:assert" => Some("by"),
                "nika:jq" if (written.iter().flatten()).any(|jq| calls_error(jq)) => {
                    Some("maybe by")
                }
                _ => None,
            },
            source: matches!(tool, "nika:read" | "nika:glob" | "nika:convert"),
            each: task.for_each.is_some(),
            reads: read.flatten(),
            open: reads_input(text) || matches!(written, Some(None)),
        }
    }

    /// How its own guard stopped this step, when that may be what `record` tells. A jq program
    /// that calls `error` stops itself with the text it wrote, which jq quotes; a failure of jq's
    /// own, a value it `cannot` use, is a failure of the program, whatever else it checks.
    fn stopped_itself(&self, record: &TaskRecord) -> Option<&'static str> {
        let own = (record.error.as_ref()).is_some_and(|error| jq_cannot(&error.message));
        self.guard.filter(|_| !own)
    }

    /// Why this step of the part is not rehearsed though the part ran, when it is not; `held` is
    /// the step whose failure the report names.
    fn unsettled(&self, run: &RunOutcome, held: Option<&str>) -> Option<String> {
        let id = &self.id;
        let Some(record) = run.records.get(id) else {
            return Some(format!(
                "task {id} left no record, as a cleanup leaves none"
            ));
        };
        match record.status {
            TaskStatus::Success => None,
            TaskStatus::Failure if held == Some(id.as_str()) => None,
            TaskStatus::Skipped => Some(format!("task {id} was skipped on the observed files")),
            TaskStatus::Failure => {
                let error = record.error.as_ref();
                let (code, message) = error.map_or(("", ""), |error| {
                    (error.code.as_str(), error.message.as_str())
                });
                let message = record::cut(message);
                Some(if let Some(by) = self.stopped_itself(record) {
                    format!("task {id} was stopped {by} its own guard: {message}")
                } else {
                    format!(
                        "task {id} failed, which its data or the room may explain: {code} {message}"
                    )
                })
            }
            _ => Some(format!("task {id} was not reached by the run of the part")),
        }
    }
}

/// Whether `message` is a failure of jq's own: a value it `cannot` use, or what the tool says in
/// its place when that value is the text of a JSON file. What a program gives to `error` is a
/// value, a text in its quotes, and is neither.
fn jq_cannot(message: &str) -> bool {
    let said = message.split_once(JQ).map_or("", |(_, said)| said);
    ["jq runtime error: cannot ", "`input` is a string "]
        .iter()
        .any(|own| {
            said.strip_prefix(" · ")
                .is_some_and(|said| said.starts_with(own))
        })
}

/// Whether a jq program calls `error`: the word itself, no field, variable, object key or string
/// of that one word. A word inside a longer string counts: in doubt, the program has a guard.
fn calls_error(program: &str) -> bool {
    names(program, "error", (b".$\"", b"\":"))
}

/// Whether a `${{ }}` of a task's `text` reads an input of the workflow, by a field, by brackets
/// or whole; the word in a sentence outside them is none.
fn reads_input(text: &str) -> bool {
    (text.split("${{").skip(1)).any(|rest| {
        let island = rest.rsplit_once("}}").map_or(rest, |(island, _)| island);
        names(island, "inputs", (b".'\"", b""))
    })
}

/// Whether `text` holds `name` as a whole word, none of `before` right before it and none of
/// `after` right after it.
fn names(text: &str, name: &str, (before, after): (&[u8], &[u8])) -> bool {
    let word = |byte: &u8| byte.is_ascii_alphanumeric() || *byte == b'_';
    text.match_indices(name).any(|(at, found)| {
        let (head, tail) = text.as_bytes().split_at(at);
        !(head.last()).is_some_and(|byte| word(byte) || before.contains(byte))
            && !(tail.get(found.len())).is_some_and(|byte| word(byte) || after.contains(byte))
    })
}

/// The tasks of `from` and every task that depends on one of them, nearest first, each with the
/// task of `from` it was reached from.
fn reached(links: &[(usize, usize)], from: impl Iterator<Item = usize>) -> Vec<(usize, usize)> {
    let mut met: Vec<(usize, usize)> = from.map(|task| (task, task)).collect();
    let mut at = 0;
    while let Some(&(task, root)) = met.get(at) {
        for (_, next) in links.iter().filter(|(producer, _)| *producer == task) {
            if !met.iter().any(|(known, _)| known == next) {
                met.push((*next, root));
            }
        }
        at += 1;
    }
    met
}
