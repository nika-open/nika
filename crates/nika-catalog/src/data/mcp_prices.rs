// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The dated per-call prices of MCP tools: the engine's price data for an
//! `mcp:` call (spec 02 §The cost of an MCP call · ADR-159).
//!
//! A price binds to the identity of the server a call resolves to: the
//! catalog entry ([`crate::find_mcp_server`]'s `id`) that the operator's
//! registry binds that server to with its `catalog` field, never the alias a
//! workflow writes. Each row is a price per request sent, in nano-USD
//! (10⁻⁹ USD), with the `https` page it was read from and the date it was
//! read. A non-zero price reads **priced**; a zero one, which the row declares
//! free, reads **declared free**. A row may hold for one remote URL of its
//! entry alone. A tool with no row reads **unpriced**, never zero.
//!
//! The shelf's [`crate::McpPricing`] (`free` · `freemium` · `paid`) is a
//! display class of the service, with no price, source or date: it is never
//! read as a price here.
//!
//! Every row meets [`mcp_price_row_refusal`], and a row it refuses is never
//! read as a price ([`McpToolPrice::priced_usd`]). The table ships empty: no
//! MCP tool price is sourced yet, so every `mcp:` call the engine does not run
//! local reads unpriced, a bound server's included.

/// The schema marker of the MCP price table, recorded with it
/// (`mcp_pricing_record`, with the `serde` feature).
pub const MCP_PRICING_SCHEMA: &str = "nika/mcp-pricing@1";

/// The most one call may cost, in nano-USD: $100.
const MAX_NANO_USD_PER_CALL: u64 = 100_000_000_000;

/// Nano-USD in one USD.
const NANO_USD_PER_USD: f64 = 1_000_000_000.0;

/// One MCP tool's price per call, as the engine read it from its source.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct McpToolPrice {
    /// The catalog id of the server the price binds to.
    pub server: &'static str,
    /// The tool's name as the server lists it.
    pub tool: &'static str,
    /// Nano-USD (10⁻⁹ USD) per request sent, a retried one included.
    pub nano_usd_per_call: u64,
    /// The same price in USD, zero when the row is declared free or is refused.
    pub usd_per_call: f64,
    /// Whether the source declares the tool free: a rate of zero holds only
    /// with it, and it holds only with a rate of zero.
    pub declared_free: bool,
    /// Where the price was read: an `https` page.
    pub source: &'static str,
    /// The date it was read (`YYYY-MM-DD`).
    pub as_of: &'static str,
    /// The one remote URL of the entry the price holds for, written as the
    /// entry's `remotes` write it; `None` holds for every way the entry is
    /// reached.
    pub remote_url: Option<&'static str>,
}

impl McpToolPrice {
    /// `tool` on the catalog entry `server` at `usd_per_call` USD per request,
    /// read at `source` on `as_of`: kept for the USD form, its rate held in
    /// nano-USD rounded to the nearest. Exactly zero declares the tool free
    /// ([`Self::free`]); any other rate is [`Self::priced`]. A negative, NaN or
    /// sub-nano rate holds zero without declaring the tool free, so
    /// [`mcp_price_row_refusal`] refuses the row, as it refuses a rate above
    /// $100. Write a row with [`Self::priced`] or [`Self::free`].
    #[must_use]
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a negative or NaN rate saturates to zero, which the row rules refuse; a rate past \
                  u64 saturates far above the $100 they admit"
    )]
    pub const fn new(
        server: &'static str,
        tool: &'static str,
        usd_per_call: f64,
        source: &'static str,
        as_of: &'static str,
    ) -> Self {
        if usd_per_call == 0.0 {
            return Self::free(server, tool, source, as_of);
        }
        let nano_usd_per_call = (usd_per_call * NANO_USD_PER_USD + 0.5) as u64;
        Self::priced(server, tool, nano_usd_per_call, source, as_of)
    }

    /// `tool` on the catalog entry `server` at `nano_usd_per_call` per
    /// request, read at `source` on `as_of`. Explicit, because
    /// [`McpToolPrice`] is `#[non_exhaustive]` (invariant #19) and a table is
    /// const-constructed.
    #[must_use]
    #[allow(
        clippy::cast_precision_loss,
        reason = "a rate the row rules admit is at most 10¹¹ nano-USD, below 2⁵³: the cast is exact"
    )]
    pub const fn priced(
        server: &'static str,
        tool: &'static str,
        nano_usd_per_call: u64,
        source: &'static str,
        as_of: &'static str,
    ) -> Self {
        Self {
            server,
            tool,
            nano_usd_per_call,
            usd_per_call: nano_usd_per_call as f64 / NANO_USD_PER_USD,
            declared_free: false,
            source,
            as_of,
            remote_url: None,
        }
    }

    /// `tool` on the catalog entry `server`, declared free at `source` on
    /// `as_of`: a price of zero.
    #[must_use]
    pub const fn free(
        server: &'static str,
        tool: &'static str,
        source: &'static str,
        as_of: &'static str,
    ) -> Self {
        Self {
            server,
            tool,
            nano_usd_per_call: 0,
            usd_per_call: 0.0,
            declared_free: true,
            source,
            as_of,
            remote_url: None,
        }
    }

    /// The same price, holding only for the entry's remote URL `url`, written
    /// as the entry's `remotes` write it.
    #[must_use]
    pub const fn at_remote(self, url: &'static str) -> Self {
        Self {
            remote_url: Some(url),
            ..self
        }
    }

    /// USD per request, or `None` for a row [`mcp_price_row_refusal`] refuses
    /// on its own: such a row is never read as a price, so a call it would
    /// price reads unpriced.
    #[must_use]
    #[allow(
        clippy::cast_precision_loss,
        reason = "a rate is at most `MAX_NANO_USD_PER_CALL` (10¹¹), below 2⁵³: the cast is exact"
    )]
    pub fn priced_usd(&self) -> Option<f64> {
        if mcp_price_row_refusal(self, &[]).is_some() {
            return None;
        }
        Some(self.nano_usd_per_call as f64 / NANO_USD_PER_USD)
    }
}

