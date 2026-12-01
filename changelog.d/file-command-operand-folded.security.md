- **A path operand of a file command is folded before it is judged.** The
  run gate and `nika check` judge the path that an `exec:` operand of
  `cat`, `cp`, `mv` and the other file commands names. This holds for a
  `command:` list and for a `shell:` line, and at run a relative operand
  is judged under the working directory of the command. The OS jail binds
  the folder an entry names: its prefix ends at the first `*`, since `?`,
  `[` and `]` are literal characters of an entry, and an entry on a folder
  above the workspace covers that folder and nothing above it.
