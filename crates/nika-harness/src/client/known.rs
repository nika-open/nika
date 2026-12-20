// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The model a session offers under another spelling than the one a workflow names, found only
//! from what the live adapter states (#2475, #2476). Two cases, measured on claude-agent-acp:
//!
//! - a context-size spelling the adapter moves: 0.81.1 lists `claude-fable-5-1[1m]` at some
//!   times and `claude-fable-5-1` at others, for one model (measured 2026-12-17: four sessions
//!   of one process all listing the suffixed id, another process the bare one; seen flipping
//!   every 10 to 20 minutes within a day). A request for either spelling, or for another
//!   context size of the same id, selects the one spelling of that id the session offers when
//!   it does not offer the one requested; the selection records the value sent. A bracket that
//!   is no context size (`gpt-6-astra[high]`) is never dropped or added.
//! - a model the adapter lists only by its family alias: 0.118.1 lists Fable 5.2 as `fable`
//!   (display name `Fable 5.2`), never as `claude-fable-5-2`. Its sessionless AIR extension
//!   `_providers/models`, advertised as the `knownModels` capability of `initialize`, names the
//!   model behind each built-in row (`knownModels: [{id, name}]`) and maps each candidate a
//!   client asks about to one of them (`knownCandidates: [{id, knownId}]`). The requested id is
//!   selected through the one choice of the model option whose display name is the name the
//!   adapter gives that model. Any other answer (no candidate, no name, no choice or two
//!   choices of that name, an error, no answer in time) finds nothing, and the request is
//!   refused as before with the models the session offers.

use std::time::Duration;

use nika_kernel::ai::harness::HarnessError;
use serde_json::{Value, json};
use tokio::io::{AsyncRead, AsyncWrite};

use super::{Driver, seats};

/// The request id of the known-models call.
const ID_KNOWN_MODELS: u64 = 12;
/// The sessionless AIR extension that names the models behind an adapter's rows.
const METHOD: &str = "_providers/models";
/// The AIR capability an adapter advertises when it serves [`METHOD`].
const CAPABILITY: &str = "knownModels";
/// How long the call may take: the adapter starts Claude Code to answer it, and gives its own
/// probe 30 s (claude-agent-acp 0.118.1, `PROBE_TIMEOUT_MS`).
const BOUND: Duration = Duration::from_secs(35);

/// Whether the adapter's `initialize` answer advertises [`METHOD`]
/// (`_meta.jetbrains.air.capabilities` holds [`CAPABILITY`]).
pub(super) fn advertised(init: &Value) -> bool {
    init.pointer("/_meta/jetbrains/air/capabilities")
        .and_then(Value::as_array)
        .is_some_and(|all| all.iter().any(|c| c.as_str() == Some(CAPABILITY)))
}

/// Whether `hint` is a context-size marker: digits then `k` or `m`, as in `1m` or `200k`.
fn context_hint(hint: &str) -> bool {
    let Some(digits) = hint
        .strip_suffix(['k', 'K', 'm', 'M'])
        .filter(|digits| !digits.is_empty())
    else {
        return false;
    };
    digits.bytes().all(|b| b.is_ascii_digit())
}

/// The id a model spelling names without its context-size marker: `claude-fable-5-1` for
/// `claude-fable-5-1` and for `claude-fable-5-1[1m]`. `None` for a bracket that is no context
/// size (`gpt-6-astra[high]`) and for an empty id.
fn without_context(spelling: &str) -> Option<&str> {
    let base = match spelling
        .strip_suffix(']')
        .and_then(|head| head.rsplit_once('['))
    {
        Some((base, hint)) if context_hint(hint) => base,
        Some(_) => return None,
        None if spelling.contains('[') => return None,
        None => spelling,
    };
    (!base.is_empty() && !base.contains(['[', ']'])).then_some(base)
}

/// The (config id, value) of the one choice of `option` that spells the id `wanted` names with
/// another context size, or with none (`claude-fable-5-1[1m]` for `claude-fable-5-1`, and the
/// reverse). Two such choices, or none, find nothing.
pub(super) fn context_variant(option: Option<&Value>, wanted: &str) -> Option<(String, Value)> {
    let option = option?;
    let base = without_context(wanted)?;
    let id = option.get("id")?.as_str()?.to_owned();
    let same = |value: &str| value != wanted && without_context(value) == Some(base);
    let mut found = (seats::choices(option).into_iter())
        .filter_map(|choice| choice.get("value"))
        .filter(|value| value.as_str().is_some_and(same));
    let value = found.next()?.clone();
    found.next().is_none().then_some((id, value))
}

/// The name the adapter's known models give `wanted`, from a `_providers/models` answer: the
/// known id its candidate maps to, and that known model's name. Each must be stated once.
pub(super) fn known_name(answer: &Value, wanted: &str) -> Option<String> {
    let one = |items: Option<&Value>, key: &str, wanted: &str| {
        let mut found = (items?.as_array()?.iter())
            .filter(|item| item.get(key).and_then(Value::as_str) == Some(wanted));
        let item = found.next()?.clone();
        found.next().is_none().then_some(item)
    };
    let candidate = one(answer.get("knownCandidates"), "id", wanted)?;
    let known_id = candidate.get("knownId")?.as_str()?;
    let model = one(answer.get("knownModels"), "id", known_id)?;
    let name = model.get("name")?.as_str()?.trim();
    (!name.is_empty()).then(|| name.to_owned())
}

/// The (config id, value) of the one choice of `option` whose display name is `name`, never
/// the session's `default` choice.
pub(super) fn named_choice(option: Option<&Value>, name: &str) -> Option<(String, Value)> {
    let option = option?;
    let id = option.get("id")?.as_str()?.to_owned();
    let mut found = (seats::choices(option).into_iter())
        .filter(|choice| choice.get("name").and_then(Value::as_str).map(str::trim) == Some(name))
        .filter_map(|choice| choice.get("value"))
        .filter(|value| value.as_str().is_some_and(|value| value != "default"));
    let value = found.next()?.clone();
    found.next().is_none().then_some((id, value))
}

impl<R, W> Driver<R, W>
where
    R: AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    /// The choice of `option` that offers `wanted` under another spelling: its context-size
    /// variant, else the choice the adapter's known models name it by, when the adapter serves
    /// them. `None` when neither finds one choice.
    pub(super) async fn spelled_otherwise(
        &mut self,
        option: Option<&Value>,
        wanted: &str,
    ) -> Result<Option<(String, Value)>, HarnessError> {
        if let Some(variant) = context_variant(option, wanted) {
            return Ok(Some(variant));
        }
        if option.is_none() || !self.known_models_offered {
            return Ok(None);
        }
        let Some(answer) = self.known_models(wanted).await? else {
            return Ok(None);
        };
        Ok(known_name(&answer, wanted).and_then(|name| named_choice(option, &name)))
    }

    /// The adapter's `_providers/models` answer about `wanted`, or `None` when it answers with
    /// an error or not in time; a transport that fails is the error it is.
    async fn known_models(&mut self, wanted: &str) -> Result<Option<Value>, HarnessError> {
        let params = json!({"candidateModels": [wanted]});
        self.send_request(ID_KNOWN_MODELS, METHOD, &params).await?;
        match tokio::time::timeout(BOUND, self.await_answer(ID_KNOWN_MODELS)).await {
            Ok(Ok(Ok(answer))) => Ok(Some(answer)),
            Ok(Ok(Err(_))) | Err(_) => Ok(None),
            Ok(Err(error)) => Err(error),
        }
    }
}

#[cfg(test)]
mod tests;
