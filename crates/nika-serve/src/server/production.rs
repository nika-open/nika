// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Production composition for the resident authority.

use std::collections::BTreeMap;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use nika_dap::continuation::{Continuation, ResumeAsk, ResumeNotice, ResumeRefusal};
use nika_dap::journal::TraceFileSink;
use nika_error::prelude::{NikaCode, NikaErrorCode, codes};
use nika_service_execution::{
    ServiceExecutionDriver, ServiceExecutionOptions, ServiceExecutionResult, ServiceExecutionStatus,
};
use nika_types::cancel::CancelCtx;

use nika_providers::admission::StandingCostPolicy;

use super::{
    BoundServer, CostAuthority, CredentialRefuse, ExecutionBackend, ExecutionDisposition,
    ExecutionOutcome, ResidentAuthority, ResidentConfig, ServerConfig, ServerError, cost_policy,
};

/// Production adapter from admitted execution snapshots to the shared service driver.
#[non_exhaustive]
pub struct ResidentExecutionBackend {
    display_root: PathBuf,
    /// The seal the run journal receives at settlement: the machine's key
    /// custody in production, an in-memory key under test.
    seal: Arc<dyn JournalSeal>,
    /// The operator's standing cost policy, when this backend holds one.
    standing: Option<Arc<cost_policy::Seat>>,
    /// The resident's caps on provider calls in flight, shared by every job.
    provider_gate: Option<Arc<dyn nika_providers::ProviderCallGate>>,
    /// The plan every job runs under in tests (the machine's probes otherwise).
    #[cfg(test)]
    plan: Option<nika_service_execution::ExecutionAccessPlan>,
}

impl ResidentExecutionBackend {
    /// Bind resident output rendering to the held workflow root.
    #[must_use]
    pub fn new(display_root: impl Into<PathBuf>) -> Self {
        Self {
            display_root: display_root.into(),
            seal: Arc::new(CustodySeal),
            standing: None,
            provider_gate: None,
            #[cfg(test)]
            plan: None,
        }
    }

    /// Run every job under `plan` instead of the machine's probes: the tests'
    /// access seam, as the cost-review door has one; production never calls it.
    #[cfg(test)]
    pub(crate) fn with_access_plan(
        mut self,
        plan: nika_service_execution::ExecutionAccessPlan,
    ) -> Self {
        self.plan = Some(plan);
        self
    }

    /// Hold the operator's standing cost policy: a job with no reviewed
    /// authority whose one unknown-cost route a rule names is admitted under
    /// that rule, with no per-run cost review. Every other job is judged
    /// exactly as before.
    #[must_use]
    pub fn with_cost_policy(mut self, policy: StandingCostPolicy) -> Self {
        self.standing = Some(Arc::new(cost_policy::Seat::new(policy)));
        self
    }

    /// Run every job's provider calls under one shared gate: a call takes a
    /// slot on its provider before it is sent, whichever job sends it.
    pub(crate) fn with_provider_gate(
        mut self,
        gate: Option<Arc<dyn nika_providers::ProviderCallGate>>,
    ) -> Self {
        self.provider_gate = gate;
        self
    }

    /// Replace the seal's key custody — the tests prove the door's seal
    /// POINT with a key they hold; production never calls this.
    #[cfg(test)]
    pub(crate) fn with_journal_seal(mut self, seal: Arc<dyn JournalSeal>) -> Self {
        self.seal = seal;
        self
    }

    fn drive<'a>(
        &'a self,
        context: nika_execution::ExecutionContext<'a>,
        max_cost_usd: Option<f64>,
        access_pin: Option<&str>,
        pair: (BTreeMap<String, serde_json::Value>, Option<CancelCtx>),
        authority: Option<CostAuthority>,
    ) -> std::pin::Pin<Box<dyn Future<Output = ExecutionOutcome> + Send + 'a>> {
        let fresh = Continues::Fresh;
        self.drive_told(context, (max_cost_usd, access_pin), pair, authority, fresh)
    }

    /// [`Self::drive`] with what the run continues: a scheduled fire told the
    /// instant it serves (spec 04 §`run`), or an interrupted attempt resumed.
    fn drive_told<'a>(
        &'a self,
        context: nika_execution::ExecutionContext<'a>,
        (max_cost_usd, access_pin): (Option<f64>, Option<&str>),
        (inputs, cancel): (BTreeMap<String, serde_json::Value>, Option<CancelCtx>),
        authority: Option<CostAuthority>,
        continues: Continues,
    ) -> std::pin::Pin<Box<dyn Future<Output = ExecutionOutcome> + Send + 'a>> {
        let host = Host {
            display_root: self.display_root.clone(),
            seal: Arc::clone(&self.seal),
            standing: self.standing.clone(),
            provider_gate: self.provider_gate.clone(),
            #[cfg(test)]
            plan: self.plan.clone(),
        };
        let access_pin = access_pin.map(str::to_owned);
        Box::pin(async move {
            drive_resident_execution(
                host,
                context,
                (max_cost_usd, access_pin.as_deref()),
                (inputs, cancel, continues),
                authority,
            )
            .await
        })
    }
}

/// What one resident execution takes from the backend that drives it.
struct Host {
    display_root: PathBuf,
    seal: Arc<dyn JournalSeal>,
    standing: Option<Arc<cost_policy::Seat>>,
    provider_gate: Option<Arc<dyn nika_providers::ProviderCallGate>>,
    #[cfg(test)]
    plan: Option<nika_service_execution::ExecutionAccessPlan>,
}

/// What a run continues beside its own captured world.
enum Continues {
    /// Nothing: a job's first attempt, or one that restarts.
    Fresh,
    /// A scheduled fire, told the instant it serves (spec 04 §`run`).
    Slot(nika_runtime::RunFacts),
    /// The interrupted attempt it resumes, by execution and trace (ADR-156 §3).
    Attempt(String, String),
}

impl Continues {
    /// The slot a fire serves, and the attempt a resume continues.
    fn split(self) -> (Option<nika_runtime::RunFacts>, Option<(String, String)>) {
        match self {
            Self::Fresh => (None, None),
            Self::Slot(facts) => (Some(facts), None),
            Self::Attempt(execution, trace) => (None, Some((execution, trace))),
        }
    }
}

