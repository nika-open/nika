// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! `VerbAgentError` — the `agent` verb error surface (NIKA-460..470).
//!
//! Spec mapping (`docs/crate-specs/nika-verb-agent.md` §4): budgets are
//! FAILURES (460 turns · 461 tokens · spec `NIKA-AGENT-001/002`), the
//! whitelist violation is the immediate security stop (462 · spec
//! `NIKA-SEC-002` · not model-negotiable), provider failures chain
//! (463 · wire `NIKA-INFER-001` · the same class the `infer` verb
//! speaks · one voice · #468), the final-message schema gate (464 · wire
//! `NIKA-INFER-002`), parameter validation (465), the
//! tool-definition seam failure (466 · wraps the kernel NIKA-234), the
//! stall verdict (467 · ADR-096), and the security-boundary refusal
//! (468 · a whitelisted tool denied by `permits:`/the SSRF floor mid-loop
//! — the wire speaks the boundary's own `NIKA-SEC-004`/`NIKA-SEC-005`,
//! never fed back to the model), and the final message cut at the output
//! cap (470 · spec `NIKA-AGENT-006`), and a declared `images: { save: }` whose session
//! delivered no image bytes, or images a save cannot write as delivered (471 · spec
//! `NIKA-AGENT-007`), or an image whose type is not the one the save path names (472 · spec
//! `NIKA-INFER-006`). A seat that ended its turn on a refusal, its own request limit or an
//! unknown stop speaks the provider class (463 · wire `NIKA-INFER-001`).

use nika_error::codes::{
    NIKA_460, NIKA_461, NIKA_462, NIKA_463, NIKA_464, NIKA_465, NIKA_466, NIKA_467, NIKA_468,
    NIKA_469, NIKA_470, NIKA_471, NIKA_472, NIKA_473, NIKA_1806, NikaCode,
};
use nika_error::traits::NikaErrorCode;
use nika_kernel::ai::harness::{HarnessError, TurnFailureCategory};
use nika_kernel::ai::provider::ProviderError;
use nika_kernel::ai::tool_defs::ToolDefsError;
use nika_types::blame::BlamePolarity;
use nika_types::cost::SpendOnFailure;

/// The `agent` verb error surface.
#[derive(Debug, thiserror::Error, miette::Diagnostic)]
#[non_exhaustive]
pub enum VerbAgentError {
    /// Genuine operator Stop ends the native loop before another model/tool call.
    /// The physical stopped call is retained when a tool returned its typed witness.
    #[error("agent stopped by the operator")]
    #[diagnostic(code(nika::verb::agent_operator_stopped))]
    #[non_exhaustive]
    OperatorStopped {
        /// The actual stopped call, absent when Stop preceded any new dispatch.
        call: Option<Box<nika_kernel::tool_executor::StoppedCall>>,
        /// Already incurred model/tool spend, decorated at the existing return seam.
        spend: Box<SpendOnFailure>,
    },
    /// The loop hit `max_turns` without completing (NIKA-460). F-P22
    /// (NEP-0017): the blame is APPENDED to the verdict, never a rewrite
    /// — a task-written `max_turns:` is imputed « by the caller » (F-A5);
    /// the engine-applied default is imputed « by the contract » that
    /// declares it, and the journal's `task_failed` detail (the Display)
    /// names that faulty contract.
    #[error("agent hit max_turns ({turns}) without completing · blame: {blame} ({blame_source})")]
    #[diagnostic(code(nika::verb::agent_max_turns))]
    MaxTurns {
        /// How many turns ran.
        turns: u32,
        /// The last assistant text (the spec's `partial_output`).
        partial_output: String,
        /// Who the exhausted budget is imputed to (F-P22 · the third
        /// polarity names the contract, not the caller, when the DEFAULT
        /// tripped).
        blame: BlamePolarity,
        /// The faulty contract the blame names (e.g. `spec 02-verbs.md
        /// §agent · max_turns default 10`) — the receipt's declarer.
        blame_source: &'static str,
        /// The spend the loop had already incurred (billed turns are
        /// real money — decorated at the verb's return seam).
        spend: Box<SpendOnFailure>,
    },

