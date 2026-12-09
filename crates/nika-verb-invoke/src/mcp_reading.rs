// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! What one `mcp:` call costs, as the engine reads it (spec 02 §The cost of
//! an MCP call). The reading comes from the engine's own facts about the
//! server, never from the call: whether the engine runs it in a jail it
//! enforces with no network grant, and the price data it holds for the tool.
//! What a tool reports about its own cost is the server's word, never one of
//! these readings.
//!
//! The plane answers it ([`McpPlane::reading`](crate::McpPlane::reading)); the
//! run door, the dispatch and an `agent:` loop judge a cost cap on it, and the
//! ledger counts a call by it.

use std::cmp::Ordering;
use std::fmt;

use crate::VerbInvokeError;

/// A sourced, dated price per call for one MCP tool, as the engine's price
/// data holds it.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct McpPrice {
    /// USD per request sent, a retried one included.
    pub usd_per_call: f64,
    /// Where the price was read.
    pub source: String,
    /// The date it was read (`YYYY-MM-DD`).
    pub as_of: String,
    /// The id of the catalog entry the price is held on, the entry the
    /// registry binds the server to; empty for a price no catalog entry
    /// holds (an embedder's plane), which the record of a call never names.
    pub catalog: String,
}

impl McpPrice {
    /// A price of `usd_per_call` read at `source` on `as_of`, held on no
    /// catalog entry ([`Self::with_catalog`] names one).
    #[must_use]
    pub fn new(usd_per_call: f64, source: impl Into<String>, as_of: impl Into<String>) -> Self {
        Self {
            usd_per_call,
            source: source.into(),
            as_of: as_of.into(),
            catalog: String::new(),
        }
    }

    /// The same price, held on the catalog entry `catalog` (its id): the
    /// record of a call names it as `mcp_catalog`.
    #[must_use]
    pub fn with_catalog(mut self, catalog: impl Into<String>) -> Self {
        self.catalog = catalog.into();
        self
    }
}

/// One `mcp:` call's reading. An engine judges them in this order and the
/// first that applies is the call's: local, priced, declared free, unpriced.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum McpReading {
    /// The engine runs the server in a jail it enforces with no network
    /// grant: the operator's compute, unpriced and never « free », even with
    /// a sourced price of zero.
    Local,
    /// The price data holds a non-zero, sourced and dated price per call.
    Priced(McpPrice),
    /// The price data holds a sourced and dated price of zero: a proven zero.
    DeclaredFree(McpPrice),
    /// Any other call, an unjailed stdio server's included: unpriced, never
    /// zero.
    Unpriced,
    /// A remote server's call the price data holds no price for: unpriced in
    /// every respect, as [`Self::Unpriced`] is. Apart only so that a refusal
    /// names a remote server's remedy (bind the server to a catalog entry
    /// whose remote URLs include its URL and that prices this tool), never a
    /// local run.
    UnpricedRemote,
    /// The engine could not read its facts about the server ([`McpUnread`]
    /// says why). Unpriced in every respect: no figure, counted outside the
    /// total. It only lets a refusal name the right remedy.
    Unread(McpUnread),
}

/// Why the engine could not read an `mcp:` call's server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum McpUnread {
    /// This runtime has no MCP plane: a child workflow's run, or an embedder
    /// that installed none.
    NoPlane,
    /// The plane reads no cost: an embedder's plane built without
    /// [`McpPlane::with_readings`](crate::McpPlane::with_readings).
    NoReadings,
    /// The registry names no such server, or the name is not an
    /// `mcp:<server>/<tool>` ref.
    UnknownServer,
    /// The registry or its lockfile could not be read.
    Unreadable,
}

