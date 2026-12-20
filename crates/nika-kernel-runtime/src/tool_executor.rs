// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Tool executor traits — agent-v2 kernel hook.
//!
//! ISP decomposition: `ToolExecute`, `ToolBatch`.
//! Super-trait: `ToolExecutor` (blanket for both).
//!
//! These hooks enable agent-v2 to call tools through a unified interface
//! (builtin + MCP tools behind a single trait). Default `execute_batch`
//! is sequential; agent-v2 overrides for parallel execution.

use std::num::NonZeroU32;

use nika_kernel_core::io::http::{CallConnection, RequestSecrets};
use serde::{Deserialize, Serialize};

/// The immutable execution-bound instant supplied to tool evaluators.
///
/// The runtime mints this once, beside its opening trace frame. Tool
/// executors that expose pure projections of run-start time receive the same
/// nanosecond value on each [`ToolCall`]. The value is call-owned so shared
/// dispatchers never carry mutable ambient execution state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct ToolRunStart {
    unix_ns: i64,
}

impl ToolRunStart {
    /// Construct the context from the opening frame's Unix nanoseconds.
    #[must_use]
    pub const fn new(unix_ns: i64) -> Self {
        Self { unix_ns }
    }

    /// Return the exact Unix nanoseconds carried by the opening frame.
    #[must_use]
    pub const fn unix_ns(self) -> i64 {
        self.unix_ns
    }
}

/// Opaque tool call identifier.
///
/// Inner field is private (Audit-1 P0-2, 2026-04-16) so future validation
/// (e.g. UUID format check, length cap) can land in `new()` without
/// breaking callers. Use `new()` to construct, `as_str()` to read.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[non_exhaustive]
pub struct ToolCallId {
    value: String,
}

impl ToolCallId {
    /// Create a new tool call identifier.
    #[must_use]
    pub fn new(id: impl Into<String>) -> Self {
        Self { value: id.into() }
    }

    /// Borrow the inner string slice.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.value
    }
}

impl std::fmt::Display for ToolCallId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.value)
    }
}

/// A tool invocation request.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct ToolCall {
    /// Unique call identifier.
    pub id: ToolCallId,
    /// Tool name (e.g., `"nika:read"`, `"server::tool"`).
    pub name: String,
    /// Tool input parameters as JSON.
    pub input: serde_json::Value,
    /// Immutable execution context. Private so callers cannot construct a
    /// partially-initialized context; use [`Self::with_run_start`].
    run_start: Option<ToolRunStart>,
    /// The task's `timeout:` (spec 03), private for the same reason; use
    /// [`Self::with_deadline`]. A builtin whose transport has its own
    /// deadline (`nika:fetch`) honors it.
    deadline: Option<std::time::Duration>,
    /// The run's resolved secrets ([`RequestSecrets`]); use [`Self::with_secrets`]. A builtin
    /// whose transport follows redirects (`nika:fetch`, `nika:notify`) puts them on its requests.
    secrets: RequestSecrets,
    /// The project connection the call names ([`CallConnection`]), bound by the run; use
    /// [`Self::with_connection`]. `None` for every call that names none.
    connection: Option<CallConnection>,
    /// Whether the engine itself makes this call for a tool it serves a seat (`images.draw`);
    /// use [`Self::with_engine_served`]. A builtin takes its engine-only arguments on such a
    /// call alone, so a workflow's or a model's arguments cannot carry them.
    engine_served: bool,
    /// Whether the call is a workflow's own `invoke:` task, its arguments written in the
    /// workflow file; use [`Self::with_workflow_task`]. A builtin takes the arguments a file
    /// alone may give (`nika:write` `keep_on_failure`) on such a call alone, so a model's or a
    /// seat's call cannot carry them.
    workflow_task: bool,
}

impl ToolCall {
    /// Create a new tool call.
    #[must_use]
    pub fn new(id: impl Into<String>, name: impl Into<String>, input: serde_json::Value) -> Self {
        Self {
            id: ToolCallId::new(id),
            name: name.into(),
            input,
            run_start: None,
            deadline: None,
            secrets: RequestSecrets::default(),
            connection: None,
            engine_served: false,
            workflow_task: false,
        }
    }

    /// Mark this call as a workflow's own `invoke:` task.
    #[must_use]
    pub const fn with_workflow_task(mut self) -> Self {
        self.workflow_task = true;
        self
    }

    /// Whether this call is a workflow's own `invoke:` task.
    #[must_use]
    pub const fn workflow_task(&self) -> bool {
        self.workflow_task
    }

    /// Mark this call as one the engine itself makes for a tool it serves a seat.
    #[must_use]
    pub const fn with_engine_served(mut self) -> Self {
        self.engine_served = true;
        self
    }

    /// Whether the engine itself makes this call for a tool it serves a seat.
    #[must_use]
    pub const fn engine_served(&self) -> bool {
        self.engine_served
    }

    /// Attach the execution-bound opening instant to this call.
    #[must_use]
    pub fn with_run_start(mut self, run_start: ToolRunStart) -> Self {
        self.run_start = Some(run_start);
        self
    }

