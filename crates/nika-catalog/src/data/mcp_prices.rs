// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The dated per-call prices of MCP tools: the engine's price data for an
//! `mcp:` call (spec 02 §The cost of an MCP call).
//!
//! A price binds to the identity of the server a call resolves to, the
//! catalog entry ([`crate::find_mcp_server`]'s `id`) the operator's registry
//! binds that server to, never to the alias a workflow writes. Each row is a
//! price per request sent, with the source it was read from and the date it
//! was read: a non-zero price reads **priced**, a zero one **declared free**.
//! A tool with no row reads **unpriced**, never zero.
//!
//! The shelf's [`crate::McpPricing`] (`free` · `freemium` · `paid`) is a
//! display class of the service, with no price, source or date: it is never
//! read as a price here.
//!
//! The table ships empty: no MCP tool price is sourced yet, and the registry
//! does not yet bind a server to a catalog entry. Every `mcp:` call the engine
//! does not run local reads unpriced until both exist.

/// One MCP tool's price per call, as the engine read it from its source.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct McpToolPrice {
    /// The catalog id of the server the price binds to.
    pub server: &'static str,
    /// The tool's name as the server lists it.
    pub tool: &'static str,
    /// USD per request sent, a retried one included; zero declares the tool free.
    pub usd_per_call: f64,
    /// Where the price was read.
    pub source: &'static str,
    /// The date it was read (`YYYY-MM-DD`).
    pub as_of: &'static str,
}

impl McpToolPrice {
    /// Explicit constructor, required because [`McpToolPrice`] is
    /// `#[non_exhaustive]` (invariant #19) and a table is const-constructed.
    #[must_use]
    pub const fn new(
        server: &'static str,
        tool: &'static str,
        usd_per_call: f64,
        source: &'static str,
        as_of: &'static str,
    ) -> Self {
        Self {
            server,
            tool,
            usd_per_call,
            source,
            as_of,
        }
    }
}

/// The engine's MCP tool prices: empty, since no price is sourced yet.
pub const MCP_TOOL_PRICES: &[McpToolPrice] = &[];

/// The row of `table` for `tool` on the server bound to catalog id `server`.
#[must_use]
pub fn find_mcp_tool_price<'t>(
    table: &'t [McpToolPrice],
    server: &str,
    tool: &str,
) -> Option<&'t McpToolPrice> {
    table
        .iter()
        .find(|row| row.server == server && row.tool == tool)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Nothing is priced until a price is sourced: the shipped table is empty,
    /// so no server and no tool finds a row in it.
    #[test]
    fn the_shipped_table_prices_no_tool() {
        assert_eq!(MCP_TOOL_PRICES.len(), 0);
        assert!(find_mcp_tool_price(MCP_TOOL_PRICES, "filesystem", "read_file").is_none());
    }

    /// A row binds to the catalog id and the tool together.
    #[test]
    fn a_row_is_found_by_its_server_and_tool() {
        const TABLE: &[McpToolPrice] = &[
            McpToolPrice::new(
                "search",
                "query",
                0.004,
                "https://example.test",
                "2026-12-04",
            ),
            McpToolPrice::new(
                "search",
                "status",
                0.0,
                "https://example.test",
                "2026-12-04",
            ),
        ];
        let query = find_mcp_tool_price(TABLE, "search", "query").map(|row| row.usd_per_call);
        assert_eq!(query, Some(0.004));
        let status = find_mcp_tool_price(TABLE, "search", "status").map(|row| row.usd_per_call);
        assert_eq!(status, Some(0.0));
        assert!(find_mcp_tool_price(TABLE, "other", "query").is_none());
        assert!(find_mcp_tool_price(TABLE, "search", "absent").is_none());
    }
}
