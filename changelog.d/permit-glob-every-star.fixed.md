- **Every `*` in a `permits.fs` segment is a wildcard.** Only the first one
  was: `read: ["./*Arc*/**"]` asked for a folder whose name ends in a
  literal `Arc*`, so `nika run` refused `./1 - Arc Wano (1026-1057)` with
  `NIKA-SEC-004` (and `nika check` said the same of a literal path, with a
  `NIKA-DRIFT-001` hint that the entry matched nothing). `*` now matches
  any run of characters inside a segment, as many times as it is written,
  at check and at run alike. `?` and `[`…`]` are still read as literal
  characters.