    /// Return the execution-bound opening instant, when a runtime supplied it.
    #[must_use]
    pub const fn run_start(&self) -> Option<ToolRunStart> {
        self.run_start
    }

    /// Attach the task's `timeout:` as this call's deadline.
    #[must_use]
    pub fn with_deadline(mut self, deadline: std::time::Duration) -> Self {
        self.deadline = Some(deadline);
        self
    }

    /// The task's `timeout:`, when the runtime supplied one.
    #[must_use]
    pub const fn deadline(&self) -> Option<std::time::Duration> {
        self.deadline
    }

    /// Attach the run's resolved secrets to this call.
    #[must_use]
    pub fn with_secrets(mut self, secrets: RequestSecrets) -> Self {
        self.secrets = secrets;
        self
    }

    /// The run's resolved secrets, empty when the runtime supplied none.
    #[must_use]
    pub const fn secrets(&self) -> &RequestSecrets {
        &self.secrets
    }

    /// Bind the project connection the call names.
    #[must_use]
    pub fn with_connection(mut self, connection: Option<CallConnection>) -> Self {
        self.connection = connection;
        self
    }

    /// The project connection the call names, when the run bound one.
    #[must_use]
    pub const fn connection(&self) -> Option<&CallConnection> {
        self.connection.as_ref()
    }
}

/// Result of a tool execution.
///
/// Mirrors the MCP tool-result split of `content` (the model-facing TEXT
/// view) + `structuredContent` (the typed value): `content` is what the
/// agent loop / LLM reads (always a String), `structured` carries the
/// tool's real typed value when it has one. The `invoke` verb's task
/// dataflow (`tasks.X.output` → CEL / `for_each`) reads `structured` so a
/// `nika:glob` array survives the seam as an array; a String-only MCP tool
/// leaves `structured: None` and stays a String downstream.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct ToolResult {
    /// The tool call ID this result corresponds to.
    pub tool_use_id: ToolCallId,
    /// Tool output content — the model-facing TEXT view (the LLM reads
    /// this; never the structured value).
    pub content: String,
    /// The tool's typed value when it produced one (MCP `structuredContent`
    /// analogue). `None` for text-only tools. ONLY the `invoke` verb's
    /// task-output dataflow reads this — the agent loop always feeds the
    /// model `content`.
    pub structured: Option<serde_json::Value>,
    /// Whether the tool execution resulted in an error.
    pub is_error: bool,
    /// On an error (`is_error == true`), the tool's OWN failure metadata —
    /// the user-facing spec code (`NIKA-BUILTIN-FETCH-001`) + retry class.
    /// `None` when the tool reported only text (an MCP `isError` with no
    /// structured failure, or a success). The `invoke` verb reads it so a
    /// genuinely-transient tool failure (HTTP 503/429 · DNS · connection)
    /// stays retryable and the author's `on_codes:` filters on the tool's
    /// own code — both were dropped when only `content` survived the seam
    /// (BUG-D · the metadata-slot gap the `BuiltinFailure` doc foretold).
    pub error_meta: Option<ToolErrorMeta>,
    /// A non-fatal diagnostic the tool raised BESIDE a success — what its
    /// value does not carry (a `nika:glob` pattern that also matched
    /// directories the walk never returns). Never folded into `content`
    /// or `structured`: a consumer's value is unchanged; the `invoke` verb
    /// carries it to the task's terminal frame as the OBS-E `warning`
    /// field, so the run line and the trace say it. `None` = nothing to
    /// say — the common case, and every pre-existing tool.
    pub warning: Option<String>,
}

/// A failed [`ToolResult`]'s machine-readable error metadata — the
/// spec-code + retry class a tool carries alongside the text `content`.
///
/// Additive companion to `is_error` (which stays the boolean an agent loop
/// reads): the builtin/MCP failure plane sets this so the `invoke` verb can
/// classify transience and surface the tool's own user-facing code, instead
/// of flattening every tool error to a non-retryable `NIKA-451`.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct ToolErrorMeta {
    /// The tool's user-facing spec code (`NIKA-BUILTIN-FETCH-001` ·
    /// `NIKA-<NS>-<NNN>`), the identifier an author writes in `on_codes:`.
    /// `None` when the tool surfaced no structured code.
    pub spec_code: Option<String>,
    /// Whether retrying the call may succeed (HTTP 503/429 · DNS · connection
    /// reset are transient; 4xx-other · refusals are not).
    pub transient: bool,
    /// The failed call's typed facts (`nika:fetch` · the status it received,
    /// the set it accepted, why its request failed). `None` when the tool
    /// surfaced none: every text-only tool.
    pub details: Option<ToolErrorDetails>,
    /// Whether the call certainly never left: the tool refused it before its
    /// tool request was written, so no server received that request (an MCP
    /// server the project has not approved, tools that drifted from their
    /// pins). A cost fact: such a call spends nothing, whatever its price.
    /// `false` when the request may have left, as for every failure by
    /// default.
    pub not_sent: bool,
}

impl ToolErrorMeta {
    /// Construct the error metadata (INV-019 · `new()` on every
    /// `#[non_exhaustive]` struct).
    #[must_use]
    pub fn new(spec_code: Option<String>, transient: bool) -> Self {
        Self {
            spec_code,
            transient,
            details: None,
            not_sent: false,
        }
    }