    /// The loop exhausted `max_tokens_total` (NIKA-461). The count is
    /// the budget arithmetic (#1518): fresh prompt tokens + output tokens
    /// per call, a cache-read prefix weighing zero — the verdict SAYS so,
    /// because an author sizing the budget must know which sum it follows.
    #[error(
        "agent exhausted max_tokens_total ({total_tokens} counted · fresh prompt + output \
         tokens per turn, cache reads weigh 0)"
    )]
    #[diagnostic(code(nika::verb::agent_max_tokens))]
    MaxTokens {
        /// Cumulative budget-weighted tokens at the stop.
        total_tokens: u64,
        /// The last assistant text (the spec's `partial_output`).
        partial_output: String,
        /// The spend the loop had already incurred.
        spend: Box<SpendOnFailure>,
    },

    /// The final message (no tool calls) stopped at the output cap: cut, not a completion
    /// (NIKA-470 · wire `NIKA-AGENT-006` · the rule of the `infer` verb's
    /// `NIKA-INFER-005`). An agent turn runs under the provider's own cap; the cut text
    /// rides `partial_output` for an `on_error:` recovery.
    #[error(
        "agent's final message was cut at the provider's output cap (stop reason \
         `{stop_reason}`) — ask for a shorter final message, or recover the partial \
         message through on_error:"
    )]
    #[diagnostic(code(nika::verb::agent_final_cut))]
    FinalCut {
        /// The cut final message (the spec's `partial_output`).
        partial_output: String,
        /// The provider's own word for the stop (`max_tokens` · `length` · `MAX_TOKENS`).
        stop_reason: String,
        /// The spend the loop had already incurred.
        spend: Box<SpendOnFailure>,
    },

    /// A delegated seat ended its turn without completing it (NIKA-463 · wire
    /// `NIKA-INFER-001`, the code of a provider that refused or failed the response): the
    /// agent stopped on a refusal (`refusal`), at its limit of model requests for the turn
    /// (`max_turn_requests`: the task's `max_turns:` when the seat was sent one, otherwise the
    /// harness's own), called off (`cancelled`: by the harness, on a permission request Nika
    /// could only cancel because the harness offered no way to refuse it and go on, or at the
    /// task's `timeout:`), or with a word this engine does not know, which is never read as a
    /// completion. The seat's stop ([`crate::AgentInput::seat_stop`], in the engine asked at the
    /// task's `timeout:`, whose record then replaces this failure) also fails a turn the agent
    /// did not end within the stop bound (`unanswered`) and a turn that ended (`end_turn`)
    /// when the stop was asked before its session completed: the task returns no value. Their
    /// words say what happened after the fact, naming no `timeout:`.
    /// The text received rides `partial_output`, masked like every failed record. A seat stopped
    /// at its output cap is [`Self::FinalCut`].
    #[error(
        "{}; recover the text received through on_error:",
        harness_stopped_words(.stop_reason)
    )]
    #[diagnostic(code(nika::verb::agent_harness_stopped))]
    HarnessStopped {
        /// The agent's own word for the stop, as the engine kept it (an unknown word that is
        /// no protocol word reads `unrecognized`).
        stop_reason: String,
        /// Every message the turn received, in order (the spec's `partial_output`).
        partial_output: String,
        /// Empty-honest: no billed spend is metered on a seat.
        spend: Box<SpendOnFailure>,
    },

    /// The seat's stop ([`crate::AgentInput::seat_stop`]) was asked before the seat answered
    /// anything (wire `NIKA-INFER-001`, as a stopped turn): an attempt that starts once the stop
    /// was asked opens no session, and a session that fails, its stop asked, before any sign of
    /// a prompt came back (the ACP client refuses to write its first prompt once the stop is
    /// asked, or the session failed once that prompt was written) hands back no turn either. It
    /// carries no `partial_output` and no stop reason. Inside the engine the stop is the task's
    /// `timeout:`, and the runtime replaces this failure with the task's timeout record; a
    /// caller that asks the stop itself receives it as it is.
    #[error("the seat's stop was asked before the seat answered anything: no turn came back")]
    #[diagnostic(code(nika::verb::agent_harness_stopped))]
    HarnessStoppedBeforeTurn {
        /// Empty-honest: the seat answered nothing, so no call is counted; a prompt written
        /// before the session failed showed no sign of itself and counts none, as a session
        /// with no sign of its prompt never did.
        spend: Box<SpendOnFailure>,
    },

    /// The provider interrupted a turn's generation on its side (`StopReason::Interrupted` ·
    /// NIKA-463 · wire `NIKA-INFER-001`, the code of every mid-loop provider failure): the
    /// message is incomplete, so none of it is acted on (no call is dispatched) and it carries
    /// no `partial_output`. The provider can serve the next call: the author's `retry:` decides.
    #[error(
        "agent turn was interrupted by the provider (stop reason `{stop_reason}`): the message \
         is incomplete; the task's retry: decides"
    )]
    #[diagnostic(code(nika::verb::agent_turn_interrupted))]
    TurnInterrupted {
        /// The provider's own word for the stop (`insufficient_system_resource` · `aborted` ·
        /// `error` · `pause_turn` · `schema_enforcement_failed`).
        stop_reason: String,
        /// The spend the loop had already incurred.
        spend: Box<SpendOnFailure>,
    },

    /// The backend omitted the usage block on a PRICED model (NIKA-469 ·
    /// wire `NIKA-AGENT-005`) — every budget and ledger reads that turn as
    /// free, so the loop fails CLOSED instead of continuing invisibly
    /// (the 2026-07-29 audit, run 3 · R3-F1: an omitting backend
    /// completed a 2-turn loop green under `max_tokens_total: 1` over
    /// 1,800 billed tokens — reproduced both directions on the oracle).
    /// The mock/local zero is a TRUE zero and stays the documented
    /// unmetered carve-out; a number is never invented.
    #[error(
        "the provider reported no token usage for priced model `{model}` — the budget cannot meter this call (fail-closed)"
    )]
    #[diagnostic(code(nika::verb::agent_usage_unmetered))]
    UsageUnmetered {
        /// The priced model whose spend is now invisible.
        model: String,
        /// The spend the loop had already incurred (billed turns are real).
        spend: Box<SpendOnFailure>,
    },

    /// The model requested a tool outside the whitelist (NIKA-462).
    /// Security boundaries are not model-negotiable: immediate failure.
    #[error("agent requested non-whitelisted tool `{tool}`")]
    #[diagnostic(code(nika::verb::agent_whitelist_violation))]
    WhitelistViolation {
        /// The denied tool id.
        tool: String,
        /// The spend the loop had already incurred (a mid-loop denial
        /// arrives after billed turns).
        spend: Box<SpendOnFailure>,
    },

    /// A provider call failed mid-loop (NIKA-463 · wire `NIKA-INFER-001`).
    #[error("agent inference failed: {source}")]
    #[diagnostic(code(nika::verb::agent_inference))]
    Inference {
        /// The underlying provider error.
        #[source]
        source: ProviderError,
        /// The spend of the turns that DID run before this call failed
        /// (the failing call reports no usage; generated tokens and any
        /// provider billing for that interrupted call remain unknown).
        spend: Box<SpendOnFailure>,
    },

    /// The final message failed `schema:` validation (NIKA-464 · wire
    /// `NIKA-INFER-002`).
    #[error("agent final message failed schema validation: {detail}")]
    #[diagnostic(code(nika::verb::agent_schema_validation))]
    SchemaValidation {
        /// Why validation failed (parse or schema detail): the violations below, worded once.
        detail: String,
        /// The rejected final message (`error.details.partial_output`), whole: what the model
        /// answered, or every message of the seat's turn (the schema judged its last), kept so
        /// the work it holds is not lost with the task. The trace
        /// keeps its first 64 KiB, cut once the run's secrets in it are masked. Empty when no
        /// message was received (a schema that does not compile).
        partial_output: String,
        /// Every way the message missed the schema, in the validator's order
        /// (`error.details.violations`): the first 32, each led by its JSON pointer below the
        /// root (a segment the schema does not declare reads `*`), worded without the value it
        /// judged or a key the message holds (both are in `partial_output`), and at most 256
        /// bytes. Empty when no message was received.
        violations: Vec<String>,
        /// How many more violations the validator found past `violations`
        /// (`error.details.violations_unlisted` when not zero).
        unlisted: usize,
        /// The spend of the billed turns + re-ask round-trips.
        spend: Box<SpendOnFailure>,
    },

    /// An `agent` parameter is invalid (NIKA-465).
    #[error("invalid `agent` parameter `{param}`: {detail}")]
    #[diagnostic(code(nika::verb::agent_invalid_param))]
    InvalidParam {
        /// Which parameter failed validation.
        param: &'static str,
        /// Why it failed.
        detail: String,
    },

    /// The route cannot carry the task's `vision:` (spec 02 §Reference images): the engine's
    /// own loop has no session to send images to. Spec code `NIKA-INFER-006`; internal
    /// number NIKA-465, as for any request refused before the loop starts.
    #[error("the route cannot carry `vision:`: {detail}")]
    #[diagnostic(code(nika::verb::agent_vision_route))]
    VisionRoute {
        /// Why the route cannot carry it, and what to do instead.
        detail: String,
    },

    /// The route cannot carry the task's `images.draw:` (spec 02 §Harness images, `draw:`):
    /// its application brings an image channel of its own (`codex` · `antigravity`), so the
    /// engine serves it no image tool. Spec code `NIKA-INFER-006`; internal number NIKA-465, as
    /// for any request refused before the first prompt.
    #[error("the route cannot carry `images.draw`: {detail}")]
    #[diagnostic(code(nika::verb::agent_draw_route))]
    DrawRoute {
        /// The rule that refuses it, and what to do instead.
        detail: String,
    },

    /// The tool-definition source failed (NIKA-466 · wraps kernel 234).
    #[error("agent tool definitions unavailable: {source}")]
    #[diagnostic(code(nika::verb::agent_tool_defs))]
    ToolDefs {
        /// The underlying kernel seam error.
        #[source]
        source: ToolDefsError,
    },

    /// The loop stalled: an identical action+observation cycle repeated
    /// past the stall threshold after the corrective reflection was
    /// already spent (NIKA-467 · ADR-096). Further turns would burn
    /// budget on a proven no-progress loop.
    #[error(
        "agent stalled: a {period}-turn action cycle repeated {repeats}× with \
         identical observations (no progress)"
    )]
    #[diagnostic(code(nika::verb::agent_stalled))]
    Stalled {
        /// Detected cycle length in turns.
        period: u32,
        /// How many times the cycle repeated.
        repeats: u32,
        /// The last assistant text (the spec's `partial_output`).
        partial_output: String,
        /// The spend the stalled loop had already incurred.
        spend: Box<SpendOnFailure>,
    },

    /// A whitelisted tool was REFUSED by the security boundary mid-loop
    /// (NIKA-468): the declared `permits:` capability boundary
    /// (`NIKA-SEC-004`) or the SSRF floor (`NIKA-SEC-005`). Same class as
    /// the whitelist violation — security boundaries are not
    /// model-negotiable, so the refusal is NEVER fed back to the model
    /// (spec §permits · `security_error` · the invariant
    /// `nika-cap/src/permits.rs`, the runtime's `security_err` and
    /// `nika-types` state): the loop fails immediately. The boundary's
    /// own spec code rides the wire (one voice with a bare `invoke`
    /// refusal) — the internal registry numeral never surfaces.
    #[error("agent tool `{tool}` refused by the security boundary ({code})")]
    #[diagnostic(code(nika::verb::agent_security_boundary))]
    SecurityBoundary {
        /// The denied tool id.
        tool: String,
        /// The boundary's own spec code (`NIKA-SEC-004` · `NIKA-SEC-005`),
        /// passed through as the wire code.
        code: String,
        /// The spend the loop had already incurred (a mid-loop refusal
        /// arrives after billed turns).
        spend: Box<SpendOnFailure>,
    },

    /// Under a cost cap, the model asked for an `mcp:` call whose price is not usable
    /// (NIKA-473 · wire `NIKA-AGENT-008` · spec 02 §The cost of an MCP call): the
    /// cap cannot bound it, so the loop fails before any call of that turn is
    /// sent. A `budget_error`, as an exhausted turn or token budget is, never fed
    /// back to the model; the last assistant text rides `partial_output`.
    #[error(
        "agent's call to `{tool}` was refused before its request: the price given for it is \
         not usable, so the cost cap cannot bound it — drop the tool from the agent's tools:, \
         run with no cap, or recover the partial output through on_error:"
    )]
    #[diagnostic(code(nika::verb::agent_mcp_cost_cap))]
    McpCostCapped {
        /// The refused `mcp:` tool.
        tool: String,
        /// The last assistant text (the spec's `partial_output`).
        partial_output: String,
        /// The spend the loop had already incurred.
        spend: Box<SpendOnFailure>,
    },

    /// Under a cost cap, a call of the image tool the engine serves the seat (`images.draw`)
    /// reads unpriced or carries a quote the cap cannot admit (NIKA-473 · wire
    /// `NIKA-AGENT-008` · spec 02 §Harness images): it is refused before its request and the
    /// task fails, as an agent loop's cost-cap refusal does, never fed back as a tool error.
    #[error(
        "a call of the image tool the engine serves the seat was refused before its request: \
         under the run's cost cap it reads unpriced or its quote does not fit what the cap \
         leaves — raise or drop the cap, or declare a model the engine prices in images.draw"
    )]
    #[diagnostic(code(nika::verb::agent_draw_cost_cap))]
    DrawCostCapped {
        /// The last assistant message (the spec's `partial_output`): the text the seat sent in
        /// the turn that made the call, whole; empty when it sent none before the call.
        partial_output: String,
        /// The spend the attempt had already incurred.
        spend: Box<SpendOnFailure>,
    },

    /// The task declares `images: { save: }` and its harness session delivered no image
    /// bytes (NIKA-471 · wire `NIKA-AGENT-007` · spec 02 §Harness images): none was
    /// generated, or the harness only REPORTED a saved path, which is never opened. The
    /// declared file is never left unwritten behind a success. When the turn's text shows that
    /// the seat's image tool refused to draw (its quota spent, or no capacity), the message
    /// opens with that cause, so a person reads why before what.
    #[error(
        "{}the task declares `images: {{ save: }}` and its session delivered no image bytes \
         ({reported} path(s) the harness reported were not opened, by design){}{}",
        refusal_words(.refusal.as_deref()),
        folder_words(.folder.as_deref()),
        folder_words(.draws.as_deref())
    )]
    #[diagnostic(code(nika::verb::agent_no_image))]
    NoImage {
        /// Why the seat's image tool drew nothing, read from the turn's own text by the harness
        /// image delivery (`image_tool_refusal`): its quota spent (HTTP 429, with the
        /// reset time the seat stated, as the seat's estimate) or no capacity (HTTP 503). `None`
        /// when the text names no such refusal.
        refusal: Option<String>,
        /// How many image observations carried only a reported path.
        reported: usize,
        /// On a seat whose images are read from its session folder, why that read gave none
        /// (spec 17 §Harness image folder reads): « its session folder held no new image ».
        folder: Option<String>,
        /// On a task that declares `images.draw`, why the calls of the engine's image tool drew
        /// nothing: each rule in the engine's own words, with the builtin's code for a call its
        /// provider failed, never the provider's own text (spec 02 §Harness images).
        draws: Option<String>,
        /// What the turn gave, as a failure keeps it (`error.details.partial_output`): its
        /// whole text, every message on a line of its own, when the turn held several
        /// messages; otherwise its one message, or under `schema:` the object validated in it,
        /// as JSON.
        partial_output: String,
        /// Empty-honest: a harness reports no meterable spend.
        spend: Box<SpendOnFailure>,
    },

    /// The task declares `images: { save: }` and the images its session gave cannot be saved
    /// as delivered (NIKA-471 · wire `NIKA-AGENT-007` · spec 02 §Harness images): more than
    /// the four a save writes, or, on a seat whose images are read from its session folder, a
    /// session id that names no folder (judged before any prompt). Nothing is written.
    #[error("the task declares `images: {{ save: }}` and {reason}")]
    #[diagnostic(code(nika::verb::agent_image_delivery))]
    #[non_exhaustive]
    ImageDelivery {
        /// Why the delivery cannot be saved, in words that end the message.
        reason: String,
        /// What the turn gave, as [`Self::NoImage`] keeps it; empty before any prompt.
        partial_output: String,
        /// Empty-honest: a harness reports no meterable spend.
        spend: Box<SpendOnFailure>,
    },

    /// The task declares `images: { save: }` and an image's bytes are not the type the save
    /// path's extension names (NIKA-472 · wire `NIKA-INFER-006` · spec 02 §Harness images): a
    /// JPEG under `.png` is refused before any write, and the bytes are never converted.
    #[error(
        "the image to be saved at `{path}` is {}, where the path's extension names {named}; \
         nothing was written (its bytes are never converted)",
        .found.unwrap_or("of no image type")
    )]
    #[diagnostic(code(nika::verb::agent_image_type))]
    #[non_exhaustive]
    ImageType {
        /// The path the image would be written at (with `-n` for image n ≥ 2).
        path: String,
        /// The media type the path's extension names.
        named: &'static str,
        /// The media type read from the image's bytes, `None` for no image type.
        found: Option<&'static str>,
        /// What the turn gave, as [`Self::NoImage`] keeps it: the turn ran before the save
        /// refused its image.
        partial_output: String,
        /// Empty-honest: a harness reports no meterable spend.
        spend: Box<SpendOnFailure>,
    },

    /// The engine could not write a received image at the task's `images.save` path
    /// (spec 02 §Harness images): the write builtin's own failure, its internal and spec
    /// codes (`NIKA-BUILTIN-WRITE-001` …) both the write's. A boundary refusal is
    /// [`Self::SecurityBoundary`] instead.
    #[error("the received image could not be written at `{path}`: {detail}")]
    #[diagnostic(code(nika::verb::agent_image_write))]
    ImageWrite {
        /// The path the task declared (with `-n` for image n ≥ 2).
        path: String,
        /// The write's own internal code: the image was received, the write failed.
        internal: NikaCode,
        /// The write's own spec code.
        code: String,
        /// The write's own words.
        detail: String,
        /// Empty-honest: a harness reports no meterable spend.
        spend: Box<SpendOnFailure>,
    },

    /// The user's agent harness itself failed the task under a declared
    /// access, typed by its own class (unavailable · the session died · the
    /// harness or the selection refused · the harness reported a failed
    /// turn). The task's code is the spec's `NIKA-INFER-001`, the code the
    /// same failure has without a declaration; the class and its diagnostic
    /// number (NIKA-1803 · NIKA-1804 · NIKA-1805) are the record's
    /// `details.access`, never the code a workflow reads.
    #[error("agent harness: {source}")]
    #[diagnostic(code(nika::access::agent_harness))]
    Harness {
        /// The harness's typed failure.
        #[source]
        source: nika_kernel::ai::harness::HarnessError,
        /// Empty-honest: a harness reports no meterable spend.
        spend: Box<SpendOnFailure>,
    },

    /// The harness asked for authority the workflow's `permits:` grants
    /// do not cover, and no operator answer is bound (NIKA-1806 · P3
    /// B5). This is NOT a failure — it is the durable human gate
    /// (ADR-099's harness twin): the runtime recognizes this exact
    /// branch and PAUSES the run, the gate question surfacing VERBATIM
    /// (a gate question is never auto-answered, never paraphrased).
    /// `--resume --answer <task>=true|false` binds the human verdict.
    #[error("harness gate: {question}")]
    #[diagnostic(code(nika::access::harness_gate))]
    HarnessGate {
        /// The harness's ask, verbatim — the pause surfaces it untouched.
        question: String,
        /// The bridge judge's why (the grant the ask missed).
        detail: String,
        /// Empty: the turn paused before the harness reported its usage, so
        /// no meter priced it. Its prompt went out all the same: the paused
        /// turn rides the observer as one call of unknown counts
        /// (`AgentEvent::HarnessTurnFailed`).
        spend: Box<SpendOnFailure>,
    },
}

