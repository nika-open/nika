// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Shared production execution driver for admitted, byte-owned worlds.
//!
//! The driver is intentionally filesystem-blind. An L4 adapter readmits an
//! owned snapshot through `nika-execution`, then this L3 crate composes both
//! the root runtime and every nested `workflow:` call through the same
//! production composition root.
//!
//! Descended out of `nika-runtime` at the 15k prod-LOC wall (the
//! `nika-proof` / `nika-secret` precedent). It sits at the SAME layer as
//! `nika-runtime` and `nika-execution` and joins them: the runtime owns
//! generic wave-ordered execution, `nika-execution` owns byte admission, and
//! this crate is the ONE driver both the local CLI/ARM surface and the
//! service surface share.

#![forbid(unsafe_code)]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]

use std::collections::BTreeMap;
use std::future::Future;
use std::path::{Component, Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, OnceLock};

use nika_cap::{FileGrants, Lineage};
use nika_event::Event;
use nika_event::settlement::{RunSettlement, RunState};
use nika_event::source_id::{lf_normal_form, sha256_hex};
use nika_execution::{ExecutionContext, ExecutionSnapshot};
use nika_schema::raw::{RawAction, RawWorkflow};
use nika_schema::types::Permits;
use nika_schema::{FileId, ParseMode, ResolvedSkills};
use nika_types::id::{CorrelationId, EventId, ExecutionId, RunId, TraceId};
use nika_types::timestamp::Timestamp;
use serde_json::Value;

use nika_runtime::child::{ChildCall, ChildOutcome, ChildRunRefusal, ChildRunSummary, ChildRunner};
use nika_runtime::compose::{
    ComposeError, ProdRuntime, RuntimeCapabilities, StderrEmitter, fs_boundary_of_permits,
    net_boundary_of_permits, production_runtime_with_emitter,
};
use nika_runtime::{
    EventSink, InputOrigin, RunOutcome, RunSeams, RuntimeConfig, RuntimeError, Stamper, TaskStatus,
};

pub mod access;
mod caller;
mod closure;
pub mod inputs;
pub mod offer;
mod places;
mod public_message;
mod reached;
mod rehearsal;
pub mod run_cost;

use closure::admitted_closure_digests;

pub use nika_providers::ExecutionAccessPlan;
pub use places::{Places, places_of};
pub use public_message::{bounded_message, shortened_message};
pub use reached::{ChildReach, ReachedChild, reached_children};
pub use rehearsal::replay;
pub use rehearsal::{ADMITTED_TOOLS, DeniedEffects, DeniedTally, RehearsalPlanRefusal};
pub use rehearsal::{IsolatedJq, JqBound, JqHelper};

/// Metadata a child trace lane commits into its parent's trace-forest row.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct ChildTraceMetadata {
    trace_id: Option<String>,
    chain_head: Option<String>,
}

impl ChildTraceMetadata {
    /// Construct metadata from a trace identity and chain head.
    #[must_use]
    pub fn new(trace_id: Option<String>, chain_head: Option<String>) -> Self {
        Self {
            trace_id,
            chain_head,
        }
    }

    /// Child trace identity, when the injected trace lane created one.
    #[must_use]
    pub fn trace_id(&self) -> Option<&str> {
        self.trace_id.as_deref()
    }

    /// Child trace chain head, when the injected lane maintains one.
    #[must_use]
    pub fn chain_head(&self) -> Option<&str> {
        self.chain_head.as_deref()
    }
}

/// One child run's injected trace lane.
pub trait ChildTrace {
    /// Event sink driven by the child runtime.
    fn sink(&mut self) -> &mut dyn EventSink;

    /// Metadata committed into the parent after the child settles.
    fn metadata(&self) -> ChildTraceMetadata;
}

/// Factory for child trace lanes.
///
/// CLI and ARM inject the existing `TraceFileSink` adapter. Service execution
/// defaults to a silent lane, so no path or raw event payload is invented at
/// the remote boundary.
pub trait ChildTraceFactory: Send + Sync {
    /// Create one independent trace lane for one nested run.
    fn create(&self) -> Box<dyn ChildTrace>;
}

#[derive(Default)]
struct SilentSink;

impl EventSink for SilentSink {
    fn emit(&mut self, _event: Event) {}
}

struct SilentChildTrace {
    sink: SilentSink,
}

impl ChildTrace for SilentChildTrace {
    fn sink(&mut self) -> &mut dyn EventSink {
        &mut self.sink
    }

    fn metadata(&self) -> ChildTraceMetadata {
        ChildTraceMetadata::default()
    }
}

struct SilentChildTraceFactory;

impl ChildTraceFactory for SilentChildTraceFactory {
    fn create(&self) -> Box<dyn ChildTrace> {
        Box::new(SilentChildTrace { sink: SilentSink })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DriverSurface {
    Service,
    Local,
}

/// Production execution over one readmitted immutable world.
///
/// `new` selects the service-safe surface: builtin log/emit payloads are not
/// copied to stderr, child traces are silent unless explicitly injected, and
/// [`Self::execute`] returns metadata-only events. CLI/ARM use
/// [`Self::for_local_interface`] plus their existing trace factory while
/// sharing every production effect and child-composition decision.
#[non_exhaustive]
pub struct ServiceExecutionDriver {
    snapshot: ExecutionSnapshot,
    root_logical: String,
    root_source: String,
    workflow: RawWorkflow,
    report: nika_check::CheckReport,
    skills: ResolvedSkills,
    execution_id: ExecutionId,
    display_root: PathBuf,
    child_traces: Arc<dyn ChildTraceFactory>,
    surface: DriverSurface,
    child_access_pin: Option<String>,
    /// This machine's probe rows, collected at most once per driver family
    /// (clones and child runners share the cell) and only when a plan can
    /// read them: a pin, or a static model lane in the root or a child.
    access_probes: Arc<OnceLock<Vec<nika_providers::probe::ProviderProbe>>>,
    probe_source: fn() -> Vec<nika_providers::probe::ProviderProbe>,
    /// The Run's inference account a child composes with: the parent's own.
    child_account: Option<nika_providers::InferenceAdmission>,
    /// The host's provider gate: a child's calls count against the same cap.
    child_gate: Option<Arc<dyn nika_providers::ProviderCallGate>>,
    /// The Run's write-origins ledger: a child tells it which files it wrote.
    child_origins: Option<Arc<nika_runtime::WriteOrigins>>,
    /// The project's connections the admission checked under (ADR-157): the run binds them,
    /// and a task-scoped cone is checked under them too.
    connections: nika_check::ConnectionMap,
    /// The root project's credential stores (ADR-157): withheld from every file builtin and
    /// every declared secret of this run and of its children, which keep the root's.
    withheld: nika_runtime::connections::WithheldStores,
    /// The door's roots, whose project and MCP files the root run may not change
    /// (`Runtime::with_guarded_roots`). A child run is given none: a child's change to a
    /// file the root run guards fails the root run.
    guard_roots: Vec<PathBuf>,
    /// The operator's home every run of the driver reads (`Runtime::with_guard_home`): its exec
    /// jail binds `~/` from it, its write grants are judged against its `~/.nika`, and the root
    /// run keeps its holds there. `HOME` when the driver is built ([`operator_home`]).
    guard_home: Option<nika_runtime::guard_ledger::GuardHome>,
    /// The roots the root run's jails leave the state folder of, and why its listing was
    /// refused if it was: a child carries both, over the listing it reads again.
    parent_state_roots: (Vec<PathBuf>, Option<String>),
    /// What each file that called this driver's workflow grants, the root's first: a child is
    /// judged against every one of them, on the place a path leads to. Empty for the root.
    callers: Vec<FileGrants>,
}

/// The operator's home a driver reads when it is built: `HOME`.
#[cfg(not(test))]
fn operator_home() -> Option<nika_runtime::guard_ledger::GuardHome> {
    nika_runtime::guard_ledger::GuardHome::from_env()
}

/// A unit test's driver reads one scratch home of its test process instead, so no test reads or
/// writes the operator's own.
/// The places of the operator's engine folder a run's file builtins never reach. An absent
/// `~/.nika` (a first run on the machine) is reserved at its spelling, so nothing is made under
/// it, and a link whose folder does not exist yet at that folder's place too. A link that cannot
/// be read, or followed to its folder, leaves that folder unknown: the root of the file system
/// is reserved then, and the run reaches no file until `~/.nika` is fixed.
fn reserved_engine_places(
    home: Option<&nika_runtime::guard_ledger::GuardHome>,
) -> Vec<std::path::PathBuf> {
    let Some(home) = home else {
        return Vec::new();
    };
    home.engine_places()
        .unwrap_or_else(|_| vec![std::path::PathBuf::from("/")])
}

#[cfg(test)]
fn operator_home() -> Option<nika_runtime::guard_ledger::GuardHome> {
    static HOME: OnceLock<Option<tempfile::TempDir>> = OnceLock::new();
    let home = HOME.get_or_init(|| tempfile::tempdir().ok());
    (home.as_ref()).and_then(|home| nika_runtime::guard_ledger::GuardHome::at(home.path()))
}

impl std::fmt::Debug for ServiceExecutionDriver {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ServiceExecutionDriver")
            .field("root", &self.root_logical)
            .field("root_bytes", &self.root_source.len())
            .field("surface", &self.surface)
            .finish_non_exhaustive()
    }
}

impl Clone for ServiceExecutionDriver {
    fn clone(&self) -> Self {
        Self {
            snapshot: self.snapshot.clone(),
            root_logical: self.root_logical.clone(),
            root_source: self.root_source.clone(),
            workflow: self.workflow.clone(),
            report: self.report.clone(),
            skills: self.skills.clone(),
            execution_id: self.execution_id,
            display_root: self.display_root.clone(),
            child_traces: Arc::clone(&self.child_traces),
            surface: self.surface,
            child_access_pin: self.child_access_pin.clone(),
            access_probes: Arc::clone(&self.access_probes),
            probe_source: self.probe_source,
            child_account: self.child_account.clone(),
            child_gate: self.child_gate.clone(),
            child_origins: self.child_origins.clone(),
            connections: self.connections.clone(),
            withheld: self.withheld.clone(),
            guard_roots: self.guard_roots.clone(),
            guard_home: self.guard_home.clone(),
            parent_state_roots: self.parent_state_roots.clone(),
            callers: self.callers.clone(),
        }
    }
}

impl ServiceExecutionDriver {
    /// Construct the service-safe driver from a readmitted execution context.
    ///
    /// The context is the unforgeable authority joining snapshot bytes, parsed
    /// workflow, check report, resolved skills, and execution identity. No
    /// independently parsed workflow or report is accepted by this driver.
    /// Returns `None` only if an internal admission invariant lost the root
    /// unit; no fallback reader is accepted.
    #[must_use]
    pub fn new(context: ExecutionContext<'_>, display_root: impl Into<PathBuf>) -> Option<Self> {
        Self::with_surface(context, display_root.into(), DriverSurface::Service)
    }

