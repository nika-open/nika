// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

mod access_offer;
mod artifacts;
mod attempts_route;
mod attribution;
mod auth;
mod cancel;
mod compile;
mod config;
mod coordinator;
mod cost_policy;
mod cost_review;
mod error;
mod fair_queue;
mod inputs;
mod job_list;
mod listen;
mod model;
mod occupancy;
mod openapi;
mod production;
mod provider_gate;
mod registry;
mod resident_options;
mod retry;
mod retry_route;
mod route;
mod schedule_http;
mod schedule_inputs;
mod schedule_manage;
mod scheduler;
mod session;
mod sse;
mod stall;
mod store;
mod trace_verdict;

use std::collections::BTreeMap;
use std::future::Future;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, OnceLock};

use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper_util::rt::{TokioIo, TokioTimer};
use nika_execution::{ExecutionContext, ExecutionService, SnapshotLimits};
use nika_fs::OwnedDir;
use serde_json::json;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Notify, Semaphore};
use tokio::task::JoinSet;

use crate::{
    EventPageLimit, JobId, JobOrigin, JobReceipt, JobStatus, JobStore, MAX_EVENT_PAGE_LEN,
    ScheduleStore,
};

use auth::BearerToken;
use cancel::{ActiveCancellations, CancellationRegistration};
pub use compile::{
    NativeAuthoring, NativeAuthoringArgs, NativeAuthoringError, seat_native_authoring,
    seat_native_authoring_with_calls,
};
pub use config::{
    DEFAULT_MAX_COST_USD, ResidentClock, ResidentConfig, ServerConfig, ServerLimits,
    SystemResidentClock,
};
pub use coordinator::{PreparedScheduledRun, ResidentExecutionCoordinator};
pub use cost_policy::{CostPolicyError, seat_cost_policy};
pub use cost_review::CostAuthority;
pub(crate) use error::bound_message;
use error::diagnose_capture;
pub use error::{CredentialRefuse, ServerError};
use listen::listen_line;
pub use production::{
    ResidentExecutionBackend, ServerLaunchRefuse, launch_operator_message, optional_server_config,
    process_shutdown, seat_cost_review, serve_resident, serve_resident_process,
    serve_resident_process_with, server_operator_message,
};
pub use resident_options::ResidentOptions;
use store::{StoreActor, StoreHandle};

/// Backend-owned terminal class projected onto the durable job lifecycle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ExecutionDisposition {
    /// The admitted workflow completed successfully.
    Succeeded,
    /// The admitted workflow paused at a typed decision point.
    Paused,
    /// The admitted workflow settled unsuccessfully.
    Failed,
    /// The operator cancelled the admitted workflow.
    Cancelled,
}

/// Adapter result: disposition plus optional redacted diagnosis, declared
/// workflow outputs, trace chain head and the runtime's settlement
/// (ADR-128 · projected whole on the terminal event).
#[derive(Debug, Clone, PartialEq)]
pub struct ExecutionOutcome {
    disposition: ExecutionDisposition,
    error_code: Option<String>,
    error_message: Option<String>,
    outputs: Option<BTreeMap<String, serde_json::Value>>,
    chain_head: Option<String>,
    evidence: Option<crate::JournalEvidence>,
    settlement: Option<Box<nika_event::settlement::RunSettlement>>,
    /// How a standing cost policy admitted the Run (`nika/cost-admission@1`).
    cost_admission: Option<serde_json::Value>,
}

/// The disposition IS a run state (ADR-130 · the resident's word for the
/// four settlement states); a refusal before any task settles the job
/// `failed` with the refusal's code and no settlement (the runtime reached
/// none).
impl From<ExecutionDisposition> for nika_event::settlement::RunState {
    fn from(disposition: ExecutionDisposition) -> Self {
        match disposition {
            ExecutionDisposition::Succeeded => Self::Succeeded,
            ExecutionDisposition::Paused => Self::Paused,
            ExecutionDisposition::Failed => Self::Failed,
            ExecutionDisposition::Cancelled => Self::Cancelled,
        }
    }
}

impl From<ExecutionDisposition> for ExecutionOutcome {
    fn from(disposition: ExecutionDisposition) -> Self {
        Self {
            disposition,
            error_code: None,
            error_message: None,
            outputs: None,
            chain_head: None,
            evidence: None,
            settlement: None,
            cost_admission: None,
        }
    }
}

impl ExecutionOutcome {
    /// Failed execution with a redacted operator-visible diagnosis.
    #[must_use]
    pub fn failed(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            disposition: ExecutionDisposition::Failed,
            error_code: Some(code.into()),
            error_message: Some(message.into()),
            outputs: None,
            chain_head: None,
            evidence: None,
            settlement: None,
            cost_admission: None,
        }
    }

    /// Terminal class.
    #[must_use]
    pub const fn disposition(&self) -> ExecutionDisposition {
        self.disposition
    }

    /// Redacted `(code, message)` when the backend supplied one.
    #[must_use]
    pub fn error(&self) -> Option<(&str, &str)> {
        Some((self.error_code.as_deref()?, self.error_message.as_deref()?))
    }

    /// Attach the runtime's redacted declared workflow outputs.
    ///
    /// A present empty map is preserved and differs from an adapter that did
    /// not supply outputs.
    #[must_use]
    pub fn with_outputs(mut self, outputs: BTreeMap<String, serde_json::Value>) -> Self {
        self.outputs = Some(outputs);
        self
    }

    /// Attach the trace chain head when the execution lane exposes one.
    #[must_use]
    pub fn with_chain_head(mut self, chain_head: impl Into<String>) -> Self {
        if self.evidence.is_none() {
            self.chain_head = Some(chain_head.into());
        }
        self
    }

    /// Report lost journal delivery while preserving the execution result.
    /// A failed mirror cannot advertise a complete journal's chain head.
    #[must_use]
    pub fn with_evidence(mut self, evidence: crate::JournalEvidence) -> Self {
        self.evidence = Some(evidence);
        self.chain_head = None;
        self
    }

    /// Attach the runtime's settlement (ADR-128): the resident projects it
    /// whole on its terminal event, so the SDK's HTTP door reads the same
    /// cause, tally and spend the CLI's `run_settled` carries.
    #[must_use]
    pub fn with_settlement(mut self, settlement: nika_event::settlement::RunSettlement) -> Self {
        self.settlement = Some(Box::new(settlement));
        self
    }

    /// The runtime's settlement, when the backend carried one.
    #[must_use]
    pub fn settlement(&self) -> Option<&nika_event::settlement::RunSettlement> {
        self.settlement.as_deref()
    }

    /// Say how a standing cost policy admitted this Run (`nika/cost-admission@1`),
    /// so a Run no fresh review approved never reads as one that was. The
    /// resident writes it inside the settlement it projects on the job's
    /// terminal event and record (`settlement.cost_admission`), never as a key
    /// of the job or of its event: a published SDK closes those two and reads a
    /// settlement open. An outcome with no settlement carries it nowhere on the
    /// job; the Run's trace and cost journal still name the rule.
    #[must_use]
    pub fn with_cost_admission(mut self, admission: serde_json::Value) -> Self {
        self.cost_admission = Some(admission);
        self
    }

    /// Declared workflow outputs supplied by the execution adapter.
    #[must_use]
    pub fn outputs(&self) -> Option<&BTreeMap<String, serde_json::Value>> {
        self.outputs.as_ref()
    }

    /// Trace chain head supplied by the execution adapter.
    #[must_use]
    pub fn chain_head(&self) -> Option<&str> {
        self.chain_head.as_deref()
    }

    /// Attach a diagnosis. Ignored unless this outcome is
    /// [`ExecutionDisposition::Failed`].
    #[must_use]
    pub fn with_error(mut self, code: impl Into<String>, message: impl Into<String>) -> Self {
        if self.disposition == ExecutionDisposition::Failed {
            self.error_code = Some(code.into());
            self.error_message = Some(message.into());
        }
        self
    }
}