impl VerbAgentError {
    /// Attach the loop's already-incurred spend — decorated ONCE at the
    /// verb's return seam (billed turns are real money whether or not
    /// the task succeeds; the dispatch layer prices this, the run
    /// ledger debits it, the `--max-cost-usd` gate sees it). Pre-loop
    /// variants (`InvalidParam` · `ToolDefs`) carry none by
    /// construction and pass through unchanged.
    #[must_use]
    pub fn with_spend(mut self, incurred: SpendOnFailure) -> Self {
        let incurred = Box::new(incurred);
        match &mut self {
            Self::MaxTurns { spend, .. }
            | Self::OperatorStopped { spend, .. }
            | Self::MaxTokens { spend, .. }
            | Self::FinalCut { spend, .. }
            | Self::HarnessStopped { spend, .. }
            | Self::HarnessStoppedBeforeTurn { spend }
            | Self::TurnInterrupted { spend, .. }
            | Self::UsageUnmetered { spend, .. }
            | Self::WhitelistViolation { spend, .. }
            | Self::Inference { spend, .. }
            | Self::SchemaValidation { spend, .. }
            | Self::Stalled { spend, .. }
            | Self::McpCostCapped { spend, .. }
            | Self::DrawCostCapped { spend, .. }
            | Self::SecurityBoundary { spend, .. }
            | Self::Harness { spend, .. }
            | Self::NoImage { spend, .. }
            | Self::ImageDelivery { spend, .. }
            | Self::ImageType { spend, .. }
            | Self::ImageWrite { spend, .. }
            | Self::HarnessGate { spend, .. } => *spend = incurred,
            Self::InvalidParam { .. }
            | Self::VisionRoute { .. }
            | Self::DrawRoute { .. }
            | Self::ToolDefs { .. } => {}
        }
        self
    }

