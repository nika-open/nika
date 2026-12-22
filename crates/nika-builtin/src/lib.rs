// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! `nika-builtin` — the canonical stdlib v0.1 builtins (L1.5 · the
//! live count is the catalog's, never prose).
//!
//! ONE dispatcher ([`BuiltinDispatcher`]) implements the three kernel tool
//! seams the verbs consume — [`ToolExecuteDyn`] + [`ToolBatchDyn`]
//! (`invoke` · `agent` dispatch) and [`ToolDefinitionProviderDyn`] (the
//! agent's model-facing tool catalog). Every builtin is a thin composition
//! over injected effect seams; the closed registry routes by name.
//!
//! Normative contracts live in `nika-spec stdlib/builtins-v0.1.md` — this
//! crate implements, never restates. Error planes (crate spec §3):
//!
//! 1. the tool RAN and failed → `ToolResult { is_error: true, content:
//!    "NIKA-BUILTIN-<NAME>-NNN · <message>" }` (the spec's 4-segment
//!    codes verbatim · what an agent loop feeds back to the model);
//! 2. the call could not be addressed (unknown name · malformed arg
//!    SHAPE the static `builtin_shape` ladder normally catches) →
//!    [`ToolExecError`] (`NotFound` / `ExecutionFailed`) — the spec
//!    taxonomy stays pure, dispatch-plane failures stay dispatch-plane.
//!
//! `nika:done` is REJECTED here (`NIKA-BUILTIN-DONE-001`): the sentinel is
//! agent-loop-owned — a loop intercepts it before any dispatcher runs, so
//! reaching this crate MEANS the call came from a standalone `invoke:`.

#![forbid(unsafe_code)]
#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::unreachable
    )
)]

mod card;
pub(crate) mod chart;
pub mod core_tools;
pub mod data;
pub mod date;
pub mod decide;
pub mod defs;
mod needs;
mod outputs;
pub use outputs::output_schema;
pub mod file;
pub mod image;
pub(crate) mod image_compose;
pub mod image_fx;
pub mod inspect;
pub(crate) mod judged_fs;
pub mod live;
pub(crate) mod media;
pub mod net;
mod net_echo;
pub(crate) mod net_payload;
pub(crate) mod net_traverse;
pub mod permits;
mod standing_inventory;
mod standing_listing;
pub(crate) mod standing_reads;
pub use standing_reads::reach_holds;
mod standing_world;
pub mod tts;
pub(crate) mod wire;
pub mod witness;
pub mod write_origins;

use std::sync::Arc;

use nika_cap::JqClock;
use nika_dataflow::jq::JqCancel;
use nika_kernel::ai::tool_defs::ToolDefinitionProviderDyn;
use nika_kernel::io::clock::ClockDyn;
use nika_kernel::io::fs::{FsListDyn, FsMetaDyn, FsReadDyn, FsWriteDyn};
use nika_kernel::io::http::{HttpGetDyn, HttpPostDyn};
use nika_kernel::runtime::tool_executor::{
    FetchChallenge, RequestFailure, SpentBeforeFailure, StoppedRedirect, ToolBatchDyn, ToolCall,
    ToolErrorDetails, ToolErrorMeta, ToolExecError, ToolExecuteDyn, ToolResult,
};

pub use card::card;
pub use defs::{TOOLS_EXPORT_VERSION, tool_defs, tools_json};
pub use image::ImageKeys;
pub use live::LiveInspect;
pub use needs::needs_json;
pub use net_echo::ConnectionEcho;
pub use permits::{
    FsBoundary, StateFiles, StateRecord, StateRecordStore, StateWrites, WithheldFile,
    is_proc_device, is_process_environment,
};
pub use standing_inventory::{InventoryBounds, InventoryRefused, LeftOut};
pub use standing_listing::LISTING_FORMAT;
pub use standing_world::{Inventory, ReachRefused, StandingWorld};
pub use tts::{SpeechFuture, SpeechRunner, SystemSynth, SystemVoice, TtsKeys};
pub use write_origins::{CreatedFile, WriteOrigin, WriteOrigins};

/// The closed builtin namespace prefix.
pub const NAMESPACE: &str = "nika:";

/// One builtin failure — the spec's 4-segment code + the human message.
/// Rendered into `ToolResult.content` as `"<code> · <message>"`.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct BuiltinFailure {
    /// The spec code (`NIKA-BUILTIN-<NAME>-NNN` · taxonomy-owned by
    /// `spec/05-errors.md` — never invented here).
    pub code: &'static str,
    /// Actionable detail (lands after the code in the fed-back content).
    pub message: String,
    /// Retryability per the spec's per-builtin contract (e.g. `fetch` ·
    /// `transient: true` for 5xx/408/429). Typed here at the failure
    /// plane; the wire `ToolResult` has no metadata slot yet, so the
    /// flag projects when the kernel grows one (additive · both types
    /// are `#[non_exhaustive]`).
    pub transient: bool,
    /// Structured error details per the spec's error object (e.g.
    /// `fetch` · `details.status_code` carries the HTTP status —
    /// builtins-v0.1.md §fetch, normative). Machine-readable where the
    /// message is human-readable; same projection story as `transient`.
    pub details: Option<serde_json::Value>,
    /// What a paid media call had already billed when it failed (C-D3 · a
    /// batch whose later request failed, a render that failed after its
    /// provider answered): it crosses to the run's ledger on the error's
    /// typed details, so a failed call's spend is never invisible.
    pub(crate) spent: Option<SpentBeforeFailure>,
    /// The redirect chain a `nika:fetch` that asked for its hops stopped (a loop, or past its
    /// limit), with the answers it received: it crosses on the error's typed details.
    pub(crate) redirect: Option<StoppedRedirect>,
    /// Why the request a `nika:fetch` sent failed (#2361): it crosses on the error's typed
    /// details as `failure`, beside `status_code`, `accepted` and `redirects`.
    pub(crate) failure: Option<RequestFailure>,
}

impl BuiltinFailure {
    /// A non-transient failure (the default for every builtin).
    #[must_use]
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            transient: false,
            details: None,
            spent: None,
            redirect: None,
            failure: None,
        }
    }

    /// Say why the request failed.
    #[must_use]
    pub(crate) fn with_failure(mut self, failure: RequestFailure) -> Self {
        self.failure = Some(failure);
        self
    }

    /// Add the redirect chain the call stopped.
    #[must_use]
    pub(crate) fn with_redirect(mut self, stopped: StoppedRedirect) -> Self {
        self.redirect = Some(stopped);
        self
    }

    /// Add what the call had already billed when it failed (C-D3): two
    /// spends of one call add, an unpriced part keeps it unpriced.
    #[must_use]
    pub(crate) fn with_spent(mut self, spent: Option<SpentBeforeFailure>) -> Self {
        self.spent = match (self.spent, spent) {
            (Some(held), Some(more)) => Some(held.and(more)),
            (held, more) => held.or(more),
        };
        self
    }

    /// Mark this failure transient (retryable per the spec contract).
    #[must_use]
    pub fn with_transient(mut self, transient: bool) -> Self {
        self.transient = transient;
        self
    }

    /// Attach structured details (the spec's machine-readable plane).
    #[must_use]
    pub fn with_details(mut self, details: serde_json::Value) -> Self {
        self.details = Some(details);
        self
    }
}

/// A builtin's success value — any JSON value (stdlib §cross-builtin
/// invariants). The dispatcher serializes it into `ToolResult.content`.
pub type BuiltinValue = serde_json::Value;

/// Outcome of one builtin run.
pub type BuiltinOutcome = Result<BuiltinValue, BuiltinFailure>;

// ─── local seams (single-consumer traits live with their consumer) ──────

/// Answers `nika:prompt` — the human-in-the-loop seam. The L4 CLI
/// implements the TTY prompter; engines running headless use
/// [`NonInteractive`] (the normative CI contract).
pub trait Prompter: Send + Sync {
    /// Answer a `confirm` prompt (`None` = no human available).
    fn confirm(&self, message: &str) -> Option<bool>;
    /// Answer an `input` prompt (`None` = no human available).
    fn input(&self, message: &str) -> Option<String>;
    /// Answer a `choice` prompt with the CHOSEN VALUE (`None` = no human).
    fn choice(&self, message: &str, choices: &[String]) -> Option<String>;
}

/// The headless prompter: never answers — `nika:prompt` then uses
/// `default:` when present and fails `NIKA-BUILTIN-PROMPT-001` when
/// absent (stdlib §prompt · normative · never hang, never invent).
/// Construct via [`Default`].
#[derive(Debug, Clone, Copy, Default)]
#[non_exhaustive]
pub struct NonInteractive;

impl Prompter for NonInteractive {
    fn confirm(&self, _message: &str) -> Option<bool> {
        None
    }
    fn input(&self, _message: &str) -> Option<String> {
        None
    }
    fn choice(&self, _message: &str, _choices: &[String]) -> Option<String> {
        None
    }
}

/// Routes `nika:log` / `nika:emit` content onto the workflow event
/// stream. The ENGINE owns event identity (ids · run · timestamps) —
/// this seam carries only (kind, payload), so the sealed kernel
/// `EventSink` stays an engine concern.
pub trait Emitter: Send + Sync {
    /// Deliver one event payload (best-effort — see per-builtin contract).
    fn emit(&self, kind: &str, payload: serde_json::Value);
}

/// Discards everything (tests · engines without a journal yet).
/// Construct via [`Default`].
#[derive(Debug, Clone, Copy, Default)]
#[non_exhaustive]
pub struct NullEmitter;

impl Emitter for NullEmitter {
    fn emit(&self, _kind: &str, _payload: serde_json::Value) {}
}