/// The run journal's seal at settlement — the custody seam as a trait, so
/// the door's seal point is provable without a run key on the machine.
pub(crate) trait JournalSeal: Send + Sync + 'static {
    /// Seal `trace` the way the CLI's `surface_trace` does
    /// (`nika_dap::journal::seal_journal_with`); `true` when the seal landed.
    fn seal(
        &self,
        trace: &mut TraceFileSink,
        workflow_hash: Option<&str>,
        teardown: Option<&nika_dap::seal::SealTeardown>,
    ) -> bool;
}

/// Production custody: the run-signing key this machine holds in files —
/// `NIKA_RUN_KEY_FILE` · `NIKA_RUN_PUB_FILE`, otherwise `~/.nika/keys`
/// (0600) — never the keychain: a resident cannot stop to ask for
/// a password, whatever its terminal or its signature. The same pair
/// honesty and the same 0600 rule as `nika run`.
struct CustodySeal;

impl JournalSeal for CustodySeal {
    fn seal(
        &self,
        trace: &mut TraceFileSink,
        workflow_hash: Option<&str>,
        teardown: Option<&nika_dap::seal::SealTeardown>,
    ) -> bool {
        nika_dap::journal::seal_journal_with_key(
            trace,
            workflow_hash,
            teardown,
            nika_dap::seal::load_served_signing_key,
        )
    }
}

impl ExecutionBackend for ResidentExecutionBackend {
    fn execute<'a>(
        &'a self,
        context: nika_execution::ExecutionContext<'a>,
    ) -> std::pin::Pin<Box<dyn Future<Output = ExecutionOutcome> + Send + 'a>> {
        self.drive(context, None, None, (BTreeMap::new(), None), None)
    }

    fn execute_with_cancel<'a>(
        &'a self,
        context: nika_execution::ExecutionContext<'a>,
        max_cost_usd: Option<f64>,
        cancel: CancelCtx,
    ) -> std::pin::Pin<Box<dyn Future<Output = ExecutionOutcome> + Send + 'a>> {
        self.drive(
            context,
            max_cost_usd,
            None,
            (BTreeMap::new(), Some(cancel)),
            None,
        )
    }

    fn execute_with_max_cost<'a>(
        &'a self,
        context: nika_execution::ExecutionContext<'a>,
        max_cost_usd: Option<f64>,
    ) -> std::pin::Pin<Box<dyn Future<Output = ExecutionOutcome> + Send + 'a>> {
        self.drive(context, max_cost_usd, None, (BTreeMap::new(), None), None)
    }

    fn execute_with_access<'a>(
        &'a self,
        context: nika_execution::ExecutionContext<'a>,
        max_cost_usd: Option<f64>,
        access_pin: Option<&str>,
        cancel: CancelCtx,
    ) -> std::pin::Pin<Box<dyn Future<Output = ExecutionOutcome> + Send + 'a>> {
        self.drive(
            context,
            max_cost_usd,
            access_pin,
            (BTreeMap::new(), Some(cancel)),
            None,
        )
    }

    fn execute_with_inputs<'a>(
        &'a self,
        context: nika_execution::ExecutionContext<'a>,
        max_cost_usd: Option<f64>,
        access_pin: Option<&str>,
        inputs: &BTreeMap<String, serde_json::Value>,
        cancel: CancelCtx,
    ) -> std::pin::Pin<Box<dyn Future<Output = ExecutionOutcome> + Send + 'a>> {
        self.drive(
            context,
            max_cost_usd,
            access_pin,
            (inputs.clone(), Some(cancel)),
            None,
        )
    }

    fn execute_reviewed<'a>(
        &'a self,
        context: nika_execution::ExecutionContext<'a>,
        inputs: &BTreeMap<String, serde_json::Value>,
        cancel: CancelCtx,
        authority: CostAuthority,
    ) -> std::pin::Pin<Box<dyn Future<Output = ExecutionOutcome> + Send + 'a>> {
        let pair = (inputs.clone(), Some(cancel));
        self.drive(context, None, None, pair, Some(authority))
    }
    fn execute_scheduled<'a>(
        &'a self,
        context: nika_execution::ExecutionContext<'a>,
        (max_cost_usd, access_pin): (Option<f64>, Option<&str>),
        inputs: &BTreeMap<String, serde_json::Value>,
        cancel: CancelCtx,
        facts: nika_runtime::RunFacts,
    ) -> std::pin::Pin<Box<dyn Future<Output = ExecutionOutcome> + Send + 'a>> {
        let pair = (inputs.clone(), Some(cancel));
        let slot = Continues::Slot(facts);
        self.drive_told(context, (max_cost_usd, access_pin), pair, None, slot)
    }

    fn project_root(&self) -> Option<PathBuf> {
        Some(self.display_root.clone())
    }

    /// The resident composes no MCP plane: no server of the project registry is started here.
    fn runs_mcp_tools(&self) -> bool {
        false
    }

    fn execute_resumed<'a>(
        &'a self,
        context: nika_execution::ExecutionContext<'a>,
        run: (Option<f64>, Option<&str>),
        inputs: &BTreeMap<String, serde_json::Value>,
        cancel: CancelCtx,
        (execution, trace): (&str, &str),
    ) -> std::pin::Pin<Box<dyn Future<Output = ExecutionOutcome> + Send + 'a>> {
        let pair = (inputs.clone(), Some(cancel));
        let resumes = Continues::Attempt(execution.to_owned(), trace.to_owned());
        self.drive_told(context, run, pair, None, resumes)
    }

    fn trace_journal_dir(&self) -> Option<PathBuf> {
        Some(self.display_root.join(nika_dap::store::TRACE_DIR))
    }

    fn standing_cost_policy(&self) -> Option<StandingCostPolicy> {
        self.standing.as_ref().map(|seat| seat.policy().clone())
    }
}

/// The driver's mirror lane onto the resident's journal: the resident keeps
/// the sink (to seal it · settle it · close it), the runtime writes through
/// a handle it drops with its future.
#[derive(Clone)]
struct JournalLane(Arc<Mutex<TraceFileSink>>);

