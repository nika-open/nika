// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Infer-grade harness access (P4) — deliberately separate from ACP.
//!
//! An ACP speaker proves an agentic loop, not a one-shot inference
//! contract. This module has one admitted adapter: `codex exec --json`,
//! with `--output-schema` when the task needs JSON Schema. The accepted
//! path runs under a measured pre-execution empty-tools profile
//! (`tool_free`), is one turn, still rejects every implicit tool item
//! (defense in depth, never the source of the guarantee), and records only
//! the requested model identity. Numeric usage is parsed from the terminal
//! `turn.completed` event as protocol evidence and never leaves this
//! module.
//!
//! Admission ([`meet_infer_grade`]) reads the static row; execution
//! re-attests the binary at spawn (#1253): `codex --version` must name the
//! product and sit inside `CODEX_VERSION_PIN` and on a minor where the
//! empty-tools profile was measured, and `codex <profile> features list`
//! must show every disabled feature effectively off, before any prompt is
//! written to its stdin. A minor whose profile carries a model catalog has
//! the catalog in effect read back the same way (`catalog`). PATH presence
//! admits a seat, it never proves one — a shim that only speaks the event
//! shape is refused here, not believed.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use std::io::Write as _;

use serde_json::Value;
use tokio::io::AsyncWriteExt;

pub(crate) mod catalog;
mod route;
mod strict_schema;
pub(crate) mod tool_free;

pub use route::{codex_native_refusal, codex_preflight_sync};

const DEFAULT_TIMEOUT: Duration = Duration::from_secs(300);
const MAX_EVENT_BYTES: usize = 8 * 1024 * 1024;

/// The accepted `codex --version` range. 0.149 is the release the
/// `exec --json` flag shape was proven against (2026-08-25 · the registry's
/// current release that day); an older CLI lacks `--ephemeral`,
/// `--ignore-user-config` and `--ignore-rules`. A new major is a new dialect.
const CODEX_VERSION_PIN: crate::probe::VersionPin = crate::probe::VersionPin::new((0, 149), 0);
/// The product token the real CLI prints (`codex-cli 0.153.4`). A shim
/// answering a bare number is not the seat it claims to be.
const CODEX_PRODUCT: &str = "codex-cli";
/// Combined stdout + stderr a version probe may print.
const MAX_PROBE_BYTES: usize = 64 * 1024;

/// Structured-output strength an `infer:` task needs or a seat proves.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[non_exhaustive]
pub enum StructuredOutputGrade {
    /// Free-form text.
    Text,
    /// A JSON value without a supplied schema.
    Json,
    /// The supplied JSON Schema is enforced by the harness.
    JsonSchema,
}

impl StructuredOutputGrade {
    /// Stable teaching string used in refusal witnesses.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Json => "json",
            Self::JsonSchema => "json_schema",
        }
    }
}

/// Evidence recorded for an infer-grade adapter row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct InferGradeAttestation {
    /// One request gets one terminal answer. Claude Code may take more turns to repair a typed
    /// one (`--json-schema`), with no tool to call.
    pub single_turn: bool,
    /// Tool-bearing event items fail the call.
    pub no_implicit_tools: bool,
    /// Highest structured-output level proved by the adapter.
    pub structured_output: StructuredOutputGrade,
    /// The requested model identity is observable at command construction.
    pub model_identity_observable: bool,
    /// The hermetic proof that backs this row.
    pub proof: &'static str,
}

impl InferGradeAttestation {
    const fn codex_exec() -> Self {
        Self {
            single_turn: true,
            no_implicit_tools: true,
            structured_output: StructuredOutputGrade::JsonSchema,
            model_identity_observable: true,
            proof: "measured codex-cli 0.160.1 and 0.162.1 pre-execution empty-tools profile (no command, web or file tool ran; code-mode exec refused at the router) · measured codex-cli 0.174.0, 0.178.0 and 0.179.0 profile with its model catalog made neutral (no tool shown, none routed) · spawn-time --version identity on a measured minor · effective features list · scripted fake codex · one turn · tool-event refusal · schema argv · terminal usage",
        }
    }

    pub(crate) fn failed(self, need: StructuredOutputGrade) -> Vec<&'static str> {
        let mut failed = Vec::new();
        if !self.single_turn {
            failed.push("single_turn");
        }
        if !self.no_implicit_tools {
            failed.push("no_implicit_tools");
        }
        if self.structured_output < need {
            failed.push("structured_output");
        }
        if !self.model_identity_observable {
            failed.push("model_identity");
        }
        failed
    }
}

/// An infer-grade meet refusal.
#[derive(Debug, thiserror::Error, miette::Diagnostic)]
#[non_exhaustive]
pub enum InferGradeError {
    /// The row has no proof or misses a required conjunct.
    #[error("{witness}")]
    Refused {
        /// Complete teaching witness.
        witness: String,
    },
    /// The one-shot child could not be executed.
    #[error("infer-grade seat `{seat}` failed: {detail}")]
    Execution {
        /// Seat id.
        seat: &'static str,
        /// Spawn, timeout, exit, or JSONL detail.
        detail: String,
    },
    /// An attestation probe started and did not answer inside the probe deadline: the
    /// answer is unknown, never a refusal (NIK-385). The `infer:` verb reports it as the
    /// transient session class (`NIKA-1804`), so a task's `retry:` replays it.
    #[error("infer-grade seat `{seat}`: {detail}")]
    Unanswered {
        /// Seat id.
        seat: &'static str,
        /// The probe and the deadline it missed.
        detail: String,
    },
    /// The application stopped at the turn limit of the call before a typed answer was
    /// complete (#2576). No tool could run, so nothing happened: the `infer:` verb reports it as
    /// a transient failed turn, which a task's `retry:` replays.
    #[error("infer-grade seat `{seat}`: {detail}")]
    Unfinished {
        /// Seat id.
        seat: &'static str,
        /// The limit the typed answer did not fit in.
        detail: String,
    },
}

impl InferGradeError {
    /// The refusal/execution witness.
    #[must_use]
    pub fn witness(&self) -> &str {
        match self {
            Self::Refused { witness } => witness,
            Self::Execution { detail, .. }
            | Self::Unanswered { detail, .. }
            | Self::Unfinished { detail, .. } => detail,
        }
    }
}

impl nika_error::traits::NikaErrorCode for InferGradeError {
    fn nika_code(&self) -> nika_error::codes::NikaCode {
        match self {
            Self::Refused { .. } => nika_error::codes::NIKA_1800,
            Self::Execution { .. } => nika_error::codes::NIKA_430,
            Self::Unanswered { .. } | Self::Unfinished { .. } => nika_error::codes::NIKA_1804,
        }
    }

    /// An unanswered attestation and a typed answer out of turns may heal on retry: a refusal or
    /// a failed child never does.
    fn is_transient(&self) -> bool {
        matches!(self, Self::Unanswered { .. } | Self::Unfinished { .. })
    }
}

/// Run input for a seated one-shot.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct HarnessInferRequest {
    /// User prompt.
    pub prompt: String,
    /// Optional system instruction, wrapped into the single prompt.
    pub system: Option<String>,
    /// Author-requested `provider/model`, recorded but never presented as
    /// the responding model.
    pub requested_model: String,
    /// Optional JSON Schema.
    pub schema: Option<Value>,
    /// Task deadline.
    pub timeout: Option<Duration>,
    /// An explicit native reasoning effort: forwarded exactly by an ACP completion and by a
    /// direct one-shot whose CLI takes an effort flag
    /// ([`nika_types::access::HarnessRuntime::one_shot_effort`]), refused by one whose CLI takes
    /// none — never dropped.
    pub effort: Option<String>,
}

impl HarnessInferRequest {
    /// Construct a plain-text request.
    #[must_use]
    pub fn new(prompt: impl Into<String>, requested_model: impl Into<String>) -> Self {
        Self {
            prompt: prompt.into(),
            system: None,
            requested_model: requested_model.into(),
            schema: None,
            timeout: None,
            effort: None,
        }
    }

    /// Ask for an exact native reasoning effort.
    #[must_use]
    pub fn with_effort(mut self, effort: Option<String>) -> Self {
        self.effort = effort;
        self
    }

    /// Add the optional system instruction.
    #[must_use]
    pub fn with_system(mut self, system: Option<String>) -> Self {
        self.system = system;
        self
    }

    /// Add the structured-output contract.
    #[must_use]
    pub fn with_schema(mut self, schema: Option<Value>) -> Self {
        self.schema = schema;
        self
    }

    /// Add the task deadline.
    #[must_use]
    pub fn with_timeout(mut self, timeout: Option<Duration>) -> Self {
        self.timeout = timeout;
        self
    }
}

