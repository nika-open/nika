// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! What an `mcp:<server>/<tool>` call costs, as the engine reads it (spec 02
//! §The cost of an MCP call): from its own facts about the server, never
//! from what the call reports about itself. The readings are judged in the
//! spec's order, and the first that applies is the call's:
//!
//! 1. **local** — the engine runs the server in a jail it enforces with no
//!    network grant: a stdio server whose registry `network` arm is absent
//!    (deny), spawned by a connector whose jail then leaves it no network at
//!    all, loopback included ([`McpConnectDyn::jails_offline`]). A server
//!    that can reach the network, one under the seatbelt (its deny keeps
//!    loopback), or one that would run unconfined under the
//!    `NIKA_SANDBOX=off` waiver, is never local.
//! 2. **priced** / 3. **declared free** — the price data holds a non-zero, or
//!    a zero, sourced and dated price per call for the tool, keyed by the
//!    catalog entry the server is bound to, never by its registry name.
//! 4. **unpriced** — any other call. A remote server's reads unpriced too
//!    ([`McpReading::UnpricedRemote`]), so that a refusal under a cap names
//!    its remedy, a price row, never a local run.
//!
//! The registry has no field yet that binds a server to its catalog entry,
//! and the shipped price table is empty, so in production a call reads local
//! or unpriced. The price data reaches the plane through one internal
//! constructor ([`McpToolPlane::with_prices`](crate::dispatch::McpToolPlane::with_prices)),
//! which the tests feed with a fixture table.

use std::collections::BTreeMap;

use nika_catalog::McpToolPrice;
use nika_runtime::{McpPrice, McpReading};

use crate::client::McpServerConfig;
use crate::session::McpConnectDyn;

/// The price data an `mcp:` call's reading reads: the catalog entry each
/// registry server is bound to, and the dated per-call price table.
pub(crate) struct McpPrices {
    /// Registry server name → the catalog id of the server it is.
    bindings: BTreeMap<String, String>,
    table: &'static [McpToolPrice],
}

impl McpPrices {
    /// What the engine ships: no binding (the registry has no field for one
    /// yet) and the catalog's table (empty: no MCP price is sourced yet).
    pub(crate) fn shipped() -> Self {
        Self {
            bindings: BTreeMap::new(),
            table: nika_catalog::MCP_TOOL_PRICES,
        }
    }

    /// Price data with these `bindings` (registry name, catalog id) over
    /// `table`.
    #[cfg(test)]
    pub(crate) fn fixture(bindings: &[(&str, &str)], table: &'static [McpToolPrice]) -> Self {
        Self {
            bindings: bindings
                .iter()
                .map(|(server, id)| ((*server).to_owned(), (*id).to_owned()))
                .collect(),
            table,
        }
    }

    /// The price the data holds for `tool` on registry server `server`.
    fn price(&self, server: &str, tool: &str) -> Option<McpPrice> {
        let id = self.bindings.get(server)?;
        let row = nika_catalog::find_mcp_tool_price(self.table, id, tool)?;
        Some(McpPrice::new(row.usd_per_call, row.source, row.as_of))
    }
}

/// The reading of a call to `tool` on the registry entry `config`, spawned by
/// `connector`, in the spec's order: local first, then the price data.
pub(crate) fn reading(
    config: &McpServerConfig,
    connector: &dyn McpConnectDyn,
    prices: &McpPrices,
    tool: &str,
) -> McpReading {
    if config.stdio_without_network() && connector.jails_offline() {
        return McpReading::Local;
    }
    match McpReading::of_price(prices.price(&config.name, tool)) {
        McpReading::Unpriced if config.url.is_some() => McpReading::UnpricedRemote,
        read => read,
    }
}
