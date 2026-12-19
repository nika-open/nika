// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The session confinement an `agent:` task requires (NIK-266) — applied between `session/new`
//! (plus any model and effort selection) and the prompt, never best effort.
//!
//! The workflow's `permits:` arrive projected as a `HarnessConfinement`. For an adapter whose
//! modes were MEASURED (`nika_types::access::HarnessBoundary`), the client selects the mode whose every approval
//! reaches the engine and reads it back from the complete configuration the session answers:
//! an unoffered mode, a refused selection or a read-back that does not hold it refuses before
//! the prompt. A mode that approves on its own (an auto-reviewer, accept-edits, full access,
//! bypass) is never selected. For an adapter with no measurement the client selects nothing:
//! it observes the session's own mode, refuses one that visibly approves on its own, and says
//! so in the witness — an unmeasured mode is never presented as a confinement.
//!
//! A row is found by the adapter's reported name. On a release the row was not measured on
//! (a carried session) the same mode is selected and read back and the same stricter readings
//! hold; the witness, and a refusal of the mode before the prompt, add one sentence naming the
//! release measured and the one the adapter reports. A release no row holds (a major none was
//! measured on, or one the client cannot read, on an adapter measured on several majors) keeps
//! the hold of the adapter's name: the mode its measured rows share is selected and read back,
//! or the run refuses before the prompt, and its witness states what the harness does unasked
//! as unmeasured, never as a row's text.
//!
//! Whatever was settled rides `HarnessEvent::SessionConfined` before the prompt, and the
//! mode is then held for the whole turn: a `config_option_update` or `current_mode_update`
//! that moves it ends the session (`judge_drift`).

use nika_kernel::ai::harness::{HarnessConfinement, HarnessError, HarnessEvent};
use nika_types::access::{HarnessBoundary, SessionBoundary};
use serde_json::Value;
use tokio::io::{AsyncRead, AsyncWrite};

use super::{Driver, effort, seats};
use crate::wire;

const ID_SESSION_CONFINE: u64 = 7;

/// Words that mark a mode as approving actions on its own (`_meta.kind`, id or name): such a
/// mode is refused when no measured mode can replace it. Lowercase substrings, chosen to
/// match the self-approving modes the shipped adapters name (`auto` · `auto_review` ·
/// `autoEdit` · `autopilot` · `acceptEdits` · `bypassPermissions` · `yolo` · `full_access`)
/// and nothing an asking mode is called.
const SELF_APPROVING: [&str; 7] = [
    "full",
    "bypass",
    "yolo",
    "auto",
    "accept",
    "dangerous",
    "skip",
];

fn refusal(reason: String) -> HarnessError {
    HarnessError::Refused { reason }
}

/// The one `category: "mode"` option of a configuration.
fn mode_option(config: Option<&Value>) -> Option<&Value> {
    config?
        .as_array()?
        .iter()
        .find(|option| option.get("category").and_then(Value::as_str) == Some("mode"))
}

