// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! NIKA-XXX code registry — dual wire format + typed struct.
//!
//! Each error code is a [`NikaCode`] with a numeric id, [`Category`],
//! [`Severity`], and a kebab-case slug for documentation URLs.
//!
//! Wire format: `"NIKA-001"` (Display impl, stable across versions).

use std::fmt;

/// Structured error code combining numeric id, category, severity, and slug.
///
/// # Display
///
/// Formats as `"NIKA-{num:03}"` for wire stability:
/// ```
/// use nika_error::codes::NIKA_001;
/// assert_eq!(format!("{NIKA_001}"), "NIKA-001");
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct NikaCode {
    /// Numeric identifier (1..=9999). Unique across the entire registry.
    pub num: u16,
    /// Functional category for grouping and routing.
    pub category: Category,
    /// Severity level.
    pub severity: Severity,
    /// Kebab-case slug for documentation URLs (e.g. `"validation-failed"`).
    pub slug: &'static str,
}

impl fmt::Display for NikaCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "NIKA-{:03}", self.num)
    }
}

#[cfg(feature = "serde")]
impl serde::Serialize for NikaCode {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

#[cfg(feature = "serde")]
impl<'de> serde::Deserialize<'de> for NikaCode {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let s = <&str>::deserialize(deserializer)?;
        lookup(s).ok_or_else(|| serde::de::Error::custom(format!("unknown code: {s}")))
    }
}

/// Functional category for error grouping and routing.
///
/// Numeric ranges are a convention (not enforced at type level). The
/// authoritative allocation lives in `nika-kernel::errors` (the hub):
/// Core 001-049, Shell 050-099, `FileIo` 100-139, Http 140-189,
/// Auth 190-229, Mcp 230-279, Schema 280-329, Provider 330-379,
/// Shield 380-429 (reserved · crate not yet admitted), Verb 430-479,
/// Runtime 480-529, Memory 600-649, `WasmPlugin` 700-749,
/// Sandbox 750-799, Observability 800-819, Screen 1000-1099,
/// Ocr 1100-1199, A11y 1200-1299 (M2 computer-use L1 ranges per ADR-081),
/// Access 1800-1849 (execution access · D-2026-08-04-N1).
/// `Binding` is a reserved category variant with no allocated range yet
/// (its original 330-379 slot was reassigned to Provider on 2026-05-11).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "kebab-case"))]
#[non_exhaustive]
pub enum Category {
    Core,
    Shell,
    FileIo,
    Http,
    Auth,
    Mcp,
    Schema,
    Binding,
    Provider,
    Verb,
    Runtime,
    /// Memory subsystem (600-649).
    Memory,
    /// WASM plugin host execution (700-749).
    WasmPlugin,
    /// Capability-based sandbox (750-799).
    Sandbox,
    /// Observability/telemetry sinks (800-819).
    Observability,
    /// Screen capture (1000-1099 · M2.1 nika-screen · ADR-081).
    Screen,
    /// OCR text extraction (1100-1199 · M2.2 nika-ocr · ADR-081).
    Ocr,
    /// Accessibility-tree query (1200-1299 · M2.3 nika-a11y · ADR-081).
    A11y,
    /// Synthetic input dispatch (1300-1399 · M2.4 nika-input · ADR-081).
    Input,
    /// Browser automation (1400-1499 · nika-browser · ADR-081).
    Browser,
    /// Vision inference (NIKA-1500..1599 · `VisionModel` · `nika-vision-local` M2.6).
    Vision,
    /// Audio inference (NIKA-1600..1699 · stt/tts/vad · `ai::audio` seam R6).
    Audio,
    /// Execution access resolution (NIKA-1800..1849 · D-2026-08-04-N1 ·
    /// the admission-time resolver, the `--access` pin, the P3+ harness
    /// probes — `model:` picks the intelligence, access picks the path).
    Access,
}

impl Category {
    /// The canonical kebab-case label (matches the `serde(rename_all =
    /// "kebab-case")` wire form). The match is EXHAUSTIVE on purpose:
    /// `#[non_exhaustive]` only binds downstream crates, so adding a
    /// variant here is a COMPILE error until this mapping learns it — the
    /// label can never silently drift to a fallback (the bug a consumer's
    /// hand-rolled copy invites).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Core => "core",
            Self::Shell => "shell",
            Self::FileIo => "file-io",
            Self::Http => "http",
            Self::Auth => "auth",
            Self::Mcp => "mcp",
            Self::Schema => "schema",
            Self::Binding => "binding",
            Self::Provider => "provider",
            Self::Verb => "verb",
            Self::Runtime => "runtime",
            Self::Memory => "memory",
            Self::WasmPlugin => "wasm-plugin",
            Self::Sandbox => "sandbox",
            Self::Observability => "observability",
            Self::Screen => "screen",
            Self::Ocr => "ocr",
            Self::A11y => "a11y",
            Self::Input => "input",
            Self::Browser => "browser",
            Self::Vision => "vision",
            Self::Audio => "audio",
            Self::Access => "access",
        }
    }
}

/// Severity level for an error code.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "kebab-case"))]
#[non_exhaustive]
pub enum Severity {
    Error,
    Warning,
}

impl Severity {
    /// The canonical kebab-case label (exhaustive · compile-forced · same
    /// rationale as [`Category::as_str`]).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Error => "error",
            Self::Warning => "warning",
        }
    }
}

mod registry;
pub use registry::*;

/// Returns an actionable help message for a given code.
///
/// Every registered code has a help string. This is used by miette's
/// Help text for the Verb range (430-479 · infer 430-439 · exec 440-449 ·
/// invoke 450-459 · agent 460-469 and 470-479). Split out of `code_help` to keep it under the 100-line
/// function cap as the verb crates land.
fn verb_help(num: u16) -> &'static str {
    match num {
        430 => {
            "The provider call failed during `infer`. Check the provider error chained below (credentials, rate limits, connectivity)."
        }
        431 => {
            "The model output never satisfied the task `schema:` within the retry budget. Simplify the schema, raise max_tokens, or pick a schema-capable model."
        }
        432 => {
            "An `infer` parameter is invalid or cannot ride its route. Prompt must be non-empty; temperature must be within 0-2. On a subscription seat, the run refuses what the seat cannot carry before anything is sent: `vision:` on a direct one-shot (no `run.access.protocol: acp`), and over ACP `temperature`, `max_tokens`, an enabled `thinking` budget or a `vision:` URL. The message names the field and a route that carries it: drop it, declare the route it names, or run the task on an API route."
        }
        433 => {
            "The `model:` string did not resolve. Use `provider/model` with a provider from the canonical catalog and ensure its API key is configured."
        }
        434 => {
            "The provider returned no token usage for a priced model, so the ledger cannot bill the call honestly — it refuses rather than record $0 for real spend (fail-closed). Use a backend that reports usage, or drop the priced model's budget reliance explicitly."
        }
        435 => {
            "The provider spent tokens yet the visible answer is empty — a thinking model ate the whole budget on its reasoning trace. Raise `max_tokens` (the reasoning share lives inside it), set an explicit `thinking.budget_tokens`, or pick a no-think variant."
        }
        436 => {
            "The provider stopped at the output cap (`max_tokens`): the answer is cut, so it is not the task output. Raise `max_tokens` (a model that reasons by default spends part of the cap on reasoning), or recover the partial answer from error.details.partial_output through `on_error:`."
        }
        440 => {
            "The command exited non-zero. Inspect stderr, or use capture: structured to branch on the exit code instead of failing."
        }
        441 => {
            "Shell execution failed before or during the run. Check the command exists, is not blocklisted, and completes within the timeout."
        }
        442 => "An `exec` parameter is invalid. Command must be a non-empty string.",
        450 => {
            "The `invoke` tool id did not resolve. Use `nika:<tool>` or `mcp:<server>/<tool>`; check the builtin name or MCP server registry."
        }
        451 => {
            "The tool ran but reported an error. Inspect the tool's output content for the failure detail."
        }
        452 => {
            "Tool dispatch failed. Under `nika test` this is BY DESIGN: the mock plane simulates the model, not effects, so the effect tools (`nika:write` · `edit` · `fetch` · `notify` · `image_generate` · `tts_generate` · `chart` · `image_fx` · `image_compose`) and anything outside the `nika:` namespace refuse — reach for `nika run` when you want the effect, or let the task rehearse through `on_error: recover` (every shipped skeleton carries that armor). Elsewhere: a timeout, an execution error, or an unavailable tool system — check the MCP server or builtin availability."
        }
        460 => {
            "The agent hit max_turns without completing. Raise max_turns, tighten the prompt toward the nika:done sentinel, or reduce tool round-trips."
        }
        461 => {
            "The agent exhausted max_tokens_total. Raise the budget or reduce turn/context size; the last assistant message rides error.details.partial_output."
        }
        462 => {
            "The model requested a tool outside the agent whitelist. Security boundaries are not model-negotiable: add the tool to `tools:` if intended."
        }
        463 => {
            "A provider call failed mid-loop. Check the chained provider error (credentials, rate limits, connectivity)."
        }
        464 => {
            "The agent's final answer never satisfied the task `schema:` — the engine constrains the final turn to the schema and re-asks on a miss, so this means the model could not produce a conforming object within the retry budget. Simplify the schema, or check it is satisfiable for this task."
        }
        465 => {
            "An `agent` parameter is invalid. Prompt must be non-empty; temperature must be within 0-2."
        }
        466 => {
            "The tool-definition source failed (builtin catalog or MCP tools/list). Check the MCP server availability for mcp:* whitelist entries."
        }
        469 => {
            "The provider returned no token usage for a priced model, so the budget cannot meter the call — the loop refuses rather than continue invisibly (fail-closed). Point at a backend that reports usage (every first-party wire does), or accept the spend unbudgeted explicitly."
        }
        470 => {
            "The agent's final message stopped at the output cap (`max_tokens`): it is cut, not a completion. Raise the turn's `max_tokens`, or recover the partial message from error.details.partial_output through `on_error:`."
        }
        471 => {
            "The task declares `images: { save: }` and its agent session delivered no image bytes (none generated, or only a path the application reported, which is never opened), more than the four images a save writes, or, on a seat whose images are read from its session folder, a session id that names no folder. Ask for an image in the prompt, ask for at most four, or drop `save:` and read `.output.images` when none is expected."
        }
        472 => {
            "The task declares `images: { save: }` and an image's bytes are not the type the save path's extension names (a JPEG under `.png`): nothing is written, and the bytes are never converted. Name the path with the extension of the type the route draws (`.jpg` for a JPEG), or ask for that type in the prompt."
        }
        473 => {
            "Under a cost cap the agent asked for a call the cap cannot bound, and nothing was sent: an `mcp:` call whose given price is not usable (a negative figure, for example), or a call of the image tool the engine serves the seat (`images.draw`) that reads unpriced or whose quote does not fit what the cap leaves. For `mcp:`, drop that tool from the agent's `tools:`; a call the engine holds no price for is sent, and counted outside the total. For `images.draw`, lower its `max:`, declare a model the engine prices or a `local` one, or raise the cap. Or run with no cap, or recover the partial output from error.details.partial_output through `on_error:`."
        }
        _ => "Verb execution failed. Check the task definition against the spec for this verb.",
    }
}

/// `help()` diagnostic and by the display layer for user-facing output.
#[must_use]
pub fn code_help(code: NikaCode) -> &'static str {
    match code.num {
        1..=18 => core_code_help(code.num),
        50..=99 => {
            "Shell/process execution failed. Check command path, permissions, and timeout settings."
        }
        100..=139 => {
            "File I/O or blob operation failed. Check file paths, permissions, and storage availability."
        }
        140..=189 => {
            "HTTP request failed. Check endpoint URL, network connectivity, and SSRF allowlist."
        }
        234 => {
            "The tool-definition source could not enumerate (builtin catalog unloadable or MCP tools/list unreachable). Check the backing source."
        }
        230..=279 => {
            "MCP tool call failed. Check tool name, parameters, and MCP server availability."
        }
        280..=329 => {
            "Schema/workflow validation failed. Check the `.nika` envelope, task ids, verbs, and field values against the spec."
        }
        330..=379 => {
            "AI provider error. Check the model name, API credentials, rate limits, and provider connectivity."
        }
        380..=429 => {
            "Shield security policy blocked the operation. Check trust levels, capability grants, and injection/canary guards."
        }
        430..=479 => verb_help(code.num),
        601 => {
            "Memory store unavailable. Verify the configured backend (Oxigraph / RocksDB / runtime) is initialised and reachable."
        }
        602 => {
            "Memory fact not found. The id does not exist in the store; verify the id is correct and not yet evicted."
        }
        603 => {
            "Embedding provider failed. Transient — retry-eligible. Check provider connectivity and credentials."
        }
        604 => {
            "Memory storage layer error. Transient — IO / cache / RocksDB-level failure. Retry-eligible after a brief backoff."
        }
        605 => {
            "Signed-memory store error (F-P8 · nika-store). The `.nika/memory/<store>/` envelope could not be written, read, or parsed — check the store dir permissions and that no non-entry files ride the layout. A rejected ENTRY is not this error: recall names it in the verdict (unsigned · bad signature · key mismatch)."
        }
        600 | 606..=649 => {
            "Memory subsystem reported an error. Check store availability, embedding provider, and tenant quotas."
        }
        1000..=1099 => {
            "Screen capture failed. Check display connectivity, capture consent (ConsentState · guard 7), and the OS screen-recording permission."
        }
        1100..=1199 => {
            "OCR failed. Check the model files (with_models path), frame format, and region bounds."
        }
        1200..=1299 => {
            "Accessibility-tree query failed. Check the OS accessibility permission and that a focused application exists."
        }
        1300..=1399 => {
            "Synthetic input failed. Check input/accessibility consent (ConsentProof TTL) and the OS input-monitoring permission."
        }
        1400..=1499 => {
            "Browser automation failed. Check the browser session, the target URL/selector, and the automation backend."
        }
        1500..=1599 => {
            "Vision inference failed. Check the model is available, the frame is valid RGBA8, and a vision backend is installed."
        }
        1600..=1699 => {
            "Audio inference failed. Check the model/voice is available, the clip format (PCM s16le), and an audio backend is installed."
        }
        1700..=1799 => run_code_help(code.num),
        1800..=1849 => access_code_help(code.num),
        700..=749 => {
            "WASM plugin host reported an error. Check plugin manifest and capability grants."
        }
        750..=799 => "Sandbox denied or failed. Verify capability allowlist and platform support.",
        800..=819 => "Observability sink rejected the event. Check exporter configuration.",
        999 => "Internal error. Please report at github.com/nika-open/nika/issues",
        _ => "Unknown error code. Check documentation for details.",
    }
}

