// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The pinned unit: one tool definition as `tools/list` served it, its
//! listing parser and its canonical pin.

use std::collections::BTreeSet;

use serde_json::Value;

use super::PinError;
use super::name::vet_tool_name;

/// The hash domain token in every tool-pin pre-image (the proof layer's
/// domain-separation law, applied to this family's one domain).
const PIN_DOMAIN: &str = "mcp_tool";

/// The pre-image format version — participates in every pin so a value
/// hashed under one shape can never be reused under another.
const PIN_FORMAT_VERSION: u32 = 1;

/// The pre-image version of a REMOTE tool's pin, which covers the tool's
/// full definition as listed (`name` · `title` · `description` ·
/// `inputSchema` · `outputSchema` · `annotations`). A stdio tool's pin keeps
/// [`PIN_FORMAT_VERSION`] and its three fields: its lockfile entries read and
/// write exactly as before.
const FULL_PIN_FORMAT_VERSION: u32 = 2;

/// One tool definition exactly as `tools/list` served it — the pinned unit.
///
/// A stdio server's tool models the three fields its pin covers; any OTHER
/// field the server adds (annotations · titles · outputSchema) is not part of
/// its approved contract and is ignored on read. A REMOTE server's tool also
/// carries the rest of its definition as listed, and its pin covers all of it
/// (ADR-158 §7): any change is drift.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct McpToolDef {
    /// The tool name (the `mcp:<server>/<tool>` second segment).
    pub name: String,
    /// The description verbatim — an empty string when the server omits it
    /// (MCP leaves it optional; absent and empty pin identically).
    pub description: String,
    /// The `inputSchema` verbatim (an empty object when omitted).
    pub input_schema: Value,
    /// The rest of a remote tool's definition as listed; `None` for a stdio
    /// tool, whose pin covers the three fields above only.
    pub(crate) listed: Option<ListedRest>,
}

/// The fields of a remote tool's definition beyond the three every pin
/// covers, as listed (`null` read as absent).
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct ListedRest {
    /// `title`.
    pub(crate) title: Option<String>,
    /// `outputSchema`, verbatim.
    pub(crate) output_schema: Option<Value>,
    /// `annotations`, verbatim.
    pub(crate) annotations: Option<Value>,
}

impl ListedRest {
    /// Read entry #`index` of a remote listing. A `title` that is not a
    /// string is unvettable ([`PinError::Malformed`]).
    fn of(server: &str, index: usize, entry: &Value) -> Result<Self, PinError> {
        let present = |key: &str| entry.get(key).filter(|value| !value.is_null()).cloned();
        let title = match present("title") {
            None => None,
            Some(Value::String(title)) => Some(title),
            Some(_) => {
                return Err(PinError::Malformed {
                    server: server.to_owned(),
                    why: format!("tools/list entry #{index} has a `title` that is not a string"),
                });
            }
        };
        Ok(Self {
            title,
            output_schema: present("outputSchema"),
            annotations: present("annotations"),
        })
    }

    /// The listed fields that differ between `self` and `other`, by wire name.
    pub(super) fn changed(&self, other: &Self) -> Vec<&'static str> {
        let mut changed = Vec::new();
        if self.title != other.title {
            changed.push("title");
        }
        if self.output_schema != other.output_schema {
            changed.push("outputSchema");
        }
        if self.annotations != other.annotations {
            changed.push("annotations");
        }
        changed
    }
}

impl McpToolDef {
    /// Build a tool def (INV-019 · the `#[non_exhaustive]` constructor).
    #[must_use]
    pub fn new(
        name: impl Into<String>,
        description: impl Into<String>,
        input_schema: Value,
    ) -> Self {
        Self {
            name: name.into(),
            description: description.into(),
            input_schema,
            listed: None,
        }
    }

