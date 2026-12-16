// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Raw action types — the 4 verbs of the Nika workflow model.
//!
//! Spec `02-verbs.md` · « A verb is a **distinct native execution model**
//! the engine itself implements — call a model, run a process, dispatch a
//! tool, drive an agentic loop. That is the whole operation space. »
//!
//! `fetch` is NOT a verb (D-2026-05-22-N18 · 4 verbs absolute) — it is the
//! `nika:fetch` builtin reached via `invoke:`. Each verb's field set below
//! is CLOSED per the spec field tables — strict mode rejects unknowns.

use crate::source::Spanned;
use crate::types::{CaptureMode, DecodeMode, RunAccess, RunReasoning};

/// The action a task performs — one of the 4 verbs.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub enum RawAction {
    /// `infer:` — single LLM call.
    Infer(Box<RawInferAction>),
    /// `exec:` — shell command with sandboxing.
    Exec(RawExecAction),
    /// `invoke:` — call a builtin tool OR an MCP tool.
    Invoke(RawInvokeAction),
    /// `agent:` — multi-turn agentic loop with tool calls.
    Agent(Box<RawAgentAction>),
}

impl RawAction {
    /// The verb key this action binds (`infer` · `exec` · `invoke` ·
    /// `agent`).
    #[must_use]
    pub fn verb(&self) -> &'static str {
        match self {
            Self::Infer(_) => "infer",
            Self::Exec(_) => "exec",
            Self::Invoke(_) => "invoke",
            Self::Agent(_) => "agent",
        }
    }

    /// The `vision:` entries of an `infer:` or an `agent:` task, in order (spec `02-verbs.md`
    /// §Vision inputs · §Reference images): each file one the engine reads and sends. Empty
    /// for the other verbs, and when the field is absent.
    #[must_use]
    pub fn vision(&self) -> &[Spanned<VisionInput>] {
        match self {
            Self::Infer(a) => &a.vision,
            Self::Agent(a) => &a.vision,
            Self::Exec(_) | Self::Invoke(_) => &[],
        }
    }

    /// The `access:` an `infer:` or an `agent:` task writes of its own, beside its `model:`.
    /// `None` when it writes none, and for a verb that calls no model. What serves the task is
    /// [`crate::selection`]'s answer, never this field alone.
    #[must_use]
    pub fn own_access(&self) -> Option<&Spanned<RunAccess>> {
        match self {
            Self::Infer(a) => a.access.as_ref(),
            Self::Agent(a) => a.access.as_ref(),
            Self::Exec(_) | Self::Invoke(_) => None,
        }
    }

    /// The `reasoning:` an `infer:` or an `agent:` task writes of its own.
    #[must_use]
    pub fn own_reasoning(&self) -> Option<&RunReasoning> {
        match self {
            Self::Infer(a) => a.reasoning.as_ref(),
            Self::Agent(a) => a.reasoning.as_ref(),
            Self::Exec(_) | Self::Invoke(_) => None,
        }
    }
}

/// Extended-thinking config — `infer.thinking:` (spec `02-verbs.md` §infer
/// · `{ enabled, budget_tokens }`).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Thinking {
    /// Whether extended thinking is enabled.
    pub enabled: bool,
    /// Optional thinking-token budget.
    pub budget_tokens: Option<u32>,
}

impl Thinking {
    /// Create a thinking config.
    #[must_use]
    pub fn new(enabled: bool) -> Self {
        Self {
            enabled,
            budget_tokens: None,
        }
    }
}

/// `infer.classify:` — a bounded classification (spec `02-verbs.md` §Classification): the
/// model picks one of the offered options, and the answer says how sure it is.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct Classify {
    /// `options:` — the task's own options, literal or rendered at run.
    pub options: ClassifyOptions,
    /// `none:` — whether the option `none` is offered after the task's own · default `true`.
    pub none: bool,
    /// `min_confidence:` — the least confidence the task accepts, `0 < x <= 1`.
    pub min_confidence: Option<Spanned<f64>>,
}

