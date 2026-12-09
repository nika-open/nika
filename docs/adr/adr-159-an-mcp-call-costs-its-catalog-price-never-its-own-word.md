---
id: ADR-159
title: "An MCP call costs its catalog price, never its own word"
status: proposed
date: "2026-12-06"
phase: ""
deciders: ["@ThibautMelen"]
tags: ["mcp", "cost", "pricing", "catalog", "cost-cap", "approval", "registry"]
affects_crates: ["nika-catalog", "nika-vocab", "nika-mcp", "nika-check", "nika-check-analyzer", "nika-runtime", "nika-display"]
affects_layers: []
supersedes: []
superseded_by: []
related: ["ADR-158"]
requires: ["ADR-158"]
enables: []
amends: []
fci: []
inv: []
shadow_zones: []
nika_codes: ["NIKA-MCP-004", "NIKA-MCP-006", "NIKA-MCP-007", "NIKA-1709", "NIKA-1704", "NIKA-AGENT-008"]
timeline: "v0.127"
follow_ups: ["the first sourced MCP tool prices", "a cost cap's admission of an MCP call's price before its request: an agent's call that reads unpriced or whose price the cap cannot admit refused with NIKA-AGENT-008, a budget_error never fed back to the model; a literal invoke: whose price the cap cannot admit not sent, its task failed with a budget_error and the run stopped as when its spend reaches the cap", "the MCP price record in a run's boot pin beside the model and media records"]
---

# ADR-159: An MCP call costs its catalog price, never its own word

## Context

Spec 02 §The cost of an MCP call (normative) reads every `mcp:` call in one of four ways, in order:
local, priced, declared free, unpriced. A cost cap admits a local and a declared free call, admits a
priced call at its price, and refuses an unpriced one (`NIKA-1709` at the run door, `NIKA-1704`
before a request the door did not judge, `NIKA-AGENT-008` inside an agent loop). A price binds to
the catalog entry the registry binds a server to, never to the alias a workflow writes, and a remote
entry bound to a catalog entry whose remote URLs do not include its URL is refused before any
request (`NIKA-MCP-007`), so that a paid server never reads as a free one.

Before this record the engine held the readings and none of the price data:

- `McpToolPrice` (`crates/nika-catalog/src/data/mcp_prices.rs`) held a rate as an `f64`, with no
  rule on its source, its date or a zero rate, and the table was empty.
- `.nika/mcp_servers.json` had no field that binds a server to a catalog entry, so the readings
  (`crates/nika-mcp/src/reading.rs`) keyed prices by a binding map nothing could fill.
- The refusal under a cap advised a remote server "a price row", which an operator cannot add.

ADR-158 §10 fixed what a priced call can rely on (one request per call, the facts of each call,
no price read from the transport, no `cost_usd` a server reports) and left the price itself to
this record.

Since the approval record holds each server's whole registry entry
(`crates/nika-mcp/src/approvals.rs`), any field added to an entry is under the operator's
approval without entering the pin identity.

## Decision

An MCP call costs the price the engine's catalog holds for its tool, on the catalog entry the
registry binds its server to. What the server, the call or the workflow says about a price is
never read.

### 1. A price row

A row (`McpToolPrice`) names the catalog id of its entry and the tool as the server lists it,
then:

- `nano_usd_per_call` · the rate in nano-USD (10⁻⁹ USD) per request sent, an integer, so a row
  holds no rounding;
- `declared_free` · whether the source declares the tool free: a rate of zero holds only with it,
  and it holds only with a rate of zero;
- `source` · the `https` page the price was read from, and `as_of` · the calendar date it was
  read (`YYYY-MM-DD`);
- `remote_url` · optionally, one remote URL of the entry, written as the entry writes it: the
  row then holds for a call to that URL alone, before a row of the same tool that holds for every
  way the entry is reached.

The row keeps its `usd_per_call` field, the same price in USD, and its USD constructor
`McpToolPrice::new`, which holds the rate in nano-USD and declares the tool free for exactly zero;
a negative or NaN rate makes a row the rule refuses. A row is written with `priced` or `free`.