/// Answers `nika:inspect`'s 4 views from live run state. The L3 engine
/// implements it per-run; [`NoWorkflow`] is the no-run-context stand-in.
///
/// Production injects [`LiveInspect`] (an `Arc` shared with the
/// dispatcher, written as tasks settle). [`NoWorkflow`] remains the
/// no-run-context stand-in for isolated dispatcher tests.
pub trait WorkflowIntrospect: Send + Sync {
    /// `view: cost` → `{ total_usd, by_task, by_provider }`.
    fn cost(&self) -> serde_json::Value;
    /// `view: records` → `{ tasks: [...] }`.
    fn records(&self) -> serde_json::Value;
    /// `view: dag_info` → `{ nodes, edges, waves }`.
    fn dag_info(&self) -> serde_json::Value;
    /// `view: threads` → `{ active, queued, completed }` (advisory).
    fn threads(&self) -> serde_json::Value;
}

/// The no-run-context introspection stand-in: every view honestly reports
/// that live run state is NOT available here, rather than zeros that look
/// like a real (empty) run (`{ nodes: [], … }` is indistinguishable from a
/// genuine empty DAG — the F3 misleading-empty footgun). The `view:`
/// argument is still validated by the builtin; this seam only supplies the
/// answer. Production injects [`LiveInspect`]; isolated tests keep this
/// stand-in. Construct via [`Default`].
#[derive(Debug, Clone, Copy, Default)]
#[non_exhaustive]
pub struct NoWorkflow;

impl NoWorkflow {
    /// The honest « no live run state in this context » marker every view
    /// returns — `available: false` is the machine-readable signal a
    /// consumer branches on (vs a zero/empty shape it would mistake for a
    /// real empty run).
    fn unavailable(view: &str) -> serde_json::Value {
        serde_json::json!({
            "available": false,
            "view": view,
            "reason": "nika:inspect has no live run context here — this dispatcher \
                       was composed without a workflow introspection source (the \
                       runtime does not yet expose its live DAG/records/cost to the \
                       in-workflow builtin)",
        })
    }
}

impl WorkflowIntrospect for NoWorkflow {
    fn cost(&self) -> serde_json::Value {
        Self::unavailable("cost")
    }
    fn records(&self) -> serde_json::Value {
        Self::unavailable("records")
    }
    fn dag_info(&self) -> serde_json::Value {
        Self::unavailable("dag_info")
    }
    fn threads(&self) -> serde_json::Value {
        Self::unavailable("threads")
    }
}

// ─── the dispatcher ──────────────────────────────────────────────────────

/// The stdlib-builtin dispatcher over its injected seams (live count = the
/// catalog's, never prose).
///
/// Kernel seams: `F` filesystem (file 5) · `H` http (fetch · notify · the
/// image plane) · `C` clock (wait · date). Local seams: `Em` event content
/// (log · emit) · `P` prompter (prompt) · `W` workflow introspection
/// (inspect).
#[derive(Debug)]
pub struct BuiltinDispatcher<F, H, C, Em, P, W> {
    fs: Arc<F>,
    http: Arc<H>,
    clock: Arc<C>,
    /// Immutable compatibility value for direct calls without runtime context.
    jq_clock: JqClock,
    emitter: Arc<Em>,
    prompter: Arc<P>,
    workflow: Arc<W>,
    /// The declared `permits.fs` boundary the file builtins enforce at run
    /// time (spec §permits · `NIKA-SEC-004`). Defaults to
    /// [`FsBoundary::unbounded`] (enforce nothing · the pre-permits floor) —
    /// the composition root injects the workflow's boundary via
    /// [`BuiltinDispatcher::with_fs_boundary`].
    fs_boundary: FsBoundary,
    /// The IMAGE-PLANE http client (`nika:image_generate` provider calls) —
    /// `None` until the composition root wires it via
    /// [`BuiltinDispatcher::with_image_plane`]. Distinct from `http` (the
    /// fetch plane): image endpoints are const studio-fixed strings, so the
    /// provider-plane client (SSRF disabled · long transport ceiling) is the
    /// correct carrier — the fetch client's 30s idle guard would kill
    /// 60–120s image renders.
    image_http: Option<Arc<H>>,
    /// The TTS plane — the same provider-plane philosophy (SSRF-disabled
    /// client · const/config endpoints · wired via [`Self::with_tts_plane`]).
    tts_http: Option<Arc<H>>,
    /// Image-provider credentials (composition-root resolved · never read
    /// from the environment here).
    image_keys: image::ImageKeys,
    tts_keys: tts::TtsKeys,
    /// The host's own synthesizer behind `nika:tts_generate`'s `system`
    /// provider — `None` until the composition root wires it via
    /// [`Self::with_system_voice`] (a `system` call then refuses `-002`).
    system_voice: Option<tts::SystemVoice>,
    /// The run's write origins (what `nika:write`/`nika:edit` created or
    /// changed, originals kept aside) — `None` until the host wires its
    /// ledger via [`Self::with_write_origins`].
    write_origins: Option<Arc<WriteOrigins>>,
    /// The run's reads under a standing consent record (or in witness of one): every judged
    /// read is checked against its inventory, and once a read finds the world changed after a
    /// gate, every later call refuses. `None` outside such a run (no production door sets it
    /// yet).
    standing_reads: Option<Arc<standing_reads::StandingReads>>,
    /// The engine's record of closed runs' writes into state folders (spec 10 §The state
    /// folder), judged on every read and write of the run's builtins. `None`: no record.
    state_record: Option<Arc<permits::StateRecord>>,
}

impl<F, H, C, Em, P, W> BuiltinDispatcher<F, H, C, Em, P, W> {
    /// Compose the dispatcher over its seams (no fs boundary — the floor).
    #[must_use]
    pub fn new(
        fs: Arc<F>,
        http: Arc<H>,
        clock: Arc<C>,
        emitter: Arc<Em>,
        prompter: Arc<P>,
        workflow: Arc<W>,
    ) -> Self {
        Self {
            fs,
            http,
            clock,
            jq_clock: JqClock::at(nika_types::timestamp::Timestamp::EPOCH),
            emitter,
            prompter,
            workflow,
            fs_boundary: FsBoundary::unbounded(),
            image_http: None,
            tts_http: None,
            image_keys: image::ImageKeys::new(),
            tts_keys: tts::TtsKeys::new(),
            system_voice: None,
            write_origins: None,
            standing_reads: None,
            state_record: None,
        }
    }

    /// Bind jq's accepted clock forms to an initial compatibility value.
    ///
    /// Runtime calls carry their actual opening event stamp on each call.
    #[must_use]
    pub fn with_jq_clock(mut self, clock: JqClock) -> Self {
        self.jq_clock = clock;
        self
    }

    /// Set the `permits.fs` boundary the file builtins enforce (spec
    /// §permits · `NIKA-SEC-004`). The composition root derives it from the
    /// workflow's `permits.fs` block; an UNDECLARED boundary leaves the
    /// pre-permits floor in place. Builder form so the public `new`
    /// signature (and every call site) stays unchanged.
    #[must_use]
    pub fn with_fs_boundary(mut self, boundary: FsBoundary) -> Self {
        self.fs_boundary = boundary.with_standing(self.standing_reads.clone());
        self
    }

    /// Wire the IMAGE PLANE — the http client + provider keys that
    /// `nika:image_generate` calls real providers through. The composition
    /// root passes its PROVIDER-plane client (SSRF disabled for the fixed
    /// endpoint allowlist · long transport ceiling) and the env-resolved
    /// [`image::ImageKeys`]. Unwired, the mock provider still works and the
    /// real providers fail with the precise
    /// `NIKA-BUILTIN-IMAGE_GENERATE-002`.
    #[must_use]
    pub fn with_image_plane(mut self, http: Arc<H>, keys: image::ImageKeys) -> Self {
        self.image_http = Some(http);
        self.image_keys = keys;
        self
    }

    /// Wire the TTS plane (provider-plane client + composition-root keys)
    /// — `nika:tts_generate` cloud/local providers need it; mock never does.
    #[must_use]
    pub fn with_tts_plane(mut self, http: Arc<H>, keys: tts::TtsKeys) -> Self {
        self.tts_http = Some(http);
        self.tts_keys = keys;
        self
    }

    /// Wire the KEYLESS `system` voice — the host's own synthesizer (macOS
    /// `say` · Linux `espeak-ng`), which `nika:tts_generate` starts itself
    /// through `voice`'s runner: never the workflow's `exec:`, no
    /// `permits.exec`. The composition root decides the synthesizer;
    /// unwired, a `system` call refuses `NIKA-BUILTIN-TTS_GENERATE-002`.
    #[must_use]
    pub fn with_system_voice(mut self, voice: tts::SystemVoice) -> Self {
        self.system_voice = Some(voice);
        self
    }

    /// Record the run's write origins in `origins` (the host's ledger,
    /// read back by its teardown); `None` records nothing.
    #[must_use]
    pub fn with_write_origins(mut self, origins: Option<Arc<WriteOrigins>>) -> Self {
        self.write_origins = origins;
        self
    }

    /// Judge every read and write of this run in a state folder against the engine's record of
    /// closed runs' writes: a read is served only the bytes it holds, a resumed run's write is
    /// refused, and a closed run's write joins it.
    #[must_use]
    pub fn with_state_record(mut self, record: Option<Arc<permits::StateRecord>>) -> Self {
        self.state_record = record;
        self
    }

    /// Check every judged read of this run against a standing consent record's inventory.
    #[must_use]
    pub fn with_standing_world(self, world: &StandingWorld) -> Self {
        self.with_standing_reads(Some(Arc::clone(world.reads())))
    }

    /// [`Self::with_standing_world`] on the reads themselves (the crate's own tests).
    #[must_use]
    pub(crate) fn with_standing_reads(
        mut self,
        reads: Option<Arc<standing_reads::StandingReads>>,
    ) -> Self {
        self.fs_boundary = self.fs_boundary.with_standing(reads.clone());
        self.standing_reads = reads;
        self
    }

    /// The raw fs for the write-origins ledger: the engine's own reads, never checked against
    /// a standing consent record.
    fn ledger_fs(&self) -> &F {
        self.fs.as_ref()
    }

