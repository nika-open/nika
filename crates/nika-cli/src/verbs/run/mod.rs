// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! `nika run <file>` — execute a CHECKED workflow through the real L3
//! runtime (spec §3 · exit 0 ok · 1 workflow failed · 2 file findings).
//!
//! The gauntlet + the lanes: this module is the L4 ORCHESTRATION half —
//! audit-before-run, the gates, the exit codes, the live fold. The
//! production composition (real fs · http · clock · subprocess ·
//! provider registry with env-resolved keys) descended to
//! [`nika_runtime::compose`] 2026-07-22 (compute descends, render
//! stays); the journal's write half lives in [`nika_dap::journal`].
//!
//! ```text
//! parse (Strict) → check → dirty? → render findings · exit 2
//!                        → clean  → runtime.run(prod seams) →
//!                  outcome.ok → exit 0 | exit 1 (the failure card)
//! ```

// Unlike the static verbs (which return a `VerbOutput` for `main` to
// emit), `run` STREAMS live output DURING execution — the render IS the
// run, it cannot be deferred. So this one library module prints directly,
// the same sanctioned exemption `main.rs` carries for the terminal bin.
#![allow(clippy::disallowed_macros, clippy::print_stdout, clippy::print_stderr)]

mod ask;
mod child_runner;
pub(crate) mod inputs;
mod pictures;
mod sink;
mod standing_door;
pub(crate) mod standing_env;

pub use nika_dap::recover::{RecoveredTrace, recover_events};
pub use sink::{FoldSink, RenderMode};

mod example;
pub(crate) use example::declared_hosts;
pub use example::example;
use sink::{ExecutionSink, TraceNote, TraceSurface, surface_trace};

mod budget;
mod card_notes;
pub(crate) mod ceiling;
mod dry_run;
mod epilogue;
mod execution_adapter;
#[cfg(test)]
mod extinction_tests;
mod provenance;
mod unknown_cost;
pub(crate) use provenance::run_verdict;
pub use provenance::{run_with_inputs_json, run_with_repair_target};
mod heartbeat;
mod literal_inputs;
#[cfg(test)]
mod resume_facts;
#[cfg(test)]
mod resume_recovered;
mod resume_setup;
mod teardown;
mod thread;
mod trace_home;
// ADR-111 · the outbound pause delivery lives in the host member
// (ADR-110 precedent — compute descends, render stays).
use nika_cli_host::notify;
use nika_cli_host::run_settlement::RunState;
use nika_cli_host::run_settlement::{first_failure, plan_waves, sensitive_journey};
pub(crate) use nika_event::source_id::{lf_normal_form, sha256_hex};
use resume_setup::{ResumeSetup, resume_setup};
use teardown::attended_facts;

use nika_dap::journal::{JsonSink, Tee, TraceFileSink};
use nika_dap::resume::ResumeRequest;
use nika_runtime::compose::{capabilities_of, simulated_runtime};
use nika_runtime::scope_to_task;
use nika_service_execution::AuthorizedRuntime;

/// The workflow's semantic hash for the run seal (the proof layer's
/// Merkle commitment over the task leaves — `None` when any task is
/// unprojectable, and an unhashable workflow stays on the unsigned floor).
fn seal_hash(wf: &nika_schema::raw::RawWorkflow) -> Option<String> {
    nika_runtime::proof::ir::merkle_by_task(wf).map(|p| p.workflow.as_hex().to_owned())
}

use std::collections::BTreeMap;
use std::io::Write as _;

use serde_json::Value;

use nika_check::CheckReport;
use nika_runtime::{EventSink, RunOutcome, Runtime, RuntimeError, Stamper};
use nika_schema::raw::RawWorkflow;

use crate::Theme;
use crate::verbs::exit;
pub(crate) use execution_adapter::run_arm_context;
use execution_adapter::{AdmittedWorld, run_admitted};

/// Opportunistic bounded trace collection. Dry-run and explicit opt-out are
/// effect-free; maintenance failure never blocks workflow execution. The
/// trace a resume names is never collected at that run's start. What it
/// did rides the `run_settled` envelope (#2285); the stderr line is said
/// when it removed anything.
fn run_start_gc(
    traces: &std::path::Path,
    (no_gc, dry_run): (bool, bool),
    resumed: Option<&std::path::Path>,
) -> nika_cli_host::retention::RunStartGc {
    let gc = nika_cli_host::retention::collect_at_run_start(traces, (no_gc, dry_run), resumed);
    if let Some(line) = gc.line() {
        eprintln!("{line}");
    }
    gc
}

pub(crate) struct RunVerdict {
    pub(crate) code: u8,
    failure: Option<nika_runtime::TaskErrorRecord>,
    paused: Option<PausedLeg>,
    pub(crate) trace: Option<std::path::PathBuf>,
    /// The runtime drove this run to its terminal frame. Only the lanes that drove it set it:
    /// an exit 0 without it is a run that never ran (#2450).
    settled: bool,
}

struct PausedLeg {
    pause: nika_runtime::WorkflowPause,
    trace: std::path::PathBuf,
}

impl RunVerdict {
    /// A verdict that carries no task failure (pre-run refusals · lanes
    /// that never reached the runtime).
    fn bare(code: u8) -> Self {
        Self {
            code,
            failure: None,
            paused: None,
            trace: None,
            settled: false,
        }
    }

    /// Exit 0 says a run settled, and only that (#2450): a verdict that would exit 0 for a run
    /// the runtime never drove is refused with the environment code, and the refusal is said,
    /// once, on the lane the reader reads. A preview (`--dry-run`) runs nothing by contract and
    /// keeps its own exit.
    pub(super) fn settled_or_refused(self, preview: bool, machine: bool) -> Self {
        if self.code != exit::OK || self.settled || preview {
            return self;
        }
        epilogue::say_typed_refusal("run_unsettled", epilogue::UNSETTLED, machine);
        Self {
            code: exit::ENV,
            ..self
        }
    }

    fn renderer_failed(trace: Option<std::path::PathBuf>, kind: std::io::ErrorKind) -> Self {
        let code = if kind == std::io::ErrorKind::BrokenPipe {
            141
        } else {
            exit::ENV
        };
        Self {
            trace,
            ..Self::bare(code)
        }
    }
}

fn surfaced_trace(surface: TraceSurface) -> Result<TraceSurface, Box<RunVerdict>> {
    if let Some(error) = &surface.note_error {
        let kind = error.kind();
        let _ = writeln!(
            std::io::stderr().lock(),
            "nika run: trace note failed: {error}"
        );
        Err(Box::new(RunVerdict::renderer_failed(
            surface.path.clone(),
            kind,
        )))
    } else {
        Ok(surface)
    }
}

/// Execute one checked workflow through the production runtime and stream its
/// selected human or machine surface. Returns the spec exit code: success,
/// workflow failure, file findings, environment refusal, or pause.
// Fifteen independent parameters are the clap surface (the TraceArgs idiom).
#[allow(clippy::too_many_arguments, clippy::fn_params_excessive_bools)]
#[must_use]
pub fn run(
    file: &str,
    json: bool,
    output: Option<&str>,
    theme: Theme,
    mode: RenderMode,
    dry_run: bool,
    model_override: Option<&str>,
    access_pin: Option<&str>,
    vars: &[String],
    resume: Option<&ResumeRequest>,
    no_trace_file: bool,
    task_filter: Option<&str>,
    no_outputs: bool,
    max_cost_usd: Option<f64>,
    no_gc: bool,
    require_signature: bool,
) -> u8 {
    run_verdict(
        file,
        json,
        output,
        theme,
        mode,
        dry_run,
        model_override,
        access_pin,
        inputs::InputBindings::Operator(vars),
        resume,
        no_trace_file,
        task_filter,
        no_outputs,
        max_cost_usd,
        no_gc,
        require_signature,
        None,
    )
    .code
}

/// Resolve output/ceiling and run the opportunistic trace collection,
/// which keeps the trace `resume` names.
fn preflight(
    file: &str,
    output: Option<&str>,
    json: bool,
    max_cost_usd: Option<f64>,
    (no_gc, dry_run): (bool, bool),
    resume: Option<&ResumeRequest>,
) -> Result<(bool, Option<f64>, nika_cli_host::retention::RunStartGc), Box<RunVerdict>> {
    let output_json = match output_mode(output) {
        Ok(flag) => flag,
        Err(code) => return Err(Box::new(RunVerdict::bare(code))),
    };
    let max_cost_usd = ceiling::from_cwd(max_cost_usd).map_err(|e| {
        epilogue::emit_diagnostic(&e.to_string(), output_json || json);
        Box::new(RunVerdict::bare(exit::ENV))
    })?;
    let resumed = resume.and_then(|r| r.trace.as_deref());
    let gc = run_start_gc(&trace_home::of(file), (no_gc, dry_run), resumed);
    Ok((output_json, max_cost_usd, gc))
}

