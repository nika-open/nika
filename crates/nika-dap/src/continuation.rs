// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! One resume, judged once for every door (ADR-099; ADR-156 section 3).
//!
//! `nika run --resume` and a resident's `resume` attempt judge a journal the
//! same way and in the same order: its chain first, then what it records of
//! its project, its workflow, its engine, its model seat, the inputs it was
//! given and its access, then the facts the run continues and the plan the
//! journal folds to. Each door brings what only it knows (the journal's
//! text, this project's fingerprint, the live access lanes, the inputs the
//! resumed run binds) and says the notices and refusals in its own voice. A
//! notice is handed over as the judgment meets it, so a door that prints
//! them keeps their order even when a refusal follows.

use std::collections::BTreeMap;
use std::path::Path;

use nika_event::settlement::{RunCause, RunSettlement, RunState};
use nika_event::{Event, EventKind};
use nika_runtime::approval::PausedApproval;
use nika_runtime::resume::{ResumePlan, ResumeUnverified};
use nika_runtime::{MissedSlots, RunFacts, ScheduledForSource};
use nika_schema::raw::RawWorkflow;
use nika_types::InputOrigin;
use nika_types::resource::Value as FieldValue;
use nika_types::timestamp::Timestamp;

use crate::resume::{
    AccessVerdict, CompatVerdict, InputsVerdict, LaneCarry, ModelVerdict, ProjectVerdict,
    SourceVerdict, TrustVerdict,
};
use crate::spill::held::{HeldValues, MAX_HELD_BYTES};

mod unserved;

/// What a resume of a run refused because a guarded file changed (`NIKA-1713`) is told.
const REFUSED_RUN: &str =
    "this run was refused because a guarded file changed · review the change, then start a new run";

/// The refusal of a resume of a run a changed world stopped (spec 10, standing consent (b)).
const WORLD_CHANGED_RUN: &str = "this run stopped because the world a standing consent record \
                                 bound changed · review the change, then start a new run";

/// The attestation a run resumed from a journal with no chain carries.
const UNCHAINED: &str = "the trace carries no tamper-evidence chain (a stream capture or a \
                         pre-0.96 journal) — the records were trusted without verification";

/// What a door knows about the resume it asks for.
#[derive(Debug, Clone, Copy)]
#[non_exhaustive]
pub struct ResumeAsk<'a> {
    journal: &'a Path,
    label: &'a str,
    workflow: &'a RawWorkflow,
    source: &'a str,
    engine: &'a str,
    project: Option<&'a str>,
    compat: Option<&'a str>,
    waive_broken_chain: bool,
    chain_required: bool,
    model_override: Option<&'a str>,
    access: Option<(&'a BTreeMap<String, LaneCarry>, Option<&'a str>)>,
    inputs: Option<&'a BTreeMap<String, InputOrigin>>,
    from: Option<&'a str>,
}

impl<'a> ResumeAsk<'a> {
    /// A resume of the journal at `journal` (named `label` in what is said
    /// about it), for `workflow` as `source` holds it, under engine `engine`.
    /// Nothing else is declared: no compatibility, no waiver, no model
    /// override, no access judgment until [`Self::with_access`] and no
    /// input judgment until [`Self::with_inputs`].
    #[must_use]
    pub const fn new(
        journal: &'a Path,
        label: &'a str,
        workflow: &'a RawWorkflow,
        source: &'a str,
        engine: &'a str,
    ) -> Self {
        Self {
            journal,
            label,
            workflow,
            source,
            engine,
            project: None,
            compat: None,
            waive_broken_chain: false,
            chain_required: false,
            model_override: None,
            access: None,
            inputs: None,
            from: None,
        }
    }

    /// This project's root fingerprint; `None` when it cannot be read.
    #[must_use]
    pub const fn with_project(mut self, fingerprint: Option<&'a str>) -> Self {
        self.project = fingerprint;
        self
    }