/// Effecting execution seam used after [`ExecutionService`] admission.
pub trait ExecutionBackend: Send + Sync + 'static {
    /// Execute the exact immutable world in `context`.
    ///
    /// The returned future is the cancellation boundary. An implementation
    /// must not detach effecting work that can outlive that future: execution
    /// timeout and server shutdown cancel by dropping it before the durable
    /// running guard settles `interrupted`.
    fn execute<'a>(
        &'a self,
        context: ExecutionContext<'a>,
    ) -> Pin<Box<dyn Future<Output = ExecutionOutcome> + Send + 'a>>;

    /// Execute with the run's effective per-fire spend ceiling — a
    /// schedule's declared `maxCostUsd`, the server's default for
    /// ceiling-less admissions, the lower of the two, or none.
    fn execute_with_max_cost<'a>(
        &'a self,
        context: ExecutionContext<'a>,
        _max_cost_usd: Option<f64>,
    ) -> Pin<Box<dyn Future<Output = ExecutionOutcome> + Send + 'a>> {
        self.execute(context)
    }

    /// Execute with a run-scoped cooperative cancellation token.
    ///
    /// The default preserves existing adapters; the resident owner also drops
    /// this future if cancellation grace expires. An adapter returns its
    /// actual settlement during grace; the resident never invents one.
    fn execute_with_cancel<'a>(
        &'a self,
        context: ExecutionContext<'a>,
        max_cost_usd: Option<f64>,
        _cancel: nika_types::cancel::CancelCtx,
    ) -> Pin<Box<dyn Future<Output = ExecutionOutcome> + Send + 'a>> {
        self.execute_with_max_cost(context, max_cost_usd)
    }

    /// Execute with the job's `--access` pin (same vocabulary as the CLI).
    ///
    /// Absent pin: the resident's unpinned plan. A pin is a pin: it never
    /// substitutes a metered seat at run time. The default refuses a
    /// nonempty pin rather than silently running unpinned — adapters that
    /// honor `--access` override this.
    fn execute_with_access<'a>(
        &'a self,
        context: ExecutionContext<'a>,
        max_cost_usd: Option<f64>,
        access_pin: Option<&str>,
        cancel: nika_types::cancel::CancelCtx,
    ) -> Pin<Box<dyn Future<Output = ExecutionOutcome> + Send + 'a>> {
        match access_pin {
            Some("") => Box::pin(async {
                ExecutionOutcome::failed(
                    "NIKA-1802",
                    "NIKA-1802 · `--access` is empty — a pin is a pin: name an access class or a known agentic CLI (`nika doctor` lists every path)",
                )
            }),
            Some(pin) => {
                let message = format!(
                    "NIKA-1801 · this execution backend does not honor `--access {pin}` — a pin is a pin: refusal, never an unpinned substitute"
                );
                Box::pin(async move { ExecutionOutcome::failed("NIKA-1801", message) })
            }
            None => self.execute_with_cancel(context, max_cost_usd, cancel),
        }
    }

    /// Execute with literal caller inputs. A backend must explicitly support
    /// them; the default refuses nonempty bindings instead of silently dropping them.
    fn execute_with_inputs<'a>(
        &'a self,
        context: ExecutionContext<'a>,
        max_cost_usd: Option<f64>,
        access_pin: Option<&str>,
        inputs: &BTreeMap<String, serde_json::Value>,
        cancel: nika_types::cancel::CancelCtx,
    ) -> Pin<Box<dyn Future<Output = ExecutionOutcome> + Send + 'a>> {
        if inputs.is_empty() {
            self.execute_with_access(context, max_cost_usd, access_pin, cancel)
        } else {
            Box::pin(async {
                ExecutionOutcome::failed(
                    "inputs_unsupported",
                    "execution backend does not support caller inputs",
                )
            })
        }
    }

    /// Execute a scheduled fire, told the slot it serves (spec 04 §`run`). The
    /// default runs it as any job with its inputs, unaware of the slot (the
    /// run then serves its own start); a backend that composes the run tells it.
    fn execute_scheduled<'a>(
        &'a self,
        context: ExecutionContext<'a>,
        (max_cost_usd, access_pin): (Option<f64>, Option<&str>),
        inputs: &BTreeMap<String, serde_json::Value>,
        cancel: nika_types::cancel::CancelCtx,
        _facts: nika_runtime::RunFacts,
    ) -> Pin<Box<dyn Future<Output = ExecutionOutcome> + Send + 'a>> {
        self.execute_with_inputs(context, max_cost_usd, access_pin, inputs, cancel)
    }
    /// Execute one job its cost review admitted, under that review's plan and
    /// confirmed account (C6). A backend must explicitly support it: the
    /// default refuses, and dropping the authority settles its account.
    fn execute_reviewed<'a>(
        &'a self,
        _context: ExecutionContext<'a>,
        _inputs: &BTreeMap<String, serde_json::Value>,
        _cancel: nika_types::cancel::CancelCtx,
        authority: CostAuthority,
    ) -> Pin<Box<dyn Future<Output = ExecutionOutcome> + Send + 'a>> {
        drop(authority);
        Box::pin(async {
            ExecutionOutcome::failed(
                "cost_review_unsupported",
                "execution backend does not support a reviewed Run cost authority",
            )
        })
    }

    /// Where this backend leaves a job's trace journal (the `.nika/traces`
    /// of the project it serves), when it leaves one at all. The verify
    /// route locates the job's journal under it — the backend composes the
    /// path ONCE, for the writer and the reader alike. `None` (the default)
    /// says the backend keeps no journal: the route then answers
    /// `unavailable`, never a scan of some other directory.
    fn trace_journal_dir(&self) -> Option<PathBuf> {
        None
    }

    /// The project root this backend runs jobs under, when it has one. A
    /// job's interrupted attempt is resumed only against the project its
    /// journal recorded (ADR-156 §3); `None` (the default) resumes none.
    fn project_root(&self) -> Option<PathBuf> {
        None
    }

    /// Whether this backend runs `mcp:` tools (`true`, the default: only the backend knows what
    /// it composes). A resident whose backend runs none refuses at admission a workflow whose run
    /// is certain to end on such a call, its children's included; any other is admitted, and a
    /// call it reaches fails its task.
    fn runs_mcp_tools(&self) -> bool {
        true
    }

    /// Execute a new attempt of a job that resumes its interrupted attempt
    /// (ADR-156 §3): the tasks that attempt's journal completed are served
    /// from it and the others run. `interrupted` names that attempt's
    /// execution and trace. A backend must explicitly support it: the
    /// default refuses `resume_refused`, and never runs the workflow from
    /// its first task in its place.
    fn execute_resumed<'a>(
        &'a self,
        _context: ExecutionContext<'a>,
        _run: (Option<f64>, Option<&str>),
        _inputs: &BTreeMap<String, serde_json::Value>,
        _cancel: nika_types::cancel::CancelCtx,
        _interrupted: (&str, &str),
    ) -> Pin<Box<dyn Future<Output = ExecutionOutcome> + Send + 'a>> {
        Box::pin(async {
            ExecutionOutcome::failed(
                "resume_refused",
                "this execution backend does not resume an interrupted attempt",
            )
        })
    }

    /// The operator's standing cost policy this backend enforces, when it holds
    /// one: the server then advertises health `costStandingPolicyV1`. `None`
    /// (the default) says the backend admits no Run under a standing rule.
    fn standing_cost_policy(&self) -> Option<nika_providers::admission::StandingCostPolicy> {
        None
    }
}

