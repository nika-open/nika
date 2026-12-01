- **The refusal of a computed operand of a file command says what check
  refuses, and why.** In an `exec:`, `nika check` refuses a computed
  operand of `cat`, `tee`, `cp`, `mv`, `mkdir`, `touch`, `head`, `tail` or
  `ls`, wherever the path would point, unless `permits.fs.read` already
  opens the host's account file to the child. Its message said « the run
  refuses a host path » about operands that all sat inside `permits.fs`,
  and `nika explain NIKA-SEC-004` said a computed path is judged at run.
  The message, the lesson and the closing line of that page now say one
  thing: check reads each operand of these commands as a path the command
  opens and cannot judge a computed one, and two ways out keep the `exec:`,
  a literal, or one whole `${{ const.name }}` in a `command:` list (a
  `shell:` line takes the literal only). A file whose path only the run
  knows goes through the file builtins, judged at run; no builtin moves or
  copies a folder, so a folder `mv` or `cp` keeps those two ways. The rule
  itself is unchanged.
