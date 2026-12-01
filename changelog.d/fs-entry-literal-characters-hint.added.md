- **`nika check` says how a `permits.fs` entry that reads like a shell
  pattern reads.** An entry has two wildcards, `*` and `**`; `?` and
  `[`…`]` are read as the characters themselves, so
  `read: ["./[0-9] - Part*/**"]` matches a folder whose name starts with
  the text `[0-9] - Part`, not with a digit, and the run was the first to
  say so (`NIKA-SEC-004`). The new `fs-literal-chars` hint is drawn by a
  `?` or by a character class (a range such as `0-9`, or a leading `!` or
  `^`): it names the entry, what it holds and the text a path must hold for
  the entry to match it. A name in brackets with no class in it
  (`[Group] Title`) draws none. `nika explain fs-literal-chars` and the
  grant grammar of `nika explain NIKA-SEC-004` say the same. The matcher is
  unchanged.