    /// The raw fs for the write side: where an output lands, the probes of a write's target,
    /// a removal, and an output the run itself names read back for its idempotent skip.
    fn landing_fs(&self) -> &F {
        self.fs.as_ref()
    }

    /// The raw fs the `permits.fs` boundary judges against (its own canonicalization).
    fn boundary_fs(&self) -> &F {
        self.fs.as_ref()
    }

    /// The refusal of every call once a read found the world a standing consent record bound
    /// changed after its gate.
    fn world_changed(&self) -> Option<BuiltinFailure> {
        self.standing_reads.as_ref()?.halt_refusal()
    }
}

impl<F, H, C, Em, P, W> BuiltinDispatcher<F, H, C, Em, P, W>
where
    F: FsReadDyn + FsWriteDyn + FsListDyn + FsMetaDyn,
    H: HttpGetDyn + HttpPostDyn,
    C: ClockDyn,
    Em: Emitter,
    P: Prompter,
    W: WorkflowIntrospect,
{
    /// Route one call to its builtin. `Err(ToolExecError)` = the
    /// dispatch plane (unknown tool · arg SHAPE the static ladder owns);
    /// `Ok(Err(BuiltinFailure))` = the tool ran and failed (spec codes).
    ///
    /// The `nika:` prefix is REQUIRED (the spec's invocation surface is
    /// `tool: "nika:<name>"`): a bare `read` is `NotFound`, so a model
    /// that drops the prefix gets corrective feedback instead of a
    /// silently-forgiven alias.
    async fn route_unlatched(
        &self,
        name: &str,
        args: &serde_json::Value,
        jq_clock: JqClock,
        deadline: Option<std::time::Duration>,
        (secrets, conn): (
            &nika_kernel::http::RequestSecrets,
            Option<&nika_kernel::http::CallConnection>,
        ),
    ) -> Result<(BuiltinOutcome, Option<String>), ToolExecError> {
        let args = args
            .as_object()
            .ok_or_else(|| ToolExecError::ExecutionFailed {
                name: name.to_owned(),
                reason: "builtin args must be a JSON object".to_owned(),
            })?;
        let Some(short) = name.strip_prefix(NAMESPACE) else {
            return Err(ToolExecError::NotFound {
                name: name.to_owned(),
            });
        };
        // A builtin's non-fatal diagnostic (the directories a `nika:glob`
        // left out, the files a `nika:grep` could not read) rides beside the
        // outcome — the value a consumer receives never changes.
        let mut warning = None;
        let routed = match short {
            // core 6
            "log" => Ok(core_tools::log(self.emitter.as_ref(), args)),
            "emit" => Ok(core_tools::emit(self.emitter.as_ref(), args)),
            "assert" => Ok(core_tools::assert(args)),
            "prompt" => Ok(core_tools::prompt(self.prompter.as_ref(), args)),
            "done" => Ok(core_tools::done()),
            "wait" => Ok(core_tools::wait(self.clock.as_ref(), args).await),
            // file 5 — each fs op is gated by the declared permits.fs
            // boundary FIRST (spec §permits · NIKA-SEC-004) — outside fails
            // before I/O · undeclared = no-op (the pre-permits floor). Every
            // op then runs against the JUDGED fs (NEP-0009 law 6 · the
            // builtin-arm fd-pin): reads are re-judged at open time and
            // opened O_NOFOLLOW, so a symlink swapped in after the judgment
            // can never be followed.
            "read" => Ok(self.guarded_read(args).await),
            "write" => Ok(self.guarded_write(args).await),
            "edit" => Ok(self.guarded_edit(args).await),
            // A write of its exact path: args, boundary, judged removal (no mkdir).
            "remove_file" => Ok(self.guarded_remove(args).await),
            // grep is a recursive READER rooted at `path:` (default `.`).
            "grep" => Ok(self.guarded_grep(args).await.map(|found| {
                warning = found.warning;
                found.hits
            })),
            // glob walks descendants of `.` (the kernel walk never crosses
            // `..` nor follows symlinked dirs), so its results are confined
            // to the cwd subtree by construction — gate on `.` being readable.
            "glob" => Ok(self.guarded_glob(args).await.map(|globbed| {
                warning = globbed.warning;
                globbed.paths
            })),
            // data 9
            "jq" => self.route_jq(name, args, jq_clock).await,
            "json_diff" => Ok(data::json_diff(args)),
            "validate" => Ok(data::validate(args)),
            "json_merge_patch" => Ok(data::json_merge_patch(args)),
            "convert" => Ok(data::convert(args)),
            "uuid" => Ok(date::uuid(args)),
            "date" => Ok(date::date(self.clock.as_ref(), args)),
            "hash" => Ok(data::hash(args)),
            // decide is PURE compute over its two args (spec 11 §nika:decide);
            // the ONE effectful form — a `bundle:` path — rides the permits.fs
            // READ boundary like any fs.read, gated inside the builtin.
            "decide" => Ok(decide::run(&self.judged(), &self.fs_boundary, args).await),
            // network 2 — fetch's `multipart:` file parts ride the SAME
            // permits.fs READ boundary as the file builtins (gated inside
            // resolve_multipart · the judged fs pins each file read).
            "fetch" => Ok(self
                .route_fetch(args, (jq_clock, deadline, secrets, conn, &mut warning))
                .await),
            "notify" => Ok(net::notify_with_secrets(self.http.as_ref(), args, secrets).await),
            // media 5 — provider calls ride dedicated planes (const endpoints);
            // saves gate each final path on the permits.fs boundary before I/O.
            "image_generate" => Ok(self.route_image_generate(args).await),
            "tts_generate" => Ok(self.route_tts(args).await),
            "chart" => Ok(self.guarded_chart(args).await),
            "image_fx" => Ok(self.route_image_fx(args).await),
            "image_compose" => Ok(self.route_image_compose(args).await),
            // introspection 2
            "compose" => Ok(core_tools::compose()),
            "inspect" => Ok(inspect::inspect(self.workflow.as_ref(), args)),
            _ => Err(ToolExecError::NotFound {
                name: name.to_owned(),
            }),
        };
        routed.map(|outcome| (outcome, warning))
    }

    /// [`Self::route_unlatched`] under a standing consent record's latch: once a read found the
    /// world the record bound changed after its gate, no builtin runs again; and a call whose own
    /// read latched it refuses whatever the tool did with the refused read (a walk that skips an
    /// unreadable file, a code of its own).
    async fn route(
        &self,
        name: &str,
        args: &serde_json::Value,
        jq_clock: JqClock,
        deadline: Option<std::time::Duration>,
        planes: (
            &nika_kernel::http::RequestSecrets,
            Option<&nika_kernel::http::CallConnection>,
        ),
    ) -> Result<(BuiltinOutcome, Option<String>), ToolExecError> {
        if let Some(refusal) = self.world_changed() {
            return Ok((Err(refusal), None));
        }
        let routed = (self.route_unlatched(name, args, jq_clock, deadline, planes)).await;
        match (routed, self.world_changed()) {
            (Ok((_, warning)), Some(refusal)) => Ok((Err(refusal), warning)),
            (routed, _) => routed,
        }
    }

    /// The `nika:jq` plumbing (kept out of `route`'s match for the
    /// fn-length budget). jq is synchronous CPU (jaq eval) with
    /// model-controlled cost — it runs on the blocking pool so a heavy
    /// expression can't starve the async executor (the nika-ocr/a11y
    /// precedent).
    ///
    /// CANCEL SAFETY: dropping this future cancels the evaluation's
    /// [`JqCancel`]: a helper process running it is closed; one in process
    /// runs to its end on its pool thread.
    async fn route_jq(
        &self,
        name: &str,
        args: &Args,
        clock: JqClock,
    ) -> Result<BuiltinOutcome, ToolExecError> {
        let owned = args.clone();
        let cancel = JqCancel::new();
        let _cancelled_on_drop = cancel.on_drop();
        tokio::task::spawn_blocking(move || cancel.scope(|| data::jq_with_clock(&owned, clock)))
            .await
            .map_err(|e| ToolExecError::ExecutionFailed {
                name: name.to_owned(),
                reason: format!("jq evaluation task failed: {e}"),
            })
    }

    /// The `nika:image_fx` plumbing (kept out of `route`'s match for the
    /// fn-length budget — pure delegation). Media 3: a pure deterministic
    /// transform — NO provider plane, NO keys, NO clock; input read + `out:`
    /// write both ride the permits.fs boundary; pixel work runs on the
    /// blocking pool.
    async fn route_image_fx(&self, args: &Args) -> BuiltinOutcome {
        self.refuse_state_output(args, "out").await?;
        image_fx::run(
            (self.landing_fs(), &self.judged()),
            self.emitter.as_ref(),
            &self.fs_boundary,
            args,
        )
        .await
    }

    /// The `nika:image_compose` plumbing (pure delegation): every input read
    /// is gated on the permits.fs boundary and rides the judged fs (the
    /// at-open re-judgment · the final-component pin); the `out:` artifact
    /// write and its idempotence read keep the raw fs (the chart precedent).
    async fn route_image_compose(&self, args: &Args) -> BuiltinOutcome {
        self.refuse_state_output(args, "out").await?;
        image_compose::run(
            self.landing_fs(),
            &self.judged(),
            self.emitter.as_ref(),
            &self.fs_boundary,
            args,
        )
        .await
    }

    /// The `nika:fetch` plumbing (kept out of `route`'s match for the fn-length budget — pure
    /// delegation): the task's deadline bounds the request, read on the dispatcher's clock.
    async fn route_fetch(
        &self,
        args: &Args,
        (jq_clock, deadline, secrets, connection, warning): (
            JqClock,
            Option<std::time::Duration>,
            &nika_kernel::http::RequestSecrets,
            Option<&nika_kernel::http::CallConnection>,
            &mut Option<String>,
        ),
    ) -> BuiltinOutcome {
        let (outcome, said) = net::fetch_with_echo(
            self.http.as_ref(),
            &self.judged(),
            &self.fs_boundary,
            args,
            jq_clock,
            (deadline, secrets, connection, self.clock.as_ref()),
        )
        .await;
        // The echo scan's warning rides the seam's own lane, as a glob's does.
        *warning = said;
        outcome
    }

    /// The `nika:image_generate` plumbing (kept out of `route`'s match for the fn-length budget,
    /// pure delegation): it lands its outputs on the landing view and reads its inputs through
    /// the judged one.
    async fn route_image_generate(&self, args: &Args) -> BuiltinOutcome {
        self.refuse_state_output(args, "output_dir").await?;
        image::generate(
            self.landing_fs(),
            &self.judged(),
            self.image_http.as_deref(),
            &self.image_keys,
            self.clock.as_ref(),
            self.emitter.as_ref(),
            &self.fs_boundary,
            args,
        )
        .await
    }

    /// The `nika:tts_generate` plumbing (kept out of `route`'s match for
    /// the fn-length budget — pure delegation).
    async fn route_tts(&self, args: &Args) -> BuiltinOutcome {
        self.refuse_state_output(args, "output_dir").await?;
        let planes = tts::Planes {
            http: self.tts_http.as_deref(),
            keys: &self.tts_keys,
            system: self.system_voice.as_ref(),
        };
        tts::generate(
            self.landing_fs(),
            &planes,
            self.clock.as_ref(),
            self.emitter.as_ref(),
            &self.fs_boundary,
            args,
        )
        .await
    }

    /// The shared early ladder for the `path:`-keyed fs ops: enforce every
    /// `access` direction the op needs on its `path:` arg · a path that
    /// resolves outside the boundary fails (`NIKA-SEC-004`) before any I/O,
    /// the capability boundary, not the I/O, is the gate. When `path:` is
    /// absent the op runs (its own arg ladder surfaces the missing-arg
    /// error · the boundary has nothing to confine).
    async fn enforce_fs_path(
        &self,
        args: &Args,
        accesses: &[permits::FsAccess],
    ) -> Result<(), BuiltinFailure> {
        if let Some(path) = args.get("path").and_then(serde_json::Value::as_str) {
            for &access in accesses {
                self.fs_boundary
                    .enforce(self.boundary_fs(), path, access)
                    .await?;
            }
            // #433 option C · a declared write permit auto-creates the target
            // tree (the permit IS the intent), so `nika:write`'s own
            // `create_dirs` gate finds the parent present and writes — the
            // declared-intent case now matches `nika:chart`. Only for WRITE
            // access; a read op never materializes a directory.
            if accesses.contains(&permits::FsAccess::Write) {
                // A resumed run never writes a state folder, its folders included: refused before
                // any is made (spec 10 §The state folder).
                let judged = self.judged();
                judged
                    .state_write(std::path::Path::new(path))
                    .await
                    .map_err(|error| {
                        judged_fs::judged_refusal(&error).unwrap_or_else(|| {
                            BuiltinFailure::new(permits::AUTH_STATE, error.to_string())
                        })
                    })?;
                self.fs_boundary
                    .ensure_write_parent(self.boundary_fs(), path)
                    .await;
                // The parents now exist: the write is judged again as the folders stand, so a
                // state folder made or replaced while they were created is judged before the
                // write opens it.
                self.fs_boundary
                    .enforce_unwitnessed(self.boundary_fs(), path, permits::FsAccess::Write)
                    .await?;
            }
        }
        Ok(())
    }

    /// The judged view every fs-builtin READ runs against (NEP-0009 law 6 ·
    /// the builtin-arm fd-pin closing the enforce→open race): re-enforces
    /// at open time, then opens `O_NOFOLLOW` so a symlink swapped in after
    /// the judgment is refused by the kernel, never followed. Writes keep
    /// the atomic temp+rename lane (already non-following at the
    /// destination), judged on the file they land on beside the project
    /// file of its folder.
    fn judged(&self) -> judged_fs::JudgedFs<'_, F> {
        judged_fs::JudgedFs::new(self.fs.as_ref(), &self.fs_boundary)
            .with_standing(self.standing_reads.as_deref())
            .with_state(self.state_record.as_deref())
    }

    /// `nika:read` under the boundary: the early coded gate, then the
    /// pinned read.
    async fn guarded_read(&self, args: &Args) -> BuiltinOutcome {
        self.enforce_fs_path(args, &[permits::FsAccess::Read])
            .await
            .map_err(|refused| file::read_refused(refused, args))?;
        let output = file::read(&self.judged(), args).await?;
        if let (Some(origins), Some(path)) = (
            self.write_origins.as_deref(),
            args.get("path").and_then(serde_json::Value::as_str),
        ) {
            origins.has_read(path, &output);
        }
        Ok(output)
    }

    /// `nika:write` under the boundary: the gate, then the atomic write
    /// (delegated through the judged view · already non-following).
    async fn guarded_write(&self, args: &Args) -> BuiltinOutcome {
        self.enforce_fs_path(args, &[permits::FsAccess::Write])
            .await?;
        self.note_write_origin(args, Change::Write).await?;
        let written = file::write_probed(&self.judged(), self.landing_fs(), args).await;
        self.note_written(args, written.is_ok()).await;
        if written.is_ok() {
            // The bytes that landed are the content's, built the one way the write built them.
            let bytes = file::write_content(args, "NIKA-BUILTIN-WRITE-001").ok();
            self.note_landed(args, bytes.as_deref());
        }
        written
    }

    /// Before a judged change of a file, record what stood at its path (the
    /// ledger's copy is the engine's, through the raw fs and its pin, never a
    /// read the workflow makes). A resumed run is refused a change that would
    /// destroy the only copy of bytes it does not know, with a way out that
    /// lets that very task go on.
    async fn note_write_origin(&self, args: &Args, change: Change) -> Result<(), BuiltinFailure> {
        let (Some(origins), Some(path)) = (
            self.write_origins.as_deref(),
            args.get("path").and_then(serde_json::Value::as_str),
        ) else {
            return Ok(());
        };
        let fs = self.ledger_fs();
        let noted = match change {
            Change::Write | Change::Edit => origins.note(fs, path).await,
            Change::Removal => origins.note_unseen(fs, path, true).await,
        };
        noted.map_err(|why| {
            let code = match change {
                Change::Write => "NIKA-BUILTIN-WRITE-001",
                Change::Edit => "NIKA-BUILTIN-EDIT-002",
                Change::Removal => "NIKA-BUILTIN-REMOVE_FILE-002",
            };
            // Only a write goes on without the file, and one a resume put back returns to
            // the quarantine when this leg fails, then to its path.
            let way_out = if matches!(change, Change::Write) && !origins.was_put_back(path) {
                format!(", or move `{path}` somewhere else")
            } else {
                String::new()
            };
            let folder = origins.staging().parent().unwrap_or(origins.staging());
            BuiltinFailure::new(
                code,
                format!(
                    "`{path}` was left as it is: it holds something this run does not recognise, \
                     which may be your own work, and no copy of it could be kept in `{}` \
                     ({why}). Fix what stopped the copy{way_out}, then resume the run",
                    folder.display()
                ),
            )
        })
    }

    /// After a judged write was tried: when it `landed`, record the digest of a
    /// created file's bytes, so a later run can tell them from a person's edit.
    /// A write marked `keep_on_failure: true` also records the digest of the
    /// very bytes it wrote: a failed run keeps the file only while it still
    /// holds them.
    async fn note_written(&self, args: &Args, landed: bool) {
        let (Some(origins), Some(path)) = (
            self.write_origins.as_deref(),
            args.get("path").and_then(serde_json::Value::as_str),
        ) else {
            return;
        };
        let fs = self.ledger_fs();
        origins.tried(fs, path, landed).await;
        if landed {
            let marked = args.get("keep_on_failure") == Some(&serde_json::Value::Bool(true));
            let report = marked
                .then(|| file::write_content(args, "NIKA-BUILTIN-WRITE-001").ok())
                .flatten()
                .map(|bytes| -> [u8; 32] { <sha2::Sha256 as sha2::Digest>::digest(&bytes).into() });
            origins.wrote(fs, path, report).await;
        }
    }

    /// After a write landed, hand it to the standing witness (spec 10, standing consent (b)):
    /// its bytes' keyed checksum is kept for the journal, and bytes other than the inventory's
    /// make the path the run's own state. `bytes` are the ones the builtin wrote; `None` (they
    /// could not be rebuilt) leaves the path unjudged.
    fn note_landed(&self, args: &Args, bytes: Option<&[u8]>) {
        let (Some(reads), Some(path)) = (
            self.standing_reads.as_deref(),
            args.get("path").and_then(serde_json::Value::as_str),
        ) else {
            return;
        };
        reads.landed(std::path::Path::new(path), bytes);
    }

    /// A chart's, an image's or speech's output named by `key` never lands in a state folder:
    /// refused before any work, a provider call included (`NIKA-AUTH-013`).
    async fn refuse_state_output(&self, args: &Args, key: &str) -> Result<(), BuiltinFailure> {
        match args.get(key).and_then(serde_json::Value::as_str) {
            Some(path) => permits::refuse_state_output(self.boundary_fs(), path).await,
            None => Ok(()),
        }
    }

    /// `nika:edit` under the boundary: gated BOTH directions; the read
    /// phase rides the pin, the write phase the atomic lane.
    async fn guarded_edit(&self, args: &Args) -> BuiltinOutcome {
        self.enforce_fs_path(args, &[permits::FsAccess::Read, permits::FsAccess::Write])
            .await?;
        self.note_write_origin(args, Change::Edit).await?;
        let landed = file::edit_landing(&self.judged(), args).await;
        self.note_written(args, landed.is_ok()).await;
        let (path, text) = landed?;
        // The bytes that landed are the text the edit wrote.
        self.note_landed(args, Some(text.as_bytes()));
        Ok(path)
    }

    /// `nika:remove_file` under the boundary: its arguments and the gate, then
    /// the judged removal, before which the ledger holds the bytes a resumed
    /// run does not know.
    async fn guarded_remove(&self, args: &Args) -> BuiltinOutcome {
        let path = file::admit_removal(self.boundary_fs(), &self.fs_boundary, args).await?;
        self.note_write_origin(args, Change::Removal).await?;
        let removed = file::remove_admitted(&self.judged(), path).await;
        // No write landed there: only whether the held bytes still stand is read back.
        self.note_written(args, false).await;
        removed
    }

    /// `nika:chart` under the boundary — gate the `out:` artifact (WRITE),
    /// the `.vl.json` file `compile_to: vega_lite` writes beside it (WRITE)
    /// and the optional `data.path` source (READ) BEFORE any compute.
    async fn guarded_chart(&self, args: &Args) -> BuiltinOutcome {
        if let Some(out) = args.get("out").and_then(serde_json::Value::as_str) {
            self.fs_boundary
                .enforce_output(self.boundary_fs(), out)
                .await?;
            // The `.vl.json` beside `out` is a second write, judged and recorded as `out` is,
            // before any folder is made: a grant of the svg alone admits no file beside it.
            let vega = chart::vega_target(args);
            if let Some(vega) = &vega {
                self.fs_boundary
                    .enforce_output(self.boundary_fs(), vega)
                    .await?;
            }
            // #433 option C · same declared-intent tree creation as
            // `guarded_fs` — chart's `.vl.json` sibling shares the directory.
            self.fs_boundary
                .ensure_write_parent(self.boundary_fs(), out)
                .await;
            // The folders now exist: both files are judged again where they lead.
            for file in std::iter::once(out).chain(vega.as_deref()) {
                self.fs_boundary
                    .enforce_unwitnessed(self.boundary_fs(), file, permits::FsAccess::Write)
                    .await?;
            }
        }
        if let Some(src) = args
            .get("data")
            .and_then(|d| d.get("path"))
            .and_then(serde_json::Value::as_str)
        {
            self.fs_boundary
                .enforce(self.boundary_fs(), src, permits::FsAccess::Read)
                .await?;
        }
        // The `data.path` source reads through the judged view (re-judged at open, read through
        // the pin, held to a standing consent record); the save lane keeps the landing fs: it
        // re-reads the WRITE-permitted artifact for the idempotence law (chart.rs `save`), which
        // a READ-judged view would refuse under a write-only grant.
        chart::render((self.landing_fs(), &self.judged()), args).await
    }

    /// `nika:grep` under the boundary — a recursive READ rooted at `path:`
    /// (default `.`). Gate the root, then run against the judged fs: the
    /// per-file reads ride the fd-pin (a leaf swapped to an escaping
    /// symlink mid-walk is skipped, never followed).
    async fn guarded_grep(&self, args: &Args) -> Result<file::Grepped, BuiltinFailure> {
        let root = args
            .get("path")
            .and_then(serde_json::Value::as_str)
            .unwrap_or(".");
        self.fs_boundary
            .enforce_walk(self.boundary_fs(), root)
            .await?;
        file::grep_reported(&self.judged(), &self.fs_boundary, args).await
    }

    /// `nika:glob` under the boundary — the walk never crosses `..` nor
    /// follows symlinked dirs (kernel `glob` contract), so its hits are
    /// confined to the WALK ROOT's subtree. Gate on that root being readable:
    /// `.` for a relative pattern (the cwd subtree), the absolute literal-dir
    /// prefix for an absolute one — so an absolute glob (F2) that targets a
    /// path OUTSIDE the declared `permits.fs` boundary is refused (NIKA-SEC-004)
    /// before the walk, not silently honoured. When `pattern:` is absent the
    /// gate falls to `.` and the glob's own arg ladder surfaces the error.
    /// The value is the file list; the report of the directories the walk
    /// left out rides beside it (the OBS-E `warning` · V9 wave 3 p10).
    async fn guarded_glob(&self, args: &Args) -> Result<file::Globbed, BuiltinFailure> {
        let root = args
            .get("pattern")
            .and_then(serde_json::Value::as_str)
            .map_or(std::borrow::Cow::Borrowed("."), file::glob_walk_root);
        self.fs_boundary
            .enforce_walk(self.boundary_fs(), root.as_ref())
            .await?;
        file::glob_reported(&self.judged(), &self.fs_boundary, args).await
    }
}

