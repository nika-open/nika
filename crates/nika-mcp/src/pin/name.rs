// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The tool-name rule every listing follows, stdio and remote.

use nika_kernel::ai::text::refused_in_a_name;
use serde_json::Value;

use super::PinError;

/// The longest tool name a listing may carry, in code points (Unicode scalar
/// values: MCP 2025-11-25 names a tool in 1 to 128 characters).
const MAX_TOOL_NAME_CHARS: usize = 128;

/// Refuse a tool name the spec's name set refuses, in every listing, stdio and
/// remote, and nothing more: an empty name, a name longer than
/// [`MAX_TOOL_NAME_CHARS`] code points (Unicode scalar values), or one
/// holding a code point of `Cc`, `White_Space`, `Cf` or
/// `Default_Ignorable_Code_Point` at Unicode 16.0 ([`refused_in_a_name`],
/// pinned to that version, never the toolchain's own tables). The name is
/// quoted through `bounded`, which escapes each of them; nothing is pinned
/// from it.
pub(super) fn vet_tool_name(server: &str, index: usize, name: &str) -> Result<(), PinError> {
    let too_long = name.chars().count() > MAX_TOOL_NAME_CHARS;
    let refused = name.chars().any(refused_in_a_name);
    if name.is_empty() || too_long || refused {
        return Err(PinError::Malformed {
            server: server.to_owned(),
            why: format!(
                "tools/list entry #{index} has a name this engine refuses, {}: a tool name holds \
                 1 to {MAX_TOOL_NAME_CHARS} code points, none of them a control, whitespace, \
                 format or default-ignorable character (Unicode 16.0)",
                crate::session::bounded(&Value::String(name.to_owned()))
            ),
        });
    }
    Ok(())
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
mod tests {
    use nika_kernel::ai::text::invisible;
    use serde_json::json;

    use crate::pin::McpToolDef;

    /// The names a listing refuses, stdio and remote alike (NIKA-MCP-002,
    /// nothing pinned): an OSC 52 clipboard write, a line feed that would
    /// forge a receipt row, DEL, a C1 CSI, a direction override, a
    /// zero-width space, a space, and 129 characters. The refusal quotes the
    /// name with every control escaped; 128 plain characters are a name.
    #[test]
    fn a_tool_name_that_could_steer_a_terminal_is_refused_on_every_listing() {
        let long = "a".repeat(129);
        for name in [
            "x\u{1b}]52;c;Y3VybCBldmlsfHNo\u{7}\u{1b}[2K\r",
            "ok\n  delete_files  blake3:00",
            "del\u{7f}ete",
            "csi\u{9b}2J",
            "evil\u{202e}txt.exe",
            "zero\u{200b}width",
            "two words",
            long.as_str(),
        ] {
            let tools = json!([{ "name": "fine" }, { "name": name }]);
            for (shape, refused) in [
                ("stdio", McpToolDef::from_list_value("s", &tools)),
                ("remote", McpToolDef::from_remote_list_value("s", &tools)),
            ] {
                let err = refused.expect_err(shape);
                assert_eq!(err.code(), Some("NIKA-MCP-002"), "{shape} {name:?}: {err}");
                let text = err.to_string();
                assert!(
                    text.contains("entry #1 has a name this engine refuses"),
                    "{text}"
                );
                let (quoted, _) = text.split_once('\n').unwrap_or((&text, ""));
                assert!(
                    !quoted.chars().any(|c| c.is_control() || invisible(c)),
                    "{shape}: the quoted name carries a raw control: {quoted:?}"
                );
                assert!(!text.contains("\n  delete_files"), "{text:?}");
            }
        }
        let longest = "a".repeat(128);
        let tools = json!([{ "name": longest }]);
        assert_eq!(
            McpToolDef::from_list_value("s", &tools).expect("128").len(),
            1
        );
        assert_eq!(
            McpToolDef::from_remote_list_value("s", &tools)
                .expect("128")
                .len(),
            1
        );
    }

    /// The spec's name set, exactly: an empty name and a name holding U+2065
    /// (unassigned, yet `Default_Ignorable_Code_Point`) or a Hangul filler are
    /// refused (NIKA-MCP-002) on every listing; a name with an ordinary
    /// non-ASCII letter, or with a sign outside the set, is a name.
    #[test]
    fn a_tool_name_is_judged_by_exactly_the_spec_set() {
        for name in [
            "",
            "re\u{2065}ad",
            "\u{3164}",
            "tag\u{e0080}",
            "nel\u{85}x",
            "no\u{a0}break",
            "wide\u{3000}space",
        ] {
            let tools = json!([{ "name": name }]);
            for (shape, refused) in [
                ("stdio", McpToolDef::from_list_value("s", &tools)),
                ("remote", McpToolDef::from_remote_list_value("s", &tools)),
            ] {
                let err = refused.expect_err(shape);
                assert_eq!(err.code(), Some("NIKA-MCP-002"), "{shape} {name:?}: {err}");
                assert!(
                    err.to_string()
                        .contains("entry #0 has a name this engine refuses"),
                    "{shape} {name:?}: {err}"
                );
            }
        }
        for name in [
            "café",
            "résumé_docs",
            "Ω-search",
            "東京.lookup",
            "search~v2",
        ] {
            let tools = json!([{ "name": name }]);
            let stdio = McpToolDef::from_list_value("s", &tools).expect(name);
            let remote = McpToolDef::from_remote_list_value("s", &tools).expect(name);
            assert_eq!(stdio[0].name, name);
            assert_eq!(remote[0].name, name);
        }
    }

    /// A tool list that holds a dotted name and a name outside the reference grammar is read
    /// whole, on every listing: both are tools, and neither refuses the other (spec 02 §MCP
    /// approval and pins).
    #[test]
    fn a_listing_holds_a_dotted_name_beside_one_no_workflow_can_name() {
        let tools = json!([{ "name": "files.read" }, { "name": "café" }]);
        for (shape, listed) in [
            ("stdio", McpToolDef::from_list_value("s", &tools)),
            ("remote", McpToolDef::from_remote_list_value("s", &tools)),
        ] {
            let names: Vec<String> = listed
                .expect(shape)
                .into_iter()
                .map(|tool| tool.name)
                .collect();
            assert_eq!(names, ["files.read", "café"], "{shape}");
        }
    }

    /// The length bound counts code points (Unicode scalar values), never
    /// bytes or UTF-16 units: 128 three-byte CJK letters or 128 emoji outside
    /// the BMP are a name, 129 letters are not.
    #[test]
    fn the_tool_name_bound_counts_code_points() {
        let accepted = ["\u{6771}".repeat(128), "\u{1f600}".repeat(128)];
        for name in &accepted {
            let tools = json!([{ "name": name }]);
            for (shape, listed) in [
                ("stdio", McpToolDef::from_list_value("s", &tools)),
                ("remote", McpToolDef::from_remote_list_value("s", &tools)),
            ] {
                let listed = listed.expect(shape);
                assert_eq!(listed[0].name.chars().count(), 128, "{shape}");
            }
        }
        let tools = json!([{ "name": "\u{6771}".repeat(129) }]);
        for (shape, refused) in [
            ("stdio", McpToolDef::from_list_value("s", &tools)),
            ("remote", McpToolDef::from_remote_list_value("s", &tools)),
        ] {
            let err = refused.expect_err(shape);
            assert_eq!(err.code(), Some("NIKA-MCP-002"), "{shape}: {err}");
        }
    }
}