impl Classify {
    /// A classification over `options`, `none` offered and no floor.
    #[must_use]
    pub fn new(options: ClassifyOptions) -> Self {
        Self {
            options,
            none: true,
            min_confidence: None,
        }
    }

    /// The criteria texts and the options expression: every field of the classification a
    /// `${{ }}` may sit in, each a provider-egress text like the prompt.
    #[must_use]
    pub fn texts(&self) -> Vec<&Spanned<String>> {
        match &self.options {
            ClassifyOptions::Literal(entries) => {
                entries.iter().map(|(_, criterion)| criterion).collect()
            }
            ClassifyOptions::Expression(expression) => vec![expression],
        }
    }

    /// The offered keys when the options are literal (the task's own in code-point order, then
    /// `none` when offered) · `None` when they render at run.
    #[must_use]
    pub fn offered_keys(&self) -> Option<Vec<String>> {
        match &self.options {
            ClassifyOptions::Literal(entries) => Some(nika_types::classify::offered_keys(
                entries.iter().map(|(key, _)| key.value.as_str()),
                self.none,
            )),
            ClassifyOptions::Expression(_) => None,
        }
    }
}

/// The `options:` of a classification.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ClassifyOptions {
    /// A literal mapping, in source order: each option key with its criterion (a criterion may
    /// interpolate `${{ }}`, judged again at run once rendered).
    Literal(Vec<(Spanned<String>, Spanned<String>)>),
    /// One whole `${{ }}` expression that renders to such a mapping at run.
    Expression(Spanned<String>),
}

/// One `infer.vision:` input — `{ source: file|url, path|url }`
/// (spec `02-verbs.md` §infer fields table).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum VisionInput {
    /// `source: file` — a local image path.
    File {
        /// The image path.
        path: Spanned<String>,
    },
    /// `source: url` — a remote image URL.
    Url {
        /// The image URL.
        url: Spanned<String>,
    },
}

/// A field kept in a project file (spec `02-verbs.md` §Project files): the closed
/// `{ file: <path> }` form of `prompt:`, `system:` or `schema:`. The parser keeps the path;
/// [`crate::project_file::compose_project_files`] replaces the field by the file's content and
/// marks the reference composed. A run never starts on a reference no compose step read.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct ProjectFileRef {
    /// The path as the naming workflow writes it.
    pub path: Spanned<String>,
    /// Whether a compose step replaced the field by the file's content.
    pub composed: bool,
}

impl ProjectFileRef {
    /// A reference no compose step has read yet.
    #[must_use]
    pub fn new(path: Spanned<String>) -> Self {
        Self {
            path,
            composed: false,
        }
    }
}

/// `infer:` — a single LLM call (spec `02-verbs.md` §infer).
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct RawInferAction {
    /// `prompt:` — REQUIRED · user prompt (may carry `${{ }}`).
    pub prompt: Spanned<String>,
    /// `system:` — system prompt.
    pub system: Option<Spanned<String>>,
    /// `model:` — `<provider>/<name>` · ONE string · « there is no
    /// separate `provider:` field » (spec `01-envelope.md` §model).
    pub model: Option<Spanned<String>>,
    /// `access:` — the task's own route, in the shape of `run.access` · it replaces the run's
    /// whole (spec `01-envelope.md` §A task's own route).
    pub access: Option<Spanned<RunAccess>>,
    /// `reasoning:` — the native effort asked of the task's route.
    pub reasoning: Option<RunReasoning>,
    /// `temperature:` — sampling temperature (number 0-2).
    pub temperature: Option<Spanned<f64>>,
    /// `max_tokens:` — max output tokens.
    pub max_tokens: Option<Spanned<u32>>,
    /// `schema:` — JSON Schema · structured-output validation.
    pub schema: Option<Spanned<serde_json::Value>>,
    /// `thinking:` — extended thinking config.
    pub thinking: Option<Spanned<Thinking>>,
    /// `vision:` — image inputs.
    pub vision: Vec<Spanned<VisionInput>>,
    /// `classify:` — a bounded classification · exclusive with `schema:`.
    pub classify: Option<Spanned<Classify>>,
    /// `prompt: { file }` — `prompt` holds the file's text once composed.
    pub prompt_file: Option<ProjectFileRef>,
    /// `system: { file }` — `system` holds the file's text once composed.
    pub system_file: Option<ProjectFileRef>,
    /// `schema: { file }` — `schema` holds the file's JSON Schema once composed.
    pub schema_file: Option<ProjectFileRef>,
}

