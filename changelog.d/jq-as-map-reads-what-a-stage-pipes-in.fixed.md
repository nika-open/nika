- **`[jq-as-map]` no longer fires on a map that a stage pipes into.** An
  expression that bound `.` only inside a `def` body, and whose one map
  read `.guide | split("\n") | map(line)`, was told that its `map(` rode
  the current value; the map read the array the pipeline built, and the
  result was correct. A map is now bare only when nothing in its own
  pipeline pipes into it, which also covers `$rows | map(...)` without
  brackets and a map after a `reduce`, and a binding's scope now ends at
  the `;` of a `def` body or an argument and at the branches of an `if`.
  `. as $c | map(...)` and a map at the head of a construct still hint.
