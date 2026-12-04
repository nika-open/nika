- **`nika mcp approve` reaches a remote MCP server.** A registry entry may
  name a server by `url`. Approval talks to it over MCP Streamable HTTP at
  protocol revision 2025-11-25, through the same HTTP client and network
  floor as `nika:fetch`, follows no redirect, and pins each tool's full
  definition under the server's URL. An entry that is not https (plain http
  only on an exact loopback host), carries userinfo, a query or a fragment,
  or names a connection that does not fit is refused before any request
  (`NIKA-MCP-007`). Listing a server's tools now follows `nextCursor` pages,
  for stdio servers too. A run still refuses a remote server for now.
