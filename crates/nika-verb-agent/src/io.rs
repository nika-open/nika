// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The verb's input/output DTOs — descended from `lib.rs` at the
//! 1500-line file cap (the `task/failed.rs` precedent · the B4 harness
//! seat was the straw). Every public path is preserved by the `lib.rs`
//! re-export; nothing here changed shape in the move.

use std::sync::Arc;

use nika_kernel::ai::provider::TokenUsage;
use nika_kernel::runtime::agent::AgentStopReason;
use nika_types::blame::BlamePolarity;

/// The `agent` task input — spec fields, already CEL-resolved.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct AgentInput {
    /// The initial user message (required · spec §agent).
    pub prompt: String,
    /// Optional system prompt.
    pub system: Option<String>,
    /// Optional model override of the verb's default.
    pub model: Option<String>,
    /// Tool whitelist · gitignore-style globs · DEFAULT-DENY (empty =
    /// pure conversation, no tools).
    pub tools: Vec<String>,
    /// Turn budget (default [`crate::DEFAULT_MAX_TURNS`]).
    pub max_turns: Option<u32>,
    /// Cumulative token budget across all turns.
    pub max_tokens_total: Option<u64>,
    /// The task-level `timeout:` budget (spec 03) — plumbed to the
    /// provider transport deadline so the HTTP effect's fixed default
    /// cannot undercut a longer task budget (F1 · a local model
    /// routinely needs minutes). `None` → the adapter's per-provider
    /// default governs. Rides EVERY turn of the loop (issue 1516).
    pub timeout: Option<std::time::Duration>,
    /// Sampling temperature (0-2 · validated here).
    pub temperature: Option<f32>,
    /// JSON Schema validating the FINAL output (spec `schema:`).
    pub schema: Option<serde_json::Value>,
    /// The workflow's declared `permits:` boundary (P3 B5) — the
    /// harness permission bridge judges every ask against it. `None`
    /// on the native path (the dispatch layer gates effects there) or
    /// under an undeclared block (zero authority · F-O8).
    pub permits: Option<nika_schema::types::Permits>,
    /// The answer a person gave to the ask the resumed run paused on (P3
    /// B5), held to that ask ([`GateAnswer`]). `None` on a fresh run, and
    /// where the resumed trace holds no paused ask of THIS task: an
    /// out-of-grants ask then pauses for the operator.
    pub gate_answer: Option<GateAnswer>,
    /// One Door · wave 1: the frozen plan routed THIS task to a
    /// provider path — run the native loop even when a seat is attached
    /// for another lane (the plan routes, never the seat's presence).
    pub native_only: bool,
    /// The seat the frozen plan routes THIS task to, by its id: the one
    /// attached under that name, or the task fails before any session.
    /// `None` outside a plan's routing.
    pub seat: Option<String>,
    /// The authored access selection that serves this task (its own
    /// `access:`/`reasoning:`, else the run's): its native effort is applied exactly (every
    /// native-loop turn, or the harness session's own option) or refused
    /// before the first model call, and the output carries the receipt.
    pub requirement: Option<nika_types::access::AccessRequirement>,
    /// The caller's genuine operator Stop; never inferred from model or tool text.
    pub cancel: Option<nika_kernel::CancelCtx>,
    /// Typed MCP witnesses kept outside a dropped agent/task attempt.
    pub stopped: Option<nika_verb_invoke::StoppedCallSlot>,
    /// The stop the runtime asks of a seat's turn when the task's `timeout:` expires, instead
    /// of dropping its session: the seat path carries it on its session request, and once it is
    /// asked the turn is called off and the task fails with the text it received. `None`: a
    /// seat's session ends by completing or by being dropped. The native loop never reads it.
    pub seat_stop: Option<nika_kernel::ai::harness::HarnessStop>,
    /// The run's USD left under its cost cap when this task dispatched (a
    /// snapshot of the run's ledger) · `None` = the run has no cap. The loop
    /// charges against it what it spends before the task returns (its model
    /// turns at their known estimate, its returned tool calls, the floors of
    /// its paid media calls in flight): a paid media tool call the catalog
    /// cannot price, or whose per-call floor exceeds what is left, is refused
    /// before its request and fed back (C-D3).
    pub cost_remaining_usd: Option<f64>,
    /// `images:` (spec 02 §Harness images): the images the harness delivers on this task's
    /// own session become `.output.images`, written at `save` when one is given. `None`
    /// keeps the plain output; the native loop refuses it (its images are tool outputs).
    pub images: Option<AgentImages>,
    /// The run's resolved secrets: every builtin call of the tool loop carries them, so a
    /// `nika:fetch` or `nika:notify` the model asks for keeps them to the origin its request
    /// names. Empty by default.
    pub secrets: nika_kernel::http::RequestSecrets,
    /// `vision:` (spec 02 §Reference images): the images the runtime read for this task,
    /// in list order, each judged within its limits and typed from its bytes. A seat sends
    /// them with the session's first prompt; the native loop refuses them. Empty by default.
    pub vision: Vec<AgentVisionImage>,
}

