// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The `mcp:` calls of the cost envelope (spec 02 §The cost of an MCP call ·
//! ADR-159), read by [`nika_check_analyzer::mcp_costs`] against the servers
//! the project's registry names.
//!
//! The rows need the registry, read through the injected reader, so only a
//! door that reads the project's files fills them; the reader-less
//! [`crate::check`] makes no claim about an `mcp:` call's price. They stay
//! outside the token totals, as paid media does: the launch floor adds their
//! floors beside the cheapest-path total.

use std::collections::BTreeMap;

use nika_check_analyzer::{McpCost, McpPriceData, McpRegistryEntry};
use nika_schema::raw::RawWorkflow;

use crate::cost::CostCeiling;

impl CostCeiling {
    /// Add the `mcp:` calls `rows` to the envelope, outside its token totals:
    /// the launch floor adds their floors beside the cheapest-path total, as it
    /// adds paid media.
    pub(crate) fn fold_mcp(&mut self, rows: Vec<McpCost>) {
        self.mcp.extend(rows);
    }
}

/// The `mcp:` calls of `wf` against the registry `read` reads, priced from
/// `prices`, added to `cost`. A workflow that calls no MCP tool never reads
/// the registry.
pub(crate) fn fold_mcp_costs(
    cost: &mut CostCeiling,
    wf: &RawWorkflow,
    read: &mut dyn FnMut(&str) -> Result<String, String>,
    prices: &McpPriceData,
) {
    if !crate::remote_mcp::reaches_mcp(wf) {
        return;
    }
    let servers: BTreeMap<String, McpRegistryEntry> = crate::tools::configured_servers(read)
        .into_iter()
        .map(|(name, server)| {
            let entry = McpRegistryEntry::new(
                server.kind,
                server.url,
                server.catalog,
                server.denies_network,
            );
            (name, entry)
        })
        .collect();
    cost.fold_mcp(nika_check_analyzer::mcp_costs(wf, &servers, prices));
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
mod tests;
