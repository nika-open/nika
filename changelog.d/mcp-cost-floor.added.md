- **`nika check` reads what each `mcp:` call costs before the run.** When the
  check reads the project's `.nika/mcp_servers.json`, the cost envelope lists
  every call a task makes to a server the registry names, each priced,
  declared free, unpriced, or granted no network: local where the sandbox
  leaves no network, else read by its price, so it adds nothing to the floor.
  An `invoke:` makes one call and a literal `for_each` as many as its list
  holds (an empty list, none; a list longer than its cap, refused whole, none
  for the floor); a `for_each` over an expression makes one per item, an empty
  default included, and an `agent:` as many as its loop decides. The calls stay
  outside the token totals, as paid media does: the launch floor, a resumed
  run's included, adds each priced call's price times the calls it counts
  (none behind a `when:` gate) beside the cheapest-path total, also under
  `--model`. The audited line prints it as `+ mcp ≥ $F` beside `est out`, and
  the COST rung names `exec` alone unpriced and adds an `mcp` row, such as
  `mcp ≥ $0.0150 · 3 priced calls · as of 2026-12-03`, that names every other
  call once, as `search/query (task fetch)`; an unpriced call never reads `$0`.
  A composed child's `mcp:` calls are not priced: beside a child, the rung
  keeps naming `mcp` unpriced. The rows ride the plan's `cost.mcp` in JSON. The
  engine ships no MCP price yet, so today a call reads local or unpriced. The
  run's plane reads prices through the same lookup. New public items:
  `CostCeiling::mcp`, `McpCost`, `McpCostClass`, `McpCalls`, `McpPriceData`,
  `McpCatalogLookup`, `McpRegistryEntry`, `mcp_costs` and `iteration_count`.