/// One reference image an agent on a seat receives (spec 02 §Reference images): the image
/// content block its session's first prompt carries, and the `vision_image` record
/// (`nika/agent-vision-image@1`, compact JSON, never the bytes) its `agent_vision_sent` frame
/// writes once the seat has advertised image prompts.
#[derive(Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct AgentVisionImage {
    /// The bytes read, unchanged (standard base64), under the type read from them.
    pub image: nika_kernel::ai::harness::HarnessPromptImage,
    /// The `vision_image` record of the image's `agent_vision_sent` frame.
    pub record: String,
}

impl AgentVisionImage {
    /// An image and the record of the frame that says it was sent.
    #[must_use]
    pub fn new(image: nika_kernel::ai::harness::HarnessPromptImage, record: String) -> Self {
        Self { image, record }
    }
}

impl std::fmt::Debug for AgentVisionImage {
    /// The bytes are counted, never printed.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AgentVisionImage")
            .field("mime_type", &self.image.mime_type)
            .field(
                "data",
                &format_args!("<{} base64 chars>", self.image.data.len()),
            )
            .field("record", &self.record)
            .finish()
    }
}

/// The task's `images:` request, its `save:` path already rendered (spec 02 §Harness images).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct AgentImages {
    /// The project path of the first image; image n ≥ 2 takes `-n` before its extension.
    /// Written by the engine under `permits.fs.write`; `None` keeps the images a value only.
    pub save: Option<String>,
    /// The image tool the engine serves the seat (`draw:`), when the task declares one.
    pub draw: Option<AgentDraw>,
}

impl AgentImages {
    /// Images as a value; `save` names where the engine writes them.
    #[must_use]
    pub fn new(save: Option<String>) -> Self {
        Self { save, draw: None }
    }

    /// The same, with the image tool the engine serves the seat.
    #[must_use]
    pub fn with_draw(mut self, draw: AgentDraw) -> Self {
        self.draw = Some(draw);
        self
    }
}

/// The ticket of the one ask an answer was given to. The runtime holds it: the ask's identity,
/// the run it was asked in, its expiry and its single use are the ticket's to judge.
pub trait AskTicket: Send + Sync {
    /// Spend the ticket on the ask `question` puts to a person, as this session words it.
    ///
    /// # Errors
    /// Why the ticket does not hold for this ask, as a clause: nothing is spent then, and the
    /// answer grants nothing.
    fn spend(&self, question: &str) -> Result<(), String>;
}

/// The answer a person gave to one ask of a harness session, and the ticket of that ask: the
/// answer is read only for an ask its ticket is spent on.
#[derive(Clone)]
#[non_exhaustive]
pub struct GateAnswer {
    /// What the person answered: `true` grants the ask once, `false` denies it.
    pub value: serde_json::Value,
    ticket: Arc<dyn AskTicket>,
}

impl GateAnswer {
    /// Construct (INV-019).
    #[must_use]
    pub fn new(value: serde_json::Value, ticket: Arc<dyn AskTicket>) -> Self {
        Self { value, ticket }
    }