impl nika_runtime::EventSink for JournalLane {
    fn emit(&mut self, event: nika_event::Event) {
        journal_guard(&self.0).emit(event);
    }
}

/// Lock the journal. A poisoned lock still holds a coherent sink (the sink
/// buffers its own error), so a panic elsewhere never loses the run's END.
fn journal_guard(journal: &Mutex<TraceFileSink>) -> MutexGuard<'_, TraceFileSink> {
    match journal.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

/// Dropping an execution future stops its blocking worker.
struct CancelOnDrop(Option<tokio::sync::oneshot::Sender<()>>);

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        if let Some(sender) = self.0.take() {
            let _ = sender.send(());
        }
    }
}

async fn drive_resident_execution(
    host: Host,
    context: nika_execution::ExecutionContext<'_>,
    (max_cost_usd, access_pin): (Option<f64>, Option<&str>),
    (inputs, operator_cancel, continues): (
        BTreeMap<String, serde_json::Value>,
        Option<CancelCtx>,
        Continues,
    ),
    authority: Option<CostAuthority>,
) -> ExecutionOutcome {
    let Host {
        display_root,
        seal,
        standing,
        provider_gate,
        #[cfg(test)]
            plan: forced,
    } = host;
    let (told, resumes) = continues.split();
    let mut continuation = None;
    // The journal a `nika run` would leave, under the project the resident
    // serves: the trace the receipt names exists on disk (#1381). The sink
    // stays with the resident — the driver mirrors into a lane on it — so
    // the run's END is the resident's to write: the seal at settlement, the
    // terminal record when the resident interrupts the run.
    let journal_dir = display_root.join(nika_dap::store::TRACE_DIR);
    let (execution_id, trace_id) = (context.execution_id(), context.trace_id());
    let snapshot_digest = context.snapshot().digest().to_owned();
    let journal = Arc::new(Mutex::new(
        TraceFileSink::new(journal_dir).for_execution(execution_id, trace_id),
    ));
    let mirror: nika_service_execution::MirrorFactory = {
        let lane = JournalLane(Arc::clone(&journal));
        Arc::new(move || Box::new(lane.clone()))
    };
    let Some(driver) = ServiceExecutionDriver::new(context, display_root.clone()) else {
        return ExecutionOutcome::failed(
            "admission_refused",
            "workflow world could not be composed",
        );
    };
    // One Door · wave 1b: the resident resolves the SAME frozen plan the
    // CLI door does. A job body `access` is `--access` (a pin is a pin);
    // absent, the unpinned plan. No silent substitution after admission.
    // A reviewed job (C6) runs the plan its review judged, with its account.
    let (plan, cost, standing) = if let Some(CostAuthority { plan, cost }) = authority {
        (plan, Some(cost), None)
    } else {
        #[cfg(test)]
        let plan = forced.unwrap_or_else(|| driver.resolve_access_plan(None, access_pin, &inputs));
        #[cfg(not(test))]
        let plan = driver.resolve_access_plan(None, access_pin, &inputs);
        if let Some(interrupted) = &resumes {
            match resumed_plan(&display_root, &driver, (&plan, access_pin), interrupted) {
                Ok(judged) => continuation = Some(judged),
                Err(why) => return ExecutionOutcome::failed("resume_refused", why),
            }
        }
        let ceiling = (max_cost_usd, told.is_some());
        let judged =
            judge_unreviewed(&display_root, &driver, &plan, &inputs, (&standing, ceiling)).await;
        match judged {
            Ok((cost, standing)) => (plan, cost, standing),
            Err(why) => return ExecutionOutcome::failed("admission_refused", why),
        }
    };
    // Only a fresh or standing unknown-cost choice replaces the run's spend
    // ceiling, as in `nika run`; an observer keeps it.
    let reviewed = cost
        .as_ref()
        .is_some_and(|c| !c.account.observes_declared_free_only());
    let max_cost_usd = max_cost_usd.filter(|_| !reviewed);
    let (cancel_tx, cancel_rx) = tokio::sync::oneshot::channel();
    let _cancel = CancelOnDrop(Some(cancel_tx));
    let (run_facts, resume) = carried(told, continuation);
    let job = ResidentJob {
        driver,
        cost,
        plan,
        mirror,
        journal,
        seal,
        snapshot_digest,
        display_root,
        operator_cancel,
        max_cost_usd,
        inputs,
        run_facts,
        resume,
        standing,
        provider_gate,
    };
    match tokio::task::spawn_blocking(move || run_admitted_resident_job(job, cancel_rx)).await {
        Ok(outcome) => outcome,
        Err(_) => ExecutionOutcome::failed("NIKA-COMP-001", "execution worker did not finish"),
    }
}

/// What a Run a standing rule admitted carries to its end: what its job's
/// record says of the admission, and the turn it holds among such Runs.
type StandingRun = (serde_json::Value, tokio::sync::OwnedMutexGuard<()>);

/// [`unreviewed_cost`] on a backend that may hold a standing cost policy,
/// under the job's per-run ceiling and origin (`scheduled`). One unknown-cost
/// Run holds the project's cost lease at a time, so a Run a standing rule
/// names first waits its turn behind the one before it, and keeps that turn
/// to its end when the rule admits it.
async fn judge_unreviewed(
    root: &Path,
    driver: &ServiceExecutionDriver,
    plan: &nika_service_execution::ExecutionAccessPlan,
    inputs: &BTreeMap<String, serde_json::Value>,
    (standing, (ceiling, scheduled)): (&Option<Arc<cost_policy::Seat>>, (Option<f64>, bool)),
) -> Result<
    (
        Option<nika_cli_host::run_cost::RunCost>,
        Option<StandingRun>,
    ),
    String,
