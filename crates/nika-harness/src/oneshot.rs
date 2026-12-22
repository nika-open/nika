// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! One-shot seats beyond codex (P4, widened on 2026-09-22 by the operator: « the harness access
//! must work for infer, agent and compile through our Claude Code, Codex, Kimi, Grok Build… »).
//!
//! Claude Code, Grok Build and GitHub Copilot CLI each answer ONE prompt with their tools
//! disabled at the argv and report the responding model — measured on this machine that day,
//! scripted in the tests below. Each adapter proves the four infer-grade conjuncts its own
//! way (`Cli::attestation`); nothing of the request reaches a child before its `--version`
//! identity passes, exactly like `codex exec`. The numbers a CLI prints beside its answer
//! (`total_cost_usd`, credits) are the CLI's own estimate on a subscription: they never leave
//! this module — only the booleans (`usage_observed`) and the responder's name do.
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use serde_json::Value;
use tokio::io::AsyncWriteExt;

use crate::infer::{
    HarnessInferOutcome, HarnessInferRequest, InferGradeAttestation, InferGradeError,
    StructuredOutputGrade,
};
use crate::probe::VersionPin;

const DEFAULT_TIMEOUT: Duration = Duration::from_secs(300);
const MAX_OUTPUT_BYTES: usize = 8 * 1024 * 1024;
const MAX_PROBE_BYTES: usize = 64 * 1024;

/// The flags the one-shot puts a level after, as the seat table names them (#2372).
const CLAUDE_EFFORT: &str = "--effort";
const COPILOT_EFFORT: &str = "--reasoning-effort";

/// The `--max-turns` of a typed call (`--json-schema`), 1 for a text one (#2576). Claude Code
/// returns a typed answer through a tool of its own and repairs one that misses the schema:
/// five attempts by default (`MAX_STRUCTURED_OUTPUT_RETRIES`, 2.1.354), each a turn, plus the
/// text turn it may answer first and the closing one. Its own limit on repairs is so met
/// first; `--tools ""` leaves these turns nothing else to call.
const CLAUDE_TYPED_TURNS: &str = "7";

/// Which one-shot CLI a seat runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Cli {
    /// `claude -p` (2.1.280 measured): `--tools ""` empties the built-in tools,
    /// `--strict-mcp-config` and an empty `--setting-sources` leave no MCP server, hook,
    /// plugin or CLAUDE.md of the person's own setup, `--json-schema` returns
    /// `structured_output`, `modelUsage` names the responder.
    Claude,
    /// `grok -p` (1.0.40 measured): `--tools ""`, `--json-schema` → `structuredOutput`,
    /// `modelUsage` names the responder, `num_turns` counts.
    Grok,
    /// `copilot -p` (1.0.77 measured): `--available-tools` with no name leaves the model no
    /// tool, `assistant.message.data.model` names the responder; no schema flag (text grade).
    Copilot,
}

impl Cli {
    /// The `--access` seat this CLI serves.
    pub(crate) const fn seat(self) -> &'static str {
        match self {
            Self::Claude => "claude-code",
            Self::Grok => "grok-build",
            Self::Copilot => "copilot",
        }
    }

    const fn command(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Grok => "grok",
            Self::Copilot => "copilot",
        }
    }

    /// The product token the CLI's `--version` line must carry beside its version.
    const fn product(self) -> &'static str {
        match self {
            Self::Claude => "Claude Code",
            Self::Grok => "grok",
            Self::Copilot => "Copilot CLI",
        }
    }

    /// The accepted version range, measured 2026-09-22: `2.1.280 (Claude Code)` · `grok 1.0.40
    /// (eb1a2256660d) [stable]` · `GitHub Copilot CLI 1.0.77.`.
    const fn pin(self) -> VersionPin {
        match self {
            Self::Claude => VersionPin::new((2, 1), 2),
            Self::Grok | Self::Copilot => VersionPin::new((1, 0), 1),
        }
    }

    /// The `provider/` prefixes whose model name is forwarded to the CLI (`default` is never
    /// forwarded: the harness's own choice stands).
    const fn model_prefixes(self) -> &'static [&'static str] {
        match self {
            Self::Claude => &["anthropic", "claude-code"],
            Self::Grok => &["xai", "grok-build"],
            Self::Copilot => &["copilot", "github"],
        }
    }

    /// The extra parent variables the CLI may read (a relocatable config home, and for Claude
    /// Code the machine's proxy and certificate bundle; never a credential-shaped name —
    /// `compose_env` refuses those).
    pub(crate) const fn passthrough(self) -> &'static [&'static str] {
        match self {
            Self::Claude => &crate::spawn::CLAUDE_PASSTHROUGH,
            Self::Grok | Self::Copilot => &[],
        }
    }

    /// The four conjuncts, as each CLI proves them.
    pub(crate) const fn attestation(self) -> InferGradeAttestation {
        match self {
            Self::Claude => InferGradeAttestation {
                single_turn: true,
                no_implicit_tools: true,
                structured_output: StructuredOutputGrade::JsonSchema,
                model_identity_observable: true,
                proof: "scripted fake claude · `-p --max-turns 1`, 7 on a typed answer for the CLI's own repairs of it · `--tools \"\"`, `--strict-mcp-config`, `--setting-sources \"\"` and an empty permission_denials · `--json-schema` structured_output · usage object · modelUsage names the responder · spawn-time --version identity",
            },
            Self::Grok => InferGradeAttestation {
                single_turn: true,
                no_implicit_tools: true,
                structured_output: StructuredOutputGrade::JsonSchema,
                model_identity_observable: true,
                proof: "scripted fake grok · `-p --max-turns 1` and num_turns == 1 · `--tools \"\"` · `--json-schema` structuredOutput · usage object · modelUsage names the responder · spawn-time --version identity",
            },
            Self::Copilot => InferGradeAttestation {
                single_turn: true,
                no_implicit_tools: true,
                structured_output: StructuredOutputGrade::Text,
                model_identity_observable: true,
                proof: "scripted fake copilot · one assistant.message with no toolRequests and no tool event · `--available-tools` with no name · the terminal result's usage · assistant.message.data.model names the responder · spawn-time --version identity",
            },
        }
    }
}

/// One admitted one-shot CLI.
#[derive(Debug, Clone)]
pub(crate) struct OneShotExec {
    cli: Cli,
    command: PathBuf,
    /// Whether the host program may start (`NIKA_HARNESS_HOSTS`, read at construction).
    hosts: crate::hosts::Hosts,
}

impl OneShotExec {
    pub(crate) fn new(cli: Cli) -> Self {
        Self {
            cli,
            command: PathBuf::from(cli.command()),
            hosts: crate::hosts::Hosts::from_env(),
        }
    }

    /// Against an explicit binary path for the hermetic proof: the test starts its own stub,
    /// named like the CLI, whatever the host switch says.
    #[cfg(test)]
    pub(crate) fn with_command(cli: Cli, command: impl Into<PathBuf>) -> Self {
        Self {
            cli,
            command: command.into(),
            hosts: crate::hosts::Hosts::Start,
        }
    }

