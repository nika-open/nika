- **jq programs are bounded before they are read.** `nika check`, the
  `nika:jq` and `nika:fetch` builtins, the `extract:` bindings and the
  compiler, when it verifies a transform, now refuse a jq program longer
  than 64 KiB, one that jq's lexer refuses (named at its first such byte,
  with what was expected there), or one nested deeper than 256 estimated
  levels, with one shared bound. `check` reports `NIKA-VAR-005`, the
  builtins `NIKA-BUILTIN-JQ-001` and a binding `NIKA-VAR-004`. Behaviour
  change: a working program past the depth bound is now refused, such as
  one expression chaining more than about 250 operators (an array literal
  of more than about 250 elements, a pipe of more than about 250 stages),
  an object literal of more than about 250 entries, a string of more than
  about 250 parts, a path of more than about 250 steps, or an `if` with
  more than about 250 `elif`s. The refusal says to move the literal list
  into `const:` or an input, or to split the expression across tasks. The
  longest program among the examples and the specification is under 4 KiB,
  the deepest at 96 levels.
