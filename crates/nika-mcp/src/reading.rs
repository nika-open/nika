// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! What an `mcp:<server>/<tool>` call costs, as the engine reads it (spec 02
//! §The cost of an MCP call · ADR-159): from its own facts about the server,
//! never from what the call reports about itself. The readings are judged in
//! the spec's order, and the first that applies is the call's:
//!
//! 1. **local** — the engine runs the server in a jail it enforces with no
//!    network grant: a stdio server whose registry `network` arm is absent
//!    (deny), spawned by a connector whose jail then leaves it no network at
//!    all, loopback included ([`McpConnectDyn::jails_offline`]). A server
//!    that can reach the network, one under the seatbelt (its deny keeps
//!    loopback), or one that would run unconfined under the
//!    `NIKA_SANDBOX=off` waiver, is never local.
//! 2. **priced** / 3. **declared free** — the price data holds a non-zero, or
//!    a declared free, sourced and dated price per call for the tool, keyed
//!    by the catalog entry the registry's `catalog` field binds the server to
//!    ([`crate::catalog_binding`]), never by its registry name. A remote
//!    server reads a price only while that entry's remote URLs include its
//!    URL, and a row that holds for one remote URL prices a call to it alone.
//! 4. **unpriced** — any other call: no binding, an entry the catalog does
//!    not hold, or no row for the tool. A remote server's reads unpriced too
//!    ([`McpReading::UnpricedRemote`]), so that a refusal under a cap names
//!    its remedy, a binding that prices the tool, never a local run.
//!
//! The shipped price table is empty, so in production a call reads local or
//! unpriced, a bound server's included. The price data reaches the plane
//! through one internal constructor
//! ([`McpToolPlane::with_prices`](crate::dispatch::McpToolPlane::with_prices)),
//! which the tests feed with a test catalog and a test table.

use nika_catalog::McpToolPrice;
use nika_runtime::{McpPrice, McpReading};

use crate::catalog_binding::{CatalogLookup, bound_entry, remote_of};
use crate::client::McpServerConfig;
use crate::session::McpConnectDyn;

/// The price data an `mcp:` call's reading reads: the catalog the registry's
/// bindings resolve in, and the dated per-call price table.
pub(crate) struct McpPrices {
    table: &'static [McpToolPrice],
    catalog: CatalogLookup,
}

impl McpPrices {
    /// What the engine ships: its catalog and its price table (empty: no MCP
    /// price is sourced yet).
    pub(crate) fn shipped() -> Self {
        Self {
            table: nika_catalog::MCP_TOOL_PRICES,
            catalog: nika_catalog::find_mcp_server,
        }
    }

    /// Price data over `table`, the bindings resolved in `catalog`.
    #[cfg(test)]
    pub(crate) fn fixture(table: &'static [McpToolPrice], catalog: CatalogLookup) -> Self {
        Self { table, catalog }
    }

    /// The price the data holds for `tool` on the registry entry `config`: the
    /// row of the catalog entry it is bound to, at the remote URL it is
    /// reached at for a remote server, when the rules admit that row.
    fn price(&self, config: &McpServerConfig, tool: &str) -> Option<McpPrice> {
        let entry = bound_entry(config, self.catalog)?;
        let remote = match &config.url {
            None => None,
            Some(raw) => {
                let url = nika_schema::types::project::mcp_entry_url(raw).ok()?;
                Some(remote_of(entry, &url)?)
            }
        };
        let row = nika_catalog::find_mcp_tool_price_at(self.table, entry.id, tool, remote)?;
        Some(McpPrice::new(row.priced_usd()?, row.source, row.as_of))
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
    match McpReading::of_price(prices.price(config, tool)) {
        McpReading::Unpriced if config.url.is_some() => McpReading::UnpricedRemote,
        read => read,
    }
}
