// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
//! The audited ACP completion profiles (Claude Code · Codex), never a generic agent permission.
use futures_core::Stream;
use nika_kernel::ai::harness::{HarnessError, HarnessEvent, HarnessRequest, TurnFailureCategory};
use nika_kernel::ai::provider::StopReason;
use serde_json::{Value, json};
use std::{fmt::Write as _, pin::Pin};

pub(crate) mod activity;
mod call;
pub(crate) mod codex;

pub(crate) use call::{Deadline, Door, Failure, Milestone, Opened, Phase, Progress, conclude};

/// The one wire stop a completion profile accepts: the driver refuses every other before the
/// turn closes, so an accepted answer's stop reason is observed (the kernel's canonical
/// `end_turn`), and a failed call has none.
pub(crate) const ACCEPTED_STOP: &str = "end_turn";

fn safe_error(error: &HarnessError) -> String {
    // Authoring tells every failure in its own words, never the adapter's stderr or JSON-RPC
    // text: the run path quotes the app's refusal after its sentence (#2375), and a refused
    // account is recognised here by the sentence that refusal opens with.
    match error {
        error if crate::client::is_signed_out(error) => {
            "ACP authoring unavailable: the app refused this account (its sign-in has expired or was revoked, or its plan or client is not served); sign in again or check the plan in that app, then retry; no fallback".into()
        }
        HarnessError::Unavailable { .. } => "ACP authoring unavailable: check the installed adapter, version and account; no fallback".into(),
        HarnessError::Refused { .. } => "ACP authoring refused: the audited ACP completion profile, selected model or text-only contract was not satisfied; no answer accepted".into(),
        // Nika's own words about the offer (never adapter text): verbatim,
        // so the author sees the exact option, value and discovered offer.
        HarnessError::Selection { reason, .. } | HarnessError::SelectionAfterPrompt { reason } => {
            format!("ACP authoring refused: {reason}; no answer accepted")
        }
        // The adapter's report about the turn, told by its own category (a closed word, never
        // its title): no refusal of the profile, no transport loss.
        HarnessError::TurnFailed { category, .. } => {
            let what = match category {
                TurnFailureCategory::Limit => "a limit it reached, without saying which",
                TurnFailureCategory::Request => "a request the provider rejected",
                TurnFailureCategory::Service => "a service failure",
                TurnFailureCategory::Access => "a denial by the account or a policy",
                _ => "a failed turn",
            };
            format!("ACP authoring failed: the harness reported {what}; no answer accepted")
        }
        _ => "ACP authoring transport ended before a complete answer; no answer accepted".into(),
    }
}

pub(crate) const MAX_ANSWER: usize = 512 * 1024;
const NAME: &str = "@agentclientprotocol/claude-agent-acp";

/// The claude-agent-acp releases the profile was measured on, the recommended one first, each
/// with whether a Session conversation (Nika's tool server mounted) was measured on it. 0.81.1
/// (2026-09 to 2026-12): every role. 0.118.1 (it bundles Claude Code 2.1.347, measured 2026-12-17
/// on a signed-in subscription): the one-shots, whose options (no tools, strict MCP, no settings,
/// one turn, nothing persisted) reach Claude Code as on 0.81.1 and whose turns send only the
/// updates `judge_update` admits; and a conversation, whose MCP tool asks name the server and no
/// tool, read by the call's announcement (`conversation::claude_update_ask`). 0.119.0 (Claude
/// Code 2.1.353, measured 2026-12-22 beside 0.118.1): every role, as on 0.118.1 (the same
/// command lines, the same asks, no tool, no write and no instruction of the person in a
/// one-shot). It sends a thought whole, when it ends, so it is admitted and not recommended
/// (`HarnessBoundary::CLAUDE_AGENT_ACP_119`).
const CLAUDE_MEASURED: [(&str, bool); 3] = [("0.118.1", true), ("0.119.0", true), ("0.81.1", true)];

/// The claude-agent-acp release the profile names: the recommended one.
const VERSION: &str = CLAUDE_MEASURED[0].0;