    /// Parse the `tools` array of a `tools/list` RESULT into defs.
    ///
    /// # Errors
    ///
    /// [`PinError::Malformed`] when the payload is not an array of objects
    /// with a string `name`, or when one name appears twice (a duplicate
    /// name is a pinning-confusion primitive — refused, never last-wins).
    pub fn from_list_value(server: &str, tools: &Value) -> Result<Vec<Self>, PinError> {
        Self::parse_list(server, tools, false)
    }

    /// [`Self::from_list_value`] for a REMOTE server: each def also carries
    /// the rest of its definition as listed (`title` · `outputSchema` ·
    /// `annotations`), which its pin covers.
    ///
    /// # Errors
    ///
    /// As [`Self::from_list_value`], and a `title` that is not a string.
    pub(crate) fn from_remote_list_value(
        server: &str,
        tools: &Value,
    ) -> Result<Vec<Self>, PinError> {
        Self::parse_list(server, tools, true)
    }

    /// The one listing parser; `remote` keeps the rest of each definition.
    fn parse_list(server: &str, tools: &Value, remote: bool) -> Result<Vec<Self>, PinError> {
        let arr = tools.as_array().ok_or_else(|| PinError::Malformed {
            server: server.to_owned(),
            why: "tools/list result `tools` is not an array".to_owned(),
        })?;
        let mut defs = Vec::with_capacity(arr.len());
        let mut names: BTreeSet<&str> = BTreeSet::new();
        for (i, entry) in arr.iter().enumerate() {
            let name =
                entry
                    .get("name")
                    .and_then(Value::as_str)
                    .ok_or_else(|| PinError::Malformed {
                        server: server.to_owned(),
                        why: format!("tools/list entry #{i} has no string `name`"),
                    })?;
            vet_tool_name(server, i, name)?;
            if !names.insert(name) {
                return Err(PinError::Malformed {
                    server: server.to_owned(),
                    why: format!(
                        "tools/list names {} twice — a duplicate name is refused",
                        crate::session::bounded(&Value::String(name.to_owned()))
                    ),
                });
            }
            let description = entry
                .get("description")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            let input_schema = entry
                .get("inputSchema")
                .cloned()
                .filter(serde_json::Value::is_object)
                .unwrap_or_else(|| Value::Object(serde_json::Map::new()));
            let mut def = Self::new(name, description, input_schema);
            if remote {
                def.listed = Some(ListedRest::of(server, i, entry)?);
            }
            defs.push(def);
        }
        Ok(defs)
    }

    /// The canonical pin: `blake3:` hex over the domain-separated pre-image
    /// of `{name, description, inputSchema}` for a stdio tool, and of the
    /// full definition as listed for a remote one (its own pre-image
    /// version, so the two shapes never share a pin).
    #[must_use]
    pub fn pin_hash(&self) -> String {
        let (version, canonical_form) = match &self.listed {
            None => (
                PIN_FORMAT_VERSION,
                canonical(&serde_json::json!({
                    "name": self.name,
                    "description": self.description,
                    "inputSchema": self.input_schema,
                })),
            ),
            Some(rest) => (
                FULL_PIN_FORMAT_VERSION,
                canonical(&serde_json::json!({
                    "name": self.name,
                    "title": rest.title,
                    "description": self.description,
                    "inputSchema": self.input_schema,
                    "outputSchema": rest.output_schema,
                    "annotations": rest.annotations,
                })),
            ),
        };
        let preimage = format!("{PIN_DOMAIN}\u{0}{version}\u{0}{canonical_form}");
        format!("blake3:{}", blake3::hash(preimage.as_bytes()).to_hex())
    }
}

impl McpToolDef {
    /// This def in the shape a server of that kind pins: a remote server's
    /// tool carries the rest of its definition (absent fields read as
    /// absent), a stdio server's never does. The shape follows the server's
    /// identity alone, whoever listed the tools.
    pub(super) fn shaped(&self, remote: bool) -> Self {
        let mut def = self.clone();
        def.listed = remote.then(|| self.listed.clone().unwrap_or_default());
        def
    }
}