/// The access announce (D-2026-08-04-N1 · P2.6 + R-4), PROJECTED from
/// the frozen plan the run executes (One Door · wave 1 — the announce
/// can no longer disagree with the run, because it no longer resolves
/// anything): a pinned path is a behavior the operator chose — said on
/// the human surfaces before the first frame. And when more than one
/// access CAN serve a model, the CHOSEN path is announced with its
/// billing class (R-4 · the rich announce: the choice is a fact worth
/// hearing, never a silent pick). Machine lanes stay silent (the trace
/// carries the fields). Then the fallback children whose seat cannot run (#2424), each with the
/// seat's own sign-in; machine lanes read the same lines and actions on the prologue's
/// `access_children` field. A blocked child of the main path stopped the run before this.
fn announce_access(
    plan: &nika_providers::ExecutionAccessPlan,
    children: &nika_cli_host::oracle::ChildAccess,
    (json, output_json): (bool, bool),
    mode: RenderMode,
) {
    if json || output_json || mode == RenderMode::Quiet {
        return;
    }
    for warning in &children.warnings {
        eprintln!("access: {warning}");
    }
    if let Some(pin) = &plan.pin {
        eprintln!("access: pinned `{pin}` — unsatisfied refuses, never substitutes");
    }
    // #1445 · the rehearsal explains itself BEFORE the run, not on the
    // closing card: a mock lane echoes the prompt, and here are the two
    // doors to a real answer.
    if plan
        .admitted()
        .any(|(_, lane)| matches!(lane.plan.chosen, nika_types::access::AccessClass::Mock))
    {
        eprintln!(
            "rehearsal: mock/echo answers by echoing the prompt — not a real answer · \
             a real one: `--model <provider/model>` with its key, or `--access <seat>` \
             (nika doctor lists them)"
        );
    }
    // What a seat's own terms say of a free model a lane runs on, before the first prompt: the
    // run asks nothing, the seat was named, this states a fact (the check's JOURNEY words).
    for line in seat_terms_lines(plan) {
        eprintln!("{line}");
    }
    // R-4 · the rich announce: only when a real choice existed (>1
    // candidate row). Feature-off the rows carry providers only, so
    // this stays silent exactly as before (one candidate per provider).
    for (row, lane) in plan.admitted() {
        if lane.candidates < 2 {
            continue;
        }
        eprintln!(
            "access: {} → {} ({} · {} · {}){}",
            row.label(),
            lane.plan.access,
            lane.plan.chosen.as_str(),
            lane.plan.billing.as_str(),
            lane.plan.trust.as_str(),
            nika_cli_host::models_rung::chosen_over_with_rejections(
                lane.candidates,
                &lane.plan.outranked,
                &lane.plan.rejected
            )
        );
    }
}

/// One line per admitted lane a seat serves whose model a dated source of the seat's terms covers
/// ([`nika_types::access::SeatModelTerms`]): the sentence the check's JOURNEY rung prints.
pub(super) fn seat_terms_lines(plan: &nika_providers::ExecutionAccessPlan) -> Vec<String> {
    plan.admitted()
        .filter(|(_, lane)| lane.plan.chosen == nika_types::access::AccessClass::Harness)
        .filter_map(|(row, lane)| {
            let terms = nika_types::access::HarnessRuntime::lookup(&lane.plan.access)?
                .free_model_terms
                .filter(|terms| terms.covers(row.model))?;
            Some(terms.sentence(&lane.plan.access, row.model))
        })
        .collect()
}

/// The first leg + the terminal ask (ADR-099 · "interactively it asks").
/// A paused HUMAN run with a terminal present continues in-process:
/// ask on stderr · bind the answer · resume over the just-written
/// trace — the SAME plan-fold + F-P4 ticket path a manual `--resume
/// --answer` takes (one behavior, attested the same way). Ctrl-D or
/// three unparseable tries leaves the durable pause + its taught
/// resume line. Bounded by the task count: a workflow cannot hold
/// more gates than tasks. Machine lanes never ask.
#[allow(clippy::too_many_arguments, clippy::fn_params_excessive_bools)]
fn execute_and_ask(
    runtime: &AuthorizedRuntime,
    file: &str,
    (wf, report): (&RawWorkflow, &CheckReport),
    resumed: bool,
    binding: inputs::InputBindings<'_>,
    model_override: Option<&str>,
    access_pin: Option<&str>,
    max_cost_usd: Option<f64>,
    theme: Theme,
    mode: RenderMode,
    (json, output_json, no_trace_file, no_outputs, scoped): (bool, bool, bool, bool, bool),
    cancel: &nika_types::cancel::CancelCtx,
    (world, gc): (&AdmittedWorld, &nika_cli_host::retention::RunStartGc),
) -> RunVerdict {
    let rt = match executor(output_json) {
        Ok(rt) => rt,
        Err(code) => return RunVerdict::bare(code),
    };
    // The re-invocation carry (`--var`/`--model`) every taught resume
    // line re-supplies — a required-input workflow refuses a var-less
    // resume, so a taught line without them failed on paste.
    let carry = binding.resume_carry(model_override);
    let future = execute(
        runtime,
        (file, wf),
        report,
        json,
        output_json,
        theme,
        mode,
        resumed,
        first_sink(no_trace_file, world, cancel),
        (world.execution_id, &world.snapshot_digest),
        &world.write_origins,
        !no_outputs,
        model_override,
        &carry,
        scoped,
        (cancel, gc),
    );
    let mut verdict = thread::block_on_run(&rt, future, cancel);
    let mut legs = 0usize;
    let mut typed: Vec<String> = Vec::new();
    while verdict.code == exit::PAUSED && !json && !output_json && legs <= wf.tasks.len() {
        let Some(leg) = verdict.paused.take() else {
            break;
        };
        if !ask::tty_present() {
            break;
        }
        let strip = pictures::choice_strip(&leg.pause, &leg.trace, theme);
        let ask::Asked::Answer(value) = ask::ask_on_tty(&leg.pause, theme, strip.as_deref()) else {
            break;
        };
        // Spec 10, standing consent (a): an answer read here, after the question showed, on a
        // terminal no agent host marks, is the only one a standing consent may keep.
        let terminal =
            ask::tty_present() && nika_cli_host::agent_host::agent_host_marker().is_none();
        if terminal && leg.pause.mode == "confirm" && value == "true" {
            typed.push(leg.pause.task.clone());
        }
        legs += 1;
        // The continuation runs under what the paused leg's ceiling leaves, never the whole
        // ceiling again (live gauntlet r04 B8): its spend before the gate counts.
        let leg_ceiling = max_cost_usd.map(|ceiling| {
            (nika_trace::run_view::RunFacts::read(&leg.trace))
                .and_then(|facts| facts.ceiling_left())
                .unwrap_or(ceiling)
        });
        let request = ResumeRequest {
            trace: Some(leg.trace),
            from: None,
            answers: vec![format!("{}={value}", leg.pause.task)],
            compat: None,
            // The in-process continuation folds THIS run's own just-written
            // trace — the chain precondition applies unchanged (it holds
            // by construction: the pause frame closes the lifecycle).
            allow_unverified: false,
        };
        verdict = answered_leg(
            file,
            &request,
            binding,
            model_override,
            access_pin,
            leg_ceiling,
            theme,
            mode,
            (json, output_json, no_trace_file, !no_outputs, scoped),
            &rt,
            cancel,
            (world, terminal),
        );
    }
    if verdict.code == exit::OK && mode != RenderMode::Quiet && max_cost_usd.is_some() {
        standing_door::offer_to_keep(world.standing.as_ref(), verdict.trace.as_deref(), &typed);
    }
    verdict
}

/// One answered continuation of a paused run — re-validate the vars,
/// readmit the captured world with a fresh engine identity, fold the previous
/// leg's trace (plan + F-P4 ticket), recompose, re-drive.
/// Exactly what a manual `--resume <trace> --answer <task>=<value>`
/// invocation does, minus the process boundary: upstream work
/// cache-hits visibly, the gate binds the attested answer.
#[allow(clippy::too_many_arguments, clippy::fn_params_excessive_bools)]
fn answered_leg(
    file: &str,
    request: &ResumeRequest,
    binding: inputs::InputBindings<'_>,
    model_override: Option<&str>,
    access_pin: Option<&str>,
    max_cost_usd: Option<f64>,
    theme: Theme,
    mode: RenderMode,
    (json, output_json, no_trace_file, outputs, scoped): (bool, bool, bool, bool, bool),
    rt: &tokio::runtime::Runtime,
    cancel: &nika_types::cancel::CancelCtx,
    (previous_world, terminal): (&AdmittedWorld, bool),
) -> RunVerdict {
    let (session, mut world) = match previous_world.readmit_leg(model_override, output_json) {
        Ok(leg) => leg,
        Err(verdict) => return *verdict,
    };
    let wf = world.driver.workflow();
    let report = world.driver.report();
    let source = world.driver.root_source();
    if let Some(notice) = nika_display::model_scope::notice(
        report,
        model_override,
        !(json || output_json || mode == RenderMode::Quiet),
    ) {
        eprintln!("{notice}");
    }
    let inputs = match binding.validate(wf, output_json || json) {
        Ok(map) => map,
        Err(code) => return RunVerdict::bare(code),
    };
    // The new leg resolves access over the captured program with the same
    // pin and override, then judges it against the previous leg's recorded
    // lanes and validates that leg's approval ticket like any manual resume.
    let plan = (world.driver).resolve_access_plan(model_override, access_pin, &inputs.values);
    // Every leg takes its own world, fresh: a new walk, a new sidecar, a new witness.
    world.standing = world.standing_witness(file, !no_trace_file, wf, &inputs.values, &plan);
    // A refusal reaches BOTH machine faces: the `--output json` envelope
    // and the `--json` stream (the wave-7 gauntlet measured 0 bytes there).
    let setup = match resume_setup(
        Some(request),
        wf,
        source,
        resume_setup::Declared {
            model_override,
            access: (&plan, access_pin),
            inputs: &inputs.origins,
        },
        output_json || json,
    ) {
        Ok(setup) => setup,
        Err(code) => return RunVerdict::bare(code),
    };
    let runtime = match composed_runtime(
        model_override,
        &plan,
        inputs,
        setup,
        nika_runtime::RunFacts::default(),
        max_cost_usd,
        // A resumed leg never inherits unknown-cost authority: only a fresh observer.
        nika_cli_host::run_cost::leg_observer(wf, &plan, model_override),
        (no_trace_file, output_json),
        &world,
    ) {
        Ok(rt) => rt,
        Err(code) => return RunVerdict::bare(code),
    };
    // #1438 · the continuation listens like the first leg: the same
    // cancel, observed at the runtime's wave boundary.
    let runtime = runtime
        .with_cancel(cancel.clone())
        .with_terminal_answer(terminal);
    let carry = binding.resume_carry(model_override);
    // A continuation leg collects nothing at its start: its envelope says so.
    let fresh = nika_cli_host::retention::RunStartGc::none_in(&world.traces);
    let future = execute(
        &runtime,
        (file, wf),
        report,
        json,
        output_json,
        theme,
        mode,
        true,
        trace_sink(no_trace_file, &world),
        (world.execution_id, &world.snapshot_digest),
        &world.write_origins,
        outputs,
        model_override,
        &carry,
        scoped,
        (cancel, &fresh),
    );
    session
        .complete(thread::block_on_run(rt, future, cancel))
        .into_outcome()
}