/// Which role the audited profile serves. Only the words of a refusal differ: the identity
/// and the admission are the same for every role; a one-shot's options and judgments are the
/// same for both one-shots, and a conversation has its own ([`conversation_profile`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Completion {
    /// A conversational or Compiler authoring round.
    Authoring,
    /// One Run `infer:` task declared over `run.access.protocol: acp`.
    Infer,
    /// A Session conversation the agent leads with Nika's tools (`crate::conversation`).
    Conversation,
}

impl Completion {
    /// The subject of every refusal this profile speaks.
    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Authoring => "ACP authoring",
            Self::Infer => "ACP infer",
            Self::Conversation => "ACP conversation",
        }
    }
}

/// Whose audited profile a one-shot runs under: each adapter closes its tool surface its own
/// way before the prompt (Claude Code through its SDK options, Codex through its config,
/// proven at spawn, and a read-only session mode).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Profile {
    /// claude-agent-acp 0.118.1, 0.119.0 and 0.81.1 ([`CLAUDE_MEASURED`]).
    ClaudeCode,
    /// codex-acp 2.16.1 (codex 0.178.0) and 1.13.1 (codex 0.156.1).
    Codex,
}

impl Profile {
    /// The profile a registry seat carries, when it has one.
    pub(crate) fn for_seat(seat: &str) -> Option<Self> {
        match seat {
            "claude-code" => Some(Self::ClaudeCode),
            "codex" => Some(Self::Codex),
            _ => None,
        }
    }

    /// The registry seat this profile is audited for: the inverse of [`Self::for_seat`].
    pub(crate) const fn seat(self) -> &'static str {
        match self {
            Self::ClaudeCode => "claude-code",
            Self::Codex => "codex",
        }
    }

    const fn identity(self) -> (&'static str, &'static str) {
        match self {
            Self::ClaudeCode => (NAME, VERSION),
            Self::Codex => (codex::NAME, codex::VERSION),
        }
    }

    /// The adapter version the profile names, one it was audited on.
    pub(crate) const fn version(self) -> &'static str {
        self.identity().1
    }

    /// Every adapter version the profile was audited on for `role`, the one it names first: a
    /// conversation only where one was measured.
    pub(crate) fn versions(self, role: Completion) -> Vec<&'static str> {
        match self {
            Self::ClaudeCode => (CLAUDE_MEASURED.iter())
                .filter(|(_, conversation)| role != Completion::Conversation || *conversation)
                .map(|(adapter, _)| *adapter)
                .collect(),
            Self::Codex => (codex::MEASURED.iter())
                .filter(|measured| role != Completion::Conversation || measured.conversation)
                .map(|measured| measured.adapter)
                .collect(),
        }
    }
}

/// What the measured releases of the seat `seat`'s adapter serve, when a Session conversation
/// was not measured on all of them: the releases measured for one-shots only serve `agent:` and
/// `infer:`, and a Session conversation refuses there, so it stays on a release it was measured
/// on. The sentence `nika doctor` adds to its advice to update an adapter. `None` for a seat
/// with no audited profile, one whose every measured release serves a conversation, and one
/// with no release measured for a conversation.
#[must_use]
pub fn conversation_note(seat: &str) -> Option<String> {
    let profile = Profile::for_seat(seat)?;
    let conversing = profile.versions(Completion::Conversation);
    let one_shots: Vec<&str> = (profile.versions(Completion::Infer).into_iter())
        .filter(|release| !conversing.contains(release))
        .collect();
    let kept = *conversing.first()?;
    if one_shots.is_empty() {
        return None;
    }
    let (one_shots, conversing) = (one_shots.join(" and "), conversing.join(" and "));
    Some(format!(
        "{one_shots} serves `agent:` and `infer:`; a Session conversation is measured only on \
         {conversing} and refuses on {one_shots}, so it stays on {kept} until a newer release is \
         measured for it"
    ))
}

/// One audited one-shot: the role that asked and the adapter profile it runs under.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct OneShot {
    pub(crate) role: Completion,
    pub(crate) profile: Profile,
}

