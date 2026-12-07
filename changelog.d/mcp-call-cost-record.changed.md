- **The record of an MCP call now names the basis, the date and the
  catalog entry of its price, and a call that certainly never left counts
  nothing.** When the `mcp:` call of an `invoke:` task reads priced or
  declared free, the task's terminal frame carries, beside its `cost_usd`,
  `cost_basis: catalog_price_x_calls`, `cost_as_of` (the date the price was
  read) and `mcp_catalog` (the id of the catalog entry the server is bound
  to), a `for_each:` task's frame included. A local or unpriced call still
  names only why its spend is unknown, and an `agent:` loop's frame carries
  none of the three fields. A failed call none of whose requests was sent
  counts nothing, whatever its reading: a server the project has not
  approved, or whose entry changed since it was approved, tools that drifted
  from their pins and a server that could not be started or reached are
  refused before the tool request is written. No MCP tool price ships yet, so a
  run of the shipped engine writes none of these fields today. New public
  items: `McpPrice::catalog`, `McpPrice::with_catalog`,
  `ToolErrorMeta::not_sent` and `ToolErrorMeta::with_not_sent`.
