// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The stdio **session** — one confined MCP server process on one
//! persistent bidirectional pipe: spawn (through the OS sandbox · scrubbed
//! environment) · handshake (`initialize` · `notifications/initialized`) ·
//! bounded request/reply · SIGKILL on drop (INV-011).
//!
//! Two seams ride on it. [`McpConnectDyn`] turns a registry entry into a
//! live [`McpSessionDyn`]; the pin flow ([`crate::client`]) and the runtime
//! dispatch ([`crate::dispatch`]) are generic over both, so tests drive them
//! with scripted sessions and no subprocess. The one production pair is
//! [`StdioConnector`] → [`StdioSession`].
//!
//! It is the deliberate second subprocess-spawn site in the engine (the
//! first is `nika-exec-runner`, the shell effect): an MCP stdio session is a
//! persistent pipe, a shape the one-shot `ShellRunDyn` seam cannot express
//! — and the async process seam is unavailable to this crate by dependency
//! law (tokio is not on `nika-mcp`'s wrapper list), so std threads drain the
//! child's pipes and every reply wait carries a timeout.
//!
//! The child's stderr is NOT discarded: a bounded tail rides every transport
//! failure, because a confined launcher that dies before the handshake
//! (`npx -y …` resolving outside the project tree · a missing binary behind
//! the sandbox wrapper) used to surface as a bare « closed the pipe » with
//! the cause invisible (#1376).
//!
//! The module holds the two seams and their shared protocol facts; the stdio
//! pair lives in `stdio`, the paged `tools/list` both transports follow in
//! `listing`, a `tools/call` result's mapping in `outcome`, and the quoting
//! of a server's words in `bounded`.

mod bounded;
mod listing;
mod outcome;
mod stdio;

use std::time::Duration;

use nika_kernel::CancelCtx;
use serde_json::Value;

pub(crate) use bounded::bounded;
pub(crate) use listing::{list_params, paged_tools_list};
pub use outcome::CallOutcome;
pub use stdio::{StdioConnector, StdioSession};

use crate::client::McpServerConfig;
use crate::pin::{McpToolDef, PinError};

/// The protocol revision this client requests (newest broadly-deployed —
/// the server's own negotiation echoes a supported choice). A remote server
/// must answer exactly this one ([`crate::remote`] · ADR-158 §2).
pub(crate) const CLIENT_PROTOCOL_VERSION: &str = "2025-11-25";

/// The default per-reply ceiling for the handshake and `tools/list` — an
/// unresponsive server must never hang an operator command forever
/// (kill-on-drop still bounds the child).
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(15);

/// The default `tools/call` ceiling — a tool does real work (a query · a
/// fetch · a render), so its reply window is wider than the handshake's.
pub const DEFAULT_CALL_TIMEOUT: Duration = Duration::from_secs(120);

/// How long a reply wait that can be stopped stays idle before it looks at
/// its stop again: a std channel cannot wake on the token's flag.
pub(crate) const STOP_POLL: Duration = Duration::from_millis(50);

/// The session seam — one live server pipe. Synchronous by dependency law;
/// the runtime dispatch offloads a call to a worker thread.
pub trait McpSessionDyn: Send {
    /// One `tools/list` (the pin layer vets the answer).
    ///
    /// # Errors
    ///
    /// [`PinError::Transport`] when the pipe dies or times out ·
    /// [`PinError::Malformed`] when the payload is not vettable.
    fn tools_list(&mut self) -> Result<Vec<McpToolDef>, PinError>;

    /// [`Self::tools_list`], watching `stop`: a stopped run abandons a
    /// listing still under way. This default cannot stop it: it reads the
    /// listing to its end.
    ///
    /// # Errors
    ///
    /// As [`Self::tools_list`].
    fn tools_list_until(&mut self, _stop: &CancelCtx) -> Result<Vec<McpToolDef>, PinError> {
        self.tools_list()
    }

    /// One `tools/call` of `tool` over `arguments`. A JSON-RPC error reply
    /// is a TOOL failure (`is_error`), never a transport failure.
    ///
    /// # Errors
    ///
    /// [`PinError::Transport`] when the pipe dies or times out — the caller
    /// drops the session so the next call reconnects.
    fn tools_call(&mut self, tool: &str, arguments: &Value) -> Result<CallOutcome, PinError>;

    /// [`Self::tools_call`], watching `stop`. A session that can stop a
    /// call writes it only through [`CancelCtx::begin`], so a call stopped
    /// before it was written is never sent; once the run stops waiting for
    /// a call in flight, it tells the server to cancel it and answers a
    /// stopped outcome ([`CallOutcome::stopped`]), the pipe kept for the next
    /// call. This default cannot stop a call in flight: it makes the call to
    /// its end.
    ///
    /// # Errors
    ///
    /// As [`Self::tools_call`].
    fn tools_call_until(
        &mut self,
        tool: &str,
        arguments: &Value,
        _stop: &CancelCtx,
    ) -> Result<CallOutcome, PinError> {
        self.tools_call(tool, arguments)
    }

    /// `Some(note)` when the server runs WITHOUT OS confinement (the
    /// deliberate `noop` backend) — the one receipt a run must say out
    /// loud; a confined server answers `None`. Never printed by this crate:
    /// a worker thread writing `stderr` under a caller's own lock deadlocks
    /// (measured 2026-09-13 · the CLI run holds it).
    fn unconfined_note(&self) -> Option<String> {
        None
    }

    /// Start ending the session without waiting for it to end; dropping it
    /// then waits, bounded from this moment. A plane ending many sessions
    /// starts them all first, so they end together. This default does
    /// nothing: the drop ends the session.
    fn begin_close(&mut self) {}
}

/// The connector seam — how a registry entry becomes a session.
pub trait McpConnectDyn: Send + Sync {
    /// Spawn + handshake one server.
    ///
    /// # Errors
    ///
    /// [`PinError::Transport`] · [`PinError::Sandbox`] ·
    /// [`PinError::Unsupported`] — the spawn-side refusals.
    fn connect(&self, config: &McpServerConfig) -> Result<Box<dyn McpSessionDyn>, PinError>;

    /// [`Self::connect`], watching `stop`: a stopped run abandons a connect
    /// still under way. This default cannot stop it: it connects to its end.
    ///
    /// # Errors
    ///
    /// As [`Self::connect`].
    fn connect_until(
        &self,
        config: &McpServerConfig,
        _stop: &CancelCtx,
    ) -> Result<Box<dyn McpSessionDyn>, PinError> {
        self.connect(config)
    }

    /// Whether every server this connector starts under a network deny runs
    /// in a jail the engine enforces that leaves it no network at all,
    /// loopback included (never the `NIKA_SANDBOX=off` waiver on a host with
    /// no backend). A connector that does not say so is not trusted to: no
    /// call it serves reads local.
    fn jails_offline(&self) -> bool {
        false
    }
}
