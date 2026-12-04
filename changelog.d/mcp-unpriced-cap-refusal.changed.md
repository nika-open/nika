- **A cost cap refuses an MCP call that reads unpriced.** Under
  `--max-cost-usd`, the project `ceiling:` or a beat's `plafond:`, a literal
  `invoke:` of such a tool refuses the run before any task (`NIKA-1709`), a
  call the run door did not judge is refused before its request
  (`NIKA-1704`), and an `agent:` loop that asks for one fails before any
  call of that turn is sent, with `NIKA-AGENT-008` (a `budget_error`, never
  fed back to the model, the last assistant text at
  `error.details.partial_output`). A local call is admitted. The refusal
  says why the call reads unpriced and what to do: a server the engine could
  not price, a run with no MCP plane (a child workflow's), a plane with no
  readings, a server the registry does not name, or a registry or lockfile
  that could not be read. A plane an embedder builds without
  `McpPlane::with_readings` reads every call unpriced, so a capped run
  refuses its calls. New public items: `nika_verb_invoke::{McpReading,
  McpPrice, McpUnread}` (re-exported by `nika_runtime`),
  `McpPlane::{with_readings, reading}`,
  `nika_verb_invoke::mcp::McpReadingsFn`, `InvokeVerb::mcp_reading`,
  `McpReading::counts_failure`, `VerbInvokeError::never_sent`,
  `McpToolPlane::reading`, `McpConnectDyn::jails_offline`,
  `nika_catalog::{McpToolPrice, MCP_TOOL_PRICES, find_mcp_tool_price}`,
  `UnpricedReason::{LocalTool, usd_metered, named}`, the internal code
  `NIKA_473` and `VerbAgentError::McpCostCapped`.