`mcp_price_row_refusal` is the rule a table must meet: an `https` source, a calendar date, a rate
of at most $100 per call, zero exactly when declared free, an `https` remote URL, and no tool of
one entry priced twice at one remote URL. An `https` URL there names a non-empty host, with no
userinfo and nothing of `/`, `?` or `#` before the host. A row it refuses is never read as a price
(`McpToolPrice::priced_usd`), so a call it would price reads unpriced. The table is Rust,
written by hand and checked by tests: each shipped row meets the rule, keys an entry the catalog
holds under its own id, and names a remote URL only among that entry's own; and no remote URL of
the shipped catalog belongs to two entries in normal form. `mcp_pricing_record`
renders it under the schema `nika/mcp-pricing@1`, as the media prices are recorded. The table
ships empty: no MCP tool price is sourced yet.

### 2. The binding

A registry entry, stdio or remote, takes an additive `catalog` field: the id or an alias of the
catalog entry whose price its calls read. A value that is not a string refuses the registry
(`NIKA-MCP-004`), as any malformed field does. The registry format stays at 1.

### 3. Not pinned, approved

The binding is not part of a server's pin identity (its command and arguments, or its URL in
normal form). Changing it re-points nothing and leaves the pins file as it is. It changes the
server's entry, and the approval record holds the whole entry, so a run that judges approvals
refuses that server alone (`NIKA-MCP-006`, before any spawn or request) until `nika mcp approve
<server>` records its entry again. Every other server keeps running.

### 4. A remote binding is judged before any request

A remote entry that binds a catalog entry is refused (`NIKA-MCP-007`) unless the engine's catalog
holds that entry and its remote URLs include the server's URL, each compared in its normal form
(the WHATWG serialization). One rule, `nika_vocab::project::mcp_catalog_refusal`, serves the
check and the run, and its refusal names the catalog's URLs, never the server's as written. The
run applies it at approval, in the approve client, and on every connect, so an entry approved
before the engine's catalog changed under it is judged as it is now. A stdio entry may bind any
id: one the catalog does not hold prices nothing, and the check advises it (`mcp-catalog`),
never refuses it.

### 5. The readings

The plane reads a call in the spec's order. A stdio server the engine jails with no network at
all reads local. Any other server reads the row of the entry it is bound to: priced for a
non-zero rate, declared free for a declared free row. A remote server reads a row only while its
entry's remote URLs include its URL. No binding, an id the catalog does not hold, no row, or a
row the rule refuses reads unpriced. The rate reaches the reading as USD, converted once from
nano-USD. The lookup is `find_mcp_tool_price_at`, given the remote URL a call reaches;
`find_mcp_tool_price`, with no remote URL, reads the entry's row for every way it is reached, as
it did before a row could hold for one remote URL.

### 6. The remedies under a cap

In 0.127.0 the price table is empty, so a cap admits a call no price is known for, counts it
outside the total and names it before the run starts, a server granted no network aside. Only a
price its reading cannot hold is refused. The refusal of an unpriced call comes on with the first
prices and a way for the operator to declare a server's cost when approving it.

A refusal under a cap names a remedy that stays true while the table is empty:

- a stdio server: "Bind the server to a catalog entry that prices this tool (`"catalog": "<id>"`
  in `.nika/mcp_servers.json`), run it local (no `network` grant, on a host whose sandbox leaves
  no network at all: bubblewrap on Linux; the macOS seatbelt keeps loopback), or run without a
  cost cap."
- a remote server: "Bind the server to a catalog entry whose remotes include its URL and that
  prices this tool, or run without a cost cap."

### 7. The spend

The terminal frame of an `invoke:` task that calls an `mcp:` tool carries the call's spend under
its reading, as fields of the frame beside its output, never read from the output:

- a priced call carries `cost_usd`, its price per call times the requests sent, a retried one
  included, and a declared free call `cost_usd: 0`, a proven zero;
- either carries three markers: `cost_basis: catalog_price_x_calls`, the origin of the figure;
  `cost_as_of`, the `as_of` of the price row (`YYYY-MM-DD`); and `mcp_catalog`, the catalog id
  of the row, the entry the registry binds the server to, never the alias its `catalog` field
  may write;
- a local call carries `cost_unpriced: local_tool` and an unpriced call
  `cost_unpriced: missing_catalog_price`, with no `cost_usd` and none of the markers;
