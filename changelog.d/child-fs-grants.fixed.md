- **`nika check` judges a child workflow's `permits.fs` against the root
  project's connection files, as it judges the root's.** A child's grant
  over a connection's credential file, its `permits.fs.write` grant over a
  project file that declares connections or over the project's MCP files,
  and, while a connection reads the environment, the grant of a child that
  runs an `exec:` whose jail would bind `/proc` are refused
  (`NIKA-AUTH-012`) at `permits.fs.read of <child>` or
  `permits.fs.write of <child>`.
