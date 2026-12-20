// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The markers of the price an `mcp:` call's figure was read from, as the
//! runtime reads them off the call's reading (spec 02 §The cost of an MCP
//! call, « What the record of a call says »), and the `Dispatched` builder
//! that puts them on a receipt, beside the markers it reads, so `dispatch.rs`,
//! already past the size at which a file is warned, takes no new code. The
//! markers themselves, and the frame fields they write, are the provider
//! layer's ([`nika_providers::usage::McpSpendMarkers`]).

use nika_verb_invoke::McpReading;

use super::McpSpendMarkers;

/// The markers of `reading`'s price: a priced or a declared free reading
/// whose price its reading holds ([`McpReading::spend_usd`]) and that
/// names the catalog entry it is held on. `None` for a local or an
/// unpriced call, and for a price no catalog entry holds (an embedder's
/// plane): a frame never names an entry its figure was not priced on.
fn markers_of(reading: &McpReading) -> Option<McpSpendMarkers> {
    let (McpReading::Priced(price) | McpReading::DeclaredFree(price)) = reading else {
        return None;
    };
    (reading.spend_usd().is_some() && !price.catalog.is_empty()).then(|| McpSpendMarkers {
        as_of: price.as_of.clone(),
        catalog: price.catalog.clone(),
    })
}

impl crate::dispatch::Dispatched {
    /// Put the markers of an `mcp:` call's price (`reading`: the call's one
    /// reading, taken at dispatch, `None` for any other tool) on its
    /// outcome's receipt, a success or a failure alike. A local or an
    /// unpriced reading puts none.
    pub(crate) fn with_mcp_price(mut self, reading: Option<&McpReading>) -> Self {
        let Some(markers) = reading.and_then(markers_of) else {
            return self;
        };
        let usage = match &mut self.result {
            Ok(ok) => &mut ok.usage,
            Err(failed) => &mut failed.usage,
        };
        usage.get_or_insert_with(Box::default).mcp_price = Some(markers);
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nika_verb_invoke::{McpPrice, McpUnread};

    fn price(usd: f64) -> McpPrice {
        McpPrice::new(usd, "https://example.test/pricing", "2026-12-04")
    }

    /// A priced and a declared free reading name their price's date and the
    /// catalog entry it is held on; a local or an unpriced one, a price its
    /// reading cannot hold and a price held on no catalog entry name none.
    #[test]
    fn only_a_held_price_on_a_catalog_entry_has_markers() {
        let held = Some(McpSpendMarkers {
            as_of: "2026-12-04".to_owned(),
            catalog: "vendor-search".to_owned(),
        });
        for reading in [
            McpReading::Priced(price(0.25).with_catalog("vendor-search")),
            McpReading::DeclaredFree(price(0.0).with_catalog("vendor-search")),
        ] {
            assert_eq!(markers_of(&reading), held, "{reading}");
        }
        for reading in [
            McpReading::Local,
            McpReading::Unpriced,
            McpReading::UnpricedRemote,
            McpReading::Unread(McpUnread::NoPlane),
            McpReading::Priced(price(0.25)),
            McpReading::DeclaredFree(price(0.0)),
            McpReading::Priced(price(f64::NAN).with_catalog("vendor-search")),
            McpReading::DeclaredFree(price(0.5).with_catalog("vendor-search")),
        ] {
            assert_eq!(markers_of(&reading), None, "{reading:?}");
        }
    }
}
