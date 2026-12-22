// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The `--resume`/`--answer` surface (ADR-099 · F4) — validated and
//! folded BEFORE the runtime composition. Extracted from `mod.rs`
//! 2026-07-30 (the 1500-LOC cap · the same descent pressure as
//! `budget.rs`); the semantics are unchanged.

// The run verb streams live output (the render IS the run) — the same
// sanctioned exemption `mod.rs` carries.
#![allow(clippy::disallowed_macros, clippy::print_stdout, clippy::print_stderr)]

use std::collections::BTreeMap;

use nika_dap::continuation::{ResumeAsk, ResumeNotice, ResumeRefusal};

/// The code of an `--answer` that cannot be bound (#2287).
const ANSWER_REFUSED: &str = "answer_refused";
/// The code of a durable approval store that does not open (#2287).
const APPROVAL_STORE: &str = "approval_store_unavailable";
/// The code of a journal the CLI cannot read (#2287).
const RESUME_UNREADABLE: &str = "resume_unreadable";
use nika_dap::resume::ResumeRequest;
use nika_runtime::approval::PausedApproval;
use nika_runtime::resume::{ResumePlan, ResumeUnverified};
use nika_schema::raw::{RawAction, RawWorkflow};
use serde_json::Value;

use super::epilogue;
use crate::verbs::exit;

/// What the resuming invocation declares of itself, for the judgment of the
/// trace it resumes: its `--model` override, the access plan it resolved
/// with its `--access` pin, and where each input it binds comes from.
#[derive(Clone, Copy)]
pub(super) struct Declared<'a> {
    /// The `--model` override.
    pub model_override: Option<&'a str>,
    /// The resolved access plan and the `--access` pin.
    pub access: (&'a nika_providers::ExecutionAccessPlan, Option<&'a str>),
    /// The origin of every input this invocation binds (#1959): an input
    /// the resumed run was given by its caller must be given again.
    pub inputs: &'a BTreeMap<String, nika_runtime::InputOrigin>,
}

/// The validated `--resume`/`--answer` inputs the composition consumes.
pub(super) struct ResumeSetup {
    /// The folded skip plan (`None` = no `--resume` requested).
    pub plan: Option<ResumePlan>,
    /// Facts recorded by the continued run; absent on a fresh or older trace.
    pub run_facts: Option<nika_runtime::RunFacts>,
    /// The validated `--answer task=value` map (empty without answers).
    pub answers: BTreeMap<String, Value>,
    /// The F-P4 resume authority (NEP-0013) — the approval ticket folded
    /// from the paused trace (`None` on a fresh run or a pre-F-P4 trace).
    pub paused: Option<PausedApproval>,
    /// The F-P21 declared compat (NEP-0014 law 4) — the recorded engine
    /// version the operator allowed the crossing from (`Some` only when
    /// a cross-version resume proceeds under `--resume-compat`).
    pub compat: Option<String>,
    /// The ADR-099 trust attestation (2026-08-08) — `Some` when the run
    /// proceeds WITHOUT a verified chain (the declared opt-out · the
    /// chainless compat), journaled on the boot manifest so no unverified
    /// ancestor launders silently. `None` = the chain verified (or no resume).
    pub unverified: Option<ResumeUnverified>,
    /// The trace this run CONTINUES (#1462) — the resumed journal's own
    /// trace id, attested on the boot manifest and the settlement so a
    /// continuation renders as one. `None` = a fresh run.
    pub resumed_from: Option<String>,
    /// The resumed journal, whose failed run may have moved files aside:
    /// they go back before this run starts (consumed by
    /// [`Self::bind_durable`]). `None` = a fresh run.
    pub restore_from: Option<std::path::PathBuf>,
    /// The files that restore put back, each with the sha256 of the bytes the
    /// earlier run left in it when its quarantine says so: the run's ledger
    /// adopts them, so a failure of this run quarantines them again.
    pub restored: Vec<(String, Option<String>)>,
    /// The files that stood where that restore had one to put back, each with
    /// the sha256 of the copy it took of them: they need no other one.
    pub standing: Vec<(String, String)>,
}