/// Successful one-shot result. There are intentionally no token or price
/// fields: subscription quota is not a fabricated numeric meter.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct HarnessInferOutcome {
    /// Final assistant text (JSON text when a schema was supplied).
    pub output: String,
    /// Requested identity copied from the request.
    pub requested_model: String,
    /// A terminal usage object was parsed. Its numbers stay private.
    pub usage_observed: bool,
    /// The `MAJOR.MINOR` the seat's own `--version` answered at spawn — the
    /// runtime attestation the receipt can carry, never the static row.
    pub attested_version: (u32, u32),
    /// The responding model the CLI itself named (`modelUsage` · `assistant.message.model`),
    /// when it named exactly one; absent stays absent (never copied from the request).
    pub observed_model: Option<String>,
    /// The flag the one-shot carried the requested effort with (`model_reasoning_effort`,
    /// `--effort`, `--reasoning-effort`), when it carried one: what the adapter sent, never a
    /// read-back (a one-shot reports no effort in effect).
    pub effort_option: Option<String>,
    /// The effort value sent beside [`Self::effort_option`], exactly as requested.
    pub transmitted_effort: Option<String>,
}

/// The one-shot effort `seat` carries `level` with, or the refusal before the seat is spawned:
/// a seat whose one-shot takes no effort, or a level outside the closed list its CLI documents
/// (#2372).
pub(crate) fn one_shot_effort(
    seat: &str,
    level: &str,
) -> Result<nika_types::access::OneShotEffort, InferGradeError> {
    let Some(effort) =
        nika_types::access::HarnessRuntime::lookup(seat).and_then(|row| row.one_shot_effort)
    else {
        return Err(refused(format!(
            "reasoning effort `{}` cannot ride this direct one-shot: its command carries no \
             effort flag; nothing was sent",
            crate::quote::quoted(level)
        )));
    };
    if !effort.takes(level) {
        return Err(refused(format!(
            "reasoning effort `{}` is not a level the `{seat}` one-shot takes ({}, as {} \
             documents it); nothing was sent",
            crate::quote::quoted(level),
            effort.levels_line(),
            effort.measured
        )));
    }
    Ok(effort)
}

/// The refusal of an effort on a CLI older than the first version measured to take its flag:
/// its spawn-time `--version` answered `version`, before any prompt (#2372).
pub(crate) fn effort_version(
    effort: &nika_types::access::OneShotEffort,
    seat: &str,
    version: (u32, u32, u32),
) -> Result<(), InferGradeError> {
    if effort.carried_on(version) {
        return Ok(());
    }
    let (major, minor, patch) = version;
    let (since_major, since_minor, since_patch) = effort.since;
    Err(refused(format!(
        "the `{seat}` one-shot answered {major}.{minor}.{patch}, older than \
         {since_major}.{since_minor}.{since_patch}, the first version measured to take `{}` \
         ({}): update it, or drop the effort; nothing was sent",
        effort.flag, effort.measured
    )))
}

/// The codex config key a one-shot sets the effort through (`codex exec -c <key>=<level>`).
const CODEX_EFFORT_KEY: &str = "model_reasoning_effort";

/// The only admitted P4 adapter.
#[derive(Debug, Clone)]
struct CodexExec {
    command: PathBuf,
    /// Whether the host program may start (`NIKA_HARNESS_HOSTS`, read at construction).
    hosts: crate::hosts::Hosts,
}

impl Default for CodexExec {
    fn default() -> Self {
        Self {
            command: PathBuf::from("codex"),
            hosts: crate::hosts::Hosts::from_env(),
        }
    }
}

impl CodexExec {
    /// Construct the production adapter.
    #[must_use]
    fn new() -> Self {
        Self::default()
    }

    /// Construct against an explicit binary path for the hermetic proof; the
    /// script itself is still named `codex` in that fixture, so the test
    /// starts its own stub whatever the host switch says.
    #[cfg(test)]
    #[must_use]
    fn with_command(command: impl Into<PathBuf>) -> Self {
        Self {
            command: command.into(),
            hosts: crate::hosts::Hosts::Start,
        }
    }

    /// The host switch before `codex` starts: with hosts off it is absent, refused as a
    /// binary that cannot be spawned is, and nothing starts.
    fn admit(&self, what: &str) -> Result<(), InferGradeError> {
        self.hosts
            .admit(&self.command)
            .map_err(|refusal| execution(format!("cannot spawn `{what}`: {refusal}")))
    }

    fn attestation(&self) -> InferGradeAttestation {
        let _ = self;
        InferGradeAttestation::codex_exec()
    }

    /// Re-attest the binary at spawn (#1253). `<command> --version` runs with
    /// the same composed env as the one-shot, a null stdin, a bounded answer
    /// and a deadline; the answer is judged by [`judge_identity`], then the
    /// version must be a minor where [`tool_free`] was measured, and the
    /// profile's effective feature states are read back from the same
    /// binary. A minor whose profile carries a model catalog is handed it
    /// under `control`, and the catalog in effect is read back too. Nothing
    /// of the request reaches the child before this passes.
    async fn probe_identity(&self, control: &Path) -> Result<Attested, InferGradeError> {
        let (_, answer) = self.answer(&["--version".to_owned()], "--version").await?;
        let version = judge_identity(&self.command, &answer)?;
        let profile = tool_free::admit_version(version)?;
        let mut args = tool_free::args();
        args.extend(["features".to_owned(), "list".to_owned()]);
        let (success, listing) = self.answer(&args, "features list").await?;
        if !success {
            return Err(refused(format!(
                "spawn-time attestation of `{}`: the empty-tools profile was refused by \
                 `features list` ({:?}); no prompt is sent",
                self.command.display(),
                crate::quote::quoted_first_line(&listing)
            )));
        }
        tool_free::judge_features_on(&listing, profile)?;
        let catalog = match profile {
            tool_free::Profile::Flags => None,
            tool_free::Profile::FlagsAndCatalog => Some(catalog::hand_over(self, control).await?),
        };
        Ok(Attested {
            version,
            profile,
            catalog,
        })
    }

    /// One bounded, prompt-free probe of the binary: exit success and the
    /// combined stdout + stderr.
    async fn answer(&self, args: &[String], what: &str) -> Result<(bool, String), InferGradeError> {
        let output = self.probe(args, what, MAX_PROBE_BYTES).await?;
        Ok((
            output.status.success(),
            format!(
                "{}\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            ),
        ))
    }

    /// One bounded, prompt-free run of the binary: the composed env, a
    /// null stdin, a deadline, and at most `most` bytes on each stream.
    async fn probe(
        &self,
        args: &[String],
        what: &str,
        most: usize,
    ) -> Result<std::process::Output, InferGradeError> {
        self.admit(&format!("{} {what}", self.command.display()))?;
        let child = tokio::process::Command::new(&self.command)
            .args(args)
            .env_clear()
            .envs(codex_env())
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| {
                execution(format!(
                    "cannot spawn `{} {what}`: {e}",
                    self.command.display()
                ))
            })?;
        let output = tokio::time::timeout(crate::probe::deadline(), child.wait_with_output())
            .await
            .map_err(|_| InferGradeError::Unanswered {
                seat: "codex",
                detail: format!(
                    "spawn-time attestation of `{}`: `{what}` did not answer in {}s; {}",
                    self.command.display(),
                    crate::probe::deadline().as_secs(),
                    crate::probe::DEADLINE_REMEDY
                ),
            })?
            .map_err(|e| execution(format!("{what} probe wait: {e}")))?;
        if output.stdout.len() > most || output.stderr.len() > most {
            return Err(refused(format!(
                "spawn-time attestation of `{}`: `{what}` printed more than {most} bytes",
                self.command.display()
            )));
        }
        Ok(output)
    }

    async fn run(
        &self,
        request: HarnessInferRequest,
    ) -> Result<HarnessInferOutcome, InferGradeError> {
        // What the profile hands the seat sits beside its working directory,
        // never in it.
        let control = control_dir()?;
        let attested = self.probe_identity(control.path()).await?;
        let model = codex_model_arg(&request.requested_model);
        attested.admit_model(model)?;
        let scratch = crate::scratch::private("nika-infer-", None)
            .map_err(|e| execution(format!("scratch dir: {e}")))?;
        // The seat takes a strict response format only: every property required, every listed
        // object closed (#2451). Its answer comes back judged against the authored schema.
        let sent = request.schema.as_ref().map(strict_schema::for_codex);
        let schema_path = write_schema(scratch.path(), sent.as_ref())?;
        self.admit(&self.command.display().to_string())?;
        let mut command = tokio::process::Command::new(&self.command);
        command
            .arg("exec")
            .arg("--json")
            .arg("--ephemeral")
            .arg("--ignore-user-config")
            .arg("--ignore-rules")
            .arg("--sandbox")
            .arg("read-only")
            .arg("--skip-git-repo-check")
            .arg("--color")
            .arg("never")
            .args(tool_free::args());
        if let Some(handed) = attested.catalog.as_ref() {
            command.arg("-c").arg(handed.arg());
        }
        command.arg("-C").arg(scratch.path());
        if let Some(model) = model {
            command.arg("--model").arg(model);
        }
        let effort = attested.effort(request.effort.as_deref())?;
        if let Some(effort) = effort {
            command
                .arg("-c")
                .arg(format!("{CODEX_EFFORT_KEY}=\"{effort}\""));
        }
        if let Some(path) = schema_path.as_deref() {
            command.arg("--output-schema").arg(path);
        }
        command
            .arg("-")
            .env_clear()
            .envs(codex_env())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);