    /// `lane`, the route this failure left, with what its session was sent and confirmed when
    /// the session refused the selection before the prompt (spec 01 §run · « Four facts », kept
    /// for each route tried, apart): the record of a route left never borrows another route's
    /// facts. Any other failure leaves `lane` as it was.
    #[must_use]
    pub fn witnessed(
        &self,
        lane: nika_types::access::AccessPlan,
    ) -> nika_types::access::AccessPlan {
        let Self::Harness { source, .. } = self else {
            return lane;
        };
        let refused = (lane.requirement.as_deref()).and_then(|asked| {
            crate::selection::refused_evidence(asked, Some(lane.model.clone()), source)
        });
        match refused {
            Some(evidence) => lane.with_selection(Some(evidence)),
            None => lane,
        }
    }

    /// The spend the failed loop had already incurred, when the variant
    /// carries one AND it could price to anything (a zero-signal spend
    /// reads as `None` — nothing to meter, nothing to decorate).
    #[must_use]
    pub fn spend(&self) -> Option<&SpendOnFailure> {
        match self {
            Self::MaxTurns { spend, .. }
            | Self::OperatorStopped { spend, .. }
            | Self::MaxTokens { spend, .. }
            | Self::FinalCut { spend, .. }
            | Self::HarnessStopped { spend, .. }
            | Self::HarnessStoppedBeforeTurn { spend }
            | Self::TurnInterrupted { spend, .. }
            | Self::UsageUnmetered { spend, .. }
            | Self::WhitelistViolation { spend, .. }
            | Self::Inference { spend, .. }
            | Self::SchemaValidation { spend, .. }
            | Self::Stalled { spend, .. }
            | Self::McpCostCapped { spend, .. }
            | Self::DrawCostCapped { spend, .. }
            | Self::SecurityBoundary { spend, .. }
            | Self::Harness { spend, .. }
            | Self::NoImage { spend, .. }
            | Self::ImageDelivery { spend, .. }
            | Self::ImageType { spend, .. }
            | Self::ImageWrite { spend, .. }
            | Self::HarnessGate { spend, .. } => spend.has_signal().then_some(spend),
            Self::InvalidParam { .. }
            | Self::VisionRoute { .. }
            | Self::DrawRoute { .. }
            | Self::ToolDefs { .. } => None,
        }
    }