> {
    let Some(seat) = standing else {
        return unreviewed_cost(root, driver, plan, inputs, None).map(|cost| (cost, None));
    };
    let job = cost_policy::StandingJob {
        policy: seat.policy(),
        ceiling,
        scheduled,
    };
    let turn = match job.rule(plan) {
        Some(_) => Some(seat.turn().await),
        None => None,
    };
    let cost = unreviewed_cost(root, driver, plan, inputs, Some(&job))?;
    let admission = cost.as_ref().and_then(|cost| job.admission(cost));
    Ok((cost, admission.zip(turn)))
}

/// A job with no reviewed authority (manual, snapshot or scheduled) goes
/// through the one host evaluator `nika run` uses: exact priced and local
/// routes keep their composition, declared-free or run-time routes bind the
/// per-Run observer, and an unknown-cost route refuses before the worker
/// starts, after the evaluator recorded what earlier Runs left. With a
/// standing cost policy (`standing`), a Run whose one unknown-cost route a
/// rule names is admitted under that rule instead, when the evaluator finds it
/// inside the rule: counted in the rule's window, then confirmed with no
/// fresh decision. Every other Run refuses as it would without the policy.
fn unreviewed_cost(
    root: &Path,
    driver: &ServiceExecutionDriver,
    plan: &nika_service_execution::ExecutionAccessPlan,
    inputs: &BTreeMap<String, serde_json::Value>,
    standing: Option<&cost_policy::StandingJob<'_>>,
) -> Result<Option<nika_cli_host::run_cost::RunCost>, String> {
    use nika_cli_host::run_cost::{RunCostPlan, prepare};
    use nika_providers::admission::{CapEvidence, CostHostEvidence};
    let named = standing.and_then(|job| job.rule(plan).map(|rule| (job, rule)));
    let unreviewed = if standing.is_some() {
        cost_policy::UNNAMED
    } else {
        UNREVIEWED
    };
    let ask = || match named {
        Some(_) => Ok(()),
        None => Err(unreviewed.to_owned()),
    };
    let evidence = named.map_or_else(
        || {
            CostHostEvidence::new(
                false,
                CapEvidence::Unknown,
                CapEvidence::Unknown,
                CapEvidence::Unknown,
            )
        },
        |(job, _)| job.evidence(),
    );
    let execution = driver.execution_id().to_string();
    let source = driver.root_source();
    match prepare(
        root,
        Some(root),
        source,
        execution,
        driver.workflow(),
        None,
        plan,
        inputs,
        None,
        (evidence, &ask),
    )? {
        RunCostPlan::Unneeded => Ok(None),
        RunCostPlan::Observer(cost) | RunCostPlan::Zero(cost) => Ok(Some(*cost)),
        RunCostPlan::Review(review) if review.standing().is_some() => review
            .confirm_standing(source, std::time::SystemTime::now())
            .map(Some),
        RunCostPlan::HardCapped(_) => {
            Err(named.map_or_else(|| unreviewed.to_owned(), |(job, rule)| job.capped(rule)))
        }
        _ => Err(unreviewed.to_owned()),
    }
}

/// What a resumed attempt carries into its run.
type Resume = (nika_runtime::resume::ResumePlan, Option<String>);

/// The slot a run serves and what it resumes: a fire's own slot, else the
/// one the resumed journal recorded.
fn carried(
    told: Option<nika_runtime::RunFacts>,
    continuation: Option<Continuation>,
) -> (nika_runtime::RunFacts, Option<Resume>) {
    match continuation {
        Some(judged) => (
            told.or(judged.run_facts).unwrap_or_default(),
            Some((judged.plan, judged.resumed_from)),
        ),
        None => (told.unwrap_or_default(), None),
    }
}

/// `options`, resuming what `resume` holds when the attempt resumes.
fn resumed(options: ServiceExecutionOptions, resume: Option<Resume>) -> ServiceExecutionOptions {
    match resume {
        Some((plan, from)) => options.with_resume(plan, from),
        None => options,
    }
}

/// The plan a resumed attempt continues (ADR-156 §3): the interrupted
/// attempt's journal, judged as `nika run --resume` judges one with a chain
/// required, against this project and the lanes this run resolved. It is
/// judged before any cost account opens: a refused resume spends nothing. The
/// message of a refusal names the journal inside the project, never a path
/// of this machine. A paused gate the journal holds asks again.
fn resumed_plan(
    display_root: &Path,
    driver: &ServiceExecutionDriver,
    (plan, access_pin): (&nika_service_execution::ExecutionAccessPlan, Option<&str>),
    (execution, trace): &(String, String),
) -> Result<Continuation, String> {
    let dir = display_root.join(nika_dap::store::TRACE_DIR);
    let path = nika_dap::store::locate_trace(&dir, execution, trace)
        .ok_or_else(|| "the interrupted attempt left no journal to resume".to_owned())?;
    let label = path
        .strip_prefix(display_root)
        .unwrap_or(&path)
        .display()
        .to_string();
    let raw = nika_dap::continuation::read_journal(&path, &label).map_err(refusal_text)?;
    let here = nika_runtime::project_root_fingerprint(display_root);
    let live = nika_dap::continuation::live_lanes(plan);
    let engine = nika_runtime::engine_identity().engine_version();
    let ask = ResumeAsk::new(
        &path,
        &label,
        driver.workflow(),
        driver.root_source(),
        engine,
    )
    .with_project(here.as_deref())
    .requiring_a_chain()
    .with_access(&live, access_pin);
    nika_dap::continuation::continue_from(&ask, &raw, &mut |notice| say(&notice, execution))
        .map_err(refusal_text)
}

/// The line a resident says, before the resumed attempt starts any task, of
/// the finished tasks whose value the journal did not keep.
#[allow(clippy::disallowed_macros, clippy::print_stderr)]
fn say(notice: &ResumeNotice, execution: &str) {
    if let ResumeNotice::SecretRunsAgain { note } | ResumeNotice::DoneWithoutItsValue { note } =
        notice
    {
        eprintln!("nika serve: resume of {execution}: {note}");
    }
}

/// What a refused resume says on its job.
fn refusal_text(refusal: ResumeRefusal) -> String {
    match refusal {
        ResumeRefusal::BrokenChain { finding } => {
            format!("the interrupted attempt's journal is not intact: {finding}")
        }
        ResumeRefusal::AccessMoved(message) | ResumeRefusal::Refused(_, message) => message,
        ResumeRefusal::Unserved {
            message,
            others,
            repeats,
            ..
        } => super::retry::unserved_words(&message, &others, &repeats),
        // A refusal newer than this resident still refuses.
        other => format!("{other:?}"),
    }
}