fn core_code_help(num: u16) -> &'static str {
    match num {
        1 => "Check your workflow YAML syntax and field values.",
        2 => "Referenced item not found in catalogs or task outputs.",
        3 => "Feature not supported in current configuration.",
        10 => "Catalog TOML is malformed. Check syntax near the reported line and column.",
        11 => {
            "Catalog schema version does not match the expected version. Update the `schema` field."
        }
        12 => {
            "Two capability rules conflict for the same scope. Check rule ordering in model-capabilities.toml."
        }
        13 => {
            "A pricing axis value is out of valid range. Ensure rates are non-negative and finite."
        }
        14 => "max_output_tokens exceeds context_window_tokens. Fix the model capability rule.",
        15 => "Unrecognised json_mode value. Valid values: none, object, schema.",
        16 => {
            "The schedule declaration is invalid. Repair the named schedule field and apply it again."
        }
        17 => {
            "The schedule planner refused to guess. Remove unsupported hash jitter or repair the canonical cadence."
        }
        18 => {
            "Durable schedule state could not be read or changed safely. Check storage integrity, permissions, and configured bounds."
        }
        _ => "Unknown error code. Check documentation for details.",
    }
}

/// The access-family helps (1800-1849 · D-2026-08-04-N1) — split out
/// of [`code_help`] to keep both under the 100-line cap (the
/// [`run_code_help`] precedent).
fn access_code_help(num: u16) -> &'static str {
    match num {
        1800 => {
            "No access path survives admission for this model — every candidate was rejected with a witness. Read the rejected rows (`nika explain <workflow>`), then configure the key it names, start the local server, or widen policy.allow.providers."
        }
        1801 => {
            "The `--access` pin names a path this task cannot use here. A pin is a pin: the engine refuses rather than substitute another path or model. Drop the pin, or pick one of the paths `nika doctor` lists for this provider."
        }
        1802 => {
            "The `--access` token is neither an access class (local · api · harness · oauth · mock) nor a known agentic CLI (antigravity · claude-code · codex · copilot · gemini-cli · grok-build · kimi-code · opencode · qwen-code). `nika doctor` lists every path."
        }
        1803 => {
            "That agentic CLI is not installed (or this nika was built without adapters), or the app reported that its sign-in expired or was revoked, or refused the account for a reason a new sign-in does not heal (a plan that does not include the app, or a client the service no longer serves). Gemini CLI is no longer served to a personal Google account (Google, 2026-06-18): it runs on a company licence (Gemini Code Assist Standard or Enterprise) or an API key in its own home, and a personal account works on Antigravity instead (`--access antigravity`). Install Antigravity, Claude Code, Codex, GitHub Copilot CLI, Gemini CLI, Grok Build, Kimi Code, OpenCode or Qwen Code, or sign in again in the app itself (nika never holds its credential), or check in the app that the account's plan includes it, or choose an API key or a local engine instead (`nika doctor --verbose` lists them). A probe of the CLI that started but did not answer in time (a loaded machine) is not this code: it is NIKA-1804, transient, and a task's `retry:` covers it; `NIKA_HARNESS_PROBE_SECS` raises the 30 s probe deadline. A run refused before its first task carries this code, and so does a task that calls a child workflow refused that way. A task that meets it at run fails `NIKA-INFER-001`, the code `retry.on_codes` and `on_error.on_codes` can name: there this number is a diagnostic, and under a declared `run.access` the task's record keeps it at `error.details.access.diagnostic`, beside the class `unavailable`."
        }
        1804 => {
            "The harness session died mid-run (process exit or wire breakdown), a probe of the CLI started but did not answer in time (a loaded machine: its `--version`, its profile listings or its `initialize`), or the harness reported a failed turn it offers to retry (a 429 rate limit or retry limit, a lost connection, an overloaded service, a provider error it cannot name). Transient: a task's `retry:` replays it, and if it repeats read the adapter's own message and logs; on a machine that stays loaded, `NIKA_HARNESS_PROBE_SECS` raises the 30 s probe deadline. A rejected model arrives as such a provider error, and a retry cannot heal it: choose a model the harness serves. This number is a diagnostic, never a task's code: the task fails `NIKA-INFER-001`, the code `retry.on_codes` and `on_error.on_codes` can name, and under a declared `run.access` its record keeps this number at `error.details.access.diagnostic`, beside the class (`session`, or `turn_failed` for a turn the harness reported as failed)."
        }
        1805 => {
            "The harness refused the request in its own words, or reported a failed turn it offers no retry for (a limit it reached, which it does not tell apart: a quota or a budget, a full context, a turn limit; a bad request; a policy denial), or ended a turn as finished without running it (Antigravity, whose turn without counts did not run: its notice is quoted, never taken as the answer), or its auth is absent on ITS side. Read its message: wait for the quota, start a new session, fix the request, or sign in to the harness itself — nika never holds its credential. This number is a diagnostic, never a task's code: the task fails `NIKA-INFER-001`, the code `retry.on_codes` and `on_error.on_codes` can name, and under a declared `run.access` its record keeps this number at `error.details.access.diagnostic`, beside the class (`refused`, `selection`, or `turn_failed` for a turn the harness reported as failed or ended without running, whose `category` and `retry_offered` sit beside it)."
        }
        1806 => {
            "The harness asked for an action the workflow's `permits:` grants do not cover, so the run PAUSED for a human answer (a gate question is never auto-answered). Resume with `nika run --resume <trace> --answer <task>=true` to grant it once, `=false` to deny — or widen the permits block."
        }
        1807 => {
            "The resume's access moved: the trace rode one path for a model and this machine now resolves another. Resume with `--access <recorded>` to keep the recorded path (the refusal names it), or `--access <new>` to name the change explicitly — a silent switch never happens."
        }
        _ => {
            "Execution access resolution failed. `model:` picks the intelligence; access picks the path — read the plan's witnesses via `nika explain`, then fix the path the witness names."
        }
    }
}

/// The RUN-namespace helps (`NIKA-RUN-*` · 1700-1799) — split out of
/// [`code_help`] to keep both under the 100-line cap.
fn run_code_help(num: u16) -> &'static str {
    match num {
        1700 => "Run `nika check` first — the runtime refuses a workflow whose audit is dirty.",
        1701 => {
            "The wave schedule references a task index outside the workflow. Re-run `nika check`; if it persists, report the checker/runtime mismatch."
        }
        1702 => {
            "A `${{ }}` reference did not resolve. Check the task id / var name spelling — only `tasks.<id>.output` and `vars.<key>` resolve in v0."
        }
        1703 => {
            "This `when:` form is not in the v0 subset. Supported: `${{ <ref> == '<lit>' }}`, `!=`, or a bare `${{ <ref> }}` truthy gate."
        }
        1704 => {
            "The run crossed its `--max-cost-usd` budget: in-flight work completed and was counted, unstarted tasks were cancelled. Raise the budget, trim the workflow, or check the envelope with `nika check` (the budget bounds METERED spend — local/mock work never trips it)."
        }
        1705 => {
            "The exec `decode:` pipeline failed: the captured bytes did not decode (strict-UTF-8 text · unparseable JSON/JSONL). Match the decode to what the command emits — an author who wants raw octets says `decode: bytes`."
        }
        1706 => {
            "The decoded value does not fit the task's `returns:` type (NIKA-TYPE-101). Align the contract with what the command really emits, or fix the command — the type is the truth the run enforces."
        }
        1707 => {
            "The CheckReport does not match the workflow bytes — the run-start boundary re-derivation (permits-fit · trifecta) found something a clean report was credited with not having. Re-run `nika check` on THIS file; a clean report over different bytes is not clean."
        }
        1708 => {
            "A `required: true` input has neither a declared `default:` nor a `--var` override — the run refuses at admission, before any task spends. Supply each named input with `nika run <file> --var <name>=<value>` (or declare a `default:`)."
        }
        1709 => {
            "The workflow's unavoidable cost floor already exceeds the budget it was launched under (cheapest static path · gates closed · first-try) — raise the budget, trim the workflow, or read the envelope with `nika check`. Under composition the budget is inherited (`min(parent remaining, child declared)` · spec 14 law 6): the parent's remaining at call time was already too small for the child's floor."
        }
        1710 => {
            "The sandbox policy requires OS confinement this host cannot provide: a `permits:`-declaring workflow with `exec:` children refuses to run unjailed, and an MCP server is not started (`nika mcp approve`, or the `nika run` call that reaches it). Install the backend (Debian/Ubuntu: `apt install bubblewrap`), or waive explicitly with `NIKA_SANDBOX=off` — the waiver is attested on the journal's opening frame."
        }
        1711 => {
            "`NIKA_SANDBOX` held an unknown word — expected exactly `auto`, `require`, or `off`. A typo'd security knob refuses to start rather than loudly default (fail-closed)."
        }
        1712 => {
            "A value the rehearsal run built crossed its room's bound: a rehearsal vouches for nothing a run builds past what its room holds. The task that built it failed where it was built, and the room reports a data bound; the same workflow run outside a room has no such bound. Shrink the value this task builds, or run the workflow outside a rehearsal room, where no bound applies."
        }
        1713 => {
            "A run fails when its project file (`nika.yaml`) or an MCP state file (`.nika/mcp_servers.json`, `.nika/mcp_pins.json`) changed while it ran, or can no longer be read. The error names each file and how it changed. A run whose terminal frame settled NIKA-1713 does not resume. A project file such a run left with content stays held: no run starts while it holds that content, and other content lifts the hold once it is a plain file of its own. Review the change, then run again."
        }
        _ => "Runtime error. Re-run `nika check`, then `nika explain` the exact code.",
    }
}

/// Look up a [`NikaCode`] by its wire string (e.g. `"NIKA-001"`).
///
/// Returns `None` if the string doesn't match any registered code.
#[must_use]
pub fn lookup(wire: &str) -> Option<NikaCode> {
    let num_str = wire.strip_prefix("NIKA-")?;
    let num: u16 = num_str.parse().ok()?;
    ALL.iter().copied().find(|c| c.num == num)
}

/// The namespace teaching for runtime codes with no per-code registry row —
/// per-builtin `NIKA-BUILTIN-<NAME>-<NNN>` and per-provider
/// `NIKA-PROVIDER-<NNN>` (001-099 allocated per owner · spec 05-errors.md).
/// Both are valid in `on_codes:`, so EVERY explain surface (CLI · MCP)
/// teaches what the namespace IS instead of 404-ing — one voice, one text.
/// `docs` is the caller's rendering of the error-docs reference (a themed
/// OSC-8 link on a TTY · plain text over MCP).
#[must_use]
/// The resident's wire codes (`nika serve` · the JSON `error.code` an HTTP
/// caller reads), taught with the same voice as the engine's (#1441 ·
/// ADR-131): `nika explain snapshot_tampered` answers, and so does the
/// MCP `nika_explain` tool.
pub fn resident_help(code: &str) -> Option<String> {
    let (meaning, fix) = match code {
        "snapshot_tampered" => (
            "the digest the request carries does not match its bytes — a caller-supplied integrity digest that failed, not an accusation (and never a signature)",
            "send the body `nika check <file> --json --sdk-snapshot` prints (the engine is the one producer), or omit the digests and the resident computes them",
        ),
        "malformed_snapshot" => (
            "the request body is not an execution snapshot (UTF-8 JSON · format_version 1 · root · units[])",
            "post `{\"workflow\": \"<name>\"}` for a workflow the resident serves, or the snapshot `nika check <file> --json --sdk-snapshot` prints",
        ),
        "malformed_snapshot_digest" => (
            "a caller-supplied digest is not canonical lowercase SHA-256 (64 hex characters)",
            "omit the digests (the resident computes them) or send the engine's own",
        ),
        "malformed_snapshot_hex" => (
            "a unit's `bytes_hex` is not even-length lowercase hexadecimal",
            "send the body `nika check <file> --json --sdk-snapshot` prints",
        ),
        "unsupported_snapshot_version" => (
            "the snapshot's `format_version` is not the one this resident speaks",
            "produce the snapshot with the same engine version the resident runs (`nika --version` · GET /health · engine_version)",
        ),
        "snapshot_unit_count_limit"
        | "snapshot_unit_size_limit"
        | "snapshot_total_size_limit"
        | "snapshot_path_limit" => (
            "the world exceeds a resource ceiling the resident enforces before admission (unit count · unit bytes · decoded total · logical path length)",
            "split the world (fewer or smaller units) or raise the resident's snapshot limits",
        ),
        "admission_refused" => (
            "the resident could not capture or readmit the world (a check finding, a missing unit, a skill or child that no longer validates)",
            "run `nika check <file>` where the world lives and read the finding; the resident admits only a clean check",
        ),
        "not_found" => (
            "no route, job or served workflow by that name",
            "GET /v1/workflows lists the names this resident admits (project-root-relative · `.nika`)",
        ),
        "invalid_job_owner" => (
            "the job's `owner` is null, empty, longer than 128 bytes, or holds a character outside `[A-Za-z0-9._:@-]`",
            "send an identifier your application already has (`user_123` · `org:42`), or omit the member",
        ),
        "invalid_job_labels" => (
            "the job's `labels` are not an object of at most 16 string pairs: a key of 1 to 64 bytes of `[A-Za-z0-9._/-]`, a value of at most 256 bytes without control characters",
            "shorten or rename the label named in the message, or omit the member; nothing is truncated for you",
        ),
        "invalid_job_query" => (
            "a `GET /v1/jobs` query member is unknown, repeated, or outside its bounds; a filter is never ignored, so a typo cannot answer every job",
            "use `owner` · `status` · `workflow` · `origin` · `label=key:value` · `created_after` · `created_before` (RFC 3339) · `limit` (1 to 200) · `cursor`",
        ),
        "invalid_job_cursor" => (
            "the `cursor` is not one this list returned",
            "pass `next_cursor` from the previous page unchanged, or drop it to start from the newest job",
        ),
        "invalid_schedule_trigger" => (
            "a trigger carried a body member; it runs what the schedule declares and overrides nothing",
            "send no body (or `{}`); to run the workflow under other inputs, POST /v1/jobs",
        ),
        "schedule_declared_by_project" => (
            "the schedule is a beat of the project's `nika.yaml`, which the HTTP door neither removes nor triggers",
            "edit `nika.yaml` to change or remove it, and run it once by hand with `nika arm fire <label>`",
        ),
        "owner_queue_full" => (
            "the job's owner already has as many jobs waiting as the resident lets one owner have (`--max-queued-per-owner`); nothing was written and other owners are still admitted",
            "send the same request again after the `Retry-After` seconds, once one of the owner's jobs has started; `GET /v1/occupancy` shows what each owner holds",
        ),
        _ => return None,
    };
    Some(format!(
        "{code} · resident · a `nika serve` HTTP refusal\n\n  {meaning}.\n  fix: {fix}.\n"
    ))
}

