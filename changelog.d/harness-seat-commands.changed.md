- **A seat agent's ask is allowed inside the permits, refused outside
  them, and only an MCP tool approval pauses the run.** A command a seat
  asks to run in its own shell is never admitted by `permits.exec`,
  `exec: true` included: that shell runs outside Nika's sandbox, and a
  program list cannot bound its arguments, so the command is answered
  no, whatever else it asks (network access, a wider sandbox, leaving
  the harness's own). The harness goes on, and `permit_checked` says to
  run the command as a workflow task (`nika:exec`), under the permits,
  and names what the permits allow instead. A file the permits leave
  out, an ask under no `permits:` block, a move that does not name both
  its ends apart, a relative path or a search that names no folder (give
  an absolute path inside the project), a fetch whose host cannot be
  read, any other network access, a wider harness sandbox and an ask
  Nika cannot read whole are refused the same way. The one ask put to a
  person is an approval of one of the harness's own MCP tool calls,
  which no grant settles: its question names the tool, the kind and the
  MCP server and tool, both read whole, nothing the agent wrote; an
  approval that does not name both is refused. Before its first prompt,
  an `agent:` task on a seat is told that its own shell runs no command,
  and what the workflow's `permits:` let it write, read and search in
  the project, read outside it and reach on the web, by the rules the
  judge applies; `nika inspect` prints that text and the session's first
  `permit_checked` record carries it word for word, each permit entry
  quoted, escaped and bounded.