impl McpReading {
    /// The reading of a server the engine does not run local, from the price
    /// the price data holds for its tool (`None`: no price): a non-zero price
    /// is priced, a zero one declared free, and a missing, negative or
    /// non-finite one leaves the call unpriced.
    #[must_use]
    pub fn of_price(price: Option<McpPrice>) -> Self {
        let Some(price) = price.filter(|price| price.usd_per_call.is_finite()) else {
            return Self::Unpriced;
        };
        match price.usd_per_call.partial_cmp(&0.0) {
            Some(Ordering::Greater) => Self::Priced(price),
            Some(Ordering::Equal) => Self::DeclaredFree(price),
            _ => Self::Unpriced,
        }
    }

    /// What one call under this reading spends, in USD: the price of a priced
    /// call and the proven zero of a declared free one. `None` for a local or
    /// an unpriced call, whose spend is outside every figure, and for a price
    /// its reading cannot hold (a variant is public, so an embedder's plane
    /// can build one): a priced one that is not finite and above zero, a
    /// declared free one that is not zero. Such a call reads unpriced.
    #[must_use]
    pub fn spend_usd(&self) -> Option<f64> {
        let (price, holds) = match self {
            Self::Priced(price) => (price.usd_per_call, Ordering::Greater),
            Self::DeclaredFree(price) => (price.usd_per_call, Ordering::Equal),
            Self::Local | Self::Unpriced | Self::UnpricedRemote | Self::Unread(_) => return None,
        };
        (price.is_finite() && price.partial_cmp(&0.0) == Some(holds)).then_some(price)
    }

    /// Whether the call runs on the operator's own compute (local): with no
    /// price, why its spend is unknown is `local_tool`, never a missing price.
    #[must_use]
    pub fn is_local(&self) -> bool {
        matches!(self, Self::Local)
    }

    /// Whether a failed call under this reading counts what the reading
    /// says: unless the call certainly never left
    /// ([`VerbInvokeError::never_sent`]), whatever the reading. A call none
    /// of whose requests was sent spends nothing, a priced one included; a
    /// call whose request may have left counts its reading, its price or why
    /// its spend is unknown.
    #[must_use]
    pub fn counts_failure(&self, failure: &VerbInvokeError) -> bool {
        !failure.never_sent()
    }

    /// Whether a cost cap refuses this call: one that carries a price its
    /// reading cannot hold ([`Self::spend_usd`]). A call no price is known for
    /// is admitted and counted outside the total, until the engine ships MCP
    /// prices (ADR-159 §6).
    #[must_use]
    pub fn refused_under_a_cap(&self) -> bool {
        matches!(self, Self::Priced(_) | Self::DeclaredFree(_)) && self.spend_usd().is_none()
    }

    /// The reading's name in the spec's words; a price its reading cannot
    /// hold reads unpriced.
    #[must_use]
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Local => "local",
            _ if self.spend_usd().is_none() => "unpriced",
            Self::Priced(_) => "priced",
            Self::DeclaredFree(_) => "declared free",
            Self::Unpriced | Self::UnpricedRemote | Self::Unread(_) => "unpriced",
        }
    }
}

impl fmt::Display for McpReading {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn price(usd: f64) -> McpPrice {
        McpPrice::new(usd, "https://example.test/pricing", "2026-12-04")
    }

    /// A non-zero price is priced, a zero one declared free, and no price, a
    /// negative or a non-finite one leaves the call unpriced, never zero.
    #[test]
    fn a_price_reads_priced_free_or_unpriced() {
        assert_eq!(
            McpReading::of_price(Some(price(0.002))),
            McpReading::Priced(price(0.002))
        );
        assert_eq!(
            McpReading::of_price(Some(price(0.0))),
            McpReading::DeclaredFree(price(0.0))
        );
        for odd in [
            None,
            Some(price(-0.01)),
            Some(price(f64::NAN)),
            Some(price(f64::INFINITY)),
        ] {
            assert_eq!(
                McpReading::of_price(odd.clone()),
                McpReading::Unpriced,
                "{odd:?}"
            );
        }
    }