/// Render a builtin outcome into the wire `ToolResult`.
///
/// A success carries BOTH planes (the MCP `content` + `structuredContent`
/// split · see `ToolResult`): `content` is the TEXT view an agent loop /
/// LLM reads (string verbatim · everything else compact-JSON), and
/// `structured` is the builtin's REAL typed value — so a `nika:glob`
/// array reaches `tasks.X.output` as an array, not a stringified one. The
/// two planes never disagree; `content` is just `structured` rendered to
/// text.
fn render(call_id: &str, outcome: BuiltinOutcome) -> ToolResult {
    match outcome {
        Ok(value) => {
            let content = match &value {
                // Strings carry verbatim (a read file is its content, not
                // a JSON-quoted string); everything else compact-JSON.
                serde_json::Value::String(text) => text.clone(),
                other => other.to_string(),
            };
            ToolResult::success(call_id, content).with_structured(value)
        }
        Err(failure) => {
            // Carry the failure's spec code + retry class on the result's
            // error-metadata plane (BUG-D) — the `invoke` verb reads it so a
            // transient `nika:fetch` (HTTP 503/429 · DNS · connection) stays
            // retryable and the author's `on_codes:` filters on the builtin's
            // own code (`NIKA-BUILTIN-FETCH-001`), instead of every tool
            // error flattening to a non-retryable `NIKA-451`. `content` keeps
            // the `<code> · <message>` text view the agent loop reads.
            // What the call had already billed rides the same typed details
            // (C-D3): the run's ledger debits it, the cap sees it.
            let mut details = public_details(failure.details.as_ref());
            if let Some(spent) = failure.spent {
                details = details.with_spent(spent);
            }
            if let Some(stopped) = failure.redirect {
                details = details.with_redirect(stopped);
            }
            if let Some(class) = failure.failure {
                details = details.with_failure(class);
            }
            ToolResult::error(call_id, format!("{} · {}", failure.code, failure.message))
                .with_error_meta(
                    ToolErrorMeta::new(Some(failure.code.to_owned()), failure.transient)
                        .with_details(details),
                )
        }
    }
}