impl RawInferAction {
    /// Create a new infer action with the given prompt.
    #[must_use]
    pub fn new(prompt: Spanned<String>) -> Self {
        Self {
            prompt,
            system: None,
            model: None,
            access: None,
            reasoning: None,
            temperature: None,
            max_tokens: None,
            schema: None,
            thinking: None,
            vision: Vec::new(),
            classify: None,
            prompt_file: None,
            system_file: None,
            schema_file: None,
        }
    }
}

/// The `command:` of an `exec:` task — a shell string OR an argv array
/// (spec `02-verbs.md` §exec).
///
/// - **`Shell`** (`shell: "a | b"`) runs through `/bin/sh -c` — pipes and
///   redirects work, the shell blocklist applies.
/// - **`Argv`** (`command: ["prog", "arg"]`) runs through `execve` with NO
///   shell — the structural fix for command injection: an interpolated
///   value is ONE argv element no matter what it contains, no shell to
///   parse it. The one-obvious-way for any command carrying untrusted
///   values.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub enum RawCommand {
    /// `/bin/sh -c <string>` — the shell-feature path.
    Shell(Spanned<String>),
    /// `execve(argv)` — no shell. Non-empty by construction (the parser
    /// rejects an empty array).
    Argv(Vec<Spanned<String>>),
}

impl RawCommand {
    /// The leading program of the argv form — unambiguous, no shell-split
    /// heuristic. `None` for the shell form (its program is the caller's
    /// leading-token problem).
    #[must_use]
    pub fn argv_program(&self) -> Option<&str> {
        match self {
            Self::Argv(parts) => parts.first().map(|p| p.value.as_str()),
            Self::Shell(_) => None,
        }
    }

    /// The shell-string form, when this IS a shell command (`None` for
    /// argv) — for lints/checks that only apply to `/bin/sh -c`.
    #[must_use]
    pub fn shell_str(&self) -> Option<&str> {
        match self {
            Self::Shell(s) => Some(s.value.as_str()),
            Self::Argv(_) => None,
        }
    }

    /// Every literal text fragment of the command (the whole string for
    /// `Shell` · each element for `Argv`) — for the secret-leak / `${{ }}`
    /// scan, which must see interpolations in any argv element.
    #[must_use]
    pub fn text_fragments(&self) -> Vec<&str> {
        match self {
            Self::Shell(s) => vec![s.value.as_str()],
            Self::Argv(parts) => parts.iter().map(|p| p.value.as_str()).collect(),
        }
    }
}

/// `exec:` — shell command execution (spec `02-verbs.md` §exec).
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct RawExecAction {
    /// `command:` — REQUIRED · a shell string OR an argv array.
    pub command: RawCommand,
    /// `cwd:` — working directory.
    pub cwd: Option<Spanned<String>>,
    /// `env:` — OS environment of **this subprocess** (≠ the envelope
    /// `env:` · spec `02-verbs.md` · « They are NOT auto-connected »).
    pub env: Vec<(Spanned<String>, Spanned<String>)>,
    /// `stdin:` — stdin data (may carry `${{ }}`).
    pub stdin: Option<Spanned<String>>,
    /// `capture:` — stdout (default) · stderr · combined · structured.
    pub capture: Option<Spanned<CaptureMode>>,
    /// `decode:` — how the captured bytes become a value (spec 09
    /// §decode · text default · illegal with `capture: structured`).
    pub decode: Option<Spanned<DecodeMode>>,
    /// `ok_exit:` — the exit codes that settle as success, in every capture
    /// mode (spec 02 §exec · #2307): 1 to 16 distinct codes in `0..=255`.
    /// `None` keeps the default: `[0]`, or every exit under `structured`.
    pub ok_exit: Option<Spanned<Vec<u8>>>,
}