    /// The engine version a cross-version resume declares (`--resume-compat`).
    #[must_use]
    pub const fn with_compat(mut self, compat: Option<&'a str>) -> Self {
        self.compat = compat;
        self
    }

    /// Proceed over a broken chain (`--resume-unverified`), attested.
    #[must_use]
    pub const fn waiving_a_broken_chain(mut self, waive: bool) -> Self {
        self.waive_broken_chain = waive;
        self
    }

    /// Refuse a journal with no chain instead of trusting it unverified.
    #[must_use]
    pub const fn requiring_a_chain(mut self) -> Self {
        self.chain_required = true;
        self
    }

    /// The model override the resumed run declares (`--model`).
    #[must_use]
    pub const fn with_model_override(mut self, model: Option<&'a str>) -> Self {
        self.model_override = model;
        self
    }

    /// The access lanes the resumed run resolved, and the pin it declares.
    #[must_use]
    pub const fn with_access(
        mut self,
        live: &'a BTreeMap<String, LaneCarry>,
        pin: Option<&'a str>,
    ) -> Self {
        self.access = Some((live, pin));
        self
    }

    /// The origin of every input the resumed run binds, by input name
    /// (#1959): the caller's `--var` and `--inputs-json` bindings, and
    /// `file` for a workflow default. With them, an input the recorded run
    /// was given by its caller and this resume does not give refuses. `None`,
    /// the default, judges nothing: a door that hands the recorded run's own
    /// inputs to the resumed one, as a resident does for its job.
    #[must_use]
    pub const fn with_inputs(mut self, given: Option<&'a BTreeMap<String, InputOrigin>>) -> Self {
        self.inputs = given;
        self
    }

    /// Run again from this task, and every task after it (`--from`).
    #[must_use]
    pub const fn from_task(mut self, from: Option<&'a str>) -> Self {
        self.from = from;
        self
    }
}

/// What the judgment says on its way, in the order it meets it.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ResumeNotice {
    /// The journal has no chain: its records are trusted unverified.
    Unchained,
    /// The chain is broken and the resume was told to proceed anyway.
    BrokenChainWaived {
        /// The chain walk's finding.
        finding: String,
    },
    /// A torn tail was cut; what precedes it was recovered.
    Truncated {
        /// Where the journal tore, and what was recovered.
        note: String,
    },
    /// Whole frames of a kind this build does not read were skipped; the
    /// frames after them were read.
    Skipped {
        /// How many frames of which kinds.
        note: String,
    },
    /// Values kept beside the journal are missing or altered: no task is
    /// served from them.
    Unresolved {
        /// One `<kind>.<field> sha256:<16 hex>` per value.
        values: Vec<String>,
    },
    /// The journal's project binding is a field no verified chain protects.
    UnprotectedProject,
    /// The workflow changed since the journal recorded it.
    SourceChanged,
    /// A cross-version resume proceeds under a declared compatibility.
    CrossVersion {
        /// The engine version the journal recorded.
        recorded: String,
    },
    /// The model seat changed, as the resume declared.
    SeatChanged {
        /// The override the journal recorded.
        recorded: String,
        /// The override this resume declares.
        declared: String,
    },
    /// One model's access lane changed, as the resume's pin declared.
    AccessChanged {
        /// The model.
        model: String,
        /// The lane the journal recorded.
        was: String,
        /// The lane this resume runs it on.
        now: String,
    },
    /// The journal carries no resume key: everything runs.
    NoKeys,
    /// Finished tasks without a usable resume key that run again.
    Keyless {
        /// How many.
        count: usize,
    },
    /// Finished tasks that run again because the journal holds the bytes
    /// they returned by their length and digest only, and cannot hand them
    /// back. Said whatever the plan keeps, also when it keeps nothing.
    BytesWithheld {
        /// How many.
        count: usize,
    },
    /// Finished tasks that do not run again though the journal did not keep
    /// what they returned: nothing left to run reads it.
    DoneWithoutItsValue {
        /// The sentence that names them.
        note: String,
    },
    /// Finished `exec:` tasks that run again: something left to run reads
    /// their output, which holds a secret and is not kept.
    SecretRunsAgain {
        /// The sentence that names them.
        note: String,
    },
    /// Recorded human decisions do not count, the chain that bound them being
    /// waived: each gate asks again for what is left to run.
    GatesAskAgain {
        /// The gate tasks.
        tasks: Vec<String>,
    },
    /// Gates a standing consent record decided in an earlier leg ask again for what is left to
    /// run: a record applies only in a fresh run (spec 10 (k)).
    StandingGatesAskAgain {
        /// The gate tasks.
        tasks: Vec<String>,
    },
    /// Tasks the journal records as finished run again, since `--from` asked for it: what they
    /// do happens again.
    FinishedRunAgain {
        /// The task `--from` named.
        from: String,
        /// The finished tasks, by id.
        tasks: Vec<String>,
    },
}

