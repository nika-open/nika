- **No workflow writes the engine's own folder in the home.** A
  `permits.fs.write` grant whose folder is `~/.nika`, holds it or lies
  inside it is refused with `NIKA-AUTH-012`, by `nika check` and again
  at run. A stdio MCP server whose project folder holds `~/.nika` or
  lies inside it is not started (`NIKA-MCP-005`). At run, the folder a
  symbolic link at `~/.nika` names counts as `~/.nika` too; while that
  link names its folder through a further link, every write grant and
  every stdio MCP server is refused.