/// The engine's MCP tool prices: empty, since no price is sourced yet.
pub const MCP_TOOL_PRICES: &[McpToolPrice] = &[];

/// The row of `table` for `tool` on the catalog entry `server`, for a server
/// the engine starts: the entry's row that holds for every way it is reached,
/// never a row that holds for one remote URL alone
/// ([`find_mcp_tool_price_at`] with no remote URL).
#[must_use]
pub fn find_mcp_tool_price<'t>(
    table: &'t [McpToolPrice],
    server: &str,
    tool: &str,
) -> Option<&'t McpToolPrice> {
    find_mcp_tool_price_at(table, server, tool, None)
}

/// The row of `table` for `tool` on the catalog entry `server`, reached at
/// `remote_url` (one of the entry's `remotes`, written as the entry writes
/// it; `None` for a server the engine starts):
/// the row that holds for that remote URL first, then the entry's row that
/// holds for every way it is reached. A row for another remote URL never
/// prices the call.
#[must_use]
pub fn find_mcp_tool_price_at<'t>(
    table: &'t [McpToolPrice],
    server: &str,
    tool: &str,
    remote_url: Option<&str>,
) -> Option<&'t McpToolPrice> {
    let of_tool = |row: &&McpToolPrice| row.server == server && row.tool == tool;
    let at_remote = remote_url
        .and_then(|url| (table.iter().filter(of_tool)).find(|row| row.remote_url == Some(url)));
    at_remote.or_else(|| (table.iter().filter(of_tool)).find(|row| row.remote_url.is_none()))
}

/// Why `row` cannot stand in an MCP price table whose rows before it are
/// `earlier`, or `None` when it can. A row names its entry and its tool; its
/// source is an `https` page; its `as_of` is a calendar date (`YYYY-MM-DD`);
/// its rate is at most $100 per call, zero exactly when the row declares the
/// tool free; the remote URL it holds for, when it names one, is an `https`
/// URL; and no earlier row prices the same tool of the same entry at the same
/// remote URL.
#[must_use]
pub fn mcp_price_row_refusal(row: &McpToolPrice, earlier: &[McpToolPrice]) -> Option<String> {
    if row.server.is_empty() || row.tool.is_empty() {
        return Some("a price row names no catalog entry or no tool".to_owned());
    }
    let at = format!(
        "the price of `{}` on catalog entry `{}`",
        row.tool, row.server
    );
    if !is_https(row.source) {
        return Some(format!(
            "{at} cites `{}`, which is not an https page",
            row.source
        ));
    }
    if !is_calendar_date(row.as_of) {
        return Some(format!(
            "{at} was read on `{}`, which is not a calendar date (YYYY-MM-DD)",
            row.as_of
        ));
    }
    if row.nano_usd_per_call > MAX_NANO_USD_PER_CALL {
        return Some(format!(
            "{at} is {} nano-USD per call, above the $100 a call may cost",
            row.nano_usd_per_call
        ));
    }
    match (row.nano_usd_per_call, row.declared_free) {
        (0, false) => {
            return Some(format!(
                "{at} is zero, and the row does not declare the tool free"
            ));
        }
        (rate, true) if rate > 0 => {
            return Some(format!(
                "{at} declares the tool free, and its rate is {rate} nano-USD per call"
            ));
        }
        _ => {}
    }
    if let Some(url) = row.remote_url
        && !is_https(url)
    {
        return Some(format!("{at} holds for `{url}`, which is not an https URL"));
    }
    let twice = (earlier.iter()).any(|other| {
        other.server == row.server && other.tool == row.tool && other.remote_url == row.remote_url
    });
    twice.then(|| match row.remote_url {
        Some(url) => format!("{at} at `{url}` is priced twice"),
        None => format!("{at} is priced twice"),
    })
}