/// The codes `nika run` puts in `error.code` when it refuses before any task
/// starts (#2287): the input admission, the signature gate, `--answer` and
/// `--resume`. Each row is the code, what it means and the fix.
const RUN_REFUSALS: &[(&str, &str, &str)] = &[
    (
        "unknown_input",
        "an input this workflow does not declare was given (`--var` or `--inputs-json`)",
        "the workflow's `inputs:` block names the inputs it takes; rename the key, or declare the input there",
    ),
    (
        "input_type_mismatch",
        "a value does not fit its input's declared type; the message names the input and the misfit",
        "pass a value of the declared type (a JSON value through `--inputs-json` keeps numbers and booleans typed)",
    ),
    (
        "invalid_input_type",
        "an input's declared type does not resolve",
        "fix the `type:` of that input; `nika check <file>` names it",
    ),
    (
        "malformed",
        "a `--var` is not a `name=value` pair",
        "write `--var name=value`",
    ),
    (
        "env_unset",
        "a `--var name=@env:VAR` reads a variable that is unset or empty",
        "export the variable, or pass the value itself",
    ),
    (
        "env_undeclared_in_ci",
        "under CI, `@env:VAR` names a variable absent from `permits.env:`",
        "add the variable to `permits.env:`, or pass the value itself",
    ),
    (
        "env_name_missing",
        "`@env:` names no variable",
        "write `--var name=@env:VAR`",
    ),
    (
        "invalid_inputs_channel",
        "`--inputs-json` was given something other than `-`",
        "pipe one JSON object to stdin and pass `--inputs-json -`",
    ),
    (
        "input_channel_conflict",
        "`--inputs-json` was given beside `--var`, or with the workflow itself read from stdin",
        "give every input through one channel",
    ),
    (
        "input_read_failed",
        "the JSON inputs could not be read from stdin",
        "check the pipe that feeds `--inputs-json -`",
    ),
    (
        "inputs_too_large",
        "the JSON inputs exceed 1 MiB",
        "pass large data as a file path the workflow reads",
    ),
    (
        "invalid_inputs_utf8",
        "the JSON inputs are not UTF-8",
        "send UTF-8 JSON",
    ),
    (
        "invalid_inputs_json",
        "the JSON inputs do not parse, or repeat a key",
        "send one valid JSON object with each key once",
    ),
    (
        "invalid_inputs_root",
        "the JSON inputs are not an object",
        "send an object: `{\"name\": value}`",
    ),
    (
        "workflow_unreadable",
        "the workflow file could not be read (absent, a folder, no permission)",
        "check the path; `nika list` names the workflows of this project",
    ),
    (
        "signature_missing",
        "`--require-signature` found no signature beside the file",
        "sign it with `nika sign <file>`, on the machine that holds the key",
    ),
    (
        "signature_key_unknown",
        "`--require-signature` found no key enrolled on this machine",
        "enroll the signer's public key, which `nika key trust` prints on the machine that signed; or run `nika key init` and sign here",
    ),
    (
        "signature_invalid",
        "the signature does not verify these bytes: the file changed after it was signed, or another key signed it",
        "review the change, then sign the file again with `nika sign <file>`",
    ),
    (
        "answer_refused",
        "an `--answer` could not be bound: not `task=value`, or it names no gate of this workflow",
        "write `--answer <task>=<value>` for a `nika:prompt` task of the workflow",
    ),
    (
        "answer_settled_gate",
        "an `--answer` names a gate the journal already settled",
        "a recorded decision is not re-asked: run the workflow afresh to decide again",
    ),
    (
        "approval_store_unavailable",
        "the durable store of approval claims could not be opened (no HOME, no project folder, or the store refused)",
        "run from the project folder with HOME set; the message names what failed",
    ),
    (
        "resume_unreadable",
        "the `--resume` journal could not be read",
        "check the path; `nika trace ls` lists the journals of this project",
    ),
    (
        "resume_in_flight",
        "the run that writes this journal is still alive",
        "wait for it to end, or cancel it, then resume",
    ),
    (
        "resume_chain_broken",
        "the journal's tamper-evidence chain does not hold: a line was changed or is not an event, so its recorded successes cannot be trusted",
        "`nika trace verify <journal>` names the line; run the workflow afresh, or resume under `--resume-unverified`, which the run's boot manifest records",
    ),
    (
        "resume_not_a_journal",
        "the `--resume` file holds no event a resume can fold (empty, or its first line is not an event)",
        "pass a journal from `.nika/traces/`",
    ),
    (
        "resume_unchained",
        "the journal has no tamper-evidence chain where one is required",
        "run the workflow afresh, or resume a chained journal",
    ),
    (
        "resume_foreign_project",
        "another project wrote this journal; a trace is not a bearer artifact",
        "resume it from the project that wrote it, or run the workflow afresh here",
    ),
    (
        "resume_foreign_workflow",
        "another workflow wrote this journal",
        "resume it with the workflow that wrote it",
    ),
    (
        "resume_engine_changed",
        "an engine version this one does not continue wrote this journal",
        "resume it with that version, or declare the compatibility the message names, or run afresh",
    ),
    (
        "resume_model_changed",
        "the model seat changed in a way a resume does not ride",
        "resume with the recorded seat, or run afresh",
    ),
    (
        "resume_refused_run",
        "the recorded run was refused because a guarded file changed",
        "review the change, then start a new run",
    ),
    (
        "resume_world_changed",
        "a changed world stopped the recorded run; its gates passed on a record that no longer vouches for it",
        "start a new run",
    ),
    (
        "resume_from_unknown",
        "`--from` names no task of this workflow",
        "pass a task id the workflow declares",
    ),
    (
        "resume_record_unreadable",
        "the journal's recorded facts or inputs do not read",
        "run the workflow afresh; `nika trace verify <journal>` says what the journal holds",
    ),
    (
        "resume_access_moved",
        "the recorded access lanes moved and no `--access` pin declared it",
        "pin the access the message names, or run afresh",
    ),
    (
        "resume_input_missing",
        "the recorded run was given an input this resume does not give again",
        "pass the same `--var` or `--inputs-json` the first run had",
    ),
    (
        "resume_refused",
        "a resume judgment this engine has no narrower code for refused the journal",
        "read the message, or run the workflow afresh",
    ),
];

/// The page `nika explain` gives a code `nika run` refuses with (#2287): the
/// same voice as the engine's codes, for the codes `nika run --output json`
/// puts in `error.code` before any task starts.
#[must_use]
pub fn run_refusal_help(code: &str) -> Option<String> {
    let (_, meaning, fix) = RUN_REFUSALS.iter().find(|(known, _, _)| *known == code)?;
    Some(format!(
        "{code} · run · a `nika run` refusal before any task starts\n\n  {meaning}.\n  fix: {fix}.\n"
    ))
}

#[must_use]
pub fn namespace_help(code: &str, docs: &str) -> Option<String> {
    if let Some((name, num)) = builtin_code_name(code) {
        // The codes an author actually MEETS on a first run deserve the
        // full lesson: the run card says `fix: nika explain <code>` — an
        // explain that answered "see spec stdlib" taught nothing at the
        // exact moment it was obeyed (first-run gate · 2026-07-31).
        if let Some(contract) = builtin_contract_help(&name, &num) {
            return Some(format!(
                "{code} · builtin · the `nika:{name}` contract\n\n{contract}\n  \
                 Valid in `retry.on_codes:` and `on_error.on_codes:` — \
                 see spec stdlib (builtins) · {docs}.\n"
            ));
        }
        return Some(format!(
            "{code} · builtin · runtime error from the `nika:{name}` builtin\n\n  \
             A per-builtin runtime diagnostic (each builtin owns \
             NIKA-BUILTIN-<NAME>-001..099). Valid in `retry.on_codes:` and \
             `on_error.on_codes:`. `nika explain` holds no lesson for this \
             code, so it cannot say what the number means: the runtime \
             message names the cause, and spec stdlib (builtins) lists the \
             codes each builtin documents · {docs}.\n"
        ));
    }
    if code == "NIKA-PROVIDER" {
        return spec_contract_help(code).map(|lesson| {
            format!("{code} · provider · the `model:` form\n\n{lesson}  see {docs}.\n")
        });
    }
    is_provider_code(code).then(|| {
        format!(
            "{code} · provider · a provider-adapter runtime error\n\n  \
             A per-provider diagnostic (each provider adapter owns \
             NIKA-PROVIDER-001..099). The specific cause is provider-defined \
             (transport · quota · auth · response shape from that provider). \
             Valid in `retry.on_codes:` and `on_error.on_codes:` — see \
             spec/05-errors.md §NIKA-PROVIDER · {docs}.\n"
        )
    })
}

/// Recognize `NIKA-BUILTIN-<NAME>-<NNN>` and return the builtin's lowercase
/// name + the number (`NIKA-BUILTIN-FETCH-001` → (`fetch`, `001`)).
fn builtin_code_name(code: &str) -> Option<(String, String)> {
    let rest = code.strip_prefix("NIKA-BUILTIN-")?;
    let (name, num) = rest.rsplit_once('-')?;
    (num.len() == 3 && num.bytes().all(|b| b.is_ascii_digit()) && !name.is_empty())
        .then(|| (name.to_ascii_lowercase(), num.to_owned()))
}

/// `NIKA-BUILTIN-FETCH-002`: a fetch that names a project connection and cannot be bound
/// (ADR-157), at check or, where connections are not bound yet, before the request.
const FETCH_002: &str = "  A `nika:fetch` that names a project connection (`connection:` with `path:`) \
             cannot be bound. At check: `connection` with `url` (they are exclusive), \
             `connection` without `path` or `path` without `connection`, a `path` that does \
             not start with a literal `/`, `traverse` with `connection` (a connection does not \
             crawl), and a connection the governing `nika.yaml` does not declare, or no \
             project file reachable from the workflow file's own directory up.\n\n  \
             This engine does not bind project connections yet in an `agent:` task's tool \
             loop, nor on a surface that reads no project file (a workflow read from stdin, \
             an editor's live check): a connection fetch there is refused with this code \
             before any request. Call the connection from an `invoke:` task of the workflow \
             the project governs, and pass the agent what it needs. A child workflow binds no \
             connection at all, only the root workflow does: its connection fetch is \
             NIKA-AUTH-012.\n";