/// Build the current-thread executor the run blocks on — an executor
/// that will not start is the environment class (printed + enveloped).
///
/// # Errors
///
/// The exit code to return unchanged.
fn executor(output_json: bool) -> Result<tokio::runtime::Runtime, u8> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| {
            let message = format!("cannot start the async executor: {e}");
            eprintln!("nika run: environment: {message}");
            epilogue::emit_error_envelope(&message, output_json);
            exit::ENV
        })
}

/// The `--require-signature` trust gate: verify against an enrolled key
/// before anything executes (exit 2 FILE · already printed + enveloped).
fn require_signature_gate(source: &crate::verbs::RunSource, output_json: bool) -> Result<(), u8> {
    use crate::seal::WorkflowSig;
    let (code, reason) = match crate::seal::check_workflow_bytes(
        std::path::Path::new(source.logical_path()),
        source.source().as_bytes(),
    ) {
        WorkflowSig::Valid(_) => return Ok(()),
        WorkflowSig::MissingSidecar => (
            "signature_missing",
            "missing sidecar — `nika sign <file>` mints one".to_owned(),
        ),
        WorkflowSig::NoEnrolledKey => (
            "signature_key_unknown",
            "unknown key — nothing enrolled on this machine".to_owned(),
        ),
        WorkflowSig::Invalid(why) => ("signature_invalid", why),
    };
    let message = format!("--require-signature: {reason}");
    epilogue::say_typed_refusal(code, &message, output_json);
    Err(exit::FILE)
}

/// House-voice a pre-run refusal (the empty-state audit · design §3):
/// the ENV class (an unreadable/missing file) gains the `nika run:`
/// prefix, ONE `fix:` line and a closing newline — a bare
/// `cannot read …(os error 2)` glued to the prompt taught nothing.
/// FILE findings pass through untouched (the check renderer's card is
/// already the teaching surface).
fn refusal_text(out: &crate::verbs::VerbOutput) -> String {
    if out.code != exit::ENV {
        return out.text.clone();
    }
    format!(
        "nika run: {}\n  fix: check the path — bare `nika try` names runnable demos\n",
        out.text.trim_end()
    )
}

/// Validate `--output` up front — `Ok(true)` selects the machine-result
/// mode (spec 01 §"What leaves a run": the resolved `outputs:` object as
/// ONE JSON object on stdout · diagnostics/progress on stderr) · `Ok(false)`
/// the live human render · `Err(exit)` an unknown format (already printed).
fn output_mode(output: Option<&str>) -> Result<bool, u8> {
    match output {
        None => Ok(false),
        Some("json") => Ok(true),
        Some(other) => {
            eprintln!("nika run: unknown --output format `{other}` (expected `json`)");
            Err(exit::ENV)
        }
    }
}

/// Compose the production runtime for one run — extracted so `run` stays
/// under the fn-length cap without losing the composition story.
///
/// The envelope default model · a task's own `model:` overrides it · an
/// exec-only workflow never resolves it (so "" is harmless until an
/// infer/agent task actually needs a model · resolve is loud then). A
/// `--model` override REPLACES the envelope default through this SAME
/// path — a bad id fails loud at resolve time exactly as a bad envelope
/// model does (no separate, lenient validation seam).
///
/// Both runtime capability boundaries (permits.fs + permits.net.http)
/// ride in one value (spec §permits · NIKA-SEC-004) — derived once so
/// neither axis can be wired while the other is forgotten. fs gates the
/// file builtins; net gates the fetch client per-hop (catching dynamic/
/// redirect hosts the static check cannot see). The static check is the
/// other half of each. The validated `--var` overrides merge OVER the
/// envelope defaults at run start (F4).
///
/// # Errors
///
/// The ENV-class composition failure prints + envelopes itself here;
/// the caller returns the exit code untouched.
// The knobs ARE the composition surface (var overrides · resume plan ·
// answers · pause flag · resolved skills) — the same clap-surface idiom
// as `run` itself.
#[allow(clippy::too_many_arguments)]
fn composed_runtime(
    model_override: Option<&str>,
    plan: &nika_providers::ExecutionAccessPlan,
    inputs: inputs::ValidatedInputs,
    setup: ResumeSetup,
    run_facts: nika_runtime::RunFacts,
    max_cost_usd: Option<f64>,
    cost_config: Option<nika_runtime::RuntimeConfig>,
    (_no_trace_file, output_json): (bool, bool),
    world: &AdmittedWorld,
) -> Result<AuthorizedRuntime, u8> {
    // `restore_from` was consumed when the durable step bound the setup.
    let ResumeSetup {
        plan: resume_plan,
        run_facts: recorded_facts,
        answers,
        paused,
        compat,
        unverified,
        resumed_from,
        restore_from: _,
        restored,
        standing,
    } = setup;
    // The files a resume put back are this run's again (F-P14): its ledger
    // adopts them, so a failure of this run quarantines them once more.
    for (path, written) in &restored {
        let file = put_back_file(path, written.as_deref());
        world.write_origins.adopt(path, file);
    }
    for (path, copy) in &standing {
        world.write_origins.copied(path, copy);
    }
    let inputs::ValidatedInputs {
        values: overrides,
        origins,
    } = inputs;
    let wf = world.driver.workflow();
    let envelope_model = wf.model.as_ref().map_or("", |m| m.value.as_str());
    let default_model = model_override.unwrap_or(envelope_model);
    // R-2 · the boot-manifest access stamps, PROJECTED from the frozen
    // plan (P3 B5 · One Door wave 1).
    let mut boot_access = crate::verbs::check::models_rung::boot_access_fields(plan);
    // #2424 · what the children's seats say rides the prologue, before the first task.
    boot_access.extend(world.children.boot_field());
    let config = run_config(world, cost_config);
    match world.driver.compose_with_config(default_model, config) {
        Ok(rt) => {
            let rt = rt
                .with_var_overrides(overrides)
                .with_run_facts(recorded_facts.unwrap_or(run_facts))
                // F-P13 · the input origins (NEP-0014 law 2), journaled on the boot manifest.
                .with_input_origins(origins)
                .with_max_cost_usd(max_cost_usd)
                .with_standing(world.held.as_ref().map(standing_door::Held::consent))
                // #1575 · the MCP plane: `mcp:<server>/<tool>` resolves against the project
                // registry + approved pins (run lane only) at the ONE root, each server reached
                // only while its approval is on record under the home the run holds under.
                .with_mcp_plane(nika_mcp::dispatch::run_plane(
                    execution_adapter::mcp_project_root(),
                    world.driver.guard_home().cloned(),
                ))
                // ADR-099 rider — ALWAYS armed: a blocked `nika:prompt`
                // pauses durably on EVERY lane; the old `json ||
                // output_json` proxy left a headless TEXT run dying at
                // its own gate.
                .with_prompt_pause(true)
                .with_prompt_answers(answers)
                // F-P4 · the folded resume authority (NEP-0013) — the
                // `--answer` validates against the shown ticket.
                .with_paused_approval(paused)
                // F-P21 · the declared cross-version compat (NEP-0014
                // law 4) — attested on the boot manifest.
                .with_resume_compat(compat)
                // ADR-099 trust amendment · the unverified-trust
                // posture, attested on the boot manifest.
                .with_resume_unverified(unverified)
                // #1462 · the trace this leg continues, attested beside it.
                .with_resumed_from(resumed_from)
                // #409 · the override joins the resume identity of every
                // model-less infer/agent task (the model they RUN on).
                .with_model_override(model_override.map(ToOwned::to_owned))
                // D-2026-08-04-N1 · the `--access` pin: unsatisfied refuses BEFORE the prologue.
                .with_access_pin(plan.pin.clone());
            // Attaching the plan stamps its own access fields over any before it, so the
            // manifest's, the children's among them (#2424), are stamped after it.
            let rt = with_frozen_plan(rt, plan, resume_plan, output_json)?;
            Ok(rt.with_boot_access_fields(boot_access))
        }
        Err(e) => Err(epilogue::env_refusal(
            &format!("environment: {e}"),
            output_json,
        )),
    }
}

