- **The guard follows the directory the line's own shell is in.** It
  follows a `cd` or `pushd` written as the bare name, also after
  `builtin`, with one target made of letters, digits, `.`, `_`, `/`, `~`
  and `-`, starting with neither `-` nor `~` and with no `..`, run as a
  command of a flat list joined by `;`,
  newlines and `&&`, or inside a leading `( … )`. Anything else that may
  move the shell or change what later commands do leaves the directory
  unknown to the end of the line, and a relative `nika run` after it is a
  visible `guard_unavailable`. A line with no such command keeps the
  directory it starts in. A shell fed through `|&` reads a pipe, as
  through `|`.