impl OneShot {
    /// The subject of every refusal this one-shot speaks.
    pub(crate) const fn label(self) -> &'static str {
        self.role.label()
    }

    /// The options sent with `session/new` before any prompt, when the profile has any: Claude
    /// Code's audited options, its thinking shown ([`show_thinking`]); Codex none.
    pub(crate) fn session_meta(self) -> Option<Value> {
        match self.profile {
            Profile::ClaudeCode => Some(profile()),
            Profile::Codex => None,
        }
    }

    /// The session mode applied and read back before the prompt, when the profile needs one.
    pub(crate) const fn required_mode(self) -> Option<&'static str> {
        match self.profile {
            Profile::ClaudeCode => None,
            Profile::Codex => Some(codex::MODE),
        }
    }

    /// The adapter version the profile names, one it was audited on.
    pub(crate) const fn version(self) -> &'static str {
        self.profile.version()
    }
}

pub(crate) fn refusal(reason: &str) -> HarnessError {
    HarnessError::Refused {
        reason: reason.into(),
    }
}

/// Exact local admission, checked on the active connection before session/new: the adapter's
/// name, one of the exact releases its profile was audited on for this role, and ACP v1.
/// A future version requires a renewed contract test; a name alone grants nothing.
pub(crate) fn admit(init: &Value, one_shot: OneShot) -> Result<(), HarnessError> {
    let (name, _) = one_shot.profile.identity();
    let versions = one_shot.profile.versions(one_shot.role);
    let reported = init.pointer("/agentInfo/version").and_then(Value::as_str);
    if init.pointer("/agentInfo/name").and_then(Value::as_str) != Some(name)
        || !reported.is_some_and(|reported| versions.contains(&reported))
        || init.get("protocolVersion").and_then(Value::as_u64) != Some(1)
    {
        return Err(refusal(&format!(
            "{} requires the audited {name} {} profile; no native or API fallback",
            one_shot.label(),
            versions.join(" or ")
        )));
    }
    Ok(())
}

/// The options every Claude Code session Nika opens sends, whatever its role, then the role's
/// `own`, its thinking shown ([`show_thinking`]). The shared part keeps the session to what
/// Nika hands it. `settingSources: []` loads no user, project or local settings file, so none
/// of their permission rules, hooks or environment entries, and no `CLAUDE.md`, skill, agent
/// or command read from disk. `strictMcpConfig` keeps the MCP servers to the ones
/// `session/new` names, and `mcpServers`, `plugins`, `skills` and `agents` name none.
/// `allowDangerouslySkipPermissions: false` withholds the mode that approves everything
/// (the adapter lists `bypassPermissions` only when the client leaves it unset, and
/// such a mode must not even be reachable mid-session). The adapter spreads these options
/// over its own default (`settingSources: ["user", "project", "local"]`), so each replaces
/// it. No option reaches a managed policy or the global `~/.claude.json`: both are read
/// regardless.
fn claude_options(own: Value) -> Value {
    let mut options = json!({
        "mcpServers":{}, "strictMcpConfig":true,
        "settingSources":[], "plugins":[], "skills":[], "agents":{},
        "allowDangerouslySkipPermissions":false
    });
    if let (Some(shared), Value::Object(own)) = (options.as_object_mut(), own) {
        shared.extend(own);
    }
    show_thinking(json!({"claudeCode": {"options": options}}))
}

/// Options passed by this exact adapter to SDK query before any prompt.
/// MCP and disk settings are excluded independently of the empty built-in tools.
pub(crate) fn profile() -> Value {
    claude_options(json!({"tools":[], "maxTurns":1, "persistSession":false}))
}

/// Options passed by this exact adapter to SDK query before a conversation's first prompt: the
/// one-shot's closed surface (no built-in tools, strict MCP, no settings, plugins, skills or
/// agents, nothing persisted) with no turn limit, the agent's own loop running until it answers.
/// The only MCP server is Nika's tool server, mounted through `session/new`'s `mcpServers`
/// (`crate::conversation`), never through these options.
pub(crate) fn conversation_profile() -> Value {
    claude_options(json!({"tools":[], "persistSession":false}))
}

