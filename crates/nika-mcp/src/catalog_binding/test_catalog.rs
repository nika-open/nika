// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A test catalog of two entries, so the binding and the readings are judged
//! on entries no shipped data change moves: `vendor-search` (alias
//! `vsearch`), reached at one remote URL it writes in a spelling other than
//! its normal form, and `local-tools`, which names no remote URL.

use nika_catalog::{AuthMode, Category, McpPricing, McpRemote, McpServer, Transport};

/// The one remote URL of `vendor-search`, as the entry writes it.
pub(crate) const VENDOR_REMOTE: &str = "https://MCP.Example.com:443/mcp";

const VENDOR_REMOTES: &[McpRemote] = &[McpRemote::new(
    Transport::StreamableHttp,
    VENDOR_REMOTE,
    AuthMode::Bearer,
)];

static VENDOR: McpServer = McpServer::new(
    "vendor-search",
    &["vsearch"],
    "Vendor Search",
    "A paid search server of the tests.",
    &[],
    VENDOR_REMOTES,
    &[],
    None,
    Category::Search,
    McpPricing::Paid,
    "2026-12-04",
    &[],
    &[],
    &[],
);

static LOCAL: McpServer = McpServer::new(
    "local-tools",
    &[],
    "Local Tools",
    "A server of the tests that only runs local.",
    &[],
    &[],
    &[],
    None,
    Category::Developer,
    McpPricing::Free,
    "2026-12-04",
    &[],
    &[],
    &[],
);

/// The entry of the test catalog `name` names, by id or alias, in any letter
/// case, as the engine's catalog finds one.
pub(crate) fn lookup(name: &str) -> Option<&'static McpServer> {
    [&VENDOR, &LOCAL].into_iter().find(|entry| {
        entry.id.eq_ignore_ascii_case(name)
            || entry
                .aliases
                .iter()
                .any(|alias| alias.eq_ignore_ascii_case(name))
    })
}