    /// The host switch before the CLI starts: with hosts off it is absent, refused as a
    /// binary that cannot be spawned is, and nothing starts.
    fn admit(&self, what: &str) -> Result<(), InferGradeError> {
        self.hosts
            .admit(&self.command)
            .map_err(|refusal| self.execution(format!("cannot spawn `{what}`: {refusal}")))
    }

    pub(crate) const fn cli(&self) -> Cli {
        self.cli
    }

    fn env(&self) -> BTreeMap<String, String> {
        let parent = crate::spawn::process_parent();
        let passthrough: Vec<String> = self
            .cli
            .passthrough()
            .iter()
            .map(|s| (*s).to_owned())
            .collect();
        crate::compose_env(&parent, &passthrough)
    }

    /// Re-attest the binary at spawn: `<command> --version` under the composed env, a null
    /// stdin, a bounded answer and a deadline, judged by version pin AND product token.
    pub(crate) async fn probe_identity(&self) -> Result<(u32, u32, u32), InferGradeError> {
        self.admit(&format!("{} --version", self.command.display()))?;
        let child = tokio::process::Command::new(&self.command)
            .arg("--version")
            .env_clear()
            .envs(self.env())
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| {
                self.execution(format!(
                    "cannot spawn `{} --version`: {e}",
                    self.command.display()
                ))
            })?;
        let output = tokio::time::timeout(crate::probe::deadline(), child.wait_with_output())
            .await
            .map_err(|_| InferGradeError::Unanswered {
                seat: self.cli.seat(),
                detail: format!(
                    "spawn-time attestation of `{}`: `--version` did not answer in {}s; {}",
                    self.command.display(),
                    crate::probe::deadline().as_secs(),
                    crate::probe::DEADLINE_REMEDY
                ),
            })?
            .map_err(|e| self.execution(format!("version probe wait: {e}")))?;
        if output.stdout.len() > MAX_PROBE_BYTES || output.stderr.len() > MAX_PROBE_BYTES {
            return Err(refused(format!(
                "spawn-time attestation of `{}`: `--version` printed more than {MAX_PROBE_BYTES} bytes",
                self.command.display()
            )));
        }
        let answer = format!(
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        let seen = judge_identity(self.cli, &self.command, &answer)?;
        Ok(full_version(&answer, seen))
    }

    /// The argv of one call, and what rides stdin (Claude reads its prompt from stdin, the
    /// others take it as the `-p` value).
    fn argv(&self, request: &HarnessInferRequest) -> (Vec<OsString>, Option<String>) {
        let mut args: Vec<OsString> = Vec::new();
        let model = model_arg(self.cli, &request.requested_model);
        let schema = request
            .schema
            .as_ref()
            .and_then(|s| serde_json::to_string(s).ok());
        match self.cli {
            Cli::Claude => {
                let turns = if schema.is_some() {
                    CLAUDE_TYPED_TURNS
                } else {
                    "1"
                };
                for a in [
                    "-p",
                    "--output-format",
                    "json",
                    "--tools",
                    "",
                    "--max-turns",
                    turns,
                    "--no-session-persistence",
                    // `--tools ""` empties only the built-in set: without these two, the
                    // person's MCP servers, hooks, plugins and CLAUDE.md still load (2.1.283
                    // measured: 180 MCP tools and ~115k input tokens for « Say OK », and an
                    // authoring call that ran a web-search MCP tool, then stopped at its
                    // turn limit). The isolation the ACP completion profile already has.
                    "--strict-mcp-config",
                    "--setting-sources",
                    "",
                ] {
                    args.push(a.into());
                }
                push_option(&mut args, "--system-prompt", request.system.as_deref());
                push_option(&mut args, "--model", model);
                push_option(&mut args, CLAUDE_EFFORT, request.effort.as_deref());
                push_option(&mut args, "--json-schema", schema);
                (args, Some(format!("{}\n", request.prompt)))
            }
            Cli::Grok => {
                for a in [
                    "-p",
                    request.prompt.as_str(),
                    "--output-format",
                    "json",
                    "--max-turns",
                    "1",
                    "--tools",
                    "",
                ] {
                    args.push(a.into());
                }
                push_option(
                    &mut args,
                    "--system-prompt-override",
                    request.system.as_deref(),
                );
                push_option(&mut args, "-m", model);
                push_option(&mut args, "--json-schema", schema);
                (args, None)
            }
            Cli::Copilot => {
                let prompt = match &request.system {
                    Some(system) => format!(
                        "<nika-system>\n{system}\n</nika-system>\n<nika-user>\n{}\n</nika-user>",
                        request.prompt
                    ),
                    None => request.prompt.clone(),
                };
                for a in [
                    "-p",
                    prompt.as_str(),
                    "-s",
                    "--output-format",
                    "json",
                    "--available-tools",
                    "--no-ask-user",
                ] {
                    args.push(a.into());
                }
                push_option(&mut args, "--model", model);
                push_option(&mut args, COPILOT_EFFORT, request.effort.as_deref());
                (args, None)
            }
        }
    }

