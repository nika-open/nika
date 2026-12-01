- **`[jq-as-map]` reads what a stage pipes into a map.** An expression whose
  one map read `.guide | split("\n") | map(line)` was told that its `map(`
  rode the current value; the map read the array the pipeline built. After a
  `. as $name`, the hint now fires on a `map(` that no stage pipes a value
  into between the binding and the map: `. as $c | map(.n)`, and a map at
  the head of a group, of an object entry, of an argument or of an `if`
  branch that nothing was piped to. A map that a stage pipes into is silent
  (`$rows | map(...)`, a map after a `reduce`), and a construct reads what
  was piped to its stage: `.items | {total: (map(.price) | add)}` maps
  `.items` and is silent. A binding (`E as $x`, `E as [$a, $b]`, `E as {a:
  $x}`), a `label $x`, a `select(...)` and a lone `.` build nothing, so a
  map after their pipe still hints; any other stage counts as one that
  builds, a filter that returns its input included (`debug`, `values`). A
  comma is the operator it is in jq: `.rows | length, map(.n)` maps `.rows`
  and is silent, and only the commas of an object start a pipeline. The
  binding's scope ends at the bracket that closes the construct it sits in,
  at the `;` of a `def` body or an argument, at the `then`, `elif`, `else`
  or `end` of an `if`, and at the comma that ends an object entry. A comment
  is no code, a string is code only inside its `\( … )`, `map` is matched as
  a word (`remap(` is none, `map (` is one), and a word of an `if` is a
  keyword only where jq reads one (not as the key of `{start, end}`). The
  expression is read once, each byte a bounded number of times, and only
  when the bound a run applies to a jq program admits it; one that bound
  stops at a `${{ … }}` template is read as written.