/// Why a resume does not proceed.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ResumeRefusal {
    /// The chain is broken: the journal may have been edited, and the
    /// resume was not told to proceed over it.
    BrokenChain {
        /// The chain walk's finding.
        finding: String,
    },
    /// The recorded access lanes moved and no pin declared it.
    AccessMoved(String),
    /// The recorded run was given inputs by its caller that this resume does
    /// not give again (#1959): it would run on other values without a word.
    InputsMissing {
        /// The inputs left out, by name, sorted.
        names: Vec<String>,
        /// The sentence that names each one, how the recorded run was given
        /// it, and the two ways out.
        message: String,
    },
    /// A finished task has no result to serve, a task left to run reads it,
    /// and running the finished one again would repeat what it did: nothing
    /// ran.
    Unserved {
        /// The code a machine reads.
        why: RefusedWhy,
        /// The task to name in `--from` to run them all again, when one does.
        from: Option<String>,
        /// The sentence that names the task and why, short enough for a door
        /// to add its way out within the length it keeps of a message.
        message: String,
        /// The same said of the other tasks the resume would repeat, to print
        /// last; empty when there is none.
        others: String,
        /// The finished tasks that `--from` would run again and that act
        /// outside the engine, by name; empty without `from`.
        from_repeats: String,
        /// The finished tasks that act outside the engine, by name: a new
        /// run does what they did again.
        repeats: String,
    },
    /// Any other judgment: the journal cannot be read, or it belongs to
    /// another project, workflow, engine or model seat, or it has no chain
    /// where one is required, or `--from` names no task. The reason is the
    /// code a machine reads; the sentence is for the person.
    Refused(RefusedWhy, String),
}

/// Why a resume was refused, as the stable code `nika run --output json`
/// carries (#2287): the snake-case vocabulary of the run's other pre-run
/// refusals, never read back from the sentence.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RefusedWhy {
    /// The journal file could not be read.
    Unreadable,
    /// The file holds no event a resume can fold: empty, or its first line
    /// is not an event.
    NotAJournal,
    /// The journal carries no tamper-evidence chain where one is required.
    Unchained,
    /// Another project wrote the journal.
    ForeignProject,
    /// Another workflow wrote the journal.
    ForeignWorkflow,
    /// An engine this one does not continue wrote the journal.
    EngineChanged,
    /// The model seat changed in a way a resume does not ride.
    ModelChanged,
    /// The recorded run was refused because a guarded file changed.
    RefusedRun,
    /// A changed world stopped the recorded run.
    WorldChanged,
    /// `--from` names no task of the workflow.
    FromUnknown,
    /// The journal's recorded facts or inputs do not read.
    RecordUnreadable,
    /// A value a finished task recorded is more than a resume holds.
    ValueTooLarge,
    /// A finished effect has no result the journal can serve.
    EffectNotServed,
}