    /// The one call: identity first, then the child under the composed env, bounded output,
    /// the deadline, the CLI's own answer read by its measured grammar.
    pub(crate) async fn run(
        &self,
        request: HarnessInferRequest,
    ) -> Result<HarnessInferOutcome, InferGradeError> {
        let version = self.probe_identity().await?;
        let attested_version = (version.0, version.1);
        // #2372 · an effort rides only a CLI measured to take its flag, refused before any
        // prompt (the level itself was judged before the seat was spawned).
        let flag = match request.effort.as_deref() {
            Some(level) => {
                let effort = crate::infer::one_shot_effort(self.cli.seat(), level)?;
                crate::infer::effort_version(&effort, self.cli.seat(), version)?;
                Some(effort.flag)
            }
            None => None,
        };
        // No project instructions or relative files are ambient authoring context.
        let scratch = crate::scratch::private("nika-oneshot-", None)
            .map_err(|e| self.execution(format!("scratch dir: {e}")))?;
        let (args, stdin_text) = self.argv(&request);
        self.admit(&self.command.display().to_string())?;
        let mut command = tokio::process::Command::new(&self.command);
        command
            .args(&args)
            .current_dir(scratch.path())
            .env_clear()
            .envs(self.env())
            .stdin(if stdin_text.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        let mut child = command.spawn().map_err(|e| {
            self.execution(format!("cannot spawn `{}`: {e}", self.command.display()))
        })?;
        if let Some(text) = stdin_text {
            let mut stdin = child
                .stdin
                .take()
                .ok_or_else(|| self.execution("spawned without stdin".to_owned()))?;
            stdin
                .write_all(text.as_bytes())
                .await
                .map_err(|e| self.execution(format!("stdin: {e}")))?;
            stdin
                .shutdown()
                .await
                .map_err(|e| self.execution(format!("stdin close: {e}")))?;
            drop(stdin);
        }
        let timeout = request.timeout.unwrap_or(DEFAULT_TIMEOUT);
        let output = tokio::time::timeout(timeout, child.wait_with_output())
            .await
            .map_err(|_| self.execution(format!("timed out after {} ms", timeout.as_millis())))?
            .map_err(|e| self.execution(format!("wait: {e}")))?;
        if output.stdout.len() > MAX_OUTPUT_BYTES || output.stderr.len() > MAX_OUTPUT_BYTES {
            return Err(self.execution("answer exceeded 8 MiB".to_owned()));
        }
        let with_schema = request.schema.is_some();
        let read = match self.cli {
            Cli::Claude => read_claude(&output.stdout, with_schema),
            Cli::Grok => read_grok(&output.stdout, with_schema),
            Cli::Copilot => read_copilot(&output.stdout),
        };
        if !output.status.success() {
            return Err(self.failed_exit(&output, read.err()));
        }
        let read = read?;
        // What the command carried: the CLI's effort flag and the requested level, as sent.
        let (effort_option, transmitted_effort) = match (flag, request.effort) {
            (Some(flag), Some(effort)) => (Some(flag.to_owned()), Some(effort)),
            _ => (None, None),
        };
        Ok(HarnessInferOutcome {
            output: read.text,
            requested_model: request.requested_model,
            usage_observed: read.usage_observed,
            attested_version,
            observed_model: read.observed_model,
            effort_option,
            transmitted_effort,
        })
    }

    /// The failure of a call that exited non-zero. A typed answer out of turns keeps its own
    /// class. Else the CLI's own words are the witness: stderr when it spoke there, or what its
    /// stdout answer said (a `claude -p` error rides `result` on a zero exit too).
    fn failed_exit(
        &self,
        output: &std::process::Output,
        read: Option<InferGradeError>,
    ) -> InferGradeError {
        if let Some(unfinished @ InferGradeError::Unfinished { .. }) = read {
            return unfinished;
        }
        let stderr = String::from_utf8_lossy(&output.stderr);
        let witness = crate::quote::quoted(&match stderr.trim() {
            "" => read.map_or_else(String::new, |e| e.to_string()),
            said => said.to_owned(),
        });
        self.execution(format!(
            "{} exited {} · {witness}",
            self.cli.command(),
            output.status
        ))
    }

    fn execution(&self, detail: String) -> InferGradeError {
        InferGradeError::Execution {
            seat: self.cli.seat(),
            detail,
        }
    }
}

fn refused(witness: String) -> InferGradeError {
    InferGradeError::Refused { witness }
}

/// Append `flag` and its value, when there is one.
fn push_option(args: &mut Vec<OsString>, flag: &str, value: Option<impl Into<OsString>>) {
    if let Some(value) = value {
        args.push(flag.into());
        args.push(value.into());
    }
}

/// The model name forwarded to the CLI, when the request names this seat's provider.
pub(crate) fn model_arg(cli: Cli, requested: &str) -> Option<&str> {
    let (provider, model) = requested.split_once('/')?;
    (cli.model_prefixes().contains(&provider) && !model.is_empty() && model != "default")
        .then_some(model)
}

/// The `MAJOR.MINOR.PATCH` a `--version` answer names for the judged `MAJOR.MINOR`: its patch is
/// read after `MAJOR.MINOR.` (`2.1.347 (Claude Code)`, `GitHub Copilot CLI 1.0.100.`), and an
/// answer that names none reads 0, which fails a gate on a measured patch closed.
fn full_version(answer: &str, (major, minor): (u32, u32)) -> (u32, u32, u32) {
    let prefix = format!("{major}.{minor}.");
    let patch = answer
        .split(|c: char| c.is_whitespace() || c == 'v' || c == '(')
        .find_map(|word| {
            let digits: String = word
                .strip_prefix(&prefix)?
                .chars()
                .take_while(char::is_ascii_digit)
                .collect();
            digits.parse().ok()
        })
        .unwrap_or(0);
    (major, minor, patch)
}

/// The two-sided spawn-time judgement: a version inside the pin AND the product token.
fn judge_identity(cli: Cli, command: &Path, answer: &str) -> Result<(u32, u32), InferGradeError> {
    let seen = crate::probe::judge_version(cli.seat(), answer, &cli.pin()).map_err(|e| {
        refused(format!(
            "spawn-time attestation of `{}`: {e}",
            command.display()
        ))
    })?;
    if !answer.lines().any(|line| line.contains(cli.product())) {
        return Err(refused(format!(
            "spawn-time attestation of `{}`: `--version` answered {}.{} without naming `{}` \
             ({:?}) — this binary is not the seat it claims to be",
            command.display(),
            seen.0,
            seen.1,
            cli.product(),
            crate::quote::quoted_first_line(answer)
        )));
    }
    Ok(seen)
}

/// What a one-shot answer proved: the text, whether a usage object rode beside it, the
/// responder the CLI named.
struct Read {
    text: String,
    usage_observed: bool,
    observed_model: Option<String>,
}

fn one_json_object(bytes: &[u8], seat: &'static str) -> Result<Value, InferGradeError> {
    let text = std::str::from_utf8(bytes).map_err(|e| InferGradeError::Execution {
        seat,
        detail: format!("stdout is not utf-8: {e}"),
    })?;
    serde_json::from_str::<Value>(text.trim()).map_err(|e| InferGradeError::Execution {
        seat,
        detail: format!("stdout is not one JSON object: {e}"),
    })
}

fn tokens_observed(usage: Option<&Value>, input: &str, output: &str) -> bool {
    usage.is_some_and(|u| {
        u.get(input).and_then(Value::as_u64).is_some()
            && u.get(output).and_then(Value::as_u64).is_some()
    })
}

/// The one responder `modelUsage` names, when it names exactly one.
fn single_model(usage: Option<&Value>) -> Option<String> {
    let map = usage?.as_object()?;
    (map.len() == 1)
        .then(|| map.keys().next().cloned())
        .flatten()
}

/// The words of a `claude -p` error answer. Its `result` is the message when there is one; a
/// run that stopped before answering ends with an empty `result`, and is said by its
/// `subtype`, `terminal_reason`, `errors` and turn count — never as an empty « answered an
/// error: », the card a person saw with nothing to act on.
fn claude_error(answer: &Value, result: &str) -> String {
    let said = result.trim();
    if !said.is_empty() {
        return format!("claude answered an error: {}", crate::quote::quoted(said));
    }
    let field = |key: &str| {
        answer
            .get(key)
            .and_then(Value::as_str)
            .filter(|text| !text.is_empty() && !matches!(*text, "success" | "completed"))
    };
    let mut parts: Vec<String> = Vec::new();
    if let Some(subtype) = field("subtype") {
        parts.push(match subtype {
            // The one failure the structured-output docs name: the answer kept missing
            // the requested JSON shape until the CLI stopped retrying.
            "error_max_structured_output_retries" => format!(
                "{subtype} (its answer did not fit the requested format after its own retries)"
            ),
            "error_max_turns" => format!("{subtype} (it stopped at its turn limit)"),
            other => crate::quote::quoted(other),
        });
    }
    if let Some(reason) = field("terminal_reason") {
        parts.push(format!("terminal reason {}", crate::quote::quoted(reason)));
    }
    let errors: Vec<String> = (answer.get("errors").and_then(Value::as_array))
        .into_iter()
        .flatten()
        .filter(|error| !error.is_null())
        .map(|error| {
            error
                .as_str()
                .map_or_else(|| error.to_string(), str::to_owned)
        })
        .collect();
    if !errors.is_empty() {
        parts.push(crate::quote::quoted(&errors.join(" · ")));
    }
    if let Some(turns) = answer.get("num_turns").and_then(Value::as_u64) {
        parts.push(format!("after {turns} turn(s)"));
    }
    if parts.is_empty() {
        "claude answered an error without any message, subtype or error list".to_owned()
    } else {
        format!(
            "claude answered an error without a message · {}",
            parts.join(" · ")
        )
    }
}

/// `claude -p --output-format json`: one `result` object (measured 2.1.280).
fn read_claude(bytes: &[u8], with_schema: bool) -> Result<Read, InferGradeError> {
    let seat = Cli::Claude.seat();
    let v = one_json_object(bytes, seat)?;
    if v.get("type").and_then(Value::as_str) != Some("result") {
        return Err(InferGradeError::Execution {
            seat,
            detail: "the answer is not a `result` object".to_owned(),
        });
    }
    let result = v.get("result").and_then(Value::as_str).unwrap_or("");
    let denials = (v.get("permission_denials").and_then(Value::as_array)).map_or(0, Vec::len);
    if v.get("is_error").and_then(Value::as_bool) == Some(true) {
        let out_of_turns = v.get("subtype").and_then(Value::as_str) == Some("error_max_turns");
        // An answer that asked for a tool was shown one: it is final, never replayed.
        if with_schema && out_of_turns && denials == 0 {
            return Err(InferGradeError::Unfinished {
                seat,
                detail: format!(
                    "the typed answer did not fit in the {CLAUDE_TYPED_TURNS} turns this call \
                     allows, the application's own repairs of it included (error_max_turns)"
                ),
            });
        }
        return Err(InferGradeError::Execution {
            seat,
            detail: claude_error(&v, result),
        });
    }
    if denials > 0 {
        return Err(refused(format!(
            "claude-code infer-grade run asked for {denials} tool permission(s) with every tool \
             disabled"
        )));
    }
    let text = if with_schema {
        let structured = v
            .get("structured_output")
            .ok_or_else(|| InferGradeError::Execution {
                seat,
                detail: "the schema was requested but the answer carries no structured_output"
                    .to_owned(),
            })?;
        serde_json::to_string(structured).map_err(|e| InferGradeError::Execution {
            seat,
            detail: format!("structured_output serialization: {e}"),
        })?
    } else {
        result.to_owned()
    };
    Ok(Read {
        text,
        usage_observed: tokens_observed(v.get("usage"), "input_tokens", "output_tokens"),
        observed_model: single_model(v.get("modelUsage")),
    })
}

/// `grok -p --output-format json`: one object with `text` / `structuredOutput`, `num_turns`,
/// `stopReason`, `usage`, `modelUsage` (measured 1.0.40).
fn read_grok(bytes: &[u8], with_schema: bool) -> Result<Read, InferGradeError> {
    let seat = Cli::Grok.seat();
    let v = one_json_object(bytes, seat)?;
    let turns = v.get("num_turns").and_then(Value::as_u64).unwrap_or(0);
    if turns != 1 {
        return Err(refused(format!(
            "grok-build infer-grade run violated single_turn: num_turns={turns}"
        )));
    }
    match v.get("stopReason").and_then(Value::as_str) {
        Some("end_turn") | None => {}
        Some(other) => {
            return Err(refused(format!(
                "grok-build infer-grade run stopped on `{}`, not end_turn",
                crate::quote::quoted(other)
            )));
        }
    }
    let text = if with_schema {
        let structured = v
            .get("structuredOutput")
            .ok_or_else(|| InferGradeError::Execution {
                seat,
                detail: "the schema was requested but the answer carries no structuredOutput"
                    .to_owned(),
            })?;
        serde_json::to_string(structured).map_err(|e| InferGradeError::Execution {
            seat,
            detail: format!("structuredOutput serialization: {e}"),
        })?
    } else {
        v.get("text")
            .and_then(Value::as_str)
            .ok_or_else(|| InferGradeError::Execution {
                seat,
                detail: "the answer carries no text".to_owned(),
            })?
            .to_owned()
    };
    Ok(Read {
        text,
        usage_observed: tokens_observed(v.get("usage"), "input_tokens", "output_tokens"),
        observed_model: single_model(v.get("modelUsage")),
    })
}

/// `copilot -p --output-format json`: JSONL events (measured 1.0.77) — one `assistant.message`
/// with an empty `toolRequests`, no `tool.*` event, a terminal `result` with its usage.
fn read_copilot(bytes: &[u8]) -> Result<Read, InferGradeError> {
    let seat = Cli::Copilot.seat();
    let text = std::str::from_utf8(bytes).map_err(|e| InferGradeError::Execution {
        seat,
        detail: format!("stdout is not utf-8: {e}"),
    })?;
    let mut message: Option<String> = None;
    let mut model = None;
    let mut usage_observed = false;
    let mut exit_code = None;
    for (index, line) in text
        .lines()
        .filter(|line| !line.trim().is_empty())
        .enumerate()
    {
        let event: Value = serde_json::from_str(line).map_err(|e| InferGradeError::Execution {
            seat,
            detail: format!("JSONL line {}: {e}", index + 1),
        })?;
        let kind = event.get("type").and_then(Value::as_str).unwrap_or("");
        let data = event.get("data");
        if kind.starts_with("tool") || kind.contains("tool_request") {
            return Err(refused(format!(
                "copilot infer-grade run emitted a tool event `{}` with no tool available",
                crate::quote::quoted(kind)
            )));
        }
        match kind {
            "assistant.message" => {
                let asks = data
                    .and_then(|d| d.get("toolRequests"))
                    .and_then(Value::as_array)
                    .map_or(0, Vec::len);
                if asks != 0 {
                    return Err(refused(format!(
                        "copilot infer-grade run requested {asks} tool(s) with no tool available"
                    )));
                }
                message = data
                    .and_then(|d| d.get("content"))
                    .and_then(Value::as_str)
                    .map(str::to_owned);
                model = data
                    .and_then(|d| d.get("model"))
                    .and_then(Value::as_str)
                    .map(str::to_owned);
            }
            "result" => {
                exit_code = event.get("exitCode").and_then(Value::as_i64);
                usage_observed = event.get("usage").is_some_and(Value::is_object);
            }
            _ => {}
        }
    }
    if exit_code.is_some_and(|c| c != 0) {
        return Err(InferGradeError::Execution {
            seat,
            detail: format!(
                "copilot's result reports exit code {}",
                exit_code.unwrap_or(0)
            ),
        });
    }
    let text = message.ok_or_else(|| InferGradeError::Execution {
        seat,
        detail: "no assistant.message in the answer".to_owned(),
    })?;
    Ok(Read {
        text,
        usage_observed,
        observed_model: model,
    })
}

#[cfg(all(test, unix))]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    /// A scripted CLI: the measured `--version` line, then the body for a call.
    fn scripted(name: &str, version_line: &str, body: &str) -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().expect("tempdir");
        let bin = dir.path().join(name);
        crate::fake_program::executable(
            &bin,
            &format!(
                "#!/bin/sh\nset -eu\nif [ \"${{1:-}}\" = --version ]; then printf '%s\\n' '{version_line}'; exit 0; fi\n{body}\n"
            ),
        );
        (dir, bin)
    }

    fn schema_request(model: &str) -> HarnessInferRequest {
        let mut request = HarnessInferRequest::new("classify this", model);
        request.schema = Some(serde_json::json!({
            "type": "object",
            "required": ["label"],
            "properties": {"label": {"type": "string"}},
        }));
        request
    }

    // The measured claude answer (2.1.280, 2026-09-22), abridged to the read fields.
    const CLAUDE_OK: &str = r#"cat >/dev/null; printf '%s\n' '{"type":"result","subtype":"success","is_error":false,"result":"{\"label\":\"ok\"}","structured_output":{"label":"ok"},"num_turns":2,"permission_denials":[],"usage":{"input_tokens":2,"output_tokens":53},"modelUsage":{"claude-fable-5-1":{"inputTokens":2,"outputTokens":53}},"total_cost_usd":0.84}'"#;

    #[tokio::test]
    async fn one_shot_inference_uses_a_disposable_working_directory() {
        let dir = tempfile::tempdir().unwrap();
        let capture = dir.path().join("cwd");
        let quote = capture.display().to_string().replace('\'', "'\\''");
        let body = format!("pwd > '{quote}'\n{CLAUDE_OK}");
        let (_script, bin) = scripted("claude", "2.1.280 (Claude Code)", &body);
        OneShotExec::with_command(Cli::Claude, &bin)
            .run(schema_request("claude-code/default"))
            .await
            .expect("fixture answer");
        let cwd = std::fs::read_to_string(capture).unwrap();
        let scratch = PathBuf::from(cwd.trim());
        assert_ne!(scratch, std::env::current_dir().unwrap());
        assert!(!scratch.exists(), "scratch removed after the call");
    }

    #[tokio::test]
    async fn claude_answers_the_schema_and_names_the_responder() {
        let (_dir, bin) = scripted("claude", "2.1.280 (Claude Code)", CLAUDE_OK);
        let seat = OneShotExec::with_command(Cli::Claude, &bin);
        let out = seat
            .run(schema_request("claude-code/default"))
            .await
            .expect("the measured answer reads");
        assert_eq!(out.output, r#"{"label":"ok"}"#);
        assert!(out.usage_observed);
        assert_eq!(out.observed_model.as_deref(), Some("claude-fable-5-1"));
        assert_eq!(out.attested_version, (2, 1));
    }

    #[tokio::test]
    async fn claude_refuses_a_permission_ask_and_an_error_answer() {
        let denial = r#"cat >/dev/null; printf '%s\n' '{"type":"result","subtype":"success","is_error":false,"result":"x","permission_denials":[{"tool_name":"Bash"}],"usage":{"input_tokens":1,"output_tokens":1},"modelUsage":{"m":{}}}'"#;
        let (_dir, bin) = scripted("claude", "2.1.280 (Claude Code)", denial);
        let err = OneShotExec::with_command(Cli::Claude, &bin)
            .run(HarnessInferRequest::new("q", "claude-code/default"))
            .await
            .expect_err("a tool ask refuses");
        assert!(err.to_string().contains("permission"), "{err}");
        let error = r#"cat >/dev/null; printf '%s\n' '{"type":"result","subtype":"success","is_error":true,"result":"Not logged in · Please run /login","usage":{},"modelUsage":{}}'"#;
        let (_dir, bin) = scripted("claude", "2.1.280 (Claude Code)", error);
        let err = OneShotExec::with_command(Cli::Claude, &bin)
            .run(HarnessInferRequest::new("q", "claude-code/default"))
            .await
            .expect_err("the CLI's own error is the witness");
        assert!(err.to_string().contains("Not logged in"), "{err}");
    }

    /// A run that stops before answering (exit 1, empty `result`) is said by its subtype,
    /// reason, errors and turns — the empty « claude answered an error: » a person once saw
    /// on the authoring card taught nothing.
    #[tokio::test]
    async fn claude_names_an_error_that_carries_no_message() {
        let stopped = r#"cat >/dev/null; printf '%s\n' '{"type":"result","subtype":"error_max_turns","is_error":true,"num_turns":2,"terminal_reason":"max_turns","errors":["Reached maximum number of turns (1)"],"usage":{},"modelUsage":{}}'; exit 1"#;
        let (_dir, bin) = scripted("claude", "2.1.283 (Claude Code)", stopped);
        let err = OneShotExec::with_command(Cli::Claude, &bin)
            .run(HarnessInferRequest::new("q", "claude-code/default"))
            .await
            .expect_err("an error answer refuses");
        let said = err.to_string();
        for needle in [
            "error_max_turns",
            "terminal reason max_turns",
            "Reached maximum number of turns (1)",
            "after 2 turn(s)",
        ] {
            assert!(said.contains(needle), "{needle} missing from: {said}");
        }
        assert!(!said.trim_end().ends_with("answered an error:"), "{said}");
        // Nothing to name at all still says so in words.
        let bare = r#"cat >/dev/null; printf '%s\n' '{"type":"result","is_error":true}'; exit 1"#;
        let (_dir, bin) = scripted("claude", "2.1.283 (Claude Code)", bare);
        let err = OneShotExec::with_command(Cli::Claude, &bin)
            .run(HarnessInferRequest::new("q", "claude-code/default"))
            .await
            .expect_err("an error answer refuses");
        assert!(err.to_string().contains("without any message"), "{err}");
    }

    /// A Claude Code whose first typed answer misses the schema: the redone answer closes on
    /// its third turn. Under a lower `--max-turns` it stops as the measured one does (2.1.354,
    /// 2026-12-21: exit 1, `error_max_turns`, one turn past the limit); a text answer takes one.
    const CLAUDE_REPAIRS_ONCE: &str = r#"cat >/dev/null
limit= typed= flag=
for arg in "$@"; do
  case "$flag" in --max-turns) limit=$arg;; --json-schema) typed=yes;; esac
  flag=$arg
