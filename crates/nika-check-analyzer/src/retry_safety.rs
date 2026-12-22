// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The effect-safe retry law (#1371 · `NIKA-SEC-016`) — a declared `retry:`
//! on a `nika:fetch` whose method replays side effects (POST · PUT ·
//! DELETE · PATCH) WITHOUT an `idempotency-key` header is a FINDING at
//! check, never a green audit that double-charges at run.
//!
//! The predicate is [`nika_types::net::retry_is_effect_safe`] — the ONE the
//! fetch builtin's transient classification judges with, so check ≡ run by
//! construction (the `exec_floor` precedent: an L0 leaf both sides depend
//! on, never a hand-mirrored table). The run side of the law: a keyless
//! effect-capable call types EVERY failure `transient: false` — one
//! attempt, never a blind replay of an ambiguous effect (the server may
//! have committed before the socket dropped or the 500 was emitted). A
//! plain `retry:` on such a call is therefore DEAD config, and an
//! `on_codes:` retry is worse — it fires regardless of `transient`, a
//! blind replay the file must never author. Both shapes are refused here
//! wholesale, with the repair that discharges the hazard: pair the key, or
//! drop the `retry:`.
//!
//! SCOPE (sound, never a false red — the `consent.rs` discipline):
//!
//! - **literal method only** — a `${{ }}` method is not in the closed
//!   effect-replaying set, so it makes no static claim (the runtime
//!   classification re-judges the resolved call; the belt holds there).
//! - **literal header keys only** — a `headers:` that is not an object,
//!   or whose keys carry a `${{ }}` island, makes the key's ABSENCE
//!   undecidable: no claim. A literal `idempotency-key` (any case ·
//!   RFC 9110 §5.1) discharges the hazard — the receiver dedups the
//!   replay.
//!
//! Born as the fetch arm of the advisory `retry-effects` hint (P0-17);
//! promoted here per the write-conflict precedent (F-P15: an error owns
//! its repair, never a hint). The `exec:` · `mcp:*` · `nika:notify` arms
//! stay advisory — their effect contract is genuinely unknowable, not
//! provably keyless.

use nika_schema::raw::{RawAction, RawWorkflow};

/// The wire code of an effect-safe-retry refusal (spec 05-errors).
pub const RETRY_SAFETY_CODE: &str = "NIKA-SEC-016";

/// One effect-safe-retry finding — the check-time twin of the runtime's
/// non-transient classification of the same call.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[non_exhaustive]
pub struct RetrySafetyFinding {
    /// The offending task.
    pub task: String,
    /// The witness sentence (the method + the law it breaks).
    pub detail: String,
    /// The repair (pair the `idempotency-key` header · or drop the `retry:`).
    pub fix: String,
}

impl RetrySafetyFinding {
    /// The canonical spec code this finding stamps.
    #[must_use]
    pub fn wire_code(&self) -> &'static str {
        RETRY_SAFETY_CODE
    }
}

/// Scan every task for a declared `retry:` (`max_attempts > 1`) on a
/// provably keyless, effect-replaying `nika:fetch` — one finding per task.
/// DAG-independent (a per-task syntactic judgment): runs even when
/// conformance fails, like the exec-floor and permits-fit lanes.
#[must_use]
pub fn scan(wf: &RawWorkflow) -> Vec<RetrySafetyFinding> {
    let mut out = Vec::new();
    for task in &wf.tasks {
        let t = &task.value;
        let retries = t.retry.as_ref().is_some_and(|r| r.value.max_attempts > 1);
        if !retries {
            continue;
        }
        push_retry_safety(t, &mut out);
    }
    out
}

fn push_retry_safety(t: &nika_schema::raw::RawTask, out: &mut Vec<RetrySafetyFinding>) {
    let RawAction::Invoke(a) = &t.action else {
        return;
    };
    let Some(tool) = a.tool().map(|t| t.value.as_str()) else {
        return; // a `workflow:` child call — the child's own check owns its effects
    };
    if tool != "nika:fetch" {
        return;
    }
    let args = a.args.as_ref().map(|s| &s.value);
    let Some(method) = args
        .and_then(|v| v.get("method"))
        .and_then(serde_json::Value::as_str)
    else {
        return; // absent method = the GET default — replays nothing
    };
    if !nika_types::net::method_replays_effects(method) {
        return; // GET · HEAD retry free · an unrecognized method is the shape ladder's finding
    }
    // A templated method never reaches here (it is not in the closed set —
    // no static claim; the runtime classification re-judges it resolved).
    //
    // The keyless judgment (sound, never a false red): NO `headers:` at
    // all is provably keyless; a literal `idempotency-key` key (any case)
    // discharges the hazard; a non-object `headers:` or a templated key
    // makes the key's ABSENCE undecidable — silence, the runtime
    // classification owns the resolved call.
    let keyless = match args.and_then(|v| v.get("headers")) {
        None => true,
        Some(serde_json::Value::Object(map)) => {
            if map.keys().any(|k| k.contains("${{")) {
                return; // a templated key hides whether the contract rides — no claim
            }
            !map.keys()
                .any(|k| nika_types::net::is_idempotency_key_header(k))
        }
        Some(_) => return, // a whole-headers template is undecidable — no claim
    };
    if !keyless {
        return; // the declared key lets the receiver dedup the replay
    }
    let id = t.id.value.as_str();
    let upper = method.to_ascii_uppercase();
    out.push(RetrySafetyFinding {
        task: id.to_owned(),
        detail: format!(
            "`{id}` declares `retry:` on `nika:fetch` with method {upper} and no \
             `idempotency-key` header — a retry replays the request's side effects \
             at-least-once: the failure may be ambiguous (the server may have committed \
             before the socket dropped or the error was emitted), so the engine types \
             the call's failures non-transient and an `on_codes:` retry would \
             blind-replay the ambiguous effect"
        ),
        fix: String::from(
            "pair an `idempotency-key` header (the receiver dedups the replay) or drop \
             the `retry:` — GET/HEAD retry free",
        ),
    });
}