impl ResumeSetup {
    /// Attach durable replay protection only after Run monetary admission,
    /// then settle what a crashed run left in this project, then put back
    /// what the resumed run's teardown moved aside: this run's cache hits
    /// name those files as written. A task whose file stays in quarantine
    /// is not completed: it runs again.
    pub(super) fn bind_durable(mut self, wf: &RawWorkflow, output_json: bool) -> Result<Self, u8> {
        self.paused = durable_paused(self.paused, output_json)?;
        // First, so a resume of the crashed journal itself puts its moved
        // files back like a failed run's.
        say_settled(&nika_dap::quarantine::settle_crashed(std::path::Path::new(
            "",
        )));
        if let Some(journal) = self.restore_from.take() {
            let restored = nika_dap::quarantine::restore(&journal);
            say_restored(restored.as_ref());
            // A task would write where a file stands with no copy of it: the person moves it.
            let uncopied = restored.as_ref().map(nika_dap::quarantine::left_uncopied);
            if let Some((path, why)) = uncopied.unwrap_or_default().into_iter().next() {
                return Err(refuse_env(
                    &format!(
                        "--resume: no copy could be made of what stands at {path} ({why}): \
                         move it aside, then resume again"
                    ),
                    output_json,
                ));
            }
            if let Some(restored) = restored.as_ref() {
                self.restored = restored_files(restored);
                self.standing = copied_standing(restored);
                if let Some(plan) = self.plan.as_mut() {
                    rerun_unrestored(plan, wf, restored);
                }
            }
            say_children(&journal, wf, self.plan.as_ref());
        }
        Ok(self)
    }

    /// The tasks the resumed journal completed: each is served from it as a
    /// cache hit, so the budget gate prices only the rest (NIK-245). Empty on
    /// a fresh run.
    pub(super) fn settled(&self) -> std::collections::BTreeSet<String> {
        (self.plan.iter().flatten())
            .filter(|(_, prior)| !prior.reruns)
            .map(|(task, _)| task.clone())
            .collect()
    }

    /// A fresh run (no trace to fold) — the answers ride in later.
    const fn fresh() -> Self {
        Self {
            plan: None,
            run_facts: None,
            answers: BTreeMap::new(),
            paused: None,
            compat: None,
            unverified: None,
            resumed_from: None,
            restore_from: None,
            restored: Vec::new(),
            standing: Vec::new(),
        }
    }
}

/// One stderr line per file put back or left in quarantine (stdout stays
/// the machine lanes' own).
fn say_restored(restored: Option<&Value>) {
    let Some(restored) = restored else {
        return;
    };
    let dir = restored["dir"].as_str().unwrap_or_default();
    for entry in restored["restored"].as_array().into_iter().flatten() {
        let path = entry["path"].as_str().unwrap_or_default();
        if entry.get("copy_refused").is_some() {
            continue; // the refusal says it
        }
        if let (Some(ours), Some(copy)) = (
            entry["quarantined_at"].as_str(),
            entry["standing_copy"].as_str(),
        ) {
            eprintln!(
                "nika run: --resume: a file stands at {path}, so the run's file stays at {ours}; \
                 the file at the path is copied to {copy} before any task writes there"
            );
            continue;
        }
        match entry["reason"].as_str() {
            None => eprintln!("nika run: --resume: put back {path} from {dir}"),
            Some(reason) => eprintln!("nika run: --resume: {path} stays in {dir}: {reason}"),
        }
    }
}

/// The files a restore put back in place, each with what the earlier run left in it.
fn restored_files(restored: &Value) -> Vec<(String, Option<String>)> {
    restored["restored"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|entry| entry.get("restored_from").is_some())
        .filter_map(|entry| {
            let written = entry[nika_dap::quarantine::WRITTEN_SHA256].as_str();
            Some((
                entry["path"].as_str()?.to_owned(),
                written.map(str::to_owned),
            ))
        })
        .collect()
}

/// The files a restore found standing in the way, each with the sha256 of its copy.
fn copied_standing(restored: &Value) -> Vec<(String, String)> {
    (restored["restored"].as_array().into_iter())
        .flatten()
        .filter_map(|entry| {
            let copy = std::fs::read(entry["standing_copy"].as_str()?).ok()?;
            Some((entry["path"].as_str()?.to_owned(), super::sha256_hex(&copy)))
        })
        .collect()
}