    /// The verdict this answer gives the ask `question`, its ticket spent. `Err` = none, and
    /// why: the answer is not a yes or a no, or its ticket is another ask's.
    pub(crate) fn verdict_on(&self, question: &str) -> Result<bool, String> {
        let Some(verdict) = self.value.as_bool() else {
            return Err("the answer given is not `true` or `false`".to_owned());
        };
        self.ticket.spend(question).map(|()| verdict)
    }
}

/// The ticket the verb's own tests hold an answer to: one question, or whatever is asked.
#[cfg(test)]
struct AskedOnly(Option<String>);

#[cfg(test)]
impl AskTicket for AskedOnly {
    fn spend(&self, question: &str) -> Result<(), String> {
        match &self.0 {
            Some(asked) if asked != question => Err("the answer was given to another ask".into()),
            _ => Ok(()),
        }
    }
}

#[cfg(test)]
impl GateAnswer {
    /// `verdict` given to the ask `question` alone.
    pub(crate) fn given_to(question: &str, verdict: bool) -> Self {
        Self::new(
            verdict.into(),
            Arc::new(AskedOnly(Some(question.to_owned()))),
        )
    }

    /// `verdict` a ticket holds for whatever is asked first.
    pub(crate) fn to_any_ask(verdict: bool) -> Self {
        Self::new(verdict.into(), Arc::new(AskedOnly(None)))
    }
}

impl std::fmt::Debug for GateAnswer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GateAnswer")
            .field("value", &self.value)
            .finish_non_exhaustive()
    }
}

/// `images.draw:` (spec 02 §Harness images): the model of `nika:image_generate` the engine
/// draws with when the seat's agent calls the engine's own tool, and the most images it may
/// draw on one attempt.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct AgentDraw {
    /// The declared `<provider>/<model>`, a literal whose provider `nika:image_generate` takes
    /// (the parser refused any other).
    pub model: String,
    /// The most images drawn on one attempt, 1 to 4.
    pub max: u8,
}

impl AgentDraw {
    /// Construct (INV-019).
    #[must_use]
    pub fn new(model: impl Into<String>, max: u8) -> Self {
        Self {
            model: model.into(),
            max,
        }
    }

    /// The model's provider and name, split at its first `/`.
    #[must_use]
    pub fn provider_model(&self) -> Option<(&str, &str)> {
        self.model.split_once('/')
    }
}

impl AgentInput {
    /// A tool-less conversation with every optional field unset.
    #[must_use]
    pub fn new(prompt: impl Into<String>) -> Self {
        Self {
            prompt: prompt.into(),
            system: None,
            model: None,
            tools: Vec::new(),
            max_turns: None,
            max_tokens_total: None,
            timeout: None,
            temperature: None,
            schema: None,
            permits: None,
            gate_answer: None,
            native_only: false,
            seat: None,
            requirement: None,
            cancel: None,
            stopped: None,
            seat_stop: None,
            cost_remaining_usd: None,
            images: None,
            secrets: nika_kernel::http::RequestSecrets::default(),
            vision: Vec::new(),
        }
    }

    /// Carry the workflow's authored access selection.
    #[must_use]
    pub fn with_requirement(
        mut self,
        requirement: Option<&nika_types::access::AccessRequirement>,
    ) -> Self {
        self.requirement = requirement.cloned();
        self
    }
}

/// The resolved turn budget with its F-P22 (NEP-0017) blame polarity —
/// computed ONCE at arm time as a match on `input.max_turns`: a
/// `max_turns:` the task wrote is imputed « by the caller » (F-A5); the
/// [`crate::DEFAULT_MAX_TURNS`] the engine applies on an absent key is imputed
/// « by the contract » that DECLARES it (spec 02-verbs.md §agent ·
/// `max_turns` default 10) — the failure's Display names that faulty
/// contract, so the journal's `task_failed` detail attests it.
#[derive(Clone, Copy)]
pub(crate) struct TurnBudget {
    /// The turn budget the loop enforces.
    pub(crate) max_turns: u32,
    /// Who an exhausted budget is imputed to.
    pub(crate) blame: BlamePolarity,
    /// The faulty contract the blame names.
    pub(crate) blame_source: &'static str,
}

