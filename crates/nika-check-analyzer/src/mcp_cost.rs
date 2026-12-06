// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The `mcp:` calls of the cost envelope (spec 02 §The cost of an MCP call ·
//! ADR-159).
//!
//! Each call a task makes is read in the spec's order:
//!
//! 1. **no network grant** — a stdio server the registry grants no network:
//!    local where the sandbox leaves it no network at all (bubblewrap on
//!    Linux), else read by its price as any other call (the macOS seatbelt
//!    keeps loopback). Only the run knows which, so the row keeps the price
//!    and floors at nothing. Never « free » either way.
//! 2. **priced** / 3. **declared free** — the price data holds a sourced and
//!    dated price per call for the tool on the catalog entry the registry's
//!    `catalog` field binds the server to ([`McpPriceData::row`], the one
//!    lookup the run's plane reads too).
//! 4. **unpriced** — any other call. It never reads as `$0`.
//!
//! How many calls a task makes ([`McpCalls`]) is counted as the token
//! envelope counts a task's runs ([`crate::iteration_count`]: a literal
//! `for_each`'s length, an empty one none and no row, a fan over an expression
//! a count only the run knows, « per item », even when its default is empty),
//! and an `agent:` makes as many as
//! its loop decides. The calls of a priced row the launch floor counts are
//! those of [`crate::floor_calls`], none behind a `when:` gate: their price is
//! the row's floor ([`McpCost::floor_nano_usd`]).
//!
//! The rows stay outside the token totals, as paid media does: the launch
//! floor adds their floors beside the cheapest-path total, and a renderer
//! prints them as a floor (`mcp ≥ $F`), never inside the output range. Every
//! call that adds nothing to a floor is named.
//!
//! This plane reads no file: the caller hands it the servers the registry
//! names ([`McpRegistryEntry`]). A call to a server the registry does not name
//! gets no row, and a registry the run refuses whole runs no call. A composed
//! child's `mcp:` calls get no row.

use std::collections::BTreeMap;

use nika_cap::ToolWhitelist;
use nika_catalog::{McpServer, McpToolPrice};
use nika_schema::raw::{ForEachValue, RawAction, RawAgentAction, RawTask, RawWorkflow};
use nika_vocab::project::McpEntryKind;

/// Nano-USD in one USD.
const NANO_USD_PER_USD: f64 = 1_000_000_000.0;

/// How the engine finds a catalog entry by id or alias.
pub type McpCatalogLookup = fn(&str) -> Option<&'static McpServer>;

/// The price data an `mcp:` call's price is read from: the catalog the
/// registry's bindings resolve in and the dated per-call price table. The run's
/// plane and the check read one lookup ([`Self::row`]).
#[derive(Debug, Clone, Copy)]
#[non_exhaustive]
pub struct McpPriceData {
    table: &'static [McpToolPrice],
    catalog: McpCatalogLookup,
}

impl McpPriceData {
    /// What the engine ships: its catalog and its price table (empty: no MCP
    /// price is sourced yet).
    #[must_use]
    pub const fn shipped() -> Self {
        Self {
            table: nika_catalog::MCP_TOOL_PRICES,
            catalog: nika_catalog::find_mcp_server,
        }
    }

    /// Price data over `table`, the bindings resolved in `catalog`.
    #[must_use]
    pub const fn new(table: &'static [McpToolPrice], catalog: McpCatalogLookup) -> Self {
        Self { table, catalog }
    }

    /// The catalog entry a registry entry whose `catalog` field is `catalog`
    /// is bound to, by id or alias in any letter case; `None` with no binding
    /// or one the catalog does not hold.
    #[must_use]
    pub fn entry(&self, catalog: Option<&str>) -> Option<&'static McpServer> {
        (self.catalog)(catalog?)
    }

    /// The price row a call to `tool` reads on a registry entry bound to
    /// `catalog` and reached at `url` (`None` for a server the engine starts):
    /// the row of the bound entry for that tool, at the entry's remote URL the
    /// `url` is in normal form ([`nika_vocab::project::mcp_catalog_remote`])
    /// first, then the entry's row for every way it is reached. A remote
    /// server whose `url` the URL rules refuse, or that is none of the entry's
    /// remote URLs, reads no row; nor does a row the row rules refuse
    /// ([`nika_catalog::mcp_price_row_refusal`]).
    #[must_use]
    pub fn row(
        &self,
        catalog: Option<&str>,
        url: Option<&str>,
        tool: &str,
    ) -> Option<&'static McpToolPrice> {
        let entry = self.entry(catalog)?;
        let remote = match url {
            None => None,
            Some(raw) => {
                let url = nika_vocab::project::mcp_entry_url(raw).ok()?;
                let remotes: Vec<&'static str> = entry.remotes.iter().map(|r| r.url).collect();
                Some(nika_vocab::project::mcp_catalog_remote(&url, &remotes)?)
            }
        };
        let row = nika_catalog::find_mcp_tool_price_at(self.table, entry.id, tool, remote)?;
        row.priced_usd().is_some().then_some(row)
    }
}

