// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The way out of a refused direct `infer:` route, said once.
//!
//! Codex and Claude Code reach an `infer:` by two routes, each with its own measured releases:
//! the direct one-shot of the application (`codex exec`, `claude -p`) and the ACP one-shot of
//! its adapter. The direct one can refuse on a machine where the other serves. Nika never
//! changes route by itself, so the refusal names what a person writes to take it, and only when
//! that route would admit this machine: the application is installed, and the adapter's own
//! answer passes the admission a session meets before its prompt
//! ([`crate::authoring::acp::admit`]). Anywhere else nothing is added to the refusal.

use nika_types::access::HarnessRuntime;
use serde_json::Value;

use crate::authoring::acp::{Completion, OneShot, Profile, admit};
use crate::probe::{AdapterProbeRow, binary_on_path};

/// Whether an `infer:` over ACP is admitted on the adapter of `seat` that answered `initialize`:
/// the admission of the session itself, on the exact release the adapter names.
pub(crate) fn admits_infer(seat: &str, initialize: &Value) -> bool {
    Profile::for_seat(seat).is_some_and(|profile| {
        let role = Completion::Infer;
        admit(initialize, OneShot { role, profile }).is_ok()
    })
}

/// What to write to ask `seat` over ACP. It tells a route to declare, never one Nika takes.
fn sentence(seat: &str) -> Option<String> {
    let adapter = HarnessRuntime::lookup(seat)?.acp_bin;
    Some(format!(
        "`{seat}` also serves `infer:` over ACP, through the `{adapter}` installed here: write \
         `access: {{ via: {seat}, protocol: acp }}` under `run:` or `infer:`, and `nika check` \
         names a field that session does not carry"
    ))
}

impl AdapterProbeRow {
    /// What to write to ask this seat over ACP when its direct `infer:` route refuses; `None`
    /// when the ACP one would refuse here too: the application is not installed, it is signed
    /// out, or its adapter is not a release an `infer:` was measured on.
    #[must_use]
    pub fn way_out(&self) -> Option<String> {
        (self.product_present && self.infer_over_acp && self.authenticated != Some(false))
            .then(|| sentence(&self.id))
            .flatten()
    }
}

/// [`AdapterProbeRow::way_out`] for a run: once `refused` says that the direct route refuses the
/// application installed here, the adapter of `seat` is asked who it is, `initialize` alone,
/// never a session. Neither is asked when the application or its adapter is not on `PATH`.
pub(crate) async fn here(seat: &str, refused: impl Future<Output = bool>) -> Option<String> {
    let programs = HarnessRuntime::lookup(seat).filter(|_| Profile::for_seat(seat).is_some())?;
    if !(binary_on_path(programs.detect_bin) && binary_on_path(programs.acp_bin)) {
        return None;
    }
    if !refused.await {
        return None;
    }
    let adapter = crate::seat_from_id(seat).ok()??;
    let (_, admitted) = adapter.probe_seen().await.ok()?;
    admitted.then(|| sentence(seat)).flatten()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn answer(name: &str, version: &str) -> Value {
        json!({"protocolVersion": 1, "agentInfo": {"name": name, "version": version}})
    }

    /// The exact release decides, as it does for a session: its neighbours in the same minor are
    /// refused there, so no refusal sends a person to them.
    #[test]
    fn only_a_release_the_session_admits_is_a_way_out() {
        const CODEX: &str = "@agentclientprotocol/codex-acp";
        for admitted in ["2.16.1", "1.13.1"] {
            assert!(
                admits_infer("codex", &answer(CODEX, admitted)),
                "{admitted}"
            );
        }
        for refused in [
            "2.16.0",
            "2.16.2",
            "2.16.2-preview.3",
            "1.13.0",
            "2.17.0",
            "2.x",
            "",
        ] {
            assert!(!admits_infer("codex", &answer(CODEX, refused)), "{refused}");
        }
        assert!(!admits_infer("codex", &answer("codex-acp-fork", "2.16.1")));
        assert!(!admits_infer("codex", &json!({})));
        for seat in ["grok-build", "copilot", "kimi-code", "nobody"] {
            assert!(!admits_infer(seat, &answer(CODEX, "2.16.1")), "{seat}");
        }
    }

    /// Every fact the ACP route needs, one missing at a time: with any of them missing the row
    /// names no way out.
    #[test]
    fn a_way_out_is_named_only_when_the_other_route_would_serve() {
        let row = |product: bool, admitted: bool, authenticated: Option<bool>| AdapterProbeRow {
            id: "codex".to_owned(),
            version: Some((2, 16)),
            infer_over_acp: admitted,
            authenticated,
            package: String::new(),
            note: String::new(),
            product_present: product,
            login: None,
            hosts_off: false,
        };
        let sentence = "`codex` also serves `infer:` over ACP, through the `codex-acp` installed \
                        here: write `access: { via: codex, protocol: acp }` under `run:` or \
                        `infer:`, and `nika check` names a field that session does not carry";
        for signed_in in [Some(true), None] {
            let named = row(true, true, signed_in).way_out();
            assert_eq!(named.as_deref(), Some(sentence), "{signed_in:?}");
        }
        assert_eq!(row(false, true, Some(true)).way_out(), None, "no `codex`");
        assert_eq!(row(true, false, Some(true)).way_out(), None, "the release");
        assert_eq!(row(true, true, Some(false)).way_out(), None, "signed out");
    }
}