const UNREVIEWED: &str = "price unknown: this Run's exact route needs a fresh one-time cost review, which a job without one never obtains (a server started with --cost-review admits POST /v1/cost-reviews, then one job carrying that review); scheduled occurrences stay refused";

/// Everything the blocking worker holds for one admitted job.
struct ResidentJob {
    driver: ServiceExecutionDriver,
    /// The Run's account (a reviewed choice or the observer), settled at its end.
    cost: Option<nika_cli_host::run_cost::RunCost>,
    plan: nika_service_execution::ExecutionAccessPlan,
    mirror: nika_service_execution::MirrorFactory,
    journal: Arc<Mutex<TraceFileSink>>,
    seal: Arc<dyn JournalSeal>,
    snapshot_digest: String,
    display_root: PathBuf,
    operator_cancel: Option<CancelCtx>,
    max_cost_usd: Option<f64>,
    inputs: BTreeMap<String, serde_json::Value>,
    /// The slot a scheduled fire serves (spec 04 §`run`); the default otherwise.
    run_facts: nika_runtime::RunFacts,
    /// What a resumed attempt serves from the interrupted one's journal, and
    /// that attempt's trace (ADR-156 §3).
    resume: Option<Resume>,
    /// Set for a Run a standing rule admitted ([`StandingRun`]).
    standing: Option<StandingRun>,
    /// The resident's caps on provider calls, shared with every other job.
    provider_gate: Option<Arc<dyn nika_providers::ProviderCallGate>>,
}

/// Run one admitted job to its end. A Run a standing rule admitted says so on
/// its outcome, and frees its turn only once its account settled and the
/// project's cost lease is released (both end with [`settle_resident_job`]).
fn run_admitted_resident_job(
    mut job: ResidentJob,
    cancel: tokio::sync::oneshot::Receiver<()>,
) -> ExecutionOutcome {
    let standing = job.standing.take();
    let outcome = settle_resident_job(job, cancel);
    match standing {
        Some((admission, _turn)) => outcome.with_cost_admission(admission),
        None => outcome,
    }
}

fn settle_resident_job(
    job: ResidentJob,
    cancel: tokio::sync::oneshot::Receiver<()>,
) -> ExecutionOutcome {
    let Ok(rt) = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    else {
        return ExecutionOutcome::failed("NIKA-COMP-001", "execution runtime could not start");
    };
    let ResidentJob {
        driver,
        cost,
        plan,
        mirror,
        journal,
        seal,
        snapshot_digest,
        display_root,
        operator_cancel,
        max_cost_usd,
        inputs,
        run_facts,
        resume,
        standing: _,
        provider_gate,
    } = job;
    // Defaults retain file provenance; explicit HTTP bindings are the API
    // caller's, never a person, CI context or environment read from here.
    let origins = driver.caller_origins(&inputs, nika_types::InputOrigin::ApiCaller);
    let options = ServiceExecutionOptions::new()
        .with_inputs(inputs)
        .with_input_origins(origins)
        .with_max_cost_usd(max_cost_usd)
        .with_access_plan(plan)
        .with_mirror(mirror)
        .with_cancel_option(operator_cancel.clone())
        .with_run_facts(run_facts);
    let options = resumed(options, resume);
    // The run's write-origins ledger, staged under the display root where a
    // served run's writes land: a failed run moves only what it created.
    let write_origins = Arc::new(nika_runtime::WriteOrigins::new(
        Path::new(nika_dap::store::ORIGINALS_DIR).join(driver.execution_id().to_string()),
    ));
    let gate = (provider_gate, operator_cancel.as_ref());
    let config = run_config(cost.as_ref(), &driver, gate);
    let options =
        options.with_runtime_config(config.with_write_origins(Arc::clone(&write_origins)));
    let result = rt.block_on(async {
        tokio::select! {
            result = driver.execute(options) => Some(result),
            _ = cancel => None,
        }
    });
    // The driver's lane left with its future; the resident holds the sink
    // and writes the run's END here, where the settlement is built once
    // (ADR-128): the seal rides it like the CLI's `surface_trace`, and an
    // interrupted run gets its terminal record before the sink drops.
    match result {
        Some(Ok(outcome)) => {
            let mut mapped = map_outcome(&outcome);
            let facts = SealFacts {
                driver: &driver,
                outcome: &outcome,
                origins: &write_origins,
                snapshot_digest: &snapshot_digest,
                display_root: &display_root,
            };
            match settle_journal(&journal, seal.as_ref(), &facts) {
                Ok(Some(head)) => mapped = mapped.with_chain_head(head),
                Err(evidence) => mapped = mapped.with_evidence(evidence),
                Ok(None) => {}
            }
            // The account's final row, uncertainty included; a failure is
            // possible billing the job must name (as `nika run` does).
            match cost.as_ref().map(nika_cli_host::run_cost::RunCost::finish) {
                Some(Err(why)) => mapped.with_error(
                    "cost_observation_failed",
                    format!("the Run may have been billed; its cost observation failed: {why}"),
                ),
                _ => mapped,
            }
        }
        Some(Err(_)) => {
            ExecutionOutcome::failed("NIKA-COMP-001", "service runtime could not be composed")
        }
        None => {
            let operator = operator_cancel
                .as_ref()
                .is_some_and(CancelCtx::is_cancelled);
            interrupt_journal(&journal, &driver, (&display_root, &write_origins), operator);
            ExecutionDisposition::Failed.into()
        }
    }
}

/// The resident stopped a run the runtime never settled (the cancel grace ·
/// the execution ceiling · shutdown): its END, by DAP's law. Its staged
/// originals are released, but for the bytes a served read never saw, which
/// its journal names before that END.
fn interrupt_journal(
    journal: &Mutex<TraceFileSink>,
    driver: &ServiceExecutionDriver,
    (display_root, origins): (&Path, &nika_runtime::WriteOrigins),
    operator: bool,
) {
    let mut journal = journal_guard(journal);
    let kept = nika_dap::quarantine::attend_interrupted(display_root, journal.path(), origins);
    nika_dap::quarantine::journal_recorded(&mut journal, kept.as_ref());
    journal.interrupt(driver.execution_id(), operator);
}