impl RefusedWhy {
    /// Every reason, so a door can prove each code is taught.
    pub const ALL: [Self; 13] = [
        Self::Unreadable,
        Self::NotAJournal,
        Self::Unchained,
        Self::ForeignProject,
        Self::ForeignWorkflow,
        Self::EngineChanged,
        Self::ModelChanged,
        Self::RefusedRun,
        Self::WorldChanged,
        Self::FromUnknown,
        Self::RecordUnreadable,
        Self::ValueTooLarge,
        Self::EffectNotServed,
    ];

    /// The code `nika run --output json` prints, and `nika explain` teaches.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::Unreadable => "resume_unreadable",
            Self::NotAJournal => "resume_not_a_journal",
            Self::Unchained => "resume_unchained",
            Self::ForeignProject => "resume_foreign_project",
            Self::ForeignWorkflow => "resume_foreign_workflow",
            Self::EngineChanged => "resume_engine_changed",
            Self::ModelChanged => "resume_model_changed",
            Self::RefusedRun => "resume_refused_run",
            Self::WorldChanged => "resume_world_changed",
            Self::FromUnknown => "resume_from_unknown",
            Self::RecordUnreadable => "resume_record_unreadable",
            Self::ValueTooLarge => "resume_value_too_large",
            Self::EffectNotServed => "resume_effect_not_served",
        }
    }
}

/// A resume that may proceed: what the resumed run is composed with.
#[non_exhaustive]
pub struct Continuation {
    /// The tasks served from the journal, and a mark for a finished one that runs again
    /// ([`nika_runtime::resume::PriorSuccess::reruns`]).
    pub plan: ResumePlan,
    /// The facts the continued run recorded; `None` on an older journal.
    pub run_facts: Option<RunFacts>,
    /// The approval ticket of a paused run.
    pub paused: Option<PausedApproval>,
    /// The engine version a declared compatibility crossed.
    pub compat: Option<String>,
    /// Set when the run proceeds without a verified chain.
    pub unverified: Option<ResumeUnverified>,
    /// The trace the resumed run continues.
    pub resumed_from: Option<String>,
    /// The tasks of this workflow that already succeeded and that the journal
    /// cannot serve, in its order: they run again, so what they do happens
    /// again, and a door says so before the run starts. A gate that asks again
    /// is named by its own notice.
    pub again: Vec<String>,
}

impl std::fmt::Debug for Continuation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Continuation")
            .field("plan", &self.plan.keys().collect::<Vec<_>>())
            .field("compat", &self.compat)
            .field("unverified", &self.unverified.is_some())
            .field("resumed_from", &self.resumed_from)
            .finish_non_exhaustive()
    }
}

/// Judge a resume of the journal whose text is `raw`, and fold it. A journal
/// whose terminal frame settled a run refused because a guarded file changed
/// (`NIKA-1713`) does not continue. Nor does one that would run a finished
/// effect again for a value a task left to run reads, unless
/// [`ResumeAsk::from_task`] asks for it.
///
/// # Errors
/// [`ResumeRefusal`]: the first judgment that refuses. The notices said
/// before it were handed to `notice` already.
pub fn continue_from(
    ask: &ResumeAsk<'_>,
    raw: &str,
    notice: &mut dyn FnMut(ResumeNotice),
) -> Result<Continuation, ResumeRefusal> {
    continue_within(ask, raw, notice, MAX_HELD_BYTES)
}

