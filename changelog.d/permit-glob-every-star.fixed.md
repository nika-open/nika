- **Every `*` in a `permits.fs` segment is a wildcard.** Only the first one
  was: `read: ["./*Part*/**"]` asked for a folder whose name ends in a
  literal `Part*`, so `nika run` refused a folder named
  `1 - Part One (001-032)` with `NIKA-SEC-004` (and `nika check` said the
  same of a literal path, with a `NIKA-DRIFT-001` hint that the entry
  matched nothing). `*` now matches any run of characters inside a segment,
  as many times as it is written, at check and at run alike. `?` and
  `[`…`]` are still read as literal characters. A one-segment pattern such
  as `*` or `*.*` never matches the parent segment `..`: under
  `read: ["../*.*/**"]`, `nika check` now refuses `../../x` as the run
  does.