    /// Construct the local CLI/ARM surface over the same L3 driver.
    ///
    /// Local production keeps the existing stderr `nika:log`/`nika:emit`
    /// behavior. All definition reads and child composition remain identical
    /// to [`Self::new`].
    #[must_use]
    pub fn for_local_interface(
        context: ExecutionContext<'_>,
        display_root: impl Into<PathBuf>,
    ) -> Option<Self> {
        Self::with_surface(context, display_root.into(), DriverSurface::Local)
    }

    fn with_surface(
        context: ExecutionContext<'_>,
        display_root: PathBuf,
        surface: DriverSurface,
    ) -> Option<Self> {
        let snapshot = context.snapshot().clone();
        let root_logical = snapshot.root().to_owned();
        let root_source = snapshot.text(&root_logical)?.to_owned();
        let workflow = context.workflow().clone();
        let mut report = context.check().clone();
        stamp_workflow_semantic(&workflow, &mut report);
        // ADR-157 · the ONE place a door's withheld stores resolve: every project file up from
        // each root the run reads against. The same roots name the files the root run guards.
        let guard_roots = door_roots(&display_root, &root_logical, surface);
        let roots: Vec<&Path> = guard_roots.iter().map(PathBuf::as_path).collect();
        let withheld =
            nika_runtime::connections::WithheldStores::for_run(context.connections(), &roots);
        Some(Self {
            snapshot,
            root_logical,
            root_source,
            workflow,
            report,
            skills: context.skills().clone(),
            execution_id: context.execution_id(),
            display_root,
            child_traces: Arc::new(SilentChildTraceFactory),
            surface,
            child_access_pin: None,
            access_probes: Arc::new(OnceLock::new()),
            probe_source: access::access_probes_env,
            child_account: None,
            child_gate: None,
            child_origins: None,
            withheld,
            connections: context.connections().clone(),
            guard_roots,
            guard_home: operator_home(),
            parent_state_roots: (Vec::new(), None),
            callers: Vec::new(),
        })
    }

    /// The operator's home every run of the driver reads (`Runtime::with_guard_home`) in place of
    /// `HOME`, read when the driver was built: an embedder's own, or `None` to keep and read no
    /// hold (its runs' jails and write grants then read `HOME`).
    #[must_use]
    pub fn with_guard_home(mut self, home: Option<nika_runtime::guard_ledger::GuardHome>) -> Self {
        self.guard_home = home;
        self
    }

    /// The operator's home the driver's runs read, `None` when they keep no hold.
    #[must_use]
    pub const fn guard_home(&self) -> Option<&nika_runtime::guard_ledger::GuardHome> {
        self.guard_home.as_ref()
    }

    /// Withhold also the stores of every project file up from `roots` (ADR-157): a room passes
    /// the observed project it was copied from, whose stores its own folder cannot see.
    #[must_use]
    pub fn withholding_around(mut self, roots: &[&Path]) -> Self {
        let mut stores = nika_runtime::connections::WithheldStores::around(roots);
        stores.extend(self.withheld);
        self.withheld = stores;
        self
    }

    /// Inject the local interface's child trace implementation.
    #[must_use]
    pub fn with_child_trace_factory(mut self, factory: Arc<dyn ChildTraceFactory>) -> Self {
        self.child_traces = factory;
        self
    }

    /// Restrict the admitted program to one task's ancestor cone.
    ///
    /// The cone and its fresh report are derived internally from the workflow
    /// admitted with this driver's snapshot. Callers can select a task but
    /// cannot inject a replacement graph or report. The cone is checked
    /// composed over the same captured units as the admission, so the child
    /// calls it keeps stay resolved: the run's trust gate counts a call its
    /// report did not resolve as untrusted.
    ///
    /// # Errors
    ///
    /// Returns the existing task-scope refusal when `target` is unknown.
    pub fn with_task_scope(mut self, target: Option<&str>) -> Result<Self, String> {
        let Some(target) = target else {
            return Ok(self);
        };
        self.workflow = nika_runtime::scope_to_task(self.workflow, target)?;
        self.recheck();
        Ok(self)
    }

    /// Restrict the admitted program to the tasks `kept` names, in its own order, for a rehearsal
    /// of the part of a candidate that needs no denied effect. The part and its fresh report are
    /// derived here as [`Self::with_task_scope`] derives a cone: this narrows what the admission
    /// gave and can add nothing. Workflow `outputs:` drop, as they may read a task left out. The
    /// caller keeps no task that depends on one it leaves out: nothing here says so, and only the
    /// check at launch then refuses the part.
    #[must_use]
    pub fn with_part(mut self, kept: &[String]) -> Self {
        (self.workflow.tasks).retain(|task| kept.contains(&task.value.id.value));
        self.workflow.outputs.clear();
        self.recheck();
        self
    }

    /// The report of the narrowed program, checked composed over the admission's own units.
    fn recheck(&mut self) {
        let snapshot = &self.snapshot;
        let mut reader = |path: &str| {
            snapshot
                .text(path)
                .map(str::to_owned)
                .ok_or_else(|| format!("captured world has no unit `{path}`"))
        };
        self.report = nika_check::check_composed_connected(
            &self.workflow,
            &self.root_logical,
            &mut reader,
            &self.connections,
        );
        stamp_workflow_semantic(&self.workflow, &mut self.report);
    }

    /// Parsed workflow derived from the owned readmitted root bytes.
    #[must_use]
    pub const fn workflow(&self) -> &RawWorkflow {
        &self.workflow
    }

    /// Check report derived from the same admitted workflow.
    #[must_use]
    pub const fn report(&self) -> &nika_check::CheckReport {
        &self.report
    }

    /// Skills resolved from the same readmitted snapshot.
    #[must_use]
    pub const fn skills(&self) -> &ResolvedSkills {
        &self.skills
    }

    /// The root the run's file builtins resolve paths against: the project for a service, the
    /// current directory for a local run. A standing consent inventory is taken there too.
    #[must_use]
    pub fn sandbox_root(&self) -> std::path::PathBuf {
        match self.surface {
            DriverSurface::Service => self.display_root.clone(),
            DriverSurface::Local => std::env::current_dir().unwrap_or_default(),
        }
    }

    /// The root project's credential stores (ADR-157), withheld from every file builtin and
    /// from a standing consent inventory.
    #[must_use]
    pub fn withheld(&self) -> &nika_runtime::connections::WithheldStores {
        &self.withheld
    }

    /// Every child workflow the admitted root may reach, read from the captured world, with the
    /// route down to it and how the run reaches it (#2424): what a run judges each child's seat
    /// on before its first task. The run binds `inputs`, and serves the tasks `served` from the
    /// journal it resumes.
    #[must_use]
    pub fn reached_children(
        &self,
        inputs: &BTreeMap<String, serde_json::Value>,
        served: &std::collections::BTreeSet<String>,
    ) -> Vec<ReachedChild> {
        let snapshot = &self.snapshot;
        let mut reader = |path: &str| {
            snapshot
                .text(path)
                .map(str::to_owned)
                .ok_or_else(|| format!("captured world has no unit `{path}`"))
        };
        let known = nika_runtime::KnownValues::of_run(&self.workflow, inputs);
        reached::reached_with(
            &self.workflow,
            &self.root_logical,
            &mut reader,
            &known,
            served,
        )
    }

    /// This machine's access rows, asked once per driver and shared with the plans it resolves.
    #[must_use]
    pub fn access_probes(&self) -> &[nika_providers::probe::ProviderProbe] {
        self.access_probes.get_or_init(self.probe_source)
    }