/// The failure facts that cross into the engine's error plane (stdlib §Status
/// as data): a typed allowlist owned at this one builtin→wire seam. Only the
/// received HTTP `status_code` (an integer an HTTP transport can report,
/// 100..=999), the call's `accepted` set (re-read through its one validator,
/// `nika_cap::fetch_response_statuses`) and the bot `challenge` an answer's
/// headers named (re-judged against the fetch's own closed list) cross. Every
/// other key (a provider's
/// text, a URL, a body, a wrapped cause) and every malformed value stay
/// behind, never coerced.
fn public_details(details: Option<&serde_json::Value>) -> ToolErrorDetails {
    let mut public = ToolErrorDetails::new();
    let Some(details) = details.and_then(serde_json::Value::as_object) else {
        return public;
    };
    if let Some(status) = details
        .get("status_code")
        .and_then(serde_json::Value::as_u64)
        .and_then(|status| u16::try_from(status).ok())
        .filter(|status| (100..=999).contains(status))
    {
        public = public.with_status_code(status);
    }
    if let Some(accepted) = details.get("accepted").and_then(|set| {
        nika_cap::fetch_response_statuses(&serde_json::json!({ "accept": set })).ok()
    }) {
        public = public.with_accepted(accepted);
    }
    // A bot challenge crosses only as the fetch names one (#2459): a header and a member of its
    // own closed list, never a server's free text.
    if let Some((header, value)) = details
        .get("challenge")
        .and_then(|named| {
            Some((
                named.get("header")?.as_str()?,
                named.get("value")?.as_str()?,
            ))
        })
        .filter(|(header, value)| net::names_a_challenge(header, value))
    {
        public = public.with_challenge(FetchChallenge::new(header, value));
    }
    public
}

impl<F, H, C, Em, P, W> ToolExecuteDyn for BuiltinDispatcher<F, H, C, Em, P, W>
where
    F: FsReadDyn + FsWriteDyn + FsListDyn + FsMetaDyn + Send + Sync,
    H: HttpGetDyn + HttpPostDyn + Send + Sync,
    C: ClockDyn + Send + Sync,
    Em: Emitter,
    P: Prompter,
    W: WorkflowIntrospect,
{
    async fn execute(&self, call: ToolCall) -> Result<ToolResult, ToolExecError> {
        if let Some(refused) = image::engine_only_refused(&call) {
            return Ok(render(call.id.as_str(), Err(refused)));
        }
        if let Some(refused) = file::mark_refused(&call) {
            return Ok(render(call.id.as_str(), Err(refused)));
        }
        let jq_clock = call.run_start().map_or(self.jq_clock, |run_start| {
            JqClock::at(nika_types::timestamp::Timestamp::from_unix_ns(
                run_start.unix_ns(),
            ))
        });
        let (outcome, warning) = self
            .route(
                &call.name,
                &call.input,
                jq_clock,
                call.deadline(),
                (call.secrets(), call.connection()),
            )
            .await?;
        let result = render(call.id.as_str(), outcome);
        // A builtin's non-fatal diagnostic rides the seam's own lane —
        // beside the value, never inside it (`ToolResult::warning`).
        Ok(match warning {
            Some(warning) => result.with_warning(warning),
            None => result,
        })
    }
}

impl<F, H, C, Em, P, W> ToolBatchDyn for BuiltinDispatcher<F, H, C, Em, P, W>
where
    F: FsReadDyn + FsWriteDyn + FsListDyn + FsMetaDyn + Send + Sync,
    H: HttpGetDyn + HttpPostDyn + Send + Sync,
    C: ClockDyn + Send + Sync,
    Em: Emitter,
    P: Prompter,
    W: WorkflowIntrospect,
{
    async fn execute_batch(&self, calls: Vec<ToolCall>) -> Vec<Result<ToolResult, ToolExecError>> {
        let mut results = Vec::with_capacity(calls.len());
        for call in calls {
            results.push(self.execute(call).await);
        }
        results
    }
}