/// One stderr line per action taken on a crashed run's leftovers: a file
/// it created moved to its quarantine, one kept in place and why, a
/// person's file it changed with its original, a staging left as it is.
fn say_settled(folds: &[Value]) {
    for fold in folds {
        let run = format!(
            "a crashed run ({})",
            fold["crashed"].as_str().unwrap_or("?")
        );
        if let Some(reason) = fold["reason"].as_str() {
            let staging = fold["staging_left"].as_str().unwrap_or_default();
            let dir = fold["dir"].as_str().unwrap_or_default();
            eprintln!(
                "nika run: {run} left {staging} as it is: {reason}; what had been moved is in {dir}"
            );
            continue;
        }
        for entry in fold["outputs"].as_array().into_iter().flatten() {
            let path = entry["path"].as_str().unwrap_or_default();
            match entry["quarantined_to"].as_str() {
                Some(to) => eprintln!("nika run: {run} left {path}: moved to {to}"),
                None => eprintln!(
                    "nika run: {run} left {path}: it stays in place, the move failed: {}",
                    entry["error"].as_str().unwrap_or("unknown")
                ),
            }
        }
        for entry in fold["kept"].as_array().into_iter().flatten() {
            say_kept(&run, entry);
        }
        for line in unrecorded(&run, fold) {
            eprintln!("nika run: {line}");
        }
        if let Some(staging) = fold["staging_left"].as_str() {
            eprintln!(
                "nika run: {run} left copies in {staging}, originals of files it changed: they \
                 stay as they are"
            );
        }
    }
}

/// One line per file the crashed `run` wrote and no record of it names, and one for those
/// nothing names, when its records are torn or it stopped inside a task that writes files, such as
/// a `for_each:`. Nothing proves what the run left there, so nothing is moved and a resume has
/// nothing to put back.
fn unrecorded(run: &str, fold: &Value) -> Vec<String> {
    let mut lines: Vec<String> = (fold["unrecorded"].as_array().into_iter())
        .flatten()
        .map(|entry| {
            let path = nika_dap::escape_tty(entry["path"].as_str().unwrap_or_default());
            if entry["stands"] == true {
                format!(
                    "{run} wrote {path}, but its record is missing or torn: the file stays as it \
                     is, and a resume cannot put it back"
                )
            } else {
                let task = entry["task"].as_str().unwrap_or_default();
                format!(
                    "{run} wrote {path}, but its record is missing or torn and no file stands \
                     there: a resume cannot put it back; to write it again, resume with \
                     --from {task}"
                )
            }
        })
        .collect();
    let torn = fold["torn_records"].as_u64().unwrap_or_default();
    let left = if torn > 0 {
        format!("left {torn} torn record(s)")
    } else if fold["unfinished"] == true {
        "stopped inside a task that writes files".to_owned()
    } else {
        return lines;
    };
    lines.push(format!(
        "{run} {left}: any file it wrote that no line above names stays as it is, and a resume \
         cannot put it back"
    ));
    lines
}

/// The line for a file a crashed run's settlement did not move. It says nothing of what the run
/// that begins does with the file: a task of its own may write there.
fn say_kept(run: &str, entry: &Value) {
    let path = entry["path"].as_str().unwrap_or_default();
    if let Some(original) = entry["original"].as_str() {
        eprintln!(
            "nika run: {run} changed {path}: it stays in place; its original is at {original}"
        );
    } else if let Some(error) = entry["original_error"].as_str() {
        eprintln!(
            "nika run: {run} changed {path}: it stays in place; its original was not kept: {error}"
        );
    } else {
        let reason = entry["reason"].as_str().unwrap_or("its bytes are unproven");
        eprintln!("nika run: {run} wrote {path}, which was not moved aside: {reason}");
    }
}

/// Drop from the plan every writer whose file stayed in quarantine, with
/// every task after it (the `--from` walk): they read what it wrote, and a
/// cache hit would call it written while its bytes sit in quarantine.
fn rerun_unrestored(plan: &mut ResumePlan, wf: &RawWorkflow, restored: &Value) {
    let stays = nika_dap::quarantine::left_quarantined(restored);
    for task in nika_dap::quarantine::tasks_naming(plan, wf, &stays) {
        if nika_dap::resume::run_again_from(plan, wf, &task).is_ok() {
            eprintln!(
                "nika run: --resume: {task} runs again, with the tasks after it: its file did not come back"
            );
        }
    }
}