    /// Exact root source owned by the readmitted snapshot.
    #[must_use]
    pub fn root_source(&self) -> &str {
        &self.root_source
    }

    /// Execution identity minted by snapshot readmission.
    #[must_use]
    pub const fn execution_id(&self) -> ExecutionId {
        self.execution_id
    }

    /// Compose the real production runtime plus snapshot-backed child runner.
    ///
    /// Before calling [`AuthorizedRuntime::run`], attach a frozen plan with
    /// [`AuthorizedRuntime::with_access_plan`], resolved for the same effective
    /// model override and access pin via [`Self::resolve_access_plan`]. Even a
    /// workflow with no model needs an attached plan (its lane map is empty).
    /// [`Self::execute`] supplies this step when the caller omits a plan.
    ///
    /// # Errors
    ///
    /// Returns [`ComposeError`] when the production HTTP or sandbox seams
    /// cannot be built under the workflow's declared capabilities.
    pub fn compose(&self, default_model: &str) -> Result<AuthorizedRuntime, ComposeError> {
        self.compose_configured(default_model, None)
    }

    /// Compose using a host-bound inference account; does not change execution grants.
    /// Library/service hosts remain responsible for actual cap evidence and fresh review.
    /// # Errors
    /// Production composition failures.
    pub fn compose_with_config(
        &self,
        default_model: &str,
        config: nika_runtime::RuntimeConfig,
    ) -> Result<AuthorizedRuntime, ComposeError> {
        self.compose_configured(default_model, Some(config))
    }

    fn compose_configured(
        &self,
        default_model: &str,
        config: Option<nika_runtime::RuntimeConfig>,
    ) -> Result<AuthorizedRuntime, ComposeError> {
        let caps = nika_runtime::compose::capabilities_of(&self.workflow);
        let run = self.workflow.run.as_ref().map(|run| &run.value);
        // Children of this Run compose with its account: one Run, one account.
        let mut runner = self.clone();
        runner.child_account = config.as_ref().and_then(|c| c.inference_admission.clone());
        runner.child_gate = config.as_ref().and_then(|c| c.provider_gate.clone());
        runner.child_origins = config.as_ref().and_then(|c| c.write_origins.clone());
        let config = self.with_state_record(config);
        if let Some(config) = &config {
            let refused = config.state_roots_refused.clone();
            runner.parent_state_roots = (config.state_roots.clone(), refused);
        }
        let runtime = self.base_runtime(default_model, caps, run, config)?;
        let raw_sha = sha256_hex(self.root_source.as_bytes());
        let lf_sha = sha256_hex(lf_normal_form(&self.root_source).as_bytes());
        // The root run only: a child composes through `base_runtime`, inside this run's window.
        let guard_roots: Vec<&Path> = self.guard_roots.iter().map(PathBuf::as_path).collect();
        let runtime = runtime
            .with_guarded_roots(&guard_roots)
            .with_child_runner(Arc::new(runner.clone()))
            .with_child_closures(admitted_closure_digests(
                &self.workflow,
                &self.snapshot,
                &self.root_logical,
            ))
            .with_source_sha256(raw_sha.clone())
            .with_skills(self.skills.texts.clone());
        let runtime = if lf_sha == raw_sha {
            runtime
        } else {
            runtime.with_source_sha256_lf(lf_sha)
        };
        Ok(AuthorizedRuntime::new(
            runtime,
            self.workflow.clone(),
            self.report.clone(),
            runner,
        ))
    }

    /// `service_runtime` or `production_runtime`, with a host config when one
    /// is bound: the same emitter and sandbox root either way, so an account
    /// never moves where effects land.
    /// What a child of this Run composes with: the parent Run's account,
    /// never a fresh one, so its uncertainty stays; its host's provider
    /// gate, so a child's calls count against the same cap as its parent's;
    /// a ledger that names its writes to the Run's own, so that the end of a
    /// failed Run says which of its children's files stay; the reads of a
    /// parent held to a standing consent record, which the child's reads are
    /// judged against too; and, under an operator home,
    /// every root the engine keeps a state record for, listed again for the
    /// child and joined with its parent's, so its jails leave each state folder
    /// out as its parent's do, and start no program when either listing could
    /// not be read whole. `None` when the parent holds none of them.
    fn child_config(
        &self,
        run: Option<&nika_schema::types::RunDecl>,
        world: Option<&nika_builtin::StandingWorld>,
    ) -> Option<RuntimeConfig> {
        let held = self.child_account.is_some()
            || self.child_gate.is_some()
            || self.child_origins.is_some()
            || world.is_some()
            || self.guard_home.is_some();
        held.then(|| {
            let mut config = RuntimeConfig::new(None, RunSeams::of(run).jitter_seed);
            config.inference_admission.clone_from(&self.child_account);
            config.provider_gate.clone_from(&self.child_gate);
            config.write_origins = (self.child_origins.as_ref())
                .map(|run| Arc::new(nika_runtime::WriteOrigins::of_child(run)));
            config.standing_world = world.cloned();
            let mut config = self.with_state_roots(config);
            let (roots, refused) = &self.parent_state_roots;
            for root in roots {
                if !config.state_roots.contains(root) {
                    config.state_roots.push(root.clone());
                }
            }
            if config.state_roots_refused.is_none() {
                config.state_roots_refused.clone_from(refused);
            }
            config
        })
    }

    /// `config` carrying the engine's record of closed runs' writes into this project's state
    /// folders (spec 10 §The state folder), read from the operator's guard folder for the run
    /// root: a closed workflow's run saves each write it lands there. Without an operator home,
    /// or when that record cannot be read, the run keeps a record of its own writes only (the
    /// composition's default): it is served no file an earlier run left.
    fn with_state_record(&self, config: Option<RuntimeConfig>) -> Option<RuntimeConfig> {
        let Some(home) = &self.guard_home else {
            return config;
        };
        let mut config = config.unwrap_or_else(|| {
            let run = self.workflow.run.as_ref().map(|run| &run.value);
            RuntimeConfig::new(None, RunSeams::of(run).jitter_seed)
        });
        let closed = nika_check::analyzer::state_folder::closed(&self.workflow);
        let root = self.sandbox_root();
        if let Ok(record) = nika_runtime::state_writes::state_record(home, &root, closed) {
            config = config.with_state_record(Arc::new(record));
        }
        Some(self.with_state_roots(config))
    }

    /// `config` carrying every root the engine keeps a state record for: its state folder stays
    /// out of every jail of the run. A listing that cannot be read whole starts no program.
    /// Unchanged without an operator home.
    fn with_state_roots(&self, config: RuntimeConfig) -> RuntimeConfig {
        let Some(home) = &self.guard_home else {
            return config;
        };
        match home.state_write_roots() {
            Ok(roots) => config.with_state_roots(roots),
            Err(error) => config.with_state_roots_refused(home.said(&error)),
        }
    }

    /// Each place the operator's engine folder is at: no workflow reads or writes there.
    fn engine_places(&self) -> Vec<std::path::PathBuf> {
        reserved_engine_places(self.guard_home.as_ref())
    }

    fn base_runtime(
        &self,
        default_model: &str,
        mut caps: RuntimeCapabilities,
        run: Option<&nika_schema::types::RunDecl>,
        config: Option<RuntimeConfig>,
    ) -> Result<ProdRuntime, ComposeError> {
        // The root project's credential stores stay withheld from the file builtins (ADR-157).
        caps.fs = caps
            .fs
            .withholding(self.withheld.files(), self.withheld.environ())
            .keeping(self.withheld.projects())
            .reserving(self.engine_places());
        let emitter = match self.surface {
            DriverSurface::Service => StderrEmitter::metadata_only(),
            DriverSurface::Local => StderrEmitter::default(),
        };
        let root = self.sandbox_root();
        // Every run of the driver, a child's too, reads one operator home: its jail binds `~/`
        // from it and its write grants are judged against its `~/.nika`. Holds stay the root
        // run's, the only one that guards roots.
        production_runtime_with_emitter(default_model, caps, run, emitter, root, config).map(
            |runtime| {
                (runtime.with_connections(self.connections.clone()))
                    .with_withheld(self.withheld.clone())
                    .with_guard_home(self.guard_home.clone())
            },
        )
    }

    /// The frozen access plan for one execution attempt of the admitted
    /// pair (One Door · wave 1b): the effective models with their verbs
    /// under `model_override`, this machine's probe rows, the `pin`, and the
    /// run's `inputs`, which pick the route a `via:` leaves to them: the same
    /// values the run is given, since a run refuses a plan its own inputs
    /// would route another way.
    /// Every door resolves here and hands the value to
    /// [`ServiceExecutionOptions::with_access_plan`].
    #[must_use]
    pub fn resolve_access_plan(
        &self,
        model_override: Option<&str>,
        pin: Option<&str>,
        inputs: &BTreeMap<String, Value>,
    ) -> ExecutionAccessPlan {
        self.lazy_plan((&self.workflow, &self.report), model_override, inputs, pin)
    }