struct AppState {
    #[cfg(test)]
    before_named_capture: test_support::CaptureProbe,
    #[cfg(test)]
    before_compile: test_support::CaptureProbe,
    /// Authoring CPU slots (#1670). A permit lives inside the blocking compile
    /// closure, so a timed-out request cannot free a slot still in use.
    compile_slots: Arc<Semaphore>,
    /// The artifact door's read slots (NIK-265).
    artifacts: artifacts::Door,
    /// The access-offer door: its waiter slots, what it read lately and its reader.
    access_offers: access_offer::Door,
    /// The operator's native authoring seat (compile generation 2), when configured.
    native: Option<Arc<compile::Seat>>,
    token: BearerToken,
    store: StoreHandle,
    /// The backend's journal directory (see
    /// [`ExecutionBackend::trace_journal_dir`]) — the verify route's ONE
    /// place to look for a job's trace.
    journal_dir: Option<PathBuf>,
    project: Arc<OwnedDir>,
    /// The served registry (`--workflows`) and its project-relative scope
    /// (#1369): what this listener exposes and schedules.
    registry: Arc<OwnedDir>,
    registry_scope: Option<String>,
    service: ExecutionService,
    coordinator: ResidentExecutionCoordinator,
    limits: ServerLimits,
    snapshot_limits: SnapshotLimits,
    sse_slots: Arc<Semaphore>,
    event_page_limit: EventPageLimit,
    schedules: Arc<ScheduleStore>,
    schedule_wake: Arc<Notify>,
    project_refusals: scheduler::ProjectRefusals,
    last_good_project: scheduler::LastGoodProject,
    project_load_finding: scheduler::ProjectLoadFinding,
    fire_refusals: scheduler::FireRefusals,
    clock: Arc<dyn ResidentClock>,
    cancellations: Arc<ActiveCancellations>,
    /// The cost-review door, when the operator started this server with it.
    cost_review: Option<Arc<cost_review::Door>>,
    /// Whether the backend enforces a standing cost policy (health, contract).
    cost_policy: bool,
    /// The project's native Session door, when the operator started this server with it.
    sessions: Option<Arc<nika_session_host::http::Sessions>>,
    /// The judge of a run that lost its owner, which also decides a retry
    /// request (ADR-156 section 9).
    retry_judge: Arc<retry::LostRunJudge>,
}

struct AuthorityState {
    store: StoreHandle,
    service: ExecutionService,
    backend: Arc<dyn ExecutionBackend>,
    limits: ServerLimits,
    snapshot_limits: SnapshotLimits,
    project: Arc<OnceLock<Arc<OwnedDir>>>,
    /// The project root as a path: the ARM ledger the resident writes its
    /// project fires into lives under it (`.nika/arm` · one ledger for both
    /// firers).
    workflow_root: Arc<OnceLock<PathBuf>>,
    schedules: Arc<ScheduleStore>,
    schedule_wake: Arc<Notify>,
    project_refusals: scheduler::ProjectRefusals,
    last_good_project: scheduler::LastGoodProject,
    project_load_finding: scheduler::ProjectLoadFinding,
    fire_refusals: scheduler::FireRefusals,
    coordinator: ResidentExecutionCoordinator,
    clock: Arc<dyn ResidentClock>,
    cancellations: Arc<ActiveCancellations>,
    /// Reviewed jobs' captured worlds and cost authority, until their run.
    reviewed: Arc<cost_review::Reviewed>,
    /// The judge of a run that lost its owner (ADR-156).
    retry_judge: Arc<retry::LostRunJudge>,
}

#[derive(Debug)]
struct ExecutionTask {
    id: JobId,
    admitted: Option<nika_execution::AdmittedExecution>,
    prestarted: bool,
    origin: JobOrigin,
    max_cost_usd: Option<f64>,
    access_pin: Option<String>,
}

impl ExecutionTask {
    fn new(id: JobId, max_cost_usd: Option<f64>) -> Self {
        Self {
            id,
            admitted: None,
            prestarted: false,
            origin: JobOrigin::Manual,
            max_cost_usd,
            access_pin: None,
        }
    }

    fn with_access_pin(mut self, pin: Option<String>) -> Self {
        self.access_pin = pin;
        self
    }

    /// The origin the job's record states: its receipt must state the same,
    /// and a job a schedule fired runs with the facts of the slot it serves.
    fn with_origin(mut self, origin: JobOrigin) -> Self {
        self.origin = origin;
        self
    }

    fn scheduled(
        id: JobId,
        admitted: nika_execution::AdmittedExecution,
        origin: JobOrigin,
        max_cost_usd: Option<f64>,
    ) -> Self {
        Self {
            id,
            admitted: Some(admitted),
            prestarted: true,
            origin,
            max_cost_usd,
            access_pin: None,
        }
    }
}

/// Resident durable execution authority, independent of any HTTP listener.
pub struct ResidentAuthority {
    state: Arc<AuthorityState>,
    coordinator: ResidentExecutionCoordinator,
    jobs: fair_queue::QueueReader<ExecutionTask>,
    store_actor: Option<StoreActor>,
}

impl ResidentAuthority {
    /// Recover durable state and open the one store, queue, execution, and
    /// admission authority. This performs no socket or credential I/O.
    ///
    /// # Errors
    /// Refuses invalid ceilings, inaccessible state, corrupt recovery, a
    /// competing incarnation, or store-actor startup failure.
    pub async fn open(
        config: ResidentConfig,
        backend: Arc<dyn ExecutionBackend>,
    ) -> Result<Self, ServerError> {
        validate_resident_config(&config)?;
        // One judge decides what becomes of a run that lost its owner: at
        // this start for the incarnation before, and at this one's stop.
        let judge = Arc::new(retry::LostRunJudge::new(
            config.limits(),
            (backend.trace_journal_dir(), backend.project_root()),
            config.snapshot_limits(),
        ));
        let prepared = prepare_authority(&config, Arc::clone(&judge)).await?;
        let control_capacity = store_control_capacity(config.limits());
        let store_actor = StoreActor::start(
            prepared.store,
            prepared.incarnation,
            Arc::<retry::LostRunJudge>::clone(&judge),
            config.limits().max_connections(),
            control_capacity,
        )?;
        let jobs = fair_queue::FairQueue::new(fair_queue::QueueBounds {
            capacity: config.limits().queue_capacity(),
            queued_per_owner: config.limits().max_queued_per_owner(),
            running_per_owner: config.limits().max_concurrent_per_owner(),
        });
        let receiver = fair_queue::QueueReader::new(Arc::clone(&jobs));
        // Jobs queued when the resident last stopped re-enter their owner's
        // lane first, in admission order, past today's bounds.
        let default_max_cost_usd = config.limits().default_max_cost_usd();
        for queued in store_actor.handle().queued_jobs().await? {
            let task = ExecutionTask::new(queued.id.clone(), default_max_cost_usd)
                .with_access_pin(queued.access_pin)
                .with_origin(queued.origin);
            jobs.recover(queued.owner.as_deref(), queued.id, task);
        }
        let reviewed = Arc::new(cost_review::Reviewed::default());
        let coordinator = ResidentExecutionCoordinator::new(
            store_actor.handle(),
            jobs,
            config.limits(),
            Arc::clone(&reviewed),
        )
        .with_provider_gates(config.provider_gates());
        let project = Arc::new(OnceLock::new());
        if let Some(held) = prepared.project {
            let _set = project.set(held);
        }
        let schedules = Arc::new(prepared.schedules);
        let schedule_wake = Arc::new(Notify::new());
        let project_refusals = scheduler::ProjectRefusals::default();
        let cancellations = Arc::new(ActiveCancellations::default());
        let service = admission_service(config.snapshot_limits(), backend.runs_mcp_tools());
        let state = Arc::new(AuthorityState {
            store: store_actor.handle(),
            service,
            backend,
            limits: config.limits(),
            snapshot_limits: config.snapshot_limits(),
            project,
            workflow_root: {
                let root = Arc::new(OnceLock::new());
                if let Some(path) = config.workflow_root() {
                    let _set = root.set(path.to_owned());
                }
                root
            },
            schedules,
            schedule_wake,
            project_refusals,
            last_good_project: scheduler::LastGoodProject::default(),
            project_load_finding: scheduler::ProjectLoadFinding::default(),
            fire_refusals: scheduler::FireRefusals::default(),
            coordinator: coordinator.clone(),
            clock: Arc::clone(config.clock()),
            cancellations,
            reviewed,
            retry_judge: judge,
        });
        Ok(Self {
            state,
            coordinator,
            jobs: receiver,
            store_actor: Some(store_actor),
        })
    }