/// One stderr line per child workflow the resumed run had called and starts over, by name: a
/// child has no resume of its own, so what its finished tasks did happens again.
fn say_children(journal: &std::path::Path, wf: &RawWorkflow, plan: Option<&ResumePlan>) {
    let left: Vec<(&str, &str)> = (wf.tasks.iter().map(|task| &task.value))
        .filter(|task| plan.is_none_or(|plan| !plan.contains_key(&task.id.value)))
        .filter_map(|task| {
            let RawAction::Invoke(call) = &task.action else {
                return None;
            };
            Some((task.id.value.as_str(), call.workflow()?.value.as_str()))
        })
        .collect();
    if left.is_empty() {
        return;
    }
    let events = nika_dap::recover::load_events(&journal.to_string_lossy()).unwrap_or_default();
    let called = nika_dap::store::cited_children(&events);
    for (task, child) in left {
        if called.iter().any(|cited| cited.task == task) {
            eprintln!(
                "nika run: --resume: {task} runs {child} again from its first task, the finished \
                 ones included: what they did happens again"
            );
        }
    }
}

/// The ENV-class refusal, one voice: said on stderr, enveloped on the
/// machine face, and the exit code returned for `?`.
fn refuse_env(message: &str, output_json: bool) -> u8 {
    eprintln!("nika run: {message}");
    epilogue::emit_error_envelope(message, output_json);
    exit::ENV
}

/// Validate + fold the whole `--resume` surface (plan · `--from` ·
/// `--answer`) BEFORE composing — every refusal is the ENV class,
/// already printed + enveloped.
///
/// # Errors
///
/// The exit code to return unchanged.
pub(super) fn resume_setup(
    resume: Option<&ResumeRequest>,
    wf: &RawWorkflow,
    source: &str,
    declared: Declared<'_>,
    output_json: bool,
) -> Result<ResumeSetup, u8> {
    validate_resume(resume, wf, source, declared, output_json)?.bind_durable(wf, output_json)
}

/// The ceiling a resumed run continues under when the resume states none: what the ceiling its
/// paused leg was admitted under leaves after that leg's spend (live gauntlet r04 B8, 2026-10-17:
/// the leg after a gate ran unbounded, « budget: none journaled »). `None` for a fresh run, a
/// trace that cannot be read, or a leg admitted under no ceiling. Said on stderr unless `machine`.
pub(super) fn resumed_ceiling(resume: Option<&ResumeRequest>, machine: bool) -> Option<f64> {
    let trace = resume?.trace.as_deref()?;
    let facts = nika_trace::run_view::RunFacts::read(trace)?;
    let left = facts.ceiling_left()?;
    if !machine {
        eprintln!("resumed under the run's own ceiling: ${left:.4} left");
    }
    Some(left)
}

/// The cap of a run that was given `given`: a resumed run given none continues under what its
/// ceiling leaves ([`resumed_ceiling`]), and one whose journals show a gate passed on a
/// standing consent record does not go over that (spec 10, standing consent (f)).
pub(super) fn cap_of(
    given: Option<f64>,
    resume: Option<&ResumeRequest>,
    machine: bool,
) -> Option<f64> {
    let Some(given) = given else {
        return resumed_ceiling(resume, machine);
    };
    let left = (resume.and_then(|resume| resume.trace.as_deref()))
        .and_then(nika_trace::run_view::RunFacts::read)
        .filter(nika_trace::run_view::RunFacts::passed_on_a_record)
        .and_then(|facts| facts.ceiling_left());
    Some(left.map_or(given, |left| given.min(left)))
}