    /// Resolve over this machine's rows only when the plan can read them.
    /// Without a pin and without a static model lane, the plan is the same
    /// for any rows (no lane, no seat, no pin refusal), so none are
    /// collected and no harness CLI is spawned for it.
    fn lazy_plan(
        &self,
        (workflow, report): (&RawWorkflow, &nika_check::CheckReport),
        model_override: Option<&str>,
        inputs: &BTreeMap<String, Value>,
        pin: Option<&str>,
    ) -> ExecutionAccessPlan {
        let over = |rows: &[nika_providers::probe::ProviderProbe]| {
            access::resolve_run_plan_over(workflow, report, model_override, inputs, pin, rows)
        };
        // A file that declares the route of a task is judged over this machine's rows
        // exactly like a flag: never short-circuited to the bare plan.
        if pin.is_none() && !access::selects_a_path(workflow) {
            let bare = over(&[]);
            if bare.lanes().next().is_none() {
                return bare;
            }
        }
        over(self.access_probes.get_or_init(self.probe_source))
    }

    /// [`Self::resolve_access_plan`] over INJECTED probe rows (tests).
    #[must_use]
    pub fn resolve_access_plan_over(
        &self,
        model_override: Option<&str>,
        pin: Option<&str>,
        probes: &[nika_providers::probe::ProviderProbe],
    ) -> ExecutionAccessPlan {
        let (workflow, report) = (&self.workflow, &self.report);
        let none = BTreeMap::new();
        access::resolve_run_plan_over(workflow, report, model_override, &none, pin, probes)
    }

    /// Execute through the service-safe composition and metadata projection.
    ///
    /// A supplied access plan is executed as resolved. Otherwise, resolve one
    /// plan from this driver's captured probe rows, the effective model
    /// override and the run's inputs, with no access pin, before attaching it
    /// to the runtime.
    ///
    /// A runtime refusal is projected to the result's redacted `Refused`
    /// status, while construction failures return [`ComposeError`] before any
    /// event or workflow effect.
    ///
    /// # Errors
    ///
    /// Returns [`ComposeError`] when production composition fails.
    pub async fn execute(
        &self,
        options: ServiceExecutionOptions,
    ) -> Result<ServiceExecutionResult, ComposeError> {
        let plan = match options.access_plan {
            Some(plan) => plan,
            None => {
                self.resolve_access_plan(options.model_override.as_deref(), None, &options.inputs)
            }
        };
        let envelope_model = self
            .workflow
            .model
            .as_ref()
            .map_or("", |model| model.value.as_str());
        let default_model = options.model_override.as_deref().unwrap_or(envelope_model);
        let runtime = self
            .compose_configured(default_model, options.runtime_config)?
            .with_var_overrides(options.inputs)
            .with_input_origins(options.input_origins)
            .with_max_cost_usd(options.max_cost_usd)
            .with_prompt_pause(true)
            .with_model_override(options.model_override)
            .with_run_facts(options.run_facts);
        let runtime = match options.resume {
            Some((plan, from)) => runtime.with_resume_plan(plan).with_resumed_from(from),
            None => runtime,
        };
        // Both convenience and explicit composition execute a frozen plan;
        // neither may enter the substrate's planless embedder fallback.
        let runtime = runtime.with_access_plan(plan)?;
        let runtime = match options.cancel {
            Some(cancel) => runtime.with_cancel(cancel),
            None => runtime,
        };
        let mut stamper = RunSeams::of(self.workflow.run.as_ref().map(|run| &run.value)).stamper();
        let mut sink = ServiceEventSink::new(Some(self.execution_id));
        // The mirror is the run's journal, under the trace this execution names: only then does
        // a cut diagnosis have a whole text to point to.
        let trace = (options.mirror.is_some()).then(|| TraceId::from(self.execution_id));
        let outcome = match options.mirror {
            Some(factory) => {
                let mut tee = MirroredSink {
                    primary: &mut sink,
                    mirror: factory(),
                };
                Box::pin(runtime.run(stamper.as_mut(), &mut tee)).await
            }
            None => Box::pin(runtime.run(stamper.as_mut(), &mut sink)).await,
        };
        Ok(ServiceExecutionResult::from_runtime(
            outcome,
            sink.into_events(),
            trace,
        ))
    }

    /// [`Self::load_child`], refused when the child names a state folder (spec 10 §The state
    /// folder) before any task of it runs.
    #[allow(clippy::type_complexity)] // one child admission tuple is the seam
    fn admitted_child(
        &self,
        call: &ChildCall,
    ) -> Result<(String, String, RawWorkflow, nika_check::CheckReport), ChildRunRefusal> {
        let loaded = self.load_child(call)?;
        match state_folder_child_refusal(&loaded.2, &loaded.0) {
            Some(refused) => Err(refused),
            None => Ok(loaded),
        }
    }

    #[allow(clippy::type_complexity)] // one child admission tuple is the seam
    fn load_child(
        &self,
        call: &ChildCall,
    ) -> Result<(String, String, RawWorkflow, nika_check::CheckReport), ChildRunRefusal> {
        if call.target.starts_with("registry:") {
            return Err(refusal(
                "NIKA-COMP-001",
                format!(
                    "`{}` — this engine does not run registry children; run a filesystem child (`./child.nika`) (spec 14 §the form)",
                    call.target
                ),
            ));
        }
        let logical = resolve_logical(&self.root_logical, &call.target).map_err(|detail| {
            refusal(
                "NIKA-COMP-001",
                format!("cannot resolve child `{}`: {detail}", call.target),
            )
        })?;
        let path = self.display_root.join(&logical);
        let source = self.snapshot.text(&logical).ok_or_else(|| {
            refusal(
                "NIKA-COMP-001",
                format!("captured world has no child `{}`", path.display()),
            )
        })?;
        let source = source.to_owned();
        let workflow =
            nika_schema::parse(&source, FileId::new(0), ParseMode::Strict).map_err(|error| {
                refusal(
                    "NIKA-COMP-001",
                    format!("child `{}` does not parse: {error}", path.display()),
                )
            })?;
        // A child binds no connection (ADR-157): checked under the child map it runs with.
        let report = nika_check::check_composed_connected(
            &workflow,
            &logical,
            &mut |path| {
                self.snapshot
                    .text(path)
                    .map(str::to_owned)
                    .ok_or_else(|| format!("captured world has no unit `{path}`"))
            },
            &nika_check::ConnectionMap::for_child(),
        );
        if !report.is_clean() {
            let (code, detail) = first_finding(&report);
            return Err(refusal(
                &code,
                format!("child `{}` fails its own check: {detail}", path.display()),
            ));
        }
        Ok((logical, source, workflow, report))
    }

    /// The plan a child runs under: its own file's selections (spec 14 §The route of a child),
    /// judged when it starts, the route an input picks read from the `args` its parent gives.
    /// Only the operator's `--access` reaches it from above, as it reaches every run.
    fn child_access_plan(
        &self,
        workflow: &RawWorkflow,
        report: &nika_check::CheckReport,
        args: &BTreeMap<String, Value>,
    ) -> ExecutionAccessPlan {
        let pin = self.child_access_pin.as_deref();
        self.lazy_plan((workflow, report), None, args, pin)
    }
}

/// Production runtime whose workflow and report are sealed to one readmitted
/// snapshot.
///
/// The wrapper deliberately exposes no constructor and no way to replace its
/// workflow, report, skills, closure digests, or source hashes. Composition
/// knobs may refine a run, while [`Self::run`] always executes the internally
/// bound pair.
#[non_exhaustive]
pub struct AuthorizedRuntime {
    runtime: ProdRuntime,
    workflow: RawWorkflow,
    report: nika_check::CheckReport,
    child_driver: ServiceExecutionDriver,
    model_override: Option<String>,
}

impl std::fmt::Debug for AuthorizedRuntime {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AuthorizedRuntime")
            .field("task_count", &self.workflow.tasks.len())
            .field("report_clean", &self.report.is_clean())
            .finish_non_exhaustive()
    }
}

impl AuthorizedRuntime {
    fn new(
        runtime: ProdRuntime,
        workflow: RawWorkflow,
        report: nika_check::CheckReport,
        child_driver: ServiceExecutionDriver,
    ) -> Self {
        Self {
            runtime,
            workflow,
            report,
            child_driver,
            model_override: None,
        }
    }

    /// Execute the internally bound workflow/report pair.
    ///
    /// Requires an attached frozen plan, including for workflows whose plan
    /// has no model lanes. A missing plan refuses before the prologue or any
    /// task; it never selects the raw runtime's planless embedder behavior.
    ///
    /// # Errors
    ///
    /// Returns [`RuntimeError::AccessNoPath`] when no frozen plan is attached,
    /// or the runtime's typed admission or execution refusal. Admission
    /// refusals produce no runtime events or settlement.
    pub async fn run(
        &self,
        stamper: &mut dyn Stamper,
        sink: &mut dyn EventSink,
    ) -> Result<RunOutcome, RuntimeError> {
        if self.runtime.access_plan().is_none() {
            return Err(RuntimeError::AccessNoPath {
                message: "authorized execution requires a frozen access plan; attach one with \
                    AuthorizedRuntime::with_access_plan before running"
                    .to_owned(),
            });
        }
        // A structurally clean captured report cannot waive the MODELS
        // judgments under the actual override chosen by CLI, ARM or Serve.
        // This gate precedes even the runtime prologue (zero events/effects).
        if !nika_execution::model_admission_findings_for_plan(
            &self.workflow,
            self.model_override.as_deref(),
            self.runtime.access_probes(),
            self.runtime.access_plan(),
        )
        .is_empty()
        {
            return Err(RuntimeError::DirtyReport);
        }
        self.runtime
            .run(&self.workflow, &self.report, stamper, sink)
            .await
    }