/// [`continue_from`], the resume holding at most `most` bytes of the values
/// kept beside the journal.
fn continue_within(
    ask: &ResumeAsk<'_>,
    raw: &str,
    notice: &mut dyn FnMut(ResumeNotice),
    most: u64,
) -> Result<Continuation, ResumeRefusal> {
    let unverified = trust(ask, raw, notice)?;
    let mut recovered = crate::recover::recover_events(raw, ask.label)
        .map_err(|error| ResumeRefusal::Refused(RefusedWhy::NotAJournal, error.to_string()))?;
    if let Some(note) = recovered.truncated_note.take() {
        notice(ResumeNotice::Truncated { note });
    }
    if let Some(note) = recovered.skipped_note(ask.label) {
        notice(ResumeNotice::Skipped { note });
    }
    // The frames of the run itself read back whole; those of its tasks as the fold holds them.
    let of_the_run =
        crate::spill::rehydrate_where(&mut recovered.events, ask.journal, |event, _| {
            !of_a_task(event.kind)
        });
    let events = recovered.events;
    let compat = judge_recording(ask, &events, unverified.is_some(), notice)?;
    refuse_a_closed_run(&events)?;
    // Facts fold only after the trust, project, source and access judgments.
    let run_facts = recorded_facts(&events)
        .map_err(|message| ResumeRefusal::Refused(RefusedWhy::RecordUnreadable, message))?;
    let mut kept = HeldValues::beside(ask.journal, most);
    let fold = crate::resume::fold_kept(&events, &mut kept);
    let forced = (ask
        .from
        .map(|from| crate::resume::forced_by(ask.workflow, from)))
    .transpose()
    .map_err(|message| ResumeRefusal::Refused(RefusedWhy::FromUnknown, message))?
    .unwrap_or_default();
    // Before any notice: each says what runs again, and where this refuses nothing does.
    let judged = unserved::judge(ask.workflow, &events, &fold, &forced, &mut kept)?;
    let unresolved = [of_the_run.unresolved, kept.unresolved].concat();
    if !unresolved.is_empty() {
        notice(ResumeNotice::Unresolved { values: unresolved });
    }
    let nothing_kept = fold.plan.is_empty() && judged.done.is_empty();
    judged.say(nothing_kept, notice);
    let mut plan = fold.plan;
    plan.extend(judged.done);
    unserved::mark_effects(ask.workflow, &events, &mut plan);
    let mut again = crate::resume::completed_outside(&events, &plan);
    again.extend(fold.lost.iter().cloned());
    again.retain(|task| {
        !fold.standing_asked.contains(task)
            && !forced.contains(task)
            && !judged.secret.contains(task)
            && (ask.workflow.tasks.iter()).any(|declared| declared.value.id.value == *task)
    });
    // Nothing serves a finished task whose record is lost, and a question that lets it run says
    // that it ran once. `--from` names every finished task it runs again.
    let marked = match ask.from {
        None => fold.lost,
        Some(_) => fold.finished,
    };
    for task in marked {
        (plan.entry(task)).or_insert_with(nika_runtime::resume::PriorSuccess::run_again);
    }
    // A standing consent record applies only in a fresh run (spec 10 (k)): the fold withdrew
    // every decision one took, and those gates ask again for what is left to run.
    if !fold.standing_asked.is_empty() {
        notice(ResumeNotice::StandingGatesAskAgain {
            tasks: fold.standing_asked,
        });
    }
    if unverified.is_some() {
        // A decision is a credential, and the chain that bound it is waived.
        let asked = crate::resume::strip_gate_records(&mut plan, ask.workflow);
        if !asked.is_empty() {
            notice(ResumeNotice::GatesAskAgain { tasks: asked });
        }
    }
    if let Some(from) = ask.from {
        run_again_from(&mut plan, ask.workflow, from, notice)?;
    }
    Ok(Continuation {
        plan,
        run_facts,
        paused: fold.paused,
        compat,
        unverified,
        resumed_from: crate::resume::trace_run_id(&events),
        again,
    })
}

/// Whether a frame of `kind` is one the fold reads for its task.
fn of_a_task(kind: EventKind) -> bool {
    matches!(
        kind,
        EventKind::TaskCompleted
            | EventKind::TaskCacheHit
            | EventKind::TaskFailed
            | EventKind::TaskItems
    )
}