/// `rt` executing the frozen `plan` (One Door · wave 1: the seat comes from
/// it, never from the pin's spelling, the admission belt judges it, every
/// lane routes by it), then continuing the leg `resume_plan` names, when a
/// `--resume` folded one.
///
/// # Errors
///
/// The ENV-class refusal of a plan whose seat cannot be built, printed and
/// enveloped here.
fn with_frozen_plan(
    rt: AuthorizedRuntime,
    plan: &nika_providers::ExecutionAccessPlan,
    resume_plan: Option<nika_runtime::resume::ResumePlan>,
    output_json: bool,
) -> Result<AuthorizedRuntime, u8> {
    let rt = (rt.with_access_plan(plan.clone()))
        .map_err(|e| epilogue::env_refusal(&format!("environment: {e}"), output_json))?;
    Ok(match resume_plan {
        Some(plan) => rt.with_resume_plan(plan),
        None => rt,
    })
}

/// The run's runtime config. F-P3 · the `run:` declaration rides the SAME
/// composition path (clock · jitter seed — the stamper half is picked at the
/// drive site); the driver already owns the exact workflow/report/skills
/// admitted with its bytes. The leg's write-origins ledger rides the host
/// config (the driver hands it through unchanged): the teardown tells a
/// person's file from one the run created. A cost review's config is kept.
fn run_config(
    world: &AdmittedWorld,
    cost_config: Option<nika_runtime::RuntimeConfig>,
) -> nika_runtime::RuntimeConfig {
    let wf = world.driver.workflow();
    let seed = nika_runtime::RunSeams::of(wf.run.as_ref().map(|r| &r.value)).jitter_seed;
    let config = cost_config
        .unwrap_or_else(|| nika_runtime::RuntimeConfig::new(None, seed))
        .with_write_origins(std::sync::Arc::clone(&world.write_origins));
    // Spec 10, standing consent (b): the reads held to the records the run may pass on.
    if let Some(held) = &world.held {
        return config.with_standing_world(held.world.clone());
    }
    // Or the world at admission and the witnessed reads.
    match &world.standing {
        Some(witness) => {
            let config = config.with_standing_admission(witness.admission.clone());
            match &witness.world {
                Some(reads) => config.with_standing_world(reads.clone()),
                None => config,
            }
        }
        None => config,
    }
}

/// Execute a CHECKED workflow with the MOCK provider and capture the typed
/// `outputs:` — the `nika test` seam (F7). Every envelope and task-local
/// model is replaced by the runtime's `mock/echo` default (offline · zero
/// key · deterministic + schema-conformant since F3) — and since P0-16
/// the composition is the SIMULATED plane ([`simulated_runtime`]): the
/// model swap never left the tool/exec seams real again — net, exec, and
/// write effects REFUSE with « effects disabled under `nika test` », so a
/// mock run produces zero external effects (a workflow that needs one
/// fails its golden run honestly, it never silently performs it). The fold
/// is a DIAGNOSTIC here — it goes to stderr (verdict card on failure
/// only), so the caller owns stdout for its own verdict/diff surface.
/// `skills` = the composer-resolved SKILL.md texts (#473 · the caller
/// gates their findings first, same as `run`).
#[cfg(test)]
pub(crate) fn capture_mock_outputs(
    wf: &RawWorkflow,
    report: &CheckReport,
    skills: BTreeMap<String, String>,
    theme: Theme,
) -> Result<(u8, BTreeMap<String, Value>), String> {
    capture_mock_outputs_with_answers(
        wf,
        report,
        skills,
        (BTreeMap::new(), nika_runtime::SampleBook::default()),
        inputs::ValidatedInputs {
            values: BTreeMap::new(),
            origins: BTreeMap::new(),
        },
        nika_runtime::RunFacts::default(),
        theme,
        &nika_runtime::connections::WithheldStores::default(),
    )
    .map(|run| (run.code, run.outputs))
}

/// What a golden run leaves (`nika test`): its exit code, its typed `outputs:`, and its model
/// steps by what answered them, a sample or the mock default, with the samples it did not
/// serve.
pub(crate) struct MockRun {
    /// The run's exit code.
    pub(crate) code: u8,
    /// The workflow's typed `outputs:`.
    pub(crate) outputs: BTreeMap<String, Value>,
    /// The run's model steps, read from its outcome.
    pub(crate) steps: nika_runtime::ModelSteps,
}

/// `capture_mock_outputs` with operator-bound prompt decisions for
/// `nika test --answer TASK=VALUE`, and the samples `nika test` admitted from the case file
/// beside the workflow: the one door that hands a run any. `nika run`, a serve job
/// and a child run never read a case file.
pub(crate) fn capture_mock_outputs_with_answers(
    wf: &RawWorkflow,
    _report: &CheckReport,
    skills: BTreeMap<String, String>,
    (answers, samples): (BTreeMap<String, Value>, nika_runtime::SampleBook),
    inputs: inputs::ValidatedInputs,
    facts: nika_runtime::RunFacts,
    theme: Theme,
    withheld: &nika_runtime::connections::WithheldStores,
) -> Result<MockRun, String> {
    let mock_wf = force_mock_models(wf);
    let mut mock_report = nika_check::check(&mock_wf);
    crate::verbs::stamp_judged_semantic(&mock_wf, &mut mock_report);
    // ADR-157 · the project's credential stores stay withheld from a golden run as from a run.
    let mut caps = capabilities_of(&mock_wf);
    caps.fs =
        (caps.fs.withholding(withheld.files(), withheld.environ())).keeping(withheld.projects());
    let runtime = simulated_runtime("mock/echo", caps, mock_wf.run.as_ref().map(|s| &s.value))
        .map_err(|e| e.to_string())?
        .with_withheld(withheld.clone());
    // #1400 — a case binds its inputs through the same door `run --var`
    // uses, so a golden test and a run read one value the same way.
    let runtime = runtime
        .with_skills(skills)
        .with_prompt_answers(answers)
        .with_samples(samples)
        .with_var_overrides(inputs.values)
        .with_input_origins(inputs.origins)
        .with_run_facts(facts);
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| format!("cannot start the async executor: {e}"))?;
    Ok(rt.block_on(async {
        // F-P3 · the declaration picks the stamper too (seeded/none →
        // deterministic stamps — the test goldens stop drifting).
        let mut stamper =
            nika_runtime::RunSeams::of(mock_wf.run.as_ref().map(|s| &s.value)).stamper();
        let mut sink = FoldSink::on_stderr(theme, RenderMode::Quiet);
        let (code, outcome) = drive_raw(
            &runtime,
            &mock_wf,
            &mock_report,
            stamper.as_mut(),
            &mut sink,
        )
        .await;
        // Success is silent (the caller prints the test verdict); a failed
        // mock run surfaces its compact verdict card so the operator sees
        // WHY before the caller's exit.
        if code != exit::OK {
            sink.print_final();
        }
        MockRun {
            code,
            outputs: outcome.outputs,
            steps: outcome.model_steps,
        }
    }))
}

/// Remove every authored model choice before a golden run. The simulated
/// runtime owns one model, `mock/echo`; a task-local provider pin must not
/// escape that plane merely because it has higher normal-run precedence.
fn force_mock_models(wf: &RawWorkflow) -> RawWorkflow {
    let mut mock = wf.clone();
    mock.model = None;
    for task in &mut mock.tasks {
        match &mut task.value.action {
            nika_schema::raw::RawAction::Infer(action) => action.model = None,
            nika_schema::raw::RawAction::Agent(action) => action.model = None,
            _ => {}
        }
    }
    mock
}

