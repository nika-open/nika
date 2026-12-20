// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! What the record of an `mcp:` call says about its price (spec 02 §The cost
//! of an MCP call, « What the record of a call says »). The figure of a
//! priced call, and the proven zero of a declared free one, ride the task's
//! terminal frame beside three markers: `cost_basis` (the origin of the
//! figure, `catalog_price_x_calls`), `cost_as_of` (the date the price was read
//! from its source) and `mcp_catalog` (the id of the catalog entry the server
//! is bound to). A local or an unpriced call names why its spend is unknown
//! (`cost_unpriced`) and carries none of them, and a call none of whose
//! requests was sent records no figure, so no marker either.
//!
//! The markers ride the task's receipt ([`UsageSplit`]) from the dispatch
//! that read the price to the terminal frame, whatever the task became, and
//! the frame writes them beside a recorded figure only. An `agent:` loop's
//! frame never carries them: its priced calls join its spend, as a draw's do.
//! The runtime reads them off an `mcp:` call's reading and puts them on a
//! receipt; this module holds them and writes them on the frame.

use super::{FieldValue, UsageSplit, s};

/// The origin of a priced or declared free `mcp:` call's figure, as the frame
/// names it: the price per call the catalog holds, times the requests sent.
const COST_BASIS: &str = "catalog_price_x_calls";

/// The markers of the price an `mcp:` call's figure was read from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpSpendMarkers {
    /// The date the price was read from its source (`YYYY-MM-DD`), the
    /// frame's `cost_as_of`.
    pub as_of: String,
    /// The id of the catalog entry the server is bound to, the frame's
    /// `mcp_catalog`.
    pub catalog: String,
}

/// Push the markers of the price an `mcp:` call's figure was read from onto a
/// terminal frame's fields: only beside a recorded figure (`cost_usd`), and
/// only when the task's receipt (`usage`) carries them.
pub fn push_mcp_price_fields(
    fields: &mut Vec<(&'static str, FieldValue)>,
    cost_usd: Option<f64>,
    usage: Option<&UsageSplit>,
) {
    let Some(markers) = usage.and_then(|usage| usage.mcp_price.as_ref()) else {
        return;
    };
    if cost_usd.is_some() {
        fields.push(("cost_basis", s(COST_BASIS)));
        fields.push(("cost_as_of", s(&markers.as_of)));
        fields.push(("mcp_catalog", s(&markers.catalog)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn receipt(markers: Option<McpSpendMarkers>) -> UsageSplit {
        UsageSplit {
            mcp_price: markers,
            ..UsageSplit::default()
        }
    }

    /// The three markers ride beside a recorded figure, a proven zero
    /// included, with their exact values; with no figure, or no markers on
    /// the receipt (an `agent:` loop's, any other tool's), none is written.
    #[test]
    fn the_markers_ride_beside_a_figure_only() {
        let markers = McpSpendMarkers {
            as_of: "2026-12-04".to_owned(),
            catalog: "vendor-search".to_owned(),
        };
        let marked = receipt(Some(markers));
        for figure in [0.5, 0.0] {
            let mut fields = Vec::new();
            push_mcp_price_fields(&mut fields, Some(figure), Some(&marked));
            assert_eq!(
                fields,
                vec![
                    ("cost_basis", s("catalog_price_x_calls")),
                    ("cost_as_of", s("2026-12-04")),
                    ("mcp_catalog", s("vendor-search")),
                ],
                "{figure}"
            );
        }
        let unmarked = receipt(None);
        for (cost_usd, usage) in [
            (None, Some(&marked)),
            (Some(0.5), Some(&unmarked)),
            (Some(0.5), None),
            (None, None),
        ] {
            let mut fields = Vec::new();
            push_mcp_price_fields(&mut fields, cost_usd, usage);
            assert!(fields.is_empty(), "{cost_usd:?} · {usage:?}");
        }
    }
}
