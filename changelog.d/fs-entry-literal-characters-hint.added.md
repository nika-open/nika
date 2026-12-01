- **`nika check` says how a `permits.fs` entry with `?`, `[` or `]`
  reads.** An entry has two wildcards, `*` and `**`; `?` and `[`…`]` are
  read as the characters themselves, at check and at run, so
  `read: ["./[0-9] - Arc*/**"]` matches a folder whose name starts with the
  text `[0-9] - Arc`, not with a digit, and the run was the first to say
  so (`NIKA-SEC-004`). The new `fs-literal-chars` hint names the entry, the
  characters it holds and the text a path must hold for the entry to match
  it; a name that really holds these characters needs no change.
  `nika explain fs-literal-chars` and the grant grammar of
  `nika explain NIKA-SEC-004` say the same. The matcher is unchanged.
