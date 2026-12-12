// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The adapter a seat's session ran on, as the agent application named itself when it answered
//! `initialize` (`agentInfo.name` · `agentInfo.version`): the `access_adapter` record a task
//! terminal carries beside the rest of its access facts. Both texts are received text, kept as
//! given and only bounded, as a tool call's id is: never folded, never parsed, never compared
//! with a measured row here.

#[cfg(feature = "serde")]
use serde::{Deserialize, Serialize};

/// The adapter one seat call ran on, as its application named itself on `initialize`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[non_exhaustive]
pub struct AdapterIdentity {
    /// `agentInfo.name` under the receive bound; `None` when the answer carried no name.
    pub name: Option<alloc::string::String>,
    /// `agentInfo.version` under the receive bound; `None` when the answer carried no version.
    pub version: Option<alloc::string::String>,
}

impl AdapterIdentity {
    /// The schema the record names.
    pub const SCHEMA: &'static str = "nika/access-adapter@1";
    /// The receive bound of each text, a tool call's id's: 256 bytes, the marker included.
    pub const MAX_BYTES: usize = 256;
    /// The marker a bounded text ends with.
    pub const MARKER: char = '…';

    /// The adapter an `initialize` answer named: `name` and `version` as received, each whole
    /// when it holds at most [`Self::MAX_BYTES`] bytes, otherwise its longest head that ends on
    /// a character boundary and leaves room for the marker, then the marker. `None` stays
    /// `None`: the answer said nothing of it.
    #[must_use]
    pub fn received(name: Option<&str>, version: Option<&str>) -> Self {
        Self {
            name: name.map(bounded),
            version: version.map(bounded),
        }
    }

    /// The `access_adapter` record: the schema, then `name` and `version`, each `null` when the
    /// answer carried none, never left out.
    #[must_use]
    pub fn to_json(&self) -> serde_json::Value {
        serde_json::json!({
            "schema": Self::SCHEMA,
            "name": self.name,
            "version": self.version,
        })
    }
}

/// `text` when it holds at most [`AdapterIdentity::MAX_BYTES`] bytes; otherwise its head, cut
/// on a character boundary, and the marker, at most that many bytes in all.
fn bounded(text: &str) -> alloc::string::String {
    let max = AdapterIdentity::MAX_BYTES;
    if text.len() <= max {
        return alloc::string::String::from(text);
    }
    let mut end = max.saturating_sub(AdapterIdentity::MARKER.len_utf8());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    let mut head = alloc::string::String::from(text.get(..end).unwrap_or_default());
    head.push(AdapterIdentity::MARKER);
    head
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The four seats' adapters, as each named itself on `initialize`.
    const NAMES: [&str; 4] = [
        "@agentclientprotocol/codex-acp",
        "@agentclientprotocol/claude-agent-acp",
        "OpenCode",
        "Antigravity ACP Server",
    ];

    #[test]
    fn a_named_adapter_is_recorded_as_it_named_itself() {
        for name in NAMES {
            let adapter = AdapterIdentity::received(Some(name), Some("1.13.1"));
            assert_eq!(
                adapter.to_json(),
                serde_json::json!({"schema": "nika/access-adapter@1", "name": name,
                    "version": "1.13.1"}),
                "{name}"
            );
        }
    }

    #[test]
    fn what_the_answer_did_not_carry_is_null_never_left_out() {
        assert_eq!(
            AdapterIdentity::received(None, None).to_json(),
            serde_json::json!({"schema": "nika/access-adapter@1", "name": null, "version": null})
        );
        assert_eq!(
            AdapterIdentity::received(Some("OpenCode"), None).to_json(),
            serde_json::json!({"schema": "nika/access-adapter@1", "name": "OpenCode",
                "version": null})
        );
    }

    #[test]
    fn a_text_past_the_bound_keeps_whole_characters_then_the_marker() {
        // 200 two-byte characters (400 bytes): the head keeps 126 of them (252 bytes), then
        // the marker (3 bytes), 255 bytes in all, never half a character.
        let long: alloc::string::String = core::iter::repeat_n('é', 200).collect();
        let adapter = AdapterIdentity::received(Some(&long), Some(&long));
        let name = adapter.name.clone().unwrap_or_default();
        assert_eq!(name.len(), 255);
        assert_eq!(name.chars().filter(|c| *c == 'é').count(), 126);
        assert!(name.ends_with('…'), "{name}");
        assert_eq!(adapter.version.as_deref(), Some(name.as_str()));
        // Exactly at the bound: whole.
        let at_bound: alloc::string::String = core::iter::repeat_n('a', 256).collect();
        let whole = AdapterIdentity::received(Some(&at_bound), None);
        assert_eq!(whole.name.as_deref(), Some(at_bound.as_str()));
    }
}
