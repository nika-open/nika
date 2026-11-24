- **jq programs are bounded before they are compiled.** `nika check`, the
  `nika:jq` and `nika:fetch` builtins and the `extract:` bindings now
  refuse a jq program longer than 64 KiB or nested deeper than 256
  estimated levels before the jq compiler reads it, with one shared bound.
  The estimate counts brackets, `if`, `def` and `label` as two levels and
  each operator, prefix `-`, `try`, `reduce` and `foreach` as one. `check`
  reports `NIKA-VAR-005`, the builtins `NIKA-BUILTIN-JQ-001` and a binding
  `NIKA-VAR-004`, each saying to split the program into several `nika:jq`
  tasks and pass literal data through `input:`. The longest program among
  the examples and the specification is under 4 KiB, the deepest at 84
  levels.
