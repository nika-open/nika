- **`nika check` says how a `permits.fs` entry that reads like a shell
  pattern reads.** An entry has two wildcards, `*` and `**`; `?` and
  `[`…`]` are read as the characters themselves, so
  `read: ["./[0-9] - Part*/**"]` matches a folder whose name starts with
  the text `[0-9] - Part`, not with a digit, and the run was the first to
  say so (`NIKA-SEC-004`). The new `fs-literal-chars` hint is drawn by a
  `?`, or by a bracket pair with no space in it that holds a range
  (`0-9`), opens with `!` or `^`, holds a POSIX class (`[:digit:]`) or is
  at most three characters long (`[Rr]`): it names the entry, what it
  holds and the text a path must hold for the entry to match it. One hint
  names eight patterns at most and says how many more the entry holds. A
  longer name in brackets (`[Group] Title`) draws none.
  `nika explain fs-literal-chars` and the grant grammar of
  `nika explain NIKA-SEC-004` say the same. This hint changes no match.
