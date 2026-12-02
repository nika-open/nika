- **A task whose value comes from a declared input no longer reads as an
  alarm.** The storyboard, `nika trace outputs` and `nika trace peek`
  printed `untrusted input from inputs.<name>` on every task a declared
  input reached, even for a `bool` whose value was the file's own default.
  They now print `inputs.<name> (<who supplied it>, untrusted)`, where who
  supplied it is what the run recorded in its opening frame: `file
  default`, `command line`, `command line in CI`, `environment` or `calling
  program`. An input the frame does not name reads `launch input`: that is
  every input of a child run, its own defaults included, and every input of
  a trace from an older engine. For a default the run did not override, the
  row reads `inputs.flag (file default, untrusted)`. The terminal UI's task
  card prints the same words for an input, no longer as a warning. The
  trust rule is the same: an input stays untrusted unless a `lift:` trusts
  it, and the trace's JSON keeps `integrity_source`. A value born at a task
  (a fetch, an exec, a tool result) or at a `group.<name>` fold keeps
  `untrusted input from <origin>`. The label names one origin, the first
  untrusted one the row's references met: a row that reads an input and
  then a fetched page names the input and says nothing of the page. First
  means the first reference read within one text; across the arguments of
  a call it is the order of their names, not the order they are written
  in. The surfaces take the words from one function.