- a call none of whose requests was sent carries no spend field: a failure that certainly never
  left (`VerbInvokeError::never_sent`) counts nothing, whatever its reading, a priced one
  included. Such is a tool no configured server resolves, and every refusal the plane judges
  before it writes the call's request: an unreadable registry, a server the project has not
  approved or whose entry changed since its approval (`NIKA-MCP-006`), a connect that failed, and
  tools that drifted from their pins (`NIKA-MCP-003`). The refusal says so on its result
  (`ToolErrorMeta::not_sent`); a failure once the request may have left never does.

`McpPrice` names the catalog entry it is held on (`McpPrice::catalog`, set by
`McpPrice::with_catalog` from the row). A price held on no entry, as an embedder's plane may
build, still records its `cost_usd`, with none of the three markers. The markers ride the task's
receipt from the dispatch that read the price to the terminal frame, whatever the task became,
and the frame writes them beside a recorded figure only, so a figure an earlier attempt counted
is still named when a retry never left. The spend stays keyed by its tool id in
`cost_by_source`. An `agent:` loop's priced and declared free calls join its spend, and its frame
carries none of the three markers.

The cap's admission of a price lands after the record. Under a cost cap, and once the refusal of
§6 is on, a call an `agent:` loop makes that reads unpriced, or whose price the cap cannot admit,
is refused before its request is sent and fails the task with `NIKA-AGENT-008`, a `budget_error`,
never fed back to the model. A
literal `invoke:` whose price the cap cannot admit when its turn comes is not sent: its task
fails with a `budget_error`, and the run stops as when its spend reaches the cap.

### 8. The check floor

A check that reads the project's registry lists each `mcp:` call a task makes in the cost
envelope (`cost.mcp`): its task, tool and binding, its class (priced, declared free, no network
grant, unpriced), its count (literal, per item, decided at run) and its price, source and date. A
stdio server granted no network reads local where the sandbox leaves it no network, else by its
binding's row as §5 reads it; only the run knows which, so its row keeps that price and floors at
nothing. A fan over an expression reads per item, an empty default included, and a literal fan
longer than its cap, refused whole, floors at nothing. The
rows stay outside the token totals, as paid media does: the launch floor adds each priced call's
floor (its price times the calls the launch floor counts, none behind a `when:` gate) beside the
cheapest-path total, read from the admitted report, and the card prints it as a floor,
`mcp ≥ $F`, beside `est out`, never inside the output range. Every other call is named, never read
as `$0`. A composed child's calls have no row, and the card keeps naming `mcp` unpriced beside a
child.

## Consequences

### Positive

- A call is priced by data the operator approved and the engine ships, never by a figure the
  server or the call reports.
- A paid remote server cannot read as a free one: its binding must name its own URL, at check,
  at approval and at run.
- A row is exact (integer nano-USD), sourced and dated, and a row that breaks the rule prices
  nothing.
- Changing a binding needs the operator's approval again, with no re-pin and no effect on the
  other servers.

### Negative

- With the table empty, no MCP call reads priced or declared free yet: a cap counts none of them
  (§6).
- A binding to an id the catalog does not hold is advice on a stdio entry, a refusal on a remote
  one. The asymmetry follows the risk: only a remote server can be paid behind a URL the catalog
  does not name.
- A row is code: a new price ships with an engine release.

### Neutral

- The pins file format and the registry format stay at 1.
- The shelf's `pricing` class (`free` · `freemium` · `paid`) stays a display class, never read
  as a price.

## Evidence / Affected code

- `crates/nika-catalog/src/data/mcp_prices.rs` (`McpToolPrice`, `mcp_price_row_refusal`,
  `find_mcp_tool_price`, `find_mcp_tool_price_at`, `mcp_pricing_record`, `MCP_TOOL_PRICES`) · the
  row, its rule, the lookups and the record.
- `crates/nika-vocab/src/project/connection_rules.rs` (`mcp_catalog_refusal`,
  `mcp_catalog_remote`) · the one rule of a remote binding and the one URL comparison it and the
  price lookup share.
- `crates/nika-mcp/src/client.rs` (`McpServerConfig::catalog`, `McpServerConfig::identity`,
  `admit_remote`) · the field, outside the identity, judged at approval.
- `crates/nika-mcp/src/catalog_binding.rs` · the binding's resolution and its vet before any
  request.