    /// Only a priced or a declared free call has a figure; a cap refuses
    /// neither, nor an unpriced call; local compute names itself.
    #[test]
    fn each_reading_spends_and_meets_a_cap_as_the_spec_says() {
        let cases = [
            (McpReading::Local, None, false, true, "local"),
            (
                McpReading::Priced(price(0.5)),
                Some(0.5),
                false,
                false,
                "priced",
            ),
            (
                McpReading::DeclaredFree(price(0.0)),
                Some(0.0),
                false,
                false,
                "declared free",
            ),
            (McpReading::Unpriced, None, false, false, "unpriced"),
            (McpReading::UnpricedRemote, None, false, false, "unpriced"),
            (
                McpReading::Unread(McpUnread::Unreadable),
                None,
                false,
                false,
                "unpriced",
            ),
        ];
        for (reading, spend, refused, local, name) in cases {
            assert_eq!(reading.spend_usd(), spend, "{reading}");
            assert_eq!(reading.refused_under_a_cap(), refused, "{reading}");
            assert_eq!(reading.is_local(), local, "{reading}");
            assert_eq!(reading.to_string(), name);
        }
    }

    /// A failed call counts its reading unless it certainly never left, and
    /// then counts nothing whatever the reading: a priced call none of whose
    /// requests was sent spends nothing, as an unpriced one does.
    #[test]
    fn a_failure_counts_its_reading_unless_it_never_left() {
        let never_sent = VerbInvokeError::UnresolvableTool {
            tool: "mcp:s/t".to_owned(),
            detail: "no configured MCP server resolved it".to_owned(),
        };
        let failed = VerbInvokeError::tool_reported("mcp:s/t", "boom");
        assert!(never_sent.never_sent() && !failed.never_sent());
        for reading in [
            McpReading::Priced(price(0.5)),
            McpReading::DeclaredFree(price(0.0)),
            McpReading::Local,
            McpReading::Unpriced,
            McpReading::UnpricedRemote,
            McpReading::Unread(McpUnread::UnknownServer),
            McpReading::Priced(price(f64::NAN)),
        ] {
            assert!(!reading.counts_failure(&never_sent), "{reading:?}");
            assert!(reading.counts_failure(&failed), "{reading:?}");
        }
    }

    /// A price names the catalog entry it is held on only when given one:
    /// `new` holds it on none, `with_catalog` names the entry and changes
    /// nothing else, so the reading and its figure stay as they were.
    #[test]
    fn a_price_names_its_catalog_entry_only_when_given_one() {
        assert_eq!(price(0.004).catalog, "");
        let bound = price(0.004).with_catalog("vendor-search");
        assert_eq!(bound.catalog, "vendor-search");
        assert_eq!(
            (
                bound.usd_per_call,
                bound.source.as_str(),
                bound.as_of.as_str()
            ),
            (0.004, "https://example.test/pricing", "2026-12-04")
        );
        assert_ne!(bound, price(0.004), "the entry is part of the price");
        assert_eq!(McpReading::Priced(bound).spend_usd(), Some(0.004));
    }

    /// A variant is public, so a plane can build a price its reading cannot
    /// hold: a priced one that is not finite and above zero, a declared free
    /// one that is not zero. Each reads unpriced: no figure, refused under a
    /// cap, never a debit of NaN, of a negative amount or of a false zero.
    #[test]
    fn a_price_its_reading_cannot_hold_reads_unpriced() {
        let unsound = [
            McpReading::Priced(price(f64::NAN)),
            McpReading::Priced(price(f64::INFINITY)),
            McpReading::Priced(price(-1.0)),
            McpReading::Priced(price(0.0)),
            McpReading::DeclaredFree(price(f64::NAN)),
            McpReading::DeclaredFree(price(-0.5)),
            McpReading::DeclaredFree(price(0.5)),
        ];
        for reading in unsound {
            assert_eq!(reading.spend_usd(), None, "{reading:?}");
            assert!(reading.refused_under_a_cap(), "{reading:?}");
            assert!(!reading.is_local(), "{reading:?}");
            assert_eq!(reading.as_str(), "unpriced", "{reading:?}");
        }
    }
}
