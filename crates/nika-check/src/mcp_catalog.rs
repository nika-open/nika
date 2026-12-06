// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The catalog binding of an MCP server the engine starts (ADR-159).
//!
//! A registry entry's `catalog` field binds the server to the entry of the
//! engine's MCP catalog whose price its calls read. A remote entry's binding
//! is judged with its entry (`NIKA-MCP-007`, in the connection lane). A stdio
//! entry may bind any id: one the catalog does not hold prices nothing, so the
//! run reads its calls unpriced unless it runs the server local, and the check
//! says so ahead, as advice that never blocks (`mcp-catalog`).
//!
//! The registry is read through the injected reader (this crate reads no
//! file). A registry the run's loader refuses whole binds nothing.

use std::collections::BTreeSet;

use nika_schema::raw::RawWorkflow;
use nika_vocab::project::McpEntryKind;

use crate::tools::{configured_servers, mcp_call_sites, mcp_server_of};

/// One `mcp-catalog` hint per task and stdio server it calls whose `catalog`
/// names an entry the engine's catalog does not hold, by id or alias.
pub(crate) fn scan_unknown_entries(
    wf: &RawWorkflow,
    read: &mut dyn FnMut(&str) -> Result<String, String>,
) -> Vec<crate::hints::Hint> {
    let calls = mcp_call_sites(wf);
    if calls.is_empty() {
        return Vec::new();
    }
    let configured = configured_servers(read);
    if configured.values().any(|entry| entry.kind.is_none()) {
        return Vec::new();
    }
    let mut advised = BTreeSet::new();
    calls
        .into_iter()
        .filter_map(|(task, tool)| {
            let server = mcp_server_of(&tool)?;
            let entry = configured.get(server)?;
            let id = entry.catalog.as_deref()?;
            let unknown = entry.kind == Some(McpEntryKind::Stdio)
                && nika_catalog::find_mcp_server(id).is_none();
            if !unknown || !advised.insert((task.clone(), server.to_owned())) {
                return None;
            }
            let advice = format!(
                "MCP server `{server}` binds catalog entry `{}` for its price, and the engine's \
                 catalog holds no such entry: a call to it reads unpriced unless the engine runs \
                 it local, and a cost cap refuses such a call (NIKA-1709). Bind it to an entry \
                 `nika catalog --mcp` lists, or remove its `catalog`",
                id.escape_debug()
            );
            Some(crate::hints::hint("mcp-catalog", &task, advice))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(yaml: &str) -> RawWorkflow {
        nika_schema::parse(
            yaml,
            nika_schema::source::FileId::new(0),
            nika_schema::ParseMode::Strict,
        )
        .expect("fixture parses")
    }

    /// Two tasks, the first calling `local` twice, the second `local` and
    /// `remote` once each.
    const CALLS: &str = "nika: w\npermits:\n  tools: [\"mcp:local/a\", \"mcp:local/b\", \"mcp:remote/q\"]\n  net: { http: [\"mcp.example.com\"] }\ntasks:\n  one:\n    invoke: { tool: \"mcp:local/a\" }\n  two:\n    invoke: { tool: \"mcp:local/b\" }\n  three:\n    invoke: { tool: \"mcp:remote/q\" }\n";

    /// The hints of [`CALLS`] under a registry whose `local` (stdio) and
    /// `remote` (url) entries carry the `catalog` members `local` and `remote`.
    fn advice(local: &str, remote: &str) -> Vec<(String, String, String)> {
        let registry = format!(
            r#"{{"mcp_servers_format":1,"servers":{{
                "local":{{"command":"local-srv"{local}}},
                "remote":{{"url":"https://mcp.example.com/mcp"{remote}}}}}}}"#
        );
        let mut read = |path: &str| match path {
            ".nika/mcp_servers.json" => Ok(registry.clone()),
            other => Err(format!("absent: {other}")),
        };
        scan_unknown_entries(&parse(CALLS), &mut read)
            .into_iter()
            .map(|hint| (hint.kind.to_owned(), hint.task, hint.advice))
            .collect()
    }

    /// A stdio server bound to an id the catalog does not hold is advised
    /// once per task that calls it, with the remedy; a remote server's
    /// binding is the connection lane's, never advised here.
    #[test]
    fn a_stdio_server_bound_to_an_unknown_entry_is_advised_once_per_task() {
        let words = "MCP server `local` binds catalog entry `no-such-entry` for its price, and the \
                     engine's catalog holds no such entry: a call to it reads unpriced unless the \
                     engine runs it local, and a cost cap refuses such a call (NIKA-1709). Bind \
                     it to an entry `nika catalog --mcp` lists, or remove its `catalog`";
        let hint = |task: &str| ("mcp-catalog".to_owned(), task.to_owned(), words.to_owned());
        assert_eq!(
            advice(
                r#","catalog":"no-such-entry""#,
                r#","catalog":"no-such-entry""#
            ),
            [hint("one"), hint("two")]
        );
    }

    /// A binding the catalog holds, by id or alias in any letter case, no
    /// binding, a `null` one, and a registry the run refuses whole for a
    /// `catalog` that is not a string advise nothing.
    #[test]
    fn a_known_or_absent_binding_advises_nothing() {
        for local in [
            r#","catalog":"filesystem""#,
            r#","catalog":"FileSystem""#,
            r#","catalog":"Confluence""#,
            r#","catalog":null"#,
            "",
            r#","catalog":7"#,
        ] {
            let none: Vec<(String, String, String)> = Vec::new();
            assert_eq!(
                advice(local, r#","catalog":"no-such-entry""#),
                none,
                "{local}"
            );
        }
    }
}