/// Whether `text` is an `https` URL whose authority is a non-empty host name
/// (no IPv6 literal), an optional numeric port and no userinfo: no `@`, and
/// nothing of `/`, `?` or `#` before the host. No whitespace anywhere.
fn is_https(text: &str) -> bool {
    let Some(rest) = text.strip_prefix("https://") else {
        return false;
    };
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = rest.get(..end).unwrap_or_default();
    let (host, port) = authority.split_once(':').unwrap_or((authority, ""));
    !host.is_empty()
        && !host.contains(['@', '[', ']'])
        && port.bytes().all(|byte| byte.is_ascii_digit())
        && !text.chars().any(char::is_whitespace)
}

/// Whether `text` is a calendar date written `YYYY-MM-DD`.
fn is_calendar_date(text: &str) -> bool {
    let bytes = text.as_bytes();
    if bytes.len() != 10 || bytes.get(4) != Some(&b'-') || bytes.get(7) != Some(&b'-') {
        return false;
    }
    let number = |range: std::ops::Range<usize>| -> Option<u32> {
        let part = text.get(range)?;
        if !part.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        part.parse().ok()
    };
    let (Some(year), Some(month), Some(day)) = (number(0..4), number(5..7), number(8..10)) else {
        return false;
    };
    let leap = year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
    let days = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return false,
    };
    (1..=days).contains(&day)
}

/// The MCP price table as a run records it: one JSON object with the table's
/// `schema` ([`MCP_PRICING_SCHEMA`]) and its `prices`, one object per row
/// carrying `server`, `tool`, `nano_usd_per_call`, `declared_free`, `source`,
/// `as_of` and `remote_url` (`null` for a row that holds for every way its
/// entry is reached). A replay compares the record its run kept with this
/// binary's: a cost is read against the prices it was charged at.
#[cfg(feature = "serde")]
#[must_use]
pub fn mcp_pricing_record() -> serde_json::Value {
    pricing_record_of(MCP_TOOL_PRICES)
}

/// [`mcp_pricing_record`] over `table`.
#[cfg(feature = "serde")]
fn pricing_record_of(table: &[McpToolPrice]) -> serde_json::Value {
    let prices: Vec<serde_json::Value> = (table.iter())
        .map(|row| {
            serde_json::json!({
                "server": row.server,
                "tool": row.tool,
                "nano_usd_per_call": row.nano_usd_per_call,
                "declared_free": row.declared_free,
                "source": row.source,
                "as_of": row.as_of,
                "remote_url": row.remote_url,
            })
        })
        .collect();
    serde_json::json!({ "schema": MCP_PRICING_SCHEMA, "prices": prices })
}

#[cfg(test)]
mod tests {
    use super::*;

    const SOURCE: &str = "https://vendor.example/pricing";
    const READ_ON: &str = "2026-12-04";
    const REMOTE: &str = "https://mcp.vendor.example/mcp";

    /// A row with every field valid: 4 000 000 nano-USD (`$0.004`) per call.
    const QUERY: McpToolPrice = McpToolPrice::priced("search", "query", 4_000_000, SOURCE, READ_ON);