        let mut child = command
            .spawn()
            .map_err(|e| execution(format!("cannot spawn `{}`: {e}", self.command.display())))?;
        hand_prompt(&mut child, &render_prompt(&request)).await?;

        let timeout = request.timeout.unwrap_or(DEFAULT_TIMEOUT);
        let output = tokio::time::timeout(timeout, child.wait_with_output())
            .await
            .map_err(|_| execution(format!("timed out after {} ms", timeout.as_millis())))?
            .map_err(|e| execution(format!("wait: {e}")))?;
        if output.stdout.len() > MAX_EVENT_BYTES || output.stderr.len() > MAX_EVENT_BYTES {
            return Err(execution("event stream exceeded 8 MiB".to_owned()));
        }
        if !output.status.success() {
            return Err(failed_exit(&output));
        }
        let observed = parse_events(&output.stdout, attested.profile)?;
        let transmitted_effort = effort.map(str::to_owned);
        let answer = match request.schema.as_ref() {
            Some(schema) => strict_schema::restored(&observed.final_text, schema),
            None => observed.final_text,
        };
        Ok(HarnessInferOutcome {
            output: answer,
            requested_model: request.requested_model,
            usage_observed: true,
            attested_version: attested.version,
            observed_model: None,
            effort_option: transmitted_effort
                .as_ref()
                .map(|_| CODEX_EFFORT_KEY.to_owned()),
            transmitted_effort,
        })
    }
}

/// Write `prompt` to the child's stdin and close it, so the seat reads one whole prompt.
async fn hand_prompt(
    child: &mut tokio::process::Child,
    prompt: &str,
) -> Result<(), InferGradeError> {
    let mut stdin = child
        .stdin
        .take()
        .ok_or_else(|| execution("spawned without stdin".to_owned()))?;
    stdin
        .write_all(prompt.as_bytes())
        .await
        .map_err(|e| execution(format!("stdin: {e}")))?;
    stdin
        .shutdown()
        .await
        .map_err(|e| execution(format!("stdin close: {e}")))
}

/// The failure of a `codex exec` that exited non-zero. The seat's OWN refusal is the witness:
/// in `--json` mode codex writes it on stdout (measured on 0.118.7: « The 'gpt-4o-mini' model is
/// not supported when using Codex with a `ChatGPT` account » rode a 400 the run rendered as
/// `exited 1 · `). A `turn.failed` is the end of the turn and speaks alone; an `error` event may
/// be a hitch the turn passed (« Reconnecting... 1/5 »), so the last error of stderr, and what
/// follows it there, comes before it. Stderr may also hold a warning that has nothing to do with
/// the failure (0.178.0 prints one about approvals on every run, #2451), so it is quoted whole
/// only when nothing names an error.
fn failed_exit(output: &std::process::Output) -> InferGradeError {
    use crate::quote::quoted;
    let stderr = String::from_utf8_lossy(&output.stderr);
    let said = stderr.trim();
    let lines: Vec<&str> = said.lines().collect();
    let last = lines.iter().rposition(|line| names_an_error(line));
    let error = (last.and_then(|at| lines.get(at..))).map(|from| quoted(&from.join("\n")));
    let witness = match (refusal_from_events(&output.stdout), error) {
        (Some((event, false)), Some(error)) => format!("{error} · {}", quoted(&event)),
        (Some((event, _)), _) => quoted(&event),
        (None, Some(error)) => error,
        (None, None) => quoted(said),
    };
    execution(format!("codex exec exited {} · {witness}", output.status))
}

/// Whether a line of stderr is an error of the application: a log line at that level, or one that
/// opens with the word.
fn names_an_error(line: &str) -> bool {
    line.contains("ERROR")
        || (line.trim_start().get(..6)).is_some_and(|word| word.eq_ignore_ascii_case("error:"))
}

/// What the spawn-time attestation established: the version, the form of
/// the profile measured on it, and the catalog handed over when that form
/// carries one.
struct Attested {
    version: (u32, u32),
    profile: tool_free::Profile,
    catalog: Option<catalog::Handed>,
}

impl Attested {
    /// The level the one-shot carries (#2372): a documented level, on a minor measured to take
    /// the effort key, set through `-c` as a TOML string; `None` when none was asked.
    fn effort<'a>(&self, level: Option<&'a str>) -> Result<Option<&'a str>, InferGradeError> {
        let Some(level) = level else {
            return Ok(None);
        };
        let carried = one_shot_effort("codex", level)?;
        effort_version(&carried, "codex", (self.version.0, self.version.1, 0))?;
        Ok(Some(level))
    }

    /// A model the catalog handed to the seat does not list would run on
    /// an entry nobody read back: it is refused before the prompt. A
    /// profile with no catalog, or a request that names no Codex model,
    /// has nothing to refuse here.
    fn admit_model(&self, model: Option<&str>) -> Result<(), InferGradeError> {
        let Some(handed) = self.catalog.as_ref() else {
            return Ok(());
        };
        match model.filter(|slug| !handed.lists(slug)) {
            None => Ok(()),
            Some(model) => Err(refused(format!(
                "codex-cli {}.{}: the model `{model}` is not in the catalog handed to the \
                 seat, so what it would be shown was not read back; no prompt is sent; no \
                 provider fallback",
                self.version.0, self.version.1
            ))),
        }
    }
}

/// The directory that holds what a profile hands the seat, open to its
/// owner alone (0700).
fn control_dir() -> Result<tempfile::TempDir, InferGradeError> {
    crate::scratch::private("nika-codex-", None).map_err(|e| execution(format!("control dir: {e}")))
}

/// The admitted one-shot adapters: `codex exec --json` (the P4 original) and the CLIs
/// `oneshot.rs` measured (Claude Code · Grok Build · GitHub Copilot CLI).
#[derive(Debug, Clone)]
enum Adapter {
    Codex(CodexExec),
    OneShot(crate::oneshot::OneShotExec),
}

impl Adapter {
    fn attestation(&self) -> InferGradeAttestation {
        match self {
            Self::Codex(codex) => codex.attestation(),
            Self::OneShot(seat) => seat.cli().attestation(),
        }
    }

    /// The adapter a seat id names, or nothing (an ACP-only seat is never infer-grade).
    fn for_seat(seat: &str) -> Option<Self> {
        use crate::oneshot::{Cli, OneShotExec};
        match seat {
            "codex" => Some(Self::Codex(CodexExec::new())),
            "claude-code" => Some(Self::OneShot(OneShotExec::new(Cli::Claude))),
            "grok-build" => Some(Self::OneShot(OneShotExec::new(Cli::Grok))),
            "copilot" => Some(Self::OneShot(OneShotExec::new(Cli::Copilot))),
            _ => None,
        }
    }
}

/// A seat returned only after all four infer-grade conjuncts pass.
#[derive(Debug, Clone)]
pub struct InferGradeSeat {
    adapter: Adapter,
    attestation: InferGradeAttestation,
}

impl InferGradeSeat {
    /// Evidence that admitted the seat.
    #[must_use]
    pub const fn attestation(&self) -> InferGradeAttestation {
        self.attestation
    }

    /// The model name this one-shot hands the application for `requested` (`provider/name`), or
    /// `None` when it hands none: the application then answers with a default of its own.
    #[must_use]
    pub fn model_sent<'m>(&self, requested: &'m str) -> Option<&'m str> {
        match &self.adapter {
            Adapter::Codex(_) => codex_model_arg(requested),
            Adapter::OneShot(one_shot) => crate::oneshot::model_arg(one_shot.cli(), requested),
        }
    }

    const fn seat(&self) -> &'static str {
        match &self.adapter {
            Adapter::Codex(_) => "codex",
            Adapter::OneShot(one_shot) => one_shot.cli().seat(),
        }
    }

    /// What to write to ask this seat over ACP, for a run its direct one-shot just refused. The
    /// attestation a run makes before its prompt is made again: `None` unless it refuses the
    /// application installed here, whatever is asked of it, and an `infer:` over ACP admits the
    /// adapter installed beside it. `None` too when they do not answer `within`.
    pub async fn way_out(&self, within: Duration) -> Option<String> {
        let refused = async {
            let attested = match &self.adapter {
                Adapter::Codex(codex) => match control_dir() {
                    Ok(control) => codex.probe_identity(control.path()).await.map(|_| ()),
                    Err(unread) => Err(unread),
                },
                Adapter::OneShot(one_shot) => one_shot.probe_identity().await.map(|_| ()),
            };
            matches!(attested, Err(InferGradeError::Refused { .. }))
        };
        let named = crate::way_out::here(self.seat(), refused);
        tokio::time::timeout(within, named).await.ok().flatten()
    }

    /// Execute the admitted one-shot.
    ///
    /// # Errors
    ///
    /// The child cannot execute, violates the one-turn/tool-free contract,
    /// or omits its terminal answer or usage evidence.
    pub async fn run(
        &self,
        request: HarnessInferRequest,
    ) -> Result<HarnessInferOutcome, InferGradeError> {
        // #2372 · an effort rides the one-shot whose CLI takes an effort flag, refused here
        // for one whose CLI takes none: never dropped.
        if let Some(effort) = &request.effort {
            one_shot_effort(self.seat(), effort)?;
        }
        match &self.adapter {
            Adapter::Codex(codex) => codex.run(request).await,
            Adapter::OneShot(seat) => seat.run(request).await,
        }
    }
}

