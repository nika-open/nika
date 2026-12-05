- **A `*` in `permits.tools` stops at `/`, as 02 says.** `nika:*` admits
  single-segment builtins, and a grouped tool needs `nika:connectome/*` or
  `**`. `**` in `permits.tools` admits every tool. `mcp:*` admits no MCP
  tool: use `mcp:**` or `mcp:<server>/*`.
