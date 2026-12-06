- **An MCP server binds the catalog entry whose price its calls read.** A
  `.nika/mcp_servers.json` entry, stdio or remote, takes an additive
  `catalog` field naming an entry of the engine's MCP catalog by id or alias
  (ADR-159); a value that is not a string refuses the registry
  (`NIKA-MCP-004`). A price binds to that entry, never to the server's name.
  The binding is not pinned: changing it refuses that server alone
  (`NIKA-MCP-006`) until `nika mcp approve` records its entry again. A remote
  entry whose bound entry the catalog does not hold, or whose remote URLs do
  not include its `url` in normal form, is refused before any request
  (`NIKA-MCP-007`) by `nika check`, `nika mcp approve` and the run alike, so
  a paid server never reads as a free one; a stdio entry bound to an id the
  catalog does not hold gets an `mcp-catalog` hint. A catalog price row now
  holds its rate in nano-USD per call, a `declared_free` flag (a zero rate
  holds only with it), its `https` source, the date it was read and,
  optionally, the one remote URL it holds for; a row that breaks these
  rules is never read as a price. The engine ships no MCP price yet, so a
  bound server reads unpriced too, and a refusal under a cost cap now
  advises a binding to an entry that prices the tool (for a remote server,
  one whose remotes include its URL), a local run for a stdio server, or no
  cap. New public items: `McpServerConfig::{catalog, with_catalog}`,
  `nika_catalog::{MCP_PRICING_SCHEMA, mcp_price_row_refusal,
  mcp_pricing_record, find_mcp_tool_price_at}`, `McpToolPrice::{priced,
  free, at_remote, priced_usd}`, `nika_vocab::project::{mcp_catalog_refusal,
  mcp_catalog_remote}` and `McpReach::{catalog_refusal,
  with_catalog_refusal}`; `find_mcp_tool_price_at` takes the remote URL a
  call reaches, and `McpToolPrice::new`, `usd_per_call` and
  `find_mcp_tool_price` keep their meaning.