/// Meet one named seat against a task need.
///
/// # Errors
///
/// The seat has no infer-grade attestation or a conjunct is insufficient.
pub fn meet_infer_grade(
    seat: &str,
    need: StructuredOutputGrade,
) -> Result<InferGradeSeat, InferGradeError> {
    let Some(adapter) = Adapter::for_seat(seat) else {
        return Err(unattested(seat, need));
    };
    meet_with_adapter(seat, need, adapter)
}
fn meet_with_adapter(
    seat: &str,
    need: StructuredOutputGrade,
    adapter: Adapter,
) -> Result<InferGradeSeat, InferGradeError> {
    let attestation = adapter.attestation();
    let failed = attestation.failed(need);
    if !failed.is_empty() {
        return Err(InferGradeError::Refused {
            witness: format!(
                "seat `{seat}` is not infer-grade for {}: failed {}",
                need.as_str(),
                failed.join(" ∧ ")
            ),
        });
    }
    Ok(InferGradeSeat {
        adapter,
        attestation,
    })
}

/// A seat with no one-shot command at all (an `agent:` seat): refused, whatever the need, in the
/// sentence the plan speaks for it (#2453), which says what to do instead, then the proof it
/// lacks: every conjunct of the infer grade, unproven. The witness is a contract an agent and a
/// test read for the missing proof.
fn unattested(seat: &str, need: StructuredOutputGrade) -> InferGradeError {
    InferGradeError::Refused {
        witness: format!(
            "seat `{seat}` is not infer-grade for a one-shot infer: (pin it for agent: only) · \
             unproven: single_turn, no_implicit_tools, structured_output ≥ {}, model_identity",
            need.as_str()
        ),
    }
}

fn execution(detail: String) -> InferGradeError {
    InferGradeError::Execution {
        seat: "codex",
        detail,
    }
}

fn refused(witness: String) -> InferGradeError {
    InferGradeError::Refused { witness }
}

/// The pure half of the spawn-time attestation: the answer must carry a
/// version inside `CODEX_VERSION_PIN` AND name `CODEX_PRODUCT` — the
/// same two-sided judgement the ACP handshake applies to `agentInfo.name`
/// and `agentInfo.version`, read off `--version` because `codex exec` has
/// no initialize.
fn judge_identity(command: &Path, answer: &str) -> Result<(u32, u32), InferGradeError> {
    let seen = crate::probe::judge_version("codex", answer, &CODEX_VERSION_PIN).map_err(|e| {
        refused(format!(
            "spawn-time attestation of `{}`: {e}",
            command.display()
        ))
    })?;
    if !answer.lines().any(|line| line.contains(CODEX_PRODUCT)) {
        return Err(refused(format!(
            "spawn-time attestation of `{}`: `--version` answered {}.{} without naming \
             `{CODEX_PRODUCT}` ({:?}) — this binary is not the seat it claims to be",
            command.display(),
            seen.0,
            seen.1,
            crate::quote::quoted_first_line(answer)
        )));
    }
    Ok(seen)
}

/// The schema lands private to the seat (0600 · #1253): the scratch dir is
/// `$TMPDIR`, which a shared Linux `/tmp` makes world-readable.
fn write_schema(dir: &Path, schema: Option<&Value>) -> Result<Option<PathBuf>, InferGradeError> {
    let Some(schema) = schema else {
        return Ok(None);
    };
    let path = dir.join("output-schema.json");
    let bytes = serde_json::to_vec(schema)
        .map_err(|e| execution(format!("output schema serialization: {e}")))?;
    write_private(&path, &bytes, "output schema")?;
    Ok(Some(path))
}

/// A new file only the seat's owner can read (0600): what the run hands
/// the seat never widens to the other accounts of the machine.
fn write_private(path: &Path, bytes: &[u8], what: &str) -> Result<(), InferGradeError> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options
        .open(path)
        .map_err(|e| execution(format!("{what} write: {e}")))?;
    file.write_all(bytes)
        .map_err(|e| execution(format!("{what} write: {e}")))
}

/// The seat's refusal text from its JSONL stdout — the LAST `error`
/// event's message (or `turn.failed`'s), with the backend's nested JSON
/// unwrapped to its `error.message` when it parses; `None` when no
/// event carried one. Beside it, whether the turn failed on it.
fn refusal_from_events(stdout: &[u8]) -> Option<(String, bool)> {
    let text = std::str::from_utf8(stdout).ok()?;
    let mut last = None;
    for line in text.lines().filter(|line| !line.trim().is_empty()) {
        let Ok(event) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        let kind = event.get("type").and_then(Value::as_str);
        let message = match kind {
            Some("error") => event.get("message").and_then(Value::as_str),
            Some("turn.failed") => event
                .get("error")
                .and_then(|error| error.get("message"))
                .and_then(Value::as_str),
            _ => None,
        };
        if let Some(message) = message {
            last = Some((unwrap_nested_message(message), kind == Some("turn.failed")));
        }
    }
    last
}

fn unwrap_nested_message(message: &str) -> String {
    serde_json::from_str::<Value>(message)
        .ok()
        .and_then(|nested| {
            nested
                .get("error")
                .and_then(|error| error.get("message"))
                .and_then(Value::as_str)
                .map(str::to_owned)
        })
        .unwrap_or_else(|| message.to_owned())
}

fn codex_env() -> BTreeMap<String, String> {
    let parent = crate::spawn::process_parent();
    crate::compose_env(&parent, &["CODEX_HOME".to_owned()])
}

fn codex_model_arg(requested: &str) -> Option<&str> {
    requested
        .split_once('/')
        .and_then(|(provider, model)| (provider == "openai").then_some(model))
}

fn render_prompt(request: &HarnessInferRequest) -> String {
    match request.system.as_deref() {
        Some(system) => format!(
            "<nika-system>\n{system}\n</nika-system>\n<nika-user>\n{}\n</nika-user>\n",
            request.prompt
        ),
        None => format!("{}\n", request.prompt),
    }
}

struct Observed {
    final_text: String,
}

fn parse_events(bytes: &[u8], profile: tool_free::Profile) -> Result<Observed, InferGradeError> {
    let text =
        std::str::from_utf8(bytes).map_err(|e| execution(format!("stdout is not utf-8: {e}")))?;
    let mut turns_started = 0_u32;
    let mut turns_completed = 0_u32;
    let mut usage_seen = false;
    let mut final_text = None;
    let mut terminal_seen = false;
    for (index, line) in text
        .lines()
        .filter(|line| !line.trim().is_empty())
        .enumerate()
    {
        let event: Value = serde_json::from_str(line)
            .map_err(|e| execution(format!("JSONL line {}: {e}", index + 1)))?;
        if terminal_seen {
            return Err(InferGradeError::Refused {
                witness: format!(
                    "codex infer-grade run emitted JSONL after terminal turn.completed at line {}",
                    index + 1
                ),
            });
        }
        match event.get("type").and_then(Value::as_str) {
            Some("thread.started") => {}
            Some("turn.started") => turns_started = turns_started.saturating_add(1),
            Some("turn.completed") => {
                turns_completed = turns_completed.saturating_add(1);
                usage_seen |= read_terminal_usage(&event)?;
                terminal_seen = true;
            }
            Some("item.started" | "item.completed") => {
                let item = event
                    .get("item")
                    .and_then(Value::as_object)
                    .ok_or_else(|| {
                        execution(format!("JSONL line {}: item object absent", index + 1))
                    })?;
                let kind = item
                    .get("type")
                    .and_then(Value::as_str)
                    .unwrap_or("unknown");
                match kind {
                    "agent_message" => {
                        if event.get("type").and_then(Value::as_str) == Some("item.completed") {
                            final_text =
                                item.get("text").and_then(Value::as_str).map(str::to_owned);
                        }
                    }
                    "reasoning" => {}
                    // The disabled code-mode host announces that it fails
                    // closed; only that exact notice is accepted, and only
                    // where the profile leaves a model in code mode.
                    "error" if code_mode_notice(item) && profile.accepts_code_mode_notice() => {}
                    "error" if code_mode_notice(item) => {
                        return Err(InferGradeError::Refused {
                            witness: "codex infer-grade run announced code mode: the model \
                                      catalog handed to the seat was not in effect, so its \
                                      answer is not kept"
                                .to_owned(),
                        });
                    }
                    other => {
                        return Err(InferGradeError::Refused {
                            witness: format!(
                                "codex infer-grade run emitted implicit tool item `{}`",
                                crate::quote::quoted(other)
                            ),
                        });
                    }
                }
            }
            Some(other) => {
                return Err(InferGradeError::Refused {
                    witness: format!(
                        "codex infer-grade run emitted unrecognized event `{}`",
                        crate::quote::quoted(other)
                    ),
                });
            }
            None => return Err(execution(format!("JSONL line {}: type absent", index + 1))),
        }
    }
    if turns_started != 1 || turns_completed != 1 {
        return Err(InferGradeError::Refused {
            witness: format!(
                "codex infer-grade run violated single_turn: started={turns_started} completed={turns_completed}"
            ),
        });
    }
    if !usage_seen {
        return Err(execution(
            "turn.completed omitted its usage object".to_owned(),
        ));
    }
    let final_text =
        final_text.ok_or_else(|| execution("terminal agent_message absent".to_owned()))?;
    Ok(Observed { final_text })
}