impl TurnBudget {
    /// Refuse continuation before another model request or tool dispatch.
    pub(crate) fn check(self, turns: u32, last_text: &str) -> Result<(), crate::VerbAgentError> {
        if turns >= self.max_turns {
            return Err(crate::VerbAgentError::MaxTurns {
                turns,
                partial_output: last_text.to_owned(),
                blame: self.blame,
                blame_source: self.blame_source,
                spend: Box::default(),
            });
        }
        Ok(())
    }
}

/// The verb's result value — text, or the validated JSON value when the
/// task carried a `schema:` (or `nika:done` carried a `result:`).
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum AgentValue {
    /// Free-form final assistant text.
    Text(String),
    /// Schema-validated structured output.
    Structured(serde_json::Value),
}

/// The `agent` verb output.
#[derive(Debug)]
#[non_exhaustive]
pub struct AgentOutput {
    /// Every actual inference dispatch; never price aggregate usage by one route.
    pub inference_calls: Vec<nika_types::cost::InferenceCall>,
    /// The shaped output value (`.output` in spec terms).
    pub output: AgentValue,
    /// Why the loop ended (success reasons only — failures are errors).
    pub stop_reason: AgentStopReason,
    /// How many model turns ran.
    pub turns: u32,
    /// Cumulative tokens across all turns as the budget counts them
    /// (#1518): fresh prompt + output per call, cache reads weighing zero
    /// — `usage` carries the billed split.
    pub total_tokens: u64,
    /// Real spend from the loop's TOOLS: a billed media builtin's own
    /// figure (read by [`nika_verb_invoke::reported_spend`]) plus the priced
    /// part a failed call had already billed. Any other tool's `cost_usd`
    /// is data, never spend. `None` when no tool spent — never a fake zero.
    /// The LLM turns' own cost is folded by dispatch from
    /// [`Self::inference_calls`].
    pub tools_cost_usd: Option<f64>,
    /// Why each tool call that billed without reporting spend is outside
    /// [`Self::tools_cost_usd`] (C-D3 · a paid media call the catalog cannot
    /// price), one entry per call · empty when every paid call reported.
    pub tools_unpriced: Vec<nika_types::cost::UnpricedReason>,
    /// The absorbed usage split across every provider round-trip of the
    /// loop (turns + schema re-asks) — the input/output/cache meters the
    /// cost layer prices with the same resolver `infer` uses. Zero-valued
    /// on harness-built outputs that never touched a provider.
    pub usage: TokenUsage,
    /// The model the loop requested (`provider/name`), not a billing route. `None` on harness-built outputs.
    pub model_resolved: Option<String>,
    /// The model a delegated harness REPORTED: its session model (configured, selected or
    /// accepted), or the model its adapter reported having answered with
    /// (`adapter_usage_update`) — see `model_reported_source`. The adapter's word, never
    /// the served model and never a pricing key.
    pub model_reported: Option<String>,
    /// How `model_reported` was learned; `None` when the harness did not say.
    pub model_reported_source: Option<nika_kernel::ai::harness::ModelProvenance>,
    /// How the authored selection travelled (`access_selection`) — set
    /// only when the input carried a requirement.
    pub selection: Option<nika_types::access::SelectionEvidence>,
    /// What a delegated seat said about its turn beyond the value; `None` on outputs that no
    /// seat built.
    pub seat: Option<SeatReport>,
    /// The `mcp:` tools the whitelist admits that no model was offered, by reference: their
    /// names are outside the MCP tool-name set, so no workflow can name them (spec 02 §MCP
    /// approval and pins). Empty when none was left out.
    pub tools_not_offered: Vec<String>,
}