/// The `--task` scope + the clean gate, fused (both run before any
/// effect): the WHOLE-FILE report gates first — the `--task` help's
/// promise (« findings stay whole-file faithful »): a file must be sound
/// even to regenerate one block, so an out-of-cone finding refuses the
/// scoped run exactly like the unscoped one (#411 — the scoped re-check
/// used to REPLACE the full report before the gate looked, and findings
/// outside the ancestor cone vanished). Only then scope to the target's
/// ancestor cone (the sub-DAG re-checks so plan/waves/cost describe
/// exactly what runs), and gate the scoped report too (a cut that
/// orphans a reference must refuse, not run). Dirty either way renders
/// the SAME findings `nika check` does (locked rendering · exit 2 ·
/// stderr in machine mode).
#[allow(clippy::too_many_arguments)]
fn scoped_clean_gate(
    wf: RawWorkflow,
    report: CheckReport,
    task_filter: Option<&str>,
    source: &crate::verbs::RunSource,
    json: bool,
    theme: Theme,
    (output_json, model_override, access_pin): (bool, Option<&str>, Option<&str>),
    resumed: bool,
) -> Result<(RawWorkflow, CheckReport, BTreeMap<String, String>), u8> {
    let refuse = |wf, report, skills| {
        let out = crate::verbs::check::run_admitted_pair(
            source.source(),
            source.logical_path(),
            source.repair_target(),
            (wf, report, skills),
            access_pin,
            json,
            theme,
        );
        // A machine reader never gets a passing check object before the refusal: only the
        // refusal's own envelope, when the rendered check disagrees with the gate.
        if out.code == exit::OK && (output_json || json) {
            return epilogue::refusal_code(out.code, true);
        }
        if json {
            epilogue::emit_check_refusal(&out.text);
        } else {
            epilogue::emit_diagnostic(&out.text, output_json);
        }
        epilogue::refusal_code(out.code, output_json || json)
    };
    // Judge the effective model with the same file context as check; an
    // override must neither erase an MCP/child refusal nor return Ok early.
    let (wf, report) =
        crate::verbs::check::overridden(wf, report, model_override, source.logical_path());
    // The MODELS rung as the check judges it: over the access rows and the plan the `--access`
    // pin freezes, so a seat's own model (`opencode/big-pickle`) resolves here as it does in
    // the report a refusal would print (#2371). A resumed run's finished tasks ask no model: what
    // a provider still serves is judged once the journal is read (`unfinished_models_refusal`).
    let models = if resumed {
        nika_cli_host::oracle::resumed_models_audit(&wf, &report, access_pin)
    } else {
        nika_cli_host::oracle::models_audit(&wf, &report, access_pin)
    };
    if !report.is_clean()
        || !models.findings.is_empty()
        || !nika_check::thinking_findings(&wf).is_empty()
        || !nika_check::capacity_findings(&wf).is_empty()
    {
        let skills = crate::verbs::resolve_workflow_skills(
            &wf,
            crate::verbs::workflow_base(source.logical_path()),
        );
        return Err(refuse(&wf, &report, &skills));
    }
    let (wf, report) = apply_task_scope(
        wf,
        report,
        task_filter,
        source.logical_path(),
        output_json || json,
    )?;
    // The scoped report and `skills:` gate (#473) share one resolution.
    let resolved = crate::verbs::resolve_workflow_skills(
        &wf,
        crate::verbs::workflow_base(source.logical_path()),
    );
    if !report.is_clean() || !resolved.findings.is_empty() {
        return Err(refuse(&wf, &report, &resolved));
    }
    Ok((wf, report, resolved.texts))
}

/// Apply the `--task` scope when requested (the regenerate-one-block
/// move). The FULL workflow gated clean already (whole-file spans ·
/// faithful findings — `scoped_clean_gate` refuses BEFORE this cut) —
/// the sub-DAG RE-CHECKS here so the plan/waves/cost describe
/// exactly what will run. Scoping happens before any effect; an unknown
/// id refuses on the diagnostic surface with the environment exit class.
fn apply_task_scope(
    wf: RawWorkflow,
    report: CheckReport,
    task_filter: Option<&str>,
    path: &str,
    output_json: bool,
) -> Result<(RawWorkflow, CheckReport), u8> {
    let Some(target) = task_filter else {
        return Ok((wf, report));
    };
    match scope_to_task(wf, target) {
        Ok(sub) => {
            // The same file context as `nika check` (the MCP registry and its reaches included).
            let mut sub_report = crate::verbs::check_workflow(&sub, path);
            // F-P2 · the scoped report is judged over the CONE — stamp
            // the cone's semantic hash so the trust gate binds it.
            crate::verbs::stamp_judged_semantic(&sub, &mut sub_report);
            Ok((sub, sub_report))
        }
        Err(msg) => {
            epilogue::emit_diagnostic(&msg, output_json);
            Err(exit::ENV)
        }
    }
}

/// Drive the runtime through the chosen sink · return the exit code.
///
/// Every lane tees the run journal (`trace` · a [`TraceFileSink`] ·
/// `.nika/traces/` · spec §3.3) BESIDE its primary surface: the primary's
/// bytes stay exact (the rider can only buffer its own fs error, surfaced
/// after the run · never the exit code). The caller composes the journal
/// (enabled or disabled) like every other seam.
// Trailing bools mirror the clap surface (independent flags ARE bools,
// not a state machine). The workflow rides as (path, parsed) — the
// epilogue hint teaches a command over the SAME file just run.
#[allow(clippy::too_many_arguments, clippy::fn_params_excessive_bools)]
async fn execute(
    runtime: &AuthorizedRuntime,
    (file, wf): (&str, &RawWorkflow),
    report: &CheckReport,
    json: bool,
    output_json: bool,
    theme: Theme,
    mode: RenderMode,
    resumed: bool,
    trace: TraceFileSink,
    identity: (nika_types::id::ExecutionId, &str),
    origins: &nika_runtime::WriteOrigins,
    outputs: bool,
    model_override: Option<&str>,
    carry: &str,
    scoped: bool,
    (cancel, gc): (
        &nika_types::cancel::CancelCtx,
        &nika_cli_host::retention::RunStartGc,
    ),
) -> RunVerdict {
    // F-P3 · the run: declaration picks the event-identity seam:
    // `entropy: none | seeded(N)` mints deterministic stamps (replayable
    // journals), ambient keeps the live `UUIDv7`+wall-clock stamper.
    let mut stamper = nika_runtime::RunSeams::of(wf.run.as_ref().map(|s| &s.value)).stamper();
    // #2453 · what a seat advised after a refusal or a failed turn must run.
    let ask = nika_cli_host::seat_advice::SeatAsk::new(wf, report, model_override);
    if output_json {
        execute_output_json_lane(
            runtime,
            (file, wf),
            report,
            stamper.as_mut(),
            theme,
            resumed,
            trace,
            (identity.0, origins),
            carry,
            (scoped, &ask),
        )
        .await
    } else if json {
        execute_json_lane(
            runtime,
            (file, wf),
            report,
            stamper.as_mut(),
            resumed,
            trace,
            (identity, origins),
            carry,
            (scoped, gc, &ask),
        )
        .await
    } else {
        execute_fold_lane(
            runtime,
            (wf, report, origins),
            stamper.as_mut(),
            file,
            theme,
            (mode, resumed, outputs),
            trace,
            identity.0,
            model_override,
            carry,
            (scoped, &ask),
            cancel,
        )
        .await
    }
}

