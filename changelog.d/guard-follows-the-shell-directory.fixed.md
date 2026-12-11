- **The guard follows the directory the line's own shell is in.** A
  `cd`, `pushd`, `builtin cd`, `time cd` or `eval` that runs in the shell
  moves the directory a relative workflow is read from. One that runs in
  a pipeline, in the background, in a subshell or under another program
  (`env`, `nice`, `sudo`, `timeout`, `coproc`) leaves it. A `popd`, a
  `chdir`, a `command cd`, a sourced file, a change in a block or after
  `||`, or a form bash, zsh and sh run differently makes it unknown, and a
  relative `nika run` after it is a visible `guard_unavailable`. A shell
  fed through `|&` reads a pipe, as through `|`.
