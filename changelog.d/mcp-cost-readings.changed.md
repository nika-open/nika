- **A run that calls a remote or unjailed MCP server now reports its total
  as partially priced, never as a proven figure.** Each `mcp:` call takes
  the reading spec 02 §The cost of an MCP call gives it, read once when it
  is dispatched. A stdio server with no `network` grant, spawned in a jail
  the engine selected itself that leaves it no network at all, is local:
  unpriced, the operator's compute, and its task names `cost_unpriced:
  local_tool`. Today only bubblewrap on Linux is such a jail; the macOS
  seatbelt keeps loopback reachable under its network deny, so on macOS
  every MCP server reads unpriced, and a sandbox an embedder injects is
  never trusted with it. Any other server reads unpriced: its task names
  `missing_catalog_price` and the settlement counts the call outside the
  total. Both were counted as nothing before. A failed call that certainly
  reached no server (an unknown server, a refusal before its request was
  written, a call stopped before it was sent) counts nothing, whatever its
  reading. When a task's spend has several unpriced reasons, its frame
  names the first a USD cap meters, whatever the order of the calls. A
  priced or declared free reading needs a sourced price for the tool on the
  catalog entry the registry's `catalog` field binds the server to; the
  engine ships no such price yet, so no MCP call reads priced today.
  Once the run's cap is crossed, a cleanup that calls an MCP server which
  does not read local no longer starts.