/// The per-code contract lessons (kept beside the namespace voice so
/// CLI and MCP explain teach identically). Only the codes whose cause
/// and exits are STABLE spec surface earn an entry — everything else
/// keeps the namespace teaching.
fn builtin_contract_help(name: &str, num: &str) -> Option<&'static str> {
    match (name, num) {
        ("jq", "001") => Some(
            "  `nika:jq` takes `input:` as a JSON value, never a file path to read. \
             Strings are valid input and stay strings. If an object or array was \
             intended, pass the parsed value. \
             To use JSON file contents as an object or array, use `nika:read` first, then `nika:jq` \
             with `expression: fromjson` before indexing the object or array. \
             An `exec:` task's stdout is text as well: when the program prints JSON, declare \
             `decode: json` on that `exec:` (`exec: { command: [...], decode: json }` · `jsonl` \
             for one value per line) and its output is the parsed value.\n\n  \
             This code also covers argument, expression and output errors: \
             read the runtime message for the specific cause. The expression \
             must emit exactly one JSON value; wrap a stream in `[ ... ]`.\n",
        ),
        ("fetch", "002") => Some(FETCH_002),
        ("validate", "001") => Some(
            "  `nika:validate` received invalid arguments or an invalid JSON Schema. \
             With `format: json` (the default), `data:` is a JSON value, never \
             a file path to read. Strings are valid data and stay strings. \
             To use JSON file contents as an object or array, use `nika:read` first, then `nika:jq` \
             with `expression: fromjson` and pass the parsed value as `data:`.\n\n  \
             Data that does not match the schema returns `{valid: false, errors}`; \
             it does not fail with this code. `format: yaml` explicitly decodes \
             a YAML string; a YAML decoding failure is NIKA-BUILTIN-VALIDATE-002.\n",
        ),
        ("validate", "002") => Some(
            "  `nika:validate` could not decode `data:` as YAML with `format: yaml`. \
             Pass YAML text, never a file path to read; use `nika:read` first \
             for file contents. With `format: json`, pass the parsed JSON value: \
             use `nika:jq` with `expression: fromjson` to decode JSON text explicitly. \
             Data that does not match the schema returns `{valid: false, errors}` \
             instead of this decoding error.\n",
        ),
        ("read" | "remove_file", _) => file_help(name, num),
        ("prompt", "001") => Some(
            "  The gate asked a human (`confirm` · `input` · `choice`) where no \
             human can answer and no `default:` is declared. The engine never \
             hangs and never invents an answer (stdlib §prompt) — the reference \
             CLI parks the run instead: a durable pause (exit 4), the exact \
             resume line taught on the frame.\n\n  \
             exits (pick one):\n    \
             · answer it at launch:       nika run <file> --answer <task>=<value>\n    \
             · resume the paused trace:   nika run <file> --resume <trace> --answer <task>=<value>\n      \
             with every --var the paused run was given: a resume that leaves one out \
             refuses (exit 3) and names it\n    \
             · declare the unattended answer:  args: { …, default: <value> }\n    \
             · at a terminal, just run it — the gate asks you directly.\n",
        ),
        ("write", "001") => Some(
            "  `nika:write` could not land the file. The causes, each with its \
             own voice: a missing parent directory while `create_dirs: false` \
             (the default — a typo'd path surfaces rather than silently \
             materializing a tree; one carve-out: a declared `permits.fs.write` \
             grant covering the path creates the tree itself, the permit IS \
             the intent) · a `null` `content:` (almost always a missing \
             upstream value — an unset var, a skipped task — refused loudly \
             because silently writing the bytes `null` is data corruption) · \
             a plain IO failure (disk · permission), named verbatim.\n\n  \
             exits (pick one):\n    \
             · create the parent:          args: { …, create_dirs: true }\n    \
             · a null content: check the producing task in the trace — \
             `nika trace peek <trace> <task>` shows what it actually \
             handed over (to write the literal word, quote it: \"null\")\n    \
             · the path exists + `overwrite: false` is its own code — \
             `nika explain NIKA-BUILTIN-WRITE-002`.\n",
        ),
        ("notify", "001") => Some(
            "  `nika:notify` v0.1 MUST support the `webhook` channel (POST \
             `{ message, severity, data? }` to `target:`). Other channels \
             (`slack` · `email` · `discord` · `sms`) are not configured — they \
             throw this code at run, and `nika check` refuses them too.\n\n  \
             exits (pick one):\n    \
             · use the wired channel:      args: { channel: webhook, target: https://..., message: ... }\n    \
             · drop the notify task until a later engine wires `slack`.\n",
        ),
        ("tts_generate", "002") => Some(
            "  The provider cannot be reached from this engine: a cloud provider \
             with no API key configured (`NIKA_OPENAI_API_KEY` · `OPENAI_API_KEY` · \
             `NIKA_ELEVENLABS_API_KEY` · `ELEVENLABS_API_KEY`), an unwired TTS plane, \
             or `provider: system` on a host with no synthesizer. The keyless \
             `system` voice speaks through macOS `/usr/bin/say` or Linux \
             `espeak-ng` found in an absolute directory of the engine's PATH — the \
             engine starts it itself, \
             no `permits.exec` needed — and refuses here, naming what is missing, \
             rather than falling back to another provider.\n\n  \
             exits (pick one):\n    \
             · install the host voice:     apt install espeak-ng (Linux) · macOS ships say\n    \
             · configure a key:            export NIKA_OPENAI_API_KEY=… (then provider: openai)\n    \
             · rehearse offline:           args: { provider: mock, … } (a real WAV, no key)\n",
        ),
        ("image_compose", num) => image_compose_help(num),
        _ => None,
    }
}

/// The `nika:read` and `nika:remove_file` codes the stdlib documents, each
/// with its cause: which number means « no file there » is what an author
/// needs to know before writing an `on_codes:` recovery.
fn file_help(name: &str, num: &str) -> Option<&'static str> {
    match (name, num) {
        ("read", "001") => Some(
            "  `nika:read` found no file at the path it was given. Paths resolve \
             from the RUN's working directory (never the workflow file's own \
             dir) — the usual causes are a missing ingredient or a run \
             launched from the wrong directory.\n\n  \
             exits (pick one):\n    \
             · see what IS there:          ls <the path's parent>\n    \
             · run beside the file:        cd <the workflow's dir> && nika run <file>\n    \
             · an example's ingredients:   `nika compile <slug>` lands its \
             `examples/fixtures/` files beside the recipe.\n",
        ),
        ("read", "002") => Some(
            "  `nika:read` could not read the path, and the cause is not a missing \
             file (that is `NIKA-BUILTIN-READ-001`): a directory where a file was \
             expected, a permission the host refuses, a path that is not a \
             regular file, or another IO failure, named verbatim in the runtime \
             message. A refusal by `permits.fs` at the gate is `NIKA-SEC-004`, \
             never this code. A refusal the open itself meets (a symbolic link \
             at the path that loops, or one swapped in after the gate judged \
             the path) arrives as this code, with `NIKA-SEC-004` in its \
             message. An `infer:` task raises this code too when a `vision:` \
             file cannot be read: that file is read through `nika:read`.\n\n  \
             exits (pick one):\n    \
             · see what the path is:       ls -l <the path>\n    \
             · read the files of a folder: `nika:glob` it, then `nika:read` each \
             file. That needs `nika:glob` in `permits.tools`, and in \
             `permits.fs.read` the folder and its files, \
             `[\"<the folder>\", \"<the folder>/*\"]`: an entry without a \
             wildcard admits that one path, never a file under it. For files \
             deeper in the tree, `<the folder>/**` admits the folder and all \
             that is under it.\n",
        ),
        ("read", "003") => Some(
            "  `nika:read` read the path in text mode (the default) and got no \
             UTF-8 text. The usual cause is a binary file: an image, an archive. \
             Text mode never guesses an encoding.\n\n  \
             exits (pick one):\n    \
             · a binary file, read as bytes: args: { path: …, binary: true }\n    \
             · a text file in another encoding: convert it to UTF-8 first.\n\n  \
             Where the engine serves a confined room and not the host's files \
             (the rehearsal `nika compile` runs), this code also covers a path \
             that is not a regular file (a directory, a special file) and a \
             file larger than the room's byte bound. `binary: true` does not \
             read those: the same read then fails as `NIKA-BUILTIN-READ-002`.\n",
        ),
        ("remove_file", "001") => Some(
            "  `nika:remove_file` refused its resolved arguments before any \
             effect: no `path:` or one that is not a string, an argument other \
             than `path:` (there is no recursive, glob, force, missing-ok or \
             destination option), or a path that names no file (empty, a \
             trailing `/`, a final `.` or `..`, a root). A templated path is \
             judged once it resolves.\n\n  \
             exit: pass exactly `args: { path: <one file> }`. A `*`, `?` or `[` \
             in the path is a file-name character, never a pattern: one call \
             removes one file.\n",
        ),
        ("remove_file", "002") => Some(
            "  `nika:remove_file` was allowed to remove the path, and the removal \
             failed: no entry at that path (a missing file is this code), an \
             entry that is not a regular file (a directory, a symlink, a FIFO: \
             no builtin removes a directory), a symbolic link among its parent \
             directories, a backend that cannot confine the removal, or an \
             ordinary OS error. The runtime message names which. A refusal by \
             `permits.fs` is never this code: it is `NIKA-SEC-004`.\n\n  \
             exit, when a missing file is fine: on the task, \
             `on_error: { on_codes: [NIKA-BUILTIN-REMOVE_FILE-002], recover: <value> }`. \
             That recovers every cause above, not the missing file alone: the \
             code does not tell them apart, the message does.\n",
        ),
        _ => None,
    }
}

/// The `nika:image_compose` ladder (stdlib §Media graduate #5) — `image_fx`'s
/// six codes, each with its cause and its working exits.
fn image_compose_help(num: &str) -> Option<&'static str> {
    Some(match num {
        "001" => {
            "  `nika:image_compose` refused its arguments before reading any input: \
             an unknown key (the set is inputs · out · layout · columns · rows · \
             scale · cell · gap · padding · background — labels and JPEG are not \
             v1), `inputs` not a list of 1..=64 paths, `out` not ending in .png, a \
             `layout` other than grid | row | column, a `scale` other than none | \
             fit | fill, `columns`/`rows` outside `layout: grid` or 1..=64, a grid \
             with fewer cells than inputs, a `cell` with `scale: none`, a \
             `gap`/`padding` over 1024, or a `background` that is not #rrggbb.\n\n  \
             exits (pick one):\n    \
             · drop the extra cells:       omit `columns`/`rows` (derived from the count)\n    \
             · scale into a box:           args: { …, scale: fit, cell: { width: 256, height: 256 } }\n    \
             · `nika check` names the field before the run does.\n"
        }
        "002" => {
            "  An input could not be read (the message names its index): a missing \
             file, a directory, a permission error. The read was inside the \
             declared `permits.fs.read` boundary — a path outside it is \
             NIKA-SEC-004 instead, judged before anything is opened.\n\n  \
             exits (pick one):\n    \
             · check the path relative to where the run starts\n    \
             · make the producing task run first: `after: { <task>: success }`\n"
        }
        "003" => {
            "  An input is not a PNG this builtin accepts (the message names its \
             index): v1 composes PNG files of depth 8 — gray, gray+alpha, RGB or \
             RGBA, not interlaced, not palette-indexed. JPEG input is not v1.\n\n  \
             exits (pick one):\n    \
             · produce PNG upstream:       nika:image_generate { …, format: png }\n    \
             · convert once:               an exec: step (e.g. `sips -s format png` on \
             macOS) before the composition\n"
        }
        "004" => {
            "  An input is a PNG whose bytes are corrupt — a chunk CRC, the zlib \
             stream or a filter does not hold, or its IHDR is not the one first \
             chunk (the message names its index). The file was cut short or \
             damaged; re-produce it.\n"
        }
        "005" => {
            "  A size cap: the summed input pixels over 2^26, an input over 16384 per \
             side, or a canvas (or a `fill` box) over 16384 per side or 2^26 pixels. \
             Judged from the PNG headers and the args BEFORE any decompression — \
             a decompression bomb never inflates. Never transient: the same \
             inputs and args hit the same cap.\n\n  \
             exits (pick one):\n    \
             · shrink each input first:    nika:image_fx { ops: [ { resize: { width: 512 } } ] }\n    \
             · scale into smaller cells:   args: { …, scale: fit, cell: { width: 256, height: 256 } }\n    \
             · split the sheet:            two compositions of fewer inputs\n"
        }
        "006" => {
            "  The composed PNG could not be saved at `out:` (the directory could \
             not be created, or the write failed — disk, permission). `out:` was \
             inside the declared `permits.fs.write` boundary; a path outside it is \
             NIKA-SEC-004 instead.\n"
        }
        _ => return None,
    })
}

// One single-line lesson feeds both exec shape refusals and offline explain.
// Parse-fatal JSON retains the diagnostic line, not the source frame below it.
macro_rules! exec_body_help {
    () => {
        "Use a YAML mapping for `exec:`, choosing exactly one form: `exec: { command: [ls, -la] }` or `exec: { shell: \"ls -la\" }`. `exec.command` is argv-only: execve runs the program with one argument per element; an interpolated value can never break out. The old string form was an implicit shell: pipes, redirects and globs now belong in explicit `shell:`. `nika check --fix` can migrate the old scalar body or string command (02 §exec)."
    };
}

/// The shared exec-body shape lesson, consumed by parsing and offline explain.
pub const EXEC_BODY_HELP: &str = exec_body_help!();

/// The per-code contract lessons for the SPEC conformance codes — the
/// high-traffic refusals whose registry row states WHAT while the user
/// at the terminal needs the GRAMMAR (gauntlet 2026-07-31, twice: the
/// finding named the exact boundary, `explain` answered a category and
/// a URL). One voice: the CLI's canon row and the MCP explain tool both
/// append this text. Only codes whose teaching is STABLE spec surface
/// earn an entry.
#[must_use]
pub fn spec_contract_help(code: &str) -> Option<&'static str> {
    static EXPRESSION_HELP: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
        format!(
            "{}\n\nA single-brace dotted Nika reference such as `${{ const.seed }}` is refused. \
             For a reference use `${{{{ const.seed }}}}`. For intended literal text use \
             a quoted CEL string island, e.g. `${{{{ '${{ item.name }}' }}}}`. \
             Code blocks may instead come from `const:` or a file read with `nika:read`. \
             Choose the repair according to intent; it cannot be applied automatically.",
            nika_tmpl::callable::CALLABLE_HELP
        )
    });
    match code {
        "NIKA-VAR-005" => Some(EXPRESSION_HELP.as_str()),
        // #1616: a generic shape code, so the lesson names the field shapes
        // the finding most often points at — `permits.net` before `exec:`.
        "NIKA-PARSE-019" => Some(concat!(
            "  The field's YAML shape is wrong; the finding names the field to repair. `tasks:` is a map keyed by task id.\n\n",
            "`permits.net` is a mapping with one key, `http:`, that lists exact host names: `permits: { net: { http: [api.example.com] } }`. List the host, not the URL; the `http:` key covers `https://` URLs too. A bare list of hosts (`net: [api.example.com]`) is refused.\n\n",
            exec_body_help!(),
            "\n\nAn `invoke:` tool id is `nika:<path>` or `mcp:<server>/<tool>` (one colon, a slash inside `mcp:`).\n",
        )),
        "NIKA-INFER-004" => Some(
            "  A thinking model spent the `max_tokens` budget on its \
             reasoning trace and the visible answer is blank. `nika check` \
             refuses a catalog-known reasoning seat under 256 tokens \
             (Gemini 2.5 Flash thinks by default — no `thinking:` block \
             required). Raise `max_tokens` to at least 256, declare \
             `thinking:`, or seat a no-think variant.\n",
        ),
        "NIKA-INFER-001" => Some(
            "  The run could not reach that model. Key presence does not prove \
             validity: nika does not probe present keys before the inference request. \
             `--model` / envelope \
             `model:` is envelope-only: a per-task `model:` pin stays live \
             and metered (it does not inherit a parent `--model mock/echo` \
             rehearsal). Keep testing with no model call through `--model \
             mock/echo` on a workflow that has no per-task pins (a fetch \
             step still reaches its host), or pin a seat with `--access <seat>`. \
             A catalog alias (`grok`) is the same seat as its canonical \
             id (`xai`) and uses that seat's key (`XAI_API_KEY`).\n\n  \
             A buffered inference call has one total deadline: the task's \
             `timeout:` (next to infer:) or, when the task states none, \
             600s, local or cloud. The answer arrives whole at the end. A \
             provider that sends bytes while the model works (response \
             headers, keep-alive) is cut at that total, so a longer \
             `timeout:` gives the call that long. A connection that \
             delivers nothing for 600s is closed whatever the task states: \
             there a `timeout:` above 600s changes nothing, and a smaller \
             non-reasoning model answers sooner.\n",
        ),
        "NIKA-PROVIDER" => Some(
            "  `model:` is `<provider>/<model>` — a pasteable id \
             (`xai/grok-3`), never a bare wire name (`grok-3`). Catalog \
             aliases (`grok`) resolve to the canonical provider (`xai`) \
             and that seat's key (`XAI_API_KEY`). `nika catalog` prints \
             pasteable ids.\n",
        ),
        _ => boundary_contract_help(code).or_else(|| child_workflow_help(code)),
    }
}