/// One server the project's registry names, as the cost of its calls reads
/// it: how the entry reaches its server, the `url` of a remote entry, the
/// catalog entry it binds for its price, and whether it grants its server no
/// network.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct McpRegistryEntry {
    kind: Option<McpEntryKind>,
    url: Option<String>,
    catalog: Option<String>,
    denies_network: bool,
}

impl McpRegistryEntry {
    /// An entry reaching its server as `kind` (`None` for an entry the run's
    /// loader refuses, which refuses the whole registry), at `url` for a
    /// remote entry, bound to `catalog` (its `catalog` field, as written), and
    /// granting its server no network when `denies_network`.
    #[must_use]
    pub const fn new(
        kind: Option<McpEntryKind>,
        url: Option<String>,
        catalog: Option<String>,
        denies_network: bool,
    ) -> Self {
        Self {
            kind,
            url,
            catalog,
            denies_network,
        }
    }
}

/// How the engine reads one `mcp:` call's cost, in the spec's order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum McpCostClass {
    /// The price data holds a non-zero, sourced and dated price per call.
    Priced,
    /// The price data holds a sourced and dated price of zero: a proven zero.
    DeclaredFree,
    /// A stdio server the registry grants no network: local where the
    /// sandbox leaves it no network, else read by the price data (priced,
    /// declared free or unpriced); never « free » and never floored.
    Local,
    /// Any other call: its spend is unknown, never zero.
    Unpriced,
}

/// How many calls a task makes to one tool, at most.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum McpCalls {
    /// A count the file states, as the token envelope counts a task's runs:
    /// one for an `invoke:`, a `for_each`'s length or its `max_items` (never
    /// zero: a fan that never runs gives no row).
    Literal(u64),
    /// A `for_each` over an expression: one call per item, a count only the
    /// run knows.
    PerItem,
    /// An `agent:` call: its loop decides how many.
    RunDecided,
}

/// One `mcp:` call of the cost envelope: a task, the tool it calls, how the
/// engine reads its cost and how many calls the task makes.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[non_exhaustive]
pub struct McpCost {
    /// The calling task's id.
    pub task: String,
    /// The tool as written (`mcp:<server>/<tool>`), or `mcp:<server>/*` for
    /// the tools of a server an `agent:` whitelist may admit through a
    /// pattern.
    pub tool: String,
    /// The registry's `catalog` binding of the server, as written; absent
    /// with no binding.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub catalog: Option<String>,
    /// How the engine reads the call's cost.
    pub class: McpCostClass,
    /// How many calls the task makes, at most.
    pub calls: McpCalls,
    /// The calls the launch floor counts ([`crate::floor_calls`]): none
    /// behind a `when:` gate, over an expression `for_each` or by an `agent:`
    /// loop.
    pub floor_calls: u64,
    /// The price per call in nano-USD (10⁻⁹ USD) · absent unless priced or
    /// declared free.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nano_usd_per_call: Option<u64>,
    /// The `https` page the price was read from · absent with no price.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// The date the price was read (`YYYY-MM-DD`) · absent with no price.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub as_of: Option<String>,
    /// The `retry:` attempts each call may take (one with no `retry:`): every
    /// attempt sends a request.
    pub attempts: u64,
    /// A `when:` gate may skip the task: the cheapest path makes no call, so
    /// the call floors at nothing.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub gated: bool,
}

impl McpCost {
    /// A call of `task` to `tool`, read as `class`, made `calls` times, each
    /// counted by the launch floor when the count is literal: no binding, no
    /// price, one attempt, no gate.
    #[must_use]
    pub const fn new(task: String, tool: String, class: McpCostClass, calls: McpCalls) -> Self {
        let floor_calls = match calls {
            McpCalls::Literal(calls) => calls,
            McpCalls::PerItem | McpCalls::RunDecided => 0,
        };
        Self {
            task,
            tool,
            catalog: None,
            class,
            calls,
            floor_calls,
            nano_usd_per_call: None,
            source: None,
            as_of: None,
            attempts: 1,
            gated: false,
        }
    }

    /// The same call, its server bound to the catalog entry `catalog`.
    #[must_use]
    pub fn with_catalog(self, catalog: impl Into<String>) -> Self {
        Self {
            catalog: Some(catalog.into()),
            ..self
        }
    }