/// A journal of this workflow and project whose run was refused does not
/// fold. Nor does a run a changed world stopped: its gates passed on a record
/// that no longer vouches for the world, and continuing it would act on that
/// world.
fn refuse_a_closed_run(events: &[Event]) -> Result<(), ResumeRefusal> {
    let refused = |why, message: &str| Err(ResumeRefusal::Refused(why, message.to_owned()));
    if refused_for_a_changed_guarded_file(events) {
        return refused(RefusedWhy::RefusedRun, REFUSED_RUN);
    }
    if stopped_for_a_changed_world(events) {
        return refused(RefusedWhy::WorldChanged, WORLD_CHANGED_RUN);
    }
    Ok(())
}

/// Apply `--from`, and say which finished tasks it runs again: a mail one of them sent is
/// sent again.
fn run_again_from(
    plan: &mut ResumePlan,
    workflow: &RawWorkflow,
    from: &str,
    notice: &mut dyn FnMut(ResumeNotice),
) -> Result<(), ResumeRefusal> {
    let tasks = crate::resume::run_again_from(plan, workflow, from)
        .map_err(|message| ResumeRefusal::Refused(RefusedWhy::FromUnknown, message))?;
    if !tasks.is_empty() {
        let from = from.to_owned();
        notice(ResumeNotice::FinishedRunAgain { from, tasks });
    }
    Ok(())
}

/// Whether the last terminal frame of `events` settled the run `failed` · `refused` with
/// `NIKA-1713`: a guarded file changed while it ran. Such a run is not continued; a new run
/// starts once the change is reviewed.
#[must_use]
pub fn refused_for_a_changed_guarded_file(events: &[Event]) -> bool {
    let changed = nika_kernel::prelude::codes::NIKA_1713.to_string();
    RunSettlement::from_events(events).is_some_and(|settled| {
        settled.state == RunState::Failed
            && settled.cause == RunCause::Refused
            && (settled.error.as_ref()).is_some_and(|error| error.code == changed)
    })
}

/// Whether the last terminal frame of `events` settled the run `failed` · `refused` with
/// `NIKA-SEC-010` `approval.world_changed`: a read after a gate passed on a standing consent
/// record found the world the record bound changed. Such a run is not continued.
#[must_use]
pub fn stopped_for_a_changed_world(events: &[Event]) -> bool {
    RunSettlement::from_events(events).is_some_and(|settled| {
        settled.state == RunState::Failed
            && settled.cause == RunCause::Refused
            && (settled.error.as_ref()).is_some_and(|error| {
                error.code == "NIKA-SEC-010" && error.message.contains("approval.world_changed")
            })
    })
}

/// The chain verdict, before anything is folded: `None` when it holds.
fn trust(
    ask: &ResumeAsk<'_>,
    raw: &str,
    notice: &mut dyn FnMut(ResumeNotice),
) -> Result<Option<ResumeUnverified>, ResumeRefusal> {
    match crate::resume::judge_trust(raw) {
        TrustVerdict::Verified => Ok(None),
        TrustVerdict::Unverifiable if ask.chain_required => Err(ResumeRefusal::Refused(
            RefusedWhy::Unchained,
            format!(
                "{} carries no tamper-evidence chain: its records cannot be verified",
                ask.label
            ),
        )),
        TrustVerdict::Unverifiable => {
            notice(ResumeNotice::Unchained);
            Ok(Some(ResumeUnverified::Unchained(UNCHAINED.to_owned())))
        }
        TrustVerdict::Tampered { finding } if ask.waive_broken_chain => {
            notice(ResumeNotice::BrokenChainWaived {
                finding: finding.clone(),
            });
            Ok(Some(ResumeUnverified::Declared(finding)))
        }
        TrustVerdict::Tampered { finding } => Err(ResumeRefusal::BrokenChain { finding }),
    }
}

