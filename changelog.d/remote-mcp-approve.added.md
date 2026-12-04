- **`nika mcp approve` reaches a remote MCP server.** A registry entry may
  name a server by `url`. Approval talks to it over MCP Streamable HTTP at
  protocol revision 2025-11-25, through the same HTTP client and network
  floor as `nika:fetch`, follows no redirect, and pins each tool's full
  definition under the server's URL. An entry that is not https (plain http
  only on an exact loopback host), carries userinfo, a query or a fragment,
  or names a connection that does not fit is refused before any request
  (`NIKA-MCP-007`). A server bound to a connection is refused for now; only
  a server with no connection is approved. Before contacting a server on a
  loopback host, approval asks on a terminal, or needs `--yes`. Listing a
  server's tools now follows `nextCursor` pages, for stdio servers too, and
  refuses a listing past 64 pages, 16 MiB or 1024 tools, or a tool name
  longer than 128 characters or holding a control, format or whitespace
  character. A run still refuses a remote server for now. A tool name read
  from a server or a lockfile is printed with its control and invisible
  characters masked in the approve receipt, the drift diff, the
  `NIKA-MCP-006` and lockfile refusals, an unknown-tool approval error, and
  the pinned names the compile door shows.