    /// Attach validated workflow input overrides.
    #[must_use]
    pub fn with_var_overrides(mut self, overrides: BTreeMap<String, Value>) -> Self {
        self.runtime = self.runtime.with_var_overrides(overrides);
        self
    }

    /// Attach input-origin attestations.
    #[must_use]
    pub fn with_input_origins(mut self, origins: BTreeMap<String, InputOrigin>) -> Self {
        self.runtime = self.runtime.with_input_origins(origins);
        self
    }

    /// Attach the run's spend ceiling.
    #[must_use]
    pub fn with_max_cost_usd(mut self, budget: Option<f64>) -> Self {
        self.runtime = self.runtime.with_max_cost_usd(budget);
        self
    }

    /// Attach the MCP plane (`mcp:<server>/<tool>` resolution · #1575).
    #[must_use]
    pub fn with_mcp_plane(mut self, plane: nika_runtime::McpPlane) -> Self {
        self.runtime = self.runtime.with_mcp_plane(plane);
        self
    }

    /// Enable durable prompt pauses.
    #[must_use]
    pub fn with_prompt_pause(mut self, pause: bool) -> Self {
        self.runtime = self.runtime.with_prompt_pause(pause);
        self
    }

    /// The operator's cancellation the runtime reads at every wave boundary
    /// (#1353).
    #[must_use]
    pub fn with_cancel(mut self, cancel: nika_types::cancel::CancelCtx) -> Self {
        self.runtime = self.runtime.with_cancel(cancel);
        self
    }

    /// Hand the run the standing consent its gates may pass on (spec 10, standing consent).
    #[must_use]
    pub fn with_standing(
        mut self,
        standing: Option<nika_runtime::approval::standing::StandingConsent>,
    ) -> Self {
        self.runtime = self.runtime.with_standing(standing);
        self
    }

    /// Say that the answer bound to the paused ticket was typed at the terminal ask.
    #[must_use]
    pub fn with_terminal_answer(mut self, terminal: bool) -> Self {
        self.runtime = self.runtime.with_terminal_answer(terminal);
        self
    }

    /// Tell the run the instant it serves (spec 04 §`run`): the slot a firer
    /// fires, or the instant `nika test --at` names.
    #[must_use]
    pub fn with_run_facts(mut self, facts: nika_runtime::RunFacts) -> Self {
        self.runtime = self.runtime.with_run_facts(facts);
        self
    }

    /// Attach validated prompt answers.
    #[must_use]
    pub fn with_prompt_answers(mut self, answers: BTreeMap<String, Value>) -> Self {
        self.runtime = self.runtime.with_prompt_answers(answers);
        self
    }

    /// Attach the folded approval authority for a resumed pause.
    #[must_use]
    pub fn with_paused_approval(
        mut self,
        paused: Option<nika_runtime::approval::PausedApproval>,
    ) -> Self {
        self.runtime = self.runtime.with_paused_approval(paused);
        self
    }

    /// Attach the declared cross-version resume compatibility.
    #[must_use]
    pub fn with_resume_compat(mut self, compat: Option<String>) -> Self {
        self.runtime = self.runtime.with_resume_compat(compat);
        self
    }

    /// Attach the resume's unverified-trust attestation.
    #[must_use]
    pub fn with_resume_unverified(
        mut self,
        unverified: Option<nika_runtime::resume::ResumeUnverified>,
    ) -> Self {
        self.runtime = self.runtime.with_resume_unverified(unverified);
        self
    }

    /// Attach the trace this leg continues (#1462 · `--resume`).
    #[must_use]
    pub fn with_resumed_from(mut self, resumed_from: Option<String>) -> Self {
        self.runtime = self.runtime.with_resumed_from(resumed_from);
        self
    }

    /// Attach the effective model override.
    #[must_use]
    pub fn with_model_override(mut self, model: Option<String>) -> Self {
        self.model_override.clone_from(&model);
        self.runtime = self.runtime.with_model_override(model);
        self
    }

    /// Attach the operator's access-path pin.
    #[must_use]
    pub fn with_access_pin(mut self, pin: Option<String>) -> Self {
        // Once attached, the frozen plan is authoritative for root and child
        // alike, even if a legacy caller also sets the separate pin field.
        self.child_driver
            .child_access_pin
            .clone_from(self.runtime.access_plan().map_or(&pin, |plan| &plan.pin));
        self.runtime = self
            .runtime
            .with_child_runner(Arc::new(self.child_driver.clone()));
        self.runtime = self.runtime.with_access_pin(pin);
        self
    }

    /// Attach the access candidates judged by the run gate.
    #[must_use]
    pub fn with_access_probes(mut self, probes: Vec<nika_providers::probe::ProviderProbe>) -> Self {
        self.child_driver.access_probes = Arc::new(OnceLock::from(probes.clone()));
        self.runtime = self
            .runtime
            .with_child_runner(Arc::new(self.child_driver.clone()));
        self.runtime = self.runtime.with_access_probes(probes);
        self
    }

    /// Attach composer-derived boot access fields.
    #[must_use]
    pub fn with_boot_access_fields(
        mut self,
        fields: Vec<(&'static str, nika_types::resource::Value)>,
    ) -> Self {
        self.runtime = self.runtime.with_boot_access_fields(fields);
        self
    }

    /// Attach the FROZEN execution-access plan (One Door · wave 1) and
    /// seat every adapter it admits — the plan is the ONE decision the
    /// runtime executes: its seats are spawned, its lanes route every
    /// task, and nothing downstream re-selects.
    ///
    /// # Errors
    ///
    /// An admitted seat's registry row cannot be built.
    pub fn with_access_plan(
        mut self,
        plan: nika_providers::ExecutionAccessPlan,
    ) -> Result<Self, nika_runtime::compose::ComposeError> {
        // A child owns different model needs. Carry the explicit constraint,
        // never the parent's lane map, into its captured-world composition.
        self.child_driver.child_access_pin.clone_from(&plan.pin);
        self.runtime = self
            .runtime
            .with_child_runner(Arc::new(self.child_driver.clone()));
        for id in plan.seats() {
            let Some(backend) =
                nika_harness::seat_from_id(id).map_err(nika_harness::seat_http_err)?
            else {
                return Err(nika_runtime::compose::ComposeError::Http(
                    nika_harness::seat_http_err(format!(
                        "the plan admitted seat `{id}` but no registry row builds it"
                    )),
                ));
            };
            let backend = Arc::new(backend);
            self.runtime = (self.runtime).with_harness_backend(backend, id.to_owned())?;
        }
        self.runtime = self
            .runtime
            .with_boot_access_fields(access::boot_access_fields(&plan))
            .with_access_plan(plan);
        Ok(self)
    }

    /// The frozen access plan this runtime executes (wave 2b · the
    /// settlement frame projects its lanes).
    #[must_use]
    pub fn access_plan(&self) -> Option<&ExecutionAccessPlan> {
        self.runtime.access_plan()
    }

    /// The trace this leg continues (#1462), when the composer stamped one
    /// — the settlement frame says it beside the lanes.
    #[must_use]
    pub fn resumed_from(&self) -> Option<&str> {
        self.runtime.resumed_from()
    }

    /// Whether the workflow file changed since the run this leg resumes
    /// paused — the settlement frame says it beside the trace.
    #[must_use]
    pub fn workflow_changed(&self) -> bool {
        self.runtime.workflow_changed()
    }

    /// Attach the verified resume plan.
    #[must_use]
    pub fn with_resume_plan(mut self, plan: nika_runtime::resume::ResumePlan) -> Self {
        self.runtime = self.runtime.with_resume_plan(plan);
        self
    }
}

fn stamp_workflow_semantic(workflow: &RawWorkflow, report: &mut nika_check::CheckReport) {
    report.workflow_semantic =
        nika_runtime::proof::ir::semantic_ir_hash(workflow).map(|hash| hash.as_hex().to_owned());
}

/// Service-owned execution inputs and composition controls.
#[derive(Clone, Default)]
#[non_exhaustive]
pub struct ServiceExecutionOptions {
    inputs: BTreeMap<String, Value>,
    input_origins: BTreeMap<String, InputOrigin>,
    model_override: Option<String>,
    max_cost_usd: Option<f64>,
    access_plan: Option<ExecutionAccessPlan>,
    /// A factory for a second sink every event is mirrored into (the
    /// resident's trace journal on disk · #1381): one lane per run, built
    /// when the run starts. The service sink stays the primary.
    mirror: Option<MirrorFactory>,
    /// The operator's cancellation the runtime observes at every wave
    /// boundary (#1353).
    cancel: Option<nika_types::cancel::CancelCtx>,
    /// The host-bound configuration (the Run's cost account) composition uses.
    runtime_config: Option<nika_runtime::RuntimeConfig>,
    /// What the caller tells the run about the instant it serves (spec 04
    /// §`run`): a resident's scheduled slot. The default tells nothing.
    run_facts: nika_runtime::RunFacts,
    /// The tasks served from an interrupted run's journal, and the trace the
    /// run continues (ADR-099). The default resumes nothing.
    resume: Option<(nika_runtime::resume::ResumePlan, Option<String>)>,
}

/// Builds the mirror sink for one run (a lane per run, the child-trace
/// precedent): the caller decides where the journal lands.
pub type MirrorFactory = Arc<dyn Fn() -> Box<dyn EventSink + Send> + Send + Sync>;

impl std::fmt::Debug for ServiceExecutionOptions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ServiceExecutionOptions")
            .field("input_count", &self.inputs.len())
            .field("origin_count", &self.input_origins.len())
            .field("model_override", &self.model_override)
            .field("max_cost_usd", &self.max_cost_usd)
            .field("access_plan", &self.access_plan.is_some())
            .field("mirror", &self.mirror.is_some())
            .field("cancel", &self.cancel.is_some())
            .field("runtime_config", &self.runtime_config.is_some())
            .finish_non_exhaustive()
    }
}

