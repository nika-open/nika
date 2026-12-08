- **A `*` in `permits.tools` stops at `/` and at the namespace colon, as 02 says.**
  `nika:*` admits single-segment builtins, a grouped tool needs `nika:connectome/*`
  or `**`, and `nika*` or `mcp*` admits no tool. A grant that ends in `**` admits
  every tool under it: `**` admits every tool, `mcp:**` every MCP tool. `mcp:*`
  admits no MCP tool: use `mcp:**` or `mcp:<server>/*`. `mcp:browser*` admits no
  tool of the `browser` server: use `mcp:browser/*` or `mcp:browser/**`. An agent's
  `tools:` entry fits `permits.tools` only when one grant admits every tool the
  entry may admit.
