// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The metered call's usage split, the receipt the frame owes its reader: it
//! rides from the provider result through `DispatchOk`/`FailedDispatch` to the
//! terminal frame. The carrier and the frame fields it writes are the provider
//! layer's ([`nika_providers::usage`]); this module names them as the runtime
//! always has (`crate::usage::…`) and keeps what only the runtime reads: the
//! markers of an `mcp:` call's reading and the `Dispatched` builder that puts
//! them on a receipt (`mcp_price.rs`).

pub(crate) use nika_providers::usage::{
    McpSpendMarkers, SeatFacts, SeatNotices, UsageSplit, push_mcp_price_fields, push_usage_fields,
};

mod mcp_price;
