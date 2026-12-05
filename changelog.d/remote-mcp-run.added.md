- **A run calls a remote MCP server.** A registry entry that names a server
  by `url` and no `connection` is now reached by `nika run`, over MCP
  Streamable HTTP at protocol revision 2025-11-25, once `nika mcp approve`
  pinned its tools. The workflow's `permits.net.http` must cover the
  server's host, as a fetch to that host would: `nika check` refuses a host
  outside it (`NIKA-SEC-004`, `NIKA-AUTH-006` with no `permits:` block,
  `NIKA-SEC-005` for a loopback host not declared exactly), `nika check
  --infer-permits` writes the grant (never for a loopback host, whose
  exception stays the owner's act: a note says so), and the run judges the
  same boundary on every request, before any is sent. Each session keeps
  the SSRF floor, sends each request once, follows no redirect and reads at
  most 16 MiB per answer. A run opens one session per server, verifies the
  served tools against the pins within 60 s before any call (a stopped run
  abandons that connect), and lets calls to one
  server, a `for_each` fan-out included, reach it one at a time. When the
  server ends the session, that call fails `NIKA-MCP-002`, never transient,
  and the next call opens a new session. The run ends each session it
  opened with one `DELETE` of at most 2 s when it ends, after a stop or a
  failure too, and the session id never reaches an event, the trace or an
  error. A call's JSON-RPC error reaches the model and the trace cut at
  1024 characters, its control and invisible characters shown as U+FFFD,
  and a registry or lockfile refusal names the file within the project,
  never the project's absolute path. The trifecta counts every remote tool
  as egress, whatever role was declared for it at approve. Under
  `--max-cost-usd` a remote call reads unpriced, so the run is refused
  before it starts (`NIKA-1709`), and the refusal advises a price row for
  the server, never a local run. A server that answers another revision, a
  redirect, or `400`, `404` or `405` at `initialize` is now refused for
  good (`NIKA-MCP-001`, never transient), and a call that never left the
  machine is recorded as not sent. A server bound to a connection is still
  refused until its credential is sent, and `nika check` says so in an
  advisory `mcp-connection` hint.