/// The runtime configuration of one resident run: its account's, or the
/// workflow's own seams. Every call this run and its children send then
/// takes a slot on its provider first: the cap is the resident's, across
/// all its jobs, and a stop of this run withdraws its calls that still wait
/// their turn.
fn run_config(
    cost: Option<&nika_cli_host::run_cost::RunCost>,
    driver: &ServiceExecutionDriver,
    (provider_gate, cancel): (
        Option<Arc<dyn nika_providers::ProviderCallGate>>,
        Option<&CancelCtx>,
    ),
) -> nika_runtime::RuntimeConfig {
    let config = if let Some(cost) = cost {
        cost.config.clone()
    } else {
        let run = driver.workflow().run.as_ref().map(|run| &run.value);
        nika_runtime::RuntimeConfig::new(None, nika_runtime::RunSeams::of(run).jitter_seed)
    };
    match provider_gate {
        Some(gate) => {
            config.with_provider_gate(super::provider_gate::for_run(gate, cancel.cloned()))
        }
        None => config,
    }
}

/// The service result projected onto the resident's outcome (the status,
/// the settlement whole, the outputs, the redacted error).
fn map_outcome(outcome: &ServiceExecutionResult) -> ExecutionOutcome {
    let disposition = match outcome.status() {
        ServiceExecutionStatus::Succeeded => ExecutionDisposition::Succeeded,
        ServiceExecutionStatus::Paused => ExecutionDisposition::Paused,
        ServiceExecutionStatus::Cancelled => ExecutionDisposition::Cancelled,
        _ => ExecutionDisposition::Failed,
    };
    let mut mapped = ExecutionOutcome::from(disposition);
    let said = outcome
        .error()
        .and_then(|(code, why)| super::retry::unserved_at_its_turn(code, why));
    if let Some(settlement) = outcome.settlement() {
        let mut settlement = settlement.clone();
        if let (Some(error), Some(said)) = (&mut settlement.error, &said) {
            error.message.clone_from(said);
        }
        mapped = mapped.with_settlement(settlement);
    }
    if !outcome.outputs().is_empty() {
        mapped = mapped.with_outputs(outcome.outputs().clone());
    }
    if let Some((code, message)) = outcome.error() {
        mapped = mapped.with_error(code, said.as_deref().unwrap_or(message));
    }
    mapped
}

/// What the seal's teardown attests for a resident run — the facts this
/// door holds at settlement.
struct SealFacts<'a> {
    driver: &'a ServiceExecutionDriver,
    outcome: &'a ServiceExecutionResult,
    /// What the run's writers created or changed (the quarantine's law).
    origins: &'a nika_runtime::WriteOrigins,
    snapshot_digest: &'a str,
    display_root: &'a Path,
}

/// Settle the journal the way the CLI's `surface_trace` does — the seal
/// FIRST, then the durability point, so the seal's own bytes are covered by
/// the fsync — and hand back the chain head the receipt names. `None` when
/// no journal was opened (a refusal before any event). A failed lane returns
/// a path-free loss record, including an error before the first file opened.
fn settle_journal(
    journal: &Mutex<TraceFileSink>,
    seal: &dyn JournalSeal,
    facts: &SealFacts<'_>,
) -> Result<Option<String>, crate::JournalEvidence> {
    let settled = journal_guard(journal).settle_sealed(|trace| {
        let workflow_hash = nika_dap::seal::workflow_hash(facts.driver.workflow());
        let teardown = resident_teardown(facts, trace.path());
        seal.seal(trace, workflow_hash.as_deref(), Some(&teardown));
    });
    settled.map_err(|error| crate::JournalEvidence::from_error(&error))
}

/// The teardown facts the seal binds, folded by DAP
/// ([`nika_dap::seal::SealTeardown::served`], the CLI's `attended_facts` as far
/// as the service boundary carries them) from what this door holds at
/// settlement: the outcome word it maps from the service status and the SDK
/// receipt binding the local door signs too. A failed run's quarantine runs
/// here, under the display root its writes landed in, by the CLI's law: only
/// the files the run created move, and the staged originals are released.
fn resident_teardown(
    facts: &SealFacts<'_>,
    journal: Option<&Path>,
) -> nika_dap::seal::SealTeardown {
    let outcome = match facts.outcome.status() {
        ServiceExecutionStatus::Succeeded => "completed",
        ServiceExecutionStatus::Paused => "paused",
        _ => "failed",
    };
    let driver = facts.driver;
    let binding = nika_cli_host::run_settlement::local_receipt_binding(
        driver.execution_id(),
        facts.snapshot_digest,
    );
    let mut teardown = nika_dap::seal::SealTeardown::served(
        driver.workflow(),
        driver.report(),
        outcome,
        facts.outcome.settlement(),
        binding,
        facts.display_root,
    );
    let (root, origins) = (facts.display_root, facts.origins);
    teardown.quarantine = match facts.outcome.run_outcome() {
        Some(run) => {
            nika_dap::quarantine::attend_at(root, driver.workflow(), run, journal, origins)
        }
        None => nika_dap::quarantine::attend_interrupted(root, journal, origins),
    };
    teardown
}

