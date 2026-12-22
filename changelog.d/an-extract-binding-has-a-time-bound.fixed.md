- **An `extract:` program that does not end is stopped after five
  minutes.** The task fails with `NIKA-VAR-004` and a message that says how
  long the program was given and what to do: longer work is a `nika:jq`
  task with its own `timeout:`, an `exec:` task, or a filter first. `nika
  explain NIKA-VAR-004` and the authoring kit say the same. A run or a
  `nika serve` job stopped while such a program evaluates ends by then too.
  A `nika:jq` task keeps its own `timeout:`, unchanged.
