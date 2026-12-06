- **`nika check` names a `permits.tools` entry with a literal `*`.** The grant
  reads one trailing `**`, or else one trailing `*`, as a glob, and any other
  `*` as a literal character, so such an entry (`mcp:*/*`, `mcp:files/***`)
  admits no tool. The `NIKA-DRIFT-001` row says how to name the tools it
  stands for: one entry per tool, `mcp:<server>/*` for every tool of one
  server, `nika:*` for every single-segment builtin.