done
if [ -n "$typed" ] && [ "$limit" -lt 3 ]; then
  printf '{"type":"result","subtype":"error_max_turns","is_error":true,"num_turns":%s,"stop_reason":"tool_use","terminal_reason":"max_turns","errors":["Reached maximum number of turns (%s)"],"permission_denials":[],"usage":{"input_tokens":2,"output_tokens":2104},"modelUsage":{}}\n' "$((limit + 1))" "$limit"
  exit 1
fi
printf '{"type":"result","subtype":"success","is_error":false,"result":"limit %s","structured_output":{"label":"ok"},"num_turns":3,"permission_denials":[],"usage":{"input_tokens":2,"output_tokens":53},"modelUsage":{"claude-sonnet-5-5":{}}}\n' "$limit""#;

    /// #2576 · a typed answer has room for the application's own repair of it; an untyped call
    /// keeps its single turn.
    #[tokio::test]
    async fn a_typed_answer_the_application_redoes_once_is_served() {
        let (_dir, bin) = scripted("claude", "2.1.354 (Claude Code)", CLAUDE_REPAIRS_ONCE);
        let seat = OneShotExec::with_command(Cli::Claude, &bin);
        let typed = seat
            .run(schema_request("claude-code/default"))
            .await
            .expect("the redone answer fits in the turns of a typed call");
        assert_eq!(typed.output, r#"{"label":"ok"}"#);
        let untyped = seat
            .run(HarnessInferRequest::new("q", "claude-code/default"))
            .await
            .expect("a text answer");
        assert_eq!(untyped.output, "limit 1");
    }

    /// #2576 · a typed answer stopped at the limit that asked for a tool was shown one: it is
    /// the final failure it was on 0.129.0, never replayed.
    #[tokio::test]
    async fn an_answer_out_of_turns_that_asked_for_a_tool_is_final() {
        use nika_error::traits::NikaErrorCode as _;
        let asked = r#"cat >/dev/null; printf '%s\n' '{"type":"result","subtype":"error_max_turns","is_error":true,"num_turns":8,"terminal_reason":"max_turns","errors":["Reached maximum number of turns (7)"],"permission_denials":[{"tool_name":"Bash","tool_use_id":"t","tool_input":{}}],"usage":{},"modelUsage":{}}'; exit 1"#;
        let (_dir, bin) = scripted("claude", "2.1.354 (Claude Code)", asked);
        let error = OneShotExec::with_command(Cli::Claude, &bin)
            .run(schema_request("claude-code/default"))
            .await
            .expect_err("no typed answer came back");
        assert!(!error.is_transient(), "{error:?}");
        assert!(
            error.to_string().contains("it stopped at its turn limit"),
            "{error}"
        );
    }

    /// #2576 · a typed answer still unfinished at the limit says so, and is the transient class
    /// a task's `retry:` replays: no tool could run, so nothing happened. An untyped call
    /// stopped there keeps the final failure it was.
    #[tokio::test]
    async fn a_typed_answer_out_of_turns_says_so_and_may_be_retried() {
        use nika_error::traits::NikaErrorCode as _;
        let stopped = r#"cat >/dev/null; printf '%s\n' '{"type":"result","subtype":"error_max_turns","is_error":true,"num_turns":8,"stop_reason":"tool_use","terminal_reason":"max_turns","errors":["Reached maximum number of turns (7)"],"usage":{},"modelUsage":{}}'; exit 1"#;
        let (_dir, bin) = scripted("claude", "2.1.354 (Claude Code)", stopped);
        let seat = OneShotExec::with_command(Cli::Claude, &bin);
        let typed = seat
            .run(schema_request("claude-code/default"))
            .await
            .expect_err("no typed answer came back");
        assert_eq!(
            typed.to_string(),
            "infer-grade seat `claude-code`: the typed answer did not fit in the 7 turns this \
             call allows, the application's own repairs of it included (error_max_turns)"
        );
        assert!(typed.is_transient(), "{typed:?}");
        let untyped = seat
            .run(HarnessInferRequest::new("q", "claude-code/default"))
            .await
            .expect_err("an untyped call stopped at its limit");
        assert!(
            untyped.to_string().contains("it stopped at its turn limit"),
            "{untyped}"
        );
        assert!(!untyped.is_transient(), "{untyped:?}");
    }

    /// NIK-385 · an attestation that started and did not answer inside the probe deadline is
    /// unanswered, never a refusal: the clock is paused, so the 30 s pass at once.
    #[tokio::test(start_paused = true)]
    async fn an_attestation_past_the_deadline_is_unanswered_not_refused() {
        let dir = tempfile::tempdir().expect("tempdir");
        let bin = dir.path().join("claude");
        crate::fake_program::executable(&bin, "#!/bin/sh\nexec sleep 600\n");
        let err = OneShotExec::with_command(Cli::Claude, &bin)
            .run(HarnessInferRequest::new("q", "claude-code/default"))
            .await
            .expect_err("--version never answers");
        let InferGradeError::Unanswered { seat, detail } = &err else {
            panic!("an unanswered attestation, got {err:?}");
        };
        assert_eq!(*seat, Cli::Claude.seat());
        assert_eq!(
            *detail,
            format!(
                "spawn-time attestation of `{}`: `--version` did not answer in 30s; {}",
                bin.display(),
                crate::probe::DEADLINE_REMEDY
            )
        );
    }

    #[tokio::test]
    async fn a_claude_below_the_pin_or_without_its_product_name_never_runs() {
        let (_dir, bin) = scripted("claude", "1.0.9 (Claude Code)", CLAUDE_OK);
        let err = OneShotExec::with_command(Cli::Claude, &bin)
            .run(HarnessInferRequest::new("q", "claude-code/default"))
            .await
            .expect_err("below the floor");
        assert!(err.to_string().contains("1.0"), "{err}");
        let (_dir, bin) = scripted("claude", "2.1.280", CLAUDE_OK);
        let err = OneShotExec::with_command(Cli::Claude, &bin)
            .run(HarnessInferRequest::new("q", "claude-code/default"))
            .await
            .expect_err("no product name");
        assert!(err.to_string().contains("Claude Code"), "{err}");
    }

    // The measured grok answer (1.0.40, 2026-09-22), abridged.
    const GROK_OK: &str = r#"printf '%s\n' '{"text":"{\"label\":\"ok\"}","structuredOutput":{"label":"ok"},"stopReason":"end_turn","num_turns":1,"usage":{"input_tokens":21789,"output_tokens":117},"modelUsage":{"grok-4.7-build":{"inputTokens":21789,"outputTokens":117}},"total_cost_usd":0.017}'"#;

    #[tokio::test]
    async fn grok_answers_the_schema_and_a_second_turn_refuses() {
        let (_dir, bin) = scripted("grok", "grok 1.0.40 (eb1a2256660d) [stable]", GROK_OK);
        let out = OneShotExec::with_command(Cli::Grok, &bin)
            .run(schema_request("xai/grok-4.7"))
            .await
            .expect("the measured answer reads");
        assert_eq!(out.output, r#"{"label":"ok"}"#);
        assert_eq!(out.observed_model.as_deref(), Some("grok-4.7-build"));
        assert!(out.usage_observed);
        let two = GROK_OK.replace(r#""num_turns":1"#, r#""num_turns":2"#);
        let (_dir, bin) = scripted("grok", "grok 1.0.40 (eb1a2256660d) [stable]", &two);
        let err = OneShotExec::with_command(Cli::Grok, &bin)
            .run(HarnessInferRequest::new("q", "xai/grok-4.7"))
            .await
            .expect_err("two turns refuse");
        assert!(err.to_string().contains("single_turn"), "{err}");
    }

    // The measured copilot JSONL (1.0.77, 2026-09-22), abridged to the read events.
    const COPILOT_OK: &str = r#"printf '%s\n' '{"type":"session.tools_updated","data":{"model":"mai-code-1.1-flash"}}' '{"type":"assistant.message","data":{"content":"OK","model":"mai-code-1.1-flash","toolRequests":[]}}' '{"type":"result","exitCode":0,"usage":{"premiumRequests":1}}'"#;

    #[tokio::test]
    async fn copilot_answers_text_and_a_tool_request_refuses() {
        let (_dir, bin) = scripted("copilot", "GitHub Copilot CLI 1.0.77.", COPILOT_OK);
        let out = OneShotExec::with_command(Cli::Copilot, &bin)
            .run(HarnessInferRequest::new("q", "copilot/default"))
            .await
            .expect("the measured answer reads");
        assert_eq!(out.output, "OK");
        assert_eq!(out.observed_model.as_deref(), Some("mai-code-1.1-flash"));
        assert!(out.usage_observed);
        let asked = COPILOT_OK.replace(
            r#""toolRequests":[]"#,
            r#""toolRequests":[{"name":"bash"}]"#,
        );
        let (_dir, bin) = scripted("copilot", "GitHub Copilot CLI 1.0.77.", &asked);
        let err = OneShotExec::with_command(Cli::Copilot, &bin)
            .run(HarnessInferRequest::new("q", "copilot/default"))
            .await
            .expect_err("a tool request refuses");
        assert!(err.to_string().contains("tool"), "{err}");
    }

    #[test]
    fn the_model_rides_only_for_the_seats_own_provider_and_never_as_default() {
        assert_eq!(
            model_arg(Cli::Claude, "anthropic/claude-sonnet-4-5"),
            Some("claude-sonnet-4-5")
        );
        assert_eq!(model_arg(Cli::Claude, "claude-code/sonnet"), Some("sonnet"));
        assert_eq!(model_arg(Cli::Claude, "claude-code/default"), None);
        assert_eq!(model_arg(Cli::Claude, "openai/gpt-5.5"), None);
        assert_eq!(model_arg(Cli::Grok, "xai/grok-4.7"), Some("grok-4.7"));
        assert_eq!(model_arg(Cli::Copilot, "github/gpt-5.4"), Some("gpt-5.4"));
        assert_eq!(model_arg(Cli::Copilot, "mock/echo"), None);
    }

    #[test]
    fn every_seat_argv_disables_its_tools_and_bounds_its_turns() {
        let request = schema_request("claude-code/sonnet");
        let (args, stdin) = OneShotExec::new(Cli::Claude).argv(&request);
        let joined: Vec<String> = args
            .iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert!(
            joined
                .windows(2)
                .any(|w| w[0] == "--tools" && w[1].is_empty()),
            "{joined:?}"
        );
        assert!(
            joined
                .windows(2)
                .any(|w| w[0] == "--max-turns" && w[1] == "7"),
            "a typed answer has the turns of its repairs: {joined:?}"
        );
        // The person's own MCP servers, hooks, plugins and CLAUDE.md stay out: `--tools ""`
        // alone left 180 MCP tools in the call.
        assert!(
            joined.iter().any(|a| a == "--strict-mcp-config"),
            "{joined:?}"
        );
        assert!(
            joined
                .windows(2)
                .any(|w| w[0] == "--setting-sources" && w[1].is_empty()),
            "{joined:?}"
        );
        assert!(
            joined
                .windows(2)
                .any(|w| w[0] == "--model" && w[1] == "sonnet")
        );
        assert!(joined.iter().any(|a| a == "--json-schema"));
        assert!(stdin.is_some_and(|s| s.starts_with("classify this")));
        let (args, stdin) = OneShotExec::new(Cli::Grok).argv(&schema_request("xai/grok-4.7"));
        let joined: Vec<String> = args
            .iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert!(
            joined
                .windows(2)
                .any(|w| w[0] == "--tools" && w[1].is_empty())
        );
        assert!(
            joined
                .windows(2)
                .any(|w| w[0] == "-p" && w[1] == "classify this")
        );
        assert!(stdin.is_none());
        let (args, _) =
            OneShotExec::new(Cli::Copilot).argv(&HarnessInferRequest::new("q", "copilot/default"));
        let joined: Vec<String> = args
            .iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert!(joined.iter().any(|a| a == "--available-tools"));
        assert!(joined.iter().any(|a| a == "--no-ask-user"));
    }

    /// #2372 · a Claude Code older than the first version measured to take `--effort` refuses
    /// the effort before its call; the measured version carries it, the level as asked.
    #[tokio::test]
    async fn the_effort_rides_only_a_claude_code_measured_to_take_it() {
        let room = tempfile::tempdir().expect("room");
        let args = room.path().join("args");
        let body = format!("printf '%s\\n' \"$@\" > '{}'\n{CLAUDE_OK}", args.display());
        let request = || schema_request("claude-code/default").with_effort(Some("low".to_owned()));
        let (_old, old) = scripted("claude", "2.1.280 (Claude Code)", &body);
        let err = OneShotExec::with_command(Cli::Claude, &old)
            .run(request())
            .await
            .expect_err("2.1.280 was not measured to take --effort");
        assert!(
            err.to_string()
                .contains("answered 2.1.280, older than 2.1.347"),
            "{err}"
        );
        assert!(!args.exists(), "the call never started");
        let (_new, new) = scripted("claude", "2.1.347 (Claude Code)", &body);
        let out = OneShotExec::with_command(Cli::Claude, &new)
            .run(request())
            .await
            .expect("the measured version carries the effort");
        let sent = std::fs::read_to_string(&args).expect("the call's argv");
        let sent: Vec<&str> = sent.lines().collect();
        assert!(
            sent.windows(2).any(|w| w[0] == "--effort" && w[1] == "low"),
            "{sent:?}"
        );
        assert_eq!(
            (
                out.effort_option.as_deref(),
                out.transmitted_effort.as_deref()
            ),
            (Some("--effort"), Some("low"))
        );
    }

    /// A `--version` answer's patch is read after the judged `MAJOR.MINOR.`; none reads 0.
    #[test]
    fn the_full_version_reads_the_patch_or_zero() {
        assert_eq!(full_version("2.1.347 (Claude Code)", (2, 1)), (2, 1, 347));
        assert_eq!(
            full_version("GitHub Copilot CLI 1.0.100.\nRun 'copilot update'", (1, 0)),
            (1, 0, 100)
        );
        assert_eq!(full_version("grok 1.0 [stable]", (1, 0)), (1, 0, 0));
    }

    /// #2372 · Claude Code takes `--effort`, Copilot CLI `--reasoning-effort`, each with the
    /// level exactly as asked; no effort asked, no flag.
    #[test]
    fn each_cli_carries_an_effort_with_its_own_flag() {
        let joined = |cli: Cli, effort: Option<&str>| {
            let request = HarnessInferRequest::new("q", "claude-code/default")
                .with_effort(effort.map(str::to_owned));
            let (args, _) = OneShotExec::new(cli).argv(&request);
            args.iter()
                .map(|a| a.to_string_lossy().into_owned())
                .collect::<Vec<String>>()
        };
        for (cli, flag) in [
            (Cli::Claude, "--effort"),
            (Cli::Copilot, "--reasoning-effort"),
        ] {
            let args = joined(cli, Some("low"));
            assert!(
                args.windows(2).any(|w| w[0] == flag && w[1] == "low"),
                "{args:?}"
            );
            assert!(!joined(cli, None).iter().any(|a| a == flag));
            assert_eq!(
                nika_types::access::HarnessRuntime::lookup(cli.seat())
                    .and_then(|row| row.one_shot_effort)
                    .map(|effort| effort.flag),
                Some(flag)
            );
        }
    }

    /// Each one-shot CLI is a host program: with hosts off, a stub under its name that would
    /// write a marker for any call is refused at the identity probe as a binary that cannot be
    /// spawned, and never starts. The same stub with hosts started runs.
    #[tokio::test]
    async fn a_one_shot_cli_never_starts_while_hosts_are_off() {
        use nika_error::traits::NikaErrorCode as _;
        for cli in [Cli::Claude, Cli::Grok, Cli::Copilot] {
            let dir = tempfile::tempdir().expect("tempdir");
            let bin = dir.path().join(cli.command());
            crate::fake_program::executable(&bin, "#!/bin/sh\n: > \"$0.started\"\n");
            let marker = bin.with_extension("started");
            let off = OneShotExec {
                cli,
                command: bin.clone(),
                hosts: crate::hosts::Hosts::Off,
            };
            let request = || HarnessInferRequest::new("q", "claude-code/default");
            let error = off.run(request()).await.expect_err("an absent host");
            let shown = bin.display();
            assert_eq!(
                error.to_string(),
                format!(
                    "infer-grade seat `{}` failed: cannot spawn `{shown} --version`: `{shown}` is \
                     not started: NIKA_HARNESS_HOSTS=off keeps every host program absent (set \
                     NIKA_HARNESS_HOSTS=on to start it)",
                    cli.seat()
                ),
                "{cli:?}"
            );
            assert_eq!(error.nika_code().to_string(), "NIKA-430");
            assert!(!marker.exists(), "{cli:?} started under the switch");
            let started = OneShotExec::with_command(cli, &bin).run(request()).await;
            assert!(started.is_err(), "the stub prints no version: {started:?}");
            assert!(
                marker.exists(),
                "{cli:?}: the same stub runs when hosts start"
            );
        }
    }

    /// A failed turn's stderr is quoted on one line, its key masked and its path dropped.
    #[tokio::test]
    async fn a_failed_turn_quotes_its_stderr_without_a_key_or_a_path() {
        let body = "cat >/dev/null\n\
                    printf '%s\\n' 'error: invalid key sk-ant-abcdefghijklmnopqrstuvwxyz0123' \
                    '  read from /Users/someone/.claude/auth.json' >&2\n\
                    exit 2";
        let (_dir, bin) = scripted("claude", "2.1.280 (Claude Code)", body);
        let err = OneShotExec::with_command(Cli::Claude, &bin)
            .run(HarnessInferRequest::new("q", "claude-code/default"))
            .await
            .expect_err("exit 2 refuses");
        assert_eq!(
            err.witness(),
            "claude exited exit status: 2 · error: invalid key … read from"
        );
    }

    /// The CLI's own error answer is quoted with its key masked.
    #[tokio::test]
    async fn an_error_answer_is_quoted_without_a_key() {
        let body = r#"cat >/dev/null; printf '%s\n' '{"type":"result","subtype":"success","is_error":true,"result":"bad key sk-ant-abcdefghijklmnopqrstuvwxyz0123","usage":{},"modelUsage":{}}'"#;
        let (_dir, bin) = scripted("claude", "2.1.280 (Claude Code)", body);
        let err = OneShotExec::with_command(Cli::Claude, &bin)
            .run(HarnessInferRequest::new("q", "claude-code/default"))
            .await
            .expect_err("the CLI's own error is the witness");
        assert_eq!(err.witness(), "claude answered an error: bad key …");
    }

    /// A version line that does not name the product is quoted with its key masked.
    #[test]
    fn a_version_line_without_the_product_is_quoted_without_a_key() {
        let err = judge_identity(
            Cli::Claude,
            Path::new("claude"),
            "2.1.280 (key abcdefghijklmnopqrstuvwxyz0123)\n",
        )
        .expect_err("no product name");
        assert_eq!(
            err.witness(),
            "spawn-time attestation of `claude`: `--version` answered 2.1 without naming \
             `Claude Code` (\"2.1.280 (key …)\") — this binary is not the seat it claims to be"
        );
    }

    /// Every field of a Claude error answer is quoted: the subtype, the terminal reason and
    /// the error list lose their keys, and the list is bounded like any reason.
    #[test]
    fn every_field_of_a_claude_error_answer_is_quoted() {
        let answer = serde_json::json!({
            "subtype": "sk-abcdefghijklmnopqrstuvwxyz0123",
            "terminal_reason": "aborted_by_key_ghp_abcdefghijklmnopqrstuvwxyz",
            "errors": ["key sk-ant-abcdefghijklmnopqrstuvwxyz0123 refused"],
            "num_turns": 1,
        });
        assert_eq!(
            claude_error(&answer, ""),
            "claude answered an error without a message · … · terminal reason … · key … \
             refused · after 1 turn(s)"
        );
        let long = serde_json::json!({"errors": ["word ".repeat(100)]});
        assert_eq!(
            claude_error(&long, ""),
            format!(
                "claude answered an error without a message · {}",
                "word ".repeat(48).trim_end()
            )
        );
    }

    /// A Grok stop reason is quoted: a short one whole, a key-like one masked.
    #[test]
    fn a_grok_stop_reason_is_quoted() {
        for (reason, shown) in [
            ("max_tokens", "max_tokens"),
            ("stop_by_key_sk-abcdefghijklmnopqrstuv", "…"),
        ] {
            let answer = format!(r#"{{"text":"x","stopReason":"{reason}","num_turns":1}}"#);
            let err = read_grok(answer.as_bytes(), false)
                .err()
                .expect("not end_turn");
            assert_eq!(
                err.witness(),
                format!("grok-build infer-grade run stopped on `{shown}`, not end_turn")
            );
        }
    }

    /// A Copilot tool event kind is quoted: a short one whole, a key-like one masked.
    #[test]
    fn a_copilot_tool_event_kind_is_quoted() {
        for (kind, shown) in [
            ("tool.execution_start", "tool.execution_start"),
            ("tool_request_sk-abcdefghijklmnopqrstuvwxyz", "…"),
        ] {
            let events = format!("{{\"type\":\"{kind}\"}}\n");
            let err = read_copilot(events.as_bytes()).err().expect("a tool event");
            assert_eq!(
                err.witness(),
                format!(
                    "copilot infer-grade run emitted a tool event `{shown}` with no tool available"
                )
            );
        }
    }
}