    /// The record's `details` (spec 05) of a failure that holds a received text, at
    /// `partial_output`: a cut final message beside the provider's stop reason; a final
    /// message the `schema:` rejected beside every violation it holds; the last assistant
    /// text of an exhausted budget (spec 02 §agent, termination outcomes). Each text is kept
    /// whole here: the run's redacting sink cuts it to its first 64 KiB in the trace, after the
    /// secrets in it are masked (a cut first could split one). A failure of a declared seat
    /// carries its class and diagnostic number at `access`. Every other failure, and any other
    /// error, carries none.
    #[must_use]
    pub fn details_of(err: &dyn NikaErrorCode) -> Option<serde_json::Value> {
        match err.as_any().downcast_ref::<Self>()? {
            Self::SchemaValidation {
                partial_output,
                violations,
                unlisted,
                ..
            } if !violations.is_empty() => {
                let mut details = serde_json::json!({
                    "partial_output": partial_output,
                    "violations": violations,
                });
                if *unlisted > 0 {
                    details["violations_unlisted"] = serde_json::json!(unlisted);
                }
                Some(details)
            }
            Self::MaxTurns { partial_output, .. }
            | Self::MaxTokens { partial_output, .. }
            | Self::McpCostCapped { partial_output, .. }
            | Self::DrawCostCapped { partial_output, .. }
                if !partial_output.is_empty() =>
            {
                Some(serde_json::json!({ "partial_output": partial_output }))
            }
            Self::OperatorStopped {
                call: Some(call), ..
            } => Some(serde_json::json!({
                "stopped_call": call.to_value(),
            })),
            Self::FinalCut {
                partial_output,
                stop_reason,
                ..
            }
            | Self::HarnessStopped {
                partial_output,
                stop_reason,
                ..
            } => Some(serde_json::json!({
                "partial_output": partial_output,
                "stop_reason": stop_reason,
            })),
            Self::NoImage { partial_output, .. }
            | Self::ImageDelivery { partial_output, .. }
            | Self::ImageType { partial_output, .. } => Some(serde_json::json!({
                "partial_output": partial_output,
            })),
            Self::Harness { source, .. } => Some(access_details(source)),
            _ => None,
        }
    }
}

/// The `details` of a task a declared seat failed (spec 05): at `access`, the failure's
/// `class` and the `diagnostic` number `nika explain` knows it by. The task's code is the
/// spec's `NIKA-INFER-001` whatever the class, so this is where a reader tells them apart. A
/// failed turn adds the adapter's `category`, whether it offered a retry (`retry_offered`)
/// and, for a limit, which one: `limit: quota` for a spent usage quota the seat's report
/// marks by its shape, `limit: rate` for a rate limit it marks so (#2458), each with
/// `resets_at` (RFC 3339, UTC) and `reset_zone` when the seat dated the reset;
/// `limit: unattributed` when the adapter does not say which limit it reached.
fn access_details(source: &HarnessError) -> serde_json::Value {
    let mut access = serde_json::json!({
        "class": source.class(),
        "diagnostic": source.nika_code().to_string(),
    });
    if let HarnessError::TurnFailed {
        category,
        retry_offered,
        quota,
        ..
    } = source
    {
        access["category"] = serde_json::json!(match category {
            TurnFailureCategory::Limit => "limit",
            TurnFailureCategory::Request => "request",
            TurnFailureCategory::Service => "service",
            TurnFailureCategory::Access => "access",
            _ => "unknown",
        });
        access["retry_offered"] = serde_json::json!(retry_offered);
        if *category == TurnFailureCategory::Limit {
            match quota {
                Some(quota) => {
                    // A rate limit passes; a spent allowance comes back at its reset.
                    let kind = if quota.rate_limit { "rate" } else { "quota" };
                    access["limit"] = serde_json::json!(kind);
                    if let Some(at) = &quota.resets_at {
                        access["resets_at"] = serde_json::json!(at);
                    }
                    if let Some(zone) = &quota.reset_zone {
                        access["reset_zone"] = serde_json::json!(zone);
                    }
                }
                None => access["limit"] = serde_json::json!("unattributed"),
            }
        }
    }
    serde_json::json!({ "access": access })
}

/// One clause at the end of a missing image's message: on a seat whose images are read from its
/// session folder, why that read gave none; on a task that declares `images.draw`, why its calls
/// drew nothing.
fn folder_words(folder: Option<&str>) -> String {
    folder.map_or_else(String::new, |why| format!("; {why}"))
}

/// The cause that opens a [`VerbAgentError::NoImage`] message, when the turn named one.
fn refusal_words(refusal: Option<&str>) -> String {
    refusal.map_or_else(String::new, |why| format!("{why}. Nothing was saved: "))
}

/// A stopped seat turn's message, before its recovery hint: what the turn's word means. The two
/// words only the seat's stop gives (`end_turn`, `unanswered`) say what happened once it was
/// asked, before the session completed; they name no `timeout:`, since a caller may ask the
/// stop without one.
fn harness_stopped_words(stop_reason: &str) -> String {
    match stop_reason {
        "end_turn" => "agent harness ended its turn (stop reason `end_turn`), and its stop was \
                       asked before its session completed, so the task returns no value"
            .to_owned(),
        "unanswered" => "agent harness did not answer its stop (stop reason `unanswered`): the \
                         stop was asked before its session completed and the agent did not end \
                         the turn within the stop bound, so the task returns no value"
            .to_owned(),
        _ => format!(
            "agent harness ended its turn without completing it (stop reason `{stop_reason}`): {}",
            harness_stop_meaning(stop_reason)
        ),
    }
}

/// What a seat's stop word means, for the failure's message.
fn harness_stop_meaning(stop_reason: &str) -> &'static str {
    match stop_reason {
        "refusal" => "the model refused to continue",
        "max_turn_requests" => {
            "the harness reached its limit of model requests for the turn (the task's \
             `max_turns:` when the seat was sent one, otherwise the harness's own)"
        }
        "cancelled" => {
            "the turn was called off, by the harness, on a permission request it offered no way \
             to refuse and go on, or when the task's `timeout:` stopped it"
        }
        _ => "a stop reason this engine does not know is never read as a completion",
    }
}