/// `meta` asking a Claude Code session to show its thinking: the SDK option
/// `claudeCode.options.thinking` set to adaptive thinking (the SDK's default for the models that
/// support it) with its summary displayed, unless the options already name a thinking option,
/// which is kept as given, like every other option. Recent models default the display to
/// `omitted`: signature-only thinking blocks whose text is empty, which the adapter never writes
/// as `agent_thought_chunk`, so a turn that thinks for minutes reads as silence. Display only:
/// no model, effort, budget or tool changes. A `meta` whose `claudeCode` or `options` is not an
/// object is returned unchanged.
pub(crate) fn show_thinking(mut meta: Value) -> Value {
    let options = (meta.as_object_mut())
        .map(|fields| fields.entry("claudeCode").or_insert_with(|| json!({})))
        .and_then(Value::as_object_mut)
        .map(|claude| claude.entry("options").or_insert_with(|| json!({})))
        .and_then(Value::as_object_mut);
    if let Some(options) = options {
        let summarized = || json!({"type": "adaptive", "display": "summarized"});
        options.entry("thinking").or_insert_with(summarized);
    }
    meta
}

/// The options an agent session on `adapter` sends with `session/new`, outside any one-shot
/// profile. A Claude Code session keeps its own loop and its built-in tools (no `tools`, and no
/// turn limit unless the task declares one, which [`carry_max_turns`] adds), judged through its
/// permission asks, and loads nothing of the user's or the
/// project's Claude configuration: the surface every Claude Code session shares
/// ([`claude_options`]), with the two inputs `settingSources` does not control turned off in
/// the session's environment, the auto memory of the project and the claude.ai connectors of
/// the signed-in account. Every other adapter sends none. `adapter` is a registry seat: the
/// spawner passes its row's id, and the client passes the seat of the adapter that answered
/// `initialize` when the row carried no options (`crate::client`).
pub(crate) fn agent_meta(adapter: &str) -> Option<Value> {
    (Profile::for_seat(adapter) == Some(Profile::ClaudeCode)).then(|| {
        claude_options(json!({"env": {
            "CLAUDE_CODE_DISABLE_AUTO_MEMORY": "1",
            "ENABLE_CLAUDEAI_MCP_SERVERS": "false"
        }}))
    })
}

/// Whether an agent session on the registry seat `seat` is sent a turn limit an `agent:` task
/// declares (`max_turns:`): the `claude-code` seat is sent it as the SDK option `maxTurns` with
/// the session's options (an option a client may set, as read in claude-agent-acp 0.81.1's
/// source; the adapter counts the turns, not Nika). Measured on a live seat with that release
/// on 27 November 2026: limits of 1 and 2 stopped a task that needed three model requests, a
/// limit of 8 let it complete; not measured: whether the count is per prompt or per session,
/// any other release, the deprecated package the seat still admits. Codex offers no turn limit
/// a client can set and no other seat's is read, so a declared limit there is refused before
/// anything is sent. The predicate is the one the spawner's agent-session options follow;
/// `nika check` and the composer that seats the agent verb read it, so the check and the run
/// refuse the same tasks.
#[must_use]
pub fn applies_max_turns(seat: &str) -> bool {
    Profile::for_seat(seat) == Some(Profile::ClaudeCode)
}

/// The options `session/new` sends once a task declared a turn limit (`max_turns`): an agent
/// session's Claude Code options ([`agent_meta`]) with the limit as `maxTurns`, every other
/// option kept as it is. Anything else is refused before `session/new`, never opened without
/// the limit: a one-shot (`one_shot`), which keeps its audited profile, and options that carry
/// no turn limit (Codex's none, another adapter's, an adapter Nika could not place). `meta`
/// is returned as given when the task declared no limit.
pub(crate) fn carry_max_turns(
    meta: Option<Value>,
    max_turns: Option<u32>,
    one_shot: bool,
) -> Result<Option<Value>, HarnessError> {
    let Some(limit) = max_turns else {
        return Ok(meta);
    };
    let carried = meta.filter(|_| !one_shot).and_then(|mut meta| {
        let options = meta.pointer_mut("/claudeCode/options")?.as_object_mut()?;
        options.insert("maxTurns".to_owned(), json!(limit));
        Some(meta)
    });
    carried.map(Some).ok_or_else(|| {
        refusal(
            "this session cannot carry the task's `max_turns`: its options hold no turn limit \
             (only a Claude Code agent session's do); no session was opened; drop `max_turns:` \
             or run the task as an `agent:` on the `claude-code` seat, or on an API or local \
             model",
        )
    })
}

