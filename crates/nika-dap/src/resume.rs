// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! `nika run --resume <trace>` — the fold (ADR-099). Descended from
//! `nika-cli`'s run verb 2026-07-22 (compute descends, render stays):
//! a READER of the run journal beside [`crate::recover`] — the same
//! NDJSON bytes, one home.
//!
//! The trace is the run's own NDJSON journal (`nika run --json > t.ndjson`)
//! — no second store, no daemon: `--resume` is a READER of a file. The
//! fold collects every journaled success that carries a resume identity
//! (`def_hash` + `input_hash` + `output` · additive `task_completed` /
//! `task_cache_hit` fields), the runtime recomputes each task's identity
//! live and skips iff BOTH hashes match (§1). `--from <task_id>` removes
//! the named task and its transitive downstream from the plan (§3).
//!
//! **Honest degradation** (ADR-099 Consequences): a trace with no keys
//! (recorded by an older engine) resumes NOTHING — a notice, never an
//! error. A truncated tail (the crash signature) keeps its valid prefix.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use nika_event::{Event, EventKind};
use nika_runtime::approval::{ApprovalTicket, PausedApproval, Released};
use nika_runtime::resume::{
    PriorSuccess, ResumePlan, fields, read_carried, read_carried_tasks, referenced_upstreams,
    withdraw,
};
use nika_schema::raw::RawWorkflow;
use nika_types::resource::Value as FieldValue;

use crate::spill::held::{HeldValues, Unheld};

mod inputs;
mod recovered;
mod source;
pub use inputs::{InputsVerdict, judge_inputs, trace_input_origins};
pub use source::{SourceVerdict, judge_source, source_drifted, trace_run_id, trace_workflow};

/// The `--resume` request as parsed from the CLI surface.
#[derive(Debug, Clone)]
pub struct ResumeRequest {
    /// The prior run's NDJSON trace path — `None` on the answers-only
    /// form (F4 · 2026-07-30): `--answer` WITHOUT `--resume` pre-seeds the
    /// gates of a FRESH run (the answer waits in the map until the gate
    /// asks — the CI one-pass gate the rider always meant to serve);
    /// `Some` folds the skip plan + the paused ticket + the version
    /// judgment as before.
    pub trace: Option<PathBuf>,
    /// `--from <task_id>` — force this task + its transitive downstream
    /// to re-run even on an identity match (ADR-099 §3).
    pub from: Option<String>,
    /// `--answer TASK=VALUE` (repeatable · ADR-099 rider) — binds a
    /// paused prompt's answer at resume; the value parses as JSON when
    /// it parses, else rides as a string (the `--var` convention).
    pub answers: Vec<String>,
    /// `--resume-compat <VERSION>` (F-P21 · NEP-0014 law 4) — the
    /// DECLARED cross-version compatibility: the operator attests the
    /// trace recorded under engine `<VERSION>` may resume under this
    /// one. The token must name the trace's recorded version EXACTLY
    /// (`unrecorded` for a pre-versioning journal) — a blanket force is
    /// precisely the silent degradation the law retires.
    pub compat: Option<String>,
    /// `--resume-unverified` (ADR-099 trust amendment · 2026-08-08) —
    /// the NAMED opt-out of the chain precondition: a trace whose
    /// tamper-evidence chain fails [`judge_trust`] is trusted anyway,
    /// the walk's finding journaled on the run's boot manifest
    /// (`resume_unverified: declared`). Never a silent default — and
    /// consumed only when the walk objects: a verified trace journals
    /// no claim.
    pub allow_unverified: bool,
}

/// The compat token a pre-versioning trace names (`--resume-compat
/// unrecorded` declares compat with a journal that carries no
/// `engine_version` — said in the refusal's teaching line).
pub const UNRECORDED_VERSION: &str = "unrecorded";

/// The cross-version judgment (F-P21 · NEP-0014 law 4) — a resume under
/// an engine different from the recording one is judged, never assumed.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ResumeVersion {
    /// The trace was recorded under THIS engine — the resume is exact.
    Exact,
    /// The trace names a DIFFERENT engine — the refusal names both
    /// versions, or a declared compat (the exact recorded string)
    /// attests the crossing.
    Mismatch {
        /// The version the trace was recorded under.
        recorded: String,
        /// This engine's version.
        current: String,
    },
    /// The trace carries no `engine_version` (a pre-A5 journal) — same
    /// law, the `unrecorded` token.
    Unrecorded {
        /// This engine's version.
        current: String,
    },
}

/// The trace's recorded engine version — the `workflow_started` boot
/// manifest's `engine_version` field (`None` on a pre-A5 journal).
#[must_use]
/// The project root fingerprint the trace's opening frame recorded, when
/// the engine that wrote it knew one (#1367).
pub fn trace_project_root(events: &[Event]) -> Option<String> {
    let started = events
        .iter()
        .find(|e| matches!(e.kind, EventKind::WorkflowStarted))?;
    str_field(started, "project_root_fingerprint").map(str::to_owned)
}

/// Whether `--resume` runs in the project that wrote the trace.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ProjectVerdict {
    /// The trace names no project (an older engine wrote it): no claim.
    Unbound,
    /// The trace names this project.
    Proceed,
    /// The trace names another project: refused, with the teaching.
    Refuse(String),
}

/// Judge the trace's project against the current one: a trace is not a
/// bearer artifact — a copy resumed from another project would replay the
/// first project's outputs under the second's name (#1367).
#[must_use]
pub fn judge_project(events: &[Event], current: Option<&str>) -> ProjectVerdict {
    match (trace_project_root(events), current) {
        (None, _) => ProjectVerdict::Unbound,
        (Some(recorded), Some(here)) if recorded == here => ProjectVerdict::Proceed,
        (Some(_), _) => ProjectVerdict::Refuse(
            "this trace was written by another project (its root fingerprint differs) — a trace is not a bearer artifact: resume it from the project that wrote it, or run the workflow afresh here".to_owned(),
        ),
    }
}

#[must_use]
pub fn trace_engine_version(events: &[Event]) -> Option<String> {
    let started = events
        .iter()
        .find(|e| matches!(e.kind, EventKind::WorkflowStarted))?;
    str_field(started, "engine_version").map(str::to_owned)
}

/// Judge a resume's version crossing (F-P21): the trace's recorded
/// engine against this one. The compat declaration matches ONLY the
/// exact recorded string (or [`UNRECORDED_VERSION`]) — anything else
/// stays a mismatch (the declaration is exact, never a blanket force).
#[must_use]
pub fn judge_version(events: &[Event], current: &str) -> ResumeVersion {
    match trace_engine_version(events) {
        Some(recorded) if recorded == current => ResumeVersion::Exact,
        Some(recorded) => ResumeVersion::Mismatch {
            recorded,
            current: current.to_owned(),
        },
        None => ResumeVersion::Unrecorded {
            current: current.to_owned(),
        },
    }
}

/// Whether the declared compat token discharges a judgment (the exact
/// recorded string — or `unrecorded` for a versionless trace).
#[must_use]
pub fn compat_discharges(judgment: &ResumeVersion, compat: Option<&str>) -> bool {
    match (judgment, compat) {
        (ResumeVersion::Exact, _) => true,
        (ResumeVersion::Mismatch { recorded, .. }, Some(declared)) => declared == recorded,
        (ResumeVersion::Unrecorded { .. }, Some(declared)) => declared == UNRECORDED_VERSION,
        _ => false,
    }
}

/// The resume's version verdict (F-P21) — the caller maps Proceed to
/// the fold and Refuse to its exit class (the message names the
/// versions and the teaching, one voice).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum CompatVerdict {
    /// The resume proceeds — `Some(recorded)` when a DECLARED compat
    /// rides (attested on the run's boot manifest), `None` on an exact
    /// match (no crossing, no claim).
    Proceed {
        /// The recorded version the compat declaration crossed.
        compat_with: Option<String>,
    },
    /// The resume refuses — the named message (both versions · the
    /// exact `--resume-compat` teaching).
    Refuse(String),
}

/// Judge a resume end to end (F-P21): the version judgment × the
/// declared compat token. The declaration matches ONLY the exact
/// recorded string (or [`UNRECORDED_VERSION`]) — a wrong token is its
/// own named refusal, never a blanket force.
#[must_use]
pub fn judge_resume(judgment: &ResumeVersion, compat: Option<&str>) -> CompatVerdict {
    match judgment {
        ResumeVersion::Exact => CompatVerdict::Proceed { compat_with: None },
        ResumeVersion::Mismatch { recorded, current } => match compat {
            Some(declared) if declared == recorded => CompatVerdict::Proceed {
                compat_with: Some(recorded.clone()),
            },
            Some(declared) => CompatVerdict::Refuse(format!(
                "--resume-compat {declared} names the wrong version — the trace was \
                 recorded under engine {recorded}"
            )),
            None => CompatVerdict::Refuse(format!(
                "the trace was recorded under engine {recorded} · this engine is \
                 {current} — a cross-version resume is judged, never assumed (F-P21): \
                 re-run live, or declare the compat with `--resume-compat {recorded}`"
            )),
        },
        ResumeVersion::Unrecorded { current } => match compat {
            Some(declared) if declared == UNRECORDED_VERSION => CompatVerdict::Proceed {
                compat_with: Some(UNRECORDED_VERSION.to_owned()),
            },
            Some(declared) => CompatVerdict::Refuse(format!(
                "--resume-compat {declared} names a version, but the trace records \
                 none — declare `--resume-compat unrecorded`"
            )),
            None => CompatVerdict::Refuse(format!(
                "the trace records no engine version (a pre-versioning journal) · \
                 this engine is {current} — a cross-version resume is judged, never \
                 assumed (F-P21): re-run live, or declare `--resume-compat unrecorded`"
            )),
        },
    }
}

/// The trace's recorded `--model` override — the `workflow_started` boot
/// manifest's `model_override` field. `None` when the run carried no
/// override, or on an older journal (absent is honest either way — no
/// claim, never a guess).
#[must_use]
pub fn trace_model_override(events: &[Event]) -> Option<String> {
    let started = events
        .iter()
        .find(|e| matches!(e.kind, EventKind::WorkflowStarted))?;
    str_field(started, "model_override").map(str::to_owned)
}

/// The resume's model verdict (issue 772) — a run recorded under a
/// `--model` override must never SILENTLY resume on the envelope model
/// (the mock-previewed run that resumes onto a priced seat).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ModelVerdict {
    /// The resume proceeds — `changed` names `(recorded, declared)` when
    /// an explicit flag moves the seat (noticed on stderr, never silent).
    Proceed {
        /// `Some((recorded, declared))` when the resume's explicit
        /// `--model` differs from the recorded override.
        changed: Option<(String, String)>,
    },
    /// The resume refuses — a flag-less resume of an override run (the
    /// message names the recorded seat + the exact teaching).
    Refuse(String),
}

