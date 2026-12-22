- **`nika check` names a value that a `shell:` line hands to the shell.**
  The `one-obvious-way/008` hint, which only `--json` showed, is now in the
  text report too, and it also covers a line with a pipe or a redirect: the
  shell parses an interpolated value with the line, so hand it over on
  `stdin:`, or as one argument of a `command:`. On such a line a value the
  author wrote (a `const:`, an item of a list written in the file) gives no
  hint. The ORDER row now says what its rule proves, that no exec runs after
  a task that reached the network, and what it leaves to the author.