/// The lessons of the boundary a run refuses at: the exec floor
/// (`NIKA-SEC-001`), the declared `permits:` boundary (`NIKA-SEC-004`) and
/// the SSRF floor (`NIKA-SEC-005`). One part of [`spec_contract_help`], cut
/// by subject so each part stays readable in one screen.
fn boundary_contract_help(code: &str) -> Option<&'static str> {
    match code {
        "NIKA-SEC-001" => Some(
            "  The exec floor is always-on; no permit disables it. It refuses \
             blocked program identities (privilege escalation, system control, re-exec), \
             interpreter inline-eval flags or eval subcommands, reverse shell flags, \
             raw disk operands, and destructive command patterns. Shell-mode \
             expansion and substitution have additional restrictions. For ordinary \
             script logic, put the code in a file and invoke the interpreter: \
             `exec: { command: [sh, ./worker.sh] }` with `permits.exec: [sh]` \
             and `permits.fs.read: [./worker.sh]`. Grant only the script's other \
             required paths and effects. File form does not disable confinement \
             or make a blocked program admissible.\n",
        ),
        "NIKA-SEC-004" => Some(
            "  The boundary is default-deny once `permits:` is present: an \
             effect the block does not cover is refused, and the FINDING \
             names the exact path, host, program or tool that fell outside \
             — grant that named thing when it is inside the workspace, in \
             its category, never more. An absolute host path is never the \
             grant.\n\n  \
             the grant grammar (measured · CONVENTIONS §2):\n    \
             · a directory grant does NOT cover its children — `data` \
             covers `data` itself, not `data/a.csv`\n    \
             · `data/*` covers ONE level (`*` never crosses `/`) · \
             `data/**` covers the subtree\n    \
             · `*` and `**` are the only wildcards — `?`, `[` and `]` are \
             read as the characters themselves\n    \
             · `net.http` entries are exact host names, never globs · \
             `exec:` lists program names\n\n  \
             exits (pick one):\n    \
             · grant the named path:       fs: { read: [\"./dir/*\"] } — \
             an in-workspace file the finding printed, or its one-level \
             glob, never an absolute host path\n    \
             · grant the named host:       net: { http: [\"api.example.com\"] }\n    \
             · grant the named tool:       add it to `permits.tools`\n    \
             · the effect was NOT intended — then the boundary just did \
             its job; the refusal is the feature, not the failure.\n\n  \
             Never widen to a root `**` to silence the message — the \
             tightest grant that covers the body is the whole point. \
             Never grant an absolute host path or a `..` climb to silence \
             a host-file read; keep the task inside the tree.\n\n  \
             A redirect is held to the same boundary: `nika:fetch` follows a \
             3xx itself and judges every hop as it judged the URL in the file, \
             so a `Location` on a host outside `permits.net.http` is refused \
             here and the finding names the hop (`reached by a redirect from \
             …`). Grant that host only when the hop is the intended \
             destination.\n\n  \
             And a green `check` was never this refusal's promise: check \
             judges the LITERAL shape — a computed path (a glob result · \
             an interpolated binding) is judged HERE, at run. Two tools \
             over one tree may need two grants (the walker wants the \
             directory · the reader wants the files: `[\"./dir\", \
             \"./dir/*\"]`).\n\n  \
             One computed path meets this refusal at check, before the run: \
             an operand of a file command in an `exec:` (`cat` · `tee` · \
             `cp` · `mv` · `mkdir` · `touch` · `head` · `tail` · `ls`, the \
             `native-first/002` set). `permits.exec` grants the program, not \
             the files it opens: check reads each operand of these commands \
             as a path the command opens and cannot judge a computed one. It \
             refuses the task wherever that path would point, inside \
             `permits.fs` included, unless `permits.fs.read` already opens \
             the host's account file to the child: under a boundary that \
             wide check leaves the operand to the run, and widening one to \
             get there is no way out. Two ways out keep the `exec:`: write \
             the operand as a literal, or as one whole `${{ const.name }}` in \
             a `command:` list (a `shell:` line takes the literal only). \
             Check reads both, and the run judges the resolved path again. A \
             file whose path only the run knows (an item of a `for_each:`) \
             goes through the file builtins, which take a computed path and \
             judge it at run. No builtin moves or copies a folder: a folder \
             `mv` or `cp` keeps the two ways above.\n",
        ),
        // #1582: the hop a redirect makes is judged like the URL in the file.
        "NIKA-SEC-005" => Some(
            "  The SSRF floor is always on and `permits:` cannot widen it, \
             with one carve-out: an exact loopback host declared in \
             `permits.net.http` (`localhost` · `127.0.0.1` · `::1`, never a \
             glob) clears the floor for that host only.\n\n  \
             A redirect is held to the same floor: `nika:fetch` judges every \
             hop, so a public URL whose 3xx points into loopback, private, \
             link-local or metadata space is refused here, and so is a hop \
             to a loopback name the file did not declare.\n",
        ),
        _ => None,
    }
}

/// The lessons of the two codes that judge a call to a child workflow
/// through the task that makes it: untrusted content (`NIKA-SEC-009`) and
/// consent (`NIKA-SEC-014`). The other part of [`spec_contract_help`].
fn child_workflow_help(code: &str) -> Option<&'static str> {
    match code {
        // The untrusted ingress may sit in a child workflow.
        "NIKA-SEC-009" => Some(
            "  A child workflow is judged through the task that calls it, as \
             the tasks it stands for. The call is a source of untrusted \
             content when content the child, or a workflow it calls, brings \
             in (an `exec:`, an invoked `nika:fetch` or `mcp:` tool, an \
             `agent:` whose `tools:` admit one) reaches its outputs or a file \
             it writes. It is an egress task when untrusted content reaches an \
             egress task inside it: content the child brings in, the call's \
             arguments, or a file written before the call that a child task \
             reads. The parent then needs a blocking `nika:prompt` of \
             its own upstream of the call, as for the inline form; a gate \
             inside the child is not credited to the caller. A child the \
             check cannot read or resolve counts as such a source and such an \
             egress task. `nika check <file>` and `nika run` read the \
             children; a check of the source alone (an editor, the MCP \
             `nika_check` tool) judges the parent's own tasks only.\n\n  \
             A file carries untrusted content too: once a task writes some \
             to a file, a later `exec:`, or a builtin read (`nika:read` · \
             `nika:grep` · `nika:glob` · …) of a path that write may have \
             reached, carries it on. When the write's path is literal, \
             the builtin read counts wherever it runs: beside the writer, \
             or before it (the next run reads the file).\n",
        ),
        // A child workflow call is an egress-capable task.
        "NIKA-SEC-014" => Some(
            "  A call to a child workflow counts as an egress-capable task \
             when the child, or a workflow it calls, reaches one (an \
             `exec:`, a net or file-write builtin, an `mcp:` tool, an \
             `agent:` whose `tools:` admit one), whatever content reaches \
             it: the child runs inside this file's boundary. Every route \
             from a confirm gate to the call must close on « no », as for \
             the inline task. A confirm gate inside the child owns the \
             effect behind it. A child gate the check cannot decide from \
             the caller (a `when:` on an input) earns the advisory hint, \
             not the refusal. A child the check cannot read or resolve \
             counts as acting.\n",
        ),
        _ => None,
    }
}