    /// Say the call certainly never left ([`Self::not_sent`]): its code,
    /// retry class and details stay as they were.
    #[must_use]
    pub fn with_not_sent(mut self) -> Self {
        self.not_sent = true;
        self
    }

    /// Attach the failed call's typed facts. Empty details stay absent, so a
    /// failure that observed nothing keeps the shape it always had.
    #[must_use]
    pub fn with_details(mut self, details: ToolErrorDetails) -> Self {
        self.details = (!details.is_empty()).then_some(details);
        self
    }
}

/// The spec code a call the run stopped waiting for fails with (spec 05 ·
/// `NIKA-CANCEL-001`, « task cancelled », never transient).
pub const STOPPED_CALL_CODE: &str = "NIKA-CANCEL-001";

/// What became of a call the run stopped waiting for, as far as its caller
/// can know.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum StopOutcome {
    /// The call was sent: the server may have acted on it before it was
    /// asked to cancel.
    Unknown,
    /// The call was never sent: no server received it.
    NotSent,
}

impl StopOutcome {
    /// The wire word (`unknown` · `not_sent`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Unknown => "unknown",
            Self::NotSent => "not_sent",
        }
    }
}

/// Why a request a tool sent failed (stdlib §`nika:fetch` · « Why a request
/// failed », #2361): one word of a closed set, chosen from what the engine
/// observed, never from what the server sent. A refusal before any request,
/// a security refusal and the task's own timeout carry none. It never sets
/// whether the failure is transient.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum RequestFailure {
    /// An answer was received and its status is not accepted.
    Status,
    /// A bound the engine sets for the request itself elapsed before the
    /// whole answer arrived.
    Timeout,
    /// The host name leads to no address.
    Dns,
    /// No answer could be received: refused, reset, unreachable, or closed
    /// before the whole answer arrived.
    Connect,
    /// The TLS handshake failed.
    Tls,
    /// The body passed the engine's size cap.
    TooLarge,
    /// The redirect chain went back to a URL it had requested.
    Loop,
    /// The redirect chain went past its limit.
    Limit,
    /// The whole answer was received and accepted, but its body could not be
    /// read in the asked mode.
    Extract,
    /// With no `response:`, an answer was received and the default 2xx
    /// accepts its status, but its headers name a bot challenge: it is not
    /// the page (#2459).
    Challenge,
    /// Any other failure of the request.
    Other,
}

impl RequestFailure {
    /// The wire word (`status` · `timeout` · `dns` · `connect` · `tls` ·
    /// `too_large` · `loop` · `limit` · `extract` · `challenge` · `other`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Status => "status",
            Self::Timeout => "timeout",
            Self::Dns => "dns",
            Self::Connect => "connect",
            Self::Tls => "tls",
            Self::TooLarge => "too_large",
            Self::Loop => "loop",
            Self::Limit => "limit",
            Self::Extract => "extract",
            Self::Challenge => "challenge",
            Self::Other => "other",
        }
    }
}

/// The answers a failed call received, as its redirect evidence: a chain it
/// stopped before its last answer, because it went back to a URL it had
/// requested (`Loop`, `first` being that hop, from 0) or ran past its limit
/// (`Limit`), or a failure that followed the answers with no stop (`Kept`).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum StoppedRedirect {
    /// The chain went back to the URL of hop `first`.
    Loop {
        /// The zero-based hop whose URL came back.
        first: usize,
        /// The answers received, in order.
        hops: Vec<nika_kernel_core::io::http::RedirectHop>,
    },
    /// The chain ran past `max` redirects.
    Limit {
        /// The limit the chain ran under.
        max: u8,
        /// The answers received, in order; the last is a redirect not followed.
        hops: Vec<nika_kernel_core::io::http::RedirectHop>,
    },
    /// A failure that followed at least one answer, with no stop: a status
    /// the call does not accept, a bot challenge, a body it could not read.
    Kept {
        /// The answers received, in order, the one that failed last.
        hops: Vec<nika_kernel_core::io::http::RedirectHop>,
    },
}

impl StoppedRedirect {
    /// The answers the chain received, for a reader that must rewrite them
    /// before they leave (a connection's echo scan masks its credential in
    /// each).
    pub fn hops_mut(&mut self) -> &mut [nika_kernel_core::io::http::RedirectHop] {
        match self {
            Self::Loop { hops, .. } | Self::Limit { hops, .. } | Self::Kept { hops } => hops,
        }
    }

    /// The `redirects` object of the error's details: `stopped` (`loop` or
    /// `limit`), `first_hop` or `max`, and `hops`, each hop as
    /// [`RedirectHop::to_value`](nika_kernel_core::io::http::RedirectHop::to_value)
    /// projects it.
    #[must_use]
    pub fn to_value(&self) -> serde_json::Value {
        let shown = |hops: &[nika_kernel_core::io::http::RedirectHop]| {
            hops.iter()
                .map(nika_kernel_core::io::http::RedirectHop::to_value)
                .collect::<Vec<_>>()
        };
        match self {
            Self::Loop { first, hops } => serde_json::json!({
                "stopped": "loop",
                "first_hop": first,
                "hops": shown(hops),
            }),
            Self::Limit { max, hops } => serde_json::json!({
                "stopped": "limit",
                "max": max,
                "hops": shown(hops),
            }),
            Self::Kept { hops } => serde_json::json!({ "hops": shown(hops) }),
        }
    }
}