impl NikaErrorCode for VerbAgentError {
    fn nika_code(&self) -> NikaCode {
        match self {
            Self::OperatorStopped { .. } => nika_error::codes::NIKA_451,
            Self::MaxTurns { .. } => NIKA_460,
            Self::MaxTokens { .. } => NIKA_461,
            Self::FinalCut { .. } => NIKA_470,
            Self::NoImage { .. } | Self::ImageDelivery { .. } => NIKA_471,
            Self::ImageType { .. } => NIKA_472,
            Self::McpCostCapped { .. } | Self::DrawCostCapped { .. } => NIKA_473,
            Self::ImageWrite { internal, .. } => *internal,
            Self::WhitelistViolation { .. } => NIKA_462,
            Self::Inference { .. }
            | Self::TurnInterrupted { .. }
            | Self::HarnessStopped { .. }
            | Self::HarnessStoppedBeforeTurn { .. } => NIKA_463,
            Self::SchemaValidation { .. } => NIKA_464,
            Self::InvalidParam { .. } | Self::VisionRoute { .. } | Self::DrawRoute { .. } => {
                NIKA_465
            }
            Self::ToolDefs { .. } => NIKA_466,
            Self::Stalled { .. } => NIKA_467,
            Self::SecurityBoundary { .. } => NIKA_468,
            Self::UsageUnmetered { .. } => NIKA_469,
            Self::Harness { source, .. } => source.nika_code(),
            Self::HarnessGate { .. } => NIKA_1806,
        }
    }

    /// The user-facing SPEC code (`spec/05-errors.md` · what `on_codes:`
    /// filters on). `NIKA-460` → `NIKA-AGENT-001` (`max_turns`) · `NIKA-461`
    /// → `NIKA-AGENT-002` (`max_tokens`) · `NIKA-462` (non-whitelisted tool)
    /// is the security-stop `NIKA-SEC-002` (spec table `NIKA-SEC-002` ·
    /// agent tool call outside the whitelist). The loop's CHAINED
    /// model-call failures speak the spec's shared classes — the
    /// namespace follows the failure class, not the hosting verb (the
    /// spec's own `NIKA-SEC-002` row is the precedent): a mid-loop
    /// provider failure is `NIKA-INFER-001` (provider call failed · the
    /// SAME code the `infer` verb emits · one voice · #468) and the
    /// final-message schema gate is `NIKA-INFER-002` (structured output
    /// failed `schema:`). The boundary refusal passes the boundary's OWN
    /// code through (`NIKA-SEC-004` · `NIKA-SEC-005`) — the refusal is
    /// the same verdict whether it stopped a bare `invoke` task or an
    /// agent loop, so the wire says the same thing (one voice with the
    /// runtime's `security_err`). A failure of a declared seat (`Harness`)
    /// is the same `NIKA-INFER-001` as without a declaration: its
    /// diagnostic number is internal and rides `details.access`, so
    /// `on_codes:` can name the failure. The remaining variants
    /// (`InvalidParam` · `ToolDefs` · `Stalled`) have no spec namespace
    /// row — they keep their numeric wire form via the trait default.
    fn spec_code(&self) -> String {
        match self {
            Self::OperatorStopped { .. } => {
                nika_kernel::tool_executor::STOPPED_CALL_CODE.to_owned()
            }
            Self::MaxTurns { .. } => "NIKA-AGENT-001".to_owned(),
            Self::MaxTokens { .. } => "NIKA-AGENT-002".to_owned(),
            Self::FinalCut { .. } => "NIKA-AGENT-006".to_owned(),
            Self::NoImage { .. } | Self::ImageDelivery { .. } => "NIKA-AGENT-007".to_owned(),
            Self::ImageType { .. } | Self::VisionRoute { .. } | Self::DrawRoute { .. } => {
                "NIKA-INFER-006".to_owned()
            }
            Self::McpCostCapped { .. } | Self::DrawCostCapped { .. } => "NIKA-AGENT-008".to_owned(),
            Self::UsageUnmetered { .. } => "NIKA-AGENT-005".to_owned(),
            Self::WhitelistViolation { .. } => "NIKA-SEC-002".to_owned(),
            Self::Inference { .. }
            | Self::TurnInterrupted { .. }
            | Self::HarnessStopped { .. }
            | Self::HarnessStoppedBeforeTurn { .. }
            | Self::Harness { .. } => "NIKA-INFER-001".to_owned(),
            Self::SchemaValidation { .. } => "NIKA-INFER-002".to_owned(),
            Self::SecurityBoundary { code, .. } | Self::ImageWrite { code, .. } => code.clone(),
            Self::InvalidParam { .. }
            | Self::ToolDefs { .. }
            | Self::Stalled { .. }
            | Self::HarnessGate { .. } => self.nika_code().to_string(),
        }
    }