    /// Nothing is priced until a price is sourced: the shipped table is empty,
    /// so no server and no tool finds a row in it.
    #[test]
    fn the_shipped_table_prices_no_tool() {
        assert_eq!(MCP_TOOL_PRICES.len(), 0);
        assert_eq!(
            find_mcp_tool_price(MCP_TOOL_PRICES, "filesystem", "read_file"),
            None
        );
    }

    /// Every shipped row meets the row rules, keys an entry the catalog holds
    /// under its own id, and names a remote URL only among that entry's own.
    #[test]
    fn every_shipped_row_meets_the_rules_and_keys_a_catalog_entry() {
        for (index, row) in MCP_TOOL_PRICES.iter().enumerate() {
            let earlier = MCP_TOOL_PRICES.get(..index).unwrap_or_default();
            assert_eq!(mcp_price_row_refusal(row, earlier), None, "{row:?}");
            let entry = crate::find_mcp_server(row.server);
            assert_eq!(entry.map(|entry| entry.id), Some(row.server), "{row:?}");
            if let (Some(url), Some(entry)) = (row.remote_url, entry) {
                let remotes: Vec<&str> = entry.remotes.iter().map(|r| r.url).collect();
                assert!(remotes.contains(&url), "{row:?} · {remotes:?}");
            }
        }
    }

    /// A row binds to the catalog id and the tool together; a row for one
    /// remote URL prices a call to that URL alone, before the entry's row for
    /// every way it is reached; a server the engine starts reads that row only.
    #[test]
    fn a_row_is_found_by_its_entry_its_tool_and_its_remote() {
        const AT_REMOTE: McpToolPrice =
            McpToolPrice::priced("search", "query", 9_000_000, SOURCE, READ_ON).at_remote(REMOTE);
        const STATUS: McpToolPrice = McpToolPrice::free("search", "status", SOURCE, READ_ON);
        const TABLE: &[McpToolPrice] = &[AT_REMOTE, QUERY, STATUS];
        const REMOTE_ONLY: &[McpToolPrice] = &[AT_REMOTE];
        let rate = |server: &str, tool: &str, remote: Option<&str>| {
            find_mcp_tool_price_at(TABLE, server, tool, remote).map(|row| row.nano_usd_per_call)
        };
        assert_eq!(rate("search", "query", None), Some(4_000_000));
        assert_eq!(rate("search", "query", Some(REMOTE)), Some(9_000_000));
        assert_eq!(
            rate("search", "query", Some("https://other.example/mcp")),
            Some(4_000_000)
        );
        assert_eq!(rate("search", "status", Some(REMOTE)), Some(0));
        assert_eq!(rate("other", "query", None), None);
        assert_eq!(rate("search", "absent", Some(REMOTE)), None);
        assert_eq!(
            find_mcp_tool_price_at(REMOTE_ONLY, "search", "query", None),
            None
        );
    }

    /// The lookup without a remote URL reads what it read before rows could
    /// hold for one remote URL: the entry's row for the tool, never a row
    /// bound to a remote URL.
    #[test]
    fn the_lookup_without_a_remote_reads_the_row_for_every_way() {
        const AT_REMOTE: McpToolPrice =
            McpToolPrice::priced("search", "query", 9_000_000, SOURCE, READ_ON).at_remote(REMOTE);
        const TABLE: &[McpToolPrice] = &[AT_REMOTE, QUERY];
        assert_eq!(find_mcp_tool_price(TABLE, "search", "query"), Some(&QUERY));
        assert_eq!(find_mcp_tool_price(&[AT_REMOTE], "search", "query"), None);
        assert_eq!(find_mcp_tool_price(TABLE, "search", "absent"), None);
    }

    /// The USD form is kept: a rate in USD is held in nano-USD, exactly zero
    /// declares the tool free, and a negative or NaN rate makes a row the rules
    /// refuse. Every row carries its price in USD too.
    #[test]
    fn the_usd_form_holds_the_same_rows() {
        assert_eq!(
            McpToolPrice::new("search", "query", 0.005, SOURCE, READ_ON),
            McpToolPrice::priced("search", "query", 5_000_000, SOURCE, READ_ON)
        );
        assert_eq!(
            McpToolPrice::new("search", "status", 0.0, SOURCE, READ_ON),
            McpToolPrice::free("search", "status", SOURCE, READ_ON)
        );
        let at = "the price of `query` on catalog entry `search`";
        for odd in [-0.01, f64::NAN] {
            let row = McpToolPrice::new("search", "query", odd, SOURCE, READ_ON);
            assert_eq!(
                mcp_price_row_refusal(&row, &[]),
                Some(format!(
                    "{at} is zero, and the row does not declare the tool free"
                )),
                "{odd}"
            );
            assert_eq!(row.priced_usd(), None, "{odd}");
        }
        let endless = McpToolPrice::new("search", "query", f64::INFINITY, SOURCE, READ_ON);
        assert_eq!(
            mcp_price_row_refusal(&endless, &[]),
            Some(format!(
                "{at} is {} nano-USD per call, above the $100 a call may cost",
                u64::MAX
            ))
        );
        assert_eq!(endless.priced_usd(), None);
        let free = McpToolPrice::free("search", "status", SOURCE, READ_ON);
        let usd = [QUERY, QUERY.at_remote(REMOTE), free].map(|row| row.usd_per_call.to_bits());
        assert_eq!(usd, [0.004_f64, 0.004, 0.0].map(f64::to_bits));
    }