/// A call the run stopped waiting for (the operator's Stop, a task
/// `timeout:` that dropped the attempt): the tool, the call's id, and what
/// became of the call.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct StoppedCall {
    /// The tool id (`mcp:<server>/<tool>`).
    pub tool: String,
    /// The call's id.
    pub call_id: String,
    /// What became of the call.
    pub outcome: StopOutcome,
}

impl StoppedCall {
    /// Name a stopped call (INV-019 · `new()` on every `#[non_exhaustive]`
    /// struct).
    #[must_use]
    pub fn new(tool: impl Into<String>, call_id: impl Into<String>, outcome: StopOutcome) -> Self {
        Self {
            tool: tool.into(),
            call_id: call_id.into(),
            outcome,
        }
    }

    /// The `stopped_call` object: `tool`, `call_id` and `outcome`.
    #[must_use]
    pub fn to_value(&self) -> serde_json::Value {
        serde_json::json!({
            "tool": self.tool,
            "call_id": self.call_id,
            "outcome": self.outcome.as_str(),
        })
    }
}

/// What a failed tool call observed beside its failure, projected as the
/// spec error object's `details` (spec 05 §error structure · for
/// `nika:fetch`, stdlib §Status as data · for a call the run stopped
/// waiting for, the stopped call). Closed on purpose: only the facts named
/// here cross the tool seam, never a tool's free-form data or a provider's
/// text.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct ToolErrorDetails {
    /// The final HTTP status the call received. A transport failure received
    /// none and never fabricates one.
    pub status_code: Option<u16>,
    /// The exact status set the call declared acceptable (`response.accept`).
    pub accepted: Option<Vec<u16>>,
    /// Why the request failed, when the call sent one (#2361).
    pub failure: Option<RequestFailure>,
    /// The call the run stopped waiting for, when that is why it failed.
    pub stopped_call: Option<Box<StoppedCall>>,
    /// The redirect chain the call stopped, when that is why it failed and
    /// the call asked for its hops (`nika:fetch` `redirects:`).
    pub redirect: Option<Box<StoppedRedirect>>,
    /// What the call had already billed before it failed. A cost fact for
    /// the run's ledger, never part of the spec's `details` object.
    pub spent: Option<SpentBeforeFailure>,
    /// The bot challenge the answer's headers named (`nika:fetch` · #2459):
    /// on `challenge`, and on a `status` failure whose answer names one.
    pub challenge: Option<Box<FetchChallenge>>,
}

/// The bot challenge an answer's headers named (#2459): the header's name and
/// the member of its value that matched, both lowercase, never the rest of the
/// value. The tool judges both against its own closed list before they cross.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct FetchChallenge {
    /// The response header's name (`x-amzn-waf-action`, `cf-mitigated`).
    pub header: String,
    /// The member of its value that names a challenge (`challenge`, `captcha`).
    pub value: String,
}

impl FetchChallenge {
    /// The challenge `header` named with `value`.
    #[must_use]
    pub fn new(header: impl Into<String>, value: impl Into<String>) -> Self {
        Self {
            header: header.into(),
            value: value.into(),
        }
    }
}

/// What a failed call had already billed before it failed: a paid media
/// batch whose later request failed, or a render that failed after its
/// provider answered. The priced part is the bill the call could compute;
/// `unpriced` says a request whose bill it could not read was sent (the
/// provider answered and rendered, or the exchange broke after the request
/// left). Never a fake zero: a failure that billed nothing carries none.
///
/// The priced part is kept in whole micro-USD (the run ledger's budget
/// grain) and packed with the unpriced flag in 32 bits, so the fact never
/// widens a tool error: up to $2,147.48 priced; a larger bill keeps that
/// figure and is marked unpriced for the rest, never a fake total.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct SpentBeforeFailure {
    /// Bit 31: the unpriced flag. Bits 0–30: 0 when nothing is priced, else
    /// the priced micro-USD plus one. Never all zero: that is no spend.
    packed: NonZeroU32,
}

/// The unpriced flag of [`SpentBeforeFailure`].
const UNPRICED_BIT: u32 = 1 << 31;
/// The largest priced micro-USD [`SpentBeforeFailure`] holds.
const MAX_PRICED_MICRO_USD: u32 = UNPRICED_BIT - 2;

impl SpentBeforeFailure {
    /// The spend of a failed call: `priced_usd` the part it priced (a
    /// non-finite or negative figure is none), `unpriced` whether a request
    /// it could not price was sent. `None` when it billed nothing it knows
    /// of.
    #[must_use]
    pub fn new(priced_usd: Option<f64>, unpriced: bool) -> Option<Self> {
        let micro = priced_usd.and_then(micro_usd);
        let over = micro.is_some_and(|m| m > u64::from(MAX_PRICED_MICRO_USD));
        let priced = micro.map_or(0, |m| {
            // REASON: clamped to MAX_PRICED_MICRO_USD (< u32::MAX) first.
            #[allow(clippy::cast_possible_truncation)]
            let held = m.min(u64::from(MAX_PRICED_MICRO_USD)) as u32;
            held + 1
        });
        let flag = if unpriced || over { UNPRICED_BIT } else { 0 };
        NonZeroU32::new(priced | flag).map(|packed| Self { packed })
    }