    fn is_transient(&self) -> bool {
        match self {
            // Budgets, security and validation are verdicts — rerunning
            // the same loop is workflow policy (`retry:`), not transience.
            // A stall is the same class: the loop PROVED no progress; a
            // blind rerun replays the proof.
            Self::MaxTurns { .. }
            | Self::OperatorStopped { .. }
            | Self::MaxTokens { .. }
            | Self::FinalCut { .. }
            | Self::HarnessStopped { .. }
            | Self::HarnessStoppedBeforeTurn { .. }
            | Self::NoImage { .. }
            | Self::ImageDelivery { .. }
            | Self::ImageType { .. }
            | Self::McpCostCapped { .. }
            | Self::DrawCostCapped { .. }
            | Self::ImageWrite { .. }
            | Self::WhitelistViolation { .. }
            | Self::SchemaValidation { .. }
            | Self::InvalidParam { .. }
            | Self::VisionRoute { .. }
            | Self::DrawRoute { .. }
            | Self::Stalled { .. }
            | Self::SecurityBoundary { .. }
            | Self::UsageUnmetered { .. }
            | Self::HarnessGate { .. } => false,
            // The provider interrupted the turn on its side: the next call can be served.
            Self::TurnInterrupted { .. } => true,
            // Mid-loop provider failures inherit the provider's verdict
            // (rate limits ARE transient).
            Self::Inference { source, .. } => source.is_transient(),
            // The kernel seam is terminal-by-default (its own contract).
            Self::ToolDefs { source } => source.is_transient(),
            // A session death, or a failed turn the adapter offers to retry, heals on
            // retry — of the SAME route.
            Self::Harness { source, .. } => source.is_transient(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_match_the_registry() {
        let cases: Vec<(VerbAgentError, u16)> = vec![
            (
                VerbAgentError::MaxTurns {
                    turns: 10,
                    partial_output: String::new(),
                    blame: BlamePolarity::ByTheContract,
                    blame_source: "spec 02-verbs.md §agent · `max_turns` default 10",
                    spend: Box::default(),
                },
                460,
            ),
            (
                VerbAgentError::MaxTokens {
                    total_tokens: 1,
                    partial_output: String::new(),
                    spend: Box::default(),
                },
                461,
            ),
            (
                VerbAgentError::WhitelistViolation {
                    tool: "nika:rm".to_owned(),
                    spend: Box::default(),
                },
                462,
            ),
            (
                VerbAgentError::SchemaValidation {
                    detail: "x".to_owned(),
                    partial_output: String::new(),
                    violations: Vec::new(),
                    unlisted: 0,
                    spend: Box::default(),
                },
                464,
            ),
            (
                VerbAgentError::InvalidParam {
                    param: "prompt",
                    detail: "empty".to_owned(),
                },
                465,
            ),
            (
                VerbAgentError::VisionRoute {
                    detail: "the engine's own loop".to_owned(),
                },
                465,
            ),
            (
                VerbAgentError::DrawRoute {
                    detail: "a seat with an image channel of its own".to_owned(),
                },
                465,
            ),
            (
                VerbAgentError::ToolDefs {
                    source: ToolDefsError::Unavailable {
                        reason: "down".to_owned(),
                    },
                },
                466,
            ),
            (
                VerbAgentError::Stalled {
                    period: 2,
                    repeats: 5,
                    partial_output: String::new(),
                    spend: Box::default(),
                },
                467,
            ),
            (
                VerbAgentError::SecurityBoundary {
                    tool: "nika:read".to_owned(),
                    code: "NIKA-SEC-004".to_owned(),
                    spend: Box::default(),
                },
                468,
            ),
        ];
        for (err, num) in cases {
            assert_eq!(err.nika_code().num, num, "{err}");
            assert!(!err.is_transient(), "{err} is a verdict, not transient");
        }
    }

    /// A received image the write could not store speaks the write's own codes, never the
    /// « no image delivered » row (NIKA-471 names the opposite cause).
    #[test]
    fn an_image_write_failure_keeps_the_write_codes() {
        let err = VerbAgentError::ImageWrite {
            path: "./out/a.png".to_owned(),
            internal: nika_error::codes::NIKA_451,
            code: "NIKA-BUILTIN-WRITE-001".to_owned(),
            detail: "is a directory".to_owned(),
            spend: Box::default(),
        };
        assert_eq!(err.nika_code(), nika_error::codes::NIKA_451);
        assert_ne!(err.nika_code(), NIKA_471);
        assert_eq!(err.spec_code(), "NIKA-BUILTIN-WRITE-001");
    }

    #[test]
    fn a_missing_saved_image_is_agent_007_a_verdict_with_its_message() {
        let err = VerbAgentError::NoImage {
            refusal: None,
            reported: 1,
            folder: None,
            draws: None,
            partial_output: "I saved it to ~/.codex/generated_images".to_owned(),
            spend: Box::default(),
        };
        assert_eq!(err.nika_code().num, 471);
        assert_eq!(err.spec_code(), "NIKA-AGENT-007");
        assert!(!err.is_transient(), "a run that made no image is a verdict");
        assert!(
            err.to_string()
                .contains("1 path(s) the harness reported were not opened")
        );
        assert_eq!(
            VerbAgentError::details_of(&err),
            Some(serde_json::json!({"partial_output": "I saved it to ~/.codex/generated_images"}))
        );
    }

    /// Spec 02 §Harness images · a save that cannot write what the session gave is
    /// `NIKA-AGENT-007`, a type the path does not name is `NIKA-INFER-006`; both verdicts, and
    /// a missing image on a folder seat says why the folder gave none.
    #[test]
    fn an_undeliverable_or_mistyped_image_has_its_own_code() {
        let five = VerbAgentError::ImageDelivery {
            reason: "its session delivered 5 images".to_owned(),
            partial_output: "five boats".to_owned(),
            spend: Box::default(),
        };
        assert_eq!(
            (five.nika_code(), five.spec_code().as_str()),
            (NIKA_471, "NIKA-AGENT-007")
        );
        assert!(!five.is_transient());
        assert_eq!(
            VerbAgentError::details_of(&five),
            Some(serde_json::json!({"partial_output": "five boats"}))
        );
        let mistyped = VerbAgentError::ImageType {
            path: "./out/boat.png".to_owned(),
            named: "image/png",
            found: Some("image/jpeg"),
            partial_output: "a red boat".to_owned(),
            spend: Box::default(),
        };
        assert_eq!(
            (mistyped.nika_code(), mistyped.spec_code().as_str()),
            (NIKA_472, "NIKA-INFER-006")
        );
        assert!(!mistyped.is_transient());
        assert_eq!(
            mistyped.to_string(),
            "the image to be saved at `./out/boat.png` is image/jpeg, where the path's extension \
             names image/png; nothing was written (its bytes are never converted)"
        );
        assert_eq!(
            VerbAgentError::details_of(&mistyped),
            Some(serde_json::json!({"partial_output": "a red boat"}))
        );
        let absent = VerbAgentError::NoImage {
            refusal: None,
            reported: 0,
            folder: Some("its session folder was absent after the turns".to_owned()),
            draws: None,
            partial_output: String::new(),
            spend: Box::default(),
        };
        assert!(
            absent
                .to_string()
                .ends_with("by design); its session folder was absent after the turns"),
            "{absent}"
        );
    }

    /// A seat whose image tool refused to draw names that cause first: a person reads « quota
    /// spent, back after 3h19m2s » before the save's bookkeeping, and the seat's words stay whole
    /// at `partial_output`.
    #[test]
    fn a_refused_draw_opens_its_message_with_the_cause() {
        let said = "Encountered error in tool execution: image generation quota exceeded, try \
                    again later: transport error (ResourceExhausted, HTTP 429): You have exhausted \
                    your capacity on this model. Your quota will reset after 3h19m2s.";
        let err = VerbAgentError::NoImage {
            // The words `harness_images::image_tool_refusal` gives for this text (its own tests,
            // under the `access-harness` feature, pin them).
            refusal: Some(
                "its image tool refused to draw: the seat's image quota is spent (HTTP 429), and \
                 the seat says it resets after 3h19m2s (its own estimate; a draw may pass sooner)"
                    .to_owned(),
            ),
            reported: 0,
            folder: Some("its session folder held no new image".to_owned()),
            draws: None,
            partial_output: said.to_owned(),
            spend: Box::default(),
        };
        assert_eq!(err.spec_code(), "NIKA-AGENT-007");
        let message = err.to_string();
        assert!(
            message.starts_with(
                "its image tool refused to draw: the seat's image quota is spent (HTTP 429), and \
                 the seat says it resets after 3h19m2s (its own estimate; a draw may pass \
                 sooner). Nothing was saved: the task declares `images: { save: }`"
            ),
            "{message}"
        );
        assert!(
            message.ends_with("; its session folder held no new image"),
            "{message}"
        );
        assert_eq!(
            VerbAgentError::details_of(&err),
            Some(serde_json::json!({"partial_output": said}))
        );
    }

    /// Spec 02 §The cost of an MCP call: an `mcp:` call a cap refused is
    /// `NIKA-AGENT-008` on the wire (473 inside), a verdict, its message naming the
    /// tool and the remedy, the last assistant text at `partial_output`.
    #[test]
    fn an_mcp_call_a_cap_refused_is_agent_008_with_its_partial_output() {
        let err = VerbAgentError::McpCostCapped {
            tool: "mcp:remote/search".to_owned(),
            partial_output: "Let me look that up.".to_owned(),
            spend: Box::default(),
        };
        assert_eq!(err.nika_code(), NIKA_473);
        assert_eq!(err.spec_code(), "NIKA-AGENT-008");
        assert!(!err.is_transient(), "the same call meets the same cap");
        let message = err.to_string();
        assert!(message.contains("`mcp:remote/search`"), "{message}");
        assert!(
            message.contains("price given for it is not usable"),
            "{message}"
        );
        assert!(
            message.contains("drop the tool from the agent's tools:"),
            "{message}"
        );
        assert!(message.contains("on_error:"), "{message}");
        assert_eq!(
            VerbAgentError::details_of(&err),
            Some(serde_json::json!({"partial_output": "Let me look that up."}))
        );
        let spent = SpendOnFailure::new(
            nika_types::token_usage::TokenUsage::new(40, 12),
            None,
            Some("mock/agent".to_owned()),
        );
        assert_eq!(err.with_spend(spent.clone()).spend(), Some(&spent));
    }

    #[test]
    fn inference_maps_to_463_and_inherits_provider_transience() {
        use nika_kernel::ai::provider::ProviderError;
        // A rate-limit IS transient — the agent must propagate that so a
        // `retry:` policy can act (hardcoding `false` here would be a bug).
        let transient = VerbAgentError::Inference {
            source: ProviderError::RateLimited {
                retry_after_ms: Some(2000),
            },
            spend: Box::default(),
        };
        assert_eq!(transient.nika_code().num, 463);
        assert!(
            transient.is_transient(),
            "rate limit propagates as transient"
        );

        // A 4xx API error is terminal — same delegation, opposite verdict.
        let terminal = VerbAgentError::Inference {
            source: ProviderError::Api {
                status: 400,
                message: "bad request".to_owned(),
            },
            spend: Box::default(),
        };
        assert!(!terminal.is_transient(), "a 400 is a verdict");
    }

    #[test]
    fn chained_failures_speak_the_shared_spec_classes_on_the_wire() {
        // #468 · one-voice: the wire code (`spec_code()` · what
        // `on_codes:` matches and `tasks.X.error.code` carries) is the
        // spec's shared class, never the internal registry numeral —
        // `NIKA-463`/`NIKA-464` are outside the spec grammar and
        // `nika check` rejects them in `on_codes:`.
        use nika_kernel::ai::provider::ProviderError;
        let inference = VerbAgentError::Inference {
            source: ProviderError::Api {
                status: 408,
                message: "HTTP request timed out after 300000ms".to_owned(),
            },
            spend: Box::default(),
        };
        assert_eq!(inference.spec_code(), "NIKA-INFER-001");
        let schema = VerbAgentError::SchemaValidation {
            detail: "missing field".to_owned(),
            partial_output: String::new(),
            violations: Vec::new(),
            unlisted: 0,
            spend: Box::default(),
        };
        assert_eq!(schema.spec_code(), "NIKA-INFER-002");
        // Classes WITHOUT a spec row keep the numeric wire form.
        let param = VerbAgentError::InvalidParam {
            param: "prompt",
            detail: "empty".to_owned(),
        };
        assert_eq!(param.spec_code(), "NIKA-465");
    }

    /// A seat's unfinished turn speaks the provider class, names its stop and what it means,
    /// keeps the text received at `partial_output`, and is a verdict.
    #[test]
    fn a_stopped_seat_turn_names_its_reason_and_keeps_its_text() {
        for (word, meaning) in [
            ("refusal", "the model refused to continue"),
            (
                "max_turn_requests",
                "the harness reached its limit of model requests for the turn (the task's \
                 `max_turns:` when the seat was sent one, otherwise the harness's own)",
            ),
            (
                "unrecognized",
                "a stop reason this engine does not know is never read as a completion",
            ),
        ] {
            let err = VerbAgentError::HarnessStopped {
                stop_reason: word.to_owned(),
                partial_output: "I looked at the file. I can't".to_owned(),
                spend: Box::default(),
            };
            assert_eq!(err.nika_code().num, 463, "{word}");
            assert_eq!(err.spec_code(), "NIKA-INFER-001", "{word}");
            assert!(!err.is_transient(), "{word} is a verdict");
            assert_eq!(
                err.to_string(),
                format!(
                    "agent harness ended its turn without completing it (stop reason \
                     `{word}`): {meaning}; recover the text received through on_error:"
                )
            );
            assert_eq!(
                VerbAgentError::details_of(&err),
                Some(
                    serde_json::json!({"partial_output": "I looked at the file. I can't",
                    "stop_reason": word})
                )
            );
        }
    }

    #[test]
    fn budget_errors_carry_the_partial_output() {
        let err = VerbAgentError::MaxTurns {
            turns: 3,
            partial_output: "draft so far".to_owned(),
            blame: BlamePolarity::ByTheCaller,
            blame_source: "the task's own `max_turns:`",
            spend: Box::default(),
        };
        if let VerbAgentError::MaxTurns { partial_output, .. } = &err {
            assert_eq!(partial_output, "draft so far");
        }
        assert!(err.to_string().contains('3'));
    }

    #[test]
    fn security_boundary_speaks_the_boundary_code_on_the_wire() {
        // One-voice: a `permits:` refusal that stops an agent loop carries
        // the SAME wire code a bare `invoke` refusal carries (what
        // `on_codes:` filters and `tasks.X.error.code` records) — the
        // internal registry numeral NIKA-468 never surfaces (it is outside
        // the spec grammar, exactly like 463/464 → NIKA-INFER-00x).
        for code in ["NIKA-SEC-004", "NIKA-SEC-005"] {
            let err = VerbAgentError::SecurityBoundary {
                tool: "nika:read".to_owned(),
                code: code.to_owned(),
                spend: Box::default(),
            };
            assert_eq!(err.nika_code().num, 468, "{code}");
            assert_eq!(err.spec_code(), code, "the boundary's own code rides");
            assert!(!err.is_transient(), "a boundary refusal is a verdict");
        }
        // The refusal detail reaches the operator message, not the model —
        // and the variant decorates at the return seam like every mid-loop
        // security stop (the NIKA-462 precedent).
        let err = VerbAgentError::SecurityBoundary {
            tool: "nika:read".to_owned(),
            code: "NIKA-SEC-004".to_owned(),
            spend: Box::default(),
        };
        assert!(
            err.spend().is_none(),
            "a zero-signal spend reads as None pre-decoration"
        );
        let mut billed = nika_kernel::ai::provider::TokenUsage::default();
        billed.input_tokens = 15;
        let decorated = err.with_spend(SpendOnFailure::new(
            billed,
            None,
            Some("mock/agent".to_owned()),
        ));
        assert!(
            decorated.spend().is_some(),
            "billed turns before the refusal are real money"
        );
    }
}