/// The ids the legacy `modes` block advertises, in order.
fn legacy_ids(modes: Option<&Value>) -> Vec<String> {
    modes
        .and_then(|m| m.get("availableModes"))
        .and_then(Value::as_array)
        .map(|all| {
            all.iter()
                .filter_map(|m| m.get("id").and_then(Value::as_str).map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

/// The legacy block's current mode id.
fn legacy_current(modes: Option<&Value>) -> Option<String> {
    modes?
        .get("currentModeId")
        .and_then(Value::as_str)
        .map(str::to_owned)
}

/// Whether the advertised entry for `mode` (its id, name or `_meta.kind`) reads as a mode that
/// approves actions on its own.
fn self_approving(entry: Option<&Value>, mode: &str) -> bool {
    let mut words = vec![mode.to_ascii_lowercase()];
    if let Some(entry) = entry {
        for key in ["name", "value", "id"] {
            if let Some(text) = entry.get(key).and_then(Value::as_str) {
                words.push(text.to_ascii_lowercase());
            }
        }
        // The kind as ACP's `_meta` carries it, and as the AIR extension does (codex-acp 2.x).
        for pointer in ["/_meta/kind", "/_meta/jetbrains/air/kind"] {
            if let Some(kind) = entry.pointer(pointer).and_then(Value::as_str) {
                words.push(kind.to_ascii_lowercase());
            }
        }
    }
    words
        .iter()
        .any(|word| SELF_APPROVING.iter().any(|marker| word.contains(marker)))
}

/// The advertised entry (config choice or legacy mode) describing `mode`.
fn entry<'a>(option: Option<&'a Value>, modes: Option<&'a Value>, mode: &str) -> Option<&'a Value> {
    let by_option = option.and_then(|o| {
        seats::choices(o)
            .into_iter()
            .find(|c| c.get("value").and_then(Value::as_str) == Some(mode))
    });
    by_option.or_else(|| {
        modes?
            .get("availableModes")?
            .as_array()?
            .iter()
            .find(|m| m.get("id").and_then(Value::as_str) == Some(mode))
    })
}

/// A mode change the agent reported mid-turn that leaves `held`: the session no longer runs
/// under the confinement it was admitted with, so it ends here.
///
/// # Errors
/// The update names another current mode than `held`.
pub(super) fn judge_drift(update: &Value, held: &str) -> Result<(), HarnessError> {
    let now = match update.get("sessionUpdate").and_then(Value::as_str) {
        Some("config_option_update") => effort::current(mode_option(update.get("configOptions"))),
        Some("current_mode_update") => update
            .get("currentModeId")
            .or_else(|| update.get("modeId"))
            .and_then(Value::as_str)
            .map(str::to_owned),
        _ => None,
    };
    match now {
        Some(now) if now != held => Err(refusal(format!(
            "the harness left the confined mode `{held}` for `{now}` during the turn; the \
             session is abandoned (NIK-266: a session runs only under the mode it was \
             admitted with)"
        ))),
        _ => Ok(()),
    }
}

impl<R, W> Driver<R, W>
where
    R: AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    /// Settle `confinement` over `config` (the configuration the session last reported) and
    /// the legacy `modes`, then publish it before the prompt.
    pub(super) async fn confine(
        &mut self,
        sid: &str,
        session: &wire::NewSessionResult,
        config: Option<&Value>,
        confinement: HarnessConfinement,
    ) -> Result<(), HarnessError> {
        // The row of the adapter's name, measured or carried by its release: the rule is the
        // row's either way, and a carried session's text names both releases.
        let boundary = self.session_boundary();
        let writes = confinement == HarnessConfinement::WorkspaceWrite;
        let (mode, selected, mut unasked) = if let Some(boundary) = boundary {
            let wanted = boundary.row().mode_for_writes(writes);
            let held = (boundary.row().measured_on, boundary.note());
            self.select_confined(sid, session, config, wanted, held)
                .await?;
            (Some(wanted.to_owned()), true, boundary.unasked(writes))
        } else if let Some((wanted, measured)) = self.shared_mode(writes) {
            // No row holds this release, but its name has measured rows: their shared mode is
            // still held, and what it lets the harness do here is stated as unmeasured.
            let release = self.agent_version.as_deref();
            let required = unrowed_note(release, wanted, Unrowed::Required);
            let note = unrowed_note(release, wanted, Unrowed::Held);
            self.select_confined(
                sid,
                session,
                config,
                wanted,
                (measured.as_str(), Some(required)),
            )
            .await?;
            let unasked = format!(
                "{note} {} {}",
                nika_types::access::UNMEASURED_HARNESS_UNASKED,
                nika_types::access::HARNESS_SHARED_RESIDUAL
            );
            (Some(wanted.to_owned()), true, unasked)
        } else {
            let current = self.unmeasured_mode(session, config)?;
            let unasked = format!(
                "{} {}",
                nika_types::access::UNMEASURED_HARNESS_UNASKED,
                nika_types::access::HARNESS_SHARED_RESIDUAL
            );
            (current, false, unasked)
        };
        // On codex-acp: whether Nika set the session's title, or that the adapter names it with a
        // second model call (`title.rs`).
        if let Some(title) = self.unasked_title() {
            unasked.push(' ');
            unasked.push_str(&title);
        }
        self.confined.clone_from(&mode);
        let _ = self
            .event_tx
            .send(Ok(HarnessEvent::SessionConfined {
                mode,
                selected,
                unasked,
            }))
            .await;
        Ok(())
    }

    /// Select `wanted` through the mode option (read back from its answer) or the legacy
    /// `session/set_mode` door, or refuse before the prompt. `measured` names the release(s)
    /// the mode was measured on; a session on another release (`note`: the sentence naming it)
    /// ends its refusal with that sentence.
    async fn select_confined(
        &mut self,
        sid: &str,
        session: &wire::NewSessionResult,
        config: Option<&Value>,
        wanted: &str,
        (measured, note): (&str, Option<String>),
    ) -> Result<(), HarnessError> {
        let carried = note.map(|note| format!(". {note}")).unwrap_or_default();
        let option = mode_option(config);
        let offered = match option {
            Some(option) => seats::choice_values(option),
            None => legacy_ids(session.modes.as_ref()),
        };
        if !offered.iter().any(|value| value == wanted) {
            return Err(refusal(format!(
                "the harness does not offer the mode `{wanted}` measured on {measured} to keep \
                 every approval with Nika (it offers {}); Nika never runs an agent task in a \
                 mode that approves on its own — no prompt was sent{carried}",
                if offered.is_empty() {
                    "no mode".to_owned()
                } else {
                    offered.join(" · ")
                }
            )));
        }
        if let Some(option) = option {
            let id = option
                .get("id")
                .and_then(Value::as_str)
                .ok_or_else(|| refusal("the session mode option names no id".to_owned()))?
                .to_owned();
            if effort::current(Some(option)).as_deref() == Some(wanted) {
                return Ok(()); // already held, as the complete configuration reports it
            }
            self.send_request(
                ID_SESSION_CONFINE,
                wire::METHOD_SET_CONFIG_OPTION,
                &wire::SetConfigOptionParams {
                    session_id: sid.to_owned(),
                    config_id: id,
                    value: Value::String(wanted.to_owned()),
                },
            )
            .await?;
            let answered: Value = self
                .await_response(ID_SESSION_CONFINE, "session/set_config_option")
                .await?;
            let read = effort::current(mode_option(answered.get("configOptions")));
            if read.as_deref() != Some(wanted) {
                return Err(refusal(format!(
                    "the harness did not confirm the confined mode `{wanted}` (it reports {}); \
                     no prompt was sent{carried}",
                    read.map_or_else(|| "none".to_owned(), |v| format!("`{v}`"))
                )));
            }
            // The answer is the complete state: the model and effort selected before hold.
            return self.confirm_holds(answered.get("configOptions"));
        }
        if legacy_current(session.modes.as_ref()).as_deref() == Some(wanted) {
            return Ok(());
        }
        self.send_request(
            ID_SESSION_CONFINE,
            wire::METHOD_SET_MODE,
            &wire::SetModeParams {
                session_id: sid.to_owned(),
                mode_id: wanted.to_owned(),
            },
        )
        .await?;
        // The legacy door answers no state: its success is the acknowledgement, and any later
        // `current_mode_update` away from `wanted` ends the session (`judge_drift`).
        let _: Value = self
            .await_response(ID_SESSION_CONFINE, "session/set_mode")
            .await?;
        Ok(())
    }

    /// The row of this session's adapter, measured or carried by the release it reported
    /// ([`HarnessBoundary::for_release`]): `None` before `initialize`, and on an adapter or a
    /// release no row holds.
    pub(super) fn session_boundary(&self) -> Option<SessionBoundary> {
        let name = self.agent_name.as_deref()?;
        HarnessBoundary::for_release(name, self.agent_version.as_deref())
    }

    /// Whether this session's adapter release answers the AIR extension the client declares
    /// ([`HarnessBoundary::answers_air`]), measured on that release or carried from its major's.
    pub(super) fn answers_air(&self) -> bool {
        self.session_boundary()
            .is_some_and(|boundary| boundary.row().answers_air())
    }

    /// Whether this session's adapter reported the very release whose AIR asks were measured
    /// ([`HarnessBoundary::asks_without_kind`]): only there is an ask with no `kind` read as the
    /// call it names.
    pub(super) fn asks_as_measured_air(&self) -> bool {
        matches!(
            self.session_boundary(),
            Some(SessionBoundary::Measured(row)) if row.asks_without_kind()
        )
    }

    /// Whether a command the harness asks about asks to leave its own sandbox (NIK-274:
    /// codex-acp `read-only` runs ordinary commands sandboxed without asking). The adapter's
    /// name alone decides, whatever its release and whatever mode was settled: a carried
    /// session, one no row holds and one that held no mode all keep this stricter reading.
    pub(super) fn commands_escalate(&self) -> bool {
        (self.agent_name.as_deref())
            .and_then(HarnessBoundary::for_agent)
            .is_some_and(|row| row.asked_command_leaves_sandbox)
    }

    /// The mode every measured row of this session's adapter selects for `writes`, and the
    /// releases they were measured on, when its name has measured rows and they agree on it
    /// (both Codex rows hold `read-only`). `None` otherwise.
    fn shared_mode(&self, writes: bool) -> Option<(&'static str, String)> {
        let name = self.agent_name.as_deref()?;
        let rows: Vec<HarnessBoundary> = (HarnessBoundary::MEASURED.into_iter())
            .filter(|row| row.agents.contains(&name))
            .collect();
        let mode = rows.first()?.mode_for_writes(writes);
        let shared = rows.iter().all(|row| row.mode_for_writes(writes) == mode);
        let measured: Vec<&str> = rows.iter().map(|row| row.measured_on).collect();
        shared.then(|| (mode, measured.join(" and ")))
    }

    /// The session's own mode on an unmeasured adapter: observed, never selected, refused when
    /// it visibly approves actions on its own.
    fn unmeasured_mode(
        &self,
        session: &wire::NewSessionResult,
        config: Option<&Value>,
    ) -> Result<Option<String>, HarnessError> {
        let option = mode_option(config);
        let current = effort::current(option).or_else(|| legacy_current(session.modes.as_ref()));
        let Some(current) = current else {
            return Ok(None);
        };
        if self_approving(entry(option, session.modes.as_ref(), &current), &current) {
            let agent = self.agent_name.as_deref().unwrap_or("this harness");
            return Err(refusal(format!(
                "{agent} runs in mode `{current}`, which approves actions on its own, and Nika \
                 has no measured mode to select for it; set the harness's default mode to one \
                 that asks before acting, or choose a measured seat — no prompt was sent"
            )));
        }
        Ok(Some(current))
    }
}

/// Where a session no measured row holds stands with the mode its measured releases share.
#[derive(Clone, Copy)]
enum Unrowed {
    /// Selected and read back: what the session states it does without asking follows.
    Held,
    /// Not offered or not confirmed: the refusal before the prompt ends with it.
    Required,
}

/// The sentence a session no measured row holds adds: the release its adapter reports
/// (repeated as a carried note repeats it), and `wanted`, the mode its measured releases share,
/// as held before what the session states it does without asking, or as required at the end of
/// a refusal, in either case without knowing what that mode lets the harness do there.
fn unrowed_note(reported: Option<&str>, wanted: &str, stand: Unrowed) -> String {
    let release = match nika_types::access::shown_release(reported) {
        Some(release) => format!("reports release `{release}`, which no measured row holds"),
        None => "reports no release Nika can read, so no measured row holds it".to_owned(),
    };
    let verb = match stand {
        Unrowed::Held => "holds",
        Unrowed::Required => "requires",
    };
    format!(
        "This session's adapter {release}: Nika {verb} the mode `{wanted}` its measured releases \
         share, and what that mode lets it do on this release is not measured."
    )
}

#[cfg(test)]
mod tests;