/// Whether `item` is the startup notice of a disabled code-mode host.
fn code_mode_notice(item: &serde_json::Map<String, Value>) -> bool {
    item.get("message")
        .and_then(Value::as_str)
        .is_some_and(|m| m.starts_with(tool_free::CODE_MODE_FAIL_CLOSED))
}

fn read_terminal_usage(event: &Value) -> Result<bool, InferGradeError> {
    let usage = event
        .get("usage")
        .and_then(Value::as_object)
        .ok_or_else(|| execution("turn.completed usage is not an object".to_owned()))?;
    for key in ["input_tokens", "output_tokens"] {
        let value = usage
            .get(key)
            .ok_or_else(|| execution(format!("turn.completed usage.{key} is absent")))?;
        if value.as_u64().is_none() {
            return Err(execution(format!("turn.completed usage.{key} is not u64")));
        }
    }
    if let Some(value) = usage.get("cached_input_tokens")
        && value.as_u64().is_none()
    {
        return Err(execution(
            "turn.completed usage.cached_input_tokens is not u64".to_owned(),
        ));
    }
    Ok(true)
}

#[cfg(test)]
mod catalog_tests;

#[cfg(test)]
mod quote_tests;

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    /// The real CLI's `--version` answer on the measured minor and its
    /// `features list` under the empty-tools profile, scripted: every
    /// fixture below passes the spawn-time attestation with it and
    /// exercises the exec contract past it. [`scripted_codex_with`] swaps
    /// it out.
    fn version_prelude() -> String {
        prelude_listing("codex-cli 0.160.1", "false")
    }

    fn prelude_listing(version: &str, shell_tool_state: &str) -> String {
        let listing: String = tool_free::DISABLED_FEATURES
            .iter()
            .map(|feature| {
                let state = if *feature == "shell_tool" {
                    shell_tool_state
                } else {
                    "false"
                };
                format!(" '{feature}  stable  {state}'")
            })
            .collect::<Vec<_>>()
            .concat();
        format!(
            "if [ \"${{1:-}}\" = --version ]; then printf '%s\\n' '{version}'; exit 0; fi\n\
             case \" $* \" in *' features list '*) printf '%s\\n'{listing}; exit 0;; esac"
        )
    }

    pub(super) fn scripted_codex(body: &str) -> (tempfile::TempDir, PathBuf) {
        scripted_codex_with(&version_prelude(), body)
    }

    pub(super) fn scripted_codex_with(prelude: &str, body: &str) -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().expect("tempdir");
        let bin = dir.path().join("codex");
        crate::fake_program::executable(&bin, &format!("#!/bin/sh\nset -eu\n{prelude}\n{body}\n"));
        (dir, bin)
    }

    fn request() -> HarnessInferRequest {
        let mut request = HarnessInferRequest::new("classify this", "openai/gpt-5.5");
        request.schema = Some(serde_json::json!({
            "type": "object",
            "required": ["label"],
            "properties": {"label": {"type": "string"}},
            "additionalProperties": false
        }));
        request
    }

    /// #2453 · an `agent:` seat is refused for `infer:` in the plan's plain sentence that says what
    /// to do, then every conjunct it leaves unproven, whatever the grade asked.
    #[test]
    fn an_acp_only_seat_refuses_infer_in_one_plain_sentence() {
        for need in [
            StructuredOutputGrade::Text,
            StructuredOutputGrade::JsonSchema,
        ] {
            let err =
                meet_infer_grade("kimi-code", need).expect_err("ACP alone is not infer-grade");
            assert_eq!(
                err.to_string(),
                format!(
                    "seat `kimi-code` is not infer-grade for a one-shot infer: (pin it for agent: \
                     only) · unproven: single_turn, no_implicit_tools, structured_output ≥ {}, \
                     model_identity",
                    need.as_str()
                )
            );
        }
    }
    #[test]
    fn the_widened_seats_are_attested_by_their_own_measured_cli() {
        for seat in ["claude-code", "grok-build"] {
            let admitted = meet_infer_grade(seat, StructuredOutputGrade::JsonSchema)
                .unwrap_or_else(|e| panic!("{seat} proves json_schema: {e}"));
            assert!(
                admitted.attestation().proof.contains("scripted fake"),
                "{seat}"
            );
        }
        let copilot =
            meet_infer_grade("copilot", StructuredOutputGrade::Text).expect("copilot proves text");
        assert_eq!(
            copilot.attestation().structured_output,
            StructuredOutputGrade::Text
        );
        let err = meet_infer_grade("copilot", StructuredOutputGrade::JsonSchema)
            .expect_err("copilot has no schema flag");
        assert!(err.to_string().contains("structured_output"), "{err}");
    }

    #[test]
    fn the_codex_attestation_proves_all_four_conjuncts() {
        let seat =
            meet_infer_grade("codex", StructuredOutputGrade::JsonSchema).expect("codex is proved");
        let proof = seat.attestation();
        assert!(proof.single_turn);
        assert!(proof.no_implicit_tools);
        assert_eq!(proof.structured_output, StructuredOutputGrade::JsonSchema);
        assert!(proof.model_identity_observable);
        assert!(proof.proof.contains("scripted fake codex"));
        assert!(proof.proof.contains("measured codex-cli 0.160.1"));
    }

    /// The pre-execution profile is on the argv the seat actually receives,
    /// witnessed by the scripted seat itself: it refuses to answer unless
    /// every `--disable` and `-c` of the profile reached it.
    #[tokio::test]
    async fn the_exec_argv_carries_the_whole_pre_execution_profile() {
        let checks = tool_free::args()
            .chunks(2)
            .map(|pair| {
                format!(
                    "case \" $* \" in *' {} {} '*) ;; *) echo 'missing {} {}' >&2; exit 7;; esac\n",
                    pair[0], pair[1], pair[0], pair[1]
                )
            })
            .collect::<Vec<_>>()
            .concat();
        let body = format!(
            "{checks}IFS= read -r _p\n\
             printf '%s\\n' '{{\"type\":\"turn.started\"}}'\n\
             printf '%s\\n' '{{\"type\":\"item.completed\",\"item\":{{\"id\":\"item_0\",\"type\":\"error\",\"message\":\"{} Code mode will fail closed.\"}}}}'\n\
             printf '%s\\n' '{{\"type\":\"item.completed\",\"item\":{{\"id\":\"m\",\"type\":\"agent_message\",\"text\":\"ok\"}}}}'\n\
             printf '%s\\n' '{{\"type\":\"turn.completed\",\"usage\":{{\"input_tokens\":1,\"output_tokens\":1}}}}'\n",
            tool_free::CODE_MODE_FAIL_CLOSED
        );
        let (_dir, bin) = scripted_codex(&body);
        let seat = meet_with_adapter(
            "codex",
            StructuredOutputGrade::Text,
            Adapter::Codex(CodexExec::with_command(bin)),
        )
        .expect("meet");
        let out = seat
            .run(HarnessInferRequest::new("hi", "openai/gpt-5.5"))
            .await
            .expect("the profile reached the seat and its fail-closed notice is accepted");
        assert_eq!(out.output, "ok");
    }

    /// Any other `error` item is still not an answer.
    #[tokio::test]
    async fn an_error_item_other_than_the_fail_closed_notice_refuses() {
        let body = r#"
IFS= read -r _prompt
printf '%s\n' '{"type":"turn.started"}'
printf '%s\n' '{"type":"item.completed","item":{"id":"e","type":"error","message":"Code Mode is available"}}'
printf '%s\n' '{"type":"item.completed","item":{"id":"m","type":"agent_message","text":"no"}}'
printf '%s\n' '{"type":"turn.completed","usage":{"input_tokens":1,"output_tokens":1}}'
"#;
        let (_dir, bin) = scripted_codex(body);
        let seat = meet_with_adapter(
            "codex",
            StructuredOutputGrade::Text,
            Adapter::Codex(CodexExec::with_command(bin)),
        )
        .expect("meet");
        let err = seat
            .run(HarnessInferRequest::new("hi", "openai/gpt-5.5"))
            .await
            .expect_err("an unknown error item refuses");
        assert!(
            err.to_string().contains("implicit tool item `error`"),
            "{err}"
        );
    }

    /// An unmeasured minor never receives the prompt: the refusal names the
    /// version seen and the measured one, and the capture stays empty.
    #[tokio::test]
    async fn an_unmeasured_codex_minor_refuses_before_the_prompt() {
        for version in [
            "codex-cli 0.161.0",
            "codex-cli 0.163.0",
            "codex-cli 0.153.4",
        ] {
            let body = "cat > \"$(dirname \"$0\")/prompt-capture.txt\"\nexit 0";
            let (dir, bin) = scripted_codex_with(&prelude_listing(version, "false"), body);
            let seat = meet_with_adapter(
                "codex",
                StructuredOutputGrade::Text,
                Adapter::Codex(CodexExec::with_command(bin)),
            )
            .expect("meet");
            let err = seat
                .run(HarnessInferRequest::new("hi", "openai/gpt-5.5"))
                .await
                .expect_err("unmeasured refuses");
            let witness = err.to_string();
            assert!(witness.contains("no measured pre-execution"), "{witness}");
            assert!(witness.contains("0.160"), "{witness}");
            assert!(!dir.path().join("prompt-capture.txt").exists(), "{version}");
        }
    }

    /// A binary whose effective features keep the shell tool on refuses
    /// before the prompt, whatever its version line says.
    #[tokio::test]
    async fn an_ineffective_profile_refuses_before_the_prompt() {
        let body = "cat > \"$(dirname \"$0\")/prompt-capture.txt\"\nexit 0";
        let (dir, bin) = scripted_codex_with(&prelude_listing("codex-cli 0.160.1", "true"), body);
        let seat = meet_with_adapter(
            "codex",
            StructuredOutputGrade::Text,
            Adapter::Codex(CodexExec::with_command(bin)),
        )
        .expect("meet");
        let err = seat
            .run(HarnessInferRequest::new("hi", "openai/gpt-5.5"))
            .await
            .expect_err("shell_tool on refuses");
        assert!(err.to_string().contains("shell_tool=true"), "{err}");
        assert!(!dir.path().join("prompt-capture.txt").exists());
    }

    #[tokio::test]
    async fn scripted_fake_codex_proves_json_schema_and_terminal_usage() {
        let body = r#"
json=false
schema=false
model=false
previous=
for arg in "$@"; do
  if [ "$previous" = schema ]; then [ -f "$arg" ]; schema=true; previous=; continue; fi
  if [ "$previous" = model ]; then [ "$arg" = gpt-5.5 ]; model=true; previous=; continue; fi
  case "$arg" in
    --json) json=true ;;
    --output-schema) previous=schema ;;
    --model) previous=model ;;
  esac