/// What a delegated seat said about its turn beyond the value: how the turn ended, the
/// adapter's own reports, and the text the value was judged on. Every fact is the adapter's
/// word; an absent one is unknown, never zero, and nothing here is billed spend.
#[derive(Debug, Clone, Default, PartialEq)]
#[non_exhaustive]
pub struct SeatReport {
    /// The wire word the last turn ended with (`end_turn`, `cancelled`), when the seat said.
    pub stop_reason: Option<String>,
    /// The report the token counts came from (`adapter_prompt_result`); `None` when the seat
    /// reported none, so the task's tokens are unknown.
    pub usage_source: Option<&'static str>,
    /// `unjudged` when the task declares `max_tokens_total` and the seat reported no counts:
    /// the ceiling could not be judged, which is not a ceiling that held.
    pub token_ceiling: Option<&'static str>,
    /// The session's context occupancy at the end of the turn (`usage_update`).
    pub context: Option<nika_kernel::ai::harness::HarnessContext>,
    /// The adapter's own estimate of the session's cumulative cost (`usage_update`): never
    /// billed spend, never read by a cost ceiling.
    pub cost_estimate: Option<nika_kernel::ai::harness::HarnessCostEstimate>,
    /// The turn's last message when the turn held several (narration, a tool call, then the
    /// answer): the value of a task without `schema:`, and what a `schema:` judges.
    pub last_message: Option<String>,
    /// The turn's whole text, each message on a line of its own, when the value is its last
    /// message (validated under a `schema:`), kept for the record.
    pub transcript: Option<String>,
    /// How many notices the harness sent apart from its answer during the session's turns
    /// (`AgentEvent::HarnessNotice`): none of them is part of the value.
    pub notices: u32,
    /// The adapter the session ran on, as it named itself on `initialize`; `None` when no
    /// answer to it was read.
    pub adapter: Option<nika_types::access::AdapterIdentity>,
}

impl SeatReport {
    /// The record spelling of a ceiling the seat's missing counts left unjudged.
    pub const CEILING_UNJUDGED: &'static str = "unjudged";

    /// Construct an empty report (INV-019).
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }
}

impl AgentOutput {
    /// Construct an output (INV-019 · per-crate `new()` on every
    /// `#[non_exhaustive]` struct so L3/test harnesses can build one).
    #[must_use]
    pub fn new(
        output: AgentValue,
        stop_reason: AgentStopReason,
        turns: u32,
        total_tokens: u64,
    ) -> Self {
        Self {
            inference_calls: Vec::new(),
            output,
            stop_reason,
            turns,
            total_tokens,
            tools_cost_usd: None,
            tools_unpriced: Vec::new(),
            usage: TokenUsage::default(),
            model_resolved: None,
            model_reported: None,
            model_reported_source: None,
            selection: None,
            seat: None,
            tools_not_offered: Vec::new(),
        }
    }

    /// Attach the `mcp:` tools the whitelist admitted that no model was offered.
    #[must_use]
    pub fn with_tools_not_offered(mut self, tools: Vec<String>) -> Self {
        self.tools_not_offered = tools;
        self
    }

    /// Attach per-dispatch observations without changing aggregate token meters.
    #[must_use]
    pub fn with_inference_calls(mut self, calls: Vec<nika_types::cost::InferenceCall>) -> Self {
        self.inference_calls = calls;
        self
    }

    /// Attach the selection receipt (`None` when nothing was declared).
    #[must_use]
    pub fn with_selection(
        mut self,
        selection: Option<nika_types::access::SelectionEvidence>,
    ) -> Self {
        self.selection = selection;
        self
    }

    /// Attach the loop's accumulated tool spend (builder — `new()` stays
    /// stable for existing callers).
    #[must_use]
    pub fn with_tools_cost_usd(mut self, cost: Option<f64>) -> Self {
        self.tools_cost_usd = cost;
        self
    }

    /// Attach why each billed tool call is outside the tool spend (builder).
    #[must_use]
    pub fn with_tools_unpriced(mut self, unpriced: Vec<nika_types::cost::UnpricedReason>) -> Self {
        self.tools_unpriced = unpriced;
        self
    }

    /// Attach the loop's absorbed usage split + resolved model (builder —
    /// decorated once at the loop's single return site).
    #[must_use]
    pub fn with_spend_identity(mut self, usage: TokenUsage, model_resolved: String) -> Self {
        self.usage = usage;
        self.model_resolved = Some(model_resolved);
        self
    }
}