/// The machine-result lane (`--output json` · spec 01 §export · 08
/// §composition) — extracted whole (the fold-lane precedent · the
/// fn-length wall): the fold is a DIAGNOSTIC → stderr (Plain
/// deliberately — a pipe, never the live redraw); stdout is ALWAYS one
/// self-sufficient JSON object (F6): the resolved `outputs:` on
/// success · the `{"error":{…}, "outputs":{…}}` envelope on failure (the
/// outputs it settled, when any · #2276) · the
/// `{"paused":{…}}` envelope on a human-gate pause (ADR-099 rider).
#[allow(clippy::too_many_arguments)] // the clap-surface idiom (execute's own)
async fn execute_output_json_lane(
    runtime: &AuthorizedRuntime,
    (file, wf): (&str, &RawWorkflow),
    report: &CheckReport,
    stamper: &mut dyn Stamper,
    theme: Theme,
    resumed: bool,
    trace: TraceFileSink,
    (execution, origins): (nika_types::id::ExecutionId, &nika_runtime::WriteOrigins),
    carry: &str,
    (scoped, ask): (bool, &nika_cli_host::seat_advice::SeatAsk<'_>),
) -> RunVerdict {
    let mut fold = FoldSink::on_stderr(theme, RenderMode::Plain);
    fold.set_plan(plan_waves(wf, report));
    fold.set_trace_recorded(!trace.is_disabled());
    fold.set_source_path(file);
    let tee = Tee::new(fold, trace);
    let mut events = ExecutionSink::new(tee, execution);
    let (code, outcome) = drive(runtime, stamper, &mut events, (scoped, ask)).await;
    let (mut sink, mut trace) = events.into_inner().into_parts();
    sink.set_trace_folder(trace.path().and_then(std::path::Path::parent));
    sink.print_final();
    // R4 — the auth-class tail rides stderr (stdout stays the clean
    // JSON object · the export contract).
    if code == exit::WORKFLOW {
        let mut err = std::io::stderr().lock();
        nika_cli_host::probe::print_seat_escape_with(
            epilogue::failure_witnesses(sink.view(), wf),
            "nika run: ",
            &mut err,
            || nika_cli_host::seat_advice::seat_advice(ask, seat_of(runtime)),
        );
    }
    // Pause delivery is journaled before the seal (ADR-111).
    deliver_pause((file, wf, carry), &outcome, stamper, &mut trace).await;
    // Quarantine failed outputs before the seal (F-P14).
    let teardown = attended_facts(wf, report, &outcome, trace.path(), origins);
    let trace_path = match surfaced_trace(surface_trace(
        trace,
        TraceNote::Stderr,
        None,
        seal_hash(wf).as_deref(),
        Some(&teardown),
        sensitive_journey(report),
    )) {
        Ok(surface) => surface.path,
        Err(verdict) => return *verdict,
    };
    if let (Some(p), Some(pause)) = (&trace_path, &outcome.paused) {
        eprintln!(
            "nika run: {}",
            epilogue::resume_hint_line(file, p, pause, carry)
        );
    }
    let gaps = epilogue::OutputGaps::of(wf, &outcome, scoped);
    gaps.say_unmade();
    gaps.say_unresolved();
    epilogue::print_resume_summary(&outcome, resumed, true);
    let verdict_line = if code == exit::PAUSED {
        outcome
            .paused
            .as_ref()
            .map(|p| epilogue::paused_envelope_line(p, carry))
    } else if let Some(error) = finished_effect_unserved(&outcome.settlement) {
        Some(epilogue::typed_envelope_line(&error.code, &error.message))
    } else if code != exit::OK {
        Some(epilogue::run_failure_envelope(
            sink.view(),
            &outcome.outputs,
        ))
    } else {
        None
    };
    if let Some(e) = sink.into_error() {
        let message = format!("render failed: {e}");
        eprintln!("nika run: {message}");
        println!("{}", epilogue::error_envelope_line(&message));
        return RunVerdict::renderer_failed(trace_path, e.kind());
    }
    match verdict_line {
        Some(line) => println!("{line}"),
        None => println!("{}", epilogue::outputs_json_line(&outcome.outputs)),
    }
    RunVerdict {
        code,
        failure: first_failure(&outcome),
        paused: None,
        trace: trace_path,
        settled: true,
    }
}

/// A paused run tells the person where it waits, from the trace it is
/// about to seal: delivery is journaled before the seal (ADR-111), the same
/// way on every lane.
async fn deliver_pause(
    (file, wf, carry): (&str, &RawWorkflow, &str),
    outcome: &RunOutcome,
    stamper: &mut dyn Stamper,
    trace: &mut TraceFileSink,
) {
    let (Some(p), Some(pause)) = (
        trace.path().map(std::path::Path::to_path_buf),
        outcome.paused.as_ref(),
    ) else {
        return;
    };
    let hint = epilogue::resume_hint_line(file, &p, pause, carry);
    let label = notify::workflow_label(wf);
    notify::deliver_paused(&label, pause, &p, &hint, stamper, trace).await;
}

/// NDJSON lane: stdout stays byte-exact; the trace note rides stderr.
#[allow(clippy::too_many_arguments)] // the clap-surface idiom (execute's own)
async fn execute_json_lane(
    runtime: &AuthorizedRuntime,
    (file, wf): (&str, &RawWorkflow),
    report: &CheckReport,
    stamper: &mut dyn Stamper,
    resumed: bool,
    trace: TraceFileSink,
    (identity, origins): (
        (nika_types::id::ExecutionId, &str),
        &nika_runtime::WriteOrigins,
    ),
    carry: &str,
    (scoped, gc, ask): (
        bool,
        &nika_cli_host::retention::RunStartGc,
        &nika_cli_host::seat_advice::SeatAsk<'_>,
    ),
) -> RunVerdict {
    let tee = Tee::new(JsonSink::new(std::io::stdout().lock()), trace);
    let mut events = ExecutionSink::new(tee, identity.0);
    let (code, outcome) = drive(runtime, stamper, &mut events, (scoped, ask)).await;
    let (tee, diagnostic) = events.into_publication_parts();
    let (mut sink, mut trace) = tee.into_parts();
    deliver_pause((file, wf, carry), &outcome, stamper, &mut trace).await;
    let mut teardown = attended_facts(wf, report, &outcome, trace.path(), origins);
    teardown.sdk_receipt = Some(nika_cli_host::run_settlement::local_receipt_binding(
        identity.0, identity.1,
    ));
    let surface = match surfaced_trace(surface_trace(
        trace,
        TraceNote::Stderr,
        None,
        seal_hash(wf).as_deref(),
        Some(&teardown),
        sensitive_journey(report),
    )) {
        Ok(surface) => surface,
        Err(verdict) => return *verdict,
    };
    let trace_path = surface.path.clone();
    if let (Some(p), Some(pause)) = (&trace_path, &outcome.paused) {
        eprintln!(
            "nika run: {}",
            epilogue::resume_hint_line(file, p, pause, carry)
        );
    }
    if let Some(e) = sink.error() {
        eprintln!("nika run: stream write failed: {e}");
        return RunVerdict::renderer_failed(trace_path, e.kind());
    }
    // ADR-129 · the freeze audit — the evidence the run left is SAID on
    // the settlement (`sealed` · `unsealed` · `lost` · `none`), never
    // implied by an absent receipt.
    let evidence = nika_cli_host::run_settlement::LocalEvidence::of(
        surface.path.as_deref(),
        surface.proof.as_ref(),
        surface.lost,
    );
    // #1403 · ADR-128 — the terminal envelope IS the runtime's settlement
    // (status · cause · tally · spend · the failure named): the last line
    // a CI reader parses is the whole verdict, never a refold.
    // Wave 2b · the verdict frame names the lanes that served (the ONE
    // lane-row shape) — CI asserts the path on the last line.
    let lanes = runtime
        .access_plan()
        .map(nika_service_execution::access::lane_rows);
    let Some(published) = diagnostic.project(&outcome.settlement) else {
        eprintln!("nika run: terminal diagnostic does not match the completed stream");
        return RunVerdict::renderer_failed(trace_path, std::io::ErrorKind::InvalidData);
    };
    if let Err(e) = nika_cli_host::run_settlement::write_local_run_settlement(
        &mut sink,
        &published,
        &outcome.outputs,
        identity.0,
        identity.1,
        evidence,
        lanes.as_deref(),
        (runtime.resumed_from()).map(|trace| (trace, runtime.workflow_changed())),
        gc,
    ) {
        eprintln!("nika run: settlement write failed: {e}");
        return RunVerdict::renderer_failed(trace_path, e.kind());
    }
    epilogue::OutputGaps::of(wf, &outcome, scoped).say_unresolved();
    epilogue::print_resume_summary(&outcome, resumed, true);
    RunVerdict {
        code,
        failure: first_failure(&outcome).map(|mut error| {
            if let Some(diagnostic) = &published.error {
                error.message.clone_from(&diagnostic.message);
            }
            error
        }),
        paused: None,
        trace: trace_path,
        settled: true,
    }
}

/// Human fold lane (`Live` · `Plain` · `Quiet`).
#[allow(clippy::too_many_arguments)]
async fn execute_fold_lane(
    runtime: &AuthorizedRuntime,
    (wf, report, origins): (&RawWorkflow, &CheckReport, &nika_runtime::WriteOrigins),
    stamper: &mut dyn Stamper,
    file: &str,
    theme: Theme,
    (mode, resumed, outputs): (RenderMode, bool, bool),
    trace: TraceFileSink,
    execution: nika_types::id::ExecutionId,
    model_override: Option<&str>,
    carry: &str,
    (scoped, ask): (bool, &nika_cli_host::seat_advice::SeatAsk<'_>),
    cancel: &nika_types::cancel::CancelCtx,
) -> RunVerdict {
    let plan = plan_waves(wf, report);
    let map = (mode == RenderMode::Live && theme.accents)
        .then(|| (super::graph::project(wf, report), report.waves.clone()));
    let trace_recorded = !trace.is_disabled();
    let prompts = heartbeat::prompt_tasks(wf);
    let (fold, spinner) = shared_fold(theme, mode, outputs, plan.clone(), map, cancel);
    if let Ok(mut f) = fold.lock() {
        f.set_trace_recorded(trace_recorded);
        f.set_source_path(file);
        f.set_resume_carry(carry);
        live_view_facts(&mut f, wf, prompts.clone());
    }
    // Plain's heartbeat keeps a piped local-model run from reading as a hang.
    let pulse = (mode == RenderMode::Plain).then(|| {
        let default_model =
            model_override.unwrap_or_else(|| wf.model.as_ref().map_or("", |m| m.value.as_str()));
        heartbeat::shared(plan, heartbeat::task_labels(wf, default_model), prompts)
    });
    let ticker = pulse.clone().map(heartbeat::spawn_ticker);
    let beat = heartbeat::HeartbeatSink::new(pulse);
    let tee = Tee::new(
        Tee::new(sink::FoldHandle(std::sync::Arc::clone(&fold)), beat),
        trace,
    );
    let mut events = ExecutionSink::new(tee, execution);
    let (code, outcome) = drive(runtime, stamper, &mut events, (scoped, ask)).await;
    // The run settled: stop riders before the epilogue.
    if let Some(ticker) = &ticker {
        ticker.abort();
    }
    if let Some(spinner) = &spinner {
        spinner.abort();
    }
    let (_inner, mut trace) = events.into_inner().into_parts();
    deliver_pause((file, wf, carry), &outcome, stamper, &mut trace).await;
    // Wave 2b · « wrote .nika/traces » only when a trace exists (a run
    // refused before its prologue writes none · the W1 gauntlet read
    // the line over an empty directory).
    let trace_recorded = trace_recorded && trace.path().is_some_and(std::path::Path::exists);
    let Ok(mut sink) = fold.lock() else {
        eprintln!("nika run: render state poisoned");
        return RunVerdict::bare(exit::ENV);
    };
    let kept = trace.path().filter(|_| trace_recorded);
    let shown = (wf, &outcome, origins, scoped);
    close_fold(&mut sink, shown, (theme, file), (mode, outputs), kept);
    fold_lane_verdict(
        &mut sink,
        (wf, report, origins),
        &outcome,
        trace,
        // #2164 · the card's pictures are read and drawn once the run is sealed.
        (mode, (mode == RenderMode::Live).then_some(theme)),
        (file, carry),
        (resumed, (ask, seat_of(runtime))),
        code,
    )
}

/// The fold lane's final frame, over the `trace` the run kept: the card with the run's outputs
/// (or their names only, under `--no-outputs`), then the explore line. A close whose card lists
/// no output says a missing one on stderr (#2557).
fn close_fold(
    sink: &mut FoldSink<std::io::Stdout>,
    (wf, outcome, origins, scoped): (&RawWorkflow, &RunOutcome, &nika_runtime::WriteOrigins, bool),
    (theme, file): (Theme, &str),
    (mode, outputs): (RenderMode, bool),
    trace: Option<&std::path::Path>,
) {
    let traces = trace.and_then(std::path::Path::parent);
    sink.set_trace_recorded(trace.is_some());
    sink.set_trace_folder(traces);
    let recorded = trace_home::Recorded::of(traces);
    let explore = epilogue::explore_hint_line(theme, file, trace);
    let gaps = epilogue::OutputGaps::of(wf, outcome, scoped);
    // The door names `nika trace outputs` only where that verb finds this run's trace.
    let here = recorded == trace_home::Recorded::Here;
    // A file that declares its outputs shows them, and `--task` shows its tasks' own results.
    let previews = if wf.outputs.is_empty() && !scoped {
        card_notes::end_of_print(sink.view(), recorded)
    } else {
        epilogue::output_previews(&outcome.outputs, &gaps, here)
    };
    let counted = card_notes::beside_the_counts(wf, outcome, sink.view());
    let stood = card_notes::written_over(sink.view(), origins);
    if mode == RenderMode::Live {
        let rehearsal = example::try_rehearsal_slug(file);
        let mut notes = counted;
        notes.extend(epilogue::fruit_notes(
            sink.view(),
            recorded,
            rehearsal,
            &stood,
        ));
        if outputs {
            notes.extend(previews);
        } else {
            notes.extend(epilogue::outputs_note(&outcome.outputs));
        }
        epilogue::print_flow_epilogue(sink.view(), theme, &notes, explore.as_deref());
    } else {
        if let Some(hint) = explore {
            sink.set_explore_hint(hint);
        }
        sink.set_count_notes(counted);
        sink.set_stood(stood);
        if outputs {
            sink.set_output_previews(previews);
        }
        sink.print_final();
    }
    if !(outputs && matches!(mode, RenderMode::Live | RenderMode::Plain)) {
        gaps.say_unresolved();
    }
}

/// The fold lane's last words (extracted · the fn-length wall): the
/// spec §3.3 `trace:` pointer, the paused teaching line, the resume
/// summary, the render-error gate — and the verdict, carrying the
/// pause up so the terminal ask can continue the run in-process.
#[allow(clippy::too_many_arguments)] // the lane's own teardown facts
fn fold_lane_verdict(
    sink: &mut FoldSink<std::io::Stdout>,
    (wf, report, origins): (&RawWorkflow, &CheckReport, &nika_runtime::WriteOrigins),
    outcome: &nika_runtime::RunOutcome,
    trace: TraceFileSink,
    (mode, draw): (RenderMode, Option<Theme>),
    (file, carry): (&str, &str),
    (resumed, (ask, seat)): (
        bool,
        (&nika_cli_host::seat_advice::SeatAsk<'_>, Option<&str>),
    ),
    code: u8,
) -> RunVerdict {
    // The spec §3.3 final-frame pointer (`trace: …`) — under the frame
    // on the storytelling surfaces.
    let failed_task = sink
        .view()
        .rows()
        .iter()
        .find(|r| r.state == crate::TaskState::Failed)
        .map(|r| r.id.clone());
    // R4 — an auth-class failure (a missing credential · a refused
    // admission) names the seat escape hatch beside its card, when this
    // machine has a signed-in seat.
    if code == exit::WORKFLOW {
        let mut out = std::io::stdout().lock();
        nika_cli_host::probe::print_seat_escape_with(
            epilogue::failure_witnesses(sink.view(), wf),
            "  ",
            &mut out,
            || nika_cli_host::seat_advice::seat_advice(ask, seat),
        );
    }
    // F-P14 · the failure lane's quarantine runs BEFORE the seal.
    let teardown = attended_facts(wf, report, outcome, trace.path(), origins);
    let trace_path = match surfaced_trace(surface_trace(
        trace,
        // The thread prints the trace note too (nika#1385): a `/run`
        // inside the conversation is a real run, and its journal line is
        // the accountability the human can act on. A journal-less turn
        // surfaces no path, so nothing is claimed.
        if matches!(mode, RenderMode::Quiet) {
            TraceNote::Silent
        } else {
            TraceNote::Stdout
        },
        failed_task.as_deref(),
        seal_hash(wf).as_deref(),
        Some(&teardown),
        sensitive_journey(report),
    )) {
        Ok(surface) => surface.path,
        Err(verdict) => return *verdict,
    };
    // #2164 · read and drawn after the seal: a terminal that stalls on megabytes of image text,
    // or a slow read, can no longer cost the run its seal, and a failed write never panics.
    let rehearsal = example::try_rehearsal_slug(file).is_some();
    if let Some(strip) = draw.and_then(|theme| {
        pictures::card_strip(sink.view(), theme, rehearsal, trace_path.as_deref())
    }) {
        pictures::write_strip(&mut std::io::stdout().lock(), &strip);
    }
    // A paused HUMAN run teaches its exact resume command too (the same
    // line the machine lanes print on stderr — a text-mode pause with no
    // next move taught was the first-run killer, 2026-07-31). Quiet keeps
    // the one teaching line: a pause without it is a dead end, not
    // compactness.
    if let (Some(p), Some(pause)) = (&trace_path, &outcome.paused) {
        println!("    {}", epilogue::resume_hint_line(file, p, pause, carry));
    }
    epilogue::print_resume_summary(outcome, resumed, false);
    if let Some(e) = sink.take_error() {
        eprintln!("nika run: render failed: {e}");
        return RunVerdict::renderer_failed(trace_path, e.kind());
    }
    // The fold lane hands the pause up: the terminal ask continues the
    // run in-process over this trace.
    let paused = match (&trace_path, &outcome.paused) {
        (Some(p), Some(pause)) => Some(PausedLeg {
            pause: pause.clone(),
            trace: p.clone(),
        }),
        _ => None,
    };
    RunVerdict {
        code,
        failure: first_failure(outcome),
        paused,
        trace: trace_path,
        settled: true,
    }
}

/// Build the shared fold + its spinner rider (extracted so the fold
/// lane stays under the fn-length ratchet). `Stdout` — not the guard:
/// the rider is a spawned task and the stdout guard is thread-bound;
/// per-write locking is fine because every REDRAW rides one DEC-2026
/// synchronized frame anyway. The shape tails ride the INTERACTIVE
/// surface only; the timer rider spawns for Live, with or without
/// motion: the live clock moves either way (#2010), the braille phase
/// only with motion (the fold re-checks both on every tick). Both the
/// rider and the fold hold the run's `cancel`: the operator's ask stops
/// the timer repaints, so the listener's notice stays on screen.
fn shared_fold(
    theme: Theme,
    mode: RenderMode,
    outputs: bool,
    plan: Vec<Vec<String>>,
    map: Option<(crate::verbs::graph::GraphDoc, Vec<Vec<usize>>)>,
    cancel: &nika_types::cancel::CancelCtx,
) -> (
    sink::SharedFold<std::io::Stdout>,
    Option<tokio::task::JoinHandle<()>>,
) {
    let mut fold = FoldSink::new(std::io::stdout(), theme, mode);
    fold.set_plan(plan);
    if let Some((doc, waves)) = map {
        fold.set_map(doc, waves);
    }
    if mode == RenderMode::Live && outputs {
        fold.show_outputs(true);
    }
    fold.set_cancel(cancel.clone());
    let fold = std::sync::Arc::new(std::sync::Mutex::new(fold));
    let spinner = (mode == RenderMode::Live)
        .then(|| sink::spawn_spinner(std::sync::Arc::clone(&fold), cancel.clone()));
    (fold, spinner)
}

/// What the live view's clock needs from the workflow and the terminal
/// (#2010), all display-only: the prompts it never draws running, whether
/// the run's stamps keep a time base of their own ([`stamps_own_time`]:
/// the clock then stays off), and the screen facts timer repaints obey
/// (`TERM` dumb, empty or unset · the window's columns and rows, read per
/// beat).
fn live_view_facts(
    fold: &mut FoldSink<std::io::Stdout>,
    wf: &RawWorkflow,
    prompts: std::collections::BTreeSet<String>,
) {
    fold.set_prompt_tasks(prompts);
    fold.set_live_clock(!stamps_own_time(wf));
    fold.set_screen(sink::Screen {
        dumb: sink::dumb_term(crate::verbs::session::term_name().as_deref()),
        size: nika_tui::terminal::window_size,
    });
}

/// Whether the run's stamps keep a time base of their own: `entropy: none`
/// or `seeded` in `run:` stamps 10 ms per event whatever the time (the
/// reading [`nika_runtime::RunSeams::stamper`] picks its stamper by), so
/// `Instant` time added to the first stamp would contradict them (#2010).
fn stamps_own_time(wf: &RawWorkflow) -> bool {
    wf.run
        .as_ref()
        .is_some_and(|run| run.value.entropy_or_default().is_deterministic())
}

/// Run the workflow through a sink + map the outcome to an exit code.
///
/// A `RuntimeError` out of `run` is never a panic: one the operator can fix
/// ([`operator_can_fix`]) prints its own text — any other class is a SYSTEM breach and says so.
async fn drive_raw<S, T, H, P, D, C>(
    runtime: &Runtime<S, T, H, P, D, C>,
    wf: &RawWorkflow,
    report: &CheckReport,
    stamper: &mut dyn Stamper,
    sink: &mut dyn EventSink,
) -> (u8, RunOutcome)
where
    S: nika_kernel::process::ShellRunDyn + Sync,
    T: nika_kernel::tool_executor::ToolExecuteDyn,
    H: nika_kernel::http::HttpPostDyn + Send + Sync + 'static,
    P: nika_kernel::ai::provider::ProviderInferDyn + nika_kernel::ai::provider::ProviderMeta,
    D: nika_kernel::ai::tool_defs::ToolDefinitionProviderDyn,
    C: nika_kernel::clock::ClockDyn + Sync,
{
    map_run_result(
        runtime.run(wf, report, stamper, sink).await,
        nika_cli_host::probe::seat_escape_tail,
    )
}

async fn drive(
    runtime: &AuthorizedRuntime,
    stamper: &mut dyn Stamper,
    sink: &mut dyn EventSink,
    (scoped, ask): (bool, &nika_cli_host::seat_advice::SeatAsk<'_>),
) -> (u8, RunOutcome) {
    let advice = || nika_cli_host::seat_advice::seat_advice(ask, seat_of(runtime));
    let (code, mut outcome) = map_run_result(runtime.run(stamper, sink).await, advice);
    if scoped {
        outcome.outputs = epilogue::scoped_outputs(&outcome);
    }
    (code, outcome)
}

/// Whether a runtime error is one the OPERATOR can fix, said with the error's
/// own teaching text and the ENVIRONMENT exit, never the contract-breach
/// envelope: the launch refusals (a missing input · the `--access` gate
/// D-2026-08-04-N1 · a project file above the run that does not read), and a
/// project or MCP state file that changed while a run
/// ran that a schedule breach ended (NIKA-1713; every terminal frame settles
/// the same code instead, with the same exit: [`guarded_file_changed`]), or a
/// project file still as a refused run held it (the same code, before any
/// event).
fn operator_can_fix(err: &RuntimeError) -> bool {
    matches!(
        err,
        RuntimeError::MissingRequiredInputs { .. }
            | RuntimeError::AccessNoPath { .. }
            | RuntimeError::AccessPinUnsatisfied { .. }
            | RuntimeError::AccessUnknownToken { .. }
            | RuntimeError::AccessUnavailable { .. }
            | RuntimeError::GuardedFileChanged { .. }
            | RuntimeError::ProjectFileUnread { .. }
    )
}

/// Whether a run's terminal frame refused it because a guarded project or MCP
/// state file changed during the run (NIKA-1713): the ENVIRONMENT exit, as
/// the same error out of `run` has, never the WORKFLOW one.
fn guarded_file_changed(settlement: &nika_event::settlement::RunSettlement) -> bool {
    use nika_error::codes::{NIKA_1713, lookup};
    settlement.cause == nika_event::settlement::RunCause::Refused
        && (settlement.error.as_ref()).is_some_and(|error| lookup(&error.code) == Some(NIKA_1713))
}

/// The error of a resumed run that stopped before a finished effect it cannot serve. The exit and
/// the `--output json` envelope are those of a resume refused for the same reason before any task.
fn finished_effect_unserved(
    settlement: &nika_event::settlement::RunSettlement,
) -> Option<&nika_event::settlement::SettlementError> {
    let code = nika_dap::continuation::RefusedWhy::EffectNotServed.code();
    let refused = settlement.cause == nika_event::settlement::RunCause::Refused;
    (settlement.error.as_ref()).filter(|error| refused && error.code == code)
}

/// The runtime's verdict mapped to the exit code and the outcome — a launch
/// refusal settles the outcome as `failed` · `refused` with its cause, so
/// `run_settled` names its `error` on EVERY failed frame (wave 2b ·
/// ADR-128).
/// The seat this run was refused on or ran on (the first seat its tasks name, else the
/// operator's pin): the one seat the advice after its refusal or its failed turn never names
/// (#2453). A run whose tasks take several seats names the first, in file order.
fn seat_of(runtime: &AuthorizedRuntime) -> Option<&str> {
    let plan = runtime.access_plan()?;
    (plan.seats().into_iter().next()).or(plan.pin.as_deref())
}

/// `advice` is asked for the line that follows a refused access path, once the refusal earns it.
fn map_run_result(
    result: Result<RunOutcome, RuntimeError>,
    advice: impl FnOnce() -> Option<String>,
) -> (u8, RunOutcome) {
    match result {
        Ok(outcome) => {
            // Paused wins the mapping (ADR-099 rider): non-zero on purpose
            // (`&& next` must not proceed past an unanswered human gate),
            // never the WORKFLOW failure code (a pause is not a defect).
            // ADR-128 · the exit code is the settlement's state: a pause
            // (non-zero on purpose · `&& next` must not proceed past an
            // unanswered human gate · never the WORKFLOW code: not a
            // defect), the operator's cancellation (#1438 · a decision, the
            // terminal says so), the verdict.
            let code = match outcome.settlement.state {
                RunState::Paused => exit::PAUSED,
                RunState::Cancelled => exit::CANCELLED,
                RunState::Succeeded => exit::OK,
                // A guarded file changed during the run (NIKA-1713): one exit on both paths.
                RunState::Failed if guarded_file_changed(&outcome.settlement) => exit::ENV,
                RunState::Failed if finished_effect_unserved(&outcome.settlement).is_some() => {
                    exit::ENV
                }
                // `#[non_exhaustive]`: a state this binary does not know fails
                // closed as the WORKFLOW code.
                RunState::Failed | _ => exit::WORKFLOW,
            };
            (code, outcome)
        }
        Err(err) => {
            use nika_error::traits::NikaErrorCode as _;
            let settlement = nika_cli_host::run_settlement::refusal_settlement(&err);
            let mut stderr = std::io::stderr().lock();
            if operator_can_fix(&err) {
                let _ = writeln!(stderr, "nika run: {err}");
                // R4 — the 1800 witness names the missing credential's
                // custody; the L4 renderer (which knows seats, unlike
                // the provider layer) appends the seat escape hatch —
                // census-derived, so it prints only when TRUE. A refusal
                // of the file's own `run.access` declaration earns none:
                // no pin heals it.
                if matches!(err, RuntimeError::AccessNoPath { .. })
                    && !nika_cli_host::probe::declared_route_witness(&err.to_string())
                    && let Some(tail) = advice()
                {
                    let _ = writeln!(stderr, "nika run: {tail}");
                }
            } else if let RuntimeError::ReportMismatch { .. } | RuntimeError::BudgetFloor { .. } =
                err
            {
                // The FILE class (RUN_EXITS): the report does not describe THESE bytes (spec
                // §4 · F-P2 judged-vs-booted), or the cost floor refuses (NIKA-1709).
                let _ = writeln!(stderr, "nika run: {err}");
                return (
                    exit::FILE,
                    RunOutcome::new(false, BTreeMap::new(), BTreeMap::new())
                        .with_settlement(settlement),
                );
            } else {
                let _ = writeln!(
                    stderr,
                    "nika run: system: the checked workflow was rejected at run \
                     time ({} · {err}) — this is an engine contract breach, \
                     please report it",
                    err.nika_code()
                );
            }
            (
                exit::ENV,
                RunOutcome::new(false, BTreeMap::new(), BTreeMap::new())
                    .with_settlement(settlement),
            )
        }
    }
}

/// The first leg's journal, watched when the run is held to standing consent records.
fn first_sink(
    no_trace_file: bool,
    world: &AdmittedWorld,
    cancel: &nika_types::cancel::CancelCtx,
) -> TraceFileSink {
    let watch = (world.held.as_ref()).map(|held| held.journal_watch(cancel));
    trace_sink(no_trace_file, world).watched(watch)
}

/// The run journal (spec §3.3) — composed like the other seams;
/// `execute` receives the sink, never a flag. Its folder is the world's
/// ([`trace_home`]).
fn trace_sink(no_trace_file: bool, world: &AdmittedWorld) -> TraceFileSink {
    let sink = if no_trace_file {
        TraceFileSink::disabled()
    } else {
        TraceFileSink::new(&world.traces)
    };
    sink.for_execution(world.execution_id, world.trace_id)
}

/// Which file a resume put back at `path` (resolved from the project root,
/// the working directory), so that a failure of this run quarantines that
/// very file again: the quarantine moves nothing it cannot identify. `written`
/// is the sha256 of the bytes the earlier run left in it, when it is known.
fn put_back_file(path: &str, written: Option<&str>) -> Option<nika_runtime::CreatedFile> {
    use std::os::unix::fs::MetadataExt as _;
    let meta = std::fs::symlink_metadata(path)
        .ok()
        .filter(std::fs::Metadata::is_file)?;
    let identity = nika_kernel::fs::FileIdentity::new(meta.dev(), meta.ino(), meta.nlink());
    let file = nika_runtime::CreatedFile::new(identity, meta.len());
    Some(match written {
        Some(digest) => file.leaving(digest),
        None => file,
    })
}

#[cfg(test)]
mod tests;