    /// Clone the one admission, queue, and terminal-observation capability.
    #[must_use]
    pub fn execution_coordinator(&self) -> ResidentExecutionCoordinator {
        self.coordinator.clone()
    }

    /// Drive queue executions without opening a network listener.
    ///
    /// # Errors
    /// Returns a typed execution, store, or shutdown failure.
    pub async fn serve_until<F>(self, shutdown: F) -> Result<(), ServerError>
    where
        F: Future<Output = ()>,
    {
        run_authority_until(self, shutdown).await
    }

    /// Drive queue executions and one already-attached HTTP listener under a
    /// single shutdown and join boundary.
    ///
    /// # Errors
    /// Returns a typed listener, execution, store, or shutdown failure.
    pub async fn serve_with_http<F>(
        self,
        server: BoundServer,
        shutdown: F,
    ) -> Result<(), ServerError>
    where
        F: Future<Output = ()>,
    {
        run_authority_with_http(self, server, shutdown).await
    }
}

/// The admission every door of the resident shares: jobs, checks, cost reviews and schedules.
/// A backend that runs no `mcp:` tool has a workflow that is certain to end on one refused there,
/// with its reason, rather than admitted and failed at that call.
const fn admission_service(limits: SnapshotLimits, runs_mcp_tools: bool) -> ExecutionService {
    let service = ExecutionService::new(limits);
    if runs_mcp_tools {
        service
    } else {
        service.without_mcp_tools("nika serve")
    }
}

fn store_control_capacity(limits: ServerLimits) -> usize {
    // HTTP mutations remain bounded and may fail fast when this ingress queue
    // is full. Internal lifecycle controls use reliable backpressure instead.
    limits.max_connections()
}

/// Bound authenticated HTTP listener attached to a resident authority.
pub struct BoundServer {
    listener: TcpListener,
    state: Arc<AppState>,
}

impl BoundServer {
    /// Acquire HTTP credentials and registry, then attach a listener to an
    /// already recovered resident authority.
    ///
    /// # Errors
    /// Refuses unacknowledged remote binds, unsafe credential sources,
    /// inaccessible held roots, a served folder that is not in the authority's
    /// project, or bind failure. No listener is created until the supplied
    /// authority has already recovered.
    pub async fn attach(
        config: ServerConfig,
        authority: &ResidentAuthority,
    ) -> Result<Self, ServerError> {
        validate_server_config(&config)?;
        let event_page_limit = EventPageLimit::new(MAX_EVENT_PAGE_LEN).map_err(|_| {
            ServerError::InvalidConfig("SSE event page limit must be within the store cap")
        })?;
        let prepared = prepare_http(&config).await?;
        let project = if let Some(project) = authority.state.project.get() {
            Arc::clone(project)
        } else {
            let _set = authority.state.project.set(Arc::clone(&prepared.project));
            let _root = authority
                .state
                .workflow_root
                .set(prepared.workflow_root.clone());
            Arc::clone(&prepared.project)
        };
        let registry_scope = registry::registry_scope(
            authority.state.workflow_root.get().map(PathBuf::as_path),
            config.workflow_root(),
        )?;
        // The project root the Session door and the cost review hold: its MCP pins are what a
        // compile that names no observed world judges an `mcp:` step on.
        let project_root = (authority.state.workflow_root.get().cloned())
            .unwrap_or_else(|| config.workflow_root().to_path_buf());
        let native = match config.native_authoring() {
            Some(seat) => Some(Arc::new(
                compile::Seat::open(seat)
                    .map_err(ServerError::NativeAuthoring)?
                    .with_project(project_root),
            )),
            None => None,
        };
        let listener = TcpListener::bind(config.bind())
            .await
            .map_err(|error| ServerError::Listener(error.kind()))?;
        let standing = authority.state.backend.standing_cost_policy();
        let cost_policy = standing.is_some();
        let cost_review = config.cost_review().then(|| {
            let root = authority.state.workflow_root.get().cloned();
            let root = root.unwrap_or_else(|| config.workflow_root().to_path_buf());
            let ceiling = authority.state.limits.default_max_cost_usd();
            cost_review::Door::open(root, ceiling, standing)
        });
        let sessions = config.sessions().then(|| {
            let root = authority.state.workflow_root.get().cloned();
            root.unwrap_or_else(|| config.workflow_root().to_path_buf())
        });
        // A Session's runs are this server's jobs: its door reaches the state it is part of.
        let state = Arc::new_cyclic(|state| AppState {
            #[cfg(test)]
            before_named_capture: Arc::default(),
            #[cfg(test)]
            before_compile: Arc::default(),
            compile_slots: Arc::new(Semaphore::new(
                authority.state.limits.max_compile_requests(),
            )),
            artifacts: artifacts::Door::default(),
            access_offers: access_offer::Door::default(),
            native,
            token: prepared.token,
            store: authority.state.store.clone(),
            journal_dir: authority.state.backend.trace_journal_dir(),
            project,
            registry: Arc::clone(&prepared.project),
            registry_scope,
            service: authority.state.service,
            coordinator: authority.coordinator.clone(),
            limits: authority.state.limits,
            snapshot_limits: authority.state.snapshot_limits,
            sse_slots: Arc::new(Semaphore::new(authority.state.limits.max_sse_clients())),
            event_page_limit,
            schedules: Arc::clone(&authority.state.schedules),
            schedule_wake: Arc::clone(&authority.state.schedule_wake),
            project_refusals: Arc::clone(&authority.state.project_refusals),
            last_good_project: Arc::clone(&authority.state.last_good_project),
            project_load_finding: Arc::clone(&authority.state.project_load_finding),
            fire_refusals: Arc::clone(&authority.state.fire_refusals),
            clock: Arc::clone(&authority.state.clock),
            cancellations: Arc::clone(&authority.state.cancellations),
            cost_review,
            cost_policy,
            sessions: sessions.map(|root| Arc::new(session::open(root, state.clone()))),
            retry_judge: Arc::clone(&authority.state.retry_judge),
        });
        Ok(Self { listener, state })
    }