- `crates/nika-mcp/src/remote.rs` (`vet_endpoint`) · the vet in the approve client and on every
  connect.
- `crates/nika-mcp/src/reading.rs` · the readings over the binding.
- `crates/nika-mcp/src/approvals.rs` · the approval of the whole entry.
- `crates/nika-check/src/remote_mcp.rs`, `crates/nika-check/src/connections/mcp.rs` and
  `crates/nika-check/src/mcp_catalog.rs` · the check's refusal and its advice.
- `crates/nika-runtime/src/admit/mcp_cost.rs` (`unpriced_words`) · the remedies under a cap.
- `crates/nika-check-analyzer/src/mcp_cost.rs` (`McpCost`, `McpPriceData`, `mcp_costs`) · the
  check floor's rows and the one price lookup the plane reads too, re-exported by `nika-check`,
  whose `crates/nika-check/src/mcp_cost.rs` reads the registry and adds the rows to the envelope;
  `crates/nika-runtime/src/admit.rs` (`mcp_floor`) · the floor at launch;
  `crates/nika-display/src/check_render/cost/mcp.rs` · the row and the floor beside `est out`.
- `crates/nika-verb-invoke/src/mcp_reading.rs` (`McpPrice::catalog`, `McpReading::counts_failure`),
  `crates/nika-runtime/src/usage/mcp_price.rs` (`McpSpendMarkers`, `push_mcp_price_fields`) and
  `crates/nika-runtime/src/dispatch/commit.rs` (`with_mcp_spend`) · the record of a call;
  `crates/nika-runtime/tests/mcp_cost_record.rs` · its frames.
- `crates/nika-mcp/src/dispatch/refusals.rs` (`unsent_refusal`) and
  `crates/nika-mcp/src/dispatch/tests/unsent.rs` · a refusal before the request says the call
  never left (`ToolErrorMeta::not_sent`, read by `VerbInvokeError::never_sent`).
- `crates/nika-mcp/src/dispatch/tests/binding.rs`, `crates/nika-mcp/src/dispatch/tests/readings.rs`,
  `crates/nika-mcp/src/catalog_binding/tests.rs` and `crates/nika-check/tests/remote_mcp_catalog.rs`
  · the binding under approval, the readings, the vet and the check.
- spec 02 §The cost of an MCP call (normative) and §Remote MCP servers · the readings, the
  binding and its refusal. The copy of the spec the engine embeds follows at the next advance of
  its `SPEC_PIN`.

## Alternatives considered

1. **Record the binding in the pins.** Rejected. A binding is the operator's choice about a
   server, not a property of the server, and the approval record already holds the whole entry:
   a changed binding is refused until approved, with no re-pin.
2. **Generate the table from a TOML file.** Rejected for now. The table is small and empty, a
   hand-written table with tests states the same rules, and a code generator adds a build step
   for no row.
3. **Read the price a server reports.** Rejected. A server's word about its own cost is not the
   engine's to trust (ADR-158 §10).
4. **Key a price by the registry name.** Rejected. The name is the operator's local alias; two
   projects may give one server two names, or one name to two servers.
5. **Refuse a stdio binding to an unknown id.** Rejected. A stdio server the engine starts can be
   jailed offline and read local; an unknown id prices nothing and the check says so.

## Decisions taken

- **Binding.** Not pinned: the approval record holds it, and a changed binding refuses that
  server alone (`NIKA-MCP-006`) until approved again.
- **Table.** A hand-written Rust table checked by tests; no code generation.
- **Spend.** `cost_by_source` keeps its tool-id keys; a priced or declared free figure rides the
  frame with `cost_basis`, `cost_as_of` and `mcp_catalog`, and a call that never left counts
  nothing.
- **Agent.** A call that reads unpriced, or whose price the cap cannot admit, is refused before
  its request and fails the task with `NIKA-AGENT-008`, a `budget_error`, never fed back to the
  model. A literal `invoke:` whose price the cap cannot admit is not sent: its task fails with a
  `budget_error` and the run stops as when its spend reaches the cap.

## Related

- ADR-158 · the remote MCP transport; its §10 fixed the pricing seam this record fills.

## Notes

- **Status.** Proposed on 6 December 2026. The binding, the row rule, the readings and the
  remedies ship first; the record of a call follows, then the cap's admission of a price.