/// What the journal recorded of its project, workflow, engine, model seat,
/// inputs and access, against this resume. Returns the declared
/// compatibility a cross-version resume rides.
fn judge_recording(
    ask: &ResumeAsk<'_>,
    events: &[Event],
    unverified: bool,
    notice: &mut dyn FnMut(ResumeNotice),
) -> Result<Option<String>, ResumeRefusal> {
    // The project first: a journal of another project has nothing else to
    // judge, and no notice may describe a run that never happens.
    if unverified {
        notice(ResumeNotice::UnprotectedProject);
    }
    if let ProjectVerdict::Refuse(message) = crate::resume::judge_project(events, ask.project) {
        return Err(ResumeRefusal::Refused(RefusedWhy::ForeignProject, message));
    }
    let id = ask.workflow.workflow.as_ref().map(|w| w.value.as_str());
    match crate::resume::judge_source(events, id, ask.source) {
        SourceVerdict::Foreign(message) => {
            return Err(ResumeRefusal::Refused(RefusedWhy::ForeignWorkflow, message));
        }
        SourceVerdict::Changed => notice(ResumeNotice::SourceChanged),
        SourceVerdict::Unbound | SourceVerdict::Same => {}
    }
    let version = crate::resume::judge_version(events, ask.engine);
    let compat = match crate::resume::judge_resume(&version, ask.compat) {
        CompatVerdict::Proceed { compat_with } => compat_with,
        CompatVerdict::Refuse(message) => {
            return Err(ResumeRefusal::Refused(RefusedWhy::EngineChanged, message));
        }
    };
    if let Some(recorded) = &compat {
        notice(ResumeNotice::CrossVersion {
            recorded: recorded.clone(),
        });
    }
    let recorded = crate::resume::trace_model_override(events);
    match crate::resume::judge_model(recorded.as_deref(), ask.model_override) {
        ModelVerdict::Proceed { changed } => {
            if let Some((recorded, declared)) = changed {
                notice(ResumeNotice::SeatChanged { recorded, declared });
            }
        }
        ModelVerdict::Refuse(message) => {
            return Err(ResumeRefusal::Refused(RefusedWhy::ModelChanged, message));
        }
    }
    judge_given_inputs(ask, events)?;
    if let Some((live, pin)) = ask.access {
        let recorded = crate::resume::trace_access_lanes(events);
        match crate::resume::judge_access(recorded.as_ref(), live, pin) {
            AccessVerdict::Proceed { changed } => {
                for (model, was, now) in changed {
                    notice(ResumeNotice::AccessChanged { model, was, now });
                }
            }
            AccessVerdict::Refuse(message) => return Err(ResumeRefusal::AccessMoved(message)),
        }
    }
    Ok(compat)
}

/// The inputs the journal's run was given by its caller, against the ones
/// this resume gives (#1959). A door that declared none is not judged.
fn judge_given_inputs(ask: &ResumeAsk<'_>, events: &[Event]) -> Result<(), ResumeRefusal> {
    let Some(given) = ask.inputs else {
        return Ok(());
    };
    let recorded = crate::resume::trace_input_origins(events)
        .map_err(|message| ResumeRefusal::Refused(RefusedWhy::RecordUnreadable, message))?;
    let paused = events
        .iter()
        .any(|event| event.kind == EventKind::WorkflowPaused);
    match crate::resume::judge_inputs(recorded.as_ref(), ask.workflow, given, paused) {
        InputsVerdict::Missing { names, message } => {
            Err(ResumeRefusal::InputsMissing { names, message })
        }
        InputsVerdict::Proceed => Ok(()),
    }
}

/// The lane a resolved access plan runs each model on, as a journal's boot
/// manifest records it: the access and the pin that names it, keyed by the
/// model, with the task when the route is that task's own. What
/// [`ResumeAsk::with_access`] judges the recorded lanes against.
#[must_use]
pub fn live_lanes(plan: &nika_providers::ExecutionAccessPlan) -> BTreeMap<String, LaneCarry> {
    plan.admitted()
        .map(|(row, lane)| {
            let flag = crate::resume::pin_flag(&lane.plan.access, Some(lane.plan.chosen.as_str()));
            (row.label(), (lane.plan.access.clone(), flag))
        })
        .collect()
}