    /// Return the actual socket address, including an ephemeral port.
    ///
    /// # Errors
    /// Returns a listener error when the bound socket cannot report its
    /// address.
    pub fn local_addr(&self) -> Result<SocketAddr, ServerError> {
        self.listener
            .local_addr()
            .map_err(|error| ServerError::Listener(error.kind()))
    }

    /// Render the operator-facing readiness line for this bound listener.
    ///
    /// # Errors
    /// Returns a listener error when the socket cannot report its address.
    pub fn listen_line(&self) -> Result<String, ServerError> {
        self.local_addr().map(listen_line)
    }
}

/// Parse a CLI bind string and serve until `shutdown` resolves.
///
/// # Errors
/// Returns the same typed failures as [`ResidentAuthority::open`],
/// [`BoundServer::attach`], and [`ResidentAuthority::serve_with_http`].
#[allow(clippy::disallowed_macros, clippy::print_stderr)]
pub async fn serve_http(
    bind: &str,
    workflow_root: impl AsRef<Path>,
    state_root: impl AsRef<Path>,
    token_file: impl AsRef<Path>,
    allow_remote: bool,
    backend: Arc<dyn ExecutionBackend>,
    shutdown: impl Future<Output = ()>,
) -> Result<(), ServerError> {
    let bind = bind
        .parse()
        .map_err(|_| ServerError::InvalidConfig("bind address is invalid"))?;
    let config = ServerConfig::new(bind, workflow_root.as_ref(), token_file.as_ref())
        .with_allow_remote(allow_remote);
    serve_resident(
        ResidentConfig::new(state_root.as_ref()),
        Some(config),
        backend,
        shutdown,
    )
    .await
}

struct PreparedAuthority {
    store: Arc<JobStore>,
    incarnation: crate::ServerIncarnation,
    schedules: ScheduleStore,
    project: Option<Arc<OwnedDir>>,
}

struct PreparedHttp {
    token: BearerToken,
    workflow_root: PathBuf,
    project: Arc<OwnedDir>,
}

async fn prepare_authority(
    config: &ResidentConfig,
    judge: Arc<retry::LostRunJudge>,
) -> Result<PreparedAuthority, ServerError> {
    let state_root = config.state_root().to_owned();
    let workflow_root = config.workflow_root().map(Path::to_owned);
    let clock = Arc::clone(config.clock());
    let retention = config.limits().job_retention();
    tokio::task::spawn_blocking(move || {
        ensure_state_root(&state_root)?;
        let store = JobStore::open_fail_fast(&state_root)?.with_clock(clock);
        let store = Arc::new(store.with_retention(retention));
        let schedules = ScheduleStore::open(&state_root).map_err(ServerError::ScheduleStore)?;
        let project = workflow_root
            .map(|root| {
                OwnedDir::open(&root)
                    .map(Arc::new)
                    .map_err(|error| ServerError::WorkflowRoot(error.kind()))
            })
            .transpose()?;
        let incarnation = store.claim_server_incarnation()?;
        // ADR-132 · the freeze audit: the stamps are written AFTER the
        // server lease is held — a second start that loses the lease never
        // rewrites the live resident's writer, and a newer protocol's stamp
        // never lands beside an older resident still serving.
        store.stamp_writer_as_resident()?;
        schedules
            .stamp_writer_as_resident()
            .map_err(ServerError::ScheduleStore)?;
        store.settle_lost_jobs(&incarnation, judge.as_ref())?;
        // After the interruptions are dated: a job this start just settled is new.
        store.evict_expired()?;
        Ok(PreparedAuthority {
            store,
            incarnation,
            schedules,
            project,
        })
    })
    .await
    .map_err(|_| ServerError::BlockingTask)?
}

async fn prepare_http(config: &ServerConfig) -> Result<PreparedHttp, ServerError> {
    let token_file = config.token_file().to_owned();
    let workflow_root = config.workflow_root().to_owned();
    tokio::task::spawn_blocking(move || {
        let token = BearerToken::from_file(&token_file)?;
        let project = Arc::new(
            OwnedDir::open(&workflow_root)
                .map_err(|error| ServerError::WorkflowRoot(error.kind()))?,
        );
        Ok(PreparedHttp {
            token,
            workflow_root,
            project,
        })
    })
    .await
    .map_err(|_| ServerError::BlockingTask)?
}

fn validate_resident_config(config: &ResidentConfig) -> Result<(), ServerError> {
    if !config.limits().valid() {
        return Err(ServerError::InvalidConfig(
            "all size, timeout, concurrency, queue, connection, sse, and header ceilings must be non-zero, and the default budget ceiling must be finite and non-negative",
        ));
    }
    if !config.limits().job_retention().valid() {
        return Err(ServerError::InvalidConfig(
            "a job retention window must be at least one minute",
        ));
    }
    if config.limits().max_body_bytes() > crate::MAX_ENCODED_EXECUTION_SNAPSHOT_BYTES {
        return Err(ServerError::InvalidConfig(
            "request body ceiling exceeds the durable encoded-snapshot ceiling",
        ));
    }
    Ok(())
}

fn validate_server_config(config: &ServerConfig) -> Result<(), ServerError> {
    if !config.bind().ip().is_loopback() && !config.allow_remote() {
        return Err(ServerError::InvalidConfig(
            "a non-loopback bind requires explicit remote acknowledgement",
        ));
    }
    Ok(())
}

fn ensure_state_root(path: &Path) -> Result<(), ServerError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt as _;
        let mut builder = std::fs::DirBuilder::new();
        builder.recursive(true).mode(0o700);
        match builder.create(path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => Ok(()),
            Err(error) => Err(crate::JobStoreError::Io(error.kind()).into()),
        }
    }
    #[cfg(not(unix))]
    {
        std::fs::create_dir_all(path).map_err(|error| crate::JobStoreError::Io(error.kind()).into())
    }
}

async fn run_authority_until<F>(
    authority: ResidentAuthority,
    shutdown: F,
) -> Result<(), ServerError>
where
    F: Future<Output = ()>,
{
    let (schedule_stop, schedule_receiver) = tokio::sync::watch::channel(false);
    let mut schedule_task = tokio::spawn(scheduler::run(
        Arc::clone(&authority.state),
        schedule_receiver,
    ));
    let mut schedule_done = false;
    let mut executions = JoinSet::new();
    let mut fatal = None;
    tokio::pin!(shutdown);

    loop {
        tokio::select! {
            () = &mut shutdown => break,
            dispatched = authority.jobs.next(),
                if executions.len() < authority.state.limits.max_concurrent_jobs() => {
                if let Some(dispatched) = dispatched {
                    executions.spawn(run_dispatched(Arc::clone(&authority.state), dispatched));
                }
            }
            joined = executions.join_next(), if !executions.is_empty() => {
                if let Some(joined) = joined
                    && let Err(error) = execution_result(joined) {
                    fatal = Some(error);
                    break;
                }
            }
            schedule = &mut schedule_task => {
                fatal = Some(schedule_failure(schedule));
                schedule_done = true;
                break;
            }
        }
    }

    if !schedule_done {
        let _ = schedule_stop.send(true);
    }
    let schedule_task = (!schedule_done).then_some(schedule_task);
    finish_authority(authority, executions, fatal, schedule_task).await
}