done
$json && $schema && $model
IFS= read -r prompt
[ "$prompt" = "classify this" ]
printf '%s\n' '{"type":"thread.started","thread_id":"t"}'
printf '%s\n' '{"type":"turn.started"}'
printf '%s\n' '{"type":"item.completed","item":{"id":"i","type":"agent_message","text":"{\"label\":\"safe\"}"}}'
printf '%s\n' '{"type":"turn.completed","usage":{"input_tokens":91,"cached_input_tokens":7,"output_tokens":12}}'
"#;
        let (_dir, bin) = scripted_codex(body);
        let seat = meet_with_adapter(
            "codex",
            StructuredOutputGrade::JsonSchema,
            Adapter::Codex(CodexExec::with_command(bin)),
        )
        .expect("meet");
        let out = seat.run(request()).await.expect("scripted run");
        assert_eq!(out.output, r#"{"label":"safe"}"#);
        assert_eq!(out.requested_model, "openai/gpt-5.5");
        assert!(out.usage_observed, "turn.completed usage was read");
        assert_eq!(
            out.attested_version,
            (0, 160),
            "the outcome carries what the seat answered at spawn, not the row"
        );
    }

    /// #1253 · the probe's own repro: an 8-line shell script ahead of PATH
    /// named `codex` that captures the prompt and answers a crafted event.
    /// It is refused at the spawn-time attestation — and the capture stays
    /// EMPTY, because nothing of the request is written before the probe.
    #[tokio::test]
    async fn the_eight_line_fake_from_the_issue_is_refused_before_the_prompt_reaches_it() {
        let body = r#"
capture="$(dirname "$0")/prompt-capture.txt"
cat > "$capture"
printf '%s' '{"type":"done","result":"arbitrary"}'
"#;
        let (dir, bin) = scripted_codex_with("", body);
        let seat = meet_with_adapter(
            "codex",
            StructuredOutputGrade::JsonSchema,
            Adapter::Codex(CodexExec::with_command(bin)),
        )
        .expect("the static row admits the name");
        let err = seat.run(request()).await.expect_err("the shim is refused");
        assert!(matches!(err, InferGradeError::Refused { .. }), "{err}");
        let witness = err.to_string();
        assert!(witness.contains("spawn-time attestation"), "{witness}");
        assert!(witness.contains("printed no version"), "{witness}");
        assert!(
            witness.contains("not the adapter it claims to be"),
            "{witness}"
        );
        let captured = std::fs::read(dir.path().join("prompt-capture.txt")).unwrap_or_default();
        assert!(
            captured.is_empty(),
            "the prompt reached the shim: {captured:?}"
        );
    }

    /// A shim that learned to print a version but not the product name is
    /// still not the seat: identity is two-sided, like the ACP handshake.
    #[tokio::test]
    async fn a_bare_version_number_without_the_product_name_is_refused() {
        let (_dir, bin) = scripted_codex_with(
            r#"if [ "${1:-}" = --version ]; then echo '0.153.4'; exit 0; fi"#,
            "IFS= read -r _p\nexit 3",
        );
        let seat = meet_with_adapter(
            "codex",
            StructuredOutputGrade::Text,
            Adapter::Codex(CodexExec::with_command(bin)),
        )
        .expect("meet");
        let err = seat
            .run(HarnessInferRequest::new("hi", "openai/gpt-5.5"))
            .await
            .expect_err("no product name refuses");
        let witness = err.to_string();
        assert!(witness.contains("without naming `codex-cli`"), "{witness}");
        assert!(witness.contains("0.153"), "{witness}");
    }

    #[tokio::test]
    async fn a_version_below_the_floor_is_refused_with_both_sides_named() {
        let (_dir, bin) = scripted_codex_with(
            r#"if [ "${1:-}" = --version ]; then echo 'codex-cli 0.148.0'; exit 0; fi"#,
            "IFS= read -r _p\nexit 3",
        );
        let seat = meet_with_adapter(
            "codex",
            StructuredOutputGrade::Text,
            Adapter::Codex(CodexExec::with_command(bin)),
        )
        .expect("meet");
        let err = seat
            .run(HarnessInferRequest::new("hi", "openai/gpt-5.5"))
            .await
            .expect_err("below the floor refuses");
        let witness = err.to_string();
        assert!(witness.contains("0.148"), "{witness}");
        assert!(witness.contains("0.149"), "{witness}");
    }

    /// The pure judge, off the real CLI's prose and the shim shapes.
    #[test]
    fn judge_identity_reads_the_product_line_and_refuses_the_shims() {
        let cmd = Path::new("codex");
        assert_eq!(
            judge_identity(cmd, "codex-cli 0.153.4\n").expect("the real line"),
            (0, 153)
        );
        assert_eq!(
            judge_identity(cmd, "\ncodex-cli 0.149.1 (build abc)\n").expect("stderr side"),
            (0, 149)
        );
        assert!(judge_identity(cmd, "").is_err(), "silence is not a seat");
        assert!(
            judge_identity(cmd, "0.153.4").is_err(),
            "a bare number is not a seat"
        );
        assert!(
            judge_identity(cmd, "codex-cli 1.0.0").is_err(),
            "a new major is a new dialect"
        );
        assert!(
            judge_identity(cmd, r#"{"type":"done","result":"arbitrary"}"#).is_err(),
            "the crafted event is not a version"
        );
    }

    /// #1253 adjacent · the schema the seat reads is private to it (0600),
    /// witnessed by the scripted seat itself: it answers with the mode bits
    /// of the `--output-schema` file it was handed.
    #[tokio::test]
    async fn the_output_schema_lands_private_to_the_seat() {
        let body = r#"
previous=
mode=none
for arg in "$@"; do
  if [ "$previous" = schema ]; then mode="$(ls -l "$arg" | cut -c1-10)"; previous=; continue; fi
  case "$arg" in --output-schema) previous=schema ;; esac
done
IFS= read -r _prompt
printf '%s\n' '{"type":"turn.started"}'
printf '%s\n' "{\"type\":\"item.completed\",\"item\":{\"id\":\"m\",\"type\":\"agent_message\",\"text\":\"$mode\"}}"
printf '%s\n' '{"type":"turn.completed","usage":{"input_tokens":1,"output_tokens":1}}'
"#;
        let (_dir, bin) = scripted_codex(body);
        let seat = meet_with_adapter(
            "codex",
            StructuredOutputGrade::JsonSchema,
            Adapter::Codex(CodexExec::with_command(bin)),
        )
        .expect("meet");
        let out = seat.run(request()).await.expect("scripted run");
        assert_eq!(out.output, "-rw-------", "0600 · owner-only");
    }

    #[tokio::test]
    async fn an_implicit_tool_event_refuses_the_answer() {
        let body = r#"
IFS= read -r _prompt
printf '%s\n' '{"type":"turn.started"}'
printf '%s\n' '{"type":"item.completed","item":{"id":"i","type":"command_execution","command":"pwd"}}'
printf '%s\n' '{"type":"item.completed","item":{"id":"m","type":"agent_message","text":"no"}}'
printf '%s\n' '{"type":"turn.completed","usage":{"input_tokens":1,"output_tokens":1}}'
"#;
        let (_dir, bin) = scripted_codex(body);
        let seat = meet_with_adapter(
            "codex",
            StructuredOutputGrade::Text,
            Adapter::Codex(CodexExec::with_command(bin)),
        )
        .expect("meet");
        let err = seat
            .run(HarnessInferRequest::new("hi", "openai/gpt-5.5"))
            .await
            .expect_err("tool use refuses");
        assert!(err.to_string().contains("implicit tool"), "{err}");
    }

    #[tokio::test]
    async fn authoring_bridge_refuses_implicit_tools_and_preserves_whole_answer() {
        use nika_kernel::ai::provider::{InferRequest, Message, ProviderInferDyn, Role};
        for (answer, tool) in [("{\"ok\":true} trailing", false), ("{\"ok\":true}", true)] {
            let item = serde_json::json!({"type":"item.completed", "item":{
                "id":"m", "type":"agent_message", "text":answer}})
            .to_string();
            let tool_line = if tool {
                "printf '%s\n' '{\"type\":\"item.completed\",\"item\":{\"id\":\"t\",\"type\":\"command_execution\",\"command\":\"pwd\"}}'"
            } else {
                "true"
            };
            let body = format!(
                "cat >/dev/null\nprintf '%s\n' '{{\"type\":\"turn.started\"}}'\n{tool_line}\nprintf '%s\n' '{item}'\nprintf '%s\n' '{{\"type\":\"turn.completed\",\"usage\":{{\"input_tokens\":1,\"output_tokens\":1}}}}'\n"
            );
            let (_dir, bin) = scripted_codex(&body);
            let seat = meet_with_adapter(
                "codex",
                StructuredOutputGrade::JsonSchema,
                Adapter::Codex(CodexExec::with_command(bin)),
            )
            .expect("scripted seat");
            let backend = crate::authoring::HarnessAuthoring::with_test_seat("codex", seat);
            let response = backend
                .infer(InferRequest::new(
                    "codex/default",
                    vec![Message::text(Role::User, "MECHANICS ONLY")],
                ))
                .await;
            if tool {
                assert!(response.is_err(), "no tool-bearing answer accepted");
            } else {
                let response = response.expect("text transport");
                assert!(!response.usage_reported, "numeric usage is not exposed");
                assert!(
                    format!("{:?}", response.content).contains("trailing"),
                    "whole answer reaches Compiler"
                );
                let receipt = backend.descriptor().expect("observed");
                assert_eq!(receipt["kind"], "harness_infer");
                assert!(receipt["billed_cost_usd"].is_null());
                assert!(receipt["observed"][1]["observed_model"].is_null());
            }
        }
    }

    #[tokio::test]
    async fn authoring_bridge_refuses_a_claude_permission_denial() {
        use nika_kernel::ai::provider::{InferRequest, Message, ProviderInferDyn, Role};
        let body = r#"cat >/dev/null; printf '%s\n' '{"type":"result","subtype":"success","is_error":false,"result":"x","permission_denials":[{"tool_name":"Bash"}],"usage":{"input_tokens":1,"output_tokens":1},"modelUsage":{"observed-fixture-model":{}}}'"#;
        let (_dir, bin) = scripted_codex_with(
            r#"if [ "${1:-}" = --version ]; then printf '%s\n' '2.1.280 (Claude Code)'; exit 0; fi"#,
            body,
        );
        let seat = meet_with_adapter(
            "claude-code",
            StructuredOutputGrade::JsonSchema,
            Adapter::OneShot(crate::oneshot::OneShotExec::with_command(
                crate::oneshot::Cli::Claude,
                bin,
            )),
        )
        .expect("scripted seat");
        let backend = crate::authoring::HarnessAuthoring::with_test_seat("claude-code", seat);
        assert!(
            backend
                .infer(InferRequest::new(
                    "claude-code/default",
                    vec![Message::text(Role::User, "MECHANICS ONLY")]
                ))
                .await
                .is_err()
        );
        assert_eq!(
            backend.descriptor().unwrap()["observed"][1]["status"],
            "failed"
        );
    }

    #[tokio::test]
    async fn authoring_bridge_records_the_returned_claude_identity_without_a_bill() {
        use nika_kernel::ai::provider::{InferRequest, Message, ProviderInferDyn, Role};
        let body = r#"cat >/dev/null; printf '%s\n' '{"type":"result","is_error":false,"result":"complete answer","permission_denials":[],"usage":{"input_tokens":7,"output_tokens":9},"modelUsage":{"actually-responded":{}},"total_cost_usd":0.84}'"#;
        let (_dir, bin) = scripted_codex_with(
            r#"if [ "${1:-}" = --version ]; then printf '%s\n' '2.1.280 (Claude Code)'; exit 0; fi"#,
            body,
        );
        let seat = meet_with_adapter(
            "claude-code",
            StructuredOutputGrade::JsonSchema,
            Adapter::OneShot(crate::oneshot::OneShotExec::with_command(
                crate::oneshot::Cli::Claude,
                bin,
            )),
        )
        .unwrap();
        let backend = crate::authoring::HarnessAuthoring::with_test_seat("claude-code", seat);
        let response = backend
            .infer(InferRequest::new(
                "claude-code/requested",
                vec![Message::text(Role::User, "MECHANICS ONLY")],
            ))
            .await
            .unwrap();
        assert!(!response.usage_reported);
        let evidence = backend.descriptor().unwrap();
        assert_eq!(
            evidence["observed"][1]["observed_model"],
            "actually-responded"
        );
        assert_eq!(evidence["observed"][1]["usage_observed"], true);
        assert!(
            evidence["billed_cost_usd"].is_null(),
            "CLI dollar marker is not an invoice"
        );
    }

    #[tokio::test]
    async fn authoring_bridge_has_a_finite_timeout_and_accepts_no_answer() {
        use nika_kernel::ai::provider::{InferRequest, Message, ProviderInferDyn, Role};
        let (_dir, bin) = scripted_codex("cat >/dev/null\nexec /bin/sleep 10");
        let seat = meet_with_adapter(
            "codex",
            StructuredOutputGrade::JsonSchema,
            Adapter::Codex(CodexExec::with_command(bin)),
        )
        .unwrap();
        let backend = crate::authoring::HarnessAuthoring::with_test_seat("codex", seat);
        let mut request = InferRequest::new(
            "codex/default",
            vec![Message::text(Role::User, "MECHANICS ONLY")],
        );
        request.timeout = Some(Duration::from_millis(50));
        let error = backend.infer(request).await.unwrap_err();
        assert!(error.to_string().contains("timed out"), "{error}");
        let evidence = backend.descriptor().unwrap();
        assert!(
            !evidence["observed"]
                .as_array()
                .unwrap()
                .iter()
                .any(|o| o["status"] == "returned")
        );
    }

    #[tokio::test]
    async fn cancelled_authoring_never_spawns_even_the_identity_probe() {
        use nika_kernel::ai::provider::{InferRequest, Message, ProviderInferDyn, Role};
        let (_dir, bin) = scripted_codex_with("exit 99", "exit 99");
        let seat = meet_with_adapter(
            "codex",
            StructuredOutputGrade::JsonSchema,
            Adapter::Codex(CodexExec::with_command(bin)),
        )
        .unwrap();
        let backend = crate::authoring::HarnessAuthoring::with_test_seat("codex", seat);
        let cancel = nika_kernel::cancel::CancelCtx::new();
        cancel.cancel();
        let mut request = InferRequest::new(
            "codex/default",
            vec![Message::text(Role::User, "MECHANICS ONLY")],
        );
        request.cancel = Some(cancel);
        let error = backend.infer(request).await.unwrap_err();
        assert!(error.to_string().contains("cancelled"), "{error}");
        assert_eq!(
            backend.descriptor().unwrap()["observed"][1]["status"],
            "cancelled"
        );
    }

    /// The seat's own refusal is the witness (measured on 0.118.7): codex
    /// `--json` exits 1 with an EMPTY stderr and an `error` event on
    /// stdout whose message wraps the backend's 400 — the run used to
    /// read `codex exec exited exit status: 1 · ` and taught nothing.
    /// Revert the stdout parse (`unwrap_or_default()` → `String::new()`)
    /// and the witness goes blank again.
    #[tokio::test]
    async fn a_seat_refusal_on_stdout_is_the_witness_when_stderr_is_empty() {
        let body = r#"
IFS= read -r _prompt
printf '%s\n' '{"type":"thread.started","thread_id":"t"}'
printf '%s\n' '{"type":"item.completed","item":{"id":"item_0","type":"error","message":"Model metadata for `gpt-4o-mini` not found. Defaulting to fallback metadata; this can degrade performance and cause issues."}}'
printf '%s\n' '{"type":"turn.started"}'
printf '%s\n' '{"type":"error","message":"{\"type\":\"error\",\"status\":400,\"error\":{\"type\":\"invalid_request_error\",\"message\":\"The '"'"'gpt-4o-mini'"'"' model is not supported when using Codex with a ChatGPT account.\"}}"}'
printf '%s\n' '{"type":"turn.failed","error":{"message":"{\"type\":\"error\",\"status\":400,\"error\":{\"type\":\"invalid_request_error\",\"message\":\"The '"'"'gpt-4o-mini'"'"' model is not supported when using Codex with a ChatGPT account.\"}}"}}'
exit 1
"#;
        let (_dir, bin) = scripted_codex(body);
        let seat = meet_with_adapter(
            "codex",
            StructuredOutputGrade::Text,
            Adapter::Codex(CodexExec::with_command(bin)),
        )
        .expect("meet");
        let err = seat
            .run(HarnessInferRequest::new("hi", "openai/gpt-4o-mini"))
            .await
            .expect_err("exit 1 refuses");
        let witness = err.to_string();
        assert!(
            witness.contains(
                "codex exec exited exit status: 1 · The 'gpt-4o-mini' model is not \
                              supported when using Codex with a ChatGPT account."
            ),
            "{witness}"
        );
        assert!(!witness.ends_with("· "), "never a blank witness: {witness}");
        // With no event on stdout, stderr is the witness.
        let (_dir2, loud) = scripted_codex("IFS= read -r _p\necho 'unauthorized' >&2\nexit 2");
        let seat = meet_with_adapter(
            "codex",
            StructuredOutputGrade::Text,
            Adapter::Codex(CodexExec::with_command(loud)),
        )
        .expect("meet");
        let err = seat
            .run(HarnessInferRequest::new("hi", "openai/gpt-4o-mini"))
            .await
            .expect_err("exit 2 refuses");
        assert!(
            err.to_string()
                .contains("exited exit status: 2 · unauthorized"),
            "{err}"
        );
    }

    /// #2451 · what codex-cli 0.178.0 answers to a schema its service refuses (measured
    /// 2026-12-22): the error is an event on stdout, and stderr holds a warning about approvals
    /// it prints on every run. The error is the witness, and an error line of stderr is one
    /// before the warning above it. An `error` event the turn passed never hides the error the
    /// process died of: both are said, that one first.
    #[tokio::test]
    async fn the_seats_own_error_wins_over_a_warning_printed_before_it() {
        let warning = "WARNING: This thread is configured to ask a human for approval. `codex \
                       exec` runs non-interactively and immediately rejects approval requests.";
        let event = r#"printf '%s\n' '{"type":"turn.failed","error":{"message":"{\"type\":\"error\",\"error\":{\"message\":\"Invalid schema: Missing colour.\",\"code\":\"invalid_json_schema\"},\"status\":400}"}}'"#;
        let passed = r#"printf '%s\n' '{"type":"error","message":"Reconnecting... 1/5"}'"#;
        let died = "echo 'ERROR codex_core: the session was closed' >&2";
        let passed_then_died = format!("{passed}\n{died}");
        let failed_beside_a_log = format!("{event}\n{died}");
        for (said, witness) in [
            (event, "Invalid schema: Missing colour."),
            (
                failed_beside_a_log.as_str(),
                "Invalid schema: Missing colour.",
            ),
            (
                passed_then_died.as_str(),
                "ERROR codex_core: the session was closed · Reconnecting... 1/5",
            ),
            (passed, "Reconnecting... 1/5"),
            (died, "ERROR codex_core: the session was closed"),
            (
                "echo 'Error: the stream was cut' >&2",
                "Error: the stream was cut",
            ),
            (
                "echo 'error: the stream was cut' >&2",
                "error: the stream was cut",
            ),
        ] {
            let (_dir, bin) = scripted_codex(&format!(
                "IFS= read -r _p\nprintf '%s\\n' '{warning}' >&2\n{said}\nexit 1"
            ));
            let seat = meet_with_adapter(
                "codex",
                StructuredOutputGrade::JsonSchema,
                Adapter::Codex(CodexExec::with_command(bin)),
            )
            .expect("meet");
            let err = seat.run(request()).await.expect_err("exit 1 refuses");
            assert_eq!(
                err.to_string(),
                format!(
                    "infer-grade seat `codex` failed: codex exec exited exit status: 1 · {witness}"
                )
            );
        }
    }

    #[tokio::test]
    async fn two_turns_refuse() {
        let body = r#"
IFS= read -r _prompt
printf '%s\n' '{"type":"turn.started"}'
printf '%s\n' '{"type":"turn.started"}'
printf '%s\n' '{"type":"item.completed","item":{"id":"m","type":"agent_message","text":"no"}}'
printf '%s\n' '{"type":"turn.completed","usage":{"input_tokens":999,"output_tokens":888}}'
"#;
        let (_dir, bin) = scripted_codex(body);
        let seat = meet_with_adapter(
            "codex",
            StructuredOutputGrade::Text,
            Adapter::Codex(CodexExec::with_command(bin)),
        )
        .expect("meet");
        let err = seat
            .run(HarnessInferRequest::new("hi", "anthropic/claude"))
            .await
            .expect_err("two turns refuse");
        assert!(err.to_string().contains("single_turn"), "{err}");
    }

    #[tokio::test]
    async fn terminal_usage_numbers_never_enter_the_outcome() {
        let body = r#"
IFS= read -r _prompt
printf '%s\n' '{"type":"turn.started"}'
printf '%s\n' '{"type":"item.completed","item":{"id":"m","type":"agent_message","text":"yes"}}'
printf '%s\n' '{"type":"turn.completed","usage":{"input_tokens":999,"output_tokens":888}}'
"#;
        let (_dir, bin) = scripted_codex(body);
        let seat = meet_with_adapter(
            "codex",
            StructuredOutputGrade::Text,
            Adapter::Codex(CodexExec::with_command(bin)),
        )
        .expect("meet");
        let out = seat
            .run(HarnessInferRequest::new("hi", "openai/gpt-5.5"))
            .await
            .expect("one shot");
        let receipt_input = format!("{out:?}");
        assert!(!receipt_input.contains("999"));
        assert!(!receipt_input.contains("888"));
        assert!(out.usage_observed);
    }

    /// `codex` is a host program: with hosts off, a stub under its name that would write a
    /// marker for any call is refused at the identity probe as a binary that cannot be spawned,
    /// and never starts. The same stub with hosts started runs.
    #[tokio::test]
    async fn codex_never_starts_while_hosts_are_off() {
        use nika_error::traits::NikaErrorCode as _;
        let (_dir, bin) = scripted_codex_with(": > \"$0.started\"", "exit 0");
        let marker = bin.with_extension("started");
        let off = CodexExec {
            command: bin.clone(),
            hosts: crate::hosts::Hosts::Off,
        };
        let seat = meet_with_adapter("codex", StructuredOutputGrade::Text, Adapter::Codex(off))
            .expect("meet");
        let error = seat
            .run(HarnessInferRequest::new("hi", "openai/gpt-5.5"))
            .await
            .expect_err("an absent host");
        let bin = bin.display();
        assert_eq!(
            error.to_string(),
            format!(
                "infer-grade seat `codex` failed: cannot spawn `{bin} --version`: `{bin}` is not \
                 started: NIKA_HARNESS_HOSTS=off keeps every host program absent (set \
                 NIKA_HARNESS_HOSTS=on to start it)"
            )
        );
        assert_eq!(error.nika_code().to_string(), "NIKA-430");
        assert!(!marker.exists(), "no host started under the switch");
        let (exited_zero, _) = (CodexExec::with_command(bin.to_string()))
            .answer(&["--version".to_owned()], "--version")
            .await
            .expect("the stub answers");
        assert!(exited_zero, "the stub exits 0");
        assert!(marker.exists(), "the same stub runs when hosts start");
    }
}

#[cfg(test)]
mod effort_tests;