/// Judge a resume's model carry (issue 772): the trace's recorded
/// override against the live `--model` flag. Explicit argv always wins —
/// what dies is the silent fallback to the envelope model.
#[must_use]
pub fn judge_model(recorded: Option<&str>, declared: Option<&str>) -> ModelVerdict {
    match (recorded, declared) {
        // No recorded override (no claim, or an older journal) — nothing
        // to carry, today's behavior stands.
        (None, _) => ModelVerdict::Proceed { changed: None },
        (Some(rec), Some(dec)) if rec == dec => ModelVerdict::Proceed { changed: None },
        (Some(rec), Some(dec)) => ModelVerdict::Proceed {
            changed: Some((rec.to_owned(), dec.to_owned())),
        },
        (Some(rec), None) => ModelVerdict::Refuse(format!(
            "the trace was recorded under --model {rec} · a flag-less resume would run \
             the workflow's envelope model instead — the model is judged, never assumed: \
             resume with `--model {rec}` to keep the recorded seat, or name the change \
             explicitly"
        )),
    }
}

/// One lane as a resume carries it: the access id that served (`codex` ·
/// `openai` · `mock`) and the `--access` FLAG that pins exactly that
/// path (a seat pins by its id, a provider path by its class).
pub type LaneCarry = (String, String);

/// The `--access` flag that pins `access`: a subscription seat by its
/// own id (`codex`), any other path by its class (`api` · `local` ·
/// `mock` · `oauth`). `chosen` is the recorded class when the manifest
/// carries one; an older manifest without it falls back on the seat
/// registry, then on `api` (`mock` stays `mock`).
#[must_use]
pub fn pin_flag(access: &str, chosen: Option<&str>) -> String {
    if nika_types::access::HarnessRuntime::lookup(access).is_some() {
        return access.to_owned();
    }
    match chosen {
        Some("harness") => access.to_owned(),
        Some(class) => class.to_owned(),
        None if access == "mock" => "mock".to_owned(),
        None => "api".to_owned(),
    }
}

/// The lanes the recorded run RODE, from its boot manifest (`access_plan`
/// · `model → {access, chosen, billing}`): `model → (access id, flag)`.
/// A row a task selected for itself carries that task, and is keyed as
/// [`nika_providers::lane_label`] names it, so two routes of one model never
/// share a key. `None` when the trace predates the plan (no claim, never a
/// guess).
#[must_use]
pub fn trace_access_lanes(events: &[Event]) -> Option<BTreeMap<String, LaneCarry>> {
    let started = events
        .iter()
        .find(|e| matches!(e.kind, EventKind::WorkflowStarted))?;
    let raw = str_field(started, "access_plan")?;
    let rows: serde_json::Value = serde_json::from_str(raw).ok()?;
    let carry = |model: &str, row: &serde_json::Value| {
        let access = row.get("access")?.as_str()?;
        let chosen = row.get("chosen").and_then(serde_json::Value::as_str);
        Some((
            model.to_owned(),
            (access.to_owned(), pin_flag(access, chosen)),
        ))
    };
    // Wave 2 writes the ONE lane-row shape (an array with `model` on
    // each row); the 0.117 manifests carried a map keyed by model.
    if let Some(list) = rows.as_array() {
        return Some(
            list.iter()
                .filter_map(|row| {
                    let model = row.get("model")?.as_str()?;
                    let task = row.get("task").and_then(serde_json::Value::as_str);
                    carry(&nika_providers::lane_label(model, task), row)
                })
                .collect(),
        );
    }
    Some(
        rows.as_object()?
            .iter()
            .filter_map(|(model, row)| carry(model, row))
            .collect(),
    )
}

/// The resume's access verdict (One Door · wave 1b · the pack's law:
/// « resume cannot switch access silently »).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum AccessVerdict {
    /// The resume proceeds — `changed` lists `(model, recorded, live)`
    /// for every lane an explicit `--access` moved (noticed, never
    /// silent).
    Proceed {
        /// The lanes the explicit pin moved, `(model, recorded, live)`.
        changed: Vec<(String, String, String)>,
    },
    /// The resume refuses — a lane would move without a flag (the
    /// message names both paths and the two explicit flags).
    Refuse(String),
}

/// Judge a resume's access carry: the recorded lanes against the LIVE
/// plan's admitted lanes. An explicit `--access` names the change and
/// proceeds; silence over a moved lane refuses. A trace with no recorded
/// lanes (an older engine) carries no claim — nothing to judge.
#[must_use]
pub fn judge_access(
    recorded: Option<&BTreeMap<String, LaneCarry>>,
    live: &BTreeMap<String, LaneCarry>,
    declared_pin: Option<&str>,
) -> AccessVerdict {
    let Some(recorded) = recorded else {
        return AccessVerdict::Proceed {
            changed: Vec::new(),
        };
    };
    let moved: Vec<(String, LaneCarry, LaneCarry)> = recorded
        .iter()
        .filter_map(|(model, was)| {
            let now = live.get(model)?;
            (now.0 != was.0).then(|| (model.clone(), was.clone(), now.clone()))
        })
        .collect();
    if moved.is_empty() || declared_pin.is_some() {
        return AccessVerdict::Proceed {
            changed: moved
                .into_iter()
                .map(|(model, was, now)| (model, was.0, now.0))
                .collect(),
        };
    }
    let (model, (was, keep), (now, name)) = &moved[0];
    AccessVerdict::Refuse(format!(
        "the trace ran `{model}` on `{was}` · this machine now resolves `{now}` — an access \
         change is judged, never assumed: resume with `--access {keep}` to keep the recorded \
         path, or `--access {name}` to name the change explicitly"
    ))
}

/// Parse + validate the repeatable `--answer TASK=VALUE` pairs: the task
/// must exist AND be a direct `invoke: nika:prompt` (an answer aimed at
/// anything else would silently do nothing — refused instead, the same
/// posture as an unknown `--var` key).
///
/// # Errors
///
/// A human-readable refusal (environment class).
pub fn parse_answers(
    pairs: &[String],
    wf: &RawWorkflow,
) -> Result<BTreeMap<String, serde_json::Value>, String> {
    // SKELETON (child-depth prompt pause), wired in the window: a child-addressed answer
    // `--answer <child-path>:<task>=…` (the id `WorkflowPause::nested` minted)
    // splits on the FIRST `:` — `<child-path>` resolves the child workflow
    // through the snapshot/reader and `<task>` is validated as a direct
    // `invoke: nika:prompt` in THAT child, then bound into the child on resume.
    // Today only same-file task ids are accepted (the child side is not wired).
    let mut answers = BTreeMap::new();
    for pair in pairs {
        let (task_id, raw) = match pair.split_once('=') {
            Some((t, v)) if !t.trim().is_empty() => (t.trim(), v),
            _ => return Err(format!("--answer expects TASK=VALUE, got `{pair}`")),
        };
        let Some(task) = wf.tasks.iter().find(|t| t.value.id.value == task_id) else {
            let ids: Vec<&str> = wf.tasks.iter().map(|t| t.value.id.value.as_str()).collect();
            return Err(format!(
                "--answer {task_id}: unknown task — the workflow declares: {}",
                ids.join(" · ")
            ));
        };
        let is_prompt = matches!(
            &task.value.action,
            nika_schema::raw::RawAction::Invoke(invoke)
                if invoke.tool().map(|t| t.value.as_str()) == Some("nika:prompt")
        );
        // P3 B5 · an `agent:` task is answerable too: on a harness seat
        // its out-of-grants ask pauses the run (NIKA-1806) and this
        // answer is the operator's bound verdict.
        let is_agent = matches!(&task.value.action, nika_schema::raw::RawAction::Agent(_));
        if !is_prompt && !is_agent {
            return Err(format!(
                "--answer {task_id}: not a `nika:prompt` or `agent` task — an answer would do nothing"
            ));
        }
        // Persona 17: confirm prints `[yes/no]`. Bind the same boolean
        // the TTY writes, for a confirm gate and for the ask of an agent —
        // and only then. `mode: input` (and `choice`) keeps `yes` as the
        // string `"yes"`; a boolean does not fill an input gate (the GATED
        // resume e2e).
        let value = match confirm_yes_no(&task.value, raw) {
            Some(flag) => serde_json::Value::Bool(flag),
            None => match serde_json::from_str(raw) {
                Ok(serde_json::Value::String(text)) => serde_json::Value::String(text),
                // A gate that takes text takes what was typed: `--answer review=42` picks the
                // choice `42` the resume line prints, where a shell cannot pass a JSON string
                // without a second quoting (`'"42"'` still gives its text).
                Ok(_) if takes_text(&task.value) => serde_json::Value::String(raw.to_owned()),
                Ok(parsed) => parsed,
                Err(_) => serde_json::Value::String(raw.to_owned()),
            },
        };
        // #1284 · a duplicate flag for ONE task: identical values dedupe
        // (a retried CI line is not an error); conflicting ones refuse —
        // last-wins was a silent coin toss on a human gate.
        if let Some(prior) = answers.get(task_id) {
            if prior != &value {
                return Err(format!(
                    "--answer {task_id}: conflicting answers `{prior}` and `{value}` — give \
                     exactly one"
                ));
            }
            continue;
        }
        // #1284 · the SHAPE is judged against the declared mode where it
        // is literal — a confirm typo used to ride to the builtin, fail
        // PROMPT-001 and silently pause (the runtime gate re-judges the
        // RESOLVED mode; this is the earliest honest refusal).
        if is_prompt {
            judge_answer_shape(task_id, &task.value, &value)?;
        } else if !value.is_boolean() {
            return Err(format!(
                "--answer {task_id}: `{value}` — what an agent asks to do takes yes or no \
                 (`true` or `false`)"
            ));
        }
        answers.insert(task_id.to_owned(), value);
    }
    Ok(answers)
}

/// Confirm-mode `nika:prompt` (stdlib default) accepts the TTY's
/// `yes`/`y`/`no`/`n`, and so does an agent's ask, which is a confirm too.
/// Every other answerable task leaves the raw token for JSON-or-string parse.
fn confirm_yes_no(task: &nika_schema::raw::RawTask, raw: &str) -> Option<bool> {
    let agent = matches!(&task.action, nika_schema::raw::RawAction::Agent(_));
    if !agent && !is_confirm_prompt(task) {
        return None;
    }
    match raw.trim().to_ascii_lowercase().as_str() {
        "yes" | "y" => Some(true),
        "no" | "n" => Some(false),
        _ => None,
    }
}

/// Whether `task` is a `nika:prompt` whose literal mode takes text (`input` or `choice`): its
/// answer is the text typed, never a number or a boolean it happens to spell.
fn takes_text(task: &nika_schema::raw::RawTask) -> bool {
    let nika_schema::raw::RawAction::Invoke(invoke) = &task.action else {
        return false;
    };
    if invoke.tool().map(|t| t.value.as_str()) != Some("nika:prompt") {
        return false;
    }
    matches!(
        (invoke.args.as_ref())
            .and_then(|a| a.value.get("mode"))
            .and_then(serde_json::Value::as_str),
        Some("input" | "choice")
    )
}