/// The text of the journal at `path`, for a door with no reader of its
/// own: a resident resuming an interrupted attempt.
///
/// # Errors
/// [`ResumeRefusal::Refused`]: the journal cannot be read.
pub fn read_journal(path: &Path, label: &str) -> Result<String, ResumeRefusal> {
    let read = std::fs::read_to_string(path); // seam-bypass-ok: L4 reading an interrupted run's journal, as `attempt::lost_journal` does
    read.map_err(|error| {
        ResumeRefusal::Refused(
            RefusedWhy::Unreadable,
            format!("cannot read {label}: {error}"),
        )
    })
}

/// The facts the continued run recorded on its first manifest (spec 04 and
/// 17): value facts, never execution, cost or approval authority. A journal
/// that records none answers `None`; a partial or malformed fact refuses
/// rather than change silently.
///
/// # Errors
/// The message naming the malformed field.
pub fn recorded_facts(events: &[Event]) -> Result<Option<RunFacts>, String> {
    let Some(started) = events
        .iter()
        .find(|event| event.kind == EventKind::WorkflowStarted)
    else {
        return Ok(None);
    };
    let at = field(started, "scheduled_for")?;
    let source = field(started, "scheduled_for_source")?;
    let missed = field(started, "missed")?;
    if at.is_none() && source.is_none() && missed.is_none() {
        return Ok(None);
    }
    let at = instant(
        at.ok_or_else(|| malformed("scheduled_for"))?,
        "scheduled_for",
    )?;
    let source = match source.ok_or_else(|| malformed("scheduled_for_source"))? {
        "slot" => ScheduledForSource::Slot,
        "at" => ScheduledForSource::At,
        "start" => ScheduledForSource::Start,
        _ => return Err(malformed("scheduled_for_source")),
    };
    let mut facts = RunFacts::default();
    facts.scheduled_for = Some((at, source));
    facts.missed = missed.map(silence).transpose()?;
    Ok(Some(facts))
}

fn malformed(field: &str) -> String {
    format!("recorded run facts contain a missing, duplicate or malformed `{field}`")
}

fn field<'a>(event: &'a Event, key: &str) -> Result<Option<&'a str>, String> {
    let mut values = event.fields.iter().filter(|entry| entry.key == key);
    let Some(entry) = values.next() else {
        return Ok(None);
    };
    if values.next().is_some() {
        return Err(malformed(key));
    }
    match &entry.value {
        FieldValue::String(value) => Ok(Some(value)),
        _ => Err(malformed(key)),
    }
}

/// Use the same Jiff instant parser and checked run-clock conversion as `test --at`.
fn instant(text: &str, key: &str) -> Result<Timestamp, String> {
    let at = text
        .parse::<jiff::Timestamp>()
        .map_err(|_| malformed(key))?;
    i64::try_from(at.as_nanosecond())
        .map(Timestamp::from_unix_ns)
        .map_err(|_| malformed(key))
}

fn silence(text: &str) -> Result<MissedSlots, String> {
    let value: serde_json::Value = serde_json::from_str(text).map_err(|_| malformed("missed"))?;
    let first = value
        .get("first")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| malformed("missed.first"))?;
    let last = value
        .get("last")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| malformed("missed.last"))?;
    let count = value
        .get("count")
        .and_then(serde_json::Value::as_u64)
        .and_then(|count| u32::try_from(count).ok())
        .ok_or_else(|| malformed("missed.count"))?;
    Ok(MissedSlots::new(
        instant(first, "missed.first")?,
        instant(last, "missed.last")?,
        count,
    ))
}

#[cfg(test)]
mod tests;