impl ServiceExecutionOptions {
    /// Construct service options with no caller overrides.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Supply already validated workflow input overrides.
    #[must_use]
    pub fn with_inputs(mut self, inputs: BTreeMap<String, Value>) -> Self {
        self.inputs = inputs;
        self
    }

    /// Supply the provenance labels paired with input overrides.
    #[must_use]
    pub fn with_input_origins(mut self, origins: BTreeMap<String, InputOrigin>) -> Self {
        self.input_origins = origins;
        self
    }

    /// Override the workflow's default model.
    #[must_use]
    pub fn with_model_override(mut self, model: Option<String>) -> Self {
        self.model_override = model;
        self
    }

    #[must_use]
    /// Mirror every event of the run into the sink `factory` builds as well
    /// (the resident's journal on disk: the same NDJSON a `nika run` leaves,
    /// so the trace a receipt names exists and `nika trace verify` can seal
    /// it · #1381).
    pub fn with_mirror(mut self, factory: MirrorFactory) -> Self {
        self.mirror = Some(factory);
        self
    }

    /// The operator's cancellation: the runtime reads it at every wave
    /// boundary and ends the run with terminal frames (#1353).
    #[must_use]
    pub fn with_cancel(mut self, cancel: nika_types::cancel::CancelCtx) -> Self {
        self.cancel = Some(cancel);
        self
    }

    /// [`Self::with_cancel`] when the caller may have none.
    #[must_use]
    pub fn with_cancel_option(mut self, cancel: Option<nika_types::cancel::CancelCtx>) -> Self {
        self.cancel = cancel;
        self
    }

    /// Tell the run the instant it serves (spec 04 §`run`).
    #[must_use]
    pub fn with_run_facts(mut self, facts: nika_runtime::RunFacts) -> Self {
        self.run_facts = facts;
        self
    }

    /// Apply the service admission's spend ceiling.
    #[must_use]
    pub fn with_max_cost_usd(mut self, max_cost_usd: Option<f64>) -> Self {
        self.max_cost_usd = max_cost_usd;
        self
    }

    /// Hand in the frozen access plan the door resolved
    /// ([`ServiceExecutionDriver::resolve_access_plan`]) — the runtime
    /// executes it: the seat, the admission belt, every lane.
    /// When omitted, [`ServiceExecutionDriver::execute`] resolves one from
    /// its captured probe rows and the effective model override, without a pin.
    #[must_use]
    pub fn with_access_plan(mut self, plan: ExecutionAccessPlan) -> Self {
        self.access_plan = Some(plan);
        self
    }

    /// Resume an interrupted run (ADR-099): serve the tasks `plan` holds from
    /// its journal, and attest `resumed_from`, the trace the run continues.
    /// The caller judged that journal first; nothing here reads it.
    #[must_use]
    pub fn with_resume(
        mut self,
        plan: nika_runtime::resume::ResumePlan,
        resumed_from: Option<String>,
    ) -> Self {
        self.resume = Some((plan, resumed_from));
        self
    }
}

/// One runtime event projected for a remote service boundary.
///
/// Runtime fields are deliberately absent. This preserves ordering and typed
/// identity while refusing task output, provider/tool payloads, prompt text,
/// failure detail, filesystem paths, and any future unreviewed field by
/// default.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct ServiceEvent {
    id: EventId,
    timestamp: Timestamp,
    kind: &'static str,
    run: Option<RunId>,
    execution: Option<ExecutionId>,
    correlation: Option<CorrelationId>,
}

impl ServiceEvent {
    /// Construct an event from conservative service-boundary metadata.
    #[must_use]
    pub const fn new(
        id: EventId,
        timestamp: Timestamp,
        kind: &'static str,
        run: Option<RunId>,
        execution: Option<ExecutionId>,
        correlation: Option<CorrelationId>,
    ) -> Self {
        Self {
            id,
            timestamp,
            kind,
            run,
            execution,
            correlation,
        }
    }

    /// Event identity.
    #[must_use]
    pub const fn id(&self) -> EventId {
        self.id
    }

    /// Event timestamp.
    #[must_use]
    pub const fn timestamp(&self) -> Timestamp {
        self.timestamp
    }

    /// Stable event-kind slug.
    #[must_use]
    pub const fn kind(&self) -> &'static str {
        self.kind
    }

    /// Runtime run identity, when emitted.
    #[must_use]
    pub const fn run(&self) -> Option<RunId> {
        self.run
    }

    /// Service execution identity.
    #[must_use]
    pub const fn execution(&self) -> Option<ExecutionId> {
        self.execution
    }

    /// Runtime correlation identity, when emitted.
    #[must_use]
    pub const fn correlation(&self) -> Option<CorrelationId> {
        self.correlation
    }
}

struct ServiceEventSink {
    execution: Option<ExecutionId>,
    events: Vec<ServiceEvent>,
}

/// The service sink first (the receipt's own record), the mirror second
/// (the journal on disk); a mirror that cannot write never touches the
/// primary (#1381).
struct MirroredSink<'a> {
    primary: &'a mut ServiceEventSink,
    mirror: Box<dyn EventSink + Send>,
}

impl EventSink for MirroredSink<'_> {
    fn emit(&mut self, event: Event) {
        self.primary.emit(event.clone());
        self.mirror.emit(event);
    }
}

impl ServiceEventSink {
    fn new(execution: Option<ExecutionId>) -> Self {
        Self {
            execution,
            events: Vec::new(),
        }
    }

    fn into_events(self) -> Vec<ServiceEvent> {
        self.events
    }
}

impl EventSink for ServiceEventSink {
    fn emit(&mut self, event: Event) {
        self.events.push(ServiceEvent::new(
            event.id,
            event.timestamp,
            event.kind.as_str(),
            event.run,
            self.execution.or(event.execution),
            event.correlation,
        ));
    }
}

/// Conservative service-boundary execution status.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ServiceExecutionStatus {
    /// The workflow completed successfully.
    Succeeded,
    /// The workflow settled unsuccessfully without exposing task failures.
    Failed,
    /// The operator cancelled the run; it ended with terminal frames (#1353).
    Cancelled,
    /// The workflow paused without exposing the pause payload.
    Paused,
    /// The runtime refused execution without exposing its typed error.
    Refused,
}

/// Service execution's redacted status and conservative event projection.
#[non_exhaustive]
pub struct ServiceExecutionResult {
    status: ServiceExecutionStatus,
    events: Vec<ServiceEvent>,
    outputs: BTreeMap<String, Value>,
    error_code: Option<String>,
    error_message: Option<String>,
    settlement: Option<RunSettlement>,
    /// The runtime's own outcome, kept for the host's teardown (a failed
    /// run's quarantine reads which writers settled); never projected.
    run_outcome: Option<RunOutcome>,
}

impl std::fmt::Debug for ServiceExecutionResult {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ServiceExecutionResult")
            .field("status", &self.status)
            .field("event_count", &self.events.len())
            .finish_non_exhaustive()
    }
}

impl ServiceExecutionResult {
    /// Construct a redacted status and metadata-only event projection.
    #[must_use]
    pub fn new(status: ServiceExecutionStatus, events: Vec<ServiceEvent>) -> Self {
        Self {
            status,
            events,
            outputs: BTreeMap::new(),
            error_code: None,
            error_message: None,
            settlement: None,
            run_outcome: None,
        }
    }

    /// The runtime's own outcome, for the host's teardown only: a failed
    /// served run's quarantine reads which writer tasks settled. It is never
    /// part of the redacted projection and never leaves the process.
    #[must_use]
    pub fn run_outcome(&self) -> Option<&RunOutcome> {
        self.run_outcome.as_ref()
    }