async fn run_authority_with_http<F>(
    authority: ResidentAuthority,
    server: BoundServer,
    shutdown: F,
) -> Result<(), ServerError>
where
    F: Future<Output = ()>,
{
    let (schedule_stop, schedule_receiver) = tokio::sync::watch::channel(false);
    let mut schedule_task = tokio::spawn(scheduler::run(
        Arc::clone(&authority.state),
        schedule_receiver,
    ));
    let mut schedule_done = false;
    let listener = server.listener;
    let http_state = server.state;
    let mut connections = JoinSet::new();
    let mut executions = JoinSet::new();
    let mut fatal = None;
    tokio::pin!(shutdown);

    loop {
        tokio::select! {
            () = &mut shutdown => break,
            accepted = listener.accept(),
                if connections.len() < http_state.limits.max_connections() => {
                match accepted {
                    Ok((stream, _)) => {
                        connections.spawn(serve_connection(stream, Arc::clone(&http_state)));
                    }
                    Err(error) => {
                        fatal = Some(ServerError::Listener(error.kind()));
                        break;
                    }
                }
            }
            dispatched = authority.jobs.next(),
                if executions.len() < authority.state.limits.max_concurrent_jobs() => {
                if let Some(dispatched) = dispatched {
                    executions.spawn(run_dispatched(Arc::clone(&authority.state), dispatched));
                }
            }
            joined = executions.join_next(), if !executions.is_empty() => {
                if let Some(joined) = joined
                    && let Err(error) = execution_result(joined) {
                    fatal = Some(error);
                    break;
                }
            }
            _ = connections.join_next(), if !connections.is_empty() => {}
            schedule = &mut schedule_task => {
                fatal = Some(schedule_failure(schedule));
                schedule_done = true;
                break;
            }
        }
    }

    drop(listener);
    connections.abort_all();
    while connections.join_next().await.is_some() {}
    // Native authoring rounds stop with the server and settle before it returns (S19).
    let native = compile::settle(&http_state, authority.state.limits.shutdown_grace()).await;
    if !schedule_done {
        let _ = schedule_stop.send(true);
    }
    let schedule_task = (!schedule_done).then_some(schedule_task);
    finish_authority(authority, executions, fatal, schedule_task)
        .await
        .and(native)
}

fn schedule_failure(
    result: Result<Result<(), ServerError>, tokio::task::JoinError>,
) -> ServerError {
    match result {
        Ok(Err(error)) => error,
        Ok(Ok(())) | Err(_) => ServerError::ExecutionTask,
    }
}

fn combine_schedule_result(
    authority: Result<(), ServerError>,
    schedule: Result<Result<(), ServerError>, tokio::task::JoinError>,
) -> Result<(), ServerError> {
    match authority {
        Err(error) => Err(error),
        Ok(()) => schedule.map_err(|_| ServerError::ExecutionTask)?,
    }
}

async fn finish_authority(
    mut authority: ResidentAuthority,
    mut executions: JoinSet<Result<(), ServerError>>,
    fatal: Option<ServerError>,
    schedule_task: Option<tokio::task::JoinHandle<Result<(), ServerError>>>,
) -> Result<(), ServerError> {
    authority.jobs.close();
    if fatal.is_some() {
        authority.state.store.begin_stop();
        executions.abort_all();
    }
    let grace = authority.state.limits.shutdown_grace();
    let result = if let Some(error) = fatal {
        while executions.join_next().await.is_some() {}
        match authority.state.store.settle_interrupted().await {
            Ok(_) => Err(error),
            Err(settlement) => Err(settlement),
        }
    } else if let Ok(result) =
        tokio::time::timeout(grace, drain_authority(&mut authority, &mut executions)).await
    {
        if let Some(error) = result.err() {
            match authority.state.store.settle_interrupted().await {
                Ok(_) => Err(error),
                Err(settlement) => Err(settlement),
            }
        } else {
            Ok(())
        }
    } else {
        // Past the grace the resident drops its runs. Each one lost its
        // owner: the retry policy decides whether its job is started again
        // by the next incarnation (ADR-156).
        authority.state.store.begin_stop();
        executions.abort_all();
        while executions.join_next().await.is_some() {}
        match authority.state.store.settle_interrupted().await {
            Ok(_) => Err(ServerError::ShutdownTimeout),
            Err(settlement) => Err(settlement),
        }
    };
    let schedule_result = match schedule_task {
        Some(task) => {
            #[cfg(test)]
            authority
                .state
                .store
                .shutdown_test_probe()
                .mark_phase(store::ShutdownPhase::SchedulerJoin);
            Some(task.await)
        }
        None => None,
    };
    let actor_shutdown = match authority.store_actor.take() {
        Some(actor) => actor.shutdown().await,
        None => Err(ServerError::BlockingTask),
    };
    let authority_result = match result {
        Err(error) => Err(error),
        Ok(()) => actor_shutdown,
    };
    match schedule_result {
        Some(schedule) => combine_schedule_result(authority_result, schedule),
        None => authority_result,
    }
}

async fn drain_authority(
    authority: &mut ResidentAuthority,
    executions: &mut JoinSet<Result<(), ServerError>>,
) -> Result<(), ServerError> {
    let mut failure = None;
    let mut queue_drained = false;
    loop {
        if executions.is_empty() && queue_drained {
            return failure.map_or(Ok(()), Err);
        }
        tokio::select! {
            dispatched = authority.jobs.next(),
                if !queue_drained
                    && executions.len() < authority.state.limits.max_concurrent_jobs() => {
                match dispatched {
                    Some(dispatched) => {
                        executions.spawn(run_dispatched(Arc::clone(&authority.state), dispatched));
                    }
                    None => queue_drained = true,
                }
            }
            joined = executions.join_next(), if !executions.is_empty() => {
                if let Some(joined) = joined
                    && let Err(error) = execution_result(joined) {
                    failure.get_or_insert(error);
                }
            }
        }
    }
}

/// Serve the one request of a connection. A request whose headers do not come within the request
/// timeout ends it, and so does a response its caller stopped reading for a longer time
/// ([`stall::SILENT`]).
async fn serve_connection(stream: TcpStream, state: Arc<AppState>) {
    let timeout = state.limits.request_timeout();
    let stream = stall::WriteStall::new(stream, state.limits.silent_caller());
    let max_headers = state.limits.max_headers();
    let service = service_fn(move |request| route::handle(request, Arc::clone(&state)));
    let mut builder = http1::Builder::new();
    builder
        .timer(TokioTimer::new())
        .header_read_timeout(timeout)
        .max_headers(max_headers)
        .keep_alive(false);
    let _result = builder
        .serve_connection(TokioIo::new(stream), service)
        .await;
}

/// Run one dispatched job. Its owner's running count is held until the run
/// ends, however it ends.
async fn run_dispatched(
    state: Arc<AuthorityState>,
    dispatched: fair_queue::Dispatched<ExecutionTask>,
) -> Result<(), ServerError> {
    let _running = dispatched.running;
    Box::pin(run_job(state, dispatched.task)).await
}

async fn run_job(state: Arc<AuthorityState>, mut task: ExecutionTask) -> Result<(), ServerError> {
    // A reviewed job's first run takes its captured world and cost authority;
    // a duplicate never runs it. Leaving early drops (settles) the authority.
    let claim = state.reviewed.claim(task.id.as_str());
    if matches!(claim, cost_review::Claim::Duplicate) {
        return Ok(());
    }
    // Boxed: the claimed run holds a whole admitted execution (its access requirement among
    // it), past clippy's future-size bound for a stack frame.
    let settled = Box::pin(run_claimed(&state, &mut task, claim)).await;
    state.reviewed.release(task.id.as_str());
    settled
}