/// No tool/media-bearing answer is accepted, even from an admitted implementation.
/// This is a second check, never the source of pre-execution authority.
pub(crate) fn judge_update(update: &Value, completion: OneShot) -> Result<(), HarnessError> {
    match update.get("sessionUpdate").and_then(Value::as_str) {
        Some("agent_message_chunk")
            if update.pointer("/content/type").and_then(Value::as_str) == Some("text")
                && update
                    .pointer("/content/text")
                    .is_some_and(Value::is_string) =>
        {
            Ok(())
        }
        Some(
            "agent_thought_chunk"
            | "usage_update"
            | "config_option_update"
            | "current_mode_update"
            | "session_info_update"
            | "available_commands_update"
            | "notice",
        ) => Ok(()),
        tag => {
            // Name the beat in protocol words only (the update type, an ACP tool kind),
            // never its titles or paths.
            let kind = update.get("kind").and_then(Value::as_str);
            let beat = match (protocol_word(tag), protocol_word(kind)) {
                (Some(tag), Some(kind)) => format!(" (`{tag}` · kind `{kind}`)"),
                (Some(tag), None) => format!(" (`{tag}`)"),
                _ => String::new(),
            };
            Err(refusal(&format!(
                "{} emitted a tool, media or unsupported event{beat}; no answer accepted",
                completion.label()
            )))
        }
    }
}

/// A protocol word (an update type, an ACP tool kind) fit to name in a refusal: never a
/// title, a path or free text.
fn protocol_word(value: Option<&str>) -> Option<&str> {
    value.filter(|word| {
        !word.is_empty()
            && word.len() <= 40
            && word.chars().all(|c| c.is_ascii_lowercase() || c == '_')
    })
}

pub(crate) fn descriptor(
    profile: Profile,
    adapter: &str,
    requested: Option<&str>,
    forwarded: &str,
    observed: &[Value],
) -> Value {
    let (tools, bounds) = match profile {
        Profile::ClaudeCode => (
            "none; audited empty tools and strict empty MCP",
            "one prompt per call; SDK maxTurns 1; the call's own silence allowance, re-armed by each activity frame; 512 KiB answer",
        ),
        Profile::Codex => (
            "apply_patch only, confined to the per-call scratch removed after the call (not an empty-tools profile); tool features, plugins and every configured MCP server disabled and read back at spawn; read-only mode: no network, every approval denied; any tool beat refuses the answer",
            "one prompt per call; the call's own silence allowance, re-armed by each activity frame; 512 KiB answer",
        ),
    };
    json!({"kind":"harness_infer", "transport":"acp", "adapter":adapter, "requested_model":requested,
        "forwarded_model":forwarded, "observed":observed,
        "cost_basis":"subscription-backed/unknown", "billed_cost_usd":null,
        "numeric_usage_reported":false, "tools_exposed":tools,
        "context_exposed":"compiler messages only; fresh isolated scratch; wrapped ACP prompt",
        "token_ceiling":"requested by Compiler; ACP does not enforce token cap",
        "bounds":bounds,
        "schema":"schema included in request; whole returned text judged by Compiler",
        "served_model":null, "adapter_version":profile.identity().1})
}

/// The session request one completion sends: the wrapped prompt, the selected model when one
/// was asked, and the explicit effort verbatim (the client applies it or refuses before the
/// prompt) — never dropped.
pub(crate) fn session_request(
    native: crate::HarnessInferRequest,
    requested: Option<&str>,
    cwd: &std::path::Path,
) -> HarnessRequest {
    let mut prompt = native.prompt;
    if let Some(schema) = native.schema {
        let _ = write!(
            prompt,
            "\n\nReturn only the complete JSON value matching this schema:\n{schema}"
        );
    }
    let mut request = HarnessRequest::new(prompt, cwd).with_requested_effort(native.effort);
    request.system = native.system;
    if requested.is_some() && native.requested_model != "session" {
        request = request.with_requested_model(native.requested_model);
    }
    request
}