    /// The same call at `nano_usd_per_call` per call, read at `source` on
    /// `as_of`.
    #[must_use]
    pub fn with_price(
        self,
        nano_usd_per_call: u64,
        source: impl Into<String>,
        as_of: impl Into<String>,
    ) -> Self {
        Self {
            nano_usd_per_call: Some(nano_usd_per_call),
            source: Some(source.into()),
            as_of: Some(as_of.into()),
            ..self
        }
    }

    /// The same call with `attempts` attempts each (at least one).
    #[must_use]
    pub fn with_attempts(self, attempts: u64) -> Self {
        Self {
            attempts: attempts.max(1),
            ..self
        }
    }

    /// The same call behind a `when:` gate (`gated`), or not.
    #[must_use]
    pub fn with_gate(self, gated: bool) -> Self {
        Self { gated, ..self }
    }

    /// The same call, of which the launch floor counts `floor_calls`.
    #[must_use]
    pub fn with_floor_calls(self, floor_calls: u64) -> Self {
        Self {
            floor_calls,
            ..self
        }
    }

    /// The least a priced call costs, in nano-USD: its price times the calls
    /// the launch floor counts, none behind a `when:` gate. Zero for every
    /// other call, which a renderer names instead.
    #[must_use]
    pub fn floor_nano_usd(&self) -> u64 {
        if self.gated {
            return 0;
        }
        self.priced_nano(self.floor_calls)
    }

    /// The most a priced call over a literal count costs, in nano-USD: its
    /// price times every call and every attempt. Zero for every other call.
    #[must_use]
    pub fn ceiling_nano_usd(&self) -> u64 {
        match self.calls {
            McpCalls::Literal(calls) => self.priced_nano(calls.saturating_mul(self.attempts)),
            _ => 0,
        }
    }

    /// [`Self::floor_nano_usd`] in USD.
    #[must_use]
    pub fn floor_usd(&self) -> f64 {
        usd_of(self.floor_nano_usd())
    }

    /// [`Self::ceiling_nano_usd`] in USD.
    #[must_use]
    pub fn ceiling_usd(&self) -> f64 {
        usd_of(self.ceiling_nano_usd())
    }

    /// `calls` priced calls, in nano-USD: zero unless the call is priced.
    fn priced_nano(&self, calls: u64) -> u64 {
        match (self.class, self.nano_usd_per_call) {
            (McpCostClass::Priced, Some(rate)) => rate.saturating_mul(calls),
            _ => 0,
        }
    }
}

/// `nano` nano-USD in USD.
#[allow(
    clippy::cast_precision_loss,
    reason = "a rate is at most 10¹¹ nano-USD per call; a sum past 2⁵³ nano-USD (about \
              $9 million) is far beyond any cap a run is judged against"
)]
fn usd_of(nano: u64) -> f64 {
    nano as f64 / NANO_USD_PER_USD
}

/// One row per call a task of `wf` makes to a server of `servers` (the
/// registry's entries by server name), priced from `prices`, in task order: an
/// `invoke:` of one of its tools, and each tool an `agent:` whitelist may
/// admit. None when an entry is one the run's loader refuses: the run refuses
/// the whole registry and makes no call.
#[must_use]
pub fn mcp_costs(
    wf: &RawWorkflow,
    servers: &BTreeMap<String, McpRegistryEntry>,
    prices: &McpPriceData,
) -> Vec<McpCost> {
    if servers.values().any(|entry| entry.kind.is_none()) {
        return Vec::new();
    }
    let mut out = Vec::new();
    for task in wf.tasks.iter().map(|task| &task.value) {
        let Some(calls) = calls_of(wf, task) else {
            continue;
        };
        match &task.action {
            RawAction::Invoke(invoke) => {
                let Some(tool) = invoke.tool() else {
                    continue;
                };
                let Some((server, name)) = split_tool(&tool.value) else {
                    continue;
                };
                if let Some(entry) = servers.get(server) {
                    let read = class_of(entry, Some(name), prices);
                    out.push(row_of(task, tool.value.clone(), entry, read, calls));
                }
            }
            RawAction::Agent(agent) => {
                for (tool, server, name) in agent_tools(agent, servers.keys()) {
                    if let Some(entry) = servers.get(&server) {
                        let read = class_of(entry, name.as_deref(), prices);
                        out.push(row_of(task, tool, entry, read, McpCalls::RunDecided));
                    }
                }
            }
            _ => {}
        }
    }
    out
}