/// Read, validate and fold the resume without opening or pruning durable claims.
/// Run can reject a changed access lane before asking for spending authority.
/// The returned setup must bind its durable replay protection before execution.
pub(super) fn validate_resume(
    resume: Option<&ResumeRequest>,
    wf: &RawWorkflow,
    source: &str,
    declared: Declared<'_>,
    output_json: bool,
) -> Result<ResumeSetup, u8> {
    // The answers-only form (F4): no trace, no plan — the answers below
    // ride into the gate map and wait for the ask.
    let mut setup = match resume.and_then(|req| req.trace.as_deref().map(|t| (req, t))) {
        None => ResumeSetup::fresh(),
        Some((req, trace)) => load_resume_plan(req, trace, wf, source, declared, output_json)?,
    };
    let pairs = resume.map_or(&[][..], |r| r.answers.as_slice());
    setup.answers = nika_dap::resume::parse_answers(pairs, wf)
        .map_err(|message| epilogue::typed_env_refusal(ANSWER_REFUSED, &message, output_json))?;
    // #1067 · a journaled success is a decision. `--answer` on resume
    // used to force the prompt to re-run (ADR-099 F4 "operator intent");
    // that turned a recorded NO into a shipment. Paused gates are not in
    // the plan (they never completed), so they still accept answers.
    if let Some(plan) = &setup.plan {
        let judged = nika_dap::resume::refuse_reopened_settled_gates(plan, &setup.answers);
        let unused = judged.map_err(|message| {
            epilogue::typed_env_refusal("answer_settled_gate", &message, output_json)
        })?;
        for gate in unused {
            setup.answers.remove(&gate);
            eprintln!(
                "nika run: --answer {gate}: not used: an earlier version of Nika decided this \
                 gate and did not record what that let run; it asks again if a task is left"
            );
        }
    }
    Ok(setup)
}

/// Read + fold the `--resume` trace into the runtime skip plan (ADR-099)
/// plus the F-P4 paused ticket (NEP-0013) plus the F-P21 version verdict
/// (NEP-0014 law 4). The TRUST judgment comes FIRST (ADR-099 trust
/// amendment · 2026-08-08): the tamper-evidence chain is verified BEFORE
/// anything is folded — the forgery class refuses (FILE, one voice with
/// `trace verify`), rides the NAMED `--resume-unverified` opt-out, or
/// proceeds under the chainless compat — both attested on the boot
/// manifest (`resume_unverified`), never a silent default. The
/// cross-version judgment follows: a resume under an engine different
/// from the recording one is an explicit refusal naming both versions —
/// or rides a declared compat (`--resume-compat`). An input the recorded
/// run was given by its caller and this invocation does not give refuses,
/// named (#1959): no task runs and no trace is written. Honest degradation
/// stays the contract for the KEYS: a keyless trace (older engine)
/// yields an EMPTY plan + a notice, except where running a finished task
/// again would repeat an effect: that refuses, and names it; an unreadable file
/// or an unknown `--from` id is refused loudly (environment class).
///
/// # Errors
///
/// The exit code (already printed + enveloped) — FILE for the tamper
/// class, ENV for every other refusal.
fn load_resume_plan(
    req: &ResumeRequest,
    trace: &std::path::Path,
    wf: &RawWorkflow,
    source: &str,
    declared: Declared<'_>,
    output_json: bool,
) -> Result<ResumeSetup, u8> {
    let label = trace.display().to_string();
    let raw = read_trace(trace, &label, output_json)?;
    // The same fingerprint the composition root stamps (#1367): the
    // process cwd for a local run.
    let here = std::env::current_dir()
        .ok()
        .and_then(|cwd| nika_runtime::project_root_fingerprint(&cwd));
    let live = nika_dap::continuation::live_lanes(declared.access.0);
    let ask = ResumeAsk::new(trace, &label, wf, source, env!("CARGO_PKG_VERSION"))
        .with_project(here.as_deref())
        .with_compat(req.compat.as_deref())
        .waiving_a_broken_chain(req.allow_unverified)
        .with_model_override(declared.model_override)
        .with_inputs(Some(declared.inputs))
        .with_access(&live, declared.access.1)
        .from_task(req.from.as_deref());
    let continuation =
        nika_dap::continuation::continue_from(&ask, &raw, &mut |notice| say(&notice, &label))
            .map_err(|refusal| refuse_resume(refusal, &label, output_json))?;
    if let Some(line) = runs_again(&continuation.again, &label) {
        eprintln!("{line}");
    }
    Ok(ResumeSetup {
        plan: Some(continuation.plan),
        run_facts: continuation.run_facts,
        answers: BTreeMap::new(),
        paused: continuation.paused,
        compat: continuation.compat,
        unverified: continuation.unverified,
        // #1462 · the continuation link: this leg names the trace it folded.
        resumed_from: continuation.resumed_from,
        standing: Vec::new(),
        restore_from: Some(trace.to_path_buf()),
        restored: Vec::new(),
    })
}