/// Why optional HTTP launch flags could not form one complete listener.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error, miette::Diagnostic)]
#[non_exhaustive]
pub enum ServerLaunchRefuse {
    /// `--bind` and `--workflows` were not both supplied.
    #[error("serve · --bind and --workflows are an inseparable pair")]
    MissingBindOrWorkflows,
    /// A listener was requested without an owner-only token file.
    #[error("serve · --bind requires --token-file")]
    MissingTokenFile,
    /// Bounded rehearsal mode cannot own a network listener.
    #[error("serve · --once/--dry cannot bind a listener")]
    RehearsalWithListener,
    /// The injected rehearsal clock cannot drive a persistent listener.
    #[error("serve · scripted clock is the resident firer harness, not HTTP")]
    ScriptedClockWithListener,
    /// The bind string is not a socket address.
    #[error("serve · server configuration refused: bind address is invalid")]
    InvalidBind,
    /// `--run-cost-ceiling` is neither a finite non-negative USD amount nor `none`.
    #[error(
        "serve · --run-cost-ceiling takes a finite non-negative USD amount (0 vetoes every priced run) or `none` (the only disarm)"
    )]
    InvalidRunCostCeiling,
    /// A job retention flag is not a duration of at least one minute.
    #[error(
        "serve · --job-retention and --job-retention-unsuccessful take a duration of at least one minute: a whole number and a unit, s, m, h or d (36h, 7d)"
    )]
    InvalidJobRetention,
    /// A job limit flag states zero.
    #[error(
        "serve · --max-concurrent-jobs, --queue-capacity, --max-jobs, --max-queued-per-owner and --max-concurrent-per-owner take a whole number of at least 1"
    )]
    InvalidJobLimit,
    /// `--max-concurrent-jobs` is above what one resident runs at once.
    #[error(
        "serve · --max-concurrent-jobs takes at most 256: each running job holds one thread of the resident, and the same threads serve its routes"
    )]
    TooManyConcurrentJobs,
    /// `--shutdown-grace` is not a duration of at least one second.
    #[error(
        "serve · --shutdown-grace takes a duration of at least one second: a whole number and a unit, s, m, h or d (30s, 5m)"
    )]
    InvalidShutdownGrace,
    /// `--provider-concurrency` is not `PROVIDER=N` for a known provider.
    #[error(
        "serve · --provider-concurrency takes PROVIDER=N: a provider id (openai, anthropic, mock; `nika catalog` lists them) and a whole number of calls from 1 to 65535, each provider once"
    )]
    InvalidProviderConcurrency,
    /// `--retry-interrupted` names no known mode.
    #[error(
        "serve · --retry-interrupted takes off, restart or resume: off leaves a job whose run was lost interrupted, restart runs its captured workflow again from the first task, resume serves the tasks its journal completed and runs the rest"
    )]
    InvalidRetryInterrupted,
    /// `--retry-max-attempts` is outside its range.
    #[error(
        "serve · --retry-max-attempts takes a whole number from 1 to 16: the most attempts one job gets, counting the first"
    )]
    InvalidRetryMaxAttempts,
}

impl NikaErrorCode for ServerLaunchRefuse {
    fn nika_code(&self) -> NikaCode {
        codes::NIKA_001
    }
}

/// Validate the optional HTTP flag group without opening credentials or sockets.
///
/// `rehearsal` is true for `--once` or `--dry`; `scripted_clock` is true for
/// either injected clock bound. The validation order is part of the CLI contract.
///
/// # Errors
/// Returns a typed refusal for an incomplete or incompatible flag group.
pub fn optional_server_config(
    bind: Option<&str>,
    workflow_root: Option<&Path>,
    token_file: Option<&Path>,
    allow_remote: bool,
    rehearsal: bool,
    scripted_clock: bool,
) -> Result<Option<ServerConfig>, ServerLaunchRefuse> {
    if bind.is_none() && workflow_root.is_none() && token_file.is_none() && !allow_remote {
        return Ok(None);
    }
    let bind = bind.ok_or(ServerLaunchRefuse::MissingBindOrWorkflows)?;
    let workflow_root = workflow_root.ok_or(ServerLaunchRefuse::MissingBindOrWorkflows)?;
    let token_file = token_file.ok_or(ServerLaunchRefuse::MissingTokenFile)?;
    if rehearsal {
        return Err(ServerLaunchRefuse::RehearsalWithListener);
    }
    if scripted_clock {
        return Err(ServerLaunchRefuse::ScriptedClockWithListener);
    }
    let bind = bind.parse().map_err(|_| ServerLaunchRefuse::InvalidBind)?;
    Ok(Some(
        ServerConfig::new(bind, workflow_root, token_file).with_allow_remote(allow_remote),
    ))
}

/// Open the resident authority, optionally attach HTTP, print readiness (and, when no
/// run-signing key the resident custody holds is in place, that its jobs run unsealed), and
/// drive both surfaces under one shutdown boundary. The key line reads the custody the
/// production seal reads (`CustodySeal`); with a backend that seals by other means, the
/// line still speaks only for that custody.
///
/// # Errors
/// Returns the typed authority, listener, execution, or shutdown refusal.
#[allow(clippy::disallowed_macros, clippy::print_stderr)]
pub async fn serve_resident(
    resident: ResidentConfig,
    server: Option<ServerConfig>,
    backend: Arc<dyn ExecutionBackend>,
    shutdown: impl Future<Output = ()>,
) -> Result<(), ServerError> {
    let authority = ResidentAuthority::open(resident, backend).await?;
    let Some(config) = server else {
        return authority.serve_until(shutdown).await;
    };
    let server = BoundServer::attach(config, &authority).await?;
    let line = match server.listen_line() {
        Ok(line) => line,
        Err(error) => {
            drop(server);
            return authority.serve_until(async {}).await.and(Err(error));
        }
    };
    eprintln!("{line}");
    if nika_dap::seal::load_served_signing_key().is_none() {
        eprintln!("{UNSEALED_RESIDENT}");
    }
    authority.serve_with_http(server, shutdown).await
}

/// What a listening resident says once, after its listening line, when no run-signing key
/// it can use is in place (#2141): the key its seal reads, so the line and the seal agree.
/// The key is minted outside the keychain, which a resident never opens.
const UNSEALED_RESIDENT: &str = "nika serve · no run-signing key this resident can use: \
     its jobs run unsealed and their artifacts are not served · `NIKA_KEYCHAIN=off nika key \
     init` gives it one (`nika key align` when the keychain holds one)";

/// Compose and run the production resident process on a current-thread runtime.
///
/// # Errors
/// Returns a bounded operator-facing startup or lifecycle refusal.
pub fn serve_resident_process(
    workflow_root: &Path,
    state_root: PathBuf,
    server: Option<ServerConfig>,
) -> Result<(), String> {
    let options = super::ResidentOptions::default();
    serve_resident_process_with(workflow_root, state_root, server, &options)
}