impl<F, H, C, Em, P, W> ToolDefinitionProviderDyn for BuiltinDispatcher<F, H, C, Em, P, W>
where
    F: FsReadDyn + FsWriteDyn + FsListDyn + FsMetaDyn + Send + Sync,
    H: HttpGetDyn + HttpPostDyn + Send + Sync,
    C: ClockDyn + Send + Sync,
    Em: Emitter,
    P: Prompter,
    W: WorkflowIntrospect,
{
    async fn tool_defs(
        &self,
    ) -> Result<Vec<nika_kernel::ai::provider::ToolDef>, nika_kernel::ai::tool_defs::ToolDefsError>
    {
        Ok(defs::tool_defs())
    }
}

// ─── shared arg helpers (dispatch-plane shape rules · crate spec §3) ────

pub(crate) type Args = serde_json::Map<String, serde_json::Value>;

/// What a judged builtin is about to do to the file its `path:` names.
#[derive(Debug, Clone, Copy)]
enum Change {
    /// `nika:write`.
    Write,
    /// `nika:edit`.
    Edit,
    /// `nika:remove_file`.
    Removal,
}

/// A required string argument (the static `builtin_shape` ladder catches
/// violations pre-run; this is the runtime defense for the same shape).
pub(crate) fn req_str<'a>(
    args: &'a Args,
    key: &str,
    code: &'static str,
) -> Result<&'a str, BuiltinFailure> {
    args.get(key)
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| BuiltinFailure::new(code, format!("`{key}:` (string) is required")))
}

/// An optional string argument (absent OR a string · anything else fails).
pub(crate) fn opt_str<'a>(
    args: &'a Args,
    key: &str,
    code: &'static str,
) -> Result<Option<&'a str>, BuiltinFailure> {
    match args.get(key) {
        None => Ok(None),
        Some(serde_json::Value::String(text)) => Ok(Some(text.as_str())),
        Some(_) => Err(BuiltinFailure::new(
            code,
            format!("`{key}:` must be a string when present"),
        )),
    }
}

/// A strict optional boolean — absent → `default`, a real JSON boolean → its
/// value, anything else → a LOUD `code` arg error.
///
/// This is the ONE boolean-arg reader (there is no silent-coercion variant by
/// design). The prior `opt_bool` read every non-bool as the default via
/// `as_bool().unwrap_or(default)`, which silently INVERTS a flag's intent: an
/// authored `overwrite: "false"` (a string, the common YAML/JSON slip) parsed
/// as `None` → `unwrap_or(true)` → the file was overwritten — a data-loss
/// footgun the static `check` did not catch (it validates arg KEYS and schema
/// satisfiability, not literal value types). Reading a non-bool as a hard error
/// is the only safe contract for a flag whose wrong value inverts behavior.
pub(crate) fn strict_bool(
    args: &Args,
    key: &str,
    default: bool,
    code: &'static str,
) -> Result<bool, BuiltinFailure> {
    match args.get(key) {
        None => Ok(default),
        Some(serde_json::Value::Bool(b)) => Ok(*b),
        Some(other) => Err(BuiltinFailure::new(
            code,
            format!("`{key}:` must be a boolean (true/false), not {other}"),
        )),
    }
}

/// A strict optional `u64` arg — absent → `None`, a real JSON non-negative
/// integer → `Some(n)`, anything else (a string `"3"`, a float, a negative,
/// a boolean) → a LOUD error. The numeric sibling of [`strict_bool`] and
/// [`opt_str`]: a PRESENT non-integer is an authoring bug, never silently the
/// default. Closes the `count: "3"` footgun — a lax `and_then(as_u64)` reads
/// the string as `None` and falls through to the "unbounded" default (e.g.
/// `nika:edit` replacing EVERY match instead of the intended 3).
pub(crate) fn strict_u64(
    args: &Args,
    key: &str,
    code: &'static str,
) -> Result<Option<u64>, BuiltinFailure> {
    match args.get(key) {
        None => Ok(None),
        Some(v) => v.as_u64().map(Some).ok_or_else(|| {
            BuiltinFailure::new(
                code,
                format!("`{key}:` must be a non-negative integer, not {v}"),
            )
        }),
    }
}

/// An optional list of strings — absent → `None`, a JSON array whose every
/// item is a string → `Some(list)`, anything else (a comma string, a mixed
/// array, an object) → a LOUD `code` arg error. The list sibling of
/// [`strict_bool`] and [`strict_u64`]: a PRESENT malformed list is an
/// authoring bug, never silently the default — a `columns: "a,b"` that fell
/// back to the sorted header would hand the requester the order they did
/// not ask for, with no finding to say so.
pub(crate) fn opt_string_list(
    args: &Args,
    key: &str,
    code: &'static str,
) -> Result<Option<Vec<String>>, BuiltinFailure> {
    let Some(value) = args.get(key) else {
        return Ok(None);
    };
    let malformed = || {
        BuiltinFailure::new(
            code,
            format!("`{key}:` must be a list of strings, not {value}"),
        )
    };
    value
        .as_array()
        .ok_or_else(malformed)?
        .iter()
        .map(|item| item.as_str().map(str::to_owned).ok_or_else(malformed))
        .collect::<Result<Vec<_>, _>>()
        .map(Some)
}

#[cfg(test)]
pub(crate) mod test_rig {
    use super::*;
    use nika_kernel_mock::{MockClock, MockFs, MockHttp};

    /// The standard test dispatcher over kernel mocks + local nulls.
    pub(crate) type TestDispatcher =
        BuiltinDispatcher<MockFs, MockHttp, MockClock, NullEmitter, NonInteractive, NoWorkflow>;

    pub(crate) fn dispatcher(fs: MockFs, http: MockHttp, clock: MockClock) -> TestDispatcher {
        BuiltinDispatcher::new(
            Arc::new(fs),
            Arc::new(http),
            Arc::new(clock),
            Arc::new(NullEmitter),
            Arc::new(NonInteractive),
            Arc::new(NoWorkflow),
        )
    }

    pub(crate) fn call(name: &str, args: serde_json::Value) -> ToolCall {
        ToolCall::new("t-1", name, args)
    }
}

#[cfg(test)]
mod tests {
    use super::test_rig::{call, dispatcher};
    use super::*;
    use nika_kernel_mock::{MockClock, MockFs, MockHttp};

    fn rig() -> test_rig::TestDispatcher {
        dispatcher(MockFs::new(), MockHttp::new(), MockClock::new())
    }

    #[tokio::test]
    async fn unknown_builtin_is_dispatch_plane_not_found() {
        let err = rig()
            .execute(call("nika:ghost", serde_json::json!({})))
            .await
            .expect_err("unknown tool");
        assert!(matches!(err, ToolExecError::NotFound { name } if name == "nika:ghost"));
    }

    #[tokio::test]
    async fn the_namespace_prefix_is_required() {
        // A bare `uuid` (model dropped the prefix) is NotFound — corrective
        // feedback, not a silently-forgiven alias (the spec's invocation
        // surface is `tool: "nika:<name>"`).
        let bare = rig()
            .execute(call("uuid", serde_json::json!({})))
            .await
            .expect_err("bare name");
        assert!(matches!(bare, ToolExecError::NotFound { name } if name == "uuid"));
        // Foreign namespaces never route here either.
        let mcp = rig()
            .execute(call("mcp:server/tool", serde_json::json!({})))
            .await
            .expect_err("foreign namespace");
        assert!(matches!(mcp, ToolExecError::NotFound { .. }));
    }

    #[tokio::test]
    async fn non_object_args_are_dispatch_plane_failures() {
        let err = rig()
            .execute(call("nika:hash", serde_json::json!("not-an-object")))
            .await
            .expect_err("bad arg shape");
        assert!(matches!(err, ToolExecError::ExecutionFailed { .. }));
    }

    #[tokio::test]
    async fn direct_call_uses_the_immutable_compatibility_clock() {
        let dispatcher = rig().with_jq_clock(JqClock::at(
            nika_types::timestamp::Timestamp::from_unix_ns(30_000_000),
        ));
        let result = dispatcher
            .execute(call(
                "nika:jq",
                serde_json::json!({"input": null, "expression": "now"}),
            ))
            .await
            .expect("dispatches");
        assert_eq!(result.content, "0.03");
    }

    #[tokio::test]
    async fn done_is_rejected_outside_an_agent_loop() {
        let result = rig()
            .execute(call("nika:done", serde_json::json!({})))
            .await
            .expect("dispatches");
        assert!(result.is_error);
        assert!(
            result.content.starts_with("NIKA-BUILTIN-DONE-001"),
            "{}",
            result.content
        );
    }

    #[tokio::test]
    async fn every_registered_def_routes_and_every_route_is_defined() {
        // Closure both ways: each advertised ToolDef name dispatches to a
        // real builtin (NotFound would betray a registry/route drift)…
        let rig = rig();
        for def in tool_defs() {
            if def.name == "nika:done" {
                continue; // routes, but always rejects — asserted above
            }
            let outcome = rig.execute(call(&def.name, serde_json::json!({}))).await;
            assert!(outcome.is_ok(), "{} must route (got {outcome:?})", def.name);
        }
        // …and the count is the canonical 30 (stdlib v0.1 · +compose per
        // ADR-096 · +image_generate stdlib §Media · +tts_generate §Audio ·
        // +decide spec 11 W-DEC · +remove_file §nika:remove_file ·
        // +image_compose §Media #5).
        assert_eq!(tool_defs().len(), 30);
    }

    #[tokio::test]
    async fn batch_is_the_sequential_map() {
        let results = rig()
            .execute_batch(vec![
                call("nika:uuid", serde_json::json!({})),
                call("nika:ghost", serde_json::json!({})),
            ])
            .await;
        assert_eq!(results.len(), 2);
        assert!(results[0].is_ok());
        assert!(results[1].is_err());
    }