/// The line that names the tasks a resume runs a second time, said before any
/// task starts. None of them acts outside the run: a resume that would repeat
/// such a task is refused ([`ResumeRefusal::Unserved`]), an `exec:` whose output
/// holds a secret has its own line, and `--from` names its own.
fn runs_again(tasks: &[String], label: &str) -> Option<String> {
    (!tasks.is_empty()).then(|| {
        format!(
            "nika run: --resume: already succeeded, and run again: {}. {label} holds no result it \
             can serve for them (a secret is masked there, bytes were withheld, or it has no \
             resume key). What they do happens again: a paid call is paid again, a question is \
             asked again",
            tasks.join(" · ")
        )
    })
}

/// One stderr line per notice of the resume judgment, in its order (stdout
/// stays the machine lanes' own).
fn say(notice: &ResumeNotice, label: &str) {
    match notice {
        ResumeNotice::Unchained => eprintln!(
            "nika run: --resume: {label} carries no tamper-evidence chain (a stream \
             capture or a pre-0.96 journal) — the records are trusted WITHOUT \
             verification (attested on the run's boot manifest)"
        ),
        ResumeNotice::BrokenChainWaived { finding } => eprintln!(
            "nika run: --resume: {finding} — proceeding under --resume-unverified: \
             the records are trusted WITHOUT chain verification (attested on the \
             run's boot manifest)"
        ),
        ResumeNotice::Truncated { note } | ResumeNotice::Skipped { note } => {
            eprintln!("nika run: {note}");
        }
        // Never served as a cache hit.
        ResumeNotice::Unresolved { values } => eprintln!(
            "nika run: --resume: {} value(s) kept beside {label} are missing or altered ({}) — \
             no task is served from them",
            values.len(),
            values.join(" · ")
        ),
        ResumeNotice::UnprotectedProject => eprintln!(
            "nika run: --resume: unverified — the trace's project binding is a recorded field the \
             waived chain no longer protects; resume only a trace you wrote"
        ),
        ResumeNotice::SourceChanged => eprintln!(
            "nika run: --resume: the workflow file CHANGED since {label} recorded it — the \
             current bytes are what runs (an edited `model:` moves the seat, and edited tasks \
             re-run instead of serving the recorded output)"
        ),
        ResumeNotice::CrossVersion { recorded } => eprintln!(
            "nika run: --resume: cross-version compat declared — the trace was \
             recorded under engine {recorded}, this engine is {} (attested on \
             the run's boot manifest)",
            env!("CARGO_PKG_VERSION")
        ),
        ResumeNotice::SeatChanged { recorded, declared } => eprintln!(
            "nika run: --resume: model change declared — the trace was recorded \
             under --model {recorded}, this resume runs --model {declared}"
        ),
        ResumeNotice::AccessChanged { model, was, now } => eprintln!(
            "nika run: --resume: access change declared — {label} ran `{model}` on \
             `{was}`, this resume runs it on `{now}`"
        ),
        ResumeNotice::NoKeys => eprintln!(
            "nika run: --resume: {label} carries no resume keys — running everything live"
        ),
        ResumeNotice::Keyless { count } => eprintln!(
            "nika run: --resume: {count} record(s) without a usable resume key — those tasks run live"
        ),
        ResumeNotice::SecretRunsAgain { note } | ResumeNotice::DoneWithoutItsValue { note } => {
            eprintln!("nika run: --resume: {note}");
        }
        ResumeNotice::BytesWithheld { count } => eprintln!(
            "nika run: --resume: {count} record(s) hold bytes by length and digest, not the bytes \
             themselves — those tasks run again"
        ),
        ResumeNotice::GatesAskAgain { tasks } => eprintln!(
            "nika run: --resume: unverified — {} recorded human decision(s) do not count ({}): \
             each gate asks again for what is left to run · a decision is a credential and the \
             chain that bound it is waived",
            tasks.len(),
            tasks.join(" · ")
        ),
        ResumeNotice::StandingGatesAskAgain { tasks } => eprintln!(
            "nika run: --resume: {} gate(s) a standing consent record decided ask again for what \
             is left to run ({}) · a record applies only in a fresh run",
            tasks.len(),
            tasks.join(" · ")
        ),
        ResumeNotice::FinishedRunAgain { from, tasks } => eprintln!(
            "nika run: --resume: --from {from}: finished tasks run again: {}. What they do \
             happens again: a message is sent again, a paid call is paid again",
            tasks.join(" · ")
        ),
        // ResumeNotice is #[non_exhaustive]: a notice newer than this CLI is
        // still said, never dropped.
        other => eprintln!("nika run: --resume: {other:?}"),
    }
}