async fn run_claimed(
    state: &Arc<AuthorityState>,
    task: &mut ExecutionTask,
    claim: cost_review::Claim,
) -> Result<(), ServerError> {
    // Replays can leave duplicate queue entries after the owner settles.
    // For a job the store still holds this is only a read-avoidance
    // optimization: the durable claim and queued-only refusal below still
    // arbitrate concurrent transitions. A job the store no longer holds was
    // settled and then forgotten by retention: its entry runs nothing, and
    // must end here, since refusing an absent job is an error.
    let expected = if task.prestarted {
        JobStatus::Running
    } else {
        JobStatus::Queued
    };
    if state
        .store
        .execution_status(task.id.clone())
        .await?
        .is_none_or(|status| status != expected)
    {
        return Ok(());
    }
    let (session, authority) = match claim {
        cost_review::Claim::Owned(held) => {
            let (session, authority) = *held;
            (session, Some(authority))
        }
        _ => match admit_task(state, task).await {
            Ok(admitted) => (state.service.begin(admitted), None),
            Err(error) => return refuse_admission(state, task, error.as_ref()).await,
        },
    };
    let record = state
        .store
        .get(task.id.clone())
        .await?
        .ok_or_else(|| crate::JobStoreError::JobNotFound(task.id.clone()))?;
    // A ceiling the job's requester bound restricts the task's, never widens it: on admission,
    // replay and restart alike. One ceiling covers every attempt of the job: a later attempt
    // runs under what the earlier ones left (ADR-156).
    let max_cost_usd = match retry::attempt_ceiling(task.max_cost_usd, &record) {
        Ok(ceiling) => ceiling,
        Err(refusal) => return retry::refuse_attempt(state, task, refusal).await,
    };
    let resumes = retry::resumes(&record);
    let inputs = record.inputs;
    let mut guard = RunningGuard::new(state.store.clone(), task.id.clone(), task.prestarted);
    if !task.prestarted && !start_running(&mut guard, session.context()).await? {
        return Ok(());
    }
    // Only the claimed execution may retire its cancellation registration
    // or interrupt its job on drop. A duplicate owns neither resource.
    let (_registration, cancel) =
        CancellationRegistration::new(Arc::clone(&state.cancellations), task.id.clone());
    settle_disposition(
        state,
        &mut guard,
        (session, authority),
        task.origin.clone(),
        max_cost_usd,
        (task.access_pin.take(), resumes),
        inputs,
        cancel,
    )
    .await
}

/// A queued job whose world cannot be readmitted fails with the capture's
/// diagnosis; a job another transition already moved stays as it is.
async fn refuse_admission(
    state: &AuthorityState,
    task: &ExecutionTask,
    error: Option<&nika_execution::ExecutionError>,
) -> Result<(), ServerError> {
    let (code, message) = match error {
        Some(error) => diagnose_capture(error),
        None => (
            "admission_refused".to_owned(),
            "workflow world could not be readmitted".to_owned(),
        ),
    };
    refuse_queued_job(state, task, &code, &message).await
}

/// Fail a queued job before it runs, with the event's `code` and `message`.
/// A job another transition already moved stays as it is.
async fn refuse_queued_job(
    state: &AuthorityState,
    task: &ExecutionTask,
    code: &str,
    message: &str,
) -> Result<(), ServerError> {
    let refused = state
        .store
        .refuse_queued(
            task.id.clone(),
            json!({
                "kind": crate::JobEventKind::Refused,
                "status": JobStatus::Failed,
                "code": code,
                "message": message
            }),
        )
        .await;
    match refused {
        Ok(_) => Ok(()),
        Err(ServerError::JobStore(crate::JobStoreError::IllegalTransition { from, .. }))
            if from != JobStatus::Queued =>
        {
            Ok(())
        }
        Err(error) => Err(error),
    }
}

async fn admit_task(
    state: &AuthorityState,
    task: &mut ExecutionTask,
) -> Result<nika_execution::AdmittedExecution, Option<nika_execution::ExecutionError>> {
    if let Some(admitted) = task.admitted.take() {
        return Ok(admitted);
    }
    admit_workflow(state, task).await
}

async fn start_running(
    guard: &mut RunningGuard,
    admitted: ExecutionContext<'_>,
) -> Result<bool, ServerError> {
    match guard
        .store
        .start_execution_reliable(
            guard.id.clone(),
            admitted.execution_id().to_string(),
            admitted.trace_id().to_string(),
            admitted.snapshot().digest().to_owned(),
            json!({"kind": crate::JobEventKind::Started, "status": JobStatus::Running}),
        )
        .await
    {
        Ok(_) => {
            guard.armed = true;
            Ok(true)
        }
        Err(ServerError::JobStore(crate::JobStoreError::IllegalTransition { .. })) => {
            guard.disarm();
            Ok(false)
        }
        Err(error) => Err(error),
    }
}

/// The resident's host boundary for endpoint configuration. Admission reads
/// no harness authentication or model listing and performs no inference.
fn admission_probes() -> Vec<nika_providers::probe::ProviderProbe> {
    nika_service_execution::access::provider_probes_env()
}

async fn admit_workflow(
    state: &AuthorityState,
    task: &ExecutionTask,
) -> Result<nika_execution::AdmittedExecution, Option<nika_execution::ExecutionError>> {
    let encoded = state
        .store
        .load_world(task.id.clone())
        .await
        .map_err(|_| None)?;
    let service = state.service;
    let limits = state.snapshot_limits;
    let admission = tokio::task::spawn_blocking(move || {
        let snapshot = nika_execution::ExecutionSnapshot::decode_with_limits(&encoded, limits)?;
        service.readmit_snapshot_with_model_override_over(snapshot, None, &admission_probes())
    })
    .await
    .map_err(|_| None)?;
    admission.map_err(Some)
}

/// How long a cancelled run may take to reach its wave boundary and settle
/// with terminal frames before the resident drops it (#1353).
const CANCEL_GRACE: std::time::Duration = std::time::Duration::from_secs(5);

/// The backend's future for one run: a reviewed job under its authority (C6),
/// a scheduled fire told its slot, a new attempt resuming the interrupted
/// one (ADR-156 §3), any other job with its literal inputs and pin under the
/// run's ceiling.
fn execution<'a>(
    backend: &'a dyn ExecutionBackend,
    context: ExecutionContext<'a>,
    (authority, max_cost_usd, access_pin): (Option<CostAuthority>, Option<f64>, Option<&str>),
    inputs: &BTreeMap<String, serde_json::Value>,
    (cancel, facts, resumes): (
        &nika_types::cancel::CancelCtx,
        Option<nika_runtime::RunFacts>,
        Option<(&str, &str)>,
    ),
) -> Pin<Box<dyn Future<Output = ExecutionOutcome> + Send + 'a>> {
    match (authority, facts, resumes) {
        (None, None, Some(interrupted)) => backend.execute_resumed(
            context,
            (max_cost_usd, access_pin),
            inputs,
            cancel.clone(),
            interrupted,
        ),
        // Neither a reviewed job nor a fire is ever started again: a resume
        // of one refuses rather than run it from its first task.
        (_, _, Some(_)) => Box::pin(async {
            ExecutionOutcome::failed(
                "resume_refused",
                "a job admitted through a cost review or fired by a schedule is never resumed",
            )
        }),
        (Some(authority), _, None) => {
            backend.execute_reviewed(context, inputs, cancel.clone(), authority)
        }
        (None, Some(facts), None) => backend.execute_scheduled(
            context,
            (max_cost_usd, access_pin),
            inputs,
            cancel.clone(),
            facts,
        ),
        (None, None, None) => {
            backend.execute_with_inputs(context, max_cost_usd, access_pin, inputs, cancel.clone())
        }
    }
}