    /// Each row rule refuses with its own reason, naming the row; a row that
    /// meets them all, a leap day and the $100 ceiling included, is admitted.
    #[test]
    fn each_row_rule_refuses_with_its_reason() {
        let at = "the price of `query` on catalog entry `search`";
        let refusal = |row: McpToolPrice| mcp_price_row_refusal(&row, &[]);
        let mut unnamed = QUERY;
        unnamed.tool = "";
        assert_eq!(
            refusal(unnamed).as_deref(),
            Some("a price row names no catalog entry or no tool")
        );
        for source in [
            "http://vendor.example/pricing",
            "https://",
            "vendor.example",
            "https://@x",
            "https://?q",
            "https://#f",
            "https:///pricing",
            "https://:443/pricing",
            "https://reader@vendor.example/pricing",
            "https://reader:secret@vendor.example/pricing",
            "https://vendor.example:https/pricing",
            "https://[::1]/pricing",
            "https://vendor.example/a page",
        ] {
            let mut row = QUERY;
            row.source = source;
            assert_eq!(
                refusal(row),
                Some(format!("{at} cites `{source}`, which is not an https page"))
            );
        }
        for date in [
            "2026-13-01",
            "2026-02-30",
            "2025-02-29",
            "2026-1-01",
            "04/12/2026",
        ] {
            let mut row = QUERY;
            row.as_of = date;
            assert_eq!(
                refusal(row),
                Some(format!(
                    "{at} was read on `{date}`, which is not a calendar date (YYYY-MM-DD)"
                ))
            );
        }
        for source in [
            "https://vendor.example",
            "https://vendor.example:443/pricing",
            "https://vendor.example?plan=team",
            "https://vendor.example/pricing#mcp",
        ] {
            let mut row = QUERY;
            row.source = source;
            assert_eq!(refusal(row), None, "{source}");
        }
        let mut leap = QUERY;
        leap.as_of = "2024-02-29";
        assert_eq!(refusal(leap), None);
        let mut ceiling = QUERY;
        ceiling.nano_usd_per_call = 100_000_000_000;
        assert_eq!(refusal(ceiling), None);
        ceiling.nano_usd_per_call = 100_000_000_001;
        assert_eq!(
            refusal(ceiling),
            Some(format!(
                "{at} is 100000000001 nano-USD per call, above the $100 a call may cost"
            ))
        );
        let mut zero = QUERY;
        zero.nano_usd_per_call = 0;
        assert_eq!(
            refusal(zero),
            Some(format!(
                "{at} is zero, and the row does not declare the tool free"
            ))
        );
        let mut free_with_a_rate = QUERY;
        free_with_a_rate.declared_free = true;
        assert_eq!(
            refusal(free_with_a_rate),
            Some(format!(
                "{at} declares the tool free, and its rate is 4000000 nano-USD per call"
            ))
        );
        for url in [
            "http://mcp.vendor.example/mcp",
            "https://@x",
            "https://?q",
            "https://#f",
        ] {
            assert_eq!(
                refusal(QUERY.at_remote(url)),
                Some(format!("{at} holds for `{url}`, which is not an https URL"))
            );
        }
        assert_eq!(refusal(QUERY.at_remote(REMOTE)), None);
    }