impl RawExecAction {
    /// Create a new exec action with a shell-string command.
    #[must_use]
    pub fn new(command: Spanned<String>) -> Self {
        Self::with_command(RawCommand::Shell(command))
    }

    /// Create a new exec action with an explicit [`RawCommand`].
    #[must_use]
    pub fn with_command(command: RawCommand) -> Self {
        Self {
            command,
            cwd: None,
            env: Vec::new(),
            stdin: None,
            capture: None,
            decode: None,
            ok_exit: None,
        }
    }
}

/// The `invoke:` target — a tagged union, exactly one of `tool:` |
/// `workflow:` (spec `14-composition.md` §the form). « No fifth verb, no
/// magic `nika:workflow` builtin, no path-shaped `target:` string — the
/// field IS the semantics. » Zero-or-two targets is a parse error (the
/// same shape as two verbs on one task).
#[derive(Debug, Clone)]
pub enum RawInvokeTarget {
    /// `tool:` — `nika:<path>` OR `mcp:<server>/<tool>`.
    ///
    /// Tool reference grammar · `<namespace>:<path>` — « the **colon**
    /// marks the namespace boundary (exactly once), the **slash**
    /// separates the path within it. »
    Tool(Spanned<String>),
    /// `workflow:` — a STATIC child-workflow target: a filesystem path OR
    /// a pinned `registry:owner/name@version`. A `${{ }}`-templated
    /// target is refused at check (`NIKA-COMP-001` — a call graph you
    /// cannot draw before the run is a call graph you cannot bound).
    Workflow(Spanned<String>),
}

/// `invoke:` — builtin / MCP tool call OR child-workflow call
/// (spec `02-verbs.md` §invoke · spec `14-composition.md`).
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct RawInvokeAction {
    /// The call target — exactly one of `tool:` | `workflow:`.
    pub target: RawInvokeTarget,
    /// `args:` — call arguments (tool-specific schema for `tool:`;
    /// the child's typed `vars:` inputs for `workflow:`).
    pub args: Option<Spanned<serde_json::Value>>,
}

impl RawInvokeAction {
    /// Create an invoke action for the given tool reference.
    #[must_use]
    pub fn new(tool: Spanned<String>) -> Self {
        Self {
            target: RawInvokeTarget::Tool(tool),
            args: None,
        }
    }

    /// Create an invoke action for the given child-workflow target.
    #[must_use]
    pub fn workflow_call(target: Spanned<String>) -> Self {
        Self {
            target: RawInvokeTarget::Workflow(target),
            args: None,
        }
    }

    /// The `tool:` reference, when this invoke targets a tool.
    #[must_use]
    pub fn tool(&self) -> Option<&Spanned<String>> {
        match &self.target {
            RawInvokeTarget::Tool(t) => Some(t),
            RawInvokeTarget::Workflow(_) => None,
        }
    }

    /// The `workflow:` target, when this invoke calls a child workflow.
    #[must_use]
    pub fn workflow(&self) -> Option<&Spanned<String>> {
        match &self.target {
            RawInvokeTarget::Tool(_) => None,
            RawInvokeTarget::Workflow(w) => Some(w),
        }
    }
}

