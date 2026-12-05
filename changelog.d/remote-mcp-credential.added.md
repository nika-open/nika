- **A run calls a remote MCP server bound to a connection.** A registry entry
  that names a project connection beside its `url` now gets the connection's
  credential on every request of its session, the `mcp` presentation's
  header and scheme applied. The transport attaches it on a hop to the
  connection's origin only, beside the connection's literal headers. A run
  sends only the credential its check bound to that server, and one that
  does not resolve fails the call before any request (`NIKA-VAR-001`),
  naming the connection and its store. A `401` or `403` names the
  connection, its header and the challenge's scheme; no challenge is
  followed. Every text the server sends is scanned for the credential
  before the engine reads it: an echo in its `initialize` answer or its
  tool definitions refuses the server whatever `on_echo` says
  (`NIKA-SEC-019`), at approve and at every connect; an echo in a call's
  answer becomes `***` with a warning, or fails the call under
  `on_echo: fail` (`NIKA-SEC-019`). A session id of 8 characters or more
  becomes `***` in any text the server sends, as written and with `\"`,
  `\\` and `\/`, longest first. `nika mcp approve` names the binding
  before any request (the connection, its store, its origin and its
  header, never the value), asks on a terminal or needs `--yes`, and only
  then reads the credential; its receipt reads `remote <url> · connection
  api (env API_TOKEN) · Authorization`. TRIFECTA names what armed its
  private-read leg: a connection's default or a role declared at approve.
  Only the root workflow binds a connection: a child workflow that reaches
  a server bound to a connection is refused at check (`NIKA-AUTH-012`), and
  so is a child's connection fetch, which said `NIKA-BUILTIN-FETCH-002`
  before; both name the connection. A `permits.fs.write` grant over the
  MCP files (`.nika/mcp_servers.json`, `.nika/mcp_pins.json`) beside a
  project file that declares a connection is refused at check and withheld
  at run, as one over the project file is. The run also withholds them at
  its root. The `mcp-connection` hint is retired.