    /// `trace` is the journal that holds the run's own words, when one was written: a
    /// diagnosis cut at the public bound points to it.
    fn from_runtime(
        outcome: Result<RunOutcome, RuntimeError>,
        events: Vec<ServiceEvent>,
        trace: Option<TraceId>,
    ) -> Self {
        let (status, error) = match &outcome {
            Err(error) => (
                ServiceExecutionStatus::Refused,
                Some((error.spec_code(), error.wire_message())),
            ),
            // ADR-128 · the runtime's settlement IS the status; the service
            // boundary projects it, it never refolds the records.
            Ok(outcome) => match outcome.settlement.state {
                RunState::Paused => (ServiceExecutionStatus::Paused, None),
                RunState::Cancelled => (ServiceExecutionStatus::Cancelled, None),
                RunState::Succeeded => (ServiceExecutionStatus::Succeeded, None),
                // `#[non_exhaustive]`: a state this crate does not know fails
                // closed as a failure with its named cause.
                RunState::Failed | _ => {
                    (ServiceExecutionStatus::Failed, Some(first_failure(outcome)))
                }
            },
        };
        let held_in = outcome.as_ref().ok().and_then(|run| rest_of(run, trace?));
        let public = |raw: &str| bounded_message(redact_service_message(raw), held_in.as_deref());
        let mut result = Self::new(status, events);
        if let Ok(outcome) = &outcome {
            result.outputs.clone_from(&outcome.outputs);
            // Preserve runtime facts and the local forensic outcome. Only
            // diagnostic text crosses the same public redaction boundary as
            // the top-level error; the nested copy must not bypass it. The
            // error's details (a page's addresses, a model's rejected text)
            // are task payload: they stay in the job's journal.
            let mut settlement = outcome.settlement.clone();
            if let Some(error) = &mut settlement.error {
                error.message = public(&error.message);
                error.details = None;
                error.details_left_out.clear();
            }
            result.settlement = Some(settlement);
        }
        if let Some((code, message)) = error {
            result.error_code = Some(code);
            result.error_message = Some(public(&message));
        }
        result.run_outcome = outcome.ok();
        result
    }

    /// Redacted terminal status.
    #[must_use]
    pub const fn status(&self) -> ServiceExecutionStatus {
        self.status
    }

    /// Borrow the ordered metadata-only event projection.
    #[must_use]
    pub fn events(&self) -> &[ServiceEvent] {
        &self.events
    }

    /// Declared workflow outputs only; task/provider payloads stay private.
    #[must_use]
    pub fn outputs(&self) -> &BTreeMap<String, Value> {
        &self.outputs
    }

    /// Redacted `(code, message)` for a refused or failed run.
    #[must_use]
    pub fn error(&self) -> Option<(&str, &str)> {
        Some((self.error_code.as_deref()?, self.error_message.as_deref()?))
    }

    /// The runtime's settlement (ADR-128), with public diagnostic text
    /// redacted. A refusal before any task carries none; state, cause, tally
    /// and spend remain exactly the runtime's facts.
    #[must_use]
    pub fn settlement(&self) -> Option<&RunSettlement> {
        self.settlement.as_ref()
    }

    /// Consume the result into its redacted status and event projection.
    #[must_use]
    pub fn into_parts(self) -> (ServiceExecutionStatus, Vec<ServiceEvent>) {
        (self.status, self.events)
    }
}

impl ChildRunner for ServiceExecutionDriver {
    fn run_child<'a>(
        &'a self,
        call: ChildCall,
    ) -> Pin<Box<dyn Future<Output = Result<ChildOutcome, ChildRunRefusal>> + 'a>> {
        Box::pin(async move {
            let (logical, source, workflow, report) = self.admitted_child(&call)?;
            let args = bound_arguments(&workflow, &call.args)?;
            let plan = self.child_access_plan(&workflow, &report, &args);
            if let Some(error) = nika_runtime::plan_refusal(&plan)
                .or_else(|| nika_runtime::modelless_refusal(&workflow, &plan))
            {
                return Err(refusal(&error.spec_code(), error.wire_message()));
            }
            let lineage = self.lineage_of(&logical, &workflow, &call);
            let caps = child_caps(&workflow, &call, &lineage);
            let model = workflow
                .model
                .as_ref()
                .map_or("", |model| model.value.as_str());
            let run = workflow.run.as_ref().map(|run| &run.value);
            let runtime = self
                .base_runtime(
                    model,
                    caps,
                    run,
                    self.child_config(run, call.stop.world.as_ref()),
                )
                .map_err(|error| refusal("NIKA-COMP-001", format!("child runtime: {error}")))?
                // A child binds no connection (ADR-157): checked with no map, a child runs with
                // none, so check and run judge it alike.
                .with_connections(nika_check::ConnectionMap::for_child())
                .with_parent_permits(Some(call.parent_permits.clone().unwrap_or_default()))
                .with_lineage(lineage.clone())
                .with_withheld(self.withheld.clone())
                .with_var_overrides(args)
                .with_max_cost_usd(call.remaining_budget_usd)
                .with_source_sha256(sha256_hex(source.as_bytes()))
                .with_run_depth(call.depth)
                .with_run_facts(call.run_facts);
            // The child stops with its caller: the operator's Stop and a changed world reach it.
            let runtime = match call.stop.run.clone() {
                Some(run) => runtime.with_cancel(run),
                None => runtime,
            };
            let mut child_driver =
                self.driver_of_child(&logical, &source, &workflow, lineage.callers);
            child_driver.report.clone_from(&report);
            let runtime = runtime
                .with_skills(child_driver.skills.texts.clone())
                .with_child_runner(Arc::new(child_driver.clone()))
                .with_child_closures(admitted_closure_digests(
                    &workflow,
                    &self.snapshot,
                    &logical,
                ));
            let runtime = AuthorizedRuntime::new(runtime, workflow.clone(), report, child_driver)
                .with_access_plan(plan)
                .map_err(|error| refusal("NIKA-COMP-001", format!("child access: {error}")))?;
            let mut trace = self.child_traces.create();
            let mut stamper = RunSeams::of(workflow.run.as_ref().map(|run| &run.value)).stamper();
            let mut lane = Announcing::new(&mut *trace, call.depth);
            let run = runtime.run(stamper.as_mut(), &mut lane).await;
            let (ok, outputs, (cost, unpriced_calls), failure) = child_run_parts(&run);
            let metadata = trace.metadata();
            let trace = Some(ChildRunSummary::new(
                call.target.clone(),
                ok,
                (
                    metadata.trace_id().map(str::to_owned),
                    metadata.chain_head().map(str::to_owned),
                    Some(sha256_hex(source.as_bytes())),
                ),
            ));
            Ok(ChildOutcome {
                ok,
                outputs,
                cost_usd: cost,
                unpriced_calls,
                trace,
                failure,
                stopped: stopped_by_the_operator(&run),
                // SKELETON (child-depth prompt pause), wired in the window: arm the child
                // runtime's prompt pause (inherit the parent's `with_prompt_pause`
                // at `base_runtime`), and when `run` returns `RunState::Paused`,
                // carry its `WorkflowPause` out here as
                // `WorkflowPause::nested(child_path, pause)`. Always `None`
                // today — a child prompt still fails NIKA-BUILTIN-PROMPT-001.
                paused: None,
            })
        })
    }
}

/// A child's capabilities: its own boundary met with its caller's (spec 14 laws 3/4). A file is
/// judged by the child's own grants and by those of each file above it, on the place its path
/// leads to: a link inside the child's grants reaches nothing the parent does not grant.
fn child_caps(workflow: &RawWorkflow, call: &ChildCall, lineage: &Lineage) -> RuntimeCapabilities {
    let child_permits = effective_permits(
        workflow.permits.as_ref().map(|permits| &permits.value),
        call.parent_permits.as_ref(),
    );
    RuntimeCapabilities {
        fs: fs_boundary_of_permits(Some(&lineage.own.permits)).under(lineage),
        net: net_boundary_of_permits(Some(&child_permits)),
        exec_tasks: workflow
            .tasks
            .iter()
            .any(|task| matches!(task.value.action, RawAction::Exec(_))),
        permits_declared: workflow.permits.is_some() || call.parent_permits.is_some(),
    }
}

/// A workflow's own `permits:` block; the empty boundary when it declares none (F-O8).
fn own_block(workflow: &RawWorkflow) -> Permits {
    (workflow.permits.as_ref()).map_or_else(Permits::new, |permits| permits.value.clone())
}

impl ServiceExecutionDriver {
    /// This driver for the admitted child `workflow`, called by the files `callers`: it runs the
    /// child's own calls.
    fn driver_of_child(
        &self,
        logical: &str,
        source: &str,
        workflow: &RawWorkflow,
        callers: Vec<FileGrants>,
    ) -> Self {
        let mut reader = |authored: &str| {
            let skill = resolve_logical(logical, authored)?;
            self.snapshot
                .text(&skill)
                .map(str::to_owned)
                .ok_or_else(|| format!("captured world has no unit `{skill}`"))
        };
        let mut child_driver = self.clone();
        child_driver.connections = nika_check::ConnectionMap::for_child();
        logical.clone_into(&mut child_driver.root_logical);
        source.clone_into(&mut child_driver.root_source);
        child_driver.workflow.clone_from(workflow);
        child_driver.callers = callers;
        child_driver.skills = nika_schema::resolve_skills(workflow, &mut reader);
        child_driver
    }

