// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! MCP **tool pinning** — the anti-rug-pull defence for configured MCP
//! servers (approve-gated enrollment, then fail-closed forever).
//!
//! The attack class: a workflow author approves an MCP server once (its
//! `tools/list` looked honest), and the server — compromised, updated, or
//! re-pointed — later CHANGES a tool definition under the approval. A
//! poisoned `description` is a prompt-injection primitive aimed at the
//! model; a widened `inputSchema` smuggles new exfiltration arguments; a
//! swapped tool name redirects calls. Silently absorbing a changed
//! definition IS the rug pull.
//!
//! The defence (the Vercel-model pin):
//!
//! 1. **Canonical pin** — every tool definition is hashed over
//!    `{name, description, inputSchema}` canonically serialized. The bytes
//!    hashed are `mcp_tool ‖ 0x00 ‖ 1 ‖ 0x00 ‖ JCS(tool)` — the same
//!    domain-separated pre-image shape as `nika_runtime::proof::preimage`
//!    (JCS = sorted keys · compact · raw UTF-8). The canonical form is
//!    REPLICATED here rather than imported: `nika-mcp` is an L4 leaf with a
//!    deliberately tiny dep set, and pulling the L3 orchestrator in for one
//!    15-line function would invert the dependency budget (the proof layer
//!    itself pins the same `serde_json` serialization law: this workspace
//!    keeps `preserve_order` OFF, so map order IS sorted order).
//! 2. **Enrollment is explicit** — declaring the server in
//!    `.nika/mcp_servers.json` and running `nika mcp approve <server>`
//!    writes the pins after human review (see `client::approve_server`).
//!    NOTHING is written on first contact at run time: the runtime
//!    dispatch refuses an unapproved server BEFORE spawn
//!    ([`PinError::Unapproved`] · NIKA-MCP-006), naming the approve
//!    remediation.
//! 3. **Every connect re-verifies** — after `tools/list`, pins are
//!    recomputed and compared. A match proceeds silently; ANY drift fails
//!    closed: [`PinError::Drift`] carries a human-readable diff and NO tool
//!    definitions (the drifted server exposes nothing to the runtime until
//!    a human re-approves).
//! 4. **Re-approval** — `nika mcp approve <server>` re-pins after human
//!    review (see `client::approve_server`).
//!
//! The lockfile is REVIEWABLE state, committed with the project:
//! `.nika/mcp_pins.json` (the per-project `.nika/` convention the trace
//! store established), a versioned envelope (`mcp_pins_format: 1`) holding
//! one entry per server — identity · `pinned_at` · per-tool
//! `{pin, description, inputSchema}`. The full snapshot rides beside each
//! pin so the drift diff can name the CHANGED FIELD and a reviewer can read
//! exactly what was approved. A corrupt lockfile is an honest
//! [`PinError::Corrupt`] — never a panic, never a silent re-TOFU (a
//! rewritten lockfile is itself the tamper signal).
//!
//! The module holds the pinned unit and its hash (`def`), the tool-name rule
//! (`name`), the drift report (`drift`), the refusals (`error`) and the
//! lockfile with its verification (`store`).

mod def;
mod drift;
mod error;
mod name;
mod store;

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
mod test_support;

pub use def::McpToolDef;
pub use drift::{ServerDrift, ToolDrift};
pub use error::PinError;
pub use nika_check::mcp_roles::McpToolRoles;
pub(crate) use store::{PinStore, ServerIdentity, Verify, rfc3339_utc};
pub use store::{PinVerdict, pinned_tool};

/// The roles an operator declares at approval, by tool name. Defined here, at the module's
/// public path, so the API names it `nika_mcp::pin::RoleDeclarations`.
pub type RoleDeclarations = std::collections::BTreeMap<String, McpToolRoles>;

/// The lockfile location, relative to the project root (the workspace CWD —
/// the same root `.nika/traces/` anchors at).
pub const PINS_PATH: &str = ".nika/mcp_pins.json";

/// The lockfile envelope version. A file declaring anything else is
/// [`PinError::Corrupt`] — never silently reinterpreted.
pub const PINS_FORMAT: u32 = 1;