/// The envelope code of a resume that leaves out an input the recorded run
/// was given by its caller (#1959).
const RESUME_INPUT_MISSING: &str = "resume_input_missing";

/// The exit class of a refused resume, said and enveloped: the forgery class
/// is FILE with the teaching `nika trace verify` shares (ADR-099 trust
/// amendment), every other refusal ENV. An input left out carries its typed
/// code on the envelope, never read back from the sentence.
fn refuse_resume(refusal: ResumeRefusal, label: &str, output_json: bool) -> u8 {
    match refusal {
        ResumeRefusal::BrokenChain { finding } => {
            let message = format!(
                "--resume: {finding}\n  a resume trusts the trace's recorded successes — \
                 the chain verdict is the resume's precondition (ADR-099)\n  verify: \
                 nika trace verify {label} · or re-run fresh · or resume under \
                 --resume-unverified (attested on the run's boot manifest)"
            );
            epilogue::say_typed_refusal("resume_chain_broken", &message, output_json);
            exit::FILE
        }
        ResumeRefusal::AccessMoved(message) => refuse_env(
            &format!("--resume: {} · {message}", nika_error::codes::NIKA_1807),
            output_json,
        ),
        ResumeRefusal::InputsMissing { message, .. } => epilogue::typed_env_refusal(
            RESUME_INPUT_MISSING,
            &format!("--resume: {message}"),
            output_json,
        ),
        ResumeRefusal::Refused(why, message) => {
            epilogue::typed_env_refusal(why.code(), &format!("--resume: {message}"), output_json)
        }
        ResumeRefusal::Unserved {
            why,
            from,
            message,
            others,
            from_repeats,
            repeats,
        } => {
            let included = |tasks: &str| match tasks {
                "" => String::new(),
                tasks => format!("; what the finished {tasks} did is done again"),
            };
            let again = from.map_or_else(String::new, |task| {
                let repeats = included(&from_repeats);
                format!("--from {task} (it runs again, with every task after it{repeats}) · or ")
            });
            let repeats = included(&repeats);
            let message = format!(
                "--resume: {label}: {message}{others}\n  the resume needs that result, and does \
                 not do finished work again to have it (an `exec:` counts, whatever its program \
                 does) · to do it again all the same: {again}a new run, without \
                 --resume{repeats}"
            );
            epilogue::typed_env_refusal(why.code(), &message, output_json)
        }
        // ResumeRefusal is #[non_exhaustive]: a class newer than this CLI
        // refuses, fail closed.
        other => epilogue::typed_env_refusal(
            "resume_refused",
            &format!("--resume: {other:?}"),
            output_json,
        ),
    }
}

/// Bind the folded ticket to the durable claim stores (`<root>/.nika/
/// approval-claims` · the replay guard): the operator's HOME and the run's
/// project, the working directory the project judgment already bound the
/// trace to (#1367), so a consumed ticket is refused from any HOME (E39
/// N5). Then prune the claims that outlived every trace on the way in
/// (#1466): the stores are touched only here, so this is where they stay
/// bounded. Pruning is fail-open and speaks exactly one line when anything
/// was removed (D2).
fn durable_paused(
    paused: Option<PausedApproval>,
    output_json: bool,
) -> Result<Option<PausedApproval>, u8> {
    let Some(mut approval) = paused else {
        return Ok(None);
    };
    let home = std::env::home_dir().ok_or_else(|| {
        epilogue::typed_env_refusal(
            APPROVAL_STORE,
            "--resume: HOME is unavailable; the durable approval claim store cannot be opened",
            output_json,
        )
    })?;
    let project = std::env::current_dir().map_err(|error| {
        epilogue::typed_env_refusal(
            APPROVAL_STORE,
            &format!("--resume: the project directory is unavailable: {error}"),
            output_json,
        )
    })?;
    let one = |a: &std::path::Path, b: &std::path::Path| {
        std::fs::canonicalize(a)
            .ok()
            .is_some_and(|a| std::fs::canonicalize(b).is_ok_and(|b| a == b))
    };
    let roots = if one(&home, &project) {
        vec![home]
    } else {
        vec![home, project]
    };
    let (cfg, _notes) = nika_dap::retention::RetentionConfig::from_env();
    for root in &roots {
        if let Some(n) = nika_dap::retention::prune_claims(root, &cfg, std::time::SystemTime::now())
        {
            eprintln!("nika run: approval claims gc · removed {n} expired claim(s)");
        }
        approval = approval.with_durable_claim_root(root).map_err(|error| {
            epilogue::typed_env_refusal(
                APPROVAL_STORE,
                &format!("--resume: cannot open the durable approval claim store: {error}"),
                output_json,
            )
        })?;
    }
    Ok(Some(approval))
}

