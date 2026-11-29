- **jq programs are bounded before they are read.** `nika check`, the
  `nika:jq` and `nika:fetch` builtins, the `extract:` bindings and the
  compiler, when it verifies a transform, now refuse a jq program longer
  than 64 KiB, one that jq's lexer refuses (named at its first such byte,
  with what was expected there), or one nested deeper than 256 estimated
  levels, with one shared bound. `check` reports `NIKA-VAR-005`, the
  builtins `NIKA-BUILTIN-JQ-001` and a binding `NIKA-VAR-004`. The estimate
  may count more levels than jq builds, never fewer: each operator, keyword,
  path step, `,`, `;` and string part after the first counts one wherever it
  stands, and a group in parentheses, brackets or braces counts once, as
  deep as its deepest part, as does the body of a `def`. The left side of an
  update (`|=`, `=`, `+=` and the others) counts again, three times over,
  every group in it whole, since jq updates each part of it inside the one
  before. Behaviour change: a working program past the bound is now refused,
  measured at the bound: an array literal of more than 248 numbers or
  strings or of more than 122 objects, an object literal of more than 248
  entries with literal values or of more than 82 whose values are two-step
  paths, a pipe of more than 126 stages, a path of more than 252 steps, a
  string with more than 126 escapes between runs of text, an `if` with more
  than 82 `elif`s whose conditions are paths, a run of more than 124 `def`s,
  a call with more than 248 arguments, an update whose left side is a group
  of more than 29 pipe stages, a path of more than 61 steps or an `if` with
  a branch of more than 28 stages (26 when the `if` stands in parentheses),
  a chain of more than 31 updates, more than 14 updates each in the right
  side of the one before, or three updates nested so of more than 15 stages
  each. The refusal says to group a long section in parentheses, as
  `[(1, 2), (3, 4)]` (on the left of an update, to shorten what the update
  changes), to move a literal list into `const:` or an input, or to split
  the step across tasks. The `check` finding says the run refuses the
  program too. The exact decimal laws the compiler emits pass, and the rule
  it writes after them stands in a group of its own, which leaves it room
  for 109 pipe stages after the order laws and 77 after the order and
  arithmetic laws; every literal program of the examples, the pack and the
  specification passes. An `output:` binding jq cannot parse says what jq
  expected and where it stopped, and no longer prints the program.
  `nika_cap::JqBound` implements `std::error::Error`. The bound judges the
  program's text, not its evaluation.
