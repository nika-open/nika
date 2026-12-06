- **The `permits.net.http` entry a remote MCP server needs is never drift.**
  `NIKA-DRIFT-001` counts the host of each remote MCP server a task reaches as
  a host the body reaches (02 §Remote MCP servers), so `nika check` asks for
  that entry once and never advises removing it. A door that reads no project
  file makes no `permits.net.http` claim for a workflow with an `mcp:` call.