    /// The priced part, in USD.
    #[must_use]
    pub fn priced_usd(self) -> Option<f64> {
        match self.packed.get() & !UNPRICED_BIT {
            0 => None,
            priced => Some(f64::from(priced - 1) / 1e6),
        }
    }

    /// Whether a request whose bill is not in [`Self::priced_usd`] was sent.
    #[must_use]
    pub fn unpriced(self) -> bool {
        self.packed.get() & UNPRICED_BIT != 0
    }

    /// Both spends of one failed call (a batch's priced calls and the request
    /// that broke it): the priced parts add, one unpriced part makes it
    /// unpriced.
    #[must_use]
    pub fn and(self, other: Self) -> Self {
        let priced = match (self.priced_usd(), other.priced_usd()) {
            (Some(a), Some(b)) => Some(a + b),
            (one, two) => one.or(two),
        };
        Self::new(priced, self.unpriced() || other.unpriced()).unwrap_or(self)
    }
}

/// Whole micro-USD of a finite, non-negative USD figure (`None` otherwise).
fn micro_usd(usd: f64) -> Option<u64> {
    if !usd.is_finite() || usd < 0.0 {
        return None;
    }
    let micro = (usd * 1e6).round();
    // REASON: `micro` is finite, non-negative and whole; `as` saturates at
    // u64::MAX, which the caller clamps far below.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    Some(micro as u64)
}

impl ToolErrorDetails {
    /// No facts yet (INV-019 · `new()` on every `#[non_exhaustive]` struct).
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The final HTTP status the failed call received.
    #[must_use]
    pub fn with_status_code(mut self, status: u16) -> Self {
        self.status_code = Some(status);
        self
    }

    /// The exact accepted-status set the failed call declared.
    #[must_use]
    pub fn with_accepted(mut self, accepted: Vec<u16>) -> Self {
        self.accepted = Some(accepted);
        self
    }

    /// Why the failed call's request failed.
    #[must_use]
    pub fn with_failure(mut self, failure: RequestFailure) -> Self {
        self.failure = Some(failure);
        self
    }

    /// The call the run stopped waiting for.
    #[must_use]
    pub fn with_stopped_call(mut self, stopped: StoppedCall) -> Self {
        self.stopped_call = Some(Box::new(stopped));
        self
    }

    /// The redirect chain the failed call stopped.
    #[must_use]
    pub fn with_redirect(mut self, stopped: StoppedRedirect) -> Self {
        self.redirect = Some(Box::new(stopped));
        self
    }

    /// What the failed call had already billed.
    #[must_use]
    pub fn with_spent(mut self, spent: SpentBeforeFailure) -> Self {
        self.spent = Some(spent);
        self
    }

    /// The bot challenge the failed call's answer named.
    #[must_use]
    pub fn with_challenge(mut self, challenge: FetchChallenge) -> Self {
        self.challenge = Some(Box::new(challenge));
        self
    }

    /// Whether the call observed no fact at all.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.status_code.is_none()
            && self.accepted.is_none()
            && self.failure.is_none()
            && self.stopped_call.is_none()
            && self.redirect.is_none()
            && self.spent.is_none()
            && self.challenge.is_none()
    }

    /// The `details` object of the error: only the facts present, keyed as
    /// the spec names them (`status_code`, `accepted`, `failure`,
    /// `stopped_call`, `redirects`, `challenge`). The
    /// spend a failed call had already billed is not one of them: it rides
    /// the run's cost channels (`cost_usd`, `cost_unpriced`).
    #[must_use]
    pub fn to_value(&self) -> serde_json::Value {
        let mut details = serde_json::Map::new();
        if let Some(status) = self.status_code {
            details.insert("status_code".to_owned(), status.into());
        }
        if let Some(accepted) = &self.accepted {
            details.insert("accepted".to_owned(), accepted.clone().into());
        }
        if let Some(failure) = self.failure {
            details.insert("failure".to_owned(), failure.as_str().into());
        }
        if let Some(stopped) = &self.stopped_call {
            details.insert("stopped_call".to_owned(), stopped.to_value());
        }
        if let Some(stopped) = &self.redirect {
            details.insert("redirects".to_owned(), stopped.to_value());
        }
        if let Some(challenge) = &self.challenge {
            details.insert(
                "challenge".to_owned(),
                serde_json::json!({ "header": challenge.header, "value": challenge.value }),
            );
        }
        serde_json::Value::Object(details)
    }
}

impl ToolResult {
    /// Create a successful tool result (text-only · no structured value).
    #[must_use]
    pub fn success(tool_use_id: impl Into<String>, content: impl Into<String>) -> Self {
        Self {
            tool_use_id: ToolCallId::new(tool_use_id),
            content: content.into(),
            structured: None,
            is_error: false,
            error_meta: None,
            warning: None,
        }
    }