fn is_confirm_prompt(task: &nika_schema::raw::RawTask) -> bool {
    let nika_schema::raw::RawAction::Invoke(invoke) = &task.action else {
        return false;
    };
    if invoke.tool().map(|t| t.value.as_str()) != Some("nika:prompt") {
        return false;
    }
    match invoke
        .args
        .as_ref()
        .and_then(|a| a.value.get("mode"))
        .and_then(serde_json::Value::as_str)
    {
        None | Some("confirm") => true,
        Some(_) => false,
    }
}

/// A `--answer` that names a task already journaled as success in the
/// resume plan would re-open a settled gate (#1067). Fresh runs (`plan`
/// empty), paused gates (the prompt never completed, so it is not in
/// the plan) and gates whose recorded decision does not count in this resume
/// still accept answers. A decided gate stays decided.
///
/// Returns the gates an earlier engine decided without recording what their
/// decision let run: an answer given to one with no question over what is
/// left counts for nothing, and the run asks again where a task is left.
///
/// # Errors
///
/// A human-readable refusal (environment class).
pub fn refuse_reopened_settled_gates(
    plan: &ResumePlan,
    answers: &BTreeMap<String, serde_json::Value>,
) -> Result<Vec<String>, String> {
    let mut unused = Vec::new();
    for id in answers.keys() {
        let decided = plan
            .get(id)
            .filter(|prior| !prior.withdrawn && !prior.reruns);
        let Some(prior) = decided else { continue };
        if prior.approval_shown_hash.is_some() && prior.approval_released.is_none() {
            unused.push(id.clone());
            continue;
        }
        return Err(format!(
            "--answer {id}: this gate already settled in the resumed trace · a decided gate \
             stays decided. Run the same command without `--answer {id}`: what is done stays \
             done, and the run goes on with what is left"
        ));
    }
    Ok(unused)
}

/// The parse-time shape law (#1284): a LITERAL `mode:` names the answer
/// shape — `confirm` takes a boolean · `input` a string · `choice` one
/// of its literal `choices:`. A templated mode (or args) stays un-judged
/// here; the runtime's approval gate owns the resolved mode.
fn judge_answer_shape(
    task_id: &str,
    task: &nika_schema::raw::RawTask,
    value: &serde_json::Value,
) -> Result<(), String> {
    let nika_schema::raw::RawAction::Invoke(invoke) = &task.action else {
        return Ok(());
    };
    let args = invoke.args.as_ref().map(|a| &a.value);
    let literal =
        |v: &serde_json::Value| v.as_str().map(str::to_owned).filter(|s| !s.contains("${{"));
    // A non-object (templated) args block resolves at run — un-judged.
    let Some(serde_json::Value::Object(map)) = args else {
        return Ok(());
    };
    let mode = match map.get("mode") {
        // The stdlib default IS confirm (§prompt).
        None => "confirm".to_owned(),
        Some(raw) => match literal(raw) {
            Some(mode) => mode,
            None => return Ok(()), // templated mode — the runtime judges
        },
    };
    match mode.as_str() {
        "confirm" if !value.is_boolean() => Err(format!(
            "--answer {task_id}: `{value}` — a confirm gate takes true or false"
        )),
        "input" if !value.is_string() => Err(format!(
            "--answer {task_id}: `{value}` — an input gate takes a string (quote it)"
        )),
        "choice" => {
            let choices: Option<Vec<String>> = map
                .get("choices")
                .and_then(serde_json::Value::as_array)
                .and_then(|items| items.iter().map(&literal).collect());
            let named = value.as_str();
            // Membership judges only a fully-literal choice list.
            if named.is_none()
                || choices
                    .as_ref()
                    .is_some_and(|choices| named.is_some_and(|n| !choices.iter().any(|c| c == n)))
            {
                return Err(format!(
                    "--answer {task_id}: `{value}` — a choice gate takes one of the declared \
                     choices: {}",
                    choices.unwrap_or_default().join(" · ")
                ));
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

/// The resume's chain-trust verdict (ADR-099 trust amendment ·
/// 2026-08-08) — a resume TRUSTS the trace's recorded successes: it
/// serves them as cache hits and runs live tasks on their values. The
/// tamper-evidence walk ([`crate::chain::walk`]) therefore judges the
/// trace BEFORE the fold: the journal is one artifact with two roles
/// (the audit record · the checkpoint), and the second role now
/// CONSULTS the first — enforced, no longer aspirational. The opt-out
/// stays possible but NAMED (`--resume-unverified` · attested on the
/// run's boot manifest), never a silent default.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum TrustVerdict {
    /// The chain holds over every line — or over every COMPLETE line:
    /// a crash (killed mid-flight · a torn tail) leaves an honest
    /// journal, and crash-resumption is exactly the resume use case.
    Verified,
    /// A pre-chain (pre-0.96) or event-less journal: nothing to verify
    /// and — the fold finds no resume keys on it — nothing to trust.
    /// The honest-degradation law covers it (a notice, never an error).
    Unverifiable,
    /// The chain is broken, unreadable mid-journal, or over the line
    /// bound — the forgery / `DoS` class. The run refuses unless the
    /// operator names the opt-out; `finding` carries the walk's
    /// one-line evidence (sanitized — the journal is untrusted input).
    Tampered {
        /// The walk's one-line finding (line · hashes · bound named).
        finding: String,
    },
}

/// Judge a `--resume` trace's chain BEFORE its records are trusted —
/// the pure half; the caller maps the verdict to its exit class and
/// attests any opt-out on the run's boot manifest. A crash leaves a
/// torn TAIL (trusted); a bad line with good lines after it is a HOLE
/// (the tamper class — no crash writes one).
#[must_use]
pub fn judge_trust(raw: &str) -> TrustVerdict {
    use crate::chain::Verdict;
    match crate::chain::walk(raw) {
        Verdict::Intact { .. } | Verdict::Incomplete { .. } | Verdict::TornTail { .. } => {
            TrustVerdict::Verified
        }
        Verdict::Unchained | Verdict::Empty => TrustVerdict::Unverifiable,
        Verdict::Broken {
            line,
            recorded,
            computed,
        } => TrustVerdict::Tampered {
            finding: format!(
                "chain BROKEN at line {line} — recorded {} · computed {} (edited, inserted, dropped or reordered)",
                short(&recorded),
                short(&computed)
            ),
        },
        Verdict::Unreadable { line } => TrustVerdict::Tampered {
            finding: format!(
                "line {line} is not valid JSON mid-journal — a crash leaves a torn tail, not a hole; the chain is unverifiable"
            ),
        },
        Verdict::LineOverLong { line, got } => TrustVerdict::Tampered {
            finding: format!(
                "line {line} is {got} bytes — over the journal line bound (a journal line is small; an oversized one is the DoS class)"
            ),
        },
    }
}

/// First 16 chars of a control-stripped string — a journal field is
/// untrusted input: terminal escapes never ride a finding (the
/// `trace verify` voice, one idiom).
fn short(hex: &str) -> String {
    hex.chars().filter(|c| !c.is_control()).take(16).collect()
}

/// The fold's yield — the skip plan plus the honesty counters the
/// notices are built from.
#[non_exhaustive]
pub struct PlanFold {
    /// task id → its journaled success identity (last record wins).
    pub plan: ResumePlan,
    /// Successes journaled WITHOUT a resume identity (an older engine ·
    /// a non-eligible task) — drives the honest-degradation notice.
    pub keyless: usize,
    /// Records whose `output` field would not parse back — treated as
    /// keyless (never a guess · ADR-099: an unreadable record re-runs).
    pub unreadable: usize,
    /// Records whose `output` withholds opaque bytes (the journal kept
    /// their length and digest, never the bytes): never served, their
    /// tasks run.
    pub withheld: usize,
    /// The tasks a frame names as finished ([`fields::CARRIED_TASKS`]) that
    /// have no record here: the value that held it is missing or altered, it
    /// held a secret, or the leg was killed before it came back to it. Each
    /// ran once, and nothing can serve it.
    pub(crate) lost: BTreeSet<String>,
    /// Every task the trace says ran to its end, whether or not it can be
    /// served.
    pub(crate) finished: BTreeSet<String>,
    /// The gates a standing consent record decided (spec 10 (k)): a record applies only in a
    /// fresh run, so their decisions are withdrawn and they ask again for what is left to run,
    /// by task id.
    pub standing_asked: Vec<String>,
    /// The F-P4 resume authority (NEP-0013): the approval ticket the
    /// LAST `workflow_paused` frame serialized (`approval_*` fields)
    /// plus the trace's own run identity (its `workflow_started` event
    /// id — the cross-run check lives in the trace's bytes). `None`
    /// when the trace carries no pause, or a pre-F-P4 one (no shown
    /// hash to bind against — the `--answer` then binds unvalidated,
    /// the ADR-099 contract unchanged).
    pub paused: Option<PausedApproval>,
    /// The finished tasks the journal has no result to serve for, by task id, and why.
    pub(crate) unserved: BTreeMap<String, Unserved>,
}

/// Fold a trace's events into the skip plan. BOTH `task_completed` and
/// `task_cache_hit` records count (a resumed run's own trace is itself
/// resumable); the LAST record per task wins (one terminal per run —
/// last-wins also covers a file carrying run + resume appended). A
/// record that withholds opaque bytes
/// ([`nika_runtime::resume::withholds_bytes`]) is counted and never
/// planned, and it takes an earlier record of its task out of the plan:
/// the last record decides. A record that settled `success`/`recovered`
/// carries its recovered mark (spec 17 §a recovered task on resume), its
/// `for_each` rows read from its `items` or the pages its leg journaled
/// before it; it is planned whatever its recovered value holds, and its mark
/// says whether the record holds that value (a record that journals no
/// `output` holds none) and the key recipe its leg declares. A fan-out row a recovery did not give is an action
/// output: where the record does not hold it whole, the task leaves the plan
/// and runs. A recovery a pause left waiting is planned from its row of that
/// frame's `parked` array, as a mark that holds no value; so is a recovered
/// task a resume settled `failure` without running it, from the
/// `recovered_from` its `task_failed` carries. A gate the journal pauses on
/// leaves the plan: its question is open. A task the leg did not come back to
/// is planned from the records its frames carry on ([`fields::CARRIED`]), and
/// so is a gate it asked again, its earlier decision withdrawn. The
/// F-P4 paused ticket folds with the same last-wins law.
#[must_use]
pub fn fold_plan(events: &[Event]) -> PlanFold {
    fold_kept(events, &mut HeldValues::default())
}

/// [`fold_plan`] over events whose large values are still beside their journal: `kept` holds
/// them, each once. A finished task whose value it cannot hold leaves the plan, and
/// [`PlanFold::unserved`] says why, as for any other the journal has nothing to serve for.
pub(crate) fn fold_kept(events: &[Event], kept: &mut HeldValues) -> PlanFold {
    let mut fold = PlanFold {
        plan: ResumePlan::new(),
        keyless: 0,
        unreadable: 0,
        withheld: 0,
        lost: BTreeSet::new(),
        finished: BTreeSet::new(),
        paused: fold_paused_approval(events),
        standing_asked: Vec::new(),
        unserved: BTreeMap::new(),
    };
    let mut pages = recovered::ItemPages::default();
    // The key recipe of the leg a record was written in.
    let mut recipe = 1;
    for (at, event) in events.iter().enumerate() {
        let row_pages = pages.read(event, kept);
        match event.kind {
            EventKind::WorkflowStarted => recipe = recovered::recipe(event),
            // A recovery a pause left waiting is planned from its `parked` row, and the gate
            // the run pauses on leaves the plan: its question is open.
            EventKind::WorkflowPaused => {
                fold.plan.extend(recovered::parked(event, recipe));
                str_field(event, "task").and_then(|gate| fold.plan.remove(gate));
            }
            // A recovered task a resume settled `failure` is planned from that frame.
            EventKind::TaskFailed => fold.failed(event, row_pages, recipe, kept),
            EventKind::TaskCompleted | EventKind::TaskCacheHit => {
                fold.finished(event, &events[..at], row_pages, recipe, kept);
            }
            _ => {}
        }
    }
    // A record this trace holds of a task is newer than one it carries on.
    let carried = (events.iter()).filter_map(|event| str_field(event, fields::CARRIED));
    for (task, prior) in carried.flat_map(read_carried) {
        if !fold.unserved.contains_key(&task) {
            fold.plan.entry(task).or_insert(prior);
        }
    }
    let mut lost = named_finished(events);
    // The gate the journal waits at is no finished task: its question is open.
    let open = (events.iter().rev()).find(|event| event.kind == EventKind::WorkflowPaused);
    let open = open.and_then(|pause| str_field(pause, "task"));
    fold.finished.extend(lost.iter().cloned());
    fold.finished.retain(|task| Some(task.as_str()) != open);
    lost.retain(|task| {
        !fold.plan.contains_key(task)
            && !fold.unserved.contains_key(task)
            && Some(task.as_str()) != open
    });
    let nothing = |task: &String| (task.clone(), Unserved::Lost);
    fold.unserved.extend(lost.iter().map(nothing));
    fold.lost = lost;
    // Every plan a journal yields obeys spec 10 (k): a decision a record took does not count.
    fold.standing_asked = strip_standing_decisions(&mut fold.plan, events);
    fold
}

impl PlanFold {
    /// Plan the record `event` of a finished task, the frames of its journal before it in
    /// `before` and the `task_items` pages of its leg in `pages`.
    fn finished(
        &mut self,
        event: &Event,
        before: &[Event],
        pages: Result<Vec<String>, Unheld>,
        recipe: u32,
        kept: &mut HeldValues,
    ) {
        let Some(task) = str_field(event, "task") else {
            return;
        };
        self.finished.insert(task.to_owned());
        let (Some(def), Some(input)) = (
            str_field(event, fields::DEF_HASH),
            str_field(event, fields::INPUT_HASH),
        ) else {
            self.keyless += 1;
            self.unserved_unless_planned(task, Unserved::NoKey);
            return;
        };
        let read = pages.and_then(|pages| recovered::read(event, before, &pages, kept));
        let (output, recovery) = match read {
            Ok(Some(read)) => read,
            Ok(None) => {
                self.unreadable += 1;
                let why = if kept.unverified_in(event) {
                    Unserved::Altered
                } else {
                    Unserved::Unreadable
                };
                self.unserved_unless_planned(task, why);
                return;
            }
            Err(unheld) => return self.leave(task, Unserved::TooLarge(unheld)),
        };
        // A recovered record stays a mark whatever its recovered value holds:
        // its `recover:` is evaluated again, never served from bytes it
        // lacks. A value an action gave must be held whole, as any record's.
        let withholds = nika_runtime::resume::withholds_bytes(&output);
        let whole = match &recovery {
            Some(mark) => recovered::holds_action_rows(&output, mark),
            None => !withholds,
        };
        if !whole {
            let why = if withholds {
                self.withheld += 1;
                Unserved::Withheld
            } else {
                self.unreadable += 1;
                Unserved::Unreadable
            };
            return self.leave(task, why);
        }
        // A decided gate's record names the content its decision bound; the
        // runtime serves that decision only while the gate binds it.
        // An unreadable `approval_released` reads as none: the gate asks again.
        let approval = str_field(event, fields::APPROVAL_SHOWN_HASH).map(str::to_owned);
        let released = str_field(event, fields::APPROVAL_RELEASED).and_then(Released::from_json);
        let mut prior =
            PriorSuccess::new(def.to_owned(), input.to_owned(), serde_json::Value::Null)
                .with_approval_shown_hash(approval)
                .with_approval_released(released)
                .with_recovery(recovery.map(|mark| mark.with_recipe(recipe)));
        prior.output = output;
        self.unserved.remove(task);
        self.plan.insert(task.to_owned(), prior);
    }

    /// Plan the `task_failed` frame `event` of a recovered task a resume settled
    /// `failure` without running it, as a mark that holds no value. A fan-out
    /// whose rows that were not recovered the frame cannot hold leaves the plan.
    /// Any other failure plans nothing.
    fn failed(
        &mut self,
        event: &Event,
        pages: Result<Vec<String>, Unheld>,
        recipe: u32,
        kept: &mut HeldValues,
    ) {
        match pages.and_then(|pages| recovered::failed(event, &pages, recipe, kept)) {
            Ok(None) => {}
            Ok(Some((task, prior))) => {
                let whole = (prior.recovery.as_ref())
                    .is_some_and(|mark| recovered::holds_action_rows(&prior.output, mark));
                if whole {
                    self.unserved.remove(&task);
                    self.plan.insert(task, prior);
                } else {
                    let altered = kept.unverified_in(event);
                    let why = if altered {
                        Unserved::Altered
                    } else {
                        Unserved::NoKey
                    };
                    self.leave(&task, why);
                }
            }
            Err(unheld) => {
                if let Some(task) = str_field(event, "task") {
                    self.leave(task, Unserved::TooLarge(unheld));
                }
            }
        }
    }

    /// `task` finished and leaves the plan: its last record serves nothing.
    fn leave(&mut self, task: &str, why: Unserved) {
        self.plan.remove(task);
        self.unserved.insert(task.to_owned(), why);
    }

    /// `task` finished and this record serves nothing, where no earlier one serves it either.
    fn unserved_unless_planned(&mut self, task: &str, why: Unserved) {
        if !self.plan.contains_key(task) {
            self.unserved.insert(task.to_owned(), why);
        }
    }
}

/// The tasks `events` record as completed and `plan` does not carry, in journal order, each
/// named once: a resume runs them again (no resume identity, a secret masked in what the
/// journal kept, an output that does not read back or that withholds opaque bytes).
#[must_use]
pub fn completed_outside(events: &[Event], plan: &ResumePlan) -> Vec<String> {
    let mut again: Vec<String> = Vec::new();
    for event in events {
        if let (EventKind::TaskCompleted | EventKind::TaskCacheHit, Some(task)) =
            (event.kind, str_field(event, "task"))
            && !plan.contains_key(task)
            && !again.iter().any(|named| named == task)
        {
            again.push(task.to_owned());
        }
    }
    again
}

/// The tasks the frames of `events` name as finished ([`fields::CARRIED_TASKS`]): on the first
/// frame of a resumed leg, every task finished before it; on its last one, those it did not come
/// back to. A task the leg settles after its first frame is what that record says of it: one that
/// ran again and failed is finished no more. One that only started stays named, and so does one
/// that never did.
fn named_finished(events: &[Event]) -> BTreeSet<String> {
    let mut named = BTreeSet::new();
    let mut started = BTreeSet::new();
    for event in events {
        let task = str_field(event, "task").unwrap_or_default();
        match event.kind {
            EventKind::TaskStarted => {
                started.insert(task);
            }
            EventKind::TaskCompleted | EventKind::TaskCacheHit => {
                named.remove(task);
            }
            EventKind::TaskFailed | EventKind::TaskCancelled if started.contains(task) => {
                named.remove(task);
            }
            _ => {}
        }
        let tasks = str_field(event, fields::CARRIED_TASKS);
        named.extend(tasks.into_iter().flat_map(read_carried_tasks));
    }
    named
}

/// Why a journal that says a task finished has no result to serve for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Unserved {
    /// A value kept beside the journal is more than a resume holds.
    TooLarge(Unheld),
    /// A value kept beside the journal is missing or altered.
    Altered,
    /// The record holds bytes by their length and digest only.
    Withheld,
    /// The record does not read back.
    Unreadable,
    /// The record names no resume identity: a secret reached the task or its result, or the
    /// task is one a journal keeps no key for.
    NoKey,
    /// The journal names the task as finished and its record did not come back
    /// ([`PlanFold::lost`]).
    Lost,
}

impl std::fmt::Display for Unserved {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::TooLarge(unheld) => unheld.fmt(f),
            Self::Altered => f.write_str("its value beside the journal is missing or altered"),
            Self::Withheld => {
                f.write_str("the journal keeps the bytes it returned by their length and digest")
            }
            Self::Unreadable => f.write_str("its record in the journal does not read back"),
            Self::Lost => f.write_str(
                "the journal names it as finished without its result: a secret was found in it, \
                 its value beside the journal is missing, altered or too large, or the run was \
                 killed before it came back to it (the trace that run resumed may hold it)",
            ),
            Self::NoKey => f.write_str(
                "the journal keeps no result for it, as when a secret is masked in what it \
                 received or returned",
            ),
        }
    }
}