    #[tokio::test]
    async fn fetch_through_the_dispatcher_extracts_markdown() {
        // The agent's REAL path: ToolCall → dispatcher → fetch → extract
        // (not the unit fn) — pins the route + the wire ToolResult shape.
        let http = MockHttp::new().enqueue_ok(
            200,
            b"<html><body><h1>Wire</h1><p>Through the dispatcher.</p></body></html>".to_vec(),
        );
        let dispatcher = test_rig::dispatcher(MockFs::new(), http, MockClock::new());
        let result = dispatcher
            .execute(call(
                "nika:fetch",
                serde_json::json!({ "url": "https://x.test" }),
            ))
            .await
            .expect("dispatches");
        assert!(!result.is_error, "{}", result.content);
        assert!(result.content.contains("# Wire"), "{}", result.content);
        assert!(result.content.contains("Through the dispatcher."));

        // And the failure plane: a spec-code failure rides ToolResult,
        // never the dispatch plane.
        let http = MockHttp::new().enqueue_ok(404, Vec::new());
        let dispatcher = test_rig::dispatcher(MockFs::new(), http, MockClock::new());
        let result = dispatcher
            .execute(call(
                "nika:fetch",
                serde_json::json!({ "url": "https://x.test" }),
            ))
            .await
            .expect("dispatches");
        assert!(result.is_error);
        assert!(
            result.content.starts_with("NIKA-BUILTIN-FETCH-001"),
            "{}",
            result.content
        );
    }

    #[tokio::test]
    async fn tool_defs_seam_serves_the_catalog() {
        let defs = ToolDefinitionProviderDyn::tool_defs(&rig())
            .await
            .expect("enumerates");
        assert_eq!(defs.len(), 30);
        assert!(defs.iter().all(|d| d.name.starts_with(NAMESPACE)));
        assert!(defs.iter().all(|d| !d.description.is_empty()));
        assert!(
            defs.iter().all(|d| d.parameters.is_object()),
            "every def carries a JSON-Schema params object"
        );
    }

    #[test]
    fn non_interactive_never_answers() {
        // Pins all three NonInteractive methods at None (the headless
        // contract that forces `default:`-or-fail upstream).
        assert_eq!(NonInteractive.confirm("?"), None);
        assert_eq!(NonInteractive.input("?"), None);
        assert_eq!(NonInteractive.choice("?", &["a".to_owned()]), None);
    }