/// [`serve_resident_process`] under the operator's own resident options
/// (job retention, job and per-owner limits, shutdown grace). The listener's
/// per-run ceiling still applies over them.
///
/// # Errors
/// Returns a bounded operator-facing startup or lifecycle refusal.
pub fn serve_resident_process_with(
    workflow_root: &Path,
    state_root: PathBuf,
    server: Option<ServerConfig>,
    options: &super::ResidentOptions,
) -> Result<(), String> {
    // A resident never opens the keychain: every custody reader in
    // this process (the seal, the signed-memory fold) takes files only.
    nika_dap::seal::resident_custody();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| format!("serve · the signal runtime refused: {error}"))?;
    // One set of provider caps: the backend's jobs take their slots from
    // it, and the resident reports what it holds.
    let gates = options.provider_gates();
    let gate = gates
        .clone()
        .map(|gates| gates as Arc<dyn nika_providers::ProviderCallGate>);
    let backend = ResidentExecutionBackend::new(workflow_root).with_provider_gate(gate);
    // The operator's standing cost policy is the backend's to enforce.
    let backend = Arc::new(match server.as_ref().and_then(ServerConfig::cost_policy) {
        Some(policy) => backend.with_cost_policy(policy.clone()),
        None => backend,
    });
    let resident = ResidentConfig::new(state_root)
        .with_workflow_root(workflow_root.to_path_buf())
        .with_provider_gates(gates);
    let limits = match server.as_ref().and_then(ServerConfig::resident_limits) {
        Some(asked) => options
            .limits()
            .with_default_max_cost_usd(asked.default_max_cost_usd()),
        None => options.limits(),
    };
    let resident = resident.with_limits(limits);
    runtime
        .block_on(serve_resident(
            resident,
            server,
            backend,
            process_shutdown(),
        ))
        .map_err(server_operator_message)
}

/// Apply `nika serve --cost-review` and `--run-cost-ceiling <USD|none>` to the
/// optional listener: the door is seated only on request, and the per-run
/// ceiling changes only by an explicit amount or an explicit `none` (an
/// operator disarm for every manual job). Never implied by `--cost-review`.
///
/// # Errors
/// A ceiling that is not a finite non-negative USD amount or `none` (0 is a
/// binding ceiling, never a disarm), or either option without a listener.
pub fn seat_cost_review(
    server: Option<ServerConfig>,
    cost_review: bool,
    run_cost_ceiling: Option<&str>,
) -> Result<Option<ServerConfig>, ServerLaunchRefuse> {
    let Some(server) = server else {
        return if cost_review || run_cost_ceiling.is_some() {
            Err(ServerLaunchRefuse::MissingBindOrWorkflows)
        } else {
            Ok(None)
        };
    };
    let server = server.with_cost_review(cost_review);
    let ceiling = match run_cost_ceiling {
        None => return Ok(Some(server)),
        Some("none") => None,
        Some(amount) => Some(
            amount
                .parse::<f64>()
                .ok()
                .filter(|usd| usd.is_finite() && *usd >= 0.0)
                .ok_or(ServerLaunchRefuse::InvalidRunCostCeiling)?,
        ),
    };
    Ok(Some(server.with_run_cost_ceiling(ceiling)))
}

const TOKEN_FILE_MINT: &str = "umask 077 && mkdir -p .nika && openssl rand -hex 24 > .nika/serve.token \
     && chmod 600 .nika/serve.token";
const TOKEN_FILE_RULE: &str = "32–512 visible ASCII bytes, mode 0600, never argv";

fn token_file_refused(prefix: &str) -> String {
    format!("serve · {prefix} ({TOKEN_FILE_RULE})\n  {TOKEN_FILE_MINT}")
}

fn credential_prefix(kind: CredentialRefuse) -> &'static str {
    match kind {
        CredentialRefuse::Unreadable => "token file unreadable",
        CredentialRefuse::FollowRefused => "token file must be a regular file, not a symlink",
        CredentialRefuse::InsecureMode => "token file must be mode 0600",
        CredentialRefuse::InvalidMaterial => "token file must be 32–512 visible ASCII",
    }
}

/// Render a launch-flag refusal with the same token-file mint guidance used
/// for credential acquisition failures.
#[must_use]
pub fn launch_operator_message(error: ServerLaunchRefuse) -> String {
    match error {
        ServerLaunchRefuse::MissingTokenFile => token_file_refused("--bind requires --token-file"),
        other => other.to_string(),
    }
}

/// Render one bounded operator-facing refusal without paths or secret bytes.
#[must_use]
pub fn server_operator_message(error: ServerError) -> String {
    match error {
        ServerError::Credential(kind) => token_file_refused(credential_prefix(kind)),
        other => format!("serve · {other}"),
    }
}

/// Resolve on Ctrl-C or SIGTERM for a production resident process.
pub async fn process_shutdown() {
    #[cfg(unix)]
    {
        let mut term =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).ok();
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            () = async {
                if let Some(signal) = term.as_mut() {
                    signal.recv().await;
                } else {
                    std::future::pending::<()>().await;
                }
            } => {}
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}

#[cfg(test)]
mod tests {
    use nika_error::prelude::{NikaErrorCode as _, codes};

    use super::ServerLaunchRefuse;

    #[test]
    fn launch_refusals_share_the_validation_wire_code() {
        let refusals = [
            ServerLaunchRefuse::MissingBindOrWorkflows,
            ServerLaunchRefuse::MissingTokenFile,
            ServerLaunchRefuse::RehearsalWithListener,
            ServerLaunchRefuse::ScriptedClockWithListener,
            ServerLaunchRefuse::InvalidBind,
            ServerLaunchRefuse::InvalidRunCostCeiling,
        ];
        assert!(
            refusals
                .into_iter()
                .all(|refusal| refusal.nika_code() == codes::NIKA_001)
        );
    }
}

#[cfg(test)]
mod cost_tests;