/// The row of `task`'s calls to `tool` on the server the registry entry
/// `entry` names, read as `read` (its class and the row that prices it).
fn row_of(
    task: &RawTask,
    tool: String,
    entry: &McpRegistryEntry,
    (class, price): (McpCostClass, Option<&'static McpToolPrice>),
    calls: McpCalls,
) -> McpCost {
    let attempts = (task.retry.as_ref()).map_or(1, |r| u64::from(r.value.max_attempts.max(1)));
    // A literal fan longer than its `max_items` cap is refused whole before its first item:
    // it spends nothing, so the floor counts none of its calls.
    let floor_calls = match calls {
        McpCalls::Literal(calls) if crate::floor_calls(task) > calls => 0,
        McpCalls::Literal(_) => crate::floor_calls(task),
        McpCalls::PerItem | McpCalls::RunDecided => 0,
    };
    let mut row = McpCost::new(task.id.value.clone(), tool, class, calls)
        .with_floor_calls(floor_calls)
        .with_attempts(attempts)
        .with_gate(task.when.is_some());
    if let Some(catalog) = &entry.catalog {
        row = row.with_catalog(catalog.clone());
    }
    match price {
        Some(price) => row.with_price(price.nano_usd_per_call, price.source, price.as_of),
        None => row,
    }
}

/// How many calls `task` makes to its tool, at most, counted as the token
/// envelope counts its runs ([`crate::iteration_count`]): `None` for a fan
/// that never runs (a list the file writes empty), per item for a fan over an
/// expression whose count only the run knows, an empty default included (the
/// caller may bind another list).
fn calls_of(wf: &RawWorkflow, task: &RawTask) -> Option<McpCalls> {
    let literal = matches!(
        task.for_each.as_ref().map(|f| &f.value),
        Some(ForEachValue::List(_))
    );
    match crate::iteration_count(wf, task) {
        Some(0) if literal => None,
        Some(0) | None => Some(McpCalls::PerItem),
        Some(calls) => Some(McpCalls::Literal(calls)),
    }
}

/// The server and the tool of a concrete `mcp:<server>/<tool>`.
fn split_tool(tool: &str) -> Option<(&str, &str)> {
    let (server, name) = tool.strip_prefix("mcp:")?.split_once('/')?;
    (!server.is_empty() && !name.is_empty()).then_some((server, name))
}

/// The tools an `agent:` may call on the servers `servers` names, read with
/// the runtime's matcher: each `mcp:<server>/<tool>` its whitelist names and
/// admits, then `mcp:<server>/*` for a server one of its patterns may admit
/// (the tool is the loop's to pick, `None` here). Each beside its server.
fn agent_tools<'s>(
    agent: &RawAgentAction,
    servers: impl Iterator<Item = &'s String>,
) -> Vec<(String, String, Option<String>)> {
    let list = ToolWhitelist::new(agent.tools.iter().map(|tool| tool.value.as_str()));
    let mut out = Vec::new();
    for server in servers {
        let prefix = format!("mcp:{server}/");
        if !list.may_admit_prefixed(&prefix) {
            continue;
        }
        let items = agent.tools.iter().map(|item| item.value.as_str());
        for item in items.clone() {
            if item.starts_with('!') || item.contains('*') || !list.admits(item) {
                continue;
            }
            if let Some((named, name)) = split_tool(item)
                && named == server.as_str()
                && !out.iter().any(|(tool, _, _)| tool == item)
            {
                out.push((item.to_owned(), server.clone(), Some(name.to_owned())));
            }
        }
        let pattern = items
            .filter(|item| item.contains('*') && !item.starts_with('!'))
            .any(|item| ToolWhitelist::new([item]).may_admit_prefixed(&prefix));
        if pattern {
            out.push((format!("{prefix}*"), server.clone(), None));
        }
    }
    out
}

/// How the engine reads a call to the tool `name` of the server the registry
/// entry `entry` names (`None`: a tool an `agent:` pattern leaves to its
/// loop, whose price no row states), with the row that prices it.
fn class_of(
    entry: &McpRegistryEntry,
    name: Option<&str>,
    prices: &McpPriceData,
) -> (McpCostClass, Option<&'static McpToolPrice>) {
    let row = name.and_then(|name| {
        let url = match entry.kind {
            Some(McpEntryKind::Remote) => entry.url.as_deref(),
            _ => None,
        };
        prices.row(entry.catalog.as_deref(), url, name)
    });
    // Only the run knows whether its host's sandbox leaves no network at all: the row keeps
    // the price the run reads where it does not, and the floor counts nothing.
    if entry.kind == Some(McpEntryKind::Stdio) && entry.denies_network {
        return (McpCostClass::Local, row);
    }
    match row {
        Some(row) if row.declared_free => (McpCostClass::DeclaredFree, Some(row)),
        Some(row) => (McpCostClass::Priced, Some(row)),
        None => (McpCostClass::Unpriced, None),
    }
}

#[cfg(test)]
mod tests;