    /// Attach the tool's typed value (the MCP `structuredContent` plane).
    /// Builder over [`success`](Self::success): the `content` String stays
    /// the model-facing view, `structured` carries the real value for the
    /// `invoke` verb's task dataflow.
    #[must_use]
    pub fn with_structured(mut self, value: serde_json::Value) -> Self {
        self.structured = Some(value);
        self
    }

    /// Attach a non-fatal diagnostic to a success (the OBS-E `warning`
    /// lane · never the value): the tool ran, returned its value whole,
    /// and has one thing to say about what that value leaves out.
    #[must_use]
    pub fn with_warning(mut self, warning: impl Into<String>) -> Self {
        self.warning = Some(warning.into());
        self
    }

    /// Create an error tool result (text-only · no structured failure
    /// metadata — the `invoke` verb falls back to its engine `NIKA-451`
    /// code, non-transient).
    #[must_use]
    pub fn error(tool_use_id: impl Into<String>, content: impl Into<String>) -> Self {
        Self {
            tool_use_id: ToolCallId::new(tool_use_id),
            content: content.into(),
            structured: None,
            is_error: true,
            error_meta: None,
            warning: None,
        }
    }

    /// Attach the tool's own failure metadata (spec code + retry class) to
    /// an error result. Builder over [`error`](Self::error): the `content`
    /// String stays the model-facing view, `error_meta` carries the
    /// classification the `invoke` verb reads (BUG-D).
    #[must_use]
    pub fn with_error_meta(mut self, meta: ToolErrorMeta) -> Self {
        self.error_meta = Some(meta);
        self
    }

    /// `call`, which the run stopped waiting for, as its own failure:
    /// [`STOPPED_CALL_CODE`], never transient (no `retry:` reads a stop as a
    /// tool fault), with the stopped call in the error details.
    #[must_use]
    pub fn stopped(call: &ToolCall, outcome: StopOutcome) -> Self {
        let content = match outcome {
            StopOutcome::NotSent => format!(
                "the run stopped waiting for `{}` before it was sent: no server received it",
                call.name
            ),
            StopOutcome::Unknown => format!(
                "the run stopped waiting for `{}` after it was sent: whether the server acted on \
                 it is unknown",
                call.name
            ),
        };
        let stopped = StoppedCall::new(call.name.clone(), call.id.as_str(), outcome);
        Self::error(call.id.as_str(), content).with_error_meta(
            ToolErrorMeta::new(Some(STOPPED_CALL_CODE.to_owned()), false)
                .with_details(ToolErrorDetails::new().with_stopped_call(stopped)),
        )
    }
}

/// Tool execution errors.
#[derive(Debug, thiserror::Error, miette::Diagnostic)]
#[non_exhaustive]
pub enum ToolExecError {
    /// Tool not found.
    #[error("tool not found: {name}")]
    NotFound {
        /// Tool name that was not found.
        name: String,
    },

    /// Tool execution timed out.
    #[error("tool timed out: {name} after {duration_ms}ms")]
    Timeout {
        /// Tool name.
        name: String,
        /// Timeout duration in milliseconds.
        duration_ms: u64,
    },

    /// Tool execution failed.
    #[error("tool execution failed: {name}: {reason}")]
    ExecutionFailed {
        /// Tool name.
        name: String,
        /// Failure reason.
        reason: String,
    },

    /// Tool system not available.
    #[error("tool not available: {reason}")]
    NotAvailable {
        /// Why the tool system is unavailable.
        reason: String,
    },
}

/// Execute a single tool call.
#[trait_variant::make(ToolExecuteDyn: Send)]
pub trait ToolExecute: Send + Sync {
    /// Execute a tool call and return its result.
    ///
    /// CANCEL SAFETY: depends on the tool. Impls MUST document per-tool
    /// whether cancellation can leave side effects (shell commands with
    /// `kill_on_drop` = cancel-safe; HTTP POST = idempotency-keyed;
    /// filesystem writes = atomic-rename recommended).
    async fn execute(&self, call: ToolCall) -> Result<ToolResult, ToolExecError>;
}

/// Execute tool calls in batch.
#[trait_variant::make(ToolBatchDyn: Send)]
pub trait ToolBatch: Send + Sync {
    /// Execute multiple tool calls.
    ///
    /// Default: sequential. Agent-v2 overrides for parallel execution.
    ///
    /// CANCEL SAFETY: cancel-safe at batch boundary. Dropping mid-batch
    /// leaves any already-executed calls complete and the remaining ones
    /// unstarted. Per-call safety delegates to `ToolExecute::execute`.
    async fn execute_batch(&self, calls: Vec<ToolCall>) -> Vec<Result<ToolResult, ToolExecError>>;
}

/// Full tool executor — blanket super-trait.
pub trait ToolExecutor: ToolExecute + ToolBatch {}
impl<T: ToolExecute + ToolBatch> ToolExecutor for T {}

#[cfg(test)]
mod tests {
    use super::*;

