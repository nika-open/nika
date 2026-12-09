- **A `*` in a `permits.tools` entry matches inside one segment, wherever it
  sits.** As spec 02 says, `*` matches any characters except `/` and the
  namespace colon, and `**` matches any characters. `nika:*` admits
  single-segment builtins; a grouped tool needs `nika:connectome/*` or `**`.
  For the tools of an MCP server, write `mcp:browser/*` or `mcp:browser/**`;
  for every MCP tool, `mcp:*/*` or `mcp:**`. `nika*` and `mcp*` admit no tool,
  `mcp:*` no MCP tool, and `mcp:browser*` no tool of the `browser` server. An
  agent's `tools:` entry fits `permits.tools` only when one grant admits every
  tool the entry may admit.
