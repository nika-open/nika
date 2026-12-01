- **A path operand of a file command is folded before it is judged.** The
  run gate and `nika check` judge the path that an `exec:` operand of
  `cat`, `cp`, `mv` and the other file commands names. This holds for a
  `command:` list and for a `shell:` line, where a word is judged as the
  shell reads it, its quotes and backslashes removed. At run a relative
  operand is judged under the working directory of the command, and on a
  shell line an operand that holds a character the shell expands is
  refused. The OS jail binds the folder an entry names: its prefix ends at
  the first `*`, since `?`, `[` and `]` are literal characters of an
  entry, and an entry on a folder above the workspace covers that folder
  and nothing above it. This changes what the jail binds for an `exec:`
  child: an entry that holds `?` or `[` and no `*` used to bind its whole
  parent folder, and `./ch?pter/**` bound the workspace root. Such an
  entry now binds what it names, so a child that read a sibling of that
  entry is refused by the jail.