/// `agent:` — multi-turn agentic loop (spec `02-verbs.md` §agent).
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct RawAgentAction {
    /// `prompt:` — REQUIRED · initial user message.
    pub prompt: Spanned<String>,
    /// `system:` — system prompt.
    pub system: Option<Spanned<String>>,
    /// `model:` — `<provider>/<name>` override.
    pub model: Option<Spanned<String>>,
    /// `access:` — the task's own route, in the shape of `run.access` · it replaces the run's
    /// whole (spec `01-envelope.md` §A task's own route).
    pub access: Option<Spanned<RunAccess>>,
    /// `reasoning:` — the native effort asked of the task's route.
    pub reasoning: Option<RunReasoning>,
    /// `tools:` — whitelist · gitignore-style globs · **default-deny**
    /// (« if absent the agent gets NO tools · least-privilege »).
    pub tools: Vec<Spanned<String>>,
    /// `skills:` — Agent Skill (SKILL.md) paths, agentskills.io shape ·
    /// EXPLICIT file paths only (no globs · no `${{ }}` · the permits
    /// explicitness law) · loaded at COMPOSE time, never by the runtime
    /// (spec `02-verbs.md` §agent skills).
    pub skills: Vec<Spanned<String>>,
    /// `max_turns:` — loop limit · default 10 (spec field table).
    pub max_turns: Option<Spanned<u32>>,
    /// `max_tokens_total:` — cumulative token budget.
    pub max_tokens_total: Option<Spanned<u64>>,
    /// `temperature:` — sampling temperature (number 0-2).
    pub temperature: Option<Spanned<f64>>,
    /// `schema:` — JSON Schema · validates the **final message**.
    pub schema: Option<Spanned<serde_json::Value>>,
    /// `prompt: { file }` — `prompt` holds the file's text once composed.
    pub prompt_file: Option<ProjectFileRef>,
    /// `system: { file }` — `system` holds the file's text once composed.
    pub system_file: Option<ProjectFileRef>,
    /// `schema: { file }` — `schema` holds the file's JSON Schema once composed.
    pub schema_file: Option<ProjectFileRef>,
    /// `images:` — the images an agent application delivers on the task's own session,
    /// made a value of the task (spec `02-verbs.md` §Harness images). `None`: the task's
    /// `.output` keeps its plain shape and received images stay trace evidence only.
    pub images: Option<Spanned<RawAgentImages>>,
    /// `vision:` — the reference images an agent application receives with the first prompt
    /// of its session, in the closed `infer.vision` shape of 1 to 8 entries (spec
    /// `02-verbs.md` §Reference images). Empty when the field is absent.
    pub vision: Vec<Spanned<VisionInput>>,
}

/// `agent.images:` — `{ save?: <path>, draw?: { model, max? } }` (spec `02-verbs.md` §Harness
/// images): `.output` becomes `{ message, images }`, and `save:` names where the engine writes
/// the bytes it received on the task's own session (never a path the application reports).
#[derive(Debug, Clone, Default)]
#[non_exhaustive]
pub struct RawAgentImages {
    /// `save:` — the project path of the first image (image n ≥ 2 takes `-n` before the
    /// extension) · `${{ }}` allowed · judged against `permits.fs.write` before any write.
    pub save: Option<Spanned<String>>,
    /// `draw:` — the image tool the engine serves the seat's session ([`RawAgentDraw`]).
    /// `None`: the session gets no image tool from the engine.
    pub draw: Option<Spanned<RawAgentDraw>>,
}

impl RawAgentImages {
    /// Images as a value only, nothing saved.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Images saved at `save` (and its `-n` siblings).
    #[must_use]
    pub fn saved_at(save: Spanned<String>) -> Self {
        Self {
            save: Some(save),
            draw: None,
        }
    }

    /// The same images, with the engine's image tool `draw` served to the session.
    #[must_use]
    pub fn with_draw(mut self, draw: Spanned<RawAgentDraw>) -> Self {
        self.draw = Some(draw);
        self
    }
}

/// The most images one `draw:` may ask for on one attempt: the files one `save:` names.
pub const DRAW_MAX_IMAGES: u8 = 4;

/// `agent.images.draw:` — `{ model: "<provider>/<model>", max?: 1..=4 }` (spec `02-verbs.md`
/// §Harness images): the engine serves the seat's session one image tool, which runs
/// `nika:image_generate` on `model` once per call, at most `max` calls per attempt. The parser
/// admits a literal model whose provider `nika:image_generate` takes, and a `max` from 1 to
/// [`DRAW_MAX_IMAGES`]; it carries the `tools` effect of `nika:image_generate`.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct RawAgentDraw {
    /// `model:` — REQUIRED · `<provider>/<model>`, a literal (never `${{ }}`): `check` prices
    /// the draw from it before the run.
    pub model: Spanned<String>,
    /// `max:` — the most images the agent may draw on one attempt · 1 when absent.
    pub max: Option<Spanned<u8>>,
}