/// Recognize `NIKA-PROVIDER-<NNN>` (exactly three digits).
fn is_provider_code(code: &str) -> bool {
    code.strip_prefix("NIKA-PROVIDER-")
        .is_some_and(|num| num.len() == 3 && num.bytes().all(|b| b.is_ascii_digit()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// NIK-273: the trifecta lesson says a child counts for its caller as a
    /// source and as an egress task, that its own gate is not credited, that
    /// an unresolvable child counts, and which checks read children (a
    /// source-only check does not).
    #[test]
    fn the_trifecta_lesson_names_the_composed_ingress_and_its_reach() {
        let help = spec_contract_help("NIKA-SEC-009").expect("teaches");
        for lesson in [
            "A child workflow is judged through the task that calls it",
            "reaches its outputs or a file it writes",
            "It is an egress task when untrusted content reaches an egress task inside it",
            "the call's arguments",
            "a gate inside the child is not credited to the caller",
            "cannot read or resolve counts as such a source",
            "`nika check <file>` and `nika run` read the children",
            "the parent's own tasks only",
        ] {
            assert!(help.contains(lesson), "`{lesson}` missing: {help}");
        }
    }

    /// NIK-273 follow-up: the trifecta lesson names the builtin readers of
    /// the file channel.
    #[test]
    fn the_file_channel_is_taught() {
        let trifecta = spec_contract_help("NIKA-SEC-009").expect("teaches");
        assert!(
            trifecta.contains("a builtin read") && trifecta.contains("wherever it"),
            "{trifecta}"
        );
    }

    /// NIK-273 follow-up: the consent lesson counts a child call as an
    /// egress-capable task.
    #[test]
    fn the_composed_consent_is_taught() {
        let consent = spec_contract_help("NIKA-SEC-014").expect("teaches");
        for lesson in [
            "A call to a child workflow counts as an egress-capable task",
            "whatever content reaches it",
            "must close on « no »",
            "A confirm gate inside the child owns",
            "earns the advisory hint",
            "counts as acting",
        ] {
            assert!(consent.contains(lesson), "`{lesson}` missing: {consent}");
        }
    }

    /// A value over a rehearsal room's bound teaches how to clear it, beside its cause.
    #[test]
    fn value_bound_teaches_its_remedy() {
        let help = run_code_help(1712);
        assert!(help.contains("crossed its room's bound"), "{help}");
        assert!(help.contains("Shrink the value this task builds"), "{help}");
    }

    /// A changed project or MCP state file states the rule, the files it covers, and what to do.
    #[test]
    fn a_changed_guarded_file_states_its_rule() {
        let help = run_code_help(1713);
        assert!(
            help.starts_with("A run fails when its project file"),
            "{help}"
        );
        for file in [
            "`nika.yaml`",
            "`.nika/mcp_servers.json`",
            "`.nika/mcp_pins.json`",
        ] {
            assert!(help.contains(file), "{file}: {help}");
        }
        assert!(help.contains("does not resume"), "{help}");
        assert!(
            help.contains(
                "no run starts while it holds that content, and other content lifts the hold \
                 once it is a plain file of its own"
            ),
            "{help}"
        );
        assert!(
            help.ends_with("Review the change, then run again."),
            "{help}"
        );
        assert_eq!(code_help(NIKA_1713), help);
    }

    /// NIK-275 · the harness codes the CLI points to name what the harness reported: a failed
    /// turn with or without a retry, and an expired sign-in; a rejected model is never taught
    /// as retryable.
    #[test]
    fn harness_codes_teach_a_reported_failed_turn() {
        let session = access_code_help(1804);
        assert!(
            session.contains("reported a failed turn it offers to retry")
                && session.contains("a retry cannot heal it"),
            "{session}"
        );
        let refused = access_code_help(1805);
        assert!(
            refused.contains("a failed turn it offers no retry for"),
            "{refused}"
        );
        let unavailable = access_code_help(1803);
        assert!(
            unavailable.contains("its sign-in expired or was revoked")
                && unavailable.contains("sign in again in the app itself"),
            "{unavailable}"
        );
    }

    /// The three numbers a seat failure reads under are diagnostics on a task, never its
    /// code: each help names the code a workflow can write in `on_codes`, where the record
    /// keeps the number, and the class beside it. A limit the harness reports is taught as
    /// one it does not tell apart.
    #[test]
    fn harness_numbers_are_taught_as_a_tasks_diagnostic_never_its_code() {
        for (num, class) in [
            (1803, "`unavailable`"),
            (1804, "`session`"),
            (1805, "`refused`"),
        ] {
            let help = access_code_help(num);
            assert!(
                help.contains("fails `NIKA-INFER-001`")
                    && help.contains("`retry.on_codes` and `on_error.on_codes` can name")
                    && help.contains("`error.details.access.diagnostic`")
                    && help.contains(class),
                "{num}: {help}"
            );
        }
        for num in [1804, 1805] {
            let help = access_code_help(num);
            assert!(help.contains("never a task's code"), "{num}: {help}");
            assert!(help.contains("`turn_failed`"), "{num}: {help}");
        }
        let unavailable = access_code_help(1803);
        assert!(
            unavailable.contains("A run refused before its first task carries this code"),
            "{unavailable}"
        );
        let refused = access_code_help(1805);
        assert!(
            refused.contains("a limit it reached, which it does not tell apart"),
            "{refused}"
        );
    }

    /// #2165 · a refused Gemini CLI account: the help names what Google still serves on it and
    /// where a personal Google account goes instead.
    #[test]
    fn a_refused_gemini_cli_account_is_taught_what_still_serves() {
        let unavailable = access_code_help(1803);
        assert!(
            unavailable.contains("Gemini CLI is no longer served to a personal Google account")
                && unavailable.contains("a company licence")
                && unavailable.contains("an API key in its own home")
                && unavailable.contains("(`--access antigravity`)"),
            "{unavailable}"
        );
    }

    /// NIK-385 · a probe that did not answer in time is the third case a reader of NIKA-1803
    /// meets: the help names it, sends it to the transient NIKA-1804 that `retry:` covers,
    /// and names the deadline's knob; NIKA-1804 names the probe among its causes.
    #[test]
    fn an_unanswered_probe_is_taught_as_transient_not_unavailable() {
        let unavailable = access_code_help(1803);
        assert!(
            unavailable.contains("did not answer in time")
                && unavailable
                    .contains("it is NIKA-1804, transient, and a task's `retry:` covers it")
                && unavailable.contains("`NIKA_HARNESS_PROBE_SECS` raises the 30 s probe deadline"),
            "{unavailable}"
        );
        let session = access_code_help(1804);
        assert!(
            session.contains("a probe of the CLI started but did not answer in time")
                && session.contains("a task's `retry:` replays it"),
            "{session}"
        );
    }

    /// The one-voice namespace teaching both explain surfaces consume:
    /// builtin and provider codes teach, everything else stays `None`
    /// (the caller keeps its own unknown-code finding).
    #[test]
    fn var_005_explain_teaches_the_complete_callable_set() {
        let help = spec_contract_help("NIKA-VAR-005").expect("expression lesson");
        for callable in [
            "size(x)",
            "has(x)",
            "x.size()",
            "x.contains(s)",
            "x.startsWith(s)",
            "x.endsWith(s)",
        ] {
            assert!(help.contains(callable), "missing {callable}: {help}");
        }
    }

    #[test]
    fn var_005_explain_preserves_reference_and_literal_intents() {
        let help = spec_contract_help("NIKA-VAR-005").expect("expression lesson");
        for lesson in [
            "${ const.seed }",
            "${{ const.seed }}",
            "${{ '${ item.name }' }}",
            "const:",
            "nika:read",
            "cannot be applied automatically",
        ] {
            assert!(help.contains(lesson), "missing {lesson}: {help}");
        }
    }

    #[test]
    fn value_builtins_explain_explicit_decoding_without_claiming_every_error_is_shape() {
        for code in [
            "NIKA-BUILTIN-JQ-001",
            "NIKA-BUILTIN-VALIDATE-001",
            "NIKA-BUILTIN-VALIDATE-002",
        ] {
            let help = namespace_help(code, "docs").expect("contract lesson");
            for lesson in ["never a file path", "nika:read", "nika:jq", "fromjson"] {
                assert!(help.contains(lesson), "missing {lesson}: {help}");
            }
        }
        let jq = namespace_help("NIKA-BUILTIN-JQ-001", "docs").expect("jq");
        assert!(jq.contains("specific cause") && jq.contains("exactly one JSON value"));
        let invalid_args = namespace_help("NIKA-BUILTIN-VALIDATE-001", "docs").expect("args");
        assert!(invalid_args.contains("invalid arguments or an invalid JSON Schema"));
        assert!(invalid_args.contains("it does not fail with this code"));
        let yaml = namespace_help("NIKA-BUILTIN-VALIDATE-002", "docs").expect("yaml");
        assert!(yaml.contains("could not decode") && yaml.contains("format: yaml"));
        let unknown = namespace_help("NIKA-BUILTIN-VALIDATE-099", "docs").expect("namespace");
        assert!(unknown.contains("per-builtin runtime diagnostic"));
    }

    /// #1584 · an `exec:` that prints JSON hands `nika:jq` a string, and the
    /// page named only `nika:read` + `fromjson`. The exec side has its own
    /// explicit decoder (`decode:` · text · json · jsonl · bytes); the page
    /// names it beside the file one.
    #[test]
    fn jq_001_names_the_exec_decoder_for_json_stdout() {
        let jq = namespace_help("NIKA-BUILTIN-JQ-001", "docs").expect("jq");
        assert!(
            jq.contains("An `exec:` task's stdout is text as well")
                && jq.contains("`exec: { command: [...], decode: json }`")
                && jq.contains("`jsonl`"),
            "{jq}"
        );
        let read = jq
            .find("`nika:read` first")
            .expect("the file decoder stays");
        let exec = jq.find("decode: json").expect("the exec decoder");
        assert!(read < exec, "{jq}");
    }

    #[test]
    fn namespace_help_teaches_builtin_and_provider_codes() {
        let b = namespace_help("NIKA-BUILTIN-FETCH-001", "docs").expect("builtin namespace");
        assert!(b.contains("`nika:fetch` builtin") && b.contains("on_codes"));
        let p = namespace_help("NIKA-PROVIDER-042", "docs").expect("provider namespace");
        assert!(p.contains("provider-adapter") && p.contains("docs"));
        assert!(namespace_help("NIKA-VAR-001", "docs").is_none());
        assert!(namespace_help("NIKA-BUILTIN-FETCH-1", "docs").is_none());
        assert!(namespace_help("NIKA-PROVIDER-1042", "docs").is_none());
    }

    /// `nika:image_compose`'s six codes and the keyless voice's refusal each
    /// teach their cause and exits — never the namespace boilerplate.
    #[test]
    fn image_compose_codes_and_the_system_voice_refusal_teach_their_exits() {
        for (num, lesson) in [
            ("001", "labels and JPEG are not v1"),
            ("002", "names its index"),
            ("003", "JPEG input is not v1"),
            ("004", "corrupt"),
            ("005", "BEFORE any decompression"),
            ("006", "could not be saved"),
        ] {
            let help = namespace_help(&format!("NIKA-BUILTIN-IMAGE_COMPOSE-{num}"), "docs")
                .expect("teaches");
            assert!(help.contains("the `nika:image_compose` contract"), "{help}");
            assert!(help.contains(lesson), "{num}: {help}");
        }
        let unknown = namespace_help("NIKA-BUILTIN-IMAGE_COMPOSE-007", "docs").expect("namespace");
        assert!(
            unknown.contains("per-builtin runtime diagnostic"),
            "{unknown}"
        );
        let voice = namespace_help("NIKA-BUILTIN-TTS_GENERATE-002", "docs").expect("teaches");
        for lesson in [
            "/usr/bin/say",
            "espeak-ng",
            "no `permits.exec` needed",
            "rather than falling back",
        ] {
            assert!(voice.contains(lesson), "missing `{lesson}` in:\n{voice}");
        }
    }

    /// The run card says `fix: nika explain NIKA-BUILTIN-PROMPT-001` —
    /// obeying it must teach the CONTRACT and every working exit, not
    /// the namespace boilerplate (the dead-end loop a real first run
    /// followed · 2026-07-31). One voice: CLI and MCP read this text.
    #[test]
    fn prompt_001_explain_teaches_the_contract_and_its_exits() {
        let read = namespace_help("NIKA-BUILTIN-READ-001", "docs").expect("teaches");
        assert!(
            read.contains("RUN's working directory") && read.contains("nika compile"),
            "READ-001 carries the contract lesson (gauntlet 2026-07-31): {read}"
        );
        let help = namespace_help("NIKA-BUILTIN-PROMPT-001", "docs").expect("teaches");
        for lesson in [
            "no `default:` is declared",
            "durable pause (exit 4)",
            "--answer <task>=<value>",
            "--resume <trace>",
            "default: <value>",
            "the gate asks you directly",
        ] {
            assert!(help.contains(lesson), "missing `{lesson}` in:\n{help}");
        }
        // The config-error sibling keeps the namespace teaching.
        let sibling = namespace_help("NIKA-BUILTIN-PROMPT-002", "docs").expect("namespace");
        assert!(
            sibling.contains("per-builtin runtime diagnostic"),
            "{sibling}"
        );
    }

    /// Measured on 0.125.2: `nika explain NIKA-BUILTIN-REMOVE_FILE-002`
    /// printed the namespace text, the same as for a number no builtin
    /// emits, so an author could not tell which code meant « file not
    /// found » without a probe. The codes the stdlib documents for
    /// `nika:read` and `nika:remove_file` each teach their causes, and a
    /// number without a lesson says so.
    #[test]
    fn read_and_remove_file_codes_teach_their_cause() {
        for (code, name, lessons) in [
            (
                "NIKA-BUILTIN-READ-002",
                "read",
                &[
                    "a directory where a file",
                    "a missing file (that is `NIKA-BUILTIN-READ-001`)",
                    "a path that is not a regular file",
                    "at the gate is `NIKA-SEC-004`",
                    "a `vision:` file cannot be read",
                ][..],
            ),
            (
                "NIKA-BUILTIN-READ-003",
                "read",
                &["got no UTF-8 text", "The usual cause is a binary file"][..],
            ),
            (
                "NIKA-BUILTIN-REMOVE_FILE-001",
                "remove_file",
                &[
                    "before any effect",
                    "no `path:` or one that is not a string",
                    "an argument other than `path:`",
                    "trailing `/`",
                ][..],
            ),
            (
                "NIKA-BUILTIN-REMOVE_FILE-002",
                "remove_file",
                &[
                    "a missing file is this code",
                    "a directory",
                    "a symbolic link among its parent directories",
                    "is never this code: it is `NIKA-SEC-004`",
                ][..],
            ),
        ] {
            let help = namespace_help(code, "docs").expect("teaches");
            assert!(
                help.starts_with(&format!("{code} · builtin · the `nika:{name}` contract\n")),
                "{code} has a lesson: {help}"
            );
            for lesson in lessons {
                assert!(help.contains(lesson), "{code} misses `{lesson}`: {help}");
            }
        }
        let unknown = namespace_help("NIKA-BUILTIN-READ-077", "docs").expect("namespace");
        assert!(
            unknown.contains("holds no lesson for this code")
                && unknown.contains("runtime message"),
            "a number without a lesson says so: {unknown}"
        );
    }

    /// Each lesson carries a remedy, and the sentence that carries it is
    /// pinned whole: an exit a reader follows has to hold as written. The
    /// first `READ-002` text sent the reader to `nika:glob` under grants
    /// that refuse it; the `READ-003` one promised `binary: true` where a
    /// room refuses the path whatever the mode.
    #[test]
    fn read_and_remove_file_lessons_carry_a_remedy_that_holds() {
        let flat = |code: &str| {
            namespace_help(code, "docs")
                .expect("teaches")
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
        };
        for (code, remedy) in [
            (
                "NIKA-BUILTIN-READ-002",
                "read the files of a folder: `nika:glob` it, then `nika:read` each file. \
                 That needs `nika:glob` in `permits.tools`, and in `permits.fs.read` the \
                 folder and its files, `[\"<the folder>\", \"<the folder>/*\"]`: an \
                 entry without a wildcard admits that one path, never a file under it. \
                 For files deeper in the tree, `<the folder>/**` admits the folder and \
                 all that is under it.",
            ),
            (
                "NIKA-BUILTIN-READ-002",
                "A refusal the open itself meets (a symbolic link at the path that \
                 loops, or one swapped in after the gate judged the path) arrives as \
                 this code, with `NIKA-SEC-004` in its message.",
            ),
            (
                "NIKA-BUILTIN-READ-003",
                "a binary file, read as bytes: args: { path: …, binary: true }",
            ),
            (
                "NIKA-BUILTIN-READ-003",
                "`binary: true` does not read those: the same read then fails as \
                 `NIKA-BUILTIN-READ-002`.",
            ),
            (
                "NIKA-BUILTIN-REMOVE_FILE-001",
                "exit: pass exactly `args: { path: <one file> }`. A `*`, `?` or `[` in \
                 the path is a file-name character, never a pattern: one call removes \
                 one file.",
            ),
            (
                "NIKA-BUILTIN-REMOVE_FILE-002",
                "exit, when a missing file is fine: on the task, `on_error: { on_codes: \
                 [NIKA-BUILTIN-REMOVE_FILE-002], recover: <value> }`. That recovers \
                 every cause above, not the missing file alone: the code does not tell \
                 them apart, the message does.",
            ),
        ] {
            let help = flat(code);
            assert!(help.contains(remedy), "{code} misses `{remedy}`: {help}");
        }
    }

    /// C-9 (gauntlet 2026-07-31 ×2 · Marta + Lucie): WRITE-001 stops
    /// being namespace boilerplate — the lesson names every measured
    /// cause (missing parent + the #433 covering-grant carve-out · null
    /// content · IO) and hands working exits, sibling WRITE-002 pointed.
    #[test]
    fn write_001_explain_teaches_the_contract_and_its_exits() {
        let help = namespace_help("NIKA-BUILTIN-WRITE-001", "docs").expect("teaches");
        for lesson in [
            "create_dirs: false",
            "the permit IS the intent",
            "`null` `content:`",
            "trace peek",
            "NIKA-BUILTIN-WRITE-002",
        ] {
            assert!(help.contains(lesson), "missing `{lesson}` in:\n{help}");
        }
    }

    /// C05 / issue 1300 — `nika explain NOTIFY-001` must cite the v0.1
    /// webhook-only contract (the public 5c5bd1ab5 binary answered a
    /// generic builtin stub).
    #[test]
    fn notify_001_explain_cites_the_v0_1_webhook() {
        let help = namespace_help("NIKA-BUILTIN-NOTIFY-001", "docs").expect("teaches");
        for lesson in ["webhook", "v0.1", "channel"] {
            assert!(help.contains(lesson), "missing `{lesson}` in:\n{help}");
        }
        assert!(
            !help.contains("per-builtin runtime diagnostic"),
            "must not stay the generic stub: {help}"
        );
    }

    /// The 452 lesson (issue 814 · 2026-08-03): the way a user meets
    /// this code today is the golden lane — under `nika test` the mock
    /// plane refuses effects BY DESIGN, and the old text named only the
    /// MCP/builtin availability, so the reader was sent hunting a
    /// server that was never the problem. The text now names the test
    /// plane FIRST, enumerates the refused set, and hands both working
    /// exits (`nika run` for the effect · `on_error: recover` to
    /// rehearse) before falling back to the generic causes.
    /// NIKA-432 is also the code a subscription seat refuses with, before
    /// anything is sent, when the task sets what the seat cannot carry
    /// (`vision:` on a direct one-shot, explicit controls or a `vision:`
    /// URL over ACP). `nika explain NIKA-432` named only the empty prompt
    /// and the temperature range, so a reader who met a seat refusal got
    /// an unrelated remedy.
    #[test]
    fn infer_432_explain_names_the_seat_refusals_and_their_exits() {
        let help = code_help(NIKA_432);
        for lesson in [
            "Prompt must be non-empty",
            "temperature must be within 0-2",
            "`vision:` on a direct one-shot",
            "`run.access.protocol: acp`",
            "`max_tokens`",
            "`thinking`",
            "a `vision:` URL",
            "before anything is sent",
            "run the task on an API route",
        ] {
            assert!(help.contains(lesson), "missing `{lesson}` in:\n{help}");
        }
    }

    #[test]
    fn invoke_452_explain_names_the_test_plane_and_its_exits() {
        let help = code_help(NIKA_452);
        for lesson in [
            "nika test",
            "simulates the model, not effects",
            "nika:write",
            "nika run",
            "on_error: recover",
            // The generic causes survive — they are still true elsewhere.
            "MCP server or builtin availability",
        ] {
            assert!(help.contains(lesson), "missing `{lesson}` in:\n{help}");
        }
    }

    /// C-9 · the SEC-004 contract lesson (the refusal every beginner
    /// meets first): the grant GRAMMAR is taught in-terminal — the
    /// wildcard facts, one exit per category, the honest not-intended
    /// arm — and the widening anti-pattern is named. Both explain
    /// surfaces (CLI canon row · MCP) append this same text.
    #[test]
    fn sec_004_contract_lesson_teaches_the_grant_grammar() {
        let help = spec_contract_help("NIKA-SEC-004").expect("teaches");
        for lesson in [
            "default-deny",
            "does NOT cover its children",
            "never crosses `/`",
            "exact host names",
            "permits.tools",
            "the refusal is the feature",
            "Never widen to a root `**`",
            // V7-2 (wave-3 · 4 personas): the check⊥run split taught at
            // the moment of refusal — a green check never promised the
            // computed paths, and two tools over one tree may need two
            // grants (the Marta read/glob whack-a-mole).
            "judged HERE, at run",
            "two grants",
        ] {
            assert!(help.contains(lesson), "missing `{lesson}` in:\n{help}");
        }
        // Only the earned codes teach — the rest keep the registry row.
        let floor = spec_contract_help("NIKA-SEC-001").expect("floor repair");
        for lesson in [
            "inline-eval",
            "subcommand",
            "privilege",
            "reverse shell",
            "raw disk",
            "destructive",
            "permits.exec",
            "permits.fs.read",
        ] {
            assert!(floor.contains(lesson), "missing {lesson}: {floor}");
        }
        assert!(spec_contract_help("NIKA-DAG-001").is_none());
    }

    /// B02 / C03: explain of PARSE-019 cites the same phrase as check
    /// (`mcp:<server>/<tool>`).
    #[test]
    fn parse_019_explain_cites_mcp_server_tool() {
        let help = spec_contract_help("NIKA-PARSE-019").expect("teaches");
        assert!(
            help.contains("mcp:<server>/<tool>"),
            "PARSE-019 must cite the invoke grammar check already prints: {help}"
        );
        assert!(help.contains("nika:<path>"), "{help}");
    }

    /// #1616 · `net: [host]` refuses PARSE-019 « `permits.net` must be a
    /// YAML mapping », and the page taught only `tasks:` and `exec:`. The
    /// lesson teaches the one shape the parser accepts (`http:` is the only
    /// key of `permits.net` · `nika_vocab::keys::PERMITS_NET_KEYS`), and it
    /// comes before the exec lesson.
    #[test]
    fn parse_019_teaches_the_permits_net_mapping_before_exec() {
        let help = spec_contract_help("NIKA-PARSE-019").expect("teaches");
        let net = help
            .find("permits: { net: { http: [api.example.com] } }")
            .expect("the accepted mapping is taught");
        let exec = help
            .find("exec: { command:")
            .expect("the exec lesson stays");
        assert!(net < exec, "permits.net leads the exec lesson: {help}");
        assert!(
            help.contains("`net: [api.example.com]`") && help.contains("refused"),
            "the host-list reflex is named as refused: {help}"
        );
        // Review round 1 · `http: ["https://api.example.com"]` is refused
        // (SEC-004 beside DRIFT-001): the entry is the host, never the URL.
        assert!(
            help.contains("List the host, not the URL")
                && help.contains("the `http:` key covers `https://` URLs too"),
            "{help}"
        );
        assert!(!help.contains("URLs included"), "{help}");
    }

    /// B21 / B30: INFER-004 explain names the check finding (tiny cap
    /// on a thinking seat) so the closer is no longer a lie.
    #[test]
    fn infer_004_explain_names_the_check_floor() {
        let help = spec_contract_help("NIKA-INFER-004").expect("teaches");
        assert!(help.contains("nika check"), "{help}");
        assert!(help.contains("256"), "{help}");
        assert!(help.contains("max_tokens"), "{help}");
    }

    /// B22 / issue 1277: INFER-001 explain says `--model` is envelope-only.
    #[test]
    fn infer_001_explain_says_model_is_envelope_only() {
        let help = spec_contract_help("NIKA-INFER-001").expect("teaches");
        assert!(help.contains("envelope-only"), "{help}");
        assert!(help.contains("per-task"), "{help}");
        assert!(help.contains("mock/echo"), "{help}");
        // #1605 · the mock replaces the model, not the network.
        assert!(!help.contains("offline"), "{help}");
        assert!(
            help.contains("a fetch step still reaches its host"),
            "{help}"
        );
        assert!(help.contains("xai"), "{help}");
        assert!(help.contains("XAI_API_KEY"), "{help}");
        assert!(help.contains("600s, local or cloud"), "{help}");
        assert!(!help.contains("30s cloud"), "{help}");
        // The remedy must not shorten the deadline that just expired, and it
        // holds in both cases: a longer `timeout:` helps a provider that sends
        // bytes while it works, never a connection that stays silent.
        assert!(!help.contains("timeout: 7m"), "{help}");
        assert!(help.contains("next to infer:"), "{help}");
        let folded = help.split_whitespace().collect::<Vec<_>>().join(" ");
        for sentence in [
            "A provider that sends bytes while the model works (response headers, \
             keep-alive) is cut at that total, so a longer `timeout:` gives the call \
             that long.",
            "A connection that delivers nothing for 600s is closed whatever the task \
             states: there a `timeout:` above 600s changes nothing, and a smaller \
             non-reasoning model answers sooner.",
        ] {
            assert!(folded.contains(sentence), "misses `{sentence}`: {folded}");
        }
        // No task selects streaming: the lesson does not describe it.
        assert!(!help.contains("Streaming"), "{help}");
    }

    /// The lessons are cut in three functions by subject; a code keeps its
    /// own lesson whichever part holds it, and an unknown code has none.
    /// Each code is known by a phrase that no other lesson holds, so two
    /// lessons swapped between codes fail here.
    #[test]
    fn every_spec_contract_code_keeps_its_lesson_across_the_parts() {
        let marks = [
            ("NIKA-VAR-005", "A single-brace dotted Nika reference"),
            ("NIKA-PARSE-019", "`tasks:` is a map keyed by task id"),
            (
                "NIKA-INFER-004",
                "spent the `max_tokens` budget on its reasoning trace",
            ),
            ("NIKA-INFER-001", "The run could not reach that model"),
            ("NIKA-PROVIDER", "never a bare wire name"),
            ("NIKA-SEC-001", "The exec floor is always-on"),
            (
                "NIKA-SEC-004",
                "The boundary is default-deny once `permits:` is present",
            ),
            ("NIKA-SEC-005", "The SSRF floor is always on"),
            (
                "NIKA-SEC-009",
                "A child workflow is judged through the task that calls it",
            ),
            ("NIKA-SEC-014", "counts as an egress-capable task"),
        ];
        let lesson = |code: &str| {
            spec_contract_help(code)
                .unwrap_or_default()
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
        };
        for (code, mark) in marks {
            for (other, _) in marks {
                assert_eq!(
                    lesson(other).contains(mark),
                    other == code,
                    "`{mark}` is the mark of {code}, read under {other}"
                );
            }
        }
        assert_eq!(spec_contract_help("NIKA-SEC-002"), None);
        assert_eq!(spec_contract_help("NIKA-SEC-999"), None);
    }

    /// An authentication failure prints the first paragraph of this lesson
    /// and nothing after it (`nika-kernel-ai`): reaching the model and its
    /// key end there, and the deadline of a buffered call has a paragraph of
    /// its own.
    #[test]
    fn infer_001_keeps_reach_and_deadline_in_two_paragraphs() {
        let help = spec_contract_help("NIKA-INFER-001").expect("teaches");
        let (reach, deadline) = help.split_once("\n\n").expect("two paragraphs");
        assert!(
            reach.contains("The run could not reach that model"),
            "{reach}"
        );
        assert!(
            reach.ends_with("that seat's key (`XAI_API_KEY`)."),
            "{reach}"
        );
        for word in ["timeout", "600s", "deadline"] {
            assert!(!reach.contains(word), "`{word}` in the reach part: {reach}");
        }
        assert!(
            deadline
                .trim_start()
                .starts_with("A buffered inference call has one total deadline"),
            "{deadline}"
        );
        assert!(
            !deadline.contains("\n\n"),
            "two paragraphs, no more: {deadline}"
        );
    }

    /// B18 / issue 1306: NIKA-PROVIDER names the pasteable id, not a
    /// 16-name dump that puts groq next to xai as if they were siblings.
    #[test]
    fn provider_explain_names_the_pasteable_id() {
        let help = spec_contract_help("NIKA-PROVIDER").expect("teaches");
        assert!(help.contains("xai/grok-3"), "{help}");
        assert!(help.contains("XAI_API_KEY"), "{help}");
        assert!(!help.contains("groq"), "{help}");
        let ns = namespace_help("NIKA-PROVIDER", "docs").expect("bare NIKA-PROVIDER teaches");
        assert!(ns.contains("xai/grok-3"), "{ns}");
    }

    /// B04 / B28 · issue 1294 — explain must not teach granting a host
    /// file. The finding may name `/etc/passwd`; the lesson names the
    /// in-tree grant grammar and says an absolute host path is never
    /// the repair.
    #[test]
    fn sec_004_explain_never_teaches_granting_a_host_passwd_path() {
        let help = spec_contract_help("NIKA-SEC-004").expect("teaches");
        assert!(
            !help.contains("/etc/passwd"),
            "explain must not name the host file as a grant: {help}"
        );
        assert!(
            help.contains("never an absolute host path"),
            "the lesson must refuse the host-file grant: {help}"
        );
        assert!(
            help.contains("the effect was NOT intended") || help.contains("refusal is the feature"),
            "the honest not-intended arm survives: {help}"
        );
    }

    /// The lesson said a computed path is judged at run, and `nika check`
    /// refuses one: a computed operand of a file command. The lesson now
    /// says what the refusal says: what is refused, why, and the two ways
    /// that keep the `exec:`. The paragraph closes the lesson and is pinned
    /// word for word; the check crate pins the list of commands on its side.
    #[test]
    fn sec_004_lesson_names_the_computed_operand_check_refuses() {
        let help = spec_contract_help("NIKA-SEC-004").expect("teaches");
        let paragraph = "\n\n  One computed path meets this refusal at check, before the run: \
             an operand of a file command in an `exec:` (`cat` · `tee` · `cp` · `mv` · `mkdir` \
             · `touch` · `head` · `tail` · `ls`, the `native-first/002` set). `permits.exec` \
             grants the program, not the files it opens: check reads each operand of these \
             commands as a path the command opens and cannot judge a computed one. It refuses \
             the task wherever that path would point, inside `permits.fs` included, unless \
             `permits.fs.read` already opens the host's account file to the child: under a \
             boundary that wide check leaves the operand to the run, and widening one to get \
             there is no way out. Two ways out keep the `exec:`: write the operand as a \
             literal, or as one whole `${{ const.name }}` in a `command:` list (a `shell:` line \
             takes the literal only). Check reads both, and the run judges the resolved path \
             again. A file whose path only the run knows (an item of a `for_each:`) goes \
             through the file builtins, which take a computed path and judge it at run. No \
             builtin moves or copies a folder: a folder `mv` or `cp` keeps the two ways \
             above.\n";
        assert!(
            help.ends_with(paragraph),
            "the lesson closes on the file-command paragraph:\n{help}"
        );
        // The sentence before it still stands for every other computed path.
        assert!(help.contains("is judged HERE, at run. Two tools"), "{help}");
    }

    /// The grant grammar names its wildcards: `?`, `[` and `]` are read as
    /// the characters themselves, and nothing in the lesson said so.
    #[test]
    fn sec_004_lesson_says_which_characters_are_wildcards() {
        let help = spec_contract_help("NIKA-SEC-004").expect("teaches");
        assert!(
            help.contains(
                "\n    · `*` and `**` are the only wildcards — `?`, `[` and `]` are read as \
                 the characters themselves\n"
            ),
            "{help}"
        );
    }

    #[test]
    fn category_and_severity_as_str_match_the_serde_wire_form() {
        // The two representations (the const `as_str` label + the serde
        // `rename_all = "kebab-case"` wire form) MUST agree — pinning it
        // here is the belt that lets both exist without drifting. Every
        // ALL-listed code's category round-trips through serde to the same
        // string `as_str` returns.
        for code in ALL {
            let wire = serde_json::to_string(&code.category).expect("serializes");
            assert_eq!(wire.trim_matches('"'), code.category.as_str(), "{code}");
            let sev_wire = serde_json::to_string(&code.severity).expect("serializes");
            assert_eq!(sev_wire.trim_matches('"'), code.severity.as_str(), "{code}");
        }
        // A spot-check that the labels are the expected kebab forms (the
        // Observability variant is the one explain's old hand-rolled copy
        // SILENTLY dropped to a fallback — `as_str` can't, it's exhaustive).
        assert_eq!(Category::Verb.as_str(), "verb");
        assert_eq!(Category::FileIo.as_str(), "file-io");
        assert_eq!(Category::WasmPlugin.as_str(), "wasm-plugin");
        assert_eq!(Category::Observability.as_str(), "observability");
        assert_eq!(Severity::Error.as_str(), "error");
    }

    #[test]
    fn verb_codes_have_their_category_and_range() {
        // Verb 430-479 · s9 infer 430-439 · s10 exec 440-449 · s11 invoke 450-459.
        for c in [
            NIKA_430, NIKA_431, NIKA_432, NIKA_433, NIKA_440, NIKA_441, NIKA_442, NIKA_450,
            NIKA_451, NIKA_452,
        ] {
            assert_eq!(c.category, Category::Verb, "{c}");
            assert!((430..=459).contains(&c.num), "{c}");
            assert_eq!(lookup(&c.to_string()), Some(c), "{c} resolvable");
            assert!(!code_help(c).is_empty(), "{c} has help");
        }
    }

    #[test]
    fn computer_use_codes_have_their_categories() {
        // M2 computer-use L1 ranges (ADR-081) · Screen 1000-1099 ·
        // Ocr 1100-1199 · A11y 1200-1299.
        for c in [
            NIKA_1000, NIKA_1001, NIKA_1002, NIKA_1003, NIKA_1004, NIKA_1005, NIKA_1006, NIKA_1007,
            NIKA_1008, NIKA_1009,
        ] {
            assert_eq!(c.category, Category::Screen, "{c}");
            assert!((1000..=1099).contains(&c.num), "{c}");
        }
        for c in [
            NIKA_1101, NIKA_1102, NIKA_1103, NIKA_1104, NIKA_1105, NIKA_1106, NIKA_1107, NIKA_1108,
            NIKA_1109,
        ] {
            assert_eq!(c.category, Category::Ocr, "{c}");
            assert!((1100..=1199).contains(&c.num), "{c}");
        }
        for c in [
            NIKA_1201, NIKA_1202, NIKA_1203, NIKA_1204, NIKA_1205, NIKA_1206,
        ] {
            assert_eq!(c.category, Category::A11y, "{c}");
            assert!((1200..=1299).contains(&c.num), "{c}");
        }
    }

    #[test]
    fn computer_use_codes_lookup_and_help() {
        let c = lookup("NIKA-1003").expect("screen capture-failed registered");
        assert_eq!(c.slug, "screen-capture-failed");
        assert!(!code_help(c).is_empty());
        assert!(lookup("NIKA-1101").is_some(), "ocr registered");
        assert!(lookup("NIKA-1206").is_some(), "a11y registered");
        assert!(
            lookup("NIKA-1200").is_none(),
            "1200 reserved (closed skeleton slot)"
        );
    }

    #[test]
    fn display_format_three_digit_padding() {
        assert_eq!(format!("{NIKA_001}"), "NIKA-001");
        assert_eq!(format!("{NIKA_999}"), "NIKA-999");
    }

    #[test]
    fn display_format_no_extra_padding_above_999() {
        let big = NikaCode {
            num: 1234,
            category: Category::Core,
            severity: Severity::Error,
            slug: "test",
        };
        assert_eq!(format!("{big}"), "NIKA-1234");
    }

    #[test]
    fn nika_001_is_core_validation() {
        assert_eq!(NIKA_001.category, Category::Core);
        assert_eq!(NIKA_001.severity, Severity::Error);
        assert_eq!(NIKA_001.slug, "validation-failed");
    }

    #[test]
    fn all_codes_unique_nums() {
        for (i, a) in ALL.iter().enumerate() {
            for b in ALL.iter().skip(i + 1) {
                assert_ne!(a.num, b.num, "duplicate num: {a} and {b}");
            }
        }
    }

    #[test]
    fn every_declared_code_is_registered_in_all() {
        // THE RATCHET (declared == registered) — `ALL` is hand-listed,
        // so the day someone declares `NIKA_468` and forgets the array,
        // `lookup()` 404s and `explain` goes silent for a live code.
        // Source-as-data: count the declaration lines in THIS file and
        // pin them to `ALL.len()`. Phantoms in `ALL` already fail to
        // compile (the array references the consts) — the forgotten
        // direction is the one only this test catches. Sister ratchet:
        // nika-schema's emitted⊆registered test for the SPEC codes.
        // The registry rows live in codes/registry.rs since the
        // 2026-07-10 split; the machinery file must stay row-free (the
        // second assert), so a stray const added HERE is caught too.
        let declared = include_str!("codes/registry.rs")
            .lines()
            .filter(|l| l.trim_start().starts_with("pub const NIKA_"))
            .count();
        let strays = include_str!("codes.rs")
            .lines()
            .filter(|l| l.trim_start().starts_with("pub const NIKA_"))
            .count();
        assert_eq!(
            strays, 0,
            "a NIKA_* const landed in codes.rs — registry.rs is the one home for rows"
        );
        assert_eq!(
            declared,
            ALL.len(),
            "a `pub const NIKA_*` is declared but not listed in `ALL` — register it"
        );
    }

    #[test]
    fn all_codes_unique_slugs() {
        for (i, a) in ALL.iter().enumerate() {
            for b in ALL.iter().skip(i + 1) {
                assert_ne!(a.slug, b.slug, "duplicate slug: {} and {}", a.slug, b.slug);
            }
        }
    }

    #[test]
    fn code_help_returns_non_empty_for_registered() {
        for code in ALL {
            let help = code_help(*code);
            assert!(!help.is_empty(), "empty help for {code}");
            assert!(
                !help.contains("Unknown"),
                "registered code {code} got fallback help — add specific entry to code_help()"
            );
        }
    }

    #[test]
    fn code_help_specific_values() {
        assert!(code_help(NIKA_001).contains("YAML"));
        assert!(code_help(NIKA_002).contains("not found"));
        assert!(code_help(NIKA_003).contains("not supported"));
        assert!(code_help(NIKA_999).contains("Internal"));
    }

    #[test]
    fn code_help_unknown_returns_fallback() {
        let unknown = NikaCode {
            num: 8888,
            category: Category::Core,
            severity: Severity::Error,
            slug: "unknown",
        };
        assert!(code_help(unknown).contains("Unknown"));
    }

    #[test]
    fn code_help_covers_cross_crate_ranges() {
        // Schema (280-329), Provider (330-379) and the reserved Shield range
        // (380-429) carry help via NUMERIC-RANGE arms — `code_help` switches on
        // `code.num` only, so the `category` field below is immaterial (Shield
        // is not even a Category variant yet, its crate is unadmitted). These
        // codes live in sibling crates so they are NOT in `ALL`; the range arms
        // are the only coverage. Regression: Provider moved 380-429 → 330-379,
        // which left Schema + Provider falling through to "Unknown error code".
        let probe = |num: u16| NikaCode {
            num,
            category: Category::Core,
            severity: Severity::Error,
            slug: "probe",
        };
        let schema = code_help(probe(299));
        assert!(
            schema.contains("Schema") && !schema.contains("Unknown"),
            "{schema}"
        );
        let provider = code_help(probe(330));
        assert!(
            provider.contains("provider") && !provider.contains("Unknown"),
            "{provider}"
        );
        let shield = code_help(probe(380));
        assert!(
            shield.contains("Shield") && !shield.contains("Unknown"),
            "{shield}"
        );
    }

    #[test]
    fn lookup_valid_codes() {
        assert_eq!(lookup("NIKA-001"), Some(NIKA_001));
        assert_eq!(lookup("NIKA-999"), Some(NIKA_999));
    }

    #[test]
    fn lookup_invalid_returns_none() {
        assert_eq!(lookup("NIKA-555"), None);
        assert_eq!(lookup("INVALID"), None);
        assert_eq!(lookup(""), None);
    }

    #[test]
    fn lookup_roundtrip_via_display() {
        for code in ALL {
            let wire = format!("{code}");
            let found = lookup(&wire);
            assert_eq!(found, Some(*code), "roundtrip failed for {code}");
        }
    }

    #[cfg(feature = "serde")]
    mod serde_tests {
        use super::*;

        #[test]
        fn nika_code_serializes_as_wire_string() {
            let json = serde_json::to_string(&NIKA_001).expect("serialize");
            assert_eq!(json, "\"NIKA-001\"");
        }

        #[test]
        fn nika_code_deserializes_from_wire_string() {
            let code: NikaCode = serde_json::from_str("\"NIKA-001\"").expect("deserialize");
            assert_eq!(code, NIKA_001);
        }

        #[test]
        fn nika_code_serde_roundtrip() {
            for code in ALL {
                let json = serde_json::to_string(code).expect("serialize");
                let back: NikaCode = serde_json::from_str(&json).expect("deserialize");
                assert_eq!(back, *code);
            }
        }

        #[test]
        fn category_serializes_kebab_case() {
            let json = serde_json::to_string(&Category::FileIo).expect("serialize");
            assert_eq!(json, "\"file-io\"");
        }

        #[test]
        fn unknown_code_deser_fails() {
            let result: Result<NikaCode, _> = serde_json::from_str("\"NIKA-555\"");
            assert!(result.is_err());
        }
    }

    mod proptest_codes {
        use proptest::prelude::*;

        proptest! {
            #[test]
            fn display_always_starts_with_nika(num in 1u16..=9999u16) {
                let code = super::NikaCode {
                    num,
                    category: super::Category::Core,
                    severity: super::Severity::Error,
                    slug: "test",
                };
                let display = format!("{code}");
                prop_assert!(display.starts_with("NIKA-"));
                prop_assert!(display.len() >= 8); // "NIKA-" + at least 3 digits
            }
        }

        #[test]
        fn all_registered_codes_have_unique_nums() {
            let nums: Vec<u16> = super::ALL.iter().map(|c| c.num).collect();
            let mut sorted = nums.clone();
            sorted.sort_unstable();
            sorted.dedup();
            assert_eq!(nums.len(), sorted.len(), "duplicate nums in ALL registry");
        }

        // ─── Registry uniqueness + memory cross-mapping (Diamond W2.3) ───

        #[test]
        fn all_registered_codes_have_unique_slugs() {
            let slugs: Vec<&'static str> = super::ALL.iter().map(|c| c.slug).collect();
            let mut sorted = slugs.clone();
            sorted.sort_unstable();
            sorted.dedup();
            assert_eq!(slugs.len(), sorted.len(), "duplicate slugs in ALL registry");
        }

        proptest! {
            // Every registered slug MUST be lowercase kebab-case (^[a-z][a-z0-9-]*$).
            #[test]
            fn all_slugs_are_kebab_case(idx in 0usize..super::ALL.len()) {
                let slug = super::ALL[idx].slug;
                prop_assert!(!slug.is_empty(), "slug must not be empty");
                let first = slug.chars().next().expect("non-empty checked above");
                prop_assert!(
                    first.is_ascii_lowercase(),
                    "slug must start with a-z, got {first:?}"
                );
                for c in slug.chars() {
                    prop_assert!(
                        c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-',
                        "slug contains invalid char {c:?}"
                    );
                }
            }
        }

        #[test]
        fn code_help_some_for_every_registered_code() {
            // Every code in ALL must return a non-empty, non-Unknown help string.
            for code in super::ALL {
                let help = super::code_help(*code);
                assert!(!help.is_empty(), "empty help for {code}");
                assert!(
                    !help.contains("Unknown"),
                    "registered code {code} got fallback Unknown help"
                );
            }
        }

        #[test]
        fn memory_codes_601_to_605_are_memory_category() {
            for code in [
                super::NIKA_601,
                super::NIKA_602,
                super::NIKA_603,
                super::NIKA_604,
                super::NIKA_605,
            ] {
                assert_eq!(
                    code.category,
                    super::Category::Memory,
                    "{code} must be Category::Memory"
                );
                assert!(
                    code.num >= 601 && code.num <= 605,
                    "{code} num must be 601..=605 sub-allocation"
                );
            }
        }

        /// ADR-131 · #1441 · every resident wire code the job door emits is
        /// taught, with a meaning and a fix; a word that is no code is not.
        #[test]
        fn resident_codes_are_taught_with_a_fix() {
            for code in [
                "snapshot_tampered",
                "malformed_snapshot",
                "malformed_snapshot_digest",
                "malformed_snapshot_hex",
                "unsupported_snapshot_version",
                "snapshot_unit_count_limit",
                "admission_refused",
                "not_found",
                "invalid_job_owner",
                "invalid_job_labels",
                "invalid_job_query",
                "invalid_job_cursor",
                "invalid_schedule_trigger",
                "schedule_declared_by_project",
                "owner_queue_full",
            ] {
                let text = super::resident_help(code);
                assert!(text.is_some(), "{code} is taught");
                let text = text.unwrap_or_default();
                assert!(text.starts_with(code) && text.contains("fix:"), "{text}");
            }
            assert!(
                super::resident_help("snapshot_tampered")
                    .is_some_and(|t| t.contains("--sdk-snapshot"))
            );
            assert!(super::resident_help("NIKA-1709").is_none());
            assert!(super::resident_help("banana").is_none());
        }

        #[test]
        fn memory_codes_lookup_roundtrip() {
            for code in [
                super::NIKA_601,
                super::NIKA_602,
                super::NIKA_603,
                super::NIKA_604,
                super::NIKA_605,
            ] {
                let wire = format!("{code}");
                let back = super::lookup(&wire);
                assert_eq!(back, Some(code), "memory code roundtrip failed for {code}");
            }
        }

        #[test]
        fn access_codes_ride_the_1800_block_and_roundtrip() {
            // D-2026-08-04-N1 · the access block is 1800..=1849 and every
            // registered row is Category::Access with a distinct fix line.
            for code in [
                super::NIKA_1800,
                super::NIKA_1801,
                super::NIKA_1802,
                super::NIKA_1803,
                super::NIKA_1804,
                super::NIKA_1805,
                super::NIKA_1806,
                super::NIKA_1807,
            ] {
                assert_eq!(
                    code.category,
                    super::Category::Access,
                    "{code} must be Category::Access"
                );
                assert!(
                    code.num >= 1800 && code.num <= 1849,
                    "{code} num must be inside the 1800..=1849 block"
                );
                let wire = format!("{code}");
                let back = super::lookup(&wire);
                assert_eq!(back, Some(code), "access code roundtrip failed for {code}");
            }
            // The fix lines teach DIFFERENT gestures — a shared string
            // would mean a copy-paste arm (mutation bait).
            let helps = [
                super::code_help(super::NIKA_1800),
                super::code_help(super::NIKA_1801),
                super::code_help(super::NIKA_1802),
                super::code_help(super::NIKA_1806),
            ];
            for (i, a) in helps.iter().enumerate() {
                for b in &helps[i + 1..] {
                    assert_ne!(a, b, "access help arms must stay distinct");
                }
            }
        }
    }
}