    /// A failed call's spend keeps its priced part in micro-USD and its
    /// unpriced flag; nothing billed is no fact; parts add; a bill past the
    /// packed bound keeps the bound and is marked unpriced, never a fake
    /// total; a non-finite or negative figure is no figure.
    #[test]
    fn a_failed_calls_spend_packs_its_priced_part_and_its_unpriced_flag() {
        assert_eq!(SpentBeforeFailure::new(None, false), None);
        let priced = SpentBeforeFailure::new(Some(0.134_42), false).expect("billed");
        assert_eq!(priced.priced_usd(), Some(0.134_42));
        assert!(!priced.unpriced());
        let unknown = SpentBeforeFailure::new(None, true).expect("billed");
        assert_eq!(unknown.priced_usd(), None);
        assert!(unknown.unpriced());
        let both = priced.and(unknown);
        assert_eq!((both.priced_usd(), both.unpriced()), (Some(0.134_42), true));
        let zero = SpentBeforeFailure::new(Some(0.0), false).expect("a priced zero");
        assert_eq!(zero.priced_usd(), Some(0.0));
        let huge = SpentBeforeFailure::new(Some(1e9), false).expect("billed");
        assert!(huge.unpriced(), "past the bound, the rest is unknown");
        assert!(huge.priced_usd().is_some_and(|usd| usd > 2_147.0));
        for bad in [f64::NAN, f64::INFINITY, -1.0] {
            assert_eq!(SpentBeforeFailure::new(Some(bad), false), None, "{bad}");
        }
        let details = ToolErrorDetails::new().with_spent(unknown);
        assert!(!details.is_empty());
        assert_eq!(
            details.to_value(),
            serde_json::json!({}),
            "the spend never enters the spec's details object"
        );
        assert!(
            std::mem::size_of::<Option<SpentBeforeFailure>>() <= 4,
            "never widens a tool error"
        );
    }

    #[test]
    fn tool_call_id_display() {
        let id = ToolCallId::new("tc_001");
        assert_eq!(id.to_string(), "tc_001");
    }

    #[test]
    fn tool_call_id_equality() {
        let a = ToolCallId::new("x");
        let b = ToolCallId::new("x");
        assert_eq!(a, b);
    }

    #[test]
    fn tool_call_new() {
        let call = ToolCall::new("tc_1", "nika:read", serde_json::json!({"path": "/tmp"}));
        assert_eq!(call.id.as_str(), "tc_1");
        assert_eq!(call.name, "nika:read");
        assert_eq!(call.run_start(), None);
    }

    #[test]
    fn tool_call_carries_the_task_deadline() {
        let call = ToolCall::new("tc_1", "nika:fetch", serde_json::json!({}));
        assert_eq!(call.deadline(), None);
        let call = call.with_deadline(std::time::Duration::from_secs(180));
        assert_eq!(call.deadline(), Some(std::time::Duration::from_secs(180)));
    }

    #[test]
    fn tool_call_carries_immutable_run_start() {
        let start = ToolRunStart::new(42);
        let call = ToolCall::new("tc_1", "nika:jq", serde_json::json!({})).with_run_start(start);
        assert_eq!(call.run_start(), Some(start));
    }

    #[test]
    fn tool_result_success() {
        let result = ToolResult::success("tc_1", "file contents");
        assert!(!result.is_error);
        assert_eq!(result.content, "file contents");
        // success() is text-only — the structured plane stays empty until a
        // tool opts in via with_structured (the invoke dataflow's signal).
        assert!(result.structured.is_none());
    }

    #[test]
    fn tool_result_with_structured_keeps_content_and_carries_value() {
        // The MCP split: content (TEXT view) is unchanged, structured carries
        // the typed value the invoke verb's task output reads.
        let value = serde_json::json!(["a.md", "b.md"]);
        let result =
            ToolResult::success("tc_1", "[\"a.md\",\"b.md\"]").with_structured(value.clone());
        assert_eq!(result.content, "[\"a.md\",\"b.md\"]");
        assert_eq!(result.structured, Some(value));
        assert!(!result.is_error);
    }

    #[test]
    fn tool_result_error() {
        let result = ToolResult::error("tc_1", "file not found");
        assert!(result.is_error);
        assert!(result.structured.is_none());
    }

    #[test]
    fn tool_exec_error_not_found_display() {
        let err = ToolExecError::NotFound {
            name: "nika:missing".into(),
        };
        assert_eq!(err.to_string(), "tool not found: nika:missing");
    }

    #[test]
    fn tool_exec_error_timeout_display() {
        let err = ToolExecError::Timeout {
            name: "nika:read".into(),
            duration_ms: 5000,
        };
        assert!(err.to_string().contains("timed out"));
    }

    #[test]
    fn tool_exec_error_not_available_display() {
        let err = ToolExecError::NotAvailable {
            reason: "no executor configured".into(),
        };
        assert!(err.to_string().contains("not available"));
    }

    #[test]
    fn error_meta_details_are_absent_unless_a_fact_was_observed() {
        let plain = ToolErrorMeta::new(Some("NIKA-BUILTIN-FETCH-001".into()), true);
        assert_eq!(plain.details, None);
        // Empty details are no details: the shape of a failure that observed
        // nothing never changes.
        assert_eq!(plain.clone().with_details(ToolErrorDetails::new()), plain);
        let observed = plain.with_details(ToolErrorDetails::new().with_status_code(503));
        assert_eq!(
            observed.details,
            Some(ToolErrorDetails::new().with_status_code(503))
        );
    }