/// The F-P4 fold: read the LAST `workflow_paused` frame's `approval_*`
/// fields back into the ticket, and the trace's run identity from its
/// own `workflow_started` frame. Any absent or malformed piece yields
/// `None` — never a guess (an unreadable ticket simply cannot validate,
/// so the resume falls back to the unvalidated ADR-099 binding). A ticket
/// whose `approval_released` is absent or malformed names nothing of what its
/// answer releases: the runtime asks its question again. An ask of an agent
/// carries no window; a gate whose window is absent reads as expired.
fn fold_paused_approval(events: &[Event]) -> Option<PausedApproval> {
    let paused = events
        .iter()
        .rev()
        .find(|e| e.kind == EventKind::WorkflowPaused)?;
    let task = str_field(paused, "task")?;
    let shown_hash = str_field(paused, "approval_shown_hash")?;
    let nonce = str_field(paused, "approval_nonce")?;
    let minted_at_ms = int_field(paused, "approval_minted_at_ms")?;
    let window = int_field(paused, "approval_ttl_seconds").unwrap_or(0);
    let ttl_seconds = u32::try_from(window).ok()?;
    let started = (events.iter()).find(|e| e.kind == EventKind::WorkflowStarted)?;
    let trace_nonce = started.id.uuid.to_string();
    let file = ["workflow_sha256", "workflow_sha256_lf"]
        .into_iter()
        .filter_map(|key| str_field(started, key).map(str::to_owned))
        .collect();
    let ticket = ApprovalTicket::new(
        shown_hash.to_owned(),
        nonce.to_owned(),
        task.to_owned(),
        minted_at_ms,
        ttl_seconds,
    )
    .with_released(str_field(paused, fields::APPROVAL_RELEASED).and_then(Released::from_json));
    Some(PausedApproval::new(ticket, trace_nonce).with_recorded_file(file))
}

