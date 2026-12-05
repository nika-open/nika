- **`nika check` judges a remote MCP server bound to a connection.** A
  registry entry may name a project connection beside its `url`. The check
  now judges that entry as the run will: the project file must declare the
  connection, with an `mcp` presentation, none of the headers the MCP
  transport sets (`Accept`, `Content-Type`, `MCP-Protocol-Version`,
  `Mcp-Session-Id`), and the server URL's origin (`NIKA-MCP-007`). The
  workflow's `permits.net.http` needs an entry equal to the connection's
  host, where the bare `*` does not count (`NIKA-AUTH-012`). The URL rules
  judge every remote entry, bound to a connection or not: a `url` that does
  not parse, or that carries userinfo, a query or a fragment, is refused at
  check as the run refuses it before any request (`NIKA-MCP-007`), and the
  refusal of the connection the entry names is reported beside it. An
  agent that may reach a server whose entry is refused fails check. The
  CONNECTIONS panel shows the binding with the server after it: `secret api
  (env API_TOKEN, ./nika.yaml) → https://mcp.example.com (Authorization) ·
  mcp:search`. JOURNEY names each remote MCP server a task reaches, its
  endpoint, and its binding or `no credential`, or which part of its entry
  is refused, its `url` or its connection. A tool on such a server with no
  role declared at approve counts as a private read, unless the connection
  says `reads_private: false`; a declared role wins, the empty list
  included. The rule that refuses a stdio MCP server beside a file
  credential no longer counts a remote server, at check and at run; it now
  counts an `agent:` tool entry that may admit any `mcp:` tool (`**`) when
  its whole list may still admit one (`["**", "!mcp:**"]` admits none), and
  every server of a registry holding an entry the transport or id rule
  refuses. A run that seats an `agent:` on a harness is refused when it
  binds a connection whose credential is a file, a connection bound to a
  remote MCP server included (`NIKA-AUTH-012`).