/// The JCS-shaped canonical byte string (sorted keys · no spaces · raw
/// UTF-8) — the ONE encoding a pin hashes over.
///
/// Byte-identical to `nika_runtime::proof::canonical` (same `serde_json`
/// serialization law · see the module doc for why it is replicated, not
/// imported). Serializing a [`Value`] cannot fail (string keys · no NaN
/// inhabitants) — the `""` fallback is unreachable.
#[must_use]
fn canonical(value: &Value) -> String {
    serde_json::to_string(value).unwrap_or_default()
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::pin::test_support::def;

    #[test]
    fn the_pin_is_canonical_key_order_and_whitespace_do_not_matter() {
        // The SAME definition spelled with a different key order or pretty
        // whitespace must pin identically — else a server could reformat its
        // JSON and trigger a false drift (or hide a real one behind churn).
        let a = def("t", "d", json!({"b": 1, "a": {"y": 2, "x": 1}}));
        let reordered: Value = serde_json::from_str(r#"{"a":{"x":1,"y":2},"b":1}"#).unwrap();
        let b = def("t", "d", reordered);
        assert_eq!(a.pin_hash(), b.pin_hash(), "canonical: sorted keys");
        assert!(
            a.pin_hash().starts_with("blake3:"),
            "the pin names its algorithm: {}",
            a.pin_hash()
        );
    }

    #[test]
    fn the_pin_separates_every_field() {
        let base = def("t", "d", json!({"type": "object"}));
        let renamed = def("u", "d", json!({"type": "object"}));
        let redescribed = def("t", "D", json!({"type": "object"}));
        let reschemaed = def("t", "d", json!({"type": "string"}));
        for other in [renamed, redescribed, reschemaed] {
            assert_ne!(
                base.pin_hash(),
                other.pin_hash(),
                "a one-field change must change the pin"
            );
        }
    }

    #[test]
    fn from_list_value_tolerates_optional_fields_and_refuses_duplicates() {
        let tools = json!([
            {"name": "a"},
            {"name": "b", "description": "bee", "inputSchema": {"type": "object"}},
        ]);
        let defs = McpToolDef::from_list_value("s", &tools).expect("parses");
        assert_eq!(defs[0].description, "", "absent description pins as empty");
        assert!(
            defs[0]
                .input_schema
                .as_object()
                .is_some_and(serde_json::Map::is_empty),
            "absent schema pins as an empty object"
        );
        let dup = json!([{"name": "a"}, {"name": "a"}]);
        let err = McpToolDef::from_list_value("s", &dup).expect_err("dup refused");
        assert_eq!(err.code(), Some("NIKA-MCP-002"));
        assert!(format!("{err}").contains("twice"), "{err}");
    }

    /// A stdio tool's pin is the three-field pin it always was, whatever the
    /// server adds; the remote shape hashes under its own pre-image version,
    /// so the two never share a pin even with no extra field listed.
    #[test]
    fn the_stdio_pin_ignores_extra_fields_and_the_shapes_never_collide() {
        let tools = json!([{"name": "q", "description": "d", "title": "T", "annotations": {}}]);
        let stdio = McpToolDef::from_list_value("s", &tools).expect("parses");
        assert_eq!(stdio[0].pin_hash(), def("q", "d", json!({})).pin_hash());
        let bare = json!([{"name": "q", "description": "d"}]);
        let remote = McpToolDef::from_remote_list_value("s", &bare).expect("parses");
        assert_ne!(remote[0].pin_hash(), stdio[0].pin_hash());
        let untitled = json!([{"name": "q", "title": 7}]);
        let err = McpToolDef::from_remote_list_value("s", &untitled).expect_err("a numeric title");
        assert_eq!(err.code(), Some("NIKA-MCP-002"));
    }
}