/// Apply `--from <task_id>` (ADR-099 §3): remove the named task AND its
/// transitive downstream from the plan so they re-run even on an
/// identity match. An unknown id is refused pre-run (the same contract
/// as an unknown `--var` key).
///
/// # Errors
///
/// A human-readable refusal naming the declared task ids.
pub fn apply_from(plan: &mut ResumePlan, wf: &RawWorkflow, from: &str) -> Result<(), String> {
    for id in forced_by(wf, from)? {
        plan.remove(&id);
    }
    Ok(())
}

/// The tasks `--from <from>` runs again: that one, and every task after it.
pub(crate) fn forced_by(wf: &RawWorkflow, from: &str) -> Result<BTreeSet<String>, String> {
    let ids: Vec<&str> = wf.tasks.iter().map(|t| t.value.id.value.as_str()).collect();
    if !ids.contains(&from) {
        return Err(format!(
            "--from {from}: unknown task — the workflow declares: {}",
            ids.join(" · ")
        ));
    }
    // downstream edges: task → the tasks that observe it (`after:` ∪
    // `tasks.<id>` template references ∪ the members of a group it folds ·
    // over-collection is safe).
    let mut downstream: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (task, producers) in
        (wf.tasks.iter()).zip(nika_check::analyzer::edges::producers(&wf.tasks))
    {
        let mut upstreams = referenced_upstreams(&task.value);
        upstreams.extend(producers);
        for upstream in upstreams {
            downstream
                .entry(upstream)
                .or_default()
                .push(task.value.id.value.clone());
        }
    }
    let mut forced: BTreeSet<String> = BTreeSet::new();
    let mut queue = vec![from.to_owned()];
    while let Some(id) = queue.pop() {
        if !forced.insert(id.clone()) {
            continue;
        }
        if let Some(consumers) = downstream.get(&id) {
            queue.extend(consumers.iter().cloned());
        }
    }
    Ok(forced)
}

/// Run the task `from` again, with every task after it ([`apply_from`]), and
/// keep of each finished one that it ran once: a question that lets it run
/// says so. Returns those tasks.
///
/// # Errors
///
/// A human-readable refusal naming the declared task ids.
pub fn run_again_from(
    plan: &mut ResumePlan,
    wf: &RawWorkflow,
    from: &str,
) -> Result<Vec<String>, String> {
    let mut again: Vec<String> = plan.keys().cloned().collect();
    apply_from(plan, wf, from)?;
    again.retain(|task| !plan.contains_key(task));
    let once = |task: &String| (task.clone(), PriorSuccess::run_again());
    plan.extend(again.iter().map(once));
    Ok(again)
}

/// Withdraw every recorded `nika:prompt` decision of the plan (the wave-7
/// gauntlet · `--resume-unverified`): a recorded human decision is a
/// credential, and a chain the operator waived no longer binds it to this
/// run: it lets nothing run, and the gate asks again for what is left. A
/// recovered gate holds no decision: its record leaves the plan. Returns the
/// task ids whose decision does not count.
pub fn strip_gate_records(plan: &mut ResumePlan, wf: &RawWorkflow) -> Vec<String> {
    let mut asked = Vec::new();
    for task in &wf.tasks {
        let id = &task.value.id.value;
        let is_prompt = matches!(
            &task.value.action,
            nika_schema::raw::RawAction::Invoke(invoke)
                if invoke.tool().map(|t| t.value.as_str()) == Some("nika:prompt")
        );
        if is_prompt && withdraw(plan, id) {
            asked.push(id.clone());
        }
    }
    asked
}

/// Withdraw the decision of every gate a standing consent record decided (spec 10 (k)): a
/// record applies only in a fresh run the operator starts, never in a resumed run or a leg of
/// one, so a decision it made lets nothing run there and the gate asks again for what is left.
/// Returns the task ids whose decision does not count.
fn strip_standing_decisions(plan: &mut ResumePlan, events: &[Event]) -> Vec<String> {
    let decided: BTreeSet<&str> = (events.iter())
        .filter(|event| event.kind == EventKind::ApprovalDecided)
        .filter(|event| str_field(event, "source") == Some("standing"))
        .filter_map(|event| str_field(event, "task"))
        .collect();
    (decided.into_iter())
        .filter(|id| withdraw(plan, id))
        .map(str::to_owned)
        .collect()
}

/// The post-run summary line (`--resume` only): what skipped, what ran.
#[must_use]
pub fn summary_line(cache_hits: usize, ran_live: usize) -> String {
    format!("resumed · {cache_hits} skipped (cache hit) · {ran_live} ran live")
}

pub(crate) fn str_field<'a>(event: &'a Event, key: &str) -> Option<&'a str> {
    event.fields.iter().find(|kv| kv.key == key).and_then(|kv| {
        if let FieldValue::String(s) = &kv.value {
            Some(s.as_str())
        } else {
            None
        }
    })
}

/// The int twin of [`str_field`] (the F-P4 `approval_*` mint/TTL fields).
fn int_field(event: &Event, key: &str) -> Option<i64> {
    event.fields.iter().find(|kv| kv.key == key).and_then(|kv| {
        if let FieldValue::Int(v) = &kv.value {
            Some(*v)
        } else {
            None
        }
    })
}