fn read_trace(trace: &std::path::Path, label: &str, output_json: bool) -> Result<String, u8> {
    let refuse =
        |message: String| epilogue::typed_env_refusal(RESUME_UNREADABLE, &message, output_json);
    // The freeze audit · a run in flight cannot be resumed: its writer
    // holds the journal's lease, and a second execution over a partial
    // journal would re-run and re-spend its in-flight tasks (ADR-129 · the
    // lease is the liveness truth, never a guess).
    if let nika_dap::liveness::Liveness::Alive { pid } = nika_dap::liveness::probe(trace) {
        return Err(epilogue::typed_env_refusal(
            "resume_in_flight",
            &format!(
                "--resume: the writer of {label} is alive (pid {pid} on this host) — a run in flight cannot be resumed: wait for its terminal, or cancel it"
            ),
            output_json,
        ));
    }
    let trace_parent = trace
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty());
    let trace_name = trace
        .file_name()
        .and_then(std::ffi::OsStr::to_str)
        .ok_or_else(|| refuse(format!("--resume: invalid trace path {label}")))?;
    let trace_dir =
        nika_fs::OwnedDir::open(trace_parent.unwrap_or_else(|| std::path::Path::new(".")))
            .map_err(|error| {
                refuse(format!(
                    "--resume: cannot open the trace directory for {label}: {error}"
                ))
            })?;
    trace_dir
        .read(trace_name)
        .map_err(|error| refuse(format!("--resume: cannot read {label}: {error}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The CLI face of a refused resume (#1586 · ADR-099): the forgery class
    /// is FILE, a foreign journal or a moved lane is ENV (exit 3 · the
    /// cross-project posture).
    #[test]
    fn a_broken_chain_is_the_file_class_and_every_other_refusal_env() {
        let broken = ResumeRefusal::BrokenChain {
            finding: "chain BROKEN at line 2".to_owned(),
        };
        assert_eq!(refuse_resume(broken, "t", true), exit::FILE);
        let foreign = ResumeRefusal::Refused(
            nika_dap::continuation::RefusedWhy::ForeignWorkflow,
            "the trace was written by `compose-brief`".to_owned(),
        );
        assert_eq!(refuse_resume(foreign, "t", true), exit::ENV);
        let moved = ResumeRefusal::AccessMoved("`mock/echo` moved".to_owned());
        assert_eq!(refuse_resume(moved, "t", true), exit::ENV);
        // #1959 · an input left out is the ENV class too.
        let dropped = ResumeRefusal::InputsMissing {
            names: vec!["replace".to_owned()],
            message: "the paused run was given `replace` (--var)".to_owned(),
        };
        assert_eq!(refuse_resume(dropped, "t", true), exit::ENV);
    }

    /// #2287 · every code a refused resume, answer or signature carries on
    /// the machine envelope is one `nika explain` teaches.
    #[test]
    fn every_typed_refusal_code_is_taught() {
        let said = [
            ANSWER_REFUSED,
            APPROVAL_STORE,
            RESUME_UNREADABLE,
            RESUME_INPUT_MISSING,
            "answer_settled_gate",
            "resume_in_flight",
            "resume_refused",
            "resume_chain_broken",
            "signature_missing",
            "signature_key_unknown",
            "signature_invalid",
            "workflow_unreadable",
        ];
        let reasons =
            nika_dap::continuation::RefusedWhy::ALL.map(nika_dap::continuation::RefusedWhy::code);
        for code in reasons.into_iter().chain(said) {
            assert!(
                nika_error::codes::run_refusal_help(code).is_some(),
                "`{code}` is taught by nika explain"
            );
        }
    }
}
