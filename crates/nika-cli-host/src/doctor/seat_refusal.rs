// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! How `nika doctor --seats` refuses (#2018), in every build, agent seats or
//! none: exit 3, with the reason in words, or with `--json` the one
//! `nika/seat-offers@1` object `{"schema":…,"error":{"code":…,"reason":…}}`,
//! which the CLI prints on stdout like every machine refusal.

use serde::Serialize;

use crate::output::VerbOutput;

/// The seat-offers document's schema word.
pub(crate) const SCHEMA: &str = "nika/seat-offers@1";

/// Why no offer was read: the engine's code (`NIKA-1803`) and a reason that
/// whoever builds it has already bounded and cleaned for a terminal and a
/// document alike. A seat whose session gave no offer carries one as its
/// `error`; a refused command prints one alone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct Refusal {
    /// The engine's code.
    pub(crate) code: String,
    /// The reason, bounded, with no control or format character.
    pub(crate) reason: String,
}

/// The command's refusal, exit 3: the reason in words, or with `json` the
/// document holding only `error`, never prose on stderr.
pub(crate) fn refuse(refusal: &Refusal, json: bool) -> VerbOutput {
    let text = if json {
        serde_json::json!({ "schema": SCHEMA, "error": refusal }).to_string()
    } else {
        refusal.reason.clone()
    };
    VerbOutput::env(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::output::exit;

    #[test]
    fn a_refusal_is_one_json_object_with_exit_3_or_its_reason_in_words() {
        let refusal = Refusal {
            code: "NIKA-1802".to_owned(),
            reason: "no seat `nope`".to_owned(),
        };
        let out = refuse(&refusal, true);
        assert_eq!(out.code, exit::ENV);
        let value: serde_json::Value = serde_json::from_str(&out.text).expect("one object");
        assert_eq!(
            value,
            serde_json::json!({
                "schema": "nika/seat-offers@1",
                "error": { "code": "NIKA-1802", "reason": "no seat `nope`" }
            })
        );
        let out = refuse(&refusal, false);
        assert_eq!(out.code, exit::ENV);
        assert_eq!(out.text, "no seat `nope`");
    }

    #[test]
    fn a_build_without_agent_seats_refuses_instead_of_running_the_offline_doctor() {
        let out = super::super::seats_unavailable(true);
        assert_eq!(out.code, exit::ENV);
        let value: serde_json::Value = serde_json::from_str(&out.text).expect("one object");
        assert_eq!(value["schema"], SCHEMA);
        assert_eq!(value["error"]["code"], "NIKA-1803");
        let reason = value["error"]["reason"].as_str().expect("a reason");
        assert!(reason.contains("no agent seats"), "{reason}");
        assert!(value.get("seats").is_none(), "{value}");
        let out = super::super::seats_unavailable(false);
        assert_eq!(out.code, exit::ENV);
        assert!(out.text.starts_with("this build of nika has no agent"));
    }
}