    /// A failure may have left unless its tool says it never did; saying so
    /// changes nothing else: the code, the retry class and the details stay.
    #[test]
    fn error_meta_says_not_sent_only_when_told() {
        let plain = ToolErrorMeta::new(Some("NIKA-MCP-006".into()), false);
        assert!(!plain.not_sent);
        let unsent = plain.clone().with_not_sent();
        assert!(unsent.not_sent);
        assert_eq!(
            (
                unsent.spec_code.as_deref(),
                unsent.transient,
                &unsent.details
            ),
            (Some("NIKA-MCP-006"), false, &None)
        );
        assert_ne!(unsent, plain, "the word is part of the metadata");
        let drifted = ToolErrorMeta::new(Some("NIKA-MCP-003".into()), true).with_not_sent();
        assert_eq!((drifted.transient, drifted.not_sent), (true, true));
    }

    #[test]
    fn error_details_project_only_the_facts_present() {
        assert_eq!(
            ToolErrorDetails::new().with_status_code(404).to_value(),
            serde_json::json!({"status_code": 404})
        );
        assert_eq!(
            ToolErrorDetails::new()
                .with_status_code(503)
                .with_accepted(vec![200, 404])
                .to_value(),
            serde_json::json!({"status_code": 503, "accepted": [200, 404]})
        );
        assert!(ToolErrorDetails::new().is_empty());
        assert_eq!(ToolErrorDetails::new().to_value(), serde_json::json!({}));
        // #2361 · why the request failed joins the facts beside them, alone for a transport
        // failure, and makes the details non-empty.
        let refused = ToolErrorDetails::new().with_failure(RequestFailure::Connect);
        assert!(!refused.is_empty());
        assert_eq!(
            refused.to_value(),
            serde_json::json!({"failure": "connect"})
        );
        assert_eq!(
            ToolErrorDetails::new()
                .with_status_code(404)
                .with_failure(RequestFailure::Status)
                .to_value(),
            serde_json::json!({"status_code": 404, "failure": "status"})
        );
        let words: Vec<&str> = [
            RequestFailure::Status,
            RequestFailure::Timeout,
            RequestFailure::Dns,
            RequestFailure::Connect,
            RequestFailure::Tls,
            RequestFailure::TooLarge,
            RequestFailure::Loop,
            RequestFailure::Limit,
            RequestFailure::Extract,
            RequestFailure::Challenge,
            RequestFailure::Other,
        ]
        .into_iter()
        .map(RequestFailure::as_str)
        .collect();
        assert_eq!(
            words,
            [
                "status",
                "timeout",
                "dns",
                "connect",
                "tls",
                "too_large",
                "loop",
                "limit",
                "extract",
                "challenge",
                "other"
            ],
            "the closed set of the spec, spelled as it is"
        );
        let stopped = ToolErrorDetails::new().with_stopped_call(StoppedCall::new(
            "mcp:s/t",
            "c1",
            StopOutcome::NotSent,
        ));
        assert!(!stopped.is_empty());
        assert_eq!(
            stopped.to_value(),
            serde_json::json!({"stopped_call": {"tool": "mcp:s/t", "call_id": "c1", "outcome": "not_sent"}})
        );
    }

    #[test]
    fn a_stopped_call_fails_with_the_cancel_code_and_names_the_call() {
        let call = ToolCall::new("c7", "mcp:s/slow", serde_json::json!({}));
        for (outcome, word, said) in [
            (StopOutcome::Unknown, "unknown", "after it was sent"),
            (StopOutcome::NotSent, "not_sent", "before it was sent"),
        ] {
            let result = ToolResult::stopped(&call, outcome);
            assert!(result.is_error);
            assert_eq!(result.tool_use_id.as_str(), "c7");
            assert!(
                result.content.contains("`mcp:s/slow`") && result.content.contains(said),
                "{}",
                result.content
            );
            let meta = result.error_meta.expect("the stop's metadata");
            assert_eq!(meta.spec_code.as_deref(), Some("NIKA-CANCEL-001"));
            assert!(!meta.transient, "a stop is never retried");
            let details = meta.details.expect("the stopped call");
            let stopped = details.stopped_call.as_ref().expect("the typed stop");
            assert_eq!(stopped.tool, "mcp:s/slow");
            assert_eq!(stopped.call_id, "c7");
            assert_eq!(stopped.outcome, outcome);
            assert_eq!(
                details.to_value(),
                serde_json::json!({
                    "stopped_call": {"tool": "mcp:s/slow", "call_id": "c7", "outcome": word}
                }),
                "the error details keep the exact wire object for either stop outcome"
            );
        }
    }

    fn _assert_send_sync<T: Send + Sync>() {}

    #[test]
    fn tool_types_send_sync() {
        _assert_send_sync::<ToolCallId>();
        _assert_send_sync::<ToolCall>();
        _assert_send_sync::<ToolResult>();
        _assert_send_sync::<ToolErrorDetails>();
        _assert_send_sync::<StoppedCall>();
    }
}
