- **`nika run` reaches an MCP server only while its approval is on
  record for the project.** `nika mcp approve <server>` now records,
  under `~/.nika/guard/` (owner-only, one folder per project root), the
  server's entries in `.nika/mcp_servers.json` and `.nika/mcp_pins.json`,
  the rest of both files, and each file as it left it, and only while
  `.nika/mcp_servers.json` still holds the text it read before asking
  or contacting anything. A run calls a server's tool only while all of
  these still match; otherwise the call is refused with `NIKA-MCP-006`
  before any process starts or any request leaves, and the server's
  tools are not offered. A change to the server's entry refuses that
  server; any other change to either file, or to the file itself
  (replaced, linked elsewhere, given another hard link), refuses every
  server, as does a guard folder that cannot be read, named with what
  is wrong with it. A project approved before this release approves
  each server once more: `nika mcp approve <server>`. `nika mcp approve`
  contacts nothing when `HOME` is not known or the record cannot be
  written. `run_plane` takes the operator's home, `McpToolPlane`,
  `StdioConnector` and `StdioMcpClient` gain `with_guard_home`, and
  `ServerRegistry` reads the registry once; a plane without a home
  keeps judging by the pins alone.
