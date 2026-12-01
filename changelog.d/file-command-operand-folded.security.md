- **A path operand of a file command is folded before it is judged.** The
  run gate and `nika check` judge the path that an `exec:` operand of
  `cat`, `cp`, `mv` and the other file commands names, with `.` and `..`
  resolved, against `permits.fs`, in the argv form and on a shell line.
  The OS jail binds the folder an entry names: its prefix ends at the first
  `*`, since `?`, `[` and `]` are literal characters of an entry, and an
  entry on a folder above the workspace covers that folder and nothing
  above it.