#[cfg(test)]
mod recovered_tests;
#[cfg(test)]
mod withheld_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use nika_types::id::EventId;
    use nika_types::resource::KeyValue;
    use nika_types::timestamp::Timestamp;
    use uuid::Uuid;

    fn event(kind: EventKind, task: &str, keyed: bool) -> Event {
        let mut e = Event::new(EventId::new(Uuid::nil()), Timestamp::from_unix_ms(0), kind)
            .with_field(KeyValue::new("task", FieldValue::String(task.to_owned())));
        if keyed {
            e = e
                .with_field(KeyValue::new(
                    fields::DEF_HASH,
                    FieldValue::String("d".repeat(64)),
                ))
                .with_field(KeyValue::new(
                    fields::INPUT_HASH,
                    FieldValue::String("i".repeat(64)),
                ))
                .with_field(KeyValue::new(
                    fields::OUTPUT,
                    FieldValue::String("\"out\"".to_owned()),
                ));
        }
        e
    }

    #[test]
    fn fold_collects_keyed_successes_and_counts_keyless() {
        let events = vec![
            event(EventKind::TaskCompleted, "a", true),
            event(EventKind::TaskCompleted, "old", false), // pre-ADR-099 record
            event(EventKind::TaskCacheHit, "b", true),     // a resumed trace resumes
            event(EventKind::TaskFailed, "c", false),      // failures never skip
        ];
        let fold = fold_plan(&events);
        assert_eq!(fold.plan.len(), 2);
        assert!(fold.plan.contains_key("a") && fold.plan.contains_key("b"));
        assert_eq!(fold.keyless, 1, "the old record is counted, not an error");
        assert_eq!(fold.unreadable, 0);
    }

    /// A decided gate's record names the content its decision bound, on its
    /// completion and on the cache hit that served it alike; a record without
    /// one (another task, an earlier engine) folds none.
    #[test]
    fn fold_reads_the_content_hash_a_journaled_decision_bound() {
        let decided = |kind: EventKind, task: &str, hash: &str| {
            event(kind, task, true).with_field(KeyValue::new(
                fields::APPROVAL_SHOWN_HASH,
                FieldValue::String(hash.to_owned()),
            ))
        };
        let events = vec![
            decided(EventKind::TaskCompleted, "ask", &"a".repeat(64)),
            decided(EventKind::TaskCacheHit, "served", &"b".repeat(64)),
            event(EventKind::TaskCompleted, "write", true),
        ];
        let plan = fold_plan(&events).plan;
        let hash = |task: &str| plan[task].approval_shown_hash.clone();
        assert_eq!(hash("ask"), Some("a".repeat(64)));
        assert_eq!(hash("served"), Some("b".repeat(64)));
        assert_eq!(hash("write"), None);
    }

    /// What an answer releases folds back from the pause frame and from a decided gate's record;
    /// absent or unreadable, it folds none, and the runtime asks the question again. The paused
    /// ticket brings the digests its run recorded of its file.
    #[test]
    fn fold_reads_what_an_answer_released_or_nothing() {
        let released = r#"{"already_done":["a"],"covers":{"question":"aa"},"lets_run":["b"],"not_covered":["tasks.a.output"],"ran_before":["b"],"v":1}"#;
        let text = |key: &str, value: &str| KeyValue::new(key, FieldValue::String(value.into()));
        let folded = |written: Option<&str>| {
            let mut frames = [EventKind::TaskCompleted, EventKind::WorkflowPaused]
                .map(|kind| event(kind, "ask", true))
                .map(|e| e.with_field(text(fields::APPROVAL_SHOWN_HASH, &"a".repeat(64))));
            if let Some(written) = written {
                let field = |e: Event| e.with_field(text(fields::APPROVAL_RELEASED, written));
                frames = frames.map(field);
            }
            let [decided, pause] = frames;
            let record = |fold: PlanFold| fold.plan["ask"].approval_released.clone();
            let record = record(fold_plan(std::slice::from_ref(&decided)));
            let pause = pause
                .with_field(text("approval_nonce", "n"))
                .with_field(KeyValue::new("approval_minted_at_ms", FieldValue::Int(1)))
                .with_field(KeyValue::new("approval_ttl_seconds", FieldValue::Int(900)));
            let opening = event(EventKind::WorkflowStarted, "", false);
            let fold = fold_plan(&[opening, decided, pause]);
            assert!(!fold.plan.contains_key("ask"), "its question is open again");
            let ticket = fold.paused.expect("the pause holds a ticket").ticket;
            assert_eq!(ticket.released, record, "both frames read the same");
            record.map(|released| released.to_json())
        };
        assert_eq!(folded(Some(released)).as_deref(), Some(released));
        for unread in [
            None,
            Some("{"),
            Some(r#"{"v":2,"covers":{},"not_covered":[],"lets_run":[],"already_done":[]}"#),
            Some(r#"{"v":1,"covers":{},"not_covered":[],"lets_run":[],"already_done":[]}"#),
        ] {
            assert_eq!(folded(unread), None, "{unread:?}");
        }
    }

    /// A leg that stops at a gate carries on the records it did not come back to: they are
    /// planned like its own, and never over a record of its own.
    #[test]
    fn fold_plans_the_records_a_leg_carried_on() {
        let row = |hash: &str| {
            serde_json::json!({
                "def_hash": hash.repeat(64), "input_hash": "i".repeat(64), "output": "sent",
            })
        };
        let text = serde_json::json!({ "mail": row("a"), "step": row("b") }).to_string();
        let paused = event(EventKind::WorkflowPaused, "ask", false)
            .with_field(KeyValue::new(fields::CARRIED, FieldValue::String(text)));
        let fold = fold_plan(&[event(EventKind::TaskCompleted, "step", true), paused]);
        assert_eq!(fold.plan.keys().collect::<Vec<_>>(), ["mail", "step"]);
        assert_eq!(fold.plan["mail"].def_hash, "a".repeat(64));
        assert_eq!(*fold.plan["mail"].output, serde_json::json!("sent"));
        assert_ne!(fold.plan["step"].def_hash, "b".repeat(64), "its own wins");
        assert!(fold.lost.is_empty());
    }

    /// The finished tasks a frame names are known when their records do not come back: the value
    /// that held them is gone, or a record stayed out. They are in no plan, and never forgotten;
    /// the gate the journal waits at is not one of them.
    #[test]
    fn fold_names_the_finished_tasks_it_has_no_record_of() {
        let text = |key: &str, value: &str| KeyValue::new(key, FieldValue::String(value.into()));
        let paused = event(EventKind::WorkflowPaused, "ask", false)
            .with_field(text(
                fields::CARRIED_TASKS,
                r#"["ask","mail","note","step"]"#,
            ))
            .with_field(text(fields::CARRIED, &format!("sha256:{}", "0".repeat(64))));
        let fold = fold_plan(&[event(EventKind::TaskCompleted, "step", true), paused]);
        assert_eq!(fold.plan.keys().collect::<Vec<_>>(), ["step"]);
        assert_eq!(fold.lost, ["mail", "note"].map(str::to_owned).into());
        let finished = ["mail", "note", "step"].map(str::to_owned);
        assert_eq!(fold.finished, finished.into());
    }

    /// Cut after any of its frames, the journal of a resumed leg still says of each task finished
    /// before it that it is served, or finished with nothing to serve. A task the leg settled
    /// itself is what the leg says of it: `edited` ran again and failed, and is finished no more.
    #[test]
    fn fold_knows_a_finished_task_at_every_cut_of_a_leg() {
        let named = |event: Event, tasks: &str| {
            let tasks = FieldValue::String(tasks.to_owned());
            event.with_field(KeyValue::new(fields::CARRIED_TASKS, tasks))
        };
        let opening = event(EventKind::WorkflowStarted, "", false);
        let closing = event(EventKind::WorkflowFailed, "", false);
        let leg = [
            named(opening, r#"["edited","late","mail","note"]"#),
            event(EventKind::TaskCacheHit, "note", true),
            event(EventKind::TaskStarted, "edited", false),
            event(EventKind::TaskFailed, "edited", false),
            event(EventKind::TaskCacheHit, "mail", true),
            event(EventKind::TaskSkipped, "late", false),
            named(closing, r#"["late"]"#),
        ];
        for cut in 1..=leg.len() {
            let fold = fold_plan(&leg[..cut]);
            for task in ["late", "mail", "note"] {
                let (served, lost) = (fold.plan.contains_key(task), fold.lost.contains(task));
                assert!(served != lost, "`{task}` after frame {cut}");
                assert!(fold.finished.contains(task), "`{task}` after frame {cut}");
            }
            // Started and cut there, nothing says how it ended: it finished once before.
            assert_eq!(fold.lost.contains("edited"), cut < 4, "after frame {cut}");
            assert_eq!(fold.finished.contains("edited"), cut < 4, "frame {cut}");
        }
    }

    #[test]
    fn fold_treats_unparseable_output_as_not_skippable() {
        let broken = event(EventKind::TaskCompleted, "a", true).with_fields(vec![
            KeyValue::new("task", FieldValue::String("a".to_owned())),
            KeyValue::new(fields::DEF_HASH, FieldValue::String("d".repeat(64))),
            KeyValue::new(fields::INPUT_HASH, FieldValue::String("i".repeat(64))),
            KeyValue::new(fields::OUTPUT, FieldValue::String("{not json".to_owned())),
        ]);
        let fold = fold_plan(&[broken]);
        assert!(
            fold.plan.is_empty(),
            "an unreadable record re-runs, never guesses"
        );
        assert_eq!(fold.unreadable, 1);
    }

    #[test]
    fn from_removes_the_task_and_its_transitive_downstream() {
        const WF: &str = "nika: t\ntasks:\n  a:\n    exec: { command: [\"true\"] }\n  b:\n    after:\n      a: success\n    exec: { command: [\"true\"] }\n  c:\n    with:\n      prev: ${{ tasks.b.output }}\n    exec: { command: [\"echo\", \"${{ with.prev }}\"] }\n  solo:\n    exec: { command: [\"true\"] }\n";
        let wf = nika_schema::parse(
            WF,
            nika_schema::FileId::new(0),
            nika_schema::ParseMode::Strict,
        )
        .expect("parses");
        let mut plan = ResumePlan::new();
        for id in ["a", "b", "c", "solo"] {
            plan.insert(
                id.to_owned(),
                PriorSuccess::new("d".repeat(64), "i".repeat(64), serde_json::json!(null)),
            );
        }
        apply_from(&mut plan, &wf, "a").expect("known id");
        // (the gate stripper's test lives below · same fixture shape)
        // a forced · b (after a) · c (with: binding on b) — solo stays.
        assert!(!plan.contains_key("a"));
        assert!(!plan.contains_key("b"), "control edge walked");
        assert!(!plan.contains_key("c"), "binding edge walked transitively");
        assert!(
            plan.contains_key("solo"),
            "an untouched sibling still skips"
        );

        let err = apply_from(&mut plan, &wf, "ghost").expect_err("unknown id refused");
        assert!(err.contains("ghost") && err.contains("solo"), "{err}");

        // What runs again keeps that it ran once, however many times it is asked for.
        for id in ["a", "b"] {
            let prior = PriorSuccess::new("d".repeat(64), "i".repeat(64), true.into());
            plan.insert(id.to_owned(), prior);
        }
        assert_eq!(
            run_again_from(&mut plan, &wf, "b"),
            Ok(vec!["b".to_owned()])
        );
        assert_eq!(
            run_again_from(&mut plan, &wf, "a"),
            Ok(vec!["a".to_owned(), "b".to_owned()])
        );
        let again = plan.iter().filter(|(_, prior)| prior.reruns);
        let again: Vec<&str> = again.map(|(task, _)| task.as_str()).collect();
        assert_eq!(again, ["a", "b"]);
        assert!(!plan["solo"].reruns);
        assert!(run_again_from(&mut plan, &wf, "ghost").is_err());
    }

    /// A task that folds `group.<name>` reads every member of the group: forcing one member
    /// forces the fold and what reads it, and the other members keep their records.
    #[test]
    fn from_a_group_member_forces_the_task_that_folds_the_group() {
        const WF: &str = "nika: t\ntasks:\n  a:\n    group: legs\n    exec: { command: [\"true\"] }\n  b:\n    group: legs\n    exec: { command: [\"true\"] }\n  sum:\n    with:\n      all: ${{ group.legs }}\n    exec: { command: [\"echo\", \"${{ with.all }}\"] }\n  last:\n    after: { sum: success }\n    exec: { command: [\"true\"] }\n";
        let wf = nika_schema::parse(
            WF,
            nika_schema::FileId::new(0),
            nika_schema::ParseMode::Strict,
        )
        .expect("parses");
        let mut plan = ResumePlan::new();
        for id in ["a", "b", "sum", "last"] {
            plan.insert(
                id.to_owned(),
                PriorSuccess::new("d".repeat(64), "i".repeat(64), serde_json::json!(null)),
            );
        }
        apply_from(&mut plan, &wf, "b").expect("known id");
        assert_eq!(plan.keys().collect::<Vec<_>>(), ["a"]);
    }

    #[test]
    fn summary_line_names_both_sides() {
        assert_eq!(
            summary_line(3, 2),
            "resumed · 3 skipped (cache hit) · 2 ran live"
        );
    }

    // ── ADR-099 trust amendment · the chain precondition ─────────────

    /// A chained journal the way the sink writes one (the nika-dap
    /// chain-test idiom).
    fn chained(kinds: &[&str]) -> String {
        let mut chain = nika_event::source_id::sha256_hex(crate::chain::CHAIN_GENESIS);
        let mut out = String::new();
        for kind in kinds {
            let mut v = serde_json::json!({
                "id": {"uuid": "01912345-0000-7000-8000-000000000001"},
                "timestamp": 1000, "kind": kind, "run": null,
                "correlation": null, "fields": []
            });
            v["chain"] = serde_json::Value::String(chain.clone());
            let line = serde_json::to_string(&v).expect("test json");
            chain = nika_event::source_id::sha256_hex(line.as_bytes());
            out.push_str(&line);
            out.push('\n');
        }
        out
    }

    #[test]
    fn an_intact_or_crashed_journal_is_trusted() {
        assert_eq!(
            judge_trust(&chained(&["workflow_started", "workflow_completed"])),
            TrustVerdict::Verified
        );
        // The crash signatures ARE the resume use case — trusted.
        let killed = chained(&["workflow_started", "task_completed"]);
        assert_eq!(judge_trust(&killed), TrustVerdict::Verified);
        let mut torn = chained(&["workflow_started"]);
        torn.push_str("{\"id\":{\"uuid\":\"half-written-by-sigkill");
        assert_eq!(judge_trust(&torn), TrustVerdict::Verified);
    }

    #[test]
    fn a_pre_chain_journal_is_unverifiable_never_an_error() {
        let raw = "{\"kind\":\"workflow_started\"}\n";
        assert_eq!(judge_trust(raw), TrustVerdict::Unverifiable);
        assert_eq!(judge_trust(""), TrustVerdict::Unverifiable);
    }

    #[test]
    fn one_edited_byte_refuses_the_trust() {
        let raw = chained(&["workflow_started", "task_completed", "workflow_completed"])
            .replace("task_completed", "task_complexed");
        let TrustVerdict::Tampered { finding } = judge_trust(&raw) else {
            panic!("an edited journal is the tamper class");
        };
        assert!(finding.contains("BROKEN at line 3"), "{finding}");
    }

    #[test]
    fn a_mid_journal_hole_is_tampered_not_a_crash() {
        // A crash leaves a torn TAIL — a bad line with good lines after
        // it is the hole class, refused by name.
        let good = chained(&["workflow_started", "workflow_completed"]);
        let mut lines: Vec<&str> = good.lines().collect();
        lines.insert(1, "{corrupt");
        let raw = lines.join("\n");
        let TrustVerdict::Tampered { finding } = judge_trust(&raw) else {
            panic!("a mid-journal hole is not a crash");
        };
        assert!(finding.contains("line 2"), "{finding}");
    }

    #[test]
    fn a_finding_never_rides_terminal_escapes() {
        // The journal is untrusted input: an adversarial `chain` string
        // renders control-stripped and truncated (the verify idiom).
        let mut raw = chained(&["workflow_started", "workflow_completed"]);
        raw = raw.replacen("\"chain\":\"", "\"chain\":\"\u{1b}[2Jevil", 1);
        let TrustVerdict::Tampered { finding } = judge_trust(&raw) else {
            panic!("a forged chain field is the tamper class");
        };
        assert!(!finding.contains('\u{1b}'), "stripped: {finding}");
    }

    mod answer_shapes;

    #[test]
    fn answers_bind_only_known_prompt_tasks() {
        const WF: &str = "nika: t\ntasks:\n  ask:\n    invoke:\n      tool: \"nika:prompt\"\n      args: { mode: \"confirm\", message: \"go?\" }\n  build:\n    exec: { command: [\"true\"] }\n";
        // An agent-task fixture (B5 · items live at scope top, the lint law).
        const AGENT_WF: &str = "nika: t\ntasks:\n  fix:\n    agent: { prompt: \"x\" }\n";
        const INPUT_WF: &str = "nika: t\ntasks:\n  approve:\n    invoke:\n      tool: \"nika:prompt\"\n      args: { mode: \"input\", message: \"ship it?\" }\n";
        let wf = nika_schema::parse(
            WF,
            nika_schema::FileId::new(0),
            nika_schema::ParseMode::Strict,
        )
        .expect("parses");
        // JSON-if-parses: a confirm answer lands as a real boolean.
        let answers = parse_answers(&["ask=true".to_owned()], &wf).expect("valid");
        assert_eq!(answers["ask"], serde_json::json!(true));
        // Unknown task → refused with the declared set.
        let err = parse_answers(&["ghost=1".to_owned()], &wf).expect_err("unknown");
        assert!(err.contains("ghost") && err.contains("ask"), "{err}");
        // A non-prompt task → refused (the answer would do nothing).
        let err = parse_answers(&["build=1".to_owned()], &wf).expect_err("not a prompt");
        assert!(err.contains("not a `nika:prompt`"), "{err}");
        // P3 B5 · an agent task IS answerable (the harness gate binds it).
        let agent_wf = nika_schema::parse(
            AGENT_WF,
            nika_schema::FileId::new(0),
            nika_schema::ParseMode::Strict,
        )
        .expect("parses");
        let answers = parse_answers(&["fix=false".to_owned()], &agent_wf)
            .expect("an agent task takes the gate answer");
        assert_eq!(answers["fix"], serde_json::json!(false));
        // Its ask is a confirm: the same words answer it, and any other is refused by name.
        for (word, bound) in [("yes", true), ("Y", true), ("no", false), ("n", false)] {
            let answers = parse_answers(&[format!("fix={word}")], &agent_wf).expect("a yes or no");
            assert_eq!(answers["fix"], serde_json::json!(bound), "{word}");
        }
        let err = parse_answers(&["fix=sure".to_owned()], &agent_wf).expect_err("neither");
        assert!(err.contains("fix") && err.contains("yes or no"), "{err}");
        // Shape errors are loud.
        assert!(parse_answers(&["noequals".to_owned()], &wf).is_err());
        // Confirm (and the stdlib default) coerce yes/no; input keeps the
        // string so `--answer approve=yes` fills "shipping yes".
        let yes = parse_answers(&["ask=yes".to_owned()], &wf).expect("confirm yes");
        assert_eq!(yes["ask"], serde_json::json!(true));
        let no = parse_answers(&["ask=n".to_owned()], &wf).expect("confirm n");
        assert_eq!(no["ask"], serde_json::json!(false));
        let input_wf = nika_schema::parse(
            INPUT_WF,
            nika_schema::FileId::new(0),
            nika_schema::ParseMode::Strict,
        )
        .expect("parses");
        let typed = parse_answers(&["approve=yes".to_owned()], &input_wf).expect("input yes");
        assert_eq!(typed["approve"], serde_json::json!("yes"));
    }

    // ── F-P21 · the cross-version judgment (NEP-0014 law 4) ───────────

    /// A `workflow_started` boot manifest, with or without the
    /// `engine_version` field (a pre-A5 journal carries none).
    fn started(version: Option<&str>) -> Event {
        let mut e = Event::new(
            EventId::new(Uuid::nil()),
            Timestamp::from_unix_ms(0),
            EventKind::WorkflowStarted,
        );
        if let Some(v) = version {
            e = e.with_field(KeyValue::new(
                "engine_version",
                FieldValue::String(v.to_owned()),
            ));
        }
        e
    }

    #[test]
    fn the_version_judgment_discriminates_exact_mismatch_and_unrecorded() {
        // Exact — the trace's engine IS this one.
        let events = vec![started(Some("0.106.0"))];
        assert_eq!(judge_version(&events, "0.106.0"), ResumeVersion::Exact);
        assert_eq!(trace_engine_version(&events).as_deref(), Some("0.106.0"));
        // Mismatch — both versions named.
        assert_eq!(
            judge_version(&events, "0.107.0"),
            ResumeVersion::Mismatch {
                recorded: "0.106.0".to_owned(),
                current: "0.107.0".to_owned(),
            }
        );
        // Unrecorded — a pre-versioning journal (no field · no started).
        assert_eq!(
            judge_version(&[started(None)], "0.107.0"),
            ResumeVersion::Unrecorded {
                current: "0.107.0".to_owned(),
            }
        );
        assert_eq!(
            judge_version(&[], "0.107.0"),
            ResumeVersion::Unrecorded {
                current: "0.107.0".to_owned(),
            }
        );
    }

    #[test]
    fn an_exact_resume_proceeds_without_a_claim() {
        let verdict = judge_resume(&ResumeVersion::Exact, None);
        assert_eq!(verdict, CompatVerdict::Proceed { compat_with: None });
        // A compat token on an EXACT match is harmless (nothing crossed).
        let verdict = judge_resume(&ResumeVersion::Exact, Some("0.106.0"));
        assert_eq!(verdict, CompatVerdict::Proceed { compat_with: None });
    }

    #[test]
    fn a_mismatch_refuses_naming_both_versions_and_the_teaching() {
        let judgment = ResumeVersion::Mismatch {
            recorded: "0.105.0".to_owned(),
            current: "0.106.1".to_owned(),
        };
        let CompatVerdict::Refuse(message) = judge_resume(&judgment, None) else {
            panic!("no compat = a refusal");
        };
        assert!(message.contains("0.105.0"), "{message}");
        assert!(message.contains("0.106.1"), "{message}");
        assert!(
            message.contains("--resume-compat 0.105.0"),
            "the teaching names the exact token: {message}"
        );
    }

    // ── Issue 772 · the model carry judgment ──────────────────────────

    /// A boot manifest with or without the `model_override` field.
    fn started_with_model(model: Option<&str>) -> Event {
        let mut e = started(Some("0.107.2"));
        if let Some(m) = model {
            e = e.with_field(KeyValue::new(
                "model_override",
                FieldValue::String(m.to_owned()),
            ));
        }
        e
    }

    fn started_in_project(root: Option<&str>) -> Event {
        let mut e = started(Some("0.117.1"));
        if let Some(r) = root {
            e = e.with_field(KeyValue::new(
                "project_root_fingerprint",
                FieldValue::String(r.to_owned()),
            ));
        }
        e
    }

    /// A trace names the project that wrote it; another project refuses to
    /// resume it; an older trace with no project is no claim (#1367).
    #[test]
    fn a_trace_is_bound_to_the_project_that_wrote_it() {
        let here = vec![started_in_project(Some("aaaa"))];
        assert_eq!(judge_project(&here, Some("aaaa")), ProjectVerdict::Proceed);
        assert!(matches!(
            judge_project(&here, Some("bbbb")),
            ProjectVerdict::Refuse(ref t) if t.contains("another project") && t.contains("not a bearer artifact")
        ));
        assert!(
            matches!(judge_project(&here, None), ProjectVerdict::Refuse(_)),
            "no current fingerprint cannot match a bound trace"
        );
        assert_eq!(
            judge_project(&[started_in_project(None)], Some("aaaa")),
            ProjectVerdict::Unbound
        );
        assert_eq!(trace_project_root(&here).as_deref(), Some("aaaa"));
    }

    #[test]
    fn the_model_reader_finds_the_override_and_absence_is_no_claim() {
        let events = vec![started_with_model(Some("mock/override"))];
        assert_eq!(
            trace_model_override(&events).as_deref(),
            Some("mock/override")
        );
        // No field (an override-less run · an older journal) — no claim.
        assert_eq!(trace_model_override(&[started_with_model(None)]), None);
        assert_eq!(trace_model_override(&[]), None);
    }

    #[test]
    fn the_model_judgment_proceeds_on_match_and_notices_a_change() {
        // No recorded override — nothing to carry, whatever argv says.
        assert_eq!(
            judge_model(None, None),
            ModelVerdict::Proceed { changed: None }
        );
        assert_eq!(
            judge_model(None, Some("mock/override")),
            ModelVerdict::Proceed { changed: None }
        );
        // The same seat — proceeds without a claim.
        assert_eq!(
            judge_model(Some("mock/override"), Some("mock/override")),
            ModelVerdict::Proceed { changed: None }
        );
        // An explicit different seat — proceeds, the change named.
        assert_eq!(
            judge_model(Some("mock/override"), Some("mock/other")),
            ModelVerdict::Proceed {
                changed: Some(("mock/override".to_owned(), "mock/other".to_owned())),
            }
        );
    }

    #[test]
    fn a_flagless_resume_of_an_override_run_refuses_with_the_teaching() {
        let ModelVerdict::Refuse(message) = judge_model(Some("mock/override"), None) else {
            panic!("a flag-less resume of an override run refuses");
        };
        assert!(message.contains("mock/override"), "{message}");
        assert!(
            message.contains("--model mock/override"),
            "the teaching names the exact flag: {message}"
        );
    }

    #[test]
    fn a_declared_compat_proceeds_attested_but_a_wrong_token_refuses() {
        let judgment = ResumeVersion::Mismatch {
            recorded: "0.105.0".to_owned(),
            current: "0.106.1".to_owned(),
        };
        // The exact recorded string discharges — attested for the journal.
        assert_eq!(
            judge_resume(&judgment, Some("0.105.0")),
            CompatVerdict::Proceed {
                compat_with: Some("0.105.0".to_owned()),
            }
        );
        // A wrong token is its own named refusal (never a blanket force).
        let CompatVerdict::Refuse(message) = judge_resume(&judgment, Some("0.104.0")) else {
            panic!("a wrong token refuses");
        };
        assert!(
            message.contains("0.104.0") && message.contains("0.105.0"),
            "{message}"
        );
    }

    #[test]
    fn an_unrecorded_trace_rides_the_unrecorded_token_only() {
        let judgment = ResumeVersion::Unrecorded {
            current: "0.106.1".to_owned(),
        };
        // No compat → refusal teaching the `unrecorded` token.
        let CompatVerdict::Refuse(message) = judge_resume(&judgment, None) else {
            panic!("no compat = a refusal");
        };
        assert!(message.contains("--resume-compat unrecorded"), "{message}");
        // The token discharges; a version string never covers the void.
        assert_eq!(
            judge_resume(&judgment, Some(UNRECORDED_VERSION)),
            CompatVerdict::Proceed {
                compat_with: Some(UNRECORDED_VERSION.to_owned()),
            }
        );
        let CompatVerdict::Refuse(message) = judge_resume(&judgment, Some("0.95.0")) else {
            panic!("a version token never covers a versionless trace");
        };
        assert!(message.contains("records none"), "{message}");
    }

    #[test]
    fn a_settled_prompt_refuses_a_fresh_answer() {
        let mut plan = ResumePlan::new();
        plan.insert(
            "human".to_owned(),
            PriorSuccess::new("d".repeat(64), "i".repeat(64), serde_json::json!(false)),
        );
        let mut answers = BTreeMap::new();
        answers.insert("human".to_owned(), serde_json::json!(true));
        let err = refuse_reopened_settled_gates(&plan, &answers).expect_err("settled re-open");
        assert!(err.contains("human"), "{err}");
        assert!(err.contains("stays decided"), "{err}");
        assert!(err.contains("without `--answer human`"), "{err}");
        assert!(!err.contains("new run"), "{err}");
    }

    /// A decision an engine up to 0.129.0 recorded says nothing of what it let run: the answer
    /// given again counts for nothing, and refuses nothing. A task that runs again is asked.
    #[test]
    fn an_answer_to_a_gate_an_earlier_engine_decided_is_left_out() {
        let decided = PriorSuccess::new("d".repeat(64), "i".repeat(64), serde_json::json!(true));
        let earlier = decided.with_approval_shown_hash(Some("s".repeat(64)));
        let plan = ResumePlan::from([
            ("earlier".to_owned(), earlier),
            ("again".to_owned(), PriorSuccess::run_again()),
        ]);
        let answers = ["earlier", "again"].map(|id| (id.to_owned(), serde_json::json!(true)));
        let unused = refuse_reopened_settled_gates(&plan, &BTreeMap::from(answers));
        assert_eq!(unused, Ok(vec!["earlier".to_owned()]));
    }

    #[test]
    fn a_paused_or_fresh_gate_still_accepts_an_answer() {
        let plan = ResumePlan::new();
        let mut answers = BTreeMap::new();
        answers.insert("human".to_owned(), serde_json::json!(true));
        refuse_reopened_settled_gates(&plan, &answers)
            .expect("an unanswered gate is the legitimate --answer path");
    }

    #[test]
    fn answering_a_different_task_than_the_settled_ones_is_fine() {
        let mut plan = ResumePlan::new();
        plan.insert(
            "check_a".to_owned(),
            PriorSuccess::new("d".repeat(64), "i".repeat(64), serde_json::json!("ok")),
        );
        let mut answers = BTreeMap::new();
        answers.insert("human".to_owned(), serde_json::json!(true));
        refuse_reopened_settled_gates(&plan, &answers)
            .expect("the human gate is not in the plan, so it has not settled");
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::panic)]
mod access_tests {
    use std::collections::BTreeMap;

    use nika_event::{Event, EventKind};
    use nika_types::id::EventId;
    use nika_types::resource::{KeyValue, Value as FieldValue};
    use nika_types::timestamp::Timestamp;

    use super::{AccessVerdict, LaneCarry, judge_access, pin_flag, trace_access_lanes};

    fn lanes(pairs: &[(&str, &str, &str)]) -> BTreeMap<String, LaneCarry> {
        pairs
            .iter()
            .map(|(m, a, f)| ((*m).to_owned(), ((*a).to_owned(), (*f).to_owned())))
            .collect()
    }

    /// A seat pins by its id, a provider path by its class; an older
    /// manifest without `chosen` still pins a seat by id and a provider
    /// by `api` (`mock` stays `mock`).
    #[test]
    fn the_flag_pins_a_seat_by_id_and_a_path_by_class() {
        assert_eq!(pin_flag("codex", Some("harness")), "codex");
        assert_eq!(pin_flag("codex", None), "codex");
        assert_eq!(pin_flag("openai", Some("api")), "api");
        assert_eq!(pin_flag("ollama", Some("local")), "local");
        assert_eq!(pin_flag("mock", Some("mock")), "mock");
        assert_eq!(pin_flag("mock", None), "mock");
        assert_eq!(pin_flag("openai", None), "api");
    }

    /// The boot manifest's `access_plan` JSON folds to `model → access`;
    /// a trace without the field carries no claim.
    #[test]
    fn the_recorded_lanes_come_from_the_boot_manifest() {
        let started = Event::new(
            EventId::nil(),
            Timestamp::from_unix_ms(0),
            EventKind::WorkflowStarted,
        )
        .with_field(KeyValue::new(
            "access_plan",
            FieldValue::string(
                r#"{"openai/gpt-5.2":{"access":"codex","billing":"unknown"},"mock/echo":{"access":"mock","billing":"local"}}"#,
            ),
        ));
        let recorded = trace_access_lanes(&[started]).expect("a claim");
        assert_eq!(
            recorded.get("openai/gpt-5.2"),
            Some(&("codex".to_owned(), "codex".to_owned()))
        );
        assert_eq!(
            recorded.get("mock/echo"),
            Some(&("mock".to_owned(), "mock".to_owned()))
        );
        let bare = Event::new(
            EventId::nil(),
            Timestamp::from_unix_ms(0),
            EventKind::WorkflowStarted,
        );
        assert!(trace_access_lanes(&[bare]).is_none(), "no field, no claim");
    }

    /// The four shapes: no claim · same lanes · a moved lane unpinned
    /// (refuse, both paths and both flags named) · a moved lane pinned
    /// (proceed with the change listed).
    #[test]
    fn a_moved_lane_refuses_unless_the_pin_names_it() {
        let live = lanes(&[
            ("openai/gpt-5.2", "openai", "api"),
            ("mock/echo", "mock", "mock"),
        ]);
        assert_eq!(
            judge_access(None, &live, None),
            AccessVerdict::Proceed {
                changed: Vec::new()
            }
        );
        let same = lanes(&[("openai/gpt-5.2", "openai", "api")]);
        assert_eq!(
            judge_access(Some(&same), &live, None),
            AccessVerdict::Proceed {
                changed: Vec::new()
            }
        );
        let seated = lanes(&[("openai/gpt-5.2", "codex", "codex")]);
        let AccessVerdict::Refuse(message) = judge_access(Some(&seated), &live, None) else {
            panic!("a silent switch refuses");
        };
        for term in [
            "on `codex`",
            "resolves `openai`",
            "--access codex",
            "--access api",
        ] {
            assert!(message.contains(term), "missing {term}: {message}");
        }
        assert_eq!(
            judge_access(Some(&seated), &live, Some("api")),
            AccessVerdict::Proceed {
                changed: vec![(
                    "openai/gpt-5.2".to_owned(),
                    "codex".to_owned(),
                    "openai".to_owned()
                )]
            }
        );
        // A model the live plan no longer carries is not a move.
        let gone = lanes(&[("mistral/mistral-small-latest", "mistral", "api")]);
        assert_eq!(
            judge_access(Some(&gone), &live, None),
            AccessVerdict::Proceed {
                changed: Vec::new()
            }
        );
    }

    /// Spec 10 (k): the decision a standing consent record took does not count when a run is
    /// resumed; a decision a person made, and a computed task's record, still carry over.
    #[test]
    fn strip_standing_decisions_withdraws_only_what_a_record_decided() {
        let decided = |task: &str, source: &str| {
            Event::new(
                EventId::new(uuid::Uuid::nil()),
                Timestamp::from_unix_ms(1),
                EventKind::ApprovalDecided,
            )
            .with_field(KeyValue::new("task", FieldValue::String(task.to_owned())))
            .with_field(KeyValue::new(
                "source",
                FieldValue::String(source.to_owned()),
            ))
        };
        let events = [
            decided("by_record", "standing"),
            decided("by_person", "cli"),
        ];
        let mut plan = super::ResumePlan::new();
        for id in ["step", "by_record", "by_person"] {
            plan.insert(
                id.to_owned(),
                super::PriorSuccess::new("d".repeat(64), "i".repeat(64), serde_json::json!(true)),
            );
        }
        let asked = super::strip_standing_decisions(&mut plan, &events);
        assert_eq!(asked, vec!["by_record".to_owned()]);
        assert!(!plan["step"].withdrawn && !plan["by_person"].withdrawn);
        assert!(plan["by_record"].withdrawn, "it lets nothing run");
        // Every plan a journal yields obeys it: the fold itself withdraws the decision.
        let completed = |task: &str| {
            Event::new(
                EventId::new(uuid::Uuid::nil()),
                Timestamp::from_unix_ms(0),
                EventKind::TaskCompleted,
            )
            .with_field(KeyValue::new("task", FieldValue::String(task.to_owned())))
            .with_field(KeyValue::new(
                nika_runtime::resume::fields::DEF_HASH,
                FieldValue::String("d".repeat(64)),
            ))
            .with_field(KeyValue::new(
                nika_runtime::resume::fields::INPUT_HASH,
                FieldValue::String("i".repeat(64)),
            ))
            .with_field(KeyValue::new(
                nika_runtime::resume::fields::OUTPUT,
                FieldValue::String("true".to_owned()),
            ))
        };
        let journal = [
            completed("step"),
            completed("by_record"),
            decided("by_record", "standing"),
        ];
        let fold = super::fold_plan(&journal);
        assert!(!fold.plan["step"].withdrawn && fold.plan["by_record"].withdrawn);
        assert_eq!(fold.standing_asked, vec!["by_record".to_owned()]);
    }

    /// Under `--resume-unverified` a recorded human decision does not count: it lets nothing
    /// run, and an answer given for its gate is taken. The computed tasks' records stay. A
    /// recovered gate holds no decision, and its record leaves the plan.
    #[test]
    fn strip_gate_records_withdraws_only_the_prompt_decisions() {
        let wf = nika_schema::parse(
            "nika: gated\npermits: { tools: [\"nika:jq\", \"nika:prompt\"] }\ntasks:\n  step:\n    invoke: { tool: \"nika:jq\", args: { input: 1, expression: \".\" } }\n  gate:\n    invoke: { tool: \"nika:prompt\", args: { message: \"ship?\", default: \"yes\" } }\n",
            nika_schema::FileId::new(0),
            nika_schema::ParseMode::Strict,
        )
        .expect("parses");
        let mut plan = super::ResumePlan::new();
        for id in ["step", "gate"] {
            plan.insert(
                id.to_owned(),
                super::PriorSuccess::new("d".repeat(64), "i".repeat(64), serde_json::json!(true)),
            );
        }
        let asked = super::strip_gate_records(&mut plan, &wf);
        assert_eq!(asked, vec!["gate".to_owned()]);
        assert!(!plan["step"].withdrawn, "a computed record stays");
        assert!(plan["gate"].withdrawn, "the decision does not count");
        let answer = |task: &str| super::BTreeMap::from([(task.to_owned(), true.into())]);
        assert!(super::refuse_reopened_settled_gates(&plan, &answer("gate")).is_ok());
        assert!(super::refuse_reopened_settled_gates(&plan, &answer("step")).is_err());
        assert!(
            super::strip_gate_records(&mut plan, &wf).is_empty(),
            "idempotent"
        );
        let error = nika_runtime::TaskErrorRecord::new("NIKA-X", "no answer", false);
        let mark = nika_runtime::resume::PriorRecovery::new(error, 1);
        let recovered = plan["step"].clone().with_recovery(Some(mark));
        plan.insert("gate".to_owned(), recovered);
        assert_eq!(super::strip_gate_records(&mut plan, &wf), ["gate"]);
        assert!(!plan.contains_key("gate"));
    }
}
