- **`nika consent grant`, `list` and `revoke`.** A person keeps the yes they
  typed at a confirm gate as a standing consent record: `nika consent grant
  --from <trace> --gate <task>` is run at a terminal, refuses when no terminal
  is attached or when an agent host is detected, shows the record's card and
  asks for the word `keep`. It reads the journal alone and keeps a record only
  for a sealed run of this project that completed in an unchanged world, whose
  gate's last decision was a yes typed at the terminal ask. A record is never
  below *sends out* and expires within 31 days. `nika consent list` shows the
  project's records and `nika consent revoke <id>` takes one back; neither
  creates anything.
