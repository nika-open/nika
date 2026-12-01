- **The trace records the tool calls a harness seat reported, asked or
  not.** An `agent:` task on a seat journals one `agent_tool_call_observed`
  row per tool call its adapter reported over ACP, when the call ends or at
  the turn's end with the last status it reported. The row holds the call's
  id, kind, title and status, its first 8 paths and the count of the
  others, the sizes of its raw input and output (never their content), its
  update count and whether the adapter asked about it; an asked call's
  `permit_checked` row carries the same `tool_call_id`, attempt and item.
  Each title and path is bounded as received (a title to 16 KiB, a path to
  4 KiB), then folded onto one line and masked (the head of a run secret at
  a bound is masked from 4 bytes), before the display cut: a title over
  1 KiB shows its longest head and tail of at most 512 bytes each around
  the count of bytes left out. An id is bounded to 256 bytes and never
  folded; it is masked where a whole secret occurs in it, with no head rule.
  A `think` call keeps its row but not its title. A task records at most 256
  rows, and one last row counts the rows left out. A call whose ask pauses
  the run has no row, nor has any call still open then. The row is the
  adapter's own report, never a decision:
  `permits:` still judges only what is asked, and an adapter's own start-up
  processes are not tool calls and have no row. The live view of a run
  shows a task's latest 8 rows, and on the `codex` seat the session-mode
  row says what became of the session's title. Spec 17 states the row.
