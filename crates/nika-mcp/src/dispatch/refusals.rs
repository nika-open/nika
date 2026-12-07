// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A plane's refusal of a call, as the tool's OWN error result. A refusal
//! judged before the call's request is written (the registry unreadable, a
//! server not approved, a connect that failed, tools that drifted from their
//! pins) says the call never left ([`ToolErrorMeta::not_sent`]): no server
//! received it, so its reading counts nothing (spec 02 §The cost of an MCP
//! call, « What the record of a call says »). A failure once the request may
//! have left never says so.

use nika_kernel::tool_executor::{ToolErrorMeta, ToolResult};

use crate::pin::PinError;

/// A refusal as the tool's OWN error result: the message is the error's
/// Display (one voice · `NIKA-MCP-*` in brackets), the metadata carries the
/// code so `on_codes:` filters on it and the retry class.
pub(super) fn refusal(id: &str, err: &PinError, transient: bool) -> ToolResult {
    ToolResult::error(id, err.to_string())
        .with_error_meta(ToolErrorMeta::new(err.code().map(str::to_owned), transient))
}

/// [`refusal`], judged before the call's request was written: the same
/// message, code and retry class, saying the call never left.
pub(super) fn unsent_refusal(id: &str, err: &PinError, transient: bool) -> ToolResult {
    ToolResult::error(id, err.to_string()).with_error_meta(
        ToolErrorMeta::new(err.code().map(str::to_owned), transient).with_not_sent(),
    )
}