    #[test]
    fn string_success_carries_verbatim_and_structured_serializes() {
        // content = the TEXT view (string verbatim · everything else
        // compact-JSON); structured = the REAL typed value (the invoke
        // dataflow's signal · BUG#3 fix). The two planes agree.
        let text = render("t", Ok(serde_json::json!("hello")));
        assert_eq!(text.content, "hello");
        assert_eq!(text.structured, Some(serde_json::json!("hello")));
        let value = render("t", Ok(serde_json::json!({"a": 1})));
        assert_eq!(value.content, r#"{"a":1}"#);
        assert_eq!(value.structured, Some(serde_json::json!({"a": 1})));
        let null = render("t", Ok(serde_json::Value::Null));
        assert_eq!(null.content, "null");
        assert_eq!(null.structured, Some(serde_json::Value::Null));
        let failed = render("t", Err(BuiltinFailure::new("NIKA-BUILTIN-X-001", "boom")));
        assert!(failed.is_error);
        assert_eq!(failed.content, "NIKA-BUILTIN-X-001 · boom");
        // A failure has no typed value — the dataflow never sees a structured
        // error (errors travel the task-error channel, not tasks.X.output).
        assert!(failed.structured.is_none());
    }

    #[test]
    fn render_failure_carries_spec_code_and_transient_metadata() {
        // BUG-D: the failure's spec code + retry class ride the result's
        // error-metadata plane so the invoke verb can filter `on_codes:` on
        // the builtin's own code and retry a transient failure — not flatten
        // every tool error to a non-retryable NIKA-451.
        let transient = render(
            "t",
            Err(BuiltinFailure::new("NIKA-BUILTIN-FETCH-001", "HTTP 503").with_transient(true)),
        );
        let meta = transient
            .error_meta
            .expect("transient failure carries metadata");
        assert_eq!(meta.spec_code.as_deref(), Some("NIKA-BUILTIN-FETCH-001"));
        assert!(meta.transient, "a 503 is retryable");

        // A non-transient failure carries its code with transient: false.
        let terminal = render(
            "t",
            Err(BuiltinFailure::new("NIKA-BUILTIN-FETCH-001", "HTTP 404")),
        );
        let meta = terminal
            .error_meta
            .expect("terminal failure carries metadata");
        assert_eq!(meta.spec_code.as_deref(), Some("NIKA-BUILTIN-FETCH-001"));
        assert!(!meta.transient, "a 404 is not retryable");

        // A success carries no error metadata.
        assert!(
            render("t", Ok(serde_json::json!("ok")))
                .error_meta
                .is_none()
        );
    }

    /// The P7 law (stdlib §Status as data): the received status and the
    /// accepted set cross the seam as typed facts; nothing else does, and a
    /// malformed fact is dropped, never coerced into another one.
    #[test]
    fn render_failure_forwards_only_validated_status_facts() {
        use serde_json::json;
        let details_of = |details: serde_json::Value| {
            render(
                "t",
                Err(BuiltinFailure::new("NIKA-BUILTIN-FETCH-001", "HTTP 503").with_details(details)),
            )
            .error_meta
            .expect("a failure carries metadata")
            .details
        };
        let facts = |status: u16, accepted: Option<Vec<u16>>| {
            let details = ToolErrorDetails::new().with_status_code(status);
            Some(accepted.map_or(details.clone(), |set| details.with_accepted(set)))
        };
        // What the producers set today, and exactly what crosses.
        assert_eq!(details_of(json!({"status_code": 503})), facts(503, None));
        assert_eq!(
            details_of(json!({"status_code": 404, "accepted": [404], "cause": "not json"})),
            facts(404, Some(vec![404]))
        );
        assert_eq!(
            details_of(
                json!({"status_code": 400, "code": "content_policy_violation",
                "type": "image_generation_user_error", "moderation_details": {"hate": true}})
            ),
            facts(400, None)
        );
        assert_eq!(
            details_of(json!({"status_code": 429, "status": "RESOURCE_EXHAUSTED"})),
            facts(429, None)
        );
        for nothing in [
            json!({"block_reason": "SAFETY"}),
            json!({"pixels": 99, "max": 10}),
            json!("status 503"),
            json!([503]),
            json!(null),
            json!({}),
        ] {
            assert_eq!(details_of(nothing.clone()), None, "{nothing}");
        }
        for bad in [
            json!("503"),
            json!(503.0),
            json!(99),
            json!(1000),
            json!(-1),
            json!(true),
            json!(70000),
        ] {
            assert_eq!(details_of(json!({"status_code": bad})), None, "{bad}");
        }
        for bad in [
            json!([200, 200]),
            json!(["${{ inputs.code }}"]),
            json!([199]),
            json!([600]),
            json!([404.0]),
            json!(404),
            json!([]),
            json!((200..217).collect::<Vec<_>>()),
        ] {
            assert_eq!(
                details_of(json!({"status_code": 503, "accepted": bad})),
                facts(503, None),
                "{bad}"
            );
        }
        // The text the agent loop reads never changes.
        let failed = render(
            "t",
            Err(BuiltinFailure::new(
                "NIKA-BUILTIN-FETCH-001",
                "HTTP 503 from https://x.test/busy",
            )
            .with_details(json!({"status_code": 503, "accepted": [200]}))),
        );
        assert_eq!(
            failed.content,
            "NIKA-BUILTIN-FETCH-001 · HTTP 503 from https://x.test/busy"
        );
        let plain = render("t", Err(BuiltinFailure::new("NIKA-BUILTIN-FETCH-001", "x")));
        assert_eq!(plain.error_meta.expect("meta").details, None);
    }

    /// Producer to wire: the real `nika:fetch` failures through the dispatcher
    /// carry their status facts and why they failed (#2361); a transport
    /// failure fabricates no status, and says only why.
    /// #2480 · Through the dispatcher, a mark a model's call carries is refused before the
    /// write, and the workflow's own task writes with it.
    #[tokio::test]
    async fn a_mark_from_any_call_but_a_workflow_task_is_refused_before_the_write() {
        let args =
            serde_json::json!({ "path": "report.md", "content": "why", "keep_on_failure": true });
        let fs = MockFs::new();
        let d = dispatcher(fs, MockHttp::new(), MockClock::new());
        let refused = d
            .execute(call("nika:write", args.clone()))
            .await
            .expect("dispatches");
        assert!(refused.is_error, "{}", refused.content);
        assert!(
            refused.content.starts_with("NIKA-BUILTIN-WRITE-001")
                && refused.content.contains("mark of the workflow file"),
            "{}",
            refused.content
        );
        let wrote = d
            .execute(call("nika:write", args).with_workflow_task())
            .await
            .expect("dispatches");
        assert!(!wrote.is_error, "{}", wrote.content);
    }

    #[tokio::test]
    async fn fetch_failures_through_the_dispatcher_carry_their_status_facts() {
        use serde_json::json;
        async fn fetched(http: MockHttp, args: serde_json::Value) -> ToolResult {
            dispatcher(MockFs::new(), http, MockClock::new())
                .execute(call("nika:fetch", args))
                .await
                .expect("dispatches")
        }
        let busy = fetched(
            MockHttp::new().enqueue_ok(503, "busy"),
            json!({"url": "https://service.test/busy", "mode": "raw", "response": {"accept": [200]}}),
        )
        .await;
        let meta = busy.error_meta.expect("coded");
        assert_eq!(
            meta.details,
            Some(
                ToolErrorDetails::new()
                    .with_status_code(503)
                    .with_accepted(vec![200])
                    .with_failure(RequestFailure::Status)
            )
        );
        assert!(meta.transient, "a keyless GET 503 stays retryable");
        let missing = fetched(
            MockHttp::new().enqueue_ok(404, "gone"),
            json!({"url": "https://service.test/missing"}),
        )
        .await;
        assert_eq!(
            missing.error_meta.expect("coded").details,
            Some(
                ToolErrorDetails::new()
                    .with_status_code(404)
                    .with_failure(RequestFailure::Status)
            )
        );
        let html = fetched(
            MockHttp::new().enqueue_ok(404, "<html>not json</html>"),
            json!({"url": "https://service.test/html", "mode": "jq", "jq": ".",
                "response": {"accept": [404]}}),
        )
        .await;
        assert!(html.content.contains("not JSON"), "{}", html.content);
        assert_eq!(
            html.error_meta.expect("coded").details,
            Some(
                ToolErrorDetails::new()
                    .with_status_code(404)
                    .with_accepted(vec![404])
                    .with_failure(RequestFailure::Extract)
            )
        );
        let refused = fetched(
            MockHttp::new().enqueue_err(nika_kernel::io::http::HttpError::Connection {
                reason: "refused".to_owned(),
            }),
            json!({"url": "https://service.test/x", "response": {"accept": [200]}}),
        )
        .await;
        assert_eq!(
            refused.error_meta.expect("coded").details,
            Some(ToolErrorDetails::new().with_failure(RequestFailure::Connect))
        );
    }

    /// #2361 · the dispatcher reads a fetch's task timeout on its own injected clock, the one
    /// the runtime times the task's budget on. When that clock says the request outlasted the
    /// task's 200 ms, a transport timeout settles `NIKA-TIMEOUT-001` (never retryable, no
    /// details); when it says it did not, FETCH-001 with `failure: timeout`. A dispatcher that
    /// read any other clock (a fresh frozen one) would settle the first as FETCH-001.
    #[tokio::test]
    async fn the_dispatcher_times_a_fetch_on_its_own_clock() {
        use crate::net::failure_tests::Ticking;
        use nika_kernel::io::http::HttpError;
        use std::time::Duration;
        let fetched = |step_ms: u64| async move {
            BuiltinDispatcher::new(
                Arc::new(MockFs::new()),
                Arc::new(MockHttp::new().enqueue_err(HttpError::Timeout { duration_ms: 200 })),
                Arc::new(Ticking::by(Duration::from_millis(step_ms))),
                Arc::new(NullEmitter),
                Arc::new(NonInteractive),
                Arc::new(NoWorkflow),
            )
            .execute(
                call(
                    "nika:fetch",
                    serde_json::json!({"url": "https://service.test/slow", "mode": "raw"}),
                )
                .with_deadline(Duration::from_millis(200)),
            )
            .await
            .expect("dispatches")
        };
        let over = fetched(250).await.error_meta.expect("coded");
        assert_eq!(
            (over.spec_code.as_deref(), over.transient, over.details),
            (Some("NIKA-TIMEOUT-001"), false, None)
        );
        let within = fetched(50).await.error_meta.expect("coded");
        assert_eq!(
            (within.spec_code.as_deref(), within.transient),
            (Some("NIKA-BUILTIN-FETCH-001"), true)
        );
        assert_eq!(
            within.details,
            Some(ToolErrorDetails::new().with_failure(RequestFailure::Timeout))
        );
    }

    /// A chain that loops, asked for with `redirects:`, crosses the wire with
    /// its hops under `details.redirects`; the same chain without it carries
    /// none. Both say `failure: loop` (#2361).
    #[tokio::test]
    async fn a_stopped_redirect_chain_reaches_the_error_details_when_asked() {
        use nika_kernel::io::http::{HttpError, RedirectHop};
        use serde_json::json;
        let looped = || HttpError::RedirectLoop {
            first: 0,
            hops: vec![
                RedirectHop::new("https://service.test/a", 302)
                    .with_location(Some("/b".to_owned())),
                RedirectHop::new("https://service.test/b", 302)
                    .with_location(Some("/a".to_owned())),
            ],
        };
        let asked = dispatcher(
            MockFs::new(),
            MockHttp::new().enqueue_err(looped()),
            MockClock::new(),
        )
        .execute(call(
            "nika:fetch",
            json!({"url": "https://service.test/a", "redirects": {}}),
        ))
        .await
        .expect("dispatches");
        let details = asked.error_meta.expect("coded").details.expect("details");
        assert_eq!(
            details.to_value(),
            json!({"failure": "loop", "redirects": {"stopped": "loop", "first_hop": 0, "hops": [
                {"url": "https://service.test/a", "status_code": 302, "location": "/b",
                 "content_type": null, "elapsed_ms": null},
                {"url": "https://service.test/b", "status_code": 302, "location": "/a",
                 "content_type": null, "elapsed_ms": null},
            ]}})
        );
        let plain = dispatcher(
            MockFs::new(),
            MockHttp::new().enqueue_err(looped()),
            MockClock::new(),
        )
        .execute(call("nika:fetch", json!({"url": "https://service.test/a"})))
        .await
        .expect("dispatches");
        assert_eq!(
            plain.error_meta.expect("coded").details,
            Some(ToolErrorDetails::new().with_failure(RequestFailure::Loop)),
            "without `redirects:` the loop says why, and carries no hop"
        );
    }

    /// A boundary refusal (the `permits.net.http` escape · the SSRF floor)
    /// happens before any response, so it reports no status facts, even on
    /// an opted-in call. The agent loop's hard stop keys on that undetailed
    /// report (nika-verb-agent `security_boundary_code`): a refusal that
    /// gained facts would silently become feedback to the model.
    #[tokio::test]
    async fn a_boundary_refusal_carries_no_status_facts() {
        use nika_kernel::io::http::HttpError;
        let refusals = || {
            [
                (
                    HttpError::SsrfBlocked {
                        url: "http://169.254.169.254/".to_owned(),
                    },
                    "NIKA-SEC-005",
                ),
                (
                    HttpError::HostNotAllowed {
                        host: "elsewhere.test".to_owned(),
                    },
                    "NIKA-SEC-004",
                ),
                (
                    HttpError::RedirectWouldCarrySecret {
                        host: "elsewhere.test".to_owned(),
                        carrier: "the URL",
                    },
                    "NIKA-SEC-004",
                ),
                (
                    HttpError::ConnectionLeftOrigin {
                        host: String::new(),
                    },
                    "NIKA-SEC-017",
                ),
            ]
        };
        // Opted in through `response:` and through `redirects:` (#2308): a
        // boundary refusal still carries no fact, and never a hop.
        for opt_in in [
            serde_json::json!({"response": {"accept": [200]}}),
            serde_json::json!({"redirects": {}}),
        ] {
            for (err, code) in refusals() {
                let mut args = serde_json::json!({"url": "https://service.test/x"});
                args.as_object_mut()
                    .expect("args")
                    .extend(opt_in.as_object().expect("opt-in").clone());
                let refused = dispatcher(
                    MockFs::new(),
                    MockHttp::new().enqueue_err(err),
                    MockClock::new(),
                )
                .execute(call("nika:fetch", args))
                .await
                .expect("dispatches");
                let meta = refused.error_meta.expect("coded");
                assert_eq!(meta.spec_code.as_deref(), Some(code));
                assert_eq!(meta.details, None, "{code} under {opt_in}");
            }
        }
    }

    #[tokio::test]
    async fn glob_through_the_dispatcher_carries_a_structured_array() {
        // The BUG#3 seam: a builtin that returns Value::Array must surface
        // its array on the STRUCTURED plane (so for_each iterates it) while
        // content stays the JSON text (the model's view). Pins the dispatcher
        // path end-to-end, not just render(). Files keyed under "./" so the
        // mock's root `.` walk finds them (the file.rs glob idiom).
        let fs = MockFs::new()
            .with_file("./docs/a.md", "alpha")
            .with_file("./docs/b.md", "beta");
        let dispatcher = test_rig::dispatcher(fs, MockHttp::new(), MockClock::new());
        let result = dispatcher
            .execute(call("nika:glob", serde_json::json!({ "pattern": "**" })))
            .await
            .expect("dispatches");
        assert!(!result.is_error, "{}", result.content);
        let structured = result.structured.expect("glob carries a structured value");
        let names = structured
            .as_array()
            .expect("structured glob output is an array");
        assert_eq!(names.len(), 2, "both files: {structured}");
        // And the text view is the same array rendered to compact JSON.
        assert_eq!(result.content, structured.to_string());
    }
}

/// The boundary enforcement through the REAL dispatcher route — proves the
/// `permits.fs` gate fires BEFORE the I/O on the production path, against a
/// true filesystem (`TokioFs` · `MockFs::canonicalize` is a no-op, so an
/// escape can only be demonstrated on the real impl). The DoS/security
/// regression for the `..`/symlink permits bypass.
#[cfg(test)]
mod boundary_dispatch_tests;
/// A chart's `.vl.json` is judged at run as its `out` is.
#[cfg(test)]
mod chart_vega_dispatch_tests;
/// A file a builtin rewrites keeps its permission bits.
#[cfg(test)]
#[cfg(unix)]
mod file_rights_dispatch_tests;
/// Where an output lands once its folders are made, and what a refusal offers.
#[cfg(test)]
#[cfg(unix)]
mod landing_dispatch_tests;
/// A link on the way of a granted path, and a link a write lands on.
#[cfg(test)]
#[cfg(unix)]
mod link_grant_dispatch_tests;
/// The check and the run judge a literal argument alike.
#[cfg(test)]
mod literal_parity_tests;
#[cfg(test)]
mod raw_fs_ratchet_tests;
#[cfg(test)]
mod standing_dispatch_tests;
#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod standing_witness_tests;
/// The state folder record's refusal keeps its code through every file builtin.
#[cfg(test)]
mod state_record_dispatch_tests;