    /// A read date is exactly `YYYY-MM-DD`: ten bytes, a dash fifth and
    /// eighth, digits elsewhere, and a day its month holds. April, June,
    /// September and November hold 30 days; February holds 28, and 29 in a
    /// leap year.
    #[test]
    fn a_read_date_is_ten_bytes_two_dashes_and_a_day_its_month_holds() {
        let at = "the price of `query` on catalog entry `search`";
        let refusal = |date: &'static str| {
            let mut row = QUERY;
            row.as_of = date;
            mcp_price_row_refusal(&row, &[])
        };
        for date in [
            "2026-01-31",
            "2026-02-28",
            "2024-02-29",
            "2000-02-29",
            "2026-04-30",
            "2026-06-30",
            "2026-09-30",
            "2026-11-30",
        ] {
            assert_eq!(refusal(date), None, "{date}");
        }
        for date in [
            "2026-12-041",
            "2026/12-04",
            "2026-12/04",
            "2026-+4-01",
            "2026-00-10",
            "2026-06-00",
            "2026-01-32",
            "2024-02-30",
            "2000-02-30",
            "2026-04-31",
            "2026-06-31",
            "2026-09-31",
            "2026-11-31",
            "2026-02-29",
            "2100-02-29",
        ] {
            assert_eq!(
                refusal(date),
                Some(format!(
                    "{at} was read on `{date}`, which is not a calendar date (YYYY-MM-DD)"
                ))
            );
        }
    }

    /// A tool of one entry is priced once per remote URL: a second row at the
    /// same remote URL, or a second row for every way it is reached, is
    /// refused; a row at another remote URL is not.
    #[test]
    fn a_row_priced_twice_is_refused() {
        let at = "the price of `query` on catalog entry `search`";
        let earlier = [QUERY, QUERY.at_remote(REMOTE)];
        assert_eq!(
            mcp_price_row_refusal(&QUERY, &earlier),
            Some(format!("{at} is priced twice"))
        );
        assert_eq!(
            mcp_price_row_refusal(&QUERY.at_remote(REMOTE), &earlier),
            Some(format!("{at} at `{REMOTE}` is priced twice"))
        );
        let elsewhere = QUERY.at_remote("https://mcp.vendor.example/v2/mcp");
        assert_eq!(mcp_price_row_refusal(&elsewhere, &earlier), None);
        let other_tool = McpToolPrice::free("search", "status", SOURCE, READ_ON);
        assert_eq!(mcp_price_row_refusal(&other_tool, &earlier), None);
    }

    /// A row the rules admit reads its rate in USD, a declared free one zero;
    /// a row they refuse is never read as a price.
    #[test]
    fn only_a_row_the_rules_admit_reads_a_price() {
        assert_eq!(QUERY.priced_usd(), Some(0.004));
        let free = McpToolPrice::free("search", "status", SOURCE, READ_ON);
        assert_eq!(free.priced_usd(), Some(0.0));
        let ceiling = McpToolPrice::priced("search", "query", 100_000_000_000, SOURCE, READ_ON);
        assert_eq!(ceiling.priced_usd(), Some(100.0));
        let mut zero = QUERY;
        zero.nano_usd_per_call = 0;
        let mut undated = QUERY;
        undated.as_of = "soon";
        let mut unsourced = QUERY;
        unsourced.source = "";
        let mut dearer = QUERY;
        dearer.nano_usd_per_call = 100_000_000_001;
        for row in [zero, undated, unsourced, dearer] {
            assert_eq!(row.priced_usd(), None, "{row:?}");
        }
    }

    /// The record names its schema and carries every row whole, a remote URL
    /// as `null` when the row holds for every way its entry is reached.
    #[cfg(feature = "serde")]
    #[test]
    fn the_pricing_record_carries_every_row() {
        assert_eq!(
            mcp_pricing_record(),
            serde_json::json!({ "schema": "nika/mcp-pricing@1", "prices": [] })
        );
        let table = [
            QUERY,
            McpToolPrice::free("search", "status", SOURCE, READ_ON).at_remote(REMOTE),
        ];
        assert_eq!(
            pricing_record_of(&table),
            serde_json::json!({
                "schema": "nika/mcp-pricing@1",
                "prices": [
                    {
                        "server": "search", "tool": "query", "nano_usd_per_call": 4_000_000,
                        "declared_free": false, "source": SOURCE, "as_of": READ_ON,
                        "remote_url": null,
                    },
                    {
                        "server": "search", "tool": "status", "nano_usd_per_call": 0,
                        "declared_free": true, "source": SOURCE, "as_of": READ_ON,
                        "remote_url": REMOTE,
                    },
                ],
            })
        );
    }
}