/// A harness error told in the profile's safe words, its typed identity kept beside them.
fn failed(error: &HarnessError) -> Failure {
    Failure::told(safe_error(error), error)
}

/// One authoring completion through `door`, inside the call's `deadline`, each boundary it
/// crosses told to `progress`, whose activity frames re-arm the deadline. The deadline stays the
/// caller's to enforce; nothing is retried.
pub(crate) async fn run(
    door: &dyn Door,
    native: crate::HarnessInferRequest,
    requested: Option<&str>,
    deadline: Deadline,
    progress: &Progress,
) -> Result<(String, Value), Failure> {
    let Some(one_shot) = door.one_shot() else {
        return Err(Failure::refused(
            "ACP authoring requires an audited completion profile; no answer accepted",
        ));
    };
    let scratch = crate::scratch::private("nika-author-", None).map_err(|_| {
        let message = "ACP authoring cannot create its scratch directory; no answer accepted";
        Failure::told(
            message,
            &HarnessError::Unavailable {
                reason: message.to_owned(),
            },
        )
    })?;
    let request = session_request(native, requested, scratch.path());
    let Opened {
        mut stream,
        allowance,
    } = (door.open(request, deadline, progress.clone()).await).map_err(|e| failed(&e))?;
    progress.opened(allowance);
    while let Some(event) = std::future::poll_fn(|cx| Pin::new(&mut stream).poll_next(cx)).await {
        match event.map_err(|e| failed(&e))? {
            HarnessEvent::MessageChunk { .. } => {
                progress.reach(Phase::Answer);
                progress.mark(Milestone::AnswerChunk);
            }
            // A notice is never the answer, and the client surfaces none under this profile.
            HarnessEvent::Notice { .. } => {}
            HarnessEvent::Completed { outcome } if outcome.images.is_empty() => {
                progress.reach(Phase::Completion);
                // The release admitted at `initialize` (`admit`): one of the audited ones.
                let attested = (outcome.agent_info.as_ref())
                    .and_then(|info| info.version.clone())
                    .unwrap_or_else(|| one_shot.version().to_owned());
                return completed(*outcome, &attested);
            }
            HarnessEvent::PermissionAsked { reply, .. }
            | HarnessEvent::EscalationAsked { reply, .. } => {
                reply.respond(nika_kernel::ai::harness::PermissionDecision::Deny);
                return Err(Failure::refused(
                    "ACP authoring requested a tool; no answer accepted",
                ));
            }
            _ => {
                return Err(Failure::refused(
                    "ACP authoring returned an unsupported event; no answer accepted",
                ));
            }
        }
    }
    Err(Failure::ended(
        "ACP authoring ended without a completed answer",
    ))
}

/// A completed turn's answer and its record. An explicit selection is exact: an answer during
/// which the agent moved a model or an effort the client applied was not produced under it, so
/// none is accepted (the access contract's own refusal); a move of a dimension nobody set rides
/// the record, never hidden. The stop reason is the one the profile accepted.
fn completed(
    outcome: nika_kernel::ai::harness::HarnessOutcome,
    attested: &str,
) -> Result<(String, Value), Failure> {
    if let Some(refusal) = outcome.selection.moved_refusal() {
        return Err(Failure::told(refusal.to_string(), &refusal));
    }
    let selection = &outcome.selection;
    let mut metadata = json!({"status":"returned", "configured_model":outcome.observed_model,
        "model_evidence":outcome.observed_model_source.map(nika_kernel::ai::harness::ModelProvenance::as_str),
        "effort_option":selection.effort_option, "transmitted_effort":selection.transmitted_effort,
        "configured_effort":selection.configured_effort,
        "served_model":null, "usage_observed":outcome.usage.is_some(),
        "stop_reason":StopReason::EndTurn, "attested_version":attested});
    if !selection.changed_mid_turn.is_empty()
        && let Some(record) = metadata.as_object_mut()
    {
        record.insert("changed_mid_turn".into(), json!(selection.changed_mid_turn));
    }
    Ok((outcome.output, metadata))
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod deadline_tests;

#[cfg(test)]
mod activity_tests;

#[cfg(test)]
mod idle_tests;

#[cfg(test)]
mod turn_limit_tests;