impl RawAgentDraw {
    /// The builtin every call of the tool runs, and whose `tools` effect a draw carries.
    pub const TOOL: &'static str = "nika:image_generate";

    /// A draw on `model`, one image per attempt.
    #[must_use]
    pub fn new(model: Spanned<String>) -> Self {
        Self { model, max: None }
    }

    /// The same draw, bounded at `max` images per attempt.
    #[must_use]
    pub fn with_max(mut self, max: Spanned<u8>) -> Self {
        self.max = Some(max);
        self
    }

    /// The most images the agent may draw on one attempt: the declared `max:`, else 1.
    #[must_use]
    pub fn max_images(&self) -> u8 {
        self.max.as_ref().map_or(1, |max| max.value)
    }

    /// The model split as `nika:image_generate` reads it: `(provider, model)`, the model with
    /// no provider prefix (`openai/gpt-image-2` → `("openai", "gpt-image-2")`). `None` for a
    /// model without a `/`, which the parser never admits.
    #[must_use]
    pub fn provider_model(&self) -> Option<(&str, &str)> {
        self.model.value.split_once('/')
    }
}

impl RawAgentAction {
    /// Create a new agent action with the given prompt.
    #[must_use]
    pub fn new(prompt: Spanned<String>) -> Self {
        Self {
            prompt,
            system: None,
            model: None,
            access: None,
            reasoning: None,
            tools: Vec::new(),
            skills: Vec::new(),
            max_turns: None,
            max_tokens_total: None,
            temperature: None,
            schema: None,
            prompt_file: None,
            system_file: None,
            schema_file: None,
            images: None,
            vision: Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::Span;

    fn span_str(s: &str) -> Spanned<String> {
        Spanned::new(s.into(), Span::default())
    }

    #[test]
    fn infer_action_new() {
        let a = RawInferAction::new(span_str("Summarize this"));
        assert_eq!(a.prompt.value, "Summarize this");
        assert!(a.system.is_none());
        assert!(a.schema.is_none());
        assert!(a.vision.is_empty());
    }

    #[test]
    fn exec_action_new() {
        let a = RawExecAction::new(span_str("ls -la"));
        assert_eq!(a.command.shell_str(), Some("ls -la"));
        assert!(a.env.is_empty());
        assert!(a.capture.is_none());
        assert!(a.decode.is_none());
    }

    #[test]
    fn invoke_action_new() {
        let a = RawInvokeAction::new(span_str("nika:fetch"));
        assert_eq!(a.tool().expect("tool target").value, "nika:fetch");
        assert!(a.workflow().is_none(), "a tool invoke has no workflow");
        assert!(a.args.is_none());
        let w = RawInvokeAction::workflow_call(span_str("./child.nika"));
        assert_eq!(w.workflow().expect("workflow target").value, "./child.nika");
        assert!(w.tool().is_none(), "a workflow call has no tool");
    }

    #[test]
    fn agent_action_new() {
        let a = RawAgentAction::new(span_str("Research quantum computing"));
        assert_eq!(a.prompt.value, "Research quantum computing");
        assert!(a.tools.is_empty(), "tools default-deny · empty whitelist");
        assert!(a.skills.is_empty(), "skills default to none — opt-in");
        assert!(a.max_turns.is_none());
    }

    #[test]
    fn verb_names() {
        assert_eq!(
            RawAction::Infer(Box::new(RawInferAction::new(span_str("x")))).verb(),
            "infer"
        );
        assert_eq!(
            RawAction::Exec(RawExecAction::new(span_str("x"))).verb(),
            "exec"
        );
        assert_eq!(
            RawAction::Invoke(RawInvokeAction::new(span_str("nika:read"))).verb(),
            "invoke"
        );
        assert_eq!(
            RawAction::Agent(Box::new(RawAgentAction::new(span_str("x")))).verb(),
            "agent"
        );
    }

    #[test]
    fn thinking_new() {
        let t = Thinking::new(true);
        assert!(t.enabled);
        assert!(t.budget_tokens.is_none());
    }
}