async fn settle_disposition(
    state: &AuthorityState,
    guard: &mut RunningGuard,
    (session, authority): (nika_execution::ExecutionSession, Option<CostAuthority>),
    origin: JobOrigin,
    max_cost_usd: Option<f64>,
    (access_pin, resumes): (Option<String>, Option<(String, String)>),
    inputs: BTreeMap<String, serde_json::Value>,
    cancel: nika_types::cancel::CancelCtx,
) -> Result<(), ServerError> {
    let run = (authority, max_cost_usd, access_pin.as_deref());
    let interrupted = resumes
        .as_ref()
        .map(|(execution, trace)| (execution.as_str(), trace.as_str()));
    let execute = execution(
        state.backend.as_ref(),
        session.context(),
        run,
        &inputs,
        (&cancel, origin.run_facts(), interrupted),
    );
    // A cancel signal gives the runtime a grace to reach its next wave
    // boundary and return its result. A signal requests action; only the
    // execution owner can settle it. No returned result means interruption.
    let outcome = tokio::time::timeout(state.limits.execution_timeout(), async {
        tokio::pin!(execute);
        tokio::select! {
            outcome = &mut execute => Some(outcome),
            () = cancel::cancelled(cancel.clone()) => {
                tokio::time::timeout(CANCEL_GRACE, &mut execute).await.ok()
            }
        }
    })
    .await;
    let Ok(Some(outcome)) = outcome else {
        guard.interrupt().await?;
        return Ok(());
    };
    let verdict = session.complete(outcome.disposition());
    // ADR-130 · the job's status is the settlement's state, projected
    // through ONE mapping (the words are the settlement's): the runtime's
    // own settlement when the backend carried it, the disposition's run
    // state otherwise.
    let status = JobStatus::from(outcome.settlement().map_or_else(
        || nika_event::settlement::RunState::from(*verdict.outcome()),
        |settlement| settlement.state,
    ));
    let mut event = terminal_event(status, &outcome);
    let observation_ended = status.is_settled() || status == JobStatus::Paused;
    let receipt = observation_ended
        .then(|| {
            JobReceipt::with_origin(
                guard.id.clone(),
                verdict.execution_id().to_string(),
                verdict.trace_id().to_string(),
                verdict.snapshot_digest().to_owned(),
                outcome.chain_head.clone(),
                origin,
            )
        })
        .transpose()?;
    let outputs = if observation_ended {
        outcome.outputs.clone()
    } else {
        None
    };
    if status == JobStatus::Paused {
        // A pause ends this observation leg, but the job may resume. Bind
        // its evidence to the event so later record changes preserve hashes.
        if let Some(outputs) = outputs {
            event["outputs"] = json!(outputs);
        }
        if let Some(receipt) = receipt {
            event["receipt"] = json!(receipt);
        }
        guard.settle_result(status, event, None, None).await?;
    } else {
        guard.settle_result(status, event, outputs, receipt).await?;
    }
    Ok(())
}

/// The terminal event of a run that returned its result: its status word,
/// the settlement whole, the failure named and the journal evidence. For a
/// Run a standing cost policy admitted, the settlement also says how it was
/// admitted.
fn terminal_event(status: JobStatus, outcome: &ExecutionOutcome) -> serde_json::Value {
    // Preserve the runtime's actual status, including success or failure
    // racing cancellation. The route never writes an active run's result.
    let kind = if status == JobStatus::Cancelled {
        crate::JobEventKind::Cancelled
    } else {
        crate::JobEventKind::Settled
    };
    let mut event = json!({"kind": kind, "status": status});
    // ADR-128 · the settlement rides the terminal event whole (status ·
    // cause · elapsed · tasks · spend · error): the SDK's HTTP door reads
    // it as the CLI's `run_settled` is read, never a refold.
    if let Some(settlement) = outcome.settlement()
        && let Ok(mut value) = serde_json::to_value(settlement)
    {
        // The one member the resident adds beside the runtime's own. A
        // published SDK closes `Job` and `JobEvent` and reads a settlement
        // open, so the admission rides here and never beside it
        // (`openapi::published_sdk_tests`).
        if let (Some(admission), Some(members)) = (&outcome.cost_admission, value.as_object_mut()) {
            members.insert("cost_admission".to_owned(), admission.clone());
        }
        event["settlement"] = value;
    }
    if let Some((code, message)) = outcome.error() {
        event["code"] = json!(code);
        event["message"] = json!(message);
    }
    if let Some(evidence) = outcome.evidence {
        event["evidence"] = json!(evidence);
    }
    event
}

struct RunningGuard {
    store: StoreHandle,
    id: JobId,
    armed: bool,
}

impl RunningGuard {
    fn new(store: StoreHandle, id: JobId, armed: bool) -> Self {
        Self { store, id, armed }
    }

    fn disarm(&mut self) {
        self.armed = false;
    }

    async fn settle_result(
        &mut self,
        status: JobStatus,
        event: serde_json::Value,
        outputs: Option<BTreeMap<String, serde_json::Value>>,
        receipt: Option<JobReceipt>,
    ) -> Result<(), ServerError> {
        self.store
            .settle_with_result_reliable(self.id.clone(), status, event, outputs, receipt)
            .await?;
        self.disarm();
        Ok(())
    }

    async fn interrupt(&mut self) -> Result<(), ServerError> {
        self.store.interrupt(self.id.clone()).await?;
        self.disarm();
        Ok(())
    }
}

impl Drop for RunningGuard {
    fn drop(&mut self) {
        if self.armed {
            self.store.interrupt_detached(self.id.clone());
        }
    }
}

fn execution_result(
    joined: Result<Result<(), ServerError>, tokio::task::JoinError>,
) -> Result<(), ServerError> {
    match joined {
        Ok(Ok(())) => Ok(()),
        Ok(Err(error)) => Err(error),
        Err(_) => Err(ServerError::ExecutionTask),
    }
}

#[cfg(test)]
mod admission_race_tests;
#[cfg(test)]
mod admission_tests;
#[cfg(test)]
mod attribution_tests;
#[cfg(test)]
mod coordinator_tests;
#[cfg(test)]
mod credential_tests;
#[cfg(test)]
mod failure_tests;
#[cfg(test)]
mod fair_admission_tests;
#[cfg(test)]
mod fault_tests;
#[cfg(test)]
mod job_list_tests;
#[cfg(test)]
mod registry_tests;
#[cfg(test)]
mod result_tests;
#[cfg(test)]
mod retention_tests;
#[cfg(test)]
mod retry_effect_tests;
#[cfg(test)]
mod retry_route_tests;
#[cfg(test)]
mod retry_tests;
#[cfg(test)]
mod schedule_inputs_tests;
#[cfg(test)]
mod schedule_manage_tests;
#[cfg(test)]
mod schedule_tests;
#[cfg(test)]
mod test_support;
#[cfg(test)]
mod tests;
