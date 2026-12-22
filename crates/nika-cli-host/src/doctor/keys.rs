// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
//! What `doctor --ping` learns of each cloud key (#2568): whether the provider accepts the key a
//! run would send, on the one free request of [`nika_providers::check_key`], which runs no model.
//! Every present key is checked once, all of them together, each within its own deadline; a check
//! that fails is not retried. A key is sent to its provider's own address alone, never to the one
//! an operator's base URL sets, in that request's own header. It is shown nowhere, and neither are
//! the provider's words about it (they can quote part of it).
use super::{Finding, Level, ProviderProbe, configured_row, key_holder, locus_note};
use nika_kernel::http::HttpGetDyn;
use nika_providers::{KeyCheck, ProvidersConfig};
use std::time::Duration;

/// How long one check may take: a listing answers in seconds, or the row says it did not.
const DEADLINE: Duration = Duration::from_secs(5);

/// What stands for a check whose task ended without an answer.
const INCOMPLETE: &str = "the check did not complete";

/// The checks of one `--ping`: a provider's id and what its check observed, in the probe's order.
#[derive(Debug, Default)]
pub(super) struct KeyChecks(Vec<(String, KeyCheck)>);

impl KeyChecks {
    /// What the check of `provider`'s key observed; `None` for a provider without a key here.
    pub(super) fn of(&self, provider: &str) -> Option<&KeyCheck> {
        self.0
            .iter()
            .find(|(id, _)| id == provider)
            .map(|(_, check)| check)
    }
}

/// Check every present cloud key once. One thread owns the diagnostic runtime, including when the
/// caller is already on one, as the local model sweep does.
#[allow(clippy::disallowed_methods)] // opt-in diagnostic composition, not workflow scheduling
pub(super) fn collect(providers: &[ProviderProbe]) -> KeyChecks {
    let ids: Vec<String> = providers
        .iter()
        .filter(|p| p.requires_key && p.key_present)
        .map(|p| p.id.clone())
        .collect();
    if ids.is_empty() {
        return KeyChecks::default();
    }
    let swept = ids.clone();
    std::thread::spawn(move || sweep(swept))
        .join()
        .unwrap_or_else(|_| unchecked(ids, INCOMPLETE))
}

fn sweep(ids: Vec<String>) -> KeyChecks {
    let mut config = nika_http::HttpConfig::new();
    // One request per key: never re-sent, never followed elsewhere. The endpoints are the
    // providers' own, fixed in this binary; neither a workflow nor a variable names one.
    config.retry_protocol_nacks = false;
    config.max_redirects = 0;
    config.timeout = DEADLINE;
    config.ssrf = nika_http::SsrfMode::Disabled;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build();
    let (Ok(runtime), Ok(http)) = (runtime, nika_http::ReqwestHttp::with_config(config)) else {
        return unchecked(ids, "the HTTP client did not start");
    };
    let keys = nika_runtime::compose::config_from_env();
    let checks = runtime.block_on(ask(&http, &keys, ids, DEADLINE));
    // A name lookup still blocked past its deadline does not hold the report back.
    runtime.shutdown_background();
    checks
}

/// Ask every provider of `ids` together, each within `deadline` whatever the transport does.
async fn ask<H>(http: &H, keys: &ProvidersConfig, ids: Vec<String>, deadline: Duration) -> KeyChecks
where
    H: HttpGetDyn + Clone + Send + Sync + 'static,
{
    let mut pending = tokio::task::JoinSet::new();
    for (at, id) in ids.iter().cloned().enumerate() {
        let (http, keys) = (http.clone(), keys.clone());
        pending.spawn(async move {
            let check = nika_providers::check_key(&http, keys, &id, deadline);
            (at, tokio::time::timeout(deadline, check).await)
        });
    }
    let mut checks = unchecked(ids, INCOMPLETE);
    while let Some(done) = pending.join_next().await {
        if let Ok((at, answer)) = done
            && let Some((_, slot)) = checks.0.get_mut(at)
        {
            *slot = answer.unwrap_or_else(|_| KeyCheck::Unreachable {
                why: format!("no answer within {} s", deadline.as_secs_f32()),
            });
        }
    }
    checks
}

fn unchecked(ids: Vec<String>, why: &str) -> KeyChecks {
    KeyChecks(
        ids.into_iter()
            .map(|id| {
                (
                    id,
                    KeyCheck::Unknown {
                        why: why.to_owned(),
                    },
                )
            })
            .collect(),
    )
}

/// Why nothing judged the key, or `None` when the provider answered for it.
fn reason(check: &KeyCheck) -> Option<&str> {
    match check {
        KeyCheck::Valid | KeyCheck::Refused { .. } => None,
        KeyCheck::Unreachable { why } | KeyCheck::Unknown { why } => Some(why),
        _ => Some(INCOMPLETE),
    }
}

/// The row of a checked key. The provider's answer outranks what the key looks like; without
/// one, the offline row stands and says why the key was not checked. A refused key is a warning
/// like every other unusable key: a machine is not broken by a provider nobody may use.
pub(super) fn finding(p: &ProviderProbe, check: &KeyCheck, offline: Finding) -> Finding {
    match check {
        KeyCheck::Valid => configured_row(p, "key accepted"),
        KeyCheck::Refused { status, .. } => refused(p, *status),
        _ => not_checked(p, reason(check).unwrap_or(INCOMPLETE), offline),
    }
}

fn refused(p: &ProviderProbe, status: u16) -> Finding {
    let holder = key_holder(p);
    // A 403 can come from a key limited to other routes than the listing the check reads.
    let (scope, remedy) = if status == 403 {
        (
            " · a key limited to some routes may still run a model",
            "a key this route accepts",
        )
    } else {
        ("", "a live key")
    };
    Finding {
        level: Level::Warn,
        label: "provider".to_owned(),
        detail: format!(
            "{} — {} · recognized · key refused ({status}) · key from {holder}{scope}{}",
            p.id,
            p.readiness.access,
            locus_note(p)
        ),
        fix: Some(format!("export {holder}=…  # {remedy}")),
    }
}

fn not_checked(p: &ProviderProbe, why: &str, offline: Finding) -> Finding {
    if offline.level == Level::Ok {
        return Finding {
            level: Level::Unknown,
            ..configured_row(p, &format!("key present · not checked: {why}"))
        };
    }
    // A key that cannot be one keeps its own row and its own fix.
    Finding {
        detail: format!("{} · not checked: {why}", offline.detail),
        ..offline
    }
}

/// The machine field: one object per checked key, in the probe's order, with the address a call
/// to its provider uses, by its origin alone. `--ping` alone writes it.
pub(super) fn json(raw: String, checks: Option<&KeyChecks>, rows: &[ProviderProbe]) -> String {
    let Some(checks) = checks else {
        return raw;
    };
    let Ok(mut value) = serde_json::from_str::<serde_json::Value>(&raw) else {
        return raw;
    };
    value["key_checks"] = rows
        .iter()
        .filter_map(|p| checks.of(&p.id).map(|check| (p, check)))
        .map(|(p, check)| {
            let (result, status) = match check {
                KeyCheck::Valid => ("accepted", None),
                KeyCheck::Refused { status, .. } => ("refused", Some(*status)),
                _ => ("not_checked", None),
            };
            serde_json::json!({
                "provider": p.id,
                "key_from": p.key_vars.first(),
                "endpoint": nika_providers::route_origin(&p.endpoint),
                "result": result,
                "http_status": status,
                "reason": reason(check),
            })
        })
        .collect();
    format!("{value:#}")
}

#[cfg(test)]
mod tests;