    /// Which file grants what for the child `workflow` this driver's own calls: the child's own
    /// block, and the block of every file above it.
    ///
    /// The caller hands the boundary its run holds. When that is what this driver's file and the
    /// files above it leave together, each is named with its own block, so a refusal names the one
    /// that lacks a grant; a boundary handed any other way stands as handed.
    fn lineage_of(&self, logical: &str, workflow: &RawWorkflow, call: &ChildCall) -> Lineage {
        let own = own_block(&self.workflow);
        let handed = call.parent_permits.clone().unwrap_or_default();
        let home = (self.guard_home.as_ref()).map(|home| home.path().display().to_string());
        let held = nika_exec_runner::sandbox_spec::boundary_under(
            &own,
            &self.callers,
            &self.sandbox_root(),
            home.as_deref(),
        );
        let mut callers = self.callers.clone();
        let grants = if handed == held { own } else { handed };
        callers.push(FileGrants::new(&self.root_logical, grants));
        Lineage::new(FileGrants::new(logical, own_block(workflow)), callers)
    }
}

/// A child's trace lane that names its trace to the calling `for_each:`
/// iteration once its first frame opened it (NIK-385): a batch that drops the
/// iteration in flight still cites the trace, which then lives as long as its
/// root. A lane that keeps no trace names nothing.
struct Announcing<'t> {
    trace: &'t mut dyn ChildTrace,
    depth: u32,
    opened: bool,
    announce: fn(u32, &str),
}

impl<'t> Announcing<'t> {
    fn new(trace: &'t mut dyn ChildTrace, depth: u32) -> Self {
        Self {
            trace,
            depth,
            opened: false,
            announce: nika_runtime::child::announce_trace,
        }
    }
}

impl EventSink for Announcing<'_> {
    fn emit(&mut self, event: Event) {
        self.trace.sink().emit(event);
        // A lane opens its trace at the first frame, or never.
        if !std::mem::replace(&mut self.opened, true)
            && let Some(trace_id) = self.trace.metadata().trace_id()
        {
            (self.announce)(self.depth, trace_id);
        }
    }
}

/// Whether the child succeeded, its outputs, its spend (metered USD and the
/// count of calls outside it), and its first failure.
type ChildRunParts = (
    bool,
    BTreeMap<String, Value>,
    (Option<f64>, u32),
    Option<(String, String)>,
);

/// Whether the operator's Stop is what ended the child. A child whose own task had failed when
/// the Stop reached it keeps that failure.
fn stopped_by_the_operator(run: &Result<RunOutcome, RuntimeError>) -> bool {
    (run.as_ref()).is_ok_and(|outcome| outcome.cancelled && failed_task(outcome).is_none())
}

fn child_run_parts(run: &Result<RunOutcome, RuntimeError>) -> ChildRunParts {
    match run {
        Ok(outcome) => {
            let ok = outcome.settlement.state == RunState::Succeeded;
            let failure = (!ok).then(|| first_failure(outcome));
            (
                ok,
                outcome.outputs.clone(),
                (
                    outcome.settlement.spend.total_cost_usd,
                    outcome.settlement.spend.unpriced_calls,
                ),
                failure,
            )
        }
        Err(error) => (
            false,
            BTreeMap::new(),
            (None, 0),
            Some((error.spec_code(), error.to_string())),
        ),
    }
}

fn effective_permits(child: Option<&Permits>, parent: Option<&Permits>) -> Permits {
    let zero = Permits::new();
    let parent = parent.unwrap_or(&zero);
    // An absent child `permits:` block is the DECLARED zero, at run as at check
    // (spec 01-envelope.md §permits · spec 14 law 4): it is never the parent's
    // boundary. `permits: {}` and an absent block compute the same boundary, so
    // the run-time boundary matches what the child's own check judged (F-O8).
    child.map_or_else(Permits::new, |child| child.intersect(parent))
}

fn resolve_logical(parent: &str, target: &str) -> Result<String, String> {
    let target = Path::new(target);
    if target.is_absolute() {
        return Err("absolute paths are outside the admitted project".to_owned());
    }
    let mut parts = Path::new(parent)
        .parent()
        .into_iter()
        .flat_map(Path::components)
        .filter_map(|component| match component {
            Component::Normal(part) => part.to_str().map(ToOwned::to_owned),
            _ => None,
        })
        .collect::<Vec<_>>();
    for component in target.components() {
        match component {
            Component::Normal(part) => {
                let part = part
                    .to_str()
                    .ok_or_else(|| "path is not valid UTF-8".to_owned())?;
                parts.push(part.to_owned());
            }
            Component::CurDir => {}
            Component::ParentDir => {
                parts
                    .pop()
                    .ok_or_else(|| "path escapes the admitted project".to_owned())?;
            }
            Component::RootDir | Component::Prefix(_) => {
                return Err("path escapes the admitted project".to_owned());
            }
        }
    }
    if parts.is_empty() {
        return Err("path resolves to the project root".to_owned());
    }
    Ok(parts.join("/"))
}

fn first_finding(report: &nika_check::CheckReport) -> (String, String) {
    report.findings.first().map_or_else(
        || ("NIKA-COMP-001".to_owned(), "unnamed finding".to_owned()),
        |finding| {
            (
                finding
                    .code
                    .clone()
                    .unwrap_or_else(|| "NIKA-COMP-001".to_owned()),
                finding.message.clone(),
            )
        },
    )
}

/// A workflow that names a state folder is never called as a child (spec 10 §The state folder):
/// the refusal of such a child, `logical`, at admission, before any task of it runs. The check
/// refuses a parent whose child resolves statically; this judges the child the run loads.
fn state_folder_child_refusal(workflow: &RawWorkflow, logical: &str) -> Option<ChildRunRefusal> {
    let named = nika_check::analyzer::state_folder::names_own_state_folder(workflow)
        || !nika_check::analyzer::state_folder::scan(workflow).is_empty();
    named.then(|| {
        refusal(
            "NIKA-AUTH-013",
            format!(
                "the child workflow `{logical}` names a state folder, and a workflow that names \
                 one is never called as a child"
            ),
        )
    })
}

/// The values a child runs with: what its parent gives, judged by the child's `inputs:` before
/// any task of it runs (spec 14 law 2).
fn bound_arguments(
    child: &RawWorkflow,
    args: &BTreeMap<String, Value>,
) -> Result<BTreeMap<String, Value>, ChildRunRefusal> {
    (args.iter())
        .map(|(name, value)| {
            inputs::bind_argument(child, name, value)
                .map(|bound| (name.clone(), bound))
                .map_err(|why| {
                    refusal(
                        "NIKA-COMP-004",
                        format!("the call does not fit the child's `inputs:` · {why}"),
                    )
                })
        })
        .collect()
}

fn refusal(code: &str, message: String) -> ChildRunRefusal {
    ChildRunRefusal {
        code: code.to_owned(),
        message,
    }
}

/// `raw` without its path-like words: the bound is [`bounded_message`]'s.
fn redact_service_message(raw: &str) -> String {
    let mut out = String::new();
    for token in raw.split_whitespace() {
        if token.starts_with('/') || token.contains(":\\") {
            continue;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(token);
    }
    out
}

/// Where a settled run keeps what the public text of its failure leaves out: its trace, and the
/// task that failed when the run settled on one.
fn rest_of(outcome: &RunOutcome, trace: TraceId) -> Option<String> {
    let error = outcome.settlement.error.as_ref()?;
    Some(match &error.task {
        Some(task) => format!("trace `{trace}`, task `{task}`"),
        None => format!("trace `{trace}`"),
    })
}

/// The failure the run settled with (ADR-128 · named once by the runtime:
/// the first failed task, or a run-level cause such as the inherited
/// budget — spec 14 law 6 · min(parent remaining, child declared)). A run the
/// operator stopped settles with no error: a task that had failed by itself names it.
fn first_failure(outcome: &RunOutcome) -> (String, String) {
    if let Some(error) = &outcome.settlement.error {
        let message = match &error.task {
            Some(id) => format!("task `{id}`: {}", error.message),
            None => error.message.clone(),
        };
        return (error.code.clone(), message);
    }
    failed_task(outcome).unwrap_or_else(|| {
        (
            "NIKA-COMP-001".to_owned(),
            "child run failed without a task error".to_owned(),
        )
    })
}

/// The code and the message of the first task that failed, in the runtime's record order.
fn failed_task(outcome: &RunOutcome) -> Option<(String, String)> {
    outcome.records.iter().find_map(|(id, record)| {
        let error = (record.error.as_ref()).filter(|_| record.status == TaskStatus::Failure)?;
        Some((
            error.code.clone(),
            format!("task `{id}`: {}", error.message),
        ))
    })
}

/// The roots a door's run reads against (ADR-157): the display root (a server's held project, the
/// CLI's working directory or workflow folder, a room), the workflow file's own folder, and, on
/// the local surface, the working directory the builtins and the exec jail resolve against.
fn door_roots(display_root: &Path, root_logical: &str, surface: DriverSurface) -> Vec<PathBuf> {
    let mut roots = vec![display_root.to_path_buf()];
    roots.extend(
        display_root
            .join(root_logical)
            .parent()
            .map(Path::to_path_buf),
    );
    if matches!(surface, DriverSurface::Local) {
        roots.extend(std::env::current_dir().ok());
    }
    roots
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod rehearsal_tests;

#[cfg(test)]
mod engine_places_tests;

#[cfg(test)]
mod child_state_roots_tests;

#[cfg(test)]
mod child_arguments_tests;

#[cfg(test)]
mod child_links_tests;

#[cfg(test)]
mod child_tools_tests;
