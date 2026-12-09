- **Under a cost cap, `nika run` names the MCP calls the cap does not count.**
  The engine ships no MCP price yet, so `--max-cost-usd`, the project
  `ceiling:` and a beat's `plafond:` bound what Nika can price: an MCP call
  with no known price runs, counts as unpriced, and what the service bills
  comes on top. The run names these calls before it starts, a server granted
  no network aside, and a total beside them reads as a floor (`≥`). A sent
  call that a `timeout:` or a Stop cuts counts as unpriced too. Bound a fan-out
  over a billed tool with `for_each.max_items`. A call whose price its reading
  cannot hold is refused (`NIKA-1709` before any task, `NIKA-1704` before a
  request, `NIKA-AGENT-008` in an `agent:` loop). New public items:
  `nika_verb_invoke::{McpReading, McpPrice, McpUnread}` (re-exported by
  `nika_runtime`), `McpPlane::{with_readings, reading}`,
  `nika_verb_invoke::mcp::McpReadingsFn`, `InvokeVerb::mcp_reading`,
  `McpReading::counts_failure`, `VerbInvokeError::never_sent`,
  `McpToolPlane::reading`, `McpConnectDyn::jails_offline`,
  `nika_catalog::{McpToolPrice, MCP_TOOL_PRICES, find_mcp_tool_price}`,
  `UnpricedReason::{LocalTool, usd_metered, named}`, the internal code
  `NIKA_473` and `VerbAgentError::McpCostCapped`.
